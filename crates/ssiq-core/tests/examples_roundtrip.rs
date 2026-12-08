//! Integration tests for `ssiq-core`:
//! - Lossless loading, validation, and JSON round-tripping of EVERY `.slp.json` file in `examples/`
//!   and `tests/data/` (including v1 migration, `UDG`, `HB`, and `geosynthetic` models).
//! - Exact `analysis_inputs()` equivalence between saved `examples/*.slp.json` and Rust presets.
//! - Schema v3 vs v4 automatic versioning, `_clean_display` fallback & extra-key preservation,
//!   math primitives, all material/method/interslice/support/facing/annotation variants, and patch helpers.

use std::fs;
use std::path::{Path, PathBuf};

use float_cmp as _;
use serde_json::{json, Value};
use ssiq_core::*;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

/// Check that every key/value stored in `original` (a v2/v3/v4 JSON value) is preserved
/// in `serialized` with numerically identical values (`20` == `20.0`) and no dropped fields.
fn assert_json_superset_lossless(original: &Value, serialized: &Value, path: &str) {
    match (original, serialized) {
        (Value::Null, Value::Null) => {}
        (Value::Bool(a), Value::Bool(b)) => {
            assert_eq!(a, b, "boolean mismatch at {path}");
        }
        (Value::String(a), Value::String(b)) => {
            assert_eq!(a, b, "string mismatch at {path}");
        }
        (Value::Number(a), Value::Number(b)) => {
            let fa = a.as_f64().expect("finite number a");
            let fb = b.as_f64().expect("finite number b");
            assert!(
                (fa - fb).abs() <= 1e-12 * fa.abs().max(1.0),
                "number mismatch at {path}: original={fa}, serialized={fb}"
            );
        }
        (Value::Array(arr_a), Value::Array(arr_b)) => {
            assert_eq!(
                arr_a.len(),
                arr_b.len(),
                "array length mismatch at {path}"
            );
            for (i, (va, vb)) in arr_a.iter().zip(arr_b.iter()).enumerate() {
                assert_json_superset_lossless(va, vb, &format!("{path}[{i}]"));
            }
        }
        (Value::Object(obj_a), Value::Object(obj_b)) => {
            for (k, va) in obj_a {
                let vb = obj_b
                    .get(k)
                    .unwrap_or_else(|| panic!("missing key '{k}' at {path}"));
                assert_json_superset_lossless(va, vb, &format!("{path}.{k}"));
            }
        }
        _ => panic!(
            "JSON type mismatch at {path}: original={original}, serialized={serialized}"
        ),
    }
}

/// Compare two `serde_json::Value` trees with numeric `20` == `20.0` equivalence.
fn assert_json_numerically_equal(a: &Value, b: &Value, path: &str) {
    assert_json_superset_lossless(a, b, path);
    assert_json_superset_lossless(b, a, path);
}

#[test]
fn roundtrip_every_example_json_file() {
    let examples_dir = repo_root().join("examples");
    let mut paths: Vec<PathBuf> = fs::read_dir(&examples_dir)
        .expect("read examples/ directory")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".slp.json"))
        })
        .collect();
    paths.sort();

    assert_eq!(
        paths.len(),
        10,
        "expected all 10 bundled ACADS .slp.json files in examples/"
    );

    let tmp_dir = tempfile::tempdir().expect("tempdir");

    for path in &paths {
        let name = path.file_name().unwrap().to_string_lossy();
        let raw_text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let raw_json: Value =
            serde_json::from_str(&raw_text).unwrap_or_else(|e| panic!("{name} json: {e}"));

        let project =
            Project::from_json_str(&raw_text).unwrap_or_else(|e| panic!("{name} load: {e}"));
        project
            .validate()
            .unwrap_or_else(|e| panic!("{name} validate: {e}"));

        let serialized_val = project.to_json_value().expect("to_json_value");

        // 1) Every single field and value from the original JSON file is preserved losslessly
        assert_json_superset_lossless(&raw_json, &serialized_val, &name);

        // 2) String round-trip yields an identical Project and identical JSON tree
        let pretty = project.to_json_string_pretty().expect("pretty json");
        let reloaded = Project::from_json_str(&pretty).expect("reload from pretty json");
        assert_eq!(project, reloaded, "{name}: Project struct round-trip mismatch");
        assert_eq!(
            serialized_val,
            reloaded.to_json_value().unwrap(),
            "{name}: JSON value round-trip mismatch"
        );

        // 3) Atomic disk save + load round-trip
        let out_path = tmp_dir.path().join(&*name);
        project.save(&out_path).expect("atomic save");
        let disk_loaded = Project::load(&out_path).expect("disk load");
        assert_eq!(project, disk_loaded, "{name}: disk save/load mismatch");
    }
}

