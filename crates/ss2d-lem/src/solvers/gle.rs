//! General Limit Equilibrium (`solve_gle`, `spencer`, `morgenstern_price`) and force-equilibrium
//! solvers (`janbu_simplified`, `janbu_corrected`, `corps1`, `corps2`, `lowe_karafiath`)
//!.

use std::f64::consts::PI;

use ss2d_core::{IntersliceFunction, LemMethod, SlipSurfaceDef};

use crate::loads::brentq;
use crate::runner::SolverOptions;
use crate::slicing::SliceSet;
use crate::solvers::moment::{
    bishop_simplified, check_admissibility, initial_sigma_n, ordinary, strength_for_slices,
    DEFAULT_M_ALPHA_MIN,
};
use crate::LemResult;

pub const DEFAULT_E_MAX_RATIO: f64 = 50.0;
pub const F_MAX: f64 = 1000.0;
pub const FALLBACK_WINDOW: (f64, f64) = (0.35, 4.0);

/// Evaluate interslice function `f(x)` at slice boundaries `xb` (normalized over `[xb[0], xb[n]]`)
///.
pub fn interslice_function(kind: IntersliceFunction, xb: &[f64], start: f64, end: f64) -> Vec<f64> {
    let n = xb.len();
    if n == 0 {
        return Vec::new();
    }
    let x0 = xb[0];
    let span = (xb[n - 1] - x0).max(1e-12);
    match kind {
        IntersliceFunction::Constant => vec![1.0; n],
        IntersliceFunction::HalfSine => xb
            .iter()
            .map(|&x| {
                let t = (x - x0) / span;
                (PI * t).sin()
            })
            .collect(),
        IntersliceFunction::ClippedSine => {
            let a0 = start.clamp(0.0, 1.0).asin();
            let a1 = PI - end.clamp(0.0, 1.0).asin();
            xb.iter()
                .map(|&x| {
                    let t = (x - x0) / span;
                    (a0 + (a1 - a0) * t).sin()
                })
                .collect()
        }
        IntersliceFunction::Trapezoidal => xb
            .iter()
            .map(|&x| {
                let t = (x - x0) / span;
                (t.min(1.0 - t) / 0.25).clamp(0.0, 1.0)
            })
            .collect(),
    }
}

/// Slice data transformed into the solving frame (sliding mass moves toward `-x`)
///.
struct Frame {
    flip: bool,
    alpha: Vec<f64>,
    sin: Vec<f64>,
    cos: Vec<f64>,
    w: Vec<f64>,
    b: Vec<f64>,
    l: Vec<f64>,
    wv: Vec<f64>,
    fh: Vec<f64>,
    u_force: Vec<f64>,
    xm: Vec<f64>,
    yb: Vec<f64>,
    ytop: Vec<f64>,
    ycg: Vec<f64>,
    xb: Vec<f64>,
    yb_bound: Vec<f64>,
    ytop_bound: Option<Vec<f64>>,
    x_o: f64,
    y_o: f64,
    qx_a: Vec<f64>,
    qy_a: Vec<f64>,
    m_a: Vec<f64>,
    qx_p: Vec<f64>,
    qy_p: Vec<f64>,
    m_p: Vec<f64>,
    /// Water thrust excluded from the interslice shear relation, `X = a (E - face_water)`.
    /// All zero (total-force relation) unless `use_effective_interslice` is called.
    face_water: Vec<f64>,
    scale_f: f64,
    scale_m: f64,
}

impl Frame {
    fn new(s: &SliceSet) -> Self {
        let n = s.n();
        let flip = s.direction == 1;
        let sign = if flip { -1.0 } else { 1.0 };
        let idx = |i: usize| -> usize {
            if flip {
                n - 1 - i
            } else {
                i
            }
        };

        let alpha: Vec<f64> = (0..n).map(|i| s.alpha[idx(i)]).collect();
        let sin: Vec<f64> = alpha.iter().map(|a| a.sin()).collect();
        let cos: Vec<f64> = alpha.iter().map(|a| a.cos()).collect();
        let w: Vec<f64> = (0..n).map(|i| s.w[idx(i)]).collect();
        let b: Vec<f64> = (0..n).map(|i| s.b[idx(i)]).collect();
        let l: Vec<f64> = (0..n).map(|i| s.l[idx(i)]).collect();
        let wv: Vec<f64> = (0..n).map(|i| s.wv(idx(i))).collect();
        let fh: Vec<f64> = (0..n).map(|i| s.fh(idx(i))).collect();
        let u_force: Vec<f64> = (0..n)
            .map(|i| {
                let k = idx(i);
                s.u[k] * s.l[k]
            })
            .collect();
        let xm: Vec<f64> = (0..n).map(|i| sign * s.xm[idx(i)]).collect();
        let yb: Vec<f64> = (0..n).map(|i| s.y_base[idx(i)]).collect();
        let ytop: Vec<f64> = (0..n).map(|i| s.y_top[idx(i)]).collect();
        let ycg: Vec<f64> = (0..n).map(|i| s.y_cg[idx(i)]).collect();

        let mut xb_raw = Vec::with_capacity(n + 1);
        if n > 0 {
            xb_raw.extend_from_slice(&s.xl);
            xb_raw.push(s.xr[n - 1]);
        }
        let xb: Vec<f64> = if flip {
            xb_raw.iter().rev().map(|&x| sign * x).collect()
        } else {
            xb_raw
        };

        let base_pts = s.base_points();
        let yb_bound: Vec<f64> = if flip {
            base_pts.iter().rev().map(|p| p.y).collect()
        } else {
            base_pts.iter().map(|p| p.y).collect()
        };

        let ytop_bound = if s.y_top_bound.len() == n + 1 {
            Some(if flip {
                s.y_top_bound.iter().rev().copied().collect()
            } else {
                s.y_top_bound.clone()
            })
        } else {
            None
        };

        let (x_o, y_o) = match s.surface {
            SlipSurfaceDef::Circular { xc, yc, .. } => (sign * xc, yc),
            _ => {
                let x_mid = 0.5 * (xb[0] + xb[n]);
                let y_max = s.y_top.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                (x_mid, y_max + 0.5 * (xb[n] - xb[0]))
            }
        };

        let qx_a: Vec<f64> = (0..n).map(|i| sign * s.qx_a[idx(i)]).collect();
        let qy_a: Vec<f64> = (0..n).map(|i| s.qy_a[idx(i)]).collect();
        let m_a: Vec<f64> = (0..n).map(|i| sign * s.m_a[idx(i)]).collect();
        let qx_p: Vec<f64> = (0..n).map(|i| sign * s.qx_p[idx(i)]).collect();
        let qy_p: Vec<f64> = (0..n).map(|i| s.qy_p[idx(i)]).collect();
        let m_p: Vec<f64> = (0..n).map(|i| sign * s.m_p[idx(i)]).collect();

        let scale_f: f64 = w.iter().sum::<f64>().max(1e-12);
        let scale_m = scale_f * 1.0_f64.max(xb[n] - xb[0]);

        Self {
            flip,
            alpha,
            sin,
            cos,
            w,
            b,
            l,
            wv,
            fh,
            u_force,
            xm,
            yb,
            ytop,
            ycg,
            xb,
            yb_bound,
            ytop_bound,
            x_o,
            y_o,
            qx_a,
            qy_a,
            m_a,
            qx_p,
            qy_p,
            m_p,
            face_water: vec![0.0; n + 1],
            scale_f,
            scale_m,
        }
    }

