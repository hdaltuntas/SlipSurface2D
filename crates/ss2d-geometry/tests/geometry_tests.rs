//! Numerical verification tests for `ss2d-geometry` against bundled `examples/*.slp.json` & `tests/data/*.slp.json` benchmarks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use float_cmp::approx_eq;
use geo::{Area, BooleanOps};
use ss2d_core::{is_strictly_increasing_x, MaterialAssignment, Point2, Project};
use ss2d_geometry::{
    boundary_geometry, brentq, build_regions, from_def, is_degenerate_mass, is_valid_polygon,
    layered_geometry, material_boundary_crossings, max_slip_depth, shoreline_crossings,
    simple_slope, slip_extent, slip_extent_default, triangulate_polygon, upper_profile,
    valid_slip_extent, vertical_column_intervals, AnySlipSurface, CircularSurface, PolylineSurface,
    SlipSurface, SlopeGeometry, SplineSurface, DEFAULT_SLIP_SCAN,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn pt(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn pts(coords: &[[f64; 2]]) -> Vec<Point2> {
    coords.iter().map(|&[x, y]| Point2::new(x, y)).collect()
}

#[test]
fn all_bundled_examples_and_test_datasets_build_clean_partitions() {
    let root = repo_root();
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("examples"))
        .expect("examples dir")
        .filter_map(|e| e.ok().map(|d| d.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".slp.json"))
        })
        .collect();
    files.sort();
    assert_eq!(files.len(), 10, "expected all 10 bundled ACADS examples");

    let data_dir = root.join("tests").join("data");
    for extra in [
        "arai_tagyo_layered_circular.slp.json",
        "arai_tagyo_layered_noncircular.slp.json",
        "borges_cardoso_case2.slp.json",
        "layered_water_table.slp.json",
        "v1_layered.slp.json",
    ] {
        files.push(data_dir.join(extra));
    }

    for path in &files {
        let label = path.file_name().unwrap().to_string_lossy();
        let project = Project::load(path).unwrap_or_else(|e| panic!("{label}: load failed: {e}"));
        let (geom, built) = SlopeGeometry::from_project_with_details(&project)
            .unwrap_or_else(|e| panic!("{label}: build_geometry failed: {e}"));

        assert!(
            built.warnings.is_empty(),
            "{label}: unexpected dangling warnings: {:?}",
            built.warnings
        );
        assert!(
            is_strictly_increasing_x(&geom.surface),
            "{label}: ground surface not strictly increasing in x"
        );
        if let Some(wt) = &geom.water_table {
            assert!(is_strictly_increasing_x(wt), "{label}: water table x order");
            assert!(
                (wt[0].x - geom.x_min()).abs() <= 1e-12
                    && (wt[wt.len() - 1].x - geom.x_max()).abs() <= 1e-12,
                "{label}: water table not extended to model x limits"
            );
        }

        let domain_area = built.domain.unsigned_area();
        let region_sum: f64 = geom.regions.iter().map(|r| r.area()).sum();
        assert!(
            (region_sum - domain_area).abs() <= 1e-7 * domain_area.max(1.0),
            "{label}: region area sum {region_sum} != domain area {domain_area}"
        );

        for (i, r) in geom.regions.iter().enumerate() {
            assert!(
                is_valid_polygon(&r.polygon),
                "{label}: region {i} ('{}') polygon invalid",
                r.material
            );
            let (verts, tris) = triangulate_polygon(&r.polygon);
            let tri_area: f64 = tris
                .iter()
                .map(|&[a, b, c]| 0.5 * (verts[b] - verts[a]).cross(verts[c] - verts[a]).abs())
                .sum();
            assert!(
                (tri_area - r.area()).abs() <= 1e-7 * r.area().max(1.0),
                "{label}: earcut triangulation area {tri_area} != region area {}",
                r.area()
            );
        }

        // Pairwise disjointness check
        for i in 0..geom.regions.len() {
            for j in (i + 1)..geom.regions.len() {
                let overlap = geom.regions[i]
                    .polygon
                    .intersection(&geom.regions[j].polygon)
                    .unsigned_area();
                assert!(
                    overlap < 1e-6,
                    "{label}: regions {i} and {j} overlap by {overlap}"
                );
            }
        }
    }
}

