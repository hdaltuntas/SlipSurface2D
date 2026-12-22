//! Layer-based, metre-based 2D DXF geometry exchange.
//!
//! Canonical layers (`R2010`, `$INSUNITS = 6` Metres):
//! - `SS_EXTERNAL` (ACI 7) — closed external slope boundary polygon
//! - `SS_MATERIAL` (ACI 30) — internal material boundary polylines
//! - `SS_ASSIGNMENTS` (ACI 3) — `TEXT` material zone assignments
//! - `SS_WATER` (ACI 5) — phreatic water table polyline
//! - `SS_CRACK` (ACI 1) — tension crack bottom polyline
//! - `SS_SURFACE` (ACI 4) — user-defined slip surface polyline or `CIRCLE`
//! - `SS_SLIP_LIMITS_LEFT` / `SS_SLIP_LIMITS_RIGHT` (ACI 2) — slip search `x` limits
//! - `SS_LOADS` (ACI 1), `SS_SUPPORT` (ACI 6), `SS_FACINGS` (ACI 8) — exported reference geometry
//! - `SS_ANNOTATIONS` (ACI 1) — drawing notes and shapes

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::Cursor;
use std::path::Path;

use dxf::entities::{
    Arc as DxfArc, Circle as DxfCircle, Entity, EntityType, Line as DxfLine, LwPolyline, Polyline,
    Spline as DxfSpline, Text as DxfText,
};
use dxf::enums::{AcadVersion, Units};
use dxf::tables::Layer;
use dxf::{Color, Drawing, LwPolylineVertex, Point as DxfPoint};
use ss2d_core::{
    empty_project, is_strictly_increasing_x, point_segment_distance, Annotation, AnnotationKind,
    BBox, FixedCircle, Load, MaterialAssignment, MaterialSpec, Point2, Project, SurfaceType,
    PALETTE,
};

use crate::{ExchangeError, Result};

/// Maximum DXF file size accepted by `import_dxf` (50 MiB).
pub const MAX_DXF_BYTES: u64 = 50 * 1024 * 1024;
/// Maximum number of modelspace entities accepted by `import_dxf`.
pub const MAX_DXF_ENTITIES: usize = 20_000;
/// Maximum number of flattened vertices per entity at 1 cm chord accuracy.
pub const MAX_DXF_VERTICES: usize = 20_000;

const FLATTEN_TOL_METRES: f64 = 0.01;
const PLANAR_Z_TOL_METRES: f64 = 1e-6;
const DEDUP_DIST_SQ: f64 = 1e-18;
const CLOSURE_DIST_SQ: f64 = 1e-12;

/// Export project boundary, assignments, water/crack/surface, limits, loads, supports, facings,
/// and annotations to an R2010 metre-unit DXF file.
pub fn export_dxf(project: &Project, path: impl AsRef<Path>) -> Result<()> {
    if !project.has_geometry() {
        return Err(ExchangeError::Dxf(
            "Draw an external boundary first.".to_string(),
        ));
    }

    let mut drawing = Drawing::new();
    drawing.header.version = AcadVersion::R2010;
    drawing.header.default_drawing_units = Units::Meters;

    let mut registered_layers: HashSet<String> = HashSet::new();

    // 1. External boundary (closed LWPOLYLINE on SS_EXTERNAL, ACI 7)
    add_lwpolyline(
        &mut drawing,
        &mut registered_layers,
        "SS_EXTERNAL",
        7,
        &project.external,
        true,
    );

    // 2. Material boundaries (open LWPOLYLINE on SS_MATERIAL, ACI 30)
    for boundary in &project.material_boundaries {
        add_lwpolyline(
            &mut drawing,
            &mut registered_layers,
            "SS_MATERIAL",
            30,
            boundary,
            false,
        );
    }

    // 3. Material region assignments (TEXT on SS_ASSIGNMENTS, ACI 3)
    for assign in &project.assignments {
        add_text(
            &mut drawing,
            &mut registered_layers,
            "SS_ASSIGNMENTS",
            3,
            assign.point,
            0.5,
            &assign.material,
        );
    }

    // 4. Water table (open LWPOLYLINE on SS_WATER, ACI 5)
    if let Some(wt) = &project.water_table {
        add_lwpolyline(
            &mut drawing,
            &mut registered_layers,
            "SS_WATER",
            5,
            wt,
            false,
        );
    }

    // 5. Tension crack (open LWPOLYLINE on SS_CRACK, ACI 1)
    if let Some(tc) = &project.tension_crack {
        add_lwpolyline(
            &mut drawing,
            &mut registered_layers,
            "SS_CRACK",
            1,
            tc,
            false,
        );
    }

    // 6. User slip surface (SS_SURFACE, ACI 4). Only one, as import accepts a single entity:
    // the fixed circle if there is one, as in the analysis, otherwise the polyline.
    if let Some(circle) = &project.surfaces.user_circle {
        add_circle(
            &mut drawing,
            &mut registered_layers,
            "SS_SURFACE",
            4,
            Point2::new(circle.xc, circle.yc),
            circle.r,
        );
    } else if let Some(us) = &project.surfaces.user_surface {
        add_lwpolyline(
            &mut drawing,
            &mut registered_layers,
            "SS_SURFACE",
            4,
            us,
            false,
        );
    }

    // 7. Slip surface search limits (SS_SLIP_LIMITS_LEFT / SS_SLIP_LIMITS_RIGHT, ACI 2)
    let y_ref = BBox::from_points(&project.external)
        .map(|b| b.max_y)
        .unwrap_or(0.0);
    if let Some([x1, x2]) = project.surfaces.left_range {
        add_lwpolyline(
            &mut drawing,
            &mut registered_layers,
            "SS_SLIP_LIMITS_LEFT",
            2,
            &[Point2::new(x1, y_ref), Point2::new(x2, y_ref)],
            false,
        );
    }
    if let Some([x1, x2]) = project.surfaces.right_range {
        add_lwpolyline(
            &mut drawing,
            &mut registered_layers,
            "SS_SLIP_LIMITS_RIGHT",
            2,
            &[Point2::new(x1, y_ref), Point2::new(x2, y_ref)],
            false,
        );
    }

    // 8. External loads reference geometry (SS_LOADS, ACI 1)
    for load in &project.loads {
        match load {
            Load::Distributed { points, .. } => {
                add_lwpolyline(
                    &mut drawing,
                    &mut registered_layers,
                    "SS_LOADS",
                    1,
                    points,
                    false,
                );
            }
            Load::Line { point, angle, .. } => {
                let rad = angle.to_radians();
                let tail = Point2::new(point.x - rad.cos(), point.y - rad.sin());
                add_line(
                    &mut drawing,
                    &mut registered_layers,
                    "SS_LOADS",
                    1,
                    tail,
                    *point,
                );
            }
        }
    }

    // 9. Supports reference geometry (SS_SUPPORT, ACI 6)
    for support in &project.supports {
        add_lwpolyline(
            &mut drawing,
            &mut registered_layers,
            "SS_SUPPORT",
            6,
            &[support.a, support.b],
            false,
        );
    }

    // 10. Facings reference geometry (SS_FACINGS, ACI 8)
    for facing in &project.facings {
        let pts = facing.display_points();
        add_lwpolyline(
            &mut drawing,
            &mut registered_layers,
            "SS_FACINGS",
            8,
            &pts,
            false,
        );
    }

    // 11. Drawing annotations (SS_ANNOTATIONS, ACI 1)
    for ann in &project.annotations {
        match ann.kind {
            AnnotationKind::Text => {
                if let Some(&pt) = ann.pts.first() {
                    let height = (f64::from(ann.size) * 0.05).max(0.2);
                    add_text(
                        &mut drawing,
                        &mut registered_layers,
                        "SS_ANNOTATIONS",
                        1,
                        pt,
                        height,
                        &ann.text,
                    );
                }
            }
            AnnotationKind::Line | AnnotationKind::Arrow => {
                if ann.pts.len() >= 2 {
                    add_lwpolyline(
                        &mut drawing,
                        &mut registered_layers,
                        "SS_ANNOTATIONS",
                        1,
                        &ann.pts[..2],
                        false,
                    );
                }
            }
            AnnotationKind::Rect => {
                if ann.pts.len() >= 2 {
                    let p0 = ann.pts[0];
                    let p1 = ann.pts[1];
                    let corners = [
                        Point2::new(p0.x, p0.y),
                        Point2::new(p1.x, p0.y),
                        Point2::new(p1.x, p1.y),
                        Point2::new(p0.x, p1.y),
                    ];
                    add_lwpolyline(
                        &mut drawing,
                        &mut registered_layers,
                        "SS_ANNOTATIONS",
                        1,
                        &corners,
                        true,
                    );
                }
            }
            AnnotationKind::Ellipse => {
                if ann.pts.len() >= 2 {
                    let p0 = ann.pts[0];
                    let p1 = ann.pts[1];
                    let cx = 0.5 * (p0.x + p1.x);
                    let cy = 0.5 * (p0.y + p1.y);
                    let rx = 0.5 * (p1.x - p0.x).abs();
                    let ry = 0.5 * (p1.y - p0.y).abs();
                    if rx > 1e-9 && (rx - ry).abs() <= 1e-6 {
                        add_circle(
                            &mut drawing,
                            &mut registered_layers,
                            "SS_ANNOTATIONS",
                            1,
                            Point2::new(cx, cy),
                            rx,
                        );
                    } else if rx > 1e-9 && ry > 1e-9 {
                        let mut ring = Vec::with_capacity(32);
                        for k in 0..32 {
                            let th = std::f64::consts::TAU * (k as f64) / 32.0;
                            ring.push(Point2::new(cx + rx * th.cos(), cy + ry * th.sin()));
                        }
                        add_lwpolyline(
                            &mut drawing,
                            &mut registered_layers,
                            "SS_ANNOTATIONS",
                            1,
                            &ring,
                            true,
                        );
                    }
                }
            }
        }
    }

    let path = path.as_ref();
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    drawing
        .save_file(path)
        .map_err(|e| ExchangeError::Dxf(e.to_string()))?;
    Ok(())
}

