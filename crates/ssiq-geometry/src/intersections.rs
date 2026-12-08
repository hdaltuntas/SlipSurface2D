//! Geometric intersection queries: slip surface exit/entry extent, shoreline crossings, and
//! material boundary crossings (`slipsurface.geometry.surfaces.slip_extent`).

use crate::slope::SlopeGeometry;
use crate::surfaces::SlipSurface;

/// Exit (left) and entry (right) abscissae of a sliding mass on the ground profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlipExtent {
    pub x_exit: f64,
    pub x_entry: f64,
}

/// Locate the largest-area exit/entry interval `[x_exit, x_entry]` where `surf` cuts below `geom.surface`.
///
/// Phase 2 implementation target: `slipsurface/geometry/surfaces.py::slip_extent`.
pub fn slip_extent(geom: &SlopeGeometry, surf: &dyn SlipSurface, n_scan: usize) -> Option<SlipExtent> {
    let (a, b) = surf.x_range();
    let lo = a.max(geom.x_min());
    let hi = b.min(geom.x_max());
    if hi - lo <= 1e-9 || n_scan < 3 {
        return None;
    }
    None
}
