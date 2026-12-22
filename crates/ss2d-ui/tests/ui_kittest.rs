use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use ss2d_core::{
    examples::{acads_1c_project, acads_2b_project},
    Annotation, AnnotationKind, LemMethod, MaterialModel, Point2,
};
use ss2d_optimizer::run_analysis;
use ss2d_ui::{SlipSurfaceApp, WorkspaceMode};

#[test]
fn modeler_and_dialogs_render_cleanly_in_kittest() {
    let mut app = SlipSurfaceApp::default();
    app.dialogs.script_source = "project.summary.title = \"Demo\"; print(\"ok\");".to_string();
    app.dialogs.project_settings_open = true;
    app.dialogs.materials_open = true;
    app.dialogs.surface_options_open = true;
    app.dialogs.loads_supports_open = true;
    app.dialogs.coord_table_open = true;
    app.dialogs.info_viewer_open = true;
    app.dialogs.scripting_open = true;
    app.dialogs.report_export_open = true;

    let mut harness = Harness::builder()
        .with_size(egui::vec2(800.0, 560.0))
        .with_accessibility_check(false)
        .build_ui(|ui| {
            // Exercise Modeler workspace + all open engineering dialogs on minimum viewport size
            ss2d_ui::modeler::show_modeler(ui, &mut app.doc, &mut app.cad, &mut app.status_message);
            app.dialogs.show_all(
                ui.ctx(),
                &mut app.doc,
                app.results.as_ref(),
                &app.worker,
                &mut app.status_message,
            );
        });
    harness.step();
    harness.step();

    // Assert every popup dialog fits completely inside the 800x560 viewport
    let screen = harness.ctx.content_rect();
    let window_rects: Vec<egui::Rect> = harness.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|layer| layer.order == egui::Order::Middle)
            .filter_map(|layer| m.area_rect(layer.id))
            .collect()
    });
    assert!(
        window_rects.len() >= 8,
        "expected at least 8 open dialog windows, found {}",
        window_rects.len()
    );
    for (idx, rect) in window_rects.iter().enumerate() {
        assert!(
            rect.min.x >= screen.min.x - 1.0
                && rect.min.y >= screen.min.y - 1.0
                && rect.max.x <= screen.max.x + 1.0
                && rect.max.y <= screen.max.y + 1.0,
            "dialog #{idx} overflowed viewport: rect={rect:?}, screen={screen:?}"
        );
    }
}

#[test]
fn interpret_workspace_renders_results_slices_and_plots_cleanly() {
    let mut proj = acads_2b_project();
    proj.methods.methods = vec![LemMethod::Bishop, LemMethod::Spencer];
    let results = run_analysis(&proj, None).expect("ACADS 2b analysis");

    let mut app = SlipSurfaceApp::default();
    app.load_project(proj, None, "Loaded ACADS 2(b)");
    app.active_method = results.global_minimum().map(|(m, _)| m);
    app.results = Some(results);
    app.mode = WorkspaceMode::Interpret;
    app.cad.selected_slice = Some(5);
    app.cad.selected_item = Some(ss2d_ui::cad::DocItem::ResultNote(0));

    let text_note = Annotation {
        kind: AnnotationKind::Text,
        pts: vec![Point2::new(22.0, 12.0)],
        color: "#c0392b".to_string(),
        width: 1.5,
        fill: None,
        text: "Crest check".to_string(),
        size: 12,
        bold: false,
        box_bg: true,
        extra: Default::default(),
    };
    app.doc.project.result_annotations.push(text_note);
    app.doc.project.annotations.push(Annotation {
        kind: AnnotationKind::Arrow,
        pts: vec![Point2::new(18.0, 8.0), Point2::new(28.0, 14.0)],
        color: "#1b2a3a".to_string(),
        width: 1.5,
        fill: None,
        text: String::new(),
        size: 10,
        bold: false,
        box_bg: true,
        extra: Default::default(),
    });
    app.doc.project.annotations.push(Annotation {
        kind: AnnotationKind::Ellipse,
        pts: vec![Point2::new(28.0, 8.0), Point2::new(36.0, 14.0)],
        color: "#1b2a3a".to_string(),
        width: 1.5,
        fill: Some("#f6d65a".to_string()),
        text: String::new(),
        size: 10,
        bold: false,
        box_bg: true,
        extra: Default::default(),
    });

    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_accessibility_check(false)
        .build_ui(|ui| {
            let mut status = String::new();
            ss2d_ui::interpret::show_interpret(
                ui,
                &mut app.doc,
                &mut app.cad,
                app.results.as_ref(),
                &mut app.active_method,
                &mut app.slice_plot_kind,
                &mut app.dialogs.info_viewer_open,
                &mut app.dialogs.report_export_open,
                &mut status,
            );
        });
    harness.step();
    harness.step();
}

