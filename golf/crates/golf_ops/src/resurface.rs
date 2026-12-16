/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A part with some of its faces on new surfaces, each moved as an offset or a draft moves it,
//! for parts whose edges are lines and circles, edges of a recorded canal face with a plane, or
//! edges of an extrusion, offset or drafted, with a plane across its axis or a surface along it.
//!
//! An edge between two faces that are tangent along it and move alike moves with them: its points
//! go where the move takes them. Any other edge of a moved face is where the two faces' new
//! surfaces meet, near where it was. Each vertex is where one of its new edges meets the new
//! surface of the face at the vertex that edge is not on.

use core::f64::consts::PI;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_core::geometry::ChordLeaf;
use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Ellipse;
use golf_core::geometry::Extrusion;
use golf_core::geometry::Isometry;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::OffsetCurve;
use golf_core::geometry::Placed;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Sweep;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::isometry_from_axes;
use golf_core::geometry::meet::Ranged;
use golf_core::geometry::meet::Track;
use golf_core::intersect::Branch;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::BatchEntity;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::MeshTolerance;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_surfacing::Canal;
use golf_surfacing::Radius;
use itertools::Itertools;

use crate::OpError;
use crate::PARALLEL;
use crate::assemble::Assembler;
use crate::assemble::Run;
use crate::orient::any_square;
use crate::planar::Flat;
use crate::planar::check_ahead;
use crate::planar::flat;
use crate::planar::run;
use crate::planar::segment;

/// Newton steps placing a vertex on a new edge.
const VERTEX_STEPS: usize = 64;
/// How much, as a multiple of the largest move, the box round an edge is grown to find where the
/// new surfaces meet.
const SEARCH_GROWTH: f64 = 4.;
/// How many equal steps of an edge's parameter [`samples`] takes along it.
const EDGE_STEPS: u32 = 4;

/// Points along the edge at [`EDGE_STEPS`] equal steps of its parameter, from its start to its
/// end, an odd number of them so that one is at its middle.
pub(crate) fn samples(rec: &golf_core::part::Edge) -> Vec<Point3> {
    let (from, to) = rec.range();
    let curve = rec.curve_local();
    (0..=EDGE_STEPS)
        .map(|i| {
            curve.point(Umm(
                from.0 + (to.0 - from.0) * f64::from(i) / f64::from(EDGE_STEPS)
            ))
        })
        .collect()
}

/// Maximum tangent turn, in radians, between planned samples along a moved tangent edge.
const RESURFACE_TURN: f64 = 0.1;
/// Maximum adaptive leaf halvings when verifying a non-analytic curve against a candidate shape.
const MAX_RESURFACE_HALVINGS: usize = 16;

/// How a face moves to its new surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Move {
    /// Out along its outward normal by the distance, in where negative.
    Offset(f64),
    /// Each point at height `h` above the plane through `origin` across `up` moved in along the
    /// face's outward normal, across `up`, by `h` times `tan`: where a face along `up` turned about
    /// where it meets that plane takes it.
    Draft {
        origin: Point3,
        up: Vector3,
        tan: f64,
    },
}

/// A face's new surface, its sense, and how its points move to it.
#[derive(Clone, Debug)]
pub(crate) struct NewFace {
    pub surface: Arc<Placed<Surface>>,
    pub same: bool,
    pub moves: Move,
}

/// A line or circle an edge lies on.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Shape {
    Line {
        point: Point3,
        direction: Vector3,
    },
    Circle {
        centre: Point3,
        /// The unit normal of the circle's plane.
        normal: Vector3,
        radius: f64,
    },
}

/// What a moved edge is rebuilt on.
#[derive(Clone, Debug)]
pub(crate) enum Path {
    Shape(Shape),
    /// A curve in the part's frame, its parameters running the way the old edge ran.
    Curve(Arc<SpaceCurve>),
    /// Where a moved canal face meets a plane at its end, cut when its ends are known.
    Cut(Box<CanalCut>),
}

/// A moved canal face, in its surface's frame, and the plane it ends on, in the part's frame.
#[derive(Clone, Debug)]
pub(crate) struct CanalCut {
    canal: Canal,
    pieces: Vec<(f64, f64, Radius)>,
    isometry: Rigid<Isometry<3>>,
    plane: Flat,
}

impl From<Shape> for Path {
    fn from(shape: Shape) -> Self {
        Path::Shape(shape)
    }
}

impl Path {
    pub(crate) fn at(&self, s: f64) -> Result<Point3, OpError> {
        match self {
            Path::Shape(shape) => Ok(shape.at(s)),
            Path::Curve(curve) => Ok(curve.point(Umm(s))),
            Path::Cut(_) => Err(UNCUT),
        }
    }

    pub(crate) fn along(&self, s: f64) -> Result<Vector3, OpError> {
        match self {
            Path::Shape(shape) => Ok(shape.along(s)),
            Path::Curve(curve) => Ok(curve.tangent(Umm(s))),
            Path::Cut(_) => Err(UNCUT),
        }
    }

    pub(crate) fn nearest(&self, p: Point3) -> Result<f64, OpError> {
        match self {
            Path::Shape(shape) => Ok(shape.nearest(p)),
            Path::Curve(curve) => Ok(curve.project(&p, None)?.0),
            Path::Cut(_) => Err(UNCUT),
        }
    }
}

/// Why a canal's cut cannot be followed before its ends are known.
const UNCUT: OpError = OpError::Invalid("following a canal's end before its ends are known");

impl Move {
    /// Where the move takes face `f`'s point `p`.
    pub(crate) fn point(&self, part: &Part, f: FaceKey, p: Point3) -> Result<Point3, OpError> {
        let n = part.face(f)?.surface_normal_at_local(p)?;
        Ok(match *self {
            Move::Offset(d) => p + n * d,
            Move::Draft { origin, up, tan } => {
                let across = (n - up * n.dot(up)).normalize();
                p - across * ((p - origin).dot(up) * tan)
            }
        })
    }

    /// The largest distance the move takes a point within `reach` of the plane through
    /// `origin`, to size a search.
    fn size(&self, reach: f64) -> f64 {
        match *self {
            Move::Offset(d) => d.abs(),
            Move::Draft { tan, .. } => reach * tan.abs(),
        }
    }
}

impl Shape {
    /// Distance of `p` from this shape under the `resurface` metric (`|h| + |ρ - R|` for circles).
    fn distance(&self, p: &Point3) -> f64 {
        match *self {
            Shape::Line { point, direction } => {
                let d = *p - point;
                (d - direction * d.dot(direction)).length()
            }
            Shape::Circle {
                centre,
                normal,
                radius,
            } => {
                let d = *p - centre;
                let h = d.dot(normal);
                h.abs() + ((d - normal * h).length() - radius).abs()
            }
        }
    }

    /// Whether `curve` over `lo..hi` stays within `tolerance` of `self`, from the curve's form
    /// `c + d·u + a·cos(ωu) + b·sin(ωu)` where it has one, as a line, or a circle round an axis
    /// on a cylinder, cone, sphere or torus does. False where it has none, or where the bound
    /// below goes past `tolerance`.
    ///
    /// The distance from a line is convex along a straight path, so from `c + d·u` it is most at
    /// an end, and the turning part adds at most `|a| + |b|`. Against a circle, the curve is within
    /// `|d|` times half the range, and the distance of `a` and `b` from a pair at right angles of
    /// equal length `r'`, of the circle `C'` that pair turns through about the middle of the
    /// range. A point of `C'` is then within the distance between the centres, the difference of
    /// the radii and the radius times the distance between the normals of the circle.
    fn covers_sinusoid(
        &self,
        curve: &golf_core::geometry::SpaceCurveRef<'_>,
        (lo, hi): (f64, f64),
        tolerance: f64,
    ) -> bool {
        let Some((form, isometry)) = curve.sinusoid() else {
            return false;
        };
        let origin = curve.origin();
        let (u0, u1) = (lo - origin, hi - origin);
        let turn = isometry.rotation();
        let (d, a, b) = (turn * form.d(), turn * form.a(), turn * form.b());
        let c = isometry * Point3::ZERO;
        match *self {
            Shape::Line { .. } => {
                let ends = [u0, u1].map(|u| self.distance(&(c + d * u)));
                ends[0].max(ends[1]) + a.length() + b.length() <= tolerance
            }
            Shape::Circle {
                centre,
                normal,
                radius,
            } => {
                let (Some(a_unit), true) = (a.try_normalize(), form.omega() != 0.) else {
                    return false;
                };
                let Some(b_unit) = (b - a_unit * a_unit.dot(b)).try_normalize() else {
                    return false;
                };
                let r = (a.length() + b.length()) / 2.;
                let shape_error = (a - a_unit * r).length() + (b - b_unit * r).length();
                let middle = (u0 + u1) / 2.;
                let drift = d.length() * (u1 - u0).abs() / 2.;
                let own_normal = a_unit.cross(b_unit);
                let tilt = (own_normal - normal)
                    .length()
                    .min((own_normal + normal).length());
                let bound = shape_error
                    + drift
                    + (c + d * middle - centre).length()
                    + (r - radius).abs()
                    + radius * tilt;
                bound <= tolerance
            }
        }
    }

