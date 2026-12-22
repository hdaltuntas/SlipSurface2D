//! Project summary, solver/groundwater/seismic/advanced/surface settings, and display settings.

use std::fmt;

use chrono::Local;
use indexmap::IndexMap;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::{SerializeSeq, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::materials::fmt_g;
use crate::math::Point2;
use crate::methods::{IntersliceFunction, LemMethod};
use crate::serde_helpers::{
    null_as_default, optional_nonempty_polyline, value_to_f64, value_to_i64,
};
use crate::units::{UnitSystem, GAMMA_W_DEFAULT};

/// Current local timestamp formatted (`"%Y-%m-%d, %H:%M:%S"`).
pub fn today_timestamp() -> String {
    Local::now().format("%Y-%m-%d, %H:%M:%S").to_string()
}

fn default_comments() -> Vec<String> {
    vec![String::new(); 5]
}

/// Project metadata block (`Project.summary`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    #[serde(
        default = "default_project_title",
        deserialize_with = "null_as_default"
    )]
    pub title: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub analysis: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub author: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub company: String,
    #[serde(
        default = "today_timestamp",
        deserialize_with = "deserialize_date_created"
    )]
    pub date_created: String,
    #[serde(
        default = "default_comments",
        deserialize_with = "deserialize_comments"
    )]
    pub comments: Vec<String>,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

fn default_project_title() -> String {
    "New Project".to_string()
}

fn deserialize_date_created<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<String, D::Error> {
    let opt = Option::<String>::deserialize(d)?;
    Ok(opt.unwrap_or_else(today_timestamp))
}

fn deserialize_comments<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<String>, D::Error> {
    let opt = Option::<Vec<String>>::deserialize(d)?;
    Ok(opt.unwrap_or_else(default_comments))
}

impl Default for ProjectSummary {
    fn default() -> Self {
        Self {
            title: default_project_title(),
            analysis: String::new(),
            author: String::new(),
            company: String::new(),
            date_created: today_timestamp(),
            comments: default_comments(),
            extra: IndexMap::new(),
        }
    }
}

/// Slope failure direction (`GeneralSettings.failure_direction`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FailureDirection {
    #[default]
    #[serde(rename = "right_to_left")]
    RightToLeft,
    #[serde(rename = "left_to_right")]
    LeftToRight,
    #[serde(rename = "auto")]
    Auto,
}

impl FailureDirection {
    pub const ALL: [Self; 3] = [Self::RightToLeft, Self::LeftToRight, Self::Auto];

    pub const fn key(self) -> &'static str {
        match self {
            Self::RightToLeft => "right_to_left",
            Self::LeftToRight => "left_to_right",
            Self::Auto => "auto",
        }
    }

    /// Display label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::RightToLeft => "Right to left",
            Self::LeftToRight => "Left to right",
            Self::Auto => "Automatic",
        }
    }
}

/// General project settings (`settings.general`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralSettings {
    #[serde(default, deserialize_with = "null_as_default")]
    pub units: UnitSystem,
    #[serde(default, deserialize_with = "null_as_default")]
    pub failure_direction: FailureDirection,
    #[serde(
        default = "default_data_output",
        deserialize_with = "deserialize_data_output"
    )]
    pub data_output: String,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

fn default_data_output() -> String {
    "standard".to_string()
}

fn deserialize_data_output<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<String, D::Error> {
    let opt = Option::<String>::deserialize(d)?;
    Ok(opt.unwrap_or_else(default_data_output))
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            units: UnitSystem::metric(),
            failure_direction: FailureDirection::RightToLeft,
            data_output: default_data_output(),
            extra: IndexMap::new(),
        }
    }
}

fn default_methods() -> Vec<LemMethod> {
    LemMethod::DEFAULT_SELECTION.to_vec()
}
fn default_n_slices() -> usize {
    50
}
fn default_tolerance() -> f64 {
    0.005
}
fn default_max_iter() -> usize {
    75
}
fn default_f_end() -> f64 {
    0.5
}

