//! Serializable slip-surface geometric definitions (Circle, Polyline, Clamped B-Spline).

use serde::{Deserialize, Serialize};

use crate::math::Point2;

/// Pure-data representation of any slip surface shared across geometry, solver, optimizer, report, and UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SlipSurfaceDef {
    /// Circular arc with centre `(xc, yc)` and radius `r > 0` (lower semicircle).
    Circular { xc: f64, yc: f64, r: f64 },
    /// Piecewise-linear non-circular surface with strictly increasing `x`.
    Polyline { pts: Vec<Point2> },
    /// Clamped uniform-knot B-spline graph `y(x)` over `[x0, x1]`.
    Spline {
        x0: f64,
        x1: f64,
        degree: usize,
        ctrl_y: Vec<f64>,
    },
}

impl SlipSurfaceDef {
    #[inline]
    pub const fn is_circular(&self) -> bool {
        matches!(self, Self::Circular { .. })
    }

    pub const fn type_label(&self) -> &'static str {
        match self {
            Self::Circular { .. } => "CircularSurface",
            Self::Polyline { .. } => "PolylineSurface",
            Self::Spline { .. } => "SplineSurface",
        }
    }
}
