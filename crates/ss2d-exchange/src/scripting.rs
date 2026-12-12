//! Embedded `rhai` scripting engine.
//!
//! Provides a sandboxed, resource-limited Rhai runtime with full geotechnical project
//! inspection, construction, preset loading, all 12 material models, groundwater/seismic/crack
//! settings, external loads, supports/patterns/facings, surface search configuration, and
//! `ss2d_optimizer::run_analysis` integration.

use std::sync::{Arc, Mutex};

use rhai::{
    Array, Dynamic, Engine, EvalAltResult, ImmutableString, Map, Position, Scope, FLOAT, INT,
};
use serde_json::{Map as JsonMap, Value};
use ss2d_core::{
    acads_1a_project, acads_1b_project, acads_1c_project, acads_1d_project, acads_2a_project,
    acads_2b_project, acads_3a_project, acads_3b_project, acads_4_project, acads_5_project,
    empty_project, example_project, support_end, FacingType, MaterialModel, MaterialSpec, Point2,
    Project, SlipSurfaceDef, SupportType, EXAMPLES, PALETTE,
};
use ss2d_optimizer::AnalysisResults;

use crate::dxf_io::validate_external_polygon;
use crate::{ExchangeError, Result};

const MAX_PRINT_BYTES: usize = 2 * 1024 * 1024;

/// Scripting execution sandboxing & document-application mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScriptMode {
    /// Default sandboxed mode: strict resource limits, validates and returns the updated `Project`.
    #[default]
    Restricted,
    /// User-confirmed full scripting mode: higher operation/collection limits, validates and returns updated `Project`.
    Trusted,
    /// Sandboxed apply mode (equivalent to `Restricted`): validates and returns the updated `Project`.
    Apply,
    /// Sandboxed read/compute mode: executes and validates against a clone, capture `print()`,
    /// and returns the original unmodified `Project` in `ScriptOutput::project`.
    Inspect,
}

impl ScriptMode {
    /// True when mutations to `project` should be returned to the caller (`Restricted`, `Trusted`, `Apply`).
    #[inline]
    pub const fn applies_changes(self) -> bool {
        !matches!(self, Self::Inspect)
    }

    /// True when higher resource limits for large parametric sweeps are enabled (`Trusted`).
    #[inline]
    pub const fn is_trusted(self) -> bool {
        matches!(self, Self::Trusted)
    }
}

/// Output of evaluating a Rhai script against a `Project`.
#[derive(Debug, Clone)]
pub struct ScriptOutput {
    pub project: Project,
    pub printed: String,
}

/// Evaluate a Rhai script against an isolated clone of `project`, capturing `print()` and `debug()` output.
pub fn run_rhai_script(source: &str, project: &Project, mode: ScriptMode) -> Result<ScriptOutput> {
    let buffer = Arc::new(Mutex::new(String::new()));
    let engine = build_rhai_engine(mode, Arc::clone(&buffer));

    let project_map = project_to_rhai_map(project)?;
    let mut scope = Scope::new();
    scope.push("project", project_map);

    let _ = engine
        .eval_with_scope::<Dynamic>(&mut scope, source)
        .map_err(|e| ExchangeError::Script(e.to_string()))?;

    let raw_proj = scope.get_value::<Map>("project").ok_or_else(|| {
        ExchangeError::Script("`project` variable must remain an object map.".to_string())
    })?;

    let updated = rhai_map_to_project(&raw_proj)?;
    validate_scripted_project(&updated)?;

    let printed = buffer.lock().map(|s| s.clone()).unwrap_or_default();
    let out_project = if mode.applies_changes() {
        updated
    } else {
        project.clone()
    };

    Ok(ScriptOutput {
        project: out_project,
        printed,
    })
}

fn validate_scripted_project(project: &Project) -> Result<()> {
    project.validate()?;
    if project.has_geometry() {
        validate_external_polygon(&project.external)?;
    }
    if let Some(wt) = &project.water_table {
        if wt.len() < 2 || wt.windows(2).any(|w| w[1].x < w[0].x) || wt.last().unwrap().x <= wt[0].x
        {
            return Err(ExchangeError::Script(
                "Water table points must be in increasing x order.".to_string(),
            ));
        }
    }
    Ok(())
}

fn rhai_err(msg: impl Into<String>) -> Box<EvalAltResult> {
    Box::new(EvalAltResult::ErrorRuntime(
        msg.into().into(),
        Position::NONE,
    ))
}

/// Build and configure a sandboxed `rhai::Engine` with resource limits and domain bindings.
fn build_rhai_engine(mode: ScriptMode, buffer: Arc<Mutex<String>>) -> Engine {
    let mut engine = Engine::new();

    if mode.is_trusted() {
        engine.set_max_operations(5_000_000);
        engine.set_max_call_levels(96);
        engine.set_max_expr_depths(128, 64);
        engine.set_max_string_size(16 * 1024 * 1024);
        engine.set_max_array_size(200_000);
        engine.set_max_map_size(50_000);
    } else {
        engine.set_max_operations(250_000);
        engine.set_max_call_levels(48);
        engine.set_max_expr_depths(64, 32);
        engine.set_max_string_size(1_048_576);
        engine.set_max_array_size(50_000);
        engine.set_max_map_size(10_000);
    }

    let buf_print = Arc::clone(&buffer);
    engine.on_print(move |text| {
        if let Ok(mut out) = buf_print.lock() {
            if out.len() < MAX_PRINT_BYTES {
                out.push_str(text);
                out.push('\n');
            }
        }
    });

    let buf_debug = Arc::clone(&buffer);
    engine.on_debug(move |text, src, pos| {
        if let Ok(mut out) = buf_debug.lock() {
            if out.len() < MAX_PRINT_BYTES {
                match (src, pos.line()) {
                    (Some(s), Some(line)) => {
                        out.push_str(&format!("[debug {s}:{line}] {text}\n"));
                    }
                    (_, Some(line)) => {
                        out.push_str(&format!("[debug line {line}] {text}\n"));
                    }
                    _ => {
                        out.push_str(&format!("[debug] {text}\n"));
                    }
                }
            }
        }
    });

    register_math_and_presets(&mut engine);
    register_constructors(&mut engine);
    register_project_methods(&mut engine);
    engine
}

fn register_math_and_presets(engine: &mut Engine) {
    engine.register_fn("PI", || std::f64::consts::PI);
    engine.register_fn("deg_to_rad", |deg: FLOAT| deg.to_radians());
    engine.register_fn("deg_to_rad", |deg: INT| (deg as f64).to_radians());
    engine.register_fn("rad_to_deg", |rad: FLOAT| rad.to_degrees());
    engine.register_fn("rad_to_deg", |rad: INT| (rad as f64).to_degrees());

    engine.register_fn(
        "support_end",
        |head: Array,
         length: Dynamic,
         angle_deg: Dynamic,
         x_sign: Dynamic|
         -> std::result::Result<Array, Box<EvalAltResult>> {
            let a = parse_point_array(&head)?;
            let len = dyn_to_f64(&length, "length")?;
            let ang = dyn_to_f64(&angle_deg, "angle_deg")?;
            let sign = dyn_to_f64(&x_sign, "x_sign")?;
            let b = support_end(a, len, ang, sign);
            Ok(vec![Dynamic::from_float(b.x), Dynamic::from_float(b.y)])
        },
    );

    engine.register_fn(
        "empty_project",
        || -> std::result::Result<Map, Box<EvalAltResult>> {
            project_to_rhai_map(&empty_project()).map_err(|e| rhai_err(e.to_string()))
        },
    );

    engine.register_fn(
        "new_project",
        |title: ImmutableString| -> std::result::Result<Map, Box<EvalAltResult>> {
            let mut p = empty_project();
            p.summary.title = title.to_string();
            project_to_rhai_map(&p).map_err(|e| rhai_err(e.to_string()))
        },
    );

    engine.register_fn("list_presets", || -> Array {
        EXAMPLES
            .iter()
            .map(|(name, _)| Dynamic::from(ImmutableString::from(*name)))
            .collect()
    });
    engine.register_fn("example_names", || -> Array {
        EXAMPLES
            .iter()
            .map(|(name, _)| Dynamic::from(ImmutableString::from(*name)))
            .collect()
    });

    engine.register_fn(
        "load_preset",
        |name: ImmutableString| -> std::result::Result<Map, Box<EvalAltResult>> {
            let proj = resolve_preset(&name).ok_or_else(|| {
                rhai_err(format!(
                    "Unknown ACADS preset '{name}'. Call list_presets() for valid names."
                ))
            })?;
            project_to_rhai_map(&proj).map_err(|e| rhai_err(e.to_string()))
        },
    );
    engine.register_fn(
        "example_project",
        |name: ImmutableString| -> std::result::Result<Map, Box<EvalAltResult>> {
            let proj = resolve_preset(&name).ok_or_else(|| {
                rhai_err(format!(
                    "Unknown ACADS preset '{name}'. Call list_presets() for valid names."
                ))
            })?;
            project_to_rhai_map(&proj).map_err(|e| rhai_err(e.to_string()))
        },
    );
}