#[test]
fn acads_2b_talbingo_six_regions_and_exact_area() {
    let path = repo_root().join("examples").join("acads_2b.slp.json");
    let project = Project::load(path).unwrap();
    let geom = SlopeGeometry::from_project(&project).unwrap();

    assert_eq!(geom.regions.len(), 6);
    assert!(
        (geom.domain_area() - 52957.26).abs() < 1e-4,
        "got area {}",
        geom.domain_area()
    );

    for ((x, y), expected) in [
        ((100.0, 20.0), "Rockfill"),
        ((245.0, 65.0), "Transitions"),
        ((287.0, 65.0), "Core"),
        ((320.7, 65.3), "Filter"),
        ((341.0, 65.0), "Transitions"),
        ((500.0, 65.0), "Rockfill"),
    ] {
        let hits: Vec<&str> = geom
            .regions
            .iter()
            .filter(|r| r.contains(pt(x, y)))
            .map(|r| r.material.as_str())
            .collect();
        assert_eq!(hits, vec![expected], "point ({x}, {y})");
        assert_eq!(geom.material_at(pt(x, y)), Some(expected));
    }

    let mut names: Vec<&str> = geom.regions.iter().map(|r| r.material.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec![
            "Core",
            "Filter",
            "Rockfill",
            "Rockfill",
            "Transitions",
            "Transitions"
        ]
    );
}

#[test]
fn acads_3a_and_3b_weak_seam_regions_and_profiles() {
    for file in ["acads_3a.slp.json", "acads_3b.slp.json"] {
        let project = Project::load(repo_root().join("examples").join(file)).unwrap();
        let geom = SlopeGeometry::from_project(&project).unwrap();
        assert_eq!(geom.regions.len(), 3, "{file}");
        assert!((geom.domain_area() - 848.1875).abs() < 1e-6, "{file}");

        let mut areas: Vec<f64> = geom.regions.iter().map(|r| r.area()).collect();
        areas.sort_by(|a, b| a.total_cmp(b));
        assert!((areas[0] - 32.0).abs() < 1e-6, "{file}: {:?}", areas);
        assert!((areas[1] - 400.1875).abs() < 1e-6, "{file}: {:?}", areas);
        assert!((areas[2] - 416.0).abs() < 1e-6, "{file}: {:?}", areas);

        for ((x, y), expected) in [
            ((60.0, 32.0), "Soil 1"),
            ((60.0, 26.75), "Soil 2"),
            ((60.0, 23.0), "Soil 1"),
        ] {
            assert_eq!(geom.material_at(pt(x, y)), Some(expected), "{file}");
        }

        for (x, gy) in [(20.0, 27.75), (43.0, 27.75), (67.5, 40.0), (84.0, 40.0)] {
            assert!((geom.ground_y(x) - gy).abs() < 1e-9);
            assert!((geom.water_y(x).unwrap() - 26.5).abs() < 1e-9);
        }
    }
}

#[test]
fn acads_1c_concave_toe_corner_splits_three_layers_with_exact_areas() {
    let project = Project::load(repo_root().join("examples").join("acads_1c.slp.json")).unwrap();
    let geom = SlopeGeometry::from_project(&project).unwrap();
    assert_eq!(geom.regions.len(), 3);
    assert!((geom.domain_area() - 550.0).abs() < 1e-6);

    let by_mat: HashMap<&str, f64> = geom
        .regions
        .iter()
        .map(|r| (r.material.as_str(), r.area()))
        .collect();
    assert!((by_mat["Soil 1"] - 144.0).abs() < 1e-6);
    assert!((by_mat["Soil 2"] - 158.0).abs() < 1e-6);
    assert!((by_mat["Soil 3"] - 248.0).abs() < 1e-6);

    // Near-concave-vertex endpoint within snap tolerance must also snap cleanly onto (30, 25)
    let ext = pts(&[
        [20.0, 20.0],
        [70.0, 20.0],
        [70.0, 35.0],
        [50.0, 35.0],
        [30.0, 25.0],
        [20.0, 25.0],
    ]);
    let near_line = vec![pts(&[[30.02, 24.99], [50.0, 29.0], [70.0, 31.0]])];
    let built = build_regions(&ext, &near_line, &[], "S", None).unwrap();
    assert_eq!(built.regions.len(), 2);
    assert!(built.warnings.is_empty());
}

