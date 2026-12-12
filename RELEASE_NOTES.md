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

The notes below are for the last Python release of SlipSurfaceIQ LE.

---

# SlipSurfaceIQ LE 2026.7.1

B-bar under water, search regressions, CAD warnings

**B-bar**

- Fill below the water table uses the buoyant increment (γsat − γw) for Δu, so
  B-bar = 1 restores the pre-loading effective stress when the water table
  intersects the fill.
- With an Ru coefficient, Ru is applied to the pre-fill overburden; B-bar is
  applied to the fill increment. B-bar = 1 again restores the pre-fill σ′v.
- Slice Data keeps the excess-pressure row on SHANSEP / total-stress bases
  (the solver still uses u = 0 there) and shows σ′v.

**Search**

- ACADS 3(a): the unrestricted non-circular search is regression-tested on the
  weak-seam mechanism (FoS 1.15–1.35). A tensile root around 0.46 fails the test.
- Borges & Cardoso Case 2: slope limits put the exit on the left berm and the
  entry on the crest, so Bishop, Janbu simplified and GLE all intersect the
  geosynthetic (FoS 1.10–1.25). Without the limits, Janbu and GLE found the
  unreinforced face (~0.90).

**Ordinary method**

- Solutions with negative mobilisable base shear are flagged inadmissible, as
  for Bishop and GLE.

**Interface**

- Esc during a note move cancels the preview; the note is not left mid-drag
  without undo.
- Material, support and facing colours are display-only: they no longer
  invalidate results.
- A refused or invalid draw keeps the warning in the status bar after Select
  becomes the tool.
- Interpret notes are stored on the project without a second Modeler undo
  command.
- Dark canvas: default boundary colours and draw previews use the canvas ink
  when the stored colour would vanish. F7 and Display Options share one grid
  switch.

Version 2026.7.1.

# SlipSurfaceIQ LE 2026.7.0

Staged fills (B-bar), SHANSEP OCR profile, analysis in a separate process

Existing models give the same results: the new inputs default to "off" (B-bar = 0, no
OCR profile) and no existing solver equation was changed.

**Excess pore pressure of undrained loading (B-bar)**

- Material Properties → Water Parameters has two new inputs: **B-bar** for the soil that
  is loaded and **Weight of This Material Creates Excess Pore Pressure** for the fill.
- At a slice base in a B-bar soil, Δu = B-bar · (weight per unit area of the overlying
  ticked materials) is added to the pore pressure, under a water table, an Ru coefficient
  or a dry model alike. Slice Data shows the excess part separately.
- For SHANSEP soils the excess pressure lowers σ′v; B-bar = 1 gives the effective stress
  before the fill was placed, which is the short-term case.
- Limits: only material weight creates excess pressure (not external distributed loads),
  and dissipation with time is not modelled. For a later stage, lower B-bar by hand.

**SHANSEP OCR profile**

- OCR can vary linearly with the elevation of the slice base between a top and a bottom
  elevation (for example a desiccated crust over normally consolidated clay); outside
  them the end value is kept. Equal elevations, the default, keep a constant OCR.

**Analysis in a separate process**

- Compute now runs the analysis in its own process. The window stays responsive during
  long searches, Cancel takes effect within a few seconds even inside a long solver call,
  and a failure of the numerical code is reported instead of closing the program.
- Results are identical to the previous in-process analysis. Starting the process adds
  about a second to each computation.
- If a process cannot be started, the analysis runs on a thread as before. Setting the
  environment variable `SLIPSURFACE_COMPUTE=thread` forces that.

**Project files**

- A model that uses B-bar or an OCR profile is saved as format version 4. Earlier
  releases refuse such a file ("saved by a newer version") instead of opening it and
  silently ignoring the new inputs. All other models are still saved as version 3.

Verification: the excess pressure, the SHANSEP reference stress under a fill and the OCR
profile are checked against hand calculations in `tests/test_staged_loading.py`. No
published benchmark for staged construction is reproduced yet.

Version 2026.7.0.

# SlipSurfaceIQ LE 2026.6.1

Hardening: restricted scripts, update and dependency checks, result cautions

Numerical results are unchanged: no solver, slicing or search code was modified.

**Python scripting**

