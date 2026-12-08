//! Pre-validated runtime strength evaluators for all 12 `MaterialModel` keys (`slipsurface.materials.models`).

use std::f64::consts::{LN_10, PI};

use serde::{Deserialize, Serialize};
use ssiq_core::{MaterialModel, MaterialSpec};

use crate::strength::{
    clip_friction, np_max, np_min, InstantaneousStrength, StrengthContext, MAX_FRICTION_ANGLE_DEG,
};
use crate::{MaterialError, Result};

/// Number of tabulated `(sigma_n, tau, tan_phi)` points in the Hoek-Brown Balmer table
/// (`np.linspace(0, 1, 500)[1:]` -> 499 points).
pub const HOEK_BROWN_TABLE_LEN: usize = 499;

/// Reference stiffness and dilatancy parameters stored on Hardening Soil (`"HS"`) materials.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HardeningSoilStiffness {
    pub psi_deg: f64,
    pub e50_ref: f64,
    pub eoed_ref: f64,
    pub eur_ref: f64,
    pub m_power: f64,
    pub p_ref: f64,
    pub rf: f64,
}

/// Precomputed 499-point Balmer (1952) normal-shear table + safeguarded Newton refinement for
/// Generalized and Direct Hoek-Brown (`slipsurface.materials.models.HoekBrown._build_table`).
#[derive(Debug, Clone, PartialEq)]
pub struct HoekBrownTable {
    pub sigma_ci: f64,
    pub mb: f64,
    pub s: f64,
    pub a: f64,
    s3: Box<[f64; HOEK_BROWN_TABLE_LEN]>,
    sn: Box<[f64; HOEK_BROWN_TABLE_LEN]>,
    tau: Box<[f64; HOEK_BROWN_TABLE_LEN]>,
    tan_phi: Box<[f64; HOEK_BROWN_TABLE_LEN]>,
}

/// Evaluate exact Balmer `(sigma_n, tau, tan_phi, d_sigma_n / d_sigma_3)` at confining stress `s3`.
#[inline]
fn balmer_point(sigma_ci: f64, mb: f64, s: f64, a: f64, s3: f64) -> (f64, f64, f64, f64) {
    let raw_base = mb * s3 / sigma_ci + s;
    let base = raw_base.max(1e-12);
    let s1 = s3 + sigma_ci * base.powf(a);
    let ds = 1.0 + a * mb * base.powf(a - 1.0);
    let ds_sqrt = ds.sqrt();
    let sn = 0.5 * (s1 + s3) - 0.5 * (s1 - s3) * (ds - 1.0) / (ds + 1.0);
    let tau = (s1 - s3) * ds_sqrt / (ds + 1.0);
    let tan_phi = (ds - 1.0) / (2.0 * ds_sqrt);
    let ds_prime = if raw_base > 1e-12 {
        a * (a - 1.0) * (mb * mb / sigma_ci) * base.powf(a - 2.0)
    } else {
        0.0
    };
    let denom = (ds + 1.0) * (ds + 1.0);
    let dsn_ds3 = 1.0 + ((ds - 1.0) * (ds + 1.0) - (s1 - s3) * ds_prime) / denom;
    (sn, tau, tan_phi, dsn_ds3)
}

impl HoekBrownTable {
    /// Generalized Hoek-Brown (2002) parameter conversion from `(sigma_ci, gsi, mi, d)`.
    pub fn from_generalized(sigma_ci: f64, gsi: f64, mi: f64, d: f64) -> Self {
        let mb = mi * ((gsi - 100.0) / (28.0 - 14.0 * d)).exp();
        let s = ((gsi - 100.0) / (9.0 - 3.0 * d)).exp();
        let a = 0.5 + ((-gsi / 15.0).exp() - (-20.0_f64 / 3.0).exp()) / 6.0;
        Self::from_direct(sigma_ci, mb, s, a)
    }

