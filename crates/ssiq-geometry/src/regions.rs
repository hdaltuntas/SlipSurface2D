//! Planar region extraction from external boundary, material boundary polylines, and assignment points
//! (`slipsurface.geometry.builder` and `slipsurface.geometry.slope.layered_geometry`).

use std::collections::{HashMap, HashSet, VecDeque};

use geo::orient::Direction;
use geo::{
    Area, BooleanOps, BoundingRect, Contains, Coord, LineString, MultiPolygon, Orient, Point,
    Polygon,
};
use rstar::{RTree, RTreeObject, AABB};
use ssiq_core::{
    is_strictly_increasing_x, point_segment_distance, polyline_length, MaterialAssignment, Point2,
};

use crate::slope::{Region, SlopeGeometry};
use crate::{GeometryError, Result};

/// Output of planar boundary arrangement and region assignment.
#[derive(Debug, Clone)]
pub struct RegionBuildOutput {
    pub domain: geo::Polygon<f64>,
    pub regions: Vec<Region>,
    pub clipped_boundaries: Vec<Vec<Point2>>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
struct IndexedSeg {
    idx: usize,
    a: Point2,
    b: Point2,
    envelope: AABB<[f64; 2]>,
}

impl IndexedSeg {
    fn new(idx: usize, a: Point2, b: Point2, pad: f64) -> Self {
        let min_x = a.x.min(b.x) - pad;
        let min_y = a.y.min(b.y) - pad;
        let max_x = a.x.max(b.x) + pad;
        let max_y = a.y.max(b.y) + pad;
        Self {
            idx,
            a,
            b,
            envelope: AABB::from_corners([min_x, min_y], [max_x, max_y]),
        }
    }
}

impl RTreeObject for IndexedSeg {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        self.envelope
    }
}

/// Signed shoelace area of a ring (closed or open). Positive for CCW, negative for CW.
pub fn ring_signed_area(pts: &[Point2]) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..pts.len() {
        let p = pts[i];
        let q = pts[(i + 1) % pts.len()];
        sum += p.x * q.y - q.x * p.y;
    }
    0.5 * sum
}

/// Triangulate a `geo::Polygon<f64>` (supporting interior holes) via `earcutr`.
///
/// Returns `(vertices, triangles)` where each `[i, j, k]` indexes into `vertices`.
pub fn triangulate_polygon(poly: &Polygon<f64>) -> (Vec<Point2>, Vec<[usize; 3]>) {
    let mut flat: Vec<f64> = Vec::new();
    let mut verts: Vec<Point2> = Vec::new();
    let mut hole_indices: Vec<usize> = Vec::new();

    let ext = poly.exterior().0.as_slice();
    let ext_len = if ext.len() >= 2 && ext.first() == ext.last() {
        ext.len() - 1
    } else {
        ext.len()
    };
    for c in &ext[..ext_len] {
        flat.push(c.x);
        flat.push(c.y);
        verts.push(Point2::new(c.x, c.y));
    }

    for hole in poly.interiors() {
        let h = hole.0.as_slice();
        let h_len = if h.len() >= 2 && h.first() == h.last() {
            h.len() - 1
        } else {
            h.len()
        };
        if h_len >= 3 {
            hole_indices.push(verts.len());
            for c in &h[..h_len] {
                flat.push(c.x);
                flat.push(c.y);
                verts.push(Point2::new(c.x, c.y));
            }
        }
    }

    if verts.len() < 3 {
        return (verts, Vec::new());
    }

    let indices = earcutr::earcut(&flat, &hole_indices, 2).unwrap_or_default();
    let tris = indices.as_chunks::<3>().0.to_vec();
    (verts, tris)
}

