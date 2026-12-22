use indexmap::IndexMap;
use ss2d_core::{
    examples::{acads_1a_project, acads_2b_project, acads_3a_project},
    LemMethod, NoncircularShape, SearchEffort, SurfaceType,
};
use ss2d_geometry::SlopeGeometry;
use ss2d_optimizer::{
    contour_grid::legend_labels, method_notes, report_text, run_analysis, AnalysisResults,
    FsContourGrid, OptimizerError,
};

#[test]
fn acads_1a_circular_search_matches_referee_and_builds_contour_grid() {
    let mut p = acads_1a_project();
    p.methods.methods = vec![LemMethod::Bishop, LemMethod::Spencer];
    p.surfaces.effort = SearchEffort::Fast;
    p.surfaces.seed = 0;

    let res = run_analysis(&p, None).expect("ACADS 1a analysis");
    assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);

    let bishop = &res.results[&LemMethod::Bishop];
    let spencer = &res.results[&LemMethod::Spencer];
    // ACADS 1(a) published referee FS ~ 0.99 - 1.00
    assert!(
        (bishop.fos - 1.00).abs() < 0.04,
        "ACADS 1(a) Bishop FS = {}, expected ~1.00",
        bishop.fos
    );
    assert!(
        (spencer.fos - 1.00).abs() < 0.04,
        "ACADS 1(a) Spencer FS = {}, expected ~1.00",
        spencer.fos
    );
    assert!(!bishop.top.is_empty());
    // Each candidate carries the extent it was solved on: both ends lie on the ground
    for (_, def, (x_exit, x_entry)) in &bishop.top {
        let surf = ss2d_geometry::from_def(def).expect("candidate surface");
        for x in [*x_exit, *x_entry] {
            let gap = surf.y(x) - res.geometry.ground_y(x);
            assert!(gap.abs() < 1e-3, "end at x = {x} is {gap} off the ground");
        }
    }
    assert!(bishop.centres.len() >= 20);

    // Slip-centre FS contour grid + RGBA + marching squares
    let grid = FsContourGrid::build(&bishop.centres, 20).expect("contour grid");
    let (w, h, rgba) = grid.render_rgba(4);
    assert_eq!(rgba.len(), w * h * 4);
    let segs = grid.contour_segments(4);
    assert!(!segs.is_empty(), "expected contour iso-line segments");
    let labels = legend_labels(grid.vmax);
    assert_eq!(labels.len(), 13);
    assert!(labels.last().unwrap().ends_with('+'));

    // Plain-text report formatting
    let txt = report_text(&res);
    assert!(txt.contains("Bishop simplified"));
    assert!(txt.contains("Spencer"));
    assert!(txt.contains("Global minimum:"));
    assert!(txt.contains("Project settings"), "inputs are listed: {txt}");
}

#[test]
fn acads_2b_user_circle_analysis_and_cancellation() {
    let p = acads_2b_project();
    let res = run_analysis(&p, None).expect("ACADS 2b user circle");
    assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
    let (gm, gr) = res.global_minimum().expect("global minimum");
    assert!(gr.fos > 2.0 && gr.fos < 2.3, "{gm:?} fos={}", gr.fos);

    // Immediate cancellation via progress callback
    let mut cancel_cb = |_st: &ss2d_optimizer::SearchStatus| -> bool { true };
    let err = run_analysis(&p, Some(&mut cancel_cb)).unwrap_err();
    assert!(matches!(err, OptimizerError::Cancelled));
}

#[test]
fn acads_3a_noncircular_polyline_weak_seam_search() {
    let mut p = acads_3a_project();
    p.methods.methods = vec![LemMethod::Spencer];
    p.surfaces.surface_type = SurfaceType::Noncircular;
    p.surfaces.noncircular_shape = NoncircularShape::Polyline;
    p.surfaces.effort = SearchEffort::Fast;
    p.surfaces.seed = 0;

    let res = run_analysis(&p, None).expect("ACADS 3a noncircular search");
    let spencer = res
        .results
        .get(&LemMethod::Spencer)
        .expect("Spencer result");
    // ACADS 3(a) published non-circular weak-seam referee ~ 1.26 - 1.35
    assert!(
        spencer.fos > 1.15 && spencer.fos < 1.45,
        "ACADS 3(a) non-circular Spencer FS = {}, expected ~1.26-1.35",
        spencer.fos
    );
}