fn resolve_preset(name: &str) -> Option<Project> {
    let trimmed = name.trim();
    if let Some(proj) = example_project(trimmed) {
        return Some(proj);
    }
    let norm = trimmed
        .to_ascii_lowercase()
        .replace([' ', '_', '-', '(', ')'], "");
    match norm.as_str() {
        "1a" | "ex1a" | "acadsex1a" | "acads1a" => Some(acads_1a_project()),
        "1b" | "ex1b" | "acadsex1b" | "acads1b" => Some(acads_1b_project()),
        "1c" | "ex1c" | "acadsex1c" | "acads1c" => Some(acads_1c_project()),
        "1d" | "ex1d" | "acadsex1d" | "acads1d" => Some(acads_1d_project()),
        "2a" | "ex2a" | "acadsex2a" | "acads2a" | "talbingo2a" => Some(acads_2a_project()),
        "2b" | "ex2b" | "acadsex2b" | "acads2b" | "talbingo2b" => Some(acads_2b_project()),
        "3a" | "ex3a" | "acadsex3a" | "acads3a" => Some(acads_3a_project()),
        "3b" | "ex3b" | "acadsex3b" | "acads3b" => Some(acads_3b_project()),
        "4" | "ex4" | "acadsex4" | "acads4" => Some(acads_4_project()),
        "5" | "ex5" | "acadsex5" | "acads5" => Some(acads_5_project()),
        _ => {
            // Case-insensitive prefix/substring match against EXAMPLES
            let lower = trimmed.to_ascii_lowercase();
            EXAMPLES
                .iter()
                .find(|(label, _)| label.to_ascii_lowercase().starts_with(&lower))
                .map(|(_, factory)| factory())
        }
    }
}

fn register_constructors(engine: &mut Engine) {
    // MaterialSpec constructors (supports all 12 models via options Map)
    for fn_name in ["MaterialSpec", "material_spec"] {
        engine.register_fn(
            fn_name,
            |name: ImmutableString, opts: Map| -> std::result::Result<Map, Box<EvalAltResult>> {
                build_material_map(Some(name.as_str()), &opts, None)
            },
        );
        engine.register_fn(
            fn_name,
            |opts: Map| -> std::result::Result<Map, Box<EvalAltResult>> {
                build_material_map(None, &opts, None)
            },
        );
    }

    engine.register_fn(
        "mc_material",
        |name: ImmutableString,
         gamma: Dynamic,
         c: Dynamic,
         phi: Dynamic|
         -> std::result::Result<Map, Box<EvalAltResult>> {
            let g = dyn_to_f64(&gamma, "gamma")?;
            let spec = MaterialSpec::mohr_coulomb(
                name.as_str(),
                g,
                g,
                false,
                dyn_to_f64(&c, "c")?,
                dyn_to_f64(&phi, "phi")?,
                PALETTE[0],
            );
            spec.validate().map_err(|e| rhai_err(e.to_string()))?;
            serialize_to_rhai_map(&spec)
        },
    );

    engine.register_fn(
        "undrained_material",
        |name: ImmutableString,
         gamma: Dynamic,
         su: Dynamic|
         -> std::result::Result<Map, Box<EvalAltResult>> {
            let g = dyn_to_f64(&gamma, "gamma")?;
            let spec = MaterialSpec {
                name: name.to_string(),
                model: MaterialModel::Undrained,
                gamma: g,
                gamma_sat: g,
                su: dyn_to_f64(&su, "su")?,
                ..MaterialSpec::default()
            };
            spec.validate().map_err(|e| rhai_err(e.to_string()))?;
            serialize_to_rhai_map(&spec)
        },
    );

    engine.register_fn(
        "hoek_brown_material",
        |name: ImmutableString,
         gamma: Dynamic,
         sigma_ci: Dynamic,
         gsi: Dynamic,
         mi: Dynamic,
         d: Dynamic|
         -> std::result::Result<Map, Box<EvalAltResult>> {
            let g = dyn_to_f64(&gamma, "gamma")?;
            let spec = MaterialSpec {
                name: name.to_string(),
                model: MaterialModel::HoekBrown,
                gamma: g,
                gamma_sat: g,
                sigma_ci: dyn_to_f64(&sigma_ci, "sigma_ci")?,
                gsi: dyn_to_f64(&gsi, "gsi")?,
                mi: dyn_to_f64(&mi, "mi")?,
                d: dyn_to_f64(&d, "d")?,
                ..MaterialSpec::default()
            };
            spec.validate().map_err(|e| rhai_err(e.to_string()))?;
            serialize_to_rhai_map(&spec)
        },
    );

    engine.register_fn(
        "shansep_material",
        |name: ImmutableString,
         gamma: Dynamic,
         s: Dynamic,
         m: Dynamic,
         ocr: Dynamic|
         -> std::result::Result<Map, Box<EvalAltResult>> {
            let g = dyn_to_f64(&gamma, "gamma")?;
            let ocr_v = dyn_to_f64(&ocr, "ocr")?;
            let spec = MaterialSpec {
                name: name.to_string(),
                model: MaterialModel::Shansep,
                gamma: g,
                gamma_sat: g,
                shansep_s: dyn_to_f64(&s, "shansep_s")?,
                shansep_m: dyn_to_f64(&m, "shansep_m")?,
                ocr: ocr_v,
                ocr_bottom: ocr_v,
                ..MaterialSpec::default()
            };
            spec.validate().map_err(|e| rhai_err(e.to_string()))?;
            serialize_to_rhai_map(&spec)
        },
    );

    // SupportType constructors
    for fn_name in ["SupportType", "support_type"] {
        engine.register_fn(
            fn_name,
            |name: ImmutableString, opts: Map| -> std::result::Result<Map, Box<EvalAltResult>> {
                build_support_type_map(Some(name.as_str()), &opts)
            },
        );
        engine.register_fn(
            fn_name,
            |opts: Map| -> std::result::Result<Map, Box<EvalAltResult>> {
                build_support_type_map(None, &opts)
            },
        );
    }

    // FacingType constructors
    for fn_name in ["FacingType", "facing_type"] {
        engine.register_fn(
            fn_name,
            |name: ImmutableString, opts: Map| -> std::result::Result<Map, Box<EvalAltResult>> {
                build_facing_type_map(Some(name.as_str()), &opts)
            },
        );
        engine.register_fn(
            fn_name,
            |name: ImmutableString| -> std::result::Result<Map, Box<EvalAltResult>> {
                build_facing_type_map(Some(name.as_str()), &Map::new())
            },
        );
        engine.register_fn(
            fn_name,
            |opts: Map| -> std::result::Result<Map, Box<EvalAltResult>> {
                build_facing_type_map(None, &opts)
            },
        );
    }
}

