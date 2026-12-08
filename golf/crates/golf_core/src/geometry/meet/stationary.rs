/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Every stationary point of an objective along a curve over a range of its parameter, and the
//! queries built on them: the farthest point from a point, the feet of the normals from a point,
//! the points at a distance from a point, the extent along a direction, and the largest distance
//! of one curve from another.
//!
//! Lines and conics are solved in closed form. Any other curve is searched by its leaves: a leaf
//! whose bounds show that the slope of the objective has no zero on it is dropped, and the others
//! are halved until each is at most the tolerance across, or, where only the least and greatest
//! values are needed, until the objective's values on each are within the tolerance of each other.
//! The slope is sampled at the ends of the leaves left, and each change of sign between two samples
//! is solved for.

use core::f64::consts::FRAC_PI_2;
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::collections::VecDeque;
use std::convert::Infallible;

use golf_spaces::Coords;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_spaces::segment_distance;
use itertools::Itertools;

use super::Closest;
use super::Track;
use super::analytic::AnalyticShape;
use super::analytic::at_angle;
use super::analytic::shape;
use super::directed::Flattened;
use super::ranged::Ranged;
use super::roots::Trig;
use crate::geometry::ChordBounds;
use crate::geometry::ChordLeaf;
use crate::geometry::Objective;
use crate::geometry::Stationary;
use crate::geometry::StationaryKind;
use crate::geometry::Umm;
use crate::geometry::curve::hierarchy::second_bounds;
use crate::nurbs::too_narrow;

/// The most halvings of a leaf.
const MOST_HALVINGS: usize = 60;
/// The most leaves kept and waiting to be halved at once; past it the leaves are kept as they are.
const MOST_LEAVES: usize = 4096;
/// Steps of regula falsi, or of golden section search, along one stretch.
const SOLVE_STEPS: usize = 100;
/// The share of the range in from an end at which the slope is taken, to tell the kind of a
/// stationary point at the end: a design value, not a rounding bound.
const INSIDE: f64 = 1e-6;
/// The most leaves [`farthest_from`] halves.
const MOST_GAPS: usize = 1 << 12;

/// Every point of `curve` over `range` where `objective` is stationary, with the objective's value
/// and the kind of point, in order along the range.
///
/// - Each end of the range is given as [`StationaryKind::Boundary`].
/// - Inside the range, every point where the slope of the objective changes sign is given, as a
///   [`StationaryKind::Minimum`] or [`StationaryKind::Maximum`], unless it is within `tolerance`
///   along the curve of another such point. A crease where the slope changes sign is one of these.
/// - A point where the slope reaches zero without changing sign is a [`StationaryKind::Saddle`],
///   given where the slope there is zero to rounding.
/// - An end of the range is also given as one of these where the slope there is zero to
///   rounding, or, as a minimum, where the curve passes through the point a distance is measured
///   from, to rounding.
/// - For [`Objective::DistanceFrom`], every point where the objective is zero, and each stationary
///   point where it comes within `tolerance` of zero without crossing it, is also given as a
///   [`StationaryKind::Root`].
///   Roots within `tolerance` of each other are one.
///
/// Where the objective is constant along a stretch of the curve, what is found there is not
/// specified. Lines and conics are solved in closed form.
pub fn stationary<V: Coords>(
    curve: &impl Track<V>,
    range: (f64, f64),
    objective: Objective<V>,
    tolerance: f64,
) -> Vec<Stationary<Umm>> {
    Ranged::new(curve, range).stationary(objective, tolerance)
}

/// The point of `curve` over `range` farthest from `p`, its distance within `tolerance` of the
/// greatest: a range end as [`StationaryKind::Boundary`], or as [`StationaryKind::Maximum`] a
/// stationary point of the distance from `p` ([`stationary`]) or a point within `tolerance` of one
/// in distance.
pub fn farthest<V: Coords>(
    curve: &impl Track<V>,
    range: (f64, f64),
    p: V,
    tolerance: f64,
) -> Stationary<Umm> {
    Ranged::new(curve, range).farthest(p, tolerance)
}

