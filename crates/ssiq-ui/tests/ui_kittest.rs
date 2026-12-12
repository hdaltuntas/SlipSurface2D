use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use ssiq_core::{examples::acads_2b_project, LemMethod, MaterialModel};
use ssiq_optimizer::run_analysis;
use ssiq_ui::{SlipSurfaceApp, WorkspaceMode};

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
            ssiq_ui::modeler::show_modeler(
                ui,
                &mut app.doc,
                &mut app.cad,
                &mut app.status_message,
            );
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

    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_accessibility_check(false)
        .build_ui(|ui| {
            ssiq_ui::interpret::show_interpret(
                ui,
                &app.doc,
                &mut app.cad,
                app.results.as_ref(),
                &mut app.active_method,
                &mut app.slice_plot_kind,
                &mut app.dialogs.info_viewer_open,
                &mut app.dialogs.report_export_open,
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
            let expected_label = format!("{}:", ssiq_ui::theme::ui_safe_text(row.label));
            assert!(
                harness.query_by_label_contains(&expected_label).is_some(),
                "model {:?} missing parameter label {:?}",
                model,
                expected_label
            );
        }

        if !matches!(model, MaterialModel::MohrCoulomb | MaterialModel::HardeningSoil) {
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
