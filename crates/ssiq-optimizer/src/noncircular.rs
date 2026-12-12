//! Non-circular polyline & B-spline parameterization, lower convex hull projection,
//! composite weak-seam boundary wedges, and Slide2-style vertex insertion polish
//! (`slipsurface.optimizer.search`).

use ssiq_core::Point2;
use ssiq_geometry::{GeometryError, PolylineSurface, SlipSurface, SlopeGeometry, SplineSurface};

use crate::nelder_mead::{nelder_mead, NelderMeadConfig};
use crate::{Result, SearchSettings, SearchStage, SearchSurfaceKind, PENALTY};

/// Lower convex hull ordinates evaluated at `xs` (`slipsurface.optimizer.search._lower_hull`).
pub fn lower_convex_hull(xs: &[f64], ys: &[f64]) -> Vec<f64> {
    assert_eq!(xs.len(), ys.len());
    if xs.len() <= 2 {
        return ys.to_vec();
    }
    let mut hull: Vec<usize> = Vec::with_capacity(xs.len());
    for i in 0..xs.len() {
        while hull.len() >= 2 {
            let a = hull[hull.len() - 2];
            let b = hull[hull.len() - 1];
            let cross = (xs[b] - xs[a]) * (ys[i] - ys[a]) - (ys[b] - ys[a]) * (xs[i] - xs[a]);
            if cross <= 0.0 {
                hull.pop();
            } else {
                break;
            }
        }
        hull.push(i);
    }
    let hx: Vec<f64> = hull.iter().map(|&k| xs[k]).collect();
    let hy: Vec<f64> = hull.iter().map(|&k| ys[k]).collect();
    xs.iter()
        .map(|&x| ssiq_core::interp_linear(&hx, &hy, x))
        .collect()
}

/// Vertex x-coordinates (endpoints included) for a spline (Greville abscissae) or polyline (equally spaced).
pub fn vertex_x(x1: f64, x2: f64, n_inner: usize, kind: SearchSurfaceKind) -> Vec<f64> {
    let n = n_inner + 2;
    if kind == SearchSurfaceKind::Polyline {
        (0..n)
            .map(|i| x1 + (x2 - x1) * (i as f64) / ((n - 1) as f64))
            .collect()
    } else if let Ok(sp) = SplineSurface::cubic(x1, x2, vec![0.0; n]) {
        sp.control_points().into_iter().map(|p| p.x).collect()
    } else {
        (0..n)
            .map(|i| x1 + (x2 - x1) * (i as f64) / ((n - 1) as f64))
            .collect()
    }
}

/// Construct a `PolylineSurface` from endpoint abscissae `(x1, x2)` and interior depths in `[0, 1]`.
pub fn polyline_from_params(
    geom: &SlopeGeometry,
    mut x1: f64,
    mut x2: f64,
    depths: &[f64],
    convex_only: bool,
) -> std::result::Result<PolylineSurface, GeometryError> {
    if x2 < x1 {
        std::mem::swap(&mut x1, &mut x2);
    }
    if x2 - x1 < 1e-6 {
        return Err(GeometryError::InvalidGeometry(
            "degenerate polyline".to_string(),
        ));
    }
    let gx = vertex_x(x1, x2, depths.len(), SearchSurfaceKind::Polyline);
    let y1 = geom.ground_y(x1);
    let y2 = geom.ground_y(x2);
    let ybot = geom.bounds().min_y;
    let span = x2 - x1;

    let mut y = Vec::with_capacity(gx.len());
    for (i, &x) in gx.iter().enumerate() {
        let chord = y1 + (y2 - y1) * (x - x1) / span;
        if i == 0 || i + 1 == gx.len() {
            y.push(chord);
        } else {
            let d = depths[i - 1].clamp(0.0, 1.0);
            let room = ((chord - ybot).min(0.6 * span) * 0.98).max(0.0);
            y.push(chord - d * room);
        }
    }
    if convex_only {
        y = lower_convex_hull(&gx, &y);
    }
    let pts = gx
        .into_iter()
        .zip(y)
        .map(|(x, yy)| Point2::new(x, yy))
        .collect();
    PolylineSurface::new(pts)
}