impl<V: Coords, T: Track<V>> Ranged<'_, V, T> {
    /// [`stationary`] over the range.
    pub fn stationary(&self, objective: Objective<V>, tolerance: f64) -> Vec<Stationary<Umm>> {
        self.stationary_on(objective, tolerance, Need::Points, |_| true)
            .0
    }

    /// [`farthest`] over the range.
    pub fn farthest(&self, p: V, tolerance: f64) -> Stationary<Umm> {
        // A leaf no point of which can be farther from `p` than a point already seen is not
        // searched.
        let seen = Cell::new(f64::NEG_INFINITY);
        let may_be_farther = |leaf: &ChordLeaf<V>| {
            let reach = leaf.ends.map(|e| e.distance(p));
            seen.set(seen.get().max(reach[0]).max(reach[1]));
            let most = reach[0].max(reach[1]) + leaf.bounds.sag;
            let error = rounding::over(3, rounding::size_of(leaf.ends.into_iter().chain([p])));
            most + error >= seen.get()
        };
        let objective = Objective::DistanceTo(p);
        let (all, near) = self.stationary_on(objective, tolerance, Need::Values, may_be_farther);
        let first = boundary(self.track(), self.range.0, &objective);
        greatest(
            all.into_iter()
                .chain(self.points_at(&objective, &near, StationaryKind::Maximum)),
            first,
        )
    }

    /// The points at the parameters `near`, as `kind`.
    fn points_at<'n>(
        &'n self,
        objective: &'n Objective<V>,
        near: &'n [f64],
        kind: StationaryKind,
    ) -> impl Iterator<Item = Stationary<Umm>> + 'n {
        near.iter().map(move |&u| Stationary {
            kind,
            ..boundary(self.track(), u, objective)
        })
    }

    /// [`stationary`] over the range, searching only the leaves for which `search` holds and the
    /// halves of those, to what `need` asks for; with, for [`Need::Values`], the parameters of the
    /// ends of the leaves searched that were halved until small enough. A leaf left out may give a
    /// point at one of its ends where the objective is not stationary.
    fn stationary_on(
        &self,
        objective: Objective<V>,
        tolerance: f64,
        need: Need,
        search: impl Fn(&ChordLeaf<V>) -> bool,
    ) -> (Vec<Stationary<Umm>>, Vec<f64>) {
        let (lo, hi) = self.range;
        let track = self.track();
        let (mut found, near) = match shape(track) {
            Some(shape) => (closed(shape, (lo, hi), objective, tolerance), Vec::new()),
            None => searched(self, objective, tolerance, need, search),
        };
        let point = |u: f64, kind: StationaryKind| Stationary {
            at: Umm(u),
            value: value(&objective, track.at(u)),
            kind,
        };
        let ends = match hi > lo {
            true => vec![lo, hi],
            false => vec![lo],
        };
        if hi > lo {
            let at_ends = ends
                .iter()
                .filter(|&&u| !found.iter().any(|(f, _)| too_narrow((f.min(u), f.max(u)))))
                .filter_map(|&u| stationary_end(track, &objective, (lo, hi), u))
                .collect_vec();
            found.extend(at_ends);
        }
        let mut all = ends
            .into_iter()
            .map(|u| point(u, StationaryKind::Boundary))
            .chain(found.into_iter().map(|(u, kind)| point(u, kind)))
            .collect_vec();
        if let Objective::DistanceFrom(..) = objective {
            let near_zero = all
                .iter()
                .filter(|s| touches_zero(s, tolerance))
                .map(|s| Stationary {
                    kind: StationaryKind::Root,
                    ..*s
                })
                .collect_vec();
            all.extend(near_zero);
        }
        all.sort_by(|a, b| {
            a.at.0
                .total_cmp(&b.at.0)
                .then(rank(a.kind).cmp(&rank(b.kind)))
        });
        // A point found twice, as at an end and by the search beside it, is given once, as is a
        // point within `tolerance` along the curve of an earlier one of its kind.
        let size = rounding::range_size(lo, hi);
        let mut kept: Vec<(Stationary<Umm>, f64)> = Vec::new();
        all.retain(|s| {
            if !interior(s.kind) || s.kind == StationaryKind::Root {
                return true;
            }
            let speed = track.along(s.at.0).length();
            let repeat = kept.iter().any(|&(k, other)| {
                let apart = (k.at.0 - s.at.0).abs();
                k.kind == s.kind
                    && (rounding::params_equal(k.at.0, s.at.0, size)
                        || rounding::to_t(tolerance, speed.max(other))
                            .is_some_and(|step| apart <= step))
            });
            if !repeat {
                kept.push((*s, speed));
            }
            !repeat
        });
        let mut roots: Vec<Stationary<Umm>> = Vec::new();
        all.retain(|s| {
            if s.kind != StationaryKind::Root {
                return true;
            }
            let x = track.at(s.at.0);
            let repeat = roots
                .iter()
                .any(|r| track.at(r.at.0).distance(x) <= tolerance);
            if !repeat {
                roots.push(*s);
            }
            !repeat
        });
        (all, near)
    }
}

/// What a search finds to the tolerance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Need {
    /// Each stationary point.
    Points,
    /// The least and greatest values of the objective: a leaf over which the objective's values
    /// are within the tolerance of each other is not halved further, and its ends are given, as one
    /// is within the tolerance of an extreme inside it that no change of sign shows.
    Values,
}

/// The feet of the normals from `p` to `curve` over `range`: the stationary points of the distance
/// from `p` inside the range ([`stationary`]), in order along it.
pub fn feet<V: Coords>(
    curve: &impl Track<V>,
    range: (f64, f64),
    p: V,
    tolerance: f64,
) -> Vec<Stationary<Umm>> {
    stationary(curve, range, Objective::DistanceTo(p), tolerance)
        .into_iter()
        .filter(|s| s.kind != StationaryKind::Boundary)
        .collect()
}

/// The points of `curve` over `range` at `distance` from `p`: the roots of
/// [`Objective::DistanceFrom`] ([`stationary`]), in order along the range.
pub fn at_distance<V: Coords>(
    curve: &impl Track<V>,
    range: (f64, f64),
    p: V,
    distance: f64,
    tolerance: f64,
) -> Vec<Stationary<Umm>> {
    stationary(
        curve,
        range,
        Objective::DistanceFrom(p, distance),
        tolerance,
    )
    .into_iter()
    .filter(|s| s.kind == StationaryKind::Root)
    .collect()
}

/// The points of `curve` over `range` least and farthest along the unit `direction`, as
/// `[least, greatest]`, each within `tolerance` of the least or greatest position: a range end as
/// [`StationaryKind::Boundary`], or as [`StationaryKind::Minimum`] or [`StationaryKind::Maximum`] a
/// stationary point of [`Objective::Along`] ([`stationary`]) or a point within `tolerance` of one
/// in position.
pub fn extent<V: Coords>(
    curve: &impl Track<V>,
    range: (f64, f64),
    direction: V,
    tolerance: f64,
) -> [Stationary<Umm>; 2] {
    let objective = Objective::Along(direction);
    let ranged = Ranged::new(curve, range);
    let (all, near) = ranged.stationary_on(objective, tolerance, Need::Values, |_| true);
    let first = boundary(curve, range.0, &objective);
    let least = all
        .iter()
        .copied()
        .chain(ranged.points_at(&objective, &near, StationaryKind::Minimum))
        .fold(first, |a, b| if b.value < a.value { b } else { a });
    let most = all
        .into_iter()
        .chain(ranged.points_at(&objective, &near, StationaryKind::Maximum));
    [least, greatest(most, first)]
}

/// The point of `a` over `ra` farthest from `b` over `rb`, with the point of `b` nearest it: the
/// largest of the distances from the points of `a` to `b`, within `tolerance` of it, unless more
/// than 4096 halvings of `a`'s leaves could hold a farther point.
pub fn farthest_from<V: Coords>(
    a: &impl Track<V>,
    ra: (f64, f64),
    b: &impl Track<V>,
    rb: (f64, f64),
    tolerance: f64,
) -> Closest<V> {
    let b = Ranged::new(b, rb);
    let nearest = |p: V| {
        let n = b.nearest(p);
        Ok::<_, Infallible>(Foot {
            at: n.u,
            point: n.point,
            distance: n.distance,
        })
    };
    let Ok(found) = farthest_by(a, ra, nearest, tolerance);
    Closest {
        a: found.at,
        b: found.foot.at,
        points: [found.point, found.foot.point],
        distance: found.foot.distance,
    }
}