    /// Whether `curve` over `(from, to)` stays within `tolerance` of `self`.
    fn covers_curve(
        &self,
        curve: &golf_core::geometry::SpaceCurveRef<'_>,
        (from, to): (Umm, Umm),
        tolerance: f64,
    ) -> bool {
        /// Maximum total proven leaves inspected before conservatively refusing an unproved curve.
        const MAX_RESURFACE_LEAVES: usize = 256;
        /// Samples checked across an unproven or incompletely covered interval.
        const FALLBACK_SAMPLES: usize = 16;
        /// Highest rational NURBS degree covered by the exact degree-2p Bernstein circle proof.
        const MAX_PROOF_DEGREE: usize = 20;

        let (lo, hi) = (from.0.min(to.0), from.0.max(to.0));
        if self.covers_sinusoid(curve, (lo, hi), tolerance) {
            return true;
        }
        // Exact degree-2p Bernstein proof for any rational NURBS arc on a circle.
        if let Shape::Circle {
            centre,
            normal,
            radius,
        } = *self
            && radius > 0.
            && let Some((free, isometry)) = curve.as_free()
            && let Curve::Nurbs(n) = free.as_ref()
            && (1..=MAX_PROOF_DEGREE).contains(&n.spline().degree())
        {
            let p = n.spline().degree();
            let binom = |top: usize, k: usize| -> f64 {
                let k = k.min(top - k);
                (0..k).fold(1.0_f64, |acc, i| acc * (top - i) as f64 / (i + 1) as f64)
            };
            let binom_p: Vec<f64> = (0..=p).map(|i| binom(p, i)).collect();
            let binom_2p: Vec<f64> = (0..=2 * p).map(|k| binom(2 * p, k)).collect();
            let (dom_lo, dom_hi) = n.spline().domain();
            let in_domain = n.period().is_some() || (lo >= dom_lo && hi <= dom_hi);
            let segs = n.spline().bezier_segments();
            let r2_sq = radius * radius;
            let all_on_circle = in_domain
                && !segs.is_empty()
                && segs.iter().all(|seg| {
                    if n.period().is_none() && (seg.domain.1 < lo || seg.domain.0 > hi) {
                        return true;
                    }
                    if seg.points.len() != p + 1 {
                        return false;
                    }
                    let mut w_min = f64::INFINITY;
                    let mut max_h = 0.0_f64;
                    let mut weights = Vec::with_capacity(p + 1);
                    let mut radial = Vec::with_capacity(p + 1);
                    for h in &seg.points {
                        let w = h.weight;
                        if !(w > 0. && w.is_finite()) {
                            return false;
                        }
                        w_min = w_min.min(w);
                        let pt = isometry * (h.weighted / w);
                        let d = pt - centre;
                        let z = d.dot(normal);
                        max_h = max_h.max(z.abs());
                        weights.push(w);
                        radial.push(d - normal * z);
                    }
                    let mut coeffs = vec![0.0_f64; 2 * p + 1];
                    for i in 0..=p {
                        for j in 0..=p {
                            let term = weights[i] * weights[j] * (radial[i].dot(radial[j]) - r2_sq);
                            coeffs[i + j] += binom_p[i] * binom_p[j] * term;
                        }
                    }
                    let max_b = coeffs
                        .iter()
                        .zip(&binom_2p)
                        .map(|(&val, &c)| (val / c).abs())
                        .fold(0.0_f64, f64::max);
                    let bound = max_h + max_b / (w_min * w_min * radius);
                    bound.is_finite() && bound <= tolerance
                });
            if all_on_circle {
                return true;
            }
        }
        let ranged = Ranged::new(curve, (lo, hi));
        if let Some(leaves) = ranged.proven_leaves() {
            let mut stack: Vec<(ChordLeaf<Vector3>, usize)> =
                leaves.iter().rev().map(|&l| (l, 0)).collect();
            let mut visited = 0usize;
            while let Some((leaf, depth)) = stack.pop() {
                visited += 1;
                let [e0, e1] = leaf.ends;
                let d0 = self.distance(&e0);
                let d1 = self.distance(&e1);
                if d0 > tolerance || d1 > tolerance {
                    return false;
                }
                let sag = leaf.bounds.sag;
                let proven_ok = match *self {
                    Shape::Line { .. } => d0.max(d1) + sag <= tolerance,
                    Shape::Circle {
                        centre,
                        normal,
                        radius,
                    } => {
                        let h0 = (e0 - centre).dot(normal);
                        let h1 = (e1 - centre).dot(normal);
                        let v0 = (e0 - centre) - normal * h0;
                        let v1 = (e1 - centre) - normal * h1;
                        let r0 = v0.length();
                        let r1 = v1.length();
                        let delta_r = (r0 - radius).abs().max((r1 - radius).abs());
                        let bound = if r0 > 0. && r1 > 0. && v0.dot(v1) >= 0. {
                            let p0 = v0 * (radius / r0);
                            let p1 = v1 * (radius / r1);
                            let half_c = 0.5 * (p1 - p0).length();
                            if half_c <= radius {
                                let denom =
                                    radius + (radius * radius - half_c * half_c).max(0.).sqrt();
                                let circle_sag = (half_c * half_c) / denom;
                                h0.abs().max(h1.abs()) + delta_r + circle_sag + 2. * sag
                            } else {
                                let chord_mid = (e0 + e1) * 0.5;
                                self.distance(&chord_mid) + 2. * (0.5 * e0.distance(e1) + sag)
                            }
                        } else {
                            let chord_mid = (e0 + e1) * 0.5;
                            self.distance(&chord_mid) + 2. * (0.5 * e0.distance(e1) + sag)
                        };
                        bound <= tolerance
                    }
                };
                if proven_ok {
                    continue;
                }
                let (a, b) = leaf.domain;
                let can_subdivide =
                    depth < MAX_RESURFACE_HALVINGS && visited < MAX_RESURFACE_LEAVES;
                if can_subdivide
                    && let Some(children) =
                        golf_core::geometry::meet::proven_children(curve, (a, b))
                {
                    for child in children.into_iter().rev() {
                        stack.push((child, depth + 1));
                    }
                    continue;
                }
                return false;
            }
            return true;
        }
        let leaves = ranged.leaves();
        let leaves_ok = leaves.iter().all(|leaf| {
            let mid = curve.point(Umm((leaf.domain.0 + leaf.domain.1) * 0.5));
            self.distance(&leaf.ends[0]) <= tolerance
                && self.distance(&leaf.ends[1]) <= tolerance
                && self.distance(&mid) <= tolerance
        });
        leaves_ok
            && (0..=FALLBACK_SAMPLES).all(|k| {
                let u = lo + (hi - lo) * k as f64 / FALLBACK_SAMPLES as f64;
                self.distance(&curve.point(Umm(u))) <= tolerance
            })
    }

    /// The line or circle the edge's curve is: its own kind where it is a free line or circle,
    /// and otherwise proposed from samples and verified over the curve's leaf bounds.
    pub(crate) fn of_edge(rec: &golf_core::part::Edge) -> Option<Shape> {
        let curve = rec.curve_local();
        if let Some((free, isometry)) = curve.as_free() {
            match free.as_ref() {
                Curve::Line(_) => {
                    return Some(Shape::Line {
                        point: isometry * Point3::ZERO,
                        direction: isometry.rotation() * Vector3::X,
                    });
                }
                Curve::Circle(c) => {
                    return Some(Shape::Circle {
                        centre: isometry * Point3::ZERO,
                        normal: isometry.rotation() * Vector3::Z,
                        radius: c.radius(),
                    });
                }
                _ => {}
            }
        }
        let tolerance = rec.tolerance().max(BASE_TOLERANCE);
        let candidate = Shape::through(&samples(rec), tolerance)?;
        candidate
            .covers_curve(&curve, rec.range(), tolerance)
            .then_some(candidate)
    }

    /// The line or circle through the points, or `None` where they are on neither.
    fn through(points: &[Point3], tolerance: f64) -> Option<Shape> {
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return None;
        };
        if points.len() < 2 {
            return None;
        }
        // A closed edge comes back to its start: it can only be a circle.
        let closed = (*last - *first).length() <= tolerance;
        if !closed {
            let direction = (*last - *first).try_normalize()?;
            let line = Shape::Line {
                point: *first,
                direction,
            };
            if points.iter().all(|p| line.distance(p) <= tolerance) {
                return Some(line);
            }
        }
        let (circle, isometry) = match closed {
            true => {
                if points.len() < 4 {
                    return None;
                }
                // Pick well-separated points around the closed loop (excluding the repeated end).
                let n = points.len() - 1;
                let i1 = (n / 3).max(1);
                let i2 = ((2 * n) / 3).max(i1 + 1).min(n - 1);
                Circle::through(&points[0], &points[i1], &points[i2]).ok()?
            }
            false => {
                if points.len() < 3 {
                    return None;
                }
                Circle::through(first, &points[points.len() / 2], last).ok()?
            }
        };
        let shape = Shape::Circle {
            centre: isometry * Point3::ZERO,
            normal: isometry.rotation * Vector3::Z,
            radius: circle.radius(),
        };
        points
            .iter()
            .all(|p| shape.distance(p) <= tolerance)
            .then_some(shape)
    }

    pub(crate) fn at(&self, s: f64) -> Point3 {
        match *self {
            Shape::Line { point, direction } => point + direction * s,
            Shape::Circle {
                centre,
                normal,
                radius,
            } => {
                let [x, y] = across(normal);
                centre + (x * golf_spaces::real::cos(s) + y * golf_spaces::real::sin(s)) * radius
            }
        }
    }

    pub(crate) fn along(&self, s: f64) -> Vector3 {
        match *self {
            Shape::Line { direction, .. } => direction,
            Shape::Circle { normal, radius, .. } => {
                let [x, y] = across(normal);
                (y * golf_spaces::real::cos(s) - x * golf_spaces::real::sin(s)) * radius
            }
        }
    }

    /// The parameter of the shape's point nearest `p`.
    pub(crate) fn nearest(&self, p: Point3) -> f64 {
        match *self {
            Shape::Line { point, direction } => (p - point).dot(direction),
            Shape::Circle { centre, normal, .. } => {
                let [x, y] = across(normal);
                let d = p - centre;
                golf_spaces::real::atan2(d.dot(y), d.dot(x))
            }
        }
    }
}

/// Two unit directions across `normal`, square to each other, in a fixed way.
fn across(normal: Vector3) -> [Vector3; 2] {
    let x = any_square(normal);
    [x, normal.cross(x)]
}

/// The point of the placed surface nearest `p`, and its unit normal there.
fn on_surface(surface: &Placed<Surface>, p: Point3) -> Result<(Point3, Vector3), OpError> {
    let local = surface.isometry.inverse_transform_point(p);
    let uv = surface.geometry.project_for_or_within(
        &local,
        None,
        ProjectionRequest::Foot(BASE_TOLERANCE),
        0.,
    )?;
    let normal = surface
        .normal(uv)
        .try_normalize()
        .ok_or(OpError::Unsupported(
            "moving a face across a point where it has no normal",
        ))?;
    Ok((surface.isometry * surface.geometry.point(uv), normal))
}

