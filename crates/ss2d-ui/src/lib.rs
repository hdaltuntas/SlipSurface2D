//! `ss2d-ui`: Pure-Rust native desktop 2D CAD Modeler & Interpret application (`eframe` / `egui`).

#[cfg(test)]
use egui_kittest as _;
use {
    ab_glyph as _, arboard as _, chrono as _, clap as _, contour as _, directories as _,
    egui_extras as _, image as _, log as _, ss2d_lem as _, ss2d_materials as _, tempfile as _,
    thiserror as _, tiny_skia as _, webbrowser as _,
};

pub mod batch;
pub mod cad;
pub mod dialogs;
pub mod document;
pub mod interpret;
pub mod modeler;
pub mod theme;
pub mod worker;

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use ss2d_core::examples::{acads_1a_project, EXAMPLES};
use ss2d_core::{empty_project, LemMethod, Project, APP_VERSION};
use ss2d_exchange::dxf_io::{export_dxf, import_dxf};
use ss2d_optimizer::AnalysisResults;
use ss2d_report::fonts::{
    SOURCE_SANS_3_BOLD, SOURCE_SANS_3_ITALIC, SOURCE_SANS_3_REGULAR, SOURCE_SANS_3_SEMIBOLD,
};

pub use document::Document;
pub use theme::UiTheme;

/// Active top-level workspace mode (`Modeler` vs `Interpret`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkspaceMode {
    #[default]
    Modeler,
    Interpret,
}

/// Root `eframe::App` state for SlipSurface2D.
pub struct SlipSurfaceApp {
    pub doc: Document,
    pub mode: WorkspaceMode,
    pub theme: UiTheme,
    pub cad: cad::CadState,
    pub dialogs: dialogs::DialogHub,
    pub worker: worker::AnalysisWorker,
    pub results: Option<AnalysisResults>,
    pub active_method: Option<LemMethod>,
    pub slice_plot_kind: interpret::SlicePlotKind,
    pub status_message: String,
}

impl Default for SlipSurfaceApp {
    fn default() -> Self {
        Self {
            doc: Document::new(acads_1a_project()),
            mode: WorkspaceMode::Modeler,
            theme: UiTheme::Light,
            cad: cad::CadState::default(),
            dialogs: dialogs::DialogHub::default(),
            worker: worker::AnalysisWorker::new(),
            results: None,
            active_method: None,
            slice_plot_kind: interpret::SlicePlotKind::BaseStresses,
            status_message: "Ready (loaded ACADS EX1(a) starter model)".to_string(),
        }
    }
}

