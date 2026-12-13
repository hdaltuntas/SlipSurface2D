//! Headless pure-Rust 2D engineering cross-section & 24-band slip-centre FS contour PNG renderer
//! (`tiny-skia` + `ab_glyph` + `earcutr`).

use std::collections::BTreeMap;
use std::io::Cursor;

use ab_glyph::{Font as _, FontRef, GlyphId, PxScale, ScaleFont as _};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder as _};
use ss2d_core::{
    cumulative_arc_lengths, interp_polyline_y, parse_hex_color, support_end, Annotation,
    AnnotationKind, BBox, ColorRgb, GroundwaterMethod, LemMethod, Load, LoadOrientation, Point2,
    Project, SlipSurfaceDef, SupportKind, SupportPattern, PALETTE,
};
use ss2d_geometry::{
    CircularSurface, PolylineSurface, Region, SlipSurface, SlopeGeometry, SplineSurface,
};
use ss2d_optimizer::{AnalysisResults, SearchResult, TrialCircleSample};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap,
    PixmapPaint, PremultipliedColorU8, Rect as SkiaRect, Stroke, StrokeDash, Transform,
};

use crate::fonts::{SOURCE_SANS_3_BOLD, SOURCE_SANS_3_REGULAR, SOURCE_SANS_3_SEMIBOLD};
use crate::{ReportError, ReportFigures, ReportOptions, Result};

const FIG_W: u32 = 1600;
const FIG_H: u32 = 920;

const PLOT_LEFT: f64 = 104.0;
const PLOT_RIGHT: f64 = 1564.0;
const PLOT_TOP: f64 = 38.0;
const PLOT_BOTTOM: f64 = 834.0;

/// 24-band sequential FS contour palette.
const BAND_HEX: [&str; 24] = [
    "#6c6546", "#8c5c30", "#a84418", "#901606", "#6a0c04", "#450703", "#582208", "#7a3b0e",
    "#a85c14", "#cc8018", "#e5a820", "#f4cd28", "#ffec30", "#e6f535", "#b8e83c", "#86dc46",
    "#52cc50", "#1eb838", "#0ca028", "#068c1c", "#037a12", "#016a0a", "#005b04", "#004d00",
];

const CONTOUR_LINE_RGB: (u8, u8, u8) = (230, 30, 30);

/// Compute generated bolt `(head, end)` segments along `surface` for a `SupportPattern`
/// (pattern positions + `bolt_at`).
pub(crate) fn pattern_bolt_segments(
    pattern: &SupportPattern,
    surface: &[Point2],
) -> Vec<(Point2, Point2)> {
    if surface.len() < 2 || pattern.spacing <= 0.0 || pattern.length <= 0.0 {
        return Vec::new();
    }
    let x_lo = pattern.p1.x.min(pattern.p2.x);
    let x_hi = pattern.p1.x.max(pattern.p2.x);
    if x_hi - x_lo <= 1e-9 {
        return Vec::new();
    }

    // Build clipped polyline along `surface` over `[x_lo, x_hi]`.
    let mut poly = Vec::new();
    let x_start = x_lo.max(surface[0].x);
    let x_end = x_hi.min(surface[surface.len() - 1].x);
    if x_end <= x_start + 1e-9 {
        return Vec::new();
    }
    poly.push(Point2::new(x_start, interp_polyline_y(surface, x_start)));
    for pt in surface {
        if pt.x > x_start + 1e-9 && pt.x < x_end - 1e-9 {
            poly.push(*pt);
        }
    }
    poly.push(Point2::new(x_end, interp_polyline_y(surface, x_end)));

    let arcs = cumulative_arc_lengths(&poly);
    let total_len = *arcs.last().unwrap_or(&0.0);
    if total_len <= 1e-9 {
        return Vec::new();
    }

    // Determine inward horizontal sign (into the slope mass): if ground rises to the right,
    // bolts incline into `+x`; if ground rises to the left, bolts incline into `-x`.
    let y_left = poly.first().map_or(0.0, |p| p.y);
    let y_right = poly.last().map_or(0.0, |p| p.y);
    let x_sign = if (y_right - y_left).abs() > 1e-6 {
        if y_right > y_left {
            1.0
        } else {
            -1.0
        }
    } else if pattern.p2.x >= pattern.p1.x {
        1.0
    } else {
        -1.0
    };

    let mut out = Vec::new();
    let mut s = pattern.offset.max(0.0);
    while s <= total_len + 1e-9 && out.len() < 500 {
        let s_clamped = s.min(total_len);
        let idx = arcs.partition_point(|&a| a <= s_clamped);
        let i = idx.saturating_sub(1).min(poly.len() - 2);
        let seg_len = (arcs[i + 1] - arcs[i]).max(1e-12);
        let t = ((s_clamped - arcs[i]) / seg_len).clamp(0.0, 1.0);
        let head = poly[i].lerp(poly[i + 1], t);
        let end = support_end(head, pattern.length, pattern.angle, x_sign);
        out.push((head, end));
        s += pattern.spacing;
    }
    out
}

/// Sample a `SlipSurfaceDef` between `x0` and `x1` into `n` points.
pub(crate) fn sample_slip_surface(def: &SlipSurfaceDef, x0: f64, x1: f64, n: usize) -> Vec<Point2> {
    let lo = x0.min(x1);
    let hi = x0.max(x1);
    match def {
        SlipSurfaceDef::Circular { xc, yc, r } => {
            if let Ok(c) = CircularSurface::new(*xc, *yc, *r) {
                let (r_lo, r_hi) = c.x_range();
                let a = lo.max(r_lo);
                let b = hi.min(r_hi);
                if b > a {
                    return c.points(a, b, n);
                }
            }
            Vec::new()
        }
        SlipSurfaceDef::Polyline { pts } => {
            if let Ok(p) = PolylineSurface::new(pts.clone()) {
                let (r_lo, r_hi) = p.x_range();
                let a = lo.max(r_lo);
                let b = hi.min(r_hi);
                if b > a {
                    return p.points(a, b, n.max(pts.len() * 2));
                }
            }
            pts.clone()
        }
        SlipSurfaceDef::Spline {
            x0: sx0,
            x1: sx1,
            degree,
            ctrl_y,
        } => {
            if let Ok(sp) = SplineSurface::new(*sx0, *sx1, ctrl_y.clone(), *degree) {
                let a = lo.max(*sx0);
                let b = hi.min(*sx1);
                if b > a {
                    return sp.points(a, b, n);
                }
            }
            Vec::new()
        }
    }
}

/// Render the unanalysed slope model cross-section (regions, boundaries, water table, loads,
/// supports, patterns, facings, tension crack, axes, and material legend) to PNG bytes.
pub fn render_model_png(project: &Project, geometry: &SlopeGeometry) -> Result<Vec<u8>> {
    let fonts = SkiaFonts::load()?;
    let mut pixmap = Pixmap::new(FIG_W, FIG_H)
        .ok_or_else(|| ReportError::Pdf("failed to allocate figure pixmap".to_string()))?;
    pixmap.fill(Color::WHITE);

    let bbox = compute_world_bounds(project, geometry, None, false);
    let view = ViewTransform::fit(bbox);

    draw_grid_and_frame(&mut pixmap, &fonts, &view, project);
    draw_slope_model(&mut pixmap, &fonts, &view, project, geometry, 240);
    draw_annotations(&mut pixmap, &fonts, &view, &project.annotations);
    draw_material_legend(&mut pixmap, &fonts, project);

    encode_pixmap_png(&pixmap)
}

/// Render a method's stability analysis cross-section (slope model, optional 24-band slip-centre
/// FS contour map + legend, lowest-25 candidate surfaces, slice subdivisions, critical surface,
/// circular centre/radial lines, FS callout badge, and multi-method FS summary card) to PNG bytes.
pub fn render_method_result_png(
    results: &AnalysisResults,
    method: LemMethod,
    include_contours: bool,
) -> Result<Vec<u8>> {
    let res = results.results.get(&method).ok_or_else(|| {
        ReportError::Pdf(format!(
            "cannot render figure for method '{}': no result present",
            method.display_name()
        ))
    })?;

    let fonts = SkiaFonts::load()?;
    let mut pixmap = Pixmap::new(FIG_W, FIG_H)
        .ok_or_else(|| ReportError::Pdf("failed to allocate figure pixmap".to_string()))?;
    pixmap.fill(Color::WHITE);

    let contour_data = if include_contours {
        build_fs_contour_field(&res.centres, &res.surface, &results.geometry)
    } else {
        None
    };

    let mut bbox = compute_world_bounds(
        &results.project,
        &results.geometry,
        Some(res),
        include_contours,
    );
    if let Some(cd) = &contour_data {
        bbox = bbox.union(cd.bounds);
    }
    let view = ViewTransform::fit(bbox);

    draw_grid_and_frame(&mut pixmap, &fonts, &view, &results.project);
    draw_slope_model(
        &mut pixmap,
        &fonts,
        &view,
        &results.project,
        &results.geometry,
        220,
    );

    if let Some(cd) = &contour_data {
        draw_fs_contour_field(&mut pixmap, &view, cd, &results.geometry);
    }

    draw_candidate_surfaces(&mut pixmap, &view, res, &results.geometry);
    draw_slices_and_forces(&mut pixmap, &view, &results.project, res);
    draw_critical_surface_and_badge(
        &mut pixmap,
        &fonts,
        &view,
        &results.project,
        &results.geometry,
        res,
    );

    draw_annotations(&mut pixmap, &fonts, &view, &results.project.annotations);
    draw_annotations(
        &mut pixmap,
        &fonts,
        &view,
        &results.project.result_annotations,
    );

    if results.project.display.show_legend {
        draw_material_legend(&mut pixmap, &fonts, &results.project);
    }
    if let Some(cd) = &contour_data {
        if results.project.display.show_fs_legend {
            draw_fs_contour_legend(&mut pixmap, &fonts, cd);
        }
    }
    draw_method_summary_card(&mut pixmap, &fonts, results, method);

    encode_pixmap_png(&pixmap)
}

/// Render model, global minimum, and per-method cross-section PNG figures headlessly.
pub fn render_report_figures(results: &AnalysisResults) -> Result<ReportFigures> {
    let opts = ReportOptions::default();
    ensure_report_figures(results, &opts, &ReportFigures::default())
}

