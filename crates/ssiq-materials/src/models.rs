//! Pre-validated runtime strength evaluators for all 12 `MaterialModel` keys (`slipsurface.materials.models`).

use ssiq_core::{MaterialModel, MaterialSpec};

use crate::strength::{InstantaneousStrength, StrengthContext};
use crate::Result;

/// Compiled material ready for vectorized or per-slice evaluation inside the LEM solvers.
///
/// Phase 2 implementation target: `slipsurface/materials/models.py` (including Balmer 500-point
/// Generalized Hoek-Brown table, SHANSEP OCR elevation profile, Barton-Bandis scale correction,
/// SANISAND state parameter, Power-Law, Power-Curve, and CNI Rock Mass tangents).
#[derive(Debug, Clone)]
pub struct EvaluatedMaterial {
    pub spec: MaterialSpec,
    pub gamma_sat_eff: f64,
    pub nonlinear: bool,
    pub total_stress: bool,
    pub uses_water: bool,
}

impl EvaluatedMaterial {
    pub fn from_spec(spec: MaterialSpec) -> Result<Self> {
        spec.validate()?;
        let model = spec.model;
        let total_stress = model.is_total_stress();
        let nonlinear = model.is_nonlinear();
        let uses_water = match model {
            MaterialModel::Undrained | MaterialModel::UndrainedDepth => false,
            _ => spec.use_water,
        };
        let gamma_sat_eff = spec.effective_gamma_sat();
        Ok(Self {
            spec,
            gamma_sat_eff,
            nonlinear,
            total_stress,
            uses_water,
        })
    }

    /// Evaluate instantaneous `(c, tan_phi)` at `ctx`.
    pub fn evaluate(&self, _ctx: StrengthContext) -> InstantaneousStrength {
        match self.spec.model {
            MaterialModel::MohrCoulomb | MaterialModel::HardeningSoil => InstantaneousStrength {
                c: self.spec.c,
                tan_phi: self.spec.phi.to_radians().tan(),
            },
            MaterialModel::Undrained => InstantaneousStrength {
                c: self.spec.su,
                tan_phi: 0.0,
            },
            _ => InstantaneousStrength {
                c: self.spec.c,
                tan_phi: self.spec.phi.to_radians().tan(),
            },
        }
    }
}