fn register_project_methods(engine: &mut Engine) {
    // Summary & General
    engine.register_fn("set_title", |proj: &mut Map, title: ImmutableString| {
        set_nested_field(proj, "summary", "title", Dynamic::from(title));
    });
    engine.register_fn("set_author", |proj: &mut Map, author: ImmutableString| {
        set_nested_field(proj, "summary", "author", Dynamic::from(author));
    });
    engine.register_fn("set_company", |proj: &mut Map, company: ImmutableString| {
        set_nested_field(proj, "summary", "company", Dynamic::from(company));
    });
    engine.register_fn("set_summary", |proj: &mut Map, opts: Map| {
        for (k, v) in opts {
            set_nested_field(proj, "summary", k.as_str(), v);
        }
    });
    engine.register_fn("set_units", |proj: &mut Map, units: ImmutableString| {
        set_nested_field(proj, "general", "units", Dynamic::from(units));
    });
    engine.register_fn(
        "set_failure_direction",
        |proj: &mut Map, dir: ImmutableString| -> std::result::Result<(), Box<EvalAltResult>> {
            let norm = match dir.trim().to_ascii_lowercase().as_str() {
                "right_to_left" | "rtl" | "r2l" => "right_to_left",
                "left_to_right" | "ltr" | "l2r" => "left_to_right",
                "auto" | "automatic" => "auto",
                other => {
                    return Err(rhai_err(format!(
                        "Invalid failure_direction '{other}' (expected 'right_to_left', 'left_to_right', or 'auto')."
                    )));
                }
            };
            set_nested_field(
                proj,
                "general",
                "failure_direction",
                Dynamic::from(ImmutableString::from(norm)),
            );
            Ok(())
        },
    );

    // Solver & Methods
    engine.register_fn(
        "set_slices",
        |proj: &mut Map, n_slices: INT| -> std::result::Result<(), Box<EvalAltResult>> {
            if n_slices < 3 {
                return Err(rhai_err("Number of slices must be at least 3."));
            }
            set_nested_field(proj, "methods", "n_slices", Dynamic::from_int(n_slices));
            Ok(())
        },
    );
    engine.register_fn("set_methods", |proj: &mut Map, methods: Array| {
        set_nested_field(proj, "methods", "methods", Dynamic::from_array(methods));
    });
    engine.register_fn(
        "set_convergence",
        |proj: &mut Map,
         n_slices: INT,
         tol: Dynamic,
         max_iter: INT|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let t = dyn_to_f64(&tol, "tolerance")?;
            set_nested_field(proj, "methods", "n_slices", Dynamic::from_int(n_slices));
            set_nested_field(proj, "methods", "tolerance", Dynamic::from_float(t));
            set_nested_field(proj, "methods", "max_iter", Dynamic::from_int(max_iter));
            Ok(())
        },
    );
    engine.register_fn(
        "set_interslice",
        |proj: &mut Map,
         func: ImmutableString,
         f_start: Dynamic,
         f_end: Dynamic|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let fs = dyn_to_f64(&f_start, "f_start")?;
            let fe = dyn_to_f64(&f_end, "f_end")?;
            set_nested_field(proj, "methods", "interslice", Dynamic::from(func));
            set_nested_field(proj, "methods", "f_start", Dynamic::from_float(fs));
            set_nested_field(proj, "methods", "f_end", Dynamic::from_float(fe));
            Ok(())
        },
    );
    engine.register_fn(
        "set_admissibility",
        |proj: &mut Map,
         check: bool,
         min_depth: Dynamic,
         m_alpha_min: Dynamic,
         e_max_ratio: Dynamic|
         -> std::result::Result<(), Box<EvalAltResult>> {
            set_nested_field(
                proj,
                "advanced",
                "check_admissibility",
                Dynamic::from_bool(check),
            );
            set_nested_field(
                proj,
                "advanced",
                "min_depth",
                Dynamic::from_float(dyn_to_f64(&min_depth, "min_depth")?),
            );
            set_nested_field(
                proj,
                "advanced",
                "m_alpha_min",
                Dynamic::from_float(dyn_to_f64(&m_alpha_min, "m_alpha_min")?),
            );
            set_nested_field(
                proj,
                "advanced",
                "e_max_ratio",
                Dynamic::from_float(dyn_to_f64(&e_max_ratio, "e_max_ratio")?),
            );
            Ok(())
        },
    );

    // Materials
    engine.register_fn("clear_materials", |proj: &mut Map| {
        proj.insert("materials".into(), Dynamic::from_array(Array::new()));
    });
    engine.register_fn(
        "add_material",
        |proj: &mut Map,
         name: ImmutableString,
         opts: Map|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let idx = get_array_len(proj, "materials");
            let mat = build_material_map(Some(name.as_str()), &opts, Some(idx))?;
            upsert_named_entry(proj, "materials", mat);
            Ok(())
        },
    );
    engine.register_fn(
        "add_material",
        |proj: &mut Map, mat: Map| -> std::result::Result<(), Box<EvalAltResult>> {
            let idx = get_array_len(proj, "materials");
            let validated = build_material_map(None, &mat, Some(idx))?;
            upsert_named_entry(proj, "materials", validated);
            Ok(())
        },
    );
    engine.register_fn(
        "update_material",
        |proj: &mut Map,
         name: ImmutableString,
         patch: Map|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let mut arr = proj
                .get("materials")
                .and_then(|v| v.clone().try_cast::<Array>())
                .unwrap_or_default();
            let mut found = false;
            for item in &mut arr {
                if let Some(mut m) = item.clone().try_cast::<Map>() {
                    let cur_name = m
                        .get("name")
                        .and_then(|v| v.clone().into_immutable_string().ok());
                    if cur_name.as_deref() == Some(name.as_str()) {
                        for (k, v) in &patch {
                            m.insert(k.clone(), v.clone());
                        }
                        let validated = build_material_map(None, &m, None)?;
                        *item = Dynamic::from_map(validated);
                        found = true;
                        break;
                    }
                }
            }
            if !found {
                return Err(rhai_err(format!("Material '{name}' not found.")));
            }
            proj.insert("materials".into(), Dynamic::from_array(arr));
            Ok(())
        },
    );

    // Geometry & Assignments
    engine.register_fn(
        "set_external",
        |proj: &mut Map, pts: Array| -> std::result::Result<(), Box<EvalAltResult>> {
            let _ = parse_polyline_array(&pts, "external")?;
            proj.insert("external".into(), Dynamic::from_array(pts));
            Ok(())
        },
    );
    engine.register_fn("clear_material_boundaries", |proj: &mut Map| {
        proj.insert(
            "material_boundaries".into(),
            Dynamic::from_array(Array::new()),
        );
    });
    engine.register_fn(
        "add_material_boundary",
        |proj: &mut Map, pts: Array| -> std::result::Result<(), Box<EvalAltResult>> {
            let parsed = parse_polyline_array(&pts, "material_boundary")?;
            if parsed.len() < 2 {
                return Err(rhai_err("Material boundary needs at least 2 points."));
            }
            push_array_item(proj, "material_boundaries", Dynamic::from_array(pts));
            Ok(())
        },
    );
    engine.register_fn("clear_assignments", |proj: &mut Map| {
        proj.insert("assignments".into(), Dynamic::from_array(Array::new()));
    });
    engine.register_fn(
        "assign_material",
        |proj: &mut Map,
         x: Dynamic,
         y: Dynamic,
         material: ImmutableString|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let px = dyn_to_f64(&x, "x")?;
            let py = dyn_to_f64(&y, "y")?;
            let mut m = Map::new();
            m.insert(
                "point".into(),
                Dynamic::from_array(vec![Dynamic::from_float(px), Dynamic::from_float(py)]),
            );
            m.insert("material".into(), Dynamic::from(material));
            push_array_item(proj, "assignments", Dynamic::from_map(m));
            Ok(())
        },
    );
    engine.register_fn(
        "assign_material",
        |proj: &mut Map,
         pt: Array,
         material: ImmutableString|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let p = parse_point_array(&pt)?;
            let mut m = Map::new();
            m.insert(
                "point".into(),
                Dynamic::from_array(vec![Dynamic::from_float(p.x), Dynamic::from_float(p.y)]),
            );
            m.insert("material".into(), Dynamic::from(material));
            push_array_item(proj, "assignments", Dynamic::from_map(m));
            Ok(())
        },
    );

    // Groundwater, Seismic & Tension Crack
    engine.register_fn(
        "set_water_table",
        |proj: &mut Map, pts: Array| -> std::result::Result<(), Box<EvalAltResult>> {
            let parsed = parse_polyline_array(&pts, "water_table")?;
            if parsed.len() < 2 {
                return Err(rhai_err("Water table needs at least 2 points."));
            }
            proj.insert("water_table".into(), Dynamic::from_array(pts));
            set_nested_field(
                proj,
                "groundwater",
                "method",
                Dynamic::from(ImmutableString::from("water_table")),
            );
            Ok(())
        },
    );
    engine.register_fn("clear_water_table", |proj: &mut Map| {
        proj.insert("water_table".into(), Dynamic::UNIT);
    });
    engine.register_fn(
        "set_groundwater",
        |proj: &mut Map,
         method: ImmutableString,
         gamma_w: Dynamic,
         ru: Dynamic,
         crack_water: Dynamic|
         -> std::result::Result<(), Box<EvalAltResult>> {
            set_nested_field(proj, "groundwater", "method", Dynamic::from(method));
            set_nested_field(
                proj,
                "groundwater",
                "gamma_w",
                Dynamic::from_float(dyn_to_f64(&gamma_w, "gamma_w")?),
            );
            set_nested_field(
                proj,
                "groundwater",
                "ru",
                Dynamic::from_float(dyn_to_f64(&ru, "ru")?),
            );
            set_nested_field(
                proj,
                "groundwater",
                "crack_water",
                Dynamic::from_float(dyn_to_f64(&crack_water, "crack_water")?),
            );
            Ok(())
        },
    );
    engine.register_fn(
        "set_ru",
        |proj: &mut Map, ru: Dynamic| -> std::result::Result<(), Box<EvalAltResult>> {
            let r = dyn_to_f64(&ru, "ru")?;
            set_nested_field(
                proj,
                "groundwater",
                "method",
                Dynamic::from(ImmutableString::from("ru")),
            );
            set_nested_field(proj, "groundwater", "ru", Dynamic::from_float(r));
            Ok(())
        },
    );
    engine.register_fn(
        "set_material_water",
        |proj: &mut Map,
         name: ImmutableString,
         use_water: bool,
         hu: Dynamic,
         bbar: Dynamic,
         excess_load: bool|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let mut patch = Map::new();
            patch.insert("use_water".into(), Dynamic::from_bool(use_water));
            patch.insert("hu".into(), Dynamic::from_float(dyn_to_f64(&hu, "hu")?));
            patch.insert(
                "bbar".into(),
                Dynamic::from_float(dyn_to_f64(&bbar, "bbar")?),
            );
            patch.insert("excess_load".into(), Dynamic::from_bool(excess_load));

            let mut arr = proj
                .get("materials")
                .and_then(|v| v.clone().try_cast::<Array>())
                .unwrap_or_default();
            let mut found = false;
            for item in &mut arr {
                if let Some(mut m) = item.clone().try_cast::<Map>() {
                    let cur_name = m
                        .get("name")
                        .and_then(|v| v.clone().into_immutable_string().ok());
                    if cur_name.as_deref() == Some(name.as_str()) {
                        for (k, v) in &patch {
                            m.insert(k.clone(), v.clone());
                        }
                        *item = Dynamic::from_map(m);
                        found = true;
                        break;
                    }
                }
            }
            if !found {
                return Err(rhai_err(format!("Material '{name}' not found.")));
            }
            proj.insert("materials".into(), Dynamic::from_array(arr));
            Ok(())
        },
    );

    engine.register_fn(
        "set_seismic",
        |proj: &mut Map,
         kh: Dynamic,
         kv: Dynamic,
         both_vertical: bool|
         -> std::result::Result<(), Box<EvalAltResult>> {
            set_nested_field(
                proj,
                "seismic",
                "kh",
                Dynamic::from_float(dyn_to_f64(&kh, "kh")?),
            );
            set_nested_field(
                proj,
                "seismic",
                "kv",
                Dynamic::from_float(dyn_to_f64(&kv, "kv")?),
            );
            set_nested_field(
                proj,
                "seismic",
                "both_vertical",
                Dynamic::from_bool(both_vertical),
            );
            Ok(())
        },
    );
    engine.register_fn(
        "set_seismic",
        |proj: &mut Map, kh: Dynamic, kv: Dynamic| -> std::result::Result<(), Box<EvalAltResult>> {
            set_nested_field(
                proj,
                "seismic",
                "kh",
                Dynamic::from_float(dyn_to_f64(&kh, "kh")?),
            );
            set_nested_field(
                proj,
                "seismic",
                "kv",
                Dynamic::from_float(dyn_to_f64(&kv, "kv")?),
            );
            set_nested_field(proj, "seismic", "both_vertical", Dynamic::from_bool(true));
            Ok(())
        },
    );

    engine.register_fn(
        "set_tension_crack",
        |proj: &mut Map,
         pts: Array,
         crack_water: Dynamic|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let parsed = parse_polyline_array(&pts, "tension_crack")?;
            if parsed.len() < 2 {
                return Err(rhai_err("Tension crack needs at least 2 points."));
            }
            let cw = dyn_to_f64(&crack_water, "crack_water")?;
            proj.insert("tension_crack".into(), Dynamic::from_array(pts));
            set_nested_field(proj, "groundwater", "crack_water", Dynamic::from_float(cw));
            Ok(())
        },
    );
    engine.register_fn(
        "set_tension_crack",
        |proj: &mut Map, pts: Array| -> std::result::Result<(), Box<EvalAltResult>> {
            let parsed = parse_polyline_array(&pts, "tension_crack")?;
            if parsed.len() < 2 {
                return Err(rhai_err("Tension crack needs at least 2 points."));
            }
            proj.insert("tension_crack".into(), Dynamic::from_array(pts));
            Ok(())
        },
    );
    engine.register_fn("clear_tension_crack", |proj: &mut Map| {
        proj.insert("tension_crack".into(), Dynamic::UNIT);
    });

    // External Loads
    engine.register_fn("clear_loads", |proj: &mut Map| {
        proj.insert("loads".into(), Dynamic::from_array(Array::new()));
    });
    engine.register_fn(
        "add_distributed_load",
        |proj: &mut Map,
         p1: Array,
         p2: Array,
         q1: Dynamic,
         q2: Dynamic,
         orientation: ImmutableString|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let pt1 = parse_point_array(&p1)?;
            let pt2 = parse_point_array(&p2)?;
            let v1 = dyn_to_f64(&q1, "q1")?;
            let v2 = dyn_to_f64(&q2, "q2")?;
            let mut m = Map::new();
            m.insert(
                "kind".into(),
                Dynamic::from(ImmutableString::from("distributed")),
            );
            m.insert(
                "points".into(),
                Dynamic::from_array(vec![
                    Dynamic::from_array(vec![
                        Dynamic::from_float(pt1.x),
                        Dynamic::from_float(pt1.y),
                    ]),
                    Dynamic::from_array(vec![
                        Dynamic::from_float(pt2.x),
                        Dynamic::from_float(pt2.y),
                    ]),
                ]),
            );
            m.insert(
                "q".into(),
                Dynamic::from_array(vec![Dynamic::from_float(v1), Dynamic::from_float(v2)]),
            );
            m.insert("orientation".into(), Dynamic::from(orientation));
            push_array_item(proj, "loads", Dynamic::from_map(m));
            Ok(())
        },
    );
    engine.register_fn(
        "add_distributed_load",
        |proj: &mut Map,
         p1: Array,
         p2: Array,
         q: Dynamic|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let pt1 = parse_point_array(&p1)?;
            let pt2 = parse_point_array(&p2)?;
            let v = dyn_to_f64(&q, "q")?;
            let mut m = Map::new();
            m.insert(
                "kind".into(),
                Dynamic::from(ImmutableString::from("distributed")),
            );
            m.insert(
                "points".into(),
                Dynamic::from_array(vec![
                    Dynamic::from_array(vec![
                        Dynamic::from_float(pt1.x),
                        Dynamic::from_float(pt1.y),
                    ]),
                    Dynamic::from_array(vec![
                        Dynamic::from_float(pt2.x),
                        Dynamic::from_float(pt2.y),
                    ]),
                ]),
            );
            m.insert(
                "q".into(),
                Dynamic::from_array(vec![Dynamic::from_float(v), Dynamic::from_float(v)]),
            );
            m.insert(
                "orientation".into(),
                Dynamic::from(ImmutableString::from("vertical")),
            );
            push_array_item(proj, "loads", Dynamic::from_map(m));
            Ok(())
        },
    );
    engine.register_fn(
        "add_line_load",
        |proj: &mut Map,
         pt: Array,
         magnitude: Dynamic,
         angle: Dynamic|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let p = parse_point_array(&pt)?;
            let mag = dyn_to_f64(&magnitude, "magnitude")?;
            let ang = dyn_to_f64(&angle, "angle")?;
            let mut m = Map::new();
            m.insert("kind".into(), Dynamic::from(ImmutableString::from("line")));
            m.insert(
                "point".into(),
                Dynamic::from_array(vec![Dynamic::from_float(p.x), Dynamic::from_float(p.y)]),
            );
            m.insert("magnitude".into(), Dynamic::from_float(mag));
            m.insert("angle".into(), Dynamic::from_float(ang));
            push_array_item(proj, "loads", Dynamic::from_map(m));
            Ok(())
        },
    );
    engine.register_fn(
        "add_line_load",
        |proj: &mut Map,
         pt: Array,
         magnitude: Dynamic|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let p = parse_point_array(&pt)?;
            let mag = dyn_to_f64(&magnitude, "magnitude")?;
            let mut m = Map::new();
            m.insert("kind".into(), Dynamic::from(ImmutableString::from("line")));
            m.insert(
                "point".into(),
                Dynamic::from_array(vec![Dynamic::from_float(p.x), Dynamic::from_float(p.y)]),
            );
            m.insert("magnitude".into(), Dynamic::from_float(mag));
            m.insert("angle".into(), Dynamic::from_float(270.0));
            push_array_item(proj, "loads", Dynamic::from_map(m));
            Ok(())
        },
    );

    // Supports, Patterns & Facings
    engine.register_fn("clear_supports", |proj: &mut Map| {
        proj.insert("supports".into(), Dynamic::from_array(Array::new()));
        proj.insert("support_patterns".into(), Dynamic::from_array(Array::new()));
    });
    engine.register_fn(
        "add_support_type",
        |proj: &mut Map,
         name: ImmutableString,
         opts: Map|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let st = build_support_type_map(Some(name.as_str()), &opts)?;
            upsert_named_entry(proj, "support_types", st);
            Ok(())
        },
    );
    engine.register_fn(
        "add_support_type",
        |proj: &mut Map, st: Map| -> std::result::Result<(), Box<EvalAltResult>> {
            let validated = build_support_type_map(None, &st)?;
            upsert_named_entry(proj, "support_types", validated);
            Ok(())
        },
    );
    engine.register_fn(
        "add_support",
        |proj: &mut Map,
         a: Array,
         b: Array,
         type_name: ImmutableString|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let pa = parse_point_array(&a)?;
            let pb = parse_point_array(&b)?;
            let mut m = Map::new();
            m.insert(
                "a".into(),
                Dynamic::from_array(vec![Dynamic::from_float(pa.x), Dynamic::from_float(pa.y)]),
            );
            m.insert(
                "b".into(),
                Dynamic::from_array(vec![Dynamic::from_float(pb.x), Dynamic::from_float(pb.y)]),
            );
            m.insert("type".into(), Dynamic::from(type_name));
            push_array_item(proj, "supports", Dynamic::from_map(m));
            Ok(())
        },
    );
    engine.register_fn(
        "add_support_pattern",
        |proj: &mut Map,
         p1: Array,
         p2: Array,
         type_name: ImmutableString,
         spacing: Dynamic,
         length: Dynamic,
         angle: Dynamic,
         offset: Dynamic|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let pt1 = parse_point_array(&p1)?;
            let pt2 = parse_point_array(&p2)?;
            let mut m = Map::new();
            m.insert(
                "p1".into(),
                Dynamic::from_array(vec![Dynamic::from_float(pt1.x), Dynamic::from_float(pt1.y)]),
            );
            m.insert(
                "p2".into(),
                Dynamic::from_array(vec![Dynamic::from_float(pt2.x), Dynamic::from_float(pt2.y)]),
            );
            m.insert("type".into(), Dynamic::from(type_name));
            m.insert(
                "spacing".into(),
                Dynamic::from_float(dyn_to_f64(&spacing, "spacing")?),
            );
            m.insert(
                "length".into(),
                Dynamic::from_float(dyn_to_f64(&length, "length")?),
            );
            m.insert(
                "angle".into(),
                Dynamic::from_float(dyn_to_f64(&angle, "angle")?),
            );
            m.insert(
                "offset".into(),
                Dynamic::from_float(dyn_to_f64(&offset, "offset")?),
            );
            push_array_item(proj, "support_patterns", Dynamic::from_map(m));
            Ok(())
        },
    );
    engine.register_fn("add_support_pattern", |proj: &mut Map, pat: Map| {
        push_array_item(proj, "support_patterns", Dynamic::from_map(pat));
    });

    engine.register_fn(
        "add_facing_type",
        |proj: &mut Map,
         name: ImmutableString,
         opts: Map|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let ft = build_facing_type_map(Some(name.as_str()), &opts)?;
            upsert_named_entry(proj, "facing_types", ft);
            Ok(())
        },
    );
    engine.register_fn(
        "add_facing_type",
        |proj: &mut Map, ft: Map| -> std::result::Result<(), Box<EvalAltResult>> {
            let validated = build_facing_type_map(None, &ft)?;
            upsert_named_entry(proj, "facing_types", validated);
            Ok(())
        },
    );
    engine.register_fn(
        "add_facing",
        |proj: &mut Map,
         p1: Array,
         p2: Array,
         type_name: ImmutableString|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let pt1 = parse_point_array(&p1)?;
            let pt2 = parse_point_array(&p2)?;
            let mut m = Map::new();
            m.insert("x1".into(), Dynamic::from_float(pt1.x));
            m.insert("x2".into(), Dynamic::from_float(pt2.x));
            m.insert("type".into(), Dynamic::from(type_name));
            m.insert(
                "points".into(),
                Dynamic::from_array(vec![
                    Dynamic::from_array(vec![
                        Dynamic::from_float(pt1.x),
                        Dynamic::from_float(pt1.y),
                    ]),
                    Dynamic::from_array(vec![
                        Dynamic::from_float(pt2.x),
                        Dynamic::from_float(pt2.y),
                    ]),
                ]),
            );
            push_array_item(proj, "facings", Dynamic::from_map(m));
            Ok(())
        },
    );
    engine.register_fn(
        "add_facing_span",
        |proj: &mut Map,
         x1: Dynamic,
         x2: Dynamic,
         type_name: ImmutableString|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let mut m = Map::new();
            m.insert("x1".into(), Dynamic::from_float(dyn_to_f64(&x1, "x1")?));
            m.insert("x2".into(), Dynamic::from_float(dyn_to_f64(&x2, "x2")?));
            m.insert("type".into(), Dynamic::from(type_name));
            push_array_item(proj, "facings", Dynamic::from_map(m));
            Ok(())
        },
    );

    // Surface & Search Settings
    engine.register_fn(
        "set_circular_search",
        |proj: &mut Map, effort: ImmutableString| {
            set_nested_field(
                proj,
                "surfaces",
                "surface_type",
                Dynamic::from(ImmutableString::from("circular")),
            );
            set_nested_field(
                proj,
                "surfaces",
                "search",
                Dynamic::from(ImmutableString::from("auto_refine")),
            );
            set_nested_field(proj, "surfaces", "effort", Dynamic::from(effort));
            set_nested_field(proj, "surfaces", "user_circle", Dynamic::UNIT);
            set_nested_field(proj, "surfaces", "user_surface", Dynamic::UNIT);
        },
    );
    engine.register_fn(
        "set_noncircular_search",
        |proj: &mut Map,
         shape: ImmutableString,
         n_ctrl: INT,
         effort: ImmutableString,
         convex_only: bool| {
            set_nested_field(
                proj,
                "surfaces",
                "surface_type",
                Dynamic::from(ImmutableString::from("noncircular")),
            );
            set_nested_field(
                proj,
                "surfaces",
                "search",
                Dynamic::from(ImmutableString::from("auto_refine")),
            );
            set_nested_field(proj, "surfaces", "noncircular_shape", Dynamic::from(shape));
            set_nested_field(proj, "surfaces", "n_ctrl", Dynamic::from_int(n_ctrl));
            set_nested_field(proj, "surfaces", "effort", Dynamic::from(effort));
            set_nested_field(
                proj,
                "surfaces",
                "convex_only",
                Dynamic::from_bool(convex_only),
            );
            set_nested_field(proj, "surfaces", "user_circle", Dynamic::UNIT);
            set_nested_field(proj, "surfaces", "user_surface", Dynamic::UNIT);
        },
    );
    engine.register_fn(
        "set_user_circle",
        |proj: &mut Map,
         xc: Dynamic,
         yc: Dynamic,
         r: Dynamic|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let cx = dyn_to_f64(&xc, "xc")?;
            let cy = dyn_to_f64(&yc, "yc")?;
            let rad = dyn_to_f64(&r, "r")?;
            set_nested_field(
                proj,
                "surfaces",
                "surface_type",
                Dynamic::from(ImmutableString::from("user")),
            );
            set_nested_field(
                proj,
                "surfaces",
                "search",
                Dynamic::from(ImmutableString::from("none")),
            );
            set_nested_field(
                proj,
                "surfaces",
                "user_circle",
                Dynamic::from_array(vec![
                    Dynamic::from_float(cx),
                    Dynamic::from_float(cy),
                    Dynamic::from_float(rad),
                ]),
            );
            set_nested_field(proj, "surfaces", "user_surface", Dynamic::UNIT);
            Ok(())
        },
    );
    engine.register_fn(
        "set_user_surface",
        |proj: &mut Map, pts: Array| -> std::result::Result<(), Box<EvalAltResult>> {
            let _ = parse_polyline_array(&pts, "user_surface")?;
            set_nested_field(
                proj,
                "surfaces",
                "surface_type",
                Dynamic::from(ImmutableString::from("user")),
            );
            set_nested_field(
                proj,
                "surfaces",
                "search",
                Dynamic::from(ImmutableString::from("none")),
            );
            set_nested_field(proj, "surfaces", "user_surface", Dynamic::from_array(pts));
            set_nested_field(proj, "surfaces", "user_circle", Dynamic::UNIT);
            Ok(())
        },
    );
    engine.register_fn(
        "set_slip_limits",
        |proj: &mut Map,
         left: Dynamic,
         right: Dynamic|
         -> std::result::Result<(), Box<EvalAltResult>> {
            let l_val = parse_optional_range(&left, "left_range")?;
            let r_val = parse_optional_range(&right, "right_range")?;
            set_nested_field(proj, "surfaces", "left_range", l_val);
            set_nested_field(proj, "surfaces", "right_range", r_val);
            Ok(())
        },
    );
    engine.register_fn("clear_slip_limits", |proj: &mut Map| {
        set_nested_field(proj, "surfaces", "left_range", Dynamic::UNIT);
        set_nested_field(proj, "surfaces", "right_range", Dynamic::UNIT);
    });

    // Validation & Analysis Execution
    engine.register_fn(
        "validate",
        |proj: &mut Map| -> std::result::Result<bool, Box<EvalAltResult>> {
            let p = rhai_map_to_project(proj).map_err(|e| rhai_err(e.to_string()))?;
            validate_scripted_project(&p).map_err(|e| rhai_err(e.to_string()))?;
            Ok(true)
        },
    );

    engine.register_fn(
        "run_analysis",
        |proj: &mut Map| -> std::result::Result<Map, Box<EvalAltResult>> {
            let p = rhai_map_to_project(proj).map_err(|e| rhai_err(e.to_string()))?;
            validate_scripted_project(&p).map_err(|e| rhai_err(e.to_string()))?;
            let results =
                ss2d_optimizer::run_analysis(&p, None).map_err(|e| rhai_err(e.to_string()))?;
            Ok(analysis_results_to_rhai_map(&results))
        },
    );
}