/// Compute a point guaranteed to lie strictly inside `poly` (respecting concavity and holes),
/// matching Shapely/GEOS `representative_point()`.
pub fn representative_interior_point(poly: &Polygon<f64>) -> Option<Point2> {
    let rect = poly.bounding_rect()?;
    let mut y_candidates = Vec::new();
    y_candidates.push(0.5 * (rect.min().y + rect.max().y));

    let mut ys: Vec<f64> = poly
        .exterior()
        .coords()
        .chain(poly.interiors().iter().flat_map(|r| r.coords()))
        .map(|c| c.y)
        .collect();
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);
    for w in ys.windows(2) {
        y_candidates.push(0.5 * (w[0] + w[1]));
    }

    for y_scan in y_candidates {
        let mut xs = Vec::new();
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors().iter()) {
            for line in ring.lines() {
                let (y0, y1) = (line.start.y, line.end.y);
                if (y0 <= y_scan && y_scan < y1) || (y1 <= y_scan && y_scan < y0) {
                    let t = (y_scan - y0) / (y1 - y0);
                    xs.push(line.start.x + t * (line.end.x - line.start.x));
                }
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        let mut best_span = 0.0_f64;
        let mut best_x = None;
        for &[x0, x1] in xs.as_chunks::<2>().0 {
            let span = x1 - x0;
            if span > best_span {
                let xm = 0.5 * (x0 + x1);
                if poly.contains(&Point::new(xm, y_scan)) {
                    best_span = span;
                    best_x = Some(xm);
                }
            }
        }
        if let Some(xm) = best_x {
            return Some(Point2::new(xm, y_scan));
        }
    }

    // Fallback: centroid of largest earcut triangle strictly inside `poly`.
    let (verts, tris) = triangulate_polygon(poly);
    let mut best_area = 0.0_f64;
    let mut best_pt = None;
    for [i, j, k] in tris {
        let (a, b, c) = (verts[i], verts[j], verts[k]);
        let area = 0.5 * (b - a).cross(c - a).abs();
        if area > best_area {
            let centroid = Point2::new((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
            if poly.contains(&Point::new(centroid.x, centroid.y)) {
                best_area = area;
                best_pt = Some(centroid);
            }
        }
    }
    best_pt
}

/// Extend an `x`-ordered polyline horizontally to cover `[x0, x1]` (`slipsurface.geometry.builder._extend_flat`).
pub fn extend_flat(line: &[Point2], x0: f64, x1: f64) -> Vec<Point2> {
    if line.is_empty() {
        return Vec::new();
    }
    let mut sorted = line.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut out = Vec::with_capacity(sorted.len() + 2);
    if sorted[0].x > x0 {
        out.push(Point2::new(x0, sorted[0].y));
    }
    out.extend_from_slice(&sorted);
    let last = sorted[sorted.len() - 1];
    if last.x < x1 {
        out.push(Point2::new(x1, last.y));
    }
    out
}

#[inline]
fn round_12(v: f64) -> f64 {
    (v * 1e12).round() * 1e-12
}

/// Extract the upper ground profile of `poly` as a strictly `x`-increasing polyline, rejecting
/// vertical slope faces and overhangs (`slipsurface.geometry.builder.upper_profile`).
pub fn upper_profile(poly: &Polygon<f64>) -> Result<Vec<Point2>> {
    let rect = poly.bounding_rect().ok_or_else(|| {
        GeometryError::InvalidGeometry("The external boundary has zero area.".to_string())
    })?;
    let xmin = rect.min().x;
    let xmax = rect.max().x;
    let ymin = rect.min().y;
    let ymax = rect.max().y;
    let scale = 1.0_f64.max(xmax - xmin).max(ymax - ymin);
    let eps_x = 1e-11 * scale;

    let mut xs: Vec<f64> = poly
        .exterior()
        .coords()
        .map(|c| round_12(c.x).clamp(xmin, xmax))
        .collect();
    xs.sort_by(|a, b| a.total_cmp(b));
    xs.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);

    let ext_coords: Vec<Point2> = poly
        .exterior()
        .coords()
        .map(|c| Point2::new(c.x, c.y))
        .collect();

    let mut profile = Vec::with_capacity(xs.len());
    for &x in &xs {
        let mut max_y = f64::NEG_INFINITY;
        let mut hit = false;
        for &v in &ext_coords {
            if (v.x - x).abs() <= eps_x {
                max_y = max_y.max(v.y);
                hit = true;
            }
        }
        for seg in ext_coords.windows(2) {
            let (p, q) = (seg[0], seg[1]);
            let (lo, hi) = (p.x.min(q.x), p.x.max(q.x));
            if hi - lo > eps_x && x >= lo - eps_x && x <= hi + eps_x {
                let t = ((x - p.x) / (q.x - p.x)).clamp(0.0, 1.0);
                let y = p.y + t * (q.y - p.y);
                max_y = max_y.max(y);
                hit = true;
            }
        }
        if hit && max_y.is_finite() {
            profile.push(Point2::new(x, max_y));
        }
    }

    if profile.len() < 2 || !is_strictly_increasing_x(&profile) {
        return Err(GeometryError::InvalidGeometry(
            "Vertical slope faces and overhangs are not supported. The ground surface must be a continuous profile with increasing x."
                .to_string(),
        ));
    }

    // Midpoint vertical cut validation: between every pair of adjacent vertex abscissae, the
    // vertical slice through `poly` must be a single vertical interval whose top matches the linear chord.
    for pair in profile.windows(2) {
        let (left, right) = (pair[0], pair[1]);
        let xm = 0.5 * (left.x + right.x);
        let mut y_hits = Vec::new();
        for seg in ext_coords.windows(2) {
            let (p, q) = (seg[0], seg[1]);
            if (p.x < xm && xm < q.x) || (q.x < xm && xm < p.x) {
                let t = (xm - p.x) / (q.x - p.x);
                y_hits.push(p.y + t * (q.y - p.y));
            }
        }
        y_hits.sort_by(|a, b| a.total_cmp(b));
        y_hits.dedup_by(|a, b| (*a - *b).abs() <= 1e-11 * scale);
        let expected_top = 0.5 * (left.y + right.y);
        if y_hits.len() != 2 || (y_hits[1] - expected_top).abs() > 1e-10 * scale {
            return Err(GeometryError::InvalidGeometry(
                "Vertical slope faces and overhangs are not supported. The ground surface must be a continuous profile with increasing x."
                    .to_string(),
            ));
        }
    }

    Ok(profile)
}

/// OGC simple-polygon validity check (ring closure, finiteness, positive area, no self-crossings,
/// spikes, or invalid hole intersections).
pub fn is_valid_polygon(poly: &Polygon<f64>) -> bool {
    fn extract_ring(ls: &LineString<f64>) -> Option<Vec<Point2>> {
        let raw = ls.0.as_slice();
        if raw.len() < 4 || !raw.iter().all(|c| c.x.is_finite() && c.y.is_finite()) {
            return None;
        }
        let first = raw[0];
        let last = raw[raw.len() - 1];
        if (first.x - last.x).hypot(first.y - last.y) > 1e-12 {
            return None;
        }
        let pts: Vec<Point2> = raw[..raw.len() - 1]
            .iter()
            .map(|c| Point2::new(c.x, c.y))
            .collect();
        if pts.len() < 3 {
            return None;
        }
        for i in 0..pts.len() {
            if pts[i].distance_to(pts[(i + 1) % pts.len()]) <= 1e-15 {
                return None;
            }
        }
        if ring_signed_area(&pts).abs() <= 1e-15 {
            return None;
        }
        Some(pts)
    }

    fn is_simple_ring(pts: &[Point2], eps: f64) -> bool {
        let m = pts.len();
        // Check adjacent edges for 180-degree fold-back spikes.
        for i in 0..m {
            let a = pts[i];
            let b = pts[(i + 1) % m];
            let c = pts[(i + 2) % m];
            let ba = a - b;
            let bc = c - b;
            let prod = ba.length() * bc.length();
            if prod <= 1e-30 {
                return false;
            }
            if ba.dot(bc) > 0.0 && ba.cross(bc).abs() <= eps * prod {
                return false;
            }
        }
        let segs: Vec<IndexedSeg> = (0..m)
            .map(|i| IndexedSeg::new(i, pts[i], pts[(i + 1) % m], eps))
            .collect();
        let tree = RTree::bulk_load(segs.clone());
        for s1 in &segs {
            let i = s1.idx;
            for s2 in tree.locate_in_envelope_intersecting(&s1.envelope) {
                let j = s2.idx;
                if j <= i || (i + 1) % m == j || (j + 1) % m == i {
                    continue;
                }
                if ssiq_core::segment_intersection(s1.a, s1.b, s2.a, s2.b).is_some() {
                    return false;
                }
                if point_segment_distance(s1.a, s2.a, s2.b).0 <= eps
                    || point_segment_distance(s1.b, s2.a, s2.b).0 <= eps
                    || point_segment_distance(s2.a, s1.a, s1.b).0 <= eps
                    || point_segment_distance(s2.b, s1.a, s1.b).0 <= eps
                {
                    return false;
                }
            }
        }
        true
    }

    let Some(ext_pts) = extract_ring(poly.exterior()) else {
        return false;
    };
    let Some(rect) = poly.bounding_rect() else {
        return false;
    };
    let scale = 1.0_f64
        .max(rect.max().x - rect.min().x)
        .max(rect.max().y - rect.min().y);
    let eps = 1e-11 * scale;

    if !is_simple_ring(&ext_pts, eps) {
        return false;
    }

    if poly.interiors().is_empty() {
        return poly.unsigned_area() > 1e-15;
    }

    let ext_shell = Polygon::new(poly.exterior().clone(), Vec::new());
    let mut hole_polys = Vec::with_capacity(poly.interiors().len());
    let mut hole_rings = Vec::with_capacity(poly.interiors().len());
    for hole_ls in poly.interiors() {
        let Some(h_pts) = extract_ring(hole_ls) else {
            return false;
        };
        if !is_simple_ring(&h_pts, eps) {
            return false;
        }
        let h_poly = Polygon::new(hole_ls.clone(), Vec::new());
        let Some(rep) = representative_interior_point(&h_poly) else {
            return false;
        };
        if !ext_shell.contains(&Point::new(rep.x, rep.y)) {
            return false;
        }
        // Hole segments cannot cross or collinearly overlap exterior segments.
        for i in 0..h_pts.len() {
            let (ha, hb) = (h_pts[i], h_pts[(i + 1) % h_pts.len()]);
            let h_mid = ha.lerp(hb, 0.5);
            if !ext_shell.contains(&Point::new(h_mid.x, h_mid.y)) {
                return false;
            }
            for j in 0..ext_pts.len() {
                let (ea, eb) = (ext_pts[j], ext_pts[(j + 1) % ext_pts.len()]);
                if let Some(p) = ssiq_core::segment_intersection(ha, hb, ea, eb) {
                    let at_endpoint = (p.distance_to(ha) <= eps || p.distance_to(hb) <= eps)
                        && (p.distance_to(ea) <= eps || p.distance_to(eb) <= eps);
                    if !at_endpoint {
                        return false;
                    }
                }
            }
        }
        hole_polys.push((h_poly, rep));
        hole_rings.push(h_pts);
    }

    // Holes must be pairwise interior-disjoint and not nested.
    for i in 0..hole_polys.len() {
        for j in 0..hole_polys.len() {
            if i == j {
                continue;
            }
            if hole_polys[i].0.contains(&Point::new(hole_polys[j].1.x, hole_polys[j].1.y)) {
                return false;
            }
            if j > i {
                for a_idx in 0..hole_rings[i].len() {
                    let (a0, a1) = (
                        hole_rings[i][a_idx],
                        hole_rings[i][(a_idx + 1) % hole_rings[i].len()],
                    );
                    for b_idx in 0..hole_rings[j].len() {
                        let (b0, b1) = (
                            hole_rings[j][b_idx],
                            hole_rings[j][(b_idx + 1) % hole_rings[j].len()],
                        );
                        if let Some(p) = ssiq_core::segment_intersection(a0, a1, b0, b1) {
                            let at_endpoint = (p.distance_to(a0) <= eps || p.distance_to(a1) <= eps)
                                && (p.distance_to(b0) <= eps || p.distance_to(b1) <= eps);
                            if !at_endpoint {
                                return false;
                            }
                        }
                    }
                }
            }
        }
    }

    poly.unsigned_area() > 1e-15
}

fn validate_and_build_domain(external: &[Point2]) -> Result<Polygon<f64>> {
    if external.len() < 3 || !external.iter().all(|p| p.is_finite()) {
        return Err(GeometryError::InvalidGeometry(
            "The external boundary must have at least 3 vertices.".to_string(),
        ));
    }

    let mut coords: Vec<Coord<f64>> = Vec::with_capacity(external.len() + 1);
    for p in external {
        let c = Coord { x: p.x, y: p.y };
        if coords
            .last()
            .is_none_or(|prev| (prev.x - c.x).hypot(prev.y - c.y) > 1e-15)
        {
            coords.push(c);
        }
    }
    if coords.len() >= 2 {
        let first = coords[0];
        let last = coords[coords.len() - 1];
        if (first.x - last.x).hypot(first.y - last.y) <= 1e-15 {
            coords.pop();
        }
    }
    if coords.len() < 3 {
        return Err(GeometryError::InvalidGeometry(
            "The external boundary has zero area.".to_string(),
        ));
    }
    let first = coords[0];
    coords.push(first);

    let poly = Polygon::new(LineString::from(coords), Vec::new());
    if !is_valid_polygon(&poly) {
        return Err(GeometryError::InvalidGeometry(
            "The external boundary intersects itself (invalid polygon).".to_string(),
        ));
    }
    if poly.unsigned_area() <= 0.0 {
        return Err(GeometryError::InvalidGeometry(
            "The external boundary has zero area.".to_string(),
        ));
    }
    Ok(poly.orient(Direction::Default))
}

fn closest_point_on_ring(ring: &LineString<f64>, p: Point2) -> (f64, Point2) {
    let mut best_dist = f64::INFINITY;
    let mut best_pt = p;
    for line in ring.lines() {
        let a = Point2::new(line.start.x, line.start.y);
        let b = Point2::new(line.end.x, line.end.y);
        let (dist, proj, _) = point_segment_distance(p, a, b);
        if dist < best_dist {
            best_dist = dist;
            best_pt = proj;
        }
    }
    (best_dist, best_pt)
}

/// Snap polyline endpoints lying within `tol` of `domain.exterior()` onto the boundary and push
/// them `0.5 * tol` outside, applying the concave-corner vertex snap rule when both directions
/// stay strictly inside `domain` (`slipsurface.geometry.builder._attach_ends`).
fn attach_ends(ml: &[Point2], domain: &Polygon<f64>, tol: f64) -> Vec<Point2> {
    let mut out = ml.to_vec();
    if out.len() < 2 {
        return out;
    }
    let ext = domain.exterior();
    let ext_verts: Vec<Point2> = ext.coords().map(|c| Point2::new(c.x, c.y)).collect();

    let last_idx = out.len() - 1;
    for (end_idx, prev_idx) in [(0usize, 1usize), (last_idx, last_idx - 1)] {
        let p = out[end_idx];
        let prev = out[prev_idx];
        let (dist, q) = closest_point_on_ring(ext, p);
        if dist <= tol {
            let delta = p - prev;
            let n = delta.length();
            let d = if n > 0.0 { delta / n } else { Point2::ZERO };

            let mut cand = q + d * (tol * 0.5);
            if domain.contains(&Point::new(cand.x, cand.y)) {
                cand = q - d * (tol * 0.5);
            }
            if domain.contains(&Point::new(cand.x, cand.y)) {
                // Concave corner (e.g. ACADS EX1(c) toe): both directions stay strictly inside.
                // Snap directly onto the nearest boundary vertex if within `tol`, else `q`.
                let mut best_v = q;
                let mut best_vd = f64::INFINITY;
                for &v in &ext_verts {
                    let vd = v.distance_to(q);
                    if vd < best_vd {
                        best_vd = vd;
                        best_v = v;
                    }
                }
                cand = if best_vd <= tol { best_v } else { q };
            }
            out[end_idx] = cand;
        }
    }
    out
}

/// Clip an attached material polyline against the closed polygon `domain`, returning all maximal
/// interior/on-boundary polyline pieces (`LineString(ml).intersection(domain)`).
fn clip_polyline_to_domain(ml: &[Point2], domain: &Polygon<f64>, eps: f64) -> Vec<Vec<Point2>> {
    let ext = domain.exterior();
    let ext_segs: Vec<(Point2, Point2)> = ext
        .lines()
        .map(|l| {
            (
                Point2::new(l.start.x, l.start.y),
                Point2::new(l.end.x, l.end.y),
            )
        })
        .collect();

    let mut pieces: Vec<Vec<Point2>> = Vec::new();
    let mut current: Vec<Point2> = Vec::new();

    for w in ml.windows(2) {
        let (a, b) = (w[0], w[1]);
        let seg_len = a.distance_to(b);
        if seg_len <= eps {
            continue;
        }
        let mut ts = vec![0.0_f64, 1.0_f64];
        let r = b - a;
        for &(c, d) in &ext_segs {
            let s = d - c;
            let den = r.cross(s);
            if den.abs() > 1e-12 * seg_len * s.length().max(1e-12) {
                let ca = c - a;
                let t = ca.cross(s) / den;
                let u = ca.cross(r) / den;
                if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
                    ts.push(t.clamp(0.0, 1.0));
                }
            }
            let (dc, _, tc) = point_segment_distance(c, a, b);
            if dc <= eps {
                ts.push(tc);
            }
            let (dd, _, td) = point_segment_distance(d, a, b);
            if dd <= eps {
                ts.push(td);
            }
        }
        ts.sort_by(|x, y| x.total_cmp(y));
        ts.dedup_by(|x, y| (*x - *y).abs() * seg_len <= eps);

        for tw in ts.windows(2) {
            let (t0, t1) = (tw[0], tw[1]);
            let p0 = a.lerp(b, t0);
            let p1 = a.lerp(b, t1);
            if p0.distance_to(p1) <= eps {
                continue;
            }
            let mid = a.lerp(b, 0.5 * (t0 + t1));
            let (dist_ext, _) = closest_point_on_ring(ext, mid);
            let inside_or_boundary =
                domain.contains(&Point::new(mid.x, mid.y)) || dist_ext <= 10.0 * eps;
            if inside_or_boundary {
                if let Some(&last) = current.last() {
                    if last.distance_to(p0) <= 10.0 * eps {
                        current.push(p1);
                    } else {
                        if polyline_length(&current) > eps {
                            pieces.push(std::mem::take(&mut current));
                        } else {
                            current.clear();
                        }
                        current.push(p0);
                        current.push(p1);
                    }
                } else {
                    current.push(p0);
                    current.push(p1);
                }
            } else if !current.is_empty() {
                if polyline_length(&current) > eps {
                    pieces.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
            }
        }
    }

    if polyline_length(&current) > eps {
        pieces.push(current);
    }
    pieces
}

/// Pairwise segment noding + planar DCEL minimal-face extraction with hole assignment, matching
/// `shapely.ops.polygonize(shapely.ops.unary_union(lines))`.
fn polygonize_planar(
    raw_segments: &[(Point2, Point2)],
    eps_node: f64,
    min_area: f64,
    domain: &Polygon<f64>,
) -> Vec<Polygon<f64>> {
    let segs: Vec<(Point2, Point2)> = raw_segments
        .iter()
        .copied()
        .filter(|(a, b)| a.distance_to(*b) > eps_node)
        .collect();
    if segs.is_empty() {
        return vec![domain.clone()];
    }

    // 1. Spatial R-tree index of segments for pairwise intersection & T-junction splitting.
    let indexed: Vec<IndexedSeg> = segs
        .iter()
        .enumerate()
        .map(|(idx, &(a, b))| IndexedSeg::new(idx, a, b, eps_node))
        .collect();
    let tree = RTree::bulk_load(indexed.clone());

    let mut split_ts: Vec<Vec<f64>> = vec![vec![0.0, 1.0]; segs.len()];
    for item in &indexed {
        let i = item.idx;
        let (a, b) = (item.a, item.b);
        let r = b - a;
        let len_r = r.length();
        for cand in tree.locate_in_envelope_intersecting(&item.envelope) {
            let j = cand.idx;
            if j <= i {
                continue;
            }
            let (c, d) = (cand.a, cand.b);
            let s = d - c;
            let len_s = s.length();
            let den = r.cross(s);
            if den.abs() > 1e-12 * len_r * len_s {
                let ca = c - a;
                let t = ca.cross(s) / den;
                let u = ca.cross(r) / den;
                let tc = t.clamp(0.0, 1.0);
                let uc = u.clamp(0.0, 1.0);
                let pt_ab = a.lerp(b, tc);
                let pt_cd = c.lerp(d, uc);
                if pt_ab.distance_to(pt_cd) <= eps_node {
                    split_ts[i].push(tc);
                    split_ts[j].push(uc);
                }
            }
            // Endpoint projections handle T-junctions and collinear overlaps cleanly.
            let (dc, _, tc) = point_segment_distance(c, a, b);
            if dc <= eps_node {
                split_ts[i].push(tc);
            }
            let (dd, _, td) = point_segment_distance(d, a, b);
            if dd <= eps_node {
                split_ts[i].push(td);
            }
            let (da, _, ua) = point_segment_distance(a, c, d);
            if da <= eps_node {
                split_ts[j].push(ua);
            }
            let (db, _, ub) = point_segment_distance(b, c, d);
            if db <= eps_node {
                split_ts[j].push(ub);
            }
        }
    }

    // 2. Snap split points into canonical vertices `verts` within `eps_node`.
    let mut verts: Vec<Point2> = Vec::new();
    let inv_cell = 1.0 / (eps_node * 2.0).max(1e-15);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();

    let mut intern_vertex = |p: Point2| -> usize {
        let gx = (p.x * inv_cell).floor() as i64;
        let gy = (p.y * inv_cell).floor() as i64;
        let mut best_id = None;
        let mut best_d = eps_node;
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(bucket) = grid.get(&(gx + dx, gy + dy)) {
                    for &vid in bucket {
                        let dist = verts[vid].distance_to(p);
                        if dist <= best_d {
                            best_d = dist;
                            best_id = Some(vid);
                        }
                    }
                }
            }
        }
        if let Some(id) = best_id {
            id
        } else {
            let id = verts.len();
            verts.push(p);
            grid.entry((gx, gy)).or_default().push(id);
            id
        }
    };

    // Pre-register original endpoints first so exact input coordinates anchor clusters.
    for &(a, b) in &segs {
        intern_vertex(a);
        intern_vertex(b);
    }

    let mut edge_set: HashSet<(usize, usize)> = HashSet::new();
    for (i, &(a, b)) in segs.iter().enumerate() {
        let len_ab = a.distance_to(b);
        let ts = &mut split_ts[i];
        ts.sort_by(|x, y| x.total_cmp(y));
        ts.dedup_by(|x, y| (*x - *y).abs() * len_ab <= 0.25 * eps_node);
        let mut prev_v = intern_vertex(a.lerp(b, ts[0]));
        for &t in &ts[1..] {
            let cur_v = intern_vertex(a.lerp(b, t));
            if cur_v != prev_v {
                let e = if prev_v < cur_v {
                    (prev_v, cur_v)
                } else {
                    (cur_v, prev_v)
                };
                edge_set.insert(e);
                prev_v = cur_v;
            }
        }
    }

    // 3. Secondary pass: split any edge that an interned vertex lies within `eps_node` of.
    for _pass in 0..4 {
        let current_edges: Vec<(usize, usize)> = edge_set.iter().copied().collect();
        let mut changed = false;
        for (u, v) in current_edges {
            let (pu, pv) = (verts[u], verts[v]);
            let min_x = pu.x.min(pv.x) - eps_node;
            let max_x = pu.x.max(pv.x) + eps_node;
            let min_y = pu.y.min(pv.y) - eps_node;
            let max_y = pu.y.max(pv.y) + eps_node;

            let mut mid_splits: Vec<(f64, usize)> = Vec::new();
            for (vid, &pw) in verts.iter().enumerate() {
                if vid == u || vid == v {
                    continue;
                }
                if pw.x < min_x || pw.x > max_x || pw.y < min_y || pw.y > max_y {
                    continue;
                }
                let (dist, _, t) = point_segment_distance(pw, pu, pv);
                if dist <= eps_node && t > 0.0 && t < 1.0 {
                    mid_splits.push((t, vid));
                }
            }
            if !mid_splits.is_empty() {
                changed = true;
                edge_set.remove(&(u, v));
                mid_splits.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut prev = u;
                for (_, wid) in mid_splits {
                    if wid != prev {
                        let e = if prev < wid { (prev, wid) } else { (wid, prev) };
                        edge_set.insert(e);
                        prev = wid;
                    }
                }
                if prev != v {
                    let e = if prev < v { (prev, v) } else { (v, prev) };
                    edge_set.insert(e);
                }
            }
        }
        if !changed {
            break;
        }
    }

    // 4. Iteratively prune degree-1 dangles and bridge cut-edges, then extract half-edge cycles.
    let mut active_edges: Vec<(usize, usize)> = edge_set.into_iter().collect();
    active_edges.sort_unstable();

    let face_cycles: Vec<Vec<usize>> = loop {
        // Prune degree-1 vertices
        let n_v = verts.len();
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n_v];
        let mut alive = vec![true; active_edges.len()];
        for (ei, &(u, v)) in active_edges.iter().enumerate() {
            adj[u].push(ei);
            adj[v].push(ei);
        }
        let mut deg: Vec<usize> = adj.iter().map(Vec::len).collect();
        let mut queue: VecDeque<usize> = (0..n_v).filter(|&v| deg[v] == 1).collect();
        while let Some(v) = queue.pop_front() {
            if deg[v] != 1 {
                continue;
            }
            for &ei in &adj[v] {
                if alive[ei] {
                    alive[ei] = false;
                    let (a, b) = active_edges[ei];
                    let other = if a == v { b } else { a };
                    deg[v] = deg[v].saturating_sub(1);
                    deg[other] = deg[other].saturating_sub(1);
                    if deg[other] == 1 {
                        queue.push_back(other);
                    }
                }
            }
        }

        let pruned: Vec<(usize, usize)> = active_edges
            .iter()
            .enumerate()
            .filter_map(|(ei, &e)| alive[ei].then_some(e))
            .collect();
        active_edges = pruned;
        if active_edges.is_empty() {
            break Vec::new();
        }

        // Build planar half-edges: `2*ei` is `u -> v`, `2*ei + 1` is `v -> u`.
        let n_he = active_edges.len() * 2;
        let mut he_src = vec![0usize; n_he];
        let mut he_dst = vec![0usize; n_he];
        let mut outgoing: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n_v];

        for (ei, &(u, v)) in active_edges.iter().enumerate() {
            let h0 = 2 * ei;
            let h1 = 2 * ei + 1;
            he_src[h0] = u;
            he_dst[h0] = v;
            he_src[h1] = v;
            he_dst[h1] = u;
            let ang_uv = (verts[v].y - verts[u].y).atan2(verts[v].x - verts[u].x);
            let ang_vu = (verts[u].y - verts[v].y).atan2(verts[u].x - verts[v].x);
            outgoing[u].push((h0, ang_uv));
            outgoing[v].push((h1, ang_vu));
        }

        for list in &mut outgoing {
            list.sort_by(|a, b| a.1.total_cmp(&b.1));
        }

        // Next half-edge turning maximally clockwise at `dst` traces minimal CCW left-hand faces.
        let mut next_he = vec![0usize; n_he];
        for h in 0..n_he {
            let dst = he_dst[h];
            let twin = h ^ 1;
            let list = &outgoing[dst];
            let pos = list
                .iter()
                .position(|&(id, _)| id == twin)
                .expect("twin half-edge registered at destination vertex");
            let next_pos = if pos == 0 { list.len() - 1 } else { pos - 1 };
            next_he[h] = list[next_pos].0;
        }

        let mut cycle_of = vec![usize::MAX; n_he];
        let mut cycles: Vec<Vec<usize>> = Vec::new();
        for start in 0..n_he {
            if cycle_of[start] != usize::MAX {
                continue;
            }
            let cid = cycles.len();
            let mut v_seq = Vec::new();
            let mut cur = start;
            while cycle_of[cur] == usize::MAX {
                cycle_of[cur] = cid;
                v_seq.push(he_src[cur]);
                cur = next_he[cur];
            }
            cycles.push(v_seq);
        }

        // Any undirected edge whose two half-edges belong to the same cycle is a bridge (cut-edge).
        let mut has_bridge = false;
        let mut keep_edges = Vec::with_capacity(active_edges.len());
        for (ei, &e) in active_edges.iter().enumerate() {
            if cycle_of[2 * ei] == cycle_of[2 * ei + 1] {
                has_bridge = true;
            } else {
                keep_edges.push(e);
            }
        }
        if has_bridge {
            active_edges = keep_edges;
            continue;
        }
        break cycles;
    };

    if face_cycles.is_empty() {
        return vec![domain.clone()];
    }

    // 5. Decompose vertex-pinched cycles into simple rings and classify CCW faces vs CW hole rings.
    let mut ccw_faces: Vec<(Vec<Point2>, f64)> = Vec::new();
    let mut cw_holes: Vec<(Vec<Point2>, f64)> = Vec::new();
    let mut pos_in_stack: Vec<Option<usize>> = vec![None; verts.len()];

    for cyc in face_cycles {
        if cyc.len() < 3 {
            continue;
        }
        let mut stack: Vec<usize> = Vec::with_capacity(cyc.len());
        let mut sub_rings: Vec<Vec<usize>> = Vec::new();

        for &v in &cyc {
            if let Some(idx) = pos_in_stack[v] {
                let sub: Vec<usize> = stack[idx..].to_vec();
                for &rem in &stack[idx + 1..] {
                    pos_in_stack[rem] = None;
                }
                stack.truncate(idx + 1);
                if sub.len() >= 3 {
                    sub_rings.push(sub);
                }
            } else {
                pos_in_stack[v] = Some(stack.len());
                stack.push(v);
            }
        }
        for &rem in &stack {
            pos_in_stack[rem] = None;
        }
        if stack.len() >= 3 {
            sub_rings.push(stack);
        }

        for ring_ids in sub_rings {
            let pts: Vec<Point2> = ring_ids.into_iter().map(|id| verts[id]).collect();
            let sa = ring_signed_area(&pts);
            if sa > min_area {
                ccw_faces.push((pts, sa));
            } else if sa < -min_area {
                cw_holes.push((pts, -sa));
            }
        }
    }

    if ccw_faces.is_empty() {
        return vec![domain.clone()];
    }

    // 6. Build outer face polygons and attach any enclosed CW island shells as interior holes.
    let face_shells: Vec<Polygon<f64>> = ccw_faces
        .iter()
        .map(|(pts, _)| points_to_polygon(pts, Vec::new()))
        .collect();
    let mut assigned_holes: Vec<Vec<LineString<f64>>> = vec![Vec::new(); ccw_faces.len()];

    for (h_pts, h_area) in &cw_holes {
        let mut rev = h_pts.clone();
        rev.reverse();
        let hole_poly = points_to_polygon(&rev, Vec::new());
        let Some(rep) = representative_interior_point(&hole_poly) else {
            continue;
        };
        let rep_geo = Point::new(rep.x, rep.y);

        let mut best_face: Option<(usize, f64)> = None;
        for (fi, (_, f_area)) in ccw_faces.iter().enumerate() {
            if *f_area > *h_area + min_area
                && face_shells[fi].contains(&rep_geo)
                && best_face.is_none_or(|(_, best_a)| *f_area < best_a)
            {
                best_face = Some((fi, *f_area));
            }
        }
        if let Some((fi, _)) = best_face {
            assigned_holes[fi].push(points_to_closed_linestring(h_pts));
        }
    }

    // 7. Filter faces strictly inside `domain` with area > `min_area`.
    let mut valid_polys = Vec::new();
    for (fi, (ext_pts, _)) in ccw_faces.into_iter().enumerate() {
        let poly = Polygon::new(
            points_to_closed_linestring(&ext_pts),
            std::mem::take(&mut assigned_holes[fi]),
        )
        .orient(Direction::Default);
        if poly.unsigned_area() <= min_area {
            continue;
        }
        if let Some(rep) = representative_interior_point(&poly) {
            if domain.contains(&Point::new(rep.x, rep.y)) {
                valid_polys.push(poly);
            }
        }
    }

    if valid_polys.is_empty() {
        vec![domain.clone()]
    } else {
        valid_polys
    }
}

