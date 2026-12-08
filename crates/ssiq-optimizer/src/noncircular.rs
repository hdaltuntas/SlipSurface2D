//! Non-circular polyline & B-spline parameterization, lower convex hull projection,
//! composite weak-seam boundary wedges, and Slide2-style vertex insertion polish
//! (`slipsurface.optimizer.search`).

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