#[test]
fn acads_4_inclined_seam_and_arai_tagyo_exact_areas() {
    let p4 = Project::load(repo_root().join("examples").join("acads_4.slp.json")).unwrap();
    let g4 = SlopeGeometry::from_project(&p4).unwrap();
    assert_eq!(g4.regions.len(), 3);
    for x in [25.0, 60.0, 80.0] {
        let mid_y = 18.58 + 0.28 * (x - 20.0);
        assert_eq!(g4.material_at(pt(x, mid_y)), Some("Soil 2"));
        assert_eq!(g4.material_at(pt(x, mid_y - 1.0)), Some("Soil 1"));
        assert_eq!(g4.material_at(pt(x, mid_y + 1.0)), Some("Soil 1"));
    }

    for fname in [
        "arai_tagyo_layered_circular.slp.json",
        "arai_tagyo_layered_noncircular.slp.json",
    ] {
        let p = Project::load(repo_root().join("tests").join("data").join(fname)).unwrap();
        let g = SlopeGeometry::from_project(&p).unwrap();
        assert_eq!(g.regions.len(), 3, "{fname}");
        assert!((g.domain_area() - 2412.0).abs() < 1e-6, "{fname}");
        let by_mat: HashMap<&str, f64> = g
            .regions
            .iter()
            .map(|r| (r.material.as_str(), r.area()))
            .collect();
        assert!((by_mat["Upper Layer"] - 192.0).abs() < 1e-6);
        assert!((by_mat["Middle Layer"] - 684.0).abs() < 1e-6);
        assert!((by_mat["Lower Layer"] - 1536.0).abs() < 1e-6);
        for (x, gy) in [
            (0.0, 15.0),
            (18.0, 15.0),
            (24.0, 19.0),
            (48.0, 35.0),
            (72.0, 35.0),
            (96.0, 35.0),
        ] {
            assert!((g.ground_y(x) - gy).abs() < 1e-9);
        }
    }
}

#[test]
fn borges_cardoso_case2_and_v1_layered_geometry() {
    let data = repo_root().join("tests").join("data");
    let borges = Project::load(data.join("borges_cardoso_case2.slp.json")).unwrap();
    let gb = SlopeGeometry::from_project(&borges).unwrap();
    assert_eq!(gb.regions.len(), 5);
    for ((x, y), mat) in [
        ((20.0, 2.0), "Embankment"),
        ((20.0, -0.5), "Clay 1"),
        ((20.0, -2.0), "Clay 2"),
        ((20.0, -5.5), "Clay 3"),
        ((20.0, -12.0), "Clay 4"),
    ] {
        assert_eq!(gb.material_at(pt(x, y)), Some(mat));
    }
    assert_eq!(gb.ground_y(-25.0), 0.0);
    assert_eq!(gb.ground_y(15.0), 5.0);

    // Version 1 migration geometry vs version 3 layered_water_table
    let v1 = Project::load(data.join("v1_layered.slp.json")).unwrap();
    let v3 = Project::load(data.join("layered_water_table.slp.json")).unwrap();
    let g1 = SlopeGeometry::from_project(&v1).unwrap();
    let g3 = SlopeGeometry::from_project(&v3).unwrap();
    assert!((g1.domain_area() - g3.domain_area()).abs() < 1e-6);
    for mat in ["Fill", "Soft clay", "Weathered rock"] {
        let a1: f64 = g1
            .regions
            .iter()
            .filter(|r| r.material == mat)
            .map(|r| r.area())
            .sum();
        let a3: f64 = g3
            .regions
            .iter()
            .filter(|r| r.material == mat)
            .map(|r| r.area())
            .sum();
        assert!(
            approx_eq!(f64, a1, a3, epsilon = 1e-6),
            "{mat}: {a1} vs {a3}"
        );
    }
}

