//! Project boundary & material-assignment specification (`geometry` JSON block) and region data.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::math::Point2;
use crate::serde_helpers::{null_as_default, optional_nonempty_polyline};

/// Point-based material assignment inside a planar region (`geometry.assignments[i]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialAssignment {
    pub point: Point2,
    pub material: String,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl MaterialAssignment {
    pub fn new(point: Point2, material: impl Into<String>) -> Self {
        Self {
            point,
            material: material.into(),
            extra: IndexMap::new(),
        }
    }
}

/// Wire representation of the `"geometry"` object inside `.slp.json` (format v2/v3/v4).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GeometrySpec {
    #[serde(default, deserialize_with = "null_as_default")]
    pub external: Vec<Point2>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub material_boundaries: Vec<Vec<Point2>>,
    #[serde(default, deserialize_with = "optional_nonempty_polyline")]
    pub water_table: Option<Vec<Point2>>,
    #[serde(default, deserialize_with = "optional_nonempty_polyline")]
    pub tension_crack: Option<Vec<Point2>>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub assignments: Vec<MaterialAssignment>,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// Pure-data representation of an extracted 2D planar region (exterior ring + optional interior holes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegionZone {
    pub exterior: Vec<Point2>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interiors: Vec<Vec<Point2>>,
    pub material: String,
}
