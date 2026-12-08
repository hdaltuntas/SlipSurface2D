//! Differential Evolution global optimizer with Sobol quasi-Monte-Carlo population initialization.

/// Configuration parameters for a Differential Evolution run.
#[derive(Debug, Clone, Copy)]
pub struct DeConfig {
    pub popsize: usize,
    pub maxiter: usize,
    pub tol: f64,
    pub seed: Option<u64>,
}
