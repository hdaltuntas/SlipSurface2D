//! Comprehensive verification tests for `ssiq-exchange`:
//! 1. DXF export & import (`dxf_io.rs`)
//! 2. Sandboxed Rhai scripting engine (`scripting.rs`)
//! 3. Ed25519 signed release manifest & atomic `.zip` delta updater (`patch.rs`)

use std::fs::{self, File};
use std::io::{Cursor, Write};

use dxf::entities::{
    Arc as DxfArc, Circle as DxfCircle, Entity, EntityType, Line as DxfLine, LwPolyline,
    MText as DxfMText, ModelPoint, Spline as DxfSpline, Text as DxfText,
};
use dxf::enums::{AcadVersion, Units};
use dxf::{Drawing, LwPolylineVertex, Point as DxfPoint};
use float_cmp::approx_eq;
use indexmap::IndexMap;
use ssiq_core::{
    acads_1a_project, empty_project, Annotation, AnnotationKind, FailureDirection, FixedCircle,
    Load, LoadOrientation, Manifest, MaterialModel, Point2, SupportPlacement, SupportType,
    SurfaceType, EXAMPLES,
};
use ssiq_exchange::{
    apply_update_archive, apply_update_archive_with_sig, build_local_manifest,
    build_signed_update_zip, canonical_manifest_bytes, export_dxf, git_blob_sha_bytes, import_dxf,
    local_hash, plan_update, public_key_from_seed, run_rhai_script, sample_rhai_scripts,
    sha256_bytes, sign_manifest, sign_manifest_struct, validate_manifest_paths, verify_ed25519,
    verify_manifest, verify_manifest_struct, write_manifest, ExchangeError, ScriptMode,
    MAX_DXF_BYTES, MAX_DXF_ENTITIES,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn assert_points_close(actual: &[Point2], expected: &[Point2], tol: f64) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "point count mismatch: actual={} expected={}",
        actual.len(),
        expected.len()
    );
    for (i, (a, e)) in actual.iter().zip(expected.iter()).enumerate() {
        assert!(
            (a.x - e.x).abs() <= tol && (a.y - e.y).abs() <= tol,
            "point {i} mismatch: actual={a:?} expected={e:?} (tol={tol})"
        );
    }
}

// ============================================================================
// 1. DXF Export & Import Verification Tests
// ============================================================================

#[test]
fn dxf_export_rejects_empty_geometry() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("empty.dxf");
    let err = export_dxf(&empty_project(), &out).unwrap_err();
    assert!(
        err.to_string().contains("Draw an external boundary first."),
        "unexpected error: {err}"
    );
    assert!(!out.exists());
}

#[test]
fn dxf_round_trip_all_10_acads_presets() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(EXAMPLES.len(), 10);

    for (idx, (name, factory)) in EXAMPLES.iter().enumerate() {
        let orig = factory();
        orig.validate().unwrap();

        let dxf_path = tmp.path().join(format!("preset_{idx}.dxf"));
        export_dxf(&orig, &dxf_path).unwrap_or_else(|e| panic!("export failed for {name}: {e}"));
        assert!(dxf_path.is_file());

        let (imported, warnings) = import_dxf(&dxf_path)
            .unwrap_or_else(|e| panic!("import failed for {name}: {e}"));

        // External boundary & material boundaries
        assert_points_close(&imported.external, &orig.external, 1e-6);
        assert_eq!(
            imported.material_boundaries.len(),
            orig.material_boundaries.len(),
            "material_boundaries len mismatch for {name}"
        );
        for (mb_a, mb_e) in imported
            .material_boundaries
            .iter()
            .zip(orig.material_boundaries.iter())
        {
            assert_points_close(mb_a, mb_e, 1e-6);
        }

        // Material assignments
        assert_eq!(
            imported.assignments.len(),
            orig.assignments.len(),
            "assignments len mismatch for {name}"
        );
        for (a, e) in imported.assignments.iter().zip(orig.assignments.iter()) {
            assert_eq!(a.material, e.material);
            assert!(a.point.distance_to(e.point) <= 1e-6);
        }

        // Water table & tension crack
        match (&imported.water_table, &orig.water_table) {
            (Some(wa), Some(we)) => assert_points_close(wa, we, 1e-6),
            (None, None) => {}
            other => panic!("water_table mismatch for {name}: {other:?}"),
        }
        match (&imported.tension_crack, &orig.tension_crack) {
            (Some(ca), Some(ce)) => assert_points_close(ca, ce, 1e-6),
            (None, None) => {}
            other => panic!("tension_crack mismatch for {name}: {other:?}"),
        }

        // User fixed circle (ACADS 2b) & user polyline surface (ACADS 3b)
        match (imported.surfaces.user_circle, orig.surfaces.user_circle) {
            (Some(ca), Some(ce)) => {
                assert_eq!(imported.surfaces.surface_type, SurfaceType::User);
                assert!((ca.xc - ce.xc).abs() <= 1e-6);
                assert!((ca.yc - ce.yc).abs() <= 1e-6);
                assert!((ca.r - ce.r).abs() <= 1e-6);
            }
            (None, None) => {}
            other => panic!("user_circle mismatch for {name}: {other:?}"),
        }
        match (&imported.surfaces.user_surface, &orig.surfaces.user_surface) {
            (Some(sa), Some(se)) => {
                assert_eq!(imported.surfaces.surface_type, SurfaceType::User);
                assert_points_close(sa, se, 1e-6);
            }
            (None, None) => {}
            other => panic!("user_surface mismatch for {name}: {other:?}"),
        }

        // Slip surface search x-limits (ACADS 2a)
        match (imported.surfaces.left_range, orig.surfaces.left_range) {
            (Some([a0, a1]), Some([e0, e1])) => {
                assert!((a0 - e0).abs() <= 1e-6 && (a1 - e1).abs() <= 1e-6);
            }
            (None, None) => {}
            other => panic!("left_range mismatch for {name}: {other:?}"),
        }
        match (imported.surfaces.right_range, orig.surfaces.right_range) {
            (Some([a0, a1]), Some([e0, e1])) => {
                assert!((a0 - e0).abs() <= 1e-6 && (a1 - e1).abs() <= 1e-6);
            }
            (None, None) => {}
            other => panic!("right_range mismatch for {name}: {other:?}"),
        }

        // Imported project must pass full engineering validation
        imported
            .validate()
            .unwrap_or_else(|e| panic!("re-imported preset {name} failed validate(): {e}"));
        assert!(warnings
            .iter()
            .any(|w| w.contains("DXF transfers geometry only.")));
    }
}

