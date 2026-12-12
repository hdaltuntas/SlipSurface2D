//! Groundwater pore pressure, per-material `Hu`, `Ru`, `B-bar` staged excess pore pressure,
//! and ponded-water active boundary loads (`slipsurface.lem.slicing`).

use ssiq_core::GroundwaterMethod;
use ssiq_geometry::SlopeGeometry;
use ssiq_materials::EvaluatedMaterial;

/// Ponded water active force & moment contributions for a single slice.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PondedSliceLoad {
    pub qx: f64,
    pub qy: f64,
    pub m0: f64,
    pub vertical_pressure: f64,
}

/// Ponded water active force, moment, and vertical pressure arrays across all slices.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PondedSliceLoads {
    pub qx: Vec<f64>,
    pub qy: Vec<f64>,
    pub m0: Vec<f64>,
    pub vertical_pressure: Vec<f64>,
}

impl PondedSliceLoads {
    pub fn zeros(n: usize) -> Self {
        Self {
            qx: vec![0.0; n],
            qy: vec![0.0; n],
            m0: vec![0.0; n],
            vertical_pressure: vec![0.0; n],
        }
    }

    pub fn has_any(&self) -> bool {
        self.qx.iter().any(|&v| v != 0.0) || self.qy.iter().any(|&v| v != 0.0)
    }
}

/// Exact `x` coordinates where the piecewise-linear water table crosses the ground surface
/// (`slipsurface.lem.slicing._shoreline_crossings`).
pub fn shoreline_crossings(geom: &SlopeGeometry) -> Vec<f64> {
    let Some(wt) = &geom.water_table else {
        return Vec::new();
    };
    let mut vx: Vec<f64> = geom
        .surface
        .iter()
        .chain(wt.iter())
        .map(|p| p.x)
        .collect();
    vx.sort_by(|a, b| a.total_cmp(b));
    vx.dedup();
    if vx.len() < 2 {
        return Vec::new();
    }
    let d: Vec<f64> = vx
        .iter()
        .map(|&x| geom.water_y(x).unwrap_or(0.0) - geom.ground_y(x))
        .collect();
    let mut crossings = Vec::new();
    for i in 0..vx.len() - 1 {
        if d[i] * d[i + 1] < 0.0 {
            let x_cross = vx[i] - d[i] * (vx[i + 1] - vx[i]) / (d[i + 1] - d[i]);
            crossings.push(x_cross);
        }
    }
    crossings
}

/// Exact trapezoidal integration of ponded-water pressure normal to submerged ground segments
/// (`slipsurface.lem.slicing.make_slices`).
pub fn compute_ponded_water_loads(
    geom: &SlopeGeometry,
    xs: &[f64],
    xl: &[f64],
    b: &[f64],
    y_top_bound: &[f64],
    gamma_w: f64,
    use_water_table: bool,
) -> PondedSliceLoads {
    let n = b.len();
    let mut out = PondedSliceLoads::zeros(n);
    if !use_water_table || geom.water_table.is_none() {
        return out;
    }
    let hp_bound: Vec<f64> = xs
        .iter()
        .zip(y_top_bound.iter())
        .map(|(&x, &yt)| (geom.water_y(x).unwrap_or(yt) - yt).max(0.0))
        .collect();
    for i in 0..n {
        let hl = hp_bound[i];
        let hr = hp_bound[i + 1];
        let h_sum = hl + hr;
        if h_sum > 0.0 {
            let h_avg = 0.5 * h_sum;
            let yl = y_top_bound[i];
            let yr = y_top_bound[i + 1];
            let pv = gamma_w * h_avg;
            let qy = -pv * b[i];
            let qx = pv * (yr - yl);
            let tc = (hl + 2.0 * hr) / (3.0 * h_sum);
            let xp = xl[i] + tc * b[i];
            let yp = yl + tc * (yr - yl);
            let m0 = xp * qy - yp * qx;
            out.vertical_pressure[i] = pv;
            out.qx[i] = qx;
            out.qy[i] = qy;
            out.m0[i] = m0;
        }
    }
    out
}

/// Compute base pore pressure `u` [kPa], B-bar excess pore pressure `u_excess` [kPa],
/// and effective vertical overburden stress `sigma_v_eff` [kPa] (prior to total-stress zeroing)
/// across all slices (`slipsurface.lem.slicing.make_slices`).
#[allow(clippy::too_many_arguments)]
pub fn compute_base_pore_pressures(
    mats: &[&EvaluatedMaterial],
    mat_idx: &[usize],
    b: &[f64],
    y_base: &[f64],
    w: &[f64],
    wt: Option<&[f64]>,
    fill_total: &[f64],
    fill_sub_h: &[f64],
    pond_v: &[f64],
    pore: GroundwaterMethod,
    gamma_w: f64,
    ru: f64,
) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let n = b.len();
    let mut u = vec![0.0; n];
    let mut u_excess = vec![0.0; n];
    let mut sigma_v_eff = vec![0.0; n];

    let any_loading = mats.iter().any(|m| m.spec.excess_load);
    let any_bbar_pos = mat_idx.iter().any(|&mi| mats[mi].spec.bbar > 0.0);

    for i in 0..n {
        let m = mats[mat_idx[i]];
        let hu = m.spec.hu;
        let uses = m.uses_water;
        let bbar = m.spec.bbar;
        let w_over_b = w[i] / b[i];

        match pore {
            GroundwaterMethod::WaterTable => {
                if let Some(wt_arr) = wt {
                    if uses {
                        u[i] = hu * gamma_w * (wt_arr[i] - y_base[i]).max(0.0);
                    }
                }
            }
            GroundwaterMethod::Ru => {
                u[i] = ru * w_over_b;
            }
            GroundwaterMethod::None => {
                u[i] = 0.0;
            }
        }

        if any_loading && any_bbar_pos {
            let delta = if wt.is_some() {
                let hu_eff = if uses { hu } else { 0.0 };
                (fill_total[i] - hu_eff * gamma_w * fill_sub_h[i]).max(0.0)
            } else {
                fill_total[i].max(0.0)
            };
            let ue = bbar * delta;
            u_excess[i] = ue;
            if pore == GroundwaterMethod::Ru {
                if bbar > 0.0 {
                    u[i] = ru * (w_over_b - fill_total[i]).max(0.0) + ue;
                }
            } else {
                u[i] += ue;
            }
        }

        let pond_v_eff = if pore == GroundwaterMethod::WaterTable && wt.is_some() && uses {
            hu * pond_v[i]
        } else {
            0.0
        };
        sigma_v_eff[i] = (w_over_b + pond_v_eff - u[i]).max(0.0);

        if m.total_stress {
            u[i] = 0.0;
        }
    }

    (u, u_excess, sigma_v_eff)
}
