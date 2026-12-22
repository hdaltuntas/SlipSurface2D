//! Multi-method project analysis orchestrator.

use std::time::Instant;

use chrono::Local;
use indexmap::IndexMap;
use ss2d_core::{LemMethod, NoncircularShape, Point2, Project, SlipSurfaceDef, SurfaceType};
use ss2d_geometry::{CircularSurface, PolylineSurface, SlipSurface, SlopeGeometry};
use ss2d_lem::text_report::{fmt_g, format_project_header, is_convex_slices};
use ss2d_lem::{analyze_surface, SliceOptions, SliceSet, SolverOptions};
use ss2d_materials::build_materials;

use crate::progress::{ProgressCallback, SearchStage, SearchStatus};
use crate::{
    search_with_context, OptimizerError, Result, SearchResult, SearchSettings, SearchSurfaceKind,
};

/// Aggregated multi-method analysis output.
#[derive(Debug, Clone)]
pub struct AnalysisResults {
    pub project: Project,
    pub geometry: SlopeGeometry,
    pub results: IndexMap<LemMethod, SearchResult>,
    pub errors: IndexMap<LemMethod, String>,
    /// Non-fatal per-method notices, for example one failed direction of a ±kv seismic case.
    pub warnings: IndexMap<LemMethod, String>,
    pub elapsed_secs: f64,
    pub finished_at: String,
}

impl AnalysisResults {
    /// Governing `(method, result)`: the method chosen in `settings.methods.governing`, or the
    /// lowest converged Factor of Safety of all methods when none is chosen. `None` if the chosen
    /// method has no result; another method is never substituted for it.
    pub fn global_minimum(&self) -> Option<(LemMethod, &SearchResult)> {
        let chosen = self.project.methods.governing;
        self.results
            .iter()
            .filter(|(m, r)| chosen.is_none_or(|c| c == **m) && r.lem.ok() && r.fos.is_finite())
            .min_by(|(_, a), (_, b)| a.fos.total_cmp(&b.fos))
            .map(|(m, r)| (*m, r))
    }

    /// How the governing method was picked, e.g. `"lowest of 3 methods"`.
    pub fn governing_basis(&self) -> String {
        let n = self.results.len();
        if self.project.methods.governing.is_some() {
            "selected governing method".to_string()
        } else if n == 1 {
            "only method".to_string()
        } else {
            format!("lowest of {n} methods")
        }
    }
}

/// Extend a user polyline along its end segments until each end rises above the ground profile
///.
pub fn extend_to_ground(geom: &SlopeGeometry, pts_in: &[Point2]) -> Vec<Point2> {
    if pts_in.len() < 2 {
        return pts_in.to_vec();
    }
    let mut pts = pts_in.to_vec();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut out = pts.clone();

    let n = pts.len();
    let ends = [
        (0usize, 1usize, geom.x_min(), true),
        (n - 1, n - 2, geom.x_max(), false),
    ];
    for (end, nxt, limit, is_left) in ends {
        let p0 = pts[end];
        let p1 = pts[nxt];
        if p0.y > geom.ground_y(p0.x) + 1e-9 {
            continue;
        }
        let dx = p0.x - p1.x;
        let dy = p0.y - p1.y;
        if dx.abs() < 1e-12 {
            continue;
        }
        let ux = dx / dx.abs();
        let uy = dy / dx.abs();
        let avail = if is_left { p0.x - limit } else { limit - p0.x };
        if avail <= 1e-12 {
            continue;
        }
        for i in 1..400 {
            let step = avail * (i as f64) / 399.0;
            let q = Point2::new(p0.x + ux * step, p0.y + uy * step);
            if q.y > geom.ground_y(q.x) {
                if is_left {
                    out.insert(0, q);
                } else {
                    out.push(q);
                }
                break;
            }
        }
    }
    out
}

fn kv_cases(p: &Project) -> Vec<f64> {
    let kv = p.seismic.kv;
    if p.seismic.both_vertical && kv != 0.0 {
        vec![kv, -kv]
    } else {
        vec![kv]
    }
}

fn at_kv(p: &Project, kv: f64) -> Project {
    if (p.seismic.kv - kv).abs() == 0.0 {
        return p.clone();
    }
    let mut trial = p.clone();
    trial.seismic.kv = kv;
    trial
}