fn points_to_closed_linestring(pts: &[Point2]) -> LineString<f64> {
    let mut coords: Vec<Coord<f64>> = pts.iter().map(|p| Coord { x: p.x, y: p.y }).collect();
    if let Some(&first) = coords.first() {
        if coords.last() != Some(&first) {
            coords.push(first);
        }
    }
    LineString::from(coords)
}

fn points_to_polygon(ext: &[Point2], holes: Vec<LineString<f64>>) -> Polygon<f64> {
    Polygon::new(points_to_closed_linestring(ext), holes)
}

/// Report material boundaries (or portions thereof) inside `domain` that do not lie along any
/// extracted region edge (`slipsurface.geometry.builder._dangling_messages`).
fn dangling_messages(
    inside_parts: &[Vec<Vec<Point2>>],
    polys: &[Polygon<f64>],
    tol: f64,
) -> Vec<String> {
    let mut edge_segs: Vec<IndexedSeg> = Vec::new();
    let buf = 0.25 * tol;
    for poly in polys {
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors().iter()) {
            for line in ring.lines() {
                let a = Point2::new(line.start.x, line.start.y);
                let b = Point2::new(line.end.x, line.end.y);
                if a.distance_to(b) > 1e-15 {
                    let idx = edge_segs.len();
                    edge_segs.push(IndexedSeg::new(idx, a, b, buf));
                }
            }
        }
    }
    let tree = RTree::bulk_load(edge_segs);

    let near_any_edge = |p: Point2| -> bool {
        let env = AABB::from_point([p.x, p.y]);
        for seg in tree.locate_in_envelope_intersecting(&env) {
            if point_segment_distance(p, seg.a, seg.b).0 <= buf {
                return true;
            }
        }
        false
    };

    let mut warnings = Vec::new();
    let step_target = (0.05 * tol).max(1e-6);
    for (i, parts) in inside_parts.iter().enumerate() {
        let mut loose = 0.0_f64;
        for poly_line in parts {
            for w in poly_line.windows(2) {
                let (a, b) = (w[0], w[1]);
                let seg_len = a.distance_to(b);
                if seg_len <= 1e-12 {
                    continue;
                }
                let mid = a.lerp(b, 0.5);
                if near_any_edge(a) && near_any_edge(b) && near_any_edge(mid) {
                    continue;
                }
                let n_sub = ((seg_len / step_target).ceil() as usize).clamp(16, 2048);
                let ds = seg_len / (n_sub as f64);
                for k in 0..n_sub {
                    let t = (k as f64 + 0.5) / (n_sub as f64);
                    if !near_any_edge(a.lerp(b, t)) {
                        loose += ds;
                    }
                }
            }
        }
        if loose > 2.0 * tol {
            warnings.push(format!(
                "Material boundary {} does not divide a region ({loose:.2} m of it is loose): its ends must reach the external boundary or another material boundary.",
                i + 1
            ));
        }
    }
    warnings
}