#[test]
fn dxf_export_and_import_supports_loads_annotations_and_reference_warnings() {
    let tmp = tempfile::tempdir().unwrap();
    let mut proj = acads_1a_project();
    proj.support_types.push(SupportType::default());
    proj.supports.push(SupportPlacement::new(
        Point2::new(25.0, 2.5),
        Point2::new(37.0, 0.5),
        "Anchor 1",
    ));
    proj.loads.push(Load::distributed(
        Point2::new(42.0, 10.0),
        Point2::new(55.0, 10.0),
        25.0,
        25.0,
        LoadOrientation::Vertical,
    ));
    proj.loads
        .push(Load::line(Point2::new(58.0, 10.0), 40.0, 270.0));
    proj.annotations.push(Annotation {
        kind: AnnotationKind::Text,
        pts: vec![Point2::new(45.0, 12.0)],
        color: "#c0392b".to_string(),
        width: 1.5,
        fill: None,
        text: "Crest Berm".to_string(),
        size: 12,
        bold: false,
        box_bg: true,
        extra: Default::default(),
    });
    proj.annotations.push(Annotation {
        kind: AnnotationKind::Rect,
        pts: vec![Point2::new(5.0, 1.0), Point2::new(15.0, 4.0)],
        color: "#c0392b".to_string(),
        width: 1.5,
        fill: None,
        text: String::new(),
        size: 10,
        bold: false,
        box_bg: true,
        extra: Default::default(),
    });

    let path = tmp.path().join("annotated.dxf");
    export_dxf(&proj, &path).unwrap();
    let (imported, warnings) = import_dxf(&path).unwrap();

    assert_eq!(imported.annotations.len(), 2);
    assert!(imported
        .annotations
        .iter()
        .any(|a| a.kind == AnnotationKind::Text && a.text == "Crest Berm"));
    assert!(imported
        .annotations
        .iter()
        .any(|a| a.kind == AnnotationKind::Rect));
    assert!(warnings
        .iter()
        .any(|w| w.contains("SS_SUPPORT") && w.contains("SS_LOADS")));
}

