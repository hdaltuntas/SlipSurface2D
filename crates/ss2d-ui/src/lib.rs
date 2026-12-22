//! `ss2d-ui`: Pure-Rust native desktop 2D CAD Modeler & Interpret application (`eframe` / `egui`).

pub mod cad;
pub mod dialogs;
pub mod document;
pub mod interpret;
pub mod modeler;
pub mod prefs;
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

/// A file/window action that would discard unsaved project changes.
#[derive(Debug, Clone)]
enum PendingAction {
    New,
    Open(PathBuf),
    ImportDxf {
        project: Project,
        message: String,
        warnings: Vec<String>,
    },
    OpenExample(Project, String),
    Close,
}

impl PendingAction {
    fn description(&self) -> String {
        match self {
            Self::New => "Creating a new project".to_string(),
            Self::Open(path) => format!("Opening {}", path.display()),
            Self::ImportDxf { .. } => "Replacing the model with the imported DXF".to_string(),
            Self::OpenExample(_, name) => format!("Loading the example \"{name}\""),
            Self::Close => "Closing SlipSurface2D".to_string(),
        }
    }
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
    /// True when the project's analysis inputs changed after `results` was computed.
    pub results_stale: bool,
    last_stale_check: Option<u64>,
    pending_action: Option<PendingAction>,
    /// Warnings of the last DXF import, shown until the user closes them.
    import_warnings: Vec<String>,
    last_focus: Option<egui::Id>,
    force_close: bool,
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
            results_stale: false,
            last_stale_check: None,
            pending_action: None,
            import_warnings: Vec::new(),
            last_focus: None,
            force_close: false,
        }
    }
}

