//! Root `Project` model (`.slp.json` v1/v2/v3/v4), lossless serialization, atomic file I/O,
//! version 1 layer-stack migration, and full engineering validation.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use indexmap::IndexMap;
use serde::de::{self, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::annotations::Annotation;
use crate::error::{CoreError, Result};
use crate::geometry::{GeometrySpec, MaterialAssignment};
use crate::loads::{
    FacingPlacement, FacingType, Load, SupportPattern, SupportPlacement, SupportType,
};
use crate::materials::MaterialSpec;
use crate::math::{interp_polyline_y, is_strictly_increasing_x, Point2};
use crate::methods::LemMethod;
use crate::serde_helpers::{value_to_f64, value_to_i64, value_to_usize};
use crate::settings::{
    AdvancedSettings, DisplaySettings, GeneralSettings, GroundwaterMethod, GroundwaterSettings,
    MethodSettings, ProjectSummary, SeismicSettings, SettingsSpec, SurfaceSettings, SurfaceType,
};

/// Canonical project format tag written to every saved project.
pub const FORMAT: &str = "slipsurface2d";

/// Maximum project schema version supported.
pub const VERSION: u32 = 4;

/// Maximum accepted `.slp.json` size (16 MiB). Prevents a damaged or hostile file from forcing a
/// huge allocation before validation can run.
pub const MAX_PROJECT_BYTES: u64 = 16 * 1024 * 1024;

/// Reasonable upper bounds for search/solver settings loaded from a project file.
pub const MAX_N_SLICES: usize = 1_000;
pub const MAX_N_CTRL: usize = 128;
pub const MAX_ITERATIONS: usize = 100_000;

/// Default written schema version unless v4 features (staged B-bar loading or SHANSEP OCR profile) are used.
pub const BASE_VERSION: u32 = 3;

/// Complete SlipSurface2D project model.
///
/// JSON serialization/deserialization uses the `.slp.json` nested `"geometry"` and `"settings"` wire schema (plus v1 migration).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Project {
    pub summary: ProjectSummary,
    pub materials: Vec<MaterialSpec>,
    pub external: Vec<Point2>,
    pub material_boundaries: Vec<Vec<Point2>>,
    pub water_table: Option<Vec<Point2>>,
    pub tension_crack: Option<Vec<Point2>>,
    pub assignments: Vec<MaterialAssignment>,
    pub general: GeneralSettings,
    pub methods: MethodSettings,
    pub groundwater: GroundwaterSettings,
    pub seismic: SeismicSettings,
    pub advanced: AdvancedSettings,
    pub surfaces: SurfaceSettings,
    pub loads: Vec<Load>,
    pub support_types: Vec<SupportType>,
    pub supports: Vec<SupportPlacement>,
    pub support_patterns: Vec<SupportPattern>,
    pub facing_types: Vec<FacingType>,
    pub facings: Vec<FacingPlacement>,
    pub annotations: Vec<Annotation>,
    pub result_annotations: Vec<Annotation>,
    pub display: DisplaySettings,
    /// Unknown top-level keys (plus nested `geometry_extra` / `settings_extra`) kept for lossless round-tripping.
    pub extra: IndexMap<String, Value>,
    pub geometry_extra: IndexMap<String, Value>,
    pub settings_extra: IndexMap<String, Value>,
}

/// Wire struct defining the `.slp.json` field ordering.
#[derive(Serialize)]
struct ProjectWireOut<'a> {
    format: &'static str,
    version: u32,
    summary: &'a ProjectSummary,
    materials: &'a [MaterialSpec],
    geometry: GeometryWireOut<'a>,
    settings: SettingsWireOut<'a>,
    surfaces: &'a SurfaceSettings,
    loads: &'a [Load],
    support_types: &'a [SupportType],
    supports: &'a [SupportPlacement],
    support_patterns: &'a [SupportPattern],
    facing_types: &'a [FacingType],
    facings: &'a [FacingPlacement],
    annotations: &'a [Annotation],
    result_annotations: &'a [Annotation],
    display: &'a DisplaySettings,
    #[serde(flatten)]
    extra: &'a IndexMap<String, Value>,
}

#[derive(Serialize)]
struct GeometryWireOut<'a> {
    external: &'a [Point2],
    material_boundaries: &'a [Vec<Point2>],
    water_table: &'a Option<Vec<Point2>>,
    tension_crack: &'a Option<Vec<Point2>>,
    assignments: &'a [MaterialAssignment],
    #[serde(flatten)]
    extra: &'a IndexMap<String, Value>,
}

