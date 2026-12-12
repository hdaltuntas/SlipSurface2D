//! External loads, reinforcement supports, automatic patterns, shotcrete + wire-mesh facings,
//! and tension-crack geometry/thrust (`slipsurface.loads`).

use indexmap::IndexMap;
use ssiq_core::{
    interp_polyline_y, is_strictly_increasing_x, Anchorage, FacingType, FailureDirection,
    ForceApplication, GroundwaterMethod, Load, LoadOrientation, Point2, Project, SupportForceInfo,
    SupportKind, SupportOrientation, SupportPattern, SupportType,
};
use ssiq_geometry::{SlipSurface, SlopeGeometry};
use ssiq_materials::EvaluatedMaterial;

use crate::{LemError, Result};

/// 1D Brent's root-finding algorithm matching `scipy.optimize.brentq(f, a, b, xtol, rtol, maxiter)`.
///
/// Returns `Some((root, iterations))` if `[a, b]` brackets a root (`f(a) * f(b) <= 0`) and converges.
pub fn brentq<F>(
    mut f: F,
    mut a: f64,
    mut b: f64,
    xtol: f64,
    rtol: f64,
    max_iter: usize,
) -> Option<(f64, usize)>
where
    F: FnMut(f64) -> f64,
{
    let mut fa = f(a);
    let mut fb = f(b);
    if !fa.is_finite() || !fb.is_finite() {
        return None;
    }
    if fa == 0.0 {
        return Some((a, 0));
    }
    if fb == 0.0 {
        return Some((b, 0));
    }
    if (fa > 0.0) == (fb > 0.0) {
        return None;
    }

    let mut c = a;
    let mut fc = fa;
    let mut d = b - a;
    let mut e = d;

    for iter in 1..=max_iter {
        if (fb > 0.0) == (fc > 0.0) {
            c = a;
            fc = fa;
            d = b - a;
            e = d;
        }
        if fc.abs() < fb.abs() {
            a = b;
            b = c;
            c = a;
            fa = fb;
            fb = fc;
            fc = fa;
        }

        let tol1 = 2.0 * f64::EPSILON * b.abs() + 0.5 * xtol + 0.5 * rtol * b.abs();
        let xm = 0.5 * (c - b);
        if xm.abs() <= tol1 || fb == 0.0 {
            return Some((b, iter));
        }

        if e.abs() >= tol1 && fa.abs() > fb.abs() {
            let s = fb / fa;
            let (mut p, mut q) = if (a - c).abs() <= f64::EPSILON * a.abs().max(1.0) {
                (2.0 * xm * s, 1.0 - s)
            } else {
                let q0 = fa / fc;
                let r = fb / fc;
                (
                    s * (2.0 * xm * q0 * (q0 - r) - (b - a) * (r - 1.0)),
                    (q0 - 1.0) * (r - 1.0) * (s - 1.0),
                )
            };
            if p > 0.0 {
                q = -q;
            }
            p = p.abs();
            let min1 = 3.0 * xm * q - (tol1 * q).abs();
            let min2 = (e * q).abs();
            if 2.0 * p < min1.min(min2) {
                e = d;
                d = p / q;
            } else {
                d = xm;
                e = d;
            }
        } else {
            d = xm;
            e = d;
        }

        a = b;
        fa = fb;
        if d.abs() > tol1 {
            b += d;
        } else {
            b += if xm >= 0.0 { tol1 } else { -tol1 };
        }
        fb = f(b);
        if !fb.is_finite() {
            return None;
        }
        if fb == 0.0 {
            return Some((b, iter));
        }
    }
    Some((b, max_iter))
}

/// Runtime distributed surface load (`slipsurface.loads.DistributedLoad`).
#[derive(Debug, Clone, PartialEq)]
pub struct DistributedLoad {
    pub x1: f64,
    pub x2: f64,
    pub q1: f64,
    pub q2: f64,
    pub orientation: LoadOrientation,
}

impl DistributedLoad {
    pub fn new(x1: f64, x2: f64, q1: f64, q2: f64, orientation: LoadOrientation) -> Self {
        Self {
            x1,
            x2,
            q1,
            q2,
            orientation,
        }
    }

    #[inline]
    pub fn q_at(&self, x: f64) -> f64 {
        if (self.x2 - self.x1).abs() < 1e-12 {
            self.q1
        } else {
            let t = (x - self.x1) / (self.x2 - self.x1);
            self.q1 + (self.q2 - self.q1) * t
        }
    }
}

/// Runtime point / line load (`slipsurface.loads.LineLoad`).
#[derive(Debug, Clone, PartialEq)]
pub struct LineLoad {
    pub x: f64,
    pub y: Option<f64>,
    pub magnitude: f64,
    pub angle_deg: f64,
}

impl LineLoad {
    pub fn new(x: f64, y: Option<f64>, magnitude: f64, angle_deg: f64) -> Self {
        Self {
            x,
            y,
            magnitude,
            angle_deg,
        }
    }