#[test]
fn dxf_import_line_chaining_arc_circle_spline_bulge_text_and_mtext() {
    let tmp = tempfile::tempdir().unwrap();
    let mut drawing = Drawing::new();
    drawing.header.version = AcadVersion::R2010;
    drawing.header.default_drawing_units = Units::Meters;

    // 1) External boundary drawn as 6 separate LINE segments (with mixed segment orientations)
    let ext_pts = [
        (0.0, -5.0),
        (60.0, -5.0),
        (60.0, 10.0),
        (40.0, 10.0),
        (20.0, 0.0),
        (0.0, 0.0),
    ];
    for i in 0..ext_pts.len() {
        let a = ext_pts[i];
        let b = ext_pts[(i + 1) % ext_pts.len()];
        // Reverse odd segments to test bidirectional head/tail LINE chaining
        let (p1, p2) = if i % 2 == 1 { (b, a) } else { (a, b) };
        let mut ent = Entity::new(EntityType::Line(DxfLine::new(
            DxfPoint::new(p1.0, p1.1, 0.0),
            DxfPoint::new(p2.0, p2.1, 0.0),
        )));
        ent.common.layer = "EXTERNAL".to_string(); // unprefixed alias
        drawing.add_entity(ent);
    }

    // 2) Water table chained from a LINE [0, 0] -> [20, 0] + ARC (center=(20, 10), R=10, 270°..315°) + LINE to x=60
    let mut wt_l1 = Entity::new(EntityType::Line(DxfLine::new(
        DxfPoint::new(0.0, 0.0, 0.0),
        DxfPoint::new(20.0, 0.0, 0.0),
    )));
    wt_l1.common.layer = "WATER_TABLE".to_string();
    drawing.add_entity(wt_l1);

    let arc = DxfArc::new(DxfPoint::new(20.0, 10.0, 0.0), 10.0, 270.0, 315.0);
    let mut wt_arc = Entity::new(EntityType::Arc(arc));
    wt_arc.common.layer = "WATER_TABLE".to_string();
    drawing.add_entity(wt_arc);

    let arc_end_x = 20.0 + 10.0 * 315.0_f64.to_radians().cos();
    let arc_end_y = 10.0 + 10.0 * 315.0_f64.to_radians().sin();
    let mut wt_l2 = Entity::new(EntityType::Line(DxfLine::new(
        DxfPoint::new(arc_end_x, arc_end_y, 0.0),
        DxfPoint::new(60.0, 6.0, 0.0),
    )));
    wt_l2.common.layer = "WATER_TABLE".to_string();
    drawing.add_entity(wt_l2);

    // 3) Material boundary 1: LWPOLYLINE with circular arc bulge
    let bulge_poly = LwPolyline {
        vertices: vec![
            LwPolylineVertex {
                x: 0.0,
                y: -2.0,
                bulge: 0.25,
                ..Default::default()
            },
            LwPolylineVertex {
                x: 60.0,
                y: -2.0,
                bulge: 0.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut mb_bulge = Entity::new(EntityType::LwPolyline(bulge_poly));
    mb_bulge.common.layer = "MATERIAL".to_string();
    drawing.add_entity(mb_bulge);

    // 4) Material boundary 2: Cubic SPLINE across slope
    let sp = DxfSpline {
        degree_of_curve: 3,
        control_points: vec![
            DxfPoint::new(0.0, -3.5, 0.0),
            DxfPoint::new(20.0, -4.0, 0.0),
            DxfPoint::new(40.0, -2.5, 0.0),
            DxfPoint::new(60.0, -3.0, 0.0),
        ],
        knot_values: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        ..Default::default()
    };
    let mut mb_spline = Entity::new(EntityType::Spline(sp));
    mb_spline.common.layer = "SS_MATERIAL".to_string();
    drawing.add_entity(mb_spline);

    // 5) Fixed user CIRCLE on SLIP_SURFACE
    let mut surf_circ = Entity::new(EntityType::Circle(DxfCircle::new(
        DxfPoint::new(25.0, 18.0, 0.0),
        20.0,
    )));
    surf_circ.common.layer = "SLIP_SURFACE".to_string();
    drawing.add_entity(surf_circ);

    // 6) TEXT assignment on SS_ASSIGNMENTS + MTEXT note on ANNOTATIONS
    let mut assign_txt = Entity::new(EntityType::Text(DxfText {
        location: DxfPoint::new(30.0, 3.0, 0.0),
        text_height: 0.5,
        value: "Upper Clay".to_string(),
        ..Default::default()
    }));
    assign_txt.common.layer = "SS_ASSIGNMENTS".to_string();
    drawing.add_entity(assign_txt);

    let mut note_mtxt = Entity::new(EntityType::MText(DxfMText {
        insertion_point: DxfPoint::new(45.0, 11.0, 0.0),
        text: "{\\fArial|b1;Bench\\P Crest}".to_string(),
        ..Default::default()
    }));
    note_mtxt.common.layer = "ANNOTATIONS".to_string();
    drawing.add_entity(note_mtxt);

    let dxf_path = tmp.path().join("complex_entities.dxf");
    drawing.save_file(&dxf_path).unwrap();

    let (proj, _warnings) = import_dxf(&dxf_path).unwrap();
    assert_eq!(proj.external.len(), 6);
    assert!(proj.water_table.as_ref().unwrap().len() > 5);
    assert_eq!(proj.material_boundaries.len(), 2);
    assert!(proj.material_boundaries[0].len() > 4); // bulge was flattened
    assert!(proj.material_boundaries[1].len() > 4); // spline was flattened
    assert_eq!(
        proj.surfaces.user_circle,
        Some(FixedCircle::new(25.0, 18.0, 20.0))
    );
    assert_eq!(proj.surfaces.surface_type, SurfaceType::User);
    assert_eq!(proj.assignments.len(), 1);
    assert_eq!(proj.assignments[0].material, "Upper Clay");
    assert_eq!(proj.annotations.len(), 1);
    assert_eq!(proj.annotations[0].text, "Bench\n Crest");
    proj.validate().unwrap();
}

#[test]
fn dxf_import_units_us_survey_feet_unknown_units_mm_z_noise_reversal_and_layer0_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let ext = [
        Point2::new(0.0, -5.0),
        Point2::new(60.0, -5.0),
        Point2::new(60.0, 10.0),
        Point2::new(40.0, 10.0),
        Point2::new(20.0, 0.0),
        Point2::new(0.0, 0.0),
    ];

    // 1) US Survey Feet ($INSUNITS = 21) and unknown unit code ($INSUNITS = 99)
    let us_ft = 1200.0 / 3937.0;
    let mut doc_ft = Drawing::new();
    doc_ft.header.version = AcadVersion::R2010;
    doc_ft.header.default_drawing_units = Units::Meters;
    let mut poly_ft = LwPolyline {
        vertices: ext
            .iter()
            .map(|p| LwPolylineVertex {
                x: p.x / us_ft,
                y: p.y / us_ft,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    poly_ft.set_is_closed(true);
    let mut ent_ft = Entity::new(EntityType::LwPolyline(poly_ft));
    ent_ft.common.layer = "SS_EXTERNAL".to_string();
    doc_ft.add_entity(ent_ft);

    let p21 = tmp.path().join("us_survey_ft.dxf");
    doc_ft.save_file(&p21).unwrap();
    // Patch $INSUNITS group 70 from 6 (Meters) to 21 (US Survey Feet)
    let ascii21 = fs::read_to_string(&p21)
        .unwrap()
        .replacen("$INSUNITS\n 70\n     6", "$INSUNITS\n 70\n    21", 1)
        .replacen("$INSUNITS\r\n 70\r\n     6", "$INSUNITS\r\n 70\r\n    21", 1);
    assert!(ascii21.contains("21"));
    fs::write(&p21, ascii21).unwrap();

    let (proj21, warn21) = import_dxf(&p21).unwrap();
    assert_points_close(&proj21.external, &ext, 1e-5);
    assert!(!warn21.iter().any(|w| w.contains("unsupported unit")));

    // Unknown unit code 99 -> warning + fallback to 1.0 m
    let mut proj_m = acads_1a_project();
    proj_m.external = ext.to_vec();
    let p99 = tmp.path().join("unknown_99.dxf");
    export_dxf(&proj_m, &p99).unwrap();
    let ascii99 = fs::read_to_string(&p99)
        .unwrap()
        .replacen("$INSUNITS\n 70\n     6", "$INSUNITS\n 70\n    99", 1)
        .replacen("$INSUNITS\r\n 70\r\n     6", "$INSUNITS\r\n 70\r\n    99", 1);
    fs::write(&p99, ascii99).unwrap();
    let (proj99, warn99) = import_dxf(&p99).unwrap();
    assert_points_close(&proj99.external, &ext, 1e-6);
    assert!(warn99.iter().any(|w| w.contains("unsupported unit code (99)")));

    // 2) Millimetre drawing with duplicate vertex, unflagged endpoint closure, 1e-4 mm Z noise,
    //    right-to-left water table auto-reversal, and closed layer 0 border ignored
    let mut doc_mm = Drawing::new();
    doc_mm.header.version = AcadVersion::R2010;
    doc_mm.header.default_drawing_units = Units::Millimeters;

    let dup_ext_mm = [
        (0.0, -5000.0),
        (60000.0, -5000.0),
        (60000.0, -5000.0), // duplicate
        (60000.0, 10000.0),
        (40000.0, 10000.0),
        (20000.0, 0.0),
        (0.0, 0.0),
        (0.0, -5000.0), // endpoint-closed without closed flag
    ];
    let poly_mm = LwPolyline {
        vertices: dup_ext_mm
            .iter()
            .map(|&(x, y)| LwPolylineVertex {
                x,
                y,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut ent_mm = Entity::new(EntityType::LwPolyline(poly_mm));
    ent_mm.common.layer = "SS_EXTERNAL".to_string();
    ent_mm.common.elevation = 1e-4; // 1e-4 mm = 1e-7 m <= 1e-6 m -> tolerated planar noise
    doc_mm.add_entity(ent_mm);

    // Closed border frame on layer "0" must be ignored when SS_EXTERNAL is present
    let mut frame0 = LwPolyline {
        vertices: vec![
            LwPolylineVertex { x: -10000.0, y: -10000.0, ..Default::default() },
            LwPolylineVertex { x: 70000.0, y: -10000.0, ..Default::default() },
            LwPolylineVertex { x: 70000.0, y: 20000.0, ..Default::default() },
            LwPolylineVertex { x: -10000.0, y: 20000.0, ..Default::default() },
        ],
        ..Default::default()
    };
    frame0.set_is_closed(true);
    let mut ent_f0 = Entity::new(EntityType::LwPolyline(frame0));
    ent_f0.common.layer = "0".to_string();
    doc_mm.add_entity(ent_f0);

    // Right-to-left water table
    let wt_rl = LwPolyline {
        vertices: vec![
            LwPolylineVertex { x: 60000.0, y: 6000.0, ..Default::default() },
            LwPolylineVertex { x: 40000.0, y: 6000.0, ..Default::default() },
            LwPolylineVertex { x: 20000.0, y: -1000.0, ..Default::default() },
            LwPolylineVertex { x: 0.0, y: -1000.0, ..Default::default() },
        ],
        ..Default::default()
    };
    let mut ent_wt = Entity::new(EntityType::LwPolyline(wt_rl));
    ent_wt.common.layer = "SS_WATER".to_string();
    doc_mm.add_entity(ent_wt);

    let p_mm = tmp.path().join("noisy_mm.dxf");
    doc_mm.save_file(&p_mm).unwrap();

    let (proj_mm, warn_mm) = import_dxf(&p_mm).unwrap();
    assert_points_close(&proj_mm.external, &ext, 1e-6);
    assert_eq!(
        proj_mm.water_table.unwrap(),
        vec![
            Point2::new(0.0, -1.0),
            Point2::new(20.0, -1.0),
            Point2::new(40.0, 6.0),
            Point2::new(60.0, 6.0)
        ]
    );
    assert!(warn_mm.iter().any(|w| w.contains("reversed")));
    assert!(warn_mm.iter().any(|w| w.contains("LWPOLYLINE / 0")));

    // 3) Genuine 3D Z != 0 rejected with exact error message
    let mut doc_3d = Drawing::new();
    doc_3d.header.version = AcadVersion::R2010;
    doc_3d.header.default_drawing_units = Units::Meters;
    let mut ln_3d = Entity::new(EntityType::Line(DxfLine::new(
        DxfPoint::new(0.0, 0.0, 0.5),
        DxfPoint::new(10.0, 0.0, 0.5),
    )));
    ln_3d.common.layer = "SS_WATER".to_string();
    doc_3d.add_entity(ln_3d);
    let p_3d = tmp.path().join("non_planar.dxf");
    doc_3d.save_file(&p_3d).unwrap();
    let err_3d = import_dxf(&p_3d).unwrap_err();
    assert!(err_3d
        .to_string()
        .contains("Only planar XY geometry at Z=0 is supported."));

    // 4) Non-monotonic SS_SURFACE rejected
    let mut doc_bad_surf = Drawing::new();
    doc_bad_surf.header.version = AcadVersion::R2010;
    doc_bad_surf.header.default_drawing_units = Units::Meters;
    let mut ext_ok = LwPolyline {
        vertices: ext
            .iter()
            .map(|p| LwPolylineVertex {
                x: p.x,
                y: p.y,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    ext_ok.set_is_closed(true);
    let mut ent_ok = Entity::new(EntityType::LwPolyline(ext_ok));
    ent_ok.common.layer = "SS_EXTERNAL".to_string();
    doc_bad_surf.add_entity(ent_ok);

    let bad_s = LwPolyline {
        vertices: vec![
            LwPolylineVertex { x: 15.0, y: 0.0, ..Default::default() },
            LwPolylineVertex { x: 35.0, y: -2.0, ..Default::default() },
            LwPolylineVertex { x: 25.0, y: 3.0, ..Default::default() },
            LwPolylineVertex { x: 45.0, y: 10.0, ..Default::default() },
        ],
        ..Default::default()
    };
    let mut ent_bs = Entity::new(EntityType::LwPolyline(bad_s));
    ent_bs.common.layer = "SS_SURFACE".to_string();
    doc_bad_surf.add_entity(ent_bs);

    let p_bs = tmp.path().join("bad_surface.dxf");
    doc_bad_surf.save_file(&p_bs).unwrap();
    let err_bs = import_dxf(&p_bs).unwrap_err();
    assert!(err_bs
        .to_string()
        .contains("User surface: points must have strictly increasing x values."));
}

#[test]
fn dxf_import_enforces_oversized_byte_entity_and_vertex_guards() {
    let tmp = tempfile::tempdir().unwrap();

    // 1) MAX_DXF_BYTES guard (> 50 MiB sparse/extended file rejected before reading)
    let huge_file = tmp.path().join("too_big.dxf");
    {
        let f = File::create(&huge_file).unwrap();
        f.set_len(MAX_DXF_BYTES + 1024).unwrap();
    }
    let err_bytes = import_dxf(&huge_file).unwrap_err();
    assert!(
        err_bytes.to_string().contains("files above 50 MB are not imported"),
        "unexpected byte-limit error: {err_bytes}"
    );

    // 2) MAX_DXF_ENTITIES guard (> 20,000 entities)
    let mut doc_many = Drawing::new();
    doc_many.header.version = AcadVersion::R2010;
    for i in 0..=MAX_DXF_ENTITIES {
        doc_many.add_entity(Entity::new(EntityType::ModelPoint(ModelPoint::new(
            DxfPoint::new(i as f64, 0.0, 0.0),
        ))));
    }
    let p_many = tmp.path().join("too_many_entities.dxf");
    doc_many.save_file(&p_many).unwrap();
    let err_ent = import_dxf(&p_many).unwrap_err();
    assert!(
        err_ent.to_string().contains("limit 20000"),
        "unexpected entity-limit error: {err_ent}"
    );

    // 3) MAX_DXF_VERTICES guard (huge radius ARC requiring > 20,000 vertices at 1 cm accuracy)
    let mut doc_huge_arc = Drawing::new();
    doc_huge_arc.header.version = AcadVersion::R2010;
    doc_huge_arc.header.default_drawing_units = Units::Meters;
    let mut huge_arc = Entity::new(EntityType::Arc(DxfArc::new(
        DxfPoint::new(0.0, 0.0, 0.0),
        1.0e9,
        0.0,
        180.0,
    )));
    huge_arc.common.layer = "SS_MATERIAL".to_string();
    doc_huge_arc.add_entity(huge_arc);
    let p_arc = tmp.path().join("huge_arc.dxf");
    doc_huge_arc.save_file(&p_arc).unwrap();
    let err_vert = import_dxf(&p_arc).unwrap_err();
    assert!(
        err_vert.to_string().contains("needs more than 20000 vertices at 1 cm accuracy"),
        "unexpected vertex-limit error: {err_vert}"
    );
}

// ============================================================================
// 2. Rhai Scripting Engine Verification Tests
// ============================================================================

#[test]
fn rhai_script_builds_complete_layered_slope_with_water_loads_supports_and_facings() {
    let script = r#"
        project = empty_project();
        project.set_title("Scripted Layered Cut");
        project.set_author("Geo QA");
        project.set_company("SlipSurfaceIQ");
        project.set_external([[0, -8], [48, -8], [48, 12], [26, 12], [20, 0], [0, 0]]);

        project.clear_materials();
        project.add_material(MaterialSpec("Soil", #{ model: "MC", gamma: 19, c: 8, phi: 30 }));
        project.add_material(MaterialSpec("Rock", #{ model: "HB", gamma: 23, sigma_ci: 8000, gsi: 40, mi: 8 }));

        project.add_material_boundary([[0, -3], [48, -3]]);
        project.assign_material([24, 5], "Soil");
        project.assign_material(24, -6, "Rock");

        project.set_water_table([[0, -2], [20, -2], [40, 4], [48, 4]]);
        project.set_tension_crack([[30, 10], [48, 10]], 0.5);

        project.add_support_type(SupportType("Nail", #{
            kind: "soil_nail",
            spacing: 1.5,
            tensile: 240,
            plate: 80,
            bond_strength: 40,
            application: "passive",
            length: 9
        }));
        let end_pt = support_end([23, 6], 9.0, 15.0, 1.0);
        project.add_support([23, 6], end_pt, "Nail");
        project.add_support_pattern([20, 0], [26, 12], "Nail", 2.0, 9.0, 15.0, 1.0);

        project.add_facing_type(FacingType("Shotcrete", #{ thickness: 0.12, mesh: "Q257" }));
        project.add_facing([20, 0], [26, 12], "Shotcrete");

        project.add_distributed_load([29, 12], [40, 12], 15, 25, "vertical");
        project.add_line_load([42, 12], 20, 270);

        project.set_seismic(0.1, 0.05, true);
        project.set_methods(["bishop", "spencer", "gle"]);
        project.set_slices(40);
        project.set_circular_search("fast");

        print(`Ready: ${project.summary.title}`);
    "#;

    let out = run_rhai_script(script, &empty_project(), ScriptMode::Apply).unwrap();
    assert_eq!(out.printed.trim(), "Ready: Scripted Layered Cut");

    let p = &out.project;
    p.validate().unwrap();
    assert_eq!(p.summary.title, "Scripted Layered Cut");
    assert_eq!(p.summary.author, "Geo QA");
    assert_eq!(p.external.len(), 6);
    assert_eq!(p.materials.len(), 2);
    assert_eq!(p.materials[0].model, MaterialModel::MohrCoulomb);
    assert_eq!(p.materials[1].model, MaterialModel::HoekBrown);
    assert_eq!(p.material_boundaries.len(), 1);
    assert_eq!(p.assignments.len(), 2);
    assert_eq!(p.water_table.as_ref().unwrap().len(), 4);
    assert_eq!(p.tension_crack.as_ref().unwrap().len(), 2);
    assert!(approx_eq!(f64, p.groundwater.crack_water, 0.5));
    assert_eq!(p.support_types.len(), 1);
    assert_eq!(p.supports.len(), 1);
    assert_eq!(p.support_patterns.len(), 1);
    assert_eq!(p.facing_types.len(), 1);
    assert!(approx_eq!(f64, p.facing_types[0].mesh_as, 257.0));
    assert_eq!(p.facings.len(), 1);
    assert_eq!(p.loads.len(), 2);
    assert!(approx_eq!(f64, p.seismic.kh, 0.1));
    assert!(approx_eq!(f64, p.seismic.kv, 0.05));
    assert_eq!(p.methods.n_slices, 40);
}

#[test]
fn rhai_script_supports_all_12_material_models_and_sample_tutorial_scripts() {
    let all_12_script = r#"
        project = load_preset("1a");
        project.clear_materials();
        project.add_material("M_MC",  #{ model: "MC",  gamma: 19.0, c: 10.0, phi: 28.0 });
        project.add_material("M_UD",  #{ model: "UD",  gamma: 18.0, su: 45.0 });
        project.add_material("M_UDG", #{ model: "UDG", gamma: 18.0, su_top: 20.0, su_bottom: 60.0, su_y_top: 10.0, su_y_bottom: -5.0 });
        project.add_material("M_SH",  #{ model: "SH",  gamma: 17.0, shansep_s: 0.22, shansep_m: 0.8, ocr: 1.5 });
        project.add_material("M_HS",  #{ model: "HS",  gamma: 19.5, c: 5.0, phi: 32.0, hs_psi: 2.0 });
        project.add_material("M_SS",  #{ model: "SS",  gamma: 19.0, ss_m: 1.25, ss_e: 0.72, ss_ec0: 0.93 });
        project.add_material("M_PL",  #{ model: "PL",  gamma: 20.0, coefficient: 0.45, exponent: 0.75, reference_pressure: 100.0 });
        project.add_material("M_PC",  #{ model: "PC",  gamma: 20.0, pc_a: 1.6, pc_b: 0.75, pc_c: 5.0, pc_d: 2.0 });
        project.add_material("M_BB",  #{ model: "BB",  gamma: 24.0, bb_phir: 28.0, bb_jrc: 10.0, bb_jcs: 60000.0 });
        project.add_material("M_CN",  #{ model: "CN",  gamma: 25.0, cni_sigma_c: 15000.0, cni_a: 0.5, cni_n: 0.7, cni_t: 80.0 });
        project.add_material("M_HB",  #{ model: "HB",  gamma: 25.0, sigma_ci: 30000.0, gsi: 55.0, mi: 12.0, d: 0.2 });
        project.add_material("M_HBD", #{ model: "HBD", gamma: 25.0, sigma_ci: 30000.0, hb_mb: 1.8, hb_s: 0.004, hb_a: 0.51 });
        print(`count=${project.materials.len()}`);
    "#;

    let out = run_rhai_script(all_12_script, &empty_project(), ScriptMode::Apply).unwrap();
    assert_eq!(out.project.materials.len(), 12);
    assert_eq!(out.printed.trim(), "count=12");

    // Verify all 10 ACADS presets load by canonical name in Rhai
    for (name, _) in EXAMPLES {
        let code = format!(r#"project = load_preset("{name}"); print(project.summary.title);"#);
        let res = run_rhai_script(&code, &empty_project(), ScriptMode::Apply).unwrap();
        assert!(!res.printed.trim().is_empty());
        res.project.validate().unwrap();
    }

    // Verify all bundled sample tutorial scripts execute and produce valid projects
    let samples = sample_rhai_scripts();
    assert!(samples.len() >= 3);
    for (label, script) in samples {
        let res = run_rhai_script(script, &empty_project(), ScriptMode::Apply)
            .unwrap_or_else(|e| panic!("sample script '{label}' failed: {e}"));
        res.project.validate().unwrap();
        assert!(!res.printed.trim().is_empty());
    }
}

#[test]
fn rhai_script_apply_vs_inspect_mode_and_sandbox_operation_limits() {
    let original = acads_1a_project();
    let mutate_script = r#"
        project.summary.title = "Mutated In Script";
        project.set_seismic(0.22, 0.0);
        project.set_failure_direction("left_to_right");
        print(`kh=${project.seismic.kh}`);
    "#;

    // Inspect mode captures print() and validates, but does NOT mutate returned project
    let inspect_out = run_rhai_script(mutate_script, &original, ScriptMode::Inspect).unwrap();
    assert_eq!(inspect_out.printed.trim(), "kh=0.22");
    assert_eq!(inspect_out.project, original);

    // Apply mode returns the mutated project
    let apply_out = run_rhai_script(mutate_script, &original, ScriptMode::Apply).unwrap();
    assert_eq!(apply_out.printed.trim(), "kh=0.22");
    assert_eq!(apply_out.project.summary.title, "Mutated In Script");
    assert!(approx_eq!(f64, apply_out.project.seismic.kh, 0.22));
    assert_eq!(
        apply_out.project.general.failure_direction,
        FailureDirection::LeftToRight
    );

    // Infinite loop is halted cleanly by max_operations without hanging
    let inf_err = run_rhai_script("loop {}", &original, ScriptMode::Restricted).unwrap_err();
    match inf_err {
        ExchangeError::Script(msg) => {
            assert!(
                msg.to_lowercase().contains("operations"),
                "expected max_operations error, got: {msg}"
            );
        }
        other => panic!("expected ExchangeError::Script, got: {other:?}"),
    }

    // Calling run_analysis succeeds on a valid project and surfaces errors on invalid geometry
    let mut quick = original.clone();
    quick.methods.methods = vec![ssiq_core::LemMethod::Bishop];
    quick.surfaces.effort = ssiq_core::SearchEffort::Fast;
    let ok_out = run_rhai_script(
        "let res = project.run_analysis(); print(res);",
        &quick,
        ScriptMode::Inspect,
    )
    .expect("run_analysis should succeed on valid project");
    assert!(
        !ok_out.printed.trim().is_empty(),
        "expected printed global minimum from run_analysis"
    );

    let solver_err = run_rhai_script(
        "let res = project.run_analysis();",
        &empty_project(),
        ScriptMode::Inspect,
    )
    .unwrap_err();
    assert!(matches!(solver_err, ExchangeError::Script(_)));
}

// ============================================================================
// 3. Patch & Signed Release Manifest Updater Verification Tests
// ============================================================================

#[test]
fn patch_ed25519_sign_verify_and_tampered_manifest_rejection() {
    let seed = [42u8; 32];
    let pubkey = public_key_from_seed(&seed);
    let pubkey_hex = hex::encode(pubkey);
    let wrong_pubkey_hex = hex::encode(public_key_from_seed(&[99u8; 32]));

    let mut files = IndexMap::new();
    files.insert("main.py".to_string(), sha256_bytes(b"print('v1')\n"));
    files.insert(
        "crates/ssiq-core/src/lib.rs".to_string(),
        sha256_bytes(b"// core\n"),
    );
    let manifest = Manifest {
        version: "2026.8.0".to_string(),
        git_ref: Some("v2026.8.0".to_string()),
        hash: Some("sha256".to_string()),
        files,
    };

    let sig_hex = sign_manifest_struct(&seed, &manifest).unwrap();
    assert!(verify_manifest_struct(&manifest, &sig_hex, Some(&[&pubkey_hex])).unwrap());
    assert!(!verify_manifest_struct(&manifest, &sig_hex, Some(&[&wrong_pubkey_hex])).unwrap());
    assert!(!verify_manifest_struct(&manifest, &sig_hex, Some(&[])).unwrap());

    // Tampered manifest version or file digest must fail verification
    let mut tampered = manifest.clone();
    tampered.version = "2026.8.1".to_string();
    assert!(!verify_manifest_struct(&tampered, &sig_hex, Some(&[&pubkey_hex])).unwrap());

    let mut tampered_file = manifest.clone();
    tampered_file
        .files
        .insert("main.py".to_string(), sha256_bytes(b"evil()"));
    assert!(!verify_manifest_struct(&tampered_file, &sig_hex, Some(&[&pubkey_hex])).unwrap());

    // Raw bytes verification & malformed hex signature rejection
    let raw = canonical_manifest_bytes(&manifest).unwrap();
    let raw_sig = sign_manifest(&seed, &raw);
    assert!(verify_ed25519(&pubkey, &raw, &raw_sig));
    assert!(verify_manifest(&raw, "not-valid-hex!!", Some(&[&pubkey_hex])).is_err());
}

#[test]
fn patch_rejects_path_traversal_in_manifest_local_hash_and_zip_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    let unsafe_paths = [
        "../evil.py",
        "slipsurface/../../evil.py",
        "/etc/passwd",
        "C:/Windows/win.ini",
        "slipsurface\\back.py",
        "slipsurface//double.py",
        "./main.py",
        "",
    ];

    for bad in unsafe_paths {
        let mut files = IndexMap::new();
        files.insert(bad.to_string(), sha256_bytes(b"x"));
        let bad_manifest = Manifest {
            version: "2026.8.0".to_string(),
            git_ref: None,
            hash: None,
            files,
        };
        assert!(
            validate_manifest_paths(&bad_manifest).is_err(),
            "expected validate_manifest_paths to reject '{bad}'"
        );
        assert!(
            plan_update(root, &bad_manifest).is_err(),
            "expected plan_update to reject '{bad}'"
        );
        assert!(
            local_hash(root, bad, "").is_err(),
            "expected local_hash to reject '{bad}'"
        );
    }

    // Craft a zip archive with a zip-slip entry `../escaped.py` alongside a valid manifest
    let mut clean_files = IndexMap::new();
    clean_files.insert("main.py".to_string(), sha256_bytes(b"clean"));
    let clean_manifest = Manifest {
        version: "2026.8.0".to_string(),
        git_ref: None,
        hash: None,
        files: clean_files,
    };

    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut zw = ZipWriter::new(Cursor::new(Vec::new()));
    zw.start_file("../escaped.py", opts).unwrap();
    zw.write_all(b"pwned").unwrap();
    zw.start_file("main.py", opts).unwrap();
    zw.write_all(b"clean").unwrap();
    let malicious_zip = zw.finish().unwrap().into_inner();

    let err = apply_update_archive(root, &malicious_zip, &clean_manifest, Some(&[])).unwrap_err();
    assert!(err.to_string().contains("unsafe"));
    assert!(!root.parent().unwrap().join("escaped.py").exists());
}

#[test]
fn patch_plan_update_diffing_crlf_normalization_retired_cleanup_and_user_preservation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    fs::create_dir_all(root.join("slipsurface")).unwrap();
    fs::create_dir_all(root.join("examples")).unwrap();
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::create_dir_all(root.join(".git")).unwrap();

    // 1. main.py has old content -> should be Changed
    fs::write(root.join("main.py"), b"old_main\n").unwrap();
    // 2. slipsurface/same.py has CRLF line endings matching target LF hash -> should NOT be Changed
    fs::write(root.join("slipsurface/same.py"), b"line1\r\nline2\r\n").unwrap();
    // 3. slipsurface/obsolete.py is no longer in target manifest -> should be Removed
    fs::write(root.join("slipsurface/obsolete.py"), b"remove_me\n").unwrap();
    // 4. User's custom files in examples/ and docs/ + unmanaged files -> MUST BE KEPT
    fs::write(root.join("examples/my_custom_slope.slp.json"), b"{}").unwrap();
    fs::write(root.join("docs/my_field_notes.md"), b"# Notes").unwrap();
    fs::write(root.join("local_scratch.txt"), b"unmanaged").unwrap();
    fs::write(root.join(".git/config"), b"[core]").unwrap();

    // Verify build_local_manifest & write_manifest ignore .git and unmanaged files
    let manifest_dest = root.join("manifest_out.json");
    let local_m = write_manifest(root, &manifest_dest, "2026.7.1").unwrap();
    assert!(local_m.files.contains_key("main.py"));
    assert!(!local_m.files.contains_key(".git/config"));
    assert!(!local_m.files.contains_key("local_scratch.txt"));

    // Target manifest for 2026.8.0 (also verify Git-blob SHA-1 CRLF tolerance via local_hash)
    let lf_same = b"line1\nline2\n";
    assert_eq!(
        local_hash(root, "slipsurface/same.py", &git_blob_sha_bytes(lf_same))
            .unwrap()
            .as_deref(),
        Some(git_blob_sha_bytes(lf_same).as_str())
    );

    let mut target_files = IndexMap::new();
    target_files.insert("main.py".to_string(), sha256_bytes(b"new_main\n"));
    target_files.insert("slipsurface/same.py".to_string(), sha256_bytes(lf_same));
    target_files.insert("slipsurface/new_mod.py".to_string(), sha256_bytes(b"new_mod\n"));

    // Also simulate a running_manifest shipping an old example `examples/retired_demo.slp.json`
    // and an edited example `examples/user_edited_demo.slp.json`
    let retired_bytes = b"{\"shipped\": true}\n";
    fs::write(root.join("examples/retired_demo.slp.json"), retired_bytes).unwrap();
    fs::write(
        root.join("examples/user_edited_demo.slp.json"),
        b"{\"user_edited\": true}\n",
    )
    .unwrap();

    let mut running_files = IndexMap::new();
    running_files.insert(
        "examples/retired_demo.slp.json".to_string(),
        sha256_bytes(retired_bytes),
    );
    running_files.insert(
        "examples/user_edited_demo.slp.json".to_string(),
        sha256_bytes(b"{\"original_shipped\": true}\n"),
    );
    let running_manifest = Manifest {
        version: "2026.7.1".to_string(),
        git_ref: None,
        hash: None,
        files: running_files,
    };

    let target_manifest = Manifest {
        version: "2026.8.0".to_string(),
        git_ref: None,
        hash: None,
        files: target_files,
    };

    let plan = ssiq_exchange::plan_update_with_version(
        root,
        "2026.7.1",
        &target_manifest,
        Some(&running_manifest),
    )
    .unwrap();

    assert_eq!(
        plan.changed.iter().map(|d| d.relpath.as_str()).collect::<Vec<_>>(),
        vec!["main.py"]
    );
    assert_eq!(
        plan.new.iter().map(|d| d.relpath.as_str()).collect::<Vec<_>>(),
        vec!["slipsurface/new_mod.py"]
    );
    assert_eq!(
        plan.removed.iter().map(|d| d.relpath.as_str()).collect::<Vec<_>>(),
        vec!["examples/retired_demo.slp.json", "slipsurface/obsolete.py"]
    );
}

#[test]
fn patch_end_to_end_offline_signed_zip_apply_tamper_guards_and_os_rollback() {
    let seed = [19u8; 32];
    let pubkey_hex = hex::encode(public_key_from_seed(&seed));
    let trusted = [pubkey_hex.as_str()];

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("install");
    fs::create_dir_all(root.join("slipsurface")).unwrap();
    fs::create_dir_all(root.join("examples")).unwrap();
    fs::write(root.join("main.py"), b"v1_main").unwrap();
    fs::write(root.join("slipsurface/keep.py"), b"keep_v1").unwrap();
    fs::write(root.join("slipsurface/remove_old.py"), b"old_mod").unwrap();
    fs::write(root.join("examples/my_work.slp.json"), b"{\"mine\":1}").unwrap();

    let mut target_files = IndexMap::new();
    target_files.insert("main.py".to_string(), sha256_bytes(b"v2_main"));
    target_files.insert("slipsurface/keep.py".to_string(), sha256_bytes(b"keep_v1"));
    target_files.insert(
        "crates/ssiq-core/src/new_feat.rs".to_string(),
        sha256_bytes(b"pub fn ok() {}"),
    );
    let manifest = Manifest {
        version: "2026.9.0".to_string(),
        git_ref: Some("v2026.9.0".to_string()),
        hash: Some("sha256".to_string()),
        files: target_files,
    };

    // 1) Archive with corrupted payload bytes (hash mismatch) must abort BEFORE touching root
    let corrupted_zip = build_signed_update_zip(
        &manifest,
        &[
            ("main.py", b"v2_main"),
            ("crates/ssiq-core/src/new_feat.rs", b"TAMPERED_BYTES"),
        ],
        &seed,
    )
    .unwrap();
    let hash_err = apply_update_archive(&root, &corrupted_zip, &manifest, Some(&trusted)).unwrap_err();
    assert!(hash_err.to_string().contains("hash mismatch"));
    assert_eq!(fs::read(root.join("main.py")).unwrap(), b"v1_main");
    assert!(root.join("slipsurface/remove_old.py").is_file());
    assert!(!root.join(".update-backup").exists());

    // 2) Valid signed delta zip archive, but signed by an untrusted key -> rejected
    let valid_zip = build_signed_update_zip(
        &manifest,
        &[
            ("main.py", b"v2_main"),
            ("crates/ssiq-core/src/new_feat.rs", b"pub fn ok() {}"),
        ],
        &seed,
    )
    .unwrap();
    let other_key = hex::encode(public_key_from_seed(&[88u8; 32]));
    let sig_err =
        apply_update_archive(&root, &valid_zip, &manifest, Some(&[other_key.as_str()])).unwrap_err();
    assert!(matches!(sig_err, ExchangeError::Signature(_)));
    assert_eq!(fs::read(root.join("main.py")).unwrap(), b"v1_main");

    // 3) OS-level mid-install failure rollback test:
    //    Place a directory where `crates/ssiq-core/src/new_feat.rs` is about to be installed!
    //    `main.py` (1st operation) gets overwritten with `v2_main`, then writing `new_feat.rs` (2nd op)
    //    fails with an OS directory collision error, triggering full rollback of `main.py`!
    let blocker_dir = root.join("crates/ssiq-core/src/new_feat.rs");
    fs::create_dir_all(blocker_dir.join("sub")).unwrap();
    let io_fail = apply_update_archive(&root, &valid_zip, &manifest, Some(&trusted));
    assert!(io_fail.is_err());
    assert_eq!(
        fs::read(root.join("main.py")).unwrap(),
        b"v1_main",
        "main.py must be rolled back after mid-install OS error"
    );
    assert!(
        root.join("slipsurface/remove_old.py").is_file(),
        "remove_old.py must remain intact after rollback"
    );
    fs::remove_dir_all(&blocker_dir).unwrap();

    // 4) Clean end-to-end signed delta update succeeds!
    let sig_hex = sign_manifest_struct(&seed, &manifest).unwrap();
    let applied_plan =
        apply_update_archive_with_sig(&root, &valid_zip, &manifest, &sig_hex, Some(&trusted))
            .unwrap();
    assert_eq!(applied_plan.changed.len(), 1);
    assert_eq!(applied_plan.new.len(), 1);
    assert_eq!(applied_plan.removed.len(), 1);

    assert_eq!(fs::read(root.join("main.py")).unwrap(), b"v2_main");
    assert_eq!(
        fs::read(root.join("slipsurface/keep.py")).unwrap(),
        b"keep_v1"
    );
    assert_eq!(
        fs::read(root.join("crates/ssiq-core/src/new_feat.rs")).unwrap(),
        b"pub fn ok() {}"
    );
    assert!(!root.join("slipsurface/remove_old.py").exists());
    assert_eq!(
        fs::read(root.join("examples/my_work.slp.json")).unwrap(),
        b"{\"mine\":1}"
    );

    // Backup directory preserved pre-update copies of replaced and removed files
    assert!(root.join(".update-backup").is_dir());
    let local_after = build_local_manifest(&root, "2026.9.0").unwrap();
    assert_eq!(
        local_after.files.get("main.py").map(String::as_str),
        Some(sha256_bytes(b"v2_main").as_str())
    );
}