    /// Apply the interslice inclination to the effective interslice force `E - face_water`.
    ///
    /// A prescribed inclination on the total force would also incline the water thrust, so the FS
    /// of a submerged slope would grow with the depth of water above it. No interslice shear acts
    /// at the two ends of the sliding mass, so they keep a zero thrust.
    fn use_effective_interslice(&mut self, s: &SliceSet) {
        let n = self.b.len();
        if s.face_water.len() != n + 1 {
            return;
        }
        for i in 1..n {
            self.face_water[i] = s.face_water[if self.flip { n - i } else { i }];
        }
    }

    /// Interslice shear at boundary `i` in the solving frame.
    #[inline]
    fn interslice_shear(&self, i: usize, a: f64, e: f64) -> f64 {
        a * (e - self.face_water[i])
    }

    fn ground_slope_at_boundaries(&self) -> Vec<f64> {
        let n = self.b.len();
        if let Some(ytb) = &self.ytop_bound {
            if n >= 1 && ytb.len() == n + 1 {
                let seg: Vec<f64> = (0..n).map(|i| (ytb[i + 1] - ytb[i]) / self.b[i]).collect();
                let mut out = Vec::with_capacity(n + 1);
                out.push(seg[0]);
                for i in 0..n - 1 {
                    out.push(0.5 * (seg[i] + seg[i + 1]));
                }
                out.push(seg[n - 1]);
                return out;
            }
        }
        let g: Vec<f64> = if n > 1 {
            let mut grad = vec![0.0; n];
            grad[0] = (self.ytop[1] - self.ytop[0]) / (self.xm[1] - self.xm[0]);
            grad[n - 1] = (self.ytop[n - 1] - self.ytop[n - 2]) / (self.xm[n - 1] - self.xm[n - 2]);
            for (i, g) in grad.iter_mut().enumerate().take(n - 1).skip(1) {
                *g = (self.ytop[i + 1] - self.ytop[i - 1]) / (self.xm[i + 1] - self.xm[i - 1]);
            }
            grad
        } else {
            vec![0.0; 1]
        };
        let mut out = Vec::with_capacity(n + 1);
        out.push(g[0]);
        for i in 0..n.saturating_sub(1) {
            out.push(0.5 * (g[i] + g[i + 1]));
        }
        out.push(g[n - 1]);
        out
    }

    fn base_slope_at_boundaries(&self) -> Vec<f64> {
        let n = self.alpha.len();
        let t: Vec<f64> = self.alpha.iter().map(|a| a.tan()).collect();
        let mut out = Vec::with_capacity(n + 1);
        out.push(t[0]);
        for i in 0..n.saturating_sub(1) {
            out.push(0.5 * (t[i] + t[i + 1]));
        }
        out.push(t[n - 1]);
        out
    }
}

/// Evaluate `(E, Np, ma)` across all slices for interslice shear/normal ratios `a_coeffs` (`n + 1`)
///.
fn state(
    fos: f64,
    a_coeffs: &[f64],
    fr: &Frame,
    c: &[f64],
    tp: &[f64],
) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let n = fr.w.len();
    let mut e_arr = vec![0.0; n + 1];
    let mut np = vec![0.0; n];
    let mut ma = vec![0.0; n];
    let mut p0_arr = vec![0.0; n];

    let mut e_cur = 0.0;
    for i in 0..n {
        let sin_i = fr.sin[i];
        let cos_i = fr.cos[i];
        let u_i = fr.u_force[i];
        let l_i = fr.l[i];
        let v_i = fr.wv[i] - fr.qy_a[i] - fr.qy_p[i] / fos;
        let hx_i = -fr.fh[i] + fr.qx_a[i] + fr.qx_p[i] / fos;
        let ma_i = cos_i + sin_i * tp[i] / fos;
        let k_i = tp[i] * cos_i / fos - sin_i;
        let al_i = a_coeffs[i];
        let ar_i = if i + 1 == n { 0.0 } else { a_coeffs[i + 1] };
        let x_water = ar_i * fr.face_water[i + 1] - al_i * fr.face_water[i];
        let p0_i = (v_i + x_water - u_i * cos_i - c[i] * l_i * sin_i / fos) / ma_i;
        let den_i = 1.0 + k_i * ar_i / ma_i;
        let a_i = (1.0 + k_i * al_i / ma_i) / den_i;
        let b_i = (-u_i * sin_i + c[i] * l_i * cos_i / fos + k_i * p0_i + hx_i) / den_i;
        e_cur = a_i * e_cur + b_i;
        e_arr[i + 1] = e_cur;
        ma[i] = ma_i;
        p0_arr[i] = p0_i;
    }

    for i in 0..n {
        let al_i = a_coeffs[i];
        let ar_i = if i + 1 == n { 0.0 } else { a_coeffs[i + 1] };
        np[i] = p0_arr[i] + (al_i * e_arr[i] - ar_i * e_arr[i + 1]) / ma[i];
    }

    (e_arr, np, ma)
}

