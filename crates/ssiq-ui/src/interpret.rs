//! Interpret post-processing workspace layout (`slipsurface.ui.interpret`).

use eframe::egui;

use crate::document::Document;

pub fn show_interpret_placeholder(ui: &mut egui::Ui, doc: &Document) {
    ui.vertical_centered(|ui| {
        ui.add_space(24.0);
        ui.heading("Interpret Results Workspace");
        ui.label(format!(
            "Active project: {} (selected methods: {})",
            doc.project.name(),
            doc.project.methods.methods.len()
        ));
    });
}