#[test]
fn interior_island_holes_concave_phantom_exclusion_and_dangling_warnings() {
    // 1. Disconnected closed lens strictly inside domain -> outer region has 1 interior hole
    let ext = pts(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]]);
    let lens = vec![pts(&[
        [6.0, 3.0],
        [14.0, 3.0],
        [14.0, 7.0],
        [6.0, 7.0],
        [6.0, 3.0],
    ])];
    let assigns = vec![
        MaterialAssignment::new(pt(2.0, 2.0), "Host"),
        MaterialAssignment::new(pt(10.0, 5.0), "Lens"),
    ];
    let built = build_regions(&ext, &lens, &assigns, "Host", None).unwrap();
    assert_eq!(built.regions.len(), 2);
    assert!(built.warnings.is_empty());
    let host = built.regions.iter().find(|r| r.material == "Host").unwrap();
    let inner = built.regions.iter().find(|r| r.material == "Lens").unwrap();
    assert_eq!(host.polygon.interiors().len(), 1);
    assert!((inner.area() - 32.0).abs() < 1e-9);
    assert!((host.area() - 168.0).abs() < 1e-9);
    assert!(host.contains(pt(2.0, 5.0)) && !host.contains(pt(10.0, 5.0)));
    assert!(inner.contains(pt(10.0, 5.0)));

    // Vertical column intervals at x = 10 through the hole must split Host into [0, 3] and [7, 10]
    let host_cols = vertical_column_intervals(&host.polygon, 10.0);
    assert_eq!(host_cols.len(), 2);
    assert!((host_cols[0].0 - 0.0).abs() < 1e-9 && (host_cols[0].1 - 3.0).abs() < 1e-9);
    assert!((host_cols[1].0 - 7.0).abs() < 1e-9 && (host_cols[1].1 - 10.0).abs() < 1e-9);

    // 2. Concave top boundary dip bridged by material line -> phantom exterior face excluded
    let concave_ext = pts(&[
        [0.0, 0.0],
        [100.0, 0.0],
        [100.0, 10.0],
        [60.0, 10.0],
        [50.0, 9.85],
        [40.0, 10.0],
        [0.0, 10.0],
    ]);
    let bridge = vec![pts(&[[35.0, 10.0], [65.0, 10.0]])];
    let cb = build_regions(&concave_ext, &bridge, &[], "Soil 1", None).unwrap();
    let total: f64 = cb.regions.iter().map(|r| r.area()).sum();
    assert!((cb.domain.unsigned_area() - 998.5).abs() < 1e-6);
    assert!((total - 998.5).abs() < 1e-6);

    // 3. Dangling boundary detection
    let slope_ext = pts(&[
        [0.0, -10.0],
        [60.0, -10.0],
        [60.0, 10.0],
        [40.0, 10.0],
        [20.0, 0.0],
        [0.0, 0.0],
    ]);
    for (lines, expected_regions, expect_loose) in [
        (vec![pts(&[[0.05, -4.0], [59.9, -4.0]])], 2usize, false),
        (vec![pts(&[[-1.0, -4.0], [61.0, -4.0]])], 2usize, false),
        (
            vec![
                pts(&[[0.0, -4.0], [60.0, -4.0]]),
                pts(&[[30.0, -4.0], [30.0, -10.0]]),
            ],
            3usize,
            false,
        ),
        (vec![pts(&[[2.0, -4.0], [58.0, -4.0]])], 1usize, true),
        (vec![pts(&[[0.0, -4.0], [30.0, -4.0]])], 1usize, true),
    ] {
        let g = boundary_geometry(&slope_ext, &lines, &[], "Soil 1", None, "Model").unwrap();
        assert_eq!(g.regions.len(), expected_regions);
        assert_eq!(!g.warnings.is_empty(), expect_loose);
        if expect_loose {
            assert!(g.warnings[0].contains("Material boundary 1 does not divide a region"));
        }
    }
}