#[derive(Serialize)]
struct SettingsWireOut<'a> {
    general: &'a GeneralSettings,
    methods: &'a MethodSettings,
    groundwater: &'a GroundwaterSettings,
    seismic: &'a SeismicSettings,
    advanced: &'a AdvancedSettings,
    #[serde(flatten)]
    extra: &'a IndexMap<String, Value>,
}

impl Project {
    /// Project title shortcut (`self.summary.title`).
    #[inline]
    pub fn name(&self) -> &str {
        &self.summary.title
    }

    /// True if the external boundary has at least 3 vertices.
    #[inline]
    pub fn has_geometry(&self) -> bool {
        self.external.len() >= 3
    }

    /// Material names in declaration order.
    pub fn material_names(&self) -> Vec<&str> {
        self.materials.iter().map(|m| m.name.as_str()).collect()
    }

    /// Look up a `MaterialSpec` by name.
    pub fn material(&self, name: &str) -> Option<&MaterialSpec> {
        self.materials.iter().find(|m| m.name == name)
    }

    /// Map of `material_name -> hex_color`.
    pub fn colors(&self) -> IndexMap<String, String> {
        self.materials
            .iter()
            .map(|m| (m.name.clone(), m.color.clone()))
            .collect()
    }

    /// Look up a `SupportType` by name.
    pub fn support_type(&self, name: &str) -> Option<&SupportType> {
        self.support_types.iter().find(|t| t.name == name)
    }

    /// Look up a `FacingType` by name.
    pub fn facing_type(&self, name: &str) -> Option<&FacingType> {
        self.facing_types.iter().find(|t| t.name == name)
    }

    /// Computed schema version written on save (`3`, or `4` when B-bar staged loading or SHANSEP OCR profile is used).
    pub fn file_version(&self) -> u32 {
        let staged = self.materials.iter().any(|m| m.bbar > 0.0)
            && self.materials.iter().any(|m| m.excess_load);
        let profile = self
            .materials
            .iter()
            .any(MaterialSpec::uses_shansep_ocr_profile);
        if staged || profile {
            VERSION
        } else {
            BASE_VERSION
        }
    }

    /// Comparable solver inputs excluding presentation-only edits (`summary`, `display`, `annotations`,
    /// `result_annotations`, and `color` keys on materials, support types, and facing types).
    pub fn analysis_inputs(&self) -> Result<Value> {
        let mut v = self.to_json_value()?;
        if let Some(obj) = v.as_object_mut() {
            for key in ["summary", "display", "annotations", "result_annotations"] {
                obj.remove(key);
            }
            for arr_key in ["materials", "support_types", "facing_types"] {
                if let Some(arr) = obj.get_mut(arr_key).and_then(Value::as_array_mut) {
                    for item in arr {
                        if let Some(m) = item.as_object_mut() {
                            m.remove("color");
                        }
                    }
                }
            }
        }
        Ok(v)
    }

    /// Rename material `index` and update every region assignment that refers to it.
    ///
    /// Empty names and names of other materials are rejected and leave the project unchanged:
    /// assignments refer to materials by name, so a shared name would merge them for good.
    pub fn rename_material(&mut self, index: usize, new_name: &str) -> Result<()> {
        if new_name.trim().is_empty() {
            return Err(CoreError::validation("A material name is required."));
        }
        let taken = |(i, m): (usize, &MaterialSpec)| i != index && m.name == new_name;
        if self.materials.iter().enumerate().any(taken) {
            return Err(CoreError::validation("Material names must be unique."));
        }
        let Some(material) = self.materials.get_mut(index) else {
            return Err(CoreError::validation("The material does not exist."));
        };
        let old_name = std::mem::replace(&mut material.name, new_name.to_string());
        // With a duplicated old name, the assignments stay with the material that keeps it.
        if self.material(&old_name).is_some() {
            return Ok(());
        }
        for a in &mut self.assignments {
            if a.material == old_name {
                a.material = new_name.to_string();
            }
        }
        Ok(())
    }

    /// Delete material `index` with its region assignments; returns how many were removed.
    /// Regions left without an assignment use the first material.
    pub fn remove_material(&mut self, index: usize) -> usize {
        if index >= self.materials.len() {
            return 0;
        }
        let name = self.materials.remove(index).name;
        if self.material(&name).is_some() {
            return 0;
        }
        let before = self.assignments.len();
        self.assignments.retain(|a| a.material != name);
        before - self.assignments.len()
    }

