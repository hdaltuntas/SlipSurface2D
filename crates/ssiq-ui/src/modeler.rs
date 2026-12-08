//! Modeler CAD workspace layout (`slipsurface.ui.modeler`).

use eframe::egui;

use crate::document::Document;

pub fn show_modeler_placeholder(ui: &mut egui::Ui, doc: &Document) {
    ui.vertical_centered(|ui| {
        ui.add_space(24.0);
        ui.heading("2D CAD Modeler Workspace");
        ui.label(format!(
            "Active project: {} ({} material(s), {} external boundary vertices)",
            doc.project.name(),
            doc.project.materials.len(),
            doc.project.external.len()
        ));
    });
}