/// Construct a clamped cubic `SplineSurface` from `(x1, x2)` and interior depths in `[0, 1]`.
pub fn spline_from_params(
    geom: &SlopeGeometry,
    mut x1: f64,
    mut x2: f64,
    depths: &[f64],
    convex_only: bool,
) -> std::result::Result<SplineSurface, GeometryError> {
    if x2 < x1 {
        std::mem::swap(&mut x1, &mut x2);
    }
    if x2 - x1 < 1e-6 {
        return Err(GeometryError::InvalidGeometry(
            "degenerate spline".to_string(),
        ));
    }
    let gx = vertex_x(x1, x2, depths.len(), SearchSurfaceKind::Spline);
    let y1 = geom.ground_y(x1);
    let y2 = geom.ground_y(x2);
    let ybot = geom.bounds().min_y;
    let span = x2 - x1;

    let mut y = Vec::with_capacity(gx.len());
    for (i, &x) in gx.iter().enumerate() {
        let chord = y1 + (y2 - y1) * (x - x1) / span;
        if i == 0 || i + 1 == gx.len() {
            y.push(chord);
        } else {
            let d = depths[i - 1].clamp(0.0, 1.0);
            let room = ((chord - ybot).min(0.6 * span) * 0.98).max(0.0);
            y.push(chord - d * room);
        }
    }
    if convex_only {
        y = lower_convex_hull(&gx, &y);
    }
    SplineSurface::cubic(x1, x2, y)
}

