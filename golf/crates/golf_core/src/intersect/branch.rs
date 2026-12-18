/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::borrow::Cow;

use golf_bvh::Aabb;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::geometry::Sinusoid;
use crate::geometry::meet::Track;
use crate::intersect::analytic::across;

/// One curve where two surfaces meet, with a parameter of its own.
#[derive(Clone, Debug)]
pub enum Branch {
    /// Through `origin` along unit `direction`; the parameter is the distance from `origin`.
    Line {
        /// A point of the line, where the parameter is zero.
        origin: Point3,
        /// The unit direction the parameter increases along.
        direction: Vector3,
    },
    /// About `centre` in the plane with unit `normal`; the parameter is the distance round from
    /// the point along `across` the normal.
    Circle {
        /// The centre.
        centre: Point3,
        /// The unit normal of the circle's plane; the circle turns anticlockwise about it.
        normal: Vector3,
        /// The radius, in millimetres.
        radius: f64,
    },
    /// About `centre`, `radii.0` along unit `major` and `radii.1` across it in the plane with unit
    /// `normal`; the parameter is the angle from `start`, an angle from `major`.
    Ellipse {
        /// The centre.
        centre: Point3,
        /// The unit direction of the first radius.
        major: Vector3,
        /// The unit normal of the ellipse's plane; the ellipse turns anticlockwise about it.
        normal: Vector3,
        /// The radii along `major` and across it, in millimetres.
        radii: (f64, f64),
        /// The angle from `major`, in radians, where the parameter is zero.
        start: f64,
    },
    /// One branch of a hyperbola about `centre`, its vertex `radii.0` along unit `major`, with
    /// `radii.1` across it in the plane with unit `normal`: the points `centre + major radii.0
    /// cosh t + (normal × major) radii.1 sinh t`, for the parameter `t - start`.
    Hyperbola {
        /// The centre, where the asymptotes cross.
        centre: Point3,
        /// The unit direction from the centre to the branch's vertex.
        major: Vector3,
        /// The unit normal of the hyperbola's plane.
        normal: Vector3,
        /// The distance from the centre to the vertex, and the conjugate radius across it, in
        /// millimetres.
        radii: (f64, f64),
        /// The hyperbolic angle from the vertex where the parameter is zero.
        start: f64,
    },
    /// Points traced along the curve; the parameter is the distance along them. `stopped` says
    /// why tracing ended short of leaving the box or closing, at either end. Made by
    /// [`Branch::points`].
    Points {
        /// The points, in order along the curve.
        points: Vec<Point3>,
        /// Whether the curve runs from the last point back to the first.
        closed: bool,
        /// Why tracing stopped, for each end where it stopped short of leaving the box.
        stopped: Vec<Stop>,
        /// The distance along the points to each, from 0; for a closed branch, one more, the
        /// distance back to the first.
        lengths: Vec<f64>,
    },
}

/// Why tracing a branch ended before it left its box or came back to its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// No point of both surfaces was found near the next step, or the curve turned too far in it,
    /// however short; or the surfaces' normals were parallel there.
    Corrector,
    /// The branch reached the most points one may have.
    PointLimit,
    /// The walk left a face without finding a boundary point to end on.
    TrimExit,
    /// The branch reached an edge of a surface's clamped rectangle, where the surface ends: the
    /// branch ends there too, and is not short.
    SurfaceEnd,
}

impl Stop {
    /// Whether the branch may go on past the stop, so that it was traced short.
    pub fn short(&self) -> bool {
        *self != Stop::SurfaceEnd
    }
}

impl Branch {
    /// Points traced along a curve, with the distances along them.
    pub fn points(points: Vec<Point3>, closed: bool, stopped: Vec<Stop>) -> Branch {
        let n = points.len();
        let chords = (n + usize::from(closed)).saturating_sub(1);
        let lengths = core::iter::once(0.)
            .chain((0..chords).scan(0., |along, i| {
                *along += (points[(i + 1) % n] - points[i]).length();
                Some(*along)
            }))
            .collect();
        Branch::Points {
            points,
            closed,
            stopped,
            lengths,
        }
    }

