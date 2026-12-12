//! Headless batch analysis shared by the GUI executable (`--batch`) and the console
//! executable `slipsurface2d-cli`.

use std::path::Path;

use ssiq_core::Project;
use ssiq_optimizer::{report_text, run_analysis};
use ssiq_report::{build_pdf, ReportFigures, ReportOptions};

/// Analyse `project_path`, print the text report to stdout and, if `pdf_path` is given, export
/// the PDF report. Errors go to stderr. Returns the process exit code: 0 on success, 1 when the
/// project cannot be loaded or the analysis or PDF export fails.
pub fn run_batch(project_path: &Path, pdf_path: Option<&Path>) -> i32 {
    let project = match Project::load(project_path) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("error: failed to load {}: {err}", project_path.display());
            return 1;
        }
    };
    let results = match run_analysis(&project, None) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("error: analysis failed: {err}");
            return 1;
        }
    };
    println!("{}", report_text(&results));
    if let Some(pdf_path) = pdf_path {
        let opts = ReportOptions {
            project: project.summary.title.clone(),
            author: project.summary.author.clone(),
            company: project.summary.company.clone(),
            ..ReportOptions::default()
        };
        match build_pdf(&results, pdf_path, &opts, &ReportFigures::default()) {
            Ok(pages) => {
                eprintln!("Exported {pages}-page PDF report to {}", pdf_path.display());
            }
            Err(err) => {
                eprintln!("error: PDF export failed: {err}");
                return 1;
            }
        }
    }
    0
}