/// Build `SearchSettings` for `method` from a `Project`.
pub fn search_settings(
    p: &Project,
    geom: &SlopeGeometry,
    method: LemMethod,
) -> Result<SearchSettings> {
    let s = &p.surfaces;
    let (popsize, maxiter) = s.effort.pop_and_iter();
    let surface_kind = match s.surface_type {
        SurfaceType::Noncircular => match s.noncircular_shape {
            NoncircularShape::Spline => SearchSurfaceKind::Spline,
            NoncircularShape::Polyline => SearchSurfaceKind::Polyline,
        },
        _ => SearchSurfaceKind::Circular,
    };

    Ok(SearchSettings {
        method,
        surface_kind,
        n_slices: p.methods.n_slices,
        popsize,
        maxiter,
        tol: 1e-4,
        seed: if s.seed >= 0 {
            Some(s.seed as u64)
        } else {
            None
        },
        theta_deg: (5.0, 85.0),
        n_ctrl: s.n_ctrl,
        convex_only: s.convex_only,
        check_admissibility: p.advanced.check_admissibility,
        left_range: s.left_range.map(|r| (r[0], r[1])),
        right_range: s.right_range.map(|r| (r[0], r[1])),
        min_chord: 1.0,
        slice_opts: SliceOptions::from_project(p, geom)?,
        solver_opts: SolverOptions::from_project(p),
        polish: true,
        keep_top: 25,
    })
}

/// Execute all selected LEM methods (and governing `±kv` vertical seismic directions) for `project`
///.
pub fn run_analysis(
    project: &Project,
    mut progress: Option<ProgressCallback<'_>>,
) -> Result<AnalysisResults> {
    project.validate()?;
    let t0 = Instant::now();
    let geom = SlopeGeometry::from_project(project)?;
    let mats = build_materials(project)?;

    let methods = &project.methods.methods;
    if methods.is_empty() {
        return Err(OptimizerError::NoAdmissibleSurface(
            "Project Settings -> Methods: select at least one method.".to_string(),
        ));
    }

    let mut results: IndexMap<LemMethod, SearchResult> = IndexMap::new();
    let mut errors: IndexMap<LemMethod, String> = IndexMap::new();
    let mut warnings: IndexMap<LemMethod, String> = IndexMap::new();
    let n_methods = methods.len();
    let cases = kv_cases(project);

    fn keep_result(
        results: &mut IndexMap<LemMethod, SearchResult>,
        method: LemMethod,
        mut found: SearchResult,
        kv: f64,
    ) {
        found.kv = Some(kv);
        let replace = match results.get(&method) {
            None => true,
            Some(prev) => found.fos < prev.fos,
        };
        if replace {
            results.insert(method, found);
        }
    }

    fn finish_kv_cases(
        results: &mut IndexMap<LemMethod, SearchResult>,
        errors: &mut IndexMap<LemMethod, String>,
        warnings: &mut IndexMap<LemMethod, String>,
        n_cases: usize,
        method: LemMethod,
        failures: &[(f64, String)],
    ) {
        if failures.is_empty() {
            return;
        }
        let msg = if n_cases > 1 {
            failures
                .iter()
                .map(|(kv, reason)| format!("kv = {}: {reason}", fmt_g(*kv)))
                .collect::<Vec<_>>()
                .join("; ")
        } else {
            failures[0].1.clone()
        };
        if results.contains_key(&method) {
            // At least one vertical seismic direction produced a valid result. Keep it and
            // report the failed direction as a non-fatal warning.
            warnings.insert(method, msg);
        } else {
            errors.insert(method, msg);
        }
    }

    if project.surfaces.surface_type == SurfaceType::User {
        let (surf, is_circle): (Box<dyn SlipSurface>, bool) =
            if let Some(uc) = &project.surfaces.user_circle {
                (Box::new(CircularSurface::new(uc.xc, uc.yc, uc.r)?), true)
            } else if let Some(pts) = &project.surfaces.user_surface {
                if pts.len() < 2 {
                    return Err(OptimizerError::NoAdmissibleSurface(
                        "No user-defined surface or given circle found.".to_string(),
                    ));
                }
                let ext = extend_to_ground(&geom, pts);
                (Box::new(PolylineSurface::new(ext)?), false)
            } else {
                return Err(OptimizerError::NoAdmissibleSurface(
                    "No user-defined surface or given circle found.".to_string(),
                ));
            };

        for (i, &m) in methods.iter().enumerate() {
            let mut status = SearchStatus {
                method: m,
                method_index: i,
                n_methods,
                n_slices: project.methods.n_slices,
                stage: SearchStage::UserSurface,
                generation: 0,
                maxiter: 1,
                evaluated: 0,
                valid: 0,
                rejected: 0,
                best_fos: f64::NAN,
                current_fos: f64::NAN,
                kv: project.seismic.kv,
            };
            if let Some(cb) = progress.as_deref_mut() {
                if cb(&status) {
                    return Err(OptimizerError::Cancelled);
                }
            }
            if m == LemMethod::Bishop && !is_circle {
                errors.insert(m, "Bishop is valid for circular surfaces only.".to_string());
                continue;
            }
            let mut failures: Vec<(f64, String)> = Vec::new();
            for &kv in &cases {
                status.kv = kv;
                if let Some(cb) = progress.as_deref_mut() {
                    if cb(&status) {
                        return Err(OptimizerError::Cancelled);
                    }
                }
                let trial = at_kv(project, kv);
                let sopts = SliceOptions::from_project(&trial, &geom)?;
                let solver_opts = SolverOptions::from_project(&trial);
                let (res, slices_opt) =
                    analyze_surface(&geom, surf.as_ref(), &mats, m, &sopts, &solver_opts);
                let Some(slices) = slices_opt else {
                    failures.push((
                        kv,
                        if res.message.is_empty() {
                            "no solution".to_string()
                        } else {
                            res.message
                        },
                    ));
                    continue;
                };
                if !res.ok() {
                    failures.push((
                        kv,
                        if res.message.is_empty() {
                            "no solution".to_string()
                        } else {
                            res.message
                        },
                    ));
                    continue;
                }
                if trial.advanced.check_admissibility && !res.admissible {
                    failures.push((
                        kv,
                        if res.issue.is_empty() {
                            "Inadmissible solution.".to_string()
                        } else {
                            res.issue
                        },
                    ));
                    continue;
                }
                status.evaluated += 1;
                status.valid += 1;
                status.current_fos = res.fos;
                if !status.best_fos.is_finite() || res.fos < status.best_fos {
                    status.best_fos = res.fos;
                }
                keep_result(
                    &mut results,
                    m,
                    SearchResult {
                        surface: surf.to_def(),
                        fos: res.fos,
                        lem: res,
                        slices,
                        n_evals: 1,
                        top: Vec::new(),
                        message: if is_circle {
                            "given circle".to_string()
                        } else {
                            "user surface".to_string()
                        },
                        method: m,
                        kv: Some(kv),
                        centres: Vec::new(),
                    },
                    kv,
                );
            }
            finish_kv_cases(
                &mut results,
                &mut errors,
                &mut warnings,
                cases.len(),
                m,
                &failures,
            );
        }
    } else {
        for (i, &m) in methods.iter().enumerate() {
            if project.surfaces.surface_type == SurfaceType::Noncircular && m == LemMethod::Bishop {
                errors.insert(
                    m,
                    "Bishop is valid for circular surfaces only; skipped in the non-circular search."
                        .to_string(),
                );
                continue;
            }
            let mut failures: Vec<(f64, String)> = Vec::new();
            for &kv in &cases {
                let trial = at_kv(project, kv);
                let st = search_settings(&trial, &geom, m)?;
                match search_with_context(&geom, &mats, &st, i, n_methods, kv, &mut progress) {
                    Ok(found) => keep_result(&mut results, m, found, kv),
                    Err(OptimizerError::Cancelled) => return Err(OptimizerError::Cancelled),
                    Err(err) => failures.push((kv, err.to_string())),
                }
            }
            finish_kv_cases(
                &mut results,
                &mut errors,
                &mut warnings,
                cases.len(),
                m,
                &failures,
            );
        }
    }

    Ok(AnalysisResults {
        project: project.clone(),
        geometry: geom,
        results,
        errors,
        warnings,
        elapsed_secs: t0.elapsed().as_secs_f64(),
        finished_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
    })
}