/// Populate any missing figures required by `options`, preserving caller-supplied PNG bytes in `provided`.
pub fn ensure_report_figures(
    results: &AnalysisResults,
    options: &ReportOptions,
    provided: &ReportFigures,
) -> Result<ReportFigures> {
    let mut out = ReportFigures::default();
    let show_contours = results.project.display.show_fs_contours;

    if options.model {
        out.model = match &provided.model {
            Some(bytes) if !bytes.is_empty() => Some(bytes.clone()),
            _ => Some(render_model_png(&results.project, &results.geometry)?),
        };
    }

    let global_method = results.global_minimum().map(|(m, _)| m);

    if options.global_figure {
        if let Some(bytes) = provided.global_min.as_ref().filter(|b| !b.is_empty()) {
            out.global_min = Some(bytes.clone());
        } else if let Some(gm) = global_method {
            out.global_min = Some(render_method_result_png(results, gm, show_contours)?);
        }
    }

    if options.method_figures {
        for (&m, res) in &results.results {
            if !(res.lem.ok() && res.fos.is_finite()) {
                continue;
            }
            let key = m.key().to_string();
            if let Some(bytes) = provided
                .methods
                .get(m.key())
                .or_else(|| provided.methods.get(m.display_name()))
                .filter(|b| !b.is_empty())
            {
                out.methods.insert(key, bytes.clone());
            } else if Some(m) == global_method
                && out.global_min.is_some()
                && provided.global_min.is_none()
            {
                if let Some(global) = out.global_min.clone() {
                    out.methods.insert(key, global);
                } else {
                    out.methods
                        .insert(key, render_method_result_png(results, m, show_contours)?);
                }
            } else {
                out.methods
                    .insert(key, render_method_result_png(results, m, show_contours)?);
            }
        }
    } else {
        out.methods = BTreeMap::new();
    }

    Ok(out)
}

struct SkiaFonts {
    regular: FontRef<'static>,
    semibold: FontRef<'static>,
    bold: FontRef<'static>,
}

impl SkiaFonts {
    fn load() -> Result<Self> {
        Ok(Self {
            regular: FontRef::try_from_slice(SOURCE_SANS_3_REGULAR)
                .map_err(|e| ReportError::Font(format!("Regular: {e}")))?,
            semibold: FontRef::try_from_slice(SOURCE_SANS_3_SEMIBOLD)
                .map_err(|e| ReportError::Font(format!("SemiBold: {e}")))?,
            bold: FontRef::try_from_slice(SOURCE_SANS_3_BOLD)
                .map_err(|e| ReportError::Font(format!("Bold: {e}")))?,
        })
    }
}

/// Isotropic world-to-screen transform mapping engineering coordinates `(x, y)` to pixel `(sx, sy)`.
#[derive(Debug, Clone, Copy)]
struct ViewTransform {
    world_min_x: f64,
    world_max_x: f64,
    world_min_y: f64,
    world_max_y: f64,
    scale: f64,
    offset_x: f64,
    offset_y: f64,
}

impl ViewTransform {
    fn fit(raw_bbox: BBox) -> Self {
        let bbox = if raw_bbox.is_valid() {
            raw_bbox
        } else {
            BBox::new(0.0, 0.0, 20.0, 12.0)
        };
        let dx = bbox.width().max(2.0);
        let dy = bbox.height().max(2.0);
        let pad_x = 0.075 * dx;
        let pad_y = 0.085 * dy;
        let min_x = bbox.min_x - pad_x;
        let max_x = bbox.max_x + pad_x;
        let min_y = bbox.min_y - pad_y;
        let max_y = bbox.max_y + pad_y;

        let plot_w = PLOT_RIGHT - PLOT_LEFT;
        let plot_h = PLOT_BOTTOM - PLOT_TOP;
        let scale = (plot_w / (max_x - min_x)).min(plot_h / (max_y - min_y));

        let used_w = (max_x - min_x) * scale;
        let used_h = (max_y - min_y) * scale;
        let offset_x = PLOT_LEFT + 0.5 * (plot_w - used_w);
        let offset_y = PLOT_TOP + 0.5 * (plot_h - used_h);

        // Expand visible world bounds to the full plot frame at isotropic `scale`.
        let world_min_x = min_x - (offset_x - PLOT_LEFT) / scale;
        let world_max_x = world_min_x + plot_w / scale;
        let world_max_y = max_y + (offset_y - PLOT_TOP) / scale;
        let world_min_y = world_max_y - plot_h / scale;

        Self {
            world_min_x,
            world_max_x,
            world_min_y,
            world_max_y,
            scale,
            offset_x: PLOT_LEFT - world_min_x * scale,
            offset_y: PLOT_TOP + world_max_y * scale,
        }
    }

    #[inline]
    fn to_screen(self, p: Point2) -> (f32, f32) {
        let sx = self.offset_x + p.x * self.scale;
        let sy = self.offset_y - p.y * self.scale;
        (sx as f32, sy as f32)
    }

    #[inline]
    fn to_world(self, sx: f64, sy: f64) -> Point2 {
        Point2::new(
            (sx - self.offset_x) / self.scale,
            (self.offset_y - sy) / self.scale,
        )
    }

    fn plot_clip_mask() -> Option<tiny_skia::Mask> {
        let mut mask = tiny_skia::Mask::new(FIG_W, FIG_H)?;
        let rect = SkiaRect::from_ltrb(
            PLOT_LEFT as f32,
            PLOT_TOP as f32,
            PLOT_RIGHT as f32,
            PLOT_BOTTOM as f32,
        )?;
        let mut pb = PathBuilder::new();
        pb.push_rect(rect);
        let path = pb.finish()?;
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        Some(mask)
    }
}

fn compute_world_bounds(
    project: &Project,
    geometry: &SlopeGeometry,
    result: Option<&SearchResult>,
    include_contours: bool,
) -> BBox {
    let mut bbox = geometry.bounds();
    for p in &project.external {
        if p.is_finite() {
            bbox.include_point(*p);
        }
    }
    for p in &geometry.surface {
        if p.is_finite() {
            bbox.include_point(*p);
        }
    }
    for mb in &project.material_boundaries {
        for p in mb {
            if p.is_finite() {
                bbox.include_point(*p);
            }
        }
    }
    if let Some(wt) = geometry
        .water_table
        .as_ref()
        .or(project.water_table.as_ref())
    {
        for p in wt {
            if p.is_finite() {
                bbox.include_point(*p);
            }
        }
    }
    if let Some(tc) = &project.tension_crack {
        for p in tc {
            if p.is_finite() {
                bbox.include_point(*p);
            }
        }
    }
    for sup in &project.supports {
        bbox.include_point(sup.a);
        bbox.include_point(sup.b);
    }
    for pat in &project.support_patterns {
        for (a, b) in pattern_bolt_segments(pat, &geometry.surface) {
            bbox.include_point(a);
            bbox.include_point(b);
        }
    }
    let arrow_pad = 0.12 * bbox.height().max(4.0);
    for ld in &project.loads {
        match ld {
            Load::Distributed { points, .. } => {
                bbox.include_point(Point2::new(points[0].x, points[0].y + arrow_pad));
                bbox.include_point(Point2::new(points[1].x, points[1].y + arrow_pad));
            }
            Load::Line { point, .. } => {
                bbox.include_point(Point2::new(point.x, point.y + arrow_pad));
            }
        }
    }

    if let Some(res) = result {
        let x_lo = res.slices.x_exit.min(res.slices.x_entry);
        let x_hi = res.slices.x_exit.max(res.slices.x_entry);
        for p in sample_slip_surface(&res.surface, x_lo, x_hi, 80) {
            if p.is_finite() {
                bbox.include_point(p);
            }
        }
        if let SlipSurfaceDef::Circular { xc, yc, .. } = res.surface {
            if project.display.show_lines_to_center && xc.is_finite() && yc.is_finite() {
                bbox.include_point(Point2::new(xc, yc));
            }
        }
        if include_contours && res.centres.len() >= 20 {
            let mut xs: Vec<f64> = res
                .centres
                .iter()
                .filter(|c| c.fos.is_finite() && c.fos > 0.0)
                .map(|c| c.xc)
                .collect();
            let mut ys: Vec<f64> = res
                .centres
                .iter()
                .filter(|c| c.fos.is_finite() && c.fos > 0.0)
                .map(|c| c.yc)
                .collect();
            if xs.len() >= 20 {
                xs.sort_by(|a, b| a.total_cmp(b));
                ys.sort_by(|a, b| a.total_cmp(b));
                bbox.include_point(Point2::new(
                    percentile_sorted(&xs, 0.05),
                    percentile_sorted(&ys, 0.05),
                ));
                bbox.include_point(Point2::new(
                    percentile_sorted(&xs, 0.95),
                    percentile_sorted(&ys, 0.95),
                ));
            }
        }
    }
    bbox
}

fn nice_tick_step(span: f64, target_ticks: f64) -> f64 {
    let raw = (span.abs() / target_ticks.max(1.0)).max(1e-6);
    let exp = raw.log10().floor();
    let base = 10.0_f64.powf(exp);
    let frac = raw / base;
    let mult = if frac <= 1.5 {
        1.0
    } else if frac <= 3.5 {
        2.0
    } else if frac <= 7.5 {
        5.0
    } else {
        10.0
    };
    mult * base
}

