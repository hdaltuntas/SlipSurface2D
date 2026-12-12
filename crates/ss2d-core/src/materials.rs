//! Material strength model catalogue and the 61-field `MaterialSpec`.

use std::fmt;

use indexmap::IndexMap;
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::math::PALETTE;
use crate::serde_helpers::value_to_f64;

/// Format an `f64` compactly with up to 6 significant digits (stripping trailing `.0` on integral floats).
pub(crate) fn fmt_g(val: f64) -> String {
    if !val.is_finite() {
        return val.to_string();
    }
    let abs = val.abs();
    if abs != 0.0 && !(1e-4..1e6).contains(&abs) {
        let s = format!("{val:.5e}");
        return s;
    }
    // Round to 6 significant digits
    if val == 0.0 {
        return "0".to_string();
    }
    let digits = 6_i32 - 1 - abs.log10().floor() as i32;
    if digits <= 0 {
        format!("{:.0}", val)
    } else {
        let formatted = format!("{:.prec$}", val, prec = digits as usize);
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

/// Metadata for a single editable strength parameter row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelParamRow {
    pub attr: &'static str,
    pub label: &'static str,
    pub min: f64,
    pub max: f64,
    pub decimals: u8,
}

/// All material strength model keys.
///
/// Covers all 11 constitutive families across all 12 stored model keys (`UD` constant undrained
/// and `UDG` elevation-dependent undrained, plus `MC`, `SH`, `HS`, `SS`, `PL`, `PC`, `BB`, `CN`, `HB`, `HBD`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MaterialModel {
    /// Mohr-Coulomb (`"MC"`).
    #[default]
    #[serde(rename = "MC")]
    MohrCoulomb,
    /// Undrained / Tresca constant `su` (`"UD"`).
    #[serde(rename = "UD")]
    Undrained,
    /// Undrained linear with elevation `su(y)` (`"UDG"`).
    #[serde(rename = "UDG")]
    UndrainedDepth,
    /// SHANSEP `su = A + S * sigma'_v * OCR(y)^m` (`"SH"`).
    #[serde(rename = "SH")]
    Shansep,
    /// Hardening Soil failure envelope (`"HS"`).
    #[serde(rename = "HS")]
    HardeningSoil,
    /// SANISAND state-dependent approximate peak friction (`"SS"`).
    #[serde(rename = "SS")]
    Sanisand,
    /// Power-law envelope `tau = a * pa * (1 + sigma'_n / pa)^b` (`"PL"`).
    #[serde(rename = "PL")]
    PowerLaw,
    /// Power Curve `tau = a * (sigma'_n + d)^b + c` (`"PC"`).
    #[serde(rename = "PC")]
    PowerCurve,
    /// Barton-Bandis rock joint criterion (`"BB"`).
    #[serde(rename = "BB")]
    BartonBandis,
    /// CNI Rock Mass criterion (`"CN"`).
    #[serde(rename = "CN")]
    CniRockMass,
    /// Generalized Hoek-Brown (2002) (`"HB"`).
    #[serde(rename = "HB")]
    HoekBrown,
    /// Hoek-Brown direct `(mb, s, a)` (`"HBD"`).
    #[serde(rename = "HBD")]
    HoekBrownDirect,
}