fn de_methods<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<LemMethod>, D::Error> {
    let opt = Option::<Vec<LemMethod>>::deserialize(d)?;
    Ok(opt.unwrap_or_else(default_methods))
}
fn de_n_slices<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<usize, D::Error> {
    crate::serde_helpers::deserialize_usize_or(d, default_n_slices(), "MethodSettings.n_slices")
}
fn de_tolerance<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_tolerance(), "MethodSettings.tolerance")
}
fn de_max_iter<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<usize, D::Error> {
    crate::serde_helpers::deserialize_usize_or(d, default_max_iter(), "MethodSettings.max_iter")
}
fn de_f_start<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_f_end(), "MethodSettings.f_start")
}
fn de_f_end<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_f_end(), "MethodSettings.f_end")
}

/// Solver method & iteration settings (`settings.methods`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MethodSettings {
    #[serde(default = "default_methods", deserialize_with = "de_methods")]
    pub methods: Vec<LemMethod>,
    /// Method whose FS governs the design check; `None` takes the lowest FS of all methods.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governing: Option<LemMethod>,
    #[serde(default = "default_n_slices", deserialize_with = "de_n_slices")]
    pub n_slices: usize,
    #[serde(default = "default_tolerance", deserialize_with = "de_tolerance")]
    pub tolerance: f64,
    #[serde(default = "default_max_iter", deserialize_with = "de_max_iter")]
    pub max_iter: usize,
    #[serde(default, deserialize_with = "null_as_default")]
    pub interslice: IntersliceFunction,
    #[serde(default = "default_f_end", deserialize_with = "de_f_start")]
    pub f_start: f64,
    #[serde(default = "default_f_end", deserialize_with = "de_f_end")]
    pub f_end: f64,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Default for MethodSettings {
    fn default() -> Self {
        Self {
            methods: default_methods(),
            governing: None,
            n_slices: default_n_slices(),
            tolerance: default_tolerance(),
            max_iter: default_max_iter(),
            interslice: IntersliceFunction::HalfSine,
            f_start: 0.5,
            f_end: 0.5,
            extra: IndexMap::new(),
        }
    }
}

/// Pore-water pressure calculation mode (`GroundwaterSettings.method`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GroundwaterMethod {
    #[default]
    #[serde(rename = "water_table")]
    WaterTable,
    #[serde(rename = "ru")]
    Ru,
    #[serde(rename = "none")]
    None,
}

impl GroundwaterMethod {
    pub const ALL: [Self; 3] = [Self::WaterTable, Self::Ru, Self::None];

    pub const fn key(self) -> &'static str {
        match self {
            Self::WaterTable => "water_table",
            Self::Ru => "ru",
            Self::None => "none",
        }
    }
}

fn default_gamma_w() -> f64 {
    GAMMA_W_DEFAULT
}
fn de_gamma_w<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_gamma_w(), "GroundwaterSettings.gamma_w")
}
fn de_ru<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, 0.0, "GroundwaterSettings.ru")
}
fn de_crack_water<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, 0.0, "GroundwaterSettings.crack_water")
}

/// Groundwater & tension-crack water settings (`settings.groundwater`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroundwaterSettings {
    #[serde(default, deserialize_with = "null_as_default")]
    pub method: GroundwaterMethod,
    #[serde(default = "default_gamma_w", deserialize_with = "de_gamma_w")]
    pub gamma_w: f64,
    #[serde(default, deserialize_with = "de_ru")]
    pub ru: f64,
    #[serde(default, deserialize_with = "de_crack_water")]
    pub crack_water: f64,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Default for GroundwaterSettings {
    fn default() -> Self {
        Self {
            method: GroundwaterMethod::WaterTable,
            gamma_w: GAMMA_W_DEFAULT,
            ru: 0.0,
            crack_water: 0.0,
            extra: IndexMap::new(),
        }
    }
}