/// `part` with the faces in `faces` on their new surfaces.
pub(crate) fn resurface(
    operation: &mut Operation,
    faces: &HashMap<FaceKey, NewFace>,
) -> Result<HashMap<EdgeKey, EdgeKey>, OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let surface_of = |f: FaceKey| -> Result<Arc<Placed<Surface>>, OpError> {
            Ok(match faces.get(&f) {
                Some(n) => n.surface.clone(),
                None => part.face_record(f)?.owned_surface_local(),
            })
        };
        let size = part_size(part);
        let biggest = faces
            .values()
            .map(|n| n.moves.size(size))
            .fold(0., f64::max);
        // The vertices of moved faces, which may move.
        let mut moving = std::collections::HashSet::new();
        for &f in faces.keys() {
            for e in part.face(f)?.edges()?.iter().copied() {
                moving.extend(part.edge_record(e)?.ends());
            }
        }
        // Rebuild moved edges on their new curves; incident edges keep their own curves.
        let mut shapes: BTreeMap<EdgeKey, Path> = BTreeMap::new();
        for (e, rec) in part.edges() {
            let [f, g] = part.edge(e)?.two_faces()?;
            if !faces.contains_key(&f) && !faces.contains_key(&g) {
                if rec.ends().iter().any(|v| moving.contains(v)) {
                    let own = Shape::of_edge(rec).ok_or(NOT_A_LINE_OR_CIRCLE)?;
                    shapes.insert(e, Path::Shape(own));
                }
                continue;
            }
            let (from, to) = rec.range();
            let curve = rec.curve_local();
            let tolerance = rec.tolerance().max(BASE_TOLERANCE);
            let old = Shape::of_edge(rec);
            let middle = curve.point(Umm((from.0 + to.0) * 0.5));
            let tangent = part
                .face(f)?
                .surface_normal_at_local(middle)?
                .cross(part.face(g)?.surface_normal_at_local(middle)?)
                .length()
                <= PARALLEL;
            let alike = match (faces.get(&f), faces.get(&g)) {
                (Some(a), Some(b)) => a.moves == b.moves,
                _ => false,
            };
            let found = match tangent && alike {
                true => None,
                false => match chords_edge(part, faces, [f, g], &samples(rec))? {
                    Some(path) => Some(path),
                    None => section_edge([&*surface_of(f)?, &*surface_of(g)?])?,
                },
            };
            let shape = match (tangent && alike, faces.get(&f)) {
                _ if let Some(path) = found => path,
                (true, Some(_)) if old.is_none() => {
                    Path::Curve(canal_contact(part, faces, e, [f, g], tolerance)?)
                }
                (true, Some(n)) => {
                    let closed = rec.ends()[0] == rec.ends()[1];
                    let min_points = if closed { 5 } else { 3 };
                    let planned = curve
                        .plan((from, to), &MeshTolerance::new(tolerance, RESURFACE_TURN))
                        .value;
                    let params = if planned.len() >= min_points {
                        planned
                    } else {
                        let steps = min_points - 1;
                        (0..=steps)
                            .map(|i| from.0 + (to.0 - from.0) * i as f64 / steps as f64)
                            .collect()
                    };
                    let moved = params
                        .iter()
                        .map(|&t| n.moves.point(part, f, curve.point(Umm(t))))
                        .collect::<Result<Vec<_>, _>>()?;
                    let fitted = Shape::through(&moved, tolerance).ok_or(OpError::Unsupported(
                        "moving an edge that the move does not keep a line or circle",
                    ))?;
                    // Verify moved midpoints of every planned interval also lie within `tolerance`.
                    for w in params.windows(2) {
                        let moved_mid =
                            n.moves
                                .point(part, f, curve.point(Umm((w[0] + w[1]) * 0.5)))?;
                        if fitted.distance(&moved_mid) > tolerance {
                            return Err(OpError::Unsupported(
                                "moving an edge that the move does not keep a line or circle",
                            ));
                        }
                    }
                    Path::Shape(fitted)
                }
                _ if old.is_none() => Path::Cut(Box::new(canal_cut(part, faces, [f, g])?)),
                _ => {
                    // Near where either face's move takes the edge's middle.
                    let near = faces
                        .get(&f)
                        .map(|n| n.moves.point(part, f, middle))
                        .or_else(|| faces.get(&g).map(|n| n.moves.point(part, g, middle)))
                        .transpose()?
                        .unwrap_or(middle);
                    let at = |p: Point3| Aabb { min: p, max: p };
                    let base_box = part
                        .edge(e)?
                        .bounds_local()?
                        .filter(|b| b.proven)
                        .map(|b| b.aabb)
                        .unwrap_or_else(|| {
                            samples(rec)
                                .into_iter()
                                .fold(at(middle), |b, p| b.union(&at(p)))
                        });
                    let bounds = base_box.grown(SEARCH_GROWTH * biggest.max(tolerance));
                    let pair = [&*surface_of(f)?, &*surface_of(g)?];
                    let old = old.ok_or(NOT_A_LINE_OR_CIRCLE)?;
                    let ends = [from, to].map(|u| curve.point(u));
                    let way = curve.tangent(Umm((from.0 + to.0) * 0.5));
                    match along_extrusion(pair, old, near)? {
                        Some(line) => Path::Shape(line),
                        None => match drafted_corner(pair, old, ends)? {
                            Some(corner) => Path::Curve(corner),
                            None => match conic(pair, &bounds, near, way)? {
                                Some(conic) => Path::Curve(conic),
                                None => Path::Shape(met(pair[0], pair[1], &bounds, near, old)?),
                            },
                        },
                    }
                }
            };
            shapes.insert(e, shape);
        }
        let points = vertices(part, faces, &shapes, &surface_of)?;
        rebuild(operation, faces, &shapes, &points)
    })
}

/// The share of [`BASE_TOLERANCE`] the section of an offset of an extrusion is fitted within, so
/// that an edge on it is within its tolerance of the surface.
const SECTION_FIT_SHARE: f64 = 0.25;

/// The extrusion `surface` is, or is an offset of.
fn extruded(surface: &Surface) -> Option<&Extrusion> {
    match surface {
        Surface::Extrusion(extrusion) => Some(extrusion),
        Surface::Offset(offset) => match offset.base().as_ref() {
            Surface::Extrusion(extrusion) => Some(extrusion),
            _ => None,
        },
        _ => None,
    }
}

/// The section of `surface` at `height` along its axis, in the part's frame, where `surface` is an
/// extrusion, or an offset of one, whose section is fitted within [`SECTION_FIT_SHARE`] of the
/// base tolerance; `None` for other surfaces and where the section cannot be moved into space.
fn section_at(surface: &Placed<Surface>, height: f64) -> Result<Option<Arc<SpaceCurve>>, OpError> {
    let moved;
    let extrusion = match (surface.as_geometry(), extruded(surface.as_geometry())) {
        (_, None) => return Ok(None),
        (Surface::Offset(offset), Some(base)) => {
            let fit = OffsetCurve::new(
                base.section().clone(),
                *base.placed().raw(),
                Vector3::Z,
                offset.distance(),
            )?
            .approximate(BASE_TOLERANCE * SECTION_FIT_SHARE)?;
            moved = Extrusion::new(Curve::Nurbs(fit.curve), fit.isometry)?;
            &moved
        }
        (_, Some(extrusion)) => extrusion,
    };
    let Some((curve, profile)) = extrusion.profile() else {
        return Ok(None);
    };
    let raised = Rigid::new(profile)?.translated(Vector3::Z * height)?;
    Ok(Some(Arc::new(SpaceCurve::free(
        curve,
        surface.isometry.compose(raised)?,
    ))))
}

/// The unit axis of `surface`, an extrusion or an offset of one, in the part's frame.
fn extrusion_axis(surface: &Placed<Surface>) -> Vector3 {
    surface.isometry.rotation() * Vector3::Z
}

/// Where two new surfaces meet where one is an extrusion, an offset of one or a drafted one, and
/// the other a plane across its axis: the section at the plane's height. `None` for other
/// surfaces.
fn section_edge([a, b]: [&Placed<Surface>; 2]) -> Result<Option<Path>, OpError> {
    for [extrusion, cap] in [[a, b], [b, a]] {
        let (Some(_), Surface::Plane(_)) = (extruded(extrusion.as_geometry()), cap.as_geometry())
        else {
            continue;
        };
        let normal = cap.isometry.rotation() * Vector3::Z;
        if extrusion_axis(extrusion).cross(normal).length() > PARALLEL {
            continue;
        }
        let height = extrusion
            .isometry
            .inverse_transform_point(cap.isometry * Point3::ZERO)
            .z;
        if let Some(section) = section_at(extrusion, height)? {
            return Ok(Some(Path::Curve(section)));
        }
    }
    for [swept, cap] in [[a, b], [b, a]] {
        let (Some(draft), Surface::Plane(_)) = (Drafted::of(swept), cap.as_geometry()) else {
            continue;
        };
        let normal = cap.isometry.rotation() * Vector3::Z;
        if draft.up.cross(normal).length() > PARALLEL {
            continue;
        }
        if let Some(section) = draft.section(draft.height(cap.isometry * Point3::ZERO))? {
            return Ok(Some(Path::Curve(section)));
        }
    }
    Ok(None)
}

/// A drafted extrusion's surface: a sweep of a line along a path in a frame whose x is one
/// direction all along it, so that its section at each height along x is the path moved across x
/// by the line's y there.
struct Drafted<'a> {
    surface: &'a Placed<Surface>,
    sweep: &'a Sweep,
    /// The frame's x in the sweep's frame.
    x: Vector3,
    /// The frame's x in the part's frame.
    up: Vector3,
    /// The start of the path in the sweep's frame.
    origin: Point3,
    /// The line's start and unit direction, in the frame's x and y.
    line: [golf_spaces::Vector2; 2],
}

impl<'a> Drafted<'a> {
    fn of(surface: &'a Placed<Surface>) -> Option<Self> {
        let Surface::Sweep(sweep) = surface.as_geometry() else {
            return None;
        };
        if !matches!(sweep.profile().curve(), Curve::Line(_))
            || sweep.frame().constant_axis() != Some(0)
        {
            return None;
        }
        let start = sweep.frame().derivatives::<1>(Umm(0.))?;
        let x = start.axes[0][0];
        let [at, along] = sweep.profile().derivatives::<2>(Umm(0.))?;
        Some(Self {
            surface,
            sweep,
            x,
            up: surface.isometry.rotation() * x,
            origin: start.origin[0],
            line: [at, along],
        })
    }

    /// The height of `p`, in the part's frame, above the path along x.
    fn height(&self, p: Point3) -> f64 {
        (self.surface.isometry.inverse_transform_point(p) - self.origin).dot(self.x)
    }

    /// The lowest and highest heights of the sweep.
    fn heights(&self) -> [f64; 2] {
        let [at, along] = self.line;
        let [a, b] = [at.x, at.x + along.x * self.sweep.profile().span()];
        [a.min(b), a.max(b)]
    }

    /// The line's parameter at `height`; `None` outside the sweep's heights.
    fn at_height(&self, height: f64) -> Option<f64> {
        let [low, high] = self.heights();
        let [at, along] = self.line;
        ((low..=high).contains(&height)).then(|| (height - at.x) / along.x)
    }

    /// The section at `height`, in the part's frame: the path, moved across x by the line's y
    /// there and fitted within [`SECTION_FIT_SHARE`] of the base tolerance where it moves, raised
    /// to that height. `None` outside the sweep's heights.
    fn section(&self, height: f64) -> Result<Option<Arc<SpaceCurve>>, OpError> {
        let Some(s) = self.at_height(height) else {
            return Ok(None);
        };
        let [at, along] = self.line;
        let across = at.y + along.y * s;
        let path = self.sweep.frame().path();
        let (curve, placed) = match across == 0. {
            true => ((*path.geometry).clone(), path.isometry),
            false => {
                let base = (*path.geometry).clone();
                let fit = OffsetCurve::new(base, *path.isometry.raw(), self.x, across)?
                    .approximate(BASE_TOLERANCE * SECTION_FIT_SHARE)?;
                (Curve::Nurbs(fit.curve), Rigid::new(fit.isometry)?)
            }
        };
        let raised = placed.translated(self.x * height)?;
        Ok(Some(Arc::new(SpaceCurve::free(
            curve,
            self.surface.isometry.compose(raised)?,
        ))))
    }

    /// The point at `height` where the section there crosses `other`, in the part's frame, found
    /// by Newton steps along the path from its parameter `v`; `None` where the steps leave the
    /// sweep or do not settle.
    fn crossing(&self, height: f64, mut v: f64, other: &Placed<Surface>) -> Option<Point3> {
        let s = self.at_height(height)?;
        let [lo, hi] = self.sweep.rectangle();
        let rotation = self.surface.isometry.rotation();
        for _ in 0..VERTEX_STEPS {
            let (p, [_, along]) = self.sweep.point_and_derivatives(UVmm::new(s, v));
            let (p, along) = (self.surface.isometry * p, rotation * along);
            let (q, n) = on_surface(other, p).ok()?;
            let rate = along.dot(n);
            if rate.abs() <= PARALLEL * along.length() {
                return None;
            }
            let step = (p - q).dot(n) / rate;
            // A crossing at an end of the path may be found past it by the rounding of `v`.
            let past = rounding::of(lo.v().abs().max(hi.v().abs()));
            v -= step;
            if !(lo.v() - past <= v && v <= hi.v() + past) {
                return None;
            }
            v = v.clamp(lo.v(), hi.v());
            // As `onto` places a vertex: to rounding, or the error of the step where the section
            // crosses the surface at a shallow angle.
            let size = rounding::size_of([p, q]);
            let stop = rounding::stop(rounding::of(size), size)
                .max(rounding::solution_error(along.length() / rate.abs(), size));
            if (along * step).length() <= stop {
                return Some(self.surface.isometry * self.sweep.point(UVmm::new(s, v)));
            }
        }
        None
    }
}