    #[inline]
    pub fn force(&self) -> (f64, f64) {
        let a = self.angle_deg.to_radians();
        (self.magnitude * a.cos(), self.magnitude * a.sin())
    }
}

/// Runtime discrete or sheet support element (`slipsurface.loads.Support`).
#[derive(Debug, Clone, PartialEq)]
pub struct Support {
    pub a: Point2,
    pub b: Point2,
    pub stype: SupportType,
    pub label: String,
}

impl Support {
    pub fn new(a: Point2, b: Point2, stype: SupportType, label: impl Into<String>) -> Self {
        Self {
            a,
            b,
            stype,
            label: label.into(),
        }
    }
}

/// Runtime shotcrete + wire-mesh slope facing span (`slipsurface.loads.Facing`).
#[derive(Debug, Clone, PartialEq)]
pub struct Facing {
    pub x1: f64,
    pub x2: f64,
    pub ftype: FacingType,
}

impl Facing {
    pub fn new(x1: f64, x2: f64, ftype: FacingType) -> Self {
        Self { x1, x2, ftype }
    }
}

/// Aggregated external loads, supports, and facings (`slipsurface.loads.LoadSet`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadSet {
    pub distributed: Vec<DistributedLoad>,
    pub line: Vec<LineLoad>,
    pub supports: Vec<Support>,
    pub facings: Vec<Facing>,
}

impl LoadSet {
    pub fn is_empty(&self) -> bool {
        self.distributed.is_empty()
            && self.line.is_empty()
            && self.supports.is_empty()
            && self.facings.is_empty()
    }

    pub fn extra_boundaries(&self) -> Vec<f64> {
        let mut xs = Vec::new();
        for d in &self.distributed {
            xs.push(d.x1);
            xs.push(d.x2);
        }
        for ln in &self.line {
            xs.push(ln.x);
        }
        for f in &self.facings {
            xs.push(f.x1);
            xs.push(f.x2);
        }
        xs
    }

    /// Construct a `LoadSet` from a `Project` and pre-built `SlopeGeometry` (`slipsurface.project.Project.load_set`).
    pub fn from_project(project: &Project, geom: &SlopeGeometry) -> Result<Self> {
        for (i, ld) in project.loads.iter().enumerate() {
            ld.validate(i + 1)?;
        }
        let mut ls = Self::default();
        for ld in &project.loads {
            match ld {
                Load::Distributed {
                    points,
                    q,
                    orientation,
                    ..
                } => {
                    let mut x1 = points[0].x;
                    let mut x2 = points[1].x;
                    let mut q1 = q[0];
                    let mut q2 = q[1];
                    if x2 < x1 {
                        std::mem::swap(&mut x1, &mut x2);
                        std::mem::swap(&mut q1, &mut q2);
                    }
                    ls.distributed
                        .push(DistributedLoad::new(x1, x2, q1, q2, *orientation));
                }
                Load::Line {
                    point,
                    magnitude,
                    angle,
                    ..
                } => {
                    ls.line
                        .push(LineLoad::new(point.x, Some(point.y), *magnitude, *angle));
                }
            }
        }
        for (i, sp) in project.supports.iter().enumerate() {
            if let Some(st) = project.support_type(&sp.support_type) {
                ls.supports.push(Support::new(
                    sp.a,
                    sp.b,
                    st.clone(),
                    format!("Support {}", i + 1),
                ));
            }
        }
        for (j, pt) in project.support_patterns.iter().enumerate() {
            let Some(st) = project.support_type(&pt.support_type) else {
                continue;
            };
            let bolts = pattern_bolts(pt, geom, project.general.failure_direction)?;
            for (k, (a, b)) in bolts.into_iter().enumerate() {
                ls.supports.push(Support::new(
                    a,
                    b,
                    st.clone(),
                    format!("Pattern {}/{}", j + 1, k + 1),
                ));
            }
        }
        for f in &project.facings {
            if let Some(ft) = project.facing_type(&f.facing_type) {
                ls.facings.push(Facing::new(f.x1, f.x2, ft.clone()));
            }
        }
        Ok(ls)
    }
}

/// Active and passive external force/moment arrays across `n` slices (`slipsurface.loads.slice_forces`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SliceExternalForces {
    pub qx_a: Vec<f64>,
    pub qy_a: Vec<f64>,
    pub m_a: Vec<f64>,
    pub qx_p: Vec<f64>,
    pub qy_p: Vec<f64>,
    pub m_p: Vec<f64>,
}

impl SliceExternalForces {
    pub fn zeros(n: usize) -> Self {
        Self {
            qx_a: vec![0.0; n],
            qy_a: vec![0.0; n],
            m_a: vec![0.0; n],
            qx_p: vec![0.0; n],
            qy_p: vec![0.0; n],
            m_p: vec![0.0; n],
        }
    }

