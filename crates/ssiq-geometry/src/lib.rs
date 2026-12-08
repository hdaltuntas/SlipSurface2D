//! `ssiq-geometry`: Planar region builder from Slide2-style boundaries, ground & water-table
//! profiles, slip-surface representations (Circular, Polyline, Clamped B-spline), and geometric intersections.

use {earcutr as _, geo_types as _, rstar as _, serde as _};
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

pub use intersections::{slip_extent, SlipExtent};
pub use regions::RegionBuildOutput;
pub use slope::{Region, SlopeGeometry};
pub use surfaces::{CircularSurface, PolylineSurface, SlipSurface, SplineSurface};
