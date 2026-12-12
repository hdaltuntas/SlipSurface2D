# SlipSurface2D

**2D limit equilibrium slope stability analysis with a desktop CAD interface — version 0.1.0**

[0.1.0 release notes](RELEASE_NOTES.md) — first release under the name SlipSurface2D
(formerly SlipSurfaceIQ LE), rewritten in Rust.

SlipSurface2D is an open-source program for checking the stability of soil and rock
slopes, cuts and embankments with the limit equilibrium method (LEM). You draw the slope
cross-section, assign materials, add groundwater, loads and supports, and the program
searches for the critical slip surface and its factor of safety (FS) with the classic
methods of slices — Bishop, Janbu, Spencer, Morgenstern-Price/GLE and others.

The workflow follows the layout geotechnical engineers know from commercial tools such as
Slide2: a **Modeler** window for building the model and a separate **Interpret** window for
the results, which shows a slip-centre FS contour map, the critical surface, slice data and
a professional PDF report.

The interface and reports are in English. The program is written entirely in **Rust**
(native GUI with eframe / egui, no Python, Qt or other runtime required) and runs on
Windows, Linux and macOS as a single executable, `slipsurface2d`. GitHub Actions
checks and tests the whole Cargo workspace on Ubuntu and Windows.

> **Port status.** SlipSurface2D 0.1.0 is the Rust rewrite of the Python / PySide6
> application SlipSurfaceIQ LE (last Python release: 2026.7.1). Project files (`.slp.json`)
> of SlipSurfaceIQ LE open unchanged. The calculation engine, project files, DXF exchange,
> scripting and PDF report have been ported; the desktop GUI is being brought up to the
> feature level of the Python release. Some Modeler / Interpret features described below
> (for example the update checker, the Document Viewer, notes and shapes, and some keyboard
> shortcuts) may not be available in the Rust GUI yet.

> **Engineering disclaimer.** SlipSurface2D is provided without any warranty. Results
> depend entirely on the input geometry, strength parameters, groundwater and loads.
> Always review and verify them with engineering judgement and, where it matters,
> with independent calculations or software.

---

## Contents