fn format_tick(val: f64, step: f64) -> String {
    let v = if val.abs() < 1e-9 * step.max(1.0) {
        0.0
    } else {
        val
    };
    if step >= 1.0 {
        format!("{v:.0}")
    } else if step >= 0.1 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

fn draw_grid_and_frame(
    pixmap: &mut Pixmap,
    fonts: &SkiaFonts,
    view: &ViewTransform,
    project: &Project,
) {
    // Subtle off-white plot interior background.
    fill_rect(
        pixmap,
        PLOT_LEFT as f32,
        PLOT_TOP as f32,
        (PLOT_RIGHT - PLOT_LEFT) as f32,
        (PLOT_BOTTOM - PLOT_TOP) as f32,
        (251, 253, 255, 255),
    );

    let step_x = nice_tick_step(view.world_max_x - view.world_min_x, 9.0);
    let step_y = nice_tick_step(view.world_max_y - view.world_min_y, 6.5);

    let start_kx = (view.world_min_x / step_x).ceil() as i64;
    let end_kx = (view.world_max_x / step_x).floor() as i64;
    for k in start_kx..=end_kx {
        let wx = (k as f64) * step_x;
        let (sx, _) = view.to_screen(Point2::new(wx, 0.0));
        if project.display.show_grid {
            stroke_line(
                pixmap,
                (sx, PLOT_TOP as f32),
                (sx, PLOT_BOTTOM as f32),
                (228, 234, 242, 255),
                1.0,
                None,
                None,
            );
        }
        // Bottom tick & label.
        stroke_line(
            pixmap,
            (sx, PLOT_BOTTOM as f32),
            (sx, (PLOT_BOTTOM + 6.0) as f32),
            (105, 117, 134, 255),
            1.4,
            None,
            None,
        );
        let lbl = format_tick(wx, step_x);
        let tw = measure_text_skia(&fonts.regular, &lbl, 17.0);
        draw_text_skia(
            pixmap,
            &fonts.regular,
            &lbl,
            17.0,
            sx - 0.5 * tw,
            (PLOT_BOTTOM + 24.0) as f32,
            (68, 79, 94, 255),
            false,
        );
    }

    let start_ky = (view.world_min_y / step_y).ceil() as i64;
    let end_ky = (view.world_max_y / step_y).floor() as i64;
    for k in start_ky..=end_ky {
        let wy = (k as f64) * step_y;
        let (_, sy) = view.to_screen(Point2::new(0.0, wy));
        if project.display.show_grid {
            stroke_line(
                pixmap,
                (PLOT_LEFT as f32, sy),
                (PLOT_RIGHT as f32, sy),
                (228, 234, 242, 255),
                1.0,
                None,
                None,
            );
        }
        stroke_line(
            pixmap,
            ((PLOT_LEFT - 6.0) as f32, sy),
            (PLOT_LEFT as f32, sy),
            (105, 117, 134, 255),
            1.4,
            None,
            None,
        );
        let lbl = format_tick(wy, step_y);
        let tw = measure_text_skia(&fonts.regular, &lbl, 17.0);
        draw_text_skia(
            pixmap,
            &fonts.regular,
            &lbl,
            17.0,
            (PLOT_LEFT - 11.0) as f32 - tw,
            sy + 5.5,
            (68, 79, 94, 255),
            false,
        );
    }

    // Plot frame border.
    stroke_rect(
        pixmap,
        PLOT_LEFT as f32,
        PLOT_TOP as f32,
        (PLOT_RIGHT - PLOT_LEFT) as f32,
        (PLOT_BOTTOM - PLOT_TOP) as f32,
        (125, 138, 156, 255),
        1.5,
    );

    let unit = project.general.units.length_unit();
    let x_title = format!("Horizontal Distance x [{unit}]");
    let y_title = format!("Elevation y [{unit}]");
    let xw = measure_text_skia(&fonts.semibold, &x_title, 19.0);
    draw_text_skia(
        pixmap,
        &fonts.semibold,
        &x_title,
        19.0,
        (0.5 * (PLOT_LEFT + PLOT_RIGHT)) as f32 - 0.5 * xw,
        (FIG_H as f64 - 22.0) as f32,
        (31, 58, 95, 255),
        false,
    );

    let yw = measure_text_skia(&fonts.semibold, &y_title, 19.0);
    draw_text_skia(
        pixmap,
        &fonts.semibold,
        &y_title,
        19.0,
        34.0,
        (0.5 * (PLOT_TOP + PLOT_BOTTOM)) as f32 + 0.5 * yw,
        (31, 58, 95, 255),
        true,
    );
}

fn draw_slope_model(
    pixmap: &mut Pixmap,
    fonts: &SkiaFonts,
    view: &ViewTransform,
    project: &Project,
    geometry: &SlopeGeometry,
    region_alpha: u8,
) {
    let clip = ViewTransform::plot_clip_mask();

    // 1. Filled soil/rock regions (with interior holes triangulated via `earcutr`).
    if project.display.fill_materials {
        if !geometry.regions.is_empty() {
            for (idx, region) in geometry.regions.iter().enumerate() {
                let rgb = material_color(project, &region.material, idx);
                fill_geo_polygon(
                    pixmap,
                    view,
                    region,
                    (rgb.r, rgb.g, rgb.b, region_alpha),
                    clip.as_ref(),
                );
            }
        } else if project.external.len() >= 3 {
            let rgb = project
                .materials
                .first()
                .and_then(|m| parse_hex_color(&m.color))
                .unwrap_or_else(|| ColorRgb::new(240, 200, 0));
            fill_simple_ring(
                pixmap,
                view,
                &project.external,
                (rgb.r, rgb.g, rgb.b, region_alpha),
                clip.as_ref(),
            );
        }
    }

    // 2. Ponded surface water wherever `water_y(x) > ground_y(x)`.
    if project.groundwater.method == GroundwaterMethod::WaterTable {
        draw_ponded_water(pixmap, view, geometry, clip.as_ref());
    }

    // 3. Internal material boundaries & region hole outlines.
    let mat_col = parse_hex_color(&project.display.material_boundary_color)
        .unwrap_or_else(|| ColorRgb::new(120, 125, 132));
    for mb in &project.material_boundaries {
        stroke_polyline(
            pixmap,
            view,
            mb,
            false,
            (mat_col.r, mat_col.g, mat_col.b, 255),
            2.0,
            None,
            clip.as_ref(),
        );
    }
    for reg in &geometry.regions {
        for hole in reg.polygon.interiors() {
            let pts: Vec<Point2> = hole.coords().map(|c| Point2::new(c.x, c.y)).collect();
            stroke_polyline(
                pixmap,
                view,
                &pts,
                true,
                (mat_col.r, mat_col.g, mat_col.b, 255),
                1.8,
                None,
                clip.as_ref(),
            );
        }
    }

    // 4. External boundary & ground profile.
    let ext_col = parse_hex_color(&project.display.external_color)
        .unwrap_or_else(|| ColorRgb::new(58, 66, 78));
    if project.external.len() >= 2 {
        stroke_polyline(
            pixmap,
            view,
            &project.external,
            true,
            (ext_col.r, ext_col.g, ext_col.b, 255),
            2.6,
            None,
            clip.as_ref(),
        );
    } else if geometry.surface.len() >= 2 {
        stroke_polyline(
            pixmap,
            view,
            &geometry.surface,
            false,
            (ext_col.r, ext_col.g, ext_col.b, 255),
            2.6,
            None,
            clip.as_ref(),
        );
    }

    // 5. Shotcrete + wire-mesh facings along ground surface.
    for fac in &project.facings {
        let col = project
            .facing_type(&fac.facing_type)
            .and_then(|ft| parse_hex_color(&ft.color))
            .unwrap_or_else(|| ColorRgb::new(127, 140, 141));
        let x_lo = fac.x1.min(fac.x2);
        let x_hi = fac.x1.max(fac.x2);
        if geometry.surface.len() >= 2 && x_hi > x_lo + 1e-9 {
            let mut span_pts = vec![Point2::new(x_lo, geometry.ground_y(x_lo))];
            for p in &geometry.surface {
                if p.x > x_lo && p.x < x_hi {
                    span_pts.push(*p);
                }
            }
            span_pts.push(Point2::new(x_hi, geometry.ground_y(x_hi)));
            stroke_polyline(
                pixmap,
                view,
                &span_pts,
                false,
                (col.r, col.g, col.b, 170),
                8.0,
                None,
                clip.as_ref(),
            );
            stroke_polyline(
                pixmap,
                view,
                &span_pts,
                false,
                (45, 55, 65, 235),
                1.8,
                Some(&[6.0, 4.0]),
                clip.as_ref(),
            );
        }
    }

    // 6. Individual & pattern-generated supports (anchors, tiebacks, nails, geosynthetics, piles).
    for pat in &project.support_patterns {
        let st = project.support_type(&pat.support_type);
        for (a, b) in pattern_bolt_segments(pat, &geometry.surface) {
            draw_single_support(pixmap, view, a, b, st, clip.as_ref());
        }
    }
    for sup in &project.supports {
        let st = project.support_type(&sup.support_type);
        draw_single_support(pixmap, view, sup.a, sup.b, st, clip.as_ref());
    }

    // 7. Piezometric water table + phreatic triangle symbol.
    if project.groundwater.method == GroundwaterMethod::WaterTable {
        if let Some(wt) = geometry
            .water_table
            .as_ref()
            .or(project.water_table.as_ref())
        {
            if wt.len() >= 2 {
                let wt_col = parse_hex_color(&project.display.water_table_color)
                    .unwrap_or_else(|| ColorRgb::new(31, 95, 209));
                stroke_polyline(
                    pixmap,
                    view,
                    wt,
                    false,
                    (wt_col.r, wt_col.g, wt_col.b, 255),
                    2.4,
                    Some(&[10.0, 5.0]),
                    clip.as_ref(),
                );
                // Phreatic inverted-triangle marker at ~18% along water table.
                let x_sym = wt[0].x + 0.18 * (wt[wt.len() - 1].x - wt[0].x);
                let y_sym = interp_polyline_y(wt, x_sym);
                let (sx, sy) = view.to_screen(Point2::new(x_sym, y_sym));
                draw_phreatic_symbol(
                    pixmap,
                    sx,
                    sy,
                    (wt_col.r, wt_col.g, wt_col.b, 255),
                    clip.as_ref(),
                );
            }
        }
    }

    // 8. Tension crack boundary polyline.
    if let Some(tc) = &project.tension_crack {
        if tc.len() >= 2 {
            stroke_polyline(
                pixmap,
                view,
                tc,
                false,
                (141, 85, 36, 255),
                2.2,
                Some(&[9.0, 4.0, 2.5, 4.0]),
                clip.as_ref(),
            );
        }
    }

    // 9. Distributed & point/line external loads.
    draw_external_loads(pixmap, fonts, view, project, geometry, clip.as_ref());
}

fn material_color(project: &Project, name: &str, fallback_idx: usize) -> ColorRgb {
    project
        .material(name)
        .and_then(|m| parse_hex_color(&m.color))
        .or_else(|| parse_hex_color(PALETTE[fallback_idx % PALETTE.len()]))
        .unwrap_or_else(|| ColorRgb::new(220, 200, 140))
}

fn fill_geo_polygon(
    pixmap: &mut Pixmap,
    view: &ViewTransform,
    region: &Region,
    rgba: (u8, u8, u8, u8),
    clip: Option<&tiny_skia::Mask>,
) {
    let mut verts = Vec::new();
    let mut holes = Vec::new();

    let ext_coords: Vec<_> = region.polygon.exterior().coords().collect();
    let ext_len = if ext_coords.len() > 1 && ext_coords.first() == ext_coords.last() {
        ext_coords.len() - 1
    } else {
        ext_coords.len()
    };
    if ext_len < 3 {
        return;
    }
    for c in ext_coords.iter().take(ext_len) {
        verts.push(c.x);
        verts.push(c.y);
    }

    for hole in region.polygon.interiors() {
        let h_coords: Vec<_> = hole.coords().collect();
        let h_len = if h_coords.len() > 1 && h_coords.first() == h_coords.last() {
            h_coords.len() - 1
        } else {
            h_coords.len()
        };
        if h_len >= 3 {
            holes.push(verts.len() / 2);
            for c in h_coords.iter().take(h_len) {
                verts.push(c.x);
                verts.push(c.y);
            }
        }
    }

    let Ok(indices) = earcutr::earcut(&verts, &holes, 2) else {
        return;
    };
    if indices.len() < 3 {
        return;
    }

    let mut pb = PathBuilder::new();
    for tri in indices.as_chunks::<3>().0 {
        let p0 = Point2::new(verts[tri[0] * 2], verts[tri[0] * 2 + 1]);
        let p1 = Point2::new(verts[tri[1] * 2], verts[tri[1] * 2 + 1]);
        let p2 = Point2::new(verts[tri[2] * 2], verts[tri[2] * 2 + 1]);
        let (x0, y0) = view.to_screen(p0);
        let (x1, y1) = view.to_screen(p1);
        let (x2, y2) = view.to_screen(p2);
        pb.move_to(x0, y0);
        pb.line_to(x1, y1);
        pb.line_to(x2, y2);
        pb.close();
    }
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            clip,
        );
    }
}

