//! Slope domain, ground profile, and piezometric water-table geometry.

use geo::orient::Direction;
use geo::{Area, Contains, Coord, LineString, Orient, Point, Polygon};
use ss2d_core::{
    interp_polyline_y, is_strictly_increasing_x, point_segment_distance, BBox, Point2, Project,
    RegionZone,
};

use crate::regions::{
    boundary_geometry, build_regions, is_valid_polygon, representative_interior_point,
    upper_profile, validate_and_extend_water_table, RegionBuildOutput,
};
use crate::{GeometryError, Result};

/// A closed 2D material region (exterior ring + optional interior holes) with an assigned material name.
#[derive(Debug, Clone)]
pub struct Region {
    pub polygon: geo::Polygon<f64>,
    pub material: String,
}

impl Region {
    /// Unsigned planar area of this region (exterior minus any interior holes) [m²].
    #[inline]
    pub fn area(&self) -> f64 {
        self.polygon.unsigned_area()
    }

    /// Strict interior point-in-polygon check.
    #[inline]
    pub fn contains(&self, p: Point2) -> bool {
        self.polygon.contains(&Point::new(p.x, p.y))
    }

    /// Boundary-inclusive point-in-polygon check within `tol`.
    pub fn covers(&self, p: Point2, tol: f64) -> bool {
        if self.contains(p) {
            return true;
        }
        let thresh = tol.max(0.0);
        for ring in std::iter::once(self.polygon.exterior()).chain(self.polygon.interiors().iter())
        {
            for line in ring.lines() {
                let a = Point2::new(line.start.x, line.start.y);
                let b = Point2::new(line.end.x, line.end.y);
                if point_segment_distance(p, a, b).0 <= thresh {
                    return true;
                }
            }
        }
        false
    }

    /// Strictly interior point suitable for labels or topological queries.
    pub fn representative_point(&self) -> Option<Point2> {
        representative_interior_point(&self.polygon)
    }

    /// Convert into pure-data `ss2d_core::RegionZone` (stripping duplicate closing vertices).
    pub fn to_zone(&self) -> RegionZone {
        let strip_ring = |ls: &LineString<f64>| -> Vec<Point2> {
            let s = ls.0.as_slice();
            let len = if s.len() >= 2 && s.first() == s.last() {
                s.len() - 1
            } else {
                s.len()
            };
            s[..len].iter().map(|c| Point2::new(c.x, c.y)).collect()
        };
        RegionZone {
            exterior: strip_ring(self.polygon.exterior()),
            interiors: self.polygon.interiors().iter().map(strip_ring).collect(),
            material: self.material.clone(),
        }
    }
}

/// Complete geometric model of a 2D slope cross-section.
#[derive(Debug, Clone)]
pub struct SlopeGeometry {
    /// Ground surface profile ordered by strictly increasing `x`.
    pub surface: Vec<Point2>,
    /// Partition of the model domain into material regions.
    pub regions: Vec<Region>,
    /// Optional water-table polyline ordered by strictly increasing `x` and extended flat to model edges.
    pub water_table: Option<Vec<Point2>>,
    /// Non-fatal geometry warnings (e.g. dangling material boundaries).
    pub warnings: Vec<String>,
    pub name: String,
}

impl SlopeGeometry {
    pub fn new(
        surface: Vec<Point2>,
        regions: Vec<Region>,
        water_table: Option<Vec<Point2>>,
        name: impl Into<String>,
    ) -> Result<Self> {
        if surface.len() < 2 || !surface.iter().all(|p| p.is_finite()) {
            return Err(GeometryError::InvalidGeometry(
                "surface must be a finite (n>=2, 2) array".to_string(),
            ));
        }
        if !is_strictly_increasing_x(&surface) {
            return Err(GeometryError::InvalidGeometry(
                "surface x-coordinates must be strictly increasing".to_string(),
            ));
        }
        if let Some(wt) = &water_table {
            if wt.len() < 2 || !wt.iter().all(|p| p.is_finite()) {
                return Err(GeometryError::InvalidGeometry(
                    "water_table must be a finite (m>=2, 2) array".to_string(),
                ));
            }
            if !is_strictly_increasing_x(wt) {
                return Err(GeometryError::InvalidGeometry(
                    "water_table x-coordinates must be strictly increasing".to_string(),
                ));
            }
        }
        for r in &regions {
            if !is_valid_polygon(&r.polygon) {
                return Err(GeometryError::InvalidGeometry(format!(
                    "invalid polygon for region '{}'",
                    r.material
                )));
            }
        }
        Ok(Self {
            surface,
            regions,
            water_table,
            warnings: Vec::new(),
            name: name.into(),
        })
    }