    /// Direct Hoek-Brown `(sigma_ci, mb, s, a)` Balmer table construction.
    pub fn from_direct(sigma_ci: f64, mb: f64, s: f64, a: f64) -> Self {
        let mut s3_arr = Box::new([0.0_f64; HOEK_BROWN_TABLE_LEN]);
        let mut sn = Box::new([0.0_f64; HOEK_BROWN_TABLE_LEN]);
        let mut tau = Box::new([0.0_f64; HOEK_BROWN_TABLE_LEN]);
        let mut tan_phi = Box::new([0.0_f64; HOEK_BROWN_TABLE_LEN]);

        let s3_t = -s * sigma_ci / mb; // biaxial tensile cutoff
        let span = 2.0 * sigma_ci - s3_t;

        for k in 1..=HOEK_BROWN_TABLE_LEN {
            let u = (k as f64) / (HOEK_BROWN_TABLE_LEN as f64);
            let s3_k = s3_t + span * u.powf(3.5);
            let (sn_k, tau_k, tp_k, _) = balmer_point(sigma_ci, mb, s, a, s3_k);
            let idx = k - 1;
            s3_arr[idx] = s3_k;
            sn[idx] = sn_k;
            tau[idx] = tau_k;
            tan_phi[idx] = tp_k;
        }

        Self {
            sigma_ci,
            mb,
            s,
            a,
            s3: s3_arr,
            sn,
            tau,
            tan_phi,
        }
    }

    #[inline]
    pub fn sn_min(&self) -> f64 {
        self.sn[0]
    }

    #[inline]
    pub fn sn_max(&self) -> f64 {
        self.sn[HOEK_BROWN_TABLE_LEN - 1]
    }

    #[inline]
    pub fn sn_table(&self) -> &[f64] {
        &self.sn[..]
    }

    #[inline]
    pub fn tau_table(&self) -> &[f64] {
        &self.tau[..]
    }

    #[inline]
    pub fn tan_phi_table(&self) -> &[f64] {
        &self.tan_phi[..]
    }

    /// Safeguarded Newton-bisection Balmer `(tau, tan_phi)` seeded from the 499-point table,
    /// with endpoint clamping outside `[sn_min, sn_max]` matching Python's domain limits.
    #[inline]
    fn solve_at(&self, sigma_n: f64) -> (f64, f64) {
        let last = HOEK_BROWN_TABLE_LEN - 1;
        if sigma_n <= self.sn[0] {
            return (self.tau[0], self.tan_phi[0]);
        }
        if sigma_n >= self.sn[last] {
            return (self.tau[last], self.tan_phi[last]);
        }
        let hi = self.sn.partition_point(|&xk| xk <= sigma_n);
        let lo = hi - 1;
        let sn_lo = self.sn[lo];
        let sn_hi = self.sn[hi];
        let dx = sn_hi - sn_lo;
        if dx <= 0.0 {
            return (self.tau[lo], self.tan_phi[lo]);
        }
        let mut b_lo = self.s3[lo];
        let mut b_hi = self.s3[hi];
        let t = (sigma_n - sn_lo) / dx;
        let mut cur_s3 = b_lo + t * (b_hi - b_lo);
        let tol = 1e-13 * self.sigma_ci.max(1.0);

        for _ in 0..8 {
            let (sn_cur, tau_cur, tp_cur, dsn) =
                balmer_point(self.sigma_ci, self.mb, self.s, self.a, cur_s3);
            let err = sn_cur - sigma_n;
            if err.abs() <= tol {
                return (tau_cur, tp_cur);
            }
            if err < 0.0 {
                b_lo = cur_s3;
            } else {
                b_hi = cur_s3;
            }
            let cand = if dsn > 0.0 { cur_s3 - err / dsn } else { f64::NAN };
            cur_s3 = if cand > b_lo && cand < b_hi {
                cand
            } else {
                0.5 * (b_lo + b_hi)
            };
        }
        let (_, tau_cur, tp_cur, _) =
            balmer_point(self.sigma_ci, self.mb, self.s, self.a, cur_s3);
        (tau_cur, tp_cur)
    }

