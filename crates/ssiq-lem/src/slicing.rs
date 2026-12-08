//! Vertical slicing and column weight / centroid integration (`slipsurface.lem.slicing`).

use serde::{Deserialize, Serialize};
use ssiq_core::{
    FailureDirection, GroundwaterMethod, SlipSurfaceDef, SupportForceInfo, TensionCrackHit,
    GAMMA_W_DEFAULT,
};
use ssiq_geometry::{SlipSurface, SlopeGeometry};
use ssiq_materials::EvaluatedMaterial;

use crate::loads::{LoadSet, TensionCrack};
use crate::{LemError, Result};

/// Configuration for vertical slice generation (`slipsurface.lem.slicing.SliceOptions`).
#[derive(Debug, Clone)]
pub struct SliceOptions {
    pub n_slices: usize,
    pub n_sub: usize,
    pub gamma_w: f64,
    pub pore: GroundwaterMethod,
    pub ru: f64,
    pub kh: f64,
    pub kv: f64,
    pub direction: FailureDirection,
    pub min_depth: f64,
    pub loads: Option<LoadSet>,
    pub crack: Option<TensionCrack>,
}

impl Default for SliceOptions {
    fn default() -> Self {
        Self {
            n_slices: 30,
            n_sub: 24,
            gamma_w: GAMMA_W_DEFAULT,
            pore: GroundwaterMethod::WaterTable,
            ru: 0.0,
            kh: 0.0,
            kv: 0.0,
            direction: FailureDirection::Auto,
            min_depth: 0.0,
            loads: None,
            crack: None,
        }
    }
}

/// Complete discretized vertical slice ensemble for one trial slip surface (`slipsurface.lem.slicing.SliceSet`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SliceSet {
    pub xl: Vec<f64>,
    pub xr: Vec<f64>,
    pub xm: Vec<f64>,
    pub b: Vec<f64>,
    pub y_base: Vec<f64>,
    pub y_top: Vec<f64>,
    pub y_top_bound: Vec<f64>,
    pub alpha: Vec<f64>,
    pub l: Vec<f64>,
    pub w: Vec<f64>,
    pub u: Vec<f64>,
    pub u_excess: Vec<f64>,
    pub sigma_v_eff: Vec<f64>,
    pub mat_idx: Vec<usize>,
    pub surface: SlipSurfaceDef,
    pub x_exit: f64,
    pub x_entry: f64,
    /// `-1` for right-to-left movement toward `-x`; `+1` for mirrored left-to-right movement toward `+x`.
    pub direction: i32,
    pub y_cg: Vec<f64>,
    pub kh: f64,
    pub kv: f64,
    pub qx_a: Vec<f64>,
    pub qy_a: Vec<f64>,
    pub m_a: Vec<f64>,
    pub qx_p: Vec<f64>,
    pub qy_p: Vec<f64>,
    pub m_p: Vec<f64>,
    pub support_forces: Vec<SupportForceInfo>,
    pub crack: Option<TensionCrackHit>,
}

impl SliceSet {
    #[inline]
    pub fn n(&self) -> usize {
        self.b.len()
    }

    #[inline]
    pub fn is_circular(&self) -> bool {
        self.surface.is_circular()
    }
}

/// Discretize `surf` against `geom` and `materials` into a `SliceSet`.
///
/// Phase 2 implementation target: `slipsurface/lem/slicing.py::make_slices`.
pub fn make_slices(
    _geom: &SlopeGeometry,
    _surf: &dyn SlipSurface,
    _materials: &indexmap::IndexMap<String, EvaluatedMaterial>,
    _opts: &SliceOptions,
) -> Result<SliceSet> {
    Err(LemError::Slicing(
        "Phase 2 skeleton: make_slices pending implementation".to_string(),
    ))
}
