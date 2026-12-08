//! Layer-based, metre-based 2D DXF geometry exchange (`slipsurface.exchange`).
//!
//! Layers: `SS_EXTERNAL`, `SS_MATERIAL`, `SS_WATER`, `SS_CRACK`, `SS_SURFACE`, `SS_SUPPORT`, `0`.

use std::path::Path;

use ssiq_core::Project;

use crate::{ExchangeError, Result};

pub const MAX_DXF_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_DXF_ENTITIES: usize = 20_000;
pub const MAX_DXF_VERTICES: usize = 20_000;

/// Export project boundary & support polylines to an R2010 metre-unit DXF file.
///
/// Phase 2 implementation target: `slipsurface/exchange.py::export_dxf`.
pub fn export_dxf(project: &Project, _path: impl AsRef<Path>) -> Result<()> {
    if !project.has_geometry() {
        return Err(ExchangeError::Dxf(
            "Draw an external boundary before exporting.".to_string(),
        ));
    }
    Err(ExchangeError::Dxf(
        "Phase 2 skeleton: export_dxf pending implementation".to_string(),
    ))
}

/// Import planar cross-section geometry from a DXF file, returning `(project, warnings)`.
///
/// Phase 2 implementation target: `slipsurface/exchange.py::import_dxf`.
pub fn import_dxf(_path: impl AsRef<Path>) -> Result<(Project, Vec<String>)> {
    Err(ExchangeError::Dxf(
        "Phase 2 skeleton: import_dxf pending implementation".to_string(),
    ))
}
