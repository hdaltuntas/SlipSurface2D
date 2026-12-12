//! Engineering plain-text summary & Info Viewer report formatter (`slipsurface.analysis.report_text`).

use ssiq_core::{
    FailureDirection, IntersliceFunction, Load, LoadOrientation, Project, SlipSurfaceDef,
};

use crate::slicing::SliceSet;

pub fn fmt_g(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let a = v.abs();
    if a != 0.0 && (a < 1e-4 || a >= 1e6) {
        return format!("{v:e}");
    }
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

pub fn direction_label(direction: FailureDirection) -> &'static str {
    match direction {
        FailureDirection::LeftToRight => "Left to Right",
        FailureDirection::RightToLeft => "Right to Left",
        FailureDirection::Auto => "Auto",
    }
}

/// Whether the slice base slope never decreases from left to right within `tol_deg`
/// (`slipsurface.analysis.is_convex_surface`).
pub fn is_convex_slices(slices: &SliceSet, tol_deg: f64) -> bool {
    if slices.is_circular() {
        return true;
    }
    let pts = slices.base_points();
    let mut slopes_deg = Vec::with_capacity(pts.len().saturating_sub(1));
    for seg in pts.windows(2) {
        let dx = seg[1].x - seg[0].x;
        let dy = seg[1].y - seg[0].y;
        if dx > 1e-9 {
            slopes_deg.push(dy.atan2(dx).to_degrees());
        }
    }
    slopes_deg.windows(2).all(|w| w[1] - w[0] >= -tol_deg)
}

