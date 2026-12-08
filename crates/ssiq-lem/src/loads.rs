//! External loads, reinforcement supports, automatic patterns, shotcrete + wire-mesh facings,
//! and tension-crack geometry/thrust (`slipsurface.loads`).

use ssiq_core::{FacingType, LoadOrientation, Point2, SupportType};

/// Runtime distributed surface load.
#[derive(Debug, Clone, PartialEq)]
pub struct DistributedLoad {
    pub x1: f64,
    pub x2: f64,
    pub q1: f64,
    pub q2: f64,
    pub orientation: LoadOrientation,
}

/// Runtime point / line load.
#[derive(Debug, Clone, PartialEq)]
pub struct LineLoad {
    pub x: f64,
    pub y: Option<f64>,
    pub magnitude: f64,
    pub angle_deg: f64,
}

/// Runtime discrete or sheet support element.
#[derive(Debug, Clone, PartialEq)]
pub struct Support {
    pub a: Point2,
    pub b: Point2,
    pub stype: SupportType,
    pub label: String,
}

/// Runtime shotcrete + wire-mesh slope facing span.
#[derive(Debug, Clone, PartialEq)]
pub struct Facing {
    pub x1: f64,
    pub x2: f64,
    pub ftype: FacingType,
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
}

/// Tension-crack polyline and water-fill fraction (`slipsurface.loads.TensionCrack`).
#[derive(Debug, Clone, PartialEq)]
pub struct TensionCrack {
    pub line: Vec<Point2>,
    pub water: f64,
    pub gamma_w: f64,
}