#[test]
fn saved_examples_match_rust_factory_presets() {
    let root = repo_root().join("examples");
    let pairs: &[(&str, ExampleFactory)] = &[
        ("acads_1a.slp.json", acads_1a_project),
        ("acads_1b.slp.json", acads_1b_project),
        ("acads_1c.slp.json", acads_1c_project),
        ("acads_1d.slp.json", acads_1d_project),
        ("acads_2a.slp.json", acads_2a_project),
        ("acads_2b.slp.json", acads_2b_project),
        ("acads_3a.slp.json", acads_3a_project),
        ("acads_3b.slp.json", acads_3b_project),
        ("acads_4.slp.json", acads_4_project),
        ("acads_5.slp.json", acads_5_project),
    ];

    for (filename, factory) in pairs {
        let saved = Project::load(root.join(filename)).expect(filename);
        let preset = factory();
        preset.validate().expect("preset validate");
        assert_json_numerically_equal(
            &saved.analysis_inputs().unwrap(),
            &preset.analysis_inputs().unwrap(),
            filename,
        );
    }
}

#[test]
fn roundtrip_test_data_projects_and_v1_migration() {
    let data_dir = repo_root().join("tests").join("data");
    for filename in [
        "arai_tagyo_layered_circular.slp.json",
        "arai_tagyo_layered_noncircular.slp.json",
        "borges_cardoso_case2.slp.json",
        "layered_water_table.slp.json",
    ] {
        let path = data_dir.join(filename);
        let raw_text = fs::read_to_string(&path).expect(filename);
        let raw_json: Value = serde_json::from_str(&raw_text).unwrap();
        let project = Project::from_json_str(&raw_text).expect(filename);
        project.validate().expect(filename);

        let serialized_val = project.to_json_value().unwrap();
        assert_json_superset_lossless(&raw_json, &serialized_val, filename);

        let re = Project::from_json_str(&project.to_json_string_pretty().unwrap()).unwrap();
        assert_eq!(project, re, "{filename} round-trip");
    }

    // Verify Borges & Cardoso specifically loaded UDG + UD + MC + geosynthetic support
    let borges = Project::load(data_dir.join("borges_cardoso_case2.slp.json")).unwrap();
    assert_eq!(borges.materials[0].model, MaterialModel::MohrCoulomb);
    assert_eq!(borges.materials[1].model, MaterialModel::Undrained);
    assert_eq!(borges.materials[3].model, MaterialModel::UndrainedDepth);
    assert_eq!(borges.support_types[0].kind, SupportKind::Geosynthetic);
    assert_eq!(borges.support_types[0].application, ForceApplication::Passive);

    // Verify v1 legacy file converts cleanly to Slide2-style boundaries and passes validate()
    let v1 = Project::load(data_dir.join("v1_layered.slp.json")).expect("v1 migration");
    v1.validate().expect("v1 migrated project valid");
    assert_eq!(v1.external.len(), 7);
    assert_eq!(v1.material_boundaries.len(), 2);
    assert_eq!(v1.assignments.len(), 3);
    assert_eq!(v1.materials[2].model, MaterialModel::HoekBrown);
    assert!(v1.materials[0].use_sat);
    assert!(v1.water_table.is_some());
    assert_eq!(v1.methods.methods, vec![LemMethod::Bishop]);
    assert!(v1.display.show_all_surfaces);
}