/// Governing vertical seismic direction lines.
pub fn governing_kv_lines(
    project: &Project,
    results: &IndexMap<LemMethod, SearchResult>,
) -> Vec<String> {
    if !(project.seismic.both_vertical && project.seismic.kv != 0.0) {
        return Vec::new();
    }
    let mut lines = Vec::new();
    for (method, res) in results {
        if let Some(gkv) = res.kv {
            let sense = if gkv > 0.0 {
                "upward"
            } else if gkv < 0.0 {
                "downward"
            } else {
                "zero"
            };
            lines.push(format!(
                "Critical vertical - {}: kv = {} ({sense})",
                method.display_name(),
                fmt_g(gkv)
            ));
        }
    }
    lines
}

/// Whether the slip surface base slope never decreases from left to right within `tol_deg`.
pub fn is_convex_surface(res: &SearchResult, tol_deg: f64) -> bool {
    if matches!(res.surface, SlipSurfaceDef::Circular { .. }) {
        return true;
    }
    is_convex_slices(&res.slices, tol_deg)
}

/// Whether the slip surface runs along the base of the model: a point 1 % of the model height
/// below a slice base is outside every region.
fn touches_model_base(geom: &SlopeGeometry, slices: &SliceSet) -> bool {
    let ys = || {
        geom.regions
            .iter()
            .flat_map(|r| r.polygon.exterior().coords().map(|c| c.y))
    };
    let height = ys().fold(f64::NEG_INFINITY, f64::max) - ys().fold(f64::INFINITY, f64::min);
    slices.xm.iter().zip(&slices.y_base).any(|(&x, &y)| {
        let below = Point2::new(x, y - 0.01 * height);
        !geom.regions.iter().any(|r| r.covers(below, 0.0))
    })
}