/// Format the project header, settings, materials, tension crack, loads, supports, facings,
/// and patterns sections (`slipsurface.analysis.report_text`).
pub fn format_project_header_and_inputs(
    project: &Project,
    finished_at: &str,
    elapsed_secs: f64,
    governing_kv_lines: &[String],
) -> Vec<String> {
    let mut lines = vec![
        "SlipSurface2D — Analysis Report".to_string(),
        "=".repeat(60),
        format!("Project      : {}", project.summary.title),
        format!("Analysis     : {}", project.summary.analysis),
        format!("Prepared by  : {}", project.summary.author),
        format!("Company      : {}", project.summary.company),
        format!("Created      : {}", project.summary.date_created),
        format!("Analysed at  : {finished_at} ({elapsed_secs:.1} s)"),
        String::new(),
    ];

    for c in &project.summary.comments {
        if !c.is_empty() {
            lines.push(format!("Note: {c}"));
        }
    }

    let interslice_line = if project.methods.interslice == IntersliceFunction::ClippedSine {
        format!(
            "Interslice function: {} (f_start = {}, f_end = {}) (GLE)",
            project.methods.interslice.key(),
            fmt_g(project.methods.f_start),
            fmt_g(project.methods.f_end)
        )
    } else {
        format!(
            "Interslice function: {} (GLE)",
            project.methods.interslice.key()
        )
    };

    lines.extend([
        "Project settings".to_string(),
        "-".repeat(60),
        "Units              : Metric (kN, kPa, m)".to_string(),
        format!(
            "Failure direction  : {}",
            direction_label(project.general.failure_direction)
        ),
        format!("Number of slices   : {}", project.methods.n_slices),
        format!(
            "Tolerance / max it : {} / {}",
            fmt_g(project.methods.tolerance),
            project.methods.max_iter
        ),
        interslice_line,
        format!(
            "Groundwater        : {}, γw = {}",
            project.groundwater.method.key(),
            fmt_g(project.groundwater.gamma_w)
        ),
        format!("Seismic            : {}", project.seismic.clause()),
        format!(
            "Surface type       : {}",
            project.surfaces.surface_type.key()
        ),
    ]);

    for kv_line in governing_kv_lines {
        lines.push(kv_line.clone());
    }
    lines.push(String::new());

    lines.push("Materials".to_string());
    lines.push("-".repeat(60));
    for m in &project.materials {
        let gs = m.effective_gamma_sat();
        let mut line = format!(
            "{:<18} {:<26} γ={}  γsat={}  {}",
            m.name,
            m.model.display_name(),
            fmt_g(m.gamma),
            fmt_g(gs),
            m.parameter_text()
        );
        if m.bbar != 0.0 {
            line.push_str(&format!("  B-bar={}", fmt_g(m.bbar)));
        }
        if m.excess_load {
            line.push_str("  [loads B-bar soils]");
        }
        lines.push(line);
    }

    if let Some(tc) = &project.tension_crack {
        if !tc.is_empty() {
            let x_min = tc.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
            let x_max = tc.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
            lines.extend([
                String::new(),
                "Tension crack".to_string(),
                "-".repeat(60),
                format!(
                    "Crack line x = {x_min:.2} – {x_max:.2}, crack water: {:.0}% full",
                    100.0 * project.groundwater.crack_water
                ),
            ]);
        }
    }

    if !project.loads.is_empty() {
        lines.extend([String::new(), "External loads".to_string(), "-".repeat(60)]);
        for (i, ld) in project.loads.iter().enumerate() {
            let idx = i + 1;
            match ld {
                Load::Distributed {
                    points,
                    q,
                    orientation,
                    ..
                } => {
                    let yon = if *orientation == LoadOrientation::Vertical {
                        "vertical"
                    } else {
                        "normal to surface"
                    };
                    lines.push(format!(
                        "{idx:2}. Distributed load  x = {:.2} – {:.2}  q = {} – {} kPa ({yon})",
                        points[0].x,
                        points[1].x,
                        fmt_g(q[0]),
                        fmt_g(q[1])
                    ));
                }
                Load::Line {
                    point,
                    magnitude,
                    angle,
                    ..
                } => {
                    lines.push(format!(
                        "{idx:2}. Line load   ({:.2}, {:.2})  P = {} kN/m, angle {}°",
                        point.x,
                        point.y,
                        fmt_g(*magnitude),
                        fmt_g(*angle)
                    ));
                }
            }
        }
    }

    if !project.supports.is_empty() || !project.support_patterns.is_empty() {
        lines.extend([String::new(), "Support types".to_string(), "-".repeat(60)]);
        for t in &project.support_types {
            let cap = if t.kind.is_pile() {
                format!("shear {} kN", fmt_g(t.pile_shear))
            } else {
                format!("tensile {} kN", fmt_g(t.tensile))
            };
            lines.push(format!(
                "{:<16} {:<30} spacing {} m  {cap}  {}",
                t.name,
                t.kind.display_name(),
                fmt_g(t.spacing),
                t.application.key()
            ));
        }
        lines.extend([String::new(), "Supports".to_string(), "-".repeat(60)]);
        for (i, sp) in project.supports.iter().enumerate() {
            lines.push(format!(
                "{:2}. {:<16} A=({:.2}, {:.2})  B=({:.2}, {:.2})",
                i + 1,
                sp.support_type,
                sp.a.x,
                sp.a.y,
                sp.b.x,
                sp.b.y
            ));
        }
    }

    lines
}

/// Format theproject header only (convenience wrapper).
pub fn format_project_header(project: &Project) -> String {
    format!(
        "SlipSurface2D — Analysis Report\n{}\nProject      : {}\n",
        "=".repeat(60),
        project.summary.title
    )
}

/// Surface geometry summary string used in the plain-text Results table.
pub fn surface_geometry_summary(surface: &SlipSurfaceDef) -> String {
    match surface {
        SlipSurfaceDef::Circular { xc, yc, r } => {
            format!("centre ({xc:.2}, {yc:.2}), R={r:.2}")
        }
        SlipSurfaceDef::Polyline { .. } => "PolylineSurface".to_string(),
        SlipSurfaceDef::Spline { .. } => "SplineSurface".to_string(),
    }
}
