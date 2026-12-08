//! Live search progress reporting & cooperative cancellation (`slipsurface.optimizer.search`).

use ssiq_core::LemMethod;

/// Current phase of a critical surface search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchStage {
    UserSurface,
    Presearch,
    Evolution,
    Polish,
    Vertices,
    Refine,
    Final,
}

/// Live search telemetry displayed in the Compute Progress dialog.
#[derive(Debug, Clone)]
pub struct SearchStatus {
    pub method: LemMethod,
    pub method_index: usize,
    pub n_methods: usize,
    pub n_slices: usize,
    pub stage: SearchStage,
    pub generation: usize,
    pub maxiter: usize,
    pub evaluated: usize,
    pub valid: usize,
    pub rejected: usize,
    pub best_fos: f64,
    pub current_fos: f64,
    pub kv: f64,
}

/// Callback invoked during optimization; returning `true` cancels the search (`SearchCancelled`).
pub type ProgressCallback<'a> = &'a mut dyn FnMut(&SearchStatus) -> bool;
