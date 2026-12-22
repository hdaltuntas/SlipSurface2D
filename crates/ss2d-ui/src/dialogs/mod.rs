//! Modal & non-modal engineering dialogs:
//! Project Settings, Materials, Surface Options, Loads & Supports, Coordinate Table,
//! Compute Progress, Information Viewer, Rhai Scripting Console, and PDF Report Export.

use std::ops::RangeInclusive;

use eframe::egui;
use ss2d_core::{
    FailureDirection, FixedCircle, ForceApplication, GroundwaterMethod, IntersliceFunction,
    LemMethod, Load, LoadOrientation, MaterialModel, MaterialSpec, NoncircularShape, Point2,
    SearchEffort, SupportKind, SupportType, SurfaceType, PALETTE,
};
use ss2d_exchange::scripting::{run_rhai_script, sample_rhai_scripts, ScriptMode};
use ss2d_materials::EvaluatedMaterial;
use ss2d_optimizer::{report_text, AnalysisResults, SearchStage};
use ss2d_report::{build_pdf, ReportFigures, ReportOptions};

use crate::document::Document;
use crate::theme::ui_safe_text;
use crate::worker::AnalysisWorker;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SettingsTab {
    #[default]
    General,
    Methods,
    Groundwater,
    Seismic,
    Advanced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CoordTarget {
    #[default]
    External,
    WaterTable,
    TensionCrack,
    UserSurface,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LoadsTab {
    #[default]
    ExternalLoads,
    SupportTypes,
    Supports,
}

pub struct DialogHub {
    pub project_settings_open: bool,
    pub materials_open: bool,
    pub surface_options_open: bool,
    pub loads_supports_open: bool,
    pub coord_table_open: bool,
    pub scripting_open: bool,
    pub info_viewer_open: bool,
    pub report_export_open: bool,

    settings_tab: SettingsTab,
    selected_material: usize,
    /// Name being typed that cannot be applied yet (empty or already used).
    material_name_draft: Option<(usize, String)>,
    loads_tab: LoadsTab,
    coord_target: CoordTarget,
    new_coord_x: f64,
    new_coord_y: f64,

    // New load inputs
    new_load_x1: f64,
    new_load_x2: f64,
    new_load_q1: f64,
    new_load_q2: f64,

    // Scripting console state
    pub script_source: String,
    pub script_log: String,

    // PDF Report export state
    pub report_opts: ReportOptions,
    pub report_status: String,
    /// Project title, author and company of the summary the report form last saw.
    report_summary: (String, String, String),
}

impl Default for DialogHub {
    fn default() -> Self {
        let default_script = sample_rhai_scripts()
            .first()
            .map(|(_, src)| (*src).to_string())
            .unwrap_or_default();
        Self {
            project_settings_open: false,
            materials_open: false,
            surface_options_open: false,
            loads_supports_open: false,
            coord_table_open: false,
            scripting_open: false,
            info_viewer_open: false,
            report_export_open: false,
            settings_tab: SettingsTab::General,
            selected_material: 0,
            material_name_draft: None,
            loads_tab: LoadsTab::ExternalLoads,
            coord_target: CoordTarget::External,
            new_coord_x: 0.0,
            new_coord_y: 0.0,
            new_load_x1: 40.0,
            new_load_x2: 55.0,
            new_load_q1: 20.0,
            new_load_q2: 20.0,
            script_source: default_script,
            script_log: String::new(),
            report_opts: ReportOptions::default(),
            report_status: String::new(),
            report_summary: Default::default(),
        }
    }
}

/// A drag field for a value stored in the project. `range` limits what the user can enter; a
/// stored value outside it (from a file or a script) is shown as it is, because looking at a
/// dialog must not edit the project.
fn project_value<'a, N: egui::emath::Numeric>(
    value: &'a mut N,
    range: RangeInclusive<N>,
) -> egui::DragValue<'a> {
    egui::DragValue::new(value)
        .range(range)
        .clamp_existing_to_range(false)
}

/// Total-stress models that never take pore pressure from the water table.
fn ignores_water(model: MaterialModel) -> bool {
    matches!(
        model,
        MaterialModel::Undrained | MaterialModel::UndrainedDepth
    )
}

/// Adjust the water setting of `material` after its strength model changed from `previous`.
fn follow_model_change(material: &mut MaterialSpec, previous: MaterialModel) {
    if ignores_water(material.model) {
        material.use_water = false;
    } else if ignores_water(previous) || material.model == MaterialModel::Shansep {
        // The checkbox is disabled for the models above, so their `false` was not chosen by the
        // user and must not leave the new model dry.
        material.use_water = true;
    }
}

/// A report field that is empty, or still holds what was filled in from the project summary,
/// follows the summary. Anything else the user typed or saved as their identity is kept.
fn follow_summary(field: &mut String, seen: &mut String, summary: &str) {
    if field.is_empty() || field == seen {
        summary.clone_into(field);
    }
    summary.clone_into(seen);
}

/// Build a viewport-constrained, centered, scrollable dialog window that never overflows the screen.
fn dialog_window<'a>(
    ctx: &egui::Context,
    title: &'a str,
    open: &'a mut bool,
    default_w: f32,
    default_h: f32,
) -> egui::Window<'a> {
    let screen = ctx.content_rect();
    let pad_x = 16.0;
    let pad_y = 32.0;
    let max_w = (screen.width() - 2.0 * pad_x).max(260.0);
    let max_h = (screen.height() - 2.0 * pad_y).max(200.0);
    let w = default_w.min(max_w);
    let h = default_h.min(max_h);
    let pos = egui::pos2(
        (screen.center().x - 0.5 * w).clamp(screen.min.x + pad_x, screen.max.x - w - pad_x),
        (screen.center().y - 0.5 * h).clamp(screen.min.y + pad_y, screen.max.y - h - pad_y),
    );
    egui::Window::new(title)
        .open(open)
        .constrain_to(screen)
        .default_pos(pos)
        .default_size([w, h])
        .max_width(max_w)
        .max_height(max_h)
        .resizable(true)
        .collapsible(false)
        .vscroll(true)
}