    #[inline]
    pub fn add(&mut self, i: usize, x: f64, y: f64, fx: f64, fy: f64, passive: bool) {
        let m = x * fy - y * fx;
        if passive {
            self.qx_p[i] += fx;
            self.qy_p[i] += fy;
            self.m_p[i] += m;
        } else {
            self.qx_a[i] += fx;
            self.qy_a[i] += fy;
            self.m_a[i] += m;
        }
    }
}

/// All crossings of support `A -> B` with `surf` inside `[x_exit, x_entry]`
/// (`slipsurface.loads._support_crossings`).
///
/// Returns `(crossings, t0, t1)` where each crossing is `(t, point, sign)`:
/// - `sign = +1`: `+ -> -` (leaving the sliding mass into stable ground)
/// - `sign = -1`: `- -> +` (entering the sliding mass from stable ground)
pub fn support_crossings(
    sup: &Support,
    surf: &dyn SlipSurface,
    x_exit: f64,
    x_entry: f64,
) -> (Vec<(f64, Point2, i32)>, f64, f64) {
    let a = sup.a;
    let b = sup.b;
    let delta = b - a;
    if a.x.max(b.x) < x_exit - 1e-6 || a.x.min(b.x) > x_entry + 1e-6 {
        return (Vec::new(), 0.0, 1.0);
    }
    let (lo_s, hi_s) = surf.x_range();
    let lo = lo_s.max(x_exit - 1e-8);
    let hi = hi_s.min(x_entry + 1e-8);
    if hi < lo - 1e-8 || (delta.x == 0.0 && delta.y == 0.0) {
        return (Vec::new(), 0.0, 1.0);
    }

    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;
    let mut extra = Vec::new();
    if delta.x != 0.0 {
        let mut ta = (lo - a.x) / delta.x;
        let mut tb = (hi - a.x) / delta.x;
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        t0 = t0.max(ta);
        t1 = t1.min(tb);
        if t1 < t0 - 1e-12 {
            return (Vec::new(), 0.0, 1.0);
        }
        t1 = t1.max(t0);
        if let Some(pts) = surf.polyline_vertices() {
            for p in pts {
                extra.push((p.x - a.x) / delta.x);
            }
        } else if let Some(knots) = surf.spline_knots() {
            for &k in knots {
                extra.push((k - a.x) / delta.x);
            }
        } else if let Some(circ) = surf.as_circle() {
            let sign_dx = if delta.x > 0.0 {
                1.0
            } else if delta.x < 0.0 {
                -1.0
            } else {
                0.0
            };
            let x_peak = circ.xc + sign_dx * delta.y * circ.r / delta.length();
            extra.push((x_peak - a.x) / delta.x);
        }
    } else if !(lo - 1e-8 <= a.x && a.x <= hi + 1e-8) {
        return (Vec::new(), 0.0, 1.0);
    }

    let mut ts = Vec::with_capacity(241 + extra.len());
    for i in 0..241usize {
        let t = t0 + (t1 - t0) * (i as f64) / 240.0;
        ts.push(t);
    }
    for t in extra {
        if t.is_finite() && t >= t0 && t <= t1 {
            ts.push(t);
        }
    }
    ts.sort_by(|x, y| x.total_cmp(y));
    ts.dedup();
    if ts.len() < 2 {
        return (Vec::new(), t0, t1);
    }

    let vals: Vec<f64> = ts
        .iter()
        .map(|&t| {
            let p = a + delta * t;
            p.y - surf.y(p.x)
        })
        .collect();

    let mut raw: Vec<(f64, Point2, i32)> = Vec::new();
    for k in 0..ts.len() - 1 {
        let v0 = vals[k];
        let v1 = vals[k + 1];
        if !v0.is_finite() || !v1.is_finite() {
            continue;
        }
        let down = v0 >= 0.0 && v1 <= 0.0 && v0 > v1;
        let up = v0 <= 0.0 && v1 >= 0.0 && v0 < v1;
        if !(down || up) {
            continue;
        }
        let sign = if down { 1 } else { -1 };
        let t = if v0 == 0.0 {
            ts[k]
        } else if v1 == 0.0 {
            ts[k + 1]
        } else {
            let g = |t_val: f64| {
                let p = a + delta * t_val;
                p.y - surf.y(p.x)
            };
            brentq(g, ts[k], ts[k + 1], 1e-10, 8.881784197001252e-16, 100)
                .map_or(0.5 * (ts[k] + ts[k + 1]), |(r, _)| r)
        };
        let p = a + delta * t;
        if x_exit - 1e-6 <= p.x && p.x <= x_entry + 1e-6 {
            raw.push((t, p, sign));
        }
    }

    raw.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut crossings: Vec<(f64, Point2, i32)> = Vec::new();
    for item in raw {
        if let Some(last) = crossings.last() {
            if (item.0 - last.0).abs() < 1e-9 {
                continue;
            }
        }
        crossings.push(item);
    }
    (crossings, t0, t1)
}