    /// Piecewise-linearly interpolated table `tau` (exposed for direct table comparison tests).
    #[inline]
    pub fn tau_interpolated(&self, sigma_n: f64) -> f64 {
        interp_sorted(sigma_n, &self.sn[..], &self.tau[..])
    }

    /// Shear strength `tau(sigma_n)` on the Balmer Hoek-Brown envelope.
    #[inline]
    pub fn tau_at(&self, sigma_n: f64) -> f64 {
        if sigma_n.is_nan() {
            return f64::NAN;
        }
        self.solve_at(sigma_n).0
    }

    /// Instantaneous `(c, tan_phi)` tangent matching `HoekBrown.strength`.
    #[inline]
    pub fn evaluate(&self, sigma_n: f64) -> InstantaneousStrength {
        if sigma_n.is_nan() {
            return InstantaneousStrength::new(f64::NAN, f64::NAN);
        }
        let sn_c = sigma_n.clamp(self.sn_min(), self.sn_max());
        let (tau_val, slope) = self.solve_at(sn_c);
        clip_friction(tau_val, slope, sn_c, MAX_FRICTION_ANGLE_DEG)
    }
}

/// 1D piecewise-linear interpolation on strictly/monotonically increasing `xs` with endpoint clamping,
/// matching `numpy.interp(x, xp, fp)`.
#[inline]
fn interp_sorted(x: f64, xs: &[f64], ys: &[f64]) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    let last = xs.len() - 1;
    if x <= xs[0] {
        return ys[0];
    }
    if x >= xs[last] {
        return ys[last];
    }
    let hi = xs.partition_point(|&xk| xk <= x);
    let lo = hi - 1;
    let dx = xs[hi] - xs[lo];
    if dx <= 0.0 {
        ys[lo]
    } else {
        let t = (x - xs[lo]) / dx;
        ys[lo] + t * (ys[hi] - ys[lo])
    }
}

/// SANISAND triaxial-compression friction angle helper `_phi(M) = deg(arcsin(clamp(3M / (6 + M), 0, 0.99)))`.
#[inline]
fn sanisand_phi_deg(m: f64) -> f64 {
    ((3.0 * m / (6.0 + m)).clamp(0.0, 0.99)).asin().to_degrees()
}

#[derive(Debug, Clone, PartialEq)]
enum CompiledModel {
    MohrCoulomb {
        c: f64,
        tan_phi: f64,
    },
    HardeningSoil {
        c: f64,
        tan_phi: f64,
        stiffness: HardeningSoilStiffness,
    },
    Undrained {
        su: f64,
    },
    UndrainedDepth {
        su_top: f64,
        su_bottom: f64,
        y_top: f64,
        y_bottom: f64,
    },
    Shansep {
        s_ratio: f64,
        m_exp: f64,
        ocr_top: f64,
        su_min: f64,
        ocr_bottom: f64,
        y_top: f64,
        y_bottom: f64,
        has_profile: bool,
    },
    Sanisand {
        m_c: f64,
        void_ratio: f64,
        e_c0: f64,
        lambda_c: f64,
        xi: f64,
        n_b: f64,
        p_at: f64,
        phi_min_deg: f64,
    },
    PowerLaw {
        a: f64,
        b: f64,
        pa: f64,
    },
    PowerCurve {
        a: f64,
        b: f64,
        c: f64,
        d: f64,
    },
    BartonBandis {
        phi_r_deg: f64,
        jrc_n: f64,
        jcs_n: f64,
    },
    CniRockMass {
        sigma_cm: f64,
        a: f64,
        n: f64,
        tensile: f64,
    },
    HoekBrown(HoekBrownTable),
}

/// Compiled material ready for vectorized or per-slice evaluation inside the LEM solvers.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedMaterial {
    pub spec: MaterialSpec,
    pub gamma_sat_eff: f64,
    pub nonlinear: bool,
    pub total_stress: bool,
    pub uses_water: bool,
    pub uses_elevation: bool,
    pub uses_vertical_stress: bool,
    compiled: CompiledModel,
}