/// The points of `curve` inside `range` whose tangent line, seen along `direction`, passes through
/// `p`, in order along the range: the zeros of `((x - p) × x')·direction`, found to rounding.
///
/// - Where the angle about `direction` of the line from `p` to the point is least or greatest
///   nearby, a [`StationaryKind::Minimum`] or [`StationaryKind::Maximum`]; where it is stationary
///   without either, as where the tangent touches the line from `p`, a [`StationaryKind::Saddle`],
///   given where the slope there is zero to rounding.
/// - Where the curve passes through the line through `p` along `direction`, to rounding, a
///   [`StationaryKind::Root`]: the angle is not defined there.
///
/// The value of each is the distance, seen along `direction`, from `p` to the tangent line, zero
/// to the solver's stop where the curve is smooth; that of a root is zero. A crease across which
/// the product changes sign is one of these, with the distance to the tangent line on one side.
/// Points within `tolerance` along the curve of another of the same kind are one. Along a line,
/// and where every tangent passes through the line, what is found is not specified. Empty for a
/// direction of no length. Conics are solved in closed form.
pub fn tangents_through(
    curve: &impl Track<Vector3>,
    range: (f64, f64),
    p: Vector3,
    direction: Vector3,
    tolerance: f64,
) -> Vec<Stationary<Umm>> {
    Ranged::new(curve, range).tangents_through(p, direction, tolerance)
}

impl<T: Track<Vector3>> Ranged<'_, Vector3, T> {
    /// [`tangents_through`] over the range.
    pub fn tangents_through(
        &self,
        p: Vector3,
        direction: Vector3,
        tolerance: f64,
    ) -> Vec<Stationary<Umm>> {
        let Some(n) = direction.try_normalize() else {
            return Vec::new();
        };
        let (lo, hi) = self.range;
        let track = self.track();
        let found = match shape(track) {
            Some(shape) => closed_through(shape, (lo, hi), p, n),
            None => {
                let slope = |u: f64| turn_at(p, n, track.at(u), track.along(u));
                let across =
                    |leaf: &ChordLeaf<Vector3>| leaf.chord() + 2. * leaf.bounds.sag <= tolerance;
                let turns = crossings(self, |leaf| may_turn_about(p, n, leaf), across, slope);
                // The product touches zero without a change of sign where the curve passes
                // through the line, so those points are the feet of the curve seen at `p` seen.
                let flat = Flattened::across(track, n);
                let through = feet(&flat, (lo, hi), flat.flatten::<Vector2>(p), tolerance)
                    .into_iter()
                    .map(|s| s.at.0)
                    .filter(|&u| on_axis(p, n, track.at(u)))
                    .collect_vec();
                // A touch is placed only somewhere along its run of leaves; one in the run of a
                // point through the line is that point.
                let stretch_of = |u: f64| {
                    turns
                        .stretches
                        .iter()
                        .find(|(a, b)| (*a..=*b).contains(&u))
                        .copied()
                };
                let shares_a_run = |u: f64| {
                    stretch_of(u).is_some_and(|(a, b)| through.iter().any(|r| (a..=b).contains(r)))
                };
                turns
                    .found
                    .into_iter()
                    .filter(|&(u, crossing)| crossing != Crossing::Touching || !shares_a_run(u))
                    .map(|(u, crossing)| (u, crossing.kind()))
                    .chain(through.iter().map(|&u| (u, StationaryKind::Root)))
                    .sorted_by(|a, b| a.0.total_cmp(&b.0))
                    .collect()
            }
        };
        // Where the curve passes through the line, the product touches zero there and is zero to
        // rounding near it, so a zero found near such a point, within the square root of a
        // parameter's rounding, is that point.
        let size = rounding::range_size(lo, hi);
        let fold = (rounding::solved(size, rounding::stop(rounding::of(size), size)) * size).sqrt();
        let through = found
            .iter()
            .map(|&(u, _)| u)
            .filter(|&u| on_axis(p, n, track.at(u)))
            .collect_vec();
        let mut kept: Vec<Stationary<Umm>> = Vec::new();
        for (u, kind) in found {
            if !(lo..=hi).contains(&u) {
                continue;
            }
            let near_through = through.iter().any(|&r| r != u && (u - r).abs() <= fold);
            if near_through && !on_axis(p, n, track.at(u)) {
                continue;
            }
            let (x, tangent) = (track.at(u), track.along(u));
            let seen = |v: Vector3| v - n * v.dot(n);
            let kind = match on_axis(p, n, x) {
                true => StationaryKind::Root,
                false => kind,
            };
            let value = match (kind, seen(tangent).try_normalize()) {
                (StationaryKind::Root, _) | (_, None) => 0.,
                (_, Some(t)) => n.dot(seen(x - p).cross(t)).abs(),
            };
            let speed = tangent.length();
            let repeat = kept.iter().any(|k| {
                let apart = (u - k.at.0).abs();
                k.kind == kind
                    && ((kind == StationaryKind::Root && apart <= fold)
                        || rounding::to_t(tolerance, speed).is_some_and(|step| apart <= step))
            });
            if !repeat {
                kept.push(Stationary {
                    at: Umm(u),
                    value,
                    kind,
                });
            }
        }
        kept
    }
}

/// `((x - p) × tangent)·n`, for the unit `n`, the slope of the angle about `n` of the line from
/// `p` to `x` up to a positive factor, and that slope over its rounding, which is at most 1 in size
/// where the slope is zero to rounding.
fn turn_at(p: Vector3, n: Vector3, x: Vector3, tangent: Vector3) -> (f64, f64) {
    let r = x - p;
    let slope = n.dot(r.cross(tangent));
    // Each coordinate of `x - p` has the rounding of the points; a triple product of three
    // coordinates each adds the rounding of its six products.
    let size = (rounding::size_of([x, p]) + 2. * r.length()) * tangent.length();
    let error = rounding::over(6, size);
    let share = match rounding::sign(slope, error) {
        rounding::Sign::Zero => 0.,
        _ => slope / error,
    };
    (slope, share)
}

