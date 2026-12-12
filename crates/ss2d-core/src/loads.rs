//! External loads, 7 support reinforcement kinds, bolt/pile patterns, shotcrete + wire-mesh facings,
//! and tension-crack / support-force result records.

use std::fmt;

use indexmap::IndexMap;
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::math::Point2;
use crate::serde_helpers::{null_as_default, value_to_f64};

/// Distributed load direction (`"vertical"` or `"normal"`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LoadOrientation {
    #[default]
    #[serde(rename = "vertical")]
    Vertical,
    #[serde(rename = "normal")]
    Normal,
}

impl LoadOrientation {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Vertical => "vertical",
            Self::Normal => "normal",
        }
    }
}

fn default_line_angle() -> f64 {
    270.0
}

fn de_line_angle<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_line_angle(), "Load.angle")
}

/// External surface load (`Project.loads[i]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Load {
    /// Distributed pressure `q1 -> q2` [kPa] between `points[0]` and `points[1]`.
    #[serde(rename = "distributed")]
    Distributed {
        points: [Point2; 2],
        q: [f64; 2],
        #[serde(default, deserialize_with = "null_as_default")]
        orientation: LoadOrientation,
        #[serde(flatten)]
        extra: IndexMap<String, Value>,
    },
    /// Point / line load `magnitude` [kN/m] at `point`, `angle` degrees CCW from `+x` (270° = down).
    #[serde(rename = "line")]
    Line {
        point: Point2,
        magnitude: f64,
        #[serde(default = "default_line_angle", deserialize_with = "de_line_angle")]
        angle: f64,
        #[serde(flatten)]
        extra: IndexMap<String, Value>,
    },
}

impl Load {
    pub fn distributed(
        p1: Point2,
        p2: Point2,
        q1: f64,
        q2: f64,
        orientation: LoadOrientation,
    ) -> Self {
        Self::Distributed {
            points: [p1, p2],
            q: [q1, q2],
            orientation,
            extra: IndexMap::new(),
        }
    }

    pub fn line(point: Point2, magnitude: f64, angle: f64) -> Self {
        Self::Line {
            point,
            magnitude,
            angle,
            extra: IndexMap::new(),
        }
    }

    /// Validate load geometry and finiteness.
    pub fn validate(&self, index_1based: usize) -> Result<()> {
        let label = format!("Load {index_1based}");
        match self {
            Self::Distributed { points, q, .. } => {
                if !points[0].is_finite()
                    || !points[1].is_finite()
                    || !q[0].is_finite()
                    || !q[1].is_finite()
                {
                    return Err(CoreError::validation(format!(
                        "{label}: invalid load data (load values must be finite)."
                    )));
                }
                if points[0].x == points[1].x {
                    return Err(CoreError::validation(format!(
                        "{label}: invalid load data (distributed load horizontal length must be positive)."
                    )));
                }
            }
            Self::Line {
                point,
                magnitude,
                angle,
                ..
            } => {
                if !point.is_finite() || !magnitude.is_finite() || !angle.is_finite() {
                    return Err(CoreError::validation(format!(
                        "{label}: invalid load data (load values must be finite)."
                    )));
                }
            }
        }
        Ok(())
    }

    /// `(Fx, Fy)` force components [kN/m] for a `Load::Line` (`None` for `Distributed`).
    pub fn line_force(&self) -> Option<(f64, f64)> {
        match self {
            Self::Line {
                magnitude, angle, ..
            } => {
                let rad = angle.to_radians();
                Some((magnitude * rad.cos(), magnitude * rad.sin()))
            }
            Self::Distributed { .. } => None,
        }
    }
}

/// All 7 reinforcement / support types.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SupportKind {
    #[default]
    #[serde(rename = "end_anchored")]
    EndAnchored,
    #[serde(rename = "grouted_tieback")]
    GroutedTieback,
    #[serde(rename = "soil_nail")]
    SoilNail,
    #[serde(rename = "geotextile")]
    Geotextile,
    #[serde(rename = "geosynthetic")]
    Geosynthetic,
    #[serde(rename = "micro_pile")]
    MicroPile,
    #[serde(rename = "bored_pile")]
    BoredPile,
}