    /// The point at parameter `s`. A traced branch is clamped to its ends, or wraps round where
    /// it is closed.
    pub fn point(&self, s: f64) -> Point3 {
        match self {
            Branch::Line { origin, direction } => origin + direction * s,
            Branch::Circle {
                centre,
                normal,
                radius,
            } => {
                let x = across(normal);
                let y = normal.cross(x);
                let (sin, cos) = real::sin_cos(s / radius);
                centre + (x * cos + y * sin) * *radius
            }
            Branch::Ellipse {
                centre,
                major,
                normal,
                radii,
                start,
            } => {
                let (at, out, along) = ellipse_frame(centre, major, normal, *radii, *start);
                conic(at, out, along, s)
            }
            Branch::Hyperbola {
                centre,
                major,
                normal,
                radii,
                start,
            } => {
                let (at, out, along) = hyperbola_frame(centre, major, normal, *radii, *start);
                hyperbolic(at, out, along, s)
            }
            Branch::Points {
                points,
                closed,
                lengths,
                ..
            } => {
                if lengths.len() < 2 {
                    return points[0];
                }
                let (i, left) = chord(lengths, *closed, s);
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                let chord = lengths[i + 1] - lengths[i];
                a + (b - a) * ((left - lengths[i]) / chord.max(f64::MIN_POSITIVE)).min(1.)
            }
        }
    }

    /// The length of the parameter round once, for a closed branch.
    pub fn period(&self) -> Option<f64> {
        match self {
            Branch::Line { .. } | Branch::Hyperbola { .. } => None,
            Branch::Circle { radius, .. } => Some(TAU * radius),
            Branch::Ellipse { .. } => Some(TAU),
            Branch::Points {
                closed, lengths, ..
            } => closed.then(|| lengths[lengths.len() - 1]),
        }
    }

    /// How long the branch is from `s0` to `s1`; for an ellipse or hyperbola, the length of
    /// `CHORDS` chords along it, a little short of the arc's.
    pub fn length(&self, s0: f64, s1: f64) -> f64 {
        match self {
            Branch::Ellipse { .. } | Branch::Hyperbola { .. } => (0..CHORDS)
                .map(|k| {
                    let at = |k: usize| s0 + (s1 - s0) * k as f64 / CHORDS as f64;
                    (self.point(at(k + 1)) - self.point(at(k))).length()
                })
                .sum(),
            _ => s1 - s0,
        }
    }

    /// Whether the branch closes on itself.
    pub fn closed(&self) -> bool {
        match self {
            Branch::Line { .. } | Branch::Hyperbola { .. } => false,
            Branch::Circle { .. } | Branch::Ellipse { .. } => true,
            Branch::Points { closed, .. } => *closed,
        }
    }