fn analysis_results_to_rhai_map(analysis: &AnalysisResults) -> Map {
    let mut out = Map::new();
    out.insert(
        "elapsed_secs".into(),
        Dynamic::from_float(analysis.elapsed_secs),
    );
    out.insert(
        "finished_at".into(),
        Dynamic::from(ImmutableString::from(analysis.finished_at.as_str())),
    );
    if let Some((gov_m, gov_res)) = analysis.global_minimum() {
        out.insert(
            "governing_method".into(),
            Dynamic::from(ImmutableString::from(gov_m.key())),
        );
        out.insert("governing_fos".into(), Dynamic::from_float(gov_res.fos));
    } else {
        out.insert("governing_method".into(), Dynamic::UNIT);
        out.insert("governing_fos".into(), Dynamic::UNIT);
    }

    let mut methods_map = Map::new();
    for (method, res) in &analysis.results {
        let mut m = Map::new();
        m.insert("fos".into(), finite_or_unit(res.fos));
        m.insert("lam".into(), finite_or_unit(res.lem.lam));
        m.insert("converged".into(), Dynamic::from_bool(res.lem.converged));
        m.insert("admissible".into(), Dynamic::from_bool(res.lem.admissible));
        m.insert(
            "iterations".into(),
            Dynamic::from_int(res.lem.iterations as INT),
        );
        m.insert("m_alpha_min".into(), finite_or_unit(res.lem.m_alpha_min));
        m.insert(
            "force_residual".into(),
            finite_or_unit(res.lem.force_residual),
        );
        m.insert(
            "moment_residual".into(),
            finite_or_unit(res.lem.moment_residual),
        );
        m.insert("janbu_f0".into(), finite_or_unit(res.lem.janbu_f0));
        m.insert("n_evals".into(), Dynamic::from_int(res.n_evals as INT));
        m.insert(
            "kv".into(),
            res.kv.map(Dynamic::from_float).unwrap_or(Dynamic::UNIT),
        );
        m.insert(
            "message".into(),
            Dynamic::from(ImmutableString::from(res.message.as_str())),
        );
        m.insert(
            "surface_kind".into(),
            Dynamic::from(ImmutableString::from(res.surface.type_label())),
        );
        m.insert("surface".into(), surface_def_to_dynamic(&res.surface));
        methods_map.insert(method.key().into(), Dynamic::from_map(m));
    }
    out.insert("methods".into(), Dynamic::from_map(methods_map));

    let mut errors_map = Map::new();
    for (method, err_msg) in &analysis.errors {
        errors_map.insert(
            method.key().into(),
            Dynamic::from(ImmutableString::from(err_msg.as_str())),
        );
    }
    out.insert("errors".into(), Dynamic::from_map(errors_map));
    out
}

