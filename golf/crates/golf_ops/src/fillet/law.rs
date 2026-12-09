/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The fillet along a line between two planes whose radius follows a B-spline law: a canal
//! surface for each stretch where the law is smooth, a cone or cylinder where it is linear, and,
//! where its slope jumps, a band of the ball there or the plane curve where the two stretches meet.

use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Isometry;
use golf_core::geometry::Placed;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::part::BASE_TOLERANCE;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_surfacing::Canal;
use golf_surfacing::Radius;
use golf_surfacing::Through;

use super::NewFace;
use super::linear::FilletCone;
use crate::OpError;
use crate::assemble::Run;
use crate::orient;
use crate::planar::Flat;
use crate::planar::meet;
use crate::planar::run;
use crate::planar::segment;

/// A radius that follows a B-spline along an edge: `radii` are its control values over the
/// clamped, non-decreasing `knots`. The knots have no unit: the first is at the edge's start
/// vertex, the last at its end vertex, and each knot between is at the same share of the edge's
/// length as of the range from the first knot to the last.
#[derive(Clone, Debug, PartialEq)]
pub struct RadiusLaw {
    /// The knots: finite, never decreasing, repeated the degree plus one times at each end. There
    /// are as many as the radii and the degree plus one, for a degree from 1 to 3.
    pub knots: Vec<f64>,
    /// The control radii, in millimetres, each positive.
    pub radii: Vec<f64>,
}

/// The highest degree of law a fillet takes.
const MOST_DEGREE: usize = 3;

/// The most steps a crossing of a contact with an end face is solved in.
const SOLVE_STEPS: usize = 60;

impl RadiusLaw {
    /// The law's degree, after checking its knots and radii.
    fn degree(&self) -> Result<usize, OpError> {
        let n = self.radii.len();
        let degree = self
            .knots
            .len()
            .checked_sub(n + 1)
            .filter(|d| (1..=MOST_DEGREE).contains(d))
            .ok_or(OpError::Invalid(
                "a radius law needs as many knots as radii and its degree plus one, of degree 1 \
                 to 3",
            ))?;
        if !self.knots.iter().all(|k| k.is_finite()) || self.knots.windows(2).any(|w| w[1] < w[0]) {
            return Err(OpError::Invalid(
                "a radius law's knots must be finite and never decrease",
            ));
        }
        let first = self.knots[0];
        let last = self.knots[self.knots.len() - 1];
        let clamped = self.knots[..=degree].iter().all(|k| *k == first)
            && self.knots[self.knots.len() - degree - 1..]
                .iter()
                .all(|k| *k == last);
        if !clamped || last <= first {
            return Err(OpError::Invalid(
                "a radius law's knots must repeat its degree plus one times at each end",
            ));
        }
        let inner = &self.knots[degree + 1..self.knots.len() - degree - 1];
        if inner
            .iter()
            .any(|k| inner.iter().filter(|j| *j == k).count() > degree)
        {
            return Err(OpError::Invalid(
                "a radius law's inner knot repeated more than its degree",
            ));
        }
        if !self.radii.iter().all(|r| r.is_finite() && *r > 0.) {
            return Err(OpError::Invalid(
                "a radius law whose control radii are not all positive",
            ));
        }
        Ok(degree)
    }

    /// The radius where every control radius is the same.
    pub(super) fn constant(&self) -> Result<Option<f64>, OpError> {
        self.degree()?;
        let r = self.radii[0];
        Ok(self.radii.iter().all(|x| *x == r).then_some(r))
    }

