/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Finding the nearest point on a curve or surface by Newton iteration.

use golf_spaces::Coords;
use golf_spaces::Matrix2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::nurbs::IndexedSurface;
use crate::nurbs::NurbsCurve;
use crate::nurbs::NurbsSurface;

/// How many parts an edge across knots that are not clamped is cut into, to decide whether it
/// collapses to a point by the points between them.
const EDGE_SAMPLES: usize = 10;
/// The most Newton steps a projection takes from one seed.
const MAX_STEPS: usize = 16;
/// The most times a step that moves away from the point is halved before the search stops.
const MAX_HALVINGS: i32 = 8;
/// How near a projection comes to the nearest point, unless told otherwise. A hundred times the
/// gap between neighbouring values a million units from the origin.
pub const DEFAULT_TOLERANCE: f64 = 1e-8;
/// Newton iteration stops once the cosine between each derivative and the line to the point is
/// this small.
const NORMAL_COSINE: f64 = 1e-10;

/// Accuracy needed in the projected point, its parameter, or its distance from the query.
#[derive(Clone, Copy, Debug)]
pub enum ProjectionRequest {
    /// The projected point within this distance of the nearest point, in the curve's or surface's
    /// units.
    Foot(f64),
    /// The parameter within this much of the nearest point's parameter.
    Parameter(f64),
    /// The distance from the query within this much of the least distance, in the curve's or
    /// surface's units.
    Distance(f64),
}

impl ProjectionRequest {
    fn ending(self, error: f64, size: f64, at_rest: Ending) -> Option<Ending> {
        let need = match self {
            Self::Foot(need) | Self::Parameter(need) | Self::Distance(need) => need,
        };
        if error.is_finite() && error <= rounding::stop(need, size) {
            Some(if error <= need {
                at_rest
            } else {
                Ending::Unsettled
            })
        } else {
            None
        }
    }

    /// Whether two settled points, as near the query within rounding and `apart` in space and
    /// `parameters_apart` in their parameters, answer this request differently: by more than twice
    /// the need, so that each can be within the need of its own nearest point and which is the
    /// nearest is not known. Never for a distance.
    pub fn answered_apart(self, apart: f64, parameters_apart: f64) -> bool {
        match self {
            Self::Distance(_) => false,
            Self::Foot(need) => apart > 2. * need,
            Self::Parameter(need) => parameters_apart > 2. * need,
        }
    }

    /// Where a Newton search on a curve may stop, at a parameter where the distance curves up:
    /// `full`, the second derivative of half the squared distance, is positive. `slope` is the
    /// first derivative and `speed` the length of the curve's derivative. The error of the full
    /// correction is estimated with the rounding of the gradient at `size`, the coordinate scale;
    /// `domain` is the parameter scale. `None` where the search should go on.
    pub fn curve_ending(
        self,
        slope: f64,
        speed: f64,
        full: f64,
        [size, domain]: [f64; 2],
        at_rest: Ending,
    ) -> Option<Ending> {
        let dt = (slope.abs() + rounding::floor(size) * speed) / full;
        match self {
            Self::Distance(_) => self.ending(slope.abs() / speed, size, at_rest),
            Self::Foot(_) => self.ending(dt * speed, size, at_rest),
            Self::Parameter(_) => self.ending(dt, domain, at_rest),
        }
    }

    /// Estimates the error of a full Newton correction on the free parameters.
    /// The two sizes give the spatial coordinate scale and the parameter domain scale.
    pub fn surface_ending(
        self,
        step: Vector2,
        hessian: Matrix2,
        [su, sv]: [Vector3; 2],
        held: [bool; 2],
        r: Vector3,
        [size, domain]: [f64; 2],
    ) -> Option<Ending> {
        let (inverse_norm, speed, at_rest) = match held {
            [true, true] => return self.ending(0., size, Ending::Held),
            [false, false] => {
                let det = hessian.determinant();
                if !(hessian.x_axis.x > 0. && det > 0.) {
                    return None;
                }
                let norm = real::hypot(hessian.x_axis.length(), hessian.y_axis.length());
                (
                    norm / det,
                    real::hypot(su.length(), sv.length()),
                    Ending::Minimum,
                )
            }
            _ => {
                let k = usize::from(held[0]);
                let curvature = hessian.col(k)[k];
                if curvature <= 0. || !curvature.is_finite() {
                    return None;
                }
                (curvature.recip(), [su, sv][k].length(), Ending::Held)
            }
        };
        let uncertainty = inverse_norm * speed * rounding::floor(size);
        match self {
            Self::Parameter(_) => self.ending(step.length() + uncertainty, domain, at_rest),
            Self::Foot(_) => self.ending(
                (su * step.x + sv * step.y).length() + speed * uncertainty,
                size,
                at_rest,
            ),
            Self::Distance(_) => {
                let residual = match held {
                    [false, false] => {
                        let normal = su.cross(sv);
                        normal.cross(r).length() / normal.length()
                    }
                    [true, false] => sv.dot(r).abs() / sv.length(),
                    _ => su.dot(r).abs() / su.length(),
                };
                self.ending(residual, size, at_rest)
            }
        }
    }
}

