//! `ssiq-ui`: Pure-Rust native desktop 2D CAD Modeler & Interpret application (`eframe` / `egui`).

// Pre-wired Phase 2 crate dependencies so parallel crate authors do not need to edit Cargo.toml.
use {
    ab_glyph as _, arboard as _, chrono as _, clap as _, contour as _, directories as _,
    earcutr as _, egui_extras as _, egui_plot as _, image as _, log as _, parking_lot as _,
    rfd as _, serde as _, serde_json as _, ssiq_exchange as _, ssiq_geometry as _, ssiq_lem as _,
    ssiq_materials as _, ssiq_optimizer as _, tempfile as _, thiserror as _, tiny_skia as _,
    webbrowser as _,
};
#[cfg(test)]
use egui_kittest as _;

pub mod cad;
pub mod dialogs;
pub mod document;
pub mod interpret;
pub mod modeler;
pub mod theme;

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use ssiq_core::{empty_project, Project, APP_VERSION};
use ssiq_report::fonts::{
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

/// Root `eframe::App` state for SlipSurfaceIQ-LE.
pub struct SlipSurfaceApp {
    pub doc: Document,
    pub mode: WorkspaceMode,
    pub theme: UiTheme,
    pub cad: cad::CadState,
    pub dialogs: dialogs::DialogHub,
    pub status_message: String,
}

impl Default for SlipSurfaceApp {
    fn default() -> Self {
        Self {
            doc: Document::new(empty_project()),
            mode: WorkspaceMode::Modeler,
            theme: UiTheme::Light,
            cad: cad::CadState::default(),
            dialogs: dialogs::DialogHub::default(),
            status_message: "Ready".to_string(),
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
                    app.status_message = format!("Loaded {}", path.display());
                }
                Err(err) => {
                    app.status_message = format!("Failed to open {}: {err}", path.display());
                }
            }
        }
        app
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
        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(format!("SlipSurfaceIQ LE {APP_VERSION}"));
                ui.separator();
                ui.selectable_value(&mut self.mode, WorkspaceMode::Modeler, "Modeler");
                ui.selectable_value(&mut self.mode, WorkspaceMode::Interpret, "Interpret");
                ui.separator();
                let theme_label = match self.theme {
                    UiTheme::Light => "Dark Theme",
                    UiTheme::Dark => "Light Theme",
                };
                if ui.button(theme_label).clicked() {
                    self.theme = self.theme.toggled();
                    self.theme.apply(ui.ctx());
                }
            });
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
            WorkspaceMode::Modeler => modeler::show_modeler_placeholder(ui, &self.doc),
            WorkspaceMode::Interpret => interpret::show_interpret_placeholder(ui, &self.doc),
        });
    }
}