/// Global moment residual about `(fr.x_o, fr.y_o)`.
fn moment(fos: f64, np: &[f64], fr: &Frame, c: &[f64], tp: &[f64]) -> f64 {
    let n = fr.w.len();
    let mut sum = 0.0;
    for i in 0..n {
        let n_tot = np[i] + fr.u_force[i];
        let s_mob = (c[i] * fr.l[i] + np[i] * tp[i]) / fos;
        let dx = fr.xm[i] - fr.x_o;
        let dy = fr.yb[i] - fr.y_o;
        let qx = fr.qx_a[i] + fr.qx_p[i] / fos;
        let qy = fr.qy_a[i] + fr.qy_p[i] / fos;
        let m0 = fr.m_a[i] + fr.m_p[i] / fos;
        sum += -dx * fr.wv[i]
            + n_tot * (dx * fr.cos[i] + dy * fr.sin[i])
            + s_mob * (dx * fr.sin[i] - dy * fr.cos[i])
            + (fr.ycg[i] - fr.y_o) * fr.fh[i]
            + m0
            - fr.x_o * qy
            + fr.y_o * qx;
    }
    sum
}

/// Line of thrust elevation `y_t` and normalized height ratio `(y_t - y_base) / h` at slice
/// boundaries `0..=n`.
fn line_of_thrust(fos: f64, e_arr: &[f64], x_int: &[f64], fr: &Frame) -> (Vec<f64>, Vec<f64>) {
    let n = fr.b.len();
    let mut me = vec![0.0; n + 1];
    for i in 0..n {
        let qx = fr.qx_a[i] + fr.qx_p[i] / fos;
        let qy = fr.qy_a[i] + fr.qy_p[i] / fos;
        let m0 = fr.m_a[i] + fr.m_p[i] / fos;
        let m_ext = m0 - fr.xm[i] * qy + fr.yb[i] * qx;
        let rhs = fr.yb[i] * (e_arr[i + 1] - e_arr[i])
            - 0.5 * fr.b[i] * (x_int[i] + x_int[i + 1])
            - (fr.ycg[i] - fr.yb[i]) * fr.fh[i]
            - m_ext;
        me[i + 1] = me[i] + rhs;
    }

    let mut y_t = vec![f64::NAN; n + 1];
    y_t[0] = fr.yb_bound[0];
    y_t[n] = fr.yb_bound[n];
    let e_tol = 1e-9_f64.max(1e-6 * fr.scale_f);
    for i in 1..n {
        if e_arr[i].abs() > e_tol {
            y_t[i] = me[i] / e_arr[i];
        }
    }

    let h_b: Vec<f64> = if let Some(ytb) = &fr.ytop_bound {
        (0..=n).map(|i| ytb[i] - fr.yb_bound[i]).collect()
    } else {
        let h_mid: Vec<f64> = (0..n).map(|i| fr.ytop[i] - fr.yb[i]).collect();
        let mut hb = vec![0.0; n + 1];
        for i in 1..n {
            hb[i] = 0.5 * (h_mid[i - 1] + h_mid[i]);
        }
        hb
    };

    let mut ratio = vec![f64::NAN; n + 1];
    for i in 0..=n {
        if y_t[i].is_finite() && h_b[i] > 1e-9 {
            ratio[i] = (y_t[i] - fr.yb_bound[i]) / h_b[i];
        }
    }
    (y_t, ratio)
}

/// Normalized force and moment residuals `(r_force, r_moment, ma)`.
fn residuals(
    fos: f64,
    lam: f64,
    fr: &Frame,
    c: &[f64],
    tp: &[f64],
    fint: &[f64],
) -> (f64, f64, Vec<f64>) {
    let a_coeffs: Vec<f64> = fint.iter().map(|&f| lam * f).collect();
    let (e_arr, np, ma) = state(fos, &a_coeffs, fr, c, tp);
    let force = e_arr[fr.w.len()] / fr.scale_f;
    let mom = moment(fos, &np, fr, c, tp) / fr.scale_m;
    (force, mom, ma)
}

/// Check actual global horizontal/vertical forces, free-end shear, and moment equilibrium
///.
fn balanced(
    fos: f64,
    lam: f64,
    fr: &Frame,
    c: &[f64],
    tp: &[f64],
    fint: &[f64],
    tolerance: f64,
) -> bool {
    if !fos.is_finite() || fos <= 0.0 || !lam.is_finite() {
        return false;
    }
    let n = fr.w.len();
    let a_coeffs: Vec<f64> = fint.iter().map(|&f| lam * f).collect();
    let (e_arr, np, _) = state(fos, &a_coeffs, fr, c, tp);
    let mut fx_sum = 0.0;
    let mut fy_sum = 0.0;
    for i in 0..n {
        let n_tot = np[i] + fr.u_force[i];
        let s_mob = (c[i] * fr.l[i] + np[i] * tp[i]) / fos;
        let qx = fr.qx_a[i] + fr.qx_p[i] / fos;
        let qy = fr.qy_a[i] + fr.qy_p[i] / fos;
        fx_sum += -n_tot * fr.sin[i] + s_mob * fr.cos[i] - fr.fh[i] + qx;
        fy_sum += n_tot * fr.cos[i] + s_mob * fr.sin[i] - fr.wv[i] + qy;
    }
    let e_end = e_arr[n];
    let r = [
        e_end / fr.scale_f,
        lam * fint[n] * e_end / fr.scale_f,
        fx_sum / fr.scale_f,
        fy_sum / fr.scale_f,
        moment(fos, &np, fr, c, tp) / fr.scale_m,
    ];
    r.iter().all(|&v| v.is_finite() && v.abs() <= tolerance)
}

