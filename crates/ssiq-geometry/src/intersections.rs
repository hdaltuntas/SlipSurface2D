//! Geometric intersection queries: slip surface exit/entry extent, Brent's root finder,
//! shoreline crossings, material boundary crossings, and vertical column intervals
//! (`slipsurface.geometry.surfaces.slip_extent` and `slipsurface.lem.slicing`).

use serde::{Deserialize, Serialize};
use ssiq_core::{point_segment_distance, segment_intersection, Point2};

use crate::slope::SlopeGeometry;
use crate::surfaces::SlipSurface;

/// Default scan count for `slip_extent` (`slipsurface.geometry.surfaces.slip_extent` `n_scan = 400`).
pub const DEFAULT_SLIP_SCAN: usize = 400;

/// Exit (left) and entry (right) abscissae of a sliding mass on the ground profile.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SlipExtent {
    pub x_exit: f64,
    pub x_entry: f64,
}

impl SlipExtent {
    #[inline]
    pub const fn new(x_exit: f64, x_entry: f64) -> Self {
        Self { x_exit, x_entry }
    }

    #[inline]
    pub fn width(&self) -> f64 {
        self.x_entry - self.x_exit
    }
}

/// Dekker–Brent 1D root finder matching `scipy.optimize.brentq(f, a, b, xtol, rtol, maxiter)`.
///
/// Requires `f(a)` and `f(b)` to be finite and have opposite signs (or one equal to zero).
pub fn brentq<F>(
    mut f: F,
    a: f64,
    b: f64,
    xtol: f64,
    rtol: f64,
    max_iter: usize,
) -> Option<f64>
where
    F: FnMut(f64) -> f64,
{
    let mut xpre = a;
    let mut xcur = b;
    let mut fpre = f(xpre);
    let mut fcur = f(xcur);
    if !fpre.is_finite() || !fcur.is_finite() {
        return None;
    }
    if fpre == 0.0 {
        return Some(xpre);
    }
    if fcur == 0.0 {
        return Some(xcur);
    }
    if (fpre > 0.0) == (fcur > 0.0) {
        return None;
    }

    let mut xblk = 0.0_f64;
    let mut fblk = 0.0_f64;
    let mut spre = 0.0_f64;
    let mut scur = 0.0_f64;

    for _ in 0..max_iter {
        if fpre != 0.0 && fcur != 0.0 && ((fpre > 0.0) != (fcur > 0.0)) {
            xblk = xpre;
            fblk = fpre;
            spre = xcur - xpre;
            scur = xcur - xpre;
        }
        if fblk.abs() < fcur.abs() {
            xpre = xcur;
            xcur = xblk;
            xblk = xpre;

            fpre = fcur;
            fcur = fblk;
            fblk = fpre;
        }

        let delta = 0.5 * (xtol + rtol * xcur.abs());
        let sbis = 0.5 * (xblk - xcur);
        if fcur == 0.0 || sbis.abs() <= delta {
            return Some(xcur);
        }

        if spre.abs() > delta && fcur.abs() < fpre.abs() {
            let stry = if (xpre - xblk).abs() <= f64::EPSILON * xpre.abs().max(1.0) {
                // Secant step
                -fcur * (xcur - xpre) / (fcur - fpre)
            } else {
                // Inverse quadratic interpolation
                let dpre = (fpre - fcur) / (xpre - xcur);
                let dblk = (fblk - fcur) / (xblk - xcur);
                let denom = dblk * dpre * (fblk - fpre);
                if denom.abs() <= 1e-300 {
                    sbis
                } else {
                    -fcur * (fblk * dblk - fpre * dpre) / denom
                }
            };
            if 2.0 * stry.abs() < spre.abs().min(3.0 * sbis.abs() - delta) {
                spre = scur;
                scur = stry;
            } else {
                spre = sbis;
                scur = sbis;
            }
        } else {
            spre = sbis;
            scur = sbis;
        }

        xpre = xcur;
        fpre = fcur;
        if scur.abs() > delta {
            xcur += scur;
        } else {
            xcur += if sbis > 0.0 { delta } else { -delta };
        }
        fcur = f(xcur);
        if !fcur.is_finite() {
            return None;
        }
    }

    let tol = xtol + rtol * xcur.abs();
    if (xblk - xcur).abs() <= tol {
        Some(xcur)
    } else {
        None
    }
}

