//! 2D CAD canvas world/screen viewport transform, rulers, adaptive grid, SNAP/GRID/ORTHO/OSNAP,
//! typed coordinate input parser (`x,y`, `@dx,dy`, `@length<angle`), interactive drawing tools,
//! and Interpret overlays.

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};
use ss2d_core::{
    point_segment_distance, Annotation, AnnotationKind, BBox, LemMethod, Load, Point2, Project,
    SlipSurfaceDef, SupportPlacement,
};
use ss2d_geometry::{
    triangulate_polygon, CircularSurface, PolylineSurface, SlipSurface, SlopeGeometry,
    SplineSurface,
};
use ss2d_optimizer::{AnalysisResults, FsContourGrid};

/// Shown when a support is drawn before any support type exists.
pub const NO_SUPPORT_TYPE: &str =
    "Define a support type first (Loads & Supports, Support Types tab).";

/// Active CAD interaction tool in Modeler mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CadTool {
    #[default]
    Select,
    Pan,
    DrawExternal,
    DrawMaterialBoundary,
    DrawWaterTable,
    DrawTensionCrack,
    DrawUserSurface,
    DrawSupport,
    AssignMaterial,
    Measure,
    NoteText,
    NoteLine,
    NoteArrow,
    NoteRect,
    NoteEllipse,
}

impl CadTool {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Pan => "Pan",
            Self::DrawExternal => "External",
            Self::DrawMaterialBoundary => "Material Boundary",
            Self::DrawWaterTable => "Water Table",
            Self::DrawTensionCrack => "Tension Crack",
            Self::DrawUserSurface => "User Surface",
            Self::DrawSupport => "Support",
            Self::AssignMaterial => "Assign Material",
            Self::Measure => "Measure",
            Self::NoteText => "Note Text",
            Self::NoteLine => "Note Line",
            Self::NoteArrow => "Note Arrow",
            Self::NoteRect => "Note Rectangle",
            Self::NoteEllipse => "Note Ellipse",
        }
    }

    pub const fn is_note_tool(self) -> bool {
        matches!(
            self,
            Self::NoteText | Self::NoteLine | Self::NoteArrow | Self::NoteRect | Self::NoteEllipse
        )
    }

    pub const fn is_note_shape_tool(self) -> bool {
        matches!(
            self,
            Self::NoteLine | Self::NoteArrow | Self::NoteRect | Self::NoteEllipse
        )
    }

    pub const fn is_polyline_tool(self) -> bool {
        matches!(
            self,
            Self::DrawExternal
                | Self::DrawMaterialBoundary
                | Self::DrawWaterTable
                | Self::DrawTensionCrack
                | Self::DrawUserSurface
                | Self::DrawSupport
                | Self::Measure
        )
    }
}

/// A project object selectable from the Interpret Document Viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocItem {
    External,
    Material(usize),
    MaterialBoundary(usize),
    WaterTable,
    TensionCrack,
    UserSurface,
    Load(usize),
    Support(usize),
    Facing(usize),
    Note(usize),
    ResultNote(usize),
}

/// In-progress drag of a note/shape.
#[derive(Debug, Clone, Copy)]
pub struct NoteDrag {
    pub item: DocItem,
    pub delta: Point2,
}

/// Text editor state for a selected text note.
#[derive(Debug, Clone)]
pub struct NoteEditor {
    pub item: DocItem,
    pub text: String,
}

/// Display overlay toggles for Interpret mode.
#[derive(Debug, Clone)]
pub struct InterpretDisplay {
    pub show_contour: bool,
    pub show_slices: bool,
    pub show_top_surfaces: bool,
    pub show_supports: bool,
    pub show_center_lines: bool,
}

impl Default for InterpretDisplay {
    fn default() -> Self {
        Self {
            show_contour: true,
            show_slices: true,
            show_top_surfaces: true,
            show_supports: true,
            show_center_lines: true,
        }
    }
}

/// Viewport world-to-screen transform, snapping toggles, interactive drawing state, and cached textures.
pub struct CadState {
    pub pan_world: Point2,
    pub pixels_per_meter: f64,
    pub snap_enabled: bool,
    pub snap_step: f64,
    pub grid_enabled: bool,
    pub ortho_enabled: bool,
    pub osnap_enabled: bool,
    pub coord_input: String,
    pub note_text: String,
    pub tool: CadTool,
    pub draft_pts: Vec<Point2>,
    pub hover_world: Option<Point2>,
    pub active_material_idx: usize,
    pub active_support_type_idx: usize,
    /// Geometry warnings for the document revision they were computed for.
    pub geometry_warnings: Option<(u64, Vec<String>)>,
    pub selected_slice: Option<usize>,
    pub selected_item: Option<DocItem>,
    pub note_drag: Option<NoteDrag>,
    pub note_editor: Option<NoteEditor>,
    pub fit_requested: bool,
    pub display: InterpretDisplay,
    contour_tex_key: Option<(LemMethod, usize)>,
    contour_tex: Option<(TextureHandle, BBox, Vec<[f64; 4]>, f64)>,
}

impl Default for CadState {
    fn default() -> Self {
        Self {
            pan_world: Point2::new(30.0, 10.0),
            pixels_per_meter: 12.0,
            snap_enabled: false,
            snap_step: 1.0,
            grid_enabled: true,
            ortho_enabled: false,
            osnap_enabled: true,
            coord_input: String::new(),
            note_text: "Note".to_string(),
            tool: CadTool::Select,
            draft_pts: Vec::new(),
            hover_world: None,
            active_material_idx: 0,
            active_support_type_idx: 0,
            geometry_warnings: None,
            selected_slice: None,
            selected_item: None,
            note_drag: None,
            note_editor: None,
            fit_requested: true,
            display: InterpretDisplay::default(),
            contour_tex_key: None,
            contour_tex: None,
        }
    }
}

impl CadState {
    pub fn invalidate_contour_cache(&mut self) {
        self.contour_tex_key = None;
        self.contour_tex = None;
    }

    pub fn world_to_screen(&self, p: Point2, rect: Rect) -> Pos2 {
        let cx = rect.center().x as f64;
        let cy = rect.center().y as f64;
        let sx = cx + (p.x - self.pan_world.x) * self.pixels_per_meter;
        let sy = cy - (p.y - self.pan_world.y) * self.pixels_per_meter;
        Pos2::new(sx as f32, sy as f32)
    }

    pub fn screen_to_world(&self, pos: Pos2, rect: Rect) -> Point2 {
        let cx = rect.center().x as f64;
        let cy = rect.center().y as f64;
        let wx = self.pan_world.x + ((pos.x as f64) - cx) / self.pixels_per_meter;
        let wy = self.pan_world.y - ((pos.y as f64) - cy) / self.pixels_per_meter;
        Point2::new(wx, wy)
    }

    pub fn zoom_to_extents(&mut self, project: &Project, rect: Rect) {
        let bbox = project_bbox(project).unwrap_or(BBox {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 60.0,
            max_y: 25.0,
        });
        let w = (bbox.max_x - bbox.min_x).max(1.0);
        let h = (bbox.max_y - bbox.min_y).max(1.0);
        let avail_w = (rect.width() as f64 - 80.0).max(100.0);
        let avail_h = (rect.height() as f64 - 80.0).max(100.0);
        self.pixels_per_meter = (avail_w / (w * 1.18))
            .min(avail_h / (h * 1.25))
            .clamp(0.1, 2000.0);
        self.pan_world = Point2::new(
            0.5 * (bbox.min_x + bbox.max_x),
            0.5 * (bbox.min_y + bbox.max_y),
        );
    }