    /// Structural integrity checks run immediately on file load.
    pub fn validate_structure(&self) -> Result<()> {
        if !self.external.iter().all(|p| p.is_finite()) {
            return Err(CoreError::validation(
                "External boundary: a list of [x, y] pairs is required.",
            ));
        }
        for (i, b) in self.material_boundaries.iter().enumerate() {
            if !b.iter().all(|p| p.is_finite()) {
                return Err(CoreError::validation(format!(
                    "Material boundary {}: a list of [x, y] pairs is required.",
                    i + 1
                )));
            }
        }
        if let Some(wt) = &self.water_table {
            if !wt.iter().all(|p| p.is_finite()) {
                return Err(CoreError::validation(
                    "Water table: a list of [x, y] pairs is required.",
                ));
            }
        }
        if let Some(tc) = &self.tension_crack {
            if !tc.iter().all(|p| p.is_finite()) {
                return Err(CoreError::validation(
                    "Tension crack: a list of [x, y] pairs is required.",
                ));
            }
        }
        for (i, a) in self.annotations.iter().enumerate() {
            a.validate("Note", i + 1)?;
        }
        for (i, a) in self.result_annotations.iter().enumerate() {
            a.validate("Result note", i + 1)?;
        }
        if let Some([a, b]) = self.surfaces.left_range {
            if !a.is_finite() || !b.is_finite() {
                return Err(CoreError::validation(
                    "Left slip limit: a [start, end] pair of numbers is required.",
                ));
            }
        }
        if let Some([a, b]) = self.surfaces.right_range {
            if !a.is_finite() || !b.is_finite() {
                return Err(CoreError::validation(
                    "Right slip limit: a [start, end] pair of numbers is required.",
                ));
            }
        }
        if let Some(us) = &self.surfaces.user_surface {
            if !us.iter().all(|p| p.is_finite()) {
                return Err(CoreError::validation(
                    "User surface: a list of [x, y] pairs is required.",
                ));
            }
        }
        Ok(())
    }