/// Locate the largest-area exit/entry interval `[x_exit, x_entry]` where `surf` cuts below `geom.surface`
/// (`slipsurface/geometry/surfaces.py::slip_extent`).
///
/// Returns `None` when the surface does not cut below the ground profile, or when the slipping mass
/// would run out through the left/right model boundary or reach a circle's vertical tangent inside soil.
pub fn slip_extent(
    geom: &SlopeGeometry,
    surf: &dyn SlipSurface,
    n_scan: usize,
) -> Option<SlipExtent> {
    let (a, b) = surf.x_range();
    let lo = a.max(geom.x_min());
    let hi = b.min(geom.x_max());
    if !lo.is_finite() || !hi.is_finite() || hi - lo <= 1e-9 || n_scan < 3 {
        return None;
    }

    let eps = 1e-9;
    let mut xs = Vec::with_capacity(n_scan);
    let mut f = Vec::with_capacity(n_scan);
    let mut any_inside = false;
    for i in 0..n_scan {
        let t = i as f64 / (n_scan - 1) as f64;
        let x = lo + t * (hi - lo);
        let diff = geom.ground_y(x) - surf.y(x);
        let val = if diff.is_finite() { diff } else { -1.0 };
        if val > eps {
            any_inside = true;
        }
        xs.push(x);
        f.push(val);
    }
    if !any_inside {
        return None;
    }

    // Find contiguous runs `[i0, i1]` where `f[i] > eps` and select the lobe with maximum area.
    let mut best: Option<(usize, usize)> = None;
    let mut best_area = 0.0_f64;
    let mut idx = 0usize;
    while idx < n_scan {
        if f[idx] > eps {
            let i0 = idx;
            while idx + 1 < n_scan && f[idx + 1] > eps {
                idx += 1;
            }
            let i1 = idx;
            let area = if i1 > i0 {
                let mut acc = 0.0;
                for k in i0..i1 {
                    acc += 0.5 * (f[k] + f[k + 1]) * (xs[k + 1] - xs[k]);
                }
                acc
            } else {
                0.0
            };
            if area > best_area {
                best_area = area;
                best = Some((i0, i1));
            }
        }
        idx += 1;
    }

    let (i0, i1) = best?;
    // Mass must cross the ground strictly inside `(lo, hi)`: touching `0` or `n_scan - 1`
    // indicates boundary runoff or reaching a circular vertical tangent `xc ± r` inside soil.
    if i0 == 0 || i1 == n_scan - 1 {
        return None;
    }

    let g = |x: f64| -> f64 {
        let d = geom.ground_y(x) - surf.y(x);
        (if d.is_finite() { d } else { -1.0 }) - eps
    };
    let rtol = 4.0 * f64::EPSILON;
    let xl = brentq(g, xs[i0 - 1], xs[i0], 2e-12, rtol, 100)?;
    let xr = brentq(g, xs[i1], xs[i1 + 1], 2e-12, rtol, 100)?;
    if xl.is_finite() && xr.is_finite() && xr > xl {
        Some(SlipExtent {
            x_exit: xl,
            x_entry: xr,
        })
    } else {
        None
    }
}

/// Convenience wrapper for `slip_extent` with the default 400-point scan.
#[inline]
pub fn slip_extent_default(geom: &SlopeGeometry, surf: &dyn SlipSurface) -> Option<SlipExtent> {
    slip_extent(geom, surf, DEFAULT_SLIP_SCAN)
}