    pub fn zoom_at(&mut self, screen_pos: Pos2, factor: f64, rect: Rect) {
        let before = self.screen_to_world(screen_pos, rect);
        self.pixels_per_meter = (self.pixels_per_meter * factor).clamp(0.05, 5000.0);
        let after = self.screen_to_world(screen_pos, rect);
        self.pan_world.x += before.x - after.x;
        self.pan_world.y += before.y - after.y;
    }

    /// Snap a raw world point using OSNAP -> ORTHO -> GRID SNAP.
    pub fn apply_snaps(&self, raw: Point2, project: &Project, rect: Rect) -> Point2 {
        let mut p = raw;

        if self.osnap_enabled {
            let tol_m = 10.0 / self.pixels_per_meter;
            let mut best_d = tol_m;
            let mut best_p = None;
            let mut check = |cand: Point2| {
                let d = cand.distance_to(raw);
                if d < best_d {
                    best_d = d;
                    best_p = Some(cand);
                }
            };
            for &v in &project.external {
                check(v);
            }
            for mb in &project.material_boundaries {
                for &v in mb {
                    check(v);
                }
            }
            if let Some(wt) = &project.water_table {
                for &v in wt {
                    check(v);
                }
            }
            if let Some(tc) = &project.tension_crack {
                for &v in tc {
                    check(v);
                }
            }
            for &v in &self.draft_pts {
                check(v);
            }
            if let Some(bp) = best_p {
                return bp;
            }
        }

        if self.ortho_enabled {
            if let Some(&last) = self.draft_pts.last() {
                if (p.x - last.x).abs() >= (p.y - last.y).abs() {
                    p.y = last.y;
                } else {
                    p.x = last.x;
                }
            }
        }

        if self.snap_enabled && self.snap_step > 0.0 {
            let s = self.snap_step;
            p.x = (p.x / s).round() * s;
            p.y = (p.y / s).round() * s;
        }

        let _ = rect;
        p
    }
}

/// Parse typed CAD coordinates:
/// - `"x,y"` or `"x y"` -> absolute `(x, y)`
/// - `"@dx,dy"` -> relative to `last_pt`
/// - `"@len<angle_deg"` -> polar relative to `last_pt`
pub fn parse_coord_input(input: &str, last_pt: Option<Point2>) -> Option<Point2> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix('@') {
        let base = last_pt.unwrap_or(Point2::new(0.0, 0.0));
        if let Some((len_s, ang_s)) = rest.split_once('<') {
            let len: f64 = len_s.trim().parse().ok()?;
            let ang_deg: f64 = ang_s.trim().parse().ok()?;
            let rad = ang_deg.to_radians();
            return Some(Point2::new(
                base.x + len * rad.cos(),
                base.y + len * rad.sin(),
            ));
        }
        let parts: Vec<&str> = rest
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|t| !t.is_empty())
            .collect();
        if parts.len() == 2 {
            let dx: f64 = parts[0].parse().ok()?;
            let dy: f64 = parts[1].parse().ok()?;
            return Some(Point2::new(base.x + dx, base.y + dy));
        }
        return None;
    }

    let parts: Vec<&str> = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .collect();
    if parts.len() == 2 {
        let x: f64 = parts[0].parse().ok()?;
        let y: f64 = parts[1].parse().ok()?;
        if x.is_finite() && y.is_finite() {
            return Some(Point2::new(x, y));
        }
    }
    None
}

pub fn project_bbox(project: &Project) -> Option<BBox> {
    let mut pts: Vec<Point2> = project.external.clone();
    for mb in &project.material_boundaries {
        pts.extend_from_slice(mb);
    }
    if let Some(wt) = &project.water_table {
        pts.extend_from_slice(wt);
    }
    BBox::from_points(&pts)
}

pub fn parse_hex_color(hex: &str, alpha: u8) -> Color32 {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&s[0..2], 16),
            u8::from_str_radix(&s[2..4], 16),
            u8::from_str_radix(&s[4..6], 16),
        ) {
            return Color32::from_rgba_unmultiplied(r, g, b, alpha);
        }
    }
    Color32::from_rgba_unmultiplied(180, 170, 150, alpha)
}

fn nice_grid_step(pixels_per_meter: f64) -> f64 {
    let target_m = 70.0 / pixels_per_meter.max(1e-6);
    let exp = 10.0_f64.powf(target_m.log10().floor());
    for &m in &[1.0, 2.0, 5.0, 10.0] {
        if m * exp >= target_m {
            return m * exp;
        }
    }
    10.0 * exp
}

/// Actions emitted by the CAD canvas to the parent application (applied as undoable edits).
pub enum CanvasAction {
    FinishExternal(Vec<Point2>),
    FinishMaterialBoundary(Vec<Point2>),
    FinishWaterTable(Vec<Point2>),
    FinishTensionCrack(Vec<Point2>),
    FinishUserSurface(Vec<Point2>),
    AddSupport(SupportPlacement),
    AssignMaterial {
        point: Point2,
        material: String,
    },
    AddNote(Annotation),
    MoveNote {
        result: bool,
        index: usize,
        delta: Point2,
    },
    StatusMessage(String),
}

