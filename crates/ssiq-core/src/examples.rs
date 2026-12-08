//! Bundled ACADS verification project constructors and legacy alias mapping (`slipsurface.project`).

use crate::geometry::MaterialAssignment;
use crate::loads::{Load, LoadOrientation};
use crate::materials::MaterialSpec;
use crate::math::{Point2, PALETTE};
use crate::methods::LemMethod;
use crate::project::Project;
use crate::settings::{
    FailureDirection, FixedCircle, GroundwaterMethod, NoncircularShape, ProjectSummary,
    SearchEffort, SurfaceType,
};

/// Function pointer constructing a bundled verification `Project`.
pub type ExampleFactory = fn() -> Project;

fn pts(coords: &[[f64; 2]]) -> Vec<Point2> {
    coords.iter().copied().map(Point2::from).collect()
}

fn mk(
    title: &str,
    materials: Vec<MaterialSpec>,
    ext: &[[f64; 2]],
    bounds: &[&[[f64; 2]]],
    wt: Option<&[[f64; 2]]>,
    assigns: &[([f64; 2], &str)],
    method_cfg: Option<(&[LemMethod], usize)>,
) -> Project {
    let mut p = Project {
        summary: ProjectSummary {
            title: title.to_string(),
            ..ProjectSummary::default()
        },
        materials,
        external: pts(ext),
        material_boundaries: bounds.iter().map(|b| pts(b)).collect(),
        water_table: wt.map(pts),
        assignments: assigns
            .iter()
            .map(|(pt, m)| MaterialAssignment::new(Point2::from(*pt), *m))
            .collect(),
        ..Project::default()
    };
    if let Some((ms, ns)) = method_cfg {
        p.methods.methods = ms.to_vec();
        p.methods.n_slices = ns;
    }
    p
}

/// Blank project with one default Mohr-Coulomb material `"Soil 1"` and empty geometry.
pub fn empty_project() -> Project {
    mk(
        "New Project",
        vec![MaterialSpec::default()],
        &[],
        &[],
        None,
        &[],
        None,
    )
}

/// ACADS EX1(a) — homogeneous slope.
pub fn acads_1a_project() -> Project {
    mk(
        "ACADS EX1(a) — homogeneous slope",
        vec![MaterialSpec::mohr_coulomb(
            "Soil 1", 20.0, 20.0, false, 3.0, 19.6, PALETTE[0],
        )],
        &[
            [0.0, -5.0],
            [60.0, -5.0],
            [60.0, 10.0],
            [40.0, 10.0],
            [20.0, 0.0],
            [0.0, 0.0],
        ],
        &[],
        None,
        &[],
        Some((
            &[
                LemMethod::Bishop,
                LemMethod::Spencer,
                LemMethod::Gle,
                LemMethod::JanbuSimplified,
                LemMethod::JanbuCorrected,
            ],
            30,
        )),
    )
}

/// Published ACADS EX1(c) (legacy file identifier `1b`): three layers with a weak lens.
pub fn acads_1b_project() -> Project {
    mk(
        "ACADS EX1(c) — non-homogeneous slope",
        vec![
            MaterialSpec::mohr_coulomb("Soil 1", 19.5, 19.5, false, 0.0, 38.0, PALETTE[0]),
            MaterialSpec::mohr_coulomb("Soil 2", 19.5, 19.5, false, 5.3, 23.0, PALETTE[3]),
            MaterialSpec::mohr_coulomb("Soil 3", 19.5, 19.5, false, 7.2, 20.0, PALETTE[2]),
        ],
        &[
            [20.0, 20.0],
            [70.0, 20.0],
            [70.0, 35.0],
            [50.0, 35.0],
            [30.0, 25.0],
            [20.0, 25.0],
        ],
        &[
            &[
                [30.0, 25.0],
                [40.0, 27.0],
                [50.0, 29.0],
                [54.0, 31.0],
                [70.0, 31.0],
            ],
            &[[40.0, 27.0], [52.0, 24.0], [70.0, 24.0]],
        ],
        None,
        &[
            ([60.0, 33.0], "Soil 1"),
            ([60.0, 27.0], "Soil 2"),
            ([40.0, 22.0], "Soil 3"),
        ],
        Some((
            &[
                LemMethod::Bishop,
                LemMethod::Spencer,
                LemMethod::Gle,
                LemMethod::JanbuSimplified,
                LemMethod::JanbuCorrected,
            ],
            30,
        )),
    )
}

