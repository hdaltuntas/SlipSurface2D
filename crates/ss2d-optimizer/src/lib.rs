//! `ss2d-optimizer`: Differential Evolution + Nelder-Mead critical slip surface search (circular,
//! piecewise-linear polyline, and clamped B-spline), slip-centre FS contour map generation,
//! progress callbacks, and full project multi-method analysis orchestration.

use {chrono as _, ss2d_materials as _};
#[cfg(test)]
use {float_cmp as _, serde_json as _, tempfile as _};

pub mod analysis;
pub mod circular;
pub mod contour_grid;
pub mod de;
pub mod nelder_mead;
pub mod noncircular;
pub mod progress;

use indexmap::IndexMap;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, Normal};
use serde::{Deserialize, Serialize};
use ss2d_core::{LemMethod, SlipSurfaceDef};
use ss2d_geometry::{CircularSurface, PolylineSurface, SlipSurface, SlopeGeometry};
use ss2d_lem::{analyze_surface, LemResult, SliceOptions, SliceSet, SolverOptions};
use ss2d_materials::EvaluatedMaterial;
use thiserror::Error;

pub const PENALTY: f64 = 1.0e9;

#[derive(Debug, Error)]
pub enum OptimizerError {
    #[error(transparent)]
    Core(#[from] ss2d_core::CoreError),

    #[error(transparent)]
    Geometry(#[from] ss2d_geometry::GeometryError),

    #[error(transparent)]
    Material(#[from] ss2d_materials::MaterialError),

    #[error(transparent)]
    Lem(#[from] ss2d_lem::LemError),

    #[error("Search cancelled by user")]
    Cancelled,

    #[error("{0}")]
    NoAdmissibleSurface(String),
}

pub type Result<T> = std::result::Result<T, OptimizerError>;

/// Search surface family (`"circular"`, `"polyline"`, `"spline"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SearchSurfaceKind {
    Circular,
    Polyline,
    Spline,
}

/// Complete configuration for a single-method critical surface search.
#[derive(Debug, Clone)]
pub struct SearchSettings {
    pub method: LemMethod,
    pub surface_kind: SearchSurfaceKind,
    pub n_slices: usize,
    pub popsize: usize,
    pub maxiter: usize,
    pub tol: f64,
    pub seed: Option<u64>,
    pub theta_deg: (f64, f64),
    pub n_ctrl: usize,
    pub convex_only: bool,
    pub check_admissibility: bool,
    pub left_range: Option<(f64, f64)>,
    pub right_range: Option<(f64, f64)>,
    pub min_chord: f64,
    pub slice_opts: SliceOptions,
    pub solver_opts: SolverOptions,
    pub polish: bool,
    pub keep_top: usize,
}

impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            method: LemMethod::Bishop,
            surface_kind: SearchSurfaceKind::Circular,
            n_slices: 30,
            popsize: 20,
            maxiter: 80,
            tol: 1e-4,
            seed: Some(0),
            theta_deg: (5.0, 85.0),
            n_ctrl: 4,
            convex_only: true,
            check_admissibility: true,
            left_range: None,
            right_range: None,
            min_chord: 1.0,
            slice_opts: SliceOptions::default(),
            solver_opts: SolverOptions::default(),
            polish: true,
            keep_top: 25,
        }
    }
}

/// Sampled admissible circle centre `(xc, yc, r, fos)` for the slip-centre FS contour map.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrialCircleSample {
    pub xc: f64,
    pub yc: f64,
    pub r: f64,
    pub fos: f64,
}

/// Result of searching (or evaluating a user surface) for one LEM method.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResult {
    pub surface: SlipSurfaceDef,
    pub fos: f64,
    pub lem: LemResult,
    pub slices: SliceSet,
    pub n_evals: usize,
    /// Lowest distinct candidates as `(fos, surface, (x_exit, x_entry))`, lowest first.
    pub top: Vec<(f64, SlipSurfaceDef, (f64, f64))>,
    pub message: String,
    pub method: LemMethod,
    pub kv: Option<f64>,
    pub centres: Vec<TrialCircleSample>,
}

pub use analysis::{
    extend_to_ground, governing_kv_lines, is_convex_surface, method_notes, report_text,
    run_analysis, search_settings, AnalysisResults,
};
pub use contour_grid::FsContourGrid;
pub use progress::{ProgressCallback, SearchStage, SearchStatus};

/// Global minimum Factor of Safety search for one LEM method.
pub fn search(
    geom: &SlopeGeometry,
    materials: &IndexMap<String, EvaluatedMaterial>,
    settings: &SearchSettings,
    mut progress: Option<ProgressCallback<'_>>,
) -> Result<SearchResult> {
    search_with_context(geom, materials, settings, 0, 1, 0.0, &mut progress)
}