/// Draw the interactive 2D CAD canvas (Modeler or Interpret mode) and return any emitted edit action.
pub fn show_cad_canvas(
    ui: &mut egui::Ui,
    cad: &mut CadState,
    project: &Project,
    results: Option<&AnalysisResults>,
    active_method: Option<LemMethod>,
    is_interpret: bool,
) -> Option<CanvasAction> {
    let mut action = None;
    let avail = ui.available_size();
    let (full_rect, response) = ui.allocate_exact_size(
        Vec2::new(avail.x.max(200.0), avail.y.max(200.0)),
        Sense::click_and_drag(),
    );

    let ruler_sz = 24.0;
    let canvas_rect = Rect::from_min_max(
        Pos2::new(full_rect.min.x + ruler_sz, full_rect.min.y + ruler_sz),
        full_rect.max,
    );

    if cad.fit_requested {
        cad.zoom_to_extents(project, canvas_rect);
        cad.fit_requested = false;
    }

    // Handle zoom & pan
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.1 {
            if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
                let factor = (1.0 + (scroll as f64) * 0.002).clamp(0.75, 1.35);
                cad.zoom_at(ptr, factor, canvas_rect);
            }
        }
    }

    let middle_drag = response.dragged_by(egui::PointerButton::Middle);
    let pan_drag = cad.tool == CadTool::Pan && response.dragged_by(egui::PointerButton::Primary);
    if middle_drag || pan_drag {
        let delta = response.drag_delta();
        cad.pan_world.x -= (delta.x as f64) / cad.pixels_per_meter;
        cad.pan_world.y += (delta.y as f64) / cad.pixels_per_meter;
    }

    // Hover world coordinate
    if let Some(ptr) = response.hover_pos() {
        if canvas_rect.contains(ptr) {
            let raw = cad.screen_to_world(ptr, canvas_rect);
            cad.hover_world = Some(cad.apply_snaps(raw, project, canvas_rect));
        }
    }

    // Drag a selected note/shape with the Select tool.
    if response.drag_started_by(egui::PointerButton::Primary) && cad.tool == CadTool::Select {
        if let Some(ptr) = response.interact_pointer_pos() {
            if canvas_rect.contains(ptr) {
                let raw = cad.screen_to_world(ptr, canvas_rect);
                let tol = 10.0 / cad.pixels_per_meter.max(0.1);
                if let Some(item) = hit_test_annotations(project, is_interpret, raw, tol) {
                    cad.selected_item = Some(item);
                    cad.selected_slice = None;
                    cad.note_drag = Some(NoteDrag {
                        item,
                        delta: Point2::new(0.0, 0.0),
                    });
                }
            }
        }
    }
    if response.dragged_by(egui::PointerButton::Primary) {
        if let Some(drag) = &mut cad.note_drag {
            let delta = response.drag_delta();
            drag.delta.x += delta.x as f64 / cad.pixels_per_meter.max(1e-6);
            drag.delta.y -= delta.y as f64 / cad.pixels_per_meter.max(1e-6);
        }
    }
    if response.drag_stopped_by(egui::PointerButton::Primary) {
        if let Some(drag) = cad.note_drag.take() {
            let distance = (drag.delta.x * drag.delta.x + drag.delta.y * drag.delta.y).sqrt();
            if distance > 1e-9 {
                let (result, index) = match drag.item {
                    DocItem::Note(index) => (false, index),
                    DocItem::ResultNote(index) => (true, index),
                    _ => (false, usize::MAX),
                };
                if index != usize::MAX {
                    action = Some(CanvasAction::MoveNote {
                        result,
                        index,
                        delta: drag.delta,
                    });
                }
            }
        }
    }

    // Double-click a text note to edit it in place (modal text editor).
    if response.double_clicked_by(egui::PointerButton::Primary) && cad.tool == CadTool::Select {
        if let Some(ptr) = response.interact_pointer_pos() {
            if canvas_rect.contains(ptr) {
                let raw = cad.screen_to_world(ptr, canvas_rect);
                let tol = 10.0 / cad.pixels_per_meter.max(0.1);
                if let Some(item) = hit_test_annotations(project, is_interpret, raw, tol) {
                    if let Some(annotation) = annotation_for_item(project, item) {
                        if annotation.kind == AnnotationKind::Text {
                            cad.selected_item = Some(item);
                            cad.note_editor = Some(NoteEditor {
                                item,
                                text: annotation.text.clone(),
                            });
                        }
                    }
                }
            }
        }
    }

    // Keyboard shortcuts for active draft
    if !cad.draft_pts.is_empty() {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            cad.draft_pts.clear();
            action = Some(CanvasAction::StatusMessage(
                "Drawing cancelled.".to_string(),
            ));
        } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            action = finalize_draft(cad, project);
        }
    }

    // Mouse clicks
    if response.clicked_by(egui::PointerButton::Secondary) && !cad.draft_pts.is_empty() {
        action = finalize_draft(cad, project);
    } else if response.clicked_by(egui::PointerButton::Primary) {
        if let Some(ptr) = response.interact_pointer_pos() {
            if canvas_rect.contains(ptr) {
                let raw = cad.screen_to_world(ptr, canvas_rect);
                let snapped = cad.apply_snaps(raw, project, canvas_rect);

                if is_interpret {
                    if cad.tool == CadTool::NoteText {
                        action = Some(CanvasAction::AddNote(note_annotation(
                            CadTool::NoteText,
                            vec![snapped],
                            &cad.note_text,
                        )));
                    } else if cad.tool.is_note_shape_tool() {
                        cad.draft_pts.push(snapped);
                        if cad.draft_pts.len() >= 2 {
                            let pts = std::mem::take(&mut cad.draft_pts);
                            action = Some(CanvasAction::AddNote(note_annotation(
                                cad.tool,
                                pts,
                                &cad.note_text,
                            )));
                        }
                    } else {
                        let tol = 10.0 / cad.pixels_per_meter.max(0.1);
                        if let Some(item) = hit_test_annotations(project, true, raw, tol) {
                            cad.selected_item = Some(item);
                            cad.selected_slice = None;
                        } else if let (Some(res), Some(m)) = (results, active_method) {
                            // Click to select slice in Interpret mode
                            if let Some(sr) = res.results.get(&m) {
                                let mut hit = None;
                                for i in 0..sr.slices.b.len() {
                                    if raw.x >= sr.slices.xl[i] && raw.x <= sr.slices.xr[i] {
                                        hit = Some(i);
                                        break;
                                    }
                                }
                                cad.selected_slice = hit;
                                cad.selected_item = None;
                            }
                        }
                    }
                } else {
                    let tol = 10.0 / cad.pixels_per_meter.max(0.1);
                    match cad.tool {
                        CadTool::Select => {
                            if let Some(item) = hit_test_annotations(project, false, raw, tol) {
                                cad.selected_item = Some(item);
                            } else {
                                cad.selected_item = None;
                            }
                        }
                        CadTool::NoteText => {
                            action = Some(CanvasAction::AddNote(note_annotation(
                                CadTool::NoteText,
                                vec![snapped],
                                &cad.note_text,
                            )));
                        }
                        t if t.is_note_shape_tool() => {
                            cad.draft_pts.push(snapped);
                            if cad.draft_pts.len() >= 2 {
                                let pts = std::mem::take(&mut cad.draft_pts);
                                action = Some(CanvasAction::AddNote(note_annotation(
                                    cad.tool,
                                    pts,
                                    &cad.note_text,
                                )));
                            }
                        }
                        CadTool::AssignMaterial => {
                            if let Some(mat) = project.materials.get(cad.active_material_idx) {
                                action = Some(CanvasAction::AssignMaterial {
                                    point: snapped,
                                    material: mat.name.clone(),
                                });
                            }
                        }
                        CadTool::DrawSupport => {
                            let support_type = project
                                .support_types
                                .get(cad.active_support_type_idx)
                                .or_else(|| project.support_types.first());
                            if let Some(support_type) = support_type {
                                cad.draft_pts.push(snapped);
                                if cad.draft_pts.len() >= 2 {
                                    let a = cad.draft_pts[0];
                                    let b = cad.draft_pts[1];
                                    cad.draft_pts.clear();
                                    action = Some(CanvasAction::AddSupport(SupportPlacement::new(
                                        a,
                                        b,
                                        support_type.name.clone(),
                                    )));
                                }
                            } else {
                                action =
                                    Some(CanvasAction::StatusMessage(NO_SUPPORT_TYPE.to_string()));
                            }
                        }
                        t if t.is_polyline_tool() => {
                            cad.draft_pts.push(snapped);
                            if t == CadTool::Measure && cad.draft_pts.len() == 2 {
                                let a = cad.draft_pts[0];
                                let b = cad.draft_pts[1];
                                let dx = b.x - a.x;
                                let dy = b.y - a.y;
                                let dist = dx.hypot(dy);
                                let ang = dy.atan2(dx).to_degrees();
                                action = Some(CanvasAction::StatusMessage(format!(
                                    "Distance = {dist:.3} m  (dx = {dx:.3}, dy = {dy:.3}, angle = {ang:.1}°)"
                                )));
                                cad.draft_pts.clear();
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // Begin painting
    let painter = ui.painter_at(full_rect);
    let is_dark = ui.visuals().dark_mode;
    let bg = if is_dark {
        Color32::from_rgb(0x16, 0x20, 0x2f)
    } else {
        Color32::from_rgb(0xfb, 0xfc, 0xfe)
    };
    let grid_col = if is_dark {
        Color32::from_rgb(0x26, 0x34, 0x49)
    } else {
        Color32::from_rgb(0xe5, 0xe9, 0xf0)
    };
    let ruler_bg = if is_dark {
        Color32::from_rgb(0x1b, 0x27, 0x38)
    } else {
        Color32::from_rgb(0xec, 0xf0, 0xf5)
    };
    let ruler_fg = if is_dark {
        Color32::from_rgb(0xb8, 0xc7, 0xd9)
    } else {
        Color32::from_rgb(0x3a, 0x45, 0x56)
    };

    painter.rect_filled(canvas_rect, 0.0, bg);

    // Adaptive grid & rulers
    let step = nice_grid_step(cad.pixels_per_meter);
    let w_tl = cad.screen_to_world(canvas_rect.left_top(), canvas_rect);
    let w_br = cad.screen_to_world(canvas_rect.right_bottom(), canvas_rect);
    let x_start = (w_tl.x / step).floor() * step;
    let y_start = (w_br.y / step).floor() * step;

    let canvas_painter = ui.painter_at(canvas_rect);
    if cad.grid_enabled {
        let mut gx = x_start;
        while gx <= w_br.x + step {
            let sx = cad.world_to_screen(Point2::new(gx, 0.0), canvas_rect).x;
            canvas_painter.line_segment(
                [
                    Pos2::new(sx, canvas_rect.min.y),
                    Pos2::new(sx, canvas_rect.max.y),
                ],
                Stroke::new(1.0, grid_col),
            );
            gx += step;
        }
        let mut gy = y_start;
        while gy <= w_tl.y + step {
            let sy = cad.world_to_screen(Point2::new(0.0, gy), canvas_rect).y;
            canvas_painter.line_segment(
                [
                    Pos2::new(canvas_rect.min.x, sy),
                    Pos2::new(canvas_rect.max.x, sy),
                ],
                Stroke::new(1.0, grid_col),
            );
            gy += step;
        }
    }

    // Draw soil regions (triangulated via earcutr)
    let geometry = SlopeGeometry::from_project(project).ok();
    if let Some(geom) = &geometry {
        let mat_colors: std::collections::HashMap<&str, Color32> = project
            .materials
            .iter()
            .map(|m| {
                (
                    m.name.as_str(),
                    parse_hex_color(&m.color, if is_dark { 175 } else { 200 }),
                )
            })
            .collect();

        for reg in &geom.regions {
            let fill = mat_colors
                .get(reg.material.as_str())
                .copied()
                .unwrap_or(Color32::from_rgba_unmultiplied(185, 175, 155, 180));
            let (verts, tris) = triangulate_polygon(&reg.polygon);
            let screen: Vec<Pos2> = verts
                .iter()
                .map(|&p| cad.world_to_screen(p, canvas_rect))
                .collect();
            for tri in tris {
                canvas_painter.add(egui::Shape::convex_polygon(
                    vec![screen[tri[0]], screen[tri[1]], screen[tri[2]]],
                    fill,
                    Stroke::NONE,
                ));
            }
        }
    } else if project.external.len() >= 3 {
        let fill = project
            .materials
            .first()
            .map(|m| parse_hex_color(&m.color, 150))
            .unwrap_or(Color32::from_rgba_unmultiplied(185, 175, 155, 150));
        draw_simple_polygon(&canvas_painter, &project.external, fill, cad, canvas_rect);
    }

    // External boundary outline
    if project.external.len() >= 2 {
        let mut pts: Vec<Pos2> = project
            .external
            .iter()
            .map(|&p| cad.world_to_screen(p, canvas_rect))
            .collect();
        if pts.len() >= 3 {
            pts.push(pts[0]);
        }
        canvas_painter.add(egui::Shape::line(
            pts,
            Stroke::new(
                2.0,
                if is_dark {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(0x1f, 0x29, 0x37)
                },
            ),
        ));
    }

    // Material boundaries
    for mb in &project.material_boundaries {
        if mb.len() >= 2 {
            let pts: Vec<Pos2> = mb
                .iter()
                .map(|&p| cad.world_to_screen(p, canvas_rect))
                .collect();
            canvas_painter.add(egui::Shape::line(
                pts,
                Stroke::new(1.5, Color32::from_rgb(0x6b, 0x4c, 0x2a)),
            ));
        }
    }

    // Water table
    if let Some(wt) = &project.water_table {
        if wt.len() >= 2 {
            let pts: Vec<Pos2> = wt
                .iter()
                .map(|&p| cad.world_to_screen(p, canvas_rect))
                .collect();
            canvas_painter.add(egui::Shape::line(
                pts.clone(),
                Stroke::new(2.0, Color32::from_rgb(0x1d, 0x70, 0xb8)),
            ));
            // Inverted water-table triangle symbol at midpoint
            let mid = pts[pts.len() / 2];
            let tri = vec![
                Pos2::new(mid.x - 6.0, mid.y - 9.0),
                Pos2::new(mid.x + 6.0, mid.y - 9.0),
                Pos2::new(mid.x, mid.y - 1.0),
            ];
            canvas_painter.add(egui::Shape::convex_polygon(
                tri,
                Color32::from_rgb(0x1d, 0x70, 0xb8),
                Stroke::NONE,
            ));
        }
    }

    // Tension crack
    if let Some(tc) = &project.tension_crack {
        if tc.len() >= 2 {
            let pts: Vec<Pos2> = tc
                .iter()
                .map(|&p| cad.world_to_screen(p, canvas_rect))
                .collect();
            canvas_painter.add(egui::Shape::line(
                pts,
                Stroke::new(1.8, Color32::from_rgb(0xdc, 0x26, 0x26)),
            ));
        }
    }

    // External loads
    for ld in &project.loads {
        match ld {
            Load::Distributed { points, q, .. } => {
                let p0 = cad.world_to_screen(points[0], canvas_rect);
                let p1 = cad.world_to_screen(points[1], canvas_rect);
                let qmax = q[0].abs().max(q[1].abs()).max(1.0);
                let h0 = (26.0 * (q[0].abs() / qmax)).max(6.0) as f32;
                let h1 = (26.0 * (q[1].abs() / qmax)).max(6.0) as f32;
                let top0 = Pos2::new(p0.x, p0.y - h0);
                let top1 = Pos2::new(p1.x, p1.y - h1);
                let col = Color32::from_rgb(0xd9, 0x77, 0x06);
                canvas_painter.line_segment([top0, top1], Stroke::new(2.0, col));
                for k in 0..=4 {
                    let t = (k as f32) / 4.0;
                    let bx = p0.x + t * (p1.x - p0.x);
                    let by = p0.y + t * (p1.y - p0.y);
                    let ty = top0.y + t * (top1.y - top0.y);
                    canvas_painter.line_segment(
                        [Pos2::new(bx, ty), Pos2::new(bx, by)],
                        Stroke::new(1.5, col),
                    );
                }
            }
            Load::Line {
                point,
                magnitude,
                angle,
                ..
            } => {
                let p = cad.world_to_screen(*point, canvas_rect);
                let rad = angle.to_radians();
                let tail = Pos2::new(
                    p.x - (28.0 * rad.cos()) as f32,
                    p.y + (28.0 * rad.sin()) as f32,
                );
                let col = Color32::from_rgb(0xea, 0x58, 0x0c);
                canvas_painter.line_segment([tail, p], Stroke::new(2.5, col));
                canvas_painter.circle_filled(p, 3.5, col);
                canvas_painter.text(
                    tail,
                    egui::Align2::CENTER_BOTTOM,
                    format!("{magnitude:.0} kN/m"),
                    egui::FontId::proportional(11.0),
                    col,
                );
            }
        }
    }

    // Supports
    if !is_interpret || cad.display.show_supports {
        for sp in &project.supports {
            let a = cad.world_to_screen(sp.a, canvas_rect);
            let b = cad.world_to_screen(sp.b, canvas_rect);
            let col = Color32::from_rgb(0x0f, 0x76, 0x6e);
            canvas_painter.line_segment([a, b], Stroke::new(2.2, col));
            canvas_painter.circle_filled(a, 3.5, col);
        }
    }

    // Material assignment pins in Modeler mode
    if !is_interpret {
        for a in &project.assignments {
            let pos = cad.world_to_screen(a.point, canvas_rect);
            canvas_painter.circle_filled(pos, 4.0, Color32::from_rgb(0x11, 0x18, 0x27));
            canvas_painter.circle_stroke(pos, 4.0, Stroke::new(1.2, Color32::WHITE));
            canvas_painter.text(
                Pos2::new(pos.x + 6.0, pos.y - 6.0),
                egui::Align2::LEFT_BOTTOM,
                &a.material,
                egui::FontId::proportional(11.0),
                if is_dark {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(0x11, 0x18, 0x27)
                },
            );
        }
    }

    // Interpret overlays: FS contour, top surfaces, critical slip surface, slices
    if is_interpret {
        if let (Some(res), Some(m)) = (results, active_method) {
            if let Some(sr) = res.results.get(&m) {
                // 1. Slip-centre FS contour map (for circular searches)
                if cad.display.show_contour && sr.centres.len() >= 20 {
                    let key = (m, sr.centres.len());
                    if cad.contour_tex_key != Some(key) {
                        if let Some(grid) = FsContourGrid::build(&sr.centres, 26) {
                            let (w, h, rgba) = grid.render_rgba(12);
                            let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                            let tex = ui.ctx().load_texture(
                                format!("fs_contour_{:?}", m),
                                img,
                                egui::TextureOptions::LINEAR,
                            );
                            let segs = grid.contour_segments(12);
                            cad.contour_tex = Some((tex, grid.bounds, segs, grid.vmax));
                            cad.contour_tex_key = Some(key);
                        }
                    }
                    if let Some((ref tex, bbox, ref segs, _vmax)) = cad.contour_tex {
                        let tl =
                            cad.world_to_screen(Point2::new(bbox.min_x, bbox.max_y), canvas_rect);
                        let br =
                            cad.world_to_screen(Point2::new(bbox.max_x, bbox.min_y), canvas_rect);
                        let img_rect = Rect::from_min_max(tl, br);
                        canvas_painter.image(
                            tex.id(),
                            img_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::from_white_alpha(220),
                        );
                        let line_col = Color32::from_rgba_unmultiplied(230, 30, 30, 160);
                        for seg in segs {
                            let p0 = cad.world_to_screen(Point2::new(seg[0], seg[1]), canvas_rect);
                            let p1 = cad.world_to_screen(Point2::new(seg[2], seg[3]), canvas_rect);
                            canvas_painter.line_segment([p0, p1], Stroke::new(0.9, line_col));
                        }
                    }
                }

                // 2. Top N candidate slip surfaces
                if cad.display.show_top_surfaces {
                    let top_col = Color32::from_rgba_unmultiplied(120, 130, 145, 95);
                    for (_, surf_def) in sr.top.iter().skip(1) {
                        draw_slip_surface_def(
                            &canvas_painter,
                            surf_def,
                            sr.slices.x_exit,
                            sr.slices.x_entry,
                            Stroke::new(1.0, top_col),
                            cad,
                            canvas_rect,
                        );
                    }
                }

                // 3. Vertical slices
                if cad.display.show_slices {
                    let slice_col = Color32::from_rgba_unmultiplied(30, 64, 175, 110);
                    for i in 0..sr.slices.b.len() {
                        let xl = sr.slices.xl[i];
                        let xr = sr.slices.xr[i];
                        let yb = sr.slices.y_base[i];
                        let yt = sr.slices.y_top[i];
                        let p_bot = cad.world_to_screen(Point2::new(xl, yb), canvas_rect);
                        let p_top = cad.world_to_screen(Point2::new(xl, yt), canvas_rect);
                        canvas_painter.line_segment([p_bot, p_top], Stroke::new(0.8, slice_col));

                        if cad.selected_slice == Some(i) {
                            let bl = cad.world_to_screen(Point2::new(xl, yb), canvas_rect);
                            let br = cad.world_to_screen(Point2::new(xr, yb), canvas_rect);
                            let tr = cad.world_to_screen(Point2::new(xr, yt), canvas_rect);
                            let tl = cad.world_to_screen(Point2::new(xl, yt), canvas_rect);
                            canvas_painter.add(egui::Shape::convex_polygon(
                                vec![bl, br, tr, tl],
                                Color32::from_rgba_unmultiplied(245, 158, 11, 110),
                                Stroke::new(1.5, Color32::from_rgb(0xd9, 0x77, 0x06)),
                            ));
                        }
                    }
                }

                // 4. Critical slip surface & center/radius lines
                let crit_col = Color32::from_rgb(0xdc, 0x26, 0x26);
                let base_pts = sr.slices.base_points();
                if base_pts.len() >= 2 {
                    let scr: Vec<Pos2> = base_pts
                        .iter()
                        .map(|&p| cad.world_to_screen(p, canvas_rect))
                        .collect();
                    canvas_painter.add(egui::Shape::line(scr, Stroke::new(2.8, crit_col)));
                }

                if cad.display.show_center_lines {
                    if let SlipSurfaceDef::Circular { xc, yc, .. } = sr.surface {
                        let c_pos = cad.world_to_screen(Point2::new(xc, yc), canvas_rect);
                        if let (Some(&first), Some(&last)) = (base_pts.first(), base_pts.last()) {
                            let p0 = cad.world_to_screen(first, canvas_rect);
                            let p1 = cad.world_to_screen(last, canvas_rect);
                            let r_col = Color32::from_rgba_unmultiplied(220, 38, 38, 130);
                            canvas_painter.line_segment([c_pos, p0], Stroke::new(1.1, r_col));
                            canvas_painter.line_segment([c_pos, p1], Stroke::new(1.1, r_col));
                        }
                        canvas_painter.circle_filled(c_pos, 4.5, crit_col);
                        canvas_painter.text(
                            Pos2::new(c_pos.x + 8.0, c_pos.y - 8.0),
                            egui::Align2::LEFT_BOTTOM,
                            format!("FS = {:.3}", sr.fos),
                            egui::FontId::proportional(13.0),
                            crit_col,
                        );
                    }
                }
            }
        }
    }

    // Drawing notes / shapes (project notes on both workspaces, result notes in Interpret)
    for (index, annotation) in project.annotations.iter().enumerate() {
        let offset = cad
            .note_drag
            .filter(|drag| drag.item == DocItem::Note(index))
            .map(|drag| drag.delta)
            .unwrap_or(Point2::new(0.0, 0.0));
        draw_annotation(cad, &canvas_painter, canvas_rect, annotation, offset);
    }
    if is_interpret {
        for (index, annotation) in project.result_annotations.iter().enumerate() {
            let offset = cad
                .note_drag
                .filter(|drag| drag.item == DocItem::ResultNote(index))
                .map(|drag| drag.delta)
                .unwrap_or(Point2::new(0.0, 0.0));
            draw_annotation(cad, &canvas_painter, canvas_rect, annotation, offset);
        }
    }

    // Selected Document Viewer object (draw on top of the model and result overlays)
    draw_document_highlight(
        cad,
        project,
        geometry.as_ref(),
        &canvas_painter,
        canvas_rect,
    );

    // Active draft rubber-band preview
    if !cad.draft_pts.is_empty() {
        let mut pts: Vec<Pos2> = cad
            .draft_pts
            .iter()
            .map(|&p| cad.world_to_screen(p, canvas_rect))
            .collect();
        if let Some(hp) = cad.hover_world {
            pts.push(cad.world_to_screen(hp, canvas_rect));
        }
        canvas_painter.add(egui::Shape::line(
            pts.clone(),
            Stroke::new(2.0, Color32::from_rgb(0x25, 0x63, 0xeb)),
        ));
        for &p in &pts {
            canvas_painter.circle_filled(p, 3.0, Color32::from_rgb(0x25, 0x63, 0xeb));
        }
    }

    // Top & Left Engineering Rulers
    let top_ruler = Rect::from_min_max(
        Pos2::new(canvas_rect.min.x, full_rect.min.y),
        Pos2::new(full_rect.max.x, canvas_rect.min.y),
    );
    let left_ruler = Rect::from_min_max(
        Pos2::new(full_rect.min.x, canvas_rect.min.y),
        Pos2::new(canvas_rect.min.x, full_rect.max.y),
    );
    let corner_rect = Rect::from_min_max(full_rect.min, canvas_rect.min);

    painter.rect_filled(top_ruler, 0.0, ruler_bg);
    painter.rect_filled(left_ruler, 0.0, ruler_bg);
    painter.rect_filled(corner_rect, 0.0, ruler_bg);

    let mut gx = x_start;
    while gx <= w_br.x + step {
        let sx = cad.world_to_screen(Point2::new(gx, 0.0), canvas_rect).x;
        if sx >= canvas_rect.min.x && sx <= canvas_rect.max.x {
            painter.line_segment(
                [
                    Pos2::new(sx, top_ruler.max.y - 5.0),
                    Pos2::new(sx, top_ruler.max.y),
                ],
                Stroke::new(1.0, ruler_fg),
            );
            painter.text(
                Pos2::new(sx + 2.0, top_ruler.min.y + 3.0),
                egui::Align2::LEFT_TOP,
                format!("{gx:.0}"),
                egui::FontId::proportional(10.0),
                ruler_fg,
            );
        }
        gx += step;
    }

    let mut gy = y_start;
    while gy <= w_tl.y + step {
        let sy = cad.world_to_screen(Point2::new(0.0, gy), canvas_rect).y;
        if sy >= canvas_rect.min.y && sy <= canvas_rect.max.y {
            painter.line_segment(
                [
                    Pos2::new(left_ruler.max.x - 5.0, sy),
                    Pos2::new(left_ruler.max.x, sy),
                ],
                Stroke::new(1.0, ruler_fg),
            );
            painter.text(
                Pos2::new(left_ruler.min.x + 2.0, sy - 6.0),
                egui::Align2::LEFT_TOP,
                format!("{gy:.0}"),
                egui::FontId::proportional(10.0),
                ruler_fg,
            );
        }
        gy += step;
    }

    painter.rect_stroke(
        canvas_rect,
        0.0,
        Stroke::new(1.0, grid_col),
        egui::StrokeKind::Inside,
    );

    action
}

fn note_annotation(tool: CadTool, pts: Vec<Point2>, text: &str) -> Annotation {
    let kind = match tool {
        CadTool::NoteLine => AnnotationKind::Line,
        CadTool::NoteArrow => AnnotationKind::Arrow,
        CadTool::NoteRect => AnnotationKind::Rect,
        CadTool::NoteEllipse => AnnotationKind::Ellipse,
        _ => AnnotationKind::Text,
    };
    Annotation {
        kind,
        pts,
        color: "#c0392b".to_string(),
        width: 1.5,
        fill: matches!(kind, AnnotationKind::Rect | AnnotationKind::Ellipse)
            .then(|| "#f6d65a".to_string()),
        text: if kind == AnnotationKind::Text {
            let text = text.trim();
            if text.is_empty() {
                "Note".to_string()
            } else {
                text.to_string()
            }
        } else {
            String::new()
        },
        size: 12,
        bold: false,
        box_bg: true,
        extra: Default::default(),
    }
}

fn annotation_for_item(project: &Project, item: DocItem) -> Option<&Annotation> {
    match item {
        DocItem::Note(index) => project.annotations.get(index),
        DocItem::ResultNote(index) => project.result_annotations.get(index),
        _ => None,
    }
}

fn annotation_hit(annotation: &Annotation, p: Point2, tol: f64) -> bool {
    match annotation.kind {
        AnnotationKind::Text => annotation
            .pts
            .first()
            .is_some_and(|point| point.distance_to(p) <= 2.0 * tol),
        AnnotationKind::Line | AnnotationKind::Arrow => annotation
            .pts
            .windows(2)
            .any(|w| point_segment_distance(p, w[0], w[1]).0 <= tol),
        AnnotationKind::Rect | AnnotationKind::Ellipse => {
            if annotation.pts.len() < 2 {
                return false;
            }
            let a = annotation.pts[0];
            let b = annotation.pts[1];
            let min_x = a.x.min(b.x) - tol;
            let max_x = a.x.max(b.x) + tol;
            let min_y = a.y.min(b.y) - tol;
            let max_y = a.y.max(b.y) + tol;
            p.x >= min_x && p.x <= max_x && p.y >= min_y && p.y <= max_y
        }
    }
}

fn hit_test_annotations(
    project: &Project,
    is_interpret: bool,
    p: Point2,
    tol: f64,
) -> Option<DocItem> {
    if is_interpret {
        for (i, annotation) in project.result_annotations.iter().enumerate().rev() {
            if annotation_hit(annotation, p, tol) {
                return Some(DocItem::ResultNote(i));
            }
        }
    }
    for (i, annotation) in project.annotations.iter().enumerate().rev() {
        if annotation_hit(annotation, p, tol) {
            return Some(DocItem::Note(i));
        }
    }
    None
}

fn draw_annotation(
    cad: &CadState,
    painter: &egui::Painter,
    rect: Rect,
    annotation: &Annotation,
    offset: Point2,
) {
    let color = parse_hex_color(&annotation.color, 255);
    let stroke = Stroke::new(annotation.width.max(0.3) as f32, color);
    let fill = annotation
        .fill
        .as_deref()
        .map(|hex| parse_hex_color(hex, 70));
    let screen = |p: Point2| cad.world_to_screen(Point2::new(p.x + offset.x, p.y + offset.y), rect);
    match annotation.kind {
        AnnotationKind::Text => {
            let Some(&point) = annotation.pts.first() else {
                return;
            };
            let pos = screen(point);
            let size = (annotation.size as f32).clamp(6.0, 48.0);
            let font = egui::FontId::proportional(size);
            let galley = painter.layout_no_wrap(annotation.text.clone(), font, color);
            let origin = Pos2::new(pos.x, pos.y - galley.size().y);
            if annotation.box_bg {
                let box_rect = Rect::from_min_size(origin, galley.size()).expand(3.0);
                painter.rect_filled(
                    box_rect,
                    2.0,
                    fill.unwrap_or_else(|| Color32::from_rgba_unmultiplied(255, 255, 255, 200)),
                );
            }
            painter.galley(origin, galley, color);
        }
        AnnotationKind::Line | AnnotationKind::Arrow => {
            if annotation.pts.len() < 2 {
                return;
            }
            let a = screen(annotation.pts[0]);
            let b = screen(annotation.pts[1]);
            painter.line_segment([a, b], stroke);
            if annotation.kind == AnnotationKind::Arrow {
                let dir = b - a;
                let len = dir.length().max(1e-3);
                let ux = dir.x / len;
                let uy = dir.y / len;
                let head = 12.0_f32;
                let wing = 5.0_f32;
                painter.line_segment(
                    [
                        b,
                        Pos2::new(b.x - ux * head - uy * wing, b.y - uy * head + ux * wing),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        b,
                        Pos2::new(b.x - ux * head + uy * wing, b.y - uy * head - ux * wing),
                    ],
                    stroke,
                );
            }
        }
        AnnotationKind::Rect => {
            if annotation.pts.len() < 2 {
                return;
            }
            let a = screen(annotation.pts[0]);
            let b = screen(annotation.pts[1]);
            let box_rect = Rect::from_two_pos(a, b);
            if let Some(fill) = fill {
                painter.rect_filled(box_rect, 0.0, fill);
            }
            painter.rect_stroke(box_rect, 0.0, stroke, egui::StrokeKind::Inside);
        }
        AnnotationKind::Ellipse => {
            if annotation.pts.len() < 2 {
                return;
            }
            let a = screen(annotation.pts[0]);
            let b = screen(annotation.pts[1]);
            let center = a + (b - a) * 0.5;
            let radius = Vec2::new(
                ((b.x - a.x).abs() * 0.5).max(1.0),
                ((b.y - a.y).abs() * 0.5).max(1.0),
            );
            if let Some(fill) = fill {
                painter.add(egui::Shape::ellipse_filled(center, radius, fill));
            }
            painter.add(egui::Shape::ellipse_stroke(center, radius, stroke));
        }
    }
}

fn finalize_draft(cad: &mut CadState, _project: &Project) -> Option<CanvasAction> {
    let pts = std::mem::take(&mut cad.draft_pts);
    match cad.tool {
        CadTool::DrawExternal if pts.len() >= 3 => Some(CanvasAction::FinishExternal(pts)),
        CadTool::DrawMaterialBoundary if pts.len() >= 2 => {
            Some(CanvasAction::FinishMaterialBoundary(pts))
        }
        CadTool::DrawWaterTable if pts.len() >= 2 => Some(CanvasAction::FinishWaterTable(pts)),
        CadTool::DrawTensionCrack if pts.len() >= 2 => Some(CanvasAction::FinishTensionCrack(pts)),
        CadTool::DrawUserSurface if pts.len() >= 2 => Some(CanvasAction::FinishUserSurface(pts)),
        t if t.is_note_shape_tool() && pts.len() >= 2 => Some(CanvasAction::AddNote(
            note_annotation(t, pts, &cad.note_text),
        )),
        _ => None,
    }
}

fn highlight_polyline(
    cad: &CadState,
    painter: &egui::Painter,
    rect: Rect,
    pts: &[Point2],
    closed: bool,
    stroke: Stroke,
) {
    if pts.len() < 2 {
        return;
    }
    let mut screen: Vec<Pos2> = pts.iter().map(|&p| cad.world_to_screen(p, rect)).collect();
    if closed && screen.first() != screen.last() {
        screen.push(screen[0]);
    }
    painter.add(egui::Shape::line(screen, stroke));
}

fn highlight_point(cad: &CadState, painter: &egui::Painter, rect: Rect, p: Point2, color: Color32) {
    let pos = cad.world_to_screen(p, rect);
    painter.circle_filled(pos, 7.0, Color32::from_rgba_unmultiplied(245, 179, 0, 70));
    painter.circle_stroke(pos, 7.0, Stroke::new(2.5, color));
}

fn draw_document_highlight(
    cad: &CadState,
    project: &Project,
    geometry: Option<&SlopeGeometry>,
    painter: &egui::Painter,
    rect: Rect,
) {
    let Some(item) = cad.selected_item else {
        return;
    };
    let color = Color32::from_rgb(0xf5, 0xb3, 0x00);
    let glow = Color32::from_rgba_unmultiplied(245, 179, 0, 65);
    let line = Stroke::new(3.5, color);

    match item {
        DocItem::External => {
            highlight_polyline(cad, painter, rect, &project.external, true, line);
        }
        DocItem::Material(idx) => {
            let Some(material) = project.materials.get(idx) else {
                return;
            };
            if let Some(geom) = geometry {
                for region in geom.regions.iter().filter(|r| r.material == material.name) {
                    let (verts, tris) = triangulate_polygon(&region.polygon);
                    let screen: Vec<Pos2> = verts
                        .iter()
                        .map(|&p| cad.world_to_screen(p, rect))
                        .collect();
                    for tri in tris {
                        painter.add(egui::Shape::convex_polygon(
                            vec![screen[tri[0]], screen[tri[1]], screen[tri[2]]],
                            glow,
                            Stroke::NONE,
                        ));
                    }
                    for ring in std::iter::once(region.polygon.exterior())
                        .chain(region.polygon.interiors().iter())
                    {
                        let pts: Vec<Point2> =
                            ring.coords().map(|c| Point2::new(c.x, c.y)).collect();
                        highlight_polyline(cad, painter, rect, &pts, true, line);
                    }
                }
            }
        }
        DocItem::MaterialBoundary(idx) => {
            if let Some(pts) = project.material_boundaries.get(idx) {
                highlight_polyline(cad, painter, rect, pts, false, line);
            }
        }
        DocItem::WaterTable => {
            if let Some(pts) = &project.water_table {
                highlight_polyline(cad, painter, rect, pts, false, line);
            }
        }
        DocItem::TensionCrack => {
            if let Some(pts) = &project.tension_crack {
                highlight_polyline(cad, painter, rect, pts, false, line);
            }
        }
        DocItem::UserSurface => {
            if let Some(pts) = &project.surfaces.user_surface {
                highlight_polyline(cad, painter, rect, pts, false, line);
            }
        }
        DocItem::Load(idx) => {
            if let Some(load) = project.loads.get(idx) {
                match load {
                    Load::Distributed { points, .. } => {
                        highlight_polyline(cad, painter, rect, points, false, line);
                        highlight_point(
                            cad,
                            painter,
                            rect,
                            Point2::new(
                                0.5 * (points[0].x + points[1].x),
                                0.5 * (points[0].y + points[1].y),
                            ),
                            color,
                        );
                    }
                    Load::Line { point, .. } => {
                        highlight_point(cad, painter, rect, *point, color);
                    }
                }
            }
        }
        DocItem::Support(idx) => {
            if let Some(support) = project.supports.get(idx) {
                highlight_polyline(cad, painter, rect, &[support.a, support.b], false, line);
                highlight_point(cad, painter, rect, support.a, color);
                highlight_point(cad, painter, rect, support.b, color);
            }
        }
        DocItem::Facing(idx) => {
            if let Some(facing) = project.facings.get(idx) {
                let pts = facing.display_points();
                highlight_polyline(cad, painter, rect, &pts, false, line);
            }
        }
        DocItem::Note(idx) | DocItem::ResultNote(idx) => {
            let offset = cad
                .note_drag
                .filter(|drag| drag.item == item)
                .map(|drag| drag.delta)
                .unwrap_or(Point2::new(0.0, 0.0));
            let annotations = if matches!(item, DocItem::Note(_)) {
                &project.annotations
            } else {
                &project.result_annotations
            };
            if let Some(annotation) = annotations.get(idx) {
                if annotation.pts.len() == 1 {
                    let p = annotation.pts[0];
                    highlight_point(
                        cad,
                        painter,
                        rect,
                        Point2::new(p.x + offset.x, p.y + offset.y),
                        color,
                    );
                } else if annotation.pts.len() >= 2 {
                    let p0 = annotation.pts[0];
                    let p1 = annotation.pts[annotation.pts.len() - 1];
                    let a =
                        cad.world_to_screen(Point2::new(p0.x + offset.x, p0.y + offset.y), rect);
                    let b =
                        cad.world_to_screen(Point2::new(p1.x + offset.x, p1.y + offset.y), rect);
                    let bounds = Rect::from_two_pos(a, b).expand(6.0);
                    painter.rect_filled(bounds, 3.0, glow);
                    painter.rect_stroke(
                        bounds,
                        3.0,
                        Stroke::new(2.0, color),
                        egui::StrokeKind::Outside,
                    );
                }
            }
        }
    }
}

fn draw_simple_polygon(
    painter: &egui::Painter,
    pts: &[Point2],
    fill: Color32,
    cad: &CadState,
    rect: Rect,
) {
    if pts.len() < 3 {
        return;
    }
    let mut flat = Vec::with_capacity(pts.len() * 2);
    for p in pts {
        flat.push(p.x);
        flat.push(p.y);
    }
    if let Ok(indices) = earcutr::earcut(&flat, &[], 2) {
        let screen: Vec<Pos2> = pts.iter().map(|&p| cad.world_to_screen(p, rect)).collect();
        for tri in indices.as_chunks::<3>().0 {
            painter.add(egui::Shape::convex_polygon(
                vec![screen[tri[0]], screen[tri[1]], screen[tri[2]]],
                fill,
                Stroke::NONE,
            ));
        }
    }
}

fn draw_slip_surface_def(
    painter: &egui::Painter,
    def: &SlipSurfaceDef,
    x_exit: f64,
    x_entry: f64,
    stroke: Stroke,
    cad: &CadState,
    rect: Rect,
) {
    let pts: Vec<Point2> = match def {
        SlipSurfaceDef::Circular { xc, yc, r } => {
            if let Ok(c) = CircularSurface::new(*xc, *yc, *r) {
                let lo = x_exit.max(xc - r + 1e-6);
                let hi = x_entry.min(xc + r - 1e-6);
                if hi > lo {
                    c.points(lo, hi, 48)
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        }
        SlipSurfaceDef::Polyline { pts } => {
            if let Ok(pl) = PolylineSurface::new(pts.clone()) {
                pl.points(x_exit, x_entry, 48)
            } else {
                pts.clone()
            }
        }
        SlipSurfaceDef::Spline {
            x0,
            x1,
            degree,
            ctrl_y,
        } => {
            if let Ok(sp) = SplineSurface::new(*x0, *x1, ctrl_y.clone(), *degree) {
                sp.points(x_exit.max(*x0), x_entry.min(*x1), 48)
            } else {
                Vec::new()
            }
        }
    };
    if pts.len() >= 2 {
        let scr: Vec<Pos2> = pts.iter().map(|&p| cad.world_to_screen(p, rect)).collect();
        painter.add(egui::Shape::line(scr, stroke));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2d_core::empty_project;

    #[test]
    fn coord_input_parser_handles_absolute_relative_and_polar() {
        let abs = parse_coord_input("12.5, -3.25", None).unwrap();
        assert!((abs.x - 12.5).abs() < 1e-12);
        assert!((abs.y + 3.25).abs() < 1e-12);

        let rel = parse_coord_input("@5, -2", Some(Point2::new(10.0, 4.0))).unwrap();
        assert!((rel.x - 15.0).abs() < 1e-12);
        assert!((rel.y - 2.0).abs() < 1e-12);

        let pol = parse_coord_input("@10<90", Some(Point2::new(1.0, 2.0))).unwrap();
        assert!((pol.x - 1.0).abs() < 1e-9);
        assert!((pol.y - 12.0).abs() < 1e-9);
    }

    #[test]
    fn note_annotations_have_expected_kind_text_and_hit_areas() {
        let text = note_annotation(CadTool::NoteText, vec![Point2::new(5.0, 5.0)], "  ");
        assert_eq!(text.kind, AnnotationKind::Text);
        assert_eq!(text.text, "Note");

        let line = note_annotation(
            CadTool::NoteArrow,
            vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)],
            "ignored",
        );
        assert_eq!(line.kind, AnnotationKind::Arrow);
        assert!(line.text.is_empty());
        assert!(annotation_hit(&line, Point2::new(5.0, 0.05), 0.1));

        let rect = note_annotation(
            CadTool::NoteRect,
            vec![Point2::new(0.0, 0.0), Point2::new(4.0, 2.0)],
            "",
        );
        assert!(annotation_hit(&rect, Point2::new(2.0, 1.0), 0.1));
        assert!(!annotation_hit(&rect, Point2::new(8.0, 1.0), 0.1));

        let mut project = empty_project();
        project.annotations.push(rect);
        assert_eq!(
            hit_test_annotations(&project, false, Point2::new(2.0, 1.0), 0.1),
            Some(DocItem::Note(0))
        );
    }
}
