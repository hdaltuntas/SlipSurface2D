//! `ssiq-exchange`: Layer-based 2D AutoCAD DXF import/export, embedded `rhai` scripting engine,
//! and Ed25519 / SHA-256 / Git-blob SHA-1 delta patch & release manifest verification.

use {
    base64 as _, dxf as _, indexmap as _, percent_encoding as _, regex_lite as _, semver as _,
    serde as _, serde_json as _, ssiq_geometry as _, ssiq_lem as _, ssiq_materials as _,
    ssiq_optimizer as _, tempfile as _, ureq as _, url as _, walkdir as _, zip as _,
};
#[cfg(test)]
use float_cmp as _;

pub mod dxf_io;
pub mod patch;
pub mod scripting;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExchangeError {
    #[error(transparent)]
    Core(#[from] ssiq_core::CoreError),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("DXF error: {0}")]
    Dxf(String),

    #[error("Script error: {0}")]
    Script(String),

    #[error("Signature / manifest error: {0}")]
    Signature(String),

    #[error("Update check error: {0}")]
    Update(String),
}

pub type Result<T> = std::result::Result<T, ExchangeError>;

pub use dxf_io::{export_dxf, import_dxf};
pub use patch::{
    git_blob_sha_bytes, public_key_from_seed, sha256_bytes, sign_manifest, verify_ed25519,
    verify_manifest,
};
pub use scripting::{run_rhai_script, ScriptMode, ScriptOutput};