/// Maximum vertical depth `ground_y(x) - surf.y(x)` across `[extent.x_exit, extent.x_entry]`.
pub fn max_slip_depth(
    geom: &SlopeGeometry,
    surf: &dyn SlipSurface,
    extent: SlipExtent,
    n_samples: usize,
) -> f64 {
    let count = n_samples.max(3);
    let mut max_h = 0.0_f64;
    for i in 0..count {
        let t = i as f64 / (count - 1) as f64;
        let x = extent.x_exit + t * (extent.x_entry - extent.x_exit);
        let h = geom.ground_y(x) - surf.y(x);
        if h.is_finite() && h > max_h {
            max_h = h;
        }
    }
    for p in &geom.surface {
        if p.x > extent.x_exit && p.x < extent.x_entry {
            let h = geom.ground_y(p.x) - surf.y(p.x);
            if h.is_finite() && h > max_h {
                max_h = h;
            }
        }
    }
    if let Some(verts) = surf.polyline_vertices() {
        for p in verts {
            if p.x > extent.x_exit && p.x < extent.x_entry {
                let h = geom.ground_y(p.x) - surf.y(p.x);
                if h.is_finite() && h > max_h {
                    max_h = h;
                }
            }
        }
    }
    max_h
}

/// Minimum physically admissible slip depth combining user `min_depth` and the scale-invariant
/// degenerate-mass guard `max(1e-6, 1e-4 * model_x_span)` (`slipsurface.lem.slicing.make_slices`).
pub fn min_valid_slip_depth(geom: &SlopeGeometry, min_depth: f64) -> f64 {
    let span = (geom.x_max() - geom.x_min()).max(0.0);
    let guard = if span > 0.0 {
        1e-6_f64.max(1e-4 * span)
    } else {
        0.0
    };
    min_depth.max(guard)
}

/// True when a sliding mass of maximum thickness `max_depth` is a degenerate ground-hugging artifact
/// (e.g. a circle nearly tangent to a flat berm).
#[inline]
pub fn is_degenerate_mass(geom: &SlopeGeometry, max_depth: f64) -> bool {
    let span = (geom.x_max() - geom.x_min()).max(0.0);
    span > 0.0 && max_depth < 1e-6_f64.max(1e-4 * span)
}

/// `slip_extent` combined with the minimum-depth and degenerate-mass guards.
pub fn valid_slip_extent(
    geom: &SlopeGeometry,
    surf: &dyn SlipSurface,
    n_scan: usize,
    min_depth: f64,
) -> Option<SlipExtent> {
    let ext = slip_extent(geom, surf, n_scan)?;
    if ext.width() < 1e-6 {
        return None;
    }
    let depth = max_slip_depth(geom, surf, ext, n_scan.max(64));
    if depth < min_valid_slip_depth(geom, min_depth) {
        return None;
    }
    Some(ext)
}

/// Exact `x` abscissae where the piecewise-linear water table crosses the ground surface
/// (`slipsurface.lem.slicing._shoreline_crossings`).
pub fn shoreline_crossings(geom: &SlopeGeometry) -> Vec<f64> {
    let Some(wt) = &geom.water_table else {
        return Vec::new();
    };
    let mut vx: Vec<f64> = geom
        .surface
        .iter()
        .chain(wt.iter())
        .map(|p| p.x)
        .collect();
    vx.sort_by(|a, b| a.total_cmp(b));
    vx.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);
    if vx.len() < 2 {
        return Vec::new();
    }

    let mut out = Vec::new();
    for w in vx.windows(2) {
        let (x0, x1) = (w[0], w[1]);
        let d0 = geom.water_y(x0).unwrap_or(0.0) - geom.ground_y(x0);
        let d1 = geom.water_y(x1).unwrap_or(0.0) - geom.ground_y(x1);
        if d0 * d1 < 0.0 {
            out.push(x0 - d0 * (x1 - x0) / (d1 - d0));
        }
    }
    out
}

