use ssiq_core::{
    examples::{acads_1a_project, acads_2b_project, acads_3a_project},
    LemMethod, NoncircularShape, SearchEffort, SurfaceType,
};
use ssiq_optimizer::{
    contour_grid::legend_labels, report_text, run_analysis, FsContourGrid, OptimizerError,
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
}

#[test]
fn acads_2b_user_circle_analysis_and_cancellation() {
    let p = acads_2b_project();
    let res = run_analysis(&p, None).expect("ACADS 2b user circle");
    assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
    let (gm, gr) = res.global_minimum().expect("global minimum");
    assert!(gr.fos > 2.0 && gr.fos < 2.3, "{gm:?} fos={}", gr.fos);

    // Immediate cancellation via progress callback
    let mut cancel_cb = |_st: &ssiq_optimizer::SearchStatus| -> bool { true };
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