    /// Validate `project` and build its complete `SlopeGeometry`.
    pub fn from_project(project: &Project) -> Result<Self> {
        project.validate()?;
        if !project.has_geometry() {
            return Err(GeometryError::InvalidGeometry(
                "No external boundary defined (Boundaries → Add External Boundary).".to_string(),
            ));
        }
        let default_mat = project
            .materials
            .first()
            .map_or("Soil 1", |m| m.name.as_str());
        let mut geom = boundary_geometry(
            &project.external,
            &project.material_boundaries,
            &project.assignments,
            default_mat,
            project.water_table.as_deref(),
            project.name(),
        )?;
        geom.warn_unassigned_regions(project);
        Ok(geom)
    }

    /// Warn about regions that silently took the first material. With a single material defined
    /// there is nothing to choose, so no warning is given.
    fn warn_unassigned_regions(&mut self, project: &Project) {
        if project.materials.len() < 2 {
            return;
        }
        for r in &self.regions {
            if project.assignments.iter().any(|a| r.contains(a.point)) {
                continue;
            }
            let place = r
                .representative_point()
                .map_or(String::new(), |p| format!(" at ({:.2}, {:.2})", p.x, p.y));
            self.warnings.push(format!(
                "The region{place} has no material assignment; the first material, '{}', is used.",
                r.material
            ));
        }
    }

    /// Validate `project` and return both `SlopeGeometry` and the underlying `RegionBuildOutput`
    /// (including `domain` and `clipped_boundaries` for CAD rendering / reporting).
    pub fn from_project_with_details(project: &Project) -> Result<(Self, RegionBuildOutput)> {
        project.validate()?;
        if !project.has_geometry() {
            return Err(GeometryError::InvalidGeometry(
                "No external boundary defined (Boundaries → Add External Boundary).".to_string(),
            ));
        }
        let default_mat = project
            .materials
            .first()
            .map_or("Soil 1", |m| m.name.as_str());
        let built = build_regions(
            &project.external,
            &project.material_boundaries,
            &project.assignments,
            default_mat,
            None,
        )?;
        let surface = upper_profile(&built.domain)?;
        let x0 = surface[0].x;
        let x1 = surface[surface.len() - 1].x;
        let wt = validate_and_extend_water_table(project.water_table.as_deref(), x0, x1)?;
        let mut geom = Self::new(surface, built.regions.clone(), wt, project.name())?;
        geom.warnings.clone_from(&built.warnings);
        geom.warn_unassigned_regions(project);
        Ok((geom, built))
    }

    #[inline]
    pub fn x_min(&self) -> f64 {
        self.surface.first().map_or(0.0, |p| p.x)
    }

    #[inline]
    pub fn x_max(&self) -> f64 {
        self.surface.last().map_or(0.0, |p| p.x)
    }

    /// Total planar area of the model domain (`sum(r.area())`) [m²].
    pub fn domain_area(&self) -> f64 {
        self.regions.iter().map(Region::area).sum()
    }

    #[inline]
    pub fn ground_y(&self, x: f64) -> f64 {
        interp_polyline_y(&self.surface, x)
    }

    /// Central finite-difference ground slope `dy/dx` at `x`.
    #[inline]
    pub fn ground_slope(&self, x: f64, h: f64) -> f64 {
        let step = h.abs().max(1e-12);
        (self.ground_y(x + step) - self.ground_y(x - step)) / (2.0 * step)
    }

    #[inline]
    pub fn water_y(&self, x: f64) -> Option<f64> {
        self.water_table
            .as_deref()
            .map(|wt| interp_polyline_y(wt, x))
    }

    /// Standing ponded water depth `max(water_y(x) - ground_y(x), 0)` at `x` [m].
    #[inline]
    pub fn ponded_depth(&self, x: f64) -> f64 {
        self.water_y(x)
            .map_or(0.0, |wy| (wy - self.ground_y(x)).max(0.0))
    }

    /// True if the water table rises above the ground surface anywhere along the cross-section.
    pub fn has_ponded_water(&self) -> bool {
        let Some(wt) = &self.water_table else {
            return false;
        };
        self.surface
            .iter()
            .chain(wt.iter())
            .any(|p| self.ponded_depth(p.x) > 1e-9)
    }