#[test]
fn unsupported_vertical_faces_overhangs_and_layered_dipping_base() {
    for bad_ext in [
        pts(&[
            [0.0, -10.0],
            [40.0, -10.0],
            [40.0, 10.0],
            [20.0, 10.0],
            [20.0, 0.0],
            [0.0, 0.0],
        ]),
        pts(&[
            [0.0, -10.0],
            [40.0, -10.0],
            [40.0, 0.0],
            [20.0, 0.0],
            [20.0, 10.0],
            [0.0, 10.0],
        ]),
        pts(&[
            [0.0, -10.0],
            [40.0, -10.0],
            [40.0, 10.0],
            [15.0, 10.0],
            [20.0, 0.0],
            [0.0, 0.0],
        ]),
    ] {
        let err = boundary_geometry(&bad_ext, &[], &[], "Soil 1", None, "Bad")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("Vertical slope faces and overhangs"),
            "unexpected error: {err}"
        );
    }

    // Self-intersecting bowtie external boundary rejected
    let bowtie = pts(&[[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]]);
    assert!(build_regions(&bowtie, &[], &[], "Soil 1", None).is_err());

    // `upper_profile` on valid 2H:1V slope
    let built = build_regions(
        &pts(&[
            [0.0, -5.0],
            [40.0, -5.0],
            [40.0, 10.0],
            [25.0, 10.0],
            [10.0, 0.0],
            [0.0, 0.0],
        ]),
        &[],
        &[],
        "Soil",
        None,
    )
    .unwrap();
    let prof = upper_profile(&built.domain).unwrap();
    assert_eq!(
        prof,
        pts(&[[0.0, 0.0], [10.0, 0.0], [25.0, 10.0], [40.0, 10.0]])
    );

    // `layered_geometry` with dipping layer extending below `bottom - 1 m`
    let lg = layered_geometry(
        &pts(&[[0.0, 0.0], [20.0, 0.0], [40.0, 10.0], [60.0, 10.0]]),
        -5.0,
        &[
            ("Top".to_string(), None),
            (
                "Dipping".to_string(),
                Some(pts(&[[0.0, -20.0], [60.0, 5.0]])),
            ),
        ],
        Some(&pts(&[[5.0, 0.0], [55.0, 4.0]])),
        "Layered",
    )
    .unwrap();
    let dip_area: f64 = lg
        .regions
        .iter()
        .filter(|r| r.material == "Dipping")
        .map(|r| r.area())
        .sum();
    assert!((dip_area - 120.0).abs() < 1e-6);
    assert_eq!(lg.water_y(0.0), Some(0.0));
    assert_eq!(lg.water_y(60.0), Some(4.0));
}

#[test]
fn surfaces_evaluations_derivatives_and_def_conversions() {
    // CircularSurface
    let circ = CircularSurface::new(20.0, 28.0, 28.0).unwrap();
    assert_eq!(circ.x_range(), (-8.0, 48.0));
    assert!((circ.y(20.0) - 0.0).abs() < 1e-12);
    assert!(circ.y(-8.001).is_nan() && circ.y(48.001).is_nan());
    assert!((circ.exact_sin_alpha(34.0).unwrap() - 0.5).abs() < 1e-12);
    let h = 1e-6;
    let fd_circ = (circ.y(30.0 + h) - circ.y(30.0 - h)) / (2.0 * h);
    assert!((circ.dy_dx(30.0) - fd_circ).abs() < 1e-7);

    // PolylineSurface
    let poly = PolylineSurface::new(pts(&[[18.0, 0.0], [28.0, -3.0], [45.0, 10.0]])).unwrap();
    assert!(poly.y(17.999).is_nan() && poly.y(45.001).is_nan());
    assert!((poly.y(23.0) - (-1.5)).abs() < 1e-12);
    let sampled = poly.points(18.0, 45.0, 5);
    assert!(sampled.iter().any(|p| (p.x - 28.0).abs() < 1e-12));
    assert!((poly.dy_dx(23.0) - (-0.3)).abs() < 1e-12);

    // SplineSurface
    let sp = SplineSurface::cubic(20.0, 45.0, vec![0.0, -3.0, -4.0, 2.0, 10.0]).unwrap();
    assert!((sp.y(20.0) - 0.0).abs() < 1e-12);
    assert!((sp.y(45.0) - 10.0).abs() < 1e-12);
    assert!(sp.y(19.0).is_nan() && sp.y(46.0).is_nan());
    let cp = sp.control_points();
    assert_eq!(cp.len(), 5);
    assert!((cp[0].x - 20.0).abs() < 1e-12 && (cp[4].x - 45.0).abs() < 1e-12);
    let min_ctrl_y = cp.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    for i in 0..200 {
        let x = 20.0 + (i as f64 / 199.0) * 25.0;
        assert!(sp.y(x) >= min_ctrl_y - 1e-9);
    }
    for x in [22.5, 30.0, 32.5, 41.0] {
        let fd = (sp.y(x + h) - sp.y(x - h)) / (2.0 * h);
        assert!(
            (sp.dy_dx(x) - fd).abs() < 1e-6,
            "spline dy_dx mismatch at {x}: {} vs {fd}",
            sp.dy_dx(x)
        );
    }

    // `SlipSurfaceDef` round-trip via `from_def` and `AnySlipSurface`
    for s in [
        AnySlipSurface::Circular(circ),
        AnySlipSurface::Polyline(poly),
        AnySlipSurface::Spline(sp),
    ] {
        let def = s.to_def();
        let boxed = from_def(&def).unwrap();
        let unboxed = AnySlipSurface::from_def(&def).unwrap();
        assert!((boxed.y(25.0) - s.y(25.0)).abs() < 1e-12);
        assert!((unboxed.y(25.0) - s.y(25.0)).abs() < 1e-12);
    }
}

