//! Project material map builder (`slipsurface.project.Project.build_materials`).

use indexmap::IndexMap;
use ssiq_core::Project;

use crate::models::EvaluatedMaterial;
use crate::Result;

/// Validate and compile all materials in `project` into an insertion-ordered map by material name.
pub fn build_materials(project: &Project) -> Result<IndexMap<String, EvaluatedMaterial>> {
    project.validate()?;
    let mut out = IndexMap::with_capacity(project.materials.len());
    for m in &project.materials {
        out.insert(m.name.clone(), EvaluatedMaterial::from_spec(m.clone())?);
    }
    Ok(out)
}