/// Whether `x` is on the line through `p` along the unit `n`, to rounding.
fn on_axis(p: Vector3, n: Vector3, x: Vector3) -> bool {
    let r = x - p;
    (r - n * r.dot(n)).length() <= rounding::over(3, rounding::size_of([x, p]))
}

/// Whether the slope of the angle about the unit `n` of the line from `p` to a point of `leaf`
/// may be zero somewhere on it. Every tangent is within the spread of the heading `h`, so the
/// slope, `t·(n × r)` for the tangent `t` and `r = x - p`, keeps its sign while `r·(h × n)` keeps
/// one sign over the leaf and is more than `|r|` times the tangent of the spread in size.
fn may_turn_about(p: Vector3, n: Vector3, leaf: &ChordLeaf<Vector3>) -> bool {
    let bounds = &leaf.bounds;
    if bounds.spread >= FRAC_PI_2 {
        return true;
    }
    let (sine, cosine) = real::sin_cos(bounds.spread);
    let k = bounds.heading.cross(n);
    let along = leaf.ends.map(|e| (e - p).dot(k));
    if along[0] * along[1] <= 0. {
        return true;
    }
    let least = along[0].abs().min(along[1].abs()) - bounds.sag * k.length();
    let farthest = leaf.ends.iter().map(|e| e.distance(p)).fold(0., f64::max) + bounds.sag;
    let error = rounding::over(3, rounding::size_of(leaf.ends.into_iter().chain([p])));
    least * cosine <= farthest * sine + error
}

/// The zeros inside `lo` to `hi` of `((x - p) × x')·n` along a line or conic, for the unit `n`,
/// with the kind of stationary point of the angle about `n` each is. Along a line the product is
/// the same everywhere: none are given.
fn closed_through(
    shape: AnalyticShape<Vector3>,
    (lo, hi): (f64, f64),
    p: Vector3,
    n: Vector3,
) -> Vec<(f64, StationaryKind)> {
    let AnalyticShape::Conic { o, a, b, omega } = shape else {
        return Vec::new();
    };
    // With `x = o + a cos θ + b sin θ` and `q = o - p`, `(x - p) × dx/dθ` is
    // `(q × b) cos θ - (q × a) sin θ + a × b`.
    let q = o - p;
    let trig = Trig {
        c0: n.dot(a.cross(b)),
        terms: [(n.dot(q.cross(b)), -n.dot(q.cross(a)))],
    };
    let (la, lb) = (a.length(), b.length());
    let size = la * lb + q.length() * (la + lb);
    // Each coordinate of `q` has the rounding of `o` and `p`.
    let error = rounding::over(6, size + rounding::size_of([o, p]) * (la + lb));
    trig.roots(size)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|theta| {
            let (value, slope) = trig.at(theta);
            // The slope along `u` is `omega` times that by the angle.
            let kind = match rounding::sign(slope * omega.signum(), 2. * error) {
                rounding::Sign::Positive => StationaryKind::Minimum,
                rounding::Sign::Negative => StationaryKind::Maximum,
                _ => StationaryKind::Saddle,
            };
            (value.abs() <= error).then_some((theta, kind))
        })
        .flat_map(|(theta, kind)| {
            at_angle(theta, omega, lo, hi)
                .into_iter()
                .map(move |u| (u, kind))
        })
        .sorted_by(|a, b| a.0.total_cmp(&b.0))
        .collect()
}

/// The nearest point of a shape to a point.
#[derive(Clone, Copy, Debug)]
pub(in crate::geometry) struct Foot<V, F> {
    /// The shape's parameters there.
    pub at: F,
    pub point: V,
    pub distance: f64,
}

/// A point of a curve, with its nearest point of a shape.
#[derive(Clone, Copy, Debug)]
pub(in crate::geometry) struct Farthest<V, F> {
    /// The curve's parameter.
    pub at: f64,
    pub point: V,
    pub foot: Foot<V, F>,
}

/// The point of `curve` over `range` farthest from a shape, with its nearest point of the shape:
/// the largest of the distances `nearest` gives from the points of the curve, within `tolerance`
/// of it, unless more than 4096 halvings of the curve's leaves could hold a farther point; or the
/// first error `nearest` gives.
pub(in crate::geometry) fn farthest_by<V: Coords, F: Copy, E>(
    curve: &impl Track<V>,
    range: (f64, f64),
    nearest: impl Fn(V) -> Result<Foot<V, F>, E>,
    tolerance: f64,
) -> Result<Farthest<V, F>, E> {
    let a = Ranged::new(curve, range);
    let gap = |s: f64| {
        let point = curve.at(s);
        nearest(point).map(|foot| Farthest { at: s, point, foot })
    };
    let farther = |x: Farthest<V, F>, y: Farthest<V, F>| match y.foot.distance > x.foot.distance {
        true => y,
        false => x,
    };
    // A point of the leaf is no farther from the shape than from the shape's point nearest the
    // leaf's middle, and no point of the leaf is farther from that than the farther end of its
    // chord and the sag.
    let bound = |leaf: &ChordLeaf<V>, depth: usize| {
        gap((leaf.domain.0 + leaf.domain.1) / 2.).map(|middle| {
            let reach = leaf
                .ends
                .iter()
                .map(|e| e.distance(middle.foot.point))
                .fold(0., f64::max);
            let pending = Pending {
                leaf: *leaf,
                above: reach + leaf.bounds.sag,
                depth,
            };
            (middle, pending)
        })
    };
    // The curve's breaks, where it may not be smooth, are tried with its ends.
    let mut best = curve
        .breaks(a.range.0, a.range.1)
        .into_iter()
        .chain([a.range.1])
        .try_fold(gap(a.range.0)?, |best, s| Ok(farther(best, gap(s)?)))?;
    let mut queue = BinaryHeap::new();
    for leaf in a.leaves() {
        let (middle, pending) = bound(leaf, 0)?;
        best = farther(best, middle);
        queue.push(pending);
    }
    let mut halved = 0;
    while let Some(pending) = queue.pop() {
        if pending.above <= best.foot.distance + tolerance || halved >= MOST_GAPS {
            break;
        }
        if pending.depth >= MOST_HALVINGS || too_narrow(pending.leaf.domain) {
            continue;
        }
        halved += 1;
        for half in a.bounded.halves(&pending.leaf) {
            let (middle, next) = bound(&half, pending.depth + 1)?;
            best = farther(best, middle);
            if next.above > best.foot.distance + tolerance {
                queue.push(next);
            }
        }
    }
    Ok(best)
}