/// Build planar material regions from an external polygon, internal material polylines, and assignments
/// (`slipsurface/geometry/builder.py::build_regions`).
pub fn build_regions(
    external: &[Point2],
    material_lines: &[Vec<Point2>],
    assignments: &[MaterialAssignment],
    default_material: &str,
    snap_tol: Option<f64>,
) -> Result<RegionBuildOutput> {
    let domain = validate_and_build_domain(external)?;
    let rect = domain.bounding_rect().ok_or_else(|| {
        GeometryError::InvalidGeometry("The external boundary has zero area.".to_string())
    })?;
    let size = (rect.max().x - rect.min().x).max(rect.max().y - rect.min().y);
    let tol = snap_tol.unwrap_or(2e-3 * size);
    let scale = size.max(1.0);
    let eps_node = 1e-9 * scale;
    let domain_area = domain.unsigned_area();
    let min_area = (1e-9 * domain_area).max(1e-6_f64.min(1e-6 * domain_area));

    let mut raw_segments: Vec<(Point2, Point2)> = domain
        .exterior()
        .lines()
        .map(|l| {
            (
                Point2::new(l.start.x, l.start.y),
                Point2::new(l.end.x, l.end.y),
            )
        })
        .collect();

    let mut clipped_boundaries: Vec<Vec<Point2>> = Vec::new();
    let mut inside_parts: Vec<Vec<Vec<Point2>>> = Vec::with_capacity(material_lines.len());

    for (i, ml) in material_lines.iter().enumerate() {
        if ml.len() < 2 || !ml.iter().all(|p| p.is_finite()) {
            return Err(GeometryError::InvalidGeometry(format!(
                "Material boundary {}: at least 2 points required.",
                i + 1
            )));
        }
        let attached = attach_ends(ml, &domain, tol);
        for w in attached.windows(2) {
            raw_segments.push((w[0], w[1]));
        }
        let pieces = clip_polyline_to_domain(&attached, &domain, eps_node);
        for piece in &pieces {
            if polyline_length(piece) > 0.0 {
                clipped_boundaries.push(piece.clone());
            }
        }
        inside_parts.push(pieces);
    }

    let polys = if material_lines.is_empty() {
        vec![domain.clone()]
    } else {
        polygonize_planar(&raw_segments, eps_node, min_area, &domain)
    };

    let mut regions = Vec::with_capacity(polys.len());
    for poly in &polys {
        let mut mat = default_material;
        for a in assignments {
            if poly.contains(&Point::new(a.point.x, a.point.y)) {
                mat = a.material.as_str();
            }
        }
        regions.push(Region {
            polygon: poly.clone(),
            material: mat.to_string(),
        });
    }

    let warnings = if inside_parts.is_empty() {
        Vec::new()
    } else {
        dangling_messages(&inside_parts, &polys, tol)
    };

    Ok(RegionBuildOutput {
        domain,
        regions,
        clipped_boundaries,
        warnings,
    })
}