/// First point where `sup` crosses `surf` inside `[x_exit, x_entry]`, preferring a crossing
/// leaving the sliding mass (`+ -> -`) (`slipsurface.loads.support_intersection`).
pub fn support_intersection(
    sup: &Support,
    surf: &dyn SlipSurface,
    x_exit: f64,
    x_entry: f64,
) -> Option<Point2> {
    let (crossings, _, _) = support_crossings(sup, surf, x_exit, x_entry);
    if crossings.is_empty() {
        return None;
    }
    for &(_, p, sign) in &crossings {
        if sign == 1 {
            return Some(p);
        }
    }
    Some(crossings[0].1)
}

/// Pore pressure at reinforcement sample point `(x, y)` with overburden `sigma_v`
/// (`slipsurface.loads._pore_pressure`).
fn reinforcement_pore_pressure(
    geom: &SlopeGeometry,
    materials: Option<&IndexMap<String, EvaluatedMaterial>>,
    p: Point2,
    sigma_v: f64,
    pore: GroundwaterMethod,
    gamma_w: f64,
    ru: f64,
) -> f64 {
    match pore {
        GroundwaterMethod::Ru => ru.max(0.0) * sigma_v,
        GroundwaterMethod::None => 0.0,
        GroundwaterMethod::WaterTable => {
            let Some(wy) = geom.water_y(p.x) else {
                return 0.0;
            };
            let head = (wy - p.y).max(0.0);
            let mut hu = 1.0;
            let mut uses = true;
            if let Some(mats) = materials {
                let mut found = false;
                for region in &geom.regions {
                    let Some(mat) = mats.get(&region.material) else {
                        continue;
                    };
                    if region.contains(p) {
                        hu = mat.spec.hu;
                        uses = mat.uses_water;
                        found = true;
                        break;
                    }
                }
                if !found {
                    for region in &geom.regions {
                        let Some(mat) = mats.get(&region.material) else {
                            continue;
                        };
                        if region.covers(p, 0.0) {
                            hu = mat.spec.hu;
                            uses = mat.uses_water;
                            break;
                        }
                    }
                }
            }
            if uses {
                hu * gamma_w * head
            } else {
                0.0
            }
        }
    }
}

/// Pullout resistance [kN/m] of the geosynthetic segment `p0 -> p1` (both faces)
/// (`slipsurface.loads.geosynthetic_pullout`).
pub fn geosynthetic_pullout(
    st: &SupportType,
    geom: &SlopeGeometry,
    p0: Point2,
    p1: Point2,
    pore: GroundwaterMethod,
    gamma_w: f64,
    ru: f64,
    materials: Option<&IndexMap<String, EvaluatedMaterial>>,
) -> f64 {
    let len = p0.distance_to(p1);
    if len <= 0.0 {
        return 0.0;
    }
    let tan_delta = st.interface_friction.to_radians().tan();
    let mut shear_sum = 0.0;
    for k in 0..20usize {
        let t = (k as f64 + 0.5) / 20.0;
        let pt = p0.lerp(p1, t);
        let y_ground = geom.ground_y(pt.x);
        let depth = (y_ground - pt.y).max(0.0);
        let mut sigma_v = st.overburden_gamma * depth;
        if pore == GroundwaterMethod::WaterTable {
            if let Some(wy) = geom.water_y(pt.x) {
                let ponded = (wy - y_ground).max(0.0);
                sigma_v += gamma_w * ponded;
            }
        }
        let u = reinforcement_pore_pressure(geom, materials, pt, sigma_v, pore, gamma_w, ru);
        let shear = st.adhesion + (sigma_v - u).max(0.0) * tan_delta;
        shear_sum += shear;
    }
    let shear_mean = shear_sum / 20.0;
    2.0 * (st.coverage / 100.0) * shear_mean * len
}