/// A leaf of a curve, with a bound on how far its points are from a shape.
struct Pending<V: Coords> {
    leaf: ChordLeaf<V>,
    above: f64,
    depth: usize,
}

impl<V: Coords> PartialEq for Pending<V> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl<V: Coords> Eq for Pending<V> {}

impl<V: Coords> PartialOrd for Pending<V> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<V: Coords> Ord for Pending<V> {
    /// The leaf that could be farther is the greater, so that a max-heap gives it first; ties go to
    /// the lower leaf, so that the order does not depend on how the heap is built.
    fn cmp(&self, other: &Self) -> Ordering {
        self.above
            .total_cmp(&other.above)
            .then(other.leaf.domain.0.total_cmp(&self.leaf.domain.0))
    }
}

/// The objective at the point `x`.
fn value<V: Coords>(objective: &Objective<V>, x: V) -> f64 {
    match *objective {
        Objective::DistanceTo(p) => x.distance(p),
        Objective::Along(d) => x.dot(d),
        Objective::DistanceFrom(p, r) => x.distance(p) - r,
    }
}

/// The boundary point at `u`.
fn boundary<V: Coords>(curve: &impl Track<V>, u: f64, objective: &Objective<V>) -> Stationary<Umm> {
    Stationary {
        at: Umm(u),
        value: value(objective, curve.at(u)),
        kind: StationaryKind::Boundary,
    }
}

/// The point of `all` with the greatest value, or `first` where none is greater.
fn greatest(all: impl Iterator<Item = Stationary<Umm>>, first: Stationary<Umm>) -> Stationary<Umm> {
    all.fold(first, |a, b| if b.value > a.value { b } else { a })
}

/// Whether the objective comes within `tolerance` of zero at `s`, a point inside the range, without
/// crossing it there: a minimum at or above zero, a maximum at or below it, or a saddle.
fn touches_zero(s: &Stationary<Umm>, tolerance: f64) -> bool {
    match s.kind {
        StationaryKind::Minimum => (0. ..=tolerance).contains(&s.value),
        StationaryKind::Maximum => (-tolerance..=0.).contains(&s.value),
        StationaryKind::Saddle => s.value.abs() <= tolerance,
        StationaryKind::Boundary | StationaryKind::Root => false,
    }
}

/// Whether a point of this kind is found inside the range rather than at its ends.
fn interior(kind: StationaryKind) -> bool {
    kind != StationaryKind::Boundary
}

/// The order of kinds at one parameter.
fn rank(kind: StationaryKind) -> u8 {
    match kind {
        StationaryKind::Boundary => 0,
        StationaryKind::Minimum => 1,
        StationaryKind::Maximum => 2,
        StationaryKind::Saddle => 3,
        StationaryKind::Root => 4,
    }
}

/// How the slope of a function changes at one of its zeros.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crossing {
    Rising,
    Falling,
    Touching,
}

impl Crossing {
    /// The kind of stationary point of the function whose slope this is.
    fn kind(self) -> StationaryKind {
        match self {
            Crossing::Rising => StationaryKind::Minimum,
            Crossing::Falling => StationaryKind::Maximum,
            Crossing::Touching => StationaryKind::Saddle,
        }
    }
}

/// The slope of the objective along the curve at the point `x` with derivative `tangent`, up to a
/// positive factor, and that slope over its rounding, which is at most 1 in size where the slope
/// is zero to rounding.
fn slope_at<V: Coords>(objective: &Objective<V>, x: V, tangent: V) -> (f64, f64) {
    let (slope, error) = match *objective {
        // Each coordinate of `x - p` has the rounding of the points; a dot product of three
        // coordinates adds the rounding of its products.
        Objective::DistanceTo(p) | Objective::DistanceFrom(p, _) => {
            let r = x - p;
            let size = (rounding::size_of([x, p]) + 2. * r.length()) * tangent.length();
            (r.dot(tangent), rounding::over(3, size))
        }
        Objective::Along(d) => (
            d.dot(tangent),
            rounding::over(6, d.length() * tangent.length()),
        ),
    };
    let share = match rounding::sign(slope, error) {
        rounding::Sign::Zero => 0.,
        _ => slope / error,
    };
    (slope, share)
}

/// The kind of stationary point at `u`, an end of `range`, where the slope of the objective there
/// is zero to rounding, or the curve passes through the point a distance is measured from: from
/// the slope just inside the range.
fn stationary_end<V: Coords>(
    track: &impl Track<V>,
    objective: &Objective<V>,
    (lo, hi): (f64, f64),
    u: f64,
) -> Option<(f64, StationaryKind)> {
    let x = track.at(u);
    let on = through_point(objective, x);
    let (_, share) = slope_at(objective, x, track.along(u));
    if !on && share.abs() > 1. {
        return None;
    }
    if on {
        return Some((u, StationaryKind::Minimum));
    }
    let (inside, rising) = match u == lo {
        true => (lo + (hi - lo) * INSIDE, 1.),
        false => (hi - (hi - lo) * INSIDE, -1.),
    };
    let kind = match rising * slope_at(objective, track.at(inside), track.along(inside)).0 {
        s if s > 0. => StationaryKind::Minimum,
        s if s < 0. => StationaryKind::Maximum,
        _ => StationaryKind::Saddle,
    };
    Some((u, kind))
}