    /// The parts of the branch to look along near `bounds`, each with its range of the parameter:
    /// the part of a line inside `bounds`, all of a marched branch, and each arc of a circle or
    /// ellipse inside `bounds`, or once round all of it where no part is outside, and each arc of a
    /// hyperbola inside `bounds`. Ranges reach a little past the box each way, but not past a
    /// whole turn. An ellipse's or hyperbola's arc has its parameter measured from the arc's
    /// middle.
    pub fn ranges(&self, bounds: &Aabb<Vector3>) -> Vec<(Cow<'_, Branch>, (f64, f64))> {
        match self {
            Branch::Line { origin, direction } => {
                let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
                for i in 0..3 {
                    let (o, d) = (origin[i], direction[i]);
                    let (a, b) = (bounds.min[i], bounds.max[i]);
                    if d.abs() < 1e-15 {
                        if o < a || o > b {
                            return Vec::new();
                        }
                        continue;
                    }
                    let (t0, t1) = ((a - o) / d, (b - o) / d);
                    lo = lo.max(t0.min(t1));
                    hi = hi.min(t0.max(t1));
                }
                let past = (hi - lo) * PAST;
                match lo < hi {
                    true => vec![(Cow::Borrowed(self), (lo - past, hi + past))],
                    false => Vec::new(),
                }
            }
            Branch::Circle {
                centre,
                normal,
                radius,
            } => {
                let x = across(normal) * *radius;
                arcs_inside(centre + x, x, normal.cross(x), bounds)
                    .into_iter()
                    .map(|(lo, hi)| (Cow::Borrowed(self), (lo * radius, hi * radius)))
                    .collect()
            }
            Branch::Ellipse {
                centre,
                major,
                normal,
                radii,
                start,
            } => {
                let (at, out, along) = ellipse_frame(centre, major, normal, *radii, *start);
                let arcs = arcs_inside(at, out, along, bounds);
                if arcs == [(0., TAU)] {
                    return vec![(Cow::Borrowed(self), (0., TAU))];
                }
                // Each arc found again about its middle, where its ends are found to the precision
                // of their distance from it.
                arcs.into_iter()
                    .filter_map(|(lo, hi)| {
                        let start = start + (lo + hi) / 2.;
                        let (at, out, along) = ellipse_frame(centre, major, normal, *radii, start);
                        let range = arcs_inside(at, out, along, bounds)
                            .into_iter()
                            .min_by(|x, y| from_zero(*x).total_cmp(&from_zero(*y)))?;
                        let arc = Branch::Ellipse {
                            centre: *centre,
                            major: *major,
                            normal: *normal,
                            radii: *radii,
                            start,
                        };
                        Some((Cow::Owned(arc), range))
                    })
                    .collect()
            }
            Branch::Hyperbola {
                centre,
                major,
                normal,
                radii,
                start,
            } => {
                let (at, out, along) = hyperbola_frame(centre, major, normal, *radii, *start);
                hyperbolic_arcs_inside(at, out, along, bounds)
                    .into_iter()
                    .filter_map(|(lo, hi)| {
                        let start = start + (lo + hi) / 2.;
                        let (at, out, along) =
                            hyperbola_frame(centre, major, normal, *radii, start);
                        let range = hyperbolic_arcs_inside(at, out, along, bounds)
                            .into_iter()
                            .min_by(|x, y| from_zero(*x).total_cmp(&from_zero(*y)))?;
                        let arc = Branch::Hyperbola {
                            centre: *centre,
                            major: *major,
                            normal: *normal,
                            radii: *radii,
                            start,
                        };
                        Some((Cow::Owned(arc), range))
                    })
                    .collect()
            }
            Branch::Points { lengths, .. } => {
                vec![(Cow::Borrowed(self), (0., lengths[lengths.len() - 1]))]
            }
        }
    }
}

impl Track<Vector3> for Branch {
    fn at(&self, s: f64) -> Point3 {
        self.point(s)
    }

    fn along(&self, s: f64) -> Vector3 {
        match self {
            Branch::Line { direction, .. } => *direction,
            Branch::Circle { normal, radius, .. } => {
                let x = across(normal);
                let (sin, cos) = real::sin_cos(s / radius);
                normal.cross(x) * cos - x * sin
            }
            Branch::Ellipse {
                centre,
                major,
                normal,
                radii,
                start,
            } => {
                let (_, out, along) = ellipse_frame(centre, major, normal, *radii, *start);
                along * real::cos(s) - out * real::sin(s)
            }
            Branch::Hyperbola {
                centre,
                major,
                normal,
                radii,
                start,
            } => {
                let (_, out, along) = hyperbola_frame(centre, major, normal, *radii, *start);
                along * real::cosh(s) + out * real::sinh(s)
            }
            Branch::Points {
                points,
                closed,
                lengths,
                ..
            } => {
                if lengths.len() < 2 || lengths[lengths.len() - 1] <= 0. {
                    return Vector3::ZERO;
                }
                let (i, _) = chord(lengths, *closed, s);
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                (b - a) / (lengths[i + 1] - lengths[i]).max(f64::MIN_POSITIVE)
            }
        }
    }

