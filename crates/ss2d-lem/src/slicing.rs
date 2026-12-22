//! Vertical slicing and column weight / centroid integration.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use ss2d_core::{
    interp_linear, segment_intersection, FailureDirection, GroundwaterMethod, LoadOrientation,
    Point2, Project, SlipSurfaceDef, SupportForceInfo, TensionCrackHit, GAMMA_W_DEFAULT,
};
use ss2d_geometry::{slip_extent, Region, SlipSurface, SlopeGeometry};
use ss2d_materials::EvaluatedMaterial;

use crate::loads::{slice_forces, LoadSet, SliceExternalForces, TensionCrack};
use crate::pore_pressure::{
    compute_base_pore_pressures, compute_ponded_water_loads, shoreline_crossings,
};
use crate::{LemError, Result};

/// Configuration for vertical slice generation.
#[derive(Debug, Clone)]
pub struct SliceOptions {
    pub n_slices: usize,
    pub n_sub: usize,
    pub gamma_w: f64,
    pub pore: GroundwaterMethod,
    pub ru: f64,
    pub kh: f64,
    pub kv: f64,
    pub direction: FailureDirection,
    pub min_depth: f64,
    pub loads: Option<LoadSet>,
    pub crack: Option<TensionCrack>,
}

impl Default for SliceOptions {
    fn default() -> Self {
        Self {
            n_slices: 30,
            n_sub: 24,
            gamma_w: GAMMA_W_DEFAULT,
            pore: GroundwaterMethod::WaterTable,
            ru: 0.0,
            kh: 0.0,
            kv: 0.0,
            direction: FailureDirection::Auto,
            min_depth: 0.0,
            loads: None,
            crack: None,
        }
    }
}

impl SliceOptions {
    /// Construct `SliceOptions` from a `Project` and pre-built `SlopeGeometry`
    ///.
    pub fn from_project(project: &Project, geom: &SlopeGeometry) -> Result<Self> {
        let gw = &project.groundwater;
        let mut pore = gw.method;
        if pore == GroundwaterMethod::WaterTable && project.water_table.is_none() {
            pore = GroundwaterMethod::None;
        }
        let ls = LoadSet::from_project(project, geom)?;
        let crack = TensionCrack::from_project(project)?;
        Ok(Self {
            n_slices: project.methods.n_slices,
            n_sub: 24,
            gamma_w: gw.gamma_w,
            pore,
            ru: gw.ru,
            kh: project.seismic.kh,
            kv: project.seismic.kv,
            direction: project.general.failure_direction,
            min_depth: project.advanced.min_depth,
            loads: if ls.is_empty() { None } else { Some(ls) },
            crack,
        })
    }
}

/// Complete discretized vertical slice ensemble for one trial slip surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SliceSet {
    pub xl: Vec<f64>,
    pub xr: Vec<f64>,
    pub xm: Vec<f64>,
    pub b: Vec<f64>,
    pub y_base: Vec<f64>,
    pub y_top: Vec<f64>,
    pub y_top_bound: Vec<f64>,
    pub alpha: Vec<f64>,
    pub l: Vec<f64>,
    pub w: Vec<f64>,
    pub u: Vec<f64>,
    pub u_excess: Vec<f64>,
    /// Hydrostatic water thrust [kN/m] on the soil face at each slice boundary `0..=n`, below the
    /// water table and between slip surface and ground. Zero without a water table.
    #[serde(default)]
    pub face_water: Vec<f64>,
    /// Horizontal ponded-water force [kN/m] on the slice top; already included in `qx_a`.
    #[serde(default)]
    pub pond_qx: Vec<f64>,
    pub sigma_v_eff: Vec<f64>,
    pub mat_idx: Vec<usize>,
    #[serde(skip)]
    pub materials: Vec<EvaluatedMaterial>,
    pub surface: SlipSurfaceDef,
    pub x_exit: f64,
    pub x_entry: f64,
    /// Left and right `x` where the slip surface meets the ground, before a tension crack cuts
    /// it. `None` in results saved by older versions.
    #[serde(default)]
    pub ground_ends: Option<(f64, f64)>,
    /// `-1` for right-to-left movement toward `-x`; `+1` for mirrored left-to-right movement toward `+x`.
    pub direction: i32,
    pub y_cg: Vec<f64>,
    pub kh: f64,
    pub kv: f64,
    pub qx_a: Vec<f64>,
    pub qy_a: Vec<f64>,
    pub m_a: Vec<f64>,
    pub qx_p: Vec<f64>,
    pub qy_p: Vec<f64>,
    pub m_p: Vec<f64>,
    pub support_forces: Vec<SupportForceInfo>,
    pub crack: Option<TensionCrackHit>,
}