impl SupportKind {
    pub const ALL: [Self; 7] = [
        Self::EndAnchored,
        Self::GroutedTieback,
        Self::SoilNail,
        Self::Geotextile,
        Self::Geosynthetic,
        Self::MicroPile,
        Self::BoredPile,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::EndAnchored => "end_anchored",
            Self::GroutedTieback => "grouted_tieback",
            Self::SoilNail => "soil_nail",
            Self::Geotextile => "geotextile",
            Self::Geosynthetic => "geosynthetic",
            Self::MicroPile => "micro_pile",
            Self::BoredPile => "bored_pile",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::EndAnchored => "End anchored",
            Self::GroutedTieback => "Grouted tieback",
            Self::SoilNail => "Soil nail",
            Self::Geotextile => "Geotextile",
            Self::Geosynthetic => "Geosynthetic",
            Self::MicroPile => "Micro-pile",
            Self::BoredPile => "Bored pile",
        }
    }

    pub const fn formula(self) -> &'static str {
        match self {
            Self::EndAnchored => "T = tensile capacity  (constant while it crosses the slip surface)",
            Self::GroutedTieback => "T = min(tensile, bond strength × min(bond length, L_out))",
            Self::SoilNail => {
                "T = min(tensile, bond strength × L_out, plate + bond strength × L_in)"
            }
            Self::Geotextile => "T = min(tensile strength, pullout strength × min(L_in, L_out))",
            Self::Geosynthetic => {
                "T = min(C·tensile, P_in, P_out);  P = 2·C·∫(adhesion + σv·tan δ) ds,  σv = γ·depth (no pullout at an anchored end)"
            }
            Self::MicroPile | Self::BoredPile => {
                "T = pile shear strength / spacing  (where it crosses the slip surface)"
            }
        }
    }

    pub const fn is_pile(self) -> bool {
        matches!(self, Self::MicroPile | Self::BoredPile)
    }

    pub const fn is_per_meter_sheet(self) -> bool {
        matches!(self, Self::Geotextile | Self::Geosynthetic)
    }

    pub const fn default_orientation(self) -> SupportOrientation {
        if self.is_pile() {
            SupportOrientation::Perpendicular
        } else {
            SupportOrientation::Parallel
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }
}

impl fmt::Display for SupportKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Geosynthetic end-anchorage condition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Anchorage {
    #[default]
    #[serde(rename = "none")]
    None,
    #[serde(rename = "face")]
    Face,
    #[serde(rename = "embedded")]
    Embedded,
    #[serde(rename = "both")]
    Both,
}

impl Anchorage {
    pub const ALL: [Self; 4] = [Self::None, Self::Face, Self::Embedded, Self::Both];

    pub const fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Face => "face",
            Self::Embedded => "embedded",
            Self::Both => "both",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Face => "Slope face",
            Self::Embedded => "Embedded end",
            Self::Both => "Both ends",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.key() == key)
    }
}

/// Force mobilisation convention (`"active"` vs `"passive"` `T / F`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ForceApplication {
    #[default]
    #[serde(rename = "active")]
    Active,
    #[serde(rename = "passive")]
    Passive,
}

impl ForceApplication {
    pub const ALL: [Self; 2] = [Self::Active, Self::Passive];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Passive => "passive",
        }
    }

    pub const fn is_passive(self) -> bool {
        matches!(self, Self::Passive)
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.key() == key)
    }
}

/// Direction of support resisting force at the slip-surface crossing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SupportOrientation {
    #[default]
    #[serde(rename = "parallel")]
    Parallel,
    #[serde(rename = "tangent")]
    Tangent,
    #[serde(rename = "perpendicular")]
    Perpendicular,
}

impl SupportOrientation {
    pub const ALL: [Self; 3] = [Self::Parallel, Self::Tangent, Self::Perpendicular];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Parallel => "parallel",
            Self::Tangent => "tangent",
            Self::Perpendicular => "perpendicular",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|o| o.key() == key)
    }
}

/// Support property definition (18 fields).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SupportType {
    pub name: String,
    pub kind: SupportKind,
    pub spacing: f64,
    pub tensile: f64,
    pub plate: f64,
    pub bond_strength: f64,
    pub bond_length: f64,
    pub pullout: f64,
    pub application: ForceApplication,
    pub orientation: SupportOrientation,
    pub color: String,
    pub length: f64,
    pub coverage: f64,
    pub anchorage: Anchorage,
    pub adhesion: f64,
    pub interface_friction: f64,
    pub overburden_gamma: f64,
    pub pile_shear: f64,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Default for SupportType {
    fn default() -> Self {
        Self {
            name: "Anchor 1".to_string(),
            kind: SupportKind::EndAnchored,
            spacing: 1.5,
            tensile: 200.0,
            plate: 100.0,
            bond_strength: 50.0,
            bond_length: 4.0,
            pullout: 20.0,
            application: ForceApplication::Active,
            orientation: SupportOrientation::Parallel,
            color: "#1f3d7a".to_string(),
            length: 12.0,
            coverage: 100.0,
            anchorage: Anchorage::None,
            adhesion: 0.0,
            interface_friction: 25.0,
            overburden_gamma: 19.0,
            pile_shear: 100.0,
            extra: IndexMap::new(),
        }
    }
}