    fn sinusoid(&self) -> Option<(Sinusoid<Vector3>, golf_spaces::Rigid<Isometry3>)> {
        let from = |o: Point3| golf_spaces::Rigid::new(Isometry3::from_translation(o)).ok();
        let zero = Vector3::ZERO;
        match self {
            Branch::Line { origin, direction } => Some((
                Sinusoid::new(*direction, zero, zero, 0., 1.).ok()?,
                from(*origin)?,
            )),
            Branch::Circle {
                centre,
                normal,
                radius,
            } => {
                let x = across(normal) * *radius;
                let s = Sinusoid::new(zero, x, normal.cross(x), 1. / radius, TAU * radius).ok()?;
                Some((s, from(*centre)?))
            }
            Branch::Ellipse {
                centre,
                major,
                normal,
                radii,
                start,
            } => {
                // Found from the centre, its points are only as near as its major radius's
                // rounding: one much longer than it is wide is searched from its own points.
                if radii.0.max(radii.1) > LONGEST_CLOSED_FORM * radii.0.min(radii.1) {
                    return None;
                }
                let (at, out, along) = ellipse_frame(centre, major, normal, *radii, *start);
                Some((
                    Sinusoid::new(zero, out, along, 1., TAU).ok()?,
                    from(at - out)?,
                ))
            }
            Branch::Hyperbola { .. } | Branch::Points { .. } => None,
        }
    }

    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        let Branch::Points {
            closed, lengths, ..
        } = self
        else {
            return Vec::new();
        };
        let length = lengths[lengths.len() - 1];
        // A closed branch's corners come round again every turn.
        let turns = match *closed && length > 0. {
            true => (lo / length).floor() as i64..=(hi / length).ceil() as i64,
            false => 0..=0,
        };
        turns
            .flat_map(|k| lengths.iter().map(move |l| l + k as f64 * length))
            .filter(|t| *t > lo && *t < hi)
            .collect()
    }

    fn straight_between_breaks(&self) -> bool {
        matches!(self, Branch::Points { .. })
    }
}

/// An ellipse's point at `start`, the vector to it from the centre, and the derivative there by
/// the angle. Points near `start` are found from these to the precision of their distance from
/// it, however far the centre is.
fn ellipse_frame(
    centre: &Point3,
    major: &Vector3,
    normal: &Vector3,
    radii: (f64, f64),
    start: f64,
) -> (Point3, Vector3, Vector3) {
    let (u, v) = (major * radii.0, normal.cross(*major) * radii.1);
    let (sin, cos) = real::sin_cos(start);
    let out = u * cos + v * sin;
    (centre + out, out, v * cos - u * sin)
}

/// A hyperbola's point at `start`, the vector from its centre to it, and the derivative there by
/// the hyperbolic angle; as [`ellipse_frame`] does for an ellipse.
fn hyperbola_frame(
    centre: &Point3,
    major: &Vector3,
    normal: &Vector3,
    radii: (f64, f64),
    start: f64,
) -> (Point3, Vector3, Vector3) {
    let (u, v) = (major * radii.0, normal.cross(*major) * radii.1);
    let (sinh, cosh) = (real::sinh(start), real::cosh(start));
    let out = u * cosh + v * sinh;
    (centre + out, out, u * sinh + v * cosh)
}

/// The point at hyperbolic angle `t` of the hyperbola through `at` with `out` from its centre to
/// `at` and derivative `along` there.
fn hyperbolic(at: Point3, out: Vector3, along: Vector3, t: f64) -> Point3 {
    let half = real::sinh(t / 2.);
    at + out * (2. * half * half) + along * real::sinh(t)
}

