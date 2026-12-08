//! Slip surface geometric representations (`CircularSurface`, `PolylineSurface`, `SplineSurface`).

use serde::{Deserialize, Serialize};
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

    /// Local derivative `dy/dx` at `x` (analytical where available, clamped finite difference otherwise).
    fn dy_dx(&self, x: f64) -> f64 {
        let (lo, hi) = self.x_range();
        if x < lo - 1e-12 || x > hi + 1e-12 {
            return f64::NAN;
        }
        let h = 1e-5;
        let xa = lo.max(x - h);
        let xb = hi.min(x + h);
        if xb - xa > 1e-12 {
            (self.y(xb) - self.y(xa)) / (xb - xa)
        } else {
            0.0
        }
    }

    /// Slice base inclination angle `alpha` [rad] on `[xl, xr]` (`slipsurface.lem.slicing.make_slices`):
    /// exact circle tangent at `0.5*(xl + xr)` for circles, chord `atan2(y(xr) - y(xl), xr - xl)` otherwise.
    fn base_angle(&self, xl: f64, xr: f64) -> f64 {
        let xm = 0.5 * (xl + xr);
        if let Some(sa) = self.exact_sin_alpha(xm) {
            sa.clamp(-1.0, 1.0).asin()
        } else {
            (self.y(xr) - self.y(xl)).atan2(xr - xl)
        }
    }

    /// Underlying polyline vertices if this is a `PolylineSurface`.
    fn polyline_vertices(&self) -> Option<&[Point2]> {
        None
    }

    /// Underlying B-spline knot vector if this is a `SplineSurface`.
    fn spline_knots(&self) -> Option<&[f64]> {
        None
    }

    /// Underlying `CircularSurface` parameters if circular.
    fn as_circle(&self) -> Option<CircularSurface> {
        None
    }

    /// Convert to serializable `SlipSurfaceDef`.
    fn to_def(&self) -> SlipSurfaceDef;
}