/// Build a `SlopeGeometry` directly from Slide2-style external boundary, material polylines,
/// assignments, and optional water-table polyline (`slipsurface.geometry.builder.boundary_geometry`).
pub fn boundary_geometry(
    external: &[Point2],
    material_lines: &[Vec<Point2>],
    assignments: &[MaterialAssignment],
    default_material: &str,
    water_table: Option<&[Point2]>,
    name: impl Into<String>,
) -> Result<SlopeGeometry> {
    let built = build_regions(external, material_lines, assignments, default_material, None)?;
    let surface = upper_profile(&built.domain)?;
    let x0 = surface[0].x;
    let x1 = surface[surface.len() - 1].x;

    let wt = validate_and_extend_water_table(water_table, x0, x1)?;
    let mut geom = SlopeGeometry::new(surface, built.regions, wt, name)?;
    geom.warnings = built.warnings;
    Ok(geom)
}

pub(crate) fn validate_and_extend_water_table(
    water_table: Option<&[Point2]>,
    x0: f64,
    x1: f64,
) -> Result<Option<Vec<Point2>>> {
    let Some(raw) = water_table else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() < 2 {
        return Err(GeometryError::InvalidGeometry(
            "Water table polyline must contain at least 2 (x, y) points.".to_string(),
        ));
    }
    if !raw.iter().all(|p| p.is_finite()) {
        return Err(GeometryError::InvalidGeometry(
            "Water table coordinates must be finite.".to_string(),
        ));
    }
    if !is_strictly_increasing_x(raw) {
        return Err(GeometryError::InvalidGeometry(
            "Water table points must be in increasing x order.".to_string(),
        ));
    }
    Ok(Some(extend_flat(raw, x0, x1)))
}

