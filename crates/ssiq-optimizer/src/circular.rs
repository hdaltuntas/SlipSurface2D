//! Chord-angle circular slip surface parameterization (`slipsurface.optimizer.search.circle_from_chord`).

use ssiq_geometry::{CircularSurface, GeometryError, SlopeGeometry};

/// Construct a `CircularSurface` cutting the ground profile at `x1` and `x2` with half-central-angle `theta` [rad].
pub fn circle_from_chord(
    geom: &SlopeGeometry,
    mut x1: f64,
    mut x2: f64,
    theta: f64,
) -> std::result::Result<CircularSurface, GeometryError> {
    if x2 < x1 {
        std::mem::swap(&mut x1, &mut x2);
    }
    let y1 = geom.ground_y(x1);
    let y2 = geom.ground_y(x2);
    let dx = x2 - x1;
    let dy = y2 - y1;
    let half = 0.5 * dx.hypot(dy);
    if half < 1e-9 {
        return Err(GeometryError::InvalidGeometry("degenerate chord".to_string()));
    }
    let nx = -dy / (2.0 * half);
    let ny = dx / (2.0 * half);
    let th = theta.clamp(1e-3, std::f64::consts::FRAC_PI_2);
    let offset = half / th.tan();
    let xc = 0.5 * (x1 + x2) + nx * offset;
    let yc = 0.5 * (y1 + y2) + ny * offset;
    let r = half / th.sin();
    CircularSurface::new(xc, yc, r)
}
