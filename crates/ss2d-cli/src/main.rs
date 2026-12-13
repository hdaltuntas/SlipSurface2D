//! Console executable `slipsurface2d-cli`: headless batch analysis for terminals and scripts.
//!
//! Unlike the GUI executable `slipsurface2d`, this binary uses the console subsystem on
//! Windows, so shells wait for it, show its output in order and report its exit code. It does
//! not link eframe/egui or any windowing/graphics dependency.

use std::path::PathBuf;

use clap::Parser;
use ss2d_batch::run_batch;
use ss2d_core::APP_VERSION;

#[derive(Debug, Parser)]
#[command(
    name = "slipsurface2d-cli",
    version = APP_VERSION,
    about = "SlipSurface2D batch analysis: analyse a project and print the text report"
)]
struct Cli {
    /// `.slp.json` project file to analyse.
    project: PathBuf,

    /// Also export the PDF engineering report to this path.
    #[arg(long)]
    pdf: Option<PathBuf>,
}

fn main() {
    let cli = Cli::parse();
    std::process::exit(run_batch(&cli.project, cli.pdf.as_deref()));
}
