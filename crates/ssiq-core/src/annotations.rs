//! Drawing notes / CAD annotations shared by Modeler (`Project.annotations`) and Interpret
//! (`Project.result_annotations`) (`slipsurface.ui.annotations`).

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::math::Point2;
use crate::serde_helpers::null_as_default;

/// All 5 CAD annotation kinds (`slipsurface.project.ANNOTATION_KINDS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AnnotationKind {
    #[serde(rename = "text")]
    Text,
    #[serde(rename = "line")]
    Line,
    #[serde(rename = "arrow")]
    Arrow,
    #[serde(rename = "rect")]
    Rect,
    #[serde(rename = "ellipse")]
    Ellipse,
}

impl AnnotationKind {
    pub const ALL: [Self; 5] = [
        Self::Text,
        Self::Line,
        Self::Arrow,
        Self::Rect,
        Self::Ellipse,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::Rect => "rect",
            Self::Ellipse => "ellipse",
        }
    }

    pub const fn min_points(self) -> usize {
        match self {
            Self::Text => 1,
            Self::Line | Self::Arrow | Self::Rect | Self::Ellipse => 2,
        }
    }
}

fn default_annot_color() -> String {
    "#c0392b".to_string()
}
fn default_annot_width() -> f64 {
    1.5
}
fn default_annot_size() -> i32 {
    10
}
fn default_true() -> bool {
    true
}

fn de_color<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_else(default_annot_color))
}
fn de_width<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    crate::serde_helpers::deserialize_f64_or(d, default_annot_width(), "Annotation.width")
}
fn de_size<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<i32, D::Error> {
    let i = crate::serde_helpers::deserialize_i64_or(
        d,
        default_annot_size() as i64,
        "Annotation.size",
    )?;
    Ok(i as i32)
}
fn de_box<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(d)?.unwrap_or(true))
}

/// CAD drawing note / shape (`Project.annotations` and `Project.result_annotations`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub kind: AnnotationKind,
    pub pts: Vec<Point2>,
    #[serde(default = "default_annot_color", deserialize_with = "de_color")]
    pub color: String,
    #[serde(default = "default_annot_width", deserialize_with = "de_width")]
    pub width: f64,
    #[serde(default)]
    pub fill: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub text: String,
    #[serde(default = "default_annot_size", deserialize_with = "de_size")]
    pub size: i32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bold: bool,
    #[serde(rename = "box", default = "default_true", deserialize_with = "de_box")]
    pub box_bg: bool,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Annotation {
    pub fn validate(&self, title: &str, index_1based: usize) -> Result<()> {
        let need = self.kind.min_points();
        if self.pts.len() < need || !self.pts.iter().all(|p| p.is_finite()) {
            return Err(CoreError::validation(format!(
                "{title} {index_1based}: 'pts' must hold at least {need} [x, y] pair(s)."
            )));
        }
        Ok(())
    }
}