/// Support resisting force [kN] (or [kN/m] for sheet reinforcements) and governing mechanism description
/// (`slipsurface.loads.support_capacity`).
pub fn support_capacity(
    st: &SupportType,
    l_in: f64,
    l_out: f64,
    po_in: Option<f64>,
    po_out: Option<f64>,
) -> (f64, String) {
    match st.kind {
        SupportKind::EndAnchored => (st.tensile, "tensile capacity".to_string()),
        SupportKind::GroutedTieback => {
            let bond = st.bond_strength * st.bond_length.min(l_out);
            if st.tensile <= bond {
                (st.tensile, "tensile capacity".to_string())
            } else {
                (bond, "bond pullout".to_string())
            }
        }
        SupportKind::SoilNail => {
            let cands = [
                (st.tensile, "tensile capacity"),
                (st.bond_strength * l_out, "pullout (outside)"),
                (st.plate + st.bond_strength * l_in, "plate + pullout (inside)"),
            ];
            let mut best = cands[0];
            for &c in &cands[1..] {
                if c.0 < best.0 {
                    best = c;
                }
            }
            (best.0, best.1.to_string())
        }
        SupportKind::Geotextile => {
            let po = st.pullout * l_in.min(l_out);
            if st.tensile <= po {
                (st.tensile, "tensile strength".to_string())
            } else {
                (po, "pullout".to_string())
            }
        }
        SupportKind::Geosynthetic => {
            let mut best = (st.coverage / 100.0 * st.tensile, "tensile strength");
            if matches!(st.anchorage, Anchorage::None | Anchorage::Embedded) {
                let pin = po_in.unwrap_or(f64::INFINITY);
                if pin < best.0 {
                    best = (pin, "pullout (inside)");
                }
            }
            if matches!(st.anchorage, Anchorage::None | Anchorage::Face) {
                let pout = po_out.unwrap_or(f64::INFINITY);
                if pout < best.0 {
                    best = (pout, "pullout (outside)");
                }
            }
            (best.0, best.1.to_string())
        }
        SupportKind::MicroPile | SupportKind::BoredPile => {
            if l_out <= 1e-6 || l_in <= 1e-6 {
                (0.0, "insufficient embedment".to_string())
            } else {
                (st.pile_shear, "pile shear strength".to_string())
            }
        }
    }
}