impl MaterialModel {
    pub const ALL: [Self; 12] = [
        Self::MohrCoulomb,
        Self::Undrained,
        Self::UndrainedDepth,
        Self::Shansep,
        Self::HardeningSoil,
        Self::Sanisand,
        Self::PowerLaw,
        Self::PowerCurve,
        Self::BartonBandis,
        Self::CniRockMass,
        Self::HoekBrown,
        Self::HoekBrownDirect,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::MohrCoulomb => "MC",
            Self::Undrained => "UD",
            Self::UndrainedDepth => "UDG",
            Self::Shansep => "SH",
            Self::HardeningSoil => "HS",
            Self::Sanisand => "SS",
            Self::PowerLaw => "PL",
            Self::PowerCurve => "PC",
            Self::BartonBandis => "BB",
            Self::CniRockMass => "CN",
            Self::HoekBrown => "HB",
            Self::HoekBrownDirect => "HBD",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::MohrCoulomb => "Mohr-Coulomb",
            Self::Undrained => "Undrained (Tresca)",
            Self::UndrainedDepth => "Undrained – linear with elevation",
            Self::Shansep => "SHANSEP",
            Self::HardeningSoil => "Mohr-Coulomb (HS envelope)",
            Self::Sanisand => "Approximate peak φ (SANISAND)",
            Self::PowerLaw => "Power-law envelope",
            Self::PowerCurve => "Power Curve",
            Self::BartonBandis => "Barton-Bandis",
            Self::CniRockMass => "CNI Rock Mass",
            Self::HoekBrown => "Generalized Hoek-Brown",
            Self::HoekBrownDirect => "Hoek-Brown (mb, s, a)",
        }
    }

    pub const fn formula(self) -> &'static str {
        match self {
            Self::MohrCoulomb => "τ = c′ + σ′n · tan φ′",
            Self::Undrained => "τ = su (total stress; pore pressure not used)",
            Self::UndrainedDepth => "τ = su(y), linear from layer top to bottom (total stress)",
            Self::Shansep => "τ = su = A + S · σ′v · OCR^m",
            Self::HardeningSoil => "τ = c′ + σ′n · tan φ′   (Mohr-Coulomb failure surface)",
            Self::Sanisand => "τ = σ′n tan φ(ψ),  sin φ = 3Mb/(6+Mb),  Mb = M·exp(−nb ψ)",
            Self::PowerLaw => "τ = a · pa · (1 + σ′n/pa)^b",
            Self::PowerCurve => "τ = a · (σ′n + d)^b + c",
            Self::BartonBandis => "τ = σ′n · tan(φr + JRCn · log10(JCSn/σ′n))",
            Self::CniRockMass => "τ = a · σc · ((σn − T0) / σc)^n",
            Self::HoekBrown => "σ1 = σ3 + σci (mb σ3/σci + s)^a   (generalized Hoek-Brown, 2002)",
            Self::HoekBrownDirect => "σ1 = σ3 + σci (mb σ3/σci + s)^a",
        }
    }

    pub const fn is_total_stress(self) -> bool {
        matches!(self, Self::Undrained | Self::UndrainedDepth | Self::Shansep)
    }

    pub const fn is_nonlinear(self) -> bool {
        matches!(
            self,
            Self::Sanisand
                | Self::PowerLaw
                | Self::PowerCurve
                | Self::BartonBandis
                | Self::CniRockMass
                | Self::HoekBrown
                | Self::HoekBrownDirect
        )
    }

    pub const fn note(self) -> &'static str {
        match self {
            Self::UndrainedDepth => {
                "su(y) at the slice base is interpolated linearly; outside the top/bottom elevations the end value is kept."
            }
            Self::Shansep => {
                "A is additive. σ′v = max(W/b − u, 0): effective vertical overburden stress; m is typically 0.75–1. OCR profile: with top elevation > bottom elevation OCR varies linearly with the slice base elevation between them (end values outside); equal elevations = constant OCR. Short-term fill: give this soil a B-bar and flag the fill as loading (Water Parameters), so σ′v excludes the fill weight."
            }
            Self::HardeningSoil => {
                "Limit equilibrium uses only the failure envelope (c′, φ′); the stiffness parameters are stored for reference."
            }
            Self::Sanisand => {
                "The constitutive model is not solved. Peak φ is approximated from triaxial compression with p′ ≈ σ′n; plane strain is not used."
            }
            Self::BartonBandis => {
                "JRCn = JRC0 (Ln/L0)^(−0.02 JRC0), JCSn = JCS0 (Ln/L0)^(−0.03 JRC0); total friction angle ≤ 70°."
            }
            Self::CniRockMass => "Cylwik, Killian & Cicchini (2023). Instantaneous φ ≤ 70°.",
            _ => "",
        }
    }

    pub const fn parameter_rows(self) -> &'static [ModelParamRow] {
        match self {
            Self::MohrCoulomb => &[
                ModelParamRow {
                    attr: "c",
                    label: "Cohesion c (kPa)",
                    min: 0.0,
                    max: 1e6,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "phi",
                    label: "Friction angle φ (°)",
                    min: 0.0,
                    max: 89.9,
                    decimals: 3,
                },
            ],
            Self::Undrained => &[ModelParamRow {
                attr: "su",
                label: "Undrained shear strength su (kPa)",
                min: 0.0,
                max: 1e6,
                decimals: 3,
            }],
            Self::UndrainedDepth => &[
                ModelParamRow {
                    attr: "su_top",
                    label: "Undrained strength at the top elevation (kPa)",
                    min: 0.0,
                    max: 1e6,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "su_bottom",
                    label: "Undrained strength at the bottom elevation (kPa)",
                    min: 0.0,
                    max: 1e6,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "su_y_top",
                    label: "Top elevation (m)",
                    min: -1e6,
                    max: 1e6,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "su_y_bottom",
                    label: "Bottom elevation (m)",
                    min: -1e6,
                    max: 1e6,
                    decimals: 3,
                },
            ],
            Self::Shansep => &[
                ModelParamRow {
                    attr: "shansep_s",
                    label: "S (normally consolidated su/σ′v)",
                    min: 0.001,
                    max: 5.0,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "shansep_m",
                    label: "m (exponent)",
                    min: 0.0,
                    max: 2.0,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "ocr",
                    label: "OCR (constant, or at the top elevation)",
                    min: 1.0,
                    max: 100.0,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "shansep_su_min",
                    label: "A — minimum undrained strength (kPa)",
                    min: 0.0,
                    max: 1e6,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "ocr_bottom",
                    label: "OCR at the bottom elevation",
                    min: 1.0,
                    max: 100.0,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "ocr_y_top",
                    label: "OCR profile: top elevation (m)",
                    min: -1e6,
                    max: 1e6,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "ocr_y_bottom",
                    label: "OCR profile: bottom elevation (m)",
                    min: -1e6,
                    max: 1e6,
                    decimals: 3,
                },
            ],
            Self::HardeningSoil => &[
                ModelParamRow {
                    attr: "c",
                    label: "Cohesion c′ (kPa)",
                    min: 0.0,
                    max: 1e6,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "phi",
                    label: "Friction angle φ′ (°)",
                    min: 0.0,
                    max: 89.9,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "hs_psi",
                    label: "Dilatancy angle ψ (°)",
                    min: 0.0,
                    max: 89.9,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "hs_e50",
                    label: "E50,ref (kPa)",
                    min: 1.0,
                    max: 1e9,
                    decimals: 1,
                },
                ModelParamRow {
                    attr: "hs_eoed",
                    label: "Eoed,ref (kPa)",
                    min: 1.0,
                    max: 1e9,
                    decimals: 1,
                },
                ModelParamRow {
                    attr: "hs_eur",
                    label: "Eur,ref (kPa)",
                    min: 1.0,
                    max: 1e9,
                    decimals: 1,
                },
                ModelParamRow {
                    attr: "hs_m",
                    label: "m (stress dependency exponent)",
                    min: 0.0,
                    max: 1.0,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "hs_pref",
                    label: "pref (kPa)",
                    min: 0.001,
                    max: 1e6,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "hs_rf",
                    label: "Rf (failure ratio)",
                    min: 0.01,
                    max: 1.0,
                    decimals: 3,
                },
            ],
            Self::Sanisand => &[
                ModelParamRow {
                    attr: "ss_m",
                    label: "M (critical state stress ratio)",
                    min: 0.01,
                    max: 2.99,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "ss_e",
                    label: "Void ratio e",
                    min: 0.01,
                    max: 5.0,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "ss_ec0",
                    label: "ec0 (CSL reference void ratio)",
                    min: 0.01,
                    max: 5.0,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "ss_lambda",
                    label: "λc",
                    min: 0.0,
                    max: 1.0,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "ss_xi",
                    label: "ξ",
                    min: 0.01,
                    max: 1.0,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "ss_nb",
                    label: "nb",
                    min: 0.0,
                    max: 10.0,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "ss_pat",
                    label: "pat (kPa)",
                    min: 0.001,
                    max: 1e4,
                    decimals: 3,
                },
            ],
            Self::PowerLaw => &[
                ModelParamRow {
                    attr: "coefficient",
                    label: "a",
                    min: 0.0,
                    max: 100.0,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "exponent",
                    label: "b",
                    min: 0.001,
                    max: 1.0,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "reference_pressure",
                    label: "pa (kPa)",
                    min: 0.001,
                    max: 1e6,
                    decimals: 3,
                },
            ],
            Self::PowerCurve => &[
                ModelParamRow {
                    attr: "pc_a",
                    label: "a",
                    min: 0.0,
                    max: 1e6,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "pc_b",
                    label: "b",
                    min: 0.001,
                    max: 1.0,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "pc_c",
                    label: "c (kPa)",
                    min: 0.0,
                    max: 1e6,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "pc_d",
                    label: "d (kPa)",
                    min: 0.0,
                    max: 1e6,
                    decimals: 3,
                },
            ],
            Self::BartonBandis => &[
                ModelParamRow {
                    attr: "bb_phir",
                    label: "Residual friction angle φr (°)",
                    min: 0.0,
                    max: 89.9,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "bb_jrc",
                    label: "JRC0",
                    min: 0.0,
                    max: 20.0,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "bb_jcs",
                    label: "JCS0 (kPa)",
                    min: 1.0,
                    max: 1e9,
                    decimals: 1,
                },
                ModelParamRow {
                    attr: "bb_l0",
                    label: "Laboratory sample length L0 (m)",
                    min: 0.001,
                    max: 100.0,
                    decimals: 3,
                },
                ModelParamRow {
                    attr: "bb_ln",
                    label: "Field block size Ln (m)",
                    min: 0.001,
                    max: 100.0,
                    decimals: 3,
                },
            ],
            Self::CniRockMass => &[
                ModelParamRow {
                    attr: "cni_sigma_c",
                    label: "Rock mass compressive strength σc (kPa)",
                    min: 1.0,
                    max: 1e9,
                    decimals: 1,
                },
                ModelParamRow {
                    attr: "cni_a",
                    label: "Strength magnitude coefficient a",
                    min: 0.001,
                    max: 100.0,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "cni_n",
                    label: "Curvature coefficient n",
                    min: 0.01,
                    max: 1.0,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "cni_t",
                    label: "Direct tensile strength |T0| (kPa)",
                    min: 0.0,
                    max: 1e9,
                    decimals: 2,
                },
            ],
            Self::HoekBrown => &[
                ModelParamRow {
                    attr: "sigma_ci",
                    label: "Intact UCS σci (kPa)",
                    min: 1.0,
                    max: 1e9,
                    decimals: 1,
                },
                ModelParamRow {
                    attr: "gsi",
                    label: "GSI",
                    min: 1.0,
                    max: 100.0,
                    decimals: 1,
                },
                ModelParamRow {
                    attr: "mi",
                    label: "mi",
                    min: 0.1,
                    max: 100.0,
                    decimals: 2,
                },
                ModelParamRow {
                    attr: "d",
                    label: "Disturbance factor D",
                    min: 0.0,
                    max: 1.0,
                    decimals: 2,
                },
            ],
            Self::HoekBrownDirect => &[
                ModelParamRow {
                    attr: "sigma_ci",
                    label: "Intact UCS σci (kPa)",
                    min: 1.0,
                    max: 1e9,
                    decimals: 1,
                },
                ModelParamRow {
                    attr: "hb_mb",
                    label: "mb",
                    min: 0.001,
                    max: 100.0,
                    decimals: 4,
                },
                ModelParamRow {
                    attr: "hb_s",
                    label: "s",
                    min: 0.0,
                    max: 1.0,
                    decimals: 6,
                },
                ModelParamRow {
                    attr: "hb_a",
                    label: "a",
                    min: 0.5,
                    max: 0.99,
                    decimals: 4,
                },
            ],
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == key)
    }
}

