//! `ssiq-report`: Pure-Rust professional A4 engineering PDF report generator with bundled
//! Source Sans 3 TrueType fonts and headless vector figure rendering (`slipsurface.report.pdf`).

use {
    ab_glyph as _, chrono as _, contour as _, earcutr as _, flate2 as _, image as _, lopdf as _,
    owned_ttf_parser as _, pdf_writer as _, printpdf as _, ssiq_geometry as _, ssiq_lem as _,
    ssiq_materials as _, tiny_skia as _,
};
#[cfg(test)]
use {float_cmp as _, serde_json as _, tempfile as _};

pub mod figures;
pub mod fonts;
pub mod layout;
pub mod pdf;

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ssiq_optimizer::AnalysisResults;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ReportError {
    #[error(transparent)]
    Core(#[from] ssiq_core::CoreError),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("Font error: {0}")]
    Font(String),

    #[error("PDF generation error: {0}")]
    Pdf(String),
}

pub type Result<T> = std::result::Result<T, ReportError>;

/// Configurable report sections, metadata, and target FoS threshold (`slipsurface.report.pdf.ReportOptions`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportOptions {
    pub title: String,
    pub project: String,
    pub analysis: String,
    pub author: String,
    pub checker: String,
    pub company: String,
    pub report_no: String,
    pub date: String,
    pub target_fs: Option<f64>,
    pub toc: bool,
    pub model: bool,
    pub materials: bool,
    pub settings: bool,
    pub loads: bool,
    pub results: bool,
    pub global_figure: bool,
    pub method_figures: bool,
    pub support_forces: bool,
    pub slice_table: bool,
    pub coordinates: bool,
    pub model_file: String,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self {
            title: "Slope Stability Analysis Report".to_string(),
            project: String::new(),
            analysis: String::new(),
            author: String::new(),
            checker: String::new(),
            company: String::new(),
            report_no: String::new(),
            date: String::new(),
            target_fs: Some(1.5),
            toc: true,
            model: true,
            materials: true,
            settings: true,
            loads: true,
            results: true,
            global_figure: true,
            method_figures: true,
            support_forces: true,
            slice_table: true,
            coordinates: false,
            model_file: String::new(),
        }
    }
}

/// Optional pre-rendered PNG figures embedded into the PDF report (`slipsurface.report.pdf.ReportFigures`).
#[derive(Debug, Clone, Default)]
pub struct ReportFigures {
    pub model: Option<Vec<u8>>,
    pub global_min: Option<Vec<u8>>,
    pub methods: BTreeMap<String, Vec<u8>>,
}

/// Build an A4 engineering PDF report at `path`, returning the page count (`slipsurface.report.pdf.build_pdf`).
pub fn build_pdf(
    results: &AnalysisResults,
    path: impl AsRef<Path>,
    options: &ReportOptions,
    figures: &ReportFigures,
) -> Result<usize> {
    pdf::write_report_pdf(results, path.as_ref(), options, figures)
}