impl SliceSet {
    #[inline]
    pub fn n(&self) -> usize {
        self.b.len()
    }

    #[inline]
    pub fn is_circular(&self) -> bool {
        self.surface.is_circular()
    }

    /// True if any passive external / reinforcement load is present on any slice (`SliceSet.has_passive`).
    #[inline]
    pub fn has_passive(&self) -> bool {
        self.qx_p.iter().any(|&v| v != 0.0) || self.qy_p.iter().any(|&v| v != 0.0)
    }

    /// Vertical load `Wv = W * (1 - kv)` per slice.
    #[inline]
    pub fn wv(&self, i: usize) -> f64 {
        self.w[i] * (1.0 - self.kv)
    }

    /// Horizontal seismic inertia force `Fh = W * kh` per slice.
    #[inline]
    pub fn fh(&self, i: usize) -> f64 {
        self.w[i] * self.kh
    }

    /// Total external force & moment `(Qx, Qy, M0)` on slice `i` at trial factor of safety `fos` (`SliceSet.ext`).
    #[inline]
    pub fn ext_at(&self, i: usize, fos: f64) -> (f64, f64, f64) {
        if !self.has_passive() {
            (self.qx_a[i], self.qy_a[i], self.m_a[i])
        } else if fos == 0.0 {
            (f64::NAN, f64::NAN, f64::NAN)
        } else if !fos.is_finite() {
            (self.qx_a[i], self.qy_a[i], self.m_a[i])
        } else {
            (
                self.qx_a[i] + self.qx_p[i] / fos,
                self.qy_a[i] + self.qy_p[i] / fos,
                self.m_a[i] + self.m_p[i] / fos,
            )
        }
    }

    /// Base polyline vertices `(x, y)` at all slice boundaries `0..=n` (`SliceSet.base_points`).
    pub fn base_points(&self) -> Vec<Point2> {
        if self.xl.is_empty() {
            return Vec::new();
        }
        let mut xs = Vec::with_capacity(self.xl.len() + 1);
        xs.push(self.xl[0]);
        xs.extend_from_slice(&self.xr);

        match &self.surface {
            SlipSurfaceDef::Circular { xc, yc, r } => xs
                .into_iter()
                .map(|x| {
                    let d2 = (r * r - (x - xc) * (x - xc)).max(0.0);
                    Point2::new(x, yc - d2.sqrt())
                })
                .collect(),
            SlipSurfaceDef::Polyline { pts } => {
                if let Ok(poly) = ss2d_geometry::PolylineSurface::new(pts.clone()) {
                    xs.into_iter().map(|x| Point2::new(x, poly.y(x))).collect()
                } else {
                    xs.into_iter()
                        .map(|x| Point2::new(x, ss2d_core::interp_polyline_y(pts, x)))
                        .collect()
                }
            }
            SlipSurfaceDef::Spline {
                x0,
                x1,
                degree,
                ctrl_y,
            } => {
                if let Ok(sp) = ss2d_geometry::SplineSurface::new(*x0, *x1, ctrl_y.clone(), *degree)
                {
                    xs.into_iter().map(|x| Point2::new(x, sp.y(x))).collect()
                } else {
                    xs.into_iter()
                        .map(|x| Point2::new(x, *ctrl_y.first().unwrap_or(&0.0)))
                        .collect()
                }
            }
        }
    }
}

