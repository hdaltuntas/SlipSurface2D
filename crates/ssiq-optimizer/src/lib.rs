//! `ssiq-optimizer`: Differential Evolution + Nelder-Mead critical slip surface search (circular,
//! piecewise-linear polyline, and clamped B-spline), slip-centre FS contour map generation,
//! progress callbacks, and full project multi-method analysis orchestration.

use {
    chrono as _, contour as _, rand as _, rand_chacha as _, rand_distr as _, rayon as _,
    ssiq_materials as _,
};
#[cfg(test)]
use {float_cmp as _, serde_json as _, tempfile as _};

pub mod analysis;
pub mod circular;
pub mod contour_grid;
pub mod de;
pub mod nelder_mead;
pub mod noncircular;
pub mod progress;

use serde::{Deserialize, Serialize};
use ssiq_core::{LemMethod, SlipSurfaceDef};
use ssiq_lem::{LemResult, SliceOptions, SliceSet, SolverOptions};
use thiserror::Error;

pub const PENALTY: f64 = 1.0e9;

#[derive(Debug, Error)]
pub enum OptimizerError {
    #[error(transparent)]
    Core(#[from] ssiq_core::CoreError),

    #[error(transparent)]
    Geometry(#[from] ssiq_geometry::GeometryError),

    #[error(transparent)]
    Material(#[from] ssiq_materials::MaterialError),

    #[error(transparent)]
    Lem(#[from] ssiq_lem::LemError),

    #[error("Search cancelled by user")]
    Cancelled,

    #[error("{0}")]
    NoAdmissibleSurface(String),
}

pub type Result<T> = std::result::Result<T, OptimizerError>;

/// Search surface family (`"circular"`, `"polyline"`, `"spline"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SearchSurfaceKind {
    Circular,
    Polyline,
    Spline,
}

/// Complete configuration for a single-method critical surface search (`slipsurface.optimizer.search.SearchSettings`).
#[derive(Debug, Clone)]
pub struct SearchSettings {
    pub method: LemMethod,
    pub surface_kind: SearchSurfaceKind,
    pub n_slices: usize,
    pub popsize: usize,
    pub maxiter: usize,
    pub tol: f64,
    pub seed: Option<u64>,
    pub theta_deg: (f64, f64),
    pub n_ctrl: usize,
    pub convex_only: bool,
    pub check_admissibility: bool,
    pub left_range: Option<(f64, f64)>,
    pub right_range: Option<(f64, f64)>,
    pub min_chord: f64,
    pub slice_opts: SliceOptions,
    pub solver_opts: SolverOptions,
    pub polish: bool,
    pub keep_top: usize,
}

/// Sampled admissible circle centre `(xc, yc, r, fos)` for the slip-centre FS contour map.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrialCircleSample {
    pub xc: f64,
    pub yc: f64,
    pub r: f64,
    pub fos: f64,
}

/// Result of searching (or evaluating a user surface) for one LEM method (`slipsurface.optimizer.search.SearchResult`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResult {
    pub surface: SlipSurfaceDef,
    pub fos: f64,
    pub lem: LemResult,
    pub slices: SliceSet,
    pub n_evals: usize,
    pub top: Vec<(f64, SlipSurfaceDef)>,
    pub message: String,
    pub method: LemMethod,
    pub kv: Option<f64>,
    pub centres: Vec<TrialCircleSample>,
}

pub use analysis::{
    governing_kv_lines, method_notes, report_text, run_analysis, AnalysisResults,
};
pub use contour_grid::FsContourGrid;
pub use progress::{ProgressCallback, SearchStage, SearchStatus};
