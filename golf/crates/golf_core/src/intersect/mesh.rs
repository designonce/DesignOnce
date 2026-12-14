/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where a mesh face meets another face: each triangle's plane meets the other
//! surface in closed form, or by marching for surfaces with none, the curves clipped to the
//! triangle and sampled to the tolerance, chained across triangles by where their ends are, and
//! clipped to the other face.

use core::cmp::Ordering;
use core::f64::consts::TAU;
use std::collections::HashMap;

use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector1;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::Curve;
use crate::geometry::FaceGeometry;
use crate::geometry::Isometry;
use crate::geometry::Mapped;
use crate::geometry::MeshPatch;
use crate::geometry::Pcurve;
use crate::geometry::Placed;
use crate::geometry::Plane;
use crate::geometry::Polyline;
use crate::geometry::Surface;
use crate::geometry::meet::Track;
use crate::intersect::Branch;
use crate::intersect::IntersectError;
use crate::intersect::UnresolvedSection;
use crate::intersect::analytic::Analytic;
use crate::intersect::analytic::across;
use crate::intersect::face::Kept;
use crate::intersect::face::kept;

/// The most points one piece of a section may be sampled at before the tolerance counts as unmet.
const MOST_SAMPLES: usize = 1 << 20;
/// How near, as a share of the tolerance, two pieces' ends must be to be one point.
const JOIN: f64 = 1e-3;
/// Most secant steps finding where a marched curve crosses a triangle's edge.
const SECANT_STEPS: usize = 32;
/// How little, as a share of the tolerance, the last secant step moves along the edge.
const SETTLES: f64 = 1e-3;

/// A polyline where a mesh face meets another face, with its pcurve on the other face, which shares
/// the polyline's `u` at every corner.
#[derive(Clone, Debug)]
pub struct MeshSection {
    /// The polyline's corners, in order.
    pub points: Vec<Point3>,
    /// Whether the polyline runs from its last corner back to its first.
    pub closed: bool,
    /// The polyline's pcurve on the other face's surface.
    pub pcurve: Pcurve,
}

/// Where a mesh face meets another face.
#[derive(Clone, Debug)]
pub struct MeshMeeting {
    /// Where the triangles not on the other face's surface meet the other face.
    pub sections: Vec<MeshSection>,
    /// The indices of the triangles on the other face's surface with a corner or their middle on
    /// the face.
    pub coincident: Vec<usize>,
}

/// How far a point is from a surface.
#[derive(Clone, Copy, Debug)]
enum Level {
    /// Signed by the surface's normal.
    Signed(f64),
    /// From a nearest point where the surface's normal is within rounding of zero, so of no side.
    Unsigned(f64),
}

impl Level {
    fn distance(self) -> f64 {
        match self {
            Level::Signed(d) => d.abs(),
            Level::Unsigned(d) => d,
        }
    }

    /// The signed level; NaN where it has no side.
    fn signed(self) -> f64 {
        match self {
            Level::Signed(d) => d,
            Level::Unsigned(_) => f64::NAN,
        }
    }
}

/// How far `p` is from the surface, signed by its normal: in closed form for planes, cylinders,
/// spheres, cones and tori, and from the nearest point for other surfaces. A NaN distance where no
/// nearest point is found.
fn level(
    surface: crate::geometry::PlacedOwnerRef<'_, Surface>,
    analytic: &Option<Analytic>,
    p: &Point3,
) -> Level {
    let radial = |origin: &Point3, axis: &Vector3| {
        let d = p - origin;
        let h = d.dot(*axis);
        ((d - axis * h).length(), h)
    };
    Level::Signed(match analytic {
        Some(Analytic::Plane { origin, normal }) => normal.dot(p - origin),
        Some(Analytic::Cylinder {
            origin,
            axis,
            radius,
        }) => radial(origin, axis).0 - radius,
        Some(Analytic::Sphere { centre, radius }) => (p - centre).length() - radius,
        Some(Analytic::Cone {
            origin,
            axis,
            radius,
            half_angle,
        }) => {
            let (r, h) = radial(origin, axis);
            (r - (radius + h * real::tan(*half_angle))) * real::cos(*half_angle)
        }
        Some(Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        }) => {
            let (r, h) = radial(centre, axis);
            Vector2::new(r - major, h).length() - minor
        }
        None => {
            let local = surface.isometry.inverse_transform_point(*p);
            let Ok(uv) = surface.geometry.project(&local, None) else {
                return Level::Signed(f64::NAN);
            };
            let off = local - surface.geometry.point(uv);
            match crate::intersect::march::unit_normal(
                surface.geometry,
                surface.geometry.derivatives(uv),
            ) {
                Some(n) => off.dot(n),
                None => return Level::Unsigned(off.length()),
            }
        }
    })
}