/// Engineering note on seismic vertical sign convention.
pub const SEISMIC_NOTE: &str = "The horizontal force kh·W acts in the failure direction at the slice centroid. Positive kv is upward: vertical load (1 − kv)·W. In Slide2 a positive kv acts downward (the sign is opposite).";

fn default_true() -> bool {
    true
}
fn de_bool_true<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(d)?.unwrap_or(true))
}
fn de_kh<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, 0.0, "SeismicSettings.kh")
}
fn de_kv<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, 0.0, "SeismicSettings.kv")
}

/// Pseudo-static seismic settings (`settings.seismic`).
///
/// Positive `kv` acts upward (`Wv = (1 - kv) * W`); note Slide2 uses opposite vertical sign.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeismicSettings {
    #[serde(default, deserialize_with = "de_kh")]
    pub kh: f64,
    #[serde(default, deserialize_with = "de_kv")]
    pub kv: f64,
    #[serde(default = "default_true", deserialize_with = "de_bool_true")]
    pub both_vertical: bool,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Default for SeismicSettings {
    fn default() -> Self {
        Self {
            kh: 0.0,
            kv: 0.0,
            both_vertical: true,
            extra: IndexMap::new(),
        }
    }
}

impl SeismicSettings {
    /// Governing `kv` cases to solve (`[kv, -kv]` when `both_vertical && kv != 0.0`, else `[kv]`).
    pub fn kv_cases(&self) -> Vec<f64> {
        if self.both_vertical && self.kv != 0.0 {
            vec![self.kv, -self.kv]
        } else {
            vec![self.kv]
        }
    }

    /// Seismic summary clause.
    pub fn clause(&self) -> String {
        if self.both_vertical && self.kv != 0.0 {
            format!(
                "kh = {}, kv = ±{} (positive upward, vertical load (1 − kv)·W; in Slide2 a positive kv acts downward)",
                fmt_g(self.kh),
                fmt_g(self.kv.abs())
            )
        } else {
            let sense = if self.kv > 0.0 {
                "upward"
            } else if self.kv < 0.0 {
                "downward"
            } else {
                "zero"
            };
            let slide2_kv = if self.kv == 0.0 { 0.0 } else { -self.kv };
            format!(
                "kh = {}, kv = {} ({sense}; Slide2 kv = {}; vertical load (1 − kv)·W)",
                fmt_g(self.kh),
                fmt_g(self.kv),
                fmt_g(slide2_kv)
            )
        }
    }
}

fn default_m_alpha_min() -> f64 {
    0.2
}
fn default_e_max_ratio() -> f64 {
    50.0
}
fn de_min_depth<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, 0.0, "AdvancedSettings.min_depth")
}
fn de_m_alpha_min<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(
        d,
        default_m_alpha_min(),
        "AdvancedSettings.m_alpha_min",
    )
}
fn de_e_max_ratio<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(
        d,
        default_e_max_ratio(),
        "AdvancedSettings.e_max_ratio",
    )
}

/// Physical admissibility & depth thresholds (`settings.advanced`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdvancedSettings {
    #[serde(default = "default_true", deserialize_with = "de_bool_true")]
    pub check_admissibility: bool,
    #[serde(default, deserialize_with = "de_min_depth")]
    pub min_depth: f64,
    #[serde(default = "default_m_alpha_min", deserialize_with = "de_m_alpha_min")]
    pub m_alpha_min: f64,
    #[serde(default = "default_e_max_ratio", deserialize_with = "de_e_max_ratio")]
    pub e_max_ratio: f64,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Default for AdvancedSettings {
    fn default() -> Self {
        Self {
            check_admissibility: true,
            min_depth: 0.0,
            m_alpha_min: default_m_alpha_min(),
            e_max_ratio: default_e_max_ratio(),
            extra: IndexMap::new(),
        }
    }
}