/// How far past an edge's heights, as a share of them, the edge of a drafted extrusion with
/// another surface is fitted, within the sweep's heights, so that the vertices at its ends fall on
/// it.
const CORNER_REACH: f64 = 0.125;

/// Where a drafted extrusion's sweep and another new surface meet, for an edge from `start` to
/// `end` along `old`, a line along the draft's direction: the point at each height where the
/// sweep's section there crosses the other surface, fitted within [`SECTION_FIT_SHARE`] of the
/// base tolerance from [`CORNER_REACH`] below the edge's heights to as far above, its `u` the
/// height, running the way the edge ran. `None` for other surfaces and shapes.
fn drafted_corner(
    [a, b]: [&Placed<Surface>; 2],
    old: Shape,
    [start, end]: [Point3; 2],
) -> Result<Option<Arc<SpaceCurve>>, OpError> {
    let Shape::Line { direction, .. } = old else {
        return Ok(None);
    };
    for [swept, other] in [[a, b], [b, a]] {
        let Some(draft) = Drafted::of(swept) else {
            continue;
        };
        if draft.up.cross(direction).length() > PARALLEL {
            continue;
        }
        let [first, last] = [start, end].map(|p| draft.height(p));
        let [low, high] = draft.heights();
        let margin = CORNER_REACH * (last - first).abs();
        let [from, to] = [
            (first.min(last) - margin).max(low),
            (first.max(last) + margin).min(high),
        ];
        // The path's parameter at the old edge's middle starts each point's steps.
        let middle = draft
            .surface
            .isometry
            .inverse_transform_point((start + end) * 0.5);
        let guess = draft
            .surface
            .geometry
            .project_for_or_within(&middle, None, ProjectionRequest::Foot(BASE_TOLERANCE), 0.)?
            .v();
        let way = match last > first {
            true => 1.,
            false => -1.,
        };
        let range = match way > 0. {
            true => (Umm(from), Umm(to)),
            false => (Umm(-to), Umm(-from)),
        };
        let fit = NurbsCurve::approximate(
            |u| {
                draft
                    .crossing(way * u.0, guess, other)
                    .unwrap_or(Point3::splat(f64::NAN))
            },
            range,
            BASE_TOLERANCE * SECTION_FIT_SHARE,
        )
        .map_err(|e| match e {
            golf_core::geometry::GeometryError::NotFinite => OpError::Unsupported(
                "a drafted extrusion that does not cross the face beside it at every height",
            ),
            e => e.into(),
        })?;
        return Ok(Some(Arc::new(SpaceCurve::free(
            Curve::Nurbs(fit.curve),
            Rigid::new(fit.isometry)?,
        ))));
    }
    Ok(None)
}

/// Where two new surfaces meet along a line `old` was along, where one is an extrusion along
/// `old`, or an offset of one, and the other a plane along it or a cylinder, extrusion or offset of
/// an extrusion about an axis along it: the line along the axis through the point nearest `near`
/// where the section at the height of `near` crosses the other surface. `None` for other surfaces
/// and shapes.
fn along_extrusion(
    [a, b]: [&Placed<Surface>; 2],
    old: Shape,
    near: Point3,
) -> Result<Option<Shape>, OpError> {
    let Shape::Line { direction, .. } = old else {
        return Ok(None);
    };
    for [extrusion, other] in [[a, b], [b, a]] {
        if extruded(extrusion.as_geometry()).is_none() {
            continue;
        }
        let axis = extrusion_axis(extrusion);
        let other_axis = other.isometry.rotation() * Vector3::Z;
        let along = axis.cross(direction).length() <= PARALLEL
            && match other.as_geometry() {
                Surface::Plane(_) => other_axis.dot(axis).abs() <= PARALLEL,
                Surface::Cylinder(_) => other_axis.cross(axis).length() <= PARALLEL,
                surface => {
                    extruded(surface).is_some() && other_axis.cross(axis).length() <= PARALLEL
                }
            };
        if !along {
            continue;
        }
        let height = extrusion.isometry.inverse_transform_point(near).z;
        let Some(section) = section_at(extrusion, height)? else {
            continue;
        };
        let point = onto(Path::Curve(section), other, near)?;
        return Ok(Some(Shape::Line {
            point,
            direction: axis,
        }));
    }
    Ok(None)
}

/// Where a plane and a cylinder or cone meet in a conic, running along `way` near `near`: an
/// ellipse once round, half way round near `near`; a parabola, or the branch of a hyperbola nearer
/// `near`, as the rational quadratic over the part of it across `bounds`. `None` for other
/// surfaces, and where they meet in lines, a circle or not at all.
fn conic(
    [a, b]: [&Placed<Surface>; 2],
    bounds: &Aabb<Vector3>,
    near: Point3,
    way: Vector3,
) -> Result<Option<Arc<SpaceCurve>>, OpError> {
    for [flat, turned] in [[a, b], [b, a]] {
        if !matches!(flat.as_geometry(), Surface::Plane(_)) {
            continue;
        }
        let (radius, slope) = match turned.as_geometry() {
            Surface::Cylinder(c) => (c.radius(), 0.),
            Surface::Cone(c) => (c.radius(), c.slope()),
            _ => continue,
        };
        let normal = flat.isometry.rotation() * Vector3::Z;
        let axis = turned.isometry.rotation() * Vector3::Z;
        let origin = turned.isometry * Point3::ZERO;
        let c = axis.dot(normal);
        let tilt = normal - axis * c;
        let s = tilt.length();
        let cylinder = matches!(turned.as_geometry(), Surface::Cylinder(_));
        // A plane across the axis meets the surface in a circle, and one along a cylinder's axis
        // meets it in lines.
        if s <= PARALLEL || (cylinder && c.abs() <= PARALLEL) {
            return Ok(None);
        }
        // Each point of the plane is `foot + m q + w y`, `m` square to the normal in the plane of
        // the normal and the axis, and the surface's points are those where
        // `qa q² - 2 qb q + qc + y² = 0`.
        let e1 = tilt / s;
        let (m, w) = (axis * s - e1 * c, axis.cross(e1));
        let h = (flat.isometry * Point3::ZERO - origin).dot(normal);
        let foot = origin + normal * h;
        let r0 = radius + slope * h * c;
        let qa = c * c - slope * slope * s * s;
        let qb = s * (h * c + r0 * slope);
        let qc = (h * s - r0) * (h * s + r0);
        // About its centre the conic is `qa (q - qb / qa)² + y² = g / qa`.
        let g = qb * qb - qa * qc;
        let g_sign = rounding::sign(g, rounding::over(2, (qb * qb).max((qa * qc).abs())));
        let qa_sign = rounding::sign(qa, rounding::over(2, (c * c).max(slope * slope * s * s)));
        let curve = match qa_sign {
            rounding::Sign::Positive => {
                if g_sign != rounding::Sign::Positive {
                    return Ok(None);
                }
                let d = g / qa;
                let (rx, ry) = ((d / qa).sqrt(), d.sqrt());
                let centre = foot + m * (qb / qa);
                let off = near - centre;
                let theta = real::atan2(off.dot(w) / ry, off.dot(m) / rx);
                let (sin, cos) = real::sin_cos(theta);
                let period = Ellipse::full(rx, ry)?.period();
                let (start, arc) = match (w * (ry * cos) - m * (rx * sin)).dot(way) >= 0. {
                    true => (theta - PI, period),
                    false => (theta + PI, -period),
                };
                SpaceCurve::free(
                    Curve::Ellipse(Ellipse::new(rx, ry, start, arc)?),
                    Rigid::new(isometry_from_axes(centre, m.cross(w), m)?)?,
                )
            }
            rounding::Sign::Zero => {
                let b_error = rounding::over(2, s * (h * c).abs().max((r0 * slope).abs()));
                if rounding::sign(qb, b_error) == rounding::Sign::Zero {
                    return Ok(None);
                }
                // A parabola, `y` its parameter.
                let base = foot + m * (qc / (2. * qb));
                let at = |y: f64| base + m * (y * y / (2. * qb)) + w * y;
                let along = |y: f64| m * (y / qb) + w;
                let [lo, hi] = across_box(bounds, base, w);
                let start = at(lo);
                let middle = start + along(lo) * ((hi - lo) / 2.);
                let forward = along((near - base).dot(w)).dot(way) >= 0.;
                quadratic([start, middle, at(hi)], 1., forward)?
            }
            rounding::Sign::Negative => {
                if g_sign == rounding::Sign::Zero {
                    // The plane passes through the apex and meets the cone in lines there.
                    return Ok(None);
                }
                // A hyperbola, its branches either side of its centre along `major`.
                let d = g / qa;
                let (major, across, ra, rb) = match d > 0. {
                    true => (w, m, d.sqrt(), (d / -qa).sqrt()),
                    false => (m, w, (d / qa).sqrt(), (-d).sqrt()),
                };
                let centre = foot + m * (qb / qa);
                let major = match (near - centre).dot(major) >= 0. {
                    true => major,
                    false => -major,
                };
                let at =
                    |t: f64| centre + major * (ra * real::cosh(t)) + across * (rb * real::sinh(t));
                let along = |t: f64| major * (ra * real::sinh(t)) + across * (rb * real::cosh(t));
                let [lo, hi] = across_box(bounds, centre, across).map(|x| real::asinh(x / rb));
                let (mid, half) = ((lo + hi) / 2., (hi - lo) / 2.);
                let middle = centre
                    + (major * (ra * real::cosh(mid)) + across * (rb * real::sinh(mid)))
                        / real::cosh(half);
                let forward = along(real::asinh((near - centre).dot(across) / rb)).dot(way) >= 0.;
                quadratic([at(lo), middle, at(hi)], real::cosh(half), forward)?
            }
            rounding::Sign::Unknown => {
                return Err(OpError::Invalid("a plane and a cone that are not finite"));
            }
        };
        return Ok(Some(Arc::new(curve)));
    }
    Ok(None)
}

/// The least and most of `(p - from) · direction` over the points `p` of `bounds`.
fn across_box(bounds: &Aabb<Vector3>, from: Point3, direction: Vector3) -> [f64; 2] {
    let half = (bounds.max - bounds.min) * 0.5;
    let middle = (bounds.min + half - from).dot(direction);
    let spread = direction.abs().dot(half);
    [middle - spread, middle + spread]
}

/// The rational quadratic with control points `points`, the middle one of weight `weight`, run
/// from the first to the last, or back where not `forward`.
fn quadratic(
    [start, middle, end]: [Point3; 3],
    weight: f64,
    forward: bool,
) -> Result<SpaceCurve, OpError> {
    let [start, end] = match forward {
        true => [start, end],
        false => [end, start],
    };
    let spline = golf_core::nurbs::Spline::from_homogeneous(
        golf_core::nurbs::KnotVector::bezier(2)?,
        vec![
            golf_core::nurbs::Homogeneous::new(start, 1.),
            golf_core::nurbs::Homogeneous::new(middle, weight),
            golf_core::nurbs::Homogeneous::new(end, 1.),
        ],
    )?;
    let (curve, back) = NurbsCurve::standardised(spline)?;
    Ok(SpaceCurve::free(Curve::Nurbs(curve), Rigid::new(back)?))
}