/// Backwards-compatible wrapper forcing circular search.
pub fn search_circular(
    geom: &SlopeGeometry,
    materials: &IndexMap<String, EvaluatedMaterial>,
    settings: &SearchSettings,
    progress: Option<ProgressCallback<'_>>,
) -> Result<SearchResult> {
    let mut st = settings.clone();
    st.surface_kind = SearchSurfaceKind::Circular;
    search(geom, materials, &st, progress)
}

pub(crate) fn search_with_context(
    geom: &SlopeGeometry,
    materials: &IndexMap<String, EvaluatedMaterial>,
    st: &SearchSettings,
    method_index: usize,
    n_methods: usize,
    kv: f64,
    progress: &mut Option<ProgressCallback<'_>>,
) -> Result<SearchResult> {
    if matches!(
        st.surface_kind,
        SearchSurfaceKind::Spline | SearchSurfaceKind::Polyline
    ) && st.method == LemMethod::Bishop
    {
        return Err(OptimizerError::NoAdmissibleSurface(
            "Simplified Bishop is valid for circular surfaces only; choose Spencer or GLE for non-circular surfaces."
                .to_string(),
        ));
    }

    let mut sopts = st.slice_opts.clone();
    sopts.n_slices = st.n_slices;

    let l_rng = noncircular::clamp_range(st.left_range, geom)?;
    let r_rng = noncircular::clamp_range(st.right_range, geom)?;
    let tol_x = 1e-6 + 0.002 * (geom.x_max() - geom.x_min());
    let min_chord = st.min_chord.max(0.02 * (geom.x_max() - geom.x_min()));

    let bounds: Vec<(f64, f64)> = match st.surface_kind {
        SearchSurfaceKind::Circular => vec![
            l_rng,
            r_rng,
            (st.theta_deg.0.to_radians(), st.theta_deg.1.to_radians()),
        ],
        SearchSurfaceKind::Polyline | SearchSurfaceKind::Spline => {
            let mut b = Vec::with_capacity(2 + st.n_ctrl);
            b.push(l_rng);
            b.push(r_rng);
            b.resize(2 + st.n_ctrl, (0.0, 1.0));
            b
        }
    };

    let mut status = SearchStatus {
        method: st.method,
        method_index,
        n_methods,
        n_slices: st.n_slices,
        stage: SearchStage::Evolution,
        generation: 0,
        maxiter: st.maxiter,
        evaluated: 0,
        valid: 0,
        rejected: 0,
        best_fos: f64::NAN,
        current_fos: f64::NAN,
        kv,
    };

    // Stage 1 for non-circular search: quick Bishop circular pre-search + Sobol/Halton + boundary wedges
    let (init_pop, eff_popsize) = if matches!(
        st.surface_kind,
        SearchSurfaceKind::Spline | SearchSurfaceKind::Polyline
    ) {
        status.stage = SearchStage::Presearch;
        let seeded = seeded_population(
            geom,
            materials,
            st,
            &bounds,
            method_index,
            n_methods,
            kv,
            progress,
        )?;
        status.stage = SearchStage::Evolution;
        status.generation = 0;
        status.maxiter = st.maxiter;
        status.best_fos = f64::NAN;
        (Some(seeded.0), seeded.1)
    } else {
        (None, st.popsize)
    };

    let mut seen: Vec<(f64, SlipSurfaceDef, (f64, f64))> = Vec::new();
    let mut centres: Vec<TrialCircleSample> = Vec::new();

    let build_surface = |p: &[f64]| -> Option<Box<dyn SlipSurface>> {
        if (p[1] - p[0]).abs() < min_chord {
            return None;
        }
        match st.surface_kind {
            SearchSurfaceKind::Circular => circular::circle_from_chord(geom, p[0], p[1], p[2])
                .ok()
                .map(|c| Box::new(c) as Box<dyn SlipSurface>),
            SearchSurfaceKind::Polyline => {
                noncircular::polyline_from_params(geom, p[0], p[1], &p[2..], st.convex_only)
                    .ok()
                    .map(|s| Box::new(s) as Box<dyn SlipSurface>)
            }
            SearchSurfaceKind::Spline => {
                noncircular::spline_from_params(geom, p[0], p[1], &p[2..], st.convex_only)
                    .ok()
                    .map(|s| Box::new(s) as Box<dyn SlipSurface>)
            }
        }
    };

    let eval_surface = |surf: &dyn SlipSurface,
                        status: &mut SearchStatus,
                        seen: &mut Vec<(f64, SlipSurfaceDef, (f64, f64))>,
                        centres: &mut Vec<TrialCircleSample>,
                        progress: &mut Option<ProgressCallback<'_>>|
     -> Result<f64> {
        if let Some(cb) = progress.as_deref_mut() {
            if cb(status) {
                return Err(OptimizerError::Cancelled);
            }
        }
        status.evaluated += 1;
        let (res, slices_opt) =
            analyze_surface(geom, surf, materials, st.method, &sopts, &st.solver_opts);
        let Some(slices) = slices_opt else {
            status.rejected += 1;
            return Ok(PENALTY);
        };
        // The limits apply where the surface meets the ground, not where a tension crack cuts it
        let (x_left, x_right) = slices
            .ground_ends
            .unwrap_or((slices.x_exit, slices.x_entry));
        let outside_limits = !(x_left >= l_rng.0 - tol_x
            && x_left <= l_rng.1 + tol_x
            && x_right >= r_rng.0 - tol_x
            && x_right <= r_rng.1 + tol_x);
        if !res.ok() || (st.check_admissibility && !res.admissible) || outside_limits {
            status.rejected += 1;
            return Ok(PENALTY);
        }

        let def = surf.to_def();
        if let SlipSurfaceDef::Circular { xc, yc, r } = def {
            centres.push(TrialCircleSample {
                xc,
                yc,
                r,
                fos: res.fos,
            });
        }
        seen.push((res.fos, def, (slices.x_exit, slices.x_entry)));
        status.valid += 1;
        status.current_fos = res.fos;
        if !status.best_fos.is_finite() || res.fos < status.best_fos {
            status.best_fos = res.fos;
        }
        Ok(res.fos)
    };

    // Global DE search
    let de_res = de::differential_evolution(
        |p, gen| {
            status.generation = gen;
            let Some(surf) = build_surface(p) else {
                if let Some(cb) = progress.as_deref_mut() {
                    if cb(&status) {
                        return Err(OptimizerError::Cancelled);
                    }
                }
                return Ok(PENALTY);
            };
            eval_surface(
                surf.as_ref(),
                &mut status,
                &mut seen,
                &mut centres,
                progress,
            )
        },
        &bounds,
        de::DeConfig {
            popsize: eff_popsize,
            maxiter: st.maxiter,
            tol: st.tol,
            seed: st.seed,
            mutation: (0.5, 1.0),
            recombination: 0.7,
        },
        init_pop,
    )?;

    let mut x_best = de_res.x;
    let mut f_best = de_res.fun;
    let gen_count = de_res.generations;

    // Nelder-Mead local polish
    if st.polish && f_best < PENALTY {
        status.stage = SearchStage::Polish;
        let mut lo: Vec<f64> = bounds.iter().map(|b| b.0).collect();
        let hi: Vec<f64> = bounds.iter().map(|b| b.1).collect();
        if st.surface_kind == SearchSurfaceKind::Circular {
            lo[2] = lo[2].min(0.5_f64.to_radians());
        }
        let nm = nelder_mead::nelder_mead(
            |p| {
                let clipped: Vec<f64> = p
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| v.clamp(lo[i], hi[i]))
                    .collect();
                let Some(surf) = build_surface(&clipped) else {
                    return Ok(PENALTY);
                };
                eval_surface(
                    surf.as_ref(),
                    &mut status,
                    &mut seen,
                    &mut centres,
                    progress,
                )
            },
            &x_best,
            nelder_mead::NelderMeadConfig {
                xatol: 1e-4,
                fatol: 1e-6,
                maxiter: 600,
            },
            None,
        )?;
        if nm.fun < f_best {
            x_best =
                nm.x.into_iter()
                    .enumerate()
                    .map(|(i, v)| v.clamp(lo[i], hi[i]))
                    .collect();
            f_best = nm.fun;
        }
    }

    if f_best >= PENALTY && st.surface_kind != SearchSurfaceKind::Polyline {
        return Err(OptimizerError::NoAdmissibleSurface(
            "No admissible slip surface found (check the end ranges and the geometry).".to_string(),
        ));
    }

    let mut final_surf: Option<Box<dyn SlipSurface>> = if f_best < PENALTY {
        build_surface(&x_best)
    } else {
        None
    };

    // Polyline-specific boundary-wedge sweep & Slide2-style vertex optimization
    if st.surface_kind == SearchSurfaceKind::Polyline {
        let mut best_wedge: Option<PolylineSurface> = None;
        let mut f_wedge = PENALTY;
        for w in noncircular::boundary_wedges(geom, st) {
            if w.pts.last().unwrap().x - w.pts[0].x < min_chord {
                continue;
            }
            let fw = eval_surface(&w, &mut status, &mut seen, &mut centres, progress)?;
            if fw < f_wedge {
                f_wedge = fw;
                best_wedge = Some(w);
            }
        }
        if f_best >= PENALTY && f_wedge >= PENALTY {
            return Err(OptimizerError::NoAdmissibleSurface(
                "No admissible slip surface found (check the end ranges and the geometry)."
                    .to_string(),
            ));
        }

        if f_wedge < f_best && !st.polish {
            if let Some(w) = best_wedge {
                final_surf = Some(Box::new(w));
                f_best = f_wedge;
            }
        } else if st.polish {
            let f_de = f_best;
            let surf_de: Option<PolylineSurface> = if f_de < PENALTY {
                noncircular::polyline_from_params(
                    geom,
                    x_best[0],
                    x_best[1],
                    &x_best[2..],
                    st.convex_only,
                )
                .ok()
            } else {
                None
            };

            let mut run_poly_opt =
                |start: &PolylineSurface, start_f: f64| -> Result<(PolylineSurface, f64)> {
                    noncircular::optimize_polyline(
                        geom,
                        start,
                        start_f,
                        &mut |sf, stg| {
                            status.stage = stg;
                            eval_surface(sf, &mut status, &mut seen, &mut centres, progress)
                        },
                        st,
                        min_chord,
                    )
                };

            if let Some(ref w) = best_wedge {
                if surf_de.is_none() || f_wedge <= f_de {
                    let (mut best_p, mut fb) = run_poly_opt(w, f_wedge)?;
                    if let Some(ref sd) = surf_de {
                        if f_de <= fb * 1.08 {
                            let (p2, f2) = run_poly_opt(sd, f_de)?;
                            if f2 < fb {
                                best_p = p2;
                                fb = f2;
                            }
                        }
                    }
                    final_surf = Some(Box::new(best_p));
                    f_best = fb;
                } else if let Some(ref sd) = surf_de {
                    let (mut best_p, mut fb) = run_poly_opt(sd, f_de)?;
                    if f_wedge <= fb * 1.15 {
                        let (p2, f2) = run_poly_opt(w, f_wedge)?;
                        if f2 < fb {
                            best_p = p2;
                            fb = f2;
                        }
                    }
                    final_surf = Some(Box::new(best_p));
                    f_best = fb;
                }
            } else if let Some(ref sd) = surf_de {
                let (best_p, fb) = run_poly_opt(sd, f_de)?;
                final_surf = Some(Box::new(best_p));
                f_best = fb;
            }
        }
    }

    let Some(surf) = final_surf else {
        return Err(OptimizerError::NoAdmissibleSurface(
            "No admissible slip surface found (check the end ranges and the geometry).".to_string(),
        ));
    };
    if f_best >= PENALTY {
        return Err(OptimizerError::NoAdmissibleSurface(
            "No admissible slip surface found (check the end ranges and the geometry).".to_string(),
        ));
    }

    status.stage = SearchStage::Final;
    let (lem, slices_opt) = analyze_surface(
        geom,
        surf.as_ref(),
        materials,
        st.method,
        &sopts,
        &st.solver_opts,
    );
    if let Some(cb) = progress.as_deref_mut() {
        if cb(&status) {
            return Err(OptimizerError::Cancelled);
        }
    }
    let Some(slices) = slices_opt else {
        return Err(OptimizerError::NoAdmissibleSurface(
            "Final critical slip surface failed slicing.".to_string(),
        ));
    };

    let top = distinct_top(&seen, st.keep_top, geom);
    Ok(SearchResult {
        surface: surf.to_def(),
        fos: lem.fos,
        lem,
        slices,
        n_evals: status.evaluated,
        top,
        message: format!("{gen_count} generations, {} surfaces", status.evaluated),
        method: st.method,
        kv: None,
        centres: if st.surface_kind == SearchSurfaceKind::Circular {
            centres
        } else {
            Vec::new()
        },
    })
}

