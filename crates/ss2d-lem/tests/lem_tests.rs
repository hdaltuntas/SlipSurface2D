use ss2d_core::{
    examples::{
        acads_1a_project, acads_1b_project, acads_1c_project, acads_1d_project, acads_2b_project,
    },
    FailureDirection, LemMethod, Load, LoadOrientation, Point2, SupportKind, SupportPlacement,
    SupportType,
};
use ss2d_geometry::{CircularSurface, PolylineSurface, SlopeGeometry};
use ss2d_lem::{analyze_surface, SliceOptions, SolverOptions};
use ss2d_materials::build_materials;

#[test]
fn acads_1a_all_nine_lem_methods_converge_and_match_benchmarks() {
    let p = acads_1a_project();
    let geom = SlopeGeometry::from_project(&p).expect("geometry");
    let mats = build_materials(&p).expect("materials");
    let sopts = SliceOptions::from_project(&p, &geom).expect("slice opts");
    let solver = SolverOptions::from_project(&p);

    // Classic ACADS 1(a) near-critical circle
    let circ = CircularSurface::new(28.0, 29.0, 25.0).unwrap();

    let all_methods = [
        LemMethod::Ordinary,
        LemMethod::Bishop,
        LemMethod::JanbuSimplified,
        LemMethod::JanbuCorrected,
        LemMethod::Spencer,
        LemMethod::Gle,
        LemMethod::Corps1,
        LemMethod::Corps2,
        LemMethod::LoweKarafiath,
    ];

    let mut fos_map = std::collections::HashMap::new();
    for m in all_methods {
        let (res, slices) = analyze_surface(&geom, &circ, &mats, m, &sopts, &solver);
        assert!(res.ok(), "method {m:?} failed to converge: {}", res.message);
        assert!(slices.is_some());
        assert!(res.fos > 0.8 && res.fos < 1.3, "{m:?} fos={}", res.fos);
        fos_map.insert(m, res.fos);
    }

    assert!(
        fos_map[&LemMethod::Ordinary] < fos_map[&LemMethod::Bishop],
        "Ordinary should be more conservative than Bishop"
    );
    assert!(
        fos_map[&LemMethod::JanbuSimplified] < fos_map[&LemMethod::JanbuCorrected],
        "Janbu Corrected should exceed Janbu Simplified"
    );
    assert!(
        (fos_map[&LemMethod::Bishop] - fos_map[&LemMethod::Spencer]).abs() < 0.03,
        "Bishop ({}) and Spencer ({}) should closely agree on homogeneous circle",
        fos_map[&LemMethod::Bishop],
        fos_map[&LemMethod::Spencer]
    );
    assert!(
        (fos_map[&LemMethod::Spencer] - fos_map[&LemMethod::Gle]).abs() < 0.03,
        "Spencer ({}) and GLE ({}) should closely agree",
        fos_map[&LemMethod::Spencer],
        fos_map[&LemMethod::Gle]
    );
}

#[test]
fn acads_2b_talbingo_specified_circle_matches_referee() {
    let p = acads_2b_project();
    let geom = SlopeGeometry::from_project(&p).expect("geometry");
    let mats = build_materials(&p).expect("materials");
    let sopts = SliceOptions::from_project(&p, &geom).expect("slice opts");
    let solver = SolverOptions::from_project(&p);

    let uc = p.surfaces.user_circle.expect("user circle");
    let circ = CircularSurface::new(uc.xc, uc.yc, uc.r).unwrap();

    for m in [LemMethod::Bishop, LemMethod::Spencer, LemMethod::Gle] {
        let (res, slices) = analyze_surface(&geom, &circ, &mats, m, &sopts, &solver);
        assert!(res.ok(), "Talbingo 2(b) {m:?} failed: {}", res.message);
        let s = slices.unwrap();
        assert!(s.b.len() >= 45);
        assert!(
            (res.fos - 2.25).abs() < 0.08,
            "Talbingo 2(b) {m:?} expected ~2.21-2.29, got {}",
            res.fos
        );
    }
}

