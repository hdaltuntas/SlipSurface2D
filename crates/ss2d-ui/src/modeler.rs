//! Modeler 2D CAD workspace layout:
//! Left tool rail, right model inspector dock, bottom coordinate input bar, and central CAD canvas.

use eframe::egui;
use ss2d_core::MaterialAssignment;
use ss2d_geometry::SlopeGeometry;

use crate::cad::{
    parse_coord_input, parse_hex_color, place_draft_point, show_cad_canvas, CadState, CadTool,
    CanvasAction, NO_SUPPORT_TYPE,
};
use crate::document::Document;
use crate::theme::ui_safe_text;

pub fn show_modeler(
    ui: &mut egui::Ui,
    doc: &mut Document,
    cad: &mut CadState,
    status_message: &mut String,
) {
    // Left CAD Tool Rail
    egui::Panel::left("modeler_tool_rail")
        .resizable(false)
        .exact_size(148.0)
        .show(ui, |ui| {
            ui.add_space(4.0);
            ui.strong("CAD Tools");
            ui.separator();

            let tools = [
                CadTool::Select,
                CadTool::Pan,
                CadTool::DrawExternal,
                CadTool::DrawMaterialBoundary,
                CadTool::DrawWaterTable,
                CadTool::DrawTensionCrack,
                CadTool::DrawUserSurface,
                CadTool::DrawSupport,
                CadTool::AssignMaterial,
                CadTool::Measure,
                CadTool::NoteText,
                CadTool::NoteLine,
                CadTool::NoteArrow,
                CadTool::NoteRect,
                CadTool::NoteEllipse,
            ];
            for t in tools {
                let selected = cad.tool == t;
                if ui
                    .add_sized([132.0, 24.0], egui::Button::selectable(selected, t.label()))
                    .clicked()
                {
                    cad.tool = t;
                    cad.draft_pts.clear();
                    *status_message = format!("Active tool: {}", t.label());
                }
            }

            if cad.tool == CadTool::DrawSupport {
                let types = &doc.project.support_types;
                if types.is_empty() {
                    ui.small(NO_SUPPORT_TYPE);
                } else {
                    cad.active_support_type_idx = cad.active_support_type_idx.min(types.len() - 1);
                    egui::ComboBox::from_id_salt("active_support_type_cb")
                        .width(124.0)
                        .selected_text(types[cad.active_support_type_idx].name.as_str())
                        .show_ui(ui, |ui| {
                            for (idx, t) in types.iter().enumerate() {
                                ui.selectable_value(
                                    &mut cad.active_support_type_idx,
                                    idx,
                                    t.name.as_str(),
                                );
                            }
                        });
                }
            }

            ui.separator();
            if ui
                .add_sized([132.0, 24.0], egui::Button::new("Zoom Extents"))
                .clicked()
            {
                cad.fit_requested = true;
            }
            if !cad.draft_pts.is_empty() {
                ui.add_space(4.0);
                ui.label(format!("Draft vertices: {}", cad.draft_pts.len()));
                if ui
                    .add_sized([132.0, 22.0], egui::Button::new("Cancel Draft"))
                    .clicked()
                {
                    cad.draft_pts.clear();
                }
            }

            ui.separator();
            ui.strong("Notes");
            ui.add(
                egui::TextEdit::singleline(&mut cad.note_text)
                    .desired_width(132.0)
                    .hint_text("Note text"),
            );
            if cad.tool.is_note_tool() {
                ui.small(format!("Click to place: {}", cad.tool.label()));
            }

            ui.separator();
            ui.strong("CAD Snaps");
            ui.checkbox(&mut cad.grid_enabled, "Grid");
            ui.checkbox(&mut cad.snap_enabled, "Grid Snap");
            if cad.snap_enabled {
                ui.horizontal(|ui| {
                    ui.label("Step:");
                    ui.add(
                        egui::DragValue::new(&mut cad.snap_step)
                            .speed(0.1)
                            .range(0.05..=50.0),
                    );
                });
            }
            ui.checkbox(&mut cad.ortho_enabled, "Ortho");
            ui.checkbox(&mut cad.osnap_enabled, "OSNAP");
        });

    // Right Model Inspector Dock
    egui::Panel::right("modeler_inspector")
        .resizable(true)
        .default_size(230.0)
        .show(ui, |ui| {
            ui.add_space(4.0);
            ui.strong("Model Inspector");
            ui.separator();

            ui.label(format!("External vertices: {}", doc.project.external.len()));
            ui.label(format!(
                "Material boundaries: {}",
                doc.project.material_boundaries.len()
            ));
            ui.label(format!(
                "Water table: {}",
                if doc.project.water_table.is_some() {
                    "Defined"
                } else {
                    "None"
                }
            ));
            ui.label(format!("Loads: {}", doc.project.loads.len()));
            ui.label(format!(
                "Supports: {} (+{} patterns)",
                doc.project.supports.len(),
                doc.project.support_patterns.len()
            ));

            ui.separator();
            ui.strong("Materials (click to assign)");
            for (idx, m) in doc.project.materials.iter().enumerate() {
                let col = parse_hex_color(&m.color, 255);
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 2.0, col);
                    let selected =
                        cad.tool == CadTool::AssignMaterial && cad.active_material_idx == idx;
                    if ui
                        .selectable_label(
                            selected,
                            format!("{} ({})", m.name, ui_safe_text(&m.parameter_text())),
                        )
                        .clicked()
                    {
                        cad.active_material_idx = idx;
                        cad.tool = CadTool::AssignMaterial;
                        *status_message =
                            format!("Click inside a soil region to assign '{}'", m.name);
                    }
                });
            }

            ui.separator();
            ui.strong("Validation");
            match doc.project.validate() {
                Ok(()) => {
                    ui.colored_label(
                        egui::Color32::from_rgb(0x15, 0x80, 0x3d),
                        "OK: Model valid & ready to compute",
                    );
                }
                Err(err) => {
                    ui.colored_label(
                        egui::Color32::from_rgb(0xb9, 0x1c, 0x1c),
                        format!("Warning: {err}"),
                    );
                }
            }
            let revision = doc.revision();
            if cad
                .geometry_warnings
                .as_ref()
                .is_none_or(|(r, _)| *r != revision)
            {
                let warnings = SlopeGeometry::from_project(&doc.project)
                    .map(|g| g.warnings)
                    .unwrap_or_default();
                cad.geometry_warnings = Some((revision, warnings));
            }
            for warning in cad.geometry_warnings.iter().flat_map(|(_, w)| w) {
                ui.colored_label(egui::Color32::from_rgb(0xb4, 0x53, 0x09), warning);
            }
        });

    // Bottom Coordinate Input Bar
    let mut typed_action = None;
    egui::Panel::bottom("modeler_coord_bar")
        .exact_size(28.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Coords (x,y | @dx,dy | @L<deg):");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut cad.coord_input)
                        .desired_width(180.0)
                        .hint_text("e.g. 20,10 or @10<45"),
                );
                // Enter is consumed so that the canvas does not also read it as "finish the
                // draft". With an empty box the key is left to the canvas.
                if resp.lost_focus()
                    && !cad.coord_input.trim().is_empty()
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
                {
                    let last = cad.draft_pts.last().copied();
                    if let Some(pt) = parse_coord_input(&cad.coord_input, last) {
                        if cad.tool.is_polyline_tool() {
                            *status_message = format!("Added point ({:.3}, {:.3})", pt.x, pt.y);
                            typed_action = place_draft_point(cad, &doc.project, pt);
                        }
                        cad.coord_input.clear();
                    } else {
                        *status_message =
                            "Invalid coordinate format. Use x,y or @dx,dy or @L<deg.".to_string();
                    }
                }
                ui.separator();
                if let Some(hp) = cad.hover_world {
                    ui.monospace(format!("x = {:8.3} m   y = {:8.3} m", hp.x, hp.y));
                }
            });
        });

    // Central 2D CAD Canvas
    egui::CentralPanel::default().show(ui, |ui| {
        let canvas_action = show_cad_canvas(ui, cad, &doc.project, None, None, false);
        for act in typed_action.take().into_iter().chain(canvas_action) {
            match act {
                CanvasAction::FinishExternal(pts) => {
                    doc.edit("Draw External Boundary", |p| p.external = pts);
                    cad.tool = CadTool::Select;
                    *status_message = "External boundary updated.".to_string();
                }
                CanvasAction::FinishMaterialBoundary(pts) => {
                    doc.edit("Add Material Boundary", |p| p.material_boundaries.push(pts));
                    *status_message = "Material boundary added.".to_string();
                }
                CanvasAction::FinishWaterTable(mut pts) => {
                    pts.sort_by(|a, b| a.x.total_cmp(&b.x));
                    doc.edit("Draw Water Table", |p| p.water_table = Some(pts));
                    *status_message = "Water table updated.".to_string();
                }
                CanvasAction::FinishTensionCrack(pts) => {
                    doc.edit("Draw Tension Crack", |p| p.tension_crack = Some(pts));
                    *status_message = "Tension crack updated.".to_string();
                }
                CanvasAction::FinishUserSurface(mut pts) => {
                    pts.sort_by(|a, b| a.x.total_cmp(&b.x));
                    doc.edit("Draw User Slip Surface", |p| {
                        p.surfaces.user_surface = Some(pts);
                        p.surfaces.user_circle = None;
                    });
                    *status_message = "User slip surface updated.".to_string();
                }
                CanvasAction::AddSupport(sp) => {
                    doc.edit("Add Support", |p| p.supports.push(sp));
                    *status_message = "Support element added.".to_string();
                }
                CanvasAction::AddNote(annotation) => {
                    let idx = doc.project.annotations.len();
                    doc.edit("Add Note", |p| p.annotations.push(annotation));
                    cad.selected_item = Some(crate::cad::DocItem::Note(idx));
                    cad.tool = CadTool::Select;
                    *status_message = "Drawing note added.".to_string();
                }
                CanvasAction::MoveNote {
                    result,
                    index,
                    delta,
                } => {
                    if result {
                        doc.edit("Move Result Note", |p| {
                            if let Some(annotation) = p.result_annotations.get_mut(index) {
                                for point in &mut annotation.pts {
                                    point.x += delta.x;
                                    point.y += delta.y;
                                }
                            }
                        });
                    } else {
                        doc.edit("Move Note", |p| {
                            if let Some(annotation) = p.annotations.get_mut(index) {
                                for point in &mut annotation.pts {
                                    point.x += delta.x;
                                    point.y += delta.y;
                                }
                            }
                        });
                    }
                    *status_message = "Drawing note moved.".to_string();
                }
                CanvasAction::AssignMaterial { point, material } => {
                    doc.edit("Assign Material", |p| {
                        p.assignments
                            .push(MaterialAssignment::new(point, material.clone()));
                    });
                    *status_message =
                        format!("Assigned '{material}' at ({:.2}, {:.2})", point.x, point.y);
                }
                CanvasAction::StatusMessage(msg) => {
                    *status_message = msg;
                }
            }
        }
    });
}