fn fill_simple_ring(
    pixmap: &mut Pixmap,
    view: &ViewTransform,
    pts: &[Point2],
    rgba: (u8, u8, u8, u8),
    clip: Option<&tiny_skia::Mask>,
) {
    if pts.len() < 3 {
        return;
    }
    let mut pb = PathBuilder::new();
    let (x0, y0) = view.to_screen(pts[0]);
    pb.move_to(x0, y0);
    for &p in &pts[1..] {
        let (x, y) = view.to_screen(p);
        pb.line_to(x, y);
    }
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::EvenOdd,
            Transform::identity(),
            clip,
        );
    }
}

fn draw_ponded_water(
    pixmap: &mut Pixmap,
    view: &ViewTransform,
    geometry: &SlopeGeometry,
    clip: Option<&tiny_skia::Mask>,
) {
    if geometry.surface.len() < 2 || geometry.water_table.is_none() {
        return;
    }
    let x0 = geometry.x_min();
    let x1 = geometry.x_max();
    if x1 <= x0 {
        return;
    }
    let n = 160usize;
    let mut span_top: Vec<Point2> = Vec::new();
    let mut span_bot: Vec<Point2> = Vec::new();

    let flush = |pixmap: &mut Pixmap, top: &mut Vec<Point2>, bot: &mut Vec<Point2>| {
        if top.len() >= 2 {
            let mut ring = Vec::with_capacity(top.len() + bot.len());
            ring.extend_from_slice(top);
            for p in bot.iter().rev() {
                ring.push(*p);
            }
            fill_simple_ring(pixmap, view, &ring, (64, 140, 240, 78), clip);
        }
        top.clear();
        bot.clear();
    };

    for i in 0..=n {
        let x = x0 + (i as f64 / n as f64) * (x1 - x0);
        let yg = geometry.ground_y(x);
        let yw = geometry.water_y(x).unwrap_or(yg);
        if yw > yg + 1e-4 {
            span_top.push(Point2::new(x, yw));
            span_bot.push(Point2::new(x, yg));
        } else if !span_top.is_empty() {
            flush(pixmap, &mut span_top, &mut span_bot);
        }
    }
    if !span_top.is_empty() {
        flush(pixmap, &mut span_top, &mut span_bot);
    }
}

fn draw_single_support(
    pixmap: &mut Pixmap,
    view: &ViewTransform,
    a: Point2,
    b: Point2,
    st: Option<&ss2d_core::SupportType>,
    clip: Option<&tiny_skia::Mask>,
) {
    let col = st
        .and_then(|s| parse_hex_color(&s.color))
        .unwrap_or_else(|| ColorRgb::new(31, 61, 122));
    let kind = st.map_or(SupportKind::EndAnchored, |s| s.kind);
    let (ax, ay) = view.to_screen(a);
    let (bx, by) = view.to_screen(b);

    let width = if kind.is_pile() { 4.6 } else { 2.4 };
    let dash = if kind.is_per_meter_sheet() {
        Some([7.0_f32, 3.5_f32])
    } else {
        None
    };
    stroke_line(
        pixmap,
        (ax, ay),
        (bx, by),
        (col.r, col.g, col.b, 255),
        width,
        dash.as_ref().map(|d| d.as_slice()),
        clip,
    );

    // Grouted bond sleeve at distal end for GroutedTieback.
    if kind == SupportKind::GroutedTieback {
        if let Some(spec) = st {
            let total_len = a.distance_to(b).max(1e-9);
            let frac = (spec.bond_length / total_len).clamp(0.15, 1.0);
            let bond_start = b.lerp(a, frac);
            let (bsx, bsy) = view.to_screen(bond_start);
            stroke_line(
                pixmap,
                (bsx, bsy),
                (bx, by),
                (col.r, col.g, col.b, 255),
                6.0,
                None,
                clip,
            );
        }
    }

    // Head bearing plate bar for anchored bolts & nails.
    if matches!(
        kind,
        SupportKind::EndAnchored | SupportKind::GroutedTieback | SupportKind::SoilNail
    ) {
        let dx = bx - ax;
        let dy = by - ay;
        let len = dx.hypot(dy).max(1.0);
        let nx = -dy / len * 5.5;
        let ny = dx / len * 5.5;
        stroke_line(
            pixmap,
            (ax - nx, ay - ny),
            (ax + nx, ay + ny),
            (col.r, col.g, col.b, 255),
            2.8,
            None,
            clip,
        );
    }
}

fn draw_phreatic_symbol(
    pixmap: &mut Pixmap,
    sx: f32,
    sy: f32,
    rgba: (u8, u8, u8, u8),
    clip: Option<&tiny_skia::Mask>,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(sx, sy);
    pb.line_to(sx - 6.5, sy - 10.5);
    pb.line_to(sx + 6.5, sy - 10.5);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            clip,
        );
    }
    stroke_line(
        pixmap,
        (sx - 5.0, sy + 3.5),
        (sx + 5.0, sy + 3.5),
        rgba,
        1.4,
        None,
        clip,
    );
    stroke_line(
        pixmap,
        (sx - 3.0, sy + 6.5),
        (sx + 3.0, sy + 6.5),
        rgba,
        1.4,
        None,
        clip,
    );
}

fn draw_external_loads(
    pixmap: &mut Pixmap,
    fonts: &SkiaFonts,
    view: &ViewTransform,
    project: &Project,
    geometry: &SlopeGeometry,
    clip: Option<&tiny_skia::Mask>,
) {
    let load_rgba = (184, 42, 34, 255);
    let press_unit = project.general.units.stress_unit();
    let force_unit = project.general.units.line_force_unit();

    for ld in &project.loads {
        match ld {
            Load::Distributed {
                points,
                q,
                orientation,
                ..
            } => {
                let (p1, q1, p2, q2) = if points[0].x <= points[1].x {
                    (points[0], q[0], points[1], q[1])
                } else {
                    (points[1], q[1], points[0], q[0])
                };
                let q_max = q1.abs().max(q2.abs()).max(1e-6);
                let n_arrows = 7usize;
                let mut top_bar = Vec::with_capacity(n_arrows);

                for i in 0..n_arrows {
                    let t = i as f64 / (n_arrows - 1) as f64;
                    let x = p1.x + t * (p2.x - p1.x);
                    let y = if geometry.surface.len() >= 2 {
                        geometry.ground_y(x)
                    } else {
                        p1.y + t * (p2.y - p1.y)
                    };
                    let qi = q1 + t * (q2 - q1);
                    let h_px = (18.0 + 26.0 * (qi.abs() / q_max)) as f32;

                    let (tx, ty) = view.to_screen(Point2::new(x, y));
                    let (dir_x, dir_y) =
                        if *orientation == LoadOrientation::Normal && geometry.surface.len() >= 2 {
                            let eps = 0.05;
                            let (sx0, sy0) =
                                view.to_screen(Point2::new(x - eps, geometry.ground_y(x - eps)));
                            let (sx1, sy1) =
                                view.to_screen(Point2::new(x + eps, geometry.ground_y(x + eps)));
                            let dx = sx1 - sx0;
                            let dy = sy1 - sy0;
                            let l = dx.hypot(dy).max(1.0);
                            // Downward inward normal in screen coords (`+y` is down).
                            let mut nx = -dy / l;
                            let mut ny = dx / l;
                            if ny < 0.0 {
                                nx = -nx;
                                ny = -ny;
                            }
                            (nx, ny)
                        } else {
                            (0.0_f32, 1.0_f32)
                        };

                    let sx = tx - dir_x * h_px;
                    let sy = ty - dir_y * h_px;
                    top_bar.push((sx, sy));
                    draw_arrow_px(pixmap, (sx, sy), (tx, ty), load_rgba, 1.9, 6.5, clip);
                }

                if top_bar.len() >= 2 {
                    for w in top_bar.windows(2) {
                        stroke_line(pixmap, w[0], w[1], load_rgba, 1.8, None, clip);
                    }
                    let mid = top_bar[top_bar.len() / 2];
                    let lbl = if (q1 - q2).abs() < 1e-6 {
                        format!("{q1:.1} {press_unit}")
                    } else {
                        format!("{q1:.1}–{q2:.1} {press_unit}")
                    };
                    let tw = measure_text_skia(&fonts.semibold, &lbl, 15.5);
                    draw_text_skia(
                        pixmap,
                        &fonts.semibold,
                        &lbl,
                        15.5,
                        mid.0 - 0.5 * tw,
                        mid.1 - 6.0,
                        load_rgba,
                        false,
                    );
                }
            }
            Load::Line {
                point,
                magnitude,
                angle,
                ..
            } => {
                let (tx, ty) = view.to_screen(*point);
                let rad = angle.to_radians();
                // World `(cos, sin)` -> screen `(cos, -sin)`.
                let dir_x = rad.cos() as f32;
                let dir_y = -(rad.sin() as f32);
                let sx = tx - dir_x * 46.0;
                let sy = ty - dir_y * 46.0;
                draw_arrow_px(pixmap, (sx, sy), (tx, ty), load_rgba, 2.8, 8.5, clip);
                let lbl = format!("{magnitude:.1} {force_unit}");
                let tw = measure_text_skia(&fonts.semibold, &lbl, 16.0);
                draw_text_skia(
                    pixmap,
                    &fonts.semibold,
                    &lbl,
                    16.0,
                    sx - 0.5 * tw,
                    sy - 6.0,
                    load_rgba,
                    false,
                );
            }
        }
    }
}

/// Smoothed 24-band slip-centre Factor of Safety contour field.
struct FsContourField {
    bounds: BBox,
    nx: usize,
    ny: usize,
    side: f64,
    values: Vec<f64>,
    weights: Vec<f64>,
    fmin: f64,
    vmax: f64,
    levels: [f64; 25],
    band_rgb: [ColorRgb; 24],
}

fn percentile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = (q.clamp(0.0, 1.0)) * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let t = pos - (lo as f64);
    sorted[lo] * (1.0 - t) + sorted[hi] * t
}

fn nice_contour_max(val: f64) -> f64 {
    let v = val.max(1.5);
    if v <= 6.0 {
        (v * 2.0).ceil() * 0.5
    } else if v <= 20.0 {
        v.ceil()
    } else {
        (v / 5.0).ceil() * 5.0
    }
}