/// The stopping rule for one projection.
#[derive(Clone, Copy)]
pub enum ProjectionStop {
    /// Stop within a tenth of this tolerance, or rounding near the point if that is larger, as
    /// [`NurbsCurve::refine`] does with the tolerance a curve or surface is stored with.
    Stored(f64),
    /// Stop once the accuracy the request asks for is reached, or rounding allows no more.
    Requested(ProjectionRequest),
}

impl ProjectionStop {
    /// Spatial allowance for comparing the query distance with a search bound.
    pub fn search_slack(self, size: f64) -> f64 {
        match self {
            Self::Stored(tolerance) => tolerance.max(stored_floor(size)),
            Self::Requested(ProjectionRequest::Distance(need)) => rounding::stop(need, size),
            Self::Requested(_) => rounding::floor(size),
        }
    }

    /// How far apart the distances of two points of a curve or surface from a query can be from
    /// rounding alone, where `points` are the query and the corners of a box holding the curve or
    /// surface: their rounding, or the stop where that is larger. Zero for a stored rule.
    pub fn rounding_allowance<V: Coords>(self, points: impl IntoIterator<Item = V>) -> f64 {
        match self {
            Self::Stored(_) => 0.,
            Self::Requested(_) => {
                let size = rounding::size_of(points);
                rounding::solved(size, self.search_slack(size))
            }
        }
    }
}

/// The point of a curve a projection found, nearest the query where it settled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveProjection<V: Coords> {
    /// The curve's parameter at the point.
    pub t: f64,
    /// The point on the curve.
    pub point: V,
    /// The distance from the query to the point.
    pub distance: f64,
    /// How the search ended: whether this is the nearest point nearby.
    pub ending: Ending,
}

impl<V: Coords> CurveProjection<V> {
    /// `other` where it is strictly nearer than this or this has no distance, otherwise this.
    pub fn nearer(self, other: Self) -> Self {
        nearer(self, other, |projection| projection.distance)
    }
}

/// The point of a surface a projection found, nearest the query where it settled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceProjection {
    /// The surface's parameters at the point.
    pub uv: Point2,
    /// The point on the surface.
    pub point: Point3,
    /// The distance from the query to the point.
    pub distance: f64,
    /// How the search ended: whether this is the nearest point nearby.
    pub ending: Ending,
}

impl SurfaceProjection {
    /// `other` where it is strictly nearer than this or this has no distance, otherwise this.
    pub fn nearer(self, other: Self) -> Self {
        nearer(self, other, |projection| projection.distance)
    }
}

/// How the Newton iteration behind a projection ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// Settled where the distance is least nearby: at the point, or where the line to it is normal
    /// to the derivatives and the distance curves up every way.
    Minimum,
    /// Settled where the line to the point is normal to the derivatives but the distance does not
    /// curve up every way: at a saddle or a maximum of it.
    Saddle,
    /// Held against an end of the domain, or a crease it could not cross.
    Held,
    /// Stopped short: out of steps, or no step got nearer.
    Unsettled,
}

/// The parameter value of each edge of a surface that collapses to a single point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DegenerateEdges {
    /// The `u` of the edges at the start and end of the `u` domain, each where that edge collapses.
    pub u: [Option<f64>; 2],
    /// The `v` of the edges at the start and end of the `v` domain, each where that edge collapses.
    pub v: [Option<f64>; 2],
}

impl DegenerateEdges {
    /// No edge collapses.
    pub const NONE: Self = Self {
        u: [None; 2],
        v: [None; 2],
    };

    /// Whether `uv` is exactly on an edge that collapses.
    pub fn contains(&self, uv: Point2) -> bool {
        self.u.contains(&Some(uv.x)) || self.v.contains(&Some(uv.y))
    }
}

impl<V: Coords> NurbsCurve<V> {
    /// The nearest point to `p` that Newton iteration reaches from `hint`, which is first wrapped
    /// or clamped into the domain, settling within `tolerance` of it. Only the part of the curve
    /// around `hint` is searched.
    pub fn refine(&self, p: &V, hint: f64, tolerance: f64) -> CurveProjection<V> {
        self.refine_with(p, hint, ProjectionStop::Stored(tolerance))
    }