impl EvaluatedMaterial {
    /// Validate `spec` and precompile lookup tables / derived scale factors matching
    /// `slipsurface.project.MaterialSpec.to_material`.
    pub fn from_spec(spec: MaterialSpec) -> Result<Self> {
        spec.validate()?;
        let model = spec.model;
        let total_stress = model.is_total_stress();
        let nonlinear = model.is_nonlinear();
        let uses_water = match model {
            MaterialModel::Undrained | MaterialModel::UndrainedDepth => false,
            _ => spec.use_water,
        };
        let uses_vertical_stress = model == MaterialModel::Shansep;
        let uses_elevation = match model {
            MaterialModel::UndrainedDepth => true,
            MaterialModel::Shansep => spec.ocr_y_top > spec.ocr_y_bottom,
            _ => false,
        };
        let gamma_sat_eff = spec.effective_gamma_sat();

        let compiled = match model {
            MaterialModel::MohrCoulomb => CompiledModel::MohrCoulomb {
                c: spec.c,
                tan_phi: spec.phi.to_radians().tan(),
            },
            MaterialModel::HardeningSoil => CompiledModel::HardeningSoil {
                c: spec.c,
                tan_phi: spec.phi.to_radians().tan(),
                stiffness: HardeningSoilStiffness {
                    psi_deg: spec.hs_psi,
                    e50_ref: spec.hs_e50,
                    eoed_ref: spec.hs_eoed,
                    eur_ref: spec.hs_eur,
                    m_power: spec.hs_m,
                    p_ref: spec.hs_pref,
                    rf: spec.hs_rf,
                },
            },
            MaterialModel::Undrained => CompiledModel::Undrained { su: spec.su },
            MaterialModel::UndrainedDepth => CompiledModel::UndrainedDepth {
                su_top: spec.su_top,
                su_bottom: spec.su_bottom,
                y_top: spec.su_y_top,
                y_bottom: spec.su_y_bottom,
            },
            MaterialModel::Shansep => CompiledModel::Shansep {
                s_ratio: spec.shansep_s,
                m_exp: spec.shansep_m,
                ocr_top: spec.ocr,
                su_min: spec.shansep_su_min,
                ocr_bottom: spec.ocr_bottom,
                y_top: spec.ocr_y_top,
                y_bottom: spec.ocr_y_bottom,
                has_profile: spec.ocr_y_top > spec.ocr_y_bottom,
            },
            MaterialModel::Sanisand => {
                let phi_cs = sanisand_phi_deg(spec.ss_m);
                let phi_min_deg = (phi_cs - 10.0).max(1.0);
                CompiledModel::Sanisand {
                    m_c: spec.ss_m,
                    void_ratio: spec.ss_e,
                    e_c0: spec.ss_ec0,
                    lambda_c: spec.ss_lambda,
                    xi: spec.ss_xi,
                    n_b: spec.ss_nb,
                    p_at: spec.ss_pat,
                    phi_min_deg,
                }
            }
            MaterialModel::PowerLaw => CompiledModel::PowerLaw {
                a: spec.coefficient,
                b: spec.exponent,
                pa: spec.reference_pressure,
            },
            MaterialModel::PowerCurve => CompiledModel::PowerCurve {
                a: spec.pc_a,
                b: spec.pc_b,
                c: spec.pc_c,
                d: spec.pc_d,
            },
            MaterialModel::BartonBandis => {
                let r = spec.bb_ln / spec.bb_l0;
                let jrc_n = spec.bb_jrc * r.powf(-0.02 * spec.bb_jrc);
                let jcs_n = spec.bb_jcs * r.powf(-0.03 * spec.bb_jrc);
                CompiledModel::BartonBandis {
                    phi_r_deg: spec.bb_phir,
                    jrc_n,
                    jcs_n,
                }
            }
            MaterialModel::CniRockMass => CompiledModel::CniRockMass {
                sigma_cm: spec.cni_sigma_c,
                a: spec.cni_a,
                n: spec.cni_n,
                tensile: spec.cni_t,
            },
            MaterialModel::HoekBrown => CompiledModel::HoekBrown(HoekBrownTable::from_generalized(
                spec.sigma_ci,
                spec.gsi,
                spec.mi,
                spec.d,
            )),
            MaterialModel::HoekBrownDirect => {
                CompiledModel::HoekBrown(HoekBrownTable::from_direct(
                    spec.sigma_ci,
                    spec.hb_mb,
                    spec.hb_s,
                    spec.hb_a,
                ))
            }
        };

        Ok(Self {
            spec,
            gamma_sat_eff,
            nonlinear,
            total_stress,
            uses_water,
            uses_elevation,
            uses_vertical_stress,
            compiled,
        })
    }