- [Highlights](#highlights)
- [Installation and start-up](#installation-and-start-up)
- [A typical workflow](#a-typical-workflow)
- [The Modeler window](#the-modeler-window)
- [The Interpret window](#the-interpret-window)
- [Calculation engine](#calculation-engine)
- [Material models](#material-models)
- [Groundwater, seismic loads and tension cracks](#groundwater-seismic-loads-and-tension-cracks)
- [External loads](#external-loads)
- [Supports and facings](#supports-and-facings)
- [Critical surface search](#critical-surface-search)
- [PDF report](#pdf-report)
- [Project files, DXF and scripting](#project-files-dxf-and-scripting)
- [Bundled examples](#bundled-examples)
- [Verification](#verification)
- [Keyboard and mouse reference](#keyboard-and-mouse-reference)
- [Development](#development)
- [Project layout](#project-layout)
- [Roadmap](#roadmap)
- [License](#license)

---

## Highlights

- **Nine limit equilibrium methods** — Bishop simplified, Ordinary/Fellenius, Janbu
  simplified and corrected, Corps of Engineers #1 and #2, Lowe-Karafiath, Spencer and
  GLE/Morgenstern-Price (four interslice functions).
- **Circular, non-circular and user-defined slip surfaces** with an automatic global search
  (differential evolution + Nelder-Mead), slope limits and a minimum depth.
- **Eleven strength models** — Mohr-Coulomb, generalized Hoek-Brown, Hoek-Brown (mb, s, a),
  Undrained (Tresca), SHANSEP, Hardening Soil, SANISAND, power-law envelope, Power Curve,
  Barton-Bandis, CNI rock mass.
- **Groundwater** by water table (with per-material Hu) or Ru coefficient, ponded water,
  **pseudo-static seismic** loading and **tension cracks** with crack water.
- **Supports** — end-anchored anchors, grouted tiebacks, soil nails, geotextiles,
  geosynthetics, micro-piles and bored piles, single or as automatically placed
  **anchor / pile patterns**; **shotcrete + wire-mesh facing**.
- **CAD-style drawing** with rulers, adaptive grid, SNAP / GRID / ORTHO / OSNAP, typed
  coordinates (`x,y`, `@dx,dy`, `@length<angle`) and unlimited undo/redo.
- **Results**: slip-centre FS contour map with a banded legend, critical surface, lowest
  25 surfaces, FS legend for all methods, slice query, text report and notes/shapes on the
  drawing.
- **Detailed computing dialog** showing method, search stage, generation, surfaces
  evaluated / valid / rejected, best FS, elapsed and remaining time and a log.
- **Professional PDF report** with cover, contents, summary, tables, figures and appendices.
- **DXF import/export** of the geometry and a built-in, sandboxed **Rhai scripting** console.
- **Headless batch mode** — analyse a project and export the PDF report from the command
  line without opening the GUI.
- Light / dark theme, windows sized to the detected screen.

---

## Installation and start-up

### Pre-built binaries

Each tagged release on the
[GitHub releases page](https://github.com/hdaltuntas/SlipSurfaceIQ-LE/releases) carries
self-contained executables for Windows and Linux:

| File | Use |
|---|---|
| `slipsurface2d-windows-x86_64.exe`, `slipsurface2d-linux-x86_64` | desktop application |
| `slipsurface2d-cli-windows-x86_64.exe`, `slipsurface2d-cli-linux-x86_64` | console batch analysis for terminals and scripts (optional) |

Download and run them; there is no installer and nothing else to install. On Linux, mark the
files executable first (`chmod +x slipsurface2d-linux-x86_64`).

### Building from source

Install a current stable Rust toolchain with [rustup](https://rustup.rs), get the repository
with Git (or download and extract its source archive) and run from the repository root:

```bash
cargo run --release                 # build and start the desktop application
cargo build --release               # build only: target/release/slipsurface2d(.exe) and -cli(.exe)
```

The default workspace member is the GUI crate `ssiq-ui`, so `cargo run` starts the
application. All dependencies are pure Rust crates fetched by Cargo; the PDF fonts are
compiled into the executable.

On Linux the GUI needs the usual X11 / Wayland development libraries to build:

```bash
sudo apt install libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxkbcommon-dev libssl-dev libgtk-3-dev pkg-config                      # Debian / Ubuntu
```

### Command line

```bash
slipsurface2d                                          # empty project
slipsurface2d examples/acads_1a.slp.json               # open a project file
slipsurface2d --batch examples/acads_1a.slp.json       # analyse without the GUI, print the text report
slipsurface2d --batch examples/acads_1a.slp.json --pdf report.pdf   # ... and export the PDF report
slipsurface2d --help                                   # all options
slipsurface2d --version

slipsurface2d-cli examples/acads_1a.slp.json                  # console batch analysis
slipsurface2d-cli examples/acads_1a.slp.json --pdf report.pdf # ... and export the PDF report
```

When building from source, put the arguments after `--`, for example
`cargo run --release -- --batch examples/acads_1a.slp.json`, or run the console binary with
`cargo run --release --bin slipsurface2d-cli -- examples/acads_1a.slp.json`.

Batch analysis prints the text report to stdout and messages to stderr, and returns exit code
0 on success, 1 if the project cannot be loaded or the analysis or the PDF export fails, and 2
for invalid arguments. **For scripts, use `slipsurface2d-cli`.** On Windows the desktop
executable is a GUI program: `--batch` prints to the terminal it was started from, but the
shell does not wait for a GUI program, so the prompt can come back before the report and the
exit code is lost. `slipsurface2d-cli` is a console program, so shells wait for it and
report its exit code. On Linux and macOS both work the same.

### Updates

New versions are published as GitHub releases; download the new executable to update.
The in-application update checker of the Python release (*Help → Check for Updates…*) is
not yet available in the Rust GUI. The `ssiq-exchange` crate already contains the
Ed25519-signed release manifest verification it will use: the trusted public keys are in
`TRUSTED_PUBLIC_KEYS` (`crates/ssiq-core/src/patch.rs`) and the private signing key is kept
only as the repository secret `MANIFEST_SIGNING_KEY`.

---

## A typical workflow

The workflow bar at the top of the Modeler follows the steps of a slope model; each step
shows its own toolbar.

1. **Geometry** — draw the external boundary (closed polygon) by clicking or typing
   coordinates, then material boundaries, the water table and, if needed, a tension crack
   line. Regions are created automatically from the boundaries.
2. **Properties** — define materials (*Properties → Define Material Properties*) and click
   inside the regions to assign them. Define shotcrete facing types and assign them to the
   slope face.
3. **Loading** — add distributed and line loads; set seismic coefficients in *Project
   Settings → Seismic*.
4. **Support** — define support types and draw single supports, click on the slope face to
   place bolts at a fixed inclination, or create bolt patterns.
5. **Surfaces** — choose circular, non-circular or a drawn user surface, the search effort
   and optional slope limits (entry/exit ranges).
6. **Compute (F5)** — the computing dialog shows the progress; when finished, the results
   open in the **Interpret** window.
7. **Interpret** — review the critical surfaces of all methods, query slices, add notes and
   create the **PDF report** (Ctrl+P).

Every edit can be undone (Ctrl+Z / Ctrl+Y). Changing the model invalidates the results and
asks for a new computation; display-only changes (colours, labels, notes) do not.

---

## The Modeler window

- **Menus:** File, Edit, View, Analysis, Boundaries, Loading, Support, Surfaces, Properties,
  Tools, Help.
- **Workflow bar:** Geometry › Support › Loading › Properties › Surfaces, with
  keyboard-accessible tabs and Compute / Interpret always available above the drawing.
  The current step's tools scroll horizontally on narrow screens, including material
  selectors and support length / angle inputs.
- **Icon column (left):** new / open / save, undo / redo, project settings, summary,
  materials, compute, interpret, PDF report, zoom and pan, select, measure, export and the
  note tools, grouped from top to bottom. Scroll the column to reach every tool on
  short screens; keyboard focus also brings the selected tool into view.
- **View menu:** theme, zoom, grid settings, material labels, and *Display
  Options* (colours, line width, grid, ruler, material fill, legend, slope limits).
  Hovering a region with the Select tool shows the material name and strength
  parameters; the context menu offers *Edit This Material*.
- **Interpret left dock:** *Document Viewer* (materials, boundaries, supports, facings,
  loads, notes, methods — click an item to select it in the drawing) and the same
  Display Options used while reviewing results.
- **Dialogs:** Project Settings (General, Methods, Groundwater, Seismic, Advanced), Project
  Summary, Define Material Properties, Surface Options, Define Support Properties, Define
  Facing Types, coordinate table, grid settings, display options.
- **Material labels** on the regions: none, name, or name + strength parameters and unit
  weights.
- **Notes:** text, line, arrow, rectangle and ellipse annotations, also on the results.
- **View → Dark mode** switches the theme (remembered).
- On first start the Modeler and Interpret windows open at the size of the detected screen;
  dialogs scale with the screen resolution. **F11** toggles full screen.

### CAD drawing area

- Rulers, adaptive grid, crosshair cursor, material and FS legends.
- Wheel = zoom at the cursor, middle button = pan, middle double-click / F2 = zoom all,
  zoom window and pan tools.
- **SNAP** (F9, to the grid), **GRID** (F7), **ORTHO** (F8), **OSNAP** (F3: endpoint,
  midpoint, intersection, nearest).
- Coordinate box in the status bar: `x,y` · `@dx,dy` · `@length<angle` · `c` close ·
  `u` undo point · empty Enter finish.
- Editing: drag vertices, add/delete vertices, double-click for the coordinate table or the
  properties of loads, supports, facings and notes, Delete, right-click context menu.

---

## The Interpret window

- **Method selector** (e.g. "Spencer FS: 0.984") and **Global Minimum** button.
- **Slip-centre FS contour map** (circular searches): every admissible circle evaluated by
  the search contributes its centre; each grid cell shows the lowest FS of the circles
  centred there, smoothed into continuous bands with contour lines and a banded **FS
  legend** (0 … ≈6.4·FSmin). The critical centre carries an `FS = …` label, with dashed
  lines to the exit and entry points and the critical surface as a dashed line.
- Optional: slices and sliding-mass fill, the lowest 25 surfaces coloured by FS, spline
  control points — all switchable in *Display Options*.
- **FS legend** (bottom right) with the factor of safety of every method; the current
  method is highlighted and the global minimum shown in green.
- **Slice Data** query (click a slice), **Information Viewer** (complete text report — save
  or copy), image export.
- **Notes and shapes** on the results with their own undo/redo; they are picked by shape
  (on a line or arrow, inside a rectangle or ellipse), show grips and a selection frame,
  can be moved by dragging, edited by double-click and deleted from the context menu. They
  are saved in the project file and appear in the report.

---

## Calculation engine

| Method | Equilibrium | Surfaces |
|---|---|---|
| Bishop simplified | moment | circular |
| Ordinary / Fellenius | moment (circle) / force | circular and non-circular |
| Janbu simplified / corrected (f0) | force | circular and non-circular |
| Corps of Engineers #1, #2 | force | circular and non-circular |
| Lowe-Karafiath | force | circular and non-circular |
| Spencer | force + moment | circular and non-circular |
| GLE / Morgenstern-Price (half-sine, constant, clipped sine, trapezoidal) | force + moment | circular and non-circular |

- **Slicing:** a chosen number of equal-width slices plus extra boundaries at every ground,
  water table, load and polyline-surface vertex, so the top of each slice is straight, and
  where the slip surface crosses a material boundary, so each slice base lies in one
  material. These geometric boundaries take precedence when they nearly coincide with an
  equal-width one, so the result does not depend on the failure direction.
  Slice weights are integrated through all material regions (γ above, γsat below the water
  table).
- **Non-linear strength:** for curved envelopes the solvers iterate on the effective normal
  stress on each slice base and use the instantaneous (tangent) c and φ.
- **Admissibility:** solutions with mα < 0.2 (Whitman & Bailey) or a negative mobilised base
  shear (tension at the base) are rejected; interslice forces above a configurable multiple
  of the total weight are treated as singular. Both checks can be tuned in *Project Settings
  → Advanced*.
- **Failure direction:** right-to-left or left-to-right (*Project Settings → General*).
- **Geometry:** the ground must be a continuous, single-valued profile y(x).
  Vertical slope faces and overhangs are rejected with an explanatory message;
  vertical sides at the outer model limits remain supported.

---

## Material models

Choose the model in *Define Material Properties → Strength*. Every material has a unit
weight, an optional saturated unit weight, a colour and water parameters (whether the water
table acts on it and the piezometric factor Hu).

| Model | Strength | Notes |
|---|---|---|
| **Mohr-Coulomb** | τ = c′ + σ′n tan φ′ | |
| **Undrained (Tresca)** | τ = su | total stress, pore pressure not used |
| **SHANSEP** | τ = su = A + S · σ′v · OCR^m | A is additive; σ′v = max(W/b − u, 0) is the reference effective vertical overburden stress; total-stress analysis. OCR is constant or varies linearly with elevation between two levels. Under a quickly placed fill, a B-bar on this soil removes the fill weight from σ′v. [Details and limitations](docs/SHANSEP.md). |
| **Hardening Soil** | τ = c′ + σ′n tan φ′ | Mohr-Coulomb failure surface of the HS model; E50,ref, Eoed,ref, Eur,ref, m, pref, Rf and ψ are stored for reference — LEM uses only the failure envelope |
| **SANISAND** | τ = σ′n tan φ(ψ), sin φ = 3Mb / (6 + Mb), Mb = M exp(−nb ψ) | state parameter ψ = e − ec, critical state line ec = ec0 − λc (p′/pat)^ξ (Dafalias & Manzari 2004); in LEM p′ ≈ σ′n |
| **Power-law envelope** | τ = a · pa · (1 + σ′n/pa)^b | concave envelope for granular materials |
| **Power Curve** | τ = a (σ′n + d)^b + c | as in Slide2 |
| **Barton-Bandis** | τ = σ′n tan(φr + JRCn log10(JCSn / σ′n)) | joints; scale correction JRCn = JRC0 (Ln/L0)^(−0.02 JRC0), JCSn = JCS0 (Ln/L0)^(−0.03 JRC0); total friction angle ≤ 70° |
| **CNI rock mass** | τ = a · σc · ((σn − T0) / σc)^n | Cylwik, Killian & Cicchini (2023), in the variables of Slide2; instantaneous φ ≤ 70° |
| **Generalized Hoek-Brown** | σ1 = σ3 + σci (mb σ3/σci + s)^a | mb, s, a from GSI, mi and D (Hoek et al. 2002) |
| **Hoek-Brown (mb, s, a)** | same envelope | mb, s and a entered directly |

The Hoek-Brown envelopes are converted to τ–σn curves (Balmer) and used with instantaneous
c and φ.

---

## Groundwater, seismic loads and tension cracks

- **Water table:** u = Hu · γw · (water table − base elevation); Hu and whether the water
  acts are set per material. Ponded water above the ground is added to the slice weight
  as a vertical load only; the horizontal component of the water pressure on a sloping
  submerged ground surface is not modelled. Where that thrust matters (a submerged toe,
  a reservoir drawdown), model it explicitly with a surface-normal distributed load.
- **Ru coefficient:** u = Ru · σv (total vertical stress at the base).
- **Excess pore pressure (B-bar):** for fills placed quickly on soft ground. Give the
  foundation soil a B-bar (Material Properties → Water Parameters) and tick "Weight of
  This Material Creates Excess Pore Pressure" for the fill. At a slice base in the B-bar
  soil, Δu = B-bar · (weight per unit area of the overlying ticked materials) is added to
  the pore pressure of every groundwater mode. Only material weight counts: external
  distributed loads do not create excess pressure, and dissipation with time is not
  modelled (lower B-bar by hand for a later stage).
- **Pseudo-static seismic loading:** horizontal force kh·W in the failure direction at the
  slice centroid; kv positive upward gives a vertical load (1 − kv)·W.
- **Tension crack:** a crack line is drawn (or created from a depth, with the Rankine
  z_c = 2c / (γ√Ka) as a suggestion). A slip surface crossing the line on the crest side is
  cut there and a vertical crack face rises to the ground. The crack can be dry, full or
  partially filled; the water thrust V = ½ γw hw² acts in the failure direction at hw/3.

---

## External loads

- **Distributed loads** on the ground surface between two points, uniform or linearly
  varying, acting vertically or normal to the surface.
- **Line loads** at a surface point with any direction angle.

All loads are included as forces and moments in every method.

---

## Supports and facings

| Support type | Force T (per support, then divided by the out-of-plane spacing) |
|---|---|
| End anchored | tensile capacity |
| Grouted tieback | min(tensile, bond strength × min(bond length, L_out)) |
| Geotextile | min(tensile strength, pullout × min(L_in, L_out)) |
| Geosynthetic | min(C · tensile, P_in, P_out), P = 2 · C · ∫(adhesion + σv tan δ) ds, σv = γ · depth; anchorage none / slope face / embedded end / both ends |
| Micro-pile | pile shear strength |
| Bored pile | pile shear strength |

L_in and L_out are the support lengths inside and outside the sliding mass, C the strip
coverage. Each support type has:

- **Application:** *active* (the force reduces the driving force) or *passive* (the force is
  mobilised like shear strength, T/F).
- **Direction:** parallel to the support, tangent to the slip surface, or perpendicular to
  the support (piles).

**Single anchors / piles** are placed by clicking on the slope face with a given inclination
(default 15° below horizontal for anchors, 90° vertical for piles) and length.
**Anchor / pile patterns** fill a stretch of the slope face with equally spaced supports of
the entered length and are edited as one object; each support acts separately.

**Shotcrete + wire-mesh facing:** thickness, unit weight, shear strength τ, mesh (Q106 …
Q589 or a custom As) and fy. Its weight γ·t is applied as a surface load; where the slip
surface exits or enters through the faced surface, T = τ·t + As·fy acts tangent to the slip
surface against sliding (passive by default).

---

## Critical surface search

- **Circular:** each candidate is defined by its two ground intersections and the central
  angle, so every candidate is a valid circle.
- **Non-circular, polyline** (default, as in Slide2): straight segments through interior
  vertices. After the global search all vertices of the best surface are optimised freely,
  then a vertex is inserted in the middle of every segment and the surface is optimised
  again.
- **Non-circular, B-spline:** smooth surface; optionally convex only.
- **User-defined:** a surface drawn by hand is analysed directly.
- **Optimiser:** differential evolution (global) + Nelder-Mead (local); non-circular
  searches are seeded with the critical circle of a quick circular pre-search. Search
  effort: fast / normal / fine.
- **Slope limits:** left and right ranges for the exit and entry points, drawn on the
  ground; optional minimum sliding-mass depth.
- The **computing dialog** reports the method (i/n), the current stage, generation,
  surfaces evaluated / valid / rejected, lowest and last FS, slices, elapsed and estimated
  remaining time, with a time-stamped log. The computation runs in the background and can be
  cancelled at any time.

---

## PDF report

*File → PDF Report* (Ctrl+P) in either window creates a report with:

- cover with project data and a **critical FS card** assessed against a target FS
  (Adequate / Marginal / Inadequate);
- contents, summary, model figure and geometry description;
- material tables, analysis and search settings, loads, supports and facings;
- results table and FS comparison chart, critical surface figures for the global minimum
  and for each method;
- mobilised support forces, tension crack results;
- appendices with slice data and coordinates;
- page headers and footers, "Page n / N", PDF bookmarks.

The sections can be switched on or off; author, checker and company are remembered.

---

## Project files, DXF and scripting

### Project files

Projects are saved as `.slp.json` (format version 3; version 4 when the model uses B-bar
or a SHANSEP OCR profile, so that older releases refuse it instead of ignoring them).
Files from earlier versions (1 and 2)
are converted automatically when opened. A project stores the geometry, materials,
groundwater, loads, supports, facings, search settings, display options and the notes of
both windows.

### DXF

*File → Import DXF / Export DXF* exchanges the 2D geometry. Importing replaces the current
model and can be undone with Ctrl+Z.

| Layer | Content |
|---|---|
| `SS_EXTERNAL` | one closed external boundary (alternatively a single closed polyline on layer `0`) |
| `SS_MATERIAL` | material boundaries |
| `SS_WATER` | one water table polyline |
| `SS_CRACK` | one tension crack polyline |
| `SS_SURFACE` | one user slip surface |
| `SS_SUPPORT` | support lines (export only) |

LINE, LWPOLYLINE, POLYLINE, ARC and SPLINE are read; curves are converted to straight
segments with a 1 cm tolerance. Drawing units are converted to metres (unitless drawings are
taken as metres with a warning); geometry outside z = 0 is rejected and skipped entities are
listed. DXF carries geometry only — use `.slp.json` for materials, loads, supports and
results.

The [**DXF Import Guide**](docs/DXF_Import_Guide.pdf) (PDF; also under *Help*) explains the
layers, supported entities and units, a CAD preparation checklist, what happens after an
import, exporting and every import message with its fix. Start a
drawing from [`docs/DXF_Layer_Template.dxf`](docs/DXF_Layer_Template.dxf), which has every
layer. (The guide was written for the Python release; its
layer rules and import messages still apply.)

### Rhai scripting

*Tools → Rhai Scripting Console* opens an editor for [Rhai](https://rhai.rs) scripts that
build or change the model through the `project` object, for example:

```rust
project = empty_project();
project.set_title("Scripted Layered Cut");
project.set_external([[0, -8], [48, -8], [48, 12], [26, 12], [20, 0], [0, 0]]);
project.clear_materials();
project.add_material("Upper Soil", #{ model: "MC", gamma: 19.0, c: 8.0, phi: 30.0 });
project.assign_material(24.0, 5.0, "Upper Soil");
```

Functions cover the geometry (external boundary, material boundaries, water table, tension
crack, user surface, slope limits), all twelve material models, groundwater, seismic and
methods settings, loads, supports, support patterns and facings, the bundled examples
(`example_names()`) and the project summary. *Load Sample Script…* inserts complete,
commented examples.

- **Apply to Project** runs the script on a copy of the project; if the result validates, it
  replaces the open project as one undoable step, otherwise the project is left unchanged.
- **Inspect (Dry Run)** runs the script and shows its `print` output without changing the
  project.

Scripts run in a sandbox: they cannot access files, the network or other programs, and their
number of operations, call depth and data sizes are limited. Scripts never run when a project
is opened.

Python scripts written for releases up to 2026.7.1 do not run in the Rust version and must be
rewritten in Rhai; the [Python Scripting Tutorial](docs/Python_Scripting_Tutorial.pdf)
describes only the old Python interface.

---

## Bundled examples

The bundled examples are the ACADS verification problems. They are available under
*File → Benchmark Examples (ACADS)*. The same models are in the
[`examples`](examples) folder as project files and can be opened from the command line,
for example `slipsurface2d examples/acads_1a.slp.json`. *File → New* starts an empty project
with one default material (Soil 1, Mohr-Coulomb).

| Example | File | Shows |
|---|---|---|
| ACADS EX1(a) | `acads_1a.slp.json` | ACADS verification problem (homogeneous slope) |
| ACADS EX1(b) — slope with tension crack | `acads_1c.slp.json` | homogeneous slope with a water-filled tension crack (Craig depth 3.814 m); Spencer ref 1.592 |
| ACADS EX1(c) — non-homogeneous slope | `acads_1b.slp.json` | three layers, weak lens; layer starts at the toe |
| ACADS EX1(d) — seismic kh = 0.15 | `acads_1d.slp.json` | the EX1(c) three-layer slope with kh = 0.15; Spencer ref 0.991 |
| ACADS 2(a) — Talbingo critical upstream search | `acads_2a.slp.json` | upstream-face critical-circle search; infinite-slope reference FoS ~1.951 |
| ACADS 2(b) — Talbingo fixed circle | `acads_2b.slp.json` | four-material dry embankment; exact circle (100.3, 291, 278.8); Bishop/Spencer/GLE/Janbu |
| ACADS 3(a) — weak seam + water table | `acads_3a.slp.json` | two materials, 0.5 m weak seam, water table at its base; non-circular Spencer/GLE search |
| ACADS 3(b) — weak seam specified path | `acads_3b.slp.json` | exact four-point noncircular path for a fixed-surface solver control; no critical search |
| ACADS EX4 — weak seam, water table, surcharge | `acads_4.slp.json` | inclined weak seam, piezometric surface and two surcharges; Spencer reference 0.760 (block search), 0.707 (optimized) |
| ACADS EX5 — excavated slope with groundwater | `acads_5.slp.json` | excavated 1:2 slope; water-table approximation, not the published pore-pressure grid |

EX1(b)/(c) display names follow the published ACADS numbering. Their legacy factory
names and filenames are retained: `acads_1b_project` / `acads_1b.slp.json` contain published
EX1(c), while `acads_1c_project` / `acads_1c.slp.json` contain published EX1(b).

---

## Verification

The [2026 ACADS review](docs/ACADS_REVIEW_2026.md) records the corrected EX4
geometry, published problem numbering, method-specific fixed-surface results,
and the remaining limits of search and groundwater comparisons.

The [ACADS Janbu validation](docs/ACADS_JANBU_VALIDATION.md) separates
Janbu Simplified from Janbu Corrected, lists method-matched Slide2 factors,
and verifies published fixed surfaces. Deep-surface Janbu correction is
bounded at its empirical peak; use Spencer/GLE to corroborate unusual
non-circular mechanisms.


A reproducible 29-slice **GeoStudio / Seequent hand-calculation reference**
now checks the Ordinary and Simplified Bishop equilibrium equations and the
existing LE solver independently. In 2026.1.4, Ordinary's pore-pressure
projection for circular moment equilibrium was aligned with the published
`u L cos² α` formulation (non-circular force equilibrium retains `u L`),
and the Bishop pore-water normal-force decomposition was added as a checked
solver relation. See
[GeoStudio Hand Calculations Verification](docs/GEOSTUDIO_HANDCALCS_VERIFICATION.md).

Additional official **SLOPE/W Tutorial** and **Limit Equilibrium Formulation**
examples are now covered by exact published tutorial geometry/material/pore
inputs and solver-level analytical/method tests. Vendor critical-search FS
numbers are labelled **reference-only** until the original solved
circle/search settings are available; no false cross-program equality is
claimed. See
[Additional GeoStudio Verification](docs/GEOSTUDIO_ADDITIONAL_VERIFICATION.md).

**Reference discrepancies:** The [verification discrepancy audit](docs/VERIFICATION_DISCREPANCY_AUDIT.md)
separates Talbingo 2(a) versus 2(b) and provides a read-only diagnostic
for ACADS 3(a) and Borges–Cardoso Case 2. Do not accept very low optimized
FoS without checking the actual surface and support mobilization.

The [ACADS 2(b) Talbingo Dam verification](docs/ACADS_2B_VERIFICATION.md)
adds an exact fixed-circle solver case, without an optimizer search, to check
four methods on the same published surface. The circle is editable under
Surface Options → User-defined → Fixed circle.

The [Borges–Cardoso Case 2 geosynthetic benchmark](docs/BORGES_CARDOSO_CASE2_VERIFICATION.md)
adds a 5-layer reinforced embankment model and a new elevation-dependent
undrained total-stress material (UDG). Published FoS are verification
references, not hardcoded results; global critical-circle matching remains
pending independent analysis.

The [Arai & Tagyo VP15 layered-slope verification note](docs/ARAI_TAGYO_LAYERED_VERIFICATION.md)
provides the circular and non-circular models, material region checks, and
published vendor FoS values. The benchmark global-search match remains
unverified until separately calculated and reviewed.

The [ACADS 3(a) verification note](docs/ACADS_3A_VERIFICATION.md) gives the
exact groundwater/weak-seam geometry and published Spencer/GLE references.
The regression tests check material regions, pore pressures, and a fixed
non-circular diagnostic path; no match of optimized FS is claimed until a
full critical search has been checked.


The verification notes above were prepared with the Python release (2026.7.1). The Rust
workspace has parity tests per crate (`crates/*/tests/*_parity.rs`, run with `cargo test`)
that compare the ported engine with reference values; the Python test suite checked the
engine against reference solutions, among them:

- **ACADS EX1(a):** on the trial circle (20, 28, 28), Bishop 0.9855 ± 0.002. A
  circular search gives Bishop 0.987 ± 0.01 (Slide2 search 0.987 / 0.986 / 0.986).
  Janbu Corrected on the published VP1 circle is 0.990 ± 1%.
- **Planar block:** every force-equilibrium method reproduces the closed-form rigid-block
  solution to 10⁻⁶, with seismic loads, external loads and active and passive anchors
  (a quadratic in F).
- **Hoek & Bray planar sliding with a vertical tension crack** (dry, half full, full): seven
  methods to 10⁻⁶.
- Bishop–GLE moment consistency with loads, passive anchors and crack water; support
  capacity formulas; mirror symmetry; an independent Bishop reference; the infinite slope
  limit; weight = area × γ.
- Tangent consistency of every non-linear strength model, the Barton-Bandis and CNI
  formulas, SHANSEP with the effective vertical stress, and the effect of micro-piles,
  bored piles and geosynthetics on the FS.

---

## Keyboard and mouse reference

| Key / action | Function |
|---|---|
| F5 / F6 | compute / open Interpret |
| F2, middle double-click | zoom all |
| Wheel / middle drag | zoom at cursor / pan |
| F3 / F7 / F8 / F9 | OSNAP / GRID / ORTHO / SNAP |
| F10 | Information Viewer (Interpret) |
| F11 | full screen on / off |
| Ctrl+Z / Ctrl+Y | undo / redo |
| Ctrl+P | PDF report |
| Enter, `c`, Backspace, Esc | finish, close, undo last point, cancel (drawing) |
| Double-click | coordinate table or properties of the picked object |
| Delete | delete the selection |

---

## Development

```bash
cargo check --workspace --all-targets
cargo test --workspace                  # all crates, including the headless GUI tests
cargo test -p ssiq-lem                  # a single crate
cargo clippy --workspace --all-targets
cargo fmt --all
```

The GUI tests (`crates/ssiq-ui/tests/ui_kittest.rs`) run headless with `egui_kittest`.
The optimizer and PDF tests take the longest. GitHub Actions runs `cargo check` and
`cargo test` for the whole workspace on Ubuntu and Windows; pushing a `v*.*.*` tag builds
the release executables for Windows and Linux and attaches them to the GitHub release.

---

## Project layout

```
Cargo.toml             workspace manifest and shared dependency versions
crates/
  ssiq-core/           project model, .slp.json format and migrations, bundled examples, update manifest types
  ssiq-materials/      strength models (Mohr-Coulomb, Hoek-Brown, SHANSEP, Barton-Bandis, CNI, …)
  ssiq-geometry/       slope profile, regions from boundaries, slip surfaces (circle, polyline, B-spline)
  ssiq-lem/            slicing, pore pressure, loads and supports, Bishop / Fellenius, Janbu, Corps,
                       Lowe-Karafiath, Spencer, GLE; text report
  ssiq-optimizer/      critical surface search (differential evolution + Nelder-Mead), FS contour grid,
                       multi-method analysis runner
  ssiq-exchange/       DXF import / export, Rhai scripting, signed update manifests
  ssiq-report/         PDF report, figures and embedded fonts (Source Sans 3, SIL OFL)
  ssiq-ui/             desktop application (eframe / egui): Modeler, Interpret, CAD canvas, dialogs,
                       command line (binary `slipsurface2d`)
examples/              ACADS example projects
docs/                  verification notes, DXF guide and layer template
tests/data/            shared test data
```

---

## Roadmap

SlipSurface2D remains an **independent application**, not a SlipSurfaceIQ
Suite module. Its native CAD modeler, Interpret results, numerical engine,
project files, licenses, source releases and version numbers stay under
this repository. See the [standalone development plan](docs/STANDALONE_DEVELOPMENT_PLAN.md)
for the staged reliability, CAD, solver-verification and release-quality work.

Longer-term research features:

- Probabilistic analysis (Monte Carlo)
- Sarma method
- Back analysis

---

## License

Copyright © 2026 Hasan Deniz Altuntaş.

SlipSurface2D is free software: you can redistribute it and/or modify it under the terms
of the [GNU Affero General Public License](LICENSE) as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later version. If you
modify the program and make it available to users over a network (for example as a server
or web service), the AGPL requires you to offer them the corresponding source code.

The program is distributed in the hope that it will be useful, but **without any warranty**;
without even the implied warranty of merchantability or fitness for a particular purpose.

The executable is built from third-party Rust crates (among them egui / eframe, geo, rhai,
dxf, printpdf, tiny-skia and ed25519-dalek), mostly under the MIT and/or Apache-2.0 licenses;
the complete list with versions is in `Cargo.lock`. The PDF report embeds the Source Sans 3
font (SIL Open Font License 1.1).