/// Engineering cautions and kinematic notes on analysis results.
pub fn method_notes(results: &AnalysisResults) -> Vec<String> {
    let mut notes = Vec::new();
    let p = &results.project;
    notes.extend(results.geometry.warnings.iter().cloned());
    for (method, warning) in &results.warnings {
        notes.push(format!(
            "{}: one seismic direction did not produce an admissible result ({}); the other direction is reported.",
            method.display_name(),
            warning
        ));
    }
    let reinforced =
        !p.supports.is_empty() || !p.support_patterns.is_empty() || !p.facings.is_empty();
    if results.results.contains_key(&LemMethod::JanbuCorrected) && reinforced {
        notes.push(format!(
            "{}: the correction factor f0 is empirical and was derived for unreinforced slopes. \
             With supports or facing, treat this value as indicative and rely on Spencer or GLE/Morgenstern-Price.",
            LemMethod::JanbuCorrected.display_name()
        ));
    }
    let bent: Vec<&str> = results
        .results
        .iter()
        .filter(|(_, res)| !is_convex_surface(res, 0.5))
        .map(|(m, _)| m.display_name())
        .collect();
    if !bent.is_empty() {
        notes.push(format!(
            "{}: the slip surface is not convex (its base turns upward somewhere along the slide). \
             Check that this mechanism can move kinematically; searches can be limited with 'Convex Surfaces Only'.",
            bent.join(", ")
        ));
    }
    if p.surfaces.surface_type != SurfaceType::User {
        let at_base: Vec<&str> = results
            .results
            .iter()
            .filter(|(_, res)| touches_model_base(&results.geometry, &res.slices))
            .map(|(m, _)| m.display_name())
            .collect();
        if !at_base.is_empty() {
            notes.push(format!(
                "{}: the critical surface touches the model base. Deeper surfaces are not analysed: \
                 extend the external boundary downwards if the soil continues below it. If the base is \
                 rock, also run a non-circular search, which can follow it; circles cannot.",
                at_base.join(", ")
            ));
        }
    }
    notes
}