/// Bracket and solve `fn(F) = 0` on a geometric grid around `f_guess`.
fn root_1d<F, V>(
    mut func: F,
    f_guess: f64,
    span: (f64, f64),
    n: usize,
    resid_tol: f64,
    mut valid: Option<V>,
) -> f64
where
    F: FnMut(f64) -> f64,
    V: FnMut(f64) -> bool,
{
    let n_pts = n.max(2);
    let log_ratio = (span.1 / span.0).ln();
    let grid: Vec<f64> = (0..n_pts)
        .map(|k| {
            let t = (k as f64) / ((n_pts - 1) as f64);
            f_guess * span.0 * (t * log_ratio).exp()
        })
        .collect();
    let vals: Vec<f64> = grid.iter().map(|&f| func(f)).collect();

    let mut candidates: Vec<(f64, bool, usize)> = Vec::new();
    for k in 0..n_pts {
        if vals[k] == 0.0 {
            let dist = (grid[k] / f_guess).ln().abs();
            candidates.push((dist, true, k));
        }
    }
    for k in 0..n_pts - 1 {
        if vals[k].is_finite() && vals[k + 1].is_finite() && vals[k] * vals[k + 1] < 0.0 {
            let mid = (grid[k] * grid[k + 1]).sqrt();
            let dist = (mid / f_guess).ln().abs();
            candidates.push((dist, false, k));
        }
    }
    candidates.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    for (_, exact, k) in candidates {
        let r = if exact {
            grid[k]
        } else {
            let Some((root, _)) = brentq(
                &mut func,
                grid[k],
                grid[k + 1],
                1e-10,
                8.881784197001252e-16,
                100,
            ) else {
                continue;
            };
            root
        };
        if func(r).abs() < resid_tol {
            let ok = match &mut valid {
                Some(vfn) => vfn(r),
                None => true,
            };
            if ok {
                return r;
            }
        }
    }
    f64::NAN
}

fn is_singular(e_arr: &[f64], fr: &Frame, e_max_ratio: f64) -> bool {
    let limit = e_max_ratio * fr.scale_f;
    e_arr.iter().any(|&e| !e.is_finite() || e.abs() > limit)
}

fn start_estimate(fr: &Frame, c: &[f64], tp: &[f64], fint: &[f64], f_guess: f64) -> f64 {
    let ff = root_1d(
        |f| residuals(f, 0.0, fr, c, tp, fint).0,
        f_guess,
        (0.2, 5.0),
        17,
        1e-6,
        None::<fn(f64) -> bool>,
    );
    let fm = root_1d(
        |f| residuals(f, 0.0, fr, c, tp, fint).1,
        f_guess,
        (0.2, 5.0),
        17,
        1e-6,
        None::<fn(f64) -> bool>,
    );
    let mut sum = 0.0;
    let mut count = 0usize;
    for v in [ff, fm] {
        if v.is_finite() && v > 0.0 {
            sum += v;
            count += 1;
        }
    }
    if count > 0 {
        sum / (count as f64)
    } else {
        f_guess
    }
}

/// Rank a balanced `(F, lam)` root (`0` = best physical downhill root, `3` = non-positive `m_alpha` or singular)
///.
fn root_tier(fos: f64, lam: f64, fr: &Frame, c: &[f64], tp: &[f64], fint: &[f64]) -> u8 {
    let a_coeffs: Vec<f64> = fint.iter().map(|&f| lam * f).collect();
    let (e_arr, _, ma) = state(fos, &a_coeffs, fr, c, tp);
    if ma.iter().any(|&m| !m.is_finite() || m <= 1e-9)
        || is_singular(&e_arr, fr, DEFAULT_E_MAX_RATIO)
    {
        return 3;
    }
    if e_arr.len() > 2 {
        let e_int = &e_arr[1..e_arr.len() - 1];
        let e_tol = 1e-9_f64.max(1e-4 * fr.scale_f);
        let e_min = e_int.iter().copied().fold(f64::INFINITY, f64::min);
        let e_max = e_int.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let c_mob: f64 = (0..fr.l.len())
            .map(|i| (c[i] * fr.l[i]).max(0.0))
            .sum::<f64>()
            / fos.max(1.0);
        let e_sev = (0.02 * fr.scale_f).max((0.15 * c_mob).min(0.08 * fr.scale_f));
        let n_tension = e_int.iter().filter(|&&e| e < -e_tol).count();
        if n_tension >= 2usize.max(e_int.len() / 2) {
            return 2;
        }
        if e_min < -e_tol && (e_max <= e_tol || (-e_min > 0.35 * e_max && -e_min > e_sev)) {
            return 2;
        }
    }
    if lam <= 0.05 {
        0
    } else {
        1
    }
}