/// Evaluate per-slice active/passive external force arrays and support/facing intersection details
/// (`slipsurface.loads.slice_forces`).
#[allow(clippy::too_many_arguments)]
pub fn slice_forces(
    loads: &LoadSet,
    geom: &SlopeGeometry,
    surf: &dyn SlipSurface,
    xl: &[f64],
    xr: &[f64],
    x_exit: f64,
    x_entry: f64,
    direction: i32,
    pore: GroundwaterMethod,
    gamma_w: f64,
    ru: f64,
    materials: Option<&IndexMap<String, EvaluatedMaterial>>,
) -> (SliceExternalForces, Vec<SupportForceInfo>) {
    let n = xl.len();
    let mut out = SliceExternalForces::zeros(n);
    let mut info = Vec::new();

    let slice_of = |x: f64| -> Option<usize> {
        (0..n).find(|&i| xl[i] - 1e-9 <= x && x <= xr[i] + 1e-9)
    };

    // 1. Distributed loads (8-point midpoint rule on the overlap with each slice top)
    let m = 8usize;
    for d in &loads.distributed {
        let (lo, hi) = if d.x1 <= d.x2 {
            (d.x1, d.x2)
        } else {
            (d.x2, d.x1)
        };
        for i in 0..n {
            let left = xl[i].max(lo);
            let right = xr[i].min(hi);
            if right - left <= 1e-12 {
                continue;
            }
            let dx = (right - left) / (m as f64);
            let mut fx_sum = 0.0;
            let mut fy_sum = 0.0;
            let mut m_sum = 0.0;
            for k in 0..m {
                let xk = left + (k as f64 + 0.5) * dx;
                let q = d.q_at(xk);
                let yk = geom.ground_y(xk);
                let fy = -q * dx;
                let fx = if d.orientation == LoadOrientation::Normal {
                    let dy = geom.ground_slope(xk, 1e-4) * dx;
                    q * dy
                } else {
                    0.0
                };
                fx_sum += fx;
                fy_sum += fy;
                m_sum += xk * fy - yk * fx;
            }
            out.qx_a[i] += fx_sum;
            out.qy_a[i] += fy_sum;
            out.m_a[i] += m_sum;
        }
    }

    // 2. Line loads
    for ln in &loads.line {
        if !(x_exit - 1e-9 <= ln.x && ln.x <= x_entry + 1e-9) {
            continue;
        }
        if let Some(i) = slice_of(ln.x) {
            let (fx, fy) = ln.force();
            let ly = ln
                .y
                .filter(|y| y.is_finite())
                .unwrap_or_else(|| geom.ground_y(ln.x));
            out.add(i, ln.x, ly, fx, fy, false);
        }
    }

    // 3. Discrete & sheet supports
    let dir_f = direction as f64;
    for (k, sup) in loads.supports.iter().enumerate() {
        let (crossings, t0, t1) = support_crossings(sup, surf, x_exit, x_entry);
        if crossings.is_empty() {
            continue;
        }
        let a = sup.a;
        let b = sup.b;
        let idx_out = crossings.iter().position(|c| c.2 == 1);
        let (p, p_in_start, p_in_end, p_out_start, p_out_end, parallel_dir) =
            if let Some(j) = idx_out {
                let (_, p_hit, _) = crossings[j];
                let pin_s = if j > 0 && crossings[j - 1].2 == -1 {
                    crossings[j - 1].1
                } else {
                    a + (b - a) * t0
                };
                (p_hit, pin_s, p_hit, p_hit, b, b - a)
            } else {
                let (_, p_hit, _) = crossings[0];
                (p_hit, p_hit, a + (b - a) * t1, a, p_hit, a - b)
            };

        let l_in = p_in_start.distance_to(p_in_end);
        let l_out = p_out_start.distance_to(p_out_end);
        let (po_in, po_out) = if sup.stype.kind == SupportKind::Geosynthetic {
            (
                Some(geosynthetic_pullout(
                    &sup.stype,
                    geom,
                    p_in_start,
                    p_in_end,
                    pore,
                    gamma_w,
                    ru,
                    materials,
                )),
                Some(geosynthetic_pullout(
                    &sup.stype,
                    geom,
                    p_out_start,
                    p_out_end,
                    pore,
                    gamma_w,
                    ru,
                    materials,
                )),
            )
        } else {
            (None, None)
        };

        let (t_raw, gov) = support_capacity(&sup.stype, l_in, l_out, po_in, po_out);
        let spacing = if sup.stype.kind.is_per_meter_sheet() {
            1.0
        } else {
            sup.stype.spacing
        };
        let t_cap = t_raw.max(0.0) / spacing.max(1e-9);

        let u_vec = match sup.stype.orientation {
            SupportOrientation::Perpendicular => {
                let d_ab = b - a;
                let len = d_ab.length().max(1e-15);
                let d = d_ab / len;
                let mut u = Point2::new(-d.y, d.x);
                if u.x * dir_f > 0.0 {
                    u = -u;
                }
                u
            }
            SupportOrientation::Tangent => {
                let h = 1e-5;
                let (lo_s, hi_s) = surf.x_range();
                let xa = lo_s.max(p.x - h);
                let xb = hi_s.min(p.x + h);
                let slope = if xb - xa > 1e-12 {
                    (surf.y(xb) - surf.y(xa)) / (xb - xa)
                } else {
                    0.0
                };
                let norm = 1.0_f64.hypot(slope);
                let t_dir = Point2::new(1.0 / norm, slope / norm);
                t_dir * (-dir_f)
            }
            SupportOrientation::Parallel => {
                let len = parallel_dir.length().max(1e-15);
                parallel_dir / len
            }
        };

        let x_clipped = p.x.clamp(x_exit, x_entry);
        let Some(i) = slice_of(x_clipped) else {
            continue;
        };
        let passive = sup.stype.application == ForceApplication::Passive;
        let fx = t_cap * u_vec.x;
        let fy = t_cap * u_vec.y;
        out.add(i, p.x, p.y, fx, fy, passive);
        let label = if sup.label.is_empty() {
            format!("Support {}", k + 1)
        } else {
            sup.label.clone()
        };
        info.push(SupportForceInfo {
            index: k as i32,
            x: p.x,
            y: p.y,
            t_cap,
            fx,
            fy,
            passive,
            l_in,
            l_out,
            governing: gov,
            label,
        });
    }

    // 4. Shotcrete + wire-mesh facings
    for f in &loads.facings {
        let (lo, hi) = if f.x1 <= f.x2 {
            (f.x1, f.x2)
        } else {
            (f.x2, f.x1)
        };
        let ft = &f.ftype;
        let w_per_m = ft.weight_per_m();
        for i in 0..n {
            let a = xl[i].max(lo);
            let b = xr[i].min(hi);
            if b - a <= 1e-12 {
                continue;
            }
            let m_sub = 6usize;
            let dx = (b - a) / (m_sub as f64);
            for k in 0..m_sub {
                let xk = a + (k as f64 + 0.5) * dx;
                let dsk = 1.0_f64.hypot(geom.ground_slope(xk, 1e-4)) * dx;
                out.add(i, xk, geom.ground_y(xk), 0.0, -w_per_m * dsk, false);
            }
        }
        let mut applied = false;
        let ends = if direction < 0 {
            [(x_exit, 0usize), (x_entry, n - 1)]
        } else {
            [(x_entry, n - 1), (x_exit, 0usize)]
        };
        for (x_end, i_end) in ends {
            if applied || !(lo - 1e-6 <= x_end && x_end <= hi + 1e-6) {
                continue;
            }
            let y_end = geom.ground_y(x_end);
            if (surf.y(x_end) - y_end).abs() > 1e-3 {
                continue;
            }
            let h = 1e-5;
            let mut slope = (surf.y(x_end + h) - surf.y(x_end - h)) / (2.0 * h);
            if !slope.is_finite() {
                slope = if i_end == 0 {
                    (surf.y(x_end + 2.0 * h) - surf.y(x_end)) / (2.0 * h)
                } else {
                    (surf.y(x_end) - surf.y(x_end - 2.0 * h)) / (2.0 * h)
                };
            }
            if !slope.is_finite() {
                slope = 0.0;
            }
            let norm = 1.0_f64.hypot(slope);
            let u_vec = Point2::new(-dir_f / norm, -dir_f * slope / norm);
            let t_cap = ft.capacity();
            let passive = ft.application == ForceApplication::Passive;
            let fx = t_cap * u_vec.x;
            let fy = t_cap * u_vec.y;
            out.add(i_end, x_end, y_end, fx, fy, passive);
            info.push(SupportForceInfo {
                index: -1,
                x: x_end,
                y: y_end,
                t_cap,
                fx,
                fy,
                passive,
                l_in: 0.0,
                l_out: 0.0,
                governing: "facing (τ·t + As·fy)".to_string(),
                label: ft.name.clone(),
            });
            applied = true;
        }
    }

    (out, info)
}