/// The arc of a hyperbola branch from parameter `s0` to `s1` as rational quadratic spans of at
/// most 1 radian of hyperbolic angle each.
///
/// The parameters match [`Branch::Hyperbola`]: `centre`, unit `major`, unit `normal`, `radii`, and
/// `start`.
///
/// # Errors
///
/// [`GeometryError`](crate::error::GeometryError) when the range does not increase or the spline
/// cannot be built.
pub fn hyperbola_arc(
    (centre, major, normal): (&Point3, &Vector3, &Vector3),
    radii: (f64, f64),
    start: f64,
    (s0, s1): (f64, f64),
) -> Result<crate::nurbs::Spline<Vector3>, crate::error::GeometryError> {
    if !(s0.is_finite() && s1.is_finite() && s0 < s1) {
        return Err(crate::error::GeometryError::InvalidDomain { min: s0, max: s1 });
    }
    let (at, out, along) = hyperbola_frame(centre, major, normal, radii, start);
    let spans = ((s1 - s0) / HYPERBOLIC_SPAN).ceil().max(1.) as usize;
    let half = (s1 - s0) / (2 * spans) as f64;
    let weight = real::cosh(half);
    // Each span's middle control point is where the tangents at its ends cross: the point at its
    // middle angle pushed out from the centre by the inverse of the weight.
    let (points, weights): (Vec<_>, Vec<_>) = (0..=2 * spans)
        .map(|k| {
            let t = s0 + half * k as f64;
            match k % 2 {
                0 => (hyperbolic(at, out, along, t), 1.),
                _ => {
                    let cosh = real::cosh(t) / weight - 1.;
                    (at + out * cosh + along * (real::sinh(t) / weight), weight)
                }
            }
        })
        .unzip();
    let knots = [0.; 3]
        .into_iter()
        .chain((1..spans).flat_map(|i| [i as f64; 2]))
        .chain([spans as f64; 3])
        .collect();
    crate::nurbs::Spline::new(
        crate::nurbs::KnotVector::new(knots, 2, false)?,
        points,
        Some(weights),
    )
}

/// The longest hyperbolic angle one rational span of [`hyperbola_arc`] covers.
const HYPERBOLIC_SPAN: f64 = 1.;

/// The arcs of the hyperbola through `at` (as for [`hyperbolic`]) inside `bounds`, as hyperbolic
/// angles from `at`, a little past them each way.
fn hyperbolic_arcs_inside(
    at: Point3,
    out: Vector3,
    along: Vector3,
    bounds: &Aabb<Vector3>,
) -> Vec<(f64, f64)> {
    let inside = |p: Point3| (0..3).all(|i| bounds.min[i] <= p[i] && p[i] <= bounds.max[i]);
    // Where the hyperbola crosses each plane of the box's sides,
    // `out (cosh t - 1) + along sinh t = c` with `c` from `at` to the plane: with `w = e^t`,
    // `(out + along) w² - 2 (out + c) w + out - along = 0`.
    let mut cuts = (0..3)
        .flat_map(|i| [bounds.min[i], bounds.max[i]].map(|side| (i, side - at[i])))
        .flat_map(|(i, c)| roots(out[i] + along[i], -2. * (out[i] + c), out[i] - along[i]))
        .filter(|&w| w > 0.)
        .map(real::ln)
        .collect::<Vec<_>>();
    cuts.sort_by(f64::total_cmp);
    // The branch runs out of any box both ways, so each arc inside lies between two cuts.
    let mut runs: Vec<(f64, f64)> = Vec::new();
    let mut previous = false;
    for pair in cuts.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        let now = inside(hyperbolic(at, out, along, (lo + hi) / 2.));
        match (now, previous, runs.last_mut()) {
            (true, true, Some(run)) => run.1 = hi,
            (true, _, _) => runs.push((lo, hi)),
            (false, _, _) => {}
        }
        previous = now;
    }
    runs.into_iter()
        .map(|(lo, hi)| {
            let past = (hi - lo) * PAST;
            (lo - past, hi + past)
        })
        .collect()
}

/// How many times longer than it is wide an ellipse may be for its meetings to be found in closed
/// form.
const LONGEST_CLOSED_FORM: f64 = 1e3;
/// Chords [`Branch::length`] measures an ellipse's arc by.
const CHORDS: usize = 16;

/// The point at angle `theta` of the conic through `at` with `out` from its centre to `at` and
/// derivative `along` there.
fn conic(at: Point3, out: Vector3, along: Vector3, theta: f64) -> Point3 {
    let half = real::sin(theta / 2.);
    at - out * (2. * half * half) + along * real::sin(theta)
}