/// Why an edge is not moved where no mover below takes it.
const NOT_A_LINE_OR_CIRCLE: OpError =
    OpError::Unsupported("moving the faces next to an edge that is not a line or circle");

/// A canal, its pieces and its surface's placement.
type MovedCanal = (Canal, Vec<(f64, f64, Radius)>, Rigid<Isometry<3>>);

/// The moved canal of face `f`, its pieces and its surface's placement, where `f` moves to a
/// canal's surface.
fn moved_canal(
    faces: &HashMap<FaceKey, NewFace>,
    f: FaceKey,
) -> Option<Result<MovedCanal, OpError>> {
    let new = faces.get(&f)?;
    let Surface::Nurbs(nurbs) = new.surface.as_geometry() else {
        return None;
    };
    let record = nurbs.canal()?;
    Some(
        Canal::from_record(record)
            .map(|(canal, pieces)| (canal, pieces, new.surface.isometry))
            .map_err(OpError::from),
    )
}

/// The canal face and the plane face of `pair`, in that order, where one moves to a canal's
/// surface and the other is a plane.
fn canal_and_plane(
    part: &Part,
    faces: &HashMap<FaceKey, NewFace>,
    [f, g]: [FaceKey; 2],
) -> Option<[FaceKey; 2]> {
    [[f, g], [g, f]]
        .into_iter()
        .find(|&[canal, plane]| moved_canal(faces, canal).is_some() && flat(part, plane).is_some())
}

/// The radius of the piece over `s`, or of the first or last piece where `s` is before or after
/// them all.
fn piece_at(pieces: &[(f64, f64, Radius)], s: f64) -> Result<&Radius, OpError> {
    let first = pieces
        .first()
        .ok_or(OpError::Invalid("a canal of no pieces"))?;
    let last = &pieces[pieces.len() - 1];
    Ok(pieces
        .iter()
        .find(|(a, b, _)| *a <= s && s <= *b)
        .map_or(if s < first.0 { &first.2 } else { &last.2 }, |p| &p.2))
}

/// The edge `e` where a canal face touches a plane, both moving out by one distance: where the
/// moved canal touches the moved plane, over the whole of the canal's surface. That is the old
/// edge moved along the plane's outward normal by the distance, where each of its points goes,
/// which is checked within the edge's `tolerance`.
fn canal_contact(
    part: &Part,
    faces: &HashMap<FaceKey, NewFace>,
    e: EdgeKey,
    pair: [FaceKey; 2],
    tolerance: f64,
) -> Result<Arc<SpaceCurve>, OpError> {
    let [canal_face, plane_face] =
        canal_and_plane(part, faces, pair).ok_or(NOT_A_LINE_OR_CIRCLE)?;
    let Move::Offset(distance) = faces[&plane_face].moves else {
        return Err(NOT_A_LINE_OR_CIRCLE);
    };
    let plane = flat(part, plane_face).ok_or(NOT_A_LINE_OR_CIRCLE)?;
    let rec = part.edge_record(e)?;
    let (canal, pieces, placed) = moved_canal(faces, canal_face).ok_or(NOT_A_LINE_OR_CIRCLE)??;
    // The contact on the plane is the one whose direction from the balls' centres is the plane's
    // outward normal, or its opposite for balls outside the part.
    let normal = placed.inverse_transform_vector(plane.normal);
    let i =
        usize::from(canal.contacts()[1].dot(normal).abs() > canal.contacts()[0].dot(normal).abs());
    let refs = pieces
        .iter()
        .map(|(a, b, r)| (*a, *b, r))
        .collect::<Vec<_>>();
    let contact = canal.contact_curve(i, &refs)?;
    let origin = canal.centre(0., 0.);
    let (from, to) = rec.range();
    let old = rec.curve_local();
    (0..=EDGE_STEPS).try_for_each(|k| {
        let u = from.0 + (to.0 - from.0) * f64::from(k) / f64::from(EDGE_STEPS);
        let p = placed.inverse_transform_point(old.point(Umm(u)) + plane.normal * distance);
        let s = (p - origin).dot(canal.along());
        let touch = canal.contact(i, s, piece_at(&pieces, s)?.at(s));
        match (touch - p).length() <= tolerance {
            true => Ok(()),
            false => Err(OpError::Unsupported(
                "a moved canal that does not touch the moved plane where the edge moved to",
            )),
        }
    })?;
    Ok(Arc::new(SpaceCurve::free(
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(contact)?),
        placed,
    )))
}

/// How far past the ends of the edge between a law chamfer's face and a plane, as a multiple of
/// the largest move over the share of the plane's normal along the chamfer's line (at least the
/// constant's inverse), its moved edge is fitted.
const CHORDS_REACH: f64 = 2.;

/// The moved edge between a law chamfer's face, whose surface is the ruled surface between the
/// contacts of the balls its record holds, and a plane, each staying or moving by an offset; `None`
/// where `pair` is not such faces. `samples` are points of the edge.
///
/// The ruled surface is `S(s, v) = C(s) + v r(s) D`, with `C` the first contact and `D` the
/// difference of the contact directions, square to the line; its unit normal `n` is the same along
/// each ruling, so moved by `d` it is the surface of the lines along `D` through `B = C + d n`. A
/// plane along `D` holds whole rulings: it meets the moved surface in the ruling at the `s` where
/// `B(s)` is on the plane, found by secant steps, a line. Any other plane meets each ruling once,
/// at `B(s)` moved along `D` onto the plane: the curve is `B` moved so, a map that keeps lines.
/// `B` is fitted on `s` over the edge's range and [`CHORDS_REACH`] past it, its distance from `B`
/// proven within a quarter of the tolerance (`Canal::chords_offset_error`), and its control points
/// are moved along `D` onto the plane, so the curve is on the plane, to rounding, and as near the
/// moved surface as the fit is to `B`.
fn chords_edge(
    part: &Part,
    faces: &HashMap<FaceKey, NewFace>,
    [f, g]: [FaceKey; 2],
    samples: &[Point3],
) -> Result<Option<Path>, OpError> {
    let chords = |face: FaceKey| -> Result<Option<MovedCanal>, OpError> {
        let rec = part.face_record(face)?;
        let placed = rec.surface_local();
        let Surface::Nurbs(nurbs) = placed.as_geometry() else {
            return Ok(None);
        };
        match (nurbs.canal(), nurbs.chords()) {
            (Some(record), true) => {
                let (canal, pieces) = Canal::from_record(record)?;
                Ok(Some((canal, pieces, placed.isometry)))
            }
            _ => Ok(None),
        }
    };
    let offset = |face: FaceKey| match faces.get(&face).map(|n| n.moves) {
        None => Ok(0.),
        Some(Move::Offset(d)) => Ok(d),
        Some(Move::Draft { .. }) => Err(NOT_A_LINE_OR_CIRCLE),
    };
    let Some((ruled, plane_face, (canal, pieces, isometry))) = [[f, g], [g, f]]
        .into_iter()
        .map(|[a, b]| {
            Ok(chords(a)?
                .filter(|_| flat(part, b).is_some())
                .map(|c| (a, b, c)))
        })
        .collect::<Result<Vec<_>, OpError>>()?
        .into_iter()
        .flatten()
        .next()
    else {
        return Ok(None);
    };
    let plane = flat(part, plane_face).ok_or(NOT_A_LINE_OR_CIRCLE)?;
    let m = isometry
        .inverse_transform_vector(plane.normal)
        .try_normalize()
        .ok_or(OpError::Invalid("a plane with no normal"))?;
    let q = isometry
        .inverse_transform_point(plane.point + plane.normal.normalize() * offset(plane_face)?);
    let d = offset(ruled)?;
    let refs = pieces
        .iter()
        .map(|(a, b, r)| (*a, *b, r))
        .collect::<Vec<_>>();
    let [c0, c1] = canal.contacts();
    let w = canal.centre(0., 1.) - canal.centre(0., 0.);
    let across = c1 - c0;
    // The face's outward normal along the ruling at `s` is `sign` times the direction of
    // `(e + (w + m₀) r') × D`.
    let view = part.face(ruled)?;
    let (_, inside) = view
        .point_inside_local()
        .ok_or(OpError::Invalid("a face with no point inside it"))?;
    let out = isometry.inverse_transform_vector(view.surface_normal_at_local(inside)?);
    let at = |p: Point3| (p - canal.centre(0., 0.)).dot(canal.along());
    let rising = |s: f64| -> Result<Vector3, OpError> {
        let slope = golf_surfacing::radius_at(&refs, s)?.slope(s);
        Ok((canal.along() + (w + c0) * slope).cross(across))
    };
    let sign = rising(at(isometry.inverse_transform_point(inside)))?
        .dot(out)
        .signum();
    let normal_at = |s: f64| -> Result<Vector3, OpError> {
        Ok(rising(s)?
            .try_normalize()
            .ok_or(OpError::Invalid("a chamfer whose rulings run along it"))?
            * sign)
    };
    let contact = |s: f64| -> Result<(Point3, f64), OpError> {
        let r = golf_surfacing::radius_at(&refs, s)?.at(s);
        Ok((canal.contact(0, s, r), r))
    };
    let base = |s: f64| -> Result<Point3, OpError> { Ok(contact(s)?.0 + normal_at(s)? * d) };
    // The edge's range of `s`.
    let local = samples
        .iter()
        .map(|p| isometry.inverse_transform_point(*p))
        .collect::<Vec<_>>();
    let (first, last) = local
        .iter()
        .map(|p| at(*p))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), s| {
            (lo.min(s), hi.max(s))
        });
    let size = rounding::size_of(local.iter().copied().chain([q]));
    let along_d = across.dot(m);
    if (along_d / across.length()).abs() <= PARALLEL {
        // The plane holds whole rulings: the one where the moved first contact meets it.
        let off = |s: f64| -> Result<f64, OpError> { Ok((base(s)? - q).dot(m)) };
        let stop = rounding::stop(rounding::of(size), size);
        let middle = (first + last) / 2.;
        let (mut s0, mut g0) = (middle, off(middle)?);
        let mut s1 = middle + d.abs().max(rounding::of(size));
        let mut g1 = off(s1)?;
        let mut found = None;
        for _ in 0..CHORDS_STEPS {
            if (s1 - s0).abs() <= stop || g1 == 0. {
                found = Some(s1);
                break;
            }
            if g1 == g0 {
                break;
            }
            let s2 = s1 - g1 * (s1 - s0) / (g1 - g0);
            (s0, g0) = (s1, g1);
            s1 = s2;
            g1 = off(s1)?;
        }
        let s = found.ok_or(OpError::Unsupported(
            "a moved law chamfer whose end could not be placed",
        ))?;
        let (_, r) = contact(s)?;
        let start = base(s)?;
        // The ruling, run on past both contacts so that the vertices fall on it.
        let line = segment(
            isometry * (start - across * r),
            isometry * (start + across * (2. * r)),
        )?;
        return Ok(Some(Path::Curve(line.curve)));
    }
    let moves = d.abs().max(offset(plane_face)?.abs());
    let share = m.dot(canal.along()).abs().max(1. / CHORDS_REACH);
    let reach = CHORDS_REACH * moves / share;
    let (low, high) = (first - reach, last + reach);
    if low.partial_cmp(&high) != Some(core::cmp::Ordering::Less) {
        return Err(OpError::Invalid("a law chamfer's edge of no length"));
    }
    let mut nodes = vec![low];
    nodes.extend(
        pieces[..pieces.len() - 1]
            .iter()
            .map(|p| p.1)
            .filter(|k| low < *k && *k < high),
    );
    nodes.push(high);
    let fit = golf_surfacing::fit_on_balls(
        &nodes,
        |s| Ok::<_, OpError>((base(s)?, s)),
        |(s0, s1), x, _| {
            let radius = golf_surfacing::radius_at(&refs, (s0 + s1) / 2.)?;
            Ok::<_, OpError>(canal.chords_offset_error(radius, (s0, s1), x, sign * d, size))
        },
        BASE_TOLERANCE * CHORDS_FIT_SHARE,
    )?;
    // Each control point moved along the rulings onto the plane.
    let points = fit
        .curve
        .control_points()
        .map(|x| isometry * (x + across * ((q - x).dot(m) / along_d)))
        .collect::<Vec<_>>();
    let curve = golf_core::nurbs::Spline::new(fit.curve.knots().clone(), points, None)?;
    Ok(Some(Path::Curve(Arc::new(SpaceCurve::free(
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(curve)?),
        Rigid::IDENTITY,
    )))))
}