/// A piece of a section inside one triangle: its points, and whether it closes inside it.
struct Piece {
    points: Vec<Point3>,
    closed: bool,
}

/// Where the branch crosses the line through `p` and `q`, between them, as the branch's parameter.
fn crossings_of(branch: &Branch, p: &Point3, q: &Point3, normal: &Vector3) -> Vec<f64> {
    let e = q - p;
    // Roots of `a w² + b w + c` with `w` from 0 to 1.
    let roots = |a: f64, b: f64, c: f64| -> Vec<f64> {
        // On [0, 1], |a*w²| <= |a|. At a root there, |c| <= |a| + |b|, so this
        // linearisation moves the edge share by at most 2*EPSILON / (1 - EPSILON).
        if a.abs() <= f64::EPSILON * (b.abs() + c.abs()) {
            return match b == 0. {
                true => vec![],
                false => vec![-c / b],
            };
        }
        let disc = b * b - 4. * a * c;
        if disc < 0. {
            return vec![];
        }
        let root = -(b + b.signum() * disc.sqrt()) / 2.;
        match root == 0. {
            true => vec![0.],
            false => vec![root / a, c / root],
        }
    };
    let on_edge = |w: f64| (-1e-12..=1. + 1e-12).contains(&w);
    match branch {
        Branch::Line { origin, direction } => {
            // In the plane, where `origin + direction s = p + e w`.
            let across_edge = normal.cross(e);
            let along = direction.dot(across_edge);
            if along.abs() <= f64::MIN_POSITIVE {
                return vec![];
            }
            let s = (p - origin).dot(across_edge) / along;
            let w = (origin + direction * s - p).dot(e) / e.length_squared();
            match on_edge(w) {
                true => vec![s],
                false => vec![],
            }
        }
        Branch::Circle {
            centre,
            normal: n,
            radius,
        } => {
            let d = p - centre;
            let x = across(n);
            let y = n.cross(x);
            roots(
                e.length_squared(),
                2. * d.dot(e),
                d.length_squared() - radius * radius,
            )
            .into_iter()
            .filter(|&w| on_edge(w))
            .map(|w| {
                let r = d + e * w;
                (real::atan2(r.dot(y), r.dot(x))).rem_euclid(TAU) * radius
            })
            .collect()
        }
        Branch::Ellipse {
            centre,
            major,
            normal: n,
            radii,
            start,
        } => {
            let y = n.cross(*major);
            let d = p - centre;
            let (dx, dy, ex, ey) = (
                d.dot(*major) / radii.0,
                d.dot(y) / radii.1,
                e.dot(*major) / radii.0,
                e.dot(y) / radii.1,
            );
            roots(
                ex * ex + ey * ey,
                2. * (dx * ex + dy * ey),
                dx * dx + dy * dy - 1.,
            )
            .into_iter()
            .filter(|&w| on_edge(w))
            .map(|w| (real::atan2(dy + ey * w, dx + ex * w) - start).rem_euclid(TAU))
            .collect()
        }
        Branch::Hyperbola {
            centre,
            major,
            normal: n,
            radii,
            start,
        } => {
            let y = n.cross(*major);
            let d = p - centre;
            let (dx, dy, ex, ey) = (
                d.dot(*major) / radii.0,
                d.dot(y) / radii.1,
                e.dot(*major) / radii.0,
                e.dot(y) / radii.1,
            );
            // The branch is where `x² - y² = 1` with `x` positive.
            roots(
                ex * ex - ey * ey,
                2. * (dx * ex - dy * ey),
                dx * dx - dy * dy - 1.,
            )
            .into_iter()
            .filter(|&w| on_edge(w) && dx + ex * w > 0.)
            .map(|w| real::asinh(dy + ey * w) - start)
            .collect()
        }
        Branch::Points {
            points, lengths, ..
        } => {
            let n = points.len();
            let across_edge = normal.cross(e);
            (0..lengths.len() - 1)
                .filter_map(|i| {
                    let (a, b) = (points[i], points[(i + 1) % n]);
                    let f = b - a;
                    let rate = f.dot(across_edge);
                    if rate.abs() <= f64::MIN_POSITIVE {
                        return None;
                    }
                    let t = (p - a).dot(across_edge) / rate;
                    let w = (a + f * t - p).dot(e) / e.length_squared();
                    ((0. ..=1.).contains(&t) && on_edge(w)).then(|| lengths[i] + t * f.length())
                })
                .collect()
        }
    }
}

