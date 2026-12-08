//! Modal & non-modal engineering dialogs (`slipsurface.ui.dialogs`).
//!
//! Phase 2 implementation target: Project Settings, Materials, Water/Ru/B-bar, Seismic,
//! Tension Crack, Loads, Supports/Patterns/Facings, Surface Options, Compute Progress,
//! Coordinate Table, Information Viewer, Rhai Scripting Console, PDF Report Export, and Updater.

#[derive(Debug, Clone, Default)]
pub struct DialogHub {
    pub project_settings_open: bool,
    pub materials_open: bool,
    pub surface_options_open: bool,
    pub scripting_open: bool,
    pub info_viewer_open: bool,
    pub report_export_open: bool,
}