/// Lower arc of a circle with centre `(xc, yc)` and radius `r > 0`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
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

    /// Exact `sin(alpha) = (x - xc) / r` along the lower circular arc.
    #[inline]
    pub fn sin_alpha(&self, x: f64) -> f64 {
        (x - self.xc) / self.r
    }

    /// Exact base inclination angle `alpha = asin(clamp((x - xc)/r, -1, 1))` [rad].
    #[inline]
    pub fn alpha(&self, x: f64) -> f64 {
        self.sin_alpha(x).clamp(-1.0, 1.0).asin()
    }

    /// Exact slope `dy/dx = tan(alpha)` on the lower arc (`NaN` outside `[xc - r, xc + r]`).
    pub fn slope_at(&self, x: f64) -> f64 {
        let dx = x - self.xc;
        let d2 = self.r * self.r - dx * dx;
        let tol = 1e-10 * self.r * self.r;
        if d2 < -tol {
            f64::NAN
        } else {
            let denom = d2.max(0.0).sqrt();
            if denom <= 1e-15 {
                if dx == 0.0 {
                    0.0
                } else {
                    dx.signum() * f64::INFINITY
                }
            } else {
                dx / denom
            }
        }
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

    fn dy_dx(&self, x: f64) -> f64 {
        self.slope_at(x)
    }

    fn as_circle(&self) -> Option<CircularSurface> {
        Some(*self)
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolylineSurface {
    pub pts: Vec<Point2>,
}

impl PolylineSurface {
    pub fn new(pts: Vec<Point2>) -> Result<Self> {
        if pts.len() < 2 || !pts.iter().all(|p| p.is_finite()) || !is_strictly_increasing_x(&pts) {
            return Err(GeometryError::InvalidGeometry(
                "polyline surface needs >= 2 points with increasing x".to_string(),
            ));
        }
        Ok(Self { pts })
    }

    /// Piecewise-constant segment slope `dy/dx` at `x` (`NaN` outside `x_range()`).
    pub fn slope_at(&self, x: f64) -> f64 {
        let (lo, hi) = self.x_range();
        if x < lo - 1e-12 || x > hi + 1e-12 {
            return f64::NAN;
        }
        let xc = x.clamp(lo, hi);
        let last = self.pts.len() - 1;
        let idx = self.pts.partition_point(|p| p.x <= xc);
        let i = idx.saturating_sub(1).min(last - 1);
        let dx = self.pts[i + 1].x - self.pts[i].x;
        (self.pts[i + 1].y - self.pts[i].y) / dx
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

    fn points(&self, x0: f64, x1: f64, n: usize) -> Vec<Point2> {
        let count = n.max(2);
        let (lo, hi) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        let mut xs = Vec::with_capacity(count + self.pts.len() + 2);
        xs.push(lo);
        xs.push(hi);
        for p in &self.pts {
            if p.x > lo && p.x < hi {
                xs.push(p.x);
            }
        }
        for i in 0..count {
            let t = i as f64 / (count - 1) as f64;
            xs.push(lo + t * (hi - lo));
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        xs.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);
        if x0 > x1 {
            xs.reverse();
        }
        xs.into_iter().map(|x| Point2::new(x, self.y(x))).collect()
    }

    fn dy_dx(&self, x: f64) -> f64 {
        self.slope_at(x)
    }

    fn polyline_vertices(&self) -> Option<&[Point2]> {
        Some(&self.pts)
    }

    fn to_def(&self) -> SlipSurfaceDef {
        SlipSurfaceDef::Polyline {
            pts: self.pts.clone(),
        }
    }
}

/// Clamped uniform-knot B-spline slip surface (`slipsurface.geometry.surfaces.SplineSurface`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SplineSurface {
    pub x0: f64,
    pub x1: f64,
    pub degree: usize,
    pub knots: Vec<f64>,
    pub ctrl_y: Vec<f64>,
}

impl SplineSurface {
    pub fn new(x0: f64, x1: f64, ctrl_y: Vec<f64>, degree: usize) -> Result<Self> {
        if !x0.is_finite()
            || !x1.is_finite()
            || x1 <= x0
            || ctrl_y.len() < 2
            || !ctrl_y.iter().all(|v| v.is_finite())
        {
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

    /// Construct a cubic (`degree = 3`, clamped) B-spline surface matching Python's default `SplineSurface(x0, x1, ctrl_y)`.
    pub fn cubic(x0: f64, x1: f64, ctrl_y: Vec<f64>) -> Result<Self> {
        Self::new(x0, x1, ctrl_y, 3)
    }

    /// Control polygon `(gx_i, ctrl_y_i)` at the Greville abscissae (`slipsurface.geometry.surfaces.SplineSurface.control_points`).
    pub fn control_points(&self) -> Vec<Point2> {
        let k = self.degree;
        self.ctrl_y
            .iter()
            .enumerate()
            .map(|(i, &cy)| {
                let gx = if k == 0 {
                    0.5 * (self.knots[i] + self.knots[i + 1])
                } else {
                    self.knots[i + 1..=i + k].iter().sum::<f64>() / (k as f64)
                };
                Point2::new(gx, cy)
            })
            .collect()
    }

    /// Exact analytical first derivative `dy/dx` evaluated via the degree-`(k - 1)` derivative B-spline.
    pub fn slope_at(&self, x: f64) -> f64 {
        if x < self.x0 - 1e-12 || x > self.x1 + 1e-12 {
            return f64::NAN;
        }
        if self.degree == 0 {
            return 0.0;
        }
        let k = self.degree;
        let m = self.ctrl_y.len();
        let mut d_ctrl = Vec::with_capacity(m - 1);
        for i in 0..m - 1 {
            let denom = self.knots[i + k + 1] - self.knots[i + 1];
            let coeff = if denom.abs() <= 1e-18 {
                0.0
            } else {
                (k as f64) * (self.ctrl_y[i + 1] - self.ctrl_y[i]) / denom
            };
            d_ctrl.push(coeff);
        }
        let d_knots = &self.knots[1..self.knots.len() - 1];
        eval_de_boor(d_knots, &d_ctrl, k - 1, x.clamp(self.x0, self.x1), self.x1)
    }
}

fn eval_de_boor(knots: &[f64], ctrl: &[f64], k: usize, xc: f64, x_end: f64) -> f64 {
    let n = ctrl.len();
    let span = if xc >= x_end {
        n - 1
    } else {
        let idx = knots.partition_point(|&t| t <= xc);
        idx.saturating_sub(1).clamp(k, n - 1)
    };

    if k < 16 {
        let mut d = [0.0_f64; 16];
        for (j, slot) in d.iter_mut().take(k + 1).enumerate() {
            *slot = ctrl[span + j - k];
        }
        for r in 1..=k {
            for j in (r..=k).rev() {
                let left = knots[span + j - k];
                let right = knots[span + 1 + j - r];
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
    } else {
        let mut d: Vec<f64> = (0..=k).map(|j| ctrl[span + j - k]).collect();
        for r in 1..=k {
            for j in (r..=k).rev() {
                let left = knots[span + j - k];
                let right = knots[span + 1 + j - r];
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
}

impl SlipSurface for SplineSurface {
    fn y(&self, x: f64) -> f64 {
        if x < self.x0 - 1e-12 || x > self.x1 + 1e-12 {
            return f64::NAN;
        }
        let xc = x.clamp(self.x0, self.x1);
        eval_de_boor(&self.knots, &self.ctrl_y, self.degree, xc, self.x1)
    }

    fn x_range(&self) -> (f64, f64) {
        (self.x0, self.x1)
    }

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

    fn dy_dx(&self, x: f64) -> f64 {
        self.slope_at(x)
    }

    fn spline_knots(&self) -> Option<&[f64]> {
        Some(&self.knots)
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

/// Concrete enum wrapper implementing `SlipSurface` without heap boxing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AnySlipSurface {
    Circular(CircularSurface),
    Polyline(PolylineSurface),
    Spline(SplineSurface),
}

impl AnySlipSurface {
    /// Construct an `AnySlipSurface` from a serializable `SlipSurfaceDef`.
    pub fn from_def(def: &SlipSurfaceDef) -> Result<Self> {
        match def {
            SlipSurfaceDef::Circular { xc, yc, r } => {
                Ok(Self::Circular(CircularSurface::new(*xc, *yc, *r)?))
            }
            SlipSurfaceDef::Polyline { pts } => {
                Ok(Self::Polyline(PolylineSurface::new(pts.clone())?))
            }
            SlipSurfaceDef::Spline {
                x0,
                x1,
                degree,
                ctrl_y,
            } => Ok(Self::Spline(SplineSurface::new(
                *x0,
                *x1,
                ctrl_y.clone(),
                *degree,
            )?)),
        }
    }
}

impl SlipSurface for AnySlipSurface {
    fn y(&self, x: f64) -> f64 {
        match self {
            Self::Circular(s) => s.y(x),
            Self::Polyline(s) => s.y(x),
            Self::Spline(s) => s.y(x),
        }
    }

    fn x_range(&self) -> (f64, f64) {
        match self {
            Self::Circular(s) => s.x_range(),
            Self::Polyline(s) => s.x_range(),
            Self::Spline(s) => s.x_range(),
        }
    }

    fn points(&self, x0: f64, x1: f64, n: usize) -> Vec<Point2> {
        match self {
            Self::Circular(s) => s.points(x0, x1, n),
            Self::Polyline(s) => s.points(x0, x1, n),
            Self::Spline(s) => s.points(x0, x1, n),
        }
    }

    fn exact_sin_alpha(&self, x: f64) -> Option<f64> {
        match self {
            Self::Circular(s) => s.exact_sin_alpha(x),
            Self::Polyline(s) => s.exact_sin_alpha(x),
            Self::Spline(s) => s.exact_sin_alpha(x),
        }
    }

    fn dy_dx(&self, x: f64) -> f64 {
        match self {
            Self::Circular(s) => s.dy_dx(x),
            Self::Polyline(s) => s.dy_dx(x),
            Self::Spline(s) => s.dy_dx(x),
        }
    }

    fn polyline_vertices(&self) -> Option<&[Point2]> {
        match self {
            Self::Polyline(s) => Some(&s.pts),
            _ => None,
        }
    }

    fn spline_knots(&self) -> Option<&[f64]> {
        match self {
            Self::Spline(s) => Some(&s.knots),
            _ => None,
        }
    }

    fn as_circle(&self) -> Option<CircularSurface> {
        match self {
            Self::Circular(s) => Some(*s),
            _ => None,
        }
    }

    fn to_def(&self) -> SlipSurfaceDef {
        match self {
            Self::Circular(s) => s.to_def(),
            Self::Polyline(s) => s.to_def(),
            Self::Spline(s) => s.to_def(),
        }
    }
}

/// Convert a `SlipSurfaceDef` into a boxed `dyn SlipSurface` trait object.
pub fn from_def(def: &SlipSurfaceDef) -> Result<Box<dyn SlipSurface>> {
    match def {
        SlipSurfaceDef::Circular { xc, yc, r } => {
            Ok(Box::new(CircularSurface::new(*xc, *yc, *r)?))
        }
        SlipSurfaceDef::Polyline { pts } => Ok(Box::new(PolylineSurface::new(pts.clone())?)),
        SlipSurfaceDef::Spline {
            x0,
            x1,
            degree,
            ctrl_y,
        } => Ok(Box::new(SplineSurface::new(
            *x0,
            *x1,
            ctrl_y.clone(),
            *degree,
        )?)),
    }
}