fn finite_or_unit(v: f64) -> Dynamic {
    if v.is_finite() {
        Dynamic::from_float(v)
    } else {
        Dynamic::UNIT
    }
}

fn surface_def_to_dynamic(surface: &SlipSurfaceDef) -> Dynamic {
    let mut m = Map::new();
    match surface {
        SlipSurfaceDef::Circular { xc, yc, r } => {
            m.insert(
                "kind".into(),
                Dynamic::from(ImmutableString::from("circular")),
            );
            m.insert("xc".into(), Dynamic::from_float(*xc));
            m.insert("yc".into(), Dynamic::from_float(*yc));
            m.insert("r".into(), Dynamic::from_float(*r));
        }
        SlipSurfaceDef::Polyline { pts } => {
            m.insert(
                "kind".into(),
                Dynamic::from(ImmutableString::from("polyline")),
            );
            let arr: Array = pts
                .iter()
                .map(|p| {
                    Dynamic::from_array(vec![Dynamic::from_float(p.x), Dynamic::from_float(p.y)])
                })
                .collect();
            m.insert("pts".into(), Dynamic::from_array(arr));
        }
        SlipSurfaceDef::Spline {
            x0,
            x1,
            degree,
            ctrl_y,
        } => {
            m.insert(
                "kind".into(),
                Dynamic::from(ImmutableString::from("spline")),
            );
            m.insert("x0".into(), Dynamic::from_float(*x0));
            m.insert("x1".into(), Dynamic::from_float(*x1));
            m.insert("degree".into(), Dynamic::from_int(*degree as INT));
            let arr: Array = ctrl_y.iter().copied().map(Dynamic::from_float).collect();
            m.insert("ctrl_y".into(), Dynamic::from_array(arr));
        }
    }
    Dynamic::from_map(m)
}

