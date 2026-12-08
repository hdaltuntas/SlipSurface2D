//! Engineering plain-text summary & Info Viewer report formatter (`slipsurface.analysis.report_text`).

use ssiq_core::Project;

/// Format the project header & settings summary section for the Information Viewer.
///
/// Phase 2 implementation target: `slipsurface/analysis.py::report_text`.
pub fn format_project_header(project: &Project) -> String {
    format!(
        "SlipSurfaceIQ LE — Analysis Report\n{}\nProject      : {}\n",
        "=".repeat(60),
        project.summary.title
    )
}
