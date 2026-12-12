//! Nelder-Mead downhill simplex local refinement (`scipy.optimize.minimize(..., method="Nelder-Mead")`).

use crate::Result;

/// Configuration parameters for Nelder-Mead simplex polish.
#[derive(Debug, Clone, Copy)]
pub struct NelderMeadConfig {
    pub xatol: f64,
    pub fatol: f64,
    pub maxiter: usize,
}

impl Default for NelderMeadConfig {
    fn default() -> Self {
        Self {
            xatol: 1e-4,
            fatol: 1e-6,
            maxiter: 600,
        }
    }
}

/// Output of a Nelder-Mead local optimization.
#[derive(Debug, Clone)]
pub struct NelderMeadResult {
    pub x: Vec<f64>,
    pub fun: f64,
    pub iterations: usize,
}

/// Minimize `objective` using the Nelder-Mead downhill simplex algorithm.
///
/// Mirrors SciPy's standard Nelder-Mead coefficients (`alpha = 1`, `gamma = 2`, `rho = 0.5`,
/// `sigma = 0.5`) and default initial simplex perturbation (`+5%` or `+0.00025` for zero entries).
pub fn nelder_mead<F>(
    mut objective: F,
    x0: &[f64],
    config: NelderMeadConfig,
    initial_simplex: Option<Vec<Vec<f64>>>,
) -> Result<NelderMeadResult>
where
    F: FnMut(&[f64]) -> Result<f64>,
{
    let n = x0.len();
    assert!(n > 0, "Nelder-Mead requires at least 1 variable");

    let mut sim: Vec<Vec<f64>> = match initial_simplex {
        Some(s) if s.len() == n + 1 => s,
        _ => {
            let mut s = Vec::with_capacity(n + 1);
            s.push(x0.to_vec());
            for k in 0..n {
                let mut v = x0.to_vec();
                if v[k] != 0.0 {
                    v[k] *= 1.05;
                } else {
                    v[k] = 0.00025;
                }
                s.push(v);
            }
            s
        }
    };

    let mut fsim = Vec::with_capacity(n + 1);
    for v in &sim {
        fsim.push(objective(v)?);
    }

    let alpha = 1.0;
    let gamma = 2.0;
    let rho = 0.5;
    let sigma = 0.5;

    let mut order: Vec<usize> = (0..=n).collect();
    let mut xbar = vec![0.0; n];
    let mut xr = vec![0.0; n];
    let mut xe = vec![0.0; n];
    let mut xc = vec![0.0; n];
    let mut iterations = 0usize;

    for iter in 0..config.maxiter {
        iterations = iter + 1;
        order.sort_by(|&a, &b| fsim[a].total_cmp(&fsim[b]));

        let best = order[0];
        let worst = order[n];
        let second_worst = order[n - 1];

        // Convergence check matching SciPy: max vertex distance <= xatol AND max |f - f_best| <= fatol
        let mut max_dx = 0.0f64;
        let mut max_df = 0.0f64;
        for &idx in &order[1..] {
            let df = (fsim[idx] - fsim[best]).abs();
            if df > max_df {
                max_df = df;
            }
            for j in 0..n {
                let dx = (sim[idx][j] - sim[best][j]).abs();
                if dx > max_dx {
                    max_dx = dx;
                }
            }
        }
        if max_dx <= config.xatol && max_df <= config.fatol {
            break;
        }

        // Centroid of all points except worst
        xbar.fill(0.0);
        for &idx in &order[..n] {
            for j in 0..n {
                xbar[j] += sim[idx][j];
            }
        }
        let inv_n = 1.0 / (n as f64);
        for v in &mut xbar {
            *v *= inv_n;
        }

        // Reflection
        for j in 0..n {
            xr[j] = xbar[j] + alpha * (xbar[j] - sim[worst][j]);
        }
        let fxr = objective(&xr)?;

        if fxr < fsim[best] {
            // Expansion
            for j in 0..n {
                xe[j] = xbar[j] + gamma * (xr[j] - xbar[j]);
            }
            let fxe = objective(&xe)?;
            if fxe < fxr {
                sim[worst].copy_from_slice(&xe);
                fsim[worst] = fxe;
            } else {
                sim[worst].copy_from_slice(&xr);
                fsim[worst] = fxr;
            }
        } else if fxr < fsim[second_worst] {
            sim[worst].copy_from_slice(&xr);
            fsim[worst] = fxr;
        } else {
            // Contraction
            let mut do_shrink = false;
            if fxr < fsim[worst] {
                // Outside contraction
                for j in 0..n {
                    xc[j] = xbar[j] + rho * (xr[j] - xbar[j]);
                }
                let fxc = objective(&xc)?;
                if fxc <= fxr {
                    sim[worst].copy_from_slice(&xc);
                    fsim[worst] = fxc;
                } else {
                    do_shrink = true;
                }
            } else {
                // Inside contraction
                for j in 0..n {
                    xc[j] = xbar[j] - rho * (xbar[j] - sim[worst][j]);
                }
                let fxc = objective(&xc)?;
                if fxc < fsim[worst] {
                    sim[worst].copy_from_slice(&xc);
                    fsim[worst] = fxc;
                } else {
                    do_shrink = true;
                }
            }

            if do_shrink {
                let x_best = sim[best].clone();
                for &idx in &order[1..] {
                    for j in 0..n {
                        sim[idx][j] = x_best[j] + sigma * (sim[idx][j] - x_best[j]);
                    }
                    fsim[idx] = objective(&sim[idx])?;
                }
            }
        }
    }

    order.sort_by(|&a, &b| fsim[a].total_cmp(&fsim[b]));
    let best = order[0];
    Ok(NelderMeadResult {
        x: sim[best].clone(),
        fun: fsim[best],
        iterations,
    })
}
