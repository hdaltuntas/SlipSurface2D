//! Differential Evolution global optimizer with Sobol/Halton quasi-Monte-Carlo population
//! initialization (`scipy.optimize.differential_evolution` parity).

use rand::Rng;
use rand_chacha::ChaCha8Rng;
use rand::SeedableRng;

use crate::{OptimizerError, Result, PENALTY};

/// Configuration parameters for a Differential Evolution run.
#[derive(Debug, Clone, Copy)]
pub struct DeConfig {
    pub popsize: usize,
    pub maxiter: usize,
    pub tol: f64,
    pub seed: Option<u64>,
    pub mutation: (f64, f64),
    pub recombination: f64,
}

impl Default for DeConfig {
    fn default() -> Self {
        Self {
            popsize: 20,
            maxiter: 80,
            tol: 1e-4,
            seed: Some(0),
            mutation: (0.5, 1.0),
            recombination: 0.7,
        }
    }
}

/// Output of a Differential Evolution run.
#[derive(Debug, Clone)]
pub struct DeResult {
    pub x: Vec<f64>,
    pub fun: f64,
    pub generations: usize,
}

/// First 32 primes for deterministic Halton quasi-Monte-Carlo sequences.
const PRIMES: [u64; 32] = [
    2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89,
    97, 101, 103, 107, 109, 113, 127, 131,
];

/// Radical inverse in base `b` for quasi-Monte-Carlo sampling.
fn radical_inverse(mut n: u64, base: u64) -> f64 {
    let mut inv_base = 1.0 / (base as f64);
    let mut result = 0.0;
    while n > 0 {
        let digit = n % base;
        result += (digit as f64) * inv_base;
        n /= base;
        inv_base /= base as f64;
    }
    result
}

/// Generate `n_samples` randomized quasi-Monte-Carlo (Cranley-Patterson shifted Halton) points
/// scaled to `bounds`. Deterministic for a given `seed`.
pub fn qmc_population(
    n_samples: usize,
    bounds: &[(f64, f64)],
    seed: Option<u64>,
) -> Vec<Vec<f64>> {
    let dim = bounds.len();
    let mut rng = match seed {
        Some(s) => ChaCha8Rng::seed_from_u64(s),
        None => ChaCha8Rng::from_entropy(),
    };
    let shifts: Vec<f64> = (0..dim).map(|_| rng.gen::<f64>()).collect();

    let mut pop = Vec::with_capacity(n_samples);
    for i in 0..n_samples {
        let mut row = Vec::with_capacity(dim);
        for d in 0..dim {
            let u = if d < PRIMES.len() {
                let raw = radical_inverse((i as u64) + 1, PRIMES[d]);
                (raw + shifts[d]).fract()
            } else {
                rng.gen::<f64>()
            };
            let (lo, hi) = bounds[d];
            row.push((lo + u * (hi - lo)).clamp(lo, hi));
        }
        pop.push(row);
    }
    pop
}

/// Run Differential Evolution (`best1bin` strategy with dithering mutation and immediate updating,
/// matching `scipy.optimize.differential_evolution(..., strategy="best1bin", updating="immediate")`).
pub fn differential_evolution<F>(
    mut objective: F,
    bounds: &[(f64, f64)],
    config: DeConfig,
    initial_pop: Option<Vec<Vec<f64>>>,
) -> Result<DeResult>
where
    F: FnMut(&[f64], usize) -> Result<f64>,
{
    let dim = bounds.len();
    assert!(dim > 0, "DE requires at least 1 dimension");

    let mut rng = match config.seed {
        Some(s) => ChaCha8Rng::seed_from_u64(s.wrapping_add(0x9E37_79B9_7F4A_7C15)),
        None => ChaCha8Rng::from_entropy(),
    };

    let mut pop: Vec<Vec<f64>> = match initial_pop {
        Some(p) if p.len() >= 4 => p
            .into_iter()
            .map(|mut row| {
                for (d, &(lo, hi)) in bounds.iter().enumerate() {
                    row[d] = row[d].clamp(lo, hi);
                }
                row
            })
            .collect(),
        _ => {
            let n_pop = (config.popsize.max(4) * dim).max(12);
            qmc_population(n_pop, bounds, config.seed)
        }
    };
    let n_pop = pop.len();

    // Evaluate initial population
    let mut energies = vec![PENALTY; n_pop];
    let mut best_idx = 0usize;
    let mut best_val = f64::INFINITY;
    for i in 0..n_pop {
        let v = objective(&pop[i], 0)?;
        energies[i] = v;
        if v < best_val {
            best_val = v;
            best_idx = i;
        }
    }

    let mut trial = vec![0.0; dim];
    let mut generations = 0usize;

    for gen in 1..=config.maxiter {
        generations = gen;
        // Dithered mutation factor per generation, as in SciPy
        let f_scale = if (config.mutation.1 - config.mutation.0).abs() > 1e-12 {
            rng.gen_range(config.mutation.0..config.mutation.1)
        } else {
            config.mutation.0
        };

        for i in 0..n_pop {
            // Pick two distinct indices r1, r2 != i (and != best_idx when possible)
            let mut r1 = rng.gen_range(0..n_pop);
            while r1 == i {
                r1 = rng.gen_range(0..n_pop);
            }
            let mut r2 = rng.gen_range(0..n_pop);
            while r2 == i || r2 == r1 {
                r2 = rng.gen_range(0..n_pop);
            }

            let r_fill = rng.gen_range(0..dim);
            for d in 0..dim {
                if d == r_fill || rng.gen::<f64>() < config.recombination {
                    let mut val = pop[best_idx][d] + f_scale * (pop[r1][d] - pop[r2][d]);
                    let (lo, hi) = bounds[d];
                    if val < lo || val > hi {
                        // SciPy-style re-sample within bounds on violation
                        val = lo + rng.gen::<f64>() * (hi - lo);
                    }
                    trial[d] = val;
                } else {
                    trial[d] = pop[i][d];
                }
            }

            let e_trial = objective(&trial, gen)?;
            if e_trial < energies[i] {
                energies[i] = e_trial;
                pop[i].copy_from_slice(&trial);
                if e_trial < best_val {
                    best_val = e_trial;
                    best_idx = i;
                }
            }
        }

        // SciPy convergence check: std(energies) <= atol + tol * |mean(energies)|
        let finite: Vec<f64> = energies
            .iter()
            .copied()
            .filter(|v| v.is_finite() && *v < PENALTY * 0.5)
            .collect();
        if finite.len() == n_pop && n_pop >= 4 {
            let mean = finite.iter().sum::<f64>() / (n_pop as f64);
            let var = finite
                .iter()
                .map(|v| {
                    let d = v - mean;
                    d * d
                })
                .sum::<f64>()
                / (n_pop as f64);
            let std_dev = var.sqrt();
            if std_dev <= config.tol * mean.abs().max(1e-12) {
                break;
            }
        }
    }

    if pop.is_empty() {
        return Err(OptimizerError::NoAdmissibleSurface(
            "Empty DE population".to_string(),
        ));
    }

    Ok(DeResult {
        x: pop[best_idx].clone(),
        fun: energies[best_idx],
        generations,
    })
}