impl SlipSurfaceApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        install_bundled_fonts(&cc.egui_ctx);
        let mut app = Self::default();
        app.theme.apply(&cc.egui_ctx);

        if let Some(path) = initial_path {
            match Project::load(&path) {
                Ok(project) => {
                    app.doc.set_project(project, Some(path.clone()));
                    app.cad.fit_requested = true;
                    app.status_message = format!("Loaded {}", path.display());
                }
                Err(err) => {
                    app.status_message = format!("Failed to open {}: {err}", path.display());
                }
            }
        }
        app
    }

    pub fn load_project(
        &mut self,
        project: Project,
        path: Option<PathBuf>,
        label: impl Into<String>,
    ) {
        self.doc.set_project(project, path);
        self.results = None;
        self.active_method = None;
        self.cad.invalidate_contour_cache();
        self.cad.draft_pts.clear();
        self.cad.selected_slice = None;
        self.cad.fit_requested = true;
        self.mode = WorkspaceMode::Modeler;
        self.status_message = label.into();
    }

    pub fn start_compute(&mut self, ctx: &egui::Context) {
        if self.worker.is_running() {
            return;
        }
        if let Err(err) = self.doc.project.validate() {
            self.status_message = format!("Cannot compute: {err}");
            return;
        }
        self.status_message = "Running Limit Equilibrium analysis...".to_string();
        self.worker.start(self.doc.project.clone(), ctx.clone());
    }

    fn poll_worker(&mut self) {
        if let Some(outcome) = self.worker.take_result() {
            match outcome {
                Ok(res) => {
                    let msg = if let Some((gm, gr)) = res.global_minimum() {
                        format!(
                            "Analysis complete in {:.2} s — Governing: {} FS = {:.3}",
                            res.elapsed_secs,
                            gm.display_name(),
                            gr.fos
                        )
                    } else {
                        format!(
                            "Analysis finished in {:.2} s (no converged methods).",
                            res.elapsed_secs
                        )
                    };
                    self.active_method = res.global_minimum().map(|(m, _)| m);
                    self.results = Some(res);
                    self.cad.invalidate_contour_cache();
                    self.cad.selected_slice = None;
                    self.mode = WorkspaceMode::Interpret;
                    self.status_message = msg;
                }
                Err(err) => {
                    self.status_message = format!("Analysis stopped: {err}");
                }
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z)) {
            if let Some(lbl) = self.doc.undo() {
                self.status_message = format!("Undo: {lbl}");
            }
        } else if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Y)) {
            if let Some(lbl) = self.doc.redo() {
                self.status_message = format!("Redo: {lbl}");
            }
        }
    }

    fn show_menu_and_toolbar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New Empty Project").clicked() {
                    self.load_project(empty_project(), None, "Created new empty project");
                    ui.close();
                }
                if ui.button("Open Project (.slp.json)...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("SlipSurface2D Project", &["json", "slp.json"])
                        .pick_file()
                    {
                        match Project::load(&path) {
                            Ok(proj) => {
                                let msg = format!("Opened {}", path.display());
                                self.load_project(proj, Some(path), msg);
                            }
                            Err(err) => {
                                self.status_message = format!("Open failed: {err}");
                            }
                        }
                    }
                    ui.close();
                }
                if ui.button("Save").clicked() {
                    if let Some(path) = self.doc.path.clone() {
                        match self.doc.project.save(&path) {
                            Ok(()) => {
                                self.doc.mark_clean();
                                self.status_message = format!("Saved {}", path.display());
                            }
                            Err(err) => self.status_message = format!("Save failed: {err}"),
                        }
                    } else if let Some(path) = rfd::FileDialog::new()
                        .add_filter("SlipSurface2D Project", &["slp.json", "json"])
                        .set_file_name("project.slp.json")
                        .save_file()
                    {
                        match self.doc.project.save(&path) {
                            Ok(()) => {
                                self.doc.path = Some(path.clone());
                                self.doc.mark_clean();
                                self.status_message = format!("Saved {}", path.display());
                            }
                            Err(err) => self.status_message = format!("Save failed: {err}"),
                        }
                    }
                    ui.close();
                }
                if ui.button("Save As...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("SlipSurface2D Project", &["slp.json", "json"])
                        .set_file_name("project.slp.json")
                        .save_file()
                    {
                        match self.doc.project.save(&path) {
                            Ok(()) => {
                                self.doc.path = Some(path.clone());
                                self.doc.mark_clean();
                                self.status_message = format!("Saved {}", path.display());
                            }
                            Err(err) => self.status_message = format!("Save failed: {err}"),
                        }
                    }
                    ui.close();
                }

                ui.separator();
                ui.menu_button("Benchmark Examples (ACADS)", |ui| {
                    for (name, factory) in EXAMPLES {
                        if ui.button(*name).clicked() {
                            self.load_project(factory(), None, format!("Loaded example: {name}"));
                            ui.close();
                        }
                    }
                });

                ui.separator();
                if ui.button("Import DXF...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("AutoCAD DXF", &["dxf"])
                        .pick_file()
                    {
                        match import_dxf(&path) {
                            Ok((proj, warnings)) => {
                                let msg = if warnings.is_empty() {
                                    format!("Imported DXF {}", path.display())
                                } else {
                                    format!(
                                        "Imported DXF {} ({} warning(s))",
                                        path.display(),
                                        warnings.len()
                                    )
                                };
                                self.load_project(proj, None, msg);
                            }
                            Err(err) => self.status_message = format!("DXF import failed: {err}"),
                        }
                    }
                    ui.close();
                }
                if ui.button("Export DXF...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("AutoCAD DXF", &["dxf"])
                        .set_file_name("slope.dxf")
                        .save_file()
                    {
                        match export_dxf(&self.doc.project, &path) {
                            Ok(()) => {
                                self.status_message = format!("Exported DXF {}", path.display())
                            }
                            Err(err) => self.status_message = format!("DXF export failed: {err}"),
                        }
                    }
                    ui.close();
                }
                if ui.button("Export PDF Report...").clicked() {
                    self.dialogs.report_export_open = true;
                    ui.close();
                }
            });

            ui.menu_button("Edit", |ui| {
                if ui
                    .add_enabled(self.doc.can_undo(), egui::Button::new("Undo (Ctrl+Z)"))
                    .clicked()
                {
                    if let Some(lbl) = self.doc.undo() {
                        self.status_message = format!("Undo: {lbl}");
                    }
                    ui.close();
                }
                if ui
                    .add_enabled(self.doc.can_redo(), egui::Button::new("Redo (Ctrl+Y)"))
                    .clicked()
                {
                    if let Some(lbl) = self.doc.redo() {
                        self.status_message = format!("Redo: {lbl}");
                    }
                    ui.close();
                }
                ui.separator();
                if ui.button("Coordinate Table...").clicked() {
                    self.dialogs.coord_table_open = true;
                    ui.close();
                }
            });

            ui.menu_button("Analysis", |ui| {
                if ui.button("Project Settings...").clicked() {
                    self.dialogs.project_settings_open = true;
                    ui.close();
                }
                if ui.button("Define Materials...").clicked() {
                    self.dialogs.materials_open = true;
                    ui.close();
                }
                if ui.button("Surface Options...").clicked() {
                    self.dialogs.surface_options_open = true;
                    ui.close();
                }
                if ui.button("Loads & Supports...").clicked() {
                    self.dialogs.loads_supports_open = true;
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(!self.worker.is_running(), egui::Button::new("Compute"))
                    .clicked()
                {
                    self.start_compute(&ctx);
                    ui.close();
                }
            });

            ui.menu_button("Tools", |ui| {
                if ui.button("Information Viewer").clicked() {
                    self.dialogs.info_viewer_open = true;
                    ui.close();
                }
                if ui.button("Rhai Scripting Console").clicked() {
                    self.dialogs.scripting_open = true;
                    ui.close();
                }
                ui.separator();
                let theme_label = match self.theme {
                    UiTheme::Light => "Switch to Dark Theme",
                    UiTheme::Dark => "Switch to Light Theme",
                };
                if ui.button(theme_label).clicked() {
                    self.theme = self.theme.toggled();
                    self.theme.apply(&ctx);
                    ui.close();
                }
            });
        });

        ui.separator();

        // Main Engineering Toolbar
        ui.horizontal(|ui| {
            ui.strong(format!("SlipSurface2D {APP_VERSION}"));
            ui.separator();
            ui.selectable_value(&mut self.mode, WorkspaceMode::Modeler, "Modeler");
            ui.selectable_value(&mut self.mode, WorkspaceMode::Interpret, "Interpret");
            ui.separator();

            if ui.button("Settings").clicked() {
                self.dialogs.project_settings_open = true;
            }
            if ui.button("Materials").clicked() {
                self.dialogs.materials_open = true;
            }
            if ui.button("Surfaces").clicked() {
                self.dialogs.surface_options_open = true;
            }
            if ui.button("Loads/Supports").clicked() {
                self.dialogs.loads_supports_open = true;
            }
            if ui.button("Coords").clicked() {
                self.dialogs.coord_table_open = true;
            }
            if ui.button("Script").clicked() {
                self.dialogs.scripting_open = true;
            }
            ui.separator();

            let compute_btn = egui::Button::new(
                egui::RichText::new("Compute")
                    .strong()
                    .color(egui::Color32::WHITE),
            )
            .fill(egui::Color32::from_rgb(0x16, 0xa3, 0x4a));
            if ui
                .add_enabled(!self.worker.is_running(), compute_btn)
                .clicked()
            {
                self.start_compute(&ctx);
            }

            if ui
                .add_enabled(self.results.is_some(), egui::Button::new("Info Viewer"))
                .clicked()
            {
                self.dialogs.info_viewer_open = true;
            }
            if ui
                .add_enabled(self.results.is_some(), egui::Button::new("PDF Report"))
                .clicked()
            {
                self.dialogs.report_export_open = true;
            }
        });
    }
}