#[test]
fn slip_extent_accuracy_rejections_borges_tangent_and_crossings() {
    let g = simple_slope(10.0, 2.0, 20.0, 20.0, 20.0, 5.0, "Soil 1").unwrap();

    // Exact toe circle
    let toe_circ = CircularSurface::new(20.0, 28.0, 28.0).unwrap();
    let ext = slip_extent_default(&g, &toe_circ).unwrap();
    let expected_xr = 20.0 + (28.0_f64 * 28.0 - 18.0 * 18.0).sqrt();
    assert!((ext.x_exit - 20.0).abs() < 1e-6);
    assert!((ext.x_entry - expected_xr).abs() < 1e-6);

    // Boundary runoff & above-ground circles rejected
    assert!(slip_extent_default(&g, &CircularSurface::new(30.0, 30.0, 50.0).unwrap()).is_none());
    assert!(slip_extent_default(&g, &CircularSurface::new(30.0, 40.0, 5.0).unwrap()).is_none());
    // Strictly tangent circle on flat bench
    assert!(slip_extent_default(&g, &CircularSurface::new(10.0, 12.0, 12.0).unwrap()).is_none());

    // Non-circular polyline & spline whose endpoints sit directly on the ground profile
    let poly_on_ground =
        PolylineSurface::new(pts(&[[20.0, 0.0], [32.0, -3.0], [45.0, 10.0]])).unwrap();
    let p_ext = slip_extent_default(&g, &poly_on_ground).unwrap();
    assert!((p_ext.x_exit - 20.0).abs() < 1e-6 && (p_ext.x_entry - 45.0).abs() < 1e-6);

    let sp_on_ground = SplineSurface::cubic(20.0, 45.0, vec![0.0, -2.5, -3.5, 2.0, 10.0]).unwrap();
    let s_ext = slip_extent_default(&g, &sp_on_ground).unwrap();
    assert!((s_ext.x_exit - 20.0).abs() < 1e-6 && (s_ext.x_entry - 45.0).abs() < 1e-6);

    // Multi-lobe surface crossing ground 4 times -> selects largest-area lobe `[20, 45]`
    let two_lobes = PolylineSurface::new(pts(&[
        [5.0, 0.0],
        [8.0, -0.4],
        [11.0, 0.0],
        [15.0, 1.0],
        [20.0, 0.0],
        [32.0, -4.0],
        [45.0, 10.0],
    ]))
    .unwrap();
    let ml_ext = slip_extent_default(&g, &two_lobes).unwrap();
    assert!((ml_ext.x_exit - 20.0).abs() < 1e-5 && (ml_ext.x_entry - 45.0).abs() < 1e-5);

    // Borges Case 2 degenerate ground-hugging tangent circle
    let borges = Project::load(
        repo_root()
            .join("tests")
            .join("data")
            .join("borges_cardoso_case2.slp.json"),
    )
    .unwrap();
    let gb = SlopeGeometry::from_project(&borges).unwrap();
    let tangent =
        CircularSurface::new(-4.743952680906288, 13.35576298052306, 13.355763023175369).unwrap();
    if let Some(raw_ext) = slip_extent(&gb, &tangent, DEFAULT_SLIP_SCAN) {
        let depth = max_slip_depth(&gb, &tangent, raw_ext, 400);
        assert!(
            is_degenerate_mass(&gb, depth),
            "expected degenerate mass, got depth {depth}"
        );
    }
    assert!(
        valid_slip_extent(&gb, &tangent, DEFAULT_SLIP_SCAN, 0.0).is_none(),
        "Borges tangent circle must be rejected even at min_depth = 0"
    );
    let deep = CircularSurface::new(5.0, 10.0, 15.0).unwrap();
    assert!(valid_slip_extent(&gb, &deep, DEFAULT_SLIP_SCAN, 1.0).is_some());

    // Shoreline crossing on partially submerged 2H:1V face
    let mut g_pond = g.clone();
    g_pond.water_table = Some(pts(&[[0.0, 5.0], [60.0, 5.0]]));
    assert!(g_pond.has_ponded_water());
    let shore = shoreline_crossings(&g_pond);
    assert_eq!(shore.len(), 1);
    assert!((shore[0] - 30.0).abs() < 1e-12);

    // Material boundary crossings on ACADS 3(b) prescribed polyline
    let p3b = Project::load(repo_root().join("examples").join("acads_3b.slp.json")).unwrap();
    let g3b = SlopeGeometry::from_project(&p3b).unwrap();
    let s3b = PolylineSurface::new(p3b.surfaces.user_surface.unwrap()).unwrap();
    let ext3b = slip_extent_default(&g3b, &s3b).unwrap();
    assert!((ext3b.x_exit - 41.85).abs() < 0.05 && (ext3b.x_entry - 73.31).abs() < 0.05);
    let m_cross = material_boundary_crossings(&g3b, &s3b, ext3b.x_exit, ext3b.x_entry, 128);
    assert!(
        m_cross.len() >= 2,
        "expected weak seam crossings, got {m_cross:?}"
    );

    // `extend_user_polyline` near left model boundary
    let extended = g.extend_user_polyline(&pts(&[[0.05, -0.02], [1.0, -3.0], [45.0, 10.0]]));
    assert!(extended[0].x >= g.x_min() - 1e-12);
    assert!(extended[0].y > g.ground_y(extended[0].x));

    // `brentq` precision sanity check
    let root = brentq(|x| x * x - 2.0, 0.0, 2.0, 1e-14, 4.0 * f64::EPSILON, 100).unwrap();
    assert!((root - std::f64::consts::SQRT_2).abs() < 1e-13);
}

