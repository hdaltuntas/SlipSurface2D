//! Slip surface geometric representations (`CircularSurface`, `PolylineSurface`, `SplineSurface`).

use ssiq_core::{interp_polyline_y, is_strictly_increasing_x, Point2, SlipSurfaceDef};

use crate::{GeometryError, Result};

/// Common interface for any 2D slip surface (`slipsurface.geometry.surfaces.SlipSurface`).
pub trait SlipSurface: Send + Sync {
    /// Lower surface elevation at `x`, or `f64::NAN` outside `x_range()`.
    fn y(&self, x: f64) -> f64;

    /// Horizontal domain `(x_lo, x_hi)` over which `y(x)` is defined.
    fn x_range(&self) -> (f64, f64);

    /// Sampled polyline between `x0` and `x1` for rendering and intersection queries.
    fn points(&self, x0: f64, x1: f64, n: usize) -> Vec<Point2> {
        let count = n.max(2);
        (0..count)
            .map(|i| {
                let t = i as f64 / (count - 1) as f64;
                let x = x0 + t * (x1 - x0);
                Point2::new(x, self.y(x))
            })
            .collect()
    }

    /// Exact `sin(alpha)` for circular surfaces (`None` for non-circular surfaces).
    fn exact_sin_alpha(&self, _x: f64) -> Option<f64> {
        None
    }

    /// Convert to serializable `SlipSurfaceDef`.
    fn to_def(&self) -> SlipSurfaceDef;
}

/// Lower arc of a circle with centre `(xc, yc)` and radius `r > 0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CircularSurface {
    pub xc: f64,
    pub yc: f64,
    pub r: f64,
}

impl CircularSurface {
    pub fn new(xc: f64, yc: f64, r: f64) -> Result<Self> {
        if !xc.is_finite() || !yc.is_finite() || !r.is_finite() || r <= 0.0 {
            return Err(GeometryError::InvalidGeometry(
                "circular surface requires finite xc, yc and r > 0".to_string(),
            ));
        }
        Ok(Self { xc, yc, r })
    }
}

impl SlipSurface for CircularSurface {
    fn y(&self, x: f64) -> f64 {
        let d2 = self.r * self.r - (x - self.xc) * (x - self.xc);
        let tol = 1e-10 * self.r * self.r;
        if d2 >= -tol {
            self.yc - d2.max(0.0).sqrt()
        } else {
            f64::NAN
        }
    }

    fn x_range(&self) -> (f64, f64) {
        (self.xc - self.r, self.xc + self.r)
    }

    fn exact_sin_alpha(&self, x: f64) -> Option<f64> {
        Some((x - self.xc) / self.r)
    }

    fn to_def(&self) -> SlipSurfaceDef {
        SlipSurfaceDef::Circular {
            xc: self.xc,
            yc: self.yc,
            r: self.r,
        }
    }
}

/// Piecewise-linear non-circular slip surface (`slipsurface.geometry.surfaces.PolylineSurface`).
#[derive(Debug, Clone, PartialEq)]
pub struct PolylineSurface {
    pub pts: Vec<Point2>,
}

impl PolylineSurface {
    pub fn new(pts: Vec<Point2>) -> Result<Self> {
        if !is_strictly_increasing_x(&pts) {
            return Err(GeometryError::InvalidGeometry(
                "polyline surface needs >= 2 points with increasing x".to_string(),
            ));
        }
        Ok(Self { pts })
    }
}

impl SlipSurface for PolylineSurface {
    fn y(&self, x: f64) -> f64 {
        let (lo, hi) = self.x_range();
        if x < lo - 1e-12 || x > hi + 1e-12 {
            f64::NAN
        } else {
            interp_polyline_y(&self.pts, x)
        }
    }

    fn x_range(&self) -> (f64, f64) {
        (self.pts[0].x, self.pts[self.pts.len() - 1].x)
    }

    fn to_def(&self) -> SlipSurfaceDef {
        SlipSurfaceDef::Polyline {
            pts: self.pts.clone(),
        }
    }
}

/// Clamped uniform-knot B-spline slip surface (`slipsurface.geometry.surfaces.SplineSurface`).
#[derive(Debug, Clone, PartialEq)]
pub struct SplineSurface {
    pub x0: f64,
    pub x1: f64,
    pub degree: usize,
    pub knots: Vec<f64>,
    pub ctrl_y: Vec<f64>,
}

impl SplineSurface {
    pub fn new(x0: f64, x1: f64, ctrl_y: Vec<f64>, degree: usize) -> Result<Self> {
        if x1 <= x0 || ctrl_y.len() < 2 {
            return Err(GeometryError::InvalidGeometry(
                "invalid spline surface".to_string(),
            ));
        }
        let k = degree.min(ctrl_y.len() - 1);
        let n_inner = ctrl_y.len() - k - 1;
        let mut knots = Vec::with_capacity(ctrl_y.len() + k + 1);
        knots.extend(std::iter::repeat_n(x0, k + 1));
        for i in 1..=n_inner {
            let t = i as f64 / (n_inner + 1) as f64;
            knots.push(x0 + t * (x1 - x0));
        }
        knots.extend(std::iter::repeat_n(x1, k + 1));
        Ok(Self {
            x0,
            x1,
            degree: k,
            knots,
            ctrl_y,
        })
    }
}

impl SlipSurface for SplineSurface {
    fn y(&self, x: f64) -> f64 {
        if x < self.x0 - 1e-12 || x > self.x1 + 1e-12 {
            return f64::NAN;
        }
        // De Boor evaluation (full implementation refined in Phase 2)
        let xc = x.clamp(self.x0, self.x1);
        let k = self.degree;
        let n = self.ctrl_y.len();
        let mut span = k;
        for i in k..n {
            if xc >= self.knots[i] && xc <= self.knots[i + 1] {
                span = i;
                if xc < self.knots[i + 1] || i == n - 1 {
                    break;
                }
            }
        }
        let mut d: Vec<f64> = (0..=k).map(|j| self.ctrl_y[span + j - k]).collect();
        for r in 1..=k {
            for j in (r..=k).rev() {
                let left = self.knots[span + j - k];
                let right = self.knots[span + 1 + j - r];
                let denom = right - left;
                let alpha = if denom.abs() <= 1e-18 {
                    0.0
                } else {
                    (xc - left) / denom
                };
                d[j] = (1.0 - alpha) * d[j - 1] + alpha * d[j];
            }
        }
        d[k]
    }

    fn x_range(&self) -> (f64, f64) {
        (self.x0, self.x1)
    }

    fn to_def(&self) -> SlipSurfaceDef {
        SlipSurfaceDef::Spline {
            x0: self.x0,
            x1: self.x1,
            degree: self.degree,
            ctrl_y: self.ctrl_y.clone(),
        }
    }
}