    /// Refines a local projection from the constrained hint with the given stopping rule.
    pub fn refine_with(&self, p: &V, hint: f64, rule: ProjectionStop) -> CurveProjection<V> {
        let seed = self.knots().constrain(hint);
        let mut stretch = Stretch::new(self.knots(), seed);
        let mut t = seed;
        let mut ending = Ending::Unsettled;
        for _ in 0..MAX_STEPS {
            let [point, first, second] = self.derivatives::<3>(t);
            let r = point - *p;
            // Where the curvature term is not positive the full step heads for a maximum of the
            // distance, so the step without it is taken instead.
            let full = second.dot(r) + first.dot(first);
            let at_rest = match full > 0. {
                true => Ending::Minimum,
                false => Ending::Saddle,
            };
            let speed = first.length();
            let slope = first.dot(r);
            let rest = match rule {
                ProjectionStop::Stored(tolerance) if r.length() < settles_within(p, tolerance) => {
                    Some(Ending::Minimum)
                }
                ProjectionStop::Stored(_) => {
                    ((slope / (speed * r.length())).abs() < NORMAL_COSINE).then_some(at_rest)
                }
                ProjectionStop::Requested(request) if full > 0. => {
                    let (lo, hi) = self.domain();
                    let sizes = [rounding::size_of([point, *p]), rounding::range_size(lo, hi)];
                    request.curve_ending(slope, speed, full, sizes, at_rest)
                }
                ProjectionStop::Requested(_) => None,
            };
            if let Some(rest) = rest {
                ending = rest;
                break;
            }
            if let Some(past) = stretch.cross(t, first.dot(r)) {
                t = past;
                continue;
            }
            let step = -first.dot(r) / if full > 0. { full } else { first.dot(first) };
            if !step.is_finite() {
                break;
            }
            let step = step * within_reach((first * step).length(), r.length());
            // Judged on the whole step: one shortened to reach a nearer point says nothing about
            // whether the search has settled.
            let settled = matches!(
                rule,
                ProjectionStop::Stored(tol) if (first * step).length() < settles_within(p, tol)
            );
            let Some(next) = shortened(
                |scale| {
                    let next = stretch.keep(t + step * scale);
                    (next, self.point(next))
                },
                &point,
                p,
            ) else {
                break;
            };
            // Held against the end of the stretch.
            let stuck = next == t;
            t = next;
            if stuck {
                if matches!(rule, ProjectionStop::Stored(_)) || stretch.holds(t, slope) {
                    ending = Ending::Held;
                }
                break;
            }
            if settled {
                ending = at_rest;
                break;
            }
        }
        let point = self.point(t);
        CurveProjection {
            t,
            point,
            distance: (point - *p).length(),
            ending,
        }
    }
}

impl IndexedSurface {
    /// The nearest point to `p` that Newton iteration reaches from `hint`, which is first wrapped
    /// or clamped into the domain, settling within `tolerance` of it. Only the part of the surface
    /// around `hint` is searched, and the search steps off the surface's collapsed edges.
    pub fn refine(&self, p: &Point3, hint: Point2, tolerance: f64) -> SurfaceProjection {
        self.surface().newton_pinned(
            p,
            self.constrain(hint),
            [false; 2],
            self.degenerate_edges(),
            tolerance,
        )
    }

    /// Newton iteration from `seed`, which must be inside the domain, towards the nearest point to
    /// `p`, settling within `tolerance` of it and stepping off the surface's collapsed edges.
    pub fn newton(&self, p: &Point3, seed: Point2, tolerance: f64) -> SurfaceProjection {
        self.surface()
            .newton_pinned(p, seed, [false; 2], self.degenerate_edges(), tolerance)
    }
}

impl NurbsSurface {
    /// The edges of the surface that collapse to within `tolerance` of a point: where the knots
    /// across an edge are clamped, its row of control points, which holds it, is within
    /// `tolerance` of the first; elsewhere points sampled along it are.
    pub fn degenerate_edges_within(&self, tolerance: f64) -> DegenerateEdges {
        let (min, max) = self.domain();
        let (count_u, count_v) = self.counts();
        let net = self.homogeneous();
        let lerp = |a: f64, b: f64, s: f64| a + (b - a) * s;
        let sampled = |along: &dyn Fn(f64) -> Point2| {
            all_within(
                (0..=EDGE_SAMPLES).map(|k| self.point(along(k as f64 / EDGE_SAMPLES as f64))),
                tolerance,
            )
        };
        let edge_u = |high: bool| {
            let (u, row) = match high {
                false => (min.x, 0),
                true => (max.x, count_u - 1),
            };
            let collapsed = match self.u_knots().clamped_at(high) {
                true => all_within(
                    (0..count_v).map(|j| net[row * count_v + j].point()),
                    tolerance,
                ),
                false => sampled(&|s| Point2::new(u, lerp(min.y, max.y, s))),
            };
            collapsed.then_some(u)
        };
        let edge_v = |high: bool| {
            let (v, column) = match high {
                false => (min.y, 0),
                true => (max.y, count_v - 1),
            };
            let collapsed = match self.v_knots().clamped_at(high) {
                true => all_within(
                    (0..count_u).map(|i| net[i * count_v + column].point()),
                    tolerance,
                ),
                false => sampled(&|s| Point2::new(lerp(min.x, max.x, s), v)),
            };
            collapsed.then_some(v)
        };
        DegenerateEdges {
            u: [edge_u(false), edge_u(true)],
            v: [edge_v(false), edge_v(true)],
        }
    }