/// All intersection points between a `polyline` and a line segment `ab`.
pub fn polyline_segment_intersections(polyline: &[Point2], a: Point2, b: Point2) -> Vec<Point2> {
    let mut hits = Vec::new();
    let ab = b - a;
    let ab_len = ab.length();
    if ab_len <= 1e-15 || polyline.len() < 2 {
        return hits;
    }

    for seg in polyline.windows(2) {
        let (c, d) = (seg[0], seg[1]);
        if let Some(p) = segment_intersection(a, b, c, d) {
            hits.push(p);
            continue;
        }
        // Collinear overlap check: capture endpoints of any shared collinear span.
        let cd_len = c.distance_to(d);
        if cd_len <= 1e-15 {
            continue;
        }
        if ab.cross(d - c).abs() <= 1e-11 * ab_len * cd_len {
            for pt in [c, d] {
                if point_segment_distance(pt, a, b).0 <= 1e-10 {
                    hits.push(pt);
                }
            }
            for pt in [a, b] {
                if point_segment_distance(pt, c, d).0 <= 1e-10 {
                    hits.push(pt);
                }
            }
        }
    }

    hits.sort_by(|p, q| p.x.total_cmp(&q.x).then_with(|| p.y.total_cmp(&q.y)));
    hits.dedup_by(|p, q| p.distance_to(*q) <= 1e-10);
    hits
}

/// Abscissae `x` where `surf` crosses any region polygon boundary over `[x_exit, x_entry]`
/// (`slipsurface.lem.slicing._material_crossings`, default `n_samples = 128`).
pub fn material_boundary_crossings(
    geom: &SlopeGeometry,
    surf: &dyn SlipSurface,
    x_exit: f64,
    x_entry: f64,
    n_samples: usize,
) -> Vec<f64> {
    let surf_pts: Vec<Point2> = if let Some(verts) = surf.polyline_vertices() {
        let mut xs = Vec::with_capacity(verts.len() + 2);
        xs.push(x_exit);
        for v in verts {
            if v.x > x_exit && v.x < x_entry {
                xs.push(v.x);
            }
        }
        xs.push(x_entry);
        xs.into_iter().map(|x| Point2::new(x, surf.y(x))).collect()
    } else {
        surf.points(x_exit, x_entry, n_samples.max(2))
    };

    let mut xs = Vec::new();
    for region in &geom.regions {
        for ring in
            std::iter::once(region.polygon.exterior()).chain(region.polygon.interiors().iter())
        {
            for line in ring.lines() {
                let a = Point2::new(line.start.x, line.start.y);
                let b = Point2::new(line.end.x, line.end.y);
                for hit in polyline_segment_intersections(&surf_pts, a, b) {
                    xs.push(hit.x);
                }
            }
        }
    }
    xs.sort_by(|a, b| a.total_cmp(b));
    xs.dedup_by(|a, b| (*a - *b).abs() <= 1e-10);
    xs
}

/// Analytically exact vertical intervals `(y_lo, y_hi)` where the vertical line `X = x` lies inside
/// `poly` (respecting interior holes via the half-open `xa <= x < xb` edge-crossing rule from
/// `slipsurface.lem.slicing._polygon_rings_edges`).
pub fn vertical_column_intervals(poly: &geo::Polygon<f64>, x: f64) -> Vec<(f64, f64)> {
    let mut y_hits = Vec::new();
    for ring in std::iter::once(poly.exterior()).chain(poly.interiors().iter()) {
        for line in ring.lines() {
            let (x0, y0) = (line.start.x, line.start.y);
            let (x1, y1) = (line.end.x, line.end.y);
            if x0 == x1 {
                continue;
            }
            let (xa, ya, xb, yb) = if x0 < x1 {
                (x0, y0, x1, y1)
            } else {
                (x1, y1, x0, y0)
            };
            if xa <= x && x < xb {
                let y = ya + (yb - ya) * (x - xa) / (xb - xa);
                y_hits.push(y);
            }
        }
    }
    y_hits.sort_by(|a, b| a.total_cmp(b));
    let (pairs, _) = y_hits.as_chunks::<2>();
    let mut intervals = Vec::with_capacity(pairs.len());
    for &[y0, y1] in pairs {
        if y1 > y0 {
            intervals.push((y0, y1));
        }
    }
    intervals
}