/// The branch's points from parameter `a` to `b`, from `ends`, its points there, near enough
/// together that the chords between them stray from it by no more than `tolerance`. For a marched
/// branch, they are its marched points between, with points of both `surfaces` added until each
/// chord's middle is within `tolerance` of the point of both surfaces across it.
fn samples(
    branch: &Branch,
    (a, b): (f64, f64),
    ends: [Point3; 2],
    surfaces: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    tolerance: f64,
) -> Result<Vec<Point3>, IntersectError> {
    // The most the parameter may step: for a circle or ellipse, the arc whose sag is the
    // tolerance on the largest radius.
    let step = match branch {
        Branch::Line { .. } => b - a,
        Branch::Circle { radius, .. } => {
            let turn = 2. * real::acos(1. - (tolerance / radius).min(1.));
            turn.max(1e-9) * radius
        }
        Branch::Ellipse { radii, .. } => {
            let big = radii.0.max(radii.1);
            2. * real::acos(1. - (tolerance / big).min(1.)).max(1e-9)
        }
        // A step of the hyperbolic angle sags by at most `radii.0` times its square over 8, as an
        // arc of that radius does.
        Branch::Hyperbola { radii, .. } => {
            2. * real::acos(1. - (tolerance / radii.0).min(1.)).max(1e-9)
        }
        Branch::Points {
            points,
            closed,
            lengths,
            ..
        } => {
            return marched(points, lengths, *closed, (a, b), ends, surfaces, tolerance);
        }
    };
    let count = ((b - a) / step).ceil().max(1.);
    if count.is_nan() || count > MOST_SAMPLES as f64 {
        return Err(IntersectError::Unresolved(UnresolvedSection::TooLong));
    }
    let count = count as usize;
    Ok((0..=count)
        .map(|k| branch.point(a + (b - a) * k as f64 / count as f64))
        .collect())
}

