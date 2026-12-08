//! Native desktop binary entry point for SlipSurfaceIQ-LE (`slipsurfaceiq-le`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use eframe::egui;
use ssiq_core::APP_VERSION;
use ssiq_ui::SlipSurfaceApp;

fn main() -> eframe::Result {
    let initial_path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .filter(|p| p.is_file());

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("SlipSurfaceIQ LE {APP_VERSION}"))
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([800.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "SlipSurfaceIQ LE",
        native_options,
        Box::new(move |cc| Ok(Box::new(SlipSurfaceApp::new(cc, initial_path)))),
    )
}
