//! Slope domain, ground profile, and piezometric water-table geometry (`slipsurface.geometry.slope`).

use ssiq_core::{interp_polyline_y, is_strictly_increasing_x, BBox, Point2};

use crate::{GeometryError, Result};

/// A closed 2D material region (exterior ring + optional interior holes) with an assigned material name.
#[derive(Debug, Clone)]
pub struct Region {
    pub polygon: geo::Polygon<f64>,
    pub material: String,
}

/// Complete geometric model of a 2D slope cross-section (`slipsurface.geometry.slope.SlopeGeometry`).
#[derive(Debug, Clone)]
pub struct SlopeGeometry {
    /// Ground surface profile ordered by strictly increasing `x`.
    pub surface: Vec<Point2>,
    /// Partition of the model domain into material regions.
    pub regions: Vec<Region>,
    /// Optional water-table polyline ordered by strictly increasing `x` and extended flat to model edges.
    pub water_table: Option<Vec<Point2>>,
    /// Non-fatal geometry warnings (e.g. dangling material boundaries).
    pub warnings: Vec<String>,
    pub name: String,
}

impl SlopeGeometry {
    pub fn new(
        surface: Vec<Point2>,
        regions: Vec<Region>,
        water_table: Option<Vec<Point2>>,
        name: impl Into<String>,
    ) -> Result<Self> {
        if !is_strictly_increasing_x(&surface) {
            return Err(GeometryError::InvalidGeometry(
                "surface x-coordinates must be strictly increasing".to_string(),
            ));
        }
        if let Some(wt) = &water_table {
            if !is_strictly_increasing_x(wt) {
                return Err(GeometryError::InvalidGeometry(
                    "water_table x-coordinates must be strictly increasing".to_string(),
                ));
            }
        }
        Ok(Self {
            surface,
            regions,
            water_table,
            warnings: Vec::new(),
            name: name.into(),
        })
    }

    #[inline]
    pub fn x_min(&self) -> f64 {
        self.surface.first().map_or(0.0, |p| p.x)
    }

    #[inline]
    pub fn x_max(&self) -> f64 {
        self.surface.last().map_or(0.0, |p| p.x)
    }

    #[inline]
    pub fn ground_y(&self, x: f64) -> f64 {
        interp_polyline_y(&self.surface, x)
    }

    #[inline]
    pub fn water_y(&self, x: f64) -> Option<f64> {
        self.water_table.as_deref().map(|wt| interp_polyline_y(wt, x))
    }

    pub fn bounds(&self) -> BBox {
        let mut bbox = BBox::EMPTY;
        for r in &self.regions {
            for c in r.polygon.exterior().coords() {
                bbox.include_point(Point2::new(c.x, c.y));
            }
        }
        bbox
    }
}