/// The most secant steps that place the end of a moved law chamfer.
const CHORDS_STEPS: usize = 60;

/// The share of the tolerance a moved law chamfer's edge with a plane may be from the moved face.
const CHORDS_FIT_SHARE: f64 = 0.25;

/// The canal face and the plane it ends on of `pair`, where the canal face moves to a canal's
/// surface and the plane stays or moves out by a distance.
fn canal_cut(
    part: &Part,
    faces: &HashMap<FaceKey, NewFace>,
    pair: [FaceKey; 2],
) -> Result<CanalCut, OpError> {
    let [canal_face, plane_face] =
        canal_and_plane(part, faces, pair).ok_or(NOT_A_LINE_OR_CIRCLE)?;
    let plane = flat(part, plane_face).ok_or(NOT_A_LINE_OR_CIRCLE)?;
    let plane = match faces.get(&plane_face).map(|n| n.moves) {
        None => plane,
        Some(Move::Offset(distance)) => Flat {
            point: plane.point + plane.normal * distance,
            normal: plane.normal,
        },
        Some(Move::Draft { .. }) => return Err(NOT_A_LINE_OR_CIRCLE),
    };
    let (canal, pieces, isometry) =
        moved_canal(faces, canal_face).ok_or(NOT_A_LINE_OR_CIRCLE)??;
    Ok(CanalCut {
        canal,
        pieces,
        isometry,
        plane,
    })
}

impl CanalCut {
    /// Where the plane `plane` cuts the canal `surface` records, where it records one.
    pub(crate) fn of(surface: &Placed<Surface>, plane: Flat) -> Option<Result<Self, OpError>> {
        let Surface::Nurbs(nurbs) = surface.as_geometry() else {
            return None;
        };
        let record = nurbs.canal()?;
        Some(
            Canal::from_record(record)
                .map(|(canal, pieces)| Self {
                    canal,
                    pieces,
                    isometry: surface.isometry,
                    plane,
                })
                .map_err(OpError::from),
        )
    }

    /// Where the plane cuts the canal from `start` to `end`, each where a contact crosses the
    /// plane, as [`Canal::plane_cut`] fits it over the canal's pieces within a solver's stop of
    /// [`BASE_TOLERANCE`] with a proven bound. Refuses a cut that runs past the canal's surface.
    pub(crate) fn run(&self, start: Point3, end: Point3) -> Result<Run, OpError> {
        let canal = &self.canal;
        let ends = [start, end].map(|p| self.isometry.inverse_transform_point(p));
        let origin = canal.centre(0., 0.);
        let s = ends.map(|p| (p - origin).dot(canal.along()));
        // The contact each end is on.
        let mut on = [0; 2];
        for (k, (p, s)) in ends.iter().zip(s).enumerate() {
            let r = piece_at(&self.pieces, s)?.at(s);
            let gap = |i: usize| (canal.contact(i, s, r) - *p).length();
            on[k] = usize::from(gap(1) < gap(0));
        }
        if on[0] == on[1] {
            return Err(OpError::Invalid(
                "a canal's end that starts and ends on one contact",
            ));
        }
        let mut crossings = [0.; 2];
        crossings[on[0]] = s[0];
        crossings[on[1]] = s[1];
        let normal = self
            .isometry
            .inverse_transform_vector(self.plane.normal)
            .try_normalize()
            .ok_or(OpError::Invalid("an end face with no normal"))?;
        let point = self.isometry.inverse_transform_point(self.plane.point);
        let radius = |k: usize| piece_at(&self.pieces, s[k]).map(|r| r.at(s[k]).abs());
        let size = rounding::size_of(ends) + radius(0)?.max(radius(1)?);
        let need = rounding::stop(BASE_TOLERANCE, size);
        let refs = self
            .pieces
            .iter()
            .map(|(a, b, r)| (*a, *b, r))
            .collect::<Vec<_>>();
        let cut = canal.plane_cut(&refs, point, normal, crossings, need)?;
        let (low, high) = (self.pieces[0].0, self.pieces[self.pieces.len() - 1].1);
        if cut.low < low || cut.high > high {
            return Err(OpError::Unsupported(
                "a moved law fillet whose end runs past its canal's surface",
            ));
        }
        let made = run(
            Curve::Nurbs(golf_core::geometry::NurbsCurve::new(cut.curve)?),
            *self.isometry.raw(),
        )?;
        Ok(match on[0] {
            0 => made,
            _ => made.reversed(),
        })
    }
}

/// The diagonal of the box round the part's vertices.
fn part_size(part: &Part) -> f64 {
    let mut points = part.vertices().map(|(_, v)| v.point_local());
    let Some(first) = points.next() else {
        return 0.;
    };
    let (lo, hi) = points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
    (hi - lo).length()
}

/// Where the two new surfaces meet nearest `near`, as a line or circle like `old`.
fn met(
    a: &Placed<Surface>,
    b: &Placed<Surface>,
    bounds: &Aabb<Vector3>,
    near: Point3,
    old: Shape,
) -> Result<Shape, OpError> {
    let found =
        golf_core::intersect::surfaces(a, b, bounds, BASE_TOLERANCE).map_err(|e| match e {
            golf_core::intersect::IntersectError::Tolerance(t) => OpError::Tolerance(t),
            _ => OpError::Unsupported("surfaces whose meeting could not be found"),
        })?;
    if found.branches.is_empty() {
        return Err(OpError::Invalid("faces moved apart where they met"));
    }
    let shapes = found
        .branches
        .iter()
        .filter_map(|branch| match *branch {
            Branch::Line { origin, direction } => Some(Shape::Line {
                point: origin,
                direction,
            }),
            Branch::Circle {
                centre,
                normal,
                radius,
                ..
            } => Some(Shape::Circle {
                centre,
                normal,
                radius,
            }),
            _ => None,
        })
        .collect::<Vec<_>>();
    let distance = |s: &Shape| (s.at(s.nearest(near)) - near).length();
    let same_kind = |s: &Shape| {
        matches!(
            (s, old),
            (Shape::Line { .. }, Shape::Line { .. }) | (Shape::Circle { .. }, Shape::Circle { .. })
        )
    };
    shapes
        .into_iter()
        .filter(same_kind)
        .min_by(|x, y| distance(x).total_cmp(&distance(y)))
        .ok_or(OpError::Unsupported(
            "moved faces that meet along a curve other than a line or circle",
        ))
}

/// Where surfaces `a` and `b` meet near the edge through `samples`, as a line or circle like
/// `old` and nearest `near`, searching a box round the samples grown by `reach`.
pub(crate) fn meeting(
    a: &Placed<Surface>,
    b: &Placed<Surface>,
    samples: &[Point3],
    near: Point3,
    reach: f64,
    old: Shape,
) -> Result<Shape, OpError> {
    let at = |p: Point3| Aabb { min: p, max: p };
    let [first, rest @ ..] = samples else {
        return Err(OpError::Invalid("an edge with no points"));
    };
    let bounds = rest
        .iter()
        .fold(at(*first), |b, p| b.union(&at(*p)))
        .grown(SEARCH_GROWTH * reach);
    met(a, b, &bounds, near, old)
}

/// The point where `shape` crosses `surface`, found from `guess` along the shape.
pub(crate) fn onto(
    shape: impl Into<Path>,
    surface: &Placed<Surface>,
    guess: Point3,
) -> Result<Point3, OpError> {
    let shape = shape.into();
    let mut s = shape.nearest(guess)?;
    for _ in 0..VERTEX_STEPS {
        let p = shape.at(s)?;
        let (q, n) = on_surface(surface, p)?;
        let along = shape.along(s)?;
        let rate = along.dot(n);
        if rate.abs() <= PARALLEL * along.length() {
            return Err(OpError::Unsupported(
                "a moved edge that runs along the face it should end on",
            ));
        }
        let step = (p - q).dot(n) / rate;
        s -= step;
        // The point is stored as a vertex, so it is needed to rounding. Its steps stop at a
        // tenth of that, or at the error of the step where the edge crosses the face at a
        // shallow angle.
        let size = rounding::size_of([p, q]);
        let stop = rounding::stop(rounding::of(size), size)
            .max(rounding::solution_error(along.length() / rate.abs(), size));
        if (along * step).length() <= stop {
            break;
        }
    }
    let found = shape.at(s)?;
    let (q, _) = on_surface(surface, found)?;
    if (found - q).length() > BASE_TOLERANCE {
        return Err(OpError::Unsupported(
            "a moved edge that does not meet the face it should end on",
        ));
    }
    Ok(found)
}

/// The run of `shape` from `start` to `end`, through the point of a circle nearest `middle`.
pub(crate) fn run_between(
    shape: Shape,
    start: Point3,
    end: Point3,
    middle: Point3,
) -> Result<Run, OpError> {
    match shape {
        Shape::Line { .. } => Ok(segment(start, end)?),
        Shape::Circle { .. } => {
            let middle = shape.at(shape.nearest(middle));
            let (circle, isometry) = Circle::through(&start, &middle, &end)?;
            Ok(run(Curve::Circle(circle), isometry)?)
        }
    }
}

