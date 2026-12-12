# SlipSurface2D 0.1.0

First release under the new name **SlipSurface2D** (formerly SlipSurfaceIQ LE), rewritten in
Rust. Version numbers start again at 0.1.0.

- Single native executable `slipsurface2d` (eframe / egui), no Python or Qt runtime needed.
- Console executable `slipsurface2d-cli` for batch analysis in terminals and scripts; it
  returns exit code 0 on success, 1 on a load, analysis or PDF error and 2 for invalid
  arguments. The desktop executable keeps `--batch`.
- Scripting uses sandboxed Rhai instead of Python; Python scripts must be rewritten.
- Project files (`.slp.json`) of SlipSurfaceIQ LE open unchanged.
- The desktop GUI does not yet have every feature of SlipSurfaceIQ LE 2026.7.1, among them
  the in-application update checker.
