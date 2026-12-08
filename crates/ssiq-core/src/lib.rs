//! `ssiq-core`: Shared domain model, math primitives, units, validation, and lossless `.slp.json`
//! serialization for SlipSurfaceIQ-LE.

#[cfg(test)]
use float_cmp as _;

pub mod annotations;
pub mod error;
pub mod examples;
pub mod geometry;
pub mod loads;
pub mod materials;
pub mod math;
pub mod methods;
pub mod patch;
pub mod project;
pub mod serde_helpers;
pub mod settings;
pub mod surfaces;
pub mod units;

/// Application release version matching `slipsurface.__version__` and workspace `Cargo.toml`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub use annotations::{Annotation, AnnotationKind};
pub use error::{CoreError, Result};
pub use examples::{
    acads_1a_project, acads_1b_project, acads_1c_project, acads_1d_project, acads_2a_project,
    acads_2b_project, acads_3a_project, acads_3b_project, acads_4_project, acads_5_project,
    empty_project, example_project, legacy_example_notice, ExampleFactory, EXAMPLES,
    LEGACY_EXAMPLE_NAMES,
};
pub use geometry::{GeometrySpec, MaterialAssignment, RegionZone};
pub use loads::{
    support_end, support_metrics, Anchorage, FacingPlacement, FacingType, ForceApplication, Load,
    LoadOrientation, SupportForceInfo, SupportKind, SupportOrientation, SupportPattern,
    SupportPlacement, SupportType, TensionCrackHit, WireMeshPreset, WIRE_MESHES,
};
pub use materials::{MaterialModel, MaterialSpec, ModelParamRow};
pub use math::{
    cumulative_arc_lengths, interp_linear, interp_polyline_y, is_strictly_increasing_x,
    parse_hex_color, point_segment_distance, polyline_length, segment_intersection, BBox, ColorRgb,
    Point2, PALETTE,
};
pub use methods::{EquilibriumKind, IntersliceFunction, LemMethod};
pub use patch::{
    diff_manifests, is_managed, is_newer, is_safe_relpath, parse_version, DeltaKind, FileDelta,
    Manifest, ReleaseInfo, UpdatePlan, REPOSITORY, RETIRED_FILES, TRUSTED_PUBLIC_KEYS,
};
pub use project::{Project, BASE_VERSION, FORMAT, VERSION};
pub use settings::{
     today_timestamp, AdvancedSettings, DisplaySettings, FailureDirection, FixedCircle,
    GeneralSettings, GroundwaterMethod, GroundwaterSettings, MethodSettings, NoncircularShape,
    ProjectSummary, SearchEffort, SeismicSettings, SettingsSpec, SurfaceSettings, SurfaceType,
    SEISMIC_NOTE,
};
pub use surfaces::SlipSurfaceDef;
pub use units::{UnitSystem, GAMMA_W_DEFAULT};
