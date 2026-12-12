//! `ss2d-exchange`: Layer-based 2D AutoCAD DXF import/export and the embedded `rhai` scripting
//! engine.

#[cfg(test)]
use float_cmp as _;
use {regex_lite as _, ss2d_geometry as _, ss2d_lem as _, ss2d_materials as _};

pub mod dxf_io;
pub mod scripting;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExchangeError {
    #[error(transparent)]
    Core(#[from] ss2d_core::CoreError),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("DXF error: {0}")]
    Dxf(String),

    #[error("Script error: {0}")]
    Script(String),
}

pub type Result<T> = std::result::Result<T, ExchangeError>;

pub use dxf_io::{export_dxf, import_dxf, MAX_DXF_BYTES, MAX_DXF_ENTITIES, MAX_DXF_VERTICES};
pub use scripting::{run_rhai_script, sample_rhai_scripts, ScriptMode, ScriptOutput};
