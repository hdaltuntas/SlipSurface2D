//! Slip-centre Factor-of-Safety contour grid and banded isoline interpolation
//! (`slipsurface.ui.cad.fs_contour`).

use ssiq_core::BBox;

/// Interpolated 2D grid of minimum slip-centre FS values above the slope profile.
#[derive(Debug, Clone)]
pub struct FsContourGrid {
    pub bounds: BBox,
    pub nx: usize,
    pub ny: usize,
    pub values: Vec<f64>,
}