fn build_fs_contour_field(
    centres: &[TrialCircleSample],
    crit_surface: &SlipSurfaceDef,
    geometry: &SlopeGeometry,
) -> Option<FsContourField> {
    let valid: Vec<TrialCircleSample> = centres
        .iter()
        .copied()
        .filter(|c| c.xc.is_finite() && c.yc.is_finite() && c.fos.is_finite() && c.fos > 0.0)
        .collect();
    if valid.len() < 20 {
        return None;
    }

    let mut xs: Vec<f64> = valid.iter().map(|c| c.xc).collect();
    let mut ys: Vec<f64> = valid.iter().map(|c| c.yc).collect();
    xs.sort_by(|a, b| a.total_cmp(b));
    ys.sort_by(|a, b| a.total_cmp(b));

    let mut x0 = percentile_sorted(&xs, 0.05);
    let mut x1 = percentile_sorted(&xs, 0.95);
    let mut y0 = percentile_sorted(&ys, 0.05);
    let mut y1 = percentile_sorted(&ys, 0.95);

    if let SlipSurfaceDef::Circular { xc, yc, .. } = *crit_surface {
        if xc.is_finite() && yc.is_finite() {
            x0 = x0.min(xc);
            x1 = x1.max(xc);
            y0 = y0.min(yc);
            y1 = y1.max(yc);
        }
    }

    let dx = (x1 - x0).max(1e-3);
    let dy = (y1 - y0).max(1e-3);
    let side = (dx.max(dy) / 26.0).max(1e-3);
    x0 -= 0.5 * side;
    x1 += 0.5 * side;
    y0 -= 0.5 * side;
    y1 += 0.5 * side;

    let nx = (((x1 - x0) / side).ceil() as usize).clamp(4, 64);
    let ny = (((y1 - y0) / side).ceil() as usize).clamp(4, 64);
    x1 = x0 + (nx as f64) * side;
    y1 = y0 + (ny as f64) * side;

    let mut raw_min = vec![f64::INFINITY; nx * ny];
    let mut fmin = f64::INFINITY;
    let mut fmax_sampled = 0.0_f64;

    for c in &valid {
        if c.xc < x0 || c.xc > x1 || c.yc < y0 || c.yc > y1 {
            continue;
        }
        let ix = (((c.xc - x0) / side).floor() as usize).min(nx - 1);
        let iy = (((c.yc - y0) / side).floor() as usize).min(ny - 1);
        let slot = &mut raw_min[iy * nx + ix];
        if c.fos < *slot {
            *slot = c.fos;
        }
        fmin = fmin.min(c.fos);
        fmax_sampled = fmax_sampled.max(c.fos);
    }

    let filled_count = raw_min.iter().filter(|v| v.is_finite()).count();
    if filled_count < 4 || !fmin.is_finite() {
        return None;
    }

    // Normalized Gaussian kernel smoothing (`sigma = 1.05` cells, radius `4`).
    let sigma = 1.05_f64;
    let radius = 4_isize;
    let mut values = vec![f64::NAN; nx * ny];
    let mut weights = vec![0.0_f64; nx * ny];

    for iy in 0..ny {
        let cy = y0 + (iy as f64 + 0.5) * side;
        for ix in 0..nx {
            let cx = x0 + (ix as f64 + 0.5) * side;
            if geometry.surface.len() >= 2 && cy <= geometry.ground_y(cx) + 0.02 * side {
                continue;
            }
            let mut sum_wv = 0.0;
            let mut sum_w = 0.0;
            for ky in -radius..=radius {
                let ny_i = iy as isize + ky;
                if ny_i < 0 || ny_i >= ny as isize {
                    continue;
                }
                for kx in -radius..=radius {
                    let nx_i = ix as isize + kx;
                    if nx_i < 0 || nx_i >= nx as isize {
                        continue;
                    }
                    let g = (-0.5 * ((kx * kx + ky * ky) as f64) / (sigma * sigma)).exp();
                    let cell_v = raw_min[(ny_i as usize) * nx + (nx_i as usize)];
                    if cell_v.is_finite() {
                        sum_wv += g * cell_v;
                        sum_w += g;
                    }
                }
            }
            // Normalize weight against peak unit impulse (`g(0,0) == 1.0`).
            weights[iy * nx + ix] = sum_w.min(1.5);
            if sum_w >= 0.22 {
                values[iy * nx + ix] = (sum_wv / sum_w).clamp(fmin, fmax_sampled.max(fmin));
            }
        }
    }

    let vmax = nice_contour_max(6.4 * fmin.max(1e-3)).max(fmin + 0.24);
    let mut levels = [0.0_f64; 25];
    for (i, lvl) in levels.iter_mut().enumerate() {
        *lvl = fmin + (i as f64 / 24.0) * (vmax - fmin);
    }
    let mut band_rgb = [ColorRgb::new(0, 0, 0); 24];
    for (i, hex) in BAND_HEX.iter().enumerate() {
        band_rgb[i] = parse_hex_color(hex).unwrap_or_else(|| ColorRgb::new(120, 120, 120));
    }

    Some(FsContourField {
        bounds: BBox::new(x0, y0, x1, y1),
        nx,
        ny,
        side,
        values,
        weights,
        fmin,
        vmax,
        levels,
        band_rgb,
    })
}

impl FsContourField {
    /// Bilinearly sample `(fos_value, weight)` at world coordinate `(wx, wy)`.
    fn sample_bilinear(&self, wx: f64, wy: f64) -> Option<(f64, f64)> {
        let fx = (wx - self.bounds.min_x) / self.side - 0.5;
        let fy = (wy - self.bounds.min_y) / self.side - 0.5;
        if fx < -0.5 || fy < -0.5 || fx > self.nx as f64 - 0.5 || fy > self.ny as f64 - 0.5 {
            return None;
        }
        let x0 = (fx.floor() as isize).clamp(0, self.nx as isize - 1) as usize;
        let x1 = (x0 + 1).min(self.nx - 1);
        let y0 = (fy.floor() as isize).clamp(0, self.ny as isize - 1) as usize;
        let y1 = (y0 + 1).min(self.ny - 1);
        let tx = (fx - fx.floor()).clamp(0.0, 1.0);
        let ty = (fy - fy.floor()).clamp(0.0, 1.0);

        let corners = [
            (x0, y0, (1.0 - tx) * (1.0 - ty)),
            (x1, y0, tx * (1.0 - ty)),
            (x0, y1, (1.0 - tx) * ty),
            (x1, y1, tx * ty),
        ];

        let mut w_interp = 0.0;
        let mut v_sum = 0.0;
        let mut b_sum = 0.0;
        for (ix, iy, bw) in corners {
            let idx = iy * self.nx + ix;
            w_interp += bw * self.weights[idx];
            let val = self.values[idx];
            if val.is_finite() {
                v_sum += bw * val;
                b_sum += bw;
            }
        }
        if w_interp < 0.22 || b_sum <= 1e-6 {
            return None;
        }
        Some((v_sum / b_sum, w_interp))
    }

    fn band_index(&self, fos: f64) -> usize {
        if fos <= self.fmin {
            return 0;
        }
        if fos >= self.vmax {
            return 23;
        }
        let t = (fos - self.fmin) / (self.vmax - self.fmin);
        ((t * 24.0).floor() as usize).min(23)
    }
}

fn draw_fs_contour_field(
    pixmap: &mut Pixmap,
    view: &ViewTransform,
    field: &FsContourField,
    geometry: &SlopeGeometry,
) {
    let clip = ViewTransform::plot_clip_mask();
    let (sx0_f, sy1_f) = view.to_screen(Point2::new(field.bounds.min_x, field.bounds.min_y));
    let (sx1_f, sy0_f) = view.to_screen(Point2::new(field.bounds.max_x, field.bounds.max_y));

    let px_min_x = (sx0_f.floor() as i32).clamp(PLOT_LEFT as i32, PLOT_RIGHT as i32);
    let px_max_x = (sx1_f.ceil() as i32).clamp(PLOT_LEFT as i32, PLOT_RIGHT as i32);
    let px_min_y = (sy0_f.floor() as i32).clamp(PLOT_TOP as i32, PLOT_BOTTOM as i32);
    let px_max_y = (sy1_f.ceil() as i32).clamp(PLOT_TOP as i32, PLOT_BOTTOM as i32);

    let sub_w = (px_max_x - px_min_x).max(0) as u32;
    let sub_h = (px_max_y - px_min_y).max(0) as u32;
    if sub_w >= 2 && sub_h >= 2 {
        if let Some(mut sub) = Pixmap::new(sub_w, sub_h) {
            let pixels = sub.pixels_mut();
            for py in 0..sub_h {
                let sy = (px_min_y + py as i32) as f64 + 0.5;
                for px in 0..sub_w {
                    let sx = (px_min_x + px as i32) as f64 + 0.5;
                    let wp = view.to_world(sx, sy);
                    if geometry.surface.len() >= 2 && wp.y <= geometry.ground_y(wp.x) {
                        continue;
                    }
                    if let Some((fos, w)) = field.sample_bilinear(wp.x, wp.y) {
                        let soft = ((w - 0.22) / 0.35).clamp(0.0, 1.0);
                        let alpha = (soft * 204.0).round() as u8;
                        if alpha > 0 {
                            let c = field.band_rgb[field.band_index(fos)];
                            let af = u16::from(alpha);
                            let pr = ((u16::from(c.r) * af + 127) / 255) as u8;
                            let pg = ((u16::from(c.g) * af + 127) / 255) as u8;
                            let pb = ((u16::from(c.b) * af + 127) / 255) as u8;
                            if let Some(pm) = PremultipliedColorU8::from_rgba(pr, pg, pb, alpha) {
                                pixels[(py * sub_w + px) as usize] = pm;
                            }
                        }
                    }
                }
            }
            pixmap.draw_pixmap(
                px_min_x,
                px_min_y,
                sub.as_ref(),
                &PixmapPaint {
                    opacity: 1.0,
                    blend_mode: BlendMode::SourceOver,
                    quality: FilterQuality::Nearest,
                },
                Transform::identity(),
                clip.as_ref(),
            );
        }
    }

    // Marching-squares red isoline segments at internal band thresholds.
    let mut pb = PathBuilder::new();
    let mut has_segs = false;
    for iy in 0..field.ny.saturating_sub(1) {
        let wy0 = field.bounds.min_y + (iy as f64 + 0.5) * field.side;
        let wy1 = wy0 + field.side;
        for ix in 0..field.nx.saturating_sub(1) {
            let wx0 = field.bounds.min_x + (ix as f64 + 0.5) * field.side;
            let wx1 = wx0 + field.side;

            let v00 = field.values[iy * field.nx + ix];
            let v10 = field.values[iy * field.nx + ix + 1];
            let v11 = field.values[(iy + 1) * field.nx + ix + 1];
            let v01 = field.values[(iy + 1) * field.nx + ix];
            if !(v00.is_finite() && v10.is_finite() && v11.is_finite() && v01.is_finite()) {
                continue;
            }
            let cell_min = v00.min(v10).min(v11).min(v01);
            let cell_max = v00.max(v10).max(v11).max(v01);

            for &lvl in &field.levels[1..24] {
                if lvl <= cell_min || lvl >= cell_max {
                    continue;
                }
                for (a, b) in marching_square_segments(
                    [
                        (Point2::new(wx0, wy0), v00),
                        (Point2::new(wx1, wy0), v10),
                        (Point2::new(wx1, wy1), v11),
                        (Point2::new(wx0, wy1), v01),
                    ],
                    lvl,
                ) {
                    let (ax, ay) = view.to_screen(a);
                    let (bx, by) = view.to_screen(b);
                    pb.move_to(ax, ay);
                    pb.line_to(bx, by);
                    has_segs = true;
                }
            }
        }
    }
    if has_segs {
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(
                CONTOUR_LINE_RGB.0,
                CONTOUR_LINE_RGB.1,
                CONTOUR_LINE_RGB.2,
                195,
            );
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 1.05,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), clip.as_ref());
        }
    }
}

