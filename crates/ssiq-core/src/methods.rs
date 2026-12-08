//! Limit Equilibrium Methods (all 9 solvers) and GLE interslice force functions (all 4 shapes).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Equilibrium satisfaction classification for a Limit Equilibrium Method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EquilibriumKind {
    Moment,
    Force,
    ForceCorrected,
    ForceAndMoment,
}

impl EquilibriumKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Moment => "moment",
            Self::Force => "force",
            Self::ForceCorrected => "force (corrected)",
            Self::ForceAndMoment => "force and moment",
        }
    }
}

/// All 9 Limit Equilibrium Methods supported by SlipSurfaceIQ-LE (`slipsurface.lem.METHODS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LemMethod {
    /// Simplified Bishop (1955) — circular surfaces only.
    #[serde(rename = "bishop")]
    Bishop,
    /// U.S. Army Corps of Engineers #1 (chord inclination).
    #[serde(rename = "corps1")]
    Corps1,
    /// U.S. Army Corps of Engineers #2 (ground surface inclination).
    #[serde(rename = "corps2")]
    Corps2,
    /// General Limit Equilibrium / Morgenstern-Price (1965).
    #[serde(rename = "gle")]
    Gle,
    /// Janbu Simplified (force equilibrium, `X = 0`).
    #[serde(rename = "janbu_simplified")]
    JanbuSimplified,
    /// Janbu Corrected (`f0 * F_Janbu`, Janbu 1973).
    #[serde(rename = "janbu_corrected")]
    JanbuCorrected,
    /// Lowe-Karafiath (1960) (mean of ground and base inclination).
    #[serde(rename = "lowe_karafiath")]
    LoweKarafiath,
    /// Ordinary / Fellenius / Swedish method (moment form for circles, force form otherwise).
    #[serde(rename = "ordinary")]
    Ordinary,
    /// Spencer (1967) (parallel interslice forces, `f(x) = 1`).
    #[serde(rename = "spencer")]
    Spencer,
}

impl LemMethod {
    /// All 9 LEM methods in canonical catalogue order.
    pub const ALL: [Self; 9] = [
        Self::Bishop,
        Self::Corps1,
        Self::Corps2,
        Self::Gle,
        Self::JanbuSimplified,
        Self::JanbuCorrected,
        Self::LoweKarafiath,
        Self::Ordinary,
        Self::Spencer,
    ];

    /// Default methods enabled on a new project (`["bishop", "janbu_simplified", "spencer"]`).
    pub const DEFAULT_SELECTION: [Self; 3] = [Self::Bishop, Self::JanbuSimplified, Self::Spencer];

    /// JSON / CLI key matching `slipsurface.lem.METHODS`.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Bishop => "bishop",
            Self::Corps1 => "corps1",
            Self::Corps2 => "corps2",
            Self::Gle => "gle",
            Self::JanbuSimplified => "janbu_simplified",
            Self::JanbuCorrected => "janbu_corrected",
            Self::LoweKarafiath => "lowe_karafiath",
            Self::Ordinary => "ordinary",
            Self::Spencer => "spencer",
        }
    }

    /// Human-readable display name matching `slipsurface.lem.method_name`.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Bishop => "Bishop simplified",
            Self::Corps1 => "Corps of Engineers #1",
            Self::Corps2 => "Corps of Engineers #2",
            Self::Gle => "GLE/Morgenstern-Price",
            Self::JanbuSimplified => "Janbu simplified",
            Self::JanbuCorrected => "Janbu corrected",
            Self::LoweKarafiath => "Lowe-Karafiath",
            Self::Ordinary => "Ordinary/Fellenius",
            Self::Spencer => "Spencer",
        }
    }

    /// Catalogue `circular_only` flag (`slipsurface.lem.METHODS[k][2]`).
    ///
    /// Note: in `run_analysis`, `Bishop` is skipped on non-circular surfaces while `Ordinary`
    /// has a planar/non-circular force-equilibrium fallback in `slipsurface.lem.bishop.ordinary`.
    pub const fn is_circular_catalogue_flag(self) -> bool {
        matches!(self, Self::Bishop | Self::Ordinary)
    }

    /// True if the solver strictly requires a circular slip surface (`Bishop`).
    pub const fn requires_circular_surface(self) -> bool {
        matches!(self, Self::Bishop)
    }

    pub const fn equilibrium_kind(self) -> EquilibriumKind {
        match self {
            Self::Bishop | Self::Ordinary => EquilibriumKind::Moment,
            Self::JanbuSimplified | Self::Corps1 | Self::Corps2 | Self::LoweKarafiath => {
                EquilibriumKind::Force
            }
            Self::JanbuCorrected => EquilibriumKind::ForceCorrected,
            Self::Spencer | Self::Gle => EquilibriumKind::ForceAndMoment,
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == key)
    }
}

impl fmt::Display for LemMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// All 4 GLE / Morgenstern-Price interslice force functions (`slipsurface.lem.gle.interslice_function`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IntersliceFunction {
    #[serde(rename = "constant")]
    Constant,
    #[default]
    #[serde(rename = "half-sine")]
    HalfSine,
    #[serde(rename = "clipped-sine")]
    ClippedSine,
    #[serde(rename = "trapezoidal")]
    Trapezoidal,
}

impl IntersliceFunction {
    pub const ALL: [Self; 4] = [
        Self::Constant,
        Self::HalfSine,
        Self::ClippedSine,
        Self::Trapezoidal,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Constant => "constant",
            Self::HalfSine => "half-sine",
            Self::ClippedSine => "clipped-sine",
            Self::Trapezoidal => "trapezoidal",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Constant => "Constant",
            Self::HalfSine => "Half-sine",
            Self::ClippedSine => "Clipped-sine",
            Self::Trapezoidal => "Trapezoidal",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.key() == key)
    }

    /// Evaluate `f(t)` for normalized coordinate `t = (x - x0) / (x_n - x0)` in `[0, 1]`
    /// (`slipsurface.lem.gle.interslice_function`).
    pub fn evaluate(self, t: f64, start: f64, end: f64) -> f64 {
        match self {
            Self::Constant => 1.0,
            Self::HalfSine => (std::f64::consts::PI * t).sin(),
            Self::ClippedSine => {
                let a0 = start.clamp(0.0, 1.0).asin();
                let a1 = std::f64::consts::PI - end.clamp(0.0, 1.0).asin();
                (a0 + (a1 - a0) * t).sin()
            }
            Self::Trapezoidal => (t.min(1.0 - t) / 0.25).clamp(0.0, 1.0),
        }
    }
}

impl fmt::Display for IntersliceFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}