/// Non-vertical boundary edges `(xa, ya, xb, yb)` of a `geo::Polygon<f64>` oriented with `xa < xb`
///.
fn polygon_rings_edges(poly: &geo::Polygon<f64>) -> Vec<(f64, f64, f64, f64)> {
    let mut edges = Vec::new();
    for ring in std::iter::once(poly.exterior()).chain(poly.interiors().iter()) {
        for line in ring.lines() {
            let x0 = line.start.x;
            let y0 = line.start.y;
            let x1 = line.end.x;
            let y1 = line.end.y;
            if x0 == x1 {
                continue;
            }
            if x0 > x1 {
                edges.push((x1, y1, x0, y0));
            } else {
                edges.push((x0, y0, x1, y1));
            }
        }
    }
    edges
}

/// Analytically exact vertical column integration of `(w_per_b, y_cg, fill_total, fill_sub_h)`
/// along each slice centreline `x = xm`.
#[allow(clippy::too_many_arguments)]
fn integrate_columns(
    regions: &[Region],
    region_mat: &[usize],
    gam: &[f64],
    gam_sat: &[f64],
    loading: &[bool],
    xm: &[f64],
    y_base: &[f64],
    y_top: &[f64],
    wt: Option<&[f64]>,
    mat_idx: &[usize],
) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
    let n = xm.len();
    let h: Vec<f64> = y_top
        .iter()
        .zip(y_base.iter())
        .map(|(&yt, &yb)| (yt - yb).max(0.0))
        .collect();
    let mut w_per_b = vec![0.0; n];
    let mut m_per_b = vec![0.0; n];
    let mut h_cov = vec![0.0; n];
    let mut fill_total = vec![0.0; n];
    let mut fill_sub_h = vec![0.0; n];

    if regions.len() == 1 {
        let mi = region_mat[0];
        let mut y_cg = vec![0.0; n];
        if let Some(wt_arr) = wt {
            for j in 0..n {
                // Not `clamp`: it panics where rounding puts the base just above the ground
                let yc = wt_arr[j].min(y_top[j]).max(y_base[j]);
                let h_sat = (yc - y_base[j]).max(0.0);
                let h_dry = (y_top[j] - yc).max(0.0);
                let w_sat = gam_sat[mi] * h_sat;
                let w_dry = gam[mi] * h_dry;
                let wb = w_sat + w_dry;
                let mb = w_sat * 0.5 * (y_base[j] + yc) + w_dry * 0.5 * (yc + y_top[j]);
                w_per_b[j] = wb;
                y_cg[j] = if wb > 0.0 {
                    mb / wb
                } else {
                    0.5 * (y_top[j] + y_base[j])
                };
                if loading[mi] {
                    fill_total[j] = wb;
                    fill_sub_h[j] = h_sat;
                }
            }
        } else {
            for j in 0..n {
                let wb = gam[mi] * h[j];
                w_per_b[j] = wb;
                y_cg[j] = 0.5 * (y_top[j] + y_base[j]);
                if loading[mi] {
                    fill_total[j] = wb;
                }
            }
        }
        return (w_per_b, y_cg, fill_total, fill_sub_h);
    }

    let mut y_hits = Vec::new();
    for (region, &mi) in regions.iter().zip(region_mat.iter()) {
        let edges = polygon_rings_edges(&region.polygon);
        if edges.is_empty() {
            continue;
        }
        for j in 0..n {
            let x = xm[j];
            y_hits.clear();
            for &(xa, ya, xb, yb) in &edges {
                if xa <= x && x < xb {
                    let dx = xb - xa;
                    y_hits.push(ya + (yb - ya) * (x - xa) / dx);
                }
            }
            if y_hits.len() < 2 {
                continue;
            }
            y_hits.sort_by(|a, b| a.total_cmp(b));
            for pair in y_hits.as_chunks::<2>().0 {
                let y_lo = pair[0];
                let y_hi = pair[1];
                if !y_lo.is_finite() || !y_hi.is_finite() {
                    continue;
                }
                let a = y_lo.max(y_base[j]);
                let c = y_hi.min(y_top[j]);
                let seg = (c - a).max(0.0);
                if seg <= 0.0 {
                    continue;
                }
                h_cov[j] += seg;
                if let Some(wt_arr) = wt {
                    let yc = wt_arr[j].clamp(a, c);
                    let h_sat = (yc - a).max(0.0);
                    let h_dry = (c - yc).max(0.0);
                    let ws = gam_sat[mi] * h_sat;
                    let wd = gam[mi] * h_dry;
                    let w_add = ws + wd;
                    w_per_b[j] += w_add;
                    m_per_b[j] += ws * 0.5 * (a + yc) + wd * 0.5 * (yc + c);
                    if loading[mi] {
                        fill_total[j] += w_add;
                        fill_sub_h[j] += h_sat;
                    }
                } else {
                    let ws = gam[mi] * seg;
                    w_per_b[j] += ws;
                    m_per_b[j] += ws * 0.5 * (a + c);
                    if loading[mi] {
                        fill_total[j] += ws;
                    }
                }
            }
        }
    }

    // Numeric edge-case fallback (e.g. slice mid-x on the extreme right model wall)
    for j in 0..n {
        let rem = h[j] - h_cov[j];
        if rem > 1e-6 * h[j].max(1.0) {
            let mi_m = mat_idx[j];
            let g_m = if let Some(wt_arr) = wt {
                if 0.5 * (y_base[j] + y_top[j]) < wt_arr[j] {
                    gam_sat[mi_m]
                } else {
                    gam[mi_m]
                }
            } else {
                gam[mi_m]
            };
            let w_add = g_m * rem;
            w_per_b[j] += w_add;
            m_per_b[j] += w_add * 0.5 * (y_base[j] + y_top[j]);
            if loading[mi_m] {
                fill_total[j] += w_add;
                if let Some(wt_arr) = wt {
                    let sub_m = (wt_arr[j].min(y_top[j]) - y_base[j]).max(0.0);
                    fill_sub_h[j] += sub_m.min(rem);
                }
            }
        }
    }

    let y_cg: Vec<f64> = (0..n)
        .map(|j| {
            if w_per_b[j] > 0.0 {
                m_per_b[j] / w_per_b[j]
            } else {
                0.5 * (y_top[j] + y_base[j])
            }
        })
        .collect();

    (w_per_b, y_cg, fill_total, fill_sub_h)
}

