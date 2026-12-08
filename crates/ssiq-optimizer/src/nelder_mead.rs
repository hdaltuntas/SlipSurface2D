//! Nelder-Mead downhill simplex local refinement and adaptive polyline vertex simplex builder
//! (`slipsurface.optimizer.search._polyline_simplex`).

/// Configuration parameters for Nelder-Mead simplex polish.
#[derive(Debug, Clone, Copy)]
pub struct NelderMeadConfig {
    pub xatol: f64,
    pub fatol: f64,
    pub maxiter: usize,
}

impl Default for NelderMeadConfig {
    fn default() -> Self {
        Self {
            xatol: 1e-4,
            fatol: 1e-6,
            maxiter: 600,
        }
    }
}
