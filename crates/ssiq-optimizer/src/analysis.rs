//! Multi-method project analysis orchestrator (`slipsurface.analysis.run_analysis`).

use indexmap::IndexMap;
use ssiq_core::{LemMethod, Project};
use ssiq_geometry::SlopeGeometry;

use crate::progress::ProgressCallback;
use crate::{OptimizerError, Result, SearchResult};

/// Aggregated multi-method analysis output (`slipsurface.analysis.AnalysisResults`).
#[derive(Debug, Clone)]
pub struct AnalysisResults {
    pub project: Project,
    pub geometry: SlopeGeometry,
    pub results: IndexMap<LemMethod, SearchResult>,
    pub errors: IndexMap<LemMethod, String>,
    pub elapsed_secs: f64,
    pub finished_at: String,
}

impl AnalysisResults {
    /// Governing `(method, result)` with the lowest converged positive Factor of Safety.
    pub fn global_minimum(&self) -> Option<(LemMethod, &SearchResult)> {
        self.results
            .iter()
            .filter(|(_, r)| r.lem.ok() && r.fos.is_finite())
            .min_by(|(_, a), (_, b)| a.fos.total_cmp(&b.fos))
            .map(|(m, r)| (*m, r))
    }
}

/// Execute all selected LEM methods (and governing `±kv` vertical seismic directions) for `project`.
///
/// Phase 2 implementation target: `slipsurface/analysis.py::run_analysis`.
pub fn run_analysis(
    project: &Project,
    _progress: Option<ProgressCallback<'_>>,
) -> Result<AnalysisResults> {
    project.validate()?;
    Err(OptimizerError::NoAdmissibleSurface(
        "Phase 2 skeleton: run_analysis pending implementation".to_string(),
    ))
}

/// Governing vertical seismic direction lines (`slipsurface.analysis.governing_kv_lines`).
///
/// Phase 2 implementation target: `slipsurface/analysis.py::governing_kv_lines`.
pub fn governing_kv_lines(
    project: &Project,
    results: &IndexMap<LemMethod, SearchResult>,
) -> Vec<String> {
    if !(project.seismic.both_vertical && project.seismic.kv != 0.0) {
        return Vec::new();
    }
    let mut lines = Vec::new();
    for (method, res) in results {
        if let Some(gkv) = res.kv {
            let sense = if gkv > 0.0 {
                "upward"
            } else if gkv < 0.0 {
                "downward"
            } else {
                "zero"
            };
            lines.push(format!(
                "Critical vertical - {}: kv = {gkv} ({sense})",
                method.display_name()
            ));
        }
    }
    lines
}

/// Engineering cautions and kinematic notes on analysis results (`slipsurface.analysis.method_notes`).
///
/// Phase 2 implementation target: `slipsurface/analysis.py::method_notes`.
pub fn method_notes(_results: &AnalysisResults) -> Vec<String> {
    Vec::new()
}

/// Format the plain-text Information Viewer analysis report (`slipsurface.analysis.report_text`).
///
/// Phase 2 implementation target: `slipsurface/analysis.py::report_text`.
pub fn report_text(results: &AnalysisResults) -> String {
    ssiq_lem::text_report::format_project_header(&results.project)
}