    /// Strictly validate context requirements (`elevation_y` for `UDG` and SHANSEP OCR profiles;
    /// `sigma_v_eff` for `SH`) matching Python `Material.strength` `ValueError` checks.
    fn validate_context(&self, ctx: StrengthContext) -> Result<()> {
        if self.uses_vertical_stress && ctx.sigma_v_eff.is_none() {
            return Err(MaterialError::InvalidParameter(
                "SHANSEP requires effective vertical stress sigma_v; use su(sigma_v)".to_string(),
            ));
        }
        if self.uses_elevation && ctx.elevation_y.is_none() {
            let msg = match self.spec.model {
                MaterialModel::UndrainedDepth => {
                    "Undrained-depth strength requires slice-base elevation y"
                }
                MaterialModel::Shansep => "The SHANSEP OCR profile requires the base elevation y",
                _ => "Material requires slice-base elevation y",
            };
            return Err(MaterialError::InvalidParameter(msg.to_string()));
        }
        Ok(())
    }

    /// Evaluate instantaneous `(c, tan_phi)` at `ctx` (infallible fast path for LEM solver loops).
    pub fn evaluate(&self, ctx: StrengthContext) -> InstantaneousStrength {
        match &self.compiled {
            CompiledModel::MohrCoulomb { c, tan_phi }
            | CompiledModel::HardeningSoil { c, tan_phi, .. } => {
                if ctx.sigma_n_eff.is_nan() {
                    InstantaneousStrength::new(f64::NAN, f64::NAN)
                } else {
                    InstantaneousStrength::new(*c, *tan_phi)
                }
            }
            CompiledModel::Undrained { su } => {
                if ctx.sigma_n_eff.is_nan() {
                    InstantaneousStrength::new(f64::NAN, f64::NAN)
                } else {
                    InstantaneousStrength::new(*su, 0.0)
                }
            }
            CompiledModel::UndrainedDepth {
                su_top,
                su_bottom,
                y_top,
                y_bottom,
            } => {
                if ctx.sigma_n_eff.is_nan() {
                    return InstantaneousStrength::new(f64::NAN, f64::NAN);
                }
                let y = ctx.elevation_y.unwrap_or(*y_top);
                if y.is_nan() {
                    return InstantaneousStrength::new(f64::NAN, f64::NAN);
                }
                let frac = ((*y_top - y) / (*y_top - *y_bottom)).clamp(0.0, 1.0);
                let su = *su_top + frac * (*su_bottom - *su_top);
                InstantaneousStrength::new(su, 0.0)
            }
            CompiledModel::Shansep {
                s_ratio,
                m_exp,
                ocr_top,
                su_min,
                ocr_bottom,
                y_top,
                y_bottom,
                has_profile,
            } => {
                if ctx.sigma_n_eff.is_nan() {
                    return InstantaneousStrength::new(f64::NAN, f64::NAN);
                }
                let sv_raw = ctx.sigma_v_eff.unwrap_or(ctx.sigma_n_eff);
                let sv = np_max(sv_raw, 0.0);
                let ocr = if *has_profile {
                    if let Some(y) = ctx.elevation_y {
                        if y.is_nan() {
                            return InstantaneousStrength::new(f64::NAN, f64::NAN);
                        }
                        let t = ((*y_top - y) / (*y_top - *y_bottom)).clamp(0.0, 1.0);
                        *ocr_top + t * (*ocr_bottom - *ocr_top)
                    } else {
                        *ocr_top
                    }
                } else {
                    *ocr_top
                };
                let su = *su_min + *s_ratio * sv * ocr.powf(*m_exp);
                InstantaneousStrength::new(su, 0.0)
            }
            CompiledModel::Sanisand { .. } => {
                let sn = np_max(ctx.sigma_n_eff, 0.0);
                if sn.is_nan() {
                    return InstantaneousStrength::new(f64::NAN, f64::NAN);
                }
                let h = np_max(1e-3 * sn, 1e-3);
                let lo = np_max(sn - h, 0.0);
                let hi = sn + h;
                let slope = (self.sanisand_tau_raw(hi) - self.sanisand_tau_raw(lo)) / (hi - lo);
                clip_friction(self.sanisand_tau_raw(sn), slope, sn, MAX_FRICTION_ANGLE_DEG)
            }
            CompiledModel::PowerLaw { a, b, pa } => {
                let sn = np_max(ctx.sigma_n_eff, 0.0);
                if sn.is_nan() {
                    return InstantaneousStrength::new(f64::NAN, f64::NAN);
                }
                let x = 1.0 + sn / *pa;
                let slope = *a * *b * x.powf(*b - 1.0);
                let tau = *a * *pa * x.powf(*b);
                InstantaneousStrength::new(np_max(tau - sn * slope, 0.0), slope)
            }
            CompiledModel::PowerCurve { a, b, c, d } => {
                let sn = np_max(ctx.sigma_n_eff, 0.0);
                if sn.is_nan() {
                    return InstantaneousStrength::new(f64::NAN, f64::NAN);
                }
                let x = np_max(sn + *d, 1e-9);
                let slope = *a * *b * x.powf(*b - 1.0);
                let tau = *a * np_max(sn + *d, 0.0).powf(*b) + *c;
                clip_friction(tau, slope, sn, MAX_FRICTION_ANGLE_DEG)
            }
            CompiledModel::BartonBandis {
                phi_r_deg,
                jrc_n,
                jcs_n,
            } => {
                let sn = np_max(ctx.sigma_n_eff, 1e-6);
                if sn.is_nan() {
                    return InstantaneousStrength::new(f64::NAN, f64::NAN);
                }
                let rough = np_max((*jcs_n / sn).log10(), 0.0);
                let ang = np_min(*phi_r_deg + *jrc_n * rough, MAX_FRICTION_ANGLE_DEG);
                let t = ang.to_radians().tan();
                let flat = ang >= MAX_FRICTION_ANGLE_DEG || sn >= *jcs_n;
                let slope = if flat {
                    t
                } else {
                    t - (PI * *jrc_n / (180.0 * LN_10)) * (t * t + 1.0)
                };
                clip_friction(sn * t, slope, sn, MAX_FRICTION_ANGLE_DEG)
            }
            CompiledModel::CniRockMass {
                sigma_cm,
                a,
                n,
                tensile,
            } => {
                let sn = np_max(ctx.sigma_n_eff, 0.0);
                if sn.is_nan() {
                    return InstantaneousStrength::new(f64::NAN, f64::NAN);
                }
                let x = np_max((sn + *tensile) / *sigma_cm, 1e-12);
                let slope = *a * *n * x.powf(*n - 1.0);
                let tau = *a * *sigma_cm * np_max((sn + *tensile) / *sigma_cm, 0.0).powf(*n);
                clip_friction(tau, slope, sn, MAX_FRICTION_ANGLE_DEG)
            }
            CompiledModel::HoekBrown(table) => table.evaluate(ctx.sigma_n_eff),
        }
    }