impl fmt::Display for MaterialModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// Complete project material definition.
///
/// Field ordering and defaults define the `.slp.json` material schema.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MaterialSpec {
    pub name: String,
    pub model: MaterialModel,
    pub gamma: f64,
    pub gamma_sat: f64,
    pub use_sat: bool,
    pub c: f64,
    pub phi: f64,
    pub sigma_ci: f64,
    pub gsi: f64,
    pub mi: f64,
    pub d: f64,
    pub use_water: bool,
    pub hu: f64,
    pub bbar: f64,
    pub excess_load: bool,
    pub color: String,

    pub su: f64,
    pub su_top: f64,
    pub su_bottom: f64,
    pub su_y_top: f64,
    pub su_y_bottom: f64,
    pub coefficient: f64,
    pub exponent: f64,
    pub reference_pressure: f64,
    // SHANSEP
    pub shansep_s: f64,
    pub shansep_m: f64,
    pub ocr: f64,
    pub shansep_su_min: f64,
    pub ocr_bottom: f64,
    pub ocr_y_top: f64,
    pub ocr_y_bottom: f64,
    // Hardening Soil
    pub hs_psi: f64,
    pub hs_e50: f64,
    pub hs_eoed: f64,
    pub hs_eur: f64,
    pub hs_m: f64,
    pub hs_pref: f64,
    pub hs_rf: f64,
    // SANISAND
    pub ss_m: f64,
    pub ss_e: f64,
    pub ss_ec0: f64,
    pub ss_lambda: f64,
    pub ss_xi: f64,
    pub ss_nb: f64,
    pub ss_pat: f64,
    // Power Curve
    pub pc_a: f64,
    pub pc_b: f64,
    pub pc_c: f64,
    pub pc_d: f64,
    // Barton-Bandis
    pub bb_phir: f64,
    pub bb_jrc: f64,
    pub bb_jcs: f64,
    pub bb_l0: f64,
    pub bb_ln: f64,
    // CNI Rock Mass
    pub cni_sigma_c: f64,
    pub cni_a: f64,
    pub cni_n: f64,
    pub cni_t: f64,
    // Hoek-Brown direct (mb, s, a)
    pub hb_mb: f64,
    pub hb_s: f64,
    pub hb_a: f64,

    /// Unknown forward-compatible keys preserved losslessly on JSON round-trip.
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Default for MaterialSpec {
    fn default() -> Self {
        Self {
            name: "Soil 1".to_string(),
            model: MaterialModel::MohrCoulomb,
            gamma: 19.0,
            gamma_sat: 20.0,
            use_sat: false,
            c: 5.0,
            phi: 30.0,
            sigma_ci: 25_000.0,
            gsi: 50.0,
            mi: 10.0,
            d: 0.0,
            use_water: true,
            hu: 1.0,
            bbar: 0.0,
            excess_load: false,
            color: PALETTE[0].to_string(),
            su: 25.0,
            su_top: 25.0,
            su_bottom: 25.0,
            su_y_top: 0.0,
            su_y_bottom: -1.0,
            coefficient: 0.2,
            exponent: 0.5,
            reference_pressure: 100.0,
            shansep_s: 0.22,
            shansep_m: 0.8,
            ocr: 1.0,
            shansep_su_min: 0.0,
            ocr_bottom: 1.0,
            ocr_y_top: 0.0,
            ocr_y_bottom: 0.0,
            hs_psi: 0.0,
            hs_e50: 30_000.0,
            hs_eoed: 30_000.0,
            hs_eur: 90_000.0,
            hs_m: 0.5,
            hs_pref: 100.0,
            hs_rf: 0.9,
            ss_m: 1.25,
            ss_e: 0.75,
            ss_ec0: 0.934,
            ss_lambda: 0.019,
            ss_xi: 0.7,
            ss_nb: 1.1,
            ss_pat: 101.3,
            pc_a: 1.5,
            pc_b: 0.8,
            pc_c: 0.0,
            pc_d: 0.0,
            bb_phir: 25.0,
            bb_jrc: 10.0,
            bb_jcs: 50_000.0,
            bb_l0: 0.1,
            bb_ln: 0.1,
            cni_sigma_c: 10_000.0,
            cni_a: 0.6,
            cni_n: 0.75,
            cni_t: 100.0,
            hb_mb: 1.0,
            hb_s: 0.001,
            hb_a: 0.5,
            extra: IndexMap::new(),
        }
    }
}

