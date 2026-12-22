//! Interpret post-processing workspace layout:
//! Left method results & display toggles, central interactive canvas, right slice inspector,
//! and bottom `egui_plot` slice stress/force distribution chart.

use eframe::egui;
use egui_plot::{Legend, Line, Plot, PlotPoints};
use ss2d_core::{LemMethod, Load};
use ss2d_optimizer::{method_notes, AnalysisResults};

use crate::cad::{show_cad_canvas, CadState, CadTool, CanvasAction, DocItem};
use crate::document::Document;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SlicePlotKind {
    #[default]
    BaseStresses,
    IntersliceForces,
    SliceWeightAndPore,
}

#[allow(clippy::too_many_arguments)]
pub fn show_interpret(
    ui: &mut egui::Ui,
    doc: &mut Document,
    cad: &mut CadState,
    results: Option<&AnalysisResults>,
    active_method: &mut Option<LemMethod>,
    plot_kind: &mut SlicePlotKind,
    open_info_viewer: &mut bool,
    open_report_export: &mut bool,
    status_message: &mut String,
) {
    let Some(res) = results else {
        ui.vertical_centered(|ui| {
            ui.add_space(48.0);
            ui.heading("No Analysis Results Yet");
            ui.add_space(8.0);
            ui.label("Click 'Compute' in the toolbar to run Limit Equilibrium stability analysis.");
        });
        return;
    };

    // Ensure active_method points to a valid result
    if active_method
        .map(|m| !res.results.contains_key(&m))
        .unwrap_or(true)
    {
        *active_method = res
            .global_minimum()
            .map(|(m, _)| m)
            .or_else(|| res.results.keys().next().copied());
    }

    // Left Results & Display Controls Dock
    egui::Panel::left("interpret_methods_dock")
        .resizable(true)
        .default_size(250.0)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    ui.strong("Analysis Results");
                    ui.label(format!(
                        "Finished: {} ({:.2} s)",
                        res.finished_at, res.elapsed_secs
                    ));
                    ui.separator();

                    if let Some((gm, gr)) = res.global_minimum() {
                        let col = if gr.fos < 1.0 {
                            egui::Color32::from_rgb(0xdc, 0x26, 0x26)
                        } else if gr.fos < 1.3 {
                            egui::Color32::from_rgb(0xd9, 0x77, 0x06)
                        } else {
                            egui::Color32::from_rgb(0x15, 0x80, 0x3d)
                        };
                        ui.colored_label(
                            col,
                            format!("Governing: {}  FS = {:.3}", gm.display_name(), gr.fos),
                        );
                        ui.small(format!("({})", res.governing_basis()));
                        ui.separator();
                    }

                    ui.strong("Methods");
                    for (&m, sr) in &res.results {
                        let selected = *active_method == Some(m);
                        let label = if sr.lem.lam.is_finite() {
                            format!(
                                "{:<20} FS={:.3}  λ={:.2}",
                                m.display_name(),
                                sr.fos,
                                sr.lem.lam
                            )
                        } else {
                            format!("{:<20} FS={:.3}", m.display_name(), sr.fos)
                        };
                        if ui.selectable_label(selected, label).clicked() {
                            *active_method = Some(m);
                            cad.selected_slice = None;
                        }
                    }
                    for (&m, err) in &res.errors {
                        ui.colored_label(
                            egui::Color32::from_rgb(0xb9, 0x1c, 0x1c),
                            format!("{}: {err}", m.display_name()),
                        );
                    }

                    ui.separator();
                    egui::CollapsingHeader::new("Document Viewer")
                        .default_open(true)
                        .show(ui, |ui| {
                            show_document_viewer(ui, doc, cad);
                        });

                    ui.separator();
                    ui.strong("Notes");
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .selectable_label(cad.tool == CadTool::Select, "Select")
                            .clicked()
                        {
                            cad.tool = CadTool::Select;
                            cad.draft_pts.clear();
                        }
                        for tool in [
                            CadTool::NoteText,
                            CadTool::NoteLine,
                            CadTool::NoteArrow,
                            CadTool::NoteRect,
                            CadTool::NoteEllipse,
                        ] {
                            if ui
                                .selectable_label(cad.tool == tool, tool.label())
                                .clicked()
                            {
                                cad.tool = tool;
                                cad.draft_pts.clear();
                            }
                        }
                    });
                    ui.add(
                        egui::TextEdit::singleline(&mut cad.note_text)
                            .desired_width(220.0)
                            .hint_text("Text for text notes"),
                    );

                    ui.separator();
                    ui.strong("Display Overlays");
                    ui.checkbox(&mut cad.display.show_contour, "Slip-centre FS Contour");
                    ui.checkbox(&mut cad.display.show_slices, "Vertical Slices");
                    ui.checkbox(&mut cad.display.show_top_surfaces, "Top Candidate Surfaces");
                    ui.checkbox(&mut cad.display.show_center_lines, "Center & Radius Lines");
                    ui.checkbox(&mut cad.display.show_supports, "Supports");
                    if ui.button("Zoom Extents").clicked() {
                        cad.fit_requested = true;
                    }

                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Info Viewer").clicked() {
                            *open_info_viewer = true;
                        }
                        if ui.button("Export PDF").clicked() {
                            *open_report_export = true;
                        }
                    });

                    let notes = method_notes(res);
                    if !notes.is_empty() {
                        ui.separator();
                        ui.strong("Engineering Notes");
                        for n in notes {
                            ui.small(format!("• {n}"));
                        }
                    }
                });
        });

    // Right Slice Inspector Dock
    if let Some(m) = *active_method {
        if let Some(sr) = res.results.get(&m) {
            egui::Panel::right("interpret_slice_inspector")
                .resizable(true)
                .default_size(240.0)
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    ui.strong("Slice Inspector");
                    ui.small("Click any slice on the slope canvas to inspect.");
                    ui.separator();

                    let n_sl = sr.slices.b.len();
                    if let Some(idx) = cad.selected_slice.filter(|&i| i < n_sl) {
                        ui.strong(format!("Slice #{} of {n_sl}", idx + 1));
                        egui::Grid::new("slice_insp_grid")
                            .num_columns(2)
                            .show(ui, |ui| {
                                ui.label("x_mid [m]:");
                                ui.monospace(format!("{:.3}", sr.slices.xm[idx]));
                                ui.end_row();
                                ui.label("Width b [m]:");
                                ui.monospace(format!("{:.3}", sr.slices.b[idx]));
                                ui.end_row();
                                ui.label("Base angle α [°]:");
                                ui.monospace(format!("{:.2}", sr.slices.alpha[idx].to_degrees()));
                                ui.end_row();
                                ui.label("Weight W [kN/m]:");
                                ui.monospace(format!("{:.2}", sr.slices.w[idx]));
                                ui.end_row();
                                ui.label("Pore press. u [kPa]:");
                                ui.monospace(format!("{:.2}", sr.slices.u[idx]));
                                ui.end_row();
                                if let Some(&n_eff) = sr.lem.base_normal_eff.get(idx) {
                                    ui.label("Base N' [kN/m]:");
                                    ui.monospace(format!("{n_eff:.2}"));
                                    ui.end_row();
                                }
                                if let Some(&s_mob) = sr.lem.base_shear_mob.get(idx) {
                                    ui.label("Base S_mob [kN/m]:");
                                    ui.monospace(format!("{s_mob:.2}"));
                                    ui.end_row();
                                }
                                if let Some(&e_val) = sr.lem.interslice_e.get(idx) {
                                    ui.label("Interslice E [kN/m]:");
                                    ui.monospace(format!("{e_val:.2}"));
                                    ui.end_row();
                                }
                                if let Some(&x_val) = sr.lem.interslice_x.get(idx) {
                                    ui.label("Interslice X [kN/m]:");
                                    ui.monospace(format!("{x_val:.2}"));
                                    ui.end_row();
                                }
                            });
                    } else {
                        ui.label("No slice selected.");
                    }

                    ui.separator();
                    ui.strong("Equilibrium Summary");
                    ui.monospace(format!("Iterations : {}", sr.lem.iterations));
                    if sr.lem.m_alpha_min.is_finite() {
                        ui.monospace(format!("min m_α    : {:.3}", sr.lem.m_alpha_min));
                    }
                    if sr.lem.force_residual.is_finite() {
                        ui.monospace(format!("|ΔF|/ΣW    : {:.2e}", sr.lem.force_residual));
                    }
                    if sr.lem.moment_residual.is_finite() {
                        ui.monospace(format!("|ΔM|/(ΣWL) : {:.2e}", sr.lem.moment_residual));
                    }
                });

            // Bottom Slice Distribution Chart (`egui_plot`)
            egui::Panel::bottom("interpret_slice_plot")
                .resizable(true)
                .default_size(190.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong("Slice Distributions:");
                        ui.selectable_value(
                            plot_kind,
                            SlicePlotKind::BaseStresses,
                            "Base N' & S_mob",
                        );
                        ui.selectable_value(
                            plot_kind,
                            SlicePlotKind::IntersliceForces,
                            "Interslice E & X",
                        );
                        ui.selectable_value(
                            plot_kind,
                            SlicePlotKind::SliceWeightAndPore,
                            "Weight W & Pore u",
                        );
                    });
                    Plot::new("slice_dist_plot")
                        .legend(Legend::default())
                        .x_axis_label("x [m]")
                        .show(ui, |plot_ui| match plot_kind {
                            SlicePlotKind::BaseStresses => {
                                if sr.lem.base_normal_eff.len() == sr.slices.xm.len() {
                                    let pts_n: PlotPoints = sr
                                        .slices
                                        .xm
                                        .iter()
                                        .zip(sr.lem.base_normal_eff.iter())
                                        .map(|(&x, &y)| [x, y])
                                        .collect();
                                    plot_ui.line(Line::new("Base Normal N' [kN/m]", pts_n));
                                }
                                if sr.lem.base_shear_mob.len() == sr.slices.xm.len() {
                                    let pts_s: PlotPoints = sr
                                        .slices
                                        .xm
                                        .iter()
                                        .zip(sr.lem.base_shear_mob.iter())
                                        .map(|(&x, &y)| [x, y])
                                        .collect();
                                    plot_ui.line(Line::new("Mobilized Shear S [kN/m]", pts_s));
                                }
                            }
                            SlicePlotKind::IntersliceForces => {
                                let (xl, xr) = (&sr.slices.xl, &sr.slices.xr);
                                if let Some(e) = at_boundaries(xl, xr, &sr.lem.interslice_e) {
                                    let pts_e: PlotPoints = e.into_iter().collect();
                                    plot_ui.line(Line::new("Normal E [kN/m]", pts_e));
                                }
                                if let Some(x) = at_boundaries(xl, xr, &sr.lem.interslice_x) {
                                    let pts_x: PlotPoints = x.into_iter().collect();
                                    plot_ui.line(Line::new("Shear X [kN/m]", pts_x));
                                }
                            }
                            SlicePlotKind::SliceWeightAndPore => {
                                let pts_w: PlotPoints = sr
                                    .slices
                                    .xm
                                    .iter()
                                    .zip(sr.slices.w.iter())
                                    .map(|(&x, &y)| [x, y])
                                    .collect();
                                let pts_u: PlotPoints = sr
                                    .slices
                                    .xm
                                    .iter()
                                    .zip(sr.slices.u.iter())
                                    .map(|(&x, &y)| [x, y])
                                    .collect();
                                plot_ui.line(Line::new("Slice Weight W [kN/m]", pts_w));
                                plot_ui.line(Line::new("Pore Pressure u [kPa]", pts_u));
                            }
                        });
                });
        }
    }

    // Central Interpret Canvas
    egui::CentralPanel::default().show(ui, |ui| {
        if let Some(action) =
            show_cad_canvas(ui, cad, &doc.project, Some(res), *active_method, true)
        {
            match action {
                CanvasAction::AddNote(annotation) => {
                    let index = doc.project.result_annotations.len();
                    doc.edit("Add Result Note", |p| p.result_annotations.push(annotation));
                    cad.selected_item = Some(DocItem::ResultNote(index));
                    cad.tool = CadTool::Select;
                    *status_message = "Result note added.".to_string();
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
                    *status_message = "Note moved.".to_string();
                }
                CanvasAction::StatusMessage(msg) => *status_message = msg,
                _ => {}
            }
        }
    });
}