/// Grouped `settings` block in `.slp.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsSpec {
    #[serde(default, deserialize_with = "null_as_default")]
    pub general: GeneralSettings,
    #[serde(default, deserialize_with = "null_as_default")]
    pub methods: MethodSettings,
    #[serde(default, deserialize_with = "null_as_default")]
    pub groundwater: GroundwaterSettings,
    #[serde(default, deserialize_with = "null_as_default")]
    pub seismic: SeismicSettings,
    #[serde(default, deserialize_with = "null_as_default")]
    pub advanced: AdvancedSettings,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// Slip surface search family (`SurfaceSettings.surface_type`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SurfaceType {
    #[default]
    #[serde(rename = "circular")]
    Circular,
    #[serde(rename = "noncircular")]
    Noncircular,
    #[serde(rename = "user")]
    User,
}

impl SurfaceType {
    pub const ALL: [Self; 3] = [Self::Circular, Self::Noncircular, Self::User];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Circular => "circular",
            Self::Noncircular => "noncircular",
            Self::User => "user",
        }
    }
}

/// Non-circular curve representation (`SurfaceSettings.noncircular_shape`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NoncircularShape {
    #[default]
    #[serde(rename = "polyline")]
    Polyline,
    #[serde(rename = "spline")]
    Spline,
}

impl NoncircularShape {
    pub const ALL: [Self; 2] = [Self::Polyline, Self::Spline];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Polyline => "polyline",
            Self::Spline => "spline",
        }
    }
}

/// Search effort preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SearchEffort {
    #[serde(rename = "fast")]
    Fast,
    #[default]
    #[serde(rename = "normal")]
    Normal,
    #[serde(rename = "fine")]
    Fine,
}

impl SearchEffort {
    pub const ALL: [Self; 3] = [Self::Fast, Self::Normal, Self::Fine];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Normal => "normal",
            Self::Fine => "fine",
        }
    }

    /// `(popsize, maxiter)` tuple used by the critical-surface search and shown in reports.
    pub const fn pop_and_iter(self) -> (usize, usize) {
        match self {
            Self::Fast => (12, 45),
            Self::Normal => (20, 80),
            Self::Fine => (30, 140),
        }
    }
}

/// Exact fixed circle `[xc, yc, r]` (`SurfaceSettings.user_circle`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FixedCircle {
    pub xc: f64,
    pub yc: f64,
    pub r: f64,
}

impl FixedCircle {
    pub const fn new(xc: f64, yc: f64, r: f64) -> Self {
        Self { xc, yc, r }
    }

    pub fn validate(&self) -> Result<()> {
        if !self.xc.is_finite() || !self.yc.is_finite() || !self.r.is_finite() || self.r <= 0.0 {
            return Err(CoreError::validation(
                "Fixed circle [Xc, Yc, R] must be finite with R > 0.",
            ));
        }
        Ok(())
    }
}

impl Serialize for FixedCircle {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(3))?;
        seq.serialize_element(&self.xc)?;
        seq.serialize_element(&self.yc)?;
        seq.serialize_element(&self.r)?;
        seq.end()
    }
}

impl<'de> Deserialize<'de> for FixedCircle {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct FixedCircleVisitor;

        impl<'de> Visitor<'de> for FixedCircleVisitor {
            type Value = FixedCircle;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a [Xc, Yc, R] array of 3 finite numbers")
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let xc_v: Value = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let yc_v: Value = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                let r_v: Value = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(2, &self))?;
                if seq.next_element::<Value>()?.is_some() {
                    return Err(de::Error::invalid_length(4, &self));
                }
                let xc = value_to_f64(&xc_v, "user_circle[0]")?;
                let yc = value_to_f64(&yc_v, "user_circle[1]")?;
                let r = value_to_f64(&r_v, "user_circle[2]")?;
                Ok(FixedCircle::new(xc, yc, r))
            }
        }

        deserializer.deserialize_seq(FixedCircleVisitor)
    }
}