/// Unit vector into the slope at surface point `x`, inclined `angle_deg` below the horizontal
/// (`slipsurface.loads.into_slope_direction`).
pub fn into_slope_direction(
    geom: &SlopeGeometry,
    x: f64,
    angle_deg: f64,
    failure_direction: FailureDirection,
) -> Point2 {
    let mut sl = geom.ground_slope(x, 1e-4);
    if sl.abs() < 1e-9 {
        let end_diff = geom.surface.last().map_or(0.0, |p| p.y)
            - geom.surface.first().map_or(0.0, |p| p.y);
        if end_diff.abs() > 1e-9 {
            sl = end_diff;
        } else {
            match failure_direction {
                FailureDirection::RightToLeft => sl = 1.0,
                FailureDirection::LeftToRight => sl = -1.0,
                FailureDirection::Auto => {
                    let ymax = geom
                        .surface
                        .iter()
                        .map(|p| p.y)
                        .fold(f64::NEG_INFINITY, f64::max);
                    let mut cmin = f64::INFINITY;
                    let mut cmax = f64::NEG_INFINITY;
                    for p in &geom.surface {
                        if p.y >= ymax - 1e-9 {
                            cmin = cmin.min(p.x);
                            cmax = cmax.max(p.x);
                        }
                    }
                    let x_mid = 0.5 * (cmin + cmax);
                    sl = if x <= x_mid { 1.0 } else { -1.0 };
                }
            }
        }
    }
    let s = if sl > 0.0 { 1.0 } else { -1.0 };
    let a = angle_deg.to_radians();
    Point2::new(s * a.cos(), -a.sin())
}

/// Head `A` and embedded end `B` of a bolt with its head on the ground surface at `x`
/// (`slipsurface.loads.bolt_at`).
pub fn bolt_at(
    geom: &SlopeGeometry,
    x: f64,
    angle_deg: f64,
    length: f64,
    failure_direction: FailureDirection,
) -> (Point2, Point2) {
    let a = Point2::new(x, geom.ground_y(x));
    let dir = into_slope_direction(geom, x, angle_deg, failure_direction);
    (a, a + dir * length)
}

/// `x` positions along the ground surface between `x1` and `x2`, spaced by arc length `spacing`
/// starting at `offset` (`slipsurface.loads.pattern_positions`).
pub fn pattern_positions(
    geom: &SlopeGeometry,
    x1: f64,
    x2: f64,
    spacing: f64,
    offset: f64,
) -> Result<Vec<f64>> {
    if spacing <= 0.0 || !spacing.is_finite() {
        return Err(LemError::Slicing("spacing must be positive".to_string()));
    }
    if offset < 0.0 || !offset.is_finite() {
        return Err(LemError::Slicing("offset must not be negative".to_string()));
    }
    let (lo, hi) = if x1 <= x2 { (x1, x2) } else { (x2, x1) };
    let n_pts = 2001usize;
    let mut xs: Vec<f64> = Vec::with_capacity(n_pts);
    let mut ys: Vec<f64> = Vec::with_capacity(n_pts);
    let mut s: Vec<f64> = Vec::with_capacity(n_pts);
    s.push(0.0);
    for i in 0..n_pts {
        let x = lo + (hi - lo) * (i as f64) / ((n_pts - 1) as f64);
        let y = geom.ground_y(x);
        if i > 0 {
            let ds = (x - xs[i - 1]).hypot(y - ys[i - 1]);
            s.push(s[i - 1] + ds);
        }
        xs.push(x);
        ys.push(y);
    }
    let s_max = *s.last().unwrap_or(&0.0);
    let mut out = Vec::new();
    let mut k = 0usize;
    loop {
        let target = offset + (k as f64) * spacing;
        if target >= s_max + 1e-9 {
            break;
        }
        // 1D linear interpolation of `xs` vs `s` matching `np.interp(target, s, xs)`
        let x_val = if target <= s[0] {
            xs[0]
        } else if target >= s_max {
            xs[n_pts - 1]
        } else {
            let hi_idx = s.partition_point(|&sk| sk < target).clamp(1, n_pts - 1);
            let lo_idx = hi_idx - 1;
            let ds = s[hi_idx] - s[lo_idx];
            if ds.abs() <= 1e-15 {
                xs[lo_idx]
            } else {
                let t = (target - s[lo_idx]) / ds;
                xs[lo_idx] + t * (xs[hi_idx] - xs[lo_idx])
            }
        };
        out.push(x_val);
        k += 1;
    }
    Ok(out)
}