/// `x` coordinates where `surf` crosses any material region boundary inside `[x_exit, x_entry]`
///.
fn material_crossings(
    geom: &SlopeGeometry,
    surf: &dyn SlipSurface,
    x_exit: f64,
    x_entry: f64,
    n: usize,
) -> Vec<f64> {
    let surf_pts: Vec<Point2> = if let Some(pts) = surf.polyline_vertices() {
        let mut xs = Vec::with_capacity(pts.len() + 2);
        xs.push(x_exit);
        for p in pts {
            if p.x > x_exit && p.x < x_entry {
                xs.push(p.x);
            }
        }
        xs.push(x_entry);
        xs.into_iter().map(|x| Point2::new(x, surf.y(x))).collect()
    } else {
        surf.points(x_exit, x_entry, n)
    };

    let mut hits = Vec::new();
    for seg in surf_pts.windows(2) {
        let a0 = seg[0];
        let a1 = seg[1];
        if !a0.is_finite() || !a1.is_finite() {
            continue;
        }
        for region in &geom.regions {
            for ring in
                std::iter::once(region.polygon.exterior()).chain(region.polygon.interiors().iter())
            {
                for line in ring.lines() {
                    let b0 = Point2::new(line.start.x, line.start.y);
                    let b1 = Point2::new(line.end.x, line.end.y);
                    if let Some(p) = segment_intersection(a0, a1, b0, b1) {
                        hits.push(p.x);
                    }
                }
            }
        }
    }
    hits
}