    /// The law's polynomial pieces along an edge of `length`, as `(from, to, radius)` in the
    /// distance from the edge's start vertex.
    pub(super) fn pieces(&self, length: f64) -> Result<Vec<(f64, f64, Radius)>, OpError> {
        let degree = self.degree()?;
        let (knots, points) = bezier_pieces(&self.knots, &self.radii, degree);
        let (first, last) = (knots[0], knots[knots.len() - 1]);
        let to_s = |k: f64| length * (k - first) / (last - first);
        let breaks = knots
            .iter()
            .skip(degree)
            .step_by(degree)
            .copied()
            .collect::<Vec<_>>();
        Ok(breaks
            .windows(2)
            .enumerate()
            .filter(|(_, w)| w[1] > w[0])
            .map(|(k, w)| {
                let (from, to) = (to_s(w[0]), to_s(w[1]));
                let b = &points[k * degree..=k * degree + degree];
                let h = to - from;
                // Bernstein to power coefficients in the share of the piece, then in length.
                let coefficients = (0..=degree)
                    .map(|j| {
                        let sum = (0..=j).fold(0., |sum, i| {
                            let sign = if (j - i) % 2 == 0 { 1. } else { -1. };
                            sum + sign * binomial(j, i) * b[i]
                        });
                        binomial(degree, j) * sum / h.powi(j as i32)
                    })
                    .collect();
                (
                    from,
                    to,
                    Radius {
                        start: from,
                        coefficients,
                    },
                )
            })
            .collect())
    }
}

/// The knots and control values of the B-spline with every inner knot repeated `degree` times, so
/// that each piece is a Bézier piece of `degree + 1` values, the last of one the first of the next.
fn bezier_pieces(knots: &[f64], values: &[f64], degree: usize) -> (Vec<f64>, Vec<f64>) {
    let mut knots = knots.to_vec();
    let mut values = values.to_vec();
    let last = knots[knots.len() - 1];
    let mut i = degree + 1;
    while i < knots.len() && knots[i] < last {
        let t = knots[i];
        let multiplicity = knots.iter().filter(|k| **k == t).count();
        for _ in multiplicity..degree {
            // The span holding t: the last knot at or before it.
            let k = knots.iter().rposition(|u| *u <= t).unwrap_or(degree);
            let mut inserted = Vec::with_capacity(values.len() + 1);
            for j in 0..=values.len() {
                let value = match j {
                    _ if j + degree <= k => values[j],
                    _ if j > k => values[j - 1],
                    _ => {
                        let alpha = (t - knots[j]) / (knots[j + degree] - knots[j]);
                        alpha * values[j] + (1. - alpha) * values[j - 1]
                    }
                };
                inserted.push(value);
            }
            values = inserted;
            knots.insert(k + 1, t);
        }
        i = knots
            .iter()
            .rposition(|u| *u == t)
            .map_or(knots.len(), |p| p + 1);
    }
    (knots, values)
}

fn binomial(n: usize, k: usize) -> f64 {
    (0..k.min(n - k)).fold(1., |c, i| c * (n - i) as f64 / (i + 1) as f64)
}

/// What a stretch of the law makes.
enum Shape {
    Cylinder(f64),
    Cone(FilletCone),
    Canal(Arc<Placed<Surface>>),
    /// The ruled surface between the contacts, for a flat section.
    Ruled(Arc<Placed<Surface>>),
}

/// A stretch of pieces whose radii join with their slopes.
struct Stretch {
    pieces: Vec<(f64, f64, Radius)>,
    shape: Shape,
}

/// Where the slope of the law jumps between two stretches.
enum Join {
    /// A band of the ball there between the circles each stretch leaves it on, each run from the
    /// first contact to the second.
    Band {
        arcs: [Run; 2],
        centre: Point3,
        radius: f64,
    },
    /// The curve where the two stretches meet, from the first contact to the second.
    Crease(Run),
}

/// The fillet of an edge whose radius follows a law.
pub(super) struct LawBlend {
    canal: Canal,
    stretches: Vec<Stretch>,
    joins: Vec<Join>,
    /// At the start and at the end of the edge, on each face, the line along the contact where it
    /// crosses the end face.
    pub lines: [[Through; 2]; 2],
    /// Where each contact crosses the end face, at the start and at the end.
    crossings: [[f64; 2]; 2],
    /// The fillet's end on each end face, from the first contact to the second.
    ends: [Run; 2],
}