/// The arcs of the conic through `at` (as for [`conic`]) inside `bounds`, as angles from `at`
/// between -π and 3π, a little past them each way; from 0 to τ where no part of it is outside, or
/// where an arc and the little past it reach round a whole turn.
fn arcs_inside(
    at: Point3,
    out: Vector3,
    along: Vector3,
    bounds: &Aabb<Vector3>,
) -> Vec<(f64, f64)> {
    let inside = |p: Point3| (0..3).all(|i| bounds.min[i] <= p[i] && p[i] <= bounds.max[i]);
    // Where the conic crosses each plane of the box's sides, `out (cos θ - 1) + along sin θ = c`
    // with `c` from `at` to the plane: with `t = tan(θ / 2)`, `(2 out + c) t² - 2 along t + c = 0`.
    // Half a turn each way, where `t` is infinite, ends the arcs too, so that none wraps.
    let mut cuts = (0..3)
        .flat_map(|i| [bounds.min[i], bounds.max[i]].map(|side| (i, side - at[i])))
        .flat_map(|(i, c)| roots(2. * out[i] + c, -2. * along[i], c))
        .map(|t| 2. * real::atan(t))
        .chain([-PI, PI])
        .collect::<Vec<_>>();
    cuts.sort_by(f64::total_cmp);
    // Runs of arcs between the cuts inside the box, joined.
    let mut runs: Vec<(f64, f64)> = Vec::new();
    let mut previous = false;
    for pair in cuts.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        let now = inside(conic(at, out, along, (lo + hi) / 2.));
        match (now, previous, runs.last_mut()) {
            (true, true, Some(run)) => run.1 = hi,
            (true, _, _) => runs.push((lo, hi)),
            (false, _, _) => {}
        }
        previous = now;
    }
    match runs.as_slice() {
        [(lo, hi)] if *lo == -PI && *hi == PI => return vec![(0., TAU)],
        // A run through half a turn, joined across it.
        [(first, end), .., (start, last)] if *first == -PI && *last == PI => {
            let joined = (*start, end + TAU);
            runs.pop();
            runs[0] = joined;
        }
        _ => {}
    }
    let arcs = runs
        .into_iter()
        .map(|(lo, hi)| {
            let past = (hi - lo) * PAST;
            (lo - past, hi + past)
        })
        .collect::<Vec<_>>();
    match arcs.as_slice() {
        [(lo, hi)] if hi - lo >= TAU => vec![(0., TAU)],
        _ => arcs,
    }
}

/// How far the range `(lo, hi)` is from 0.
fn from_zero((lo, hi): (f64, f64)) -> f64 {
    lo.max(-hi).max(0.)
}

/// The share of a range it is looked along past each end.
const PAST: f64 = 1e-6;

/// The real roots of `a t² + b t + c`.
fn roots(a: f64, b: f64, c: f64) -> Vec<f64> {
    if a == 0. {
        return match b == 0. {
            true => Vec::new(),
            false => vec![-c / b],
        };
    }
    let disc = b * b - 4. * a * c;
    if disc < 0. {
        return Vec::new();
    }
    let q = -(b + b.signum() * disc.sqrt()) / 2.;
    match q == 0. {
        true => vec![0.],
        false => vec![q / a, c / q],
    }
}