/// Equal-width slice boundaries merged with geometric `extra` boundaries
///.
fn boundaries(x_exit: f64, x_entry: f64, n_slices: usize, extra: &[f64]) -> Vec<f64> {
    let tol = 1e-4 * (x_entry - x_exit);
    let mut fixed = Vec::with_capacity(extra.len() + 2);
    fixed.push(x_exit);
    fixed.push(x_entry);
    for &x in extra {
        if x.is_finite() && x > x_exit + 1e-6 && x < x_entry - 1e-6 {
            fixed.push(x);
        }
    }
    fixed.sort_by(|a, b| a.total_cmp(b));
    fixed.dedup();

    let mut filtered = Vec::with_capacity(fixed.len());
    filtered.push(fixed[0]);
    for i in 1..fixed.len() {
        if fixed[i] - fixed[i - 1] > tol {
            filtered.push(fixed[i]);
        }
    }
    if let Some(last) = filtered.last_mut() {
        *last = x_entry;
    }
    let fixed = filtered;

    let mut out = fixed.clone();
    let n_sl = n_slices.max(1);
    for i in 1..n_sl {
        let g = x_exit + (x_entry - x_exit) * (i as f64) / (n_sl as f64);
        let k = fixed
            .partition_point(|&fx| fx < g)
            .clamp(1, fixed.len() - 1);
        let near = (g - fixed[k - 1]).min(fixed[k] - g) <= tol;
        if !near {
            out.push(g);
        }
    }
    out.sort_by(|a, b| a.total_cmp(b));
    out
}