impl SupportType {
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(CoreError::validation(
                "Support type name must not be empty.",
            ));
        }
        if self.spacing <= 0.0 || self.tensile < 0.0 || self.length <= 0.0 {
            return Err(CoreError::validation(format!(
                "{}: spacing > 0, length > 0 and capacity ≥ 0 required.",
                self.name
            )));
        }
        let bad_bond = if self.kind == SupportKind::GroutedTieback {
            self.bond_length <= 0.0
        } else {
            self.bond_length < 0.0
        };
        if self.plate < 0.0
            || self.bond_strength < 0.0
            || bad_bond
            || self.pullout < 0.0
            || !(self.coverage > 0.0 && self.coverage <= 100.0)
            || self.adhesion < 0.0
            || !(0.0..90.0).contains(&self.interface_friction)
            || self.overburden_gamma <= 0.0
            || self.pile_shear < 0.0
        {
            return Err(CoreError::validation(format!(
                "{}: invalid support strength or geometry parameters.",
                self.name
            )));
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for SupportType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct SupportTypeVisitor;

        impl<'de> Visitor<'de> for SupportTypeVisitor {
            type Value = SupportType;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a SupportType JSON object")
            }

            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut st = SupportType::default();
                let mut explicit_orientation: Option<SupportOrientation> = None;
                while let Some((key, val)) = map.next_entry::<String, Value>()? {
                    if val.is_null() {
                        continue;
                    }
                    let str_f = |v: &Value, k: &str| -> std::result::Result<String, M::Error> {
                        v.as_str().map(str::to_string).ok_or_else(|| {
                            de::Error::custom(format!("SupportType.{k}: string required"))
                        })
                    };
                    let f64_f = |v: &Value, k: &str| -> std::result::Result<f64, M::Error> {
                        value_to_f64(v, &format!("SupportType.{k}"))
                    };
                    match key.as_str() {
                        "name" => st.name = str_f(&val, "name")?,
                        "kind" => {
                            let s = str_f(&val, "kind")?;
                            st.kind = SupportKind::from_key(&s).ok_or_else(|| {
                                de::Error::custom(format!("unknown support kind '{s}'"))
                            })?;
                        }
                        "spacing" => st.spacing = f64_f(&val, "spacing")?,
                        "tensile" => st.tensile = f64_f(&val, "tensile")?,
                        "plate" => st.plate = f64_f(&val, "plate")?,
                        "bond_strength" => st.bond_strength = f64_f(&val, "bond_strength")?,
                        "bond_length" => st.bond_length = f64_f(&val, "bond_length")?,
                        "pullout" => st.pullout = f64_f(&val, "pullout")?,
                        "application" => {
                            let s = str_f(&val, "application")?;
                            st.application = ForceApplication::from_key(&s).ok_or_else(|| {
                                de::Error::custom(format!("unknown application '{s}'"))
                            })?;
                        }
                        "orientation" => {
                            let s = str_f(&val, "orientation")?;
                            if !s.is_empty() {
                                explicit_orientation =
                                    Some(SupportOrientation::from_key(&s).ok_or_else(|| {
                                        de::Error::custom(format!("unknown orientation '{s}'"))
                                    })?);
                            }
                        }
                        "color" => st.color = str_f(&val, "color")?,
                        "length" => st.length = f64_f(&val, "length")?,
                        "coverage" => st.coverage = f64_f(&val, "coverage")?,
                        "anchorage" => {
                            let s = str_f(&val, "anchorage")?;
                            st.anchorage = Anchorage::from_key(&s).ok_or_else(|| {
                                de::Error::custom(format!("unknown anchorage '{s}'"))
                            })?;
                        }
                        "adhesion" => st.adhesion = f64_f(&val, "adhesion")?,
                        "interface_friction" => {
                            st.interface_friction = f64_f(&val, "interface_friction")?;
                        }
                        "overburden_gamma" => {
                            st.overburden_gamma = f64_f(&val, "overburden_gamma")?;
                        }
                        "pile_shear" => st.pile_shear = f64_f(&val, "pile_shear")?,
                        _ => {
                            st.extra.insert(key, val);
                        }
                    }
                }
                st.orientation =
                    explicit_orientation.unwrap_or_else(|| st.kind.default_orientation());
                Ok(st)
            }
        }

        deserializer.deserialize_map(SupportTypeVisitor)
    }
}