impl LawBlend {
    /// The fillet along `canal`'s line of the law's `pieces`, between `vertices` on `end_faces`;
    /// for a `flat` section, the chamfer between the balls' contacts, ending on end faces square to
    /// the line.
    pub fn new(
        canal: Canal,
        pieces: Vec<(f64, f64, Radius)>,
        end_faces: [Flat; 2],
        vertices: [Point3; 2],
        flat: bool,
    ) -> Result<Self, OpError> {
        let size =
            rounding::size_of(vertices) + pieces.iter().map(|p| p.2.at(p.0)).fold(0., f64::max);
        // A flat section is one ruled face for each stretch whose slope joins, so that no face folds
        // inside it where the slope jumps.
        let groups = group(pieces)?;
        let mut crossings = [[0.; 2]; 2];
        let mut lines = [[Through {
            point: Point3::ZERO,
            direction: Vector3::X,
        }; 2]; 2];
        for end in [0, 1] {
            let piece = end_piece(&groups, end);
            for i in [0, 1] {
                let s = crossing(&canal, i, piece, end, &end_faces[end], size)?;
                let r = &piece.2;
                crossings[end][i] = s;
                lines[end][i] = Through {
                    point: canal.contact(i, s, r.at(s)),
                    direction: contact_step(&canal, i, r.slope(s)).normalize(),
                };
            }
        }
        if flat
            && crossings
                .iter()
                .any(|[a, b]| rounding::sign(a - b, rounding::of(size)) != rounding::Sign::Zero)
        {
            return Err(OpError::Unsupported(
                "a varying chamfer whose end face is not square to its edge",
            ));
        }
        let joins_kinds = groups.iter().skip(1).map(|g| g.1).collect::<Vec<_>>();
        let mut stretches = Vec::new();
        let mut ends = [None, None];
        let count = groups.len();
        for (k, (pieces, _)) in groups.into_iter().enumerate() {
            let outer = [k == 0, k + 1 == count];
            let linear = pieces.iter().all(|(a, b, r)| is_linear(r, *a, *b));
            let (from, to) = (pieces[0].0, pieces[pieces.len() - 1].1);
            let (r0, r1) = (pieces[0].2.at(from), pieces[pieces.len() - 1].2.at(to));
            let shape = match linear {
                _ if flat => {
                    let mut trimmed = pieces
                        .iter()
                        .map(|(a, b, r)| (*a, *b, r))
                        .collect::<Vec<_>>();
                    let last = trimmed.len() - 1;
                    if outer[0] {
                        trimmed[0].0 = crossings[0][0];
                    }
                    if outer[1] {
                        trimmed[last].1 = crossings[1][0];
                    }
                    let [first, second] = [0, 1].map(|i| canal.contact_curve(i, &trimmed));
                    let (first, second) = (first?, second?);
                    let net = first
                        .control_points()
                        .zip(second.control_points())
                        .flat_map(|(p, q)| [p, q])
                        .collect::<Vec<_>>();
                    let surface = golf_core::nurbs::NurbsSurface::new(
                        first.knots().clone(),
                        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
                            .map_err(golf_surfacing::SurfacingError::from)?,
                        net,
                        None,
                    )
                    .map_err(golf_surfacing::SurfacingError::from)?;
                    for end in [0, 1].into_iter().filter(|e| outer[*e]) {
                        let s = crossings[end][0];
                        let r = match end {
                            0 => pieces[0].2.at(s),
                            _ => pieces[pieces.len() - 1].2.at(s),
                        };
                        ends[end] = Some(segment(canal.contact(0, s, r), canal.contact(1, s, r))?);
                    }
                    let surface = golf_core::geometry::NurbsSurface::with_canal(
                        surface,
                        canal.record(&trimmed),
                    )?;
                    Shape::Ruled(Arc::new(Placed::new(
                        Surface::Nurbs(Box::new(surface)),
                        golf_spaces::Rigid::new(Isometry::<3>::identity())?,
                    )))
                }
                true if rounding::sign(r1 - r0, rounding::of(size)) == rounding::Sign::Zero => {
                    Shape::Cylinder(r0)
                }
                true => Shape::Cone(FilletCone::new(
                    [canal.centre(from, r0), canal.centre(to, r1)],
                    [r0, r1],
                )?),
                false => {
                    let mut extended = pieces.clone();
                    for end in [0, 1].into_iter().filter(|e| outer[*e]) {
                        let index = if end == 0 { 0 } else { extended.len() - 1 };
                        let (fitted, reach) = canal_end(
                            &canal,
                            &extended,
                            end,
                            &end_faces[end],
                            crossings[end],
                            size,
                        )?;
                        match end {
                            0 => extended[index].0 = reach,
                            _ => extended[index].1 = reach,
                        }
                        ends[end] = Some(fitted);
                    }
                    let refs = extended
                        .iter()
                        .map(|(a, b, r)| (*a, *b, r))
                        .collect::<Vec<_>>();
                    let surface = golf_core::geometry::NurbsSurface::with_canal(
                        canal.surface(&refs)?,
                        canal.record(&refs),
                    )?;
                    Shape::Canal(Arc::new(Placed::new(
                        Surface::Nurbs(Box::new(surface)),
                        golf_spaces::Rigid::new(Isometry::<3>::identity())?,
                    )))
                }
            };
            let stretch = Stretch { pieces, shape };
            for end in [0, 1] {
                if !outer[end] || ends[end].is_some() {
                    continue;
                }
                let s = crossings[end];
                let r = |i: usize| {
                    let (_, _, radius) = end_piece_of(&stretch, end);
                    radius.at(s[i])
                };
                let [a, b] = [0, 1].map(|i| canal.contact(i, s[i], r(i)));
                ends[end] =
                    Some(stretch.plane_cut(&canal, &end_faces[end], a, b, vertices[end])?);
            }
            stretches.push(stretch);
        }
        let joins = joins_kinds
            .iter()
            .enumerate()
            .map(|(k, band)| match flat {
                // Two ruled faces meet along the segment between the contacts where they meet.
                true => {
                    let (_, s, radius) = &stretches[k].pieces[stretches[k].pieces.len() - 1];
                    let r = radius.at(*s);
                    Ok(Join::Crease(segment(
                        canal.contact(0, *s, r),
                        canal.contact(1, *s, r),
                    )?))
                }
                false => join(&canal, &stretches[k], &stretches[k + 1], *band),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let [Some(start), Some(end)] = ends else {
            return Err(OpError::Invalid("a varying fillet without its ends"));
        };
        Ok(Self {
            canal,
            stretches,
            joins,
            lines,
            crossings,
            ends: [start, end],
        })
    }

    /// The fillet's end on the end face at the start (0) or end (1) of the edge, from the first
    /// contact to the second.
    pub fn end(&self, end: usize) -> &Run {
        &self.ends[end]
    }

    /// Where the fillet touches face `i`, from the edge's start to its end.
    pub fn contacts(&self, i: usize) -> Result<Vec<Run>, OpError> {
        (0..self.stretches.len())
            .map(|k| self.contact(k, i))
            .collect()
    }

    fn contact(&self, k: usize, i: usize) -> Result<Run, OpError> {
        let stretch = &self.stretches[k];
        let mut pieces = stretch
            .pieces
            .iter()
            .map(|(a, b, r)| (*a, *b, r))
            .collect::<Vec<_>>();
        if k == 0 {
            pieces[0].0 = self.crossings[0][i];
        }
        if k + 1 == self.stretches.len() {
            let last = pieces.len() - 1;
            pieces[last].1 = self.crossings[1][i];
        }
        match stretch.shape {
            Shape::Canal(_) | Shape::Ruled(_) => {
                let curve = self.canal.contact_curve(i, &pieces)?;
                run(
                    Curve::Nurbs(golf_core::geometry::NurbsCurve::new(curve)?),
                    Isometry::<3>::identity(),
                )
            }
            _ => {
                let (a, last) = (pieces[0], pieces[pieces.len() - 1]);
                segment(
                    self.canal.contact(i, a.0, a.2.at(a.0)),
                    self.canal.contact(i, last.1, last.2.at(last.1)),
                )
            }
        }
    }

    /// The boundary of stretch `k` at its start (0) or end (1), from the first contact to the
    /// second.
    fn boundary(&self, k: usize, end: usize) -> &Run {
        let join = match end {
            0 if k == 0 => return &self.ends[0],
            0 => &self.joins[k - 1],
            _ if k + 1 == self.stretches.len() => return &self.ends[1],
            _ => &self.joins[k],
        };
        match join {
            Join::Band { arcs, .. } => &arcs[usize::from(end == 0)],
            Join::Crease(run) => run,
        }
    }

    /// The faces of the fillet, their normals away from the part where `out` points.
    pub fn faces(&self, out: Vector3) -> Result<Vec<NewFace>, OpError> {
        let mut faces = Vec::new();
        for (k, stretch) in self.stretches.iter().enumerate() {
            let loops = vec![vec![
                self.contact(k, 0)?.reversed(),
                self.boundary(k, 0).clone(),
                self.contact(k, 1)?,
                self.boundary(k, 1).reversed(),
            ]];
            let (from, to) = (
                stretch.pieces[0].0,
                stretch.pieces[stretch.pieces.len() - 1].1,
            );
            let middle = (from + to) / 2.;
            let piece = stretch
                .pieces
                .iter()
                .find(|(a, b, _)| *a <= middle && middle <= *b)
                .unwrap_or(&stretch.pieces[0]);
            let at = match stretch.shape {
                Shape::Ruled(_) => {
                    let r = piece.2.at(middle);
                    (self.canal.contact(0, middle, r) + self.canal.contact(1, middle, r)) / 2.
                }
                _ => self.canal.point(&piece.2, middle, 0.5),
            };
            let across = self.canal.centre(0., 1.) - self.canal.centre(0., 0.);
            let surface = match &stretch.shape {
                Shape::Cylinder(r) => {
                    let (cylinder, isometry) = Cylinder::about(
                        self.canal.centre(from, *r),
                        self.canal.along(),
                        across,
                        *r,
                    )?;
                    Arc::new(Placed::new(
                        Surface::Cylinder(cylinder),
                        golf_spaces::Rigid::new(isometry)?,
                    ))
                }
                Shape::Cone(cone) => Arc::new(cone.surface(across)?),
                Shape::Canal(surface) | Shape::Ruled(surface) => surface.clone(),
            };
            let same = orient::same_sense(&surface, at, out)?;
            faces.push(NewFace {
                surface,
                same,
                loops,
            });
            if let Some(Join::Band {
                arcs,
                centre,
                radius,
            }) = self.joins.get(k)
            {
                let (sphere, isometry) = Sphere::about(*centre, self.canal.along(), -out, *radius)?;
                let surface =
                    Placed::new(Surface::Sphere(sphere), golf_spaces::Rigid::new(isometry)?);
                let middle = (arcs[0].middle() + arcs[1].middle()) / 2. - *centre;
                let at = *centre + middle.normalize() * *radius;
                let same = orient::same_sense(&surface, at, out)?;
                faces.push(NewFace {
                    surface: Arc::new(surface),
                    same,
                    loops: vec![vec![arcs[0].clone(), arcs[1].reversed()]],
                });
            }
        }
        Ok(faces)
    }
}

impl Stretch {
    /// Where `plane` cuts a cylinder or cone stretch, from `from` to `to` the way nearer `near`.
    fn plane_cut(
        &self,
        canal: &Canal,
        plane: &Flat,
        from: Point3,
        to: Point3,
        near: Point3,
    ) -> Result<Run, OpError> {
        match &self.shape {
            Shape::Cylinder(r) => {
                let s = self.pieces[0].0;
                let axis = Through {
                    point: canal.centre(s, *r),
                    direction: canal.along(),
                };
                let (curve, isometry, _) = golf_surfacing::cylinder_plane_arc(
                    &axis,
                    *r,
                    &plane.through(),
                    [&from, &to],
                    &near,
                    BASE_TOLERANCE,
                )?;
                run(curve, isometry)
            }
            Shape::Cone(cone) => cone.plane_arc(plane, from, to, near),
            Shape::Canal(_) | Shape::Ruled(_) => Err(OpError::Unsupported(
                "a varying fillet whose slope drops where a curved stretch meets another",
            )),
        }
    }
}

/// Pieces of a law in a stretch whose slopes join, with whether the slope rises where it starts.
type Group = (Vec<(f64, f64, Radius)>, bool);

/// The first piece of the law (`end` 0) or its last.
fn end_piece(groups: &[Group], end: usize) -> &(f64, f64, Radius) {
    match end {
        0 => &groups[0].0[0],
        _ => {
            let last = &groups[groups.len() - 1].0;
            &last[last.len() - 1]
        }
    }
}

fn end_piece_of(stretch: &Stretch, end: usize) -> &(f64, f64, Radius) {
    match end {
        0 => &stretch.pieces[0],
        _ => &stretch.pieces[stretch.pieces.len() - 1],
    }
}

/// The pieces in stretches whose slopes join, each after the first with whether the slope rises
/// where it starts (a band) rather than drops (a crease).
fn group(pieces: Vec<(f64, f64, Radius)>) -> Result<Vec<Group>, OpError> {
    let size = pieces
        .iter()
        .map(|(a, b, r)| r.at(*a).abs().max(r.at(*b).abs()) / (b - a))
        .fold(0., f64::max);
    let degree = pieces
        .iter()
        .map(|p| p.2.coefficients.len())
        .max()
        .ok_or(OpError::Invalid("a radius law of no pieces"))?;
    let mut groups: Vec<Group> = Vec::new();
    for piece in pieces {
        let Some((last, _)) = groups.last_mut() else {
            groups.push((vec![piece], false));
            continue;
        };
        let before = &last[last.len() - 1];
        let s = piece.0;
        let jump = piece.2.slope(s) - before.2.slope(s);
        match rounding::sign(jump, rounding::over(4 * degree * degree, size)) {
            rounding::Sign::Zero => last.push(piece),
            rounding::Sign::Positive => groups.push((vec![piece], true)),
            rounding::Sign::Negative => groups.push((vec![piece], false)),
            rounding::Sign::Unknown => {
                return Err(OpError::Invalid("a radius law whose slope is not finite"));
            }
        }
    }
    Ok(groups)
}

/// Whether the radius is linear from `a` to `b`: its Bernstein coefficients there are in a line.
fn is_linear(r: &Radius, a: f64, b: f64) -> bool {
    let c = r.bernstein(a, b);
    let size = c.iter().fold(0., |m: f64, x| m.max(x.abs()));
    let n = c.len() - 1;
    (1..n).all(|i| {
        let expected = c[0] + (c[n] - c[0]) * i as f64 / n as f64;
        rounding::sign(c[i] - expected, rounding::over(n + 1, size)) == rounding::Sign::Zero
    })
}

/// The move of the contact on plane `i` per length along the line where the radius changes by
/// `slope`.
fn contact_step(canal: &Canal, i: usize, slope: f64) -> Vector3 {
    let origin = canal.contact(i, 0., 0.);
    (canal.contact(i, 1., 0.) - origin) + (canal.contact(i, 0., 1.) - origin) * slope
}

/// The `s` where the contact on plane `i` of the canal of the law's first piece (`end` 0) or last
/// crosses `plane`. Refuses a crossing past the piece's other end.
fn crossing(
    canal: &Canal,
    i: usize,
    piece: &(f64, f64, Radius),
    end: usize,
    plane: &Flat,
    size: f64,
) -> Result<f64, OpError> {
    let (from, to, r) = piece;
    let n = plane.normal.normalize();
    let stop = rounding::stop(rounding::of(size), size);
    let mut s = if end == 0 { *from } else { *to };
    for _ in 0..SOLVE_STEPS {
        let p = canal.contact(i, s, r.at(s));
        let rate = contact_step(canal, i, r.slope(s)).dot(n);
        if rounding::sign(rate, rounding::of(1.)) == rounding::Sign::Zero {
            return Err(OpError::Unsupported(
                "a varying fillet whose contact runs along the face it ends on",
            ));
        }
        let step = (p - plane.point).dot(n) / rate;
        s -= step;
        if !s.is_finite() {
            break;
        }
        if step.abs() <= stop {
            let inside = match end {
                0 => s < *to,
                _ => s > *from,
            };
            if !inside {
                return Err(OpError::Unsupported(
                    "a varying fillet whose end face crosses it past the law's first or last piece",
                ));
            }
            return Ok(s);
        }
    }
    Err(OpError::Unsupported(
        "a varying fillet whose contact does not reach the face it ends on",
    ))
}

/// Where `plane` cuts the canal of a stretch's `pieces` at its start (`end` 0) or its end, from
/// the first contact to the second, crossing them at `crossings`; and how far past the stretch the
/// canal's surface must run to hold the cut.
///
/// The cut is fitted as a solver stops, within [`rounding::stop`] of the edge tolerance, with a
/// proven bound, over each piece its balls are on. The surface runs past the least or greatest `s`
/// of those balls by that range again and the fit's bound. A radius that would not stay positive
/// over that reach is refused, and so is a cut whose balls reach past the stretch's other end.
fn canal_end(
    canal: &Canal,
    pieces: &[(f64, f64, Radius)],
    end: usize,
    plane: &Flat,
    crossings: [f64; 2],
    size: f64,
) -> Result<(Run, f64), OpError> {
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        return Err(OpError::Invalid("a varying fillet of no pieces"));
    };
    let (from, to) = (first.0, last.1);
    let radius = match end {
        0 => &first.2,
        _ => &last.2,
    };
    let need = rounding::stop(BASE_TOLERANCE, size);
    let normal = plane
        .normal
        .try_normalize()
        .ok_or(OpError::Invalid("an end face with no normal"))?;
    let refs = pieces
        .iter()
        .map(|(a, b, r)| (*a, *b, r))
        .collect::<Vec<_>>();
    let cut = canal.plane_cut(&refs, plane.point, normal, crossings, need)?;
    let past = match end {
        0 => cut.high > to,
        _ => cut.low < from,
    };
    if past {
        return Err(OpError::Unsupported(
            "a varying fillet whose end face cuts it past the other end of its stretch",
        ));
    }
    let margin = cut.high - cut.low + cut.error;
    let (reach, a, b) = match end {
        0 => {
            let reach = from.min(cut.low) - margin;
            (reach, reach, from)
        }
        _ => {
            let reach = to.max(cut.high) + margin;
            (reach, to, reach)
        }
    };
    let degree = radius.coefficients.len();
    let (least, most) = radius.hull(a, b);
    if rounding::sign(least, rounding::over(degree, most)) != rounding::Sign::Positive {
        return Err(OpError::Unsupported(
            "a varying fillet whose radius reaches zero where its surface runs on to meet an end \
             face",
        ));
    }
    let fitted = run(
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(cut.curve)?),
        Isometry::<3>::identity(),
    )?;
    Ok((fitted, reach))
}

