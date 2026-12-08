//! All 9 Limit Equilibrium solvers:
//! - `moment`: Ordinary/Fellenius, Simplified Bishop, physical admissibility checks.
//! - `gle`: GLE/Morgenstern-Price (4 interslice functions), Spencer, Janbu Simplified & Corrected,
//!   Corps of Engineers #1 & #2, Lowe-Karafiath, and line-of-thrust computation.

pub mod gle;
pub mod moment;