/// Discretize `surf` against `geom` and `materials` into a `SliceSet`
///.
pub fn make_slices(
    geom: &SlopeGeometry,
    surf: &dyn SlipSurface,
    materials: &IndexMap<String, EvaluatedMaterial>,
    opts: &SliceOptions,
) -> Result<SliceSet> {
    let ext = slip_extent(geom, surf, 400).ok_or_else(|| {
        LemError::Slicing(
            "slip surface does not define a sliding mass inside the model".to_string(),
        )
    })?;
    let ground_ends = Some((ext.x_exit, ext.x_entry));
    let mut x_exit = ext.x_exit;
    let mut x_entry = ext.x_entry;

    let crack_cut = if let Some(crack) = &opts.crack {
        let cut = crack.cut(geom, surf, x_exit, x_entry, opts.direction);
        if let Some((nx_exit, nx_entry, _, _)) = cut {
            x_exit = nx_exit;
            x_entry = nx_entry;
        }
        cut
    } else {
        None
    };

    if x_entry - x_exit < 1e-6 {
        return Err(LemError::Slicing("sliding mass too small".to_string()));
    }

    // 1. Slice boundaries
    let mut extra = Vec::new();
    extra.extend(geom.surface.iter().map(|p| p.x));
    extra.extend(material_crossings(geom, surf, x_exit, x_entry, 128));
    if let Some(pts) = surf.polyline_vertices() {
        extra.extend(pts.iter().map(|p| p.x));
    }
    if opts.pore == GroundwaterMethod::WaterTable {
        if let Some(wt) = &geom.water_table {
            extra.extend(wt.iter().map(|p| p.x));
            extra.extend(shoreline_crossings(geom));
        }
    }
    if let Some(loads) = &opts.loads {
        extra.extend(loads.extra_boundaries());
    }

    let xs = boundaries(x_exit, x_entry, opts.n_slices, &extra);
    let n = xs.len().saturating_sub(1);
    if n == 0 {
        return Err(LemError::Slicing("sliding mass too small".to_string()));
    }

    let xl: Vec<f64> = xs[..n].to_vec();
    let xr: Vec<f64> = xs[1..].to_vec();
    let xm: Vec<f64> = (0..n).map(|i| 0.5 * (xl[i] + xr[i])).collect();
    let b: Vec<f64> = (0..n).map(|i| xr[i] - xl[i]).collect();
    let y_base: Vec<f64> = xm.iter().map(|&x| surf.y(x)).collect();
    let y_top_bound: Vec<f64> = xs.iter().map(|&x| geom.ground_y(x)).collect();
    let y_top: Vec<f64> = xm.iter().map(|&x| geom.ground_y(x)).collect();

    let mut alpha = Vec::with_capacity(n);
    let mut l = Vec::with_capacity(n);
    for i in 0..n {
        let a = if let Some(sa) = surf.exact_sin_alpha(xm[i]) {
            sa.clamp(-1.0, 1.0).asin()
        } else {
            (surf.y(xr[i]) - surf.y(xl[i])).atan2(b[i])
        };
        let cos_a = a.cos();
        if cos_a <= 1e-6 || !cos_a.is_finite() {
            return Err(LemError::Slicing(
                "slip surface is vertical at slice base".to_string(),
            ));
        }
        alpha.push(a);
        l.push(b[i] / cos_a);
    }

    let mut h_max = f64::NEG_INFINITY;
    let mut h = Vec::with_capacity(n);
    for i in 0..n {
        let hi = y_top[i] - y_base[i];
        if hi < -1e-9 || !hi.is_finite() {
            return Err(LemError::Slicing(
                "slip surface rises above the ground surface inside the sliding mass".to_string(),
            ));
        }
        if hi > h_max {
            h_max = hi;
        }
        h.push(hi);
    }
    if opts.min_depth > 0.0 && h_max < opts.min_depth {
        return Err(LemError::Slicing(
            "sliding mass shallower than the minimum depth".to_string(),
        ));
    }

    // Degenerate-mass guard (model extent scaled)
    let mut x_min_all = geom.x_min();
    let mut x_max_all = geom.x_max();
    for &x in xl.iter().chain(xr.iter()) {
        x_min_all = x_min_all.min(x);
        x_max_all = x_max_all.max(x);
    }
    let extent = x_max_all - x_min_all;
    if extent > 0.0 && h_max < 1e-6_f64.max(1e-4 * extent) {
        return Err(LemError::Slicing(
            "degenerate sliding mass (surface hugs the ground)".to_string(),
        ));
    }

    // 2. Material lookup
    let mats_ref: Vec<&EvaluatedMaterial> = materials.values().collect();
    let mut region_mat = Vec::with_capacity(geom.regions.len());
    for r in &geom.regions {
        let Some(mi) = materials.get_index_of(&r.material) else {
            return Err(LemError::Slicing(format!(
                "region material not defined: '{}'",
                r.material
            )));
        };
        region_mat.push(mi);
    }
    let gam: Vec<f64> = mats_ref.iter().map(|m| m.spec.gamma).collect();
    let gam_sat: Vec<f64> = mats_ref.iter().map(|m| m.gamma_sat_eff).collect();
    let loading: Vec<bool> = mats_ref.iter().map(|m| m.spec.excess_load).collect();

    let eps = 1e-6 * 1.0_f64.max(x_entry - x_exit);
    let mut mat_idx = Vec::with_capacity(n);
    for i in 0..n {
        let sample_p = Point2::new(xm[i], y_base[i] + eps.min(0.5 * h[i].max(0.0)));
        let mut found = None;
        for (r, &mi) in geom.regions.iter().zip(region_mat.iter()) {
            if r.contains(sample_p) {
                found = Some(mi);
                break;
            }
        }
        if found.is_none() {
            for (r, &mi) in geom.regions.iter().zip(region_mat.iter()) {
                if r.covers(sample_p, 0.0) {
                    found = Some(mi);
                    break;
                }
            }
        }
        let Some(mi) = found else {
            return Err(LemError::Slicing(
                "slip surface goes below the model base or leaves the model".to_string(),
            ));
        };
        mat_idx.push(mi);
    }

    // 3. Column weights & centroids
    let wt: Option<Vec<f64>> =
        if opts.pore == GroundwaterMethod::WaterTable && geom.water_table.is_some() {
            Some(xm.iter().map(|&x| geom.water_y(x).unwrap_or(0.0)).collect())
        } else {
            None
        };

    let (w_per_b, y_cg, fill_total, fill_sub_h) = integrate_columns(
        &geom.regions,
        &region_mat,
        &gam,
        &gam_sat,
        &loading,
        &xm,
        &y_base,
        &y_top,
        wt.as_deref(),
        &mat_idx,
    );
    let w: Vec<f64> = (0..n).map(|i| b[i] * w_per_b[i]).collect();

    // 4. Ponded water active loads & base pore pressure
    let ponded =
        compute_ponded_water_loads(geom, &xs, &xl, &b, &y_top_bound, opts.gamma_w, wt.is_some());
    let (u, u_excess, sigma_v_eff) = compute_base_pore_pressures(
        &mats_ref,
        &mat_idx,
        &b,
        &y_base,
        &w,
        wt.as_deref(),
        &fill_total,
        &fill_sub_h,
        &ponded.vertical_pressure,
        opts.pore,
        opts.gamma_w,
        opts.ru,
    );

    let face_water: Vec<f64> = xs
        .iter()
        .zip(&y_top_bound)
        .map(|(&x, &yt)| {
            let Some(yw) = geom.water_y(x).filter(|_| wt.is_some()) else {
                return 0.0;
            };
            let h_bot = (yw - surf.y(x).min(yt)).max(0.0);
            let h_top = (yw - yt).max(0.0);
            0.5 * opts.gamma_w * (h_bot * h_bot - h_top * h_top)
        })
        .collect();

    // 5. Tension crack geometry & hydrostatic water thrust
    let mut crack_hit: Option<TensionCrackHit> = None;
    let mut crack_fx = 0.0;
    let mut crack_yp = 0.0;
    let mut crack_idx = 0usize;
    if let (Some((_, _, xc, right)), Some(tc)) = (crack_cut, &opts.crack) {
        let y_bot = surf.y(xc);
        let y_gr = geom.ground_y(xc);
        let z = (y_gr - y_bot).max(0.0);
        let hw = tc.water.clamp(0.0, 1.0) * z;
        let pw = 0.5 * tc.gamma_w * hw * hw;
        crack_hit = Some(TensionCrackHit {
            x: xc,
            y_bottom: y_bot,
            y_ground: y_gr,
            depth: z,
            hw,
            pw,
            uphill_right: right,
        });
        if pw > 0.0 {
            crack_idx = if right { n - 1 } else { 0 };
            crack_fx = (if right { -1.0 } else { 1.0 }) * pw;
            crack_yp = y_bot + hw / 3.0;
        }
    }

    // 6. Failure direction detection & validation
    let drive: f64 = (0..n).map(|i| w[i] * alpha[i].sin()).sum();
    let mut ext_drive: f64 = (0..n)
        .map(|i| (-ponded.qy[i]) * alpha[i].sin() - ponded.qx[i] * alpha[i].cos())
        .sum();
    if crack_fx != 0.0 {
        ext_drive += -crack_fx * alpha[crack_idx].cos();
    }
    if let Some(loads) = &opts.loads {
        for ln in &loads.line {
            if x_exit - 1e-9 <= ln.x && ln.x <= x_entry + 1e-9 {
                let (fx, fy) = ln.force();
                let a_ln = interp_linear(&xm, &alpha, ln.x);
                ext_drive += (-fy) * a_ln.sin() - fx * a_ln.cos();
            }
        }
        for dl in &loads.distributed {
            let lo_d = x_exit.max(dl.x1.min(dl.x2));
            let hi_d = x_entry.min(dl.x1.max(dl.x2));
            if hi_d - lo_d > 1e-12 {
                let dx_d = (hi_d - lo_d) / 8.0;
                for k in 0..8usize {
                    let xm_d = lo_d + (k as f64 + 0.5) * dx_d;
                    let q_d = dl.q_at(xm_d);
                    let fy_d = -q_d * dx_d;
                    let fx_d = if dl.orientation == LoadOrientation::Normal {
                        q_d * geom.ground_slope(xm_d, 1e-4) * dx_d
                    } else {
                        0.0
                    };
                    let a_d = interp_linear(&xm, &alpha, xm_d);
                    ext_drive += (-fy_d) * a_d.sin() - fx_d * a_d.cos();
                }
            }
        }
    }
    let seis_drive: f64 = (0..n).map(|i| opts.kh * w[i] * alpha[i].cos()).sum();

    let direction = match opts.direction {
        FailureDirection::RightToLeft => {
            if drive <= 0.0 && (drive + ext_drive + seis_drive) <= 0.0 {
                return Err(LemError::Slicing(
                    "surface opposes the specified failure direction".to_string(),
                ));
            }
            -1
        }
        FailureDirection::LeftToRight => {
            for a in &mut alpha {
                *a = -*a;
            }
            if -drive <= 0.0 && (-(drive + ext_drive) + seis_drive) <= 0.0 {
                return Err(LemError::Slicing(
                    "surface opposes the specified failure direction".to_string(),
                ));
            }
            1
        }
        FailureDirection::Auto => {
            let eff_drive = drive + ext_drive;
            if eff_drive < 0.0 {
                for a in &mut alpha {
                    *a = -*a;
                }
                1
            } else {
                -1
            }
        }
    };

    // 7. External loads, supports, facings, ponded water & crack thrust
    let (mut forces, support_forces) = match &opts.loads {
        Some(loads) if !loads.is_empty() => slice_forces(
            loads,
            geom,
            surf,
            &xl,
            &xr,
            x_exit,
            x_entry,
            direction,
            opts.pore,
            opts.gamma_w,
            opts.ru,
            Some(materials),
        ),
        _ => (SliceExternalForces::zeros(n), Vec::new()),
    };

    if ponded.has_any() {
        for i in 0..n {
            forces.qx_a[i] += ponded.qx[i];
            forces.qy_a[i] += ponded.qy[i];
            forces.m_a[i] += ponded.m0[i];
        }
    }

    if crack_fx != 0.0 {
        forces.qx_a[crack_idx] += crack_fx;
        forces.m_a[crack_idx] += -crack_yp * crack_fx;
    }

    let mats_owned: Vec<EvaluatedMaterial> = mats_ref.into_iter().cloned().collect();

    Ok(SliceSet {
        xl,
        xr,
        xm,
        b,
        y_base,
        y_top,
        y_top_bound,
        alpha,
        l,
        w,
        u,
        u_excess,
        face_water,
        pond_qx: ponded.qx,
        sigma_v_eff,
        mat_idx,
        materials: mats_owned,
        surface: surf.to_def(),
        x_exit,
        x_entry,
        ground_ends,
        direction,
        y_cg,
        kh: opts.kh,
        kv: opts.kv,
        qx_a: forces.qx_a,
        qy_a: forces.qy_a,
        m_a: forces.m_a,
        qx_p: forces.qx_p,
        qy_p: forces.qy_p,
        m_p: forces.m_p,
        support_forces,
        crack: crack_hit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_base_rounded_above_the_ground_does_not_panic() {
        let square = geo::Rect::new((0.0, 0.0), (2.0, 1.0)).to_polygon();
        let region = Region {
            polygon: square,
            material: "Soil".to_string(),
        };
        let (w, y_cg, ..) = integrate_columns(
            &[region],
            &[0],
            &[18.0],
            &[20.0],
            &[false],
            &[1.0],
            &[1.0 + 1e-10],
            &[1.0],
            Some(&[2.0]),
            &[0],
        );
        assert!(w[0].abs() < 1e-6);
        assert!(y_cg[0].is_finite());
    }
}