#[test]
fn materials_dialog_displays_model_specific_parameters_for_all_models() {
    for model in MaterialModel::ALL {
        let mut app = SlipSurfaceApp::default();
        app.doc.project.materials[0].model = model;
        app.dialogs.materials_open = true;

        let mut harness = Harness::builder()
            .with_size(egui::vec2(800.0, 640.0))
            .with_accessibility_check(false)
            .build_ui(|ui| {
                app.dialogs.show_all(
                    ui.ctx(),
                    &mut app.doc,
                    app.results.as_ref(),
                    &app.worker,
                    &mut app.status_message,
                );
            });
        harness.step();
        harness.step();

        for row in model.parameter_rows() {
            let expected_label = format!("{}:", ss2d_ui::theme::ui_safe_text(row.label));
            assert!(
                harness.query_by_label_contains(&expected_label).is_some(),
                "model {:?} missing parameter label {:?}",
                model,
                expected_label
            );
        }

        if !matches!(
            model,
            MaterialModel::MohrCoulomb | MaterialModel::HardeningSoil
        ) {
            assert!(
                harness.query_by_label_contains("Cohesion c").is_none(),
                "model {:?} should not display Mohr-Coulomb cohesion",
                model
            );
        }

        if model == MaterialModel::HoekBrown {
            assert!(
                harness.query_by_label_contains("Derived: mb =").is_some(),
                "Hoek-Brown should display derived mb, s, a"
            );
        }
        if model == MaterialModel::BartonBandis {
            assert!(
                harness.query_by_label_contains("Derived: JRCn =").is_some(),
                "Barton-Bandis should display derived JRCn, JCSn"
            );
        }
    }
}

/// Typing passes through "Soil 1", the name of another material, on the way to "Soil 12". The
/// assignments of the two materials must not be merged at that moment.
#[test]
fn renaming_a_material_in_the_dialog_keeps_assignments() {
    let mut app = SlipSurfaceApp::default();
    app.load_project(acads_1c_project(), None, "Loaded ACADS 1(c)");
    app.dialogs.materials_open = true;
    let before = app.doc.project.clone();

    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut SlipSurfaceApp| {
                app.dialogs.show_all(
                    ui.ctx(),
                    &mut app.doc,
                    None,
                    &app.worker,
                    &mut app.status_message,
                );
            },
            app,
        );
    harness.run_steps(3);
    harness.get_by_label("Soil 2").click();
    harness.run_steps(3);
    harness
        .get_by(|n| {
            n.role() == egui::accesskit::Role::TextInput && n.value().as_deref() == Some("Soil 2")
        })
        .focus();
    harness.run_steps(2);
    harness.key_press(egui::Key::End);
    harness.key_press(egui::Key::Backspace);
    harness.run_steps(2);
    for ch in ["1", "2"] {
        harness.event(egui::Event::Text(ch.to_string()));
        harness.run_steps(2);
    }

    let project = &harness.state().doc.project;
    assert_eq!(project.materials[1].name, "Soil 12");
    assert_eq!(project.materials[0].name, "Soil 1");
    for (old, new) in before.assignments.iter().zip(&project.assignments) {
        let expected = if old.material == "Soil 2" {
            "Soil 12"
        } else {
            old.material.as_str()
        };
        assert_eq!(new.material, expected);
    }
    project.validate().unwrap();
}