/// Generate all `(A, B)` bolt endpoints for an automatic `SupportPattern` (`slipsurface.project.Project.pattern_bolts`).
pub fn pattern_bolts(
    pt: &SupportPattern,
    geom: &SlopeGeometry,
    failure_direction: FailureDirection,
) -> Result<Vec<(Point2, Point2)>> {
    let xs = pattern_positions(geom, pt.p1.x, pt.p2.x, pt.spacing, pt.offset)?;
    Ok(xs
        .into_iter()
        .map(|x| bolt_at(geom, x, pt.angle, pt.length, failure_direction))
        .collect())
}

/// Tension-crack polyline and water-fill fraction (`slipsurface.loads.TensionCrack`).
#[derive(Debug, Clone, PartialEq)]
pub struct TensionCrack {
    pub line: Vec<Point2>,
    pub water: f64,
    pub gamma_w: f64,
}

impl TensionCrack {
    pub fn new(line: Vec<Point2>, water: f64, gamma_w: f64) -> Result<Self> {
        if line.len() < 2 || !is_strictly_increasing_x(&line) {
            return Err(LemError::Slicing(
                "tension crack line needs >= 2 points with increasing x".to_string(),
            ));
        }
        Ok(Self {
            line,
            water,
            gamma_w,
        })
    }

    /// Construct from `Project` if a tension crack with `>= 2` vertices is defined (`slipsurface.project.Project.crack`).
    pub fn from_project(project: &Project) -> Result<Option<Self>> {
        let Some(tc) = &project.tension_crack else {
            return Ok(None);
        };
        if tc.len() < 2 {
            return Ok(None);
        }
        let mut sorted = tc.clone();
        sorted.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
        Self::new(
            sorted,
            project.groundwater.crack_water,
            project.groundwater.gamma_w,
        )
        .map(Some)
    }

    #[inline]
    pub fn y(&self, x: f64) -> f64 {
        interp_polyline_y(&self.line, x)
    }

    /// Cut `surf` at its uphill crossing with the tension crack line (`slipsurface.loads.TensionCrack.cut`).
    ///
    /// Returns `Some((new_x_exit, new_x_entry, x_crack, uphill_is_right))` or `None`.
    pub fn cut(
        &self,
        geom: &SlopeGeometry,
        surf: &dyn SlipSurface,
        x_exit: f64,
        x_entry: f64,
        direction: FailureDirection,
    ) -> Option<(f64, f64, f64, bool)> {
        let lo = x_exit.max(self.line.first()?.x);
        let hi = x_entry.min(self.line.last()?.x);
        if hi - lo <= 1e-9 {
            return None;
        }
        let mut xs = Vec::with_capacity(401 + self.line.len() + 16);
        for i in 0..401usize {
            xs.push(lo + (hi - lo) * (i as f64) / 400.0);
        }
        for p in &self.line {
            if p.x >= lo && p.x <= hi {
                xs.push(p.x);
            }
        }
        if let Some(pts) = surf.polyline_vertices() {
            for p in pts {
                if p.x >= lo && p.x <= hi {
                    xs.push(p.x);
                }
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        xs.dedup();
        if xs.len() < 2 {
            return None;
        }

        let h: Vec<f64> = xs.iter().map(|&x| surf.y(x) - self.y(x)).collect();
        let right = match direction {
            FailureDirection::RightToLeft => true,
            FailureDirection::LeftToRight => false,
            FailureDirection::Auto => geom.ground_y(x_entry) >= geom.ground_y(x_exit),
        };

        let mut ks = Vec::new();
        for k in 0..xs.len() - 1 {
            let a = h[k];
            let b = h[k + 1];
            if !a.is_finite() || !b.is_finite() {
                continue;
            }
            if right && a <= 0.0 && b > 0.0 {
                ks.push(k);
            }
            if !right && a > 0.0 && b <= 0.0 {
                ks.push(k);
            }
        }

        if ks.is_empty() {
            let h0 = h[0];
            let h_last = *h.last()?;
            if h0.is_finite() && h_last.is_finite() && h0 > 0.0 && h_last > 0.0 {
                return if right {
                    Some((x_exit, lo, lo, true))
                } else {
                    Some((hi, x_entry, hi, false))
                };
            }
            return None;
        }

        let k = if right { *ks.last()? } else { ks[0] };
        let f = |x: f64| surf.y(x) - self.y(x);
        let fa = f(xs[k]);
        let fb = f(xs[k + 1]);
        let xc = if fa * fb < 0.0 {
            brentq(f, xs[k], xs[k + 1], 1e-10, 8.881784197001252e-16, 100)?.0
        } else if right {
            xs[k + 1]
        } else {
            xs[k]
        };

        if right {
            Some((x_exit, xc, xc, true))
        } else {
            Some((xc, x_entry, xc, false))
        }
    }
}
