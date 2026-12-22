//! Moment-equilibrium solvers (`ordinary`, `bishop_simplified`) and `check_admissibility`
//!.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use ss2d_core::{LemMethod, SlipSurfaceDef};
use ss2d_materials::StrengthContext;

use crate::loads::brentq;
use crate::slicing::SliceSet;
use crate::LemResult;

pub const DEFAULT_M_ALPHA_MIN: f64 = 0.2;

fn fmt_g(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// Flag numerically or physically unreliable Limit Equilibrium solutions
///.
#[allow(clippy::too_many_arguments)]
pub fn check_admissibility(
    mut res: LemResult,
    ma: &[f64],
    base_strength: &[f64],
    w: &[f64],
    m_alpha_min: f64,
    base_normal_eff: Option<&[f64]>,
    interslice_e: Option<&[f64]>,
    cohesion_force: Option<&[f64]>,
    base_length: Option<&[f64]>,
) -> LemResult {
    let mut issues = Vec::new();
    let w_sum = w.iter().sum::<f64>().max(1e-12);
    let w_mean = w_sum / (w.len().max(1) as f64);

    let ma_min = ma.iter().copied().fold(f64::INFINITY, f64::min);
    if ma_min < m_alpha_min {
        issues.push(format!("mα,min = {ma_min:.2} < {}", fmt_g(m_alpha_min)));
    }

    let tol = -1e-3 * w_mean;
    let bs_min = base_strength.iter().copied().fold(f64::INFINITY, f64::min);
    if bs_min < tol {
        issues.push("negative base shear resistance (tension at the base)".to_string());
    }

    if let Some(n_eff) = base_normal_eff {
        let n_floor = 1e-3 * w_mean;
        let n_sl = n_eff.len();
        let beyond: Vec<bool> = (0..n_sl)
            .map(|i| {
                let thresh = if let Some(cf) = cohesion_force {
                    (0.5 * cf[i]).max(n_floor)
                } else {
                    (0.1 * w[i]).max(n_floor)
                };
                n_eff[i] < -thresh
            })
            .collect();

        if beyond.iter().any(|&b| b) {
            let len_arr: Vec<f64> = match base_length {
                Some(bl) => bl.to_vec(),
                None => vec![1.0; n_sl],
            };
            let len_tot = len_arr.iter().sum::<f64>().max(1e-12);
            let mut cum = 0.0;
            let mut interior = vec![false; n_sl];
            for i in 0..n_sl {
                let start = cum / len_tot;
                cum += len_arr[i];
                let end = cum / len_tot;
                if n_sl >= 4 && i > 0 && i + 1 < n_sl {
                    interior[i] = start > 0.05 && end < 0.95;
                }
            }
            let tens_len_frac: f64 = (0..n_sl)
                .filter(|&i| beyond[i])
                .map(|i| len_arr[i])
                .sum::<f64>()
                / len_tot;
            let tens_force_frac: f64 = (0..n_sl)
                .filter(|&i| beyond[i])
                .map(|i| -n_eff[i])
                .sum::<f64>()
                / w_sum;
            let any_interior = (0..n_sl).any(|i| beyond[i] && interior[i]);
            if any_interior || tens_len_frac > 0.05 || tens_force_frac > 0.015 {
                issues
                    .push("negative effective base normal force (tension at the base)".to_string());
            }
        }
    }

    if let Some(e_arr) = interslice_e {
        if e_arr.len() > 2 {
            let e_int = &e_arr[1..e_arr.len() - 1];
            let e_tol = 1e-9_f64.max(1e-4 * w_sum);
            let n_tension = e_int.iter().filter(|&&e| e < -e_tol).count();
            let e_min = e_int.iter().copied().fold(f64::INFINITY, f64::min);
            let e_max = e_int.iter().copied().fold(f64::NEG_INFINITY, f64::max);

            let mut e_sev = 0.02 * w_sum;
            if let Some(cf) = cohesion_force {
                let f_eff = if res.fos.is_finite() {
                    res.fos.max(1.0)
                } else {
                    1.0
                };
                let c_mob = cf.iter().map(|&c| c.max(0.0)).sum::<f64>() / f_eff;
                e_sev = e_sev.max((0.15 * c_mob).min(0.08 * w_sum));
            }
            if n_tension >= 2usize.max(e_int.len() / 2) {
                issues.push(format!(
                    "widespread interslice tension ({n_tension}/{})",
                    e_int.len()
                ));
            } else if e_min < -e_tol
                && (e_max <= e_tol || (-e_min > 0.35 * e_max && -e_min > e_sev))
            {
                issues.push(format!(
                    "severe interslice tension (min E = {e_min:.1} kN/m)"
                ));
            }
        }
    }

    res.admissible = issues.is_empty();
    res.issue = issues.join("; ");
    res
}

/// Evaluate `(c, tan_phi)` vectors for all slices at trial effective normal stress `sigma_n`
///.
pub fn strength_for_slices(s: &SliceSet, sigma_n: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let n = s.n();
    let mut c = Vec::with_capacity(n);
    let mut tp = Vec::with_capacity(n);
    for (i, &sigma_n_eff) in sigma_n.iter().enumerate().take(n) {
        let mat = &s.materials[s.mat_idx[i]];
        let ctx = StrengthContext {
            sigma_n_eff,
            sigma_v_eff: if mat.uses_vertical_stress {
                Some(s.sigma_v_eff[i])
            } else {
                None
            },
            elevation_y: if mat.uses_elevation {
                Some(s.y_base[i])
            } else {
                None
            },
        };
        let inst = mat.evaluate(ctx);
        c.push(inst.c);
        tp.push(inst.tan_phi);
    }
    (c, tp)
}

/// `(c, tan_phi)` on the base of slice `i` at `sigma_n ~ W/b - u`.
pub fn slice_strength(s: &SliceSet, i: usize) -> (f64, f64) {
    let mat = &s.materials[s.mat_idx[i]];
    let sn = (s.w[i] / s.b[i] - s.u[i]).max(0.0);
    let ctx = StrengthContext {
        sigma_n_eff: sn,
        sigma_v_eff: if mat.uses_vertical_stress {
            Some(s.sigma_v_eff[i])
        } else {
            None
        },
        elevation_y: if mat.uses_elevation {
            Some(s.y_base[i])
        } else {
            None
        },
    };
    let inst = mat.evaluate(ctx);
    (inst.c, inst.tan_phi)
}

/// Initial effective normal stress estimate `max(Wv/b - u, 0) * cos²(alpha)`.
pub fn initial_sigma_n(s: &SliceSet) -> Vec<f64> {
    (0..s.n())
        .map(|i| {
            let cos_a = s.alpha[i].cos();
            (s.wv(i) / s.b[i] - s.u[i]).max(0.0) * cos_a * cos_a
        })
        .collect()
}

/// External loads on slice `i` in the solving frame (`x' = sign * x, Fx' = sign * Fx, M0' = sign * M0`)
///.
#[inline]
pub fn frame_ext_at(s: &SliceSet, i: usize, fos: f64) -> (f64, f64, f64) {
    let sign = if s.direction == 1 { -1.0 } else { 1.0 };
    let (qx, qy, m0) = s.ext_at(i, fos);
    (sign * qx, qy, sign * m0)
}

/// GeoStudio hand-calculation Eq. 10: `(total_N, effective_N)` for Simplified Bishop
///.
pub fn bishop_base_normal_forces(
    s: &SliceSet,
    fos: f64,
    c: &[f64],
    tan_phi: &[f64],
) -> (Vec<f64>, Vec<f64>) {
    let n = s.n();
    let mut n_tot = Vec::with_capacity(n);
    let mut n_eff = Vec::with_capacity(n);
    for i in 0..n {
        let sin_a = s.alpha[i].sin();
        let cos_a = s.alpha[i].cos();
        let ma = cos_a + sin_a * tan_phi[i] / fos;
        let (_, qy, _) = frame_ext_at(s, i, fos);
        let pore_force = s.u[i] * s.l[i];
        let tot = (s.wv(i) - qy - (c[i] * s.l[i] - pore_force * tan_phi[i]) * sin_a / fos) / ma;
        n_tot.push(tot);
        n_eff.push(tot - pore_force);
    }
    (n_tot, n_eff)
}

/// Circular driving moment divided by `R`.
fn driving_moment_over_r(s: &SliceSet, fos: f64) -> f64 {
    let sign = if s.direction == 1 { -1.0 } else { 1.0 };
    let (xc_raw, yc, r) = match s.surface {
        SlipSurfaceDef::Circular { xc, yc, r } => (xc, yc, r),
        _ => return f64::NAN,
    };
    let xc = sign * xc_raw;
    let mut w_term = 0.0;
    let mut fh_term = 0.0;
    let mut m_ext = 0.0;
    for i in 0..s.n() {
        w_term += s.wv(i) * s.alpha[i].sin();
        fh_term += s.fh(i) * (yc - s.y_cg[i]);
        let (qx, qy, m0) = frame_ext_at(s, i, fos);
        m_ext += m0 - xc * qy + yc * qx;
    }
    w_term + fh_term / r - m_ext / r
}

/// Bracket and solve `balance(F) = 0` when passive `T / F` loads are present
///.
fn passive_root<F>(
    mut balance: F,
    guess: f64,
    lower: f64,
    tol: f64,
    max_iter: usize,
) -> (f64, usize)
where
    F: FnMut(f64) -> f64,
{
    let lo = 1e-8_f64.max(lower + 1e-8 * 1.0_f64.max(lower));
    let base = 1.0_f64
        .max(if guess.is_finite() { guess } else { 1.0 })
        .max(2.0 * lo);

    let mut pts = Vec::with_capacity(72);
    pts.push(lo);
    let log_ratio = (base / lo).ln();
    for k in 0..16usize {
        let t = (k as f64) / 15.0;
        pts.push(lo * (t * log_ratio).exp());
    }
    for k in 1..55usize {
        pts.push(base * 2.0_f64.powi(k as i32));
    }
    pts.sort_by(|a, b| a.total_cmp(b));
    pts.dedup();

    let rtol = 1e-14_f64.max(tol.min(1e-10));
    let resid_scale = tol.max(1e-10);

    let mut fallback_bracket: Option<(f64, f64, f64, f64)> = None;
    let mut prev_x = pts[0];
    let mut prev_v = balance(prev_x);
    if prev_v.is_finite() && prev_v.abs() <= resid_scale * 1.0_f64.max(prev_x) {
        return (prev_x, 1);
    }

    for &fx in &pts[1..] {
        let v = balance(fx);
        if prev_v.is_finite() && v.is_finite() && prev_v * v <= 0.0 {
            if prev_v <= 0.0 && 0.0 <= v {
                if let Some((root, it)) = brentq(&mut balance, prev_x, fx, 1e-12, rtol, max_iter) {
                    if balance(root).abs() <= resid_scale * 1.0_f64.max(root) {
                        let iters = if prev_v * v < 0.0 { it.max(1) } else { 1 };
                        return (root, iters);
                    }
                }
            } else if fallback_bracket.is_none() {
                fallback_bracket = Some((prev_x, fx, prev_v, v));
            }
        }
        prev_x = fx;
        prev_v = v;
    }

    if let Some((a, b, va, vb)) = fallback_bracket {
        if let Some((root, it)) = brentq(&mut balance, a, b, 1e-12, rtol, max_iter) {
            if balance(root).abs() <= resid_scale * 1.0_f64.max(root) {
                let iters = if va * vb < 0.0 { it.max(1) } else { 1 };
                return (root, iters);
            }
        }
    }

    (f64::NAN, 0)
}

/// Horizontal water force, in the solving frame, that the Ordinary method adds to slice `i`.
///
/// The method neglects interslice forces, but the water thrusts on the slice faces are part of
/// the hydrostatic pressure around the slice. Leaving them out while the horizontal ponded-water
/// force is kept makes the FS of a submerged slope depend on the depth of water above it.
///
/// - Circle: the pore force `u l cos²α` in the base normal already assumes that all horizontal
///   water forces balance, so the ponded-water force is taken out again.
/// - Other surfaces: the net water thrust of the two faces is added. The two ends of the sliding
///   mass carry none, as in the interslice relation of the force-equilibrium methods.
fn ordinary_water_hx(s: &SliceSet, i: usize) -> f64 {
    let sign = if s.direction == 1 { -1.0 } else { 1.0 };
    if s.is_circular() {
        return -sign * s.pond_qx.get(i).copied().unwrap_or(0.0);
    }
    let n = s.n();
    let face = |k: usize| {
        if k == 0 || k == n {
            0.0
        } else {
            s.face_water.get(k).copied().unwrap_or(0.0)
        }
    };
    sign * (face(i) - face(i + 1))
}

/// Ordinary / Fellenius method (moment form for circular surfaces, force form along the base
/// for non-circular surfaces).
pub fn ordinary(s: &SliceSet, tol: f64, max_iter: usize) -> LemResult {
    let n = s.n();
    let sin_a: Vec<f64> = s.alpha.iter().map(|a| a.sin()).collect();
    let cos_a: Vec<f64> = s.alpha.iter().map(|a| a.cos()).collect();
    let is_circ = s.is_circular();

    let state = |fos: f64| -> (f64, f64, Vec<f64>, Vec<f64>, Vec<f64>) {
        let mut driving_force = 0.0;
        let mut n_eff = Vec::with_capacity(n);
        let mut sigma_n = Vec::with_capacity(n);
        for i in 0..n {
            let (qx, qy, _) = frame_ext_at(s, i, fos);
            let hx = -s.fh(i) + qx + ordinary_water_hx(s, i);
            let v = s.wv(i) - qy;
            if !is_circ {
                driving_force += v * sin_a[i] - hx * cos_a[i];
            }
            let pore_force = s.u[i] * s.l[i] * if is_circ { cos_a[i] * cos_a[i] } else { 1.0 };
            let ne = (v * cos_a[i] + hx * sin_a[i] - pore_force).max(0.0);
            n_eff.push(ne);
            sigma_n.push(ne / s.l[i]);
        }
        let driving = if is_circ {
            driving_moment_over_r(s, fos)
        } else {
            driving_force
        };
        let (c, tp) = strength_for_slices(s, &sigma_n);
        let resistance: f64 = (0..n).map(|i| c[i] * s.l[i] + n_eff[i] * tp[i]).sum();
        (driving, resistance, n_eff, c, tp)
    };

    let init_f = if s.has_passive() { f64::INFINITY } else { 1.0 };
    let (driving0, resistance0, _, _, _) = state(init_f);
    if !(driving0 > 0.0) {
        return LemResult::failed(LemMethod::Ordinary, 0, "non-positive driving moment");
    }

    let w_sum: f64 = s.w.iter().sum();
    let w_scale = 1.0_f64.max(w_sum);

    let (fos, it) = if s.has_passive() {
        let balance = |f_trial: f64| -> f64 {
            let (dr, res_f, _, _, _) = state(f_trial);
            (f_trial * dr - res_f) / w_scale
        };
        let (f_sol, it_sol) = passive_root(
            balance,
            (resistance0 / driving0).max(1.0),
            0.0,
            tol,
            max_iter,
        );
        if !f_sol.is_finite() || !(state(f_sol).0 > 0.0) {
            return LemResult::failed(LemMethod::Ordinary, it_sol, "did not converge");
        }
        (f_sol, it_sol)
    } else {
        (resistance0 / driving0, 1)
    };

    let (drive_f, resist_f, n_eff, c, tp) = state(fos);
    let base_strength: Vec<f64> = (0..n).map(|i| c[i] * s.l[i] + n_eff[i] * tp[i]).collect();
    let s_mob: Vec<f64> = if fos > 0.0 {
        base_strength.iter().map(|&bs| bs / fos).collect()
    } else {
        vec![0.0; n]
    };

    let (force_res, mom_res) = if is_circ {
        (f64::NAN, (fos * drive_f - resist_f).abs() / w_scale)
    } else {
        let mut fx_res = 0.0;
        let mut fy_res = 0.0;
        for i in 0..n {
            let (qx, qy, _) = frame_ext_at(s, i, fos);
            let hx = -s.fh(i) + qx + ordinary_water_hx(s, i);
            let v = s.wv(i) - qy;
            let pore_force = s.u[i] * s.l[i];
            let n_tot = n_eff[i] + pore_force;
            fx_res += -n_tot * sin_a[i] + s_mob[i] * cos_a[i] + hx;
            fy_res += n_tot * cos_a[i] + s_mob[i] * sin_a[i] - v;
        }
        (fx_res.hypot(fy_res) / w_scale, f64::NAN)
    };

    let min_cos = cos_a.iter().copied().fold(f64::INFINITY, f64::min);
    let res = LemResult {
        fos,
        method: LemMethod::Ordinary,
        converged: true,
        iterations: it,
        m_alpha_min: min_cos,
        message: String::new(),
        lam: f64::NAN,
        admissible: true,
        issue: String::new(),
        force_residual: force_res,
        moment_residual: mom_res,
        janbu_f0: f64::NAN,
        base_normal_eff: n_eff,
        base_shear_mob: s_mob,
        interslice_e: Vec::new(),
        interslice_x: Vec::new(),
        thrust_y: Vec::new(),
        thrust_ratio: Vec::new(),
    };
    let ones = vec![1.0; n];
    check_admissibility(
        res,
        &ones,
        &base_strength,
        &s.w,
        DEFAULT_M_ALPHA_MIN,
        None,
        None,
        None,
        None,
    )
}

/// Simplified Bishop (1955) moment-equilibrium solver for circular slip surfaces
///.
pub fn bishop_simplified(s: &SliceSet, tol: f64, max_iter: usize, m_alpha_min: f64) -> LemResult {
    bishop_simplified_with_f0(s, tol, max_iter, None, m_alpha_min)
}

/// Simplified Bishop with an optional explicit initial Factor of Safety `f0`.
pub fn bishop_simplified_with_f0(
    s: &SliceSet,
    tol: f64,
    max_iter: usize,
    f0: Option<f64>,
    m_alpha_min: f64,
) -> LemResult {
    if !s.is_circular() {
        return LemResult::failed(
            LemMethod::Bishop,
            0,
            "Simplified Bishop is defined for circular surfaces only",
        );
    }
    let n = s.n();
    let sin_a: Vec<f64> = s.alpha.iter().map(|a| a.sin()).collect();
    let cos_a: Vec<f64> = s.alpha.iter().map(|a| a.cos()).collect();
    let init_f = if s.has_passive() { f64::INFINITY } else { 1.0 };
    if !(driving_moment_over_r(s, init_f) > 0.0) {
        return LemResult::failed(LemMethod::Bishop, 0, "non-positive driving moment");
    }

    let nonlinear = s.materials.iter().any(|m| m.nonlinear);
    let sigma_n = initial_sigma_n(s);
    let (mut c, mut tp) = strength_for_slices(s, &sigma_n);

    let mut f = f0.unwrap_or_else(|| ordinary(s, 1e-9, 50).fos);
    let pole = (0..n)
        .map(|i| -sin_a[i] * tp[i] / cos_a[i])
        .fold(0.0_f64, f64::max);
    if !f.is_finite() || f <= pole * 1.05 {
        f = 1.0_f64.max(1.5 * pole + 0.1);
    }

    let w_sum: f64 = s.w.iter().sum();
    let w_scale = 1.0_f64.max(w_sum);

    let passive_balance = |f_trial: f64, c_cur: &[f64], tp_cur: &[f64]| -> f64 {
        let mut resistance = 0.0;
        for i in 0..n {
            let ma = cos_a[i] + sin_a[i] * tp_cur[i] / f_trial;
            let (_, qy, _) = frame_ext_at(s, i, f_trial);
            resistance += (c_cur[i] * s.b[i] + (s.wv(i) - qy - s.u[i] * s.b[i]) * tp_cur[i]) / ma;
        }
        (f_trial * driving_moment_over_r(s, f_trial) - resistance) / w_scale
    };

    for it in 1..=max_iter {
        let mut previous = f;
        if s.has_passive() {
            let lower = (0..n)
                .map(|i| -sin_a[i] * tp[i] / cos_a[i])
                .fold(0.0_f64, f64::max);
            let (solved, _) = passive_root(
                |f_trial| passive_balance(f_trial, &c, &tp),
                f,
                lower,
                tol,
                max_iter,
            );
            if !solved.is_finite() {
                return LemResult::failed(LemMethod::Bishop, it, "did not converge");
            }
            previous = f;
            f = solved;
        }

        let mut m_a = Vec::with_capacity(n);
        let mut ma_min = f64::INFINITY;
        for i in 0..n {
            let ma_i = cos_a[i] + sin_a[i] * tp[i] / f;
            if ma_i < ma_min {
                ma_min = ma_i;
            }
            m_a.push(ma_i);
        }
        if ma_min <= 1e-9 || !ma_min.is_finite() {
            let mut failed = LemResult::failed(
                LemMethod::Bishop,
                it,
                "m_alpha <= 0 (steep negative base angle)",
            );
            failed.m_alpha_min = ma_min;
            return failed;
        }

        let mut eff_w = Vec::with_capacity(n);
        for i in 0..n {
            let (_, qy, _) = frame_ext_at(s, i, f);
            eff_w.push(s.wv(i) - qy - s.u[i] * s.b[i]);
        }
        let driving = driving_moment_over_r(s, f);
        if !(driving > 0.0) {
            return LemResult::failed(LemMethod::Bishop, it, "non-positive driving moment");
        }
        let resist_sum: f64 = (0..n)
            .map(|i| (c[i] * s.b[i] + eff_w[i] * tp[i]) / m_a[i])
            .sum();
        let mut f_new = resist_sum / driving;

        if nonlinear {
            let (_, n_eff) = bishop_base_normal_forces(s, f_new, &c, &tp);
            let sn_new: Vec<f64> = (0..n).map(|i| (n_eff[i] / s.l[i]).max(0.0)).collect();
            let (c_new, tp_new) = strength_for_slices(s, &sn_new);
            c = c_new;
            tp = tp_new;
        }

        let mut done = (!nonlinear || it > 1) && (f_new - f).abs() < tol * 1.0_f64.max(f.abs());
        if s.has_passive() {
            done = !nonlinear || (it > 1 && (f_new - previous).abs() < tol * 1.0_f64.max(f));
            done = done
                && passive_balance(f_new, &c, &tp).abs() <= tol.max(1e-10) * 1.0_f64.max(f_new);
        } else if nonlinear && done {
            let mut ma_chk_ok = true;
            let mut resist_chk = 0.0;
            for i in 0..n {
                let ma_c = cos_a[i] + sin_a[i] * tp[i] / f_new;
                if ma_c <= 1e-9 || !ma_c.is_finite() {
                    ma_chk_ok = false;
                    break;
                }
                resist_chk += (c[i] * s.b[i] + eff_w[i] * tp[i]) / ma_c;
            }
            if !ma_chk_ok {
                done = false;
            } else {
                let f_chk = resist_chk / driving;
                done = (f_chk - f_new).abs() < tol * 1.0_f64.max(f_new.abs());
                if done {
                    f_new = f_chk;
                }
            }
        }

        if done {
            let mut m_a_final = Vec::with_capacity(n);
            let mut ma_final_min = f64::INFINITY;
            let mut resist_f = 0.0;
            for i in 0..n {
                let ma_i = cos_a[i] + sin_a[i] * tp[i] / f_new;
                if ma_i < ma_final_min {
                    ma_final_min = ma_i;
                }
                let (_, qy_f, _) = frame_ext_at(s, i, f_new);
                resist_f += (c[i] * s.b[i] + (s.wv(i) - qy_f - s.u[i] * s.b[i]) * tp[i]) / ma_i;
                m_a_final.push(ma_i);
            }
            let (_, n_eff) = bishop_base_normal_forces(s, f_new, &c, &tp);
            let cohesion_force: Vec<f64> = (0..n).map(|i| c[i] * s.l[i]).collect();
            let base_strength: Vec<f64> = (0..n)
                .map(|i| cohesion_force[i] + n_eff[i] * tp[i])
                .collect();
            let s_mob: Vec<f64> = base_strength.iter().map(|&bs| bs / f_new).collect();
            let mom_res = (f_new * driving_moment_over_r(s, f_new) - resist_f).abs() / w_scale;

            let res = LemResult {
                fos: f_new,
                method: LemMethod::Bishop,
                converged: true,
                iterations: it,
                m_alpha_min: ma_final_min,
                message: String::new(),
                lam: f64::NAN,
                admissible: true,
                issue: String::new(),
                force_residual: f64::NAN,
                moment_residual: mom_res,
                janbu_f0: f64::NAN,
                base_normal_eff: n_eff.clone(),
                base_shear_mob: s_mob,
                interslice_e: Vec::new(),
                interslice_x: Vec::new(),
                thrust_y: Vec::new(),
                thrust_ratio: Vec::new(),
            };
            return check_admissibility(
                res,
                &m_a_final,
                &base_strength,
                &s.w,
                m_alpha_min,
                Some(&n_eff),
                None,
                Some(&cohesion_force),
                Some(&s.l),
            );
        }

        f = f_new;
    }

    LemResult::failed(LemMethod::Bishop, max_iter, "did not converge")
}
