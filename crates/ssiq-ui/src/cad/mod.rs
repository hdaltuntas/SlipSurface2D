//! 2D CAD canvas world/screen viewport transform, rulers, adaptive grid, SNAP/GRID/ORTHO/OSNAP,
//! and typed coordinate input parser (`x,y`, `@dx,dy`, `@length<angle`) (`slipsurface.ui.cad`).

use ssiq_core::Point2;

/// Viewport world-to-screen transform and CAD snapping toggles.
#[derive(Debug, Clone)]
pub struct CadState {
    pub pan_world: Point2,
    pub pixels_per_meter: f64,
    pub snap_enabled: bool,
    pub grid_enabled: bool,
    pub ortho_enabled: bool,
    pub osnap_enabled: bool,
    pub coord_input: String,
}

impl Default for CadState {
    fn default() -> Self {
        Self {
            pan_world: Point2::new(30.0, 5.0),
            pixels_per_meter: 12.0,
            snap_enabled: false,
            grid_enabled: true,
            ortho_enabled: false,
            osnap_enabled: true,
            coord_input: String::new(),
        }
    }
}
