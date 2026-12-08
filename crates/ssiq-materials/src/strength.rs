//! Shear-strength evaluation context and 70° friction angle cap (`slipsurface.materials.models._clip_friction`).

use serde::{Deserialize, Serialize};

/// Default maximum instantaneous friction angle [deg] for curved strength envelopes (Slide2 convention).
pub const MAX_FRICTION_ANGLE_DEG: f64 = 70.0;

/// Local slice-base state passed to a material strength evaluator.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct StrengthContext {
    /// Trial effective normal stress on the slice base [kPa].
    pub sigma_n_eff: f64,
    /// Reference effective vertical overburden stress [kPa] (required for SHANSEP).
    pub sigma_v_eff: Option<f64>,
    /// Slice-base midpoint elevation `y` [m] (required for `UDG` and SHANSEP OCR profiles).
    pub elevation_y: Option<f64>,
}

impl StrengthContext {
    /// Context with only effective base normal stress `sigma_n_eff` [kPa].
    #[inline]
    pub const fn new(sigma_n_eff: f64) -> Self {
        Self {
            sigma_n_eff,
            sigma_v_eff: None,
            elevation_y: None,
        }
    }

    /// Context populated with slice-base normal stress, effective vertical overburden stress, and base midpoint elevation.
    #[inline]
    pub const fn at_slice(sigma_n_eff: f64, sigma_v_eff: f64, elevation_y: f64) -> Self {
        Self {
            sigma_n_eff,
            sigma_v_eff: Some(sigma_v_eff),
            elevation_y: Some(elevation_y),
        }
    }

    /// Attach reference effective vertical stress `sigma_v_eff` [kPa] (used by SHANSEP).
    #[inline]
    pub const fn with_sigma_v(mut self, sigma_v_eff: f64) -> Self {
        self.sigma_v_eff = Some(sigma_v_eff);
        self
    }

    /// Attach slice-base midpoint elevation `y` [m] (used by `UDG` and SHANSEP OCR profiles).
    #[inline]
    pub const fn with_elevation(mut self, elevation_y: f64) -> Self {
        self.elevation_y = Some(elevation_y);
        self
    }
}

/// Instantaneous Mohr-Coulomb tangent `(c_inst, tan_phi_inst)` at a given normal stress.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct InstantaneousStrength {
    pub c: f64,
    pub tan_phi: f64,
}

impl InstantaneousStrength {
    #[inline]
    pub const fn new(c: f64, tan_phi: f64) -> Self {
        Self { c, tan_phi }
    }

    /// Shear resistance `[kPa]` along the instantaneous tangent line at `sigma_n_eff`: `c + sigma_n_eff * tan_phi`.
    #[inline]
    pub fn shear_at(self, sigma_n_eff: f64) -> f64 {
        self.c + sigma_n_eff * self.tan_phi
    }

    /// Instantaneous friction angle `[deg]`: `atan(tan_phi)`.
    #[inline]
    pub fn phi_deg(self) -> f64 {
        self.tan_phi.atan().to_degrees()
    }
}

/// NaN-propagating lower clamp matching `numpy.maximum(x, floor)`.
#[inline]
pub(crate) fn np_max(x: f64, floor: f64) -> f64 {
    if x.is_nan() {
        f64::NAN
    } else if x > floor {
        x
    } else {
        floor
    }
}

/// NaN-propagating upper clamp matching `numpy.minimum(x, ceil)`.
#[inline]
pub(crate) fn np_min(x: f64, ceil: f64) -> f64 {
    if x.is_nan() {
        f64::NAN
    } else if x < ceil {
        x
    } else {
        ceil
    }
}

/// Cap instantaneous friction angle at `max_phi_deg` (Slide2 convention: 70°) and clamp cohesion `>= 0`.
#[inline]
pub fn clip_friction(tau: f64, slope: f64, sigma_n: f64, max_phi_deg: f64) -> InstantaneousStrength {
    if tau.is_nan() || slope.is_nan() || sigma_n.is_nan() || max_phi_deg.is_nan() {
        return InstantaneousStrength {
            c: f64::NAN,
            tan_phi: f64::NAN,
        };
    }
    let cap = max_phi_deg.to_radians().tan();
    let tan_phi = slope.clamp(0.0, cap);
    let c = np_max(tau - sigma_n * tan_phi, 0.0);
    InstantaneousStrength { c, tan_phi }
}