    /// Evaluate instantaneous `(c, tan_phi)` with strict checking for required context fields
    /// (`elevation_y` on `UDG` / SHANSEP OCR profile; `sigma_v_eff` on `SH`).
    pub fn try_evaluate(&self, ctx: StrengthContext) -> Result<InstantaneousStrength> {
        self.validate_context(ctx)?;
        Ok(self.evaluate(ctx))
    }

    /// Evaluate exact constitutive shear strength `tau` [kPa] on the failure envelope at `ctx`.
    pub fn tau(&self, ctx: StrengthContext) -> f64 {
        match &self.compiled {
            CompiledModel::MohrCoulomb { c, tan_phi }
            | CompiledModel::HardeningSoil { c, tan_phi, .. } => {
                let sn = np_max(ctx.sigma_n_eff, 0.0);
                *c + sn * *tan_phi
            }
            CompiledModel::Undrained { su } => {
                if ctx.sigma_n_eff.is_nan() {
                    f64::NAN
                } else {
                    *su
                }
            }
            CompiledModel::UndrainedDepth { .. } | CompiledModel::Shansep { .. } => {
                self.evaluate(ctx).c
            }
            CompiledModel::Sanisand { .. } => self.sanisand_tau_raw(ctx.sigma_n_eff),
            CompiledModel::PowerLaw { a, b, pa } => {
                let sn = np_max(ctx.sigma_n_eff, 0.0);
                *a * *pa * (1.0 + sn / *pa).powf(*b)
            }
            CompiledModel::PowerCurve { a, b, c, d } => {
                let x = np_max(ctx.sigma_n_eff + *d, 0.0);
                *a * x.powf(*b) + *c
            }
            CompiledModel::BartonBandis {
                phi_r_deg,
                jrc_n,
                jcs_n,
            } => {
                let sn = np_max(ctx.sigma_n_eff, 1e-9);
                let rough = np_max((*jcs_n / sn).log10(), 0.0);
                let ang = np_min(*phi_r_deg + *jrc_n * rough, MAX_FRICTION_ANGLE_DEG);
                sn * ang.to_radians().tan()
            }
            CompiledModel::CniRockMass {
                sigma_cm,
                a,
                n,
                tensile,
            } => {
                let x = np_max((ctx.sigma_n_eff + *tensile) / *sigma_cm, 0.0);
                *a * *sigma_cm * x.powf(*n)
            }
            CompiledModel::HoekBrown(table) => table.tau_at(ctx.sigma_n_eff),
        }
    }