/// Each vertex of a moved face where its new edges meet.
fn vertices(
    part: &Part,
    faces: &HashMap<FaceKey, NewFace>,
    shapes: &BTreeMap<EdgeKey, Path>,
    surface_of: &impl Fn(FaceKey) -> Result<Arc<Placed<Surface>>, OpError>,
) -> Result<HashMap<VertexKey, Point3>, OpError> {
    let mut points = HashMap::new();
    for (v, rec) in part.vertices() {
        let edges = part.vertex_edges(v)?;
        let around = part
            .vertex_query(v)
            .and_then(|vertex| vertex.incident_faces())?;
        let old = rec.point_local();
        let Some(&moved) = around.iter().find(|f| faces.contains_key(f)) else {
            points.insert(v, old);
            continue;
        };
        let guess = faces[&moved].moves.point(part, moved, old)?;
        if let Some([e]) = edges.iter().copied().collect_array() {
            // A closed edge's vertex: the nearest point of its new circle.
            let shape = &shapes[&e];
            points.insert(v, shape.at(shape.nearest(guess)?)?);
            continue;
        }
        // Faces that all move alike and are all tangent at the vertex move it with them.
        let moves = faces[&moved].moves;
        let normal = part.face(moved)?.surface_normal_at_local(old)?;
        let smooth = around.iter().try_fold(true, |smooth, &f| {
            Ok::<_, OpError>(
                smooth
                    & (faces.get(&f).is_some_and(|n| n.moves == moves)
                        && part
                            .face(f)?
                            .surface_normal_at_local(old)?
                            .cross(normal)
                            .length()
                            <= PARALLEL),
            )
        })?;
        if smooth {
            points.insert(v, guess);
            continue;
        }
        if around.len() < 3 {
            return Err(OpError::Unsupported(
                "moving the faces at a vertex of fewer than three faces",
            ));
        }
        // On the new edge that crosses the new surface of a face it is not on most squarely.
        let mut best: Option<(f64, &Path, FaceKey)> = None;
        for &e in edges {
            let Some(shape) = shapes.get(&e).filter(|s| !matches!(s, Path::Cut(_))) else {
                continue;
            };
            let on = part.edge_faces(e)?;
            for &third in around.iter().filter(|f| !on.contains(f)) {
                let (_, n) = on_surface(&*surface_of(third)?, guess)?;
                let square = shape.along(shape.nearest(guess)?)?.normalize().dot(n).abs();
                if best.is_none_or(|(b, ..)| square > b) {
                    best = Some((square, shape, third));
                }
            }
        }
        let (_, shape, third) = best.ok_or(OpError::Invalid("a vertex with no edges"))?;
        let found = onto(shape.clone(), &*surface_of(third)?, guess)?;
        // Of more than three faces, each must pass through the point the others give.
        if around.len() > 3 {
            for &f in &around {
                let (q, _) = on_surface(&*surface_of(f)?, found)?;
                let tolerance = BASE_TOLERANCE.max(rounding::of(rounding::size_of([found, q])));
                if (found - q).length() > tolerance {
                    return Err(OpError::Unsupported(
                        "a vertex whose moved faces do not meet in one point",
                    ));
                }
            }
        }
        points.insert(v, found);
    }
    Ok(points)
}