#[test]
fn acads_1b_water_table_and_tension_crack_active() {
    let p = acads_1b_project();
    let geom = SlopeGeometry::from_project(&p).expect("geometry");
    let mats = build_materials(&p).expect("materials");
    let sopts = SliceOptions::from_project(&p, &geom).expect("slice opts");
    let solver = SolverOptions::from_project(&p);

    let circ = CircularSurface::new(28.0, 20.0, 22.0).unwrap();
    let (res, slices) = analyze_surface(&geom, &circ, &mats, LemMethod::Spencer, &sopts, &solver);
    assert!(res.ok(), "ACADS 1(c) Spencer failed: {}", res.message);
    let s = slices.unwrap();
    assert!(
        s.crack.is_some(),
        "expected tension crack to intersect trial circle in ACADS 1(c)"
    );
    assert!(
        s.crack.as_ref().unwrap().pw > 0.0,
        "expected positive crack water thrust in ACADS 1(c)"
    );
}

#[test]
fn acads_1d_seismic_reduces_fos_compared_to_static_1b() {
    let p_static = acads_1c_project();
    let p_seis = acads_1d_project();
    let geom = SlopeGeometry::from_project(&p_static).expect("geometry");
    let mats = build_materials(&p_static).expect("materials");
    let circ = CircularSurface::new(38.0, 48.0, 24.0).unwrap();

    let (r_stat, _) = analyze_surface(
        &geom,
        &circ,
        &mats,
        LemMethod::Bishop,
        &SliceOptions::from_project(&p_static, &geom).unwrap(),
        &SolverOptions::from_project(&p_static),
    );
    let (r_seis, _) = analyze_surface(
        &geom,
        &circ,
        &mats,
        LemMethod::Bishop,
        &SliceOptions::from_project(&p_seis, &geom).unwrap(),
        &SolverOptions::from_project(&p_seis),
    );
    assert!(r_stat.ok() && r_seis.ok());
    assert!(
        r_seis.fos < r_stat.fos * 0.85,
        "seismic FS ({}) should be significantly below static FS ({})",
        r_seis.fos,
        r_stat.fos
    );
}

#[test]
fn loads_and_supports_affect_fos_with_correct_sign() {
    let base = acads_1a_project();
    let geom = SlopeGeometry::from_project(&base).expect("geometry");
    let mats = build_materials(&base).expect("materials");
    let circ = CircularSurface::new(28.0, 29.0, 25.0).unwrap();
    let solver = SolverOptions::from_project(&base);

    let (r_base, _) = analyze_surface(
        &geom,
        &circ,
        &mats,
        LemMethod::Spencer,
        &SliceOptions::from_project(&base, &geom).unwrap(),
        &solver,
    );
    assert!(r_base.ok());

    // Crest surcharge should reduce FS
    let mut loaded = base.clone();
    loaded.loads.push(Load::distributed(
        Point2::new(40.0, 20.0),
        Point2::new(50.0, 20.0),
        50.0,
        50.0,
        LoadOrientation::Vertical,
    ));
    let (r_loaded, _) = analyze_surface(
        &geom,
        &circ,
        &mats,
        LemMethod::Spencer,
        &SliceOptions::from_project(&loaded, &geom).unwrap(),
        &solver,
    );
    assert!(r_loaded.ok());
    assert!(
        r_loaded.fos < r_base.fos,
        "crest surcharge ({}) should reduce FS below baseline ({})",
        r_loaded.fos,
        r_base.fos
    );

    // Soil nails crossing the slip surface should increase FS
    let mut supported = base.clone();
    supported.support_types.push(SupportType {
        name: "Nail".to_string(),
        kind: SupportKind::SoilNail,
        spacing: 2.0,
        tensile: 250.0,
        plate: 200.0,
        bond_strength: 60.0,
        ..SupportType::default()
    });
    supported.supports.push(SupportPlacement::new(
        Point2::new(30.0, 15.0),
        Point2::new(48.0, 2.0),
        "Nail",
    ));
    let (r_supp, s_supp) = analyze_surface(
        &geom,
        &circ,
        &mats,
        LemMethod::Spencer,
        &SliceOptions::from_project(&supported, &geom).unwrap(),
        &solver,
    );
    assert!(r_supp.ok());
    let s = s_supp.unwrap();
    assert!(
        !s.support_forces.is_empty(),
        "expected nail to intersect slip surface"
    );
    assert!(
        r_supp.fos > r_base.fos,
        "soil nail ({}) should increase FS above baseline ({})",
        r_supp.fos,
        r_base.fos
    );

    // Non-circular polyline slip surface works with Spencer & GLE
    let poly = PolylineSurface::new(vec![
        Point2::new(15.0, 10.0),
        Point2::new(26.0, 6.0),
        Point2::new(40.0, 9.0),
        Point2::new(48.0, 20.0),
    ])
    .unwrap();
    let (r_poly, _) = analyze_surface(
        &geom,
        &poly,
        &mats,
        LemMethod::Gle,
        &SliceOptions::from_project(&base, &geom).unwrap(),
        &solver,
    );
    assert!(r_poly.ok(), "GLE polyline failed: {}", r_poly.message);
}