    fn on_a_bound(&self, uv: Point2) -> bool {
        let (min, max) = self.domain();
        uv.x == min.x || uv.x == max.x || uv.y == min.y || uv.y == max.y
    }

    /// Newton iteration from `seed`, which must be inside the domain, towards the nearest point to
    /// `p`, with the parameters `pinned` held where they start. Steps stop at creases, and carry on
    /// past one only where the distance falls across it. A step that lands on one of `edges` is
    /// moved off it.
    pub fn newton_pinned(
        &self,
        p: &Point3,
        seed: Point2,
        pinned: [bool; 2],
        edges: &DegenerateEdges,
        tolerance: f64,
    ) -> SurfaceProjection {
        self.newton_with(p, seed, pinned, edges, ProjectionStop::Stored(tolerance))
    }

    /// Refines from an in-domain seed, holding the pinned parameters fixed.
    pub fn newton_with(
        &self,
        p: &Point3,
        seed: Point2,
        pinned: [bool; 2],
        edges: &DegenerateEdges,
        rule: ProjectionStop,
    ) -> SurfaceProjection {
        let mut stretches = [
            Stretch::new(self.u_knots(), seed.x),
            Stretch::new(self.v_knots(), seed.y),
        ];
        let mut uv = seed;
        let mut ending = Ending::Unsettled;
        for _ in 0..MAX_STEPS {
            let ders = self.derivatives::<3>(uv);
            let r = ders[0][0] - p;
            let (su, sv) = (ders[1][0], ders[0][1]);
            let gradient = Vector2::new(r.dot(su), r.dot(sv));
            let mut crossed = false;
            for axis in 0..2 {
                if let Some(past) = (!pinned[axis])
                    .then(|| stretches[axis].cross(uv[axis], gradient[axis]))
                    .flatten()
                {
                    uv[axis] = past;
                    crossed = true;
                }
            }
            if crossed {
                continue;
            }
            // A coordinate on an end of its stretch, where the distance falls outwards, stays on
            // it: the nearest point of the stretch is along that edge.
            let held =
                [0, 1].map(|axis| pinned[axis] || stretches[axis].holds(uv[axis], gradient[axis]));
            let keep = |uv: Point2| Point2::new(stretches[0].keep(uv.x), stretches[1].keep(uv.y));
            let normal = |axis: usize, s: &Vector3| {
                held[axis] || (gradient[axis] / (s.length() * r.length())).abs() < NORMAL_COSINE
            };
            let first_order =
                Matrix2::from_cols_array(&[su.dot(su), su.dot(sv), su.dot(sv), sv.dot(sv)]);
            let second_order = Matrix2::from_cols_array(&[
                r.dot(ders[2][0]),
                r.dot(ders[1][1]),
                r.dot(ders[1][1]),
                r.dot(ders[0][2]),
            ]);
            // Where the full matrix is not positive definite its step heads for a maximum or a
            // saddle of the distance, so the step without the second-order terms is taken instead.
            let full = first_order + second_order;
            let curves_up = full.x_axis.x > 0. && full.determinant() > 0.;
            let at_rest = match (held, curves_up) {
                ([false, false], true) => Ending::Minimum,
                ([false, false], false) => Ending::Saddle,
                _ => Ending::Held,
            };
            if matches!(rule, ProjectionStop::Stored(tol) if r.length() < settles_within(p, tol)) {
                ending = Ending::Minimum;
                break;
            }
            if matches!(rule, ProjectionStop::Stored(_)) && normal(0, &su) && normal(1, &sv) {
                ending = at_rest;
                break;
            }
            let step = match held {
                [false, false] => {
                    let matrix = match curves_up {
                        true => full,
                        false => first_order,
                    };
                    if matrix.determinant() == 0. {
                        break;
                    }
                    matrix.inverse() * -gradient
                }
                [true, true] => {
                    ending = Ending::Held;
                    break;
                }
                _ => {
                    let free = if held[0] { 1 } else { 0 };
                    let curvature = match full.col(free)[free] > 0. {
                        true => full.col(free)[free],
                        false => first_order.col(free)[free],
                    };
                    let mut step = Vector2::ZERO;
                    step[free] = -gradient[free] / curvature;
                    step
                }
            };
            if !step.is_finite() {
                break;
            }
            if let ProjectionStop::Requested(request) = rule {
                let (lo, hi) = self.domain();
                let sizes = [
                    rounding::size_of([ders[0][0], *p]),
                    rounding::size_of([lo, hi]),
                ];
                if let Some(rest) = request.surface_ending(step, full, [su, sv], held, r, sizes) {
                    ending = rest;
                    break;
                }
            }
            let step = step * within_reach((su * step.x + sv * step.y).length(), r.length());
            // Judged on the whole step: one shortened to reach a nearer point says nothing about
            // whether the search has settled.
            let length = (su * step.x + sv * step.y).length();
            let settled =
                matches!(rule, ProjectionStop::Stored(tol) if length < settles_within(p, tol));
            let from = ders[0][0];
            let along = |step: Vector2| {
                shortened(
                    |scale| {
                        let landed = keep(uv + step * scale);
                        let next = self.off_a_degenerate_edge(uv, landed, p, edges);
                        (next, self.point(next))
                    },
                    &from,
                    p,
                )
            };
            // Where the Newton step gets no nearer, as beside a fold, the steepest way down.
            let descent = || {
                let step = Vector2::new(
                    if held[0] {
                        0.
                    } else {
                        -gradient.x / su.length_squared()
                    },
                    if held[1] {
                        0.
                    } else {
                        -gradient.y / sv.length_squared()
                    },
                );
                let step = step * within_reach((su * step.x + sv * step.y).length(), r.length());
                step.is_finite().then(|| along(step)).flatten()
            };
            let Some(next) = along(step).or_else(descent) else {
                break;
            };
            uv = next;
            if settled {
                ending = at_rest;
                break;
            }
        }
        let point = self.point(uv);
        SurfaceProjection {
            uv,
            point,
            distance: (point - p).length(),
            ending,
        }
    }