/// Published ACADS EX1(b) (legacy file identifier `1c`): homogeneous slope with water-filled crack.
pub fn acads_1c_project() -> Project {
    let phi = 10.0_f64.to_radians();
    let z0 = 2.0 * 32.0 / 20.0 * ((1.0 + phi.sin()) / (1.0 - phi.sin())).sqrt();
    let mut p = mk(
        "ACADS EX1(b) — slope with tension crack",
        vec![MaterialSpec::mohr_coulomb(
            "Soil 1", 20.0, 20.0, false, 32.0, 10.0, PALETTE[0],
        )],
        &[
            [0.0, -5.0],
            [60.0, -5.0],
            [60.0, 10.0],
            [40.0, 10.0],
            [20.0, 0.0],
            [0.0, 0.0],
        ],
        &[],
        None,
        &[],
        Some((
            &[
                LemMethod::Bishop,
                LemMethod::Spencer,
                LemMethod::Gle,
                LemMethod::JanbuCorrected,
            ],
            40,
        )),
    );
    let y_crack = 10.0 - z0;
    let x_face = 20.0 + 2.0 * y_crack;
    p.tension_crack = Some(vec![
        Point2::new(x_face, y_crack),
        Point2::new(60.0, y_crack),
    ]);
    p.groundwater.crack_water = 1.0;
    p.surfaces.effort = SearchEffort::Fine;
    p
}

/// ACADS EX1(d): three-layer slope with `kh = 0.15`.
pub fn acads_1d_project() -> Project {
    let mut p = acads_1b_project();
    p.summary.title = "ACADS EX1(d) — seismic kh = 0.15".to_string();
    p.methods.methods = vec![
        LemMethod::Bishop,
        LemMethod::Spencer,
        LemMethod::Gle,
        LemMethod::JanbuCorrected,
    ];
    p.seismic.kh = 0.15;
    p
}

/// ACADS 2(b) — Talbingo Dam, specified dry circle.
pub fn acads_2b_project() -> Project {
    let mut p = mk(
        "ACADS 2(b) — Talbingo Dam, specified dry circle",
        vec![
            MaterialSpec::mohr_coulomb("Rockfill", 20.4, 20.4, false, 0.0, 45.0, PALETTE[0]),
            MaterialSpec::mohr_coulomb("Transitions", 20.4, 20.4, false, 0.0, 45.0, PALETTE[3]),
            MaterialSpec::mohr_coulomb("Filter", 20.4, 20.4, false, 0.0, 45.0, PALETTE[1]),
            MaterialSpec::mohr_coulomb("Core", 18.1, 18.1, false, 85.0, 23.0, PALETTE[2]),
        ],
        &[
            [0.0, 0.0],
            [648.0, 0.0],
            [577.9, 31.4],
            [515.0, 65.3],
            [453.4, 97.9],
            [386.9, 130.6],
            [327.6, 162.0],
            [315.5, 162.0],
        ],
        &[
            &[[168.1, 0.0], [302.2, 130.6], [315.5, 162.0]],
            &[[200.7, 0.0], [311.9, 130.6], [319.5, 162.0]],
            &[
                [307.1, 0.0],
                [331.3, 130.6],
                [328.8, 146.1],
                [321.6, 162.0],
            ],
            &[
                [310.7, 0.0],
                [333.7, 130.6],
                [331.3, 146.1],
                [327.6, 162.0],
            ],
            &[[372.4, 0.0], [347.0, 130.6], [327.6, 162.0]],
        ],
        None,
        &[
            ([100.0, 20.0], "Rockfill"),
            ([245.0, 65.0], "Transitions"),
            ([287.0, 65.0], "Core"),
            ([320.7, 65.3], "Filter"),
            ([341.0, 65.0], "Transitions"),
            ([500.0, 65.0], "Rockfill"),
        ],
        Some((
            &[
                LemMethod::Bishop,
                LemMethod::Spencer,
                LemMethod::Gle,
                LemMethod::JanbuCorrected,
            ],
            50,
        )),
    );
    p.groundwater.method = GroundwaterMethod::None;
    p.surfaces.surface_type = SurfaceType::User;
    p.surfaces.search = "none".to_string();
    p.surfaces.user_circle = Some(FixedCircle::new(100.3, 291.0, 278.8));
    p
}