    /// Locate the region index containing `p`: tries strict interior `contains` first, then
    /// boundary-inclusive `covers` (`1e-9` m).
    pub fn region_index_at(&self, p: Point2) -> Option<usize> {
        if let Some(idx) = self.regions.iter().position(|r| r.contains(p)) {
            return Some(idx);
        }
        let scale = 1.0_f64.max(self.x_max() - self.x_min());
        self.regions.iter().position(|r| r.covers(p, 1e-9 * scale))
    }

    /// Name of the material assigned to the region containing `p`.
    pub fn material_at(&self, p: Point2) -> Option<&str> {
        self.region_index_at(p)
            .map(|i| self.regions[i].material.as_str())
    }

    pub fn bounds(&self) -> BBox {
        let mut bbox = BBox::EMPTY;
        for r in &self.regions {
            for c in r.polygon.exterior().coords() {
                bbox.include_point(Point2::new(c.x, c.y));
            }
        }
        bbox
    }

    /// Extend a user-defined polyline along its end segments until each end rises above the ground
    /// profile.
    pub fn extend_user_polyline(&self, pts: &[Point2]) -> Vec<Point2> {
        if pts.len() < 2 {
            return pts.to_vec();
        }
        // Stable sort by `x` only (`np.argsort(..., kind="stable")`)
        let mut sorted = pts.to_vec();
        sorted.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut out = sorted.clone();

        // Left end (0, 1, x_min) and right end (last, last - 1, x_max)
        let n = sorted.len();
        for (is_left, end_i, nxt_i, limit) in [
            (true, 0usize, 1usize, self.x_min()),
            (false, n - 1, n - 2, self.x_max()),
        ] {
            let p0 = sorted[end_i];
            let p1 = sorted[nxt_i];
            if p0.y > self.ground_y(p0.x) + 1e-9 {
                continue;
            }
            let diff = p0 - p1;
            if diff.x.abs() < 1e-12 {
                continue;
            }
            let d = diff / diff.x.abs();
            let avail = if is_left { p0.x - limit } else { limit - p0.x };
            if avail <= 1e-12 {
                continue;
            }
            for k in 1..400usize {
                let step = avail * (k as f64) / 399.0;
                let q = p0 + d * step;
                if q.y > self.ground_y(q.x) {
                    if is_left {
                        out.insert(0, q);
                    } else {
                        out.push(q);
                    }
                    break;
                }
            }
        }
        out
    }
}

/// Construct a homogeneous single-face slope.
///
/// Toe is at `(toe_x, 0.0)`, crest at `(toe_x + ratio_h_to_v * height, height)`, base at `-depth_below_toe`.
pub fn simple_slope(
    height: f64,
    ratio_h_to_v: f64,
    toe_x: f64,
    left_bench: f64,
    right_bench: f64,
    depth_below_toe: f64,
    material: &str,
) -> Result<SlopeGeometry> {
    if !height.is_finite()
        || !ratio_h_to_v.is_finite()
        || !toe_x.is_finite()
        || !left_bench.is_finite()
        || !right_bench.is_finite()
        || !depth_below_toe.is_finite()
        || height <= 0.0
        || ratio_h_to_v <= 0.0
        || left_bench <= 0.0
        || right_bench <= 0.0
        || depth_below_toe < 0.0
    {
        return Err(GeometryError::InvalidGeometry(
            "height, ratio, and benches must be finite and positive".to_string(),
        ));
    }
    let x0 = toe_x - left_bench;
    let crest_x = toe_x + ratio_h_to_v * height;
    let x1 = crest_x + right_bench;
    let yb = -depth_below_toe;

    let surface = vec![
        Point2::new(x0, 0.0),
        Point2::new(toe_x, 0.0),
        Point2::new(crest_x, height),
        Point2::new(x1, height),
    ];
    let ring = vec![
        Coord { x: x0, y: yb },
        Coord { x: x1, y: yb },
        Coord { x: x1, y: height },
        Coord {
            x: crest_x,
            y: height,
        },
        Coord { x: toe_x, y: 0.0 },
        Coord { x: x0, y: 0.0 },
        Coord { x: x0, y: yb },
    ];
    let poly = Polygon::new(LineString::from(ring), Vec::new()).orient(Direction::Default);
    let name = format!("Simple slope H={height} m, {ratio_h_to_v}H:1V");
    SlopeGeometry::new(
        surface,
        vec![Region {
            polygon: poly,
            material: material.to_string(),
        }],
        None,
        name,
    )
}
