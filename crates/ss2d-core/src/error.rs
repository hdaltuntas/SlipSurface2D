//! Core error types for SlipSurface2D project loading, saving, and domain validation.

use thiserror::Error;

/// Canonical result alias for `ss2d-core` operations.
pub type Result<T> = std::result::Result<T, CoreError>;

/// Errors arising from project I/O, JSON deserialization, schema migration, or engineering validation.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("This file is not a SlipSurface2D project.")]
    InvalidFormat,

    #[error("The project file version is missing or invalid.")]
    InvalidVersion,

    #[error(
        "The file was saved by a newer version ({found}; maximum supported is {max_supported})."
    )]
    NewerVersion { found: i64, max_supported: u32 },

    #[error("The project file is incomplete or damaged ({0}).")]
    Damaged(String),

    #[error("{0}")]
    Validation(String),
}

impl CoreError {
    /// Construct a domain or structural validation error.
    pub fn validation(msg: impl Into<String>) -> Self {
        Self::Validation(msg.into())
    }

    /// Construct a damaged/incomplete project structure error.
    pub fn damaged(msg: impl Into<String>) -> Self {
        Self::Damaged(msg.into())
    }
}