fn default_search_strategy() -> String {
    "auto_refine".to_string()
}
fn default_n_ctrl() -> usize {
    4
}
fn de_search<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_else(default_search_strategy))
}
fn de_n_ctrl<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<usize, D::Error> {
    crate::serde_helpers::deserialize_usize_or(d, default_n_ctrl(), "SurfaceSettings.n_ctrl")
}
fn de_seed<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<i64, D::Error> {
    crate::serde_helpers::deserialize_i64_or(d, 0, "SurfaceSettings.seed")
}
fn de_range<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<[f64; 2]>, D::Error> {
    let opt = Option::<Point2>::deserialize(d)?;
    Ok(opt.map(|p| [p.x, p.y]))
}

/// Slip surface search & user-surface settings (`Project.surfaces`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceSettings {
    #[serde(default, deserialize_with = "null_as_default")]
    pub surface_type: SurfaceType,
    /// Legacy search-strategy label kept for project-file compatibility; the optimizer uses
    /// `effort`, `surface_type` and `noncircular_shape` instead.
    #[serde(default = "default_search_strategy", deserialize_with = "de_search")]
    pub search: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub effort: SearchEffort,
    #[serde(default = "default_n_ctrl", deserialize_with = "de_n_ctrl")]
    pub n_ctrl: usize,
    #[serde(default, deserialize_with = "null_as_default")]
    pub noncircular_shape: NoncircularShape,
    #[serde(default = "default_true", deserialize_with = "de_bool_true")]
    pub convex_only: bool,
    #[serde(default, deserialize_with = "de_seed")]
    pub seed: i64,
    #[serde(default, deserialize_with = "de_range")]
    pub left_range: Option<[f64; 2]>,
    #[serde(default, deserialize_with = "de_range")]
    pub right_range: Option<[f64; 2]>,
    #[serde(default, deserialize_with = "optional_nonempty_polyline")]
    pub user_surface: Option<Vec<Point2>>,
    #[serde(default)]
    pub user_circle: Option<FixedCircle>,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Default for SurfaceSettings {
    fn default() -> Self {
        Self {
            surface_type: SurfaceType::Circular,
            search: default_search_strategy(),
            effort: SearchEffort::Normal,
            n_ctrl: default_n_ctrl(),
            noncircular_shape: NoncircularShape::Polyline,
            convex_only: true,
            seed: 0,
            left_range: None,
            right_range: None,
            user_surface: None,
            user_circle: None,
            extra: IndexMap::new(),
        }
    }
}

/// Display options (`Project.display`), and `_clean_display`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DisplaySettings {
    pub external_color: String,
    pub material_boundary_color: String,
    pub water_table_color: String,
    pub show_vertices: bool,
    pub line_width: i32,
    pub show_ruler: bool,
    pub show_grid: bool,
    pub grid_spacing: f64,
    pub fill_materials: bool,
    pub show_slope_limits: bool,
    pub show_slices: bool,
    pub slice_fill_color: String,
    pub show_lines_to_center: bool,
    pub show_fs_text: bool,
    pub show_all_surfaces: bool,
    pub show_fs_contours: bool,
    pub critical_dashed: bool,
    pub show_legend: bool,
    pub show_fs_legend: bool,
    pub material_labels: String,
    pub label_size: i32,
    pub show_control_points: bool,
    /// Unknown options from other versions are preserved as stored (`_clean_display`).
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            external_color: "#606060".to_string(),
            material_boundary_color: "#808080".to_string(),
            water_table_color: "#1f5fd1".to_string(),
            show_vertices: true,
            line_width: 2,
            show_ruler: true,
            show_grid: true,
            grid_spacing: 1.0,
            fill_materials: true,
            show_slope_limits: true,
            show_slices: false,
            slice_fill_color: "#f6d65a".to_string(),
            show_lines_to_center: true,
            show_fs_text: true,
            show_all_surfaces: false,
            show_fs_contours: true,
            critical_dashed: true,
            show_legend: true,
            show_fs_legend: true,
            material_labels: "none".to_string(),
            label_size: 8,
            show_control_points: false,
            extra: IndexMap::new(),
        }
    }
}