/// Damped 2D Newton-Raphson solver for `(F, lam)`.
fn solve_hybr_2d(
    fr: &Frame,
    c: &[f64],
    tp: &[f64],
    fint: &[f64],
    f_init: f64,
    lam_init: f64,
    xtol: f64,
) -> Option<(f64, f64)> {
    let eval = |f: f64, lam: f64| -> (f64, f64) {
        if f <= 1e-3 || !f.is_finite() || !lam.is_finite() {
            return (1e3, 1e3);
        }
        let (r1, r2, _) = residuals(f, lam, fr, c, tp, fint);
        if !r1.is_finite() || !r2.is_finite() {
            (1e3, 1e3)
        } else {
            (r1, r2)
        }
    };

    let mut f = f_init.max(1e-2);
    let mut lam = lam_init;
    let (mut r1, mut r2) = eval(f, lam);
    let mut norm = r1.hypot(r2);

    for _ in 0..60 {
        if norm <= 1e-12 {
            return Some((f, lam));
        }
        let hf = 1e-7 * f.abs().max(1.0);
        let hl = 1e-7 * lam.abs().max(1.0);
        let (r1_f, r2_f) = eval(f + hf, lam);
        let (r1_l, r2_l) = eval(f, lam + hl);
        let j11 = (r1_f - r1) / hf;
        let j21 = (r2_f - r2) / hf;
        let j12 = (r1_l - r1) / hl;
        let j22 = (r2_l - r2) / hl;

        let det = j11 * j22 - j12 * j21;
        if !det.is_finite() || det.abs() <= 1e-20 {
            break;
        }
        let mut df = -(j22 * r1 - j12 * r2) / det;
        let mut dlam = -(-j21 * r1 + j11 * r2) / det;

        // Trust-region step cap so Newton does not jump over an m_alpha pole
        let step_len = (df / f.max(1.0)).hypot(dlam);
        if step_len > 0.75 {
            let scale = 0.75 / step_len;
            df *= scale;
            dlam *= scale;
        }

        let mut accepted = false;
        let mut alpha = 1.0;
        for _ in 0..12 {
            let f_try = f + alpha * df;
            let lam_try = lam + alpha * dlam;
            if f_try > 1e-3 {
                let (nr1, nr2) = eval(f_try, lam_try);
                let nnorm = nr1.hypot(nr2);
                if nnorm.is_finite() && (nnorm < norm || nnorm <= 1e-11) {
                    f = f_try;
                    lam = lam_try;
                    r1 = nr1;
                    r2 = nr2;
                    norm = nnorm;
                    accepted = true;
                    break;
                }
            }
            alpha *= 0.5;
        }

        if !accepted {
            // Accept a small full step if it keeps residuals finite, else stop
            let f_try = f + 0.25 * df;
            let lam_try = lam + 0.25 * dlam;
            if f_try > 1e-3 {
                let (nr1, nr2) = eval(f_try, lam_try);
                let nnorm = nr1.hypot(nr2);
                if nnorm.is_finite() && nnorm < 10.0 {
                    f = f_try;
                    lam = lam_try;
                    r1 = nr1;
                    r2 = nr2;
                    norm = nnorm;
                } else {
                    break;
                }
            } else {
                break;
            }
        }

        if (alpha * df).hypot(alpha * dlam) <= xtol * f.hypot(lam).max(1.0) && norm <= 1e-7 {
            return Some((f, lam));
        }
    }

    if norm <= 1e-7 {
        Some((f, lam))
    } else {
        None
    }
}

/// Solve `R1 = R2 = 0` for `(F, lambda)` with fixed slice strengths.
fn solve_linear(
    fr: &Frame,
    c: &[f64],
    tp: &[f64],
    fint: &[f64],
    mut f0: f64,
    lam0: f64,
    tol: f64,
) -> (f64, f64) {
    let xtol = tol.min(1e-9);
    let mut best_tier = 4u8;
    let mut best_fallback: Option<(f64, f64)> = None;

    let try_hybr = |f_start: f64,
                    lams: &[f64],
                    best_tier: &mut u8,
                    best_fallback: &mut Option<(f64, f64)>|
     -> Option<(f64, f64)> {
        for &l0 in lams {
            if let Some((f_s, lam_s)) = solve_hybr_2d(fr, c, tp, fint, f_start, l0, xtol) {
                if balanced(f_s, lam_s, fr, c, tp, fint, 1e-7) {
                    let tier = root_tier(f_s, lam_s, fr, c, tp, fint);
                    if tier < *best_tier {
                        *best_tier = tier;
                        *best_fallback = Some((f_s, lam_s));
                    }
                    if tier == 0 {
                        return Some((f_s, lam_s));
                    }
                }
            }
        }
        None
    };

    if let Some(out) = try_hybr(f0, &[lam0], &mut best_tier, &mut best_fallback) {
        return out;
    }
    if let Some(out) = try_hybr(
        f0,
        &[-0.15, -0.35, 0.3, -0.6],
        &mut best_tier,
        &mut best_fallback,
    ) {
        return out;
    }
    f0 = start_estimate(fr, c, tp, fint, f0);
    if let Some(out) = try_hybr(
        f0,
        &[lam0, -0.15, -0.35, -0.7, 0.3],
        &mut best_tier,
        &mut best_fallback,
    ) {
        return out;
    }
    if best_tier == 1 {
        if let Some(fb) = best_fallback {
            return fb;
        }
    }

    let mut consider = |f_s: f64, lam_s: f64| -> bool {
        let tier = root_tier(f_s, lam_s, fr, c, tp, fint);
        if tier < best_tier {
            best_tier = tier;
            best_fallback = Some((f_s, lam_s));
        }
        tier == 0
    };

    let f_force = |lam: f64| -> f64 {
        root_1d(
            |f| residuals(f, lam, fr, c, tp, fint).0,
            f0,
            FALLBACK_WINDOW,
            12,
            1e-6,
            None::<fn(f64) -> bool>,
        )
    };
    let h = |lam: f64| -> f64 {
        let f = f_force(lam);
        if !f.is_finite() {
            f64::NAN
        } else {
            residuals(f, lam, fr, c, tp, fint).1
        }
    };

    let lams: [f64; 19] = [
        -2.5, -1.9, -1.4, -1.0, -0.75, -0.5, -0.35, -0.2, -0.1, 0.0, 0.1, 0.2, 0.35, 0.5, 0.75,
        1.0, 1.4, 1.9, 2.5,
    ];
    let hv: Vec<f64> = lams.iter().map(|&x| h(x)).collect();
    let lo = FALLBACK_WINDOW.0 * f0;
    let hi = FALLBACK_WINDOW.1 * f0;

    let mut candidates: Vec<(f64, u8, bool, usize)> = Vec::new();
    for k in 0..lams.len() {
        if !hv[k].is_finite() {
            continue;
        }
        if hv[k] == 0.0 {
            candidates.push((lams[k].abs(), if lams[k] <= 0.0 { 0 } else { 1 }, true, k));
        } else if k + 1 < lams.len() && hv[k + 1].is_finite() && hv[k] * hv[k + 1] < 0.0 {
            let mid = 0.5 * (lams[k] + lams[k + 1]);
            candidates.push((mid.abs(), if mid <= 0.0 { 0 } else { 1 }, false, k));
        }
    }
    candidates.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
    });

    for (_, _, exact, k) in candidates {
        let lam_opt = if exact {
            Some(lams[k])
        } else {
            brentq(&h, lams[k], lams[k + 1], 1e-10, 8.881784197001252e-16, 100).map(|(r, _)| r)
        };
        if let Some(lam) = lam_opt {
            if lam.is_finite() {
                let f = f_force(lam);
                if f >= lo && f <= hi && balanced(f, lam, fr, c, tp, fint, 1e-7) {
                    if consider(f, lam) {
                        return (f, lam);
                    }
                } else if f.is_finite() {
                    if let Some((f_p, lam_p)) = solve_hybr_2d(fr, c, tp, fint, f, lam, xtol) {
                        if f_p >= lo
                            && f_p <= hi
                            && balanced(f_p, lam_p, fr, c, tp, fint, 1e-7)
                            && consider(f_p, lam_p)
                        {
                            return (f_p, lam_p);
                        }
                    }
                }
            }
        }
    }

    best_fallback.unwrap_or((f64::NAN, f64::NAN))
}