#[test]
fn drawing_a_support_needs_a_support_type_and_uses_the_active_one() {
    let mut app = SlipSurfaceApp::default();
    app.cad.tool = ss2d_ui::cad::CadTool::DrawSupport;
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut SlipSurfaceApp| {
                ss2d_ui::modeler::show_modeler(
                    ui,
                    &mut app.doc,
                    &mut app.cad,
                    &mut app.status_message,
                );
            },
            app,
        );
    let draw = |harness: &mut Harness<'_, SlipSurfaceApp>| {
        for pos in [egui::pos2(400.0, 300.0), egui::pos2(500.0, 420.0)] {
            harness.event(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                harness.event(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                harness.step();
            }
        }
    };
    harness.run_steps(2);
    draw(&mut harness);
    assert!(harness.state().doc.project.supports.is_empty());
    assert!(harness.state().status_message.contains("support type"));

    for name in ["Nail A", "Nail B"] {
        harness
            .state_mut()
            .doc
            .project
            .support_types
            .push(ss2d_core::SupportType {
                name: name.to_string(),
                ..Default::default()
            });
    }
    harness.state_mut().cad.active_support_type_idx = 1;
    draw(&mut harness);
    let supports = &harness.state().doc.project.supports;
    assert_eq!(supports.len(), 1);
    assert_eq!(supports[0].support_type, "Nail B");
}

/// Each Enter in the coordinate box adds one point; an empty one finishes the line. A user
/// surface drawn from right to left is stored left to right.
#[test]
fn typed_coordinates_draw_a_line_and_an_empty_enter_finishes_it() {
    let mut app = SlipSurfaceApp::default();
    app.cad.tool = ss2d_ui::cad::CadTool::DrawUserSurface;
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut SlipSurfaceApp| {
                ss2d_ui::modeler::show_modeler(
                    ui,
                    &mut app.doc,
                    &mut app.cad,
                    &mut app.status_message,
                );
            },
            app,
        );
    harness.run_steps(2);
    for typed in ["30,10", "10,0"] {
        harness.state_mut().cad.coord_input = typed.to_string();
        harness.run_steps(2);
        harness
            .get_by(move |n| {
                n.role() == egui::accesskit::Role::TextInput && n.value().as_deref() == Some(typed)
            })
            .focus();
        harness.run_steps(2);
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
    }
    assert_eq!(harness.state().cad.draft_pts.len(), 2);

    harness.key_press(egui::Key::Enter);
    harness.run_steps(2);
    assert_eq!(
        harness.state().doc.project.surfaces.user_surface,
        Some(vec![Point2::new(10.0, 0.0), Point2::new(30.0, 10.0)])
    );
}

/// A value outside the range of its input field, for example from a file, stays as it is until
/// the user edits it.
#[test]
fn looking_at_the_settings_does_not_change_the_project() {
    let mut app = SlipSurfaceApp::default();
    app.doc.project.methods.n_slices = 3;
    app.dialogs.project_settings_open = true;
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut SlipSurfaceApp| {
                app.dialogs.show_all(
                    ui.ctx(),
                    &mut app.doc,
                    None,
                    &app.worker,
                    &mut app.status_message,
                );
            },
            app,
        );
    harness.run_steps(3);
    harness.get_by_label("Methods").click();
    harness.run_steps(3);
    assert_eq!(harness.state().doc.project.methods.n_slices, 3);
    assert!(!harness.state().doc.is_dirty());
}

#[test]
fn looking_at_the_coordinate_table_does_not_change_the_project() {
    let mut app = SlipSurfaceApp::default();
    app.dialogs.coord_table_open = true;
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 800.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut SlipSurfaceApp| {
                app.dialogs.show_all(
                    ui.ctx(),
                    &mut app.doc,
                    None,
                    &app.worker,
                    &mut app.status_message,
                );
            },
            app,
        );
    harness.run_steps(3);
    for tab in ["Water", "Crack", "User"] {
        harness.get_by_label(tab).click();
        harness.run_steps(3);
        assert!(!harness.state().doc.is_dirty(), "{tab}");
    }

    harness.get_by_label("Water").click();
    harness.run_steps(3);
    harness.get_by_label("+ Add Point").click();
    harness.run_steps(3);
    let water = harness.state().doc.project.water_table.clone();
    assert_eq!(water.map(|pts| pts.len()), Some(1));
    harness.get_by_label("X").click();
    harness.run_steps(3);
    assert_eq!(harness.state().doc.project.water_table, None);
}