/// Individual placed support element (`Project.supports[i]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SupportPlacement {
    pub a: Point2,
    pub b: Point2,
    #[serde(rename = "type")]
    pub support_type: String,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl SupportPlacement {
    pub fn new(a: Point2, b: Point2, support_type: impl Into<String>) -> Self {
        Self {
            a,
            b,
            support_type: support_type.into(),
            extra: IndexMap::new(),
        }
    }
}

/// `(length, angle_deg_below_horizontal, x_sign)`.
pub fn support_metrics(a: Point2, b: Point2) -> (f64, f64, f64) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length = dx.hypot(dy);
    let angle = if dx.abs() < 1e-12 {
        if dy <= 0.0 {
            90.0
        } else {
            -90.0
        }
    } else {
        (-dy).atan2(dx.abs()).to_degrees()
    };
    let x_sign = if dx >= 0.0 { 1.0 } else { -1.0 };
    (length, angle, x_sign)
}

/// Compute end `B` from head `A`, length, inclination below horizontal [deg], and `x_sign`
///.
pub fn support_end(a: Point2, length: f64, angle_deg: f64, x_sign: f64) -> Point2 {
    let th = angle_deg.to_radians();
    Point2::new(a.x + x_sign * length * th.cos(), a.y - length * th.sin())
}

fn default_pattern_angle() -> f64 {
    15.0
}
fn de_pattern_offset<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, 0.0, "SupportPattern.offset")
}
fn de_pattern_angle<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_pattern_angle(), "SupportPattern.angle")
}

/// Automatic anchor / pile pattern along the ground surface (`Project.support_patterns[i]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SupportPattern {
    pub p1: Point2,
    pub p2: Point2,
    #[serde(rename = "type")]
    pub support_type: String,
    pub spacing: f64,
    pub length: f64,
    #[serde(default, deserialize_with = "de_pattern_offset")]
    pub offset: f64,
    #[serde(
        default = "default_pattern_angle",
        deserialize_with = "de_pattern_angle"
    )]
    pub angle: f64,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// Standard welded wire mesh designation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WireMeshPreset {
    pub name: &'static str,
    pub area_mm2_per_m: Option<f64>,
}

pub const WIRE_MESHES: [WireMeshPreset; 13] = [
    WireMeshPreset {
        name: "Q106",
        area_mm2_per_m: Some(106.0),
    },
    WireMeshPreset {
        name: "Q131",
        area_mm2_per_m: Some(131.0),
    },
    WireMeshPreset {
        name: "Q158",
        area_mm2_per_m: Some(158.0),
    },
    WireMeshPreset {
        name: "Q188",
        area_mm2_per_m: Some(188.0),
    },
    WireMeshPreset {
        name: "Q221",
        area_mm2_per_m: Some(221.0),
    },
    WireMeshPreset {
        name: "Q257",
        area_mm2_per_m: Some(257.0),
    },
    WireMeshPreset {
        name: "Q295",
        area_mm2_per_m: Some(295.0),
    },
    WireMeshPreset {
        name: "Q335",
        area_mm2_per_m: Some(335.0),
    },
    WireMeshPreset {
        name: "Q378",
        area_mm2_per_m: Some(378.0),
    },
    WireMeshPreset {
        name: "Q424",
        area_mm2_per_m: Some(424.0),
    },
    WireMeshPreset {
        name: "Q524",
        area_mm2_per_m: Some(524.0),
    },
    WireMeshPreset {
        name: "Q589",
        area_mm2_per_m: Some(589.0),
    },
    WireMeshPreset {
        name: "Custom",
        area_mm2_per_m: None,
    },
];

fn default_facing_name() -> String {
    "Shotcrete".to_string()
}
fn default_facing_thickness() -> f64 {
    0.10
}
fn default_facing_gamma() -> f64 {
    24.0
}
fn default_facing_tau() -> f64 {
    400.0
}
fn default_facing_mesh() -> String {
    "Q188".to_string()
}
fn default_facing_mesh_as() -> f64 {
    188.0
}
fn default_facing_mesh_fy() -> f64 {
    500.0
}
fn default_facing_app() -> ForceApplication {
    ForceApplication::Passive
}
fn default_facing_color() -> String {
    "#7f8c8d".to_string()
}

