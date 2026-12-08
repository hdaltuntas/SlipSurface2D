//! Engineering units and physical constants for SlipSurfaceIQ-LE.
//!
//! Conventions:
//! - Lengths: metres (`m`), `x` positive right, `y` positive upward.
//! - Forces (per unit out-of-plane width): `kN/m` (or `kN` for discrete unspaced elements).
//! - Stresses / pressures / cohesion: `kPa` (`kN/m²`).
//! - Unit weights: `kN/m³`.
//! - Moments (per unit width): `kN·m/m`.
//! - Angles: degrees (`°`) in user specifications; radians in internal trigonometry.

use serde::{Deserialize, Serialize};

/// Default unit weight of water [kN/m³] (`slipsurface.lem.slicing.GAMMA_W`).
pub const GAMMA_W_DEFAULT: f64 = 9.81;

/// Unit system identifier (`GeneralSettings.units`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UnitSystem(pub String);

impl Default for UnitSystem {
    fn default() -> Self {
        Self::metric()
    }
}

impl UnitSystem {
    /// Standard metric unit system (`"metric"` — kN, kPa, m).
    pub fn metric() -> Self {
        Self("metric".to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_metric(&self) -> bool {
        self.0 == "metric"
    }

    pub fn length_unit(&self) -> &'static str {
        "m"
    }

    pub fn force_unit(&self) -> &'static str {
        "kN"
    }

    pub fn line_force_unit(&self) -> &'static str {
        "kN/m"
    }

    pub fn stress_unit(&self) -> &'static str {
        "kPa"
    }

    pub fn unit_weight_unit(&self) -> &'static str {
        "kN/m³"
    }

    pub fn moment_unit(&self) -> &'static str {
        "kN·m/m"
    }

    pub fn display_summary(&self) -> &'static str {
        "Metric (kN, kPa, m)"
    }
}