    /// Evaluate exact constitutive shear strength `tau` [kPa] with strict context validation.
    pub fn try_tau(&self, ctx: StrengthContext) -> Result<f64> {
        self.validate_context(ctx)?;
        Ok(self.tau(ctx))
    }

    /// Batch evaluation of `(c_vec, tan_phi_vec)` across a slice array matching Python `Material.strength`.
    pub fn evaluate_batch(
        &self,
        sigma_n_eff: &[f64],
        sigma_v_eff: Option<&[f64]>,
        elevation_y: Option<&[f64]>,
    ) -> Result<(Vec<f64>, Vec<f64>)> {
        let n = sigma_n_eff.len();
        if let Some(sv) = sigma_v_eff {
            if sv.len() != n {
                return Err(MaterialError::InvalidParameter(format!(
                    "sigma_v_eff length ({}) must match sigma_n_eff length ({n})",
                    sv.len()
                )));
            }
        }
        if let Some(ys) = elevation_y {
            if ys.len() != n {
                return Err(MaterialError::InvalidParameter(format!(
                    "elevation_y length ({}) must match sigma_n_eff length ({n})",
                    ys.len()
                )));
            }
        }
        let mut c_out = Vec::with_capacity(n);
        let mut tp_out = Vec::with_capacity(n);
        for (i, &sn) in sigma_n_eff.iter().enumerate() {
            let ctx = StrengthContext {
                sigma_n_eff: sn,
                sigma_v_eff: sigma_v_eff.map(|s| s[i]),
                elevation_y: elevation_y.map(|y| y[i]),
            };
            let inst = self.try_evaluate(ctx)?;
            c_out.push(inst.c);
            tp_out.push(inst.tan_phi);
        }
        Ok((c_out, tp_out))
    }

    /// Access the precomputed Balmer table for `HB` and `HBD` materials.
    #[inline]
    pub fn hoek_brown_table(&self) -> Option<&HoekBrownTable> {
        match &self.compiled {
            CompiledModel::HoekBrown(t) => Some(t),
            _ => None,
        }
    }

