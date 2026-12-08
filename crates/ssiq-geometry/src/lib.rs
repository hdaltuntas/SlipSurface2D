//! `ssiq-geometry`: Planar region builder from Slide2-style boundaries, ground & water-table
//! profiles, slip-surface representations (Circular, Polyline, Clamped B-spline), and geometric intersections.

use geo_types as _;
#[cfg(test)]
use {float_cmp as _, serde_json as _, tempfile as _};

pub mod intersections;
pub mod regions;
pub mod slope;
pub mod surfaces;

use thiserror::Error;

/// Errors raised during planar boundary polygonization or slip-surface geometry construction.
#[derive(Debug, Error)]
pub enum GeometryError {
    #[error(transparent)]
    Core(#[from] ssiq_core::CoreError),

    #[error("{0}")]
    InvalidGeometry(String),
}

pub type Result<T> = std::result::Result<T, GeometryError>;

pub use intersections::{
    brentq, is_degenerate_mass, material_boundary_crossings, max_slip_depth,
    min_valid_slip_depth, polyline_segment_intersections, shoreline_crossings, slip_extent,
    slip_extent_default, valid_slip_extent, vertical_column_intervals, SlipExtent,
    DEFAULT_SLIP_SCAN,
};
pub use regions::{
    boundary_geometry, build_regions, extend_flat, is_valid_polygon, layered_geometry,
    representative_interior_point, ring_signed_area, triangulate_polygon, upper_profile,
    RegionBuildOutput,
};
pub use slope::{simple_slope, Region, SlopeGeometry};
pub use surfaces::{
    from_def, AnySlipSurface, CircularSurface, PolylineSurface, SlipSurface, SplineSurface,
};