fn de_ft_name<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_else(default_facing_name))
}
fn de_ft_thickness<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_facing_thickness(), "FacingType.thickness")
}
fn de_ft_gamma<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_facing_gamma(), "FacingType.gamma")
}
fn de_ft_tau<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_facing_tau(), "FacingType.tau")
}
fn de_ft_mesh<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_else(default_facing_mesh))
}
fn de_ft_mesh_as<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_facing_mesh_as(), "FacingType.mesh_as")
}
fn de_ft_mesh_fy<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_facing_mesh_fy(), "FacingType.mesh_fy")
}
fn de_ft_app<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<ForceApplication, D::Error> {
    Ok(Option::<ForceApplication>::deserialize(d)?.unwrap_or_else(default_facing_app))
}
fn de_ft_color<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_else(default_facing_color))
}

/// Shotcrete + welded wire mesh facing definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FacingType {
    #[serde(default = "default_facing_name", deserialize_with = "de_ft_name")]
    pub name: String,
    #[serde(
        default = "default_facing_thickness",
        deserialize_with = "de_ft_thickness"
    )]
    pub thickness: f64,
    #[serde(default = "default_facing_gamma", deserialize_with = "de_ft_gamma")]
    pub gamma: f64,
    #[serde(default = "default_facing_tau", deserialize_with = "de_ft_tau")]
    pub tau: f64,
    #[serde(default = "default_facing_mesh", deserialize_with = "de_ft_mesh")]
    pub mesh: String,
    #[serde(default = "default_facing_mesh_as", deserialize_with = "de_ft_mesh_as")]
    pub mesh_as: f64,
    #[serde(default = "default_facing_mesh_fy", deserialize_with = "de_ft_mesh_fy")]
    pub mesh_fy: f64,
    #[serde(default = "default_facing_app", deserialize_with = "de_ft_app")]
    pub application: ForceApplication,
    #[serde(default = "default_facing_color", deserialize_with = "de_ft_color")]
    pub color: String,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Default for FacingType {
    fn default() -> Self {
        Self {
            name: default_facing_name(),
            thickness: default_facing_thickness(),
            gamma: default_facing_gamma(),
            tau: default_facing_tau(),
            mesh: default_facing_mesh(),
            mesh_as: default_facing_mesh_as(),
            mesh_fy: default_facing_mesh_fy(),
            application: default_facing_app(),
            color: default_facing_color(),
            extra: IndexMap::new(),
        }
    }
}

impl FacingType {
    /// Shear resistance per metre of slope width: `tau * thickness + mesh_as * mesh_fy / 1000.0` [kN/m].
    #[inline]
    pub fn capacity(&self) -> f64 {
        self.tau * self.thickness + self.mesh_as * self.mesh_fy / 1000.0
    }

    /// Surface dead weight per metre of slope length: `gamma * thickness` [kN/m²].
    #[inline]
    pub fn weight_per_m(&self) -> f64 {
        self.gamma * self.thickness
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(CoreError::validation("Facing type name must not be empty."));
        }
        if self.thickness <= 0.0
            || self.gamma < 0.0
            || self.tau < 0.0
            || self.mesh_as < 0.0
            || self.mesh_fy < 0.0
        {
            return Err(CoreError::validation(format!(
                "{}: thickness > 0, other values ≥ 0 required.",
                self.name
            )));
        }
        Ok(())
    }
}

/// Assigned facing span along the ground surface (`Project.facings[i]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FacingPlacement {
    pub x1: f64,
    pub x2: f64,
    #[serde(rename = "type")]
    pub facing_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<[Point2; 2]>,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl FacingPlacement {
    pub fn display_points(&self) -> [Point2; 2] {
        self.points
            .unwrap_or([Point2::new(self.x1, 0.0), Point2::new(self.x2, 0.0)])
    }
}

/// Computed force details for a support or facing crossing a slip surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SupportForceInfo {
    pub index: i32,
    pub x: f64,
    pub y: f64,
    pub t_cap: f64,
    pub fx: f64,
    pub fy: f64,
    pub passive: bool,
    pub l_in: f64,
    pub l_out: f64,
    pub governing: String,
    pub label: String,
}

impl SupportForceInfo {
    /// Mobilised force [kN/m] at factor of safety `fos` (`t_cap / fos` if passive, else `t_cap`).
    pub fn mobilized(&self, fos: f64) -> Result<f64> {
        if !fos.is_finite() || fos <= 0.0 {
            return Err(CoreError::validation(
                "factor of safety must be finite and positive",
            ));
        }
        Ok(if self.passive {
            self.t_cap / fos
        } else {
            self.t_cap
        })
    }
}

/// Computed tension-crack cut and hydrostatic thrust on a slip surface (`SliceSet.crack`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TensionCrackHit {
    pub x: f64,
    pub y_bottom: f64,
    pub y_ground: f64,
    pub depth: f64,
    pub hw: f64,
    pub pw: f64,
    pub uphill_right: bool,
}
