//! General Limit Equilibrium (`solve_gle`, `spencer`, `morgenstern_price`) and force-equilibrium
//! solvers (`janbu_simplified`, `janbu_corrected`, `corps1`, `corps2`, `lowe_karafiath`)
//! (`slipsurface.lem.gle`).

use ssiq_core::LemMethod;

use crate::runner::SolverOptions;
use crate::slicing::SliceSet;
use crate::LemResult;

pub const DEFAULT_E_MAX_RATIO: f64 = 50.0;

pub fn solve_method(method: LemMethod, _slices: &SliceSet, _solver_opts: &SolverOptions) -> LemResult {
    LemResult::failed(
        method,
        0,
        format!(
            "Phase 2 skeleton: {} solver pending implementation",
            method.display_name()
        ),
    )
}