fn initial_f_start(s: &SliceSet) -> Option<f64> {
    let start = if s.is_circular() {
        bishop_simplified(s, 1e-6, 100, DEFAULT_M_ALPHA_MIN)
    } else {
        ordinary(s, 1e-9, 50)
    };
    if start.ok() && start.fos > F_MAX {
        None
    } else if start.ok() {
        Some(start.fos)
    } else {
        Some(1.0)
    }
}

fn strengths_frame(
    s: &SliceSet,
    fr: &Frame,
    sigma_n_frame: Option<&[f64]>,
) -> (Vec<f64>, Vec<f64>) {
    let n = s.n();
    let sn_world: Vec<f64> = match sigma_n_frame {
        None => initial_sigma_n(s),
        Some(sn_f) => {
            if fr.flip {
                sn_f.iter().rev().copied().collect()
            } else {
                sn_f.to_vec()
            }
        }
    };
    let (c_w, tp_w) = strength_for_slices(s, &sn_world);
    if fr.flip {
        (
            (0..n).map(|i| c_w[n - 1 - i]).collect(),
            (0..n).map(|i| tp_w[n - 1 - i]).collect(),
        )
    } else {
        (c_w, tp_w)
    }
}

/// General Limit Equilibrium (`LemMethod::Spencer` or `LemMethod::Gle`) solver
///.
#[allow(clippy::too_many_arguments)]
pub fn solve_gle(
    s: &SliceSet,
    method: LemMethod,
    interslice: IntersliceFunction,
    tol: f64,
    max_outer: usize,
    f_start: f64,
    f_end: f64,
    m_alpha_min: f64,
    e_max_ratio: f64,
) -> LemResult {
    let fr = Frame::new(s);
    let fint = interslice_function(interslice, &fr.xb, f_start, f_end);
    let nonlinear = s.materials.iter().any(|m| m.nonlinear);
    let (mut c, mut tp) = strengths_frame(s, &fr, None);

    let Some(mut f0) = initial_f_start(s) else {
        return LemResult::failed(
            method,
            0,
            format!("FoS > {F_MAX} (practically stable; not solved)"),
        );
    };
    let mut lam0 = 0.0;
    let mut f = f64::NAN;
    let mut lam = f64::NAN;
    let mut it = 0usize;
    let mut converged_outer = false;

    for outer in 1..=max_outer {
        it = outer;
        let (f_sol, lam_sol) = solve_linear(&fr, &c, &tp, &fint, f0, lam0, tol);
        f = f_sol;
        lam = lam_sol;
        if !f.is_finite() || f <= 0.0 {
            return LemResult::failed(method, it, "GLE did not converge");
        }
        if !nonlinear {
            converged_outer = true;
            break;
        }
        let a_coeffs: Vec<f64> = fint.iter().map(|&fv| lam * fv).collect();
        let (_, np, _) = state(f, &a_coeffs, &fr, &c, &tp);
        let sn_frame: Vec<f64> = (0..fr.l.len())
            .map(|i| (np[i] / fr.l[i]).max(0.0))
            .collect();
        let (c_new, tp_new) = strengths_frame(s, &fr, Some(&sn_frame));
        if it > 1 && (f - f0).abs() < tol.max(1e-10) * f {
            let (r1_n, r2_n, _) = residuals(f, lam, &fr, &c_new, &tp_new, &fint);
            if r1_n.abs().max(r2_n.abs()) <= tol.max(1e-7) {
                c = c_new;
                tp = tp_new;
                converged_outer = true;
                break;
            }
        }
        c = c_new;
        tp = tp_new;
        f0 = f;
        lam0 = lam;
    }

    if !converged_outer {
        return LemResult::failed(method, it, "did not converge");
    }

    let n = fr.w.len();
    let mut a_eff: Vec<f64> = fint.iter().map(|&fv| lam * fv).collect();
    a_eff[n] = 0.0;
    let (e_arr, np, ma) = state(f, &a_eff, &fr, &c, &tp);
    let lam_rep = -lam;
    let x_int: Vec<f64> = (0..=n).map(|i| a_eff[i] * e_arr[i]).collect();

    if is_singular(&e_arr, &fr, e_max_ratio) || is_singular(&x_int, &fr, e_max_ratio) {
        return LemResult::failed(method, it, "singular interslice forces");
    }
    if !balanced(f, lam, &fr, &c, &tp, &fint, tol.max(1e-7)) {
        return LemResult::failed(method, it, "unbalanced forces or moment");
    }
    let ma_min = ma.iter().copied().fold(f64::INFINITY, f64::min);
    if ma_min <= 1e-9 || !ma_min.is_finite() {
        let mut failed = LemResult::failed(method, it, "m_alpha <= 0 (steep negative base angle)");
        failed.m_alpha_min = ma_min;
        failed.lam = lam_rep;
        return failed;
    }

    let (r_f, r_m, _) = residuals(f, lam, &fr, &c, &tp, &fint);
    let cohesion_force: Vec<f64> = (0..n).map(|i| c[i] * fr.l[i]).collect();
    let base_strength: Vec<f64> = (0..n).map(|i| cohesion_force[i] + np[i] * tp[i]).collect();
    let s_mob: Vec<f64> = base_strength.iter().map(|&bs| bs / f).collect();
    let x_conv: Vec<f64> = x_int.iter().map(|&x| -x).collect();
    let (ty, tr) = line_of_thrust(f, &e_arr, &x_int, &fr);

    let to_world = |v: &[f64]| -> Vec<f64> {
        if fr.flip {
            v.iter().rev().copied().collect()
        } else {
            v.to_vec()
        }
    };

    let res = LemResult {
        fos: f,
        method,
        converged: true,
        iterations: it,
        m_alpha_min: ma_min,
        message: String::new(),
        lam: lam_rep,
        admissible: true,
        issue: String::new(),
        force_residual: r_f.abs(),
        moment_residual: r_m.abs(),
        janbu_f0: f64::NAN,
        base_normal_eff: to_world(&np),
        base_shear_mob: to_world(&s_mob),
        interslice_e: to_world(&e_arr),
        interslice_x: to_world(&x_conv),
        thrust_y: to_world(&ty),
        thrust_ratio: to_world(&tr),
    };

    check_admissibility(
        res,
        &ma,
        &base_strength,
        &fr.w,
        m_alpha_min,
        Some(&np),
        Some(&e_arr),
        Some(&cohesion_force),
        Some(&fr.l),
    )
}