/// Register bundled Source Sans 3 TrueType fonts into `egui::Context`.
pub fn install_bundled_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "SourceSans3-Regular".to_owned(),
        Arc::new(egui::FontData::from_static(SOURCE_SANS_3_REGULAR)),
    );
    fonts.font_data.insert(
        "SourceSans3-SemiBold".to_owned(),
        Arc::new(egui::FontData::from_static(SOURCE_SANS_3_SEMIBOLD)),
    );
    fonts.font_data.insert(
        "SourceSans3-Bold".to_owned(),
        Arc::new(egui::FontData::from_static(SOURCE_SANS_3_BOLD)),
    );
    fonts.font_data.insert(
        "SourceSans3-Italic".to_owned(),
        Arc::new(egui::FontData::from_static(SOURCE_SANS_3_ITALIC)),
    );

    if let Some(prop) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        prop.insert(0, "SourceSans3-Regular".to_owned());
    }
    if let Some(mono) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        mono.push("SourceSans3-Regular".to_owned());
    }
    ctx.set_fonts(fonts);
}

impl eframe::App for SlipSurfaceApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_worker();
        self.handle_shortcuts(&ctx);

        egui::Panel::top("top_bar").show(ui, |ui| {
            self.show_menu_and_toolbar(ui);
        });

        egui::Panel::bottom("status_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Project: {}{}",
                    self.doc.project.name(),
                    if self.doc.is_dirty() { " *" } else { "" }
                ));
                ui.separator();
                ui.label(&self.status_message);
            });
        });

        egui::CentralPanel::default().show(ui, |ui| match self.mode {
            WorkspaceMode::Modeler => {
                modeler::show_modeler(ui, &mut self.doc, &mut self.cad, &mut self.status_message);
            }
            WorkspaceMode::Interpret => {
                interpret::show_interpret(
                    ui,
                    &self.doc,
                    &mut self.cad,
                    self.results.as_ref(),
                    &mut self.active_method,
                    &mut self.slice_plot_kind,
                    &mut self.dialogs.info_viewer_open,
                    &mut self.dialogs.report_export_open,
                );
            }
        });

        self.dialogs.show_all(
            &ctx,
            &mut self.doc,
            self.results.as_ref(),
            &self.worker,
            &mut self.status_message,
        );
    }
}
