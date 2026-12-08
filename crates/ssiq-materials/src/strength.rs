//! Shear-strength evaluation context and 70° friction angle cap (`slipsurface.materials.models._clip_friction`).

/// Local slice-base state passed to a material strength evaluator.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StrengthContext {
    /// Trial effective normal stress on the slice base [kPa].
    pub sigma_n_eff: f64,
    /// Reference effective vertical overburden stress [kPa] (required for SHANSEP).
    pub sigma_v_eff: Option<f64>,
    /// Slice-base midpoint elevation `y` [m] (required for `UDG` and SHANSEP OCR profiles).
    pub elevation_y: Option<f64>,
}

/// Instantaneous Mohr-Coulomb tangent `(c_inst, tan_phi_inst)` at a given normal stress.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InstantaneousStrength {
    pub c: f64,
    pub tan_phi: f64,
}

/// Cap instantaneous friction angle at `max_phi_deg` (Slide2 convention: 70°) and clamp cohesion `>= 0`.
#[inline]
pub fn clip_friction(tau: f64, slope: f64, sigma_n: f64, max_phi_deg: f64) -> InstantaneousStrength {
    let cap = max_phi_deg.to_radians().tan();
    let tan_phi = slope.clamp(0.0, cap);
    let c = (tau - sigma_n * tan_phi).max(0.0);
    InstantaneousStrength { c, tan_phi }
}