/// Force-equilibrium solver with prescribed interslice coefficients `coeffs(&fr)`, applied to the
/// effective interslice force: `X = a (E - face_water)`.
fn force_method<C>(
    s: &SliceSet,
    method: LemMethod,
    coeffs: C,
    max_outer: usize,
    tol: f64,
    m_alpha_min: f64,
    e_max_ratio: f64,
) -> LemResult
where
    C: FnOnce(&Frame) -> Vec<f64>,
{
    let mut fr = Frame::new(s);
    fr.use_effective_interslice(s);
    let a_coeffs = coeffs(&fr);
    let nonlinear = s.materials.iter().any(|m| m.nonlinear);
    let (mut c, mut tp) = strengths_frame(s, &fr, None);
    let Some(mut f0) = initial_f_start(s) else {
        return LemResult::failed(
            method,
            0,
            format!("FoS > {F_MAX} (practically stable; not solved)"),
        );
    };

    let n = fr.w.len();
    let mut f = f64::NAN;
    let mut it = 0usize;
    let mut converged_outer = false;

    for outer in 1..=max_outer {
        it = outer;
        let eval_fn = |f_trial: f64| -> f64 {
            let (e_arr, _, _) = state(f_trial, &a_coeffs, &fr, &c, &tp);
            e_arr[n] / fr.scale_f
        };
        let valid_fn = |f_trial: f64| -> bool {
            (0..n).all(|i| {
                let ma_i = fr.cos[i] + fr.sin[i] * tp[i] / f_trial;
                ma_i.is_finite() && ma_i > 1e-9
            })
        };
        f = root_1d(eval_fn, f0, (0.2, 5.0), 17, tol, Some(valid_fn));
        if !f.is_finite() {
            f = root_1d(eval_fn, f0, (0.05, 20.0), 40, tol, Some(valid_fn));
        }
        if !f.is_finite() || f <= 0.0 {
            return LemResult::failed(method, it, "no force-equilibrium root");
        }
        if !nonlinear {
            converged_outer = true;
            break;
        }
        let (_, np, _) = state(f, &a_coeffs, &fr, &c, &tp);
        let sn_frame: Vec<f64> = (0..n).map(|i| (np[i] / fr.l[i]).max(0.0)).collect();
        let (c_new, tp_new) = strengths_frame(s, &fr, Some(&sn_frame));
        if it > 1 && (f - f0).abs() < tol.max(1e-10) * f {
            let r_n = (state(f, &a_coeffs, &fr, &c_new, &tp_new).0[n] / fr.scale_f).abs();
            if r_n <= tol.max(1e-7) {
                c = c_new;
                tp = tp_new;
                converged_outer = true;
                break;
            }
        }
        c = c_new;
        tp = tp_new;
        f0 = f;
    }

    if !converged_outer {
        return LemResult::failed(method, it, "did not converge");
    }

    let mut a_eff = a_coeffs;
    a_eff[n] = 0.0;
    let (e_arr, np, ma) = state(f, &a_eff, &fr, &c, &tp);
    if is_singular(&e_arr, &fr, e_max_ratio) {
        return LemResult::failed(method, it, "singular interslice forces");
    }
    let ma_min = ma.iter().copied().fold(f64::INFINITY, f64::min);
    if ma_min <= 1e-9 || !ma_min.is_finite() {
        let mut failed = LemResult::failed(method, it, "m_alpha <= 0 (steep negative base angle)");
        failed.m_alpha_min = ma_min;
        return failed;
    }

    let f_res = (e_arr[n] / fr.scale_f).abs();
    let m_res = (moment(f, &np, &fr, &c, &tp) / fr.scale_m).abs();
    let cohesion_force: Vec<f64> = (0..n).map(|i| c[i] * fr.l[i]).collect();
    let base_strength: Vec<f64> = (0..n).map(|i| cohesion_force[i] + np[i] * tp[i]).collect();
    let s_mob: Vec<f64> = base_strength.iter().map(|&bs| bs / f).collect();
    let x_int: Vec<f64> = (0..=n)
        .map(|i| fr.interslice_shear(i, a_eff[i], e_arr[i]))
        .collect();
    let x_conv: Vec<f64> = x_int.iter().map(|&x| -x).collect();
    let (ty, tr) = line_of_thrust(f, &e_arr, &x_int, &fr);

    let to_world = |v: &[f64]| -> Vec<f64> {
        if fr.flip {
            v.iter().rev().copied().collect()
        } else {
            v.to_vec()
        }
    };

    let res = LemResult {
        fos: f,
        method,
        converged: true,
        iterations: it,
        m_alpha_min: ma_min,
        message: String::new(),
        lam: f64::NAN,
        admissible: true,
        issue: String::new(),
        force_residual: f_res,
        moment_residual: m_res,
        janbu_f0: f64::NAN,
        base_normal_eff: to_world(&np),
        base_shear_mob: to_world(&s_mob),
        interslice_e: to_world(&e_arr),
        interslice_x: to_world(&x_conv),
        thrust_y: to_world(&ty),
        thrust_ratio: to_world(&tr),
    };

    check_admissibility(
        res,
        &ma,
        &base_strength,
        &fr.w,
        m_alpha_min,
        Some(&np),
        Some(&e_arr),
        Some(&cohesion_force),
        Some(&fr.l),
    )
}