fn marching_square_segments(corners: [(Point2, f64); 4], level: f64) -> Vec<(Point2, Point2)> {
    let mut mask = 0_u8;
    for (i, &(_, v)) in corners.iter().enumerate() {
        if v >= level {
            mask |= 1 << i;
        }
    }
    if mask == 0 || mask == 15 {
        return Vec::new();
    }
    let interp_edge = |i0: usize, i1: usize| -> Point2 {
        let (p0, v0) = corners[i0];
        let (p1, v1) = corners[i1];
        let dv = v1 - v0;
        let t = if dv.abs() <= 1e-12 {
            0.5
        } else {
            ((level - v0) / dv).clamp(0.0, 1.0)
        };
        p0.lerp(p1, t)
    };
    let e0 = interp_edge(0, 1); // bottom
    let e1 = interp_edge(1, 2); // right
    let e2 = interp_edge(3, 2); // top
    let e3 = interp_edge(0, 3); // left

    match mask {
        1 | 14 => vec![(e3, e0)],
        2 | 13 => vec![(e0, e1)],
        3 | 12 => vec![(e3, e1)],
        4 | 11 => vec![(e1, e2)],
        5 => vec![(e3, e2), (e0, e1)],
        6 | 9 => vec![(e0, e2)],
        7 | 8 => vec![(e3, e2)],
        10 => vec![(e3, e0), (e1, e2)],
        _ => Vec::new(),
    }
}

fn draw_candidate_surfaces(
    pixmap: &mut Pixmap,
    view: &ViewTransform,
    res: &SearchResult,
    geometry: &SlopeGeometry,
) {
    if res.top.len() <= 1 {
        return;
    }
    let clip = ViewTransform::plot_clip_mask();
    let candidates: Vec<&(f64, SlipSurfaceDef)> = res
        .top
        .iter()
        .skip(1)
        .filter(|(f, _)| f.is_finite() && *f > 0.0)
        .take(25)
        .collect();
    if candidates.is_empty() {
        return;
    }

    let f_lo = res.fos;
    let f_hi = candidates
        .last()
        .map_or(f_lo + 0.5, |(f, _)| f.max(f_lo + 1e-3));

    // Paint higher-FS candidates first so lower-FS surfaces sit on top.
    for &(fos, ref surf) in candidates.iter().rev() {
        let t = ((fos - f_lo) / (f_hi - f_lo).max(1e-6)).clamp(0.0, 1.0);
        let col = candidate_ramp_color(t);
        let pts = clip_surface_below_ground(surf, geometry);
        if pts.len() >= 2 {
            stroke_polyline(
                pixmap,
                view,
                &pts,
                false,
                (col.0, col.1, col.2, 145),
                1.35,
                None,
                clip.as_ref(),
            );
        }
    }
}

fn candidate_ramp_color(t: f64) -> (u8, u8, u8) {
    // 0.0 (near min FS) -> red/orange -> yellow -> green -> blue (1.0)
    let stops: [(f64, (u8, u8, u8)); 5] = [
        (0.00, (214, 48, 39)),
        (0.25, (244, 109, 67)),
        (0.50, (230, 171, 2)),
        (0.75, (44, 162, 95)),
        (1.00, (43, 131, 186)),
    ];
    for w in stops.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            let u = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
            return (
                (f64::from(c0.0) + u * (f64::from(c1.0) - f64::from(c0.0))) as u8,
                (f64::from(c0.1) + u * (f64::from(c1.1) - f64::from(c0.1))) as u8,
                (f64::from(c0.2) + u * (f64::from(c1.2) - f64::from(c0.2))) as u8,
            );
        }
    }
    (43, 131, 186)
}

fn clip_surface_below_ground(surf: &SlipSurfaceDef, geometry: &SlopeGeometry) -> Vec<Point2> {
    let x0 = geometry.x_min();
    let x1 = geometry.x_max();
    if x1 <= x0 {
        return sample_slip_surface(surf, 0.0, 20.0, 60);
    }
    let raw = sample_slip_surface(surf, x0, x1, 110);
    let mut out = Vec::new();
    for p in raw {
        if !p.is_finite() {
            continue;
        }
        let yg = geometry.ground_y(p.x);
        if p.y <= yg + 1e-3 {
            out.push(Point2::new(p.x, p.y.min(yg)));
        } else if out.len() >= 2 {
            break;
        } else {
            out.clear();
        }
    }
    out
}

fn draw_slices_and_forces(
    pixmap: &mut Pixmap,
    view: &ViewTransform,
    project: &Project,
    res: &SearchResult,
) {
    let clip = ViewTransform::plot_clip_mask();
    let sl = &res.slices;
    let n = sl.n();
    if n > 0 {
        if project.display.show_slices {
            let sc = parse_hex_color(&project.display.slice_fill_color)
                .unwrap_or_else(|| ColorRgb::new(246, 214, 90));
            for i in 0..n {
                if let (Some(&xl), Some(&xr), Some(&yb), Some(&yt)) = (
                    sl.xl.get(i),
                    sl.xr.get(i),
                    sl.y_base.get(i),
                    sl.y_top.get(i),
                ) {
                    let ring = [
                        Point2::new(xl, yb),
                        Point2::new(xr, yb),
                        Point2::new(xr, yt),
                        Point2::new(xl, yt),
                    ];
                    fill_simple_ring(pixmap, view, &ring, (sc.r, sc.g, sc.b, 72), clip.as_ref());
                }
            }
        }

        // Vertical slice division lines.
        for i in 0..n {
            if let (Some(&xl), Some(&yb), Some(&yt)) =
                (sl.xl.get(i), sl.y_base.get(i), sl.y_top.get(i))
            {
                let a = view.to_screen(Point2::new(xl, yb));
                let b = view.to_screen(Point2::new(xl, yt));
                stroke_line(pixmap, a, b, (72, 62, 46, 115), 0.95, None, clip.as_ref());
            }
        }
    }

    // Active tension-crack cut + hydrostatic water triangle.
    if let Some(crack) = &sl.crack {
        let bot = view.to_screen(Point2::new(crack.x, crack.y_bottom));
        let top = view.to_screen(Point2::new(crack.x, crack.y_ground));
        stroke_line(
            pixmap,
            bot,
            top,
            (141, 85, 36, 255),
            2.6,
            None,
            clip.as_ref(),
        );
        if crack.hw > 1e-4 {
            let dir = if crack.uphill_right { 1.0 } else { -1.0 };
            let w_top = view.to_screen(Point2::new(crack.x, crack.y_bottom + crack.hw));
            let tri = [
                (bot.0, bot.1),
                (bot.0 + (dir as f32) * 14.0, bot.1),
                (w_top.0, w_top.1),
            ];
            let mut pb = PathBuilder::new();
            pb.move_to(tri[0].0, tri[0].1);
            pb.line_to(tri[1].0, tri[1].1);
            pb.line_to(tri[2].0, tri[2].1);
            pb.close();
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color_rgba8(31, 95, 209, 130);
                paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    clip.as_ref(),
                );
            }
        }
    }

    // Mobilised support crossing markers on the slip surface.
    for sf in &sl.support_forces {
        let (sx, sy) = view.to_screen(Point2::new(sf.x, sf.y));
        fill_circle(pixmap, sx, sy, 4.5, (255, 255, 255, 255), clip.as_ref());
        fill_circle(pixmap, sx, sy, 3.2, (31, 61, 122, 255), clip.as_ref());
    }
}