/// ACADS 2(a) — Talbingo Dam, critical upstream circular search.
pub fn acads_2a_project() -> Project {
    let mut p = acads_2b_project();
    p.summary.title = "ACADS 2(a) — Talbingo Dam, dry critical upstream search".to_string();
    p.surfaces.surface_type = SurfaceType::Circular;
    p.surfaces.search = "auto_refine".to_string();
    p.surfaces.user_circle = None;
    p.surfaces.effort = SearchEffort::Fine;
    p.surfaces.left_range = Some([0.0, 315.4]);
    p.surfaces.right_range = Some([0.1, 315.5]);
    p.methods.methods = vec![
        LemMethod::Bishop,
        LemMethod::JanbuSimplified,
        LemMethod::JanbuCorrected,
        LemMethod::Spencer,
        LemMethod::Gle,
    ];
    p
}

/// ACADS 3(a) — water table with weak seam (non-circular search).
pub fn acads_3a_project() -> Project {
    let mut p = mk(
        "ACADS 3(a) — water table with weak seam",
        vec![
            MaterialSpec::mohr_coulomb("Soil 1", 18.84, 18.84, false, 28.5, 20.0, PALETTE[0]),
            MaterialSpec::mohr_coulomb("Soil 2", 18.84, 18.84, false, 0.0, 10.0, PALETTE[3]),
        ],
        &[
            [20.0, 20.0],
            [84.0, 20.0],
            [84.0, 40.0],
            [67.5, 40.0],
            [43.0, 27.75],
            [20.0, 27.75],
        ],
        &[&[[20.0, 27.0], [84.0, 27.0]], &[[20.0, 26.5], [84.0, 26.5]]],
        Some(&[[20.0, 26.5], [84.0, 26.5]]),
        &[
            ([60.0, 32.0], "Soil 1"),
            ([60.0, 26.75], "Soil 2"),
            ([60.0, 23.0], "Soil 1"),
        ],
        Some((
            &[
                LemMethod::Spencer,
                LemMethod::Gle,
                LemMethod::JanbuCorrected,
            ],
            60,
        )),
    );
    p.surfaces.surface_type = SurfaceType::Noncircular;
    p.surfaces.noncircular_shape = NoncircularShape::Polyline;
    p.surfaces.effort = SearchEffort::Fine;
    p.surfaces.n_ctrl = 4;
    p
}

/// ACADS 3(b) — weak seam, specified non-circular path.
pub fn acads_3b_project() -> Project {
    let mut p = acads_3a_project();
    p.summary.title = "ACADS 3(b) — weak seam, specified noncircular path".to_string();
    p.surfaces.surface_type = SurfaceType::User;
    p.surfaces.search = "none".to_string();
    p.surfaces.user_surface = Some(pts(&[
        [41.85, 27.75],
        [44.0, 26.5],
        [63.5, 27.0],
        [73.31, 40.0],
    ]));
    p
}

/// ACADS EX4 — inclined weak seam, water table, and distributed surcharges.
pub fn acads_4_project() -> Project {
    let mut p = acads_3a_project();
    p.summary.title = "ACADS EX4 — weak seam, water table, surcharge".to_string();
    p.external = pts(&[
        [20.0, 15.0],
        [84.0, 15.0],
        [84.0, 40.0],
        [67.5, 40.0],
        [43.0, 27.75],
        [20.0, 27.75],
    ]);
    p.material_boundaries = vec![
        pts(&[[20.0, 18.88], [84.0, 36.8]]),
        pts(&[[20.0, 18.28], [84.0, 36.2]]),
    ];
    p.assignments = vec![
        MaterialAssignment::new(Point2::new(60.0, 36.0), "Soil 1"),
        MaterialAssignment::new(Point2::new(60.0, 29.78), "Soil 2"),
        MaterialAssignment::new(Point2::new(60.0, 22.0), "Soil 1"),
    ];
    p.water_table = Some(pts(&[
        [20.0, 27.75],
        [43.0, 27.75],
        [49.0, 29.8],
        [60.0, 34.0],
        [66.0, 35.8],
        [74.0, 37.6],
        [80.0, 38.4],
        [84.0, 38.4],
    ]));
    p.loads = vec![
        Load::distributed(
            Point2::new(23.0, 27.75),
            Point2::new(43.0, 27.75),
            20.0,
            20.0,
            LoadOrientation::Vertical,
        ),
        Load::distributed(
            Point2::new(70.0, 40.0),
            Point2::new(80.0, 40.0),
            20.0,
            40.0,
            LoadOrientation::Vertical,
        ),
    ];
    p
}