    /// `landed`, unless it is on one of `edges`. Then the first midpoint, halving from `from`
    /// towards `landed`, that is off the edge and no further from `p`, or `landed` if none is.
    fn off_a_degenerate_edge(
        &self,
        from: Point2,
        landed: Point2,
        p: &Point3,
        edges: &DegenerateEdges,
    ) -> Point2 {
        let finite = |uv: Point2| uv.is_finite();
        if !finite(from) || !finite(landed) || !self.on_a_bound(landed) || !edges.contains(landed) {
            return landed;
        }
        let on_the_edge = (self.point(landed) - p).length();
        let mut candidate = from;
        loop {
            let nearer = candidate.midpoint(landed);
            if nearer == candidate || nearer == landed {
                return landed;
            }
            candidate = nearer;
            if !edges.contains(candidate) && (self.point(candidate) - p).length() <= on_the_edge {
                return candidate;
            }
        }
    }
}

/// Whether every point of `points` is within `tolerance` of the first. `false` for no points.
fn all_within(mut points: impl Iterator<Item = Point3>, tolerance: f64) -> bool {
    let first = points.next();
    first.is_some_and(|first| points.all(|point| (point - first).length() <= tolerance))
}

/// Rounding allowance of the original projection and its line search.
fn stored_floor(size: f64) -> f64 {
    const ROUNDINGS: f64 = 8.;
    ROUNDINGS * f64::EPSILON * size
}

/// Newton iteration stops once it is this close to `p`, or once a step moves this little: a tenth
/// of `tolerance`, but no less than rounding near `p` allows.
pub(crate) fn settles_within<V: Coords>(p: &V, tolerance: f64) -> f64 {
    (tolerance / 10.).max(stored_floor(rounding::size_of([*p])))
}

/// The stretch between creases of one parameter that a search is in, and the end it came in by.
///
/// A step past a crease, where the derivatives jump, can land nearer the point and settle on a part
/// of the curve or surface that is not the nearest. So steps stop at a crease, and the search
/// carries on past it only where the distance still falls across it. It does not go back the way
/// it came: there the nearest point is on the crease.
struct Stretch<'a> {
    knots: &'a crate::nurbs::KnotVector,
    bounds: (f64, f64),
    /// Whether the search came in by the high end, or the low end, or started inside.
    entered: Option<bool>,
}

impl<'a> Stretch<'a> {
    fn new(knots: &'a crate::nurbs::KnotVector, t: f64) -> Self {
        Self {
            knots,
            bounds: knots.smooth_stretch(t),
            entered: None,
        }
    }

    /// `t` kept within the stretch, or wrapped into the domain where that is unbounded.
    fn keep(&self, t: f64) -> f64 {
        let (lo, hi) = self.bounds;
        match lo.is_finite() {
            true => t.clamp(lo, hi),
            false => self.knots.constrain(t),
        }
    }

    /// Whether `t` is on an end of the stretch where the distance, falling by `slope` per unit of
    /// parameter, falls outwards.
    fn holds(&self, t: f64, slope: f64) -> bool {
        self.outwards(t, slope).is_some()
    }

    /// The end, high or low, that the distance falls outwards past at `t`, if `t` is on it.
    fn outwards(&self, t: f64, slope: f64) -> Option<bool> {
        let (lo, hi) = self.bounds;
        match (t >= hi && slope < 0., t <= lo && slope > 0.) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        }
    }

    /// Where a search at `t`, on an end of the stretch that the distance falls outwards past,
    /// carries on: just past the crease there, in the stretch beyond, which this becomes. `None`
    /// at the ends of an open domain, back past the end the search came in by, or not on an end.
    fn cross(&mut self, t: f64, slope: f64) -> Option<f64> {
        let high = self.outwards(t, slope)?;
        if self.entered == Some(high) {
            return None;
        }
        let past = self.knots.past(self.bounds, high)?;
        self.bounds = self.knots.smooth_stretch(past);
        self.entered = Some(!high);
        Some(past)
    }
}

