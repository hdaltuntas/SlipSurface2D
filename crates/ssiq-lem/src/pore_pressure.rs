//! Groundwater pore pressure, per-material `Hu`, `Ru`, `B-bar` staged excess pore pressure,
//! and ponded-water active boundary loads (`slipsurface.lem.slicing`).

/// Ponded water active force & moment contributions for a single slice.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PondedSliceLoad {
    pub qx: f64,
    pub qy: f64,
    pub m0: f64,
    pub vertical_pressure: f64,
}
