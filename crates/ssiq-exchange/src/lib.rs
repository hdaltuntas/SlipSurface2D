//! `ssiq-exchange`: Layer-based 2D AutoCAD DXF import/export, embedded `rhai` scripting engine,
//! and Ed25519 / SHA-256 / Git-blob SHA-1 delta patch & release manifest verification.

use {
    base64 as _, percent_encoding as _, regex_lite as _, semver as _, ssiq_geometry as _,
    ssiq_lem as _, ssiq_materials as _,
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

pub use dxf_io::{export_dxf, import_dxf, MAX_DXF_BYTES, MAX_DXF_ENTITIES, MAX_DXF_VERTICES};
pub use patch::{
    apply_update_archive, apply_update_archive_with_sig, build_local_manifest,
    build_signed_update_zip, canonical_manifest_bytes, fetch_latest_release,
    fetch_remote_bytes_capped, fetch_remote_manifest, fetch_verified_remote_manifest,
    git_blob_sha_bytes, git_blob_sha_file, local_hash, plan_update, plan_update_with_version,
    public_key_from_seed, sha256_bytes, sha256_file, sign_manifest, sign_manifest_struct,
    validate_manifest_paths, verify_ed25519, verify_manifest, verify_manifest_struct,
    write_manifest, DEFAULT_HTTP_TIMEOUT_SECS, LATEST_RELEASE_API_URL, LATEST_RELEASE_PAGE_URL,
    MAX_ARCHIVE_EXTRACTED_BYTES, MAX_REMOTE_MANIFEST_BYTES,
};
pub use scripting::{run_rhai_script, sample_rhai_scripts, ScriptMode, ScriptOutput};