/// The factor that shortens a step expected to move the point `moves` so it moves no more than
/// twice `distance`. The nearest point is no further than that from a point `distance` away, so a
/// longer step can only land on some other part of the curve or surface.
fn within_reach(moves: f64, distance: f64) -> f64 {
    match moves > 2. * distance {
        true => 2. * distance / moves,
        false => 1.,
    }
}

/// The parameter of the first of `step(1)`, `step(1/2)`, `step(1/4)` and so on that lands nearer
/// `p` than `from` is, and within twice that distance of `from`. `None` where none of
/// [`MAX_HALVINGS`] does.
///
/// Near the nearest point the distance hardly changes along the curve or surface: a step of `s`
/// changes it by about `s² / distance`. Where that is below rounding, a step that gets no nearer
/// is taken too, or steps that do get nearer would be refused well short of it.
fn shortened<T, V: Coords>(step: impl Fn(f64) -> (T, V), from: &V, p: &V) -> Option<T> {
    let current = (*from - *p).length();
    let rounding = stored_floor(rounding::size_of([*p, *from]));
    let unmeasurable = 4. * (current * rounding).sqrt() + rounding;
    (0..MAX_HALVINGS)
        .map(|halvings| step(0.5f64.powi(halvings)))
        .find(|(_, landed)| {
            let (distance, moved) = ((*landed - *p).length(), (*landed - *from).length());
            moved <= 2. * current + rounding
                && (distance < current || (distance <= current + rounding && moved <= unmeasurable))
        })
        .map(|(next, _)| next)
}