/// What joins stretches `left` and `right` where the slope jumps: a band where it rises, the
/// curve where they meet where it drops.
fn join(canal: &Canal, left: &Stretch, right: &Stretch, band: bool) -> Result<Join, OpError> {
    let (_, s, before) = &left.pieces[left.pieces.len() - 1];
    let (_, _, after) = &right.pieces[0];
    let r = before.at(*s);
    let slopes = [before.slope(*s), after.slope(*s)];
    let [a, b] = [0, 1].map(|i| canal.contact(i, *s, r));
    let centre = canal.centre(*s, r);
    if band {
        let arcs = slopes.map(|slope| {
            let (middle_centre, normal, _) = canal.circle(*s, r, slope);
            let near = canal.arc_middle(*s, r, slope);
            let (curve, isometry) =
                golf_surfacing::circle_arc(&middle_centre, &normal, &a, &b, &near)?;
            run(curve, isometry)
        });
        let [first, second] = arcs;
        return Ok(Join::Band {
            arcs: [first?, second?],
            centre,
            radius: r,
        });
    }
    // Two cones or cylinders round one ball meet in a plane curve through both contacts and the
    // point where their generators halfway between the contacts cross.
    let generator = |slope: f64| {
        let point = canal.arc_middle(*s, r, slope);
        let across = canal.centre(0., 1.) - canal.centre(0., 0.);
        let direction = canal.along() + (across + (point - centre) / r) * slope;
        (point, direction)
    };
    let m = meet(generator(slopes[0]), generator(slopes[1]))?;
    let plane = Flat {
        point: m,
        normal: (a - m).cross(b - m),
    };
    let crease = left.plane_cut(canal, &plane, a, b, m)?;
    // The crease and both stretches are symmetric about the plane halfway between the faces, and
    // the `s` of a point's ball changes linearly across a cone, so along the crease it is furthest
    // from its value at the contacts at `m`. `m` must be on both stretches.
    let (from, to) = (left.pieces[0].0, right.pieces[right.pieces.len() - 1].1);
    let reach = rounding::of(rounding::size_of([m, a, b]) + rounding::range_size(from, to));
    let within = |piece: &(f64, f64, Radius), lo: f64, hi: f64| {
        let at = ball_at(canal, &piece.2, m);
        at >= lo - reach && at <= hi + reach
    };
    if !within(&left.pieces[left.pieces.len() - 1], from, *s) || !within(&right.pieces[0], *s, to) {
        return Err(OpError::Unsupported(
            "a varying fillet whose crease, where the slope drops, runs past a stretch beside it",
        ));
    }
    Ok(Join::Crease(crease))
}

