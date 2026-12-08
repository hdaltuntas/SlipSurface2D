//! Planar region extraction from external boundary, material boundary polylines, and assignment points
//! (`slipsurface.geometry.builder`).

use ssiq_core::{MaterialAssignment, Point2};

use crate::slope::Region;
use crate::{GeometryError, Result};

/// Output of planar boundary arrangement and region assignment.
#[derive(Debug, Clone)]
pub struct RegionBuildOutput {
    pub domain: geo::Polygon<f64>,
    pub regions: Vec<Region>,
    pub clipped_boundaries: Vec<Vec<Point2>>,
    pub warnings: Vec<String>,
}

/// Build planar material regions from an external polygon, internal material polylines, and assignments.
///
/// Phase 2 implementation target: `slipsurface/geometry/builder.py::build_regions`.
pub fn build_regions(
    external: &[Point2],
    _material_lines: &[Vec<Point2>],
    _assignments: &[MaterialAssignment],
    default_material: &str,
    _snap_tol: Option<f64>,
) -> Result<RegionBuildOutput> {
    if external.len() < 3 {
        return Err(GeometryError::InvalidGeometry(
            "The external boundary must have at least 3 vertices.".to_string(),
        ));
    }
    let coords: Vec<geo::Coord<f64>> = external
        .iter()
        .map(|p| geo::Coord { x: p.x, y: p.y })
        .collect();
    let domain = geo::Polygon::new(geo::LineString::from(coords), Vec::new());
    let region = Region {
        polygon: domain.clone(),
        material: default_material.to_string(),
    };
    Ok(RegionBuildOutput {
        domain,
        regions: vec![region],
        clipped_boundaries: Vec::new(),
        warnings: Vec::new(),
    })
}