#[test]
fn file_version_bumps_to_v4_only_for_bbar_staged_or_shansep_profile() {
    let mut p = acads_1a_project();
    assert_eq!(p.file_version(), 3);

    // B-bar alone without excess_load stays v3; with excess_load becomes v4
    p.materials[0].bbar = 0.5;
    assert_eq!(p.file_version(), 3);
    let fill = MaterialSpec {
        name: "Fill".to_string(),
        excess_load: true,
        ..MaterialSpec::default()
    };
    p.materials.push(fill);
    assert_eq!(p.file_version(), 4);
    assert_eq!(p.to_json_value().unwrap()["version"], json!(4));

    // SHANSEP with ocr_y_top != ocr_y_bottom becomes v4
    let mut p2 = acads_1a_project();
    p2.materials[0].model = MaterialModel::Shansep;
    p2.materials[0].ocr_y_top = 10.0;
    p2.materials[0].ocr_y_bottom = 0.0;
    p2.materials[0].ocr_bottom = 2.5;
    p2.validate().unwrap();
    assert_eq!(p2.file_version(), 4);
}

#[test]
fn all_material_models_supports_facings_patterns_loads_and_annotations_roundtrip() {
    let mut p = acads_1a_project();

    // Add every one of the 12 material models and ensure all validate & round-trip
    p.materials.clear();
    for (idx, model) in MaterialModel::ALL.into_iter().enumerate() {
        let mut m = MaterialSpec {
            name: format!("Mat_{}", model.key()),
            model,
            color: PALETTE[idx % PALETTE.len()].to_string(),
            ..MaterialSpec::default()
        };
        if model == MaterialModel::UndrainedDepth {
            m.su_y_top = 10.0;
            m.su_y_bottom = 0.0;
            m.su_top = 20.0;
            m.su_bottom = 45.0;
        }
        m.validate()
            .unwrap_or_else(|e| panic!("{}: {e}", model.key()));
        assert!(!m.parameter_text().is_empty());
        p.materials.push(m);
    }

    // All 9 LEM methods & clipped-sine interslice function
    p.methods.methods = LemMethod::ALL.to_vec();
    p.methods.interslice = IntersliceFunction::ClippedSine;
    p.methods.f_start = 0.25;
    p.methods.f_end = 0.75;

    // All 7 support kinds (checking pile orientation auto-defaulting)
    for kind in SupportKind::ALL {
        let raw = json!({
            "name": format!("Sup_{}", kind.key()),
            "kind": kind.key()
        });
        let st: SupportType = serde_json::from_value(raw).unwrap();
        if kind.is_pile() {
            assert_eq!(st.orientation, SupportOrientation::Perpendicular);
        } else {
            assert_eq!(st.orientation, SupportOrientation::Parallel);
        }
        p.support_types.push(st);
    }

    p.supports.push(SupportPlacement::new(
        Point2::new(25.0, 2.5),
        Point2::new(37.0, 0.0),
        "Sup_soil_nail",
    ));
    p.support_patterns.push(SupportPattern {
        p1: Point2::new(20.0, 0.0),
        p2: Point2::new(40.0, 10.0),
        support_type: "Sup_grouted_tieback".to_string(),
        spacing: 2.0,
        length: 12.0,
        offset: 0.5,
        angle: 15.0,
        extra: Default::default(),
    });

    let ft = FacingType::default();
    assert!((ft.capacity() - (400.0 * 0.10 + 188.0 * 500.0 / 1000.0)).abs() < 1e-9);
    assert!((ft.weight_per_m() - 2.4).abs() < 1e-9);
    p.facing_types.push(ft);
    p.facings.push(FacingPlacement {
        x1: 20.0,
        x2: 40.0,
        facing_type: "Shotcrete".to_string(),
        points: Some([Point2::new(20.0, 0.0), Point2::new(40.0, 10.0)]),
        extra: Default::default(),
    });

    p.loads.push(Load::distributed(
        Point2::new(42.0, 10.0),
        Point2::new(55.0, 10.0),
        25.0,
        35.0,
        LoadOrientation::Normal,
    ));
    p.loads
        .push(Load::line(Point2::new(45.0, 10.0), 80.0, 255.0));

    for kind in AnnotationKind::ALL {
        let pts = if kind == AnnotationKind::Text {
            vec![Point2::new(10.0, 12.0)]
        } else {
            vec![Point2::new(10.0, 12.0), Point2::new(20.0, 15.0)]
        };
        p.annotations.push(Annotation {
            kind,
            pts,
            color: "#1b2a3a".to_string(),
            width: 1.5,
            fill: Some("#f6d65a".to_string()),
            text: " Crest check ".to_string(),
            size: 11,
            bold: true,
            box_bg: true,
            extra: Default::default(),
        });
    }

    p.validate().expect("full feature project validates");
    let json_str = p.to_json_string_pretty().unwrap();
    let p_back = Project::from_json_str(&json_str).unwrap();
    assert_eq!(p, p_back);
}