impl SlipSurfaceApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        install_bundled_fonts(&cc.egui_ctx);
        let mut app = Self {
            theme: prefs::load_theme(),
            ..Self::default()
        };
        if let Some((author, checker, company)) = prefs::load_report_identity() {
            app.dialogs.report_opts.author = author;
            app.dialogs.report_opts.checker = checker;
            app.dialogs.report_opts.company = company;
        }
        app.theme.apply(&cc.egui_ctx);

        if let Some(path) = initial_path {
            match Project::load(&path) {
                Ok(project) => {
                    app.load_project(
                        project,
                        Some(path.clone()),
                        format!("Loaded {}", path.display()),
                    );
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
        self.reset_views();
        self.status_message = label.into();
    }

    /// Replace the model with an imported one as an undoable edit. The document loses its file
    /// path, so that saving cannot overwrite the previous project file by accident.
    fn import_model(&mut self, project: Project, message: String, warnings: Vec<String>) {
        self.doc.end_edit_group();
        self.doc.edit("Import DXF", |p| *p = project);
        self.doc.end_edit_group();
        self.doc.path = None;
        self.reset_views();
        self.import_warnings = warnings;
        self.status_message = message;
    }

    /// Drop results and view state that belong to the previous model.
    fn reset_views(&mut self) {
        // A running analysis is for the replaced model: stop it and never show its results
        self.worker.cancel();
        self.worker = worker::AnalysisWorker::new();
        self.dialogs.forget_project();
        self.import_warnings.clear();
        self.results = None;
        self.results_stale = false;
        self.last_stale_check = Some(self.doc.revision());
        self.active_method = None;
        self.cad.invalidate_contour_cache();
        self.cad.draft_pts.clear();
        self.cad.selected_slice = None;
        self.cad.selected_item = None;
        self.cad.note_drag = None;
        self.cad.note_editor = None;
        self.cad.fit_requested = true;
        self.mode = WorkspaceMode::Modeler;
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
                            "Analysis complete in {:.2} s — Governing: {} FS = {:.3} ({})",
                            res.elapsed_secs,
                            gm.display_name(),
                            gr.fos,
                            res.governing_basis()
                        )
                    } else if let Some(m) = res.project.methods.governing {
                        format!(
                            "Analysis finished in {:.2} s; the governing method, {}, gave no FS.",
                            res.elapsed_secs,
                            m.display_name()
                        )
                    } else {
                        format!(
                            "Analysis finished in {:.2} s (no converged methods).",
                            res.elapsed_secs
                        )
                    };
                    self.active_method = res.global_minimum().map(|(m, _)| m);
                    self.results = Some(res);
                    // The document may have been edited while the worker was running; force a
                    // fresh comparison instead of assuming the new results are current.
                    self.results_stale = false;
                    self.last_stale_check = None;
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

    /// Re-check whether the stored results still match the project after an edit.
    ///
    /// This is only done when `Document::revision` changes, so serializing the project for the
    /// comparison does not run every frame.
    fn refresh_result_staleness(&mut self) {
        let revision = self.doc.revision();
        if self.last_stale_check == Some(revision) {
            return;
        }
        self.last_stale_check = Some(revision);
        self.results_stale = match &self.results {
            None => false,
            Some(results) => match (
                self.doc.project.analysis_inputs(),
                results.project.analysis_inputs(),
            ) {
                (Ok(current), Ok(analysed)) => current != analysed,
                _ => true,
            },
        };
    }

    /// Ask for confirmation before an action that would discard unsaved changes.
    fn request_action(&mut self, action: PendingAction, ctx: &egui::Context) {
        if self.doc.is_dirty() {
            self.pending_action = Some(action);
        } else {
            self.execute_action(action, Some(ctx));
        }
    }

    fn execute_action(&mut self, action: PendingAction, ctx: Option<&egui::Context>) {
        match action {
            PendingAction::New => {
                self.load_project(empty_project(), None, "Created new empty project");
            }
            PendingAction::Open(path) => match Project::load(&path) {
                Ok(project) => {
                    let message = format!("Opened {}", path.display());
                    self.load_project(project, Some(path), message);
                }
                Err(err) => self.status_message = format!("Open failed: {err}"),
            },
            PendingAction::ImportDxf {
                project,
                message,
                warnings,
            } => {
                self.import_model(project, message, warnings);
            }
            PendingAction::OpenExample(project, name) => {
                self.load_project(project, None, format!("Loaded example: {name}"));
            }
            PendingAction::Close => {
                self.force_close = true;
                if let Some(ctx) = ctx {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    /// Save the current document, asking for a path when it has none. Returns false on cancel/error.
    fn save_document(&mut self) -> bool {
        let path = if let Some(path) = self.doc.path.clone() {
            Some(path)
        } else {
            rfd::FileDialog::new()
                .add_filter("SlipSurface2D Project", &["slp.json", "json"])
                .set_file_name("project.slp.json")
                .save_file()
        };
        let Some(path) = path else {
            return false;
        };
        match self.doc.project.save(&path) {
            Ok(()) => {
                self.doc.path = Some(path.clone());
                self.doc.mark_clean();
                self.status_message = format!("Saved {}", path.display());
                true
            }
            Err(err) => {
                self.status_message = format!("Save failed: {err}");
                false
            }
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if self.force_close {
            return;
        }
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if close_requested && self.doc.is_dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.pending_action.is_none() {
                self.pending_action = Some(PendingAction::Close);
            }
        }
    }

    fn show_unsaved_changes_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending_action.clone() else {
            return;
        };
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Decision {
            Save,
            Discard,
            Cancel,
        }
        let mut decision = None;

        egui::Modal::new(egui::Id::unique("unsaved_changes_modal")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.heading("Unsaved Changes");
            ui.label(format!(
                "\"{}\" has unsaved changes.",
                self.doc.project.name()
            ));
            ui.label(format!("{} will discard them.", action.description()));
            if self.status_message.starts_with("Save failed") {
                ui.colored_label(
                    egui::Color32::from_rgb(0xb9, 0x1c, 0x1c),
                    &self.status_message,
                );
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Save and Continue").clicked() {
                    decision = Some(Decision::Save);
                }
                if ui.button("Discard Changes").clicked() {
                    decision = Some(Decision::Discard);
                }
                if ui.button("Cancel").clicked() {
                    decision = Some(Decision::Cancel);
                }
            });
        });

        match decision {
            None => self.pending_action = Some(action),
            Some(Decision::Cancel) => {
                self.pending_action = None;
                self.status_message = "Action cancelled; unsaved changes kept.".to_string();
            }
            Some(Decision::Discard) => {
                self.pending_action = None;
                self.execute_action(action, Some(ctx));
            }
            Some(Decision::Save) => {
                if self.save_document() {
                    self.pending_action = None;
                    self.execute_action(action, Some(ctx));
                } else {
                    self.pending_action = Some(action);
                }
            }
        }
    }

    fn show_import_warnings(&mut self, ctx: &egui::Context) {
        if self.import_warnings.is_empty() {
            return;
        }
        let mut close = false;
        egui::Modal::new(egui::Id::unique("dxf_import_warnings")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.heading("DXF Import Warnings");
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for warning in &self.import_warnings {
                        ui.label(format!("• {warning}"));
                    }
                    if let Some(b) = ss2d_core::BBox::from_points(&self.doc.project.external) {
                        ui.add_space(6.0);
                        ui.label(format!(
                            "Imported model size: {:.2} m × {:.2} m. Check that this is right.",
                            b.max_x - b.min_x,
                            b.max_y - b.min_y
                        ));
                    }
                });
            ui.add_space(6.0);
            close = ui.button("OK").clicked();
        });
        if close {
            self.import_warnings.clear();
        }
    }

    /// Split undo steps where a user gesture starts or ends. `frame_end` is false at the start of
    /// a frame, before any widget can edit the document.
    fn update_edit_group(&mut self, ctx: &egui::Context, frame_end: bool) {
        if frame_end {
            let pointer_down = ctx.input(|i| i.pointer.any_down());
            if !pointer_down && !ctx.egui_wants_keyboard_input() {
                self.doc.end_edit_group();
            }
            return;
        }
        let focus = ctx.memory(|m| m.focused());
        if ctx.input(|i| i.pointer.any_pressed()) || focus != self.last_focus {
            self.doc.end_edit_group();
        }
        self.last_focus = focus;
    }

    fn show_note_editor(&mut self, ctx: &egui::Context) {
        let Some(editor) = self.cad.note_editor.clone() else {
            return;
        };
        let mut text = editor.text.clone();
        let mut save = false;
        let mut cancel = false;

        egui::Modal::new(egui::Id::unique("note_text_editor")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.heading("Edit Note Text");
            ui.add(
                egui::TextEdit::multiline(&mut text)
                    .desired_width(380.0)
                    .desired_rows(3),
            );
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    save = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

        if save {
            let text = if text.trim().is_empty() {
                "Note".to_string()
            } else {
                text.trim().to_string()
            };
            match editor.item {
                crate::cad::DocItem::Note(index) => {
                    self.doc.edit("Edit Note Text", |p| {
                        if let Some(annotation) = p.annotations.get_mut(index) {
                            annotation.text = text;
                        }
                    });
                }
                crate::cad::DocItem::ResultNote(index) => {
                    self.doc.edit("Edit Result Note Text", |p| {
                        if let Some(annotation) = p.result_annotations.get_mut(index) {
                            annotation.text = text;
                        }
                    });
                }
                _ => {}
            }
            self.cad.note_editor = None;
            self.status_message = "Note text updated.".to_string();
        } else if cancel {
            self.cad.note_editor = None;
        } else {
            self.cad.note_editor = Some(crate::cad::NoteEditor {
                item: editor.item,
                text,
            });
        }
    }

    fn show_stale_results_banner(&mut self, ui: &mut egui::Ui) {
        if self.mode != WorkspaceMode::Interpret || !self.results_stale {
            return;
        }
        let ctx = ui.ctx().clone();
        egui::Panel::top("stale_results_banner").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    egui::Color32::from_rgb(0xd9, 0x77, 0x06),
                    "The model changed after this analysis; the displayed results may be outdated.",
                );
                if ui
                    .add_enabled(!self.worker.is_running(), egui::Button::new("Recompute"))
                    .clicked()
                {
                    self.start_compute(&ctx);
                }
                if ui.button("Discard Results").clicked() {
                    self.results = None;
                    self.results_stale = false;
                    self.active_method = None;
                    self.cad.invalidate_contour_cache();
                    self.cad.selected_slice = None;
                    self.status_message = "Outdated analysis results discarded.".to_string();
                }
            });
        });
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input()
            || self.pending_action.is_some()
            || self.cad.note_editor.is_some()
            || !self.import_warnings.is_empty()
        {
            return;
        }

        let (
            undo,
            redo,
            save,
            compute,
            interpret,
            info,
            report,
            fullscreen,
            zoom_all,
            osnap,
            grid,
            ortho,
            snap,
            delete,
        ) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(egui::Key::Z),
                i.modifiers.command && i.key_pressed(egui::Key::Y),
                i.modifiers.command && i.key_pressed(egui::Key::S),
                i.key_pressed(egui::Key::F5),
                i.key_pressed(egui::Key::F6),
                i.key_pressed(egui::Key::F10),
                i.modifiers.command && i.key_pressed(egui::Key::P),
                i.key_pressed(egui::Key::F11),
                i.key_pressed(egui::Key::F2),
                i.key_pressed(egui::Key::F3),
                i.key_pressed(egui::Key::F7),
                i.key_pressed(egui::Key::F8),
                i.key_pressed(egui::Key::F9),
                i.key_pressed(egui::Key::Delete),
            )
        });

        if undo {
            if let Some(lbl) = self.doc.undo() {
                self.status_message = format!("Undo: {lbl}");
            }
        }
        if redo {
            if let Some(lbl) = self.doc.redo() {
                self.status_message = format!("Redo: {lbl}");
            }
        }
        if save {
            self.save_document();
        }
        if compute {
            self.start_compute(ctx);
        }
        if interpret {
            if self.results.is_some() {
                self.mode = WorkspaceMode::Interpret;
            } else {
                self.status_message =
                    "No analysis results yet; compute the model first.".to_string();
            }
        }
        if info && self.results.is_some() {
            self.dialogs.info_viewer_open = true;
        }
        if report {
            if self.results.is_some() {
                self.dialogs.report_export_open = true;
            } else {
                self.status_message =
                    "No analysis results yet; compute the model first.".to_string();
            }
        }
        if fullscreen {
            let is_fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!is_fullscreen));
        }
        if zoom_all {
            self.cad.fit_requested = true;
        }
        if osnap {
            self.cad.osnap_enabled = !self.cad.osnap_enabled;
            self.status_message = format!("OSNAP {}", on_off(self.cad.osnap_enabled));
        }
        if grid {
            self.cad.grid_enabled = !self.cad.grid_enabled;
            self.status_message = format!("GRID {}", on_off(self.cad.grid_enabled));
        }
        if ortho {
            self.cad.ortho_enabled = !self.cad.ortho_enabled;
            self.status_message = format!("ORTHO {}", on_off(self.cad.ortho_enabled));
        }
        if snap {
            self.cad.snap_enabled = !self.cad.snap_enabled;
            self.status_message = format!("SNAP {}", on_off(self.cad.snap_enabled));
        }
        if delete {
            self.delete_selected_note();
        }
    }

    fn delete_selected_note(&mut self) {
        match self.cad.selected_item {
            Some(crate::cad::DocItem::Note(index))
                if index < self.doc.project.annotations.len() =>
            {
                self.doc.edit("Delete Note", |p| {
                    p.annotations.remove(index);
                });
                self.cad.selected_item = None;
                self.status_message = "Note deleted.".to_string();
            }
            Some(crate::cad::DocItem::ResultNote(index))
                if index < self.doc.project.result_annotations.len() =>
            {
                self.doc.edit("Delete Result Note", |p| {
                    p.result_annotations.remove(index);
                });
                self.cad.selected_item = None;
                self.status_message = "Result note deleted.".to_string();
            }
            _ => {}
        }
    }

    fn show_menu_and_toolbar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New Empty Project").clicked() {
                    self.request_action(PendingAction::New, &ctx);
                    ui.close();
                }
                if ui.button("Open Project (.slp.json)...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("SlipSurface2D Project", &["json", "slp.json"])
                        .pick_file()
                    {
                        self.request_action(PendingAction::Open(path), &ctx);
                    }
                    ui.close();
                }
                if ui.button("Save").clicked() {
                    self.save_document();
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
                            self.request_action(
                                PendingAction::OpenExample(factory(), (*name).to_string()),
                                &ctx,
                            );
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
                                self.request_action(
                                    PendingAction::ImportDxf {
                                        project: proj,
                                        message: msg,
                                        warnings,
                                    },
                                    &ctx,
                                );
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
                    prefs::save_theme(self.theme);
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

fn on_off(value: bool) -> &'static str {
    if value {
        "on"
    } else {
        "off"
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
        self.update_edit_group(&ctx, false);
        self.poll_worker();
        self.handle_shortcuts(&ctx);
        self.handle_close_request(&ctx);

        egui::Panel::top("top_bar").show(ui, |ui| {
            self.show_menu_and_toolbar(ui);
        });

        self.show_stale_results_banner(ui);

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
                    &mut self.doc,
                    &mut self.cad,
                    self.results.as_ref(),
                    &mut self.active_method,
                    &mut self.slice_plot_kind,
                    &mut self.dialogs.info_viewer_open,
                    &mut self.dialogs.report_export_open,
                    &mut self.status_message,
                );
            }
        });

        // Edits made inside the central panel are picked up for the next frame.
        self.refresh_result_staleness();

        self.dialogs.show_all(
            &ctx,
            &mut self.doc,
            self.results.as_ref(),
            &self.worker,
            &mut self.status_message,
        );
        self.show_note_editor(&ctx);
        self.show_unsaved_changes_dialog(&ctx);
        self.show_import_warnings(&ctx);
        self.update_edit_group(&ctx, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2d_geometry::SlopeGeometry;

    fn fake_results(project: &Project) -> AnalysisResults {
        AnalysisResults {
            project: project.clone(),
            geometry: SlopeGeometry::from_project(project).expect("test geometry"),
            results: Default::default(),
            errors: Default::default(),
            warnings: Default::default(),
            elapsed_secs: 0.0,
            finished_at: String::new(),
        }
    }

    #[test]
    fn dxf_import_can_be_undone_and_forgets_the_file_path() {
        let mut app = SlipSurfaceApp::default();
        app.doc.path = Some(PathBuf::from("original.slp.json"));
        let original = app.doc.project.clone();
        app.execute_action(
            PendingAction::ImportDxf {
                project: ss2d_core::examples::acads_1c_project(),
                message: "Imported".to_string(),
                warnings: vec!["DXF has no units".to_string()],
            },
            None,
        );
        assert_ne!(app.doc.project, original);
        assert!(app.doc.is_dirty());
        assert_eq!(app.doc.path, None);
        assert_eq!(app.import_warnings.len(), 1);

        assert!(app.doc.undo().is_some());
        assert_eq!(app.doc.project, original);
    }

    #[test]
    fn replacing_the_model_drops_the_running_analysis_and_the_report_title() {
        let mut app = SlipSurfaceApp::default();
        app.dialogs.report_opts.project = "Typed for the old model".to_string();
        app.dialogs.report_opts.author = "Engineer".to_string();
        app.worker
            .start(app.doc.project.clone(), egui::Context::default());

        app.load_project(ss2d_core::examples::acads_1c_project(), None, "Opened");

        assert!(!app.worker.is_running());
        assert!(app.worker.take_result().is_none());
        assert!(app.dialogs.report_opts.project.is_empty());
        assert_eq!(app.dialogs.report_opts.author, "Engineer");
    }

    #[test]
    fn analysis_inputs_change_marks_results_stale_but_display_edits_do_not() {
        let mut app = SlipSurfaceApp::default();
        app.results = Some(fake_results(&app.doc.project));
        app.last_stale_check = None;
        app.refresh_result_staleness();
        assert!(!app.results_stale);

        app.doc
            .edit("display", |p| p.display.show_grid = !p.display.show_grid);
        app.refresh_result_staleness();
        assert!(
            !app.results_stale,
            "display-only changes must not invalidate analysis results"
        );

        app.doc.edit("material", |p| p.materials[0].c += 1.0);
        app.refresh_result_staleness();
        assert!(
            app.results_stale,
            "material changes must mark the analysis results as stale"
        );
    }
}