#[test]
fn regions_without_an_assignment_are_reported() {
    let mut p = ss2d_core::examples::acads_1c_project();
    let complete = SlopeGeometry::from_project(&p).unwrap();
    assert!(complete.warnings.is_empty(), "{:?}", complete.warnings);

    p.assignments.clear();
    let geom = SlopeGeometry::from_project(&p).unwrap();
    let (detailed, _) = SlopeGeometry::from_project_with_details(&p).unwrap();
    assert_eq!(geom.warnings.len(), geom.regions.len());
    assert_eq!(geom.warnings, detailed.warnings);
    assert!(geom.warnings[0].contains(&p.materials[0].name));

    // With one material there is nothing to assign
    p.materials.truncate(1);
    assert!(SlopeGeometry::from_project(&p).unwrap().warnings.is_empty());
}

#[test]
fn boundary_ends_in_a_large_model_are_snapped_over_a_small_gap_only() {
    let pts = |v: &[[f64; 2]]| v.iter().map(|&p| Point2::from(p)).collect::<Vec<_>>();
    let external = pts(&[[0.0, 0.0], [500.0, 0.0], [500.0, 100.0], [0.0, 100.0]]);
    let build = |gap: f64| {
        let line = pts(&[[0.0, 50.0], [500.0 - gap, 50.0]]);
        build_regions(&external, &[line], &[], "Soil", None).unwrap()
    };
    let near = build(0.05);
    assert_eq!(near.regions.len(), 2);
    assert!(near.warnings.is_empty(), "{:?}", near.warnings);

    let far = build(0.8);
    assert_eq!(far.regions.len(), 1);
    assert_eq!(far.warnings.len(), 1);
}