/// The part rebuilt with each moved face on its new surface, and each edge of one on its new line
/// or circle between its new ends.
fn rebuild(
    operation: &mut Operation,
    faces: &HashMap<FaceKey, NewFace>,
    shapes: &BTreeMap<EdgeKey, Path>,
    points: &HashMap<VertexKey, Point3>,
) -> Result<HashMap<EdgeKey, EdgeKey>, OpError> {
    let part = operation.part()?;
    let mut runs: HashMap<EdgeKey, Run> = HashMap::new();
    for (&e, shape) in shapes {
        let rec = part.edge_record(e)?;
        let [a, b] = rec.ends();
        let (start, end) = (points[&a], points[&b]);
        let (from, to) = rec.range();
        let old_middle = rec.curve_local().point(Umm((from.0 + to.0) / 2.));
        let old_way = rec.curve_local().tangent(from);
        let shape = match shape {
            Path::Shape(shape) => shape,
            Path::Curve(curve) => {
                let along = |p: Point3, hint: Umm| -> Result<f64, OpError> {
                    let u = curve.project(&p, Some(hint))?;
                    match (curve.point(u) - p).length() <= BASE_TOLERANCE {
                        true => Ok(u.0),
                        false => Err(OpError::Invalid("a moved edge that misses its vertex")),
                    }
                };
                runs.insert(
                    e,
                    Run {
                        curve: curve.clone(),
                        from: along(start, from)?,
                        to: along(end, to)?,
                        pcurve: None,
                        source: None,
                    },
                );
                continue;
            }
            Path::Cut(cut) => {
                runs.insert(e, cut.run(start, end)?);
                continue;
            }
        };
        let made = match *shape {
            Shape::Line { .. } => {
                let before = part.vertex(b)?.point_local() - part.vertex(a)?.point_local();
                check_ahead(before, start, end, rec.tolerance().max(BASE_TOLERANCE))?;
                run_between(*shape, start, end, start)?
            }
            Shape::Circle {
                centre,
                normal,
                radius,
            } if a == b => {
                // The whole circle, run the way the edge ran.
                let normal = match normal.cross(start - centre).dot(old_way) >= 0. {
                    true => normal,
                    false => -normal,
                };
                let isometry = isometry_from_axes(centre, normal, start - centre)?;
                run(Curve::Circle(Circle::full(radius)?), isometry)?
            }
            Shape::Circle { .. } => {
                let middle = part
                    .edge_faces(e)?
                    .iter()
                    .find_map(|f| faces.get(f).map(|n| n.moves.point(part, *f, old_middle)))
                    .transpose()?
                    .unwrap_or(old_middle);
                run_between(*shape, start, end, middle)?
            }
        };
        runs.insert(e, made);
    }
    let touched = part
        .faces()
        .map(|(f, _)| f)
        .filter(|&f| {
            faces.contains_key(&f)
                || part.face_record(f).is_ok_and(|r| {
                    r.loops()
                        .iter()
                        .flatten()
                        .any(|c| runs.contains_key(&c.edge_key()))
                })
        })
        .collect::<Vec<_>>();
    let mut edges = HashMap::new();
    let mut unchanged = HashMap::new();
    let ((), result) = crate::stage(operation, |edit, part| {
        let mut a = Assembler::new(edit, BASE_TOLERANCE);
        a.adopt_part(part, |v| {
            part.vertex(v)
                .is_ok_and(|r| points.get(&v) == Some(&r.point_local()))
        })?;
        for (f, rec) in part.faces() {
            if !touched.contains(&f) {
                for coedge in rec.loops().iter().flatten() {
                    let e = coedge.edge_key();
                    unchanged.insert(e, e);
                }
                continue;
            }
            let mut loops = Vec::new();
            for l in rec.loops() {
                let mut coedges = Vec::new();
                for c in l {
                    let run = match runs.get(&c.edge_key()) {
                        Some(r) if c.reversed => r.reversed(),
                        Some(r) => r.clone(),
                        None => Run::along(part.edge_record(c.edge_key())?, c),
                    };
                    let made = a.coedge(&run)?;
                    if edges.insert(c.edge_key(), made.edge).is_none()
                        && made.edge != a.edit.edge(c.edge_key())?
                    {
                        a.edit.add_continuation(
                            BatchEntity::Edge(made.edge),
                            part.source(Entity::Edge(c.edge_key()))?,
                        )?;
                    }
                    coedges.push(made);
                }
                loops.push(coedges);
            }
            // A moved face's old pcurves are on its old surface.
            let loops = match faces.contains_key(&f) {
                true => loops,
                false => a.keep_pcurves(loops, rec.loops())?,
            };
            let face = a.edit.face(f)?;
            let surface = match faces.get(&f) {
                Some(n) => {
                    let surface = a.edit.add_surface(n.surface.geometry.clone())?;
                    a.edit
                        .set_face_surface(face, surface, n.surface.isometry, n.same)?;
                    n.surface.clone()
                }
                None => rec.owned_surface_local(),
            };
            let loops = a.exact_pcurves(&surface, loops)?;
            a.edit.set_face_loops(face, loops)?;
            a.edit
                .add_continuation(BatchEntity::Face(face), part.source(Entity::Face(f))?)?;
        }
        a.source_vertices(part, points)?;
        Ok(())
    })?;
    // Loops that cross are faces moved past each other; other errors are given as they are.
    crate::fillet::refuse_crossing_loops(
        operation.part()?,
        touched
            .iter()
            .map(|&f| {
                result
                    .changes()
                    .face(f)
                    .and_then(|f| f.ok_or(golf_core::part::OperationError::Removed))
            })
            .collect::<Result<Vec<_>, _>>()?,
    )
    .map_err(|e| match e {
        OpError::Unsupported(_) => OpError::Invalid("faces moved past each other"),
        other => other,
    })?;
    for (old, reference) in edges {
        unchanged.insert(old, result.edge(reference)?);
    }
    let cleanup = operation.remove_unused()?;
    for edge in unchanged.values_mut() {
        *edge = cleanup
            .changes()
            .edge(*edge)?
            .ok_or(OpError::Invalid("a rebuilt edge was pruned"))?;
    }
    crate::assemble::shells(operation)?;
    Ok(unchanged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_round_and_along_a_cylinder_are_its_circles_and_lines_to_the_tolerance() {
        const RADIUS: f64 = 3.;
        const HEIGHT: f64 = 2.;
        let cylinder = Arc::new(Placed::new(
            Surface::Cylinder(
                golf_core::geometry::Cylinder::new(RADIUS).expect("a positive radius"),
            ),
            golf_spaces::Rigid::IDENTITY,
        ));
        let on_cylinder = |from: golf_spaces::Point2, to: golf_spaces::Point2| {
            let (line, isometry) =
                golf_core::geometry::Line::between(&from, &to).expect("distinct ends");
            let span = line.length();
            let pcurve = golf_core::geometry::Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("a rigid placement"),
            );
            let curve = golf_core::geometry::SpaceCurve::on_surface(cylinder.clone(), pcurve)
                .expect("a curve on the cylinder");
            (curve, span)
        };
        let round = 2. * core::f64::consts::PI * RADIUS;
        let (rim, rim_span) = on_cylinder(
            golf_spaces::Point2::new(0., HEIGHT),
            golf_spaces::Point2::new(round, HEIGHT),
        );
        let circle = |radius: f64| Shape::Circle {
            centre: Point3::new(0., 0., HEIGHT),
            normal: Vector3::Z,
            radius,
        };
        let range = (Umm(0.), Umm(rim_span));
        assert!(circle(RADIUS).covers_curve(&rim.borrowed(), range, BASE_TOLERANCE));
        assert!(!circle(RADIUS + 1e-5).covers_curve(&rim.borrowed(), range, BASE_TOLERANCE));
        let (side, side_span) = on_cylinder(
            golf_spaces::Point2::new(0., 0.),
            golf_spaces::Point2::new(0., HEIGHT),
        );
        let line = |x: f64| Shape::Line {
            point: Point3::new(x, 0., 0.),
            direction: Vector3::Z,
        };
        let range = (Umm(0.), Umm(side_span));
        assert!(line(RADIUS).covers_curve(&side.borrowed(), range, BASE_TOLERANCE));
        assert!(!line(RADIUS + 1e-5).covers_curve(&side.borrowed(), range, BASE_TOLERANCE));
    }

    #[test]
    fn points_on_a_line_or_circle_are_that_line_or_circle_and_others_neither() {
        let tolerance = 1e-9;
        let line = [0., 1., 2., 3.].map(|t| Point3::new(1., 2., 3.) + Vector3::new(1., 1., 0.) * t);
        assert!(matches!(
            Shape::through(&line, tolerance),
            Some(Shape::Line { .. })
        ));
        let on_circle = |a: f64| {
            Point3::new(
                2. * golf_spaces::real::cos(a),
                2. * golf_spaces::real::sin(a),
                1.,
            )
        };
        let arc = [0., 0.5, 1., 1.5].map(on_circle);
        let Some(Shape::Circle { centre, radius, .. }) = Shape::through(&arc, tolerance) else {
            panic!("an arc is a circle");
        };
        assert!((centre - Point3::new(0., 0., 1.)).length() <= tolerance);
        assert!((radius - 2.).abs() <= tolerance);
        // A whole circle comes back to its start.
        let whole = [0., 1., 2., 3., 0.].map(on_circle);
        assert!(matches!(
            Shape::through(&whole, tolerance),
            Some(Shape::Circle { .. })
        ));
        let bent = [
            Point3::ZERO,
            Point3::new(1., 0., 0.),
            Point3::new(2., 1., 0.),
            Point3::new(2., 3., 1.),
        ];
        assert!(Shape::through(&bent, tolerance).is_none());
        // 2-point line and 3-point open arc are supported.
        assert!(matches!(
            Shape::through(&[Point3::ZERO, Point3::new(3., 0., 0.)], tolerance),
            Some(Shape::Line { .. })
        ));
        let three_arc = [0., 0.5, 1.0].map(on_circle);
        assert!(matches!(
            Shape::through(&three_arc, tolerance),
            Some(Shape::Circle { .. })
        ));
    }

    #[test]
    fn covers_curve_accepts_nurbs_circle_and_rejects_between_quarter_bulge_and_sum_over_tol() {
        const TOL: f64 = 1e-4;
        // 1. Passing circular control: exact rational NURBS full circle and open quarter arc.
        let r = 2.0;
        let c0 = Point3::new(0., 0., 1.);
        let pt = |x: f64, y: f64| c0 + Vector3::new(x * r, y * r, 0.);
        let s = core::f64::consts::FRAC_1_SQRT_2;
        let nurbs_circ = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                golf_core::nurbs::KnotVector::new(
                    vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
                    2,
                    false,
                )
                .expect("circle knots"),
                vec![
                    pt(1., 0.),
                    pt(1., 1.),
                    pt(0., 1.),
                    pt(-1., 1.),
                    pt(-1., 0.),
                    pt(-1., -1.),
                    pt(0., -1.),
                    pt(1., -1.),
                    pt(1., 0.),
                ],
                Some(vec![1., s, 1., s, 1., s, 1., s, 1.]),
            )
            .expect("nurbs circle"),
        )
        .expect("valid nurbs");
        let span = nurbs_circ.span();
        let circ_curve = golf_core::geometry::SpaceCurve::free(
            Curve::Nurbs(nurbs_circ),
            golf_spaces::Rigid::IDENTITY,
        );
        let full_samples = (0..=4)
            .map(|i| circ_curve.point(Umm(span * f64::from(i) / 4.)))
            .collect::<Vec<_>>();
        let full_shape = Shape::through(&full_samples, TOL).expect("nurbs circle recognized");
        assert!(full_shape.covers_curve(&circ_curve.borrowed(), (Umm(0.), Umm(span)), TOL));
        let sub_samples = (0..=4)
            .map(|i| circ_curve.point(Umm(span * 0.25 * f64::from(i) / 4.)))
            .collect::<Vec<_>>();
        let sub_shape = Shape::through(&sub_samples, TOL).expect("subarc recognized");
        assert!(sub_shape.covers_curve(&circ_curve.borrowed(), (Umm(0.), Umm(span * 0.25)), TOL));

        // 1b. Degree-elevated rational cubic copy of the exact circle (at BASE_TOLERANCE = 1e-7
        // and radius 5 mm, where chord-sag halving alone cannot certify within 256 leaves):
        // generalized degree-2p Bernstein proof certifies both full circle and quarter arc.
        const TIGHT_TOL: f64 = BASE_TOLERANCE;
        let r5 = 5.0;
        let pt5 = |x: f64, y: f64| c0 + Vector3::new(x * r5, y * r5, 0.);
        let quad_pts = [
            pt5(1., 0.),
            pt5(1., 1.),
            pt5(0., 1.),
            pt5(-1., 1.),
            pt5(-1., 0.),
            pt5(-1., -1.),
            pt5(0., -1.),
            pt5(1., -1.),
            pt5(1., 0.),
        ];
        let quad_w = [1., s, 1., s, 1., s, 1., s, 1.];
        let mut cubic_pts = Vec::with_capacity(13);
        let mut cubic_w = Vec::with_capacity(13);
        for seg in 0..4 {
            let (p0, p1, p2) = (
                quad_pts[2 * seg],
                quad_pts[2 * seg + 1],
                quad_pts[2 * seg + 2],
            );
            let (w0, w1, w2) = (quad_w[2 * seg], quad_w[2 * seg + 1], quad_w[2 * seg + 2]);
            if seg == 0 {
                cubic_pts.push(p0);
                cubic_w.push(w0);
            }
            let w_q1 = (w0 + 2. * w1) / 3.;
            let p_q1 = (p0 * w0 + p1 * (2. * w1)) / (3. * w_q1);
            let w_q2 = (2. * w1 + w2) / 3.;
            let p_q2 = (p1 * (2. * w1) + p2 * w2) / (3. * w_q2);
            cubic_pts.push(p_q1);
            cubic_w.push(w_q1);
            cubic_pts.push(p_q2);
            cubic_w.push(w_q2);
            cubic_pts.push(p2);
            cubic_w.push(w2);
        }
        let cubic_circ = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                golf_core::nurbs::KnotVector::new(
                    vec![
                        0., 0., 0., 0., 1., 1., 1., 2., 2., 2., 3., 3., 3., 4., 4., 4., 4.,
                    ],
                    3,
                    false,
                )
                .expect("cubic circle knots"),
                cubic_pts,
                Some(cubic_w),
            )
            .expect("degree-elevated cubic circle"),
        )
        .expect("valid cubic nurbs");
        let cubic_span = cubic_circ.span();
        let cubic_curve = golf_core::geometry::SpaceCurve::free(
            Curve::Nurbs(cubic_circ),
            golf_spaces::Rigid::IDENTITY,
        );
        let cubic_shape = Shape::Circle {
            centre: c0,
            normal: Vector3::Z,
            radius: r5,
        };
        assert!(cubic_shape.covers_curve(
            &cubic_curve.borrowed(),
            (Umm(0.), Umm(cubic_span)),
            TIGHT_TOL,
        ));
        assert!(cubic_shape.covers_curve(
            &cubic_curve.borrowed(),
            (Umm(0.), Umm(cubic_span * 0.25)),
            TIGHT_TOL,
        ));

        // 2. Negative non-circular spline bulging off circle between 1/4 sample points: rejected!
        let on_c = |a: f64| {
            Point3::new(
                r * golf_spaces::real::cos(a),
                r * golf_spaces::real::sin(a),
                0.,
            )
        };
        let bulge_knots = golf_core::nurbs::KnotVector::new(
            vec![0., 0., 0.125, 0.25, 0.5, 0.75, 1., 1.],
            1,
            false,
        )
        .expect("knots");
        let bulge = golf_core::geometry::SpaceCurve::free(
            Curve::Nurbs(
                golf_core::geometry::NurbsCurve::new(
                    golf_core::nurbs::Spline::new(
                        bulge_knots,
                        vec![
                            on_c(0.),
                            Point3::new(2.05, 0.2, 0.),
                            on_c(0.25),
                            on_c(0.5),
                            on_c(0.75),
                            on_c(1.0),
                        ],
                        None,
                    )
                    .expect("bulging spline"),
                )
                .expect("valid nurbs"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let cand_circle = Shape::Circle {
            centre: Point3::ZERO,
            normal: Vector3::Z,
            radius: r,
        };
        assert!(!cand_circle.covers_curve(&bulge.borrowed(), (Umm(0.), Umm(1.)), TOL));

        // 3. Just-out-of-tolerance case: a straight chord connecting two points at radius
        // `r - 0.6 * TOL` separated by arc angle whose circle chord sag is `0.6 * TOL`:
        // endpoint residual (0.6 * TOL < TOL) and circle chord sag (0.6 * TOL < TOL) are each
        // individually < TOL, while their sum at the chord midpoint is ~1.2 * TOL > TOL -> rejected!
        let sag_target = 0.6 * TOL;
        let half_angle = golf_spaces::real::acos(1. - sag_target / r);
        let r_end = r - 0.6 * TOL;
        let p0 = Point3::new(
            r_end * golf_spaces::real::cos(-half_angle),
            r_end * golf_spaces::real::sin(-half_angle),
            0.,
        );
        let p1 = Point3::new(
            r_end * golf_spaces::real::cos(half_angle),
            r_end * golf_spaces::real::sin(half_angle),
            0.,
        );
        let (chord_line, chord_iso) = golf_core::geometry::Line::between(&p0, &p1).expect("chord");
        let chord_curve = golf_core::geometry::SpaceCurve::free(
            Curve::Line(chord_line),
            golf_spaces::Rigid::new(chord_iso).expect("rigid"),
        );
        assert!(cand_circle.distance(&p0) < TOL && cand_circle.distance(&p1) < TOL);
        assert!(
            !cand_circle.covers_curve(
                &chord_curve.borrowed(),
                (Umm(0.), Umm(chord_line.length())),
                TOL,
            ),
            "chord whose endpoint residual + circle sag exceeds TOL must be rejected"
        );

        // 4. End-to-end moved-edge resurface: offsetting a cylinder out creates full tangent
        // circles, and offsetting a box out creates open tangent arcs; offsetting both a second
        // time exercises the moved-points tangent branch and search box directly through resurface.
        const VOL_ROUNDING: f64 = 1e-8;
        let (mut cyl, _) = crate::cylinder(5., 10.).expect("cylinder");
        crate::offset(&mut cyl, 1.).expect("first cylinder offset");
        crate::offset(&mut cyl, 0.5).expect("second cylinder offset through tangent full circles");
        assert_eq!(cyl.validate(), Vec::new());
        // Rounded cylinder of radius 5 + 1.5, straight height 10, torus fillet radius 1.5.
        let r_cyl: f64 = 5.;
        let f_rad: f64 = 1.5;
        let expected_cyl_vol = core::f64::consts::PI * (r_cyl + f_rad).powi(2) * 10.
            + 2. * core::f64::consts::PI * r_cyl * r_cyl * f_rad
            + core::f64::consts::PI * core::f64::consts::PI * r_cyl * f_rad * f_rad
            + 4. / 3. * core::f64::consts::PI * f_rad.powi(3);
        let cyl_vol = cyl.mass_properties().expect("mass").volume;
        assert!(
            (cyl_vol - expected_cyl_vol).abs() <= VOL_ROUNDING * expected_cyl_vol,
            "cylinder offset volume {cyl_vol} vs {expected_cyl_vol}"
        );

        let (mut rounded_box, _) = crate::cuboid(10., 10., 10.).expect("box");
        crate::offset(&mut rounded_box, 1.).expect("first box offset");
        crate::offset(&mut rounded_box, 0.5).expect("second box offset through tangent open arcs");
        assert_eq!(rounded_box.validate(), Vec::new());
        let b_rad: f64 = 1.5;
        let expected_box_vol = 1000.
            + 600. * b_rad
            + 30. * core::f64::consts::PI * b_rad * b_rad
            + 4. / 3. * core::f64::consts::PI * b_rad.powi(3);
        let box_vol = rounded_box.mass_properties().expect("mass").volume;
        assert!(
            (box_vol - expected_box_vol).abs() <= VOL_ROUNDING * expected_box_vol,
            "box offset volume {box_vol} vs {expected_box_vol}"
        );
    }
}