    /// Full engineering & solver validation.
    pub fn validate(&self) -> Result<()> {
        self.validate_structure()?;
        check_finite_json(&self.analysis_inputs()?, "project")?;

        if let Some(circle) = &self.surfaces.user_circle {
            circle.validate()?;
        }
        if self.surfaces.surface_type == SurfaceType::User && self.surfaces.user_circle.is_none() {
            let us = self.surfaces.user_surface.as_deref().unwrap_or(&[]);
            if us.len() < 2 {
                return Err(CoreError::validation(
                    "User surface: at least 2 [x, y] points are required.",
                ));
            }
            if !is_strictly_increasing_x(us) {
                return Err(CoreError::validation(
                    "User surface: points must have strictly increasing x values.",
                ));
            }
        }

        if self.groundwater.gamma_w <= 0.0 || !(0.0..=1.0).contains(&self.groundwater.ru) {
            return Err(CoreError::validation("γw > 0 and 0 ≤ Ru ≤ 1 required."));
        }
        if self.seismic.kh < 0.0 || !(-1.0..=1.0).contains(&self.seismic.kv) {
            return Err(CoreError::validation("kh ≥ 0 and −1 ≤ kv ≤ 1 required."));
        }
        if let Some(m) = self.methods.governing {
            if !self.methods.methods.contains(&m) {
                return Err(CoreError::validation(format!(
                    "The governing method '{}' is not among the selected methods.",
                    m.display_name()
                )));
            }
        }
        if self.methods.tolerance <= 0.0 {
            return Err(CoreError::validation("Solver tolerance must be positive."));
        }
        if self.methods.n_slices < 3 {
            return Err(CoreError::validation(
                "Number of slices: an integer of at least 3 is required.",
            ));
        }
        if self.methods.n_slices > MAX_N_SLICES {
            return Err(CoreError::validation(format!(
                "Number of slices must not exceed {MAX_N_SLICES}.",
            )));
        }
        if self.methods.max_iter < 1 {
            return Err(CoreError::validation(
                "Number of iterations: an integer of at least 1 is required.",
            ));
        }
        if self.methods.max_iter > MAX_ITERATIONS {
            return Err(CoreError::validation(format!(
                "Number of iterations must not exceed {MAX_ITERATIONS}.",
            )));
        }
        if self.surfaces.n_ctrl < 2 {
            return Err(CoreError::validation(
                "Number of control points: an integer of at least 2 is required.",
            ));
        }
        if self.surfaces.n_ctrl > MAX_N_CTRL {
            return Err(CoreError::validation(format!(
                "Number of control points must not exceed {MAX_N_CTRL}.",
            )));
        }
        if !(0.0..=1.0).contains(&self.methods.f_start)
            || !(0.0..=1.0).contains(&self.methods.f_end)
        {
            return Err(CoreError::validation(
                "Interslice function end values must be between 0 and 1.",
            ));
        }
        if self.advanced.min_depth < 0.0 {
            return Err(CoreError::validation("Minimum depth cannot be negative."));
        }

        for (i, ld) in self.loads.iter().enumerate() {
            ld.validate(i + 1)?;
        }

        if self.materials.is_empty() {
            return Err(CoreError::validation("Define at least one material."));
        }
        let mut mat_names = HashSet::with_capacity(self.materials.len());
        for m in &self.materials {
            if !mat_names.insert(m.name.as_str()) {
                return Err(CoreError::validation("Material names must be unique."));
            }
        }
        for m in &self.materials {
            m.validate()?;
        }
        for a in &self.assignments {
            if !mat_names.contains(a.material.as_str()) {
                return Err(CoreError::validation(format!(
                    "Assigned material '{}' is not defined.",
                    a.material
                )));
            }
        }

        if let Some(tc) = &self.tension_crack {
            if !tc.is_empty() {
                let mut xs: Vec<f64> = tc.iter().map(|p| p.x).collect();
                xs.sort_by(|a, b| a.total_cmp(b));
                if xs.len() < 2 || xs.windows(2).any(|w| w[1] <= w[0]) {
                    return Err(CoreError::validation(
                        "The tension crack line needs at least 2 points with different x values.",
                    ));
                }
            }
        }
        if !(0.0..=1.0).contains(&self.groundwater.crack_water) {
            return Err(CoreError::validation(
                "The crack water ratio must be between 0 and 1.",
            ));
        }
        if !(self.advanced.m_alpha_min > 0.0 && self.advanced.m_alpha_min <= 1.0) {
            return Err(CoreError::validation(
                "The mα threshold must be between 0 and 1.",
            ));
        }
        if self.advanced.e_max_ratio < 1.0 {
            return Err(CoreError::validation(
                "The maximum E ratio must be at least 1.",
            ));
        }

        let mut sup_names = HashSet::with_capacity(self.support_types.len());
        for st in &self.support_types {
            if !sup_names.insert(st.name.as_str()) {
                return Err(CoreError::validation("Support type names must be unique."));
            }
            st.validate()?;
        }
        for sp in &self.supports {
            if !sup_names.contains(sp.support_type.as_str()) {
                return Err(CoreError::validation(format!(
                    "Support type '{}' is not defined.",
                    sp.support_type
                )));
            }
        }
        for pt in &self.support_patterns {
            if !sup_names.contains(pt.support_type.as_str()) {
                return Err(CoreError::validation(format!(
                    "Support type '{}' is not defined.",
                    pt.support_type
                )));
            }
        }
        for (i, sp) in self.supports.iter().enumerate() {
            if sp.a.distance_to(sp.b) <= 1e-9 {
                return Err(CoreError::validation(format!(
                    "Support {}: head and end points must not coincide.",
                    i + 1
                )));
            }
        }
        for (i, pt) in self.support_patterns.iter().enumerate() {
            if pt.spacing <= 0.0 || pt.length <= 0.0 {
                return Err(CoreError::validation(
                    "Bolt pattern: spacing and length must be positive.",
                ));
            }
            if pt.offset < 0.0 {
                return Err(CoreError::validation(format!(
                    "Bolt pattern {}: offset must not be negative.",
                    i + 1
                )));
            }
            if !(-90.0..=90.0).contains(&pt.angle) {
                return Err(CoreError::validation(format!(
                    "Bolt pattern {}: inclination must be between -90° and 90°.",
                    i + 1
                )));
            }
            if pt.p1.distance_to(pt.p2) <= 1e-9 {
                return Err(CoreError::validation(format!(
                    "Bolt pattern {}: start and end points must not coincide.",
                    i + 1
                )));
            }
        }

        let mut fac_names = HashSet::with_capacity(self.facing_types.len());
        for ft in &self.facing_types {
            if !fac_names.insert(ft.name.as_str()) {
                return Err(CoreError::validation("Facing type names must be unique."));
            }
            ft.validate()?;
        }
        for (i, f) in self.facings.iter().enumerate() {
            if !fac_names.contains(f.facing_type.as_str()) {
                return Err(CoreError::validation(format!(
                    "Facing type '{}' is not defined.",
                    f.facing_type
                )));
            }
            if (f.x2 - f.x1).abs() <= 1e-9 {
                return Err(CoreError::validation(format!(
                    "Facing {}: horizontal span must be positive.",
                    i + 1
                )));
            }
        }

        Ok(())
    }