/// Whether `x` is the point a distance is measured from, to rounding.
fn through_point<V: Coords>(objective: &Objective<V>, x: V) -> bool {
    match *objective {
        Objective::DistanceTo(p) | Objective::DistanceFrom(p, _) => {
            x.distance(p) <= rounding::over(3, rounding::size_of([x, p]))
        }
        Objective::Along(_) => false,
    }
}

/// Whether the slope of the objective may be zero somewhere on `leaf`.
fn may_turn<V: Coords>(objective: &Objective<V>, leaf: &ChordLeaf<V>) -> bool {
    let bounds = &leaf.bounds;
    if bounds.spread >= FRAC_PI_2 {
        return true;
    }
    let (sine, cosine) = real::sin_cos(bounds.spread);
    match *objective {
        // Every tangent is within the spread of the heading, so the slope keeps its sign while the
        // direction is more than the spread from square to the heading.
        Objective::Along(d) => {
            let most = d.length();
            d.dot(bounds.heading).abs() <= most * sine + rounding::over(3, most)
        }
        // The same, for each line from `p` to a point of the leaf.
        Objective::DistanceTo(p) | Objective::DistanceFrom(p, _) => {
            let along = leaf.ends.map(|e| (e - p).dot(bounds.heading));
            if along[0] * along[1] <= 0. {
                return true;
            }
            let least = along[0].abs().min(along[1].abs()) - bounds.sag;
            let farthest = leaf.ends.iter().map(|e| e.distance(p)).fold(0., f64::max) + bounds.sag;
            let error = rounding::over(3, rounding::size_of(leaf.ends.into_iter().chain([p])));
            least * cosine <= farthest * sine + error
        }
    }
}

/// Whether some point of `leaf` may be `r` from `p`.
fn may_reach<V: Coords>(p: V, r: f64, leaf: &ChordLeaf<V>) -> bool {
    let sag = leaf.bounds.sag;
    let near = segment_distance(&leaf.ends, p) - sag;
    let far = leaf.ends.iter().map(|e| e.distance(p)).fold(0., f64::max) + sag;
    let size = rounding::size_of(leaf.ends.into_iter().chain([p]));
    let slack = rounding::over(3, size.max(r.abs()));
    near <= r + slack && far >= r - slack
}

/// The stationary points inside the range, found by searching the leaves for which `search` holds,
/// and for [`Objective::DistanceFrom`] the roots, found by searching every leaf; with, for
/// [`Need::Values`], the parameters of the ends of the leaves searched that were halved until small
/// enough.
fn searched<V: Coords, T: Track<V>>(
    ranged: &Ranged<'_, V, T>,
    objective: Objective<V>,
    tolerance: f64,
    need: Need,
    search: impl Fn(&ChordLeaf<V>) -> bool,
) -> (Vec<(f64, StationaryKind)>, Vec<f64>) {
    let track = ranged.track();
    let slope = |u: f64| slope_at(&objective, track.at(u), track.along(u));
    let turns = |leaf: &ChordLeaf<V>| search(leaf) && may_turn(&objective, leaf);
    let across = |leaf: &ChordLeaf<V>| leaf.chord() + 2. * leaf.bounds.sag <= tolerance;
    let small = |leaf: &ChordLeaf<V>| {
        across(leaf) || (need == Need::Values && values_spread(&objective, leaf) <= tolerance)
    };
    let Crossings { found, settled, .. } = crossings(ranged, turns, small, slope);
    // Where the curve passes through the point a distance is measured from, the slope is zero to
    // rounding, and the distance is least.
    let mut found = found
        .into_iter()
        .map(
            |(u, crossing)| match through_point(&objective, track.at(u)) {
                true => (u, StationaryKind::Minimum),
                false => (u, crossing.kind()),
            },
        )
        .collect_vec();
    let near = match need {
        Need::Points => Vec::new(),
        Need::Values => settled
            .into_iter()
            .flat_map(|(lo, hi)| [lo, hi])
            .dedup()
            .collect(),
    };
    if let Objective::DistanceFrom(p, r) = objective {
        let gap = |u: f64| {
            let d = track.at(u).distance(p);
            (d - r, 0.)
        };
        found.extend(
            crossings(ranged, |leaf| may_reach(p, r, leaf), across, gap)
                .found
                .into_iter()
                .filter(|(_, crossing)| *crossing != Crossing::Touching)
                .map(|(u, _)| (u, StationaryKind::Root)),
        );
    }
    (found, near)
}

/// How wide the range of the objective's values over `leaf` may be: the range over its chord,
/// widened by its sag on each side.
fn values_spread<V: Coords>(objective: &Objective<V>, leaf: &ChordLeaf<V>) -> f64 {
    let sag = leaf.bounds.sag;
    match *objective {
        Objective::Along(d) => (leaf.ends[1] - leaf.ends[0]).dot(d).abs() + 2. * sag * d.length(),
        Objective::DistanceTo(p) | Objective::DistanceFrom(p, _) => {
            let farthest = leaf.ends.iter().map(|e| e.distance(p)).fold(0., f64::max);
            farthest - segment_distance(&leaf.ends, p) + 2. * sag
        }
    }
}

/// Where a function on a range crosses or touches zero, and the leaves searched for it that were
/// halved until small enough.
struct Crossings {
    /// In order along the range.
    found: Vec<(f64, Crossing)>,
    /// The leaves' ranges, in order.
    settled: Vec<(f64, f64)>,
    /// The ranges of the runs of leaves searched along for zeros, each run's leaves meeting end to
    /// end, in order.
    stretches: Vec<(f64, f64)>,
}