/// ACADS EX5 — excavated 1:2 slope with stabilised groundwater (`left_to_right`).
pub fn acads_5_project() -> Project {
    let mut p = mk(
        "ACADS EX5 — excavated slope with groundwater",
        vec![MaterialSpec::mohr_coulomb(
            "Soil 1", 20.0, 20.0, false, 11.0, 28.0, PALETTE[0],
        )],
        &[
            [0.0, -10.0],
            [80.0, -10.0],
            [80.0, 0.0],
            [50.0, 0.0],
            [30.0, 10.0],
            [0.0, 10.0],
        ],
        &[],
        Some(&[
            [0.0, 6.0],
            [30.0, 6.0],
            [40.0, 3.0],
            [50.0, 0.0],
            [80.0, 0.0],
        ]),
        &[],
        Some((
            &[
                LemMethod::Bishop,
                LemMethod::Spencer,
                LemMethod::Gle,
                LemMethod::JanbuCorrected,
            ],
            40,
        )),
    );
    p.general.failure_direction = FailureDirection::LeftToRight;
    p.surfaces.effort = SearchEffort::Fine;
    p
}

/// All 10 bundled verification examples (`slipsurface.project.EXAMPLES`).
pub const EXAMPLES: &[(&str, ExampleFactory)] = &[
    ("ACADS EX1(a)", acads_1a_project),
    ("ACADS EX1(b) — slope with tension crack", acads_1c_project),
    ("ACADS EX1(c) — non-homogeneous slope", acads_1b_project),
    ("ACADS EX1(d) — seismic kh = 0.15", acads_1d_project),
    (
        "ACADS 2(a) — Talbingo critical upstream search",
        acads_2a_project,
    ),
    ("ACADS 2(b) — Talbingo fixed circle", acads_2b_project),
    ("ACADS 3(a) — weak seam + water table", acads_3a_project),
    ("ACADS 3(b) — weak seam specified path", acads_3b_project),
    (
        "ACADS EX4 — weak seam, water table, surcharge",
        acads_4_project,
    ),
    (
        "ACADS EX5 — excavated slope with groundwater",
        acads_5_project,
    ),
];

/// Pre-2026.5.0 legacy example names (`slipsurface.project.LEGACY_EXAMPLE_NAMES`).
pub const LEGACY_EXAMPLE_NAMES: &[(&str, &str)] = &[
    ("ACADS EX1(b)", "ACADS EX1(c) — non-homogeneous slope"),
    (
        "ACADS EX1(c) — slope with tension crack",
        "ACADS EX1(b) — slope with tension crack",
    ),
];

/// Notice text when a pre-2026.5.0 legacy example name is requested (`None` for current names).
pub fn legacy_example_notice(name: &str) -> Option<String> {
    let (_, new_name) = LEGACY_EXAMPLE_NAMES.iter().find(|(old, _)| *old == name)?;
    Some(format!(
        "Example name '{name}' is from an older release and opens '{new_name}'; the ACADS EX1(b)/(c) names now follow the published numbering."
    ))
}

/// Look up a bundled example project by current or legacy name.
pub fn example_project(name: &str) -> Option<(Project, Option<String>)> {
    let notice = legacy_example_notice(name);
    let target = LEGACY_EXAMPLE_NAMES
        .iter()
        .find(|(old, _)| *old == name)
        .map(|(_, new)| *new)
        .unwrap_or(name);
    let (_, factory) = EXAMPLES.iter().find(|(n, _)| *n == target)?;
    Some((factory(), notice))
}