/// `second` where it is strictly nearer than `first` or `first` has no distance, otherwise
/// `first`.
fn nearer<T>(first: T, second: T, distance: impl Fn(&T) -> f64) -> T {
    if distance(&first).is_nan() || distance(&second) < distance(&first) {
        second
    } else {
        first
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point3;

    use super::*;
    use crate::nurbs::KnotVector;

    /// A parabolic sheet `S(u, v) = (u, v, u²)` over `u` in -2..2 and `v` in 0..1.
    fn parabolic_sheet() -> NurbsSurface {
        NurbsSurface::new(
            KnotVector::new(vec![-2., -2., -2., 2., 2., 2.], 2, false).expect("valid"),
            KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid"),
            vec![
                Point3::new(-2., 0., 4.),
                Point3::new(-2., 1., 4.),
                Point3::new(0., 0., -4.),
                Point3::new(0., 1., -4.),
                Point3::new(2., 0., 4.),
                Point3::new(2., 1., 4.),
            ],
            None,
        )
        .expect("a degree 2 by 1 patch with matching knots is valid")
    }

    /// A closed rational surface of degree 1 along u, so that every u knot is a crease. From u = 2.5
    /// the first Newton step once jumped the crease at u = 3, to a part of the surface nearer than
    /// where it started, and settled there 0.2 from the point.
    #[test]
    fn a_step_does_not_jump_a_crease() {
        const NET: [(f64, f64, f64, f64); 12] = [
            (
                0.8786093686080849,
                0.08279058980059795,
                0.20885158032522316,
                1.8451294084256609,
            ),
            (
                1.1989751351028817,
                0.017446925410049496,
                0.5155264010686147,
                2.6856284088689923,
            ),
            (
                0.8992688151629087,
                -0.13400538593220596,
                1.24737788242598,
                1.088601753325699,
            ),
            (
                -0.12487683505613527,
                0.8680978411899883,
                -0.19365044619439695,
                1.7354885780640235,
            ),
            (
                -0.02802468707482427,
                0.8999098868498187,
                0.8838592137483108,
                2.4683650672407698,
            ),
            (
                -0.13418001175146985,
                1.1591355968122161,
                1.5440416459295316,
                1.8074724504939246,
            ),
            (
                -1.0269793388427697,
                -0.15289432244143597,
                -0.10303521032956503,
                1.156186532400346,
            ),
            (
                -1.1654995527290288,
                0.1656622993190573,
                0.7951998006103332,
                1.0028942692689755,
            ),
            (
                -1.1914465071218645,
                -0.14826096683197043,
                1.4764447579063325,
                0.6857798194893323,
            ),
            (
                0.8786093686080849,
                0.08279058980059795,
                0.20885158032522316,
                1.8451294084256609,
            ),
            (
                1.1989751351028817,
                0.017446925410049496,
                0.5155264010686147,
                2.6856284088689923,
            ),
            (
                0.8992688151629087,
                -0.13400538593220596,
                1.24737788242598,
                1.088601753325699,
            ),
        ];
        let surface = NurbsSurface::new(
            KnotVector::new(vec![0., 1., 2., 3., 4., 5.], 1, true).expect("valid"),
            KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false).expect("valid"),
            NET.iter()
                .map(|&(x, y, z, _)| Point3::new(x, y, z))
                .collect(),
            Some(NET.iter().map(|&(.., w)| w).collect()),
        )
        .expect("valid");
        let uv = Point2::new(2.8816918806404317, 0.4618105036551753);
        let surface = IndexedSurface::new(surface);
        let refined = surface.refine(&surface.point(uv), Point2::new(2.5, 0.5), DEFAULT_TOLERANCE);
        assert!(refined.distance <= DEFAULT_TOLERANCE, "{refined:?}");
    }

    /// A unit circle of four rational quadratic quarters, whose joins are creases.
    fn circle() -> NurbsCurve<Vector2> {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        NurbsCurve::new(
            KnotVector::new(
                vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
                2,
                false,
            )
            .expect("valid"),
            [
                (1., 0.),
                (1., 1.),
                (0., 1.),
                (-1., 1.),
                (-1., 0.),
                (-1., -1.),
                (0., -1.),
                (1., -1.),
                (1., 0.),
            ]
            .map(|(x, y)| Point2::new(x, y))
            .into(),
            Some(vec![1., w, 1., w, 1., w, 1., w, 1.]),
        )
        .expect("valid")
    }

    fn near_centre(request: ProjectionRequest) -> CurveProjection<Vector2> {
        let foot = Vector2::new(3f64.sqrt() / 2., 0.5);
        // Rational quadratic parameter at 60 degrees on the first quarter.
        let hint = 1. / (1. + real::sin(15f64.to_radians()) / real::sin(30f64.to_radians()));
        circle().refine_with(&(foot * 1e-10), hint, ProjectionStop::Requested(request))
    }

    #[test]
    fn a_foot_near_the_centre_depends_on_the_curvature_of_distance() {
        const NEED: f64 = 1e-3;
        let found = near_centre(ProjectionRequest::Foot(NEED));
        let foot = Vector2::new(3f64.sqrt() / 2., 0.5);
        assert_eq!(found.ending, Ending::Minimum);
        assert!((found.point - foot).length() <= NEED);
        assert_eq!(
            near_centre(ProjectionRequest::Foot(1e-12)).ending,
            Ending::Unsettled
        );
    }

    #[test]
    fn distance_near_the_centre_can_settle_before_the_foot() {
        const NEED: f64 = 1e-8;
        let found = near_centre(ProjectionRequest::Distance(NEED));
        assert_eq!(found.ending, Ending::Minimum);
        assert!((found.distance - (1. - 1e-10)).abs() <= NEED);
    }

    /// On a closed curve a hint a period out searches from the same place as the hint itself.
    #[test]
    fn a_hint_outside_a_closed_domain_is_wrapped() {
        let open = circle();
        let closed = NurbsCurve::from_homogeneous(
            KnotVector::new(open.knots().knots().to_vec(), 2, true).expect("in order"),
            open.homogeneous().to_vec(),
        )
        .expect("the same points");
        // Opposite the start of the domain, where a search from the start would not move.
        let p = closed.point(2.) * 1.5;
        assert_eq!(
            closed.refine(&p, 6.25, DEFAULT_TOLERANCE),
            closed.refine(&p, 2.25, DEFAULT_TOLERANCE)
        );
    }

    /// From across the circle the distance falls all the way round to the point, so the search
    /// carries on past each crease it comes to.
    #[test]
    fn a_search_carries_on_past_creases_while_the_distance_falls() {
        let circle = circle();
        let refined = circle.refine(&circle.point(0.5), 2.2, DEFAULT_TOLERANCE);
        assert!(refined.distance <= DEFAULT_TOLERANCE, "{refined:?}");

        let tube = NurbsSurface::new(
            circle.knots().clone(),
            KnotVector::bezier(1).expect("valid"),
            circle
                .control_points()
                .flat_map(|p| [Point3::new(p.x, p.y, 0.), Point3::new(p.x, p.y, 1.)])
                .collect(),
            Some(
                circle
                    .homogeneous()
                    .iter()
                    .flat_map(|h| [h.weight; 2])
                    .collect(),
            ),
        )
        .expect("valid");
        let uv = Point2::new(0.5, 0.25);
        let tube = IndexedSurface::new(tube);
        let refined = tube.refine(&tube.point(uv), Point2::new(2.2, 0.75), DEFAULT_TOLERANCE);
        assert!(refined.distance <= DEFAULT_TOLERANCE, "{refined:?}");
    }

    /// A quarter of a cone with its apex at the origin: the `u = 0` edge collapses to it.
    fn cone() -> NurbsSurface {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let rim = [
            Point3::new(1., 0., 1.),
            Point3::new(1., 1., 1.),
            Point3::new(0., 1., 1.),
        ];
        let points = std::iter::repeat_n(Point3::ZERO, 3).chain(rim).collect();
        NurbsSurface::new(
            KnotVector::bezier(1).expect("valid"),
            KnotVector::bezier(2).expect("valid"),
            points,
            Some(vec![1., w, 1., 1., w, 1.]),
        )
        .expect("valid")
    }

    /// [`cone`] with the middle point of its apex moved by `offset`.
    fn nearly_a_cone(offset: Vector3) -> NurbsSurface {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let points = [
            Point3::ZERO,
            Point3::ZERO + offset,
            Point3::ZERO,
            Point3::new(1., 0., 1.),
            Point3::new(1., 1., 1.),
            Point3::new(0., 1., 1.),
        ];
        NurbsSurface::new(
            KnotVector::bezier(1).expect("valid"),
            KnotVector::bezier(2).expect("valid"),
            points.to_vec(),
            Some(vec![1., w, 1., 1., w, 1.]),
        )
        .expect("valid")
    }

    /// The apex is a pole only where its control points, not only its points, are within the
    /// tolerance of each other, and only for the tolerance the surface is given.
    #[test]
    fn an_apex_written_apart_is_a_pole_within_the_tolerance() {
        const APEX: DegenerateEdges = DegenerateEdges {
            u: [Some(0.), None],
            v: [None, None],
        };
        let surface = nearly_a_cone(Vector3::new(1e-7, 0., 0.));
        assert_eq!(
            surface.degenerate_edges_within(0.8e-7),
            DegenerateEdges::NONE
        );
        assert_eq!(surface.degenerate_edges_within(1.2e-7), APEX);
        assert_eq!(
            *IndexedSurface::with_tolerance(surface.clone(), 1.2e-7).degenerate_edges(),
            APEX
        );
        assert_eq!(
            *IndexedSurface::new(surface).degenerate_edges(),
            DegenerateEdges::NONE
        );
        // Apart by more than the tolerance, though by less along each axis.
        let diagonal = nearly_a_cone(Vector3::splat(0.9e-7));
        assert_eq!(
            diagonal.degenerate_edges_within(1.2e-7),
            DegenerateEdges::NONE
        );
    }

    #[test]
    fn a_cone_apex_is_a_degenerate_edge() {
        assert_eq!(
            *IndexedSurface::new(cone()).degenerate_edges(),
            DegenerateEdges {
                u: [Some(0.), None],
                v: [None, None]
            }
        );
    }

    /// How far a settled projection may be from the nearest point, by rounding.
    const SETTLED: f64 = 1e-12;

    #[test]
    fn newton_says_whether_it_settled_at_a_minimum() {
        let sheet = IndexedSurface::new(parabolic_sheet());
        let tolerance = sheet.tolerance();
        // Below the sheet's lowest line, which curves away from the point: the nearest point.
        let below = sheet.refine(&Point3::new(0., 0.5, -1.), Point2::new(0.5, 0.5), tolerance);
        assert_eq!(below.ending, Ending::Minimum);
        assert!(
            (below.uv - Point2::new(0., 0.5)).length() <= SETTLED,
            "{below:?}"
        );
        // Above it, where the line to the point is normal to the sheet but the distance is
        // greatest along u.
        let above = sheet.refine(&Point3::new(0., 0.5, 5.), Point2::new(0., 0.5), tolerance);
        assert_eq!(above.ending, Ending::Saddle);
        // Past the sheet's end in u, where the nearest point of the sheet is on its edge.
        let past = sheet.refine(&Point3::new(10., 0.5, 4.), Point2::new(1.5, 0.5), tolerance);
        assert_eq!(past.ending, Ending::Held);
        assert_eq!(past.uv.x, 2.);
        // A point with no position gives no step.
        let nowhere = sheet.refine(
            &Point3::new(f64::NAN, 0.5, 0.),
            Point2::new(0., 0.5),
            tolerance,
        );
        assert_eq!(nowhere.ending, Ending::Unsettled);
    }

    #[test]
    fn newton_on_a_curve_says_whether_it_settled_at_a_minimum() {
        // The parabola `(t, t²)` for `t` in -2..2.
        let parabola = NurbsCurve::new(
            KnotVector::new(vec![-2., -2., -2., 2., 2., 2.], 2, false).expect("valid"),
            vec![
                Point2::new(-2., 4.),
                Point2::new(0., -4.),
                Point2::new(2., 4.),
            ],
            None,
        )
        .expect("a degree 2 curve with matching knots is valid");
        let tolerance = DEFAULT_TOLERANCE;
        let below = parabola.refine(&Point2::new(0., -1.), 0.5, tolerance);
        assert_eq!(below.ending, Ending::Minimum);
        assert!(below.t.abs() <= SETTLED, "{below:?}");
        let above = parabola.refine(&Point2::new(0., 5.), 0., tolerance);
        assert_eq!(above.ending, Ending::Saddle);
        let past = parabola.refine(&Point2::new(10., 4.), 1.5, tolerance);
        assert_eq!(past.ending, Ending::Held);
        assert_eq!(past.t, 2.);
    }
}