fn ensure_layer(
    drawing: &mut Drawing,
    registered: &mut HashSet<String>,
    name: &str,
    aci_color: u8,
) {
    if name != "0" && registered.insert(name.to_string()) {
        drawing.add_layer(Layer {
            name: name.to_string(),
            color: Color::from_index(aci_color),
            ..Default::default()
        });
    }
}

fn add_lwpolyline(
    drawing: &mut Drawing,
    registered: &mut HashSet<String>,
    layer: &str,
    aci: u8,
    pts: &[Point2],
    closed: bool,
) {
    if pts.is_empty() {
        return;
    }
    ensure_layer(drawing, registered, layer, aci);
    let mut poly = LwPolyline {
        vertices: pts
            .iter()
            .map(|p| LwPolylineVertex {
                x: p.x,
                y: p.y,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    poly.set_is_closed(closed);
    let mut entity = Entity::new(EntityType::LwPolyline(poly));
    entity.common.layer = layer.to_string();
    drawing.add_entity(entity);
}

fn add_line(
    drawing: &mut Drawing,
    registered: &mut HashSet<String>,
    layer: &str,
    aci: u8,
    a: Point2,
    b: Point2,
) {
    ensure_layer(drawing, registered, layer, aci);
    let ln = DxfLine::new(DxfPoint::new(a.x, a.y, 0.0), DxfPoint::new(b.x, b.y, 0.0));
    let mut entity = Entity::new(EntityType::Line(ln));
    entity.common.layer = layer.to_string();
    drawing.add_entity(entity);
}

fn add_circle(
    drawing: &mut Drawing,
    registered: &mut HashSet<String>,
    layer: &str,
    aci: u8,
    center: Point2,
    radius: f64,
) {
    if radius <= 0.0 {
        return;
    }
    ensure_layer(drawing, registered, layer, aci);
    let circ = DxfCircle::new(DxfPoint::new(center.x, center.y, 0.0), radius);
    let mut entity = Entity::new(EntityType::Circle(circ));
    entity.common.layer = layer.to_string();
    drawing.add_entity(entity);
}

fn add_text(
    drawing: &mut Drawing,
    registered: &mut HashSet<String>,
    layer: &str,
    aci: u8,
    pos: Point2,
    height: f64,
    value: &str,
) {
    if value.trim().is_empty() {
        return;
    }
    ensure_layer(drawing, registered, layer, aci);
    let txt = DxfText {
        location: DxfPoint::new(pos.x, pos.y, 0.0),
        text_height: height,
        value: value.to_string(),
        ..Default::default()
    };
    let mut entity = Entity::new(EntityType::Text(txt));
    entity.common.layer = layer.to_string();
    drawing.add_entity(entity);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LimitSide {
    Left,
    Right,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayerRole {
    External,
    Layer0,
    Material,
    Assignments,
    Water,
    Crack,
    Surface,
    SlipLimits(LimitSide),
    Annotations,
    Other,
}

fn classify_layer(layer_upper: &str) -> LayerRole {
    match layer_upper {
        "SS_EXTERNAL" | "EXTERNAL" => LayerRole::External,
        "0" => LayerRole::Layer0,
        "SS_MATERIAL" | "MATERIAL" | "MATERIALS" => LayerRole::Material,
        s if s.starts_with("SS_MATERIAL_") || s.starts_with("MATERIAL_") => LayerRole::Material,
        "SS_ASSIGNMENTS" | "ASSIGNMENTS" | "SS_ASSIGNMENT" | "ASSIGNMENT" => LayerRole::Assignments,
        "SS_WATER" | "WATER_TABLE" | "WATER" => LayerRole::Water,
        "SS_CRACK" | "TENSION_CRACK" | "CRACK" => LayerRole::Crack,
        "SS_SURFACE" | "SLIP_SURFACE" | "SURFACE" => LayerRole::Surface,
        "SS_SLIP_LIMITS_LEFT" | "SLIP_LIMITS_LEFT" => LayerRole::SlipLimits(LimitSide::Left),
        "SS_SLIP_LIMITS_RIGHT" | "SLIP_LIMITS_RIGHT" => LayerRole::SlipLimits(LimitSide::Right),
        "SS_SLIP_LIMITS" | "SLIP_LIMITS" => LayerRole::SlipLimits(LimitSide::Auto),
        "SS_ANNOTATIONS" | "ANNOTATIONS" | "SS_ANNOTATION" | "ANNOTATION" => LayerRole::Annotations,
        _ => LayerRole::Other,
    }
}

#[derive(Debug, Clone)]
struct ExtractedCurve {
    pts: Vec<Point2>,
    closed: bool,
    kind: &'static str,
    chainable: bool,
}

/// Import planar cross-section geometry from a DXF file, returning `(project, warnings)`
///.
pub fn import_dxf(path: impl AsRef<Path>) -> Result<(Project, Vec<String>)> {
    let path = path.as_ref();
    let meta = fs::metadata(path)?;
    let size = meta.len();
    if size > MAX_DXF_BYTES {
        return Err(ExchangeError::Dxf(format!(
            "The DXF file is {:.0} MB; files above {} MB are not imported. Export only the cross-section layers.",
            size as f64 / 1e6,
            MAX_DXF_BYTES / (1024 * 1024)
        )));
    }

    let raw_bytes = fs::read(path)?;
    let (drawing, raw_units_override) = load_dxf_preserving_raw_units(&raw_bytes)?;

    let modelspace_entities: Vec<&Entity> = drawing
        .entities()
        .filter(|e| !e.common.is_in_paper_space)
        .collect();
    if modelspace_entities.len() > MAX_DXF_ENTITIES {
        return Err(ExchangeError::Dxf(format!(
            "The DXF has {} entities (limit {MAX_DXF_ENTITIES}). Export only the cross-section layers.",
            modelspace_entities.len()
        )));
    }

    let raw_units = raw_units_override.unwrap_or(drawing.header.default_drawing_units as i32);
    let mut warnings: Vec<String> = Vec::new();
    let factor = unit_scale_to_metres(raw_units, &mut warnings);

    let mut project = empty_project();
    project.summary.title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported DXF")
        .to_string();

    let mut raw_external: Vec<ExtractedCurve> = Vec::new();
    let mut raw_layer0: Vec<ExtractedCurve> = Vec::new();
    let mut raw_material: Vec<ExtractedCurve> = Vec::new();
    let mut raw_water: Vec<ExtractedCurve> = Vec::new();
    let mut raw_crack: Vec<ExtractedCurve> = Vec::new();
    let mut raw_surface: Vec<ExtractedCurve> = Vec::new();
    let mut surface_circles: Vec<FixedCircle> = Vec::new();
    let mut limit_left_xs: Vec<f64> = Vec::new();
    let mut limit_right_xs: Vec<f64> = Vec::new();
    let mut limit_auto_ranges: Vec<[f64; 2]> = Vec::new();
    let mut imported_assignments: Vec<MaterialAssignment> = Vec::new();
    let mut ignored: BTreeSet<String> = BTreeSet::new();

    for entity in modelspace_entities {
        let layer_raw = entity.common.layer.trim();
        let layer_upper = layer_raw.to_ascii_uppercase();
        let role = classify_layer(&layer_upper);

        match &entity.specific {
            EntityType::LwPolyline(lw) => {
                let curve = extract_lwpolyline(lw, entity.common.elevation, layer_raw, factor)?;
                route_curve(
                    curve,
                    role,
                    &layer_upper,
                    &mut raw_external,
                    &mut raw_layer0,
                    &mut raw_material,
                    &mut raw_water,
                    &mut raw_crack,
                    &mut raw_surface,
                    &mut limit_left_xs,
                    &mut limit_right_xs,
                    &mut limit_auto_ranges,
                    &mut project.annotations,
                    &mut ignored,
                );
            }
            EntityType::Polyline(pl) => {
                let curve = extract_polyline(pl, layer_raw, factor)?;
                route_curve(
                    curve,
                    role,
                    &layer_upper,
                    &mut raw_external,
                    &mut raw_layer0,
                    &mut raw_material,
                    &mut raw_water,
                    &mut raw_crack,
                    &mut raw_surface,
                    &mut limit_left_xs,
                    &mut limit_right_xs,
                    &mut limit_auto_ranges,
                    &mut project.annotations,
                    &mut ignored,
                );
            }
            EntityType::Line(ln) => {
                let curve = extract_line(ln, factor)?;
                route_curve(
                    curve,
                    role,
                    &layer_upper,
                    &mut raw_external,
                    &mut raw_layer0,
                    &mut raw_material,
                    &mut raw_water,
                    &mut raw_crack,
                    &mut raw_surface,
                    &mut limit_left_xs,
                    &mut limit_right_xs,
                    &mut limit_auto_ranges,
                    &mut project.annotations,
                    &mut ignored,
                );
            }
            EntityType::Arc(arc) => {
                let curve = extract_arc(arc, layer_raw, factor)?;
                route_curve(
                    curve,
                    role,
                    &layer_upper,
                    &mut raw_external,
                    &mut raw_layer0,
                    &mut raw_material,
                    &mut raw_water,
                    &mut raw_crack,
                    &mut raw_surface,
                    &mut limit_left_xs,
                    &mut limit_right_xs,
                    &mut limit_auto_ranges,
                    &mut project.annotations,
                    &mut ignored,
                );
            }
            EntityType::Spline(sp) => {
                let curve = extract_spline(sp, layer_raw, factor)?;
                route_curve(
                    curve,
                    role,
                    &layer_upper,
                    &mut raw_external,
                    &mut raw_layer0,
                    &mut raw_material,
                    &mut raw_water,
                    &mut raw_crack,
                    &mut raw_surface,
                    &mut limit_left_xs,
                    &mut limit_right_xs,
                    &mut limit_auto_ranges,
                    &mut project.annotations,
                    &mut ignored,
                );
            }
            EntityType::Circle(circ) => {
                check_planar_z(circ.center.z, factor)?;
                if circ.normal.x.abs() > 1e-6 || circ.normal.y.abs() > 1e-6 {
                    return Err(ExchangeError::Dxf(
                        "Only planar XY geometry at Z=0 is supported.".to_string(),
                    ));
                }
                let r_m = circ.radius * factor;
                if !r_m.is_finite() || r_m <= 0.0 {
                    return Err(ExchangeError::Dxf(
                        "DXF CIRCLE radius must be positive.".to_string(),
                    ));
                }
                let cx = if circ.normal.z < 0.0 {
                    -circ.center.x * factor
                } else {
                    circ.center.x * factor
                };
                let cy = circ.center.y * factor;
                match role {
                    LayerRole::Surface => {
                        surface_circles.push(FixedCircle::new(cx, cy, r_m));
                    }
                    LayerRole::Annotations => {
                        project.annotations.push(Annotation {
                            kind: AnnotationKind::Ellipse,
                            pts: vec![
                                Point2::new(cx - r_m, cy - r_m),
                                Point2::new(cx + r_m, cy + r_m),
                            ],
                            color: "#c0392b".to_string(),
                            width: 1.5,
                            fill: None,
                            text: String::new(),
                            size: 10,
                            bold: false,
                            box_bg: true,
                            extra: Default::default(),
                        });
                    }
                    LayerRole::External | LayerRole::Layer0 | LayerRole::Material => {
                        let curve = flatten_circle_curve(circ, layer_raw, factor)?;
                        route_curve(
                            curve,
                            role,
                            &layer_upper,
                            &mut raw_external,
                            &mut raw_layer0,
                            &mut raw_material,
                            &mut raw_water,
                            &mut raw_crack,
                            &mut raw_surface,
                            &mut limit_left_xs,
                            &mut limit_right_xs,
                            &mut limit_auto_ranges,
                            &mut project.annotations,
                            &mut ignored,
                        );
                    }
                    _ => {
                        ignored.insert(format!("CIRCLE / {layer_upper}"));
                    }
                }
            }
            EntityType::ModelPoint(pt) => {
                check_planar_z(pt.location.z, factor)?;
                let x = pt.location.x * factor;
                match role {
                    LayerRole::SlipLimits(LimitSide::Left) => limit_left_xs.push(x),
                    LayerRole::SlipLimits(LimitSide::Right) => limit_right_xs.push(x),
                    LayerRole::SlipLimits(LimitSide::Auto) => limit_auto_ranges.push([x, x]),
                    _ => {
                        ignored.insert("POINT".to_string());
                    }
                }
            }
            EntityType::Text(txt) => {
                check_planar_z(txt.location.z, factor)?;
                let pt = Point2::new(txt.location.x * factor, txt.location.y * factor);
                let clean = txt.value.trim();
                handle_text_entity(
                    "TEXT",
                    pt,
                    clean,
                    role,
                    &mut imported_assignments,
                    &mut project.annotations,
                    &mut ignored,
                );
            }
            EntityType::MText(mt) => {
                check_planar_z(mt.insertion_point.z, factor)?;
                let pt = Point2::new(mt.insertion_point.x * factor, mt.insertion_point.y * factor);
                let mut combined = mt.text.clone();
                for ext in &mt.extended_text {
                    combined.push_str(ext);
                }
                let clean = strip_mtext_formatting(&combined);
                handle_text_entity(
                    "MTEXT",
                    pt,
                    clean.trim(),
                    role,
                    &mut imported_assignments,
                    &mut project.annotations,
                    &mut ignored,
                );
            }
            other => {
                ignored.insert(dxf_entity_name(other).to_string());
            }
        }
    }

    // Chain connected LINE / ARC segments on each geometry layer
    let chained_external = chain_layer_curves(raw_external);
    let chained_layer0 = chain_layer_curves(raw_layer0);
    let chained_material = chain_layer_curves(raw_material);
    let chained_water = chain_layer_curves(raw_water);
    let chained_crack = chain_layer_curves(raw_crack);
    let chained_surface = chain_layer_curves(raw_surface);

    // Resolve external boundary: SS_EXTERNAL takes precedence over closed entities on layer "0"
    let mut external_ss: Vec<Vec<Point2>> = Vec::new();
    for curve in chained_external {
        if !curve.closed || curve.pts.len() < 3 {
            return Err(ExchangeError::Dxf(
                "SS_EXTERNAL must be a closed polyline.".to_string(),
            ));
        }
        external_ss.push(curve.pts);
    }

    let mut external_0: Vec<(Vec<Point2>, &'static str)> = Vec::new();
    for curve in chained_layer0 {
        if curve.closed && curve.pts.len() >= 3 {
            external_0.push((curve.pts, curve.kind));
        } else {
            ignored.insert(format!("{} / 0", curve.kind));
        }
    }

    let resolved_external = if !external_ss.is_empty() {
        for (_, kind) in &external_0 {
            ignored.insert(format!("{kind} / 0"));
        }
        external_ss
    } else {
        external_0.into_iter().map(|(pts, _)| pts).collect()
    };

    if resolved_external.len() != 1 {
        return Err(ExchangeError::Dxf(
            "DXF needs exactly one closed SS_EXTERNAL (or layer 0) boundary.".to_string(),
        ));
    }
    let ext_poly = resolved_external.into_iter().next().unwrap();
    validate_external_polygon(&ext_poly)?;
    project.external = ext_poly;

    // Material boundaries
    let ext_bbox = BBox::from_points(&project.external).unwrap_or_default();
    for curve in chained_material {
        let mut pts = curve.pts;
        if curve.closed && pts.len() >= 3 {
            let first = pts[0];
            pts.push(first);
        }
        if pts.len() >= 2 {
            if let Some(mb_bbox) = BBox::from_points(&pts) {
                if !mb_bbox.intersects(&ext_bbox.expand(1e-6)) {
                    warnings.push(
                        "A material boundary lies outside the external boundary.".to_string(),
                    );
                }
            }
            project.material_boundaries.push(pts);
        }
    }

    // Water table (SS_WATER)
    if chained_water.len() > 1 {
        return Err(ExchangeError::Dxf(
            "Multiple entities on SS_WATER; join them before importing.".to_string(),
        ));
    }
    if let Some(curve) = chained_water.into_iter().next() {
        let pts = normalize_left_to_right(curve.pts, "SS_WATER", &mut warnings);
        if pts.len() < 2
            || pts.windows(2).any(|w| w[1].x < w[0].x)
            || pts.last().unwrap().x <= pts[0].x
        {
            return Err(ExchangeError::Dxf(
                "Water table points must be in increasing x order.".to_string(),
            ));
        }
        project.water_table = Some(pts);
    }

    // Tension crack (SS_CRACK)
    if chained_crack.len() > 1 {
        return Err(ExchangeError::Dxf(
            "Multiple entities on SS_CRACK; join them before importing.".to_string(),
        ));
    }
    if let Some(curve) = chained_crack.into_iter().next() {
        let pts = normalize_left_to_right(curve.pts, "SS_CRACK", &mut warnings);
        if pts.len() < 2 {
            return Err(ExchangeError::Dxf(
                "The tension crack line needs at least 2 points with different x values."
                    .to_string(),
            ));
        }
        project.tension_crack = Some(pts);
    }

    // User slip surface / fixed circle (SS_SURFACE)
    let total_surface_entities = chained_surface.len() + surface_circles.len();
    if total_surface_entities > 1 {
        return Err(ExchangeError::Dxf(
            "Multiple entities on SS_SURFACE; join them before importing.".to_string(),
        ));
    }
    if let Some(circle) = surface_circles.into_iter().next() {
        circle.validate()?;
        project.surfaces.user_circle = Some(circle);
        project.surfaces.surface_type = SurfaceType::User;
        project.surfaces.search = "none".to_string();
    } else if let Some(curve) = chained_surface.into_iter().next() {
        let pts = normalize_left_to_right(curve.pts, "SS_SURFACE", &mut warnings);
        if !is_strictly_increasing_x(&pts) {
            return Err(ExchangeError::Dxf(
                "User surface: points must have strictly increasing x values.".to_string(),
            ));
        }
        project.surfaces.user_surface = Some(pts);
        project.surfaces.surface_type = SurfaceType::User;
        project.surfaces.search = "none".to_string();
    }

    // Slip surface search x limits
    if limit_left_xs.len() >= 2 {
        let lo = limit_left_xs.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = limit_left_xs
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        project.surfaces.left_range = Some([lo, hi]);
    }
    if limit_right_xs.len() >= 2 {
        let lo = limit_right_xs.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = limit_right_xs
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        project.surfaces.right_range = Some([lo, hi]);
    }
    if !limit_auto_ranges.is_empty()
        && project.surfaces.left_range.is_none()
        && project.surfaces.right_range.is_none()
    {
        limit_auto_ranges.sort_by(|a, b| a[0].total_cmp(&b[0]));
        if limit_auto_ranges.len() >= 2 {
            project.surfaces.left_range = Some(limit_auto_ranges[0]);
            project.surfaces.right_range = Some(limit_auto_ranges[1]);
        } else if limit_auto_ranges.len() == 1 {
            let r = limit_auto_ranges[0];
            let mid = 0.5 * (r[0] + r[1]);
            if mid <= ext_bbox.center().x {
                project.surfaces.left_range = Some(r);
            } else {
                project.surfaces.right_range = Some(r);
            }
        }
    }

    // Material assignments (TEXT / MTEXT on SS_ASSIGNMENTS)
    if !imported_assignments.is_empty() {
        let mut materials: Vec<MaterialSpec> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for a in &imported_assignments {
            if seen.insert(a.material.clone()) {
                let color = PALETTE[(materials.len()) % PALETTE.len()].to_string();
                materials.push(MaterialSpec {
                    name: a.material.clone(),
                    color,
                    ..MaterialSpec::default()
                });
            }
        }
        project.materials = materials;
        project.assignments = imported_assignments;
    }

    if !ignored.is_empty() {
        let list: Vec<&str> = ignored.iter().map(String::as_str).collect();
        warnings.push(format!("Skipped entities/layers: {}", list.join(", ")));
    }
    warnings.push(
        "DXF transfers geometry only. Assign materials, loads and supports separately.".to_string(),
    );

    Ok((project, warnings))
}

#[allow(clippy::too_many_arguments)]
fn route_curve(
    curve: ExtractedCurve,
    role: LayerRole,
    layer_upper: &str,
    raw_external: &mut Vec<ExtractedCurve>,
    raw_layer0: &mut Vec<ExtractedCurve>,
    raw_material: &mut Vec<ExtractedCurve>,
    raw_water: &mut Vec<ExtractedCurve>,
    raw_crack: &mut Vec<ExtractedCurve>,
    raw_surface: &mut Vec<ExtractedCurve>,
    limit_left_xs: &mut Vec<f64>,
    limit_right_xs: &mut Vec<f64>,
    limit_auto_ranges: &mut Vec<[f64; 2]>,
    annotations: &mut Vec<Annotation>,
    ignored: &mut BTreeSet<String>,
) {
    match role {
        LayerRole::External => raw_external.push(curve),
        LayerRole::Layer0 => raw_layer0.push(curve),
        LayerRole::Material => raw_material.push(curve),
        LayerRole::Water => raw_water.push(curve),
        LayerRole::Crack => raw_crack.push(curve),
        LayerRole::Surface => raw_surface.push(curve),
        LayerRole::SlipLimits(side) => {
            if !curve.pts.is_empty() {
                let lo = curve.pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
                let hi = curve
                    .pts
                    .iter()
                    .map(|p| p.x)
                    .fold(f64::NEG_INFINITY, f64::max);
                match side {
                    LimitSide::Left => {
                        limit_left_xs.push(lo);
                        limit_left_xs.push(hi);
                    }
                    LimitSide::Right => {
                        limit_right_xs.push(lo);
                        limit_right_xs.push(hi);
                    }
                    LimitSide::Auto => {
                        limit_auto_ranges.push([lo, hi]);
                    }
                }
            }
        }
        LayerRole::Annotations => {
            if curve.closed && curve.pts.len() == 4 {
                if let Some(bb) = BBox::from_points(&curve.pts) {
                    annotations.push(Annotation {
                        kind: AnnotationKind::Rect,
                        pts: vec![
                            Point2::new(bb.min_x, bb.min_y),
                            Point2::new(bb.max_x, bb.max_y),
                        ],
                        color: "#c0392b".to_string(),
                        width: 1.5,
                        fill: None,
                        text: String::new(),
                        size: 10,
                        bold: false,
                        box_bg: true,
                        extra: Default::default(),
                    });
                }
            } else if curve.closed && curve.pts.len() > 4 {
                if let Some(bb) = BBox::from_points(&curve.pts) {
                    annotations.push(Annotation {
                        kind: AnnotationKind::Ellipse,
                        pts: vec![
                            Point2::new(bb.min_x, bb.min_y),
                            Point2::new(bb.max_x, bb.max_y),
                        ],
                        color: "#c0392b".to_string(),
                        width: 1.5,
                        fill: None,
                        text: String::new(),
                        size: 10,
                        bold: false,
                        box_bg: true,
                        extra: Default::default(),
                    });
                }
            } else if curve.pts.len() >= 2 {
                for seg in curve.pts.windows(2) {
                    annotations.push(Annotation {
                        kind: AnnotationKind::Line,
                        pts: vec![seg[0], seg[1]],
                        color: "#c0392b".to_string(),
                        width: 1.5,
                        fill: None,
                        text: String::new(),
                        size: 10,
                        bold: false,
                        box_bg: true,
                        extra: Default::default(),
                    });
                }
            }
        }
        LayerRole::Assignments | LayerRole::Other => {
            ignored.insert(format!("{} / {layer_upper}", curve.kind));
        }
    }
}

fn handle_text_entity(
    dxf_kind: &'static str,
    pt: Point2,
    text: &str,
    role: LayerRole,
    assignments: &mut Vec<MaterialAssignment>,
    annotations: &mut Vec<Annotation>,
    ignored: &mut BTreeSet<String>,
) {
    if text.is_empty() {
        return;
    }
    match role {
        LayerRole::Assignments => {
            assignments.push(MaterialAssignment::new(pt, text));
        }
        LayerRole::Annotations => {
            annotations.push(Annotation {
                kind: AnnotationKind::Text,
                pts: vec![pt],
                color: "#c0392b".to_string(),
                width: 1.5,
                fill: None,
                text: text.to_string(),
                size: 10,
                bold: false,
                box_bg: true,
                extra: Default::default(),
            });
        }
        _ => {
            ignored.insert(dxf_kind.to_string());
        }
    }
}

fn strip_mtext_formatting(raw: &str) -> String {
    let mut s = raw.replace("\\P", "\n").replace("\\~", " ");
    if s.starts_with('{') && s.ends_with('}') && s.len() >= 2 {
        s = s[1..s.len() - 1].to_string();
    }
    // Strip leading font/alignment control blocks like `\A1;` or `\fArial|b0|i0;`
    while s.starts_with('\\') {
        if let Some(semi) = s.find(';') {
            s = s[semi + 1..].to_string();
        } else {
            break;
        }
    }
    s
}

/// Load a DXF byte buffer, extracting and sanitizing any `$INSUNITS` integer code outside
/// `0..=20` (such as `21` = US Survey Feet or unknown code `99`) so `dxf::Drawing::load`
/// never fails on unsupported enum values.
fn load_dxf_preserving_raw_units(raw_bytes: &[u8]) -> Result<(Drawing, Option<i32>)> {
    if raw_bytes.starts_with(b"AutoCAD Binary DXF") {
        let mut cursor = Cursor::new(raw_bytes);
        let drawing = Drawing::load(&mut cursor).map_err(|e| ExchangeError::Dxf(e.to_string()))?;
        return Ok((drawing, None));
    }

    let raw_units = scan_ascii_insunits(raw_bytes);
    if let Some(code) = raw_units {
        if !(0..=20).contains(&code) {
            let patched = patch_ascii_insunits_to_zero(raw_bytes);
            let mut cursor = Cursor::new(patched);
            let drawing =
                Drawing::load(&mut cursor).map_err(|e| ExchangeError::Dxf(e.to_string()))?;
            return Ok((drawing, Some(code)));
        }
    }

    let mut cursor = Cursor::new(raw_bytes);
    let drawing = Drawing::load(&mut cursor).map_err(|e| ExchangeError::Dxf(e.to_string()))?;
    Ok((drawing, raw_units))
}

fn scan_ascii_insunits(raw_bytes: &[u8]) -> Option<i32> {
    let text = std::str::from_utf8(raw_bytes).ok()?;
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed == "$INSUNITS" {
            let group_code = lines.next()?.trim();
            let val_line = lines.next()?.trim();
            if group_code == "70" {
                if let Ok(code) = val_line.parse::<i32>() {
                    return Some(code);
                }
            }
        } else if trimmed == "ENTITIES" {
            break;
        }
    }
    None
}

fn patch_ascii_insunits_to_zero(raw_bytes: &[u8]) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(raw_bytes) else {
        return raw_bytes.to_vec();
    };
    let mut out = String::with_capacity(text.len());
    let mut lines = text.lines().peekable();
    let mut patched = false;
    while let Some(line) = lines.next() {
        out.push_str(line);
        out.push('\n');
        if !patched && line.trim() == "$INSUNITS" {
            if let Some(g_line) = lines.next() {
                out.push_str(g_line);
                out.push('\n');
                if g_line.trim() == "70" && lines.next().is_some() {
                    out.push_str("0\n");
                    patched = true;
                }
            }
        }
    }
    out.into_bytes()
}

fn unit_scale_to_metres(raw_units: i32, warnings: &mut Vec<String>) -> f64 {
    match raw_units {
        0 => {
            warnings.push("DXF has no units; coordinates interpreted as metres.".to_string());
            1.0
        }
        1 => 0.0254,                    // Inches
        2 => 0.3048,                    // Feet
        3 => 1609.344,                  // Miles
        4 => 0.001,                     // Millimeters
        5 => 0.01,                      // Centimeters
        6 => 1.0,                       // Meters
        7 => 1000.0,                    // Kilometers
        8 => 0.0254e-6,                 // Microinches
        9 => 0.0254e-3,                 // Mils
        10 => 0.9144,                   // Yards
        11 => 1e-10,                    // Angstroms
        12 => 1e-9,                     // Nanometers
        13 => 1e-6,                     // Microns
        14 => 0.1,                      // Decimeters
        15 => 10.0,                     // Decameters
        16 => 100.0,                    // Hectometers
        17 => 1e9,                      // Gigameters
        18 => 149_597_870_700.0,        // Astronomical units
        19 => 9_460_730_472_580_800.0,  // Light years
        20 => 30_856_775_814_913_673.0, // Parsecs
        21 => 1200.0 / 3937.0,          // US Survey Feet
        22 => 100.0 / 3937.0,           // US Survey Inches
        23 => 3600.0 / 3937.0,          // US Survey Yards
        24 => 6_336_000.0 / 3937.0,     // US Survey Miles
        other => {
            warnings.push(format!(
                "DXF has unsupported unit code ({other}); coordinates interpreted as metres."
            ));
            1.0
        }
    }
}

#[inline]
fn check_planar_z(z_drawing: f64, factor: f64) -> Result<()> {
    if !z_drawing.is_finite() || (z_drawing * factor).abs() > PLANAR_Z_TOL_METRES {
        return Err(ExchangeError::Dxf(
            "Only planar XY geometry at Z=0 is supported.".to_string(),
        ));
    }
    Ok(())
}

fn vertex_limit_err(kind: &str, layer: &str) -> ExchangeError {
    ExchangeError::Dxf(format!(
        "A {kind} on layer {layer} needs more than {MAX_DXF_VERTICES} vertices at 1 cm accuracy; check the drawing units and simplify the curve."
    ))
}

fn clean_and_close_points(raw_metres: Vec<Point2>, mut closed: bool) -> (Vec<Point2>, bool) {
    let mut pts: Vec<Point2> = Vec::with_capacity(raw_metres.len());
    for pt in raw_metres {
        if pts
            .last()
            .is_none_or(|prev| prev.distance_sq(pt) > DEDUP_DIST_SQ)
        {
            pts.push(pt);
        }
    }
    if !closed && pts.len() >= 4 && pts[0].distance_sq(*pts.last().unwrap()) <= CLOSURE_DIST_SQ {
        closed = true;
    }
    if closed && pts.len() >= 2 && pts[0].distance_sq(*pts.last().unwrap()) <= CLOSURE_DIST_SQ {
        pts.pop();
    }
    (pts, closed)
}

fn expand_bulge_segment(
    p1: (f64, f64),
    p2: (f64, f64),
    bulge: f64,
    tol_drawing: f64,
    kind: &str,
    layer: &str,
    out: &mut Vec<(f64, f64)>,
) -> Result<()> {
    let dx = p2.0 - p1.0;
    let dy = p2.1 - p1.1;
    let chord = dx.hypot(dy);
    if bulge.abs() <= 1e-12 || chord <= 1e-12 {
        if out.len() + 1 > MAX_DXF_VERTICES {
            return Err(vertex_limit_err(kind, layer));
        }
        out.push(p2);
        return Ok(());
    }

    let theta = 4.0 * bulge.atan();
    let radius = chord * (1.0 + bulge * bulge) / (4.0 * bulge.abs());
    let mx = 0.5 * (p1.0 + p2.0);
    let my = 0.5 * (p1.1 + p2.1);
    let nx = -dy / chord;
    let ny = dx / chord;
    let offset = chord * (1.0 - bulge * bulge) / (4.0 * bulge);
    let cx = mx + offset * nx;
    let cy = my + offset * ny;
    let start_ang = (p1.1 - cy).atan2(p1.0 - cx);

    let steps = arc_subdivision_steps(radius, theta.abs(), tol_drawing);
    if out.len() + steps > MAX_DXF_VERTICES {
        return Err(vertex_limit_err(kind, layer));
    }
    for k in 1..steps {
        let ang = start_ang + theta * (k as f64 / steps as f64);
        out.push((cx + radius * ang.cos(), cy + radius * ang.sin()));
    }
    out.push(p2);
    Ok(())
}

fn arc_subdivision_steps(radius: f64, sweep_rad: f64, tol: f64) -> usize {
    if radius <= 0.0 || sweep_rad <= 0.0 {
        return 1;
    }
    let ratio = (tol / radius).clamp(0.0, 0.5);
    let max_step = (2.0 * (1.0 - ratio).acos()).max(1e-5);
    ((sweep_rad / max_step).ceil() as usize).max(1)
}

fn extract_lwpolyline(
    lw: &LwPolyline,
    common_elevation: f64,
    layer: &str,
    factor: f64,
) -> Result<ExtractedCurve> {
    check_planar_z(common_elevation, factor)?;
    if lw.extrusion_direction.x.abs() > 1e-6 || lw.extrusion_direction.y.abs() > 1e-6 {
        return Err(ExchangeError::Dxf(
            "Only planar XY geometry at Z=0 is supported.".to_string(),
        ));
    }
    let x_sign = if lw.extrusion_direction.z < 0.0 {
        -1.0
    } else {
        1.0
    };
    let bulge_sign = x_sign;
    let n = lw.vertices.len();
    if n > MAX_DXF_VERTICES {
        return Err(vertex_limit_err("LWPOLYLINE", layer));
    }
    if n == 0 {
        return Ok(ExtractedCurve {
            pts: Vec::new(),
            closed: false,
            kind: "LWPOLYLINE",
            chainable: false,
        });
    }

    let tol_drawing = FLATTEN_TOL_METRES / factor;
    let mut raw: Vec<(f64, f64)> = Vec::with_capacity(n + 1);
    raw.push((x_sign * lw.vertices[0].x, lw.vertices[0].y));
    for i in 0..n - 1 {
        let p1 = (x_sign * lw.vertices[i].x, lw.vertices[i].y);
        let p2 = (x_sign * lw.vertices[i + 1].x, lw.vertices[i + 1].y);
        expand_bulge_segment(
            p1,
            p2,
            bulge_sign * lw.vertices[i].bulge,
            tol_drawing,
            "LWPOLYLINE",
            layer,
            &mut raw,
        )?;
    }
    let is_closed = lw.is_closed();
    if is_closed && n >= 2 {
        let p_last = (x_sign * lw.vertices[n - 1].x, lw.vertices[n - 1].y);
        let p_first = (x_sign * lw.vertices[0].x, lw.vertices[0].y);
        expand_bulge_segment(
            p_last,
            p_first,
            bulge_sign * lw.vertices[n - 1].bulge,
            tol_drawing,
            "LWPOLYLINE",
            layer,
            &mut raw,
        )?;
    }

    let scaled: Vec<Point2> = raw
        .into_iter()
        .map(|(x, y)| Point2::new(x * factor, y * factor))
        .collect();
    let (pts, closed) = clean_and_close_points(scaled, is_closed);
    Ok(ExtractedCurve {
        chainable: false,
        pts,
        closed,
        kind: "LWPOLYLINE",
    })
}

fn extract_polyline(pl: &Polyline, layer: &str, factor: f64) -> Result<ExtractedCurve> {
    check_planar_z(pl.location.z, factor)?;
    if pl.normal.x.abs() > 1e-6 || pl.normal.y.abs() > 1e-6 {
        return Err(ExchangeError::Dxf(
            "Only planar XY geometry at Z=0 is supported.".to_string(),
        ));
    }
    let x_sign = if pl.normal.z < 0.0 { -1.0 } else { 1.0 };
    let verts: Vec<_> = pl.vertices().collect();
    let n = verts.len();
    if n > MAX_DXF_VERTICES {
        return Err(vertex_limit_err("POLYLINE", layer));
    }
    for v in &verts {
        let z = if v.location.z != 0.0 {
            v.location.z
        } else {
            pl.location.z
        };
        check_planar_z(z, factor)?;
    }
    if n == 0 {
        return Ok(ExtractedCurve {
            pts: Vec::new(),
            closed: false,
            kind: "POLYLINE",
            chainable: false,
        });
    }

    let tol_drawing = FLATTEN_TOL_METRES / factor;
    let mut raw: Vec<(f64, f64)> = Vec::with_capacity(n + 1);
    raw.push((x_sign * verts[0].location.x, verts[0].location.y));
    for i in 0..n - 1 {
        let p1 = (x_sign * verts[i].location.x, verts[i].location.y);
        let p2 = (x_sign * verts[i + 1].location.x, verts[i + 1].location.y);
        expand_bulge_segment(
            p1,
            p2,
            x_sign * verts[i].bulge,
            tol_drawing,
            "POLYLINE",
            layer,
            &mut raw,
        )?;
    }
    let is_closed = pl.is_closed();
    if is_closed && n >= 2 {
        let p_last = (x_sign * verts[n - 1].location.x, verts[n - 1].location.y);
        let p_first = (x_sign * verts[0].location.x, verts[0].location.y);
        expand_bulge_segment(
            p_last,
            p_first,
            x_sign * verts[n - 1].bulge,
            tol_drawing,
            "POLYLINE",
            layer,
            &mut raw,
        )?;
    }

    let scaled: Vec<Point2> = raw
        .into_iter()
        .map(|(x, y)| Point2::new(x * factor, y * factor))
        .collect();
    let (pts, closed) = clean_and_close_points(scaled, is_closed);
    Ok(ExtractedCurve {
        chainable: false,
        pts,
        closed,
        kind: "POLYLINE",
    })
}

fn extract_line(ln: &DxfLine, factor: f64) -> Result<ExtractedCurve> {
    check_planar_z(ln.p1.z, factor)?;
    check_planar_z(ln.p2.z, factor)?;
    let scaled = vec![
        Point2::new(ln.p1.x * factor, ln.p1.y * factor),
        Point2::new(ln.p2.x * factor, ln.p2.y * factor),
    ];
    let (pts, closed) = clean_and_close_points(scaled, false);
    Ok(ExtractedCurve {
        pts,
        closed,
        kind: "LINE",
        chainable: true,
    })
}

fn extract_arc(arc: &DxfArc, layer: &str, factor: f64) -> Result<ExtractedCurve> {
    check_planar_z(arc.center.z, factor)?;
    if arc.normal.x.abs() > 1e-6 || arc.normal.y.abs() > 1e-6 {
        return Err(ExchangeError::Dxf(
            "Only planar XY geometry at Z=0 is supported.".to_string(),
        ));
    }
    if !arc.radius.is_finite() || arc.radius <= 0.0 {
        return Err(ExchangeError::Dxf(
            "DXF ARC radius must be positive.".to_string(),
        ));
    }
    let x_sign = if arc.normal.z < 0.0 { -1.0 } else { 1.0 };
    let mut sweep_deg = arc.end_angle - arc.start_angle;
    while sweep_deg <= 0.0 {
        sweep_deg += 360.0;
    }
    while sweep_deg > 360.0 {
        sweep_deg -= 360.0;
    }
    let sweep_rad = sweep_deg.to_radians();
    let start_rad = arc.start_angle.to_radians();
    let tol_drawing = FLATTEN_TOL_METRES / factor;
    let steps = arc_subdivision_steps(arc.radius, sweep_rad, tol_drawing);
    if steps + 1 > MAX_DXF_VERTICES {
        return Err(vertex_limit_err("ARC", layer));
    }

    let mut scaled = Vec::with_capacity(steps + 1);
    for k in 0..=steps {
        let ang = start_rad + sweep_rad * (k as f64 / steps as f64);
        let x = x_sign * (arc.center.x + arc.radius * ang.cos()) * factor;
        let y = (arc.center.y + arc.radius * ang.sin()) * factor;
        scaled.push(Point2::new(x, y));
    }
    let (pts, closed) = clean_and_close_points(scaled, false);
    Ok(ExtractedCurve {
        chainable: !closed,
        pts,
        closed,
        kind: "ARC",
    })
}

fn flatten_circle_curve(circ: &DxfCircle, layer: &str, factor: f64) -> Result<ExtractedCurve> {
    let tol_drawing = FLATTEN_TOL_METRES / factor;
    let steps = arc_subdivision_steps(circ.radius, std::f64::consts::TAU, tol_drawing).max(8);
    if steps > MAX_DXF_VERTICES {
        return Err(vertex_limit_err("CIRCLE", layer));
    }
    let x_sign = if circ.normal.z < 0.0 { -1.0 } else { 1.0 };
    let mut scaled = Vec::with_capacity(steps);
    for k in 0..steps {
        let ang = std::f64::consts::TAU * (k as f64 / steps as f64);
        let x = x_sign * (circ.center.x + circ.radius * ang.cos()) * factor;
        let y = (circ.center.y + circ.radius * ang.sin()) * factor;
        scaled.push(Point2::new(x, y));
    }
    let (pts, _) = clean_and_close_points(scaled, true);
    Ok(ExtractedCurve {
        pts,
        closed: true,
        kind: "CIRCLE",
        chainable: false,
    })
}

fn extract_spline(sp: &DxfSpline, layer: &str, factor: f64) -> Result<ExtractedCurve> {
    for cp in &sp.control_points {
        check_planar_z(cp.z, factor)?;
    }
    for fp in &sp.fit_points {
        check_planar_z(fp.z, factor)?;
    }
    let is_closed = (sp.flags & 1) != 0;

    if sp.control_points.len() >= 2 {
        let n = sp.control_points.len();
        let degree = (sp.degree_of_curve.max(1) as usize).min(n - 1);
        let knots = if sp.knot_values.len() == n + degree + 1 {
            sp.knot_values.clone()
        } else {
            uniform_clamped_knots(n, degree)
        };
        let t_start = knots[degree];
        let t_end = knots[n];
        if t_end <= t_start {
            let scaled: Vec<Point2> = sp
                .control_points
                .iter()
                .map(|p| Point2::new(p.x * factor, p.y * factor))
                .collect();
            let (pts, closed) = clean_and_close_points(scaled, is_closed);
            return Ok(ExtractedCurve {
                chainable: !closed,
                pts,
                closed,
                kind: "SPLINE",
            });
        }

        let eval = |t: f64| -> Point2 {
            let p = eval_nurbs_2d(&sp.control_points, &sp.weight_values, &knots, degree, t);
            Point2::new(p.x * factor, p.y * factor)
        };

        let initial_steps = (n * 4).clamp(4, 256);
        let mut out: Vec<Point2> = Vec::with_capacity(initial_steps + 1);
        let p0 = eval(t_start);
        out.push(p0);
        for seg in 0..initial_steps {
            let ta = t_start + (t_end - t_start) * (seg as f64 / initial_steps as f64);
            let tb = t_start + (t_end - t_start) * ((seg + 1) as f64 / initial_steps as f64);
            let pa = *out.last().unwrap();
            let pb = eval(tb);
            subdivide_spline_segment(&eval, ta, pa, tb, pb, layer, 0, &mut out)?;
        }
        let (pts, closed) = clean_and_close_points(out, is_closed);
        Ok(ExtractedCurve {
            chainable: !closed,
            pts,
            closed,
            kind: "SPLINE",
        })
    } else if sp.fit_points.len() >= 2 {
        if sp.fit_points.len() > MAX_DXF_VERTICES {
            return Err(vertex_limit_err("SPLINE", layer));
        }
        let scaled: Vec<Point2> = sp
            .fit_points
            .iter()
            .map(|p| Point2::new(p.x * factor, p.y * factor))
            .collect();
        let (pts, closed) = clean_and_close_points(scaled, is_closed);
        Ok(ExtractedCurve {
            chainable: !closed,
            pts,
            closed,
            kind: "SPLINE",
        })
    } else {
        Ok(ExtractedCurve {
            pts: Vec::new(),
            closed: false,
            kind: "SPLINE",
            chainable: false,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn subdivide_spline_segment(
    eval: &dyn Fn(f64) -> Point2,
    ta: f64,
    pa: Point2,
    tb: f64,
    pb: Point2,
    layer: &str,
    depth: usize,
    out: &mut Vec<Point2>,
) -> Result<()> {
    let tm = 0.5 * (ta + tb);
    let pm = eval(tm);
    let (dist, _, _) = point_segment_distance(pm, pa, pb);
    if dist > FLATTEN_TOL_METRES && depth < 16 {
        subdivide_spline_segment(eval, ta, pa, tm, pm, layer, depth + 1, out)?;
        subdivide_spline_segment(eval, tm, pm, tb, pb, layer, depth + 1, out)?;
    } else {
        if out.len() + 1 > MAX_DXF_VERTICES {
            return Err(vertex_limit_err("SPLINE", layer));
        }
        out.push(pb);
    }
    Ok(())
}

fn uniform_clamped_knots(n: usize, p: usize) -> Vec<f64> {
    let m = n + p + 1;
    let interior = n - p;
    let mut knots = Vec::with_capacity(m);
    knots.resize(p + 1, 0.0);
    for j in 1..interior {
        knots.push(j as f64 / interior as f64);
    }
    knots.resize(m, 1.0);
    knots
}

fn eval_nurbs_2d(
    ctrl: &[DxfPoint],
    weights: &[f64],
    knots: &[f64],
    p: usize,
    t_raw: f64,
) -> Point2 {
    let n = ctrl.len();
    let t_min = knots[p];
    let t_max = knots[n];
    let t = t_raw.clamp(t_min, t_max);

    // Locate knot span k in [p, n - 1]
    let k = if (t - t_max).abs() <= 1e-15 {
        let mut s = n - 1;
        while s > p && (knots[s] - t_max).abs() <= 1e-15 {
            s -= 1;
        }
        s
    } else {
        let mut s = p;
        while s + 1 < n && t >= knots[s + 1] {
            s += 1;
        }
        s
    };

    // De Boor in homogeneous coordinates (w*x, w*y, w)
    let mut d: Vec<[f64; 3]> = (0..=p)
        .map(|j| {
            let idx = k + j - p;
            let w = weights
                .get(idx)
                .copied()
                .filter(|&w| w > 0.0)
                .unwrap_or(1.0);
            [ctrl[idx].x * w, ctrl[idx].y * w, w]
        })
        .collect();

    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = k + j - p;
            let denom = knots[i + p + 1 - r] - knots[i];
            let alpha = if denom.abs() <= 1e-15 {
                0.0
            } else {
                (t - knots[i]) / denom
            };
            d[j] = [
                (1.0 - alpha) * d[j - 1][0] + alpha * d[j][0],
                (1.0 - alpha) * d[j - 1][1] + alpha * d[j][1],
                (1.0 - alpha) * d[j - 1][2] + alpha * d[j][2],
            ];
        }
    }

    let w = d[p][2];
    if w.abs() <= 1e-15 {
        Point2::new(d[p][0], d[p][1])
    } else {
        Point2::new(d[p][0] / w, d[p][1] / w)
    }
}

/// Chain connected open polylines/segments sharing endpoints within `1e-6 m` (`CLOSURE_DIST_SQ`),
/// keeping already-closed curves intact.
fn chain_layer_curves(curves: Vec<ExtractedCurve>) -> Vec<ExtractedCurve> {
    let mut out: Vec<ExtractedCurve> = Vec::new();
    let mut open_pool: Vec<ExtractedCurve> = Vec::new();

    for c in curves {
        if c.pts.is_empty() {
            continue;
        }
        if c.closed || !c.chainable || c.pts.len() < 2 {
            out.push(c);
        } else {
            open_pool.push(c);
        }
    }

    let mut used = vec![false; open_pool.len()];
    for start_idx in 0..open_pool.len() {
        if used[start_idx] {
            continue;
        }
        used[start_idx] = true;
        let mut pts = open_pool[start_idx].pts.clone();
        let kind = open_pool[start_idx].kind;

        loop {
            let mut merged_any = false;
            let head = pts[0];
            let tail = *pts.last().unwrap();

            for cand_idx in (start_idx + 1)..open_pool.len() {
                if used[cand_idx] {
                    continue;
                }
                let c_pts = &open_pool[cand_idx].pts;
                let c_head = c_pts[0];
                let c_tail = *c_pts.last().unwrap();

                if tail.distance_sq(c_head) <= CLOSURE_DIST_SQ {
                    pts.extend_from_slice(&c_pts[1..]);
                    used[cand_idx] = true;
                    merged_any = true;
                    break;
                } else if tail.distance_sq(c_tail) <= CLOSURE_DIST_SQ {
                    for &p in c_pts.iter().rev().skip(1) {
                        pts.push(p);
                    }
                    used[cand_idx] = true;
                    merged_any = true;
                    break;
                } else if head.distance_sq(c_tail) <= CLOSURE_DIST_SQ {
                    let mut prefix = c_pts[..c_pts.len() - 1].to_vec();
                    prefix.extend_from_slice(&pts);
                    pts = prefix;
                    used[cand_idx] = true;
                    merged_any = true;
                    break;
                } else if head.distance_sq(c_head) <= CLOSURE_DIST_SQ {
                    let mut prefix: Vec<Point2> = c_pts.iter().copied().skip(1).rev().collect();
                    prefix.extend_from_slice(&pts);
                    pts = prefix;
                    used[cand_idx] = true;
                    merged_any = true;
                    break;
                }
            }

            if !merged_any {
                break;
            }
        }

        let (cleaned, closed) = clean_and_close_points(pts, false);
        out.push(ExtractedCurve {
            pts: cleaned,
            closed,
            kind,
            chainable: false,
        });
    }

    out
}

fn normalize_left_to_right(
    mut pts: Vec<Point2>,
    canonical_layer: &str,
    warnings: &mut Vec<String>,
) -> Vec<Point2> {
    if pts.len() >= 2 && pts[0].x > pts.last().unwrap().x {
        let rev_strict = pts.windows(2).all(|w| w[0].x > w[1].x);
        if rev_strict {
            pts.reverse();
            warnings.push(format!(
                "{canonical_layer} polyline was reversed to left-to-right order."
            ));
        }
    }
    pts
}

pub(crate) fn validate_external_polygon(pts: &[Point2]) -> Result<()> {
    if pts.len() < 3 {
        return Err(ExchangeError::Dxf(
            "SS_EXTERNAL must have at least 3 distinct vertices.".to_string(),
        ));
    }
    let mut area2 = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        area2 += a.cross(b);
    }
    if area2.abs() * 0.5 <= 1e-9 {
        return Err(ExchangeError::Dxf(
            "The external boundary has zero area.".to_string(),
        ));
    }

    let n = pts.len();
    for i in 0..n {
        let a1 = pts[i];
        let a2 = pts[(i + 1) % n];
        for j in (i + 1)..n {
            // Skip adjacent edges sharing an endpoint
            if j == i + 1 || (i == 0 && j == n - 1) {
                continue;
            }
            let b1 = pts[j];
            let b2 = pts[(j + 1) % n];
            if segments_intersect_closed(a1, a2, b1, b2) {
                return Err(ExchangeError::Dxf(
                    "The external boundary intersects itself (invalid polygon).".to_string(),
                ));
            }
        }
    }
    Ok(())
}

fn segments_intersect_closed(a1: Point2, a2: Point2, b1: Point2, b2: Point2) -> bool {
    let r = a2 - a1;
    let s = b2 - b1;
    let den = r.cross(s);
    let ca = b1 - a1;
    if den.abs() < 1e-12 {
        // Collinear overlap check
        if ca.cross(r).abs() > 1e-9 {
            return false;
        }
        let r_len2 = r.length_sq();
        if r_len2 <= 1e-18 {
            return false;
        }
        let t0 = (b1 - a1).dot(r) / r_len2;
        let t1 = (b2 - a1).dot(r) / r_len2;
        let (lo, hi) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
        return hi >= -1e-9 && lo <= 1.0 + 1e-9;
    }
    let t = ca.cross(s) / den;
    let u = ca.cross(r) / den;
    (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u)
}

fn dxf_entity_name(et: &EntityType) -> &'static str {
    match et {
        EntityType::Face3D(_) => "3DFACE",
        EntityType::Solid3D(_) => "3DSOLID",
        EntityType::ProxyEntity(_) => "ACAD_PROXY_ENTITY",
        EntityType::Arc(_) => "ARC",
        EntityType::ArcAlignedText(_) => "ARCALIGNEDTEXT",
        EntityType::Attribute(_) => "ATTRIB",
        EntityType::AttributeDefinition(_) => "ATTDEF",
        EntityType::Body(_) => "BODY",
        EntityType::Circle(_) => "CIRCLE",
        EntityType::RotatedDimension(_)
        | EntityType::RadialDimension(_)
        | EntityType::DiameterDimension(_)
        | EntityType::AngularThreePointDimension(_)
        | EntityType::OrdinateDimension(_) => "DIMENSION",
        EntityType::Ellipse(_) => "ELLIPSE",
        EntityType::Helix(_) => "HELIX",
        EntityType::Image(_) => "IMAGE",
        EntityType::Insert(_) => "INSERT",
        EntityType::Leader(_) => "LEADER",
        EntityType::Light(_) => "LIGHT",
        EntityType::Line(_) => "LINE",
        EntityType::LwPolyline(_) => "LWPOLYLINE",
        EntityType::MLine(_) => "MLINE",
        EntityType::MText(_) => "MTEXT",
        EntityType::OleFrame(_) => "OLEFRAME",
        EntityType::Ole2Frame(_) => "OLE2FRAME",
        EntityType::ModelPoint(_) => "POINT",
        EntityType::Polyline(_) => "POLYLINE",
        EntityType::Ray(_) => "RAY",
        EntityType::Region(_) => "REGION",
        EntityType::RText(_) => "RTEXT",
        EntityType::Section(_) => "SECTION",
        EntityType::Seqend(_) => "SEQEND",
        EntityType::Shape(_) => "SHAPE",
        EntityType::Solid(_) => "SOLID",
        EntityType::Spline(_) => "SPLINE",
        EntityType::Text(_) => "TEXT",
        EntityType::Tolerance(_) => "TOLERANCE",
        EntityType::Trace(_) => "TRACE",
        EntityType::DgnUnderlay(_) | EntityType::DwfUnderlay(_) | EntityType::PdfUnderlay(_) => {
            "UNDERLAY"
        }
        EntityType::Vertex(_) => "VERTEX",
        EntityType::Wipeout(_) => "WIPEOUT",
        EntityType::XLine(_) => "XLINE",
    }
}