/// The chord of a marched branch of at least two points, by the lengths along it to each point,
/// that holds `s`, and `s` kept inside the branch, or round it where it is closed.
fn chord(lengths: &[f64], closed: bool, s: f64) -> (usize, f64) {
    let length = lengths[lengths.len() - 1];
    let left = match closed && length > 0. {
        true => s.rem_euclid(length),
        false => s.clamp(0., length),
    };
    let i = (lengths.partition_point(|&l| l <= left).max(1) - 1).min(lengths.len() - 2);
    (i, left)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far an arc's end, found from the roots of a quadratic, may be from its closed form.
    const ANGLE_ROUNDING: f64 = 1e-15;
    /// How far a point along marched points may be from one found by walking them chord by chord.
    const WALK_ROUNDING: f64 = 1e-14;

    /// The point `s` along `points`, found by walking the chords from the first.
    fn walked(points: &[Point3], closed: bool, s: f64) -> Point3 {
        let n = points.len();
        let chords = (0..n - 1 + usize::from(closed))
            .map(|i| (points[i], points[(i + 1) % n]))
            .collect::<Vec<_>>();
        let length: f64 = chords.iter().map(|(a, b)| (b - a).length()).sum();
        let mut left = match closed {
            true => s.rem_euclid(length),
            false => s.clamp(0., length),
        };
        for (k, (a, b)) in chords.iter().enumerate() {
            let chord = (b - a).length();
            if left <= chord || k + 1 == chords.len() {
                return a + (b - a) * (left / chord).min(1.);
            }
            left -= chord;
        }
        points[n - 1]
    }

    #[test]
    fn a_point_along_marched_points_is_the_one_walked_to() {
        // Uneven steps round a wavy loop.
        let points = (0..37)
            .map(|k| {
                let t = f64::from(k) * 0.17 + 0.01 * f64::from(k * k % 7);
                Point3::new(
                    real::cos(t) * 2.,
                    real::sin(t) * 2.,
                    real::sin(3. * t) * 0.3,
                )
            })
            .collect::<Vec<_>>();
        for closed in [false, true] {
            let branch = Branch::points(points.clone(), closed, Vec::new());
            for k in -40..=440 {
                let s = f64::from(k) * 0.03;
                let gap = (branch.point(s) - walked(&points, closed, s)).length();
                assert!(gap <= WALK_ROUNDING, "{gap} at {s}, closed {closed}");
            }
        }
    }

    #[test]
    fn a_circle_crossing_a_side_of_a_box_is_looked_along_inside_it() {
        // The unit circle about z, in a box beyond x = 0.5: the arc from -60° to 60°.
        let circle = Branch::Circle {
            centre: Point3::ZERO,
            normal: Vector3::Z,
            radius: 1.,
        };
        let bounds = Aabb {
            min: Point3::new(0.5, -2., -1.),
            max: Point3::new(2., 2., 1.),
        };
        let ranges = circle.ranges(&bounds);
        assert_eq!(ranges.len(), 1);
        let (from, to) = ranges[0].1;
        // Where the circle's parameter starts, from its centre.
        let x = across(&Vector3::Z);
        let start = real::atan2(x.y, x.x);
        let (lo, hi) = (-PI / 3. - start, PI / 3. - start);
        let past = (hi - lo) * PAST;
        assert!(
            (from - (lo - past)).abs() <= ANGLE_ROUNDING,
            "{from} against {lo}"
        );
        assert!(
            (to - (hi + past)).abs() <= ANGLE_ROUNDING,
            "{to} against {hi}"
        );
    }

    #[test]
    fn a_box_side_one_float_inside_a_circle_keeps_its_short_arc() {
        let circle = Branch::Circle {
            centre: Point3::ZERO,
            normal: Vector3::Z,
            radius: 1.,
        };
        for (side, count) in [(1_f64.next_down(), 1), (1_f64.next_up(), 0)] {
            let bounds = Aabb {
                min: Point3::new(-2., side, -1.),
                max: Point3::new(2., 2., 1.),
            };
            let ranges = circle.ranges(&bounds);
            assert_eq!(ranges.len(), count);
            for (_, (lo, hi)) in ranges {
                assert!(lo < PI / 2. && PI / 2. < hi);
            }
        }
    }

    #[test]
    fn a_circle_leaving_a_box_by_a_sliver_is_looked_along_once_round() {
        // The unit circle about z, 1e-12 past the box's side at x = -1: the arc inside, looked
        // along a little past its ends, would reach round more than a turn.
        let circle = Branch::Circle {
            centre: Point3::ZERO,
            normal: Vector3::Z,
            radius: 1.,
        };
        let bounds = Aabb {
            min: Point3::new(-1. + 1e-12, -2., -1.),
            max: Point3::new(2., 2., 1.),
        };
        let ranges = circle
            .ranges(&bounds)
            .into_iter()
            .map(|(_, range)| range)
            .collect::<Vec<_>>();
        assert_eq!(ranges, vec![(0., TAU)]);
    }
}
