//! `ssiq-lem`: Vertical slicing, groundwater pore pressures (`water_table` + `Hu`, `Ru`, `B-bar`,
//! ponded water, tension-crack water), external loads & supports/facings, all 9 Limit Equilibrium
//! solvers, multi-method surface runner, and engineering text report formatting.

use {chrono as _, itertools as _, nalgebra as _, rayon as _};
#[cfg(test)]
use {float_cmp as _, serde_json as _, tempfile as _};

pub mod loads;
pub mod pore_pressure;
pub mod runner;
pub mod slicing;
pub mod solvers;
pub mod text_report;

use serde::{Deserialize, Serialize};
use ssiq_core::LemMethod;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LemError {
    #[error(transparent)]
    Core(#[from] ssiq_core::CoreError),

    #[error(transparent)]
    Geometry(#[from] ssiq_geometry::GeometryError),

    #[error(transparent)]
    Material(#[from] ssiq_materials::MaterialError),

    #[error("{0}")]
    Slicing(String),

    #[error("{0}")]
    Solver(String),
}

pub type Result<T> = std::result::Result<T, LemError>;

/// Converged (or failed) Limit Equilibrium solver result (`slipsurface.lem.bishop.LEMResult`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LemResult {
    pub fos: f64,
    pub method: LemMethod,
    pub converged: bool,
    pub iterations: usize,
    pub m_alpha_min: f64,
    pub message: String,
    pub lam: f64,
    pub admissible: bool,
    pub issue: String,
    pub force_residual: f64,
    pub moment_residual: f64,
    pub janbu_f0: f64,
    pub base_normal_eff: Vec<f64>,
    pub base_shear_mob: Vec<f64>,
    pub interslice_e: Vec<f64>,
    pub interslice_x: Vec<f64>,
    pub thrust_y: Vec<f64>,
    pub thrust_ratio: Vec<f64>,
}

impl LemResult {
    pub fn failed(method: LemMethod, iterations: usize, message: impl Into<String>) -> Self {
        Self {
            fos: f64::NAN,
            method,
            converged: false,
            iterations,
            m_alpha_min: f64::NAN,
            message: message.into(),
            lam: f64::NAN,
            admissible: true,
            issue: String::new(),
            force_residual: f64::NAN,
            moment_residual: f64::NAN,
            janbu_f0: f64::NAN,
            base_normal_eff: Vec::new(),
            base_shear_mob: Vec::new(),
            interslice_e: Vec::new(),
            interslice_x: Vec::new(),
            thrust_y: Vec::new(),
            thrust_ratio: Vec::new(),
        }
    }

    #[inline]
    pub fn ok(&self) -> bool {
        self.converged && self.fos.is_finite() && self.fos > 0.0
    }
}

pub use loads::{LoadSet, TensionCrack};
pub use runner::{analyze_surface, SolverOptions};
pub use slicing::{make_slices, SliceOptions, SliceSet};
