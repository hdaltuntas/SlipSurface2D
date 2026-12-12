//! Native desktop & headless batch CLI entry point for SlipSurface2D (`slipsurface2d`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use clap::Parser;
use eframe::egui;
use ssiq_core::APP_VERSION;
use ssiq_ui::batch::run_batch;
use ssiq_ui::SlipSurfaceApp;

#[derive(Debug, Parser)]
#[command(name = "slipsurface2d", version = APP_VERSION, about = "SlipSurface2D Limit Equilibrium Slope Stability")]
struct Cli {
    /// Optional `.slp.json` project file to open on startup (or analyze in batch mode).
    project: Option<PathBuf>,

    /// Run headless batch analysis and print plain-text summary without launching the GUI.
    #[arg(long)]
    batch: bool,

    /// Export a PDF engineering report to this path (requires `--batch`).
    #[arg(long)]
    pdf: Option<PathBuf>,
}

/// Release builds on Windows use the GUI subsystem and start without a console, so anything
/// written to stdout / stderr would be lost. Attach to the console of the parent process (the
/// terminal the program was started from), so that `--batch` reports, errors, `--help` and
/// `--version` reach it. Started from Explorer there is no parent console and this does nothing;
/// handles already redirected to a file or pipe are kept. Shells still do not wait for a GUI
/// program or report its exit code: scripts should use the console executable
/// `slipsurface2d-cli` instead.
#[cfg(all(windows, not(debug_assertions)))]
fn attach_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    // SAFETY: AttachConsole takes a plain integer and has no preconditions; failure (no parent
    // console, or a console already attached) leaves the process unchanged and is ignored.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() -> eframe::Result {
    #[cfg(all(windows, not(debug_assertions)))]
    if std::env::args_os().len() > 1 {
        attach_parent_console();
    }

    let cli = Cli::parse();

    if cli.batch {
        let Some(path) = cli.project else {
            eprintln!("error: --batch requires a project file path");
            std::process::exit(2);
        };
        std::process::exit(run_batch(&path, cli.pdf.as_deref()));
    }

    let initial_path = cli.project.filter(|p| p.is_file());

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("SlipSurface2D {APP_VERSION}"))
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([800.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "SlipSurface2D",
        native_options,
        Box::new(move |cc| Ok(Box::new(SlipSurfaceApp::new(cc, initial_path)))),
    )
}