/// Plot points of values given at the slice boundaries: `n + 1` of them for `n` slices. `None`
/// for methods without interslice forces.
fn at_boundaries(xl: &[f64], xr: &[f64], values: &[f64]) -> Option<Vec<[f64; 2]>> {
    let first = *xl.first()?;
    if values.len() != xr.len() + 1 {
        return None;
    }
    Some(
        std::iter::once(first)
            .chain(xr.iter().copied())
            .zip(values)
            .map(|(x, &y)| [x, y])
            .collect(),
    )
}

fn doc_row(
    ui: &mut egui::Ui,
    cad: &mut CadState,
    item: DocItem,
    label: impl Into<egui::WidgetText>,
) {
    let selected = cad.selected_item == Some(item);
    if ui.selectable_label(selected, label).clicked() {
        cad.selected_item = Some(item);
        cad.selected_slice = None;
    }
}

fn show_document_viewer(ui: &mut egui::Ui, doc: &Document, cad: &mut CadState) {
    let project = &doc.project;

    ui.horizontal(|ui| {
        ui.small("Selected objects are highlighted in amber.");
        if cad.selected_item.is_some() && ui.small_button("Clear").clicked() {
            cad.selected_item = None;
        }
    });

    ui.label(egui::RichText::new("Boundaries").strong());
    doc_row(ui, cad, DocItem::External, "External boundary");
    for i in 0..project.material_boundaries.len() {
        doc_row(
            ui,
            cad,
            DocItem::MaterialBoundary(i),
            format!("Material boundary {}", i + 1),
        );
    }
    if project.water_table.is_some() {
        doc_row(ui, cad, DocItem::WaterTable, "Water table");
    }
    if project.tension_crack.is_some() {
        doc_row(ui, cad, DocItem::TensionCrack, "Tension crack");
    }
    if project.surfaces.user_surface.is_some() {
        doc_row(ui, cad, DocItem::UserSurface, "User slip surface");
    }

    if !project.materials.is_empty() {
        ui.separator();
        ui.label(egui::RichText::new("Materials").strong());
        for (i, material) in project.materials.iter().enumerate() {
            doc_row(
                ui,
                cad,
                DocItem::Material(i),
                format!("{}  [{}]", material.name, material.model.key()),
            );
        }
    }

    if !project.loads.is_empty() {
        ui.separator();
        ui.label(egui::RichText::new("Loads").strong());
        for (i, load) in project.loads.iter().enumerate() {
            let label = match load {
                Load::Distributed { points, q, .. } => format!(
                    "Distributed {}: x {:.1}..{:.1} m, q {:.1}/{:.1} kPa",
                    i + 1,
                    points[0].x,
                    points[1].x,
                    q[0],
                    q[1]
                ),
                Load::Line {
                    point, magnitude, ..
                } => format!(
                    "Line {}: ({:.1}, {:.1}) m, {:.1} kN/m",
                    i + 1,
                    point.x,
                    point.y,
                    magnitude
                ),
            };
            doc_row(ui, cad, DocItem::Load(i), label);
        }
    }

    if !project.supports.is_empty() {
        ui.separator();
        ui.label(egui::RichText::new("Supports").strong());
        for (i, support) in project.supports.iter().enumerate() {
            doc_row(
                ui,
                cad,
                DocItem::Support(i),
                format!(
                    "{} {}: ({:.1}, {:.1}) -> ({:.1}, {:.1})",
                    support.support_type,
                    i + 1,
                    support.a.x,
                    support.a.y,
                    support.b.x,
                    support.b.y
                ),
            );
        }
    }

    if !project.facings.is_empty() {
        ui.separator();
        ui.label(egui::RichText::new("Facings").strong());
        for (i, facing) in project.facings.iter().enumerate() {
            doc_row(
                ui,
                cad,
                DocItem::Facing(i),
                format!(
                    "{} {}: x {:.1}..{:.1} m",
                    facing.facing_type,
                    i + 1,
                    facing.x1,
                    facing.x2
                ),
            );
        }
    }

    if !project.annotations.is_empty() || !project.result_annotations.is_empty() {
        ui.separator();
        ui.label(egui::RichText::new("Notes").strong());
        for (i, annotation) in project.annotations.iter().enumerate() {
            doc_row(ui, cad, DocItem::Note(i), annotation_label(i, annotation));
        }
        for (i, annotation) in project.result_annotations.iter().enumerate() {
            doc_row(
                ui,
                cad,
                DocItem::ResultNote(i),
                format!("Result {}", annotation_label(i, annotation)),
            );
        }
    }
}

fn annotation_label(index: usize, annotation: &ss2d_core::Annotation) -> String {
    let text = annotation.text.trim();
    if text.is_empty() {
        format!("Note {} ({:?})", index + 1, annotation.kind)
    } else {
        format!("Note {}: {text}", index + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interslice_values_are_plotted_at_the_slice_boundaries() {
        let (xl, xr) = ([0.0, 1.0], [1.0, 3.0]);
        assert_eq!(
            at_boundaries(&xl, &xr, &[0.0, 5.0, 0.0]),
            Some(vec![[0.0, 0.0], [1.0, 5.0], [3.0, 0.0]])
        );
        assert_eq!(at_boundaries(&xl, &xr, &[]), None);
    }
}