    /// Convert to a `serde_json::Value` in the `.slp.json` schema.
    pub fn to_json_value(&self) -> Result<Value> {
        Ok(serde_json::to_value(self)?)
    }

    /// Serialize to pretty-printed UTF-8 JSON (2-space indent, matching `Project.save`).
    pub fn to_json_string_pretty(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Parse a `Project` from a `serde_json::Value` (supports format v1, v2, v3, v4).
    pub fn from_json_value(val: Value) -> Result<Self> {
        let obj = val.as_object().ok_or(CoreError::InvalidFormat)?;
        let fmt = obj.get("format").and_then(Value::as_str);
        if fmt != Some(FORMAT) {
            return Err(CoreError::InvalidFormat);
        }
        let ver_val = obj.get("version").ok_or(CoreError::InvalidVersion)?;
        let ver = value_to_i64::<serde_json::Error>(ver_val, "version")
            .map_err(|_| CoreError::InvalidVersion)?;
        if ver < 1 {
            return Err(CoreError::InvalidVersion);
        }
        if ver > VERSION as i64 {
            return Err(CoreError::NewerVersion {
                found: ver,
                max_supported: VERSION,
            });
        }

        let project = if ver == 1 {
            from_v1_object(obj)?
        } else {
            from_current_object(obj)?
        };
        project.validate_structure()?;
        Ok(project)
    }

    /// Parse a `Project` from a JSON string.
    pub fn from_json_str(s: &str) -> Result<Self> {
        if s.len() as u64 > MAX_PROJECT_BYTES {
            return Err(CoreError::validation(format!(
                "Project files larger than {} MiB are not accepted.",
                MAX_PROJECT_BYTES / (1024 * 1024)
            )));
        }
        let val: Value = serde_json::from_str(s)?;
        Self::from_json_value(val)
    }

    /// Load a `.slp.json` file from disk.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let size = fs::metadata(path)?.len();
        if size > MAX_PROJECT_BYTES {
            return Err(CoreError::validation(format!(
                "{} is {:.1} MiB; project files larger than {} MiB are not accepted.",
                path.display(),
                size as f64 / (1024.0 * 1024.0),
                MAX_PROJECT_BYTES / (1024 * 1024)
            )));
        }
        let content = fs::read_to_string(path)?;
        Self::from_json_str(&content)
    }

    /// Atomically save a `.slp.json` file to disk via a temporary file + `sync_all` + rename
    ///.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let payload = self.to_json_string_pretty()?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("project.slp.json");

        let mut tmp = tempfile::Builder::new()
            .prefix(&format!(".{file_name}."))
            .suffix(".tmp")
            .tempfile_in(parent)?;
        tmp.write_all(payload.as_bytes())?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(path).map_err(|e| CoreError::Io(e.error))?;
        Ok(())
    }
}

impl Serialize for Project {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let wire = ProjectWireOut {
            format: FORMAT,
            version: self.file_version(),
            summary: &self.summary,
            materials: &self.materials,
            geometry: GeometryWireOut {
                external: &self.external,
                material_boundaries: &self.material_boundaries,
                water_table: &self.water_table,
                tension_crack: &self.tension_crack,
                assignments: &self.assignments,
                extra: &self.geometry_extra,
            },
            settings: SettingsWireOut {
                general: &self.general,
                methods: &self.methods,
                groundwater: &self.groundwater,
                seismic: &self.seismic,
                advanced: &self.advanced,
                extra: &self.settings_extra,
            },
            surfaces: &self.surfaces,
            loads: &self.loads,
            support_types: &self.support_types,
            supports: &self.supports,
            support_patterns: &self.support_patterns,
            facing_types: &self.facing_types,
            facings: &self.facings,
            annotations: &self.annotations,
            result_annotations: &self.result_annotations,
            display: &self.display,
            extra: &self.extra,
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Project {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let val = Value::deserialize(deserializer)?;
        Project::from_json_value(val).map_err(de::Error::custom)
    }
}

fn check_finite_json(val: &Value, path: &str) -> Result<()> {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                check_finite_json(v, &format!("{path}.{k}"))?;
            }
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                check_finite_json(v, &format!("{path}[{i}]"))?;
            }
        }
        Value::Number(n) => {
            let ok = n.as_f64().is_some_and(f64::is_finite);
            if !ok {
                return Err(CoreError::validation(format!(
                    "{path}: a finite number is required."
                )));
            }
        }
        _ => {}
    }
    Ok(())
}