#[test]
fn validation_and_display_fallback_and_patch_rules() {
    // Format and version checks
    assert!(matches!(
        Project::from_json_value(json!({"format": "other", "version": 3})),
        Err(CoreError::InvalidFormat)
    ));
    assert!(matches!(
        Project::from_json_value(json!({"format": "slipsurface-le", "version": true})),
        Err(CoreError::InvalidVersion)
    ));
    assert!(matches!(
        Project::from_json_value(json!({"format": "slipsurface-le", "version": 99})),
        Err(CoreError::NewerVersion { found: 99, .. })
    ));

    // Non-monotonic user surface rejected
    let mut p = acads_1a_project();
    p.surfaces.surface_type = SurfaceType::User;
    p.surfaces.user_surface = Some(vec![
        Point2::new(40.0, 10.0),
        Point2::new(20.0, 0.0),
        Point2::new(30.0, 2.0),
    ]);
    assert!(p.validate().is_err());

    // Undefined assigned material rejected
    let mut p2 = acads_1a_project();
    p2.assignments
        .push(MaterialAssignment::new(Point2::new(10.0, -2.0), "Missing"));
    assert!(p2.validate().is_err());

    // DisplaySettings _clean_display fallback & unknown key preservation
    let disp: DisplaySettings = serde_json::from_value(json!({
        "line_width": -3,
        "grid_spacing": 0.0,
        "show_grid": "not_a_bool",
        "future_custom_flag": 42
    }))
    .unwrap();
    assert_eq!(disp.line_width, 2);
    assert_eq!(disp.grid_spacing, 1.0);
    assert!(disp.show_grid);
    assert_eq!(disp.extra.get("future_custom_flag"), Some(&json!(42)));

    // Seismic clause Slide2 sign warning
    let mut seis = SeismicSettings {
        kh: 0.15,
        kv: 0.2,
        both_vertical: false,
        extra: Default::default(),
    };
    assert!(seis.clause().contains("Slide2") && seis.clause().contains("upward"));
    seis.both_vertical = true;
    assert!(seis.clause().contains("±0.2") && seis.clause().contains("downward"));

    // Legacy example aliases
    for (old, new_name) in LEGACY_EXAMPLE_NAMES {
        let (legacy_p, notice) = example_project(old).expect(old);
        let (curr_p, curr_notice) = example_project(new_name).expect(new_name);
        assert!(notice.unwrap().contains(new_name));
        assert!(curr_notice.is_none());
        assert_eq!(
            legacy_p.analysis_inputs().unwrap(),
            curr_p.analysis_inputs().unwrap()
        );
    }

    // Math primitives
    let (dist, nearest, t) =
        point_segment_distance(Point2::new(5.0, 3.0), Point2::new(0.0, 0.0), Point2::new(10.0, 0.0));
    assert!((dist - 3.0).abs() < 1e-12);
    assert_eq!(nearest, Point2::new(5.0, 0.0));
    assert!((t - 0.5).abs() < 1e-12);
    let hit = segment_intersection(
        Point2::new(0.0, 0.0),
        Point2::new(10.0, 10.0),
        Point2::new(0.0, 10.0),
        Point2::new(10.0, 0.0),
    )
    .unwrap();
    assert!((hit.x - 5.0).abs() < 1e-12 && (hit.y - 5.0).abs() < 1e-12);

    // Patch path rules & manifest diff
    assert!(is_managed("main.py"));
    assert!(is_managed("Cargo.toml"));
    assert!(is_managed("crates/ssiq-core/src/lib.rs"));
    assert!(is_managed("examples/acads_1a.slp.json"));
    assert!(!is_managed("../evil.rs"));
    assert!(!is_managed("target/debug/app.exe"));
    assert!(!is_managed(".git/config"));
    assert!(is_newer("2026.7.2", "2026.7.1"));
    assert!(!is_newer("2026.7.1", "2026.7.1"));
}
