//! A4 portrait page dimensions, margins, and colour palette (`slipsurface.report.pdf`).

/// Points per millimetre (`72 / 25.4`).
pub const PT_PER_MM: f64 = 72.0 / 25.4;

pub const A4_WIDTH_PT: f64 = 210.0 * PT_PER_MM;
pub const A4_HEIGHT_PT: f64 = 297.0 * PT_PER_MM;

pub const MARGIN_LEFT_PT: f64 = 18.0 * PT_PER_MM;
pub const MARGIN_RIGHT_PT: f64 = 18.0 * PT_PER_MM;
pub const MARGIN_TOP_PT: f64 = 24.0 * PT_PER_MM;
pub const MARGIN_BOTTOM_PT: f64 = 20.0 * PT_PER_MM;

pub const COLOR_NAVY: &str = "#1f3a5f";
pub const COLOR_NAVY_DARK: &str = "#152a45";
pub const COLOR_ACCENT: &str = "#2a7ad0";
pub const COLOR_INK: &str = "#1c2430";
pub const COLOR_MUTED: &str = "#5b6675";
pub const COLOR_RULE: &str = "#c9d3de";
pub const COLOR_HEAD_BG: &str = "#e6ecf3";
pub const COLOR_ZEBRA: &str = "#f6f8fb";
pub const COLOR_OK: &str = "#1e8a3c";
pub const COLOR_WARN: &str = "#c47f00";
pub const COLOR_BAD: &str = "#c0392b";
