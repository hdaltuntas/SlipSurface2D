//! `ssiq-materials`: All constitutive shear-strength models (`MC`, `UD`, `UDG`, `SH`, `HS`, `SS`,
//! `PL`, `PC`, `BB`, `CN`, `HB`, `HBD`) and instantaneous `(c, tan_phi)` tangent evaluation.

#[cfg(test)]
use {float_cmp as _, serde_json as _, tempfile as _};

pub mod catalog;
pub mod models;
pub mod strength;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum MaterialError {
    #[error(transparent)]
    Core(#[from] ssiq_core::CoreError),

    #[error("{0}")]
    InvalidParameter(String),
}

pub type Result<T> = std::result::Result<T, MaterialError>;

pub use catalog::{build_materials, build_materials_from_specs, model_name, parameter_text};
pub use models::{
    EvaluatedMaterial, HardeningSoilStiffness, HoekBrownTable, HOEK_BROWN_TABLE_LEN,
};
pub use strength::{
    clip_friction, InstantaneousStrength, StrengthContext, MAX_FRICTION_ANGLE_DEG,
};