#[allow(clippy::too_many_arguments)]
fn seeded_population(
    geom: &SlopeGeometry,
    materials: &IndexMap<String, EvaluatedMaterial>,
    st: &SearchSettings,
    bounds: &[(f64, f64)],
    method_index: usize,
    n_methods: usize,
    kv: f64,
    progress: &mut Option<ProgressCallback<'_>>,
) -> Result<(Vec<Vec<f64>>, usize)> {
    let dim = bounds.len();
    let n_pop = ((st.popsize as f64) * (3.0_f64.max(0.5 * (dim as f64)))).round() as usize;
    let n_pop = n_pop.max(16);

    let mut pop = de::qmc_population(n_pop, bounds, st.seed);

    let all_b = noncircular::boundary_seeds(geom, st, bounds);
    let max_b = n_pop / 3;
    let b_seeds: Vec<Vec<f64>> = if all_b.len() > max_b && max_b > 0 {
        (0..max_b)
            .map(|k| {
                let idx = k * (all_b.len() - 1) / (max_b - 1).max(1);
                all_b[idx].clone()
            })
            .collect()
    } else {
        all_b.into_iter().take(max_b).collect()
    };

    let circ_st = SearchSettings {
        method: LemMethod::Bishop,
        surface_kind: SearchSurfaceKind::Circular,
        n_slices: st.n_slices,
        popsize: st.popsize.clamp(8, 15),
        maxiter: st.maxiter.clamp(20, 40),
        tol: st.tol,
        seed: st.seed,
        theta_deg: st.theta_deg,
        n_ctrl: st.n_ctrl,
        convex_only: st.convex_only,
        check_admissibility: st.check_admissibility,
        left_range: st.left_range,
        right_range: st.right_range,
        min_chord: st.min_chord,
        slice_opts: st.slice_opts.clone(),
        solver_opts: st.solver_opts,
        polish: true,
        keep_top: 1,
    };

    let circ_res = search_with_context(
        geom,
        materials,
        &circ_st,
        method_index,
        n_methods,
        kv,
        progress,
    );

    match circ_res {
        Err(OptimizerError::Cancelled) => return Err(OptimizerError::Cancelled),
        Err(_) => {
            for (i, b) in b_seeds.into_iter().enumerate() {
                if i < pop.len() {
                    pop[i] = b;
                }
            }
            return Ok((pop, (n_pop / dim).max(1)));
        }
        Ok(circ) => {
            if let SlipSurfaceDef::Circular { xc, yc, r } = circ.surface {
                if let Ok(csurf) = CircularSurface::new(xc, yc, r) {
                    let mut seed = noncircular::spline_params_from_surface(
                        geom,
                        &csurf,
                        circ.slices.x_exit,
                        circ.slices.x_entry,
                        st.n_ctrl,
                        st.surface_kind,
                    );
                    for (v, &(lo, hi)) in seed.iter_mut().zip(bounds.iter()) {
                        *v = v.clamp(lo, hi);
                    }

                    let n_seed = (n_pop / 4).max(3).min(n_pop);
                    pop[0] = seed.clone();

                    let mut rng = match st.seed {
                        Some(s) => ChaCha8Rng::seed_from_u64(s.wrapping_add(0x517C_C1B7_2722_0A95)),
                        None => ChaCha8Rng::from_entropy(),
                    };
                    let normal = Normal::new(0.0, 0.03).unwrap();
                    for row in pop.iter_mut().take(n_seed).skip(1) {
                        for d in 0..dim {
                            let (lo, hi) = bounds[d];
                            let jitter = normal.sample(&mut rng) * (hi - lo);
                            row[d] = (seed[d] + jitter).clamp(lo, hi);
                        }
                    }

                    let avail = b_seeds.len().min(n_pop.saturating_sub(n_seed));
                    for (k, b) in b_seeds.into_iter().take(avail).enumerate() {
                        pop[n_seed + k] = b;
                    }
                }
            }
        }
    }

    Ok((pop, (n_pop / dim).max(1)))
}

fn distinct_top(
    seen: &[(f64, SlipSurfaceDef, (f64, f64))],
    k: usize,
    geom: &SlopeGeometry,
) -> Vec<(f64, SlipSurfaceDef, (f64, f64))> {
    if k == 0 || seen.is_empty() {
        return Vec::new();
    }
    let tol = 0.01 * (geom.x_max() - geom.x_min());
    let mut sorted: Vec<usize> = (0..seen.len()).collect();
    sorted.sort_by(|&a, &b| seen[a].0.total_cmp(&seen[b].0));

    let mut out: Vec<(f64, SlipSurfaceDef, (f64, f64))> = Vec::with_capacity(k);
    for idx in sorted {
        let (f, ref surf, ext) = seen[idx];
        let is_distinct = out.iter().all(|(g, _, e)| {
            (ext.0 - e.0).abs() + (ext.1 - e.1).abs() > tol || (f - *g).abs() > 1e-3
        });
        if is_distinct {
            out.push((f, surf.clone(), ext));
            if out.len() >= k {
                break;
            }
        }
    }
    out
}