    /// Derived or direct Hoek-Brown `(mb, s, a)` parameters for `HB` and `HBD` materials.
    #[inline]
    pub fn hoek_brown_params(&self) -> Option<(f64, f64, f64)> {
        self.hoek_brown_table().map(|t| (t.mb, t.s, t.a))
    }

    /// Scale-corrected Barton-Bandis `(jrc_n, jcs_n)` parameters (`jcs_n` in kPa) for `BB` materials.
    #[inline]
    pub fn barton_bandis_scaled(&self) -> Option<(f64, f64)> {
        match &self.compiled {
            CompiledModel::BartonBandis { jrc_n, jcs_n, .. } => Some((*jrc_n, *jcs_n)),
            _ => None,
        }
    }

    /// Reference stiffness metadata stored on `HS` (`HardeningSoil`) materials.
    #[inline]
    pub fn hardening_soil_stiffness(&self) -> Option<HardeningSoilStiffness> {
        match &self.compiled {
            CompiledModel::HardeningSoil { stiffness, .. } => Some(*stiffness),
            _ => None,
        }
    }

    /// SHANSEP overconsolidation ratio `OCR(y)` at slice-base elevation `y` (`None` if not `SH`).
    #[inline]
    pub fn shansep_ocr_at(&self, elevation_y: Option<f64>) -> Option<f64> {
        match &self.compiled {
            CompiledModel::Shansep {
                ocr_top,
                ocr_bottom,
                y_top,
                y_bottom,
                has_profile,
                ..
            } => {
                if !*has_profile {
                    return Some(*ocr_top);
                }
                let Some(y) = elevation_y else {
                    return Some(*ocr_top);
                };
                if y.is_nan() {
                    return Some(f64::NAN);
                }
                let t = ((*y_top - y) / (*y_top - *y_bottom)).clamp(0.0, 1.0);
                Some(*ocr_top + t * (*ocr_bottom - *ocr_top))
            }
            _ => None,
        }
    }

    /// SHANSEP undrained strength `su(sigma'_v, y)` [kPa] (`None` if not `SH`).
    #[inline]
    pub fn shansep_su_at(&self, sigma_v_eff: f64, elevation_y: Option<f64>) -> Option<f64> {
        match &self.compiled {
            CompiledModel::Shansep {
                s_ratio,
                m_exp,
                su_min,
                ..
            } => {
                let ocr = self.shansep_ocr_at(elevation_y)?;
                let sv = np_max(sigma_v_eff, 0.0);
                Some(*su_min + *s_ratio * sv * ocr.powf(*m_exp))
            }
            _ => None,
        }
    }

    /// SANISAND mobilized peak friction angle `phi(sigma'_n)` [deg] (`None` if not `SS`).
    #[inline]
    pub fn sanisand_friction_angle_deg(&self, sigma_n_eff: f64) -> Option<f64> {
        match &self.compiled {
            CompiledModel::Sanisand {
                m_c,
                void_ratio,
                e_c0,
                lambda_c,
                xi,
                n_b,
                p_at,
                phi_min_deg,
            } => {
                let p = np_max(sigma_n_eff, 1e-6);
                if p.is_nan() {
                    return Some(f64::NAN);
                }
                let psi = *void_ratio - (*e_c0 - *lambda_c * (p / *p_at).powf(*xi));
                let mb = *m_c * (-*n_b * psi).exp();
                Some(sanisand_phi_deg(mb).clamp(*phi_min_deg, 50.0))
            }
            _ => None,
        }
    }

    #[inline]
    fn sanisand_tau_raw(&self, sigma_n_eff: f64) -> f64 {
        let sn = np_max(sigma_n_eff, 0.0);
        if sn.is_nan() {
            return f64::NAN;
        }
        let phi_deg = self
            .sanisand_friction_angle_deg(sn)
            .expect("sanisand_tau_raw called on non-SANISAND material");
        sn * phi_deg.to_radians().tan()
    }
}