/// The `s` of the ball of the linear `radius` whose characteristic circle passes through `x`'s
/// plane square to the circle's axis: where `(x - c(s)) · c' + r(s) r'` is zero, which is linear in
/// `s` with `c(s) = o + e s + w r(s)`.
fn ball_at(canal: &Canal, radius: &Radius, x: Point3) -> f64 {
    let origin = canal.centre(0., 0.);
    let w = canal.centre(0., 1.) - origin;
    let e = canal.along();
    let k = radius.slope(radius.start);
    // r(s) = base + k s.
    let base = radius.at(0.);
    let axis = e + w * k;
    ((x - origin).dot(axis) - base * (w.dot(axis) - k)) / (1. + k * k * (w.length_squared() - 1.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_law_of_two_linear_spans_gives_two_pieces_in_length() {
        let law = RadiusLaw {
            knots: vec![0., 0., 0.5, 1., 1.],
            radii: vec![4., 2., 4.],
        };
        let pieces = law.pieces(20.).expect("a valid law");
        assert_eq!(pieces.len(), 2);
        assert_eq!((pieces[0].0, pieces[0].1, pieces[1].1), (0., 10., 20.));
        assert_eq!(pieces[0].2.coefficients, vec![4., -0.2]);
        assert_eq!(pieces[1].2.at(20.), 4.);
        assert_eq!(pieces[1].2.slope(15.), 0.2);
    }

    #[test]
    fn inner_knots_are_repeated_to_bezier_pieces_that_keep_the_law() {
        // A cubic law with one simple inner knot, evaluated by de Boor's algorithm at 0.7.
        let knots = [0., 0., 0., 0., 0.4, 1., 1., 1., 1.];
        let radii = [2., 3., 5., 3., 4.];
        let law = RadiusLaw {
            knots: knots.to_vec(),
            radii: radii.to_vec(),
        };
        let pieces = law.pieces(1.).expect("a valid law");
        assert_eq!(pieces.len(), 2);
        let t = 0.7;
        let k = 4;
        let mut d = (0..=3).map(|j| radii[j + k - 3]).collect::<Vec<_>>();
        for level in 1..=3 {
            for j in (level..=3).rev() {
                let i = j + k - 3;
                let alpha = (t - knots[i]) / (knots[i + 4 - level] - knots[i]);
                d[j] = (1. - alpha) * d[j - 1] + alpha * d[j];
            }
        }
        let bound = rounding::over(16, 5.);
        assert!(
            (pieces[1].2.at(t) - d[3]).abs() <= bound,
            "{} {}",
            pieces[1].2.at(t),
            d[3]
        );
        // The pieces meet with their value and slope at the simple knot, whose slopes are up to
        // ten times its radii.
        assert!((pieces[0].2.at(0.4) - pieces[1].2.at(0.4)).abs() <= bound);
        assert!((pieces[0].2.slope(0.4) - pieces[1].2.slope(0.4)).abs() <= rounding::over(16, 50.));
    }

    #[test]
    fn malformed_laws_are_refused() {
        let law = |knots: &[f64], radii: &[f64]| RadiusLaw {
            knots: knots.to_vec(),
            radii: radii.to_vec(),
        };
        assert!(law(&[0., 0., 1., 1.], &[1., 2.]).degree().is_ok());
        for bad in [
            law(&[0., 1.], &[1.]),
            law(&[0., 0., 1., 1.], &[1., -2.]),
            law(&[0., 0.5, 1., 1.], &[1., 2.]),
            law(
                &[0., 0., 0., 0., 0., 1., 1., 1., 1., 1.],
                &[1., 1., 1., 1., 1.],
            ),
            law(&[0., 0., 0.5, 0.5, 1., 1.], &[1., 2., 2., 1.]),
        ] {
            assert!(bad.degree().is_err(), "{bad:?}");
        }
    }
}