fn draw_critical_surface_and_badge(
    pixmap: &mut Pixmap,
    fonts: &SkiaFonts,
    view: &ViewTransform,
    project: &Project,
    geometry: &SlopeGeometry,
    res: &SearchResult,
) {
    let clip = ViewTransform::plot_clip_mask();
    let x_lo = res.slices.x_exit.min(res.slices.x_entry);
    let x_hi = res.slices.x_exit.max(res.slices.x_entry);
    let pts = if x_hi > x_lo + 1e-9 {
        sample_slip_surface(&res.surface, x_lo, x_hi, 100)
    } else {
        clip_surface_below_ground(&res.surface, geometry)
    };

    if let (Some(&p_first), Some(&p_last)) = (pts.first(), pts.last()) {
        // Radial lines & centre crosshair for circular surfaces.
        if let SlipSurfaceDef::Circular { xc, yc, .. } = res.surface {
            if project.display.show_lines_to_center && xc.is_finite() && yc.is_finite() {
                let c_px = view.to_screen(Point2::new(xc, yc));
                let a_px = view.to_screen(p_first);
                let b_px = view.to_screen(p_last);
                stroke_line(
                    pixmap,
                    c_px,
                    a_px,
                    (185, 28, 28, 175),
                    1.5,
                    Some(&[6.0, 4.0]),
                    clip.as_ref(),
                );
                stroke_line(
                    pixmap,
                    c_px,
                    b_px,
                    (185, 28, 28, 175),
                    1.5,
                    Some(&[6.0, 4.0]),
                    clip.as_ref(),
                );
                stroke_line(
                    pixmap,
                    (c_px.0 - 7.0, c_px.1),
                    (c_px.0 + 7.0, c_px.1),
                    (185, 28, 28, 240),
                    2.0,
                    None,
                    clip.as_ref(),
                );
                stroke_line(
                    pixmap,
                    (c_px.0, c_px.1 - 7.0),
                    (c_px.0, c_px.1 + 7.0),
                    (185, 28, 28, 240),
                    2.0,
                    None,
                    clip.as_ref(),
                );
                fill_circle(
                    pixmap,
                    c_px.0,
                    c_px.1,
                    3.6,
                    (185, 28, 28, 255),
                    clip.as_ref(),
                );
            }
        }

        // White halo + bold crimson critical slip surface curve.
        stroke_polyline(
            pixmap,
            view,
            &pts,
            false,
            (255, 255, 255, 225),
            6.2,
            None,
            clip.as_ref(),
        );
        stroke_polyline(
            pixmap,
            view,
            &pts,
            false,
            (192, 24, 24, 255),
            3.8,
            None,
            clip.as_ref(),
        );

        let a_px = view.to_screen(p_first);
        let b_px = view.to_screen(p_last);
        for ep in [a_px, b_px] {
            fill_circle(pixmap, ep.0, ep.1, 5.2, (255, 255, 255, 255), clip.as_ref());
            fill_circle(pixmap, ep.0, ep.1, 3.6, (192, 24, 24, 255), clip.as_ref());
        }

        // Callout badge (`FS = X.XXX`) placed near circle centre or above mid-arc.
        if project.display.show_fs_text && res.fos.is_finite() {
            let anchor_px = if let SlipSurfaceDef::Circular { xc, yc, .. } = res.surface {
                let c_px = view.to_screen(Point2::new(xc, yc));
                (
                    c_px.0
                        .clamp((PLOT_LEFT + 90.0) as f32, (PLOT_RIGHT - 220.0) as f32),
                    (c_px.1 - 14.0).clamp((PLOT_TOP + 34.0) as f32, (PLOT_BOTTOM - 46.0) as f32),
                )
            } else {
                let mid = pts[pts.len() / 2];
                let yg = geometry.ground_y(mid.x);
                let p_px = view.to_screen(Point2::new(mid.x, yg));
                (
                    p_px.0
                        .clamp((PLOT_LEFT + 90.0) as f32, (PLOT_RIGHT - 220.0) as f32),
                    (p_px.1 - 36.0).clamp((PLOT_TOP + 34.0) as f32, (PLOT_BOTTOM - 46.0) as f32),
                )
            };

            let fs_txt = format!("FS = {:.3}", res.fos);
            let sub_txt = res.method.display_name();
            let w1 = measure_text_skia(&fonts.bold, &fs_txt, 20.0);
            let w2 = measure_text_skia(&fonts.regular, sub_txt, 14.5);
            let box_w = w1.max(w2) + 22.0;
            let box_h = 44.0_f32;
            let bx = (anchor_px.0 - 0.5 * box_w).clamp(
                (PLOT_LEFT + 12.0) as f32,
                (PLOT_RIGHT as f32) - box_w - 12.0,
            );
            let by = (anchor_px.1 - box_h).clamp(
                (PLOT_TOP + 12.0) as f32,
                (PLOT_BOTTOM as f32) - box_h - 12.0,
            );

            fill_rect(pixmap, bx, by, box_w, box_h, (255, 255, 255, 240));
            stroke_rect(pixmap, bx, by, box_w, box_h, (192, 24, 24, 235), 1.7);
            draw_text_skia(
                pixmap,
                &fonts.bold,
                &fs_txt,
                20.0,
                bx + 11.0,
                by + 20.5,
                (192, 24, 24, 255),
                false,
            );
            draw_text_skia(
                pixmap,
                &fonts.regular,
                sub_txt,
                14.5,
                bx + 11.0,
                by + 37.5,
                (65, 76, 92, 255),
                false,
            );
        }
    }
}

fn draw_annotations(
    pixmap: &mut Pixmap,
    fonts: &SkiaFonts,
    view: &ViewTransform,
    annotations: &[Annotation],
) {
    if annotations.is_empty() {
        return;
    }
    let clip = ViewTransform::plot_clip_mask();
    for ann in annotations {
        let col = parse_hex_color(&ann.color).unwrap_or_else(|| ColorRgb::new(192, 57, 43));
        let rgba = (col.r, col.g, col.b, 255);
        let width = (ann.width.max(0.8) * 1.35) as f32;
        match ann.kind {
            AnnotationKind::Text => {
                if let Some(&p) = ann.pts.first() {
                    if !ann.text.is_empty() {
                        let (sx, sy) = view.to_screen(p);
                        let px_sz = (ann.size.clamp(7, 28) as f32) * 1.55;
                        let font = if ann.bold {
                            &fonts.bold
                        } else {
                            &fonts.regular
                        };
                        let tw = measure_text_skia(font, &ann.text, px_sz);
                        if ann.box_bg {
                            fill_rect(
                                pixmap,
                                sx - 5.0,
                                sy - px_sz,
                                tw + 10.0,
                                px_sz + 8.0,
                                (255, 255, 255, 228),
                            );
                            stroke_rect(
                                pixmap,
                                sx - 5.0,
                                sy - px_sz,
                                tw + 10.0,
                                px_sz + 8.0,
                                rgba,
                                1.1,
                            );
                        }
                        draw_text_skia(pixmap, font, &ann.text, px_sz, sx, sy, rgba, false);
                    }
                }
            }
            AnnotationKind::Line => {
                if ann.pts.len() >= 2 {
                    stroke_polyline(
                        pixmap,
                        view,
                        &ann.pts,
                        false,
                        rgba,
                        width,
                        None,
                        clip.as_ref(),
                    );
                }
            }
            AnnotationKind::Arrow => {
                if ann.pts.len() >= 2 {
                    let a = view.to_screen(ann.pts[0]);
                    let b = view.to_screen(ann.pts[1]);
                    draw_arrow_px(pixmap, a, b, rgba, width, 8.0, clip.as_ref());
                }
            }
            AnnotationKind::Rect => {
                if ann.pts.len() >= 2 {
                    let a = view.to_screen(ann.pts[0]);
                    let b = view.to_screen(ann.pts[1]);
                    let x = a.0.min(b.0);
                    let y = a.1.min(b.1);
                    let w = (a.0 - b.0).abs().max(1.0);
                    let h = (a.1 - b.1).abs().max(1.0);
                    if let Some(fill_hex) = &ann.fill {
                        if let Some(fc) = parse_hex_color(fill_hex) {
                            fill_rect(pixmap, x, y, w, h, (fc.r, fc.g, fc.b, 85));
                        }
                    }
                    stroke_rect(pixmap, x, y, w, h, rgba, width);
                }
            }
            AnnotationKind::Ellipse => {
                if ann.pts.len() >= 2 {
                    let a = view.to_screen(ann.pts[0]);
                    let b = view.to_screen(ann.pts[1]);
                    let cx = 0.5 * (a.0 + b.0);
                    let cy = 0.5 * (a.1 + b.1);
                    let rx = 0.5 * (a.0 - b.0).abs().max(2.0);
                    let ry = 0.5 * (a.1 - b.1).abs().max(2.0);
                    let mut pb = PathBuilder::new();
                    for k in 0..=48 {
                        let ang = (k as f32 / 48.0) * std::f32::consts::TAU;
                        let px = cx + rx * ang.cos();
                        let py = cy + ry * ang.sin();
                        if k == 0 {
                            pb.move_to(px, py);
                        } else {
                            pb.line_to(px, py);
                        }
                    }
                    pb.close();
                    if let Some(path) = pb.finish() {
                        let mut paint = Paint::default();
                        paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
                        paint.anti_alias = true;
                        let stroke = Stroke {
                            width,
                            ..Stroke::default()
                        };
                        pixmap.stroke_path(
                            &path,
                            &paint,
                            &stroke,
                            Transform::identity(),
                            clip.as_ref(),
                        );
                    }
                }
            }
        }
    }
}

fn draw_material_legend(pixmap: &mut Pixmap, fonts: &SkiaFonts, project: &Project) {
    if project.materials.is_empty() {
        return;
    }
    let max_items = project.materials.len().min(8);
    let uw_unit = project.general.units.unit_weight_unit();
    let mut rows = Vec::with_capacity(max_items);
    let mut max_w = measure_text_skia(&fonts.semibold, "Materials", 16.5);

    for (i, mat) in project.materials.iter().take(max_items).enumerate() {
        let col = parse_hex_color(&mat.color)
            .or_else(|| parse_hex_color(PALETTE[i % PALETTE.len()]))
            .unwrap_or_else(|| ColorRgb::new(220, 200, 140));
        let desc = format!(
            "{}  (γ={:.1} {}, {})",
            mat.name,
            mat.gamma,
            uw_unit,
            mat.parameter_text()
        );
        let w = 24.0 + measure_text_skia(&fonts.regular, &desc, 14.5);
        max_w = max_w.max(w);
        rows.push((col, desc));
    }

    let card_w = (max_w + 22.0).min(560.0);
    let row_h = 20.5_f32;
    let card_h = 30.0 + (rows.len() as f32) * row_h + 8.0;
    let x0 = (PLOT_LEFT + 14.0) as f32;
    let y0 = (PLOT_TOP + 14.0) as f32;

    fill_rect(pixmap, x0, y0, card_w, card_h, (255, 255, 255, 236));
    stroke_rect(pixmap, x0, y0, card_w, card_h, (182, 194, 209, 255), 1.2);
    draw_text_skia(
        pixmap,
        &fonts.semibold,
        "Materials",
        16.5,
        x0 + 11.0,
        y0 + 20.5,
        (31, 58, 95, 255),
        false,
    );

    for (idx, (col, desc)) in rows.into_iter().enumerate() {
        let ry = y0 + 29.0 + (idx as f32) * row_h;
        fill_rect(
            pixmap,
            x0 + 11.0,
            ry,
            14.0,
            12.0,
            (col.r, col.g, col.b, 245),
        );
        stroke_rect(pixmap, x0 + 11.0, ry, 14.0, 12.0, (90, 100, 115, 255), 0.9);
        let clipped = ellipsize_to_width(&fonts.regular, &desc, 14.5, card_w - 38.0);
        draw_text_skia(
            pixmap,
            &fonts.regular,
            &clipped,
            14.5,
            x0 + 31.0,
            ry + 11.0,
            (28, 36, 48, 255),
            false,
        );
    }
}