/// Janbu (1973) empirical shear-force correction factor `f0 = 1 + b1 * (r - 1.4 * r^2)`
/// saturated at the peak `r = 1 / 2.8`.
pub fn janbu_correction_factor(s: &SliceSet) -> f64 {
    let pts = s.base_points();
    if pts.len() < 2 {
        return 1.0;
    }
    let p0 = pts[0];
    let p1 = pts[pts.len() - 1];
    let chord = p1 - p0;
    let len = chord.length();
    if len <= 0.0 {
        return 1.0;
    }
    let nvec_x = -chord.y / len;
    let nvec_y = chord.x / len;
    let min_proj = pts
        .iter()
        .map(|&p| (p.x - p0.x) * nvec_x + (p.y - p0.y) * nvec_y)
        .fold(f64::INFINITY, f64::min);
    let d = (-min_proj).max(0.0);

    let (cs, tp) = strength_for_slices(s, &initial_sigma_n(s));
    let b1 = if cs.iter().all(|&c| c <= 0.0) {
        0.31
    } else if tp.iter().all(|&t| t <= 0.0) {
        0.69
    } else {
        0.50
    };
    let r = (d / len).min(1.0 / 2.8);
    1.0 + b1 * (r - 1.4 * r * r)
}

pub fn spencer(s: &SliceSet, opts: &SolverOptions) -> LemResult {
    solve_gle(
        s,
        LemMethod::Spencer,
        IntersliceFunction::Constant,
        opts.tol,
        opts.max_iter,
        opts.f_start,
        opts.f_end,
        opts.m_alpha_min,
        opts.e_max_ratio,
    )
}

pub fn morgenstern_price(s: &SliceSet, opts: &SolverOptions) -> LemResult {
    solve_gle(
        s,
        LemMethod::Gle,
        opts.interslice,
        opts.tol,
        opts.max_iter,
        opts.f_start,
        opts.f_end,
        opts.m_alpha_min,
        opts.e_max_ratio,
    )
}

pub fn janbu_simplified(s: &SliceSet, opts: &SolverOptions) -> LemResult {
    force_method(
        s,
        LemMethod::JanbuSimplified,
        |fr| vec![0.0; fr.xb.len()],
        opts.max_iter,
        opts.tol,
        opts.m_alpha_min,
        opts.e_max_ratio,
    )
}

pub fn janbu_corrected(s: &SliceSet, opts: &SolverOptions) -> LemResult {
    let mut res = janbu_simplified(s, opts);
    res.method = LemMethod::JanbuCorrected;
    if res.ok() {
        let f0 = janbu_correction_factor(s);
        res.fos *= f0;
        res.janbu_f0 = f0;
        for sm in &mut res.base_shear_mob {
            *sm /= f0;
        }
    }
    res
}

pub fn corps1(s: &SliceSet, opts: &SolverOptions) -> LemResult {
    force_method(
        s,
        LemMethod::Corps1,
        |fr| {
            let y_ref = fr.ytop_bound.as_deref().unwrap_or(&fr.yb_bound);
            let n_b = fr.xb.len();
            let slope = (y_ref[n_b - 1] - y_ref[0]) / (fr.xb[n_b - 1] - fr.xb[0]);
            vec![-slope; n_b]
        },
        opts.max_iter,
        opts.tol,
        opts.m_alpha_min,
        opts.e_max_ratio,
    )
}

pub fn corps2(s: &SliceSet, opts: &SolverOptions) -> LemResult {
    force_method(
        s,
        LemMethod::Corps2,
        |fr| {
            fr.ground_slope_at_boundaries()
                .into_iter()
                .map(|g| -g)
                .collect()
        },
        opts.max_iter,
        opts.tol,
        opts.m_alpha_min,
        opts.e_max_ratio,
    )
}

pub fn lowe_karafiath(s: &SliceSet, opts: &SolverOptions) -> LemResult {
    force_method(
        s,
        LemMethod::LoweKarafiath,
        |fr| {
            let gs = fr.ground_slope_at_boundaries();
            let bs = fr.base_slope_at_boundaries();
            gs.into_iter()
                .zip(bs)
                .map(|(g, b)| {
                    let th = 0.5 * (g.atan() + b.atan());
                    -th.tan()
                })
                .collect()
        },
        opts.max_iter,
        opts.tol,
        opts.m_alpha_min,
        opts.e_max_ratio,
    )
}

/// Dispatch any `LemMethod` (including `Ordinary` and `Bishop`) to its solver.
pub fn solve_method(
    method: LemMethod,
    slices: &SliceSet,
    solver_opts: &SolverOptions,
) -> LemResult {
    match method {
        LemMethod::Ordinary => ordinary(slices, solver_opts.tol, solver_opts.max_iter),
        LemMethod::Bishop => bishop_simplified(
            slices,
            solver_opts.tol,
            solver_opts.max_iter,
            solver_opts.m_alpha_min,
        ),
        LemMethod::Spencer => spencer(slices, solver_opts),
        LemMethod::Gle => morgenstern_price(slices, solver_opts),
        LemMethod::JanbuSimplified => janbu_simplified(slices, solver_opts),
        LemMethod::JanbuCorrected => janbu_corrected(slices, solver_opts),
        LemMethod::Corps1 => corps1(slices, solver_opts),
        LemMethod::Corps2 => corps2(slices, solver_opts),
        LemMethod::LoweKarafiath => lowe_karafiath(slices, solver_opts),
    }
}