/// The marched `points`, with their `lengths` as in [`Branch::Points`], from parameter `a` to `b`,
/// as for [`samples`].
fn marched(
    points: &[Point3],
    lengths: &[f64],
    closed: bool,
    (a, b): (f64, f64),
    ends: [Point3; 2],
    surfaces: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    tolerance: f64,
) -> Result<Vec<Point3>, IntersectError> {
    // Each point's parameter, and for a closed branch again a lap on, as ranges may reach past its
    // end.
    let laps = 1 + usize::from(closed);
    let round = lengths[lengths.len() - 1];
    let along = (0..laps).flat_map(|lap| {
        let past = lap as f64 * round;
        lengths.iter().zip(points).map(move |(l, p)| (l + past, *p))
    });
    let mut list = vec![ends[0]];
    list.extend(along.filter(|&(s, _)| a < s && s < b).map(|(_, p)| p));
    list.push(ends[1]);
    // Each chord split at the point of both surfaces across its middle until that point is
    // within the tolerance of the middle.
    let mut out = vec![list[0]];
    let mut stack = list
        .windows(2)
        .rev()
        .map(|w| (w[0], w[1]))
        .collect::<Vec<_>>();
    while let Some((p0, p1)) = stack.pop() {
        let middle = (p0 + p1) / 2.;
        if (p1 - p0).length() > tolerance {
            let q = crate::intersect::march::corrected(
                surfaces[0],
                surfaces[1],
                middle,
                Some(p1 - p0),
                tolerance,
            )
            .map_err(|_| IntersectError::Unresolved(UnresolvedSection::OffSurfaces))?
            .point;
            if (q - middle).length() > tolerance {
                stack.push((q, p1));
                stack.push((p0, q));
                continue;
            }
        }
        out.push(p1);
        if out.len() > MOST_SAMPLES {
            return Err(IntersectError::Unresolved(UnresolvedSection::TooLong));
        }
    }
    Ok(out)
}

/// Where the edge from `p` to `q` meets the other surface, found from `guess` near it; `guess`
/// where none is found within `tolerance`. The edge is taken in one order whichever triangle it is
/// of, so that the pieces either side meet at one point.
fn onto_edge(
    other: crate::geometry::PlacedOwnerRef<'_, Surface>,
    analytic: &Option<Analytic>,
    (p, q): (Point3, Point3),
    guess: Point3,
    tolerance: f64,
) -> Point3 {
    let order = (0..3).fold(Ordering::Equal, |o, i| o.then(p[i].total_cmp(&q[i])));
    let (from, to) = match order {
        Ordering::Greater => (q, p),
        _ => (p, q),
    };
    let e = to - from;
    let length = e.length();
    // A level of no side is NaN, which stops the search at `guess`.
    let f = |w: f64| level(other, analytic, &(from + e * w)).signed();
    let mut w0 = (guess - from).dot(e) / e.length_squared();
    let mut w1 = w0 + tolerance / length;
    let (mut f0, mut f1) = (f(w0), f(w1));
    for _ in 0..SECANT_STEPS {
        if f1 == f0 || !f1.is_finite() {
            break;
        }
        let w2 = w1 - f1 * (w1 - w0) / (f1 - f0);
        (w0, f0) = (w1, f1);
        w1 = w2;
        f1 = f(w1);
        if ((w1 - w0) * length).abs() <= tolerance * SETTLES {
            break;
        }
    }
    let on_edge = (0. ..=1.).contains(&w1);
    match on_edge && f1.abs() <= tolerance {
        true => from + e * w1,
        false => guess,
    }
}