/// FS of a fixed circle, or of a fixed polyline, in the ACADS 1(a) slope (crest 10 m, toe 0 m,
/// c = 10 kPa).
fn submerged_fos(m: LemMethod, circular: bool, water_level: Option<f64>, mirrored: bool) -> f64 {
    let mut p = acads_1a_project();
    p.materials[0].c = 10.0;
    let mut xc = 27.0;
    if let Some(wl) = water_level {
        p.water_table = Some(vec![Point2::new(0.0, wl), Point2::new(60.0, wl)]);
    } else {
        // Equivalent dry slope with the buoyant unit weight
        p.materials[0].gamma -= p.groundwater.gamma_w;
        p.materials[0].gamma_sat -= p.groundwater.gamma_w;
    }
    if mirrored {
        p.external = p
            .external
            .iter()
            .rev()
            .map(|q| Point2::new(60.0 - q.x, q.y))
            .collect();
        p.general.failure_direction = FailureDirection::LeftToRight;
        xc = 60.0 - xc;
    }
    let geom = SlopeGeometry::from_project(&p).unwrap();
    let mats = build_materials(&p).unwrap();
    let sopts = SliceOptions::from_project(&p, &geom).unwrap();
    let solver = SolverOptions {
        tol: 1e-8,
        ..SolverOptions::from_project(&p)
    };
    let res = if circular {
        let surf = CircularSurface::new(xc, 24.0, 24.8).unwrap();
        analyze_surface(&geom, &surf, &mats, m, &sopts, &solver).0
    } else {
        let mut pts: Vec<Point2> = [
            [17.0, 0.0],
            [22.0, -1.5],
            [32.0, 0.5],
            [40.0, 5.0],
            [44.0, 10.0],
        ]
        .map(Point2::from)
        .to_vec();
        if mirrored {
            pts = pts
                .iter()
                .rev()
                .map(|q| Point2::new(60.0 - q.x, q.y))
                .collect();
        }
        let surf = PolylineSurface::new(pts).unwrap();
        analyze_surface(&geom, &surf, &mats, m, &sopts, &solver).0
    };
    assert!(res.ok(), "{m:?} at {water_level:?}: {}", res.message);
    res.fos
}

/// Water above a fully submerged slope adds no driving or resisting force, so the FS must equal
/// that of the dry slope with buoyant unit weight at any water depth.
#[test]
fn submerged_slope_matches_buoyant_weight_at_any_water_depth() {
    for m in LemMethod::ALL {
        for circular in [true, false] {
            if !circular && m.requires_circular_surface() {
                continue;
            }
            let buoyant = submerged_fos(m, circular, None, false);
            for wl in [10.0, 12.0, 15.0, 20.0, 40.0] {
                for mirrored in [false, true] {
                    let fos = submerged_fos(m, circular, Some(wl), mirrored);
                    assert!(
                        (fos - buoyant).abs() < 0.01 * buoyant,
                        "{m:?}, circular {circular}, water level {wl}, mirrored {mirrored}: \
                         {fos}, buoyant {buoyant}"
                    );
                }
            }
        }
    }
}