fn build_material_map(
    explicit_name: Option<&str>,
    opts: &Map,
    palette_idx: Option<usize>,
) -> std::result::Result<Map, Box<EvalAltResult>> {
    let mut base =
        serde_json::to_value(MaterialSpec::default()).map_err(|e| rhai_err(e.to_string()))?;
    let obj = base.as_object_mut().unwrap();

    if let Some(idx) = palette_idx {
        obj.insert(
            "color".to_string(),
            Value::String(PALETTE[idx % PALETTE.len()].to_string()),
        );
    }

    let opts_json = rhai_map_to_json_object(opts).map_err(|e| rhai_err(e.to_string()))?;
    let has_gamma = opts_json.contains_key("gamma");
    let has_gamma_sat = opts_json.contains_key("gamma_sat");

    for (k, v) in opts_json {
        // Normalize lowercase model shortcuts like "mc" -> "MC", "hb" -> "HB"
        if k == "model" {
            if let Some(s) = v.as_str() {
                obj.insert(k, Value::String(normalize_material_model_key(s)));
                continue;
            }
        }
        obj.insert(k, v);
    }
    if let Some(name) = explicit_name {
        obj.insert("name".to_string(), Value::String(name.to_string()));
    }
    // Convenience: if user sets `gamma` without `gamma_sat`, keep `gamma_sat >= gamma` valid
    if has_gamma && !has_gamma_sat {
        if let Some(g) = obj.get("gamma").cloned() {
            obj.insert("gamma_sat".to_string(), g);
        }
    }

    let spec: MaterialSpec =
        serde_json::from_value(base).map_err(|e| rhai_err(format!("Invalid MaterialSpec: {e}")))?;
    spec.validate().map_err(|e| rhai_err(e.to_string()))?;
    serialize_to_rhai_map(&spec)
}