- Scripts now run in a **restricted mode** by default. Only `import math` and
  `from slipsurface.project / loads / materials / geometry / lem / analysis import …`
  are accepted; files, `exec`/`eval`, names starting with an underscore and
  `project.save()`/`load()` are refused before anything runs. All tutorial examples run
  unchanged.
- **Full Python access** is a tick box in the scripting window; the first run asks for
  confirmation. Scripts opened from a file still ask before their first run.
- Restricted mode guards against scripts received from others. It is not a security
  boundary against a determined attacker: read a script before you run it.
- For code that calls `slipsurface.scripting.run_script` directly: pass `trusted=True`
  to keep the previous unrestricted behaviour.

**Updates and dependencies**

- The updater accepted any validly signed manifest for the requested release, so the
  signed file list of an older release served in its place would have reinstalled old
  files. The manifest must now state the requested version.
- New `requirements.lock`: exact versions with SHA-256 hashes for Python 3.10 and later
  on all platforms. `python -m pip install --require-hashes -r requirements.lock`
  installs the tested set and refuses altered packages. "Install Requirements" after an
  update uses it when present; `requirements.txt` (minimum versions) still works.

**DXF import**

- Files above 50 MB, drawings with more than 20,000 entities and curves that need more
  than 20,000 vertices at 1 cm accuracy are refused with a message instead of exhausting
  memory.

**Result cautions** (Interpret window, Information Viewer and PDF report)

- Janbu corrected on a model with supports or facing: the empirical factor f₀ was derived
  for unreinforced slopes, so the value is marked as indicative.
- A slip surface that is not convex (its base turns upward along the slide) is flagged
  for a kinematic check. This can occur with a user-defined surface or with "Convex
  Surfaces Only" switched off.

**Interface**

- With seismic coefficients set, a key at the bottom left of the drawing shows which way
  kh·W and kv·W act, including the case where both vertical directions are solved.

Not included: an OCR profile with depth, B-bar pore pressures for staged fills and
running the analysis in a separate process are new features, not corrections.

Version 2026.6.1.

# SlipSurfaceIQ LE 2026.6.0

Code and interface review: values kept exact, damaged files refused, dark theme and report fixes

Numerical results are unchanged: no solver, slicing or search code was modified.

**Values that were changed without being edited**

- The coordinate table and the material parameter table showed numbers with 6 significant
  digits and wrote the rounded text back on OK (456789.123 became 456789). They now keep
  the stored value.
- Load, support, bolt pattern, facing, given-circle, slip-limit and project-settings boxes
  round to their displayed decimals. A value you did not edit is now saved exactly as it
  was stored; only edited boxes are taken from the dialog.
- Project Settings no longer clips stored values to narrower limits than the program
  accepts (for example 3 slices, a tolerance below 10⁻⁶ or γw above 20), keeps the order
  of the selected methods, and has an **Automatic** failure direction. Before, a project
  with the automatic direction was shown as "Left to right" and saved that way on OK.

**Project files**

- A project file with a malformed load, support, bolt pattern, facing, note, slip limit,
  user surface, setting or material model raised errors on every repaint. Opening such a
  file is now refused and the message names the entry. Display options of the wrong type
  fall back to their defaults.
- A distributed load with x₁ = x₂ made the whole model invalid. The load dialog, the draw
  tool and vertex dragging refuse it.
- File → Import DXF asks before it replaces a model that already has geometry.

**Interface**

- Dark theme: the crosshair cursor and the lines to the slip centre were drawn near-black
  on the dark canvas; dialog notes and formulas used fixed dark greys. They follow the
  theme now.
