//! Single-surface and multi-method Limit Equilibrium evaluation (`slipsurface.lem.analyze`).

use indexmap::IndexMap;
use ssiq_core::{IntersliceFunction, LemMethod, Project};
use ssiq_geometry::{SlipSurface, SlopeGeometry};
use ssiq_materials::EvaluatedMaterial;

use crate::slicing::{make_slices, SliceOptions, SliceSet};
use crate::solvers::{gle, moment};
use crate::LemResult;

/// Numerical convergence and admissibility options matching `Project.solver_kw()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolverOptions {
    pub tol: f64,
    pub max_iter: usize,
    pub interslice: IntersliceFunction,
    pub f_start: f64,
    pub f_end: f64,
    pub m_alpha_min: f64,
    pub e_max_ratio: f64,
}

impl Default for SolverOptions {
    fn default() -> Self {
        Self {
            tol: 0.005,
            max_iter: 75,
            interslice: IntersliceFunction::HalfSine,
            f_start: 0.5,
            f_end: 0.5,
            m_alpha_min: 0.2,
            e_max_ratio: 50.0,
        }
    }
}

impl SolverOptions {
    pub fn from_project(p: &Project) -> Self {
        Self {
            tol: p.methods.tolerance,
            max_iter: p.methods.max_iter,
            interslice: p.methods.interslice,
            f_start: p.methods.f_start,
            f_end: p.methods.f_end,
            m_alpha_min: p.advanced.m_alpha_min,
            e_max_ratio: p.advanced.e_max_ratio,
        }
    }
}

/// Solve an already-discretized `SliceSet` with `method`.
pub fn solve_slices(
    slices: &SliceSet,
    method: LemMethod,
    solver_opts: &SolverOptions,
) -> LemResult {
    match method {
        LemMethod::Ordinary => moment::ordinary(slices, solver_opts.tol, solver_opts.max_iter),
        LemMethod::Bishop => moment::bishop_simplified(
            slices,
            solver_opts.tol,
            solver_opts.max_iter,
            solver_opts.m_alpha_min,
        ),
        other => gle::solve_method(other, slices, solver_opts),
    }
}

/// Slice and solve a single trial slip surface with `method` (`slipsurface.lem.analyze`).
pub fn analyze_surface(
    geom: &SlopeGeometry,
    surf: &dyn SlipSurface,
    materials: &IndexMap<String, EvaluatedMaterial>,
    method: LemMethod,
    slice_opts: &SliceOptions,
    solver_opts: &SolverOptions,
) -> (LemResult, Option<SliceSet>) {
    let slices = match make_slices(geom, surf, materials, slice_opts) {
        Ok(s) => s,
        Err(err) => return (LemResult::failed(method, 0, err.to_string()), None),
    };
    let res = solve_slices(&slices, method, solver_opts);
    (res, Some(slices))
}

/// Slice `surf` once and evaluate all requested `methods`.
pub fn analyze_surface_methods(
    geom: &SlopeGeometry,
    surf: &dyn SlipSurface,
    materials: &IndexMap<String, EvaluatedMaterial>,
    methods: &[LemMethod],
    slice_opts: &SliceOptions,
    solver_opts: &SolverOptions,
) -> (IndexMap<LemMethod, LemResult>, Option<SliceSet>) {
    let mut results = IndexMap::with_capacity(methods.len());
    let slices = match make_slices(geom, surf, materials, slice_opts) {
        Ok(s) => s,
        Err(err) => {
            let msg = err.to_string();
            for &m in methods {
                results.insert(m, LemResult::failed(m, 0, msg.clone()));
            }
            return (results, None);
        }
    };
    for &m in methods {
        results.insert(m, solve_slices(&slices, m, solver_opts));
    }
    (results, Some(slices))
}