/// Where `f`, a function on the range and the share of its most it is, crosses or touches zero:
/// on the leaves for which `may_vanish` holds, halved until `small` holds for each, and where its
/// sign changes from one leaf to the next, as at a crease.
fn crossings<V: Coords, T: Track<V>>(
    ranged: &Ranged<'_, V, T>,
    may_vanish: impl Fn(&ChordLeaf<V>) -> bool,
    small: impl Fn(&ChordLeaf<V>) -> bool,
    f: impl Fn(f64) -> (f64, f64),
) -> Crossings {
    // Widest first, so that past `MOST_LEAVES` the leaves kept are of like widths and the work
    // is at most about that many halvings.
    let (pending, mut dropped): (Vec<_>, Vec<_>) = ranged
        .leaves()
        .iter()
        .map(|leaf| (*leaf, 0))
        .partition(|(leaf, _)| may_vanish(leaf));
    let mut pending = VecDeque::from(pending);
    let mut kept = Vec::new();
    let mut settled = Vec::new();
    while let Some((leaf, depth)) = pending.pop_front() {
        let small = small(&leaf);
        if small {
            settled.push(leaf.domain);
        }
        let crowded = kept.len() + pending.len() >= MOST_LEAVES;
        if small || crowded || depth == MOST_HALVINGS || too_narrow(leaf.domain) {
            kept.push(leaf.domain);
            continue;
        }
        for half in ranged.bounded.halves(&leaf) {
            let half = tightened(ranged, half);
            match may_vanish(&half) {
                true => pending.push_back((half, depth + 1)),
                false => dropped.push((half, depth + 1)),
            }
        }
    }
    kept.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut stretches: Vec<Vec<f64>> = Vec::new();
    for (lo, hi) in kept {
        match stretches.last_mut() {
            Some(last) if last.last() == Some(&lo) => last.push(hi),
            _ => stretches.push(vec![lo, hi]),
        }
    }
    let mut found = stretches
        .iter()
        .flat_map(|samples| along_stretch(samples, &f))
        .collect_vec();
    // `f` keeps one sign over a dropped leaf, that at its middle; across the boundary between
    // two pieces it can change sign only where the curve has a crease there.
    let mut pieces = dropped
        .iter()
        .map(|(leaf, _)| {
            let (lo, hi) = leaf.domain;
            let sign = f((lo + hi) / 2.).0;
            (lo, hi, sign, sign)
        })
        .chain(stretches.iter().filter_map(|samples| {
            let (&lo, &hi) = (samples.first()?, samples.last()?);
            Some((lo, hi, f(lo).0, f(hi).0))
        }))
        .collect_vec();
    pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (a, b) in pieces.iter().tuple_windows() {
        if a.1 == b.0 && a.3 * b.2 < 0. {
            found.push((a.1, crossing(Some(a.3 < 0.))));
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    settled.sort_by(|a, b| a.0.total_cmp(&b.0));
    let stretches = stretches
        .iter()
        .filter_map(|samples| Some((*samples.first()?, *samples.last()?)))
        .collect();
    Crossings {
        found,
        settled,
        stretches,
    }
}

/// `leaf` with the narrower of its own spread and the one the bound on the second derivative over
/// it gives about the tangent at its middle.
fn tightened<V: Coords, T: Track<V>>(
    ranged: &Ranged<'_, V, T>,
    leaf: ChordLeaf<V>,
) -> ChordLeaf<V> {
    let (lo, hi) = leaf.domain;
    let Some(most) = ranged.bounded.second_most((lo, hi)) else {
        return leaf;
    };
    let middle = ranged.track().along((lo + hi) / 2.);
    let bounds = second_bounds(middle, hi - lo, most);
    match bounds.spread < leaf.bounds.spread {
        true => ChordLeaf {
            bounds: ChordBounds {
                sag: leaf.bounds.sag.min(bounds.sag),
                ..bounds
            },
            ..leaf
        },
        false => leaf,
    }
}

/// Where `f` crosses or touches zero between the first and last of `samples`, in order: at each
/// sample where it is zero, between each two where it changes sign, and where none of those is,
/// where it comes nearest zero, if that is zero to rounding: its share at most 1 in size.
fn along_stretch(samples: &[f64], f: &impl Fn(f64) -> (f64, f64)) -> Vec<(f64, Crossing)> {
    let values = samples.iter().map(|&u| f(u).0).collect_vec();
    let sign = |i: Option<usize>| i.and_then(|i| values.get(i)).map(|v| v.signum());
    let mut found = Vec::new();
    for (i, &v) in values.iter().enumerate() {
        if v == 0. {
            let (before, after) = (sign(i.checked_sub(1)), sign(Some(i + 1)));
            let rising = match (before, after) {
                (Some(b), Some(a)) => (b * a < 0.).then_some(a > 0.),
                (None, Some(a)) if a != 0. => Some(a > 0.),
                (Some(b), None) if b != 0. => Some(b < 0.),
                _ => None,
            };
            found.push((samples[i], crossing(rising)));
        }
    }
    for ((&a, &fa), (&b, &fb)) in samples.iter().zip(&values).tuple_windows() {
        if fa * fb < 0. {
            found.push((solve(f, (a, fa), (b, fb)), crossing(Some(fa < 0.))));
        }
    }
    if found.is_empty()
        && let (Some(&lo), Some(&hi)) = (samples.first(), samples.last())
    {
        let (u, share) = least(f, lo, hi);
        if share.abs() <= 1. {
            found.push((u, Crossing::Touching));
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found
}

/// A crossing that rises, falls, or, where neither is known, touches.
fn crossing(rising: Option<bool>) -> Crossing {
    match rising {
        Some(true) => Crossing::Rising,
        Some(false) => Crossing::Falling,
        None => Crossing::Touching,
    }
}

/// Where `f` is zero between `a` and `b`, at which it has opposite signs: by the Illinois form of
/// regula falsi, which halves the weight of an end kept twice running.
pub(super) fn solve(
    f: &impl Fn(f64) -> (f64, f64),
    (a, fa): (f64, f64),
    (b, fb): (f64, f64),
) -> f64 {
    let stop = settled(a, b);
    let (mut a, mut fa, mut b, mut fb) = (a, fa, b, fb);
    let mut kept = 0i8;
    for _ in 0..SOLVE_STEPS {
        let m = (a * fb - b * fa) / (fb - fa);
        if !(m > a && m < b) {
            break;
        }
        let fm = f(m).0;
        if fm == 0. {
            return m;
        }
        if (fm < 0.) == (fa < 0.) {
            (a, fa) = (m, fm);
            if kept == -1 {
                fb /= 2.;
            }
            kept = -1;
        } else {
            (b, fb) = (m, fm);
            if kept == 1 {
                fa /= 2.;
            }
            kept = 1;
        }
        if b - a <= stop {
            break;
        }
    }
    match fa.abs() < fb.abs() {
        true => a,
        false => b,
    }
}

/// Where the size of the share `f` gives is least between `lo` and `hi`, by golden section
/// search, and the share there.
pub(super) fn least(f: &impl Fn(f64) -> (f64, f64), lo: f64, hi: f64) -> (f64, f64) {
    const SHRINK: f64 = 0.618_033_988_749_895;
    let size = |u: f64| f(u).1.abs();
    let stop = settled(lo, hi);
    let (mut a, mut b) = (lo, hi);
    for _ in 0..SOLVE_STEPS {
        if b - a <= stop {
            break;
        }
        let (x, y) = (b - SHRINK * (b - a), a + SHRINK * (b - a));
        match size(x) <= size(y) {
            true => b = y,
            false => a = x,
        }
    }
    let u = (a + b) / 2.;
    (u, f(u).1)
}

/// The width of an interval from `a` to `b` at which a search along it stops: a point is found to
/// the rounding of the parameter.
fn settled(a: f64, b: f64) -> f64 {
    let size = rounding::range_size(a, b);
    rounding::stop(rounding::of(size), size)
}

/// The stationary points, and for [`Objective::DistanceFrom`] the roots, inside `lo` to `hi` of a
/// line or conic.
fn closed<V: Coords>(
    shape: AnalyticShape<V>,
    (lo, hi): (f64, f64),
    objective: Objective<V>,
    tolerance: f64,
) -> Vec<(f64, StationaryKind)> {
    let within = |u: &f64| lo <= *u && *u <= hi;
    match shape {
        AnalyticShape::Straight { o, d } => {
            let dd = d.length_squared();
            let (p, r) = match objective {
                Objective::Along(_) => return Vec::new(),
                Objective::DistanceTo(p) => (p, None),
                Objective::DistanceFrom(p, r) => (p, Some(r)),
            };
            if dd == 0. {
                return Vec::new();
            }
            let q = o - p;
            let foot = -q.dot(d) / dd;
            let mut found = vec![(foot, StationaryKind::Minimum)];
            if let Some(r) = r {
                // |q + d u|² = r²: dd u² + 2 (q·d) u + |q|² - r² = 0.
                let (half_b, c) = (q.dot(d), q.length_squared() - r * r);
                let discriminant = half_b * half_b - dd * c;
                if discriminant > 0. {
                    let root = -half_b - half_b.signum() * discriminant.sqrt();
                    let roots = match root == 0. {
                        true => vec![0.],
                        false => vec![root / dd, c / root],
                    };
                    found.extend(roots.into_iter().map(|u| (u, StationaryKind::Root)));
                }
            }
            found.retain(|(u, _)| within(u));
            found
        }
        AnalyticShape::Conic { o, a, b, omega } => {
            let (aa, bb, ab) = (a.length_squared(), b.length_squared(), a.dot(b));
            // `error` is the rounding of the slope by the angle, a sum of four terms; that of its
            // derivative, whose terms are up to twice those, is twice it.
            let angles = |trig: &dyn Fn(f64) -> (f64, f64), roots: Option<Vec<f64>>, error: f64| {
                roots
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|theta| {
                        let (value, slope) = trig(theta);
                        let kind = match rounding::sign(slope, 2. * error) {
                            rounding::Sign::Positive => StationaryKind::Minimum,
                            rounding::Sign::Negative => StationaryKind::Maximum,
                            _ => StationaryKind::Saddle,
                        };
                        (value.abs() <= error).then_some((theta, kind))
                    })
                    .flat_map(|(theta, kind)| {
                        at_angle(theta, omega, lo, hi)
                            .into_iter()
                            .map(move |u| (u, kind))
                    })
                    .collect_vec()
            };
            match objective {
                Objective::Along(e) => {
                    // The slope by the angle: e·(-a sin θ + b cos θ).
                    let trig = Trig {
                        c0: 0.,
                        terms: [(e.dot(b), -e.dot(a))],
                    };
                    let size = e.length() * (a.length() + b.length());
                    angles(&|t| trig.at(t), trig.roots(size), rounding::over(4, size))
                }
                Objective::DistanceTo(p) | Objective::DistanceFrom(p, _) => {
                    let q = o - p;
                    // The slope of half the squared distance by the angle:
                    // (q·b) cos θ - (q·a) sin θ + (a·b) cos 2θ + ½(|b|² - |a|²) sin 2θ.
                    let trig = Trig {
                        c0: 0.,
                        terms: [(q.dot(b), -q.dot(a)), (ab, (bb - aa) / 2.)],
                    };
                    let size = aa + bb + q.length() * (a.length() + b.length());
                    // Each coordinate of `q` has the rounding of `o` and `p`.
                    let error = rounding::over(
                        4,
                        size + rounding::size_of([o, p]) * (a.length() + b.length()),
                    );
                    let mut found = angles(&|t| trig.at(t), trig.roots(size), error);
                    if let Objective::DistanceFrom(_, r) = objective {
                        // |q + a cos θ + b sin θ|² - r².
                        let gap = Trig {
                            c0: q.length_squared() + (aa + bb) / 2. - r * r,
                            terms: [(2. * q.dot(a), 2. * q.dot(b)), ((aa - bb) / 2., ab)],
                        };
                        let size = q.length_squared() + aa + bb + r * r;
                        found.extend(
                            gap.roots(size)
                                .unwrap_or_default()
                                .into_iter()
                                .filter(|&theta| {
                                    let (sin, cos) = real::sin_cos(theta);
                                    ((q + a * cos + b * sin).length() - r).abs() <= tolerance
                                })
                                .flat_map(|theta| at_angle(theta, omega, lo, hi))
                                .map(|u| (u, StationaryKind::Root)),
                        );
                    }
                    found
                }
            }
        }
    }
}
