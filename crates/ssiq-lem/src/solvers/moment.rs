//! Moment-equilibrium solvers (`ordinary`, `bishop_simplified`) and `check_admissibility`
//! (`slipsurface.lem.bishop`).

use ssiq_core::LemMethod;

use crate::slicing::SliceSet;
use crate::LemResult;

pub const DEFAULT_M_ALPHA_MIN: f64 = 0.2;

pub fn ordinary(_slices: &SliceSet, _tol: f64, _max_iter: usize) -> LemResult {
    LemResult::failed(
        LemMethod::Ordinary,
        0,
        "Phase 2 skeleton: ordinary solver pending implementation",
    )
}

pub fn bishop_simplified(
    _slices: &SliceSet,
    _tol: f64,
    _max_iter: usize,
    _m_alpha_min: f64,
) -> LemResult {
    LemResult::failed(
        LemMethod::Bishop,
        0,
        "Phase 2 skeleton: bishop_simplified solver pending implementation",
    )
}