/// Format the plain-text Information Viewer analysis report.
pub fn report_text(results: &AnalysisResults) -> String {
    let p = &results.project;
    let mut lines: Vec<String> = Vec::new();
    lines.push(format_project_header(p));
    lines.push(format!(
        "Analysed at  : {} ({:.1} s)",
        results.finished_at, results.elapsed_secs
    ));

    let kv_lines = governing_kv_lines(p, &results.results);
    if !kv_lines.is_empty() {
        lines.push(String::new());
        lines.extend(kv_lines);
    }

    // Materials table
    lines.push(String::new());
    lines.push("Materials".to_string());
    lines.push("-".repeat(60));
    for m in &p.materials {
        let gs = if m.use_sat { m.gamma_sat } else { m.gamma };
        let mut row = format!(
            "{:<18} {:<26} γ={}  γsat={}  {}",
            m.name,
            m.model.display_name(),
            fmt_g(m.gamma),
            fmt_g(gs),
            ss2d_materials::parameter_text(m)
        );
        if m.bbar != 0.0 {
            row.push_str(&format!("  B-bar={}", fmt_g(m.bbar)));
        }
        if m.excess_load {
            row.push_str("  [loads B-bar soils]");
        }
        lines.push(row);
    }

    // Results summary
    lines.push(String::new());
    lines.push("Results (critical surface per method)".to_string());
    lines.push("-".repeat(60));
    lines.push(format!(
        "{:<26} {:>7}  {:>7}  {:>8}  {:>8}  surface",
        "Method", "FS", "λ", "exit x", "entry x"
    ));
    for (m, res) in &results.results {
        let lam = if res.lem.lam.is_finite() {
            format!("{:7.3}", res.lem.lam)
        } else {
            "      –".to_string()
        };
        let geo = match &res.surface {
            SlipSurfaceDef::Circular { xc, yc, r } => {
                format!("centre ({xc:.2}, {yc:.2}), R={r:.2}")
            }
            SlipSurfaceDef::Polyline { pts } => format!("Polyline ({} pts)", pts.len()),
            SlipSurfaceDef::Spline { ctrl_y, .. } => format!("Spline ({} ctrl)", ctrl_y.len()),
        };
        let toe_x = if res.slices.direction < 0 {
            res.slices.x_exit
        } else {
            res.slices.x_entry
        };
        let crest_x = if res.slices.direction < 0 {
            res.slices.x_entry
        } else {
            res.slices.x_exit
        };
        lines.push(format!(
            "{:<26} {:7.3}  {lam}  {toe_x:8.2}  {crest_x:8.2}  {geo}",
            m.display_name(),
            res.fos
        ));
    }
    for (m, err) in &results.errors {
        lines.push(format!("{:<26}   –      ({err})", m.display_name()));
    }

    // Convergence & equilibrium residuals
    if !results.results.is_empty() {
        lines.push(String::new());
        lines.push("Solver convergence and equilibrium residuals".to_string());
        lines.push("-".repeat(60));
        lines.push(format!(
            "{:<26} {:>4}  {:>8}  {:>10}  {:>12}  f0",
            "Method", "it", "mα,min", "|ΔF|/ΣW", "|ΔM|/(ΣW·L)"
        ));
        for (m, res) in &results.results {
            let lem = &res.lem;
            let ma = if lem.m_alpha_min.is_finite() {
                format!("{:8.3}", lem.m_alpha_min)
            } else {
                "       –".to_string()
            };
            let fr = if lem.force_residual.is_finite() {
                format!("{:10.2e}", lem.force_residual)
            } else {
                "         –".to_string()
            };
            let mr = if lem.moment_residual.is_finite() {
                format!("{:12.2e}", lem.moment_residual)
            } else {
                "           –".to_string()
            };
            let f0 = if lem.janbu_f0.is_finite() {
                format!("{:.3}", lem.janbu_f0)
            } else {
                "–".to_string()
            };
            lines.push(format!(
                "{:<26} {:4}  {ma}  {fr}  {mr}  {f0}",
                m.display_name(),
                lem.iterations
            ));
        }
    }

    // Tension crack details
    if p.tension_crack.is_some() {
        lines.push(String::new());
        lines.push("Tension crack on the critical surfaces".to_string());
        lines.push("-".repeat(60));
        for (m, res) in &results.results {
            match &res.slices.crack {
                None => lines.push(format!(
                    "{:<26} critical surface does not cross the crack line",
                    m.display_name()
                )),
                Some(ck) => lines.push(format!(
                    "{:<26} x = {:.2}  depth = {:.2} m  water = {:.2} m  thrust V = {:.2} kN/m",
                    m.display_name(),
                    ck.x,
                    ck.depth,
                    ck.hw,
                    ck.pw
                )),
            }
        }
    }

    // Mobilised support forces
    if !p.supports.is_empty() || !p.support_patterns.is_empty() || !p.facings.is_empty() {
        lines.push(String::new());
        lines.push("Mobilised support forces on the critical surfaces [kN/m]".to_string());
        lines.push("-".repeat(60));
        for (m, res) in &results.results {
            if res.slices.support_forces.is_empty() {
                lines.push(format!(
                    "{:<26} no support / facing crosses the critical surface",
                    m.display_name()
                ));
            }
            for f in &res.slices.support_forces {
                let mode = if f.passive { "passive" } else { "active" };
                lines.push(format!(
                    "{:<26} {}: T_cap = {:8.2}  T_mob = {:8.2}  (L_in = {:.2} m, L_out = {:.2} m, {}, {mode})",
                    m.display_name(),
                    f.label,
                    f.t_cap,
                    f.mobilized(res.fos).unwrap_or(f.t_cap),
                    f.l_in,
                    f.l_out,
                    f.governing
                ));
            }
        }
    }

    if let Some((gm, gr)) = results.global_minimum() {
        lines.push(String::new());
        lines.push(format!(
            "{}: {} FS = {:.3} ({})",
            if p.methods.governing.is_some() {
                "Governing"
            } else {
                "Global minimum"
            },
            gm.display_name(),
            gr.fos,
            results.governing_basis()
        ));
    } else if let Some(m) = p.methods.governing {
        lines.push(String::new());
        lines.push(format!(
            "Governing: the selected method, {}, gave no factor of safety.",
            m.display_name()
        ));
    }

    let notes = method_notes(results);
    if !notes.is_empty() {
        lines.push(String::new());
        lines.push("Notes".to_string());
        lines.push("-".repeat(60));
        for n in notes {
            lines.push(format!("- {n}"));
        }
    }

    lines.join("\n")
}