#[test]
fn seismic_direction_warnings_appear_in_method_notes() {
    let p = acads_1a_project();
    let geometry = SlopeGeometry::from_project(&p).expect("geometry");
    let mut warnings: IndexMap<LemMethod, String> = IndexMap::new();
    warnings.insert(
        LemMethod::Spencer,
        "kv = -0.1: no admissible surface".to_string(),
    );
    let results = AnalysisResults {
        project: p,
        geometry,
        results: Default::default(),
        errors: Default::default(),
        warnings,
        elapsed_secs: 0.0,
        finished_at: String::new(),
    };
    let notes = method_notes(&results);
    assert!(
        notes
            .iter()
            .any(|note| { note.contains("Spencer") && note.contains("seismic direction") }),
        "missing seismic warning: {notes:?}"
    );
}

#[test]
fn governing_method_can_be_chosen_and_is_never_substituted() {
    let mut p = acads_2b_project();
    p.methods.methods = vec![LemMethod::JanbuSimplified, LemMethod::Spencer];
    let lowest = run_analysis(&p, None).unwrap();
    assert_eq!(
        lowest.global_minimum().unwrap().0,
        LemMethod::JanbuSimplified
    );
    assert!(report_text(&lowest).contains("lowest of 2 methods"));

    p.methods.governing = Some(LemMethod::Spencer);
    let mut chosen = run_analysis(&p, None).unwrap();
    assert_eq!(chosen.global_minimum().unwrap().0, LemMethod::Spencer);
    assert!(report_text(&chosen).contains("Governing: Spencer"));
    chosen.results.shift_remove(&LemMethod::Spencer);
    assert!(chosen.global_minimum().is_none());

    p.methods.governing = Some(LemMethod::Bishop);
    assert!(run_analysis(&p, None).is_err(), "not a selected method");
}

#[test]
fn unassigned_regions_appear_in_the_report() {
    let mut p = ss2d_core::examples::acads_1c_project();
    p.assignments.clear();
    p.surfaces.surface_type = SurfaceType::User;
    p.surfaces.user_circle = Some(ss2d_core::FixedCircle::new(28.0, 29.0, 25.0));
    p.methods.methods = vec![LemMethod::Bishop];
    let txt = report_text(&run_analysis(&p, None).unwrap());
    assert!(txt.contains("has no material assignment"), "{txt}");
}

#[test]
fn slope_limits_apply_to_the_ground_end_behind_a_tension_crack() {
    let mut p = ss2d_core::examples::acads_1b_project();
    p.methods.methods = vec![LemMethod::Bishop];
    p.surfaces.effort = SearchEffort::Fast;
    let free = run_analysis(&p, None).unwrap();
    let slices = &free.results[&LemMethod::Bishop].slices;
    assert!(slices.crack.is_some());
    let ground = slices.ground_ends.unwrap().1;
    assert!(ground - slices.x_entry > 0.5, "the crack cuts the surface");

    // A crest range that holds the ground end but not the crack
    p.surfaces.right_range = Some([ground - 0.1, ground + 0.1]);
    let limited = run_analysis(&p, None).unwrap();
    let fos = |r: &AnalysisResults| r.results.get(&LemMethod::Bishop).map(|r| r.fos);
    let (a, b) = (
        fos(&free).unwrap(),
        fos(&limited).expect("surfaces in range"),
    );
    assert!((a - b).abs() < 0.01 * a, "{a} vs {b}");
}

#[test]
fn a_critical_surface_at_the_model_base_is_noted() {
    let mut p = acads_1a_project();
    p.methods.methods = vec![LemMethod::Bishop];
    p.surfaces.effort = SearchEffort::Fast;
    let noted = |p: &ss2d_core::Project| {
        report_text(&run_analysis(p, None).unwrap()).contains("touches the model base")
    };
    assert!(!noted(&p), "toe circle, well above the base");

    // Undrained strength: the critical circle goes as deep as the model allows
    p.materials[0].phi = 0.0;
    p.materials[0].c = 40.0;
    assert!(noted(&p));
}
