//! Project material map builder and catalogue helpers (`slipsurface.materials.catalog`, `slipsurface.project.Project.build_materials`).

use std::collections::HashSet;

use indexmap::IndexMap;
use ssiq_core::{MaterialModel, MaterialSpec, Project};

use crate::models::EvaluatedMaterial;
use crate::{MaterialError, Result};

/// Validate `project` and compile all materials into an insertion-ordered map by material name.
pub fn build_materials(project: &Project) -> Result<IndexMap<String, EvaluatedMaterial>> {
    project.validate()?;
    let mut out = IndexMap::with_capacity(project.materials.len());
    for m in &project.materials {
        out.insert(m.name.clone(), EvaluatedMaterial::from_spec(m.clone())?);
    }
    Ok(out)
}

/// Validate a standalone slice of `MaterialSpec`s (checking non-empty & unique names) and compile them.
pub fn build_materials_from_specs(
    specs: &[MaterialSpec],
) -> Result<IndexMap<String, EvaluatedMaterial>> {
    if specs.is_empty() {
        return Err(MaterialError::InvalidParameter(
            "Define at least one material.".to_string(),
        ));
    }
    let mut seen = HashSet::with_capacity(specs.len());
    let mut out = IndexMap::with_capacity(specs.len());
    for m in specs {
        if !seen.insert(m.name.as_str()) {
            return Err(MaterialError::InvalidParameter(
                "Material names must be unique.".to_string(),
            ));
        }
        out.insert(m.name.clone(), EvaluatedMaterial::from_spec(m.clone())?);
    }
    Ok(out)
}

/// Human-readable display name for a stored model key (e.g. `"HB" -> "Generalized Hoek-Brown"`),
/// falling back to `key` if unknown (`slipsurface.materials.catalog.model_name`).
pub fn model_name(key: &str) -> &str {
    MaterialModel::from_key(key)
        .map(MaterialModel::display_name)
        .unwrap_or(key)
}

/// One-line strength parameter summary matching `slipsurface.materials.catalog.parameter_text`.
pub fn parameter_text(spec: &MaterialSpec) -> String {
    spec.parameter_text()
}