/// The pieces of the branches where the triangle's plane, `surfaces[0]`, meets the other surface,
/// `surfaces[1]`, inside the triangle.
fn pieces(
    corners: [Point3; 3],
    corner_size: f64,
    branches: &[Branch],
    surfaces: [crate::geometry::PlacedOwnerRef<'_, Surface>; 2],
    analytic: &Option<Analytic>,
    tolerance: f64,
) -> Result<Vec<Piece>, IntersectError> {
    let a = corners[1] - corners[0];
    let b = corners[2] - corners[0];
    let normal = a.cross(b);
    let area = normal.length();
    if area <= rounding::of_cross(corner_size, a.length(), b.length()) {
        return Ok(Vec::new());
    }
    let n = normal / area;
    // Whether a point of the plane is inside the triangle.
    let inside = |x: &Point3| {
        (0..3).all(|k| {
            let (a, b) = (corners[k], corners[(k + 1) % 3]);
            n.cross(b - a).dot(x - a) >= 0.
        })
    };
    let edge = |k: usize| (corners[k], corners[(k + 1) % 3]);
    let mut out = Vec::new();
    for branch in branches {
        // Where the branch crosses each edge, with the edge.
        let mut ts = (0..3)
            .flat_map(|k| {
                let (p, q) = edge(k);
                crossings_of(branch, &p, &q, &n)
                    .into_iter()
                    .map(move |s| (s, k))
            })
            .collect::<Vec<_>>();
        ts.sort_by(|a, b| a.0.total_cmp(&b.0));
        ts.dedup_by(|a, b| (a.0 - b.0).abs() <= 1e-12 * (1. + b.0.abs()));
        // A piece's end where the branch crosses edge `k`; for a marched branch, on the edge
        // where it meets the other surface.
        let end = |s: f64, k: usize| {
            let at = branch.point(s);
            match branch {
                Branch::Points { .. } => onto_edge(surfaces[1], analytic, edge(k), at, tolerance),
                _ => at,
            }
        };
        match (branch.period(), ts.as_slice()) {
            // A closed curve crossing no edge is wholly inside the triangle or wholly outside it.
            (Some(round), []) => {
                if inside(&branch.point(0.)) {
                    let start = branch.point(0.);
                    let mut points =
                        samples(branch, (0., round), [start, start], surfaces, tolerance)?;
                    points.pop();
                    out.push(Piece {
                        points,
                        closed: true,
                    });
                }
            }
            (round, _) => {
                let mut spans = ts.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>();
                if let (Some(round), [first, .., last]) = (round, ts.as_slice()) {
                    spans.push((*last, (first.0 + round, first.1)));
                }
                for ((a, ka), (b, kb)) in spans {
                    if b - a <= 1e-12 * (1. + a.abs()) || !inside(&branch.point((a + b) / 2.)) {
                        continue;
                    }
                    let ends = [end(a, ka), end(b, kb)];
                    out.push(Piece {
                        points: samples(branch, (a, b), ends, surfaces, tolerance)?,
                        closed: false,
                    });
                }
            }
        }
    }
    Ok(out)
}

/// Every polyline where the mesh face's triangles, placed by `isometry`, meet the other face's
/// surface, within `tolerance`, clipped to the other face; and the triangles on the face. Refuses
/// a tolerance that is not finite and above zero; the default is golf's base tolerance, or the
/// rounding of the other face's coordinates where that is larger.
pub fn mesh_face(
    patch: &MeshPatch,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    other: FaceGeometry<'_>,
    tolerance: impl golf_spaces::IntoTolerance,
) -> Result<MeshMeeting, IntersectError> {
    let tolerance = tolerance
        .into_tolerance()?
        .resolve(crate::geometry::BASE_TOLERANCE, {
            let bounds = other.bounds();
            rounding::size_of([bounds.min, bounds.max])
        });
    let analytic = Analytic::of(other.surface);
    let facets = patch.facets();
    let points = facets
        .points()
        .iter()
        .map(|p| *isometry * *p)
        .collect::<Vec<_>>();
    let bounds = other.bounds().grown(tolerance * 10.);
    let mut found: Vec<Piece> = Vec::new();
    let mut coincident = Vec::new();
    for (index, tri) in facets.triangles().iter().enumerate() {
        let corners = tri.map(|i| points[i as usize]);
        let around = golf_bvh::Aabb::around(corners.into_iter());
        if !around.overlaps(&bounds) {
            continue;
        }
        // A triangle on the other surface, at its corners and its middle, lies on it.
        let middle = (corners[0] + corners[1] + corners[2]) / 3.;
        let tested = [corners[0], corners[1], corners[2], middle];
        if tested
            .iter()
            .all(|p| level(other.surface, &analytic, p).distance() <= tolerance)
        {
            if tested.iter().any(|p| other.contains(p, tolerance)) {
                coincident.push(index);
            }
            continue;
        }
        let Ok((plane, frame)) = Plane::through(corners[0], corners[1], corners[2]) else {
            continue;
        };
        let flat = Placed::new(
            Surface::Plane(plane),
            golf_spaces::Rigid::new(frame).map_err(crate::geometry::GeometryError::from)?,
        );
        let meeting =
            crate::intersect::surfaces(&flat, other.surface, &around.grown(tolerance), tolerance)?;
        let stopped = meeting.branches.iter().any(|b| match b {
            Branch::Points { stopped, .. } => stopped.iter().any(crate::intersect::Stop::short),
            _ => false,
        });
        if stopped {
            return Err(IntersectError::Unresolved(
                UnresolvedSection::StoppedInTriangle,
            ));
        }
        let corner_size = rounding::size_of(tri.map(|i| facets.points()[i as usize]))
            .max(isometry.translation().abs().max_element())
            .max(rounding::size_of(corners));
        found.extend(pieces(
            corners,
            corner_size,
            &meeting.branches,
            [flat.borrowed(), other.surface],
            &analytic,
            tolerance,
        )?);
    }
    let mut sections = Vec::new();
    for (line, closed) in chained(found, tolerance * JOIN) {
        if line.len() < 2 {
            continue;
        }
        sections.extend(clip(other.clone(), line, closed, tolerance)?);
    }
    Ok(MeshMeeting {
        sections,
        coincident,
    })
}

/// The pieces chained end to end where their ends are within `near`: each walk goes back to an
/// open end, or round to where it started, without passing a piece twice, then forward from there;
/// a chain is closed only where it comes back to its first piece.
fn chained(pieces: Vec<Piece>, near: f64) -> Vec<(Vec<Point3>, bool)> {
    let mut out = Vec::new();
    let (closed, open): (Vec<_>, Vec<_>) = pieces.into_iter().partition(|p| p.closed);
    out.extend(closed.into_iter().map(|p| (p.points, true)));
    let pieces = open
        .into_iter()
        .filter(|p| {
            p.points.len() > 1 && (p.points[p.points.len() - 1] - p.points[0]).length() > near
        })
        .collect::<Vec<_>>();
    // The ends, by the cell of a grid `near` wide they are in.
    let end = |i: usize, k: usize| match k {
        0 => pieces[i].points[0],
        _ => pieces[i].points[pieces[i].points.len() - 1],
    };
    let cell = |p: &Point3| [0, 1, 2].map(|k| (p[k] / near.max(f64::MIN_POSITIVE)).floor() as i64);
    let mut cells: HashMap<[i64; 3], Vec<(usize, usize)>> = HashMap::new();
    for i in 0..pieces.len() {
        for k in 0..2 {
            cells.entry(cell(&end(i, k))).or_default().push((i, k));
        }
    }
    // Each end's partner: the first other end at its point not already taken.
    let mut partner: Vec<[Option<(usize, usize)>; 2]> = vec![[None; 2]; pieces.len()];
    for i in 0..pieces.len() {
        for k in 0..2 {
            if partner[i][k].is_some() {
                continue;
            }
            let p = end(i, k);
            let [x, y, z] = cell(&p);
            let mut candidates = (x - 1..=x + 1)
                .flat_map(|a| {
                    (y - 1..=y + 1).flat_map(move |b| (z - 1..=z + 1).map(move |c| [a, b, c]))
                })
                .flat_map(|c| cells.get(&c).into_iter().flatten().copied())
                .filter(|&(j, l)| {
                    j != i && partner[j][l].is_none() && (end(j, l) - p).length() <= near
                })
                .collect::<Vec<_>>();
            candidates.sort_unstable();
            if let Some(&(j, l)) = candidates.first() {
                partner[i][k] = Some((j, l));
                partner[j][l] = Some((i, k));
            }
        }
    }
    let mut used = vec![false; pieces.len()];
    for start in 0..pieces.len() {
        if used[start] {
            continue;
        }
        // Back to an open end, or round to the start, each piece once.
        let mut seen = vec![false; pieces.len()];
        let (mut i, mut from) = (start, 0);
        seen[start] = true;
        while let Some((j, l)) = partner[i][from] {
            if j == start || seen[j] || used[j] {
                break;
            }
            seen[j] = true;
            (i, from) = (j, 1 - l);
        }
        // Forward from there; `from` is the end the walk enters each piece by.
        let first = i;
        let mut line: Vec<Point3> = Vec::new();
        let mut closed = false;
        loop {
            used[i] = true;
            let mut points = pieces[i].points.clone();
            if from == 1 {
                points.reverse();
            }
            if !line.is_empty() {
                points.remove(0);
            }
            line.extend(points);
            match partner[i][1 - from] {
                Some((j, _)) if j == first => {
                    closed = true;
                    break;
                }
                Some((j, l)) if !used[j] => (i, from) = (j, l),
                _ => break,
            }
        }
        if closed && line.len() > 1 {
            line.pop();
        }
        out.push((line, closed));
    }
    out
}

/// The parts of the polyline inside the other face, each with its pcurve there ([`kept`]).
fn clip(
    other: FaceGeometry<'_>,
    line: Vec<Point3>,
    closed: bool,
    tolerance: f64,
) -> Result<Vec<MeshSection>, IntersectError> {
    let n = line.len();
    let length = (0..n - usize::from(!closed))
        .map(|k| (line[(k + 1) % n] - line[k]).length())
        .sum::<f64>();
    let branch = Branch::points(line.clone(), closed, Vec::new());
    let pieces = match kept(
        &branch,
        (0., length),
        std::slice::from_ref(&other),
        tolerance,
        None,
        &[],
        &[],
    ) {
        Kept::Whole | Kept::WholeFrom(_) => return Ok(vec![section(other, line, true)?]),
        Kept::Pieces(pieces) => pieces,
    };
    // Each piece as its ends and the corners between, round a closed line past its end.
    pieces
        .into_iter()
        .map(|(s0, s1)| {
            let mut part = vec![branch.point(s0)];
            part.extend(branch.breaks(s0, s1).into_iter().map(|l| branch.point(l)));
            part.push(branch.point(s1));
            part.dedup();
            part
        })
        .filter(|p| p.len() > 1)
        .map(|p| section(other.clone(), p, false))
        .collect()
}

/// The section through `points`, with its pcurve on the other face: a polyline through the points'
/// parameters, each carried by whole periods next to the one before, run at the rate that meets
/// each corner at the polyline's `u` there.
fn section(
    other: FaceGeometry<'_>,
    points: Vec<Point3>,
    closed: bool,
) -> Result<MeshSection, IntersectError> {
    let periods = other.surface.geometry.periods();
    let mut uvs: Vec<Point2> = Vec::new();
    let mut ring = points.clone();
    if closed {
        ring.push(points[0]);
    }
    for p in &ring {
        let uv = other.uv(p).ok_or(IntersectError::Unresolved(
            UnresolvedSection::OutsideParameters,
        ))?;
        let uv = match uvs.last() {
            Some(last) => Vector2::from_fn(|i| match periods[i] {
                Some(t) => uv[i] - t * ((uv[i] - last[i]) / t).round(),
                None => uv[i],
            }),
            None => uv,
        };
        uvs.push(uv);
    }
    let space = Polyline::new(ring.clone())?;
    let flat = Polyline::new(uvs)?;
    let knots = |corners: &[f64]| {
        let mut k = vec![corners[0]];
        k.extend_from_slice(corners);
        k.push(corners[corners.len() - 1]);
        k
    };
    let map = crate::nurbs::Spline::new(
        crate::nurbs::KnotVector::new(knots(space.corners()), 1, false)?,
        flat.corners().iter().map(|&t| Vector1::new(t)).collect(),
        None,
    )?;
    let pcurve = Pcurve::new(
        Curve::Mapped(Mapped::new(Curve::Polyline(flat), map)?),
        golf_spaces::Rigid::IDENTITY,
    );
    Ok(MeshSection {
        points: ring,
        closed,
        pcurve,
    })
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn an_edge_one_float_inside_a_circle_cuts_it_twice() {
        let circle = Branch::Circle {
            centre: Point3::ZERO,
            normal: Vector3::Z,
            radius: 1.,
        };
        for (y, count) in [(1_f64.next_down(), 2), (1_f64.next_up(), 0)] {
            let p = Point3::new(-1., y, 0.);
            let q = Point3::new(1., y, 0.);
            assert_eq!(crossings_of(&circle, &p, &q, &Vector3::Z).len(), count);
        }
    }

    #[test]
    fn a_short_radial_edge_crosses_the_circle_on_either_side_of_the_linear_cutoff() {
        let circle = Branch::Circle {
            centre: Point3::ZERO,
            normal: Vector3::Z,
            radius: 1.,
        };
        // For a radial edge of length L starting near unit radius, a / |b| is about L / 2.
        // Both edges reach the circle. Shifting the same edges outward leaves no crossing.
        for length in [f64::EPSILON, 4. * f64::EPSILON] {
            for (start, count) in [(1. - length / 2., 1), (1. + length, 0)] {
                let p = start * Point3::X;
                let q = p + length * Vector3::X;
                let roots = crossings_of(&circle, &p, &q, &Vector3::Z);
                assert_eq!(roots.len(), count);
                for s in roots {
                    assert!(circle.point(s).distance(Point3::X) <= f64::EPSILON);
                }
            }
        }
    }

    #[test]
    fn a_line_cuts_a_triangle_only_when_its_area_is_resolved() {
        let plane = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
        let origin = Point3::new(1e8, 0., 0.);
        let cut = |height: f64| {
            let corners = [origin, origin + Vector3::X, origin + height * Vector3::Y];
            let branch = Branch::Line {
                origin: origin + (height / 2.) * Vector3::Y,
                direction: Vector3::X,
            };
            pieces(
                corners,
                rounding::size_of(corners),
                &[branch],
                [plane.borrowed(); 2],
                &None,
                0.,
            )
            .expect("line clipped to the triangle")
        };
        assert!(cut(0.5e-4).is_empty());
        // The line runs from the triangle's side along y to the midpoint of its long side.
        let resolved = cut(2e-4);
        let [piece] = resolved.as_slice() else {
            panic!("one piece, not {}", resolved.len());
        };
        let start = origin + 1e-4 * Vector3::Y;
        assert_eq!(piece.points, [start, start + 0.5 * Vector3::X]);
        assert!(!piece.closed);
    }

    #[test]
    fn a_point_off_a_patch_of_unresolved_normal_is_not_on_it() {
        // S(u, v) = (u + v, 5e-13 v, 0): its tangents' cross product is within rounding of zero.
        let knots = crate::nurbs::KnotVector::bezier(1).expect("a linear knot vector");
        let corners = [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
            .map(|(u, v)| Point3::new(u + v, 5e-13 * v, 0.))
            .to_vec();
        let patch = crate::nurbs::SplineSurface::new(knots.clone(), knots, corners, None)
            .expect("a bilinear patch");
        let surface = Placed::new(
            Surface::Nurbs(crate::geometry::NurbsSurface::new(patch)),
            golf_spaces::Rigid::IDENTITY,
        );
        let tolerance = 1e-6;
        let on = Point3::new(1., 2.5e-13, 0.);
        let off = on + Vector3::Z * 1e-3;
        assert!(level(surface.borrowed(), &None, &on).distance() <= tolerance);
        assert!(level(surface.borrowed(), &None, &off).distance() > tolerance);
        // An edge along x 1e-3 above the patch never meets it.
        let edge = (off, off + Vector3::X);
        assert_eq!(
            onto_edge(surface.borrowed(), &None, edge, off, tolerance),
            off
        );
    }
}