- Define Materials: OK did nothing after a refused delete ("At least one material must
  remain").
- Cancelling just as the last method finished left "Cancelling computation…" in the
  status bar.
- Deleting from the right-click menu left a different entity selected.
- The scripting window no longer reports "Applied" when the script changed nothing, and
  closing it keeps the current view unless the script changed the model.
- English labels for "Standart" and "Rastgele tohum" and for the default image name.

**PDF report and Information Viewer**

- Appendix headings read "Appendix A" instead of "Ek A".
- The reason a method gave no result is printed in full below the results table; it was
  cut after 40 characters.
- Material tables are printed when "Material properties" is selected without "Model
  figure and geometry"; they were dropped silently.
- For a given (user-defined) surface the report no longer describes a search; the mα
  threshold shown is the one set in Project Settings instead of a fixed 0.2; the
  automatic failure direction is named; the search population is described as
  "× number of variables", as in Surface Options.

**Updates and start-up**

- When installing an update fails, the message says so and that the installed files are
  unchanged; it used to read "Could not check for updates".
- File names with spaces or non-ASCII characters are downloaded correctly.
- `python main.py --check` reported an installed package as missing when a system
  library it needs (such as libEGL on Linux) could not be loaded; it now prints the cause.

Version 2026.6.0.

# SlipSurfaceIQ LE 2026.5.1

Complete 2026.5.0 delivery, boundary warnings and update clean-up

- The published 2026.5.0 files were built before the final 2026.5.0 changes were merged,
  so updated installations missed the numerical fixes, the corrected ACADS EX4 geometry,
  the EX1(b)/(c) names and the scrollable Modeler tools listed below. 2026.5.1 delivers
  them; nothing else changed in those areas.
- A material boundary that does not divide a region (its ends stop short of the external
  boundary or another boundary) is no longer ignored silently: the Modeler status bar and
  the DXF import message name it. The DXF guide explains the message.
- Updates now remove unmodified copies of files that earlier releases shipped in
  `examples/` and `docs/` and later dropped, such as the examples removed in 2026.4.0.
  Your own and edited files there are still kept, and every removal is backed up.
- Legacy example names (`ACADS EX1(b)`, `ACADS EX1(c) — slope with tension crack`) still
  open the same models but now print a notice naming the current example.
- Distributed loads are applied to all slices at once, with identical results
  (differences below 10⁻¹⁵): a Spencer search of ACADS EX4 takes about a third less
  time, the full three-method EX4 analysis about a tenth less.
- `python -m slipsurface.patch.signing` no longer prints a runpy warning.

Version 2026.5.1.

# SlipSurfaceIQ LE 2026.5.0

Numerical corrections, ACADS verification and a responsive Modeler interface

- Fix force-equilibrium bracketing that discarded roots exactly on its sampling
  grid. Exact roots retain the existing nearest-branch preference and physical
  validity checks; GLE's fallback force and lambda scans receive the same correction.
- Fix missed reinforcement intersections across short surface domains and polyline
  segments, including a valid crossing hidden by an earlier crossing outside the
  selected sliding mass. Sampling includes domain bounds, polyline corners and
  circle extrema; arbitrary spline intersections still use finite sampling.
- Correct ACADS EX4's inclined weak-layer geometry, base elevation and saved project
  data. Correct EX1(b)/EX1(c) display titles while preserving existing Python names,
  example filenames and legacy CLI aliases for compatibility.
- Tighten ACADS fixed-surface checks against method-specific reference values.
  The documented comparisons differ from the published factors by at most 0.131%.
  See the [ACADS review](docs/ACADS_REVIEW_2026.md) for inputs, results and sources.
- Replace the overflowing left toolbars with a grouped, scrollable action rail.
  Contextual toolbars scroll horizontally so material selectors and support inputs
  remain reachable. Compute and Interpret stay available in the top bar.
- Refresh light/dark styling and add keyboard-accessible workflow tabs. Fix dark-mode
  status text and ruler-corner colours; keyboard focus scrolls hidden controls into view.
- Correct the standalone Python examples in the scripting tutorial and regenerate
  both PDF guides with the current release version.
- Reject unknown analysis methods, improve updater rollback handling, and propagate
  report-generation errors so failures can be reported to the user.
- Initial audit validation: **622 tests passed** (607 regular and 15 slow), with Ruff
  lint/format and Mypy checks passing. GUI tests cover 800×600, 1024×680 and 1366×768
  windows on Qt's offscreen platform; a launch at scale factor 1.5 also passed.
  Additional release checks cover standalone tutorial scripts, unknown-method
  rejection, updater rollback and the version printed in both PDF guides.

Verification limits remain explicit: ACADS EX5 uses a water-table approximation of
the source pore-pressure grid, and agreement on prescribed surfaces does not establish
that every critical-surface search reproduces the published minimum. See the
[repository review](docs/VERIFICATION_DISCREPANCY_AUDIT.md).

Version 2026.5.0.

# SlipSurfaceIQ LE 2026.4.0

Scripting tutorial, left icon column, ACADS-only examples and a safer updater

- New **Python Scripting Tutorial** (`docs/Python_Scripting_Tutorial.pdf`) covering every
  scripting command: project fields, all material models and parameters, groundwater,
  loads, supports and bolt patterns, facings, seismic, methods, surfaces, notes and display
  options. Its field tables are generated from the code and every example is run when it is
  built (`scripts/build_scripting_tutorial.py`). Open it from *Help* or the editor's
  *Tutorial (PDF)* button.
- New **DXF Import Guide** (`docs/DXF_Import_Guide.pdf`, also under *Help*) with a layer
  template drawing (`docs/DXF_Layer_Template.dxf`): layers, entities and units, a CAD
  checklist, exporting, DXF from Python and every import message with its fix. The build
  checks the quoted messages against the code and imports the template again.
- The Python scripting editor now opens empty.
- The main icons and the note tools moved to a vertical column on the left of the Modeler,
  read from top to bottom; the workflow bar and the step toolbar stay at the top.
- Only the ACADS verification problems are bundled as examples. The Arai & Tagyo and
  Borges & Cardoso benchmark models moved to `tests/data`; the other demonstration
  examples were removed. *File → New* starts an empty project with one material.
- English-only interface: the Turkish UI, translation catalogues and language switch
  were removed.
- Updater: every file is downloaded and hash-checked before anything is replaced, unsafe
  paths are refused, files you keep in `examples/` and `docs/` are not deleted, each update
  has its own backup folder and the test suite is no longer shipped.
- Signed update manifests (Ed25519, pure Python): with a trusted public key configured,
  only a manifest with a valid `manifest.json.sig` is installed.
- When an update changes `requirements.txt`, *Install Requirements* runs pip with the
  running Python.
- A script opened from a `.py` file asks for confirmation before its first run.
- Development: 100-character line limit enforced, slow tests marked, and an extra CI job
  on Python 3.10.

Version 2026.4.0.

# SlipSurfaceIQ LE 2026.3.3

Delta-update HTTP 404 fix and strict `main.py` source-only execution

- Fix the HTTP 404 error when clicking *Update Changed Files*: `fetch_manifest` now checks the release-asset
  `manifest.json` URL (`releases/download/.../manifest.json`) instead of
  `raw.githubusercontent.com`, and automatically falls back to GitHub's
  Git Trees API (`/git/trees/{tag}?recursive=1` with Git blob SHA-1
  verification) when a release has no `manifest.json` asset attached.
- Support both `v`-prefixed (`v2026.3.3`) and bare (`2026.3.3`) release
  tags when fetching manifests and changed files, and normalize CRLF line
  endings when comparing local files on Windows so unchanged files are not
  re-downloaded.
- Report delta-update progress to the status bar via a thread-safe Qt
  signal and complete English translations for all update and geometry
  validation messages.
- Remove `slipsurface/patch/__main__.py` and all remaining Windows/Linux
  package references so `python main.py` is the only entry point.

Version 2026.3.3.

# SlipSurfaceIQ LE 2026.3.2

Groundwater geometry validation

- Reject single-point water tables instead of silently analysing a dry model.
- Reject malformed coordinate dimensions, non-finite coordinates and non-increasing
  x coordinates when building boundary geometry.
- Preserve flat extension of valid water tables and empty water-table behaviour.
- Add six regression cases for invalid and valid groundwater geometry.

Version 2026.3.2.

# SlipSurfaceIQ LE 2026.3.1

Modeler display options after the left-dock removal, and material hover fixes

- Restore *Display Options* (colours, line width, grid, ruler, material fill,
  legend, slope limits, labels) from **View → Display Options…** in the
  Modeler. The Document Viewer stays Interpret-only; the drawing canvas
  keeps the full width.
- Material hover tooltips no longer restart on every mouse move. The
  tooltip stays while the cursor is on the same region and hides when
  the pointer leaves the canvas or the tool changes.
- The Interpret context menu no longer offers *Edit This Material*; that
  command belongs to the Modeler, where it opens the materials dialog.
- README matches the current Modeler / Interpret layout.

Version 2026.3.1.

# SlipSurfaceIQ LE 2026.3.0

Delta updates and the SlipSurfaceIQ-FEA interface style

- The desktop theme now mirrors the SlipSurfaceIQ-FEA app: an explicit
  light palette independent of the system dark mode, with matching QSS
  for menus, toolbars, buttons, tabs, headers and the status bar. The
  dark mode is kept and restyled with the same component coverage.
- New in-place **delta updater**: `python -m slipsurface.patch` (or the
  Help → Check for Updates dialog) compares the running installation's
  file hashes with the release's published `manifest.json` and downloads
  **only the changed files**, copying them over the application folder.
  Previous files are backed up to `.update-backup` before anything is
  replaced; deleted files are removed locally.
- The update dialog offers "Update Changed Files" alongside the
  release-page link, and reports a per-file progress line on the status
  bar while the worker thread transfers the delta.
- Version 2026.3.0.

# SlipSurfaceIQ LE 2026.2.0

Source-only desktop release

- Start the desktop app **only** with `python main.py` on Windows, Linux
  and macOS, using dependencies from `requirements.txt`.
- Remove the native package pipeline, PyInstaller/WiX MSI/DEB/RPM/Arch
  recipes, separate .bat/.sh launchers and `python -m slipsurface` entry.
- Keep the CAD desktop GUI, FEM-independent LEM engine, source modules,
  sample engineering projects, reports, and cross-platform test CI.
- Update the in-app update message to reference source code instead of
  installers. Add source-only structure regression tests.
- Preserve project file schema v3 and all engineering computations.
  Previously published package assets remain historical on GitHub until
  explicitly removed by the repository owner.

# SlipSurfaceIQ LE 2026.1.7

Released: 2026-10-28

## Superseded distribution note (see 2026.2.0)

- Removed native installer builds, release package publishing, WiX/PyInstaller
  recipes and platform-specific setup launchers from the repository.
- Supported launch method: install `requirements.txt` with Python 3.10+
  and start the desktop application with `python main.py`.
- Keep the application, geometry/LEM engine, project files, PDFs, and
  cross-platform regression CI. Published release assets from previous
  versions are historical and are not modified by a source commit.
- `pyproject.toml` now contains development tool configuration only,
  not a distributable package definition.


## Engineering examples and verification

- Add ACADS 3(a) (water table and weak seam) and ACADS 2(b)
  (Talbingo Dam dry *prescribed circular* slip surface).
- Add Arai–Tagyo layered slope examples for circular and non-circular
  searches, with separate reference factors of safety.
- Add Borges & Cardoso (2002) Case 2 reinforced embankment, including
  an unanchored geosynthetic and a total-stress undrained material
  with strength varying linearly with elevation (UDG).
- Include geometry, material, slice-force and solver regression tests.
  Vendor global-search factors of safety remain reference-only until
  an independent critical-surface comparison is completed.

## Application and installer version synchronization

- Update the single application version source to **2026.1.7**.
  Python package metadata, Windows MSI, DEB, RPM and Arch package
  filenames are generated from this same source at build time.
- Update the README and native-package installation examples and add
  automated checks to flag inconsistent displayed versions.
- Existing project file schema stays at version 3 (it is distinct
  from the application's calendar version).

# SlipSurfaceIQ LE 2026.1.6

Released: 2026-10-27

## Material boundaries starting at the slope toe

- A material boundary that starts or ends at a concave corner of the
  external boundary (typically the slope toe) did not close its layer: its
  end was pushed slightly into the model, so the layers above and below it
  merged into one region and **Assign Material** set both at once. In ACADS
  EX1(b) the top layer silently took the bottom layer's material and FS came
  out about 10 % low (Bishop 1.254 instead of 1.402). Such ends now snap
  exactly onto the boundary vertex. **Reanalyse projects whose material
  boundaries start at the toe or another concave corner.**
- New bundled example *ACADS EX1(b)* (`examples/acads_1b.slp.json`): Bishop
  1.402, Spencer 1.372, GLE 1.371, Janbu simplified 1.258.

## Update notifications

- At start-up (at most once a day, silent when offline) the program checks
  the latest published GitHub release. When a newer version exists, a
  dialog shows the start of its release notes with **Open Download Page**,
  **Skip This Version** and **Later**. Nothing is downloaded or installed
  automatically and no project data is sent.
- **Help → Check for Updates…** and a button in the About dialog check on
  demand and always report the result (up to date, new version, or why the
  check failed). **Help → Check for Updates at Start-up** turns the
  automatic check off.
- Uses only the Python standard library. Bundled builds fall back to the
  distribution's CA certificate bundle when their own store is empty.

## Packaging workflow

- Release publishing accepts both `v2026.1.5` and `2026.1.5` tags. The
  2026.1.5 release was tagged without the `v`, so its package upload was
  refused. To publish its packages, point that release at a `v2026.1.5` tag
  on the same commit and re-run the failed *Native packages* run.

# SlipSurfaceIQ LE 2026.1.5

Released: 2026-10-27

## Slicing: direction-independent slice boundaries

- When an equal-width slice boundary fell within the sliver tolerance
  (0.01 % of the mass width) of a ground, water-table, load or
  polyline-surface vertex, the leftmost point was kept. The vertex could be
  dropped, which left a kinked slice top and made the result depend on the
  failure direction. Geometric boundaries now take precedence.
- A slice boundary is also placed where the slip surface crosses a material
  boundary (as in Slide2), so each slice base lies in one material instead
  of taking the material at its midpoint.
- On the bundled `layered_water_table` example, the same circle analysed
  right-to-left and mirrored left-to-right differed by about 2 % in FS
  (e.g. Bishop 1.197 vs 1.221 with 30 slices). Both directions now agree.
  **FS values of layered models can change slightly; rerun them** before
  relying on earlier results. New regression tests pin the mirror symmetry.

## Force methods: physical root instead of a spurious low one

- The force-equilibrium methods (Janbu, Corps of Engineers #1/#2,
  Lowe-Karafiath) bracketed `E_n(F) = 0` from the lowest F upward and took
  the first root. At low F the interslice recurrence has poles and spurious
  real roots, so Corps #1 on the layered example returned FS 0.31 (base in
  tension) or no result (m_alpha <= 0) depending on the slice count, while
  the physical root was about 1.29. Brackets are now tried nearest the
  Bishop/Ordinary start estimate first, and roots with m_alpha <= 0 are
  rejected. Corps #1 now gives 1.286 / 1.287 / 1.288 with 30 / 31 / 60
  slices. Corps #2 on the Bishop critical circle of `anchored_cut` moves
  from 0.330 to 1.445 and of `soil_nail_shotcrete` from 0.698 to 1.784.
- The spurious roots had a base in tension, so with the default
  admissibility check the search already rejected them; critical-search
  results change only slightly (e.g. `anchored_cut` Corps #2 1.385 ->
  1.382, as surfaces previously lost to a spurious root are now evaluated).
  **With the admissibility check switched off, rerun force-method
  analyses**: they could report these spuriously low FS values.

## Packaging workflow

- A push to `main` no longer fails the *Native packages* workflow when the
  current version has no release tag yet, its application code differs from
  the tag, or the release already has assets. The packages are still built
  and verified, and publishing waits for the release event or a manual
  dispatch, both of which still fail on any mismatch.

## Documentation

- State that ponded water is added as vertical weight only.
- Correct the MSI version mapping example in `packaging/README.md`.

# SlipSurfaceIQ LE 2026.1.4

Released: 2026-10-26

## Ordinary/Fellenius pore-pressure correction

- Align the pore-water contribution to the base normal with the Seequent
  GeoStudio *Verification – Hand Calculations* Ordinary Eq. 3:
  `N′ = max(V cos α + Hx sin α − u L cos² α, 0)`. Previously LE
  subtracted the unprojected `u L`. On the published 29-slice case this
  changes Ordinary FS from ~1.0668 to **1.170**, matching the reference.
- This correction affects the **circular moment-equilibrium** Ordinary
  method. Non-circular Ordinary uses the separate base-force formulation
  and retains the physical normal pore force `u L`; its analytical
  planar-block checks remain unchanged. **Rerun prior water-bearing
  Ordinary circular-surface analyses** (groundwater, pore pressure, Ru)
  before relying on the FS. Dry reference solutions and other methods'
  equilibrium equations are unchanged.

## Bishop water-force verification

- Simplified Bishop already includes pore pressure using `u b` in its
  compact moment balance. Version 2026.1.4 makes the equivalent hand-
  calculation base-normal decomposition explicit: `U=u L`,
  `N=[V−(c L−U tanφ)sinα/F]/mα`, and `N′=N−U`.
- Verify the 29 published slice normals, the worked slice-5 Bishop
  total normal force (~103.916 kN at trial FS=1.170), effective normal
  force, wet/dry behaviour and `u b` algebraic equivalence. This
  prevents missing or double-counted pore pressure. No second pore
  pressure force is added to Bishop and the verified Bishop FS stays
  approximately **1.249**.

## Regression and compatibility

- Extend external GeoStudio 29-slice hand-calculation regressions to
  assert the **actual** LE Ordinary/Bishop solver results.
- Keep the standalone native PySide6 application, all nine methods,
  `.slp.json` format version 3, project migrations, and existing
  independent packaging structure.
- No SlipSurfaceIQ Suite integration or module version changes.
- The source project/installer version is **2026.1.4**; native artifacts
  are published separately after the cross-platform release gates.

---

# SlipSurfaceIQ LE 2026.1.3

Released: 2026-10-23

## Layered search performance

- Spencer/GLE now solves each fixed-strength equilibrium system to an internal
  step tolerance of at most 10⁻⁹. The project tolerance still controls the outer
  nonlinear strength iteration. Previously, the default tolerance of 0.005
  could stop the inner solver before force and moment balance passed, sending
  an almost converged solution through expensive nested fallback searches.
- Force, moment, free-end shear and admissibility checks remain in place. Search
  population sizes, iteration budgets and surface refinement are unchanged.
- Added six regression cases for Spencer and two Morgenstern-Price functions.
  They compare against a tight-tolerance solution and limit residual evaluations
  rather than wall time, so slow CI machines can still detect the regression.
- The unchanged layered circular/noncircular search regression completed in
  64.65 seconds locally; the previous run had not finished after about 40 minutes.
  A representative layered candidate fell from 4,164 residual evaluations to 21
  while retaining the same factor of safety.
- Package version and installer examples are now 2026.1.3. Project format remains
  version 3.

# SlipSurfaceIQ LE 2026.1.2

Released: 2026-10-23

This patch keeps reported factors of safety inside what the solver computed,
and states the vertical seismic sign used by the program.

## Calculation and reporting

- The slip-centre FS map stores only centres the search evaluated. The drawing
  blends neighbouring samples into smooth contours; a wide gap with no sampled
  centre stays empty. The legend states that every radius is not scanned.
  Critical centres on the right or upper grid edge are included in the last cell.
- Geosynthetic pullout uses effective overburden, σ′v = max(σv − u, 0). A water
  table uses the material's Hu; the Ru model uses ru·σv.
- Positive kv is upward, so the vertical force is (1 − kv)·W. In Slide2 a
  positive kv acts downward. When kv is not zero, both directions are solved and
  the lower factor of safety is kept. Reports name the governing kv.
  If either requested direction fails, that method is excluded from the critical
  results and the failed kv and reason are reported; both failures are retained.
- Spencer/GLE checks horizontal and vertical force balance, free-end shear and
  moment balance before accepting a solution, including fallback roots. Singular
  cases that cannot satisfy equilibrium now report a solution failure instead of
  an unbalanced factor of safety.
- The solver tolerance is the number entered in the dialog. The previous hidden
  scale of 10⁻² is removed.
- Janbu's 1973 correction factor no longer falls below 1 when d/L is outside
  the chart.
- Hardening Soil is labelled as its Mohr-Coulomb envelope, and SANISAND as an
  approximate peak friction angle. The stored model keys are unchanged.
- The horizontal seismic coefficient is entered from 0 to 1. Project-settings
  labels used by the English interface are in the translation catalogue.

## Verification and compatibility

- Added 25 regression cases covering equilibrium and mirrored slopes, failed
  vertical seismic directions, and critical samples at the contour-grid edges.
- Project format remains version 3. Existing files load. `both_vertical` defaults
  to on, so a saved analysis with kv ≠ 0 should be rerun: the governing direction
  may differ from the single sign stored before. A = 0 SHANSEP strength is unchanged.
- Pullout resistance below the water table is lower than the previous total-stress
  value. Deep circles whose Janbu factor would have dropped below 1 now stay at
  the simplified Janbu result.

# SlipSurfaceIQ LE 2026.1.1

Released: 2026-10-21

This patch corrects the SHANSEP undrained-strength equation and clarifies its
reference effective vertical stress in the calculation API, interface and reports.

## SHANSEP correction

- Corrected the strength law to `su = A + S * sigma'_v * OCR^m`. The minimum
  undrained strength A is an additive intercept; it was previously applied as
  `max(A, S * sigma'_v * OCR^m)`, which underestimated strength when A > 0.
- The materials dialog and report parameter summaries now identify A explicitly.
  The existing `shansep_su_min` project field and `su_min` Python parameter store A;
  project format remains version 3. Existing projects still load, but analyses
  with nonzero A must be rerun and their changed factors of safety reviewed.
- SHANSEP's Python `strength` method now requires explicit `sigma_v`, preventing
  accidental use of slip-base normal stress. Use `su(sigma_v_eff)` for direct
  strength evaluation. Non-finite SHANSEP parameters are rejected.
- Documented the reference stress and short-term fill limitations: B-bar,
  staged construction and depth-dependent OCR are not implemented.
- Added analytical force/moment-equilibrium, groundwater, reference-strength,
  project compatibility and Turkish/English dialog regressions.

## Verification and compatibility

- 41 new SHANSEP regression cases; 403 tests passed on the corrected source.
  GitHub CI passed on Windows and Ubuntu with Python 3.10, 3.13 and 3.14, plus
  Arch Linux, Fedora and openSUSE. Ruff and mypy checks passed.
- Project format remains version 3. **Rerun existing SHANSEP analyses with A > 0**
  and review their changed factors of safety. A = 0 retains the same strength law.
- Python scripts calling `Shansep.strength` must provide `sigma_v`; the GUI and
  LEM solvers supply it automatically.
- Native x86-64 packages target Windows (MSI), Ubuntu (DEB), Fedora/openSUSE (RPM)
  and Arch Linux. Packages are attached after installation, calculation,
  GUI/reporting and uninstallation checks pass on all five targets.

See [SHANSEP formulation and limitations](docs/SHANSEP.md) for the equation,
worked examples and short-term embankment limitations.

# SlipSurfaceIQ LE 2026.1.0

Released: 2026-10-20

This release improves calculation reliability and keeps support-force reporting
consistent with the forces used by the solvers.

## Fixes

- **Input validation:** unknown load kinds, load orientations and groundwater
  methods now produce an error instead of silently omitting a load or calculating
  a dry slope. Analysis settings, non-finite numbers and malformed loads are
  checked before analysis, including projects loaded from JSON or Python scripts.
- **Passive supports:** Ordinary/Fellenius and Simplified Bishop now solve the
  equilibrium equation with a bracketed root for passive forces. A trial value
  of FS=1 can no longer reject an otherwise valid solution merely because the
  trial support force reverses the driving force. Nonlinear strength updates and
  physical admissibility checks remain in effect.
- **Geotextile units:** geotextile capacities are consistently treated as kN/m
  in the calculation engine, including direct Python/API use. Out-of-plane bolt
  spacing no longer incorrectly scales these per-width capacities.
- **Support-force reporting:** text and PDF reports distinguish capacity
  (`Tcap`) from mobilised force (`Tmob`). Passive force is reported as `Tcap/FS`;
  active force equals `Tcap`. Result drawings display the mobilised force.

## Earlier review fixes included in this release

- Unsupported vertical slope faces and overhangs are explicitly rejected instead
  of being silently replaced by an interpolated sloping profile. Vertical outer
  model boundaries remain supported.
- Ponded-water weight is included in the mass centroid used for seismic moments.
- Janbu correction classifies actual base strengths correctly for Undrained and
  SHANSEP materials.
- Report metadata follows project-summary edits, undo/redo and edits made while
  an analysis is running.
- Launcher argument checks, English runner messages and consistent Ruff formatting.

## Verification and compatibility

- Regression coverage includes analytical passive-support block solutions,
  moment equilibrium, nonlinear-strength checks, mirrored models, invalid
  JSON/script input, geotextile units and Turkish/English report values.
- Project file format remains version 3. Valid existing projects remain readable;
  invalid settings that previously fell back silently now require correction.
- Python 3.10+; start with `run_windows.bat` on Windows or
  `./run_linux_mac.sh` on Linux/macOS.
