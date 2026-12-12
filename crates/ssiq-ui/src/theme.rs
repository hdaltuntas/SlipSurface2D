//! Light and Dark desktop CAD themes matching `slipsurface.ui.preferences`.

use eframe::egui;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UiTheme {
    #[default]
    Light,
    Dark,
}

impl UiTheme {
    pub const fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub fn apply(self, ctx: &egui::Context) {
        let visuals = match self {
            Self::Light => {
                let mut v = egui::Visuals::light();
                v.panel_fill = egui::Color32::from_rgb(0xf4, 0xf6, 0xfa);
                v.window_fill = egui::Color32::WHITE;
                v
            }
            Self::Dark => {
                let mut v = egui::Visuals::dark();
                v.panel_fill = egui::Color32::from_rgb(0x14, 0x1e, 0x2d);
                v.window_fill = egui::Color32::from_rgb(0x1d, 0x2a, 0x3c);
                v
            }
        };
        ctx.set_visuals(visuals);
    }
}

/// Normalize Unicode engineering symbols that are missing from egui's bundled
/// `Ubuntu-Light` font so text renders cleanly without tofu or debug panics.
pub fn ui_safe_text(s: &str) -> String {
    s.replace('′', "'")
        .replace('−', "-")
        .replace('·', "*")
        .replace('…', "...")
}