impl<'de> Deserialize<'de> for DisplaySettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct DisplayVisitor;

        impl<'de> Visitor<'de> for DisplayVisitor {
            type Value = DisplaySettings;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a display settings JSON object")
            }

            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut d = DisplaySettings::default();
                while let Some((key, val)) = map.next_entry::<String, Value>()? {
                    match key.as_str() {
                        "external_color" => {
                            if let Some(s) = val.as_str() {
                                d.external_color = s.to_string();
                            }
                        }
                        "material_boundary_color" => {
                            if let Some(s) = val.as_str() {
                                d.material_boundary_color = s.to_string();
                            }
                        }
                        "water_table_color" => {
                            if let Some(s) = val.as_str() {
                                d.water_table_color = s.to_string();
                            }
                        }
                        "slice_fill_color" => {
                            if let Some(s) = val.as_str() {
                                d.slice_fill_color = s.to_string();
                            }
                        }
                        "material_labels" => {
                            if let Some(s) = val.as_str() {
                                d.material_labels = s.to_string();
                            }
                        }
                        "show_vertices" => {
                            if let Some(b) = val.as_bool() {
                                d.show_vertices = b;
                            }
                        }
                        "show_ruler" => {
                            if let Some(b) = val.as_bool() {
                                d.show_ruler = b;
                            }
                        }
                        "show_grid" => {
                            if let Some(b) = val.as_bool() {
                                d.show_grid = b;
                            }
                        }
                        "fill_materials" => {
                            if let Some(b) = val.as_bool() {
                                d.fill_materials = b;
                            }
                        }
                        "show_slope_limits" => {
                            if let Some(b) = val.as_bool() {
                                d.show_slope_limits = b;
                            }
                        }
                        "show_slices" => {
                            if let Some(b) = val.as_bool() {
                                d.show_slices = b;
                            }
                        }
                        "show_lines_to_center" => {
                            if let Some(b) = val.as_bool() {
                                d.show_lines_to_center = b;
                            }
                        }
                        "show_fs_text" => {
                            if let Some(b) = val.as_bool() {
                                d.show_fs_text = b;
                            }
                        }
                        "show_all_surfaces" => {
                            if let Some(b) = val.as_bool() {
                                d.show_all_surfaces = b;
                            }
                        }
                        "show_fs_contours" => {
                            if let Some(b) = val.as_bool() {
                                d.show_fs_contours = b;
                            }
                        }
                        "critical_dashed" => {
                            if let Some(b) = val.as_bool() {
                                d.critical_dashed = b;
                            }
                        }
                        "show_legend" => {
                            if let Some(b) = val.as_bool() {
                                d.show_legend = b;
                            }
                        }
                        "show_fs_legend" => {
                            if let Some(b) = val.as_bool() {
                                d.show_fs_legend = b;
                            }
                        }
                        "show_control_points" => {
                            if let Some(b) = val.as_bool() {
                                d.show_control_points = b;
                            }
                        }
                        "line_width" => {
                            if let Ok(i) = value_to_i64::<M::Error>(&val, "line_width") {
                                if i >= 1 && i <= i32::MAX as i64 {
                                    d.line_width = i as i32;
                                }
                            }
                        }
                        "label_size" => {
                            if let Ok(i) = value_to_i64::<M::Error>(&val, "label_size") {
                                if i >= 1 && i <= i32::MAX as i64 {
                                    d.label_size = i as i32;
                                }
                            }
                        }
                        "grid_spacing" => {
                            if let Ok(f) = value_to_f64::<M::Error>(&val, "grid_spacing") {
                                if f > 0.0 {
                                    d.grid_spacing = f;
                                }
                            }
                        }
                        _ => {
                            d.extra.insert(key, val);
                        }
                    }
                }
                Ok(d)
            }
        }

        deserializer.deserialize_map(DisplayVisitor)
    }
}