/// Inverse of `spline_from_params` / `polyline_from_params`: parameter vector `[x1, x2, d_0, ...]`
/// that approximates `surf` (used to seed non-circular DE with the critical circle or boundary wedges).
pub fn spline_params_from_surface(
    geom: &SlopeGeometry,
    surf: &dyn SlipSurface,
    x1: f64,
    x2: f64,
    n_ctrl: usize,
    kind: SearchSurfaceKind,
) -> Vec<f64> {
    let gx = vertex_x(x1, x2, n_ctrl, kind);
    let y1 = geom.ground_y(x1);
    let y2 = geom.ground_y(x2);
    let ybot = geom.bounds().min_y;
    let span = (x2 - x1).max(1e-9);

    let mut out = Vec::with_capacity(n_ctrl + 2);
    out.push(x1);
    out.push(x2);
    for &x in &gx[1..gx.len() - 1] {
        let chord = y1 + (y2 - y1) * (x - x1) / span;
        let room = (chord - ybot).min(0.6 * span) * 0.98;
        let sy = surf.y(x);
        let d = if room > 1e-9 && sy.is_finite() {
            ((chord - sy) / room).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(d);
    }
    out
}

/// Resolve an optional end range `(lo, hi)` clamped to `[geom.x_min(), geom.x_max()]`.
pub(crate) fn clamp_range(range: Option<(f64, f64)>, geom: &SlopeGeometry) -> Result<(f64, f64)> {
    let xmin = geom.x_min();
    let xmax = geom.x_max();
    match range {
        None => Ok((xmin, xmax)),
        Some((r0, r1)) => {
            let (mut a, mut b) = if r0 <= r1 { (r0, r1) } else { (r1, r0) };
            a = a.max(xmin);
            b = b.min(xmax);
            if b - a < 1e-6 {
                return Err(crate::OptimizerError::NoAdmissibleSurface(
                    "The end range is not inside the model limits.".to_string(),
                ));
            }
            Ok((a, b))
        }
    }
}

/// Composite active-sliding-passive 4-vertex wedge candidates along interior material boundaries
/// (mirror-invariant; `slipsurface.optimizer.search._boundary_wedges`).
pub fn boundary_wedges(geom: &SlopeGeometry, st: &SearchSettings) -> Vec<PolylineSurface> {
    if geom.regions.len() <= 1 {
        return Vec::new();
    }
    let l_rng = match clamp_range(st.left_range, geom) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let r_rng = match clamp_range(st.right_range, geom) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let ybot = geom.bounds().min_y;

    let mut segs: Vec<(Point2, Point2)> = Vec::new();
    for reg in &geom.regions {
        for line in reg.polygon.exterior().lines() {
            let a = Point2::new(line.start.x, line.start.y);
            let b = Point2::new(line.end.x, line.end.y);
            if (b.x - a.x).abs() < 1.0 {
                continue;
            }
            let (p1, p2) = if a.x < b.x { (a, b) } else { (b, a) };
            let xm = 0.5 * (p1.x + p2.x);
            let ym = 0.5 * (p1.y + p2.y);
            if ym > ybot + 1e-2 && ym < geom.ground_y(xm) - 1e-2 {
                let dup = segs.iter().any(|(q1, q2)| {
                    (p1.x - q1.x).abs() <= 1e-2
                        && (p1.y - q1.y).abs() <= 1e-2
                        && (p2.x - q2.x).abs() <= 1e-2
                        && (p2.y - q2.y).abs() <= 1e-2
                });
                if !dup {
                    segs.push((p1, p2));
                }
            }
        }
    }
    if segs.is_empty() {
        return Vec::new();
    }

    let gs = &geom.surface;
    let mut inc = Vec::new();
    for i in 0..gs.len().saturating_sub(1) {
        let dx = gs[i + 1].x - gs[i].x;
        let dy = gs[i + 1].y - gs[i].y;
        if dy.abs() > 0.05 * dx.abs().max(1e-6) {
            inc.push(i);
        }
    }
    if inc.is_empty() {
        return Vec::new();
    }
    let x_face_lo = gs[inc[0]].x;
    let x_face_hi = gs[*inc.last().unwrap() + 1].x;
    let mirror = geom.ground_y(x_face_hi) < geom.ground_y(x_face_lo);
    let m_sum = geom.x_min() + geom.x_max();

    let (segs_f, x_lo_f, x_hi_f, lf, rf) = if mirror {
        let sf = segs
            .iter()
            .map(|&(p1, p2)| {
                (
                    Point2::new(m_sum - p2.x, p2.y),
                    Point2::new(m_sum - p1.x, p1.y),
                )
            })
            .collect::<Vec<_>>();
        (
            sf,
            m_sum - x_face_hi,
            m_sum - x_face_lo,
            (m_sum - r_rng.1, m_sum - r_rng.0),
            (m_sum - l_rng.1, m_sum - l_rng.0),
        )
    } else {
        (segs, x_face_lo, x_face_hi, l_rng, r_rng)
    };

    let gy = |x: f64| -> f64 {
        if mirror {
            geom.ground_y(m_sum - x)
        } else {
            geom.ground_y(x)
        }
    };

    let mut wedges = Vec::new();
    for (p1, p2) in segs_f {
        let slope = (p2.y - p1.y) / (p2.x - p1.x);
        let y_seg = |x: f64| p1.y + slope * (x - p1.x) + 2e-3;

        let mut h_toe = gy(x_lo_f) - y_seg(x_lo_f);
        let mut x_toe_ref = x_lo_f;
        if h_toe < 0.0 {
            let mut found = false;
            for i in 0..80 {
                let x = x_lo_f + (x_hi_f - x_lo_f) * (i as f64) / 79.0;
                let diff = gy(x) - y_seg(x);
                if diff > 0.2 {
                    x_toe_ref = x;
                    h_toe = diff;
                    found = true;
                    break;
                }
            }
            if !found {
                continue;
            }
        }

        let ht = h_toe.max(0.5);
        let toe_pairs = [
            ((x_toe_ref - 1.5 * ht).clamp(lf.0, lf.1), x_toe_ref + 0.5 * ht),
            (x_toe_ref.clamp(lf.0, lf.1), x_toe_ref + 1.2 * ht),
        ];
        let mut xb2_list: Vec<f64> = [0.7, 0.85, 1.0]
            .iter()
            .map(|&frac| x_lo_f + frac * (x_hi_f - x_lo_f))
            .collect();
        let x_back = p2.x.min(rf.1);
        if x_back > x_hi_f + 1.0 {
            for &bfrac in &[0.25, 0.5, 0.75] {
                xb2_list.push(x_hi_f + bfrac * (x_back - x_hi_f));
            }
        }

        for (x1, x_b1) in toe_pairs {
            if x_b1 < p1.x || x_b1 > p2.x {
                continue;
            }
            let yb1 = y_seg(x_b1);
            for &x_b2 in &xb2_list {
                if x_b2 <= x_b1 + 1.0 || x_b2 > p2.x {
                    continue;
                }
                let yb2 = y_seg(x_b2);
                let h_kink = gy(x_b2) - yb2;
                if h_kink <= 0.2 {
                    continue;
                }
                for &s_inv in &[0.65, 0.9] {
                    let x2 = (x_b2 + s_inv * h_kink).clamp(rf.0, rf.1);
                    if x2 > x_b2 + 0.5 && x1 < x_b1 - 0.5 && x2 - x1 > st.min_chord {
                        let mut pts = if mirror {
                            let x1_w = m_sum - x2;
                            let x2_w = m_sum - x1;
                            vec![
                                Point2::new(x1_w, geom.ground_y(x1_w)),
                                Point2::new(m_sum - x_b2, yb2),
                                Point2::new(m_sum - x_b1, yb1),
                                Point2::new(x2_w, geom.ground_y(x2_w)),
                            ]
                        } else {
                            vec![
                                Point2::new(x1, geom.ground_y(x1)),
                                Point2::new(x_b1, yb1),
                                Point2::new(x_b2, yb2),
                                Point2::new(x2, geom.ground_y(x2)),
                            ]
                        };
                        if st.convex_only {
                            let xs: Vec<f64> = pts.iter().map(|p| p.x).collect();
                            let ys: Vec<f64> = pts.iter().map(|p| p.y).collect();
                            let hy = lower_convex_hull(&xs, &ys);
                            for (p, yy) in pts.iter_mut().zip(hy) {
                                p.y = yy;
                            }
                        }
                        if let Ok(poly) = PolylineSurface::new(pts) {
                            wedges.push(poly);
                        }
                    }
                }
            }
        }
    }
    wedges
}

/// Parameterized boundary-wedge seeds clamped to `[lo, hi]` (`slipsurface.optimizer.search._boundary_seeds`).
pub fn boundary_seeds(
    geom: &SlopeGeometry,
    st: &SearchSettings,
    bounds: &[(f64, f64)],
) -> Vec<Vec<f64>> {
    boundary_wedges(geom, st)
        .into_iter()
        .map(|sf| {
            let x1_w = sf.pts.first().unwrap().x;
            let x2_w = sf.pts.last().unwrap().x;
            let mut q = spline_params_from_surface(geom, &sf, x1_w, x2_w, st.n_ctrl, st.surface_kind);
            for (v, &(lo, hi)) in q.iter_mut().zip(bounds.iter()) {
                *v = v.clamp(lo, hi);
            }
            q
        })
        .collect()
}

/// Build an initial Nelder-Mead simplex respecting local vertex spacing, domain limits,
/// and `min_chord` (`slipsurface.optimizer.search._polyline_simplex`).
pub fn polyline_simplex(
    geom: &SlopeGeometry,
    pts: &[Point2],
    q0: &[f64],
    min_chord: f64,
) -> Vec<Vec<f64>> {
    let n = pts.len().saturating_sub(2);
    let xs: Vec<f64> = pts.iter().map(|p| p.x).collect();
    let ys: Vec<f64> = pts.iter().map(|p| p.y).collect();
    let dx: Vec<f64> = xs.windows(2).map(|w| w[1] - w[0]).collect();

    let span_x = 0.02 * (geom.x_max() - geom.x_min());
    let span_y = span_x.min(0.25 * (geom.bounds().max_y - geom.bounds().min_y).max(1.0));

    let room_left = (xs[0] - geom.x_min()).max(0.0);
    let room_right = (0.4 * dx[0]).min(((xs[xs.len() - 1] - xs[0]) - min_chord).max(0.0));
    let step_l = span_x.min(0.4 * room_left);
    let step_r = span_x.min(room_right);
    let step0 = if step_l >= step_r && step_l > 1e-6 {
        -step_l
    } else if step_r > 1e-6 {
        step_r
    } else {
        1e-4
    };

    let room_right_end = (geom.x_max() - xs[xs.len() - 1]).max(0.0);
    let room_left_end = (0.4 * dx[dx.len() - 1]).min(((xs[xs.len() - 1] - xs[0]) - min_chord).max(0.0));
    let step_r2 = span_x.min(0.4 * room_right_end);
    let step_l2 = span_x.min(room_left_end);
    let step1 = if step_r2 >= step_l2 && step_r2 > 1e-6 {
        step_r2
    } else if step_l2 > 1e-6 {
        -step_l2
    } else {
        1e-4
    };

    let slopes: Vec<f64> = (0..dx.len())
        .map(|i| (ys[i + 1] - ys[i]) / dx[i].max(1e-9))
        .collect();
    let ybot = geom.bounds().min_y;

    let mut simplex = vec![q0.to_vec(); q0.len() + 1];
    simplex[1][0] += step0;
    simplex[2][1] += step1;

    for k in 0..n {
        let gap_l = 0.4 * dx[k];
        let gap_r = 0.4 * dx[k + 1];
        let (dx_step, seg_slope) = if gap_r >= gap_l {
            (span_x.min(gap_r), slopes[k + 1])
        } else {
            (-span_x.min(gap_l), slopes[k])
        };
        simplex[3 + k][2 + k] += dx_step;
        let x_new = xs[k + 1] + dx_step;
        let y_cand = ys[k + 1] + seg_slope * dx_step;
        let yg_new = geom.ground_y(x_new);
        if y_cand > ybot + 1e-4 && y_cand < yg_new - 1e-4 {
            simplex[3 + k][2 + n + k] = y_cand;
        }
    }

    for k in 0..n {
        let yk = ys[k + 1];
        let yg = geom.ground_y(xs[k + 1]);
        let down = yk - ybot;
        let up = (yg - yk).max(0.0);
        let dy_cap = span_y.min(0.35);
        let dy_step = if up >= dy_cap.min(0.4 * down) && up > 1e-5 {
            dy_cap.min(0.4 * up)
        } else if down > 1e-5 {
            -dy_cap.min(0.4 * down)
        } else {
            1e-4
        };
        simplex[3 + n + k][2 + n + k] += dy_step;
    }

    simplex
}

/// Slide2-style free-vertex Nelder-Mead polish followed by midpoint vertex insertion and a
/// second polish pass (`slipsurface.optimizer.search._optimize_polyline`).
pub fn optimize_polyline<E>(
    geom: &SlopeGeometry,
    surf: &PolylineSurface,
    f_best: f64,
    evaluate_surface: &mut E,
    st: &SearchSettings,
    min_chord: f64,
) -> Result<(PolylineSurface, f64)>
where
    E: FnMut(&dyn SlipSurface, SearchStage) -> Result<f64>,
{
    let chord_min = if min_chord > 0.0 {
        min_chord
    } else {
        st.min_chord.max(0.02 * (geom.x_max() - geom.x_min()))
    };

    let unpack = |q: &[f64], n: usize| -> Option<PolylineSurface> {
        let (x1, x2) = if q[0] <= q[1] {
            (q[0], q[1])
        } else {
            (q[1], q[0])
        };
        if x2 - x1 < chord_min || x1 < geom.x_min() || x2 > geom.x_max() {
            return None;
        }
        let mut x = Vec::with_capacity(n + 2);
        x.push(x1);
        x.extend_from_slice(&q[2..2 + n]);
        x.push(x2);
        if x.windows(2).any(|w| w[1] - w[0] <= 1e-6) {
            return None;
        }
        let mut y = Vec::with_capacity(n + 2);
        y.push(geom.ground_y(x1));
        y.extend_from_slice(&q[2 + n..]);
        y.push(geom.ground_y(x2));
        if y[1..n + 1].iter().any(|&yi| yi < geom.bounds().min_y) {
            return None;
        }
        if st.convex_only {
            y = lower_convex_hull(&x, &y);
        }
        let pts = x
            .into_iter()
            .zip(y)
            .map(|(xx, yy)| Point2::new(xx, yy))
            .collect();
        PolylineSurface::new(pts).ok()
    };

    let mut run_nm = |pts: &[Point2],
                      f0: f64,
                      maxiter: usize,
                      stage: SearchStage|
     -> Result<Option<(PolylineSurface, f64)>> {
        let n = pts.len().saturating_sub(2);
        if n == 0 {
            return Ok(None);
        }
        let mut q0 = Vec::with_capacity(2 + 2 * n);
        q0.push(pts[0].x);
        q0.push(pts[pts.len() - 1].x);
        for p in &pts[1..pts.len() - 1] {
            q0.push(p.x);
        }
        for p in &pts[1..pts.len() - 1] {
            q0.push(p.y);
        }
        let simplex = polyline_simplex(geom, pts, &q0, chord_min);
        let nm = nelder_mead(
            |q| match unpack(q, n) {
                Some(poly) => evaluate_surface(&poly, stage),
                None => Ok(PENALTY),
            },
            &q0,
            NelderMeadConfig {
                xatol: 1e-3,
                fatol: 1e-5,
                maxiter,
            },
            Some(simplex),
        )?;
        if nm.fun < f0 {
            if let Some(poly) = unpack(&nm.x, n) {
                return Ok(Some((poly, nm.fun)));
            }
        }
        Ok(None)
    };

    let mut best = surf.clone();
    let mut fb = f_best;
    if let Some((new_s, new_f)) =
        run_nm(&best.pts, fb, 300 + 60 * best.pts.len(), SearchStage::Vertices)?
    {
        best = new_s;
        fb = new_f;
    }

    // Refine: insert a vertex at the midpoint of every segment
    let mut dense = Vec::with_capacity(best.pts.len() * 2 - 1);
    for i in 0..best.pts.len() {
        dense.push(best.pts[i]);
        if i + 1 < best.pts.len() {
            dense.push(Point2::new(
                0.5 * (best.pts[i].x + best.pts[i + 1].x),
                0.5 * (best.pts[i].y + best.pts[i + 1].y),
            ));
        }
    }
    if let Some((new_s, new_f)) = run_nm(&dense, fb, 300 + 60 * dense.len(), SearchStage::Refine)? {
        best = new_s;
        fb = new_f;
    }

    Ok((best, fb))
}
