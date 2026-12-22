# SlipSurface2D 0.1.3

- **Switching a material back from an undrained model** turns *Use water table* on again. It
  stayed off, so the pore pressure was zero and the FS too high. Check the box on materials
  that were switched this way.
- Looking at a dialog no longer moves a value that is outside its input range into the range.
- Typed coordinates add points to the line being drawn; Enter discarded it before.
- A new model no longer keeps the previous project title in the PDF report dialog, and a
  running analysis of the previous model is cancelled.
- The *Interslice E & X* chart shows its lines, and candidate surfaces are drawn over their own
  extent instead of that of the critical surface.
- A user surface can be drawn from right to left.
- DXF export writes only the user surface in use, so that the file can be imported again.
- The text report lists the project settings, loads, supports, patterns and facings.

# SlipSurface2D 0.1.2

- **Corps of Engineers #1 / #2 and Lowe-Karafiath with a water table:** the interslice
  inclination now applies to the effective interslice force. It was applied to the total force,
  including the water thrust, which overestimated the FS of submerged slopes (about twice the
  correct value in a fully submerged example). FS values of these three methods change for every
  model with a water table above the slip surface; re-run such analyses.
- **Ordinary / Fellenius with water:** the FS of a submerged slope no longer depends on the
  water depth. FS values change for circles with ponded water, and for non-circular surfaces
  with any water table.
- The governing FS can be taken from one chosen method instead of the lowest of all methods
  (*Project Settings → Methods*); reports state how it was picked.
- Regions without a material assignment, which take the first material, are now reported in the
  Modeler, the text report and the PDF.
- DXF import shows its warnings and the size of the imported model, and can be undone.
- Supports can only be drawn once a support type exists; the type is selectable.
- Dragging a value or typing in a field is one undo step.
- An internal error in the analysis is reported instead of leaving the program computing.
- Documentation: ponded water already acts with its horizontal component. The README advised
  adding a surface-normal load for it, which counted the water twice; remove such loads.
- Renaming a material keeps its region assignments; deleting one removes them and says so.
- Batch analysis returns exit code 1 when no method gives a factor of safety.
- The default solver tolerance is 0.0001 (was 0.005), so it no longer affects the third
  decimal of the FS in circular searches. Non-circular searches can still vary by a few
  thousandths or more. Saved projects keep their own value (*Project Settings → Methods*).
- Slope limits apply to the ground end of the uncut surface, so a narrow crest range no longer
  rejects every surface that a tension crack cuts.
- The ends of material boundaries are joined to the external boundary over at most 0.2 m (was
  0.2 % of the model size, 1 m in a 500 m model). Models larger than 100 m that
  relied on a larger gap now show a warning; extend those boundaries.
- A note tells when the critical surface touches the model base.
- Opening the Water or Crack tab of the coordinate table no longer changes the project.
- `slipsurface2d` reports a project file that cannot be opened, and rejects `--pdf` without
  `--batch`.

# SlipSurface2D 0.1.1

- The console executable `slipsurface2d-cli` is now a separate, lightweight program that does
  not include the desktop GUI libraries; batch analysis lives in its own library crate.
- The light / dark theme choice is remembered between sessions; F11 toggles full screen.
- Notes and shapes on the drawing can be created, selected, moved and deleted, and text notes
  edited.
- Release packaging scripts (`release/build.ps1`, `release/build.sh`) build both executables
  and write SHA-256 checksums.
- Smaller build: unused dependencies removed.

# SlipSurface2D 0.1.0

First release of **SlipSurface2D**, a 2D limit equilibrium slope stability program.

- Native desktop executable `slipsurface2d` (eframe / egui) for Windows, Linux and macOS.
- Methods: Bishop, Fellenius, Janbu (simplified / corrected), Corps of Engineers,
  Lowe-Karafiath, Spencer and GLE / Morgenstern-Price.
- Critical circular and non-circular surface search with FS contour maps.
- Mohr-Coulomb, Hoek-Brown, SHANSEP, Barton-Bandis and other strength models; groundwater, distributed / line loads, supports and facings.
- DXF import / export, sandboxed Rhai scripting and PDF reports.
- Console executable `slipsurface2d-cli` for batch analysis in terminals and scripts; it
  returns exit code 0 on success, 1 on a load, analysis or PDF error and 2 for invalid
  arguments. The desktop executable also accepts `--batch`.
- Ten bundled ACADS verification examples.
- The desktop GUI is not yet complete; some Modeler / Interpret features are still missing.