fn parse_opt_field<T: for<'de> Deserialize<'de> + Default>(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<T> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(T::default()),
        Some(v) => {
            serde_json::from_value(v.clone()).map_err(|e| CoreError::damaged(format!("{key}: {e}")))
        }
    }
}

fn from_current_object(obj: &serde_json::Map<String, Value>) -> Result<Project> {
    if let Some(g) = obj.get("geometry") {
        if !g.is_null() && !g.is_object() {
            return Err(CoreError::damaged("geometry must be an object"));
        }
    }
    if let Some(s) = obj.get("settings") {
        if !s.is_null() && !s.is_object() {
            return Err(CoreError::damaged("settings must be an object"));
        }
    }
    if let Some(d) = obj.get("display") {
        if !d.is_null() && !d.is_object() {
            return Err(CoreError::damaged("display must be an object"));
        }
    }

    let summary: ProjectSummary = parse_opt_field(obj, "summary")?;
    let materials: Vec<MaterialSpec> = parse_opt_field(obj, "materials")?;
    let geom: GeometrySpec = parse_opt_field(obj, "geometry")?;
    let settings: SettingsSpec = parse_opt_field(obj, "settings")?;
    let surfaces: SurfaceSettings = parse_opt_field(obj, "surfaces")?;
    let loads: Vec<Load> = parse_opt_field(obj, "loads")?;
    let support_types: Vec<SupportType> = parse_opt_field(obj, "support_types")?;
    let supports: Vec<SupportPlacement> = parse_opt_field(obj, "supports")?;
    let support_patterns: Vec<SupportPattern> = parse_opt_field(obj, "support_patterns")?;
    let facing_types: Vec<FacingType> = parse_opt_field(obj, "facing_types")?;
    let facings: Vec<FacingPlacement> = parse_opt_field(obj, "facings")?;
    let annotations: Vec<Annotation> = parse_opt_field(obj, "annotations")?;
    let result_annotations: Vec<Annotation> = parse_opt_field(obj, "result_annotations")?;
    let display: DisplaySettings = parse_opt_field(obj, "display")?;

    let known = [
        "format",
        "version",
        "summary",
        "materials",
        "geometry",
        "settings",
        "surfaces",
        "loads",
        "support_types",
        "supports",
        "support_patterns",
        "facing_types",
        "facings",
        "annotations",
        "result_annotations",
        "display",
    ];
    let mut extra = IndexMap::new();
    for (k, v) in obj {
        if !known.contains(&k.as_str()) {
            extra.insert(k.clone(), v.clone());
        }
    }

    Ok(Project {
        summary,
        materials,
        external: geom.external,
        material_boundaries: geom.material_boundaries,
        water_table: geom.water_table,
        tension_crack: geom.tension_crack,
        assignments: geom.assignments,
        general: settings.general,
        methods: settings.methods,
        groundwater: settings.groundwater,
        seismic: settings.seismic,
        advanced: settings.advanced,
        surfaces,
        loads,
        support_types,
        supports,
        support_patterns,
        facing_types,
        facings,
        annotations,
        result_annotations,
        display,
        extra,
        geometry_extra: geom.extra,
        settings_extra: settings.extra,
    })
}