impl MaterialSpec {
    /// Quick Mohr-Coulomb constructor matching common project presets.
    pub fn mohr_coulomb(
        name: impl Into<String>,
        gamma: f64,
        gamma_sat: f64,
        use_sat: bool,
        c: f64,
        phi: f64,
        color: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            model: MaterialModel::MohrCoulomb,
            gamma,
            gamma_sat,
            use_sat,
            c,
            phi,
            color: color.into(),
            ..Self::default()
        }
    }

    /// Effective saturated unit weight below the water table (`gamma_sat` if `use_sat` else `gamma`).
    #[inline]
    pub fn effective_gamma_sat(&self) -> f64 {
        if self.use_sat {
            self.gamma_sat
        } else {
            self.gamma
        }
    }

    /// True when SHANSEP elevation-dependent OCR profile is active (`ocr_y_top != ocr_y_bottom`).
    #[inline]
    pub fn uses_shansep_ocr_profile(&self) -> bool {
        self.model == MaterialModel::Shansep && self.ocr_y_top != self.ocr_y_bottom
    }

    /// Look up a numeric strength parameter by its `ModelParamRow::attr` name.
    pub fn param(&self, attr: &str) -> Option<f64> {
        Some(match attr {
            "c" => self.c,
            "phi" => self.phi,
            "sigma_ci" => self.sigma_ci,
            "gsi" => self.gsi,
            "mi" => self.mi,
            "d" => self.d,
            "su" => self.su,
            "su_top" => self.su_top,
            "su_bottom" => self.su_bottom,
            "su_y_top" => self.su_y_top,
            "su_y_bottom" => self.su_y_bottom,
            "coefficient" => self.coefficient,
            "exponent" => self.exponent,
            "reference_pressure" => self.reference_pressure,
            "shansep_s" => self.shansep_s,
            "shansep_m" => self.shansep_m,
            "ocr" => self.ocr,
            "shansep_su_min" => self.shansep_su_min,
            "ocr_bottom" => self.ocr_bottom,
            "ocr_y_top" => self.ocr_y_top,
            "ocr_y_bottom" => self.ocr_y_bottom,
            "hs_psi" => self.hs_psi,
            "hs_e50" => self.hs_e50,
            "hs_eoed" => self.hs_eoed,
            "hs_eur" => self.hs_eur,
            "hs_m" => self.hs_m,
            "hs_pref" => self.hs_pref,
            "hs_rf" => self.hs_rf,
            "ss_m" => self.ss_m,
            "ss_e" => self.ss_e,
            "ss_ec0" => self.ss_ec0,
            "ss_lambda" => self.ss_lambda,
            "ss_xi" => self.ss_xi,
            "ss_nb" => self.ss_nb,
            "ss_pat" => self.ss_pat,
            "pc_a" => self.pc_a,
            "pc_b" => self.pc_b,
            "pc_c" => self.pc_c,
            "pc_d" => self.pc_d,
            "bb_phir" => self.bb_phir,
            "bb_jrc" => self.bb_jrc,
            "bb_jcs" => self.bb_jcs,
            "bb_l0" => self.bb_l0,
            "bb_ln" => self.bb_ln,
            "cni_sigma_c" => self.cni_sigma_c,
            "cni_a" => self.cni_a,
            "cni_n" => self.cni_n,
            "cni_t" => self.cni_t,
            "hb_mb" => self.hb_mb,
            "hb_s" => self.hb_s,
            "hb_a" => self.hb_a,
            _ => return None,
        })
    }

    /// Mutable access to a numeric strength parameter by its `ModelParamRow::attr` name.
    pub fn param_mut(&mut self, attr: &str) -> Option<&mut f64> {
        Some(match attr {
            "c" => &mut self.c,
            "phi" => &mut self.phi,
            "sigma_ci" => &mut self.sigma_ci,
            "gsi" => &mut self.gsi,
            "mi" => &mut self.mi,
            "d" => &mut self.d,
            "su" => &mut self.su,
            "su_top" => &mut self.su_top,
            "su_bottom" => &mut self.su_bottom,
            "su_y_top" => &mut self.su_y_top,
            "su_y_bottom" => &mut self.su_y_bottom,
            "coefficient" => &mut self.coefficient,
            "exponent" => &mut self.exponent,
            "reference_pressure" => &mut self.reference_pressure,
            "shansep_s" => &mut self.shansep_s,
            "shansep_m" => &mut self.shansep_m,
            "ocr" => &mut self.ocr,
            "shansep_su_min" => &mut self.shansep_su_min,
            "ocr_bottom" => &mut self.ocr_bottom,
            "ocr_y_top" => &mut self.ocr_y_top,
            "ocr_y_bottom" => &mut self.ocr_y_bottom,
            "hs_psi" => &mut self.hs_psi,
            "hs_e50" => &mut self.hs_e50,
            "hs_eoed" => &mut self.hs_eoed,
            "hs_eur" => &mut self.hs_eur,
            "hs_m" => &mut self.hs_m,
            "hs_pref" => &mut self.hs_pref,
            "hs_rf" => &mut self.hs_rf,
            "ss_m" => &mut self.ss_m,
            "ss_e" => &mut self.ss_e,
            "ss_ec0" => &mut self.ss_ec0,
            "ss_lambda" => &mut self.ss_lambda,
            "ss_xi" => &mut self.ss_xi,
            "ss_nb" => &mut self.ss_nb,
            "ss_pat" => &mut self.ss_pat,
            "pc_a" => &mut self.pc_a,
            "pc_b" => &mut self.pc_b,
            "pc_c" => &mut self.pc_c,
            "pc_d" => &mut self.pc_d,
            "bb_phir" => &mut self.bb_phir,
            "bb_jrc" => &mut self.bb_jrc,
            "bb_jcs" => &mut self.bb_jcs,
            "bb_l0" => &mut self.bb_l0,
            "bb_ln" => &mut self.bb_ln,
            "cni_sigma_c" => &mut self.cni_sigma_c,
            "cni_a" => &mut self.cni_a,
            "cni_n" => &mut self.cni_n,
            "cni_t" => &mut self.cni_t,
            "hb_mb" => &mut self.hb_mb,
            "hb_s" => &mut self.hb_s,
            "hb_a" => &mut self.hb_a,
            _ => return None,
        })
    }

    /// One-line strength parameter summary.
    pub fn parameter_text(&self) -> String {
        match self.model {
            MaterialModel::MohrCoulomb => {
                format!("c = {} kPa, φ = {}°", fmt_g(self.c), fmt_g(self.phi))
            }
            MaterialModel::Undrained => format!("su = {} kPa", fmt_g(self.su)),
            MaterialModel::UndrainedDepth => format!(
                "su = {}–{} kPa; y = {}…{} m",
                fmt_g(self.su_top),
                fmt_g(self.su_bottom),
                fmt_g(self.su_y_top),
                fmt_g(self.su_y_bottom)
            ),
            MaterialModel::Shansep => {
                let mut s = format!(
                    "A = {} kPa, S = {}, m = {}, OCR = {}",
                    fmt_g(self.shansep_su_min),
                    fmt_g(self.shansep_s),
                    fmt_g(self.shansep_m),
                    fmt_g(self.ocr)
                );
                if self.ocr_y_top != self.ocr_y_bottom {
                    s.push_str(&format!(
                        "–{} (y = {}…{} m)",
                        fmt_g(self.ocr_bottom),
                        fmt_g(self.ocr_y_top),
                        fmt_g(self.ocr_y_bottom)
                    ));
                }
                s
            }
            MaterialModel::HardeningSoil => format!(
                "c′ = {} kPa, φ′ = {}°, ψ = {}°",
                fmt_g(self.c),
                fmt_g(self.phi),
                fmt_g(self.hs_psi)
            ),
            MaterialModel::Sanisand => format!(
                "M = {}, e = {}, ec0 = {}, nb = {}",
                fmt_g(self.ss_m),
                fmt_g(self.ss_e),
                fmt_g(self.ss_ec0),
                fmt_g(self.ss_nb)
            ),
            MaterialModel::PowerLaw => format!(
                "a = {}, b = {}, pa = {} kPa",
                fmt_g(self.coefficient),
                fmt_g(self.exponent),
                fmt_g(self.reference_pressure)
            ),
            MaterialModel::PowerCurve => format!(
                "a = {}, b = {}, c = {}, d = {}",
                fmt_g(self.pc_a),
                fmt_g(self.pc_b),
                fmt_g(self.pc_c),
                fmt_g(self.pc_d)
            ),
            MaterialModel::BartonBandis => format!(
                "φr = {}°, JRC = {}, JCS = {} kPa",
                fmt_g(self.bb_phir),
                fmt_g(self.bb_jrc),
                fmt_g(self.bb_jcs)
            ),
            MaterialModel::CniRockMass => format!(
                "σc = {} kPa, a = {}, n = {}, T0 = {} kPa",
                fmt_g(self.cni_sigma_c),
                fmt_g(self.cni_a),
                fmt_g(self.cni_n),
                fmt_g(self.cni_t)
            ),
            MaterialModel::HoekBrown => format!(
                "σci = {} kPa, GSI = {}, mi = {}, D = {}",
                fmt_g(self.sigma_ci),
                fmt_g(self.gsi),
                fmt_g(self.mi),
                fmt_g(self.d)
            ),
            MaterialModel::HoekBrownDirect => format!(
                "σci = {} kPa, mb = {}, s = {}, a = {}",
                fmt_g(self.sigma_ci),
                fmt_g(self.hb_mb),
                fmt_g(self.hb_s),
                fmt_g(self.hb_a)
            ),
        }
    }

    /// Validate material parameters and their admissible bounds.
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(CoreError::validation("Material name must not be empty."));
        }
        if !self.gamma.is_finite()
            || !self.gamma_sat.is_finite()
            || self.gamma <= 0.0
            || self.gamma_sat <= 0.0
        {
            return Err(CoreError::validation(format!(
                "{}: unit weights must be positive.",
                self.name
            )));
        }
        if !self.hu.is_finite() || self.hu < 0.0 {
            return Err(CoreError::validation(format!(
                "{}: hu >= 0 required.",
                self.name
            )));
        }
        if !self.bbar.is_finite() || !(0.0..=1.0).contains(&self.bbar) {
            return Err(CoreError::validation(format!(
                "{}: B-bar must be between 0 and 1.",
                self.name
            )));
        }

        match self.model {
            MaterialModel::MohrCoulomb => {
                if !self.c.is_finite()
                    || !self.phi.is_finite()
                    || self.c < 0.0
                    || !(0.0..90.0).contains(&self.phi)
                {
                    return Err(CoreError::validation(format!(
                        "{}: c ≥ 0 and 0 ≤ φ < 90 required.",
                        self.name
                    )));
                }
            }
            MaterialModel::HoekBrown => {
                if !self.sigma_ci.is_finite()
                    || !self.gsi.is_finite()
                    || !self.mi.is_finite()
                    || !self.d.is_finite()
                    || self.sigma_ci <= 0.0
                    || !(self.gsi > 0.0 && self.gsi <= 100.0)
                    || self.mi <= 0.0
                    || !(0.0..=1.0).contains(&self.d)
                {
                    return Err(CoreError::validation(format!(
                        "{}: σci > 0, 0 < GSI ≤ 100, mi > 0, 0 ≤ D ≤ 1 required.",
                        self.name
                    )));
                }
            }
            MaterialModel::HoekBrownDirect => {
                if !self.sigma_ci.is_finite()
                    || !self.hb_mb.is_finite()
                    || !self.hb_s.is_finite()
                    || !self.hb_a.is_finite()
                    || self.sigma_ci <= 0.0
                    || self.hb_mb <= 0.0
                    || !(0.0..=1.0).contains(&self.hb_s)
                    || !(0.5..1.0).contains(&self.hb_a)
                {
                    return Err(CoreError::validation(format!(
                        "{}: sigma_ci > 0, mb > 0, 0 <= s <= 1, 0.5 <= a < 1 required",
                        self.name
                    )));
                }
            }
            MaterialModel::Undrained => {
                if !self.su.is_finite() || self.su < 0.0 {
                    return Err(CoreError::validation(format!(
                        "{}: su must be finite and nonnegative",
                        self.name
                    )));
                }
            }
            MaterialModel::UndrainedDepth => {
                if !self.su_top.is_finite()
                    || !self.su_bottom.is_finite()
                    || !self.su_y_top.is_finite()
                    || !self.su_y_bottom.is_finite()
                    || self.su_top.min(self.su_bottom) < 0.0
                    || self.su_y_top <= self.su_y_bottom
                {
                    return Err(CoreError::validation(format!(
                        "{}: Undrained-depth material needs finite su >= 0 and y_top > y_bottom",
                        self.name
                    )));
                }
            }
            MaterialModel::PowerLaw => {
                if !self.coefficient.is_finite()
                    || !self.exponent.is_finite()
                    || !self.reference_pressure.is_finite()
                    || self.coefficient < 0.0
                    || !(self.exponent > 0.0 && self.exponent <= 1.0)
                    || self.reference_pressure <= 0.0
                {
                    return Err(CoreError::validation(format!(
                        "{}: a >= 0, 0 < b <= 1 and pa > 0 required",
                        self.name
                    )));
                }
            }
            MaterialModel::Shansep => {
                if !self.shansep_s.is_finite()
                    || !self.shansep_m.is_finite()
                    || !self.ocr.is_finite()
                    || !self.shansep_su_min.is_finite()
                    || self.shansep_s <= 0.0
                    || self.shansep_m < 0.0
                    || self.ocr < 1.0
                    || self.shansep_su_min < 0.0
                {
                    return Err(CoreError::validation(format!(
                        "{}: Finite S > 0, m >= 0, OCR >= 1 and A (su_min) >= 0 required",
                        self.name
                    )));
                }
                if !self.ocr_bottom.is_finite()
                    || !self.ocr_y_top.is_finite()
                    || !self.ocr_y_bottom.is_finite()
                {
                    return Err(CoreError::validation(format!(
                        "{}: Finite OCR profile values required",
                        self.name
                    )));
                }
                if self.ocr_y_top < self.ocr_y_bottom {
                    return Err(CoreError::validation(format!(
                        "{}: OCR profile: the top elevation must not be below the bottom",
                        self.name
                    )));
                }
                if self.ocr_y_top > self.ocr_y_bottom && self.ocr_bottom < 1.0 {
                    return Err(CoreError::validation(format!(
                        "{}: OCR at the bottom elevation must be at least 1",
                        self.name
                    )));
                }
            }
            MaterialModel::HardeningSoil => {
                if !self.c.is_finite()
                    || !self.phi.is_finite()
                    || self.c < 0.0
                    || !(0.0..90.0).contains(&self.phi)
                {
                    return Err(CoreError::validation(format!(
                        "{}: c >= 0 and 0 <= phi < 90 required",
                        self.name
                    )));
                }
                let finite_hs = [
                    self.hs_psi,
                    self.hs_e50,
                    self.hs_eoed,
                    self.hs_eur,
                    self.hs_m,
                    self.hs_pref,
                    self.hs_rf,
                ]
                .into_iter()
                .all(f64::is_finite);
                if !finite_hs || !(0.0..=self.phi).contains(&self.hs_psi) {
                    return Err(CoreError::validation(format!(
                        "{}: 0 <= psi <= phi required",
                        self.name
                    )));
                }
                if self.hs_e50 <= 0.0
                    || self.hs_eoed <= 0.0
                    || self.hs_eur <= 0.0
                    || self.hs_pref <= 0.0
                    || !(0.0..=1.0).contains(&self.hs_m)
                    || !(self.hs_rf > 0.0 && self.hs_rf <= 1.0)
                {
                    return Err(CoreError::validation(format!(
                        "{}: stiffnesses > 0, 0 <= m <= 1 and 0 < Rf <= 1 required",
                        self.name
                    )));
                }
            }
            MaterialModel::Sanisand => {
                let finite_ss = [
                    self.ss_m,
                    self.ss_e,
                    self.ss_ec0,
                    self.ss_lambda,
                    self.ss_xi,
                    self.ss_nb,
                    self.ss_pat,
                ]
                .into_iter()
                .all(f64::is_finite);
                if !finite_ss
                    || !(self.ss_m > 0.0 && self.ss_m < 3.0)
                    || self.ss_e <= 0.0
                    || self.ss_ec0 <= 0.0
                    || self.ss_lambda < 0.0
                    || !(self.ss_xi > 0.0 && self.ss_xi <= 1.0)
                    || self.ss_nb < 0.0
                    || self.ss_pat <= 0.0
                {
                    return Err(CoreError::validation(format!(
                        "{}: 0 < M < 3, e > 0, e_c0 > 0, lambda_c >= 0, 0 < xi <= 1, n_b >= 0, p_at > 0 required",
                        self.name
                    )));
                }
            }
            MaterialModel::PowerCurve => {
                if !self.pc_a.is_finite()
                    || !self.pc_b.is_finite()
                    || !self.pc_c.is_finite()
                    || !self.pc_d.is_finite()
                    || self.pc_a < 0.0
                    || !(self.pc_b > 0.0 && self.pc_b <= 1.0)
                    || self.pc_c < 0.0
                    || self.pc_d < 0.0
                {
                    return Err(CoreError::validation(format!(
                        "{}: a >= 0, 0 < b <= 1, c >= 0 and d >= 0 required",
                        self.name
                    )));
                }
            }
            MaterialModel::BartonBandis => {
                let finite_bb = [
                    self.bb_phir,
                    self.bb_jrc,
                    self.bb_jcs,
                    self.bb_l0,
                    self.bb_ln,
                ]
                .into_iter()
                .all(f64::is_finite);
                if !finite_bb
                    || !(0.0..90.0).contains(&self.bb_phir)
                    || !(0.0..=20.0).contains(&self.bb_jrc)
                    || self.bb_jcs <= 0.0
                    || self.bb_l0 <= 0.0
                    || self.bb_ln <= 0.0
                {
                    return Err(CoreError::validation(format!(
                        "{}: 0 <= phi_r < 90, 0 <= JRC <= 20, JCS > 0, L0 > 0, Ln > 0 required",
                        self.name
                    )));
                }
            }
            MaterialModel::CniRockMass => {
                if !self.cni_sigma_c.is_finite()
                    || !self.cni_a.is_finite()
                    || !self.cni_n.is_finite()
                    || !self.cni_t.is_finite()
                    || self.cni_sigma_c <= 0.0
                    || self.cni_a <= 0.0
                    || !(self.cni_n > 0.0 && self.cni_n <= 1.0)
                    || self.cni_t < 0.0
                {
                    return Err(CoreError::validation(format!(
                        "{}: sigma_c > 0, a > 0, 0 < n <= 1 and T0 >= 0 required",
                        self.name
                    )));
                }
            }
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for MaterialSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct MaterialSpecVisitor;

        impl<'de> Visitor<'de> for MaterialSpecVisitor {
            type Value = MaterialSpec;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a MaterialSpec JSON object")
            }

            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut m = MaterialSpec::default();
                while let Some((key, val)) = map.next_entry::<String, Value>()? {
                    if val.is_null() {
                        continue;
                    }
                    let str_field = |v: &Value, k: &str| -> std::result::Result<String, M::Error> {
                        v.as_str().map(str::to_string).ok_or_else(|| {
                            de::Error::custom(format!("MaterialSpec.{k}: string required"))
                        })
                    };
                    let bool_field = |v: &Value, k: &str| -> std::result::Result<bool, M::Error> {
                        v.as_bool().ok_or_else(|| {
                            de::Error::custom(format!("MaterialSpec.{k}: boolean required"))
                        })
                    };
                    let f64_field = |v: &Value, k: &str| -> std::result::Result<f64, M::Error> {
                        value_to_f64(v, &format!("MaterialSpec.{k}"))
                    };

                    match key.as_str() {
                        "name" => m.name = str_field(&val, "name")?,
                        "model" => {
                            let s = str_field(&val, "model")?;
                            m.model = MaterialModel::from_key(&s).ok_or_else(|| {
                                de::Error::custom(format!("unknown material model '{s}'"))
                            })?;
                        }
                        "gamma" => m.gamma = f64_field(&val, "gamma")?,
                        "gamma_sat" => m.gamma_sat = f64_field(&val, "gamma_sat")?,
                        "use_sat" => m.use_sat = bool_field(&val, "use_sat")?,
                        "c" => m.c = f64_field(&val, "c")?,
                        "phi" => m.phi = f64_field(&val, "phi")?,
                        "sigma_ci" => m.sigma_ci = f64_field(&val, "sigma_ci")?,
                        "gsi" => m.gsi = f64_field(&val, "gsi")?,
                        "mi" => m.mi = f64_field(&val, "mi")?,
                        "d" => m.d = f64_field(&val, "d")?,
                        "use_water" => m.use_water = bool_field(&val, "use_water")?,
                        "hu" => m.hu = f64_field(&val, "hu")?,
                        "bbar" => m.bbar = f64_field(&val, "bbar")?,
                        "excess_load" => m.excess_load = bool_field(&val, "excess_load")?,
                        "color" => m.color = str_field(&val, "color")?,
                        "su" => m.su = f64_field(&val, "su")?,
                        "su_top" => m.su_top = f64_field(&val, "su_top")?,
                        "su_bottom" => m.su_bottom = f64_field(&val, "su_bottom")?,
                        "su_y_top" => m.su_y_top = f64_field(&val, "su_y_top")?,
                        "su_y_bottom" => m.su_y_bottom = f64_field(&val, "su_y_bottom")?,
                        "coefficient" => m.coefficient = f64_field(&val, "coefficient")?,
                        "exponent" => m.exponent = f64_field(&val, "exponent")?,
                        "reference_pressure" => {
                            m.reference_pressure = f64_field(&val, "reference_pressure")?;
                        }
                        "shansep_s" => m.shansep_s = f64_field(&val, "shansep_s")?,
                        "shansep_m" => m.shansep_m = f64_field(&val, "shansep_m")?,
                        "ocr" => m.ocr = f64_field(&val, "ocr")?,
                        "shansep_su_min" => {
                            m.shansep_su_min = f64_field(&val, "shansep_su_min")?;
                        }
                        "ocr_bottom" => m.ocr_bottom = f64_field(&val, "ocr_bottom")?,
                        "ocr_y_top" => m.ocr_y_top = f64_field(&val, "ocr_y_top")?,
                        "ocr_y_bottom" => m.ocr_y_bottom = f64_field(&val, "ocr_y_bottom")?,
                        "hs_psi" => m.hs_psi = f64_field(&val, "hs_psi")?,
                        "hs_e50" => m.hs_e50 = f64_field(&val, "hs_e50")?,
                        "hs_eoed" => m.hs_eoed = f64_field(&val, "hs_eoed")?,
                        "hs_eur" => m.hs_eur = f64_field(&val, "hs_eur")?,
                        "hs_m" => m.hs_m = f64_field(&val, "hs_m")?,
                        "hs_pref" => m.hs_pref = f64_field(&val, "hs_pref")?,
                        "hs_rf" => m.hs_rf = f64_field(&val, "hs_rf")?,
                        "ss_m" => m.ss_m = f64_field(&val, "ss_m")?,
                        "ss_e" => m.ss_e = f64_field(&val, "ss_e")?,
                        "ss_ec0" => m.ss_ec0 = f64_field(&val, "ss_ec0")?,
                        "ss_lambda" => m.ss_lambda = f64_field(&val, "ss_lambda")?,
                        "ss_xi" => m.ss_xi = f64_field(&val, "ss_xi")?,
                        "ss_nb" => m.ss_nb = f64_field(&val, "ss_nb")?,
                        "ss_pat" => m.ss_pat = f64_field(&val, "ss_pat")?,
                        "pc_a" => m.pc_a = f64_field(&val, "pc_a")?,
                        "pc_b" => m.pc_b = f64_field(&val, "pc_b")?,
                        "pc_c" => m.pc_c = f64_field(&val, "pc_c")?,
                        "pc_d" => m.pc_d = f64_field(&val, "pc_d")?,
                        "bb_phir" => m.bb_phir = f64_field(&val, "bb_phir")?,
                        "bb_jrc" => m.bb_jrc = f64_field(&val, "bb_jrc")?,
                        "bb_jcs" => m.bb_jcs = f64_field(&val, "bb_jcs")?,
                        "bb_l0" => m.bb_l0 = f64_field(&val, "bb_l0")?,
                        "bb_ln" => m.bb_ln = f64_field(&val, "bb_ln")?,
                        "cni_sigma_c" => m.cni_sigma_c = f64_field(&val, "cni_sigma_c")?,
                        "cni_a" => m.cni_a = f64_field(&val, "cni_a")?,
                        "cni_n" => m.cni_n = f64_field(&val, "cni_n")?,
                        "cni_t" => m.cni_t = f64_field(&val, "cni_t")?,
                        "hb_mb" => m.hb_mb = f64_field(&val, "hb_mb")?,
                        "hb_s" => m.hb_s = f64_field(&val, "hb_s")?,
                        "hb_a" => m.hb_a = f64_field(&val, "hb_a")?,
                        _ => {
                            m.extra.insert(key, val);
                        }
                    }
                }
                Ok(m)
            }
        }

        deserializer.deserialize_map(MaterialSpecVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_model_parameter_rows_resolve_in_material_spec() {
        let mut mat = MaterialSpec::default();
        for model in MaterialModel::ALL {
            let rows = model.parameter_rows();
            assert!(!rows.is_empty(), "model {:?} has no parameter rows", model);
            for row in rows {
                let initial = mat
                    .param(row.attr)
                    .unwrap_or_else(|| panic!("missing param({}) for {:?}", row.attr, model));
                let slot = mat
                    .param_mut(row.attr)
                    .unwrap_or_else(|| panic!("missing param_mut({}) for {:?}", row.attr, model));
                assert_eq!(*slot, initial);
            }
        }
    }
}