fn normalize_material_model_key(raw: &str) -> String {
    match raw.trim().to_ascii_uppercase().as_str() {
        "MOHR_COULOMB" | "MOHR-COULOMB" | "MC" => "MC".to_string(),
        "UNDRAINED" | "TRESCA" | "UD" => "UD".to_string(),
        "UNDRAINED_DEPTH" | "UNDRAINED-DEPTH" | "UDG" => "UDG".to_string(),
        "SHANSEP" | "SH" => "SH".to_string(),
        "HARDENING_SOIL" | "HARDENING-SOIL" | "HS" => "HS".to_string(),
        "SANISAND" | "SS" => "SS".to_string(),
        "POWER_LAW" | "POWER-LAW" | "PL" => "PL".to_string(),
        "POWER_CURVE" | "POWER-CURVE" | "PC" => "PC".to_string(),
        "BARTON_BANDIS" | "BARTON-BANDIS" | "BB" => "BB".to_string(),
        "CNI" | "CNI_ROCK_MASS" | "CN" => "CN".to_string(),
        "HOEK_BROWN" | "HOEK-BROWN" | "HB" => "HB".to_string(),
        "HOEK_BROWN_DIRECT" | "HBD" => "HBD".to_string(),
        other => other.to_string(),
    }
}

fn build_support_type_map(
    explicit_name: Option<&str>,
    opts: &Map,
) -> std::result::Result<Map, Box<EvalAltResult>> {
    let mut base =
        serde_json::to_value(SupportType::default()).map_err(|e| rhai_err(e.to_string()))?;
    let obj = base.as_object_mut().unwrap();
    // Let SupportType custom Deserialize derive default orientation from `kind` unless explicitly provided
    if !opts.contains_key("orientation") {
        obj.remove("orientation");
    }
    let opts_json = rhai_map_to_json_object(opts).map_err(|e| rhai_err(e.to_string()))?;
    for (k, v) in opts_json {
        obj.insert(k, v);
    }
    if let Some(name) = explicit_name {
        obj.insert("name".to_string(), Value::String(name.to_string()));
    }
    let st: SupportType =
        serde_json::from_value(base).map_err(|e| rhai_err(format!("Invalid SupportType: {e}")))?;
    st.validate().map_err(|e| rhai_err(e.to_string()))?;
    serialize_to_rhai_map(&st)
}

fn build_facing_type_map(
    explicit_name: Option<&str>,
    opts: &Map,
) -> std::result::Result<Map, Box<EvalAltResult>> {
    let mut base =
        serde_json::to_value(FacingType::default()).map_err(|e| rhai_err(e.to_string()))?;
    let obj = base.as_object_mut().unwrap();
    let opts_json = rhai_map_to_json_object(opts).map_err(|e| rhai_err(e.to_string()))?;
    let explicit_mesh_as = opts_json.contains_key("mesh_as");
    for (k, v) in opts_json {
        obj.insert(k, v);
    }
    if let Some(name) = explicit_name {
        obj.insert("name".to_string(), Value::String(name.to_string()));
    }
    // Sync wire mesh preset area when `mesh` is changed without explicit `mesh_as`
    if !explicit_mesh_as {
        if let Some(mesh_name) = obj.get("mesh").and_then(Value::as_str) {
            if let Some(preset) = ss2d_core::WIRE_MESHES
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(mesh_name))
            {
                if let Some(area) = preset.area_mm2_per_m {
                    obj.insert("mesh_as".to_string(), Value::from(area));
                }
            }
        }
    }
    let ft: FacingType =
        serde_json::from_value(base).map_err(|e| rhai_err(format!("Invalid FacingType: {e}")))?;
    ft.validate().map_err(|e| rhai_err(e.to_string()))?;
    serialize_to_rhai_map(&ft)
}

fn serialize_to_rhai_map<T: serde::Serialize>(
    val: &T,
) -> std::result::Result<Map, Box<EvalAltResult>> {
    let json_val = serde_json::to_value(val).map_err(|e| rhai_err(e.to_string()))?;
    json_to_dynamic(&json_val)
        .try_cast::<Map>()
        .ok_or_else(|| rhai_err("Expected JSON object map"))
}

fn set_nested_field(proj: &mut Map, section: &str, key: &str, val: Dynamic) {
    let mut sub = proj
        .get(section)
        .and_then(|v| v.clone().try_cast::<Map>())
        .unwrap_or_default();
    sub.insert(key.into(), val);
    proj.insert(section.into(), Dynamic::from_map(sub));
}

fn get_array_len(proj: &Map, key: &str) -> usize {
    proj.get(key)
        .and_then(|v| v.clone().try_cast::<Array>())
        .map(|a| a.len())
        .unwrap_or(0)
}

fn push_array_item(proj: &mut Map, key: &str, item: Dynamic) {
    let mut arr = proj
        .get(key)
        .and_then(|v| v.clone().try_cast::<Array>())
        .unwrap_or_default();
    arr.push(item);
    proj.insert(key.into(), Dynamic::from_array(arr));
}

fn upsert_named_entry(proj: &mut Map, key: &str, entry: Map) {
    let target_name = entry
        .get("name")
        .and_then(|v| v.clone().into_immutable_string().ok());
    let mut arr = proj
        .get(key)
        .and_then(|v| v.clone().try_cast::<Array>())
        .unwrap_or_default();
    if let Some(ref name) = target_name {
        for item in &mut arr {
            if let Some(existing) = item.clone().try_cast::<Map>() {
                let cur = existing
                    .get("name")
                    .and_then(|v| v.clone().into_immutable_string().ok());
                if cur.as_deref() == Some(name.as_str()) {
                    *item = Dynamic::from_map(entry);
                    proj.insert(key.into(), Dynamic::from_array(arr));
                    return;
                }
            }
        }
    }
    arr.push(Dynamic::from_map(entry));
    proj.insert(key.into(), Dynamic::from_array(arr));
}

fn dyn_to_f64(d: &Dynamic, label: &str) -> std::result::Result<f64, Box<EvalAltResult>> {
    let v = if let Ok(f) = d.as_float() {
        f
    } else if let Ok(i) = d.as_int() {
        i as f64
    } else {
        return Err(rhai_err(format!("{label}: expected number")));
    };
    if !v.is_finite() {
        return Err(rhai_err(format!("{label}: finite number required")));
    }
    Ok(v)
}

fn parse_point_array(arr: &Array) -> std::result::Result<Point2, Box<EvalAltResult>> {
    if arr.len() != 2 {
        return Err(rhai_err("Point must be an [x, y] pair of 2 numbers."));
    }
    let x = dyn_to_f64(&arr[0], "point.x")?;
    let y = dyn_to_f64(&arr[1], "point.y")?;
    Ok(Point2::new(x, y))
}

fn parse_polyline_array(
    arr: &Array,
    label: &str,
) -> std::result::Result<Vec<Point2>, Box<EvalAltResult>> {
    let mut pts = Vec::with_capacity(arr.len());
    for item in arr {
        let pair = item
            .clone()
            .try_cast::<Array>()
            .ok_or_else(|| rhai_err(format!("{label}: expected array of [x, y] pairs")))?;
        pts.push(parse_point_array(&pair)?);
    }
    Ok(pts)
}

fn parse_optional_range(
    d: &Dynamic,
    label: &str,
) -> std::result::Result<Dynamic, Box<EvalAltResult>> {
    if d.is_unit() {
        return Ok(Dynamic::UNIT);
    }
    let arr = d
        .clone()
        .try_cast::<Array>()
        .ok_or_else(|| rhai_err(format!("{label}: expected [x_min, x_max] or ()")))?;
    let p = parse_point_array(&arr)?;
    Ok(Dynamic::from_array(vec![
        Dynamic::from_float(p.x),
        Dynamic::from_float(p.y),
    ]))
}

/// Convert a `Project` into a flat Rhai `Map` (`project.summary`, `project.external`,
/// `project.materials`, `project.seismic`, etc.).
fn project_to_rhai_map(project: &Project) -> Result<Map> {
    let mut val = project.to_json_value()?;
    let obj = val
        .as_object_mut()
        .ok_or_else(|| ExchangeError::Script("Project serialized to non-object".to_string()))?;

    obj.remove("format");
    obj.remove("version");

    if let Some(Value::Object(geom)) = obj.remove("geometry") {
        for (k, v) in geom {
            obj.insert(k, v);
        }
    }
    if let Some(Value::Object(settings)) = obj.remove("settings") {
        for (k, v) in settings {
            obj.insert(k, v);
        }
    }

    json_to_dynamic(&val)
        .try_cast::<Map>()
        .ok_or_else(|| ExchangeError::Script("Failed to build Rhai Project map".to_string()))
}

