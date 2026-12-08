//! A4 PDF document builder (cover page, TOC, numbered sections, vector FS bar chart, appendices).
//!
//! Phase 2 implementation target: `slipsurface/report/pdf.py::build_pdf`.

use std::path::Path;

use ssiq_optimizer::AnalysisResults;

use crate::{ReportError, ReportFigures, ReportOptions, Result};

pub fn write_report_pdf(
    _results: &AnalysisResults,
    _path: &Path,
    _options: &ReportOptions,
    _figures: &ReportFigures,
) -> Result<usize> {
    crate::fonts::validate_bundled_fonts()?;
    Err(ReportError::Pdf(
        "Phase 2 skeleton: write_report_pdf pending implementation".to_string(),
    ))
}