impl DialogHub {
    /// Drop report fields that belong to a replaced project. Author, checker and company name
    /// the user and stay.
    pub fn forget_project(&mut self) {
        self.report_opts.project.clear();
        self.report_status.clear();
    }

    pub fn show_all(
        &mut self,
        ctx: &egui::Context,
        doc: &mut Document,
        results: Option<&AnalysisResults>,
        worker: &AnalysisWorker,
        status_message: &mut String,
    ) {
        self.show_project_settings(ctx, doc);
        self.show_materials(ctx, doc, status_message);
        self.show_surface_options(ctx, doc);
        self.show_loads_supports(ctx, doc);
        self.show_coord_table(ctx, doc);
        self.show_info_viewer(ctx, results, status_message);
        self.show_scripting_console(ctx, doc, status_message);
        self.show_report_export(ctx, doc, results, status_message);
        self.show_compute_progress(ctx, worker);
    }

    fn show_project_settings(&mut self, ctx: &egui::Context, doc: &mut Document) {
        if !self.project_settings_open {
            return;
        }
        let mut open = self.project_settings_open;
        dialog_window(ctx, "Project Settings", &mut open, 500.0, 420.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.settings_tab, SettingsTab::General, "General");
                ui.selectable_value(&mut self.settings_tab, SettingsTab::Methods, "Methods");
                ui.selectable_value(
                    &mut self.settings_tab,
                    SettingsTab::Groundwater,
                    "Groundwater",
                );
                ui.selectable_value(&mut self.settings_tab, SettingsTab::Seismic, "Seismic");
                ui.selectable_value(&mut self.settings_tab, SettingsTab::Advanced, "Advanced");
            });
            ui.separator();

            let mut edited = doc.project.clone();
            match self.settings_tab {
                SettingsTab::General => {
                    egui::Grid::new("proj_general_grid")
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Project Title:");
                            ui.add(
                                egui::TextEdit::singleline(&mut edited.summary.title)
                                    .desired_width(220.0),
                            );
                            ui.end_row();
                            ui.label("Analysis:");
                            ui.add(
                                egui::TextEdit::singleline(&mut edited.summary.analysis)
                                    .desired_width(220.0),
                            );
                            ui.end_row();
                            ui.label("Author:");
                            ui.add(
                                egui::TextEdit::singleline(&mut edited.summary.author)
                                    .desired_width(220.0),
                            );
                            ui.end_row();
                            ui.label("Company:");
                            ui.add(
                                egui::TextEdit::singleline(&mut edited.summary.company)
                                    .desired_width(220.0),
                            );
                            ui.end_row();
                            ui.label("Failure Direction:");
                            egui::ComboBox::from_id_salt("fail_dir_cb")
                                .selected_text(format!("{:?}", edited.general.failure_direction))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut edited.general.failure_direction,
                                        FailureDirection::Auto,
                                        "Auto",
                                    );
                                    ui.selectable_value(
                                        &mut edited.general.failure_direction,
                                        FailureDirection::RightToLeft,
                                        "Right to Left",
                                    );
                                    ui.selectable_value(
                                        &mut edited.general.failure_direction,
                                        FailureDirection::LeftToRight,
                                        "Left to Right",
                                    );
                                });
                            ui.end_row();
                        });
                }
                SettingsTab::Methods => {
                    ui.label("Select Limit Equilibrium methods:");
                    let all_methods = [
                        LemMethod::Ordinary,
                        LemMethod::Bishop,
                        LemMethod::JanbuSimplified,
                        LemMethod::JanbuCorrected,
                        LemMethod::Spencer,
                        LemMethod::Gle,
                        LemMethod::Corps1,
                        LemMethod::Corps2,
                        LemMethod::LoweKarafiath,
                    ];
                    for m in all_methods {
                        let mut active = edited.methods.methods.contains(&m);
                        if ui.checkbox(&mut active, m.display_name()).changed() {
                            if active {
                                edited.methods.methods.push(m);
                            } else {
                                edited.methods.methods.retain(|&x| x != m);
                            }
                        }
                    }
                    if edited
                        .methods
                        .governing
                        .is_some_and(|g| !edited.methods.methods.contains(&g))
                    {
                        edited.methods.governing = None;
                    }
                    ui.horizontal(|ui| {
                        const LOWEST: &str = "Lowest of all methods";
                        ui.label("Governing FS:");
                        egui::ComboBox::from_id_salt("governing_method_cb")
                            .selected_text(
                                edited
                                    .methods
                                    .governing
                                    .map_or(LOWEST, |m| m.display_name()),
                            )
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut edited.methods.governing, None, LOWEST);
                                for m in edited.methods.methods.clone() {
                                    ui.selectable_value(
                                        &mut edited.methods.governing,
                                        Some(m),
                                        m.display_name(),
                                    );
                                }
                            });
                    });
                    ui.separator();
                    egui::Grid::new("methods_num_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("Number of slices:");
                            ui.add(project_value(&mut edited.methods.n_slices, 5..=200));
                            ui.end_row();
                            ui.label("Tolerance:");
                            ui.add(
                                project_value(&mut edited.methods.tolerance, 1e-6..=0.05)
                                    .speed(0.0001)
                                    .min_decimals(4)
                                    .max_decimals(6),
                            );
                            ui.end_row();
                            ui.label("Max iterations:");
                            ui.add(project_value(&mut edited.methods.max_iter, 10..=500));
                            ui.end_row();
                            ui.label("Interslice function (GLE):");
                            egui::ComboBox::from_id_salt("interslice_cb")
                                .selected_text(format!("{:?}", edited.methods.interslice))
                                .show_ui(ui, |ui| {
                                    for f in IntersliceFunction::ALL {
                                        ui.selectable_value(
                                            &mut edited.methods.interslice,
                                            f,
                                            format!("{f:?}"),
                                        );
                                    }
                                });
                            ui.end_row();
                        });
                }
                SettingsTab::Groundwater => {
                    egui::Grid::new("gw_grid").num_columns(2).show(ui, |ui| {
                        ui.label("Groundwater method:");
                        egui::ComboBox::from_id_salt("gw_method_cb")
                            .selected_text(format!("{:?}", edited.groundwater.method))
                            .show_ui(ui, |ui| {
                                for gm in [
                                    GroundwaterMethod::None,
                                    GroundwaterMethod::WaterTable,
                                    GroundwaterMethod::Ru,
                                ] {
                                    ui.selectable_value(
                                        &mut edited.groundwater.method,
                                        gm,
                                        format!("{gm:?}"),
                                    );
                                }
                            });
                        ui.end_row();
                        ui.label("Water unit weight γw [kN/m³]:");
                        ui.add(
                            project_value(&mut edited.groundwater.gamma_w, 0.1..=20.0).speed(0.05),
                        );
                        ui.end_row();
                        ui.label("Global Ru:");
                        ui.add(project_value(&mut edited.groundwater.ru, 0.0..=1.0).speed(0.01));
                        ui.end_row();
                        ui.label("Tension crack water fill (0–1):");
                        ui.add(
                            project_value(&mut edited.groundwater.crack_water, 0.0..=1.0)
                                .speed(0.05),
                        );
                        ui.end_row();
                    });
                }
                SettingsTab::Seismic => {
                    egui::Grid::new("seis_grid").num_columns(2).show(ui, |ui| {
                        ui.label("Horizontal coefficient kh:");
                        ui.add(project_value(&mut edited.seismic.kh, 0.0..=1.0).speed(0.01));
                        ui.end_row();
                        ui.label("Vertical coefficient kv (+ upward):");
                        ui.add(project_value(&mut edited.seismic.kv, -1.0..=1.0).speed(0.01));
                        ui.end_row();
                        ui.label("Check both ±kv directions:");
                        ui.checkbox(&mut edited.seismic.both_vertical, "Solve ±kv and govern");
                        ui.end_row();
                    });
                }
                SettingsTab::Advanced => {
                    egui::Grid::new("adv_grid").num_columns(2).show(ui, |ui| {
                        ui.label("Check admissibility (mα, base tension):");
                        ui.checkbox(&mut edited.advanced.check_admissibility, "Enabled");
                        ui.end_row();
                        ui.label("Minimum mα:");
                        ui.add(
                            project_value(&mut edited.advanced.m_alpha_min, 0.05..=0.5).speed(0.01),
                        );
                        ui.end_row();
                        ui.label("Minimum slip depth [m]:");
                        ui.add(
                            project_value(&mut edited.advanced.min_depth, 0.0..=50.0).speed(0.1),
                        );
                        ui.end_row();
                    });
                }
            }

            if edited != doc.project {
                doc.edit("Edit Project Settings", |p| *p = edited);
            }
        });
        self.project_settings_open = open;
    }

    fn show_materials(
        &mut self,
        ctx: &egui::Context,
        doc: &mut Document,
        status_message: &mut String,
    ) {
        if !self.materials_open {
            return;
        }
        let mut open = self.materials_open;
        dialog_window(ctx, "Define Materials", &mut open, 640.0, 480.0).show(ctx, |ui| {
            let mut edited = doc.project.clone();
            if edited.materials.is_empty() {
                edited.materials.push(MaterialSpec::mohr_coulomb(
                    "Soil 1", 19.0, 20.0, false, 10.0, 25.0, PALETTE[0],
                ));
            }
            if self.selected_material >= edited.materials.len() {
                self.selected_material = edited.materials.len() - 1;
            }
            let mut rename_to = None;

            ui.horizontal_top(|ui| {
                // Left material list
                ui.vertical(|ui| {
                    ui.set_min_width(135.0);
                    ui.set_max_width(145.0);
                    egui::ScrollArea::vertical()
                        .id_salt("mat_list_scroll")
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for (idx, m) in edited.materials.iter().enumerate() {
                                let selected = idx == self.selected_material;
                                if ui.selectable_label(selected, &m.name).clicked() {
                                    self.selected_material = idx;
                                }
                            }
                        });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("+ Add").clicked() {
                            // After a deletion, the next number can already be in use
                            let mut n = edited.materials.len() + 1;
                            while edited
                                .materials
                                .iter()
                                .any(|m| m.name == format!("Soil {n}"))
                            {
                                n += 1;
                            }
                            let col = PALETTE[(n - 1) % PALETTE.len()];
                            edited.materials.push(MaterialSpec::mohr_coulomb(
                                format!("Soil {n}"),
                                19.0,
                                20.0,
                                false,
                                5.0,
                                28.0,
                                col,
                            ));
                            self.selected_material = edited.materials.len() - 1;
                        }
                        if edited.materials.len() > 1 && ui.button("Delete").clicked() {
                            let name = edited.materials[self.selected_material].name.clone();
                            let removed = edited.remove_material(self.selected_material);
                            self.material_name_draft = None;
                            *status_message = if removed > 0 {
                                format!(
                                    "Deleted '{name}' and {removed} region assignment(s). \
                                     Unassigned regions now use '{}'; check the model.",
                                    edited.materials[0].name
                                )
                            } else {
                                format!("Deleted material '{name}'.")
                            };
                            if self.selected_material >= edited.materials.len() {
                                self.selected_material = edited.materials.len() - 1;
                            }
                        }
                    });
                });

                ui.separator();

                // Right material property editor
                if let Some(mat) = edited.materials.get_mut(self.selected_material) {
                    let mat_idx = self.selected_material;
                    let prev_model = mat.model;
                    ui.vertical(|ui| {
                        egui::Grid::new(("mat_general_grid", mat_idx))
                            .num_columns(2)
                            .spacing([10.0, 6.0])
                            .show(ui, |ui| {
                                ui.label("Name:");
                                let mut name = match self.material_name_draft.take() {
                                    Some((idx, draft)) if idx == mat_idx => draft,
                                    _ => mat.name.clone(),
                                };
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut name).desired_width(210.0),
                                );
                                if name != mat.name {
                                    rename_to = Some((name, !resp.lost_focus()));
                                }
                                ui.end_row();

                                ui.label("Strength model:");
                                egui::ComboBox::from_id_salt(("mat_model_cb", mat_idx))
                                    .width(210.0)
                                    .selected_text(mat.model.display_name())
                                    .show_ui(ui, |ui| {
                                        for mdl in MaterialModel::ALL {
                                            ui.selectable_value(
                                                &mut mat.model,
                                                mdl,
                                                mdl.display_name(),
                                            );
                                        }
                                    });
                                ui.end_row();

                                if mat.model != prev_model {
                                    follow_model_change(mat, prev_model);
                                }

                                ui.label("Unit weight γ [kN/m³]:");
                                ui.add(project_value(&mut mat.gamma, 1.0..=35.0).speed(0.1));
                                ui.end_row();

                                ui.label("Use saturated γsat:");
                                ui.checkbox(&mut mat.use_sat, "");
                                ui.end_row();

                                if mat.use_sat {
                                    ui.label("Saturated γsat [kN/m³]:");
                                    ui.add(
                                        project_value(&mut mat.gamma_sat, 1.0..=35.0).speed(0.1),
                                    );
                                    ui.end_row();
                                }
                            });

                        ui.add_space(4.0);
                        ui.separator();
                        ui.strong(format!(
                            "Strength Parameters — {}",
                            mat.model.display_name()
                        ));
                        ui.small(ui_safe_text(mat.model.formula()));
                        ui.add_space(2.0);

                        egui::Grid::new(("mat_strength_grid", mat_idx, mat.model.key()))
                            .num_columns(2)
                            .spacing([10.0, 6.0])
                            .show(ui, |ui| {
                                for row in mat.model.parameter_rows() {
                                    if let Some(val) = mat.param_mut(row.attr) {
                                        let speed = if row.max <= 2.0 {
                                            0.005
                                        } else if row.max <= 20.0 {
                                            0.05
                                        } else if row.max <= 200.0 {
                                            0.2
                                        } else if row.max >= 1e8 {
                                            50.0
                                        } else {
                                            0.5
                                        };
                                        ui.label(format!("{}:", ui_safe_text(row.label)));
                                        ui.add(
                                            project_value(val, row.min..=row.max)
                                                .speed(speed)
                                                .max_decimals(row.decimals as usize),
                                        );
                                        ui.end_row();
                                    }
                                }
                            });

                        if let Ok(eval) = EvaluatedMaterial::from_spec(mat.clone()) {
                            match mat.model {
                                MaterialModel::HoekBrown => {
                                    if let Some((mb, s, a)) = eval.hoek_brown_params() {
                                        ui.add_space(3.0);
                                        ui.small(format!(
                                            "Derived: mb = {mb:.4}   s = {s:.5}   a = {a:.4}"
                                        ));
                                    }
                                }
                                MaterialModel::BartonBandis => {
                                    if let Some((jrc_n, jcs_n)) = eval.barton_bandis_scaled() {
                                        ui.add_space(3.0);
                                        ui.small(format!(
                                            "Derived: JRCn = {jrc_n:.3}   JCSn = {jcs_n:.1} kPa"
                                        ));
                                    }
                                }
                                _ => {}
                            }
                        }

                        let note = mat.model.note();
                        if !note.is_empty() {
                            ui.add_space(4.0);
                            ui.small(ui_safe_text(note));
                        }

                        ui.add_space(4.0);
                        ui.separator();
                        ui.strong("Water & Display");
                        let uses_water_controls = !ignores_water(mat.model);
                        egui::Grid::new(("mat_water_grid", mat_idx))
                            .num_columns(2)
                            .spacing([10.0, 6.0])
                            .show(ui, |ui| {
                                ui.label("Use water table:");
                                ui.add_enabled(
                                    uses_water_controls,
                                    egui::Checkbox::without_text(&mut mat.use_water),
                                );
                                ui.end_row();

                                ui.label("Hu coefficient (0–2):");
                                ui.add_enabled(
                                    uses_water_controls && mat.use_water,
                                    project_value(&mut mat.hu, 0.0..=2.0).speed(0.05),
                                );
                                ui.end_row();

                                ui.label("Pore pressure B-bar:");
                                ui.add(project_value(&mut mat.bbar, 0.0..=1.0).speed(0.05));
                                ui.end_row();

                                ui.label("Excess pore pressure load:");
                                ui.checkbox(&mut mat.excess_load, "");
                                ui.end_row();

                                ui.label("Color hex:");
                                ui.add(
                                    egui::TextEdit::singleline(&mut mat.color).desired_width(110.0),
                                );
                                ui.end_row();
                            });

                        if let Err(err) = mat.validate() {
                            ui.add_space(4.0);
                            ui.colored_label(
                                egui::Color32::from_rgb(0xb9, 0x1c, 0x1c),
                                format!("Validation: {err}"),
                            );
                        }
                    });
                }
            });

            if let Some((name, still_typing)) = rename_to {
                if let Err(err) = edited.rename_material(self.selected_material, &name) {
                    ui.colored_label(egui::Color32::from_rgb(0xb9, 0x1c, 0x1c), err.to_string());
                    if still_typing {
                        self.material_name_draft = Some((self.selected_material, name));
                    }
                }
            }

            if edited != doc.project {
                doc.edit("Edit Materials", |p| *p = edited);
            }
        });
        self.materials_open = open;
    }

    fn show_surface_options(&mut self, ctx: &egui::Context, doc: &mut Document) {
        if !self.surface_options_open {
            return;
        }
        let mut open = self.surface_options_open;
        dialog_window(ctx, "Surface Options", &mut open, 420.0, 340.0).show(ctx, |ui| {
            let mut edited = doc.project.clone();
            let s = &mut edited.surfaces;

            egui::Grid::new("surf_opts_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Surface Type:");
                    egui::ComboBox::from_id_salt("surf_type_cb")
                        .selected_text(format!("{:?}", s.surface_type))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut s.surface_type,
                                SurfaceType::Circular,
                                "Circular",
                            );
                            ui.selectable_value(
                                &mut s.surface_type,
                                SurfaceType::Noncircular,
                                "Non-circular",
                            );
                            ui.selectable_value(
                                &mut s.surface_type,
                                SurfaceType::User,
                                "User Defined",
                            );
                        });
                    ui.end_row();

                    if s.surface_type == SurfaceType::Noncircular {
                        ui.label("Non-circular Shape:");
                        egui::ComboBox::from_id_salt("nc_shape_cb")
                            .selected_text(format!("{:?}", s.noncircular_shape))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut s.noncircular_shape,
                                    NoncircularShape::Polyline,
                                    "Polyline (Slide2-style)",
                                );
                                ui.selectable_value(
                                    &mut s.noncircular_shape,
                                    NoncircularShape::Spline,
                                    "Clamped Cubic B-Spline",
                                );
                            });
                        ui.end_row();

                        ui.label("Interior control points:");
                        ui.add(project_value(&mut s.n_ctrl, 2..=12));
                        ui.end_row();

                        ui.label("Convex surfaces only:");
                        ui.checkbox(&mut s.convex_only, "Enforce lower convex hull");
                        ui.end_row();
                    }

                    if s.surface_type != SurfaceType::User {
                        ui.label("Search Effort:");
                        egui::ComboBox::from_id_salt("effort_cb")
                            .selected_text(format!("{:?}", s.effort))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut s.effort, SearchEffort::Fast, "Fast");
                                ui.selectable_value(&mut s.effort, SearchEffort::Normal, "Normal");
                                ui.selectable_value(&mut s.effort, SearchEffort::Fine, "Fine");
                            });
                        ui.end_row();

                        ui.label("RNG Seed:");
                        ui.add(egui::DragValue::new(&mut s.seed));
                        ui.end_row();
                    } else {
                        let mut use_circle = s.user_circle.is_some();
                        ui.label("Specified Circle:");
                        if ui
                            .checkbox(&mut use_circle, "Use fixed circle (xc, yc, R)")
                            .changed()
                        {
                            s.user_circle = if use_circle {
                                Some(FixedCircle::new(28.0, 29.0, 25.0))
                            } else {
                                None
                            };
                        }
                        ui.end_row();
                        if let Some(ref mut fc) = s.user_circle {
                            ui.label("Center xc [m]:");
                            ui.add(egui::DragValue::new(&mut fc.xc).speed(0.5));
                            ui.end_row();
                            ui.label("Center yc [m]:");
                            ui.add(egui::DragValue::new(&mut fc.yc).speed(0.5));
                            ui.end_row();
                            ui.label("Radius R [m]:");
                            ui.add(project_value(&mut fc.r, 0.5..=1e5).speed(0.5));
                            ui.end_row();
                        }
                    }
                });

            if edited != doc.project {
                doc.edit("Edit Surface Options", |p| *p = edited);
            }
        });
        self.surface_options_open = open;
    }

    fn show_loads_supports(&mut self, ctx: &egui::Context, doc: &mut Document) {
        if !self.loads_supports_open {
            return;
        }
        let mut open = self.loads_supports_open;
        dialog_window(ctx, "Loads & Supports", &mut open, 500.0, 380.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.loads_tab, LoadsTab::ExternalLoads, "External Loads");
                    ui.selectable_value(&mut self.loads_tab, LoadsTab::SupportTypes, "Support Types");
                    ui.selectable_value(&mut self.loads_tab, LoadsTab::Supports, "Placed Supports");
                });
                ui.separator();

                let mut edited = doc.project.clone();
                match self.loads_tab {
                    LoadsTab::ExternalLoads => {
                        let mut remove_idx = None;
                        for (i, ld) in edited.loads.iter().enumerate() {
                            ui.horizontal(|ui| {
                                match ld {
                                    Load::Distributed { points, q, .. } => {
                                        ui.label(format!(
                                            "{}. Distributed: x=[{:.2}, {:.2}], q=[{:.1}, {:.1}] kPa",
                                            i + 1,
                                            points[0].x,
                                            points[1].x,
                                            q[0],
                                            q[1]
                                        ));
                                    }
                                    Load::Line {
                                        point,
                                        magnitude,
                                        angle,
                                        ..
                                    } => {
                                        ui.label(format!(
                                            "{}. Line: ({:.2}, {:.2}), P={:.1} kN/m @ {:.0}°",
                                            i + 1,
                                            point.x,
                                            point.y,
                                            magnitude,
                                            angle
                                        ));
                                    }
                                }
                                if ui.small_button("X").clicked() {
                                    remove_idx = Some(i);
                                }
                            });
                        }
                        if let Some(idx) = remove_idx {
                            edited.loads.remove(idx);
                        }
                        ui.separator();
                        ui.label("Add Distributed Load:");
                        ui.horizontal(|ui| {
                            ui.label("x1:");
                            ui.add(egui::DragValue::new(&mut self.new_load_x1).speed(0.5));
                            ui.label("x2:");
                            ui.add(egui::DragValue::new(&mut self.new_load_x2).speed(0.5));
                            ui.label("q1:");
                            ui.add(egui::DragValue::new(&mut self.new_load_q1).speed(1.0));
                            ui.label("q2:");
                            ui.add(egui::DragValue::new(&mut self.new_load_q2).speed(1.0));
                            if ui.button("Add").clicked() {
                                edited.loads.push(Load::distributed(
                                    Point2::new(self.new_load_x1, 0.0),
                                    Point2::new(self.new_load_x2, 0.0),
                                    self.new_load_q1,
                                    self.new_load_q2,
                                    LoadOrientation::Vertical,
                                ));
                            }
                        });
                    }
                    LoadsTab::SupportTypes => {
                        for st in &mut edited.support_types {
                            ui.collapsing(format!("{} ({:?})", st.name, st.kind), |ui| {
                                egui::Grid::new(format!("st_{}", st.name))
                                    .num_columns(2)
                                    .show(ui, |ui| {
                                        ui.label("Spacing [m]:");
                                        ui.add(project_value(&mut st.spacing, 0.1..=50.0).speed(0.1));
                                        ui.end_row();
                                        ui.label("Tensile capacity [kN]:");
                                        ui.add(project_value(&mut st.tensile, 0.0..=5000.0).speed(5.0));
                                        ui.end_row();
                                        ui.label("Bond strength [kN/m]:");
                                        ui.add(project_value(&mut st.bond_strength, 0.0..=2000.0).speed(2.0));
                                        ui.end_row();
                                        ui.label("Application:");
                                        egui::ComboBox::from_id_salt(format!("app_{}", st.name))
                                            .selected_text(format!("{:?}", st.application))
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut st.application,
                                                    ForceApplication::Active,
                                                    "Active",
                                                );
                                                ui.selectable_value(
                                                    &mut st.application,
                                                    ForceApplication::Passive,
                                                    "Passive",
                                                );
                                            });
                                        ui.end_row();
                                    });
                            });
                        }
                        if ui.button("+ Add Soil Nail Type").clicked() {
                            let n = edited.support_types.len() + 1;
                            edited.support_types.push(SupportType {
                                name: format!("Nail {n}"),
                                kind: SupportKind::SoilNail,
                                spacing: 2.0,
                                tensile: 200.0,
                                plate: 150.0,
                                bond_strength: 50.0,
                                ..SupportType::default()
                            });
                        }
                    }
                    LoadsTab::Supports => {
                        let mut remove_idx = None;
                        for (i, sp) in edited.supports.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(format!(
                                    "{}. {} : ({:.2}, {:.2}) -> ({:.2}, {:.2})",
                                    i + 1,
                                    sp.support_type,
                                    sp.a.x,
                                    sp.a.y,
                                    sp.b.x,
                                    sp.b.y
                                ));
                                if ui.small_button("X").clicked() {
                                    remove_idx = Some(i);
                                }
                            });
                        }
                        if let Some(idx) = remove_idx {
                            edited.supports.remove(idx);
                        }
                        ui.label("Tip: Use the 'Support' tool on the left rail to place bolts directly on the CAD canvas.");
                    }
                }

                if edited != doc.project {
                    doc.edit("Edit Loads & Supports", |p| *p = edited);
                }
            });
        self.loads_supports_open = open;
    }

    fn show_coord_table(&mut self, ctx: &egui::Context, doc: &mut Document) {
        if !self.coord_table_open {
            return;
        }
        let mut open = self.coord_table_open;
        dialog_window(ctx, "Coordinate Table", &mut open, 380.0, 380.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.coord_target, CoordTarget::External, "External");
                ui.selectable_value(&mut self.coord_target, CoordTarget::WaterTable, "Water");
                ui.selectable_value(&mut self.coord_target, CoordTarget::TensionCrack, "Crack");
                ui.selectable_value(&mut self.coord_target, CoordTarget::UserSurface, "User");
            });
            ui.separator();

            let target = self.coord_target;
            let before = match target {
                CoordTarget::External => doc.project.external.clone(),
                CoordTarget::WaterTable => doc.project.water_table.clone().unwrap_or_default(),
                CoordTarget::TensionCrack => doc.project.tension_crack.clone().unwrap_or_default(),
                CoordTarget::UserSurface => doc
                    .project
                    .surfaces
                    .user_surface
                    .clone()
                    .unwrap_or_default(),
            };
            let mut pts_vec = before.clone();

            let mut remove_idx = None;
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    egui::Grid::new("coord_tbl_grid")
                        .num_columns(4)
                        .show(ui, |ui| {
                            ui.strong("#");
                            ui.strong("x [m]");
                            ui.strong("y [m]");
                            ui.strong("");
                            ui.end_row();
                            for (i, p) in pts_vec.iter_mut().enumerate() {
                                ui.label(format!("{}", i + 1));
                                ui.add(egui::DragValue::new(&mut p.x).speed(0.1));
                                ui.add(egui::DragValue::new(&mut p.y).speed(0.1));
                                if ui.small_button("X").clicked() {
                                    remove_idx = Some(i);
                                }
                                ui.end_row();
                            }
                        });
                });
            if let Some(idx) = remove_idx {
                pts_vec.remove(idx);
            }

            ui.separator();
            ui.horizontal(|ui| {
                ui.label("x:");
                ui.add(egui::DragValue::new(&mut self.new_coord_x).speed(0.5));
                ui.label("y:");
                ui.add(egui::DragValue::new(&mut self.new_coord_y).speed(0.5));
                if ui.button("+ Add Point").clicked() {
                    pts_vec.push(Point2::new(self.new_coord_x, self.new_coord_y));
                }
            });

            if pts_vec != before {
                doc.edit("Edit Coordinates", |p| {
                    // An optional line without points is no line
                    let optional = |pts: Vec<Point2>| (!pts.is_empty()).then_some(pts);
                    match target {
                        CoordTarget::External => p.external = pts_vec,
                        CoordTarget::WaterTable => p.water_table = optional(pts_vec),
                        CoordTarget::TensionCrack => p.tension_crack = optional(pts_vec),
                        CoordTarget::UserSurface => p.surfaces.user_surface = optional(pts_vec),
                    }
                });
            }
        });
        self.coord_table_open = open;
    }

    fn show_info_viewer(
        &mut self,
        ctx: &egui::Context,
        results: Option<&AnalysisResults>,
        status_message: &mut String,
    ) {
        if !self.info_viewer_open {
            return;
        }
        let mut open = self.info_viewer_open;
        dialog_window(ctx, "Information Viewer", &mut open, 620.0, 440.0).show(ctx, |ui| {
            let text = match results {
                Some(res) => report_text(res),
                None => "No analysis results yet. Run Compute first.".to_string(),
            };
            ui.horizontal(|ui| {
                if ui.button("Copy Report to Clipboard").clicked() {
                    ui.ctx().copy_text(text.clone());
                    *status_message = "Copied Information Viewer report to clipboard.".to_string();
                }
            });
            ui.separator();
            egui::ScrollArea::both().show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut text.as_str())
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY),
                );
            });
        });
        self.info_viewer_open = open;
    }

    fn show_scripting_console(
        &mut self,
        ctx: &egui::Context,
        doc: &mut Document,
        status_message: &mut String,
    ) {
        if !self.scripting_open {
            return;
        }
        let mut open = self.scripting_open;
        dialog_window(ctx, "Rhai Scripting Console", &mut open, 600.0, 440.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("sample_script_cb")
                    .selected_text("Load Sample Script...")
                    .show_ui(ui, |ui| {
                        for (name, src) in sample_rhai_scripts() {
                            if ui.selectable_label(false, name).clicked() {
                                self.script_source = (*src).to_string();
                            }
                        }
                    });
                if ui.button("Inspect (Dry Run)").clicked() {
                    match run_rhai_script(&self.script_source, &doc.project, ScriptMode::Inspect) {
                        Ok(out) => {
                            self.script_log = format!("[Inspect OK]\n{}", out.printed);
                        }
                        Err(err) => {
                            self.script_log = format!("[Script Error] {err}");
                        }
                    }
                }
                if ui.button("Apply to Project").clicked() {
                    match run_rhai_script(&self.script_source, &doc.project, ScriptMode::Apply) {
                        Ok(out) => {
                            doc.edit("Run Rhai Script", |p| *p = out.project);
                            self.script_log = format!("[Applied OK]\n{}", out.printed);
                            *status_message = "Rhai script applied to project.".to_string();
                        }
                        Err(err) => {
                            self.script_log = format!("[Script Error] {err}");
                        }
                    }
                }
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("script_editor_scroll")
                .max_height(260.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.script_source)
                            .font(egui::TextStyle::Monospace)
                            .desired_rows(14)
                            .desired_width(f32::INFINITY),
                    );
                });
            ui.separator();
            ui.strong("Console Output:");
            egui::ScrollArea::vertical()
                .id_salt("script_output_scroll")
                .max_height(120.0)
                .show(ui, |ui| {
                    ui.monospace(&self.script_log);
                });
        });
        self.scripting_open = open;
    }

    fn show_report_export(
        &mut self,
        ctx: &egui::Context,
        doc: &Document,
        results: Option<&AnalysisResults>,
        status_message: &mut String,
    ) {
        if !self.report_export_open {
            return;
        }
        let mut open = self.report_export_open;
        dialog_window(
            ctx,
            "Export Engineering PDF Report",
            &mut open,
            440.0,
            340.0,
        )
        .show(ctx, |ui| {
            let summary = &doc.project.summary;
            let (project, author, company) = &mut self.report_summary;
            follow_summary(&mut self.report_opts.project, project, &summary.title);
            follow_summary(&mut self.report_opts.author, author, &summary.author);
            follow_summary(&mut self.report_opts.company, company, &summary.company);
            egui::Grid::new("pdf_export_grid")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("Report Title:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.report_opts.title)
                            .desired_width(220.0),
                    );
                    ui.end_row();
                    ui.label("Project:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.report_opts.project)
                            .desired_width(220.0),
                    );
                    ui.end_row();
                    ui.label("Author:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.report_opts.author)
                            .desired_width(220.0),
                    );
                    ui.end_row();
                    ui.label("Company:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.report_opts.company)
                            .desired_width(220.0),
                    );
                    ui.end_row();
                    ui.label("Checker:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.report_opts.checker)
                            .desired_width(220.0),
                    );
                    ui.end_row();
                });
            ui.separator();
            ui.checkbox(
                &mut self.report_opts.global_figure,
                "Include global cross-section figure",
            );
            ui.checkbox(
                &mut self.report_opts.method_figures,
                "Include per-method figures",
            );
            ui.checkbox(
                &mut self.report_opts.slice_table,
                "Include full slice data appendix",
            );
            ui.separator();

            let enabled = results.is_some();
            if ui
                .add_enabled(enabled, egui::Button::new("Save PDF Report..."))
                .clicked()
            {
                if let Some(res) = results {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("PDF Document", &["pdf"])
                        .set_file_name("SlipSurface2D_Report.pdf")
                        .save_file()
                    {
                        // Notes may have been added or edited after the analysis. The report
                        // figures must use the annotations currently in the document.
                        let mut report_results = res.clone();
                        report_results.project.annotations = doc.project.annotations.clone();
                        report_results.project.result_annotations =
                            doc.project.result_annotations.clone();
                        match build_pdf(
                            &report_results,
                            &path,
                            &self.report_opts,
                            &ReportFigures::default(),
                        ) {
                            Ok(pages) => {
                                let msg = format!(
                                    "Exported {pages}-page PDF report to {}",
                                    path.display()
                                );
                                self.report_status = msg.clone();
                                *status_message = msg;
                                crate::prefs::save_report_identity(
                                    &self.report_opts.author,
                                    &self.report_opts.checker,
                                    &self.report_opts.company,
                                );
                            }
                            Err(err) => {
                                self.report_status = format!("PDF export failed: {err}");
                            }
                        }
                    }
                }
            }
            if !enabled {
                ui.colored_label(
                    egui::Color32::from_rgb(0xb4, 0x53, 0x09),
                    "Run Compute before exporting a PDF report.",
                );
            }
            if !self.report_status.is_empty() {
                ui.label(&self.report_status);
            }
        });
        if !open {
            crate::prefs::save_report_identity(
                &self.report_opts.author,
                &self.report_opts.checker,
                &self.report_opts.company,
            );
        }
        self.report_export_open = open;
    }

    fn show_compute_progress(&self, ctx: &egui::Context, worker: &AnalysisWorker) {
        if !worker.is_running() {
            return;
        }
        egui::Window::new("Computing Slope Stability...")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                if let Some(st) = worker.latest_status() {
                    let stage_txt = match st.stage {
                        SearchStage::UserSurface => "User Surface",
                        SearchStage::Presearch => "Circular Pre-search",
                        SearchStage::Evolution => "Differential Evolution",
                        SearchStage::Polish => "Nelder-Mead Polish",
                        SearchStage::Vertices => "Vertex Optimization",
                        SearchStage::Refine => "Midpoint Refinement",
                        SearchStage::Final => "Final Equilibrium",
                    };
                    ui.strong(format!(
                        "Method {}/{}: {} — {stage_txt}",
                        st.method_index + 1,
                        st.n_methods.max(1),
                        st.method.display_name()
                    ));
                    let frac = if st.maxiter > 0 {
                        (st.generation as f32 / st.maxiter as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .text(format!("Gen {}/{}", st.generation, st.maxiter)),
                    );
                    ui.label(format!(
                        "Evaluated: {}  |  Valid: {}  |  Rejected: {}",
                        st.evaluated, st.valid, st.rejected
                    ));
                    if st.best_fos.is_finite() {
                        ui.label(format!("Best FS so far: {:.3}", st.best_fos));
                    }
                    if let Some(elapsed) = worker.elapsed_secs() {
                        ui.label(format!("Elapsed: {}", format_elapsed(elapsed)));
                        let method_frac = if st.maxiter > 0 {
                            (st.generation as f64 / st.maxiter as f64).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let overall = ((st.method_index as f64 + method_frac)
                            / st.n_methods.max(1) as f64)
                            .clamp(0.0, 1.0);
                        if overall > 0.02 && overall < 1.0 {
                            let remaining = elapsed * (1.0 - overall) / overall;
                            ui.label(format!(
                                "Estimated remaining: {}",
                                format_elapsed(remaining)
                            ));
                        }
                    }
                } else {
                    ui.label("Initializing geometry and materials...");
                    ui.spinner();
                }
                ui.add_space(8.0);
                if ui.button("Cancel Analysis").clicked() {
                    worker.cancel();
                }
            });
    }
}