/// Build a `SlopeGeometry` from a ground surface, model base elevation, and top-down layer stack
/// where deeper layers override shallower ones (`slipsurface.geometry.slope.layered_geometry`).
pub fn layered_geometry(
    surface: &[Point2],
    bottom: f64,
    layers: &[(String, Option<Vec<Point2>>)],
    water_table: Option<&[Point2]>,
    name: impl Into<String>,
) -> Result<SlopeGeometry> {
    if surface.len() < 2 || !surface.iter().all(|p| p.is_finite()) || !is_strictly_increasing_x(surface) {
        return Err(GeometryError::InvalidGeometry(
            "The ground surface needs at least 2 points in increasing x order.".to_string(),
        ));
    }
    if layers.is_empty() {
        return Err(GeometryError::InvalidGeometry(
            "At least one layer is required.".to_string(),
        ));
    }
    let min_surf_y = surface.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    if !bottom.is_finite() || bottom >= min_surf_y {
        return Err(GeometryError::InvalidGeometry(
            "The model base must lie below the lowest point of the ground surface.".to_string(),
        ));
    }

    let x0 = surface[0].x;
    let x1 = surface[surface.len() - 1].x;
    let mut dom_pts = Vec::with_capacity(surface.len() + 2);
    dom_pts.push(Point2::new(x0, bottom));
    dom_pts.push(Point2::new(x1, bottom));
    for p in surface.iter().rev() {
        dom_pts.push(*p);
    }
    let domain = points_to_polygon(&dom_pts, Vec::new()).orient(Direction::Default);

    let mut boundaries: Vec<Vec<Point2>> = Vec::with_capacity(layers.len().saturating_sub(1));
    let mut min_y = bottom;
    for (idx, (_, top_opt)) in layers.iter().enumerate().skip(1) {
        let Some(top) = top_opt else {
            return Err(GeometryError::InvalidGeometry(format!(
                "Layer {}: the top boundary needs at least 2 points.",
                idx + 1
            )));
        };
        if top.len() < 2 || !top.iter().all(|p| p.is_finite()) {
            return Err(GeometryError::InvalidGeometry(format!(
                "Layer {}: the top boundary needs at least 2 points.",
                idx + 1
            )));
        }
        for p in top {
            min_y = min_y.min(p.y);
        }
        boundaries.push(top.clone());
    }

    let floor = min_y - 1.0;
    let mut belows: Vec<MultiPolygon<f64>> = Vec::with_capacity(layers.len());
    belows.push(MultiPolygon::new(vec![domain.clone()]));
    for top in &boundaries {
        let ext_top = extend_flat(top, x0, x1);
        let mut ring = Vec::with_capacity(ext_top.len() + 2);
        ring.push(Point2::new(ext_top[0].x, floor));
        for p in &ext_top {
            if ring.last().is_none_or(|prev| prev.distance_to(*p) > 1e-15) {
                ring.push(*p);
            }
        }
        ring.push(Point2::new(ext_top[ext_top.len() - 1].x, floor));
        let half_poly = points_to_polygon(&ring, Vec::new()).orient(Direction::Default);
        belows.push(half_poly.intersection(&domain));
    }

    let min_area = 1e-6;
    let mut regions: Vec<Region> = Vec::new();
    for (i, (mat_name, _)) in layers.iter().enumerate() {
        let zone = if i + 1 < belows.len() {
            let mut deeper = belows[i + 1].clone();
            for b in &belows[i + 2..] {
                deeper = deeper.union(b);
            }
            belows[i].difference(&deeper)
        } else {
            belows[i].clone()
        };
        for part in zone.0 {
            let oriented = part.orient(Direction::Default);
            if oriented.unsigned_area() > min_area {
                regions.push(Region {
                    polygon: oriented,
                    material: mat_name.clone(),
                });
            }
        }
    }

    if regions.is_empty() {
        return Err(GeometryError::InvalidGeometry(
            "No valid region could be built from the layers.".to_string(),
        ));
    }

    let wt = validate_and_extend_water_table(water_table, x0, x1)?;
    SlopeGeometry::new(surface.to_vec(), regions, wt, name)
}