fn draw_fs_contour_legend(pixmap: &mut Pixmap, fonts: &SkiaFonts, field: &FsContourField) {
    let card_w = 182.0_f32;
    let bar_h = 216.0_f32;
    let card_h = bar_h + 48.0;
    let x0 = (PLOT_RIGHT as f32) - card_w - 14.0;
    let y0 = (PLOT_TOP + 14.0) as f32;

    fill_rect(pixmap, x0, y0, card_w, card_h, (255, 255, 255, 238));
    stroke_rect(pixmap, x0, y0, card_w, card_h, (182, 194, 209, 255), 1.2);
    draw_text_skia(
        pixmap,
        &fonts.semibold,
        "FS (searched centres)",
        15.0,
        x0 + 10.0,
        y0 + 20.0,
        (31, 58, 95, 255),
        false,
    );

    let bx = x0 + 14.0;
    let by = y0 + 30.0;
    let bw = 22.0_f32;
    let band_h = bar_h / 24.0;
    // Top of bar = vmax (band 23), bottom = fmin (band 0).
    for i in 0..24 {
        let c = field.band_rgb[23 - i];
        let sy = by + (i as f32) * band_h;
        fill_rect(pixmap, bx, sy, bw, band_h + 0.6, (c.r, c.g, c.b, 255));
    }
    stroke_rect(pixmap, bx, by, bw, bar_h, (95, 106, 120, 255), 1.0);

    for step in (0..=24).step_by(4) {
        let lvl = field.levels[24 - step];
        let ty = by + (step as f32 / 24.0) * bar_h;
        stroke_line(
            pixmap,
            (bx + bw, ty),
            (bx + bw + 4.5, ty),
            (95, 106, 120, 255),
            1.0,
            None,
            None,
        );
        let lbl = format!("{lvl:.2}");
        draw_text_skia(
            pixmap,
            &fonts.regular,
            &lbl,
            13.5,
            bx + bw + 8.0,
            ty + 4.5,
            (45, 55, 68, 255),
            false,
        );
    }
}

fn draw_method_summary_card(
    pixmap: &mut Pixmap,
    fonts: &SkiaFonts,
    results: &AnalysisResults,
    active_method: LemMethod,
) {
    if results.results.is_empty() {
        return;
    }
    let mut entries = Vec::new();
    let mut max_name_w = measure_text_skia(&fonts.semibold, "Factor of safety (FS)", 15.0);
    for (&m, r) in &results.results {
        let val = if r.lem.ok() && r.fos.is_finite() {
            format!("{:.3}", r.fos)
        } else {
            "N/C".to_string()
        };
        let nw = measure_text_skia(&fonts.semibold, m.display_name(), 14.5);
        max_name_w = max_name_w.max(nw);
        entries.push((m, val));
    }

    let card_w = max_name_w + 82.0;
    let row_h = 19.5_f32;
    let card_h = 28.0 + (entries.len() as f32) * row_h + 8.0;
    let x0 = (PLOT_RIGHT as f32) - card_w - 14.0;
    let y0 = (PLOT_BOTTOM as f32) - card_h - 14.0;

    fill_rect(pixmap, x0, y0, card_w, card_h, (255, 255, 255, 238));
    stroke_rect(pixmap, x0, y0, card_w, card_h, (182, 194, 209, 255), 1.2);
    draw_text_skia(
        pixmap,
        &fonts.semibold,
        "Factor of safety (FS)",
        15.0,
        x0 + 11.0,
        y0 + 19.5,
        (31, 58, 95, 255),
        false,
    );

    for (idx, (m, val)) in entries.into_iter().enumerate() {
        let ry = y0 + 28.0 + (idx as f32) * row_h;
        let is_active = m == active_method;
        if is_active {
            fill_rect(
                pixmap,
                x0 + 4.0,
                ry - 2.0,
                card_w - 8.0,
                row_h - 1.0,
                (230, 236, 243, 225),
            );
        }
        let font = if is_active {
            &fonts.bold
        } else {
            &fonts.regular
        };
        let col = if is_active {
            (192, 24, 24, 255)
        } else {
            (35, 45, 58, 255)
        };
        draw_text_skia(
            pixmap,
            font,
            m.display_name(),
            14.5,
            x0 + 11.0,
            ry + 12.0,
            col,
            false,
        );
        let vw = measure_text_skia(font, &val, 14.5);
        draw_text_skia(
            pixmap,
            font,
            &val,
            14.5,
            x0 + card_w - 11.0 - vw,
            ry + 12.0,
            col,
            false,
        );
    }
}

fn ellipsize_to_width(font: &FontRef<'_>, text: &str, px_size: f32, max_w: f32) -> String {
    if measure_text_skia(font, text, px_size) <= max_w {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        candidate.push('…');
        if measure_text_skia(font, &candidate, px_size) > max_w {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

fn fill_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, rgba: (u8, u8, u8, u8)) {
    let Some(rect) = SkiaRect::from_xywh(x, y, w.max(0.5), h.max(0.5)) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
    pixmap.fill_rect(rect, &paint, Transform::identity(), None);
}

fn stroke_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rgba: (u8, u8, u8, u8),
    width: f32,
) {
    let Some(rect) = SkiaRect::from_xywh(x, y, w.max(0.5), h.max(0.5)) else {
        return;
    };
    let mut pb = PathBuilder::new();
    pb.push_rect(rect);
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn stroke_line(
    pixmap: &mut Pixmap,
    a: (f32, f32),
    b: (f32, f32),
    rgba: (u8, u8, u8, u8),
    width: f32,
    dash: Option<&[f32]>,
    clip: Option<&tiny_skia::Mask>,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(a.0, a.1);
    pb.line_to(b.0, b.1);
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
    paint.anti_alias = true;
    let mut stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    if let Some(pattern) = dash {
        stroke.dash = StrokeDash::new(pattern.to_vec(), 0.0);
    }
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), clip);
}

#[allow(clippy::too_many_arguments)]
fn stroke_polyline(
    pixmap: &mut Pixmap,
    view: &ViewTransform,
    pts: &[Point2],
    closed: bool,
    rgba: (u8, u8, u8, u8),
    width: f32,
    dash: Option<&[f32]>,
    clip: Option<&tiny_skia::Mask>,
) {
    if pts.len() < 2 {
        return;
    }
    let mut pb = PathBuilder::new();
    let (x0, y0) = view.to_screen(pts[0]);
    pb.move_to(x0, y0);
    for &p in &pts[1..] {
        let (x, y) = view.to_screen(p);
        pb.line_to(x, y);
    }
    if closed {
        pb.close();
    }
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
    paint.anti_alias = true;
    let mut stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    if let Some(pattern) = dash {
        stroke.dash = StrokeDash::new(pattern.to_vec(), 0.0);
    }
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), clip);
}

fn fill_circle(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    r: f32,
    rgba: (u8, u8, u8, u8),
    clip: Option<&tiny_skia::Mask>,
) {
    let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        clip,
    );
}

fn draw_arrow_px(
    pixmap: &mut Pixmap,
    from: (f32, f32),
    to: (f32, f32),
    rgba: (u8, u8, u8, u8),
    width: f32,
    head_size: f32,
    clip: Option<&tiny_skia::Mask>,
) {
    stroke_line(pixmap, from, to, rgba, width, None, clip);
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let len = dx.hypot(dy);
    if len < 1e-3 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let nx = -uy;
    let ny = ux;
    let bx = to.0 - ux * head_size;
    let by = to.1 - uy * head_size;
    let wing = 0.52 * head_size;

    let mut pb = PathBuilder::new();
    pb.move_to(to.0, to.1);
    pb.line_to(bx + nx * wing, by + ny * wing);
    pb.line_to(bx - nx * wing, by - ny * wing);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            clip,
        );
    }
}

fn resolve_skia_glyph(font: &FontRef<'_>, ch: char) -> GlyphId {
    let g = font.glyph_id(ch);
    if g.0 != 0 {
        return g;
    }
    for &alt in match ch {
        '●' => &['•', '*'][..],
        '′' => &['\''][..],
        '−' => &['–', '-'][..],
        _ => &['?'][..],
    } {
        let ag = font.glyph_id(alt);
        if ag.0 != 0 {
            return ag;
        }
    }
    g
}

fn measure_text_skia(font: &FontRef<'_>, text: &str, px_size: f32) -> f32 {
    let scale = PxScale::from(px_size);
    let scaled = font.as_scaled(scale);
    let mut w = 0.0_f32;
    let mut prev: Option<GlyphId> = None;
    for ch in text.chars() {
        let gid = resolve_skia_glyph(font, ch);
        if let Some(p) = prev {
            w += scaled.kern(p, gid);
        }
        w += scaled.h_advance(gid);
        prev = Some(gid);
    }
    w
}

#[allow(clippy::too_many_arguments)]
fn draw_text_skia(
    pixmap: &mut Pixmap,
    font: &FontRef<'_>,
    text: &str,
    px_size: f32,
    origin_x: f32,
    origin_y: f32,
    rgba: (u8, u8, u8, u8),
    rotate_ccw_90: bool,
) {
    let scale = PxScale::from(px_size);
    let scaled = font.as_scaled(scale);
    let w_px = pixmap.width() as i32;
    let h_px = pixmap.height() as i32;
    let pixels = pixmap.pixels_mut();

    let mut caret_x = 0.0_f32;
    let mut prev: Option<GlyphId> = None;

    for ch in text.chars() {
        let gid = resolve_skia_glyph(font, ch);
        if let Some(p) = prev {
            caret_x += scaled.kern(p, gid);
        }
        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(caret_x, 0.0));
        caret_x += scaled.h_advance(gid);
        prev = Some(gid);

        let Some(outlined) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outlined.px_bounds();
        outlined.draw(|gx, gy, cov| {
            let alpha_f = (f32::from(rgba.3) / 255.0) * cov;
            if alpha_f <= 0.004 {
                return;
            }
            let rel_x = bounds.min.x + gx as f32;
            let rel_y = bounds.min.y + gy as f32;
            let (px, py) = if rotate_ccw_90 {
                (
                    (origin_x + rel_y).round() as i32,
                    (origin_y - rel_x).round() as i32,
                )
            } else {
                (
                    (origin_x + rel_x).round() as i32,
                    (origin_y + rel_y).round() as i32,
                )
            };
            if px < 0 || py < 0 || px >= w_px || py >= h_px {
                return;
            }
            let idx = (py * w_px + px) as usize;
            let dst = pixels[idx];
            let inv = 1.0 - alpha_f;
            let nr = (f32::from(rgba.0) * alpha_f + f32::from(dst.red()) * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            let ng = (f32::from(rgba.1) * alpha_f + f32::from(dst.green()) * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            let nb = (f32::from(rgba.2) * alpha_f + f32::from(dst.blue()) * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            let na = (255.0 * alpha_f + f32::from(dst.alpha()) * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            if let Some(pm) = PremultipliedColorU8::from_rgba(nr, ng, nb, na) {
                pixels[idx] = pm;
            }
        });
    }
}

fn encode_pixmap_png(pixmap: &Pixmap) -> Result<Vec<u8>> {
    let w = pixmap.width();
    let h = pixmap.height();
    // Convert premultiplied pixels to straight RGBA8 for PNG encoding.
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for p in pixmap.pixels() {
        let c = p.demultiply();
        rgba.push(c.red());
        rgba.push(c.green());
        rgba.push(c.blue());
        rgba.push(c.alpha());
    }
    let mut out = Cursor::new(Vec::new());
    let encoder = PngEncoder::new(&mut out);
    encoder
        .write_image(&rgba, w, h, ExtendedColorType::Rgba8)
        .map_err(|e| ReportError::Pdf(format!("PNG encoding failed: {e}")))?;
    Ok(out.into_inner())
}