fn format_elapsed(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    if seconds < 60.0 {
        format!("{seconds:.1} s")
    } else {
        let minutes = (seconds / 60.0).floor() as u64;
        let rest = seconds - minutes as f64 * 60.0;
        format!("{minutes}m {rest:04.1}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_an_undrained_model_turns_water_back_on() {
        let mut material =
            MaterialSpec::mohr_coulomb("Soil", 19.0, 20.0, false, 5.0, 30.0, PALETTE[0]);
        for undrained in [MaterialModel::Undrained, MaterialModel::UndrainedDepth] {
            material.model = undrained;
            follow_model_change(&mut material, MaterialModel::MohrCoulomb);
            assert!(!material.use_water);
            material.model = MaterialModel::MohrCoulomb;
            follow_model_change(&mut material, undrained);
            assert!(material.use_water);
        }

        // A dry drained material stays dry when it changes to another drained model
        material.use_water = false;
        material.model = MaterialModel::HoekBrown;
        follow_model_change(&mut material, MaterialModel::MohrCoulomb);
        assert!(!material.use_water);
    }

    #[test]
    fn report_fields_follow_the_summary_until_the_user_types_their_own() {
        let (mut field, mut seen) = (String::new(), String::new());
        follow_summary(&mut field, &mut seen, "Model A");
        follow_summary(&mut field, &mut seen, "Model B");
        assert_eq!(field, "Model B");
        field = "My title".to_string();
        follow_summary(&mut field, &mut seen, "Model C");
        assert_eq!(field, "My title");
    }
}