/// Convert a version 1 project (`ground surface + bottom + layer stack`) into Slide2-style boundaries
///.
fn from_v1_object(obj: &serde_json::Map<String, Value>) -> Result<Project> {
    let g = obj
        .get("geometry")
        .and_then(Value::as_object)
        .ok_or_else(|| CoreError::damaged("v1 project missing geometry object"))?;

    let surface: Vec<Point2> = serde_json::from_value(
        g.get("surface")
            .cloned()
            .ok_or_else(|| CoreError::damaged("v1 geometry missing surface"))?,
    )
    .map_err(|e| CoreError::damaged(format!("v1 surface: {e}")))?;

    if surface.len() < 2 || !is_strictly_increasing_x(&surface) {
        return Err(CoreError::validation(
            "The ground surface needs at least 2 points in increasing x order.",
        ));
    }

    let bottom_val = g
        .get("bottom")
        .ok_or_else(|| CoreError::damaged("v1 geometry missing bottom"))?;
    let bottom = value_to_f64::<serde_json::Error>(bottom_val, "geometry.bottom")
        .map_err(|e| CoreError::damaged(e.to_string()))?;
    let min_surf_y = surface.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    if bottom >= min_surf_y {
        return Err(CoreError::validation(
            "The model base must lie below the lowest point of the ground surface.",
        ));
    }

    let layers_arr = g
        .get("layers")
        .and_then(Value::as_array)
        .ok_or_else(|| CoreError::damaged("v1 geometry missing layers"))?;
    if layers_arr.is_empty() {
        return Err(CoreError::validation("At least one layer is required."));
    }

    let x0 = surface[0].x;
    let x1 = surface[surface.len() - 1].x;

    // External boundary: [(x0, bottom), (x1, bottom), ...surface.rev()]
    let mut external = Vec::with_capacity(surface.len() + 2);
    external.push(Point2::new(x0, bottom));
    external.push(Point2::new(x1, bottom));
    for p in surface.iter().rev() {
        external.push(*p);
    }

    let mut layer_mats: Vec<String> = Vec::with_capacity(layers_arr.len());
    let mut material_boundaries: Vec<Vec<Point2>> = Vec::new();

    for (i, lay_val) in layers_arr.iter().enumerate() {
        let lay = lay_val
            .as_object()
            .ok_or_else(|| CoreError::damaged("v1 layer must be an object"))?;
        let mat_name = lay
            .get("material")
            .and_then(Value::as_str)
            .ok_or_else(|| CoreError::damaged("v1 layer missing material name"))?
            .to_string();
        layer_mats.push(mat_name);

        if i > 0 {
            let top_val = lay
                .get("top")
                .cloned()
                .ok_or_else(|| CoreError::damaged(format!("Layer {}: missing top", i + 1)))?;
            let mut line: Vec<Point2> = serde_json::from_value(top_val)
                .map_err(|e| CoreError::damaged(format!("Layer {} top: {e}", i + 1)))?;
            if line.len() < 2 {
                return Err(CoreError::validation(format!(
                    "Layer {}: the top boundary needs at least 2 points.",
                    i + 1
                )));
            }
            line.sort_by(|a, b| a.x.total_cmp(&b.x));
            if line[0].x > x0 {
                line.insert(0, Point2::new(x0, line[0].y));
            }
            if line[line.len() - 1].x < x1 {
                let last_y = line[line.len() - 1].y;
                line.push(Point2::new(x1, last_y));
            }
            material_boundaries.push(line);
        }
    }

    // Build interior representative assignment point per non-empty layer zone
    let mut assignments = Vec::new();
    let n_samples = 201usize;
    for (i, mat_name) in layer_mats.iter().enumerate() {
        let mut best_thick = 0.0_f64;
        let mut best_pt: Option<Point2> = None;
        for k in 1..n_samples - 1 {
            let t = k as f64 / (n_samples - 1) as f64;
            let x = x0 + t * (x1 - x0);
            let y_surf = interp_polyline_y(&surface, x);
            let y_top = if i == 0 {
                y_surf
            } else {
                interp_polyline_y(&material_boundaries[i - 1], x).min(y_surf)
            };
            let mut y_bot = bottom;
            for deeper_line in material_boundaries.iter().skip(i) {
                y_bot = y_bot.max(interp_polyline_y(deeper_line, x));
            }
            let thick = y_top - y_bot;
            if thick > best_thick {
                best_thick = thick;
                best_pt = Some(Point2::new(x, 0.5 * (y_top + y_bot)));
            }
        }
        if let Some(pt) = best_pt.filter(|_| best_thick > 1e-6) {
            assignments.push(MaterialAssignment::new(pt, mat_name.clone()));
        }
    }

    let mut materials: Vec<MaterialSpec> = Vec::new();
    if let Some(mats_arr) = obj.get("materials").and_then(Value::as_array) {
        for mv in mats_arr {
            let mut spec: MaterialSpec = serde_json::from_value(mv.clone())
                .map_err(|e| CoreError::damaged(format!("v1 material: {e}")))?;
            let raw_obj = mv.as_object();
            let g_val = raw_obj
                .and_then(|o| o.get("gamma"))
                .and_then(Value::as_f64)
                .unwrap_or(spec.gamma);
            let gs_val = raw_obj
                .and_then(|o| o.get("gamma_sat"))
                .and_then(Value::as_f64)
                .unwrap_or(spec.gamma);
            spec.use_sat = (gs_val - g_val).abs() > 0.0;
            materials.push(spec);
        }
    }

    let title = obj
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Model")
        .to_string();

    let mut p = Project {
        summary: ProjectSummary {
            title,
            ..ProjectSummary::default()
        },
        materials,
        external,
        material_boundaries,
        assignments,
        ..Project::default()
    };

    if let Some(w) = obj.get("water").and_then(Value::as_object) {
        let enabled = w.get("enabled").and_then(Value::as_bool).unwrap_or(false);
        if enabled {
            if let Some(pts_val) = w.get("points") {
                if !pts_val.is_null() {
                    let pts: Vec<Point2> = serde_json::from_value(pts_val.clone())
                        .map_err(|e| CoreError::damaged(format!("v1 water.points: {e}")))?;
                    if !pts.is_empty() {
                        p.water_table = Some(pts);
                    }
                }
            }
        } else if w.contains_key("enabled") {
            p.groundwater.method = GroundwaterMethod::None;
        }
        if let Some(gw_val) = w.get("gamma_w") {
            if !gw_val.is_null() {
                p.groundwater.gamma_w = value_to_f64::<serde_json::Error>(gw_val, "water.gamma_w")
                    .map_err(|e| CoreError::damaged(e.to_string()))?;
            }
        }
    }

    if let Some(a) = obj.get("analysis").and_then(Value::as_object) {
        if let Some(m_str) = a.get("method").and_then(Value::as_str) {
            if let Some(m) = LemMethod::from_key(m_str) {
                p.methods.methods = vec![m];
            }
        }
        if let Some(ns_val) = a.get("n_slices") {
            if ns_val.is_boolean() {
                return Err(CoreError::validation("n_slices must be an integer."));
            }
            if !ns_val.is_null() {
                p.methods.n_slices = value_to_usize::<serde_json::Error>(ns_val, "n_slices")
                    .map_err(|e| CoreError::validation(e.to_string()))?;
            }
        }
        if let Some(st_str) = a.get("surface_type").and_then(Value::as_str) {
            match st_str {
                "circular" => p.surfaces.surface_type = SurfaceType::Circular,
                "noncircular" => p.surfaces.surface_type = SurfaceType::Noncircular,
                "user" => p.surfaces.surface_type = SurfaceType::User,
                _ => {}
            }
        }
        if let Some(nc_val) = a.get("n_ctrl") {
            if !nc_val.is_null() && !nc_val.is_boolean() {
                p.surfaces.n_ctrl = value_to_usize::<serde_json::Error>(nc_val, "n_ctrl")
                    .map_err(|e| CoreError::damaged(e.to_string()))?;
            }
        }
        if let Some(seed_val) = a.get("seed") {
            if !seed_val.is_null() && !seed_val.is_boolean() {
                p.surfaces.seed = value_to_i64::<serde_json::Error>(seed_val, "seed")
                    .map_err(|e| CoreError::damaged(e.to_string()))?;
            }
        }
        if let Some(er) = a.get("exit_range") {
            if !er.is_null() {
                let pt: Point2 = serde_json::from_value(er.clone())
                    .map_err(|e| CoreError::damaged(format!("exit_range: {e}")))?;
                p.surfaces.left_range = Some([pt.x, pt.y]);
            }
        }
        if let Some(enr) = a.get("entry_range") {
            if !enr.is_null() {
                let pt: Point2 = serde_json::from_value(enr.clone())
                    .map_err(|e| CoreError::damaged(format!("entry_range: {e}")))?;
                p.surfaces.right_range = Some([pt.x, pt.y]);
            }
        }
        if let Some(show_top) = a.get("show_top").and_then(Value::as_bool) {
            p.display.show_all_surfaces = show_top;
        }
    }

    Ok(p)
}
