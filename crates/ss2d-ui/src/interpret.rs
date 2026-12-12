//! Interpret post-processing workspace layout:
//! Left method results & display toggles, central interactive canvas, right slice inspector,
//! and bottom `egui_plot` slice stress/force distribution chart.

use eframe::egui;
use egui_plot::{Legend, Line, Plot, PlotPoints};
use ss2d_core::LemMethod;
use ss2d_optimizer::{method_notes, AnalysisResults};

use crate::cad::{show_cad_canvas, CadState};
use crate::document::Document;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SlicePlotKind {
    #[default]
    BaseStresses,
    IntersliceForces,
    SliceWeightAndPore,
}

pub fn show_interpret(
    ui: &mut egui::Ui,
    doc: &Document,
    cad: &mut CadState,
    results: Option<&AnalysisResults>,
    active_method: &mut Option<LemMethod>,
    plot_kind: &mut SlicePlotKind,
    open_info_viewer: &mut bool,
    open_report_export: &mut bool,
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
                                if sr.lem.interslice_e.len() == sr.slices.xr.len() {
                                    let pts_e: PlotPoints = sr
                                        .slices
                                        .xr
                                        .iter()
                                        .zip(sr.lem.interslice_e.iter())
                                        .map(|(&x, &y)| [x, y])
                                        .collect();
                                    plot_ui.line(Line::new("Normal E [kN/m]", pts_e));
                                }
                                if sr.lem.interslice_x.len() == sr.slices.xr.len() {
                                    let pts_x: PlotPoints = sr
                                        .slices
                                        .xr
                                        .iter()
                                        .zip(sr.lem.interslice_x.iter())
                                        .map(|(&x, &y)| [x, y])
                                        .collect();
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
        let _ = show_cad_canvas(ui, cad, &doc.project, Some(res), *active_method, true);
    });
}