/// Convert a flat Rhai `project` `Map` back into a validated `ss2d_core::Project`.
fn rhai_map_to_project(map: &Map) -> Result<Project> {
    let mut flat = rhai_map_to_json_object(map)?;

    let mut geom = match flat.remove("geometry") {
        Some(Value::Object(m)) => m,
        _ => JsonMap::new(),
    };
    for key in [
        "external",
        "material_boundaries",
        "water_table",
        "tension_crack",
        "assignments",
    ] {
        if let Some(v) = flat.remove(key) {
            geom.insert(key.to_string(), v);
        }
    }

    let mut settings = match flat.remove("settings") {
        Some(Value::Object(m)) => m,
        _ => JsonMap::new(),
    };
    for key in ["general", "methods", "groundwater", "seismic", "advanced"] {
        if let Some(v) = flat.remove(key) {
            settings.insert(key.to_string(), v);
        }
    }

    flat.insert(
        "format".to_string(),
        Value::String(ss2d_core::FORMAT.to_string()),
    );
    flat.insert("version".to_string(), Value::from(ss2d_core::VERSION));
    flat.insert("geometry".to_string(), Value::Object(geom));
    flat.insert("settings".to_string(), Value::Object(settings));

    Project::from_json_value(Value::Object(flat)).map_err(|e| ExchangeError::Script(e.to_string()))
}

fn json_to_dynamic(val: &Value) -> Dynamic {
    match val {
        Value::Null => Dynamic::UNIT,
        Value::Bool(b) => Dynamic::from_bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Dynamic::from_int(i)
            } else if let Some(u) = n.as_u64() {
                if let Ok(i) = i64::try_from(u) {
                    Dynamic::from_int(i)
                } else {
                    Dynamic::from_float(u as f64)
                }
            } else if let Some(f) = n.as_f64() {
                Dynamic::from_float(f)
            } else {
                Dynamic::UNIT
            }
        }
        Value::String(s) => Dynamic::from(ImmutableString::from(s.as_str())),
        Value::Array(arr) => {
            let out: Array = arr.iter().map(json_to_dynamic).collect();
            Dynamic::from_array(out)
        }
        Value::Object(obj) => {
            let mut map = Map::new();
            for (k, v) in obj {
                map.insert(k.as_str().into(), json_to_dynamic(v));
            }
            Dynamic::from_map(map)
        }
    }
}

fn rhai_map_to_json_object(map: &Map) -> Result<JsonMap<String, Value>> {
    let mut out = JsonMap::with_capacity(map.len());
    for (k, v) in map {
        out.insert(k.to_string(), dynamic_to_json(v)?);
    }
    Ok(out)
}

fn dynamic_to_json(d: &Dynamic) -> Result<Value> {
    if d.is_unit() {
        Ok(Value::Null)
    } else if let Ok(b) = d.as_bool() {
        Ok(Value::Bool(b))
    } else if let Ok(i) = d.as_int() {
        Ok(Value::from(i))
    } else if let Ok(f) = d.as_float() {
        if !f.is_finite() {
            return Err(ExchangeError::Script(
                "Script produced a non-finite number (NaN or Infinity).".to_string(),
            ));
        }
        Ok(Value::from(f))
    } else if let Ok(s) = d.clone().into_immutable_string() {
        Ok(Value::String(s.to_string()))
    } else if let Some(arr) = d.clone().try_cast::<Array>() {
        let mut out = Vec::with_capacity(arr.len());
        for item in &arr {
            out.push(dynamic_to_json(item)?);
        }
        Ok(Value::Array(out))
    } else if let Some(map) = d.clone().try_cast::<Map>() {
        Ok(Value::Object(rhai_map_to_json_object(&map)?))
    } else {
        Err(ExchangeError::Script(format!(
            "Unsupported Rhai value type '{}' inside project.",
            d.type_name()
        )))
    }
}

/// Ready-to-run geotechnical tutorial & example Rhai scripts for the UI `ScriptDialog`.
pub fn sample_rhai_scripts() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "1. Layered Cut with Water Table & Surcharge",
            r#"// Build a 2-layer soil/rock cut with phreatic water table, tension crack & surcharge
project = empty_project();
project.set_title("Scripted Layered Cut");
project.set_external([[0, -8], [48, -8], [48, 12], [26, 12], [20, 0], [0, 0]]);

project.clear_materials();
project.add_material("Upper Soil", #{ model: "MC", gamma: 19.0, gamma_sat: 20.5, use_sat: true, c: 8.0, phi: 30.0 });
project.add_material("Weathered Rock", #{ model: "HB", gamma: 23.5, sigma_ci: 8000.0, gsi: 40.0, mi: 8.0, d: 0.0 });

project.add_material_boundary([[0, -3], [48, -3]]);
project.assign_material(24.0, 5.0, "Upper Soil");
project.assign_material(24.0, -6.0, "Weathered Rock");

project.set_water_table([[0, -2], [20, -2], [40, 4], [48, 4]]);
project.set_tension_crack([[30, 10], [48, 10]], 0.5);
project.add_distributed_load([29, 12], [40, 12], 15.0, 15.0, "vertical");
project.add_line_load([42, 12], 20.0, 270.0);

project.set_seismic(0.10, 0.0);
project.set_methods(["bishop", "spencer", "gle"]);
project.set_slices(40);
project.set_circular_search("normal");

print(`Built '${project.summary.title}' with ${project.materials.len()} materials and ${project.loads.len()} loads.`);
"#,
        ),
        (
            "2. Soil Nail Wall & Shotcrete Facing",
            r#"// Steep 1H:4V excavation stabilized with a passive soil-nail pattern & Q188 shotcrete facing
project = new_project("Soil Nail Excavation");
project.set_external([[0, -6], [36, -6], [36, 10], [15.5, 10], [13.0, 0], [0, 0]]);

project.clear_materials();
project.add_material("Silty Sand", #{ model: "MC", gamma: 18.8, c: 6.0, phi: 33.0 });

project.add_support_type("Grouted Nail", #{
    kind: "soil_nail",
    spacing: 1.5,
    tensile: 240.0,
    plate: 80.0,
    bond_strength: 45.0,
    application: "passive",
    length: 9.0,
});
project.add_support_pattern([13.0, 0.0], [15.5, 10.0], "Grouted Nail", 1.8, 9.0, 15.0, 0.8);

project.add_facing_type("Shotcrete C25 + Q188", #{
    thickness: 0.12,
    gamma: 24.0,
    tau: 450.0,
    mesh: "Q188",
    mesh_fy: 500.0,
    application: "passive",
});
project.add_facing([13.0, 0.0], [15.5, 10.0], "Shotcrete C25 + Q188");
project.add_distributed_load([17.0, 10.0], [28.0, 10.0], 20.0);

project.set_methods(["bishop", "spencer", "janbu_corrected"]);
print(`Configured ${project.support_patterns.len()} nail pattern and ${project.facings.len()} shotcrete facing.`);
"#,
        ),
        (
            "3. SHANSEP Staged Embankment on Soft Clay",
            r#"// Short-term fill over B-bar SHANSEP soft clay with linear OCR profile
project = new_project("SHANSEP Staged Embankment");
project.set_external([[0, -12], [60, -12], [60, 0], [42, 0], [34, 4], [0, 4]]);

project.clear_materials();
project.add_material("Compacted Fill", #{
    model: "MC",
    gamma: 20.0,
    c: 2.0,
    phi: 34.0,
    use_water: false,
    excess_load: true,
});
project.add_material("Soft Marine Clay", #{
    model: "SH",
    gamma: 16.5,
    gamma_sat: 16.5,
    shansep_s: 0.22,
    shansep_m: 0.80,
    shansep_su_min: 5.0,
    ocr: 2.5,
    ocr_bottom: 1.1,
    ocr_y_top: 0.0,
    ocr_y_bottom: -12.0,
    bbar: 0.95,
});

project.add_material_boundary([[0, 0], [42, 0]]);
project.assign_material(18.0, 2.0, "Compacted Fill");
project.assign_material(30.0, -6.0, "Soft Marine Clay");
project.set_water_table([[0, 0], [60, 0]]);
project.set_failure_direction("left_to_right");
project.set_methods(["bishop", "spencer", "gle"]);

print(`Prepared staged embankment '${project.summary.title}' (failure: ${project.general.failure_direction}).`);
"#,
        ),
        (
            "4. Load & Customize ACADS Benchmark",
            r#"// Load a bundled ACADS benchmark and customize pseudo-static seismic parameters
let presets = list_presets();
print(`Bundled ACADS benchmarks (${presets.len()}):`);
for name in presets {
    print(`  - ${name}`);
}

project = load_preset("ACADS EX1(c) — non-homogeneous slope");
project.summary.title = "ACADS EX1(c) — Custom Seismic Sensitivity";
project.set_seismic(0.12, 0.06, true);
project.set_slices(45);
project.set_circular_search("fine");

print(`Loaded '${project.summary.title}' with kh = ${project.seismic.kh}, kv = ±${project.seismic.kv}.`);
"#,
        ),
    ]
}
