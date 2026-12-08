/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The pairs of points of two NURBS curves where the first, turned about an axis, touches the
//! second, from the parts of the rectangle of their parameters that
//! [`pivot_boxes`](crate::nurbs::pivot_boxes) proves hold every one.

use core::f64::consts::PI;

use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::stationary::least;
use super::stationary::solve;
use crate::geometry::Searched;
use crate::geometry::Stationary;
use crate::geometry::StationaryKind;
use crate::geometry::UVmm;
use crate::nurbs::NurbsCurve;
use crate::nurbs::PivotEquations;
use crate::nurbs::StationaryBoxes;
use crate::nurbs::pivot_boxes;

/// Newton steps from one start.
const STEPS: usize = 60;
/// The step, as a share of the rectangle's size, to the pairs a touch is compared with to find its
/// kind: a design value, not a rounding bound.
const NEARBY: f64 = 1e-4;
/// How many times a wide part with no solution settling in it is split into quarters, each giving
/// a start at its middle: a design value.
const SPLITS: usize = 3;

/// What [`pivot_touches`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PivotTouches {
    /// Each pair `(s, t)` where the angle about the axis from the first curve's point to the
    /// second's, both seen along it, is stationary over the pairs equally far from the axis, of
    /// kind [`StationaryKind::Minimum`], `Maximum` or `Saddle` along those pairs; and each pair
    /// equally far on a side of the rectangle or a crease of either curve inside it, as
    /// [`StationaryKind::Boundary`]. The ends of a curve's whole domain where it closes with its
    /// tangents along each other are not sides. The value is the angle, in `(-π, π]`. A pair
    /// with a point on the axis, where the angle is not defined, is [`StationaryKind::Root`].
    pub touches: Vec<Stationary<UVmm>>,
    /// Pairs where the second point is the first turned half a turn about the axis and the curves
    /// cross there, so the angle along the pairs equally far from the axis goes past π to -π.
    pub half_turns: Vec<UVmm>,
    /// Rectangles over which the pairs equally far from the axis hold the angle stationary over
    /// more than a point, some of no width one way.
    pub held: Vec<(UVmm, UVmm)>,
    /// Rectangles where the second point may be the first turned half a turn, but it is not
    /// proven whether, or whether the curves cross there.
    pub undecided: Vec<(UVmm, UVmm)>,
    /// Parts left as `unsearched` would be, over which each point of the first curve seen along
    /// the axis is within the tolerance of each point of the second, as where the curves run
    /// together: the angle between any two is at most about the tolerance over their distance
    /// from the axis.
    pub coincident: Vec<(UVmm, UVmm)>,
    /// Rectangles, some of no width one way, that may hold touches not in `touches`: parts left
    /// untested where the parts stay crowded after `CROWDED_TOUCH_DEPTHS` tests of their own, and
    /// parts over which one equation is zero to rounding, where Newton steps settle nowhere in
    /// them; and stretches of a side or crease not narrowed to one pair equally far from the axis.
    pub unsearched: Vec<(UVmm, UVmm)>,
}

/// The pairs of points of `c1` over `ivl1` and `c2` over `ivl2` where `c1` turned about the line
/// through `pivot` along `axis` touches `c2`, seen along the axis, as [`PivotTouches`] gives them,
/// each found to rounding; parts left unsearched over which the curves seen are within `tolerance`
/// of each other are given as coincident. A second curve with the first's knots and weights and its
/// control points within `tolerance` of the first's is taken as the first. For a curve against
/// itself, the pairs of one parameter twice are not touches. Empty where an interval is not wider
/// than nothing, or the pivot or axis is not finite or the axis is zero. [`Searched::crowded`] says
/// whether isolated pairs may be missing.
pub fn pivot_touches(
    c1: &NurbsCurve<Vector3>,
    ivl1: (f64, f64),
    c2: &NurbsCurve<Vector3>,
    ivl2: (f64, f64),
    (pivot, axis): (Point3, Vector3),
    tolerance: f64,
) -> Searched<PivotTouches> {
    let (lo, hi) = (Point2::new(ivl1.0, ivl2.0), Point2::new(ivl1.1, ivl2.1));
    let Some(unit) = axis.try_normalize() else {
        return Searched::default();
    };
    let valid = lo.is_finite() && hi.is_finite() && lo.x < hi.x && lo.y < hi.y;
    if !valid || !pivot.is_finite() {
        return Searched::default();
    }
    // A second curve within `tolerance` of the first at each parameter is the first.
    let c2 = match within(c1, c2, tolerance) {
        true => c1,
        false => c2,
    };
    let x = unit.any_orthonormal_pair().0;
    let size = rounding::size_of([lo, hi]);
    let stop = rounding::stop(rounding::of(size), size);
    let pair = Pair {
        curves: [c1, c2],
        pivot,
        axes: [x, unit.cross(x)],
        lo,
        hi,
        width: (hi - lo).max_element(),
        stop,
        solved: rounding::solved(size, stop),
        same: c1 == c2,
        seams: [seam(c1, ivl1), seam(c2, ivl2)],
    };
    let mut found = Searched::<PivotTouches>::default();
    let cuts = |curve: &NurbsCurve<Vector3>, (from, to): (f64, f64)| {
        core::iter::once(from)
            .chain(
                curve
                    .knots()
                    .creases()
                    .iter()
                    .copied()
                    .filter(|&k| from < k && k < to),
            )
            .chain(core::iter::once(to))
            .collect::<Vec<_>>()
    };
    let (along_s, along_t) = (cuts(c1, ivl1), cuts(c2, ivl2));
    let mut points = Vec::new();
    for s in along_s.windows(2) {
        for t in along_t.windows(2) {
            let (a, b) = (Point2::new(s[0], t[0]), Point2::new(s[1], t[1]));
            let boxes = pivot_boxes(c1, c2, (pivot, unit), PivotEquations::Touch, a, b);
            let (on_sides, unnarrowed) = pair.on_sides(&boxes, (a, b), (pivot, unit));
            points.extend(on_sides.into_iter().map(|st| (st, true)));
            let unnarrowed = unnarrowed.into_iter().map(|(p, q)| (UVmm(p), UVmm(q)));
            found.found.unsearched.extend(unnarrowed);
            // Where the parts are crowded, each part left untested is tested again on its own, up
            // to `CROWDED_TOUCH_DEPTHS` times, unless the curves run together over it.
            let mut pending = vec![(boxes, 0)];
            while let Some((boxes, depth)) = pending.pop() {
                found
                    .found
                    .held
                    .extend(boxes.held.iter().map(|&(p, q)| (UVmm(p), UVmm(q))));
                if boxes.crowded && depth < CROWDED_TOUCH_DEPTHS {
                    let (inside, _) = pair.inside(&StationaryBoxes {
                        wide: Vec::new(),
                        ..boxes.clone()
                    });
                    points.extend(inside.into_iter().map(|st| (st, false)));
                    let (together, apart): (Vec<_>, Vec<_>) = boxes
                        .wide
                        .iter()
                        .partition(|&&part| pair.together(part, tolerance));
                    let together = together.into_iter().map(|(p, q)| (UVmm(p), UVmm(q)));
                    found.found.coincident.extend(together);
                    pending.extend(apart.into_iter().map(|(p, q)| {
                        let touch = PivotEquations::Touch;
                        (pivot_boxes(c1, c2, (pivot, unit), touch, p, q), depth + 1)
                    }));
                    continue;
                }
                let (inside, unsettled) = pair.inside(&boxes);
                points.extend(inside.into_iter().map(|st| (st, false)));
                let unsettled = unsettled.into_iter().map(|(p, q)| (UVmm(p), UVmm(q)));
                found.found.unsearched.extend(unsettled);
            }
        }
    }
    found.found.touches = pair.distinct(points);
    let (coincident, unsearched): (Vec<_>, Vec<_>) = found
        .found
        .unsearched
        .iter()
        .partition(|&&(p, q)| pair.together((p.0, q.0), tolerance));
    found.found.coincident.extend(coincident);
    found.found.unsearched = unsearched;
    found.crowded |= !found.found.unsearched.is_empty();
    // Where the parts are crowded, each part left untested is tested again on its own, up to
    // `CROWDED_DEPTHS` times.
    let mut half_turns = Vec::new();
    let mut pending = vec![(lo, hi, 0)];
    while let Some((a, b, depth)) = pending.pop() {
        let opposite = pivot_boxes(c1, c2, (pivot, unit), PivotEquations::Opposite, a, b);
        half_turns.extend(opposite.single.iter().map(|&(at, _)| (at, false)));
        let undecided = opposite.unresolved.iter().chain(&opposite.held);
        found
            .found
            .undecided
            .extend(undecided.map(|&(p, q)| (UVmm(p), UVmm(q))));
        match opposite.crowded && depth < CROWDED_DEPTHS {
            true => pending.extend(opposite.wide.iter().map(|&(p, q)| (p, q, depth + 1))),
            false => {
                found.crowded |= opposite.crowded;
                let wide = opposite.wide.iter().map(|&(p, q)| (UVmm(p), UVmm(q)));
                found.found.undecided.extend(wide);
            }
        }
    }
    found.found.half_turns = pair
        .distinct_points(half_turns)
        .into_iter()
        .map(|(st, _)| UVmm(st))
        .collect();
    found
}

/// The share of a part's width along a side past which an interval of the side that may hold pairs
/// equally far from the axis is not taken as one pair: [`pivot_boxes`](crate::nurbs::pivot_boxes)
/// halves a side's parts up to 30 times, to about `1e-9` of a Bézier piece, unless they are
/// crowded.
const NARROW_SIDE: f64 = 1e-8;

/// The share of a part's width along a side up to which a stretch that
/// [`pivot_boxes`](crate::nurbs::pivot_boxes) leaves whole, the equation being zero to rounding
/// over it, is one pair where it touches zero: about such a pair, `c x²` is within rounding of zero
/// over `|x|` of about `1e-6 / √c`.
const NARROW_DOUBLE: f64 = 1e-4;

/// The intervals of `intervals`, in order, those that meet joined.
fn joined(intervals: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut sorted = intervals.to_vec();
    sorted.sort_by(|x, y| x.0.total_cmp(&y.0));
    sorted
        .into_iter()
        .fold(Vec::new(), |mut kept: Vec<(f64, f64)>, (from, to)| {
            match kept.last_mut() {
                Some(last) if from <= last.1 => last.1 = last.1.max(to),
                _ => kept.push((from, to)),
            }
            kept
        })
}

/// How many times the parts of the equations of a touch left untested where they are crowded are
/// each tested again on their own, those over which the curves run together left out: a design
/// value, deep enough to part curves of solutions within the tolerance from those apart.
const CROWDED_TOUCH_DEPTHS: usize = 8;

/// How many times the parts left untested where [`pivot_boxes`] finds them crowded are each tested
/// again on their own: a design value.
const CROWDED_DEPTHS: usize = 3;

/// Two curves seen along an axis from a pivot, over a rectangle of their parameters.
struct Pair<'c> {
    curves: [&'c NurbsCurve<Vector3>; 2],
    pivot: Point3,
    /// Unit axes square to the axis, the second the axis times the first.
    axes: [Vector3; 2],
    lo: Point2,
    hi: Point2,
    /// The rectangle's greater width.
    width: f64,
    /// The step at which Newton steps stop.
    stop: f64,
    /// The error of a parameter solved to rounding.
    solved: f64,
    /// Whether the curves are one.
    same: bool,
    /// For each curve, whether its interval is its whole domain and it closes smoothly there, so
    /// that the interval's ends are not sides.
    seams: [bool; 2],
}

impl Pair<'_> {
    /// Curve `k`'s point at `u` seen along the axis from the pivot, and its first and second
    /// derivatives.
    fn seen(&self, k: usize, u: f64) -> [Vector2; 3] {
        let [p, d1, d2] = self.curves[k].derivatives::<3>(u);
        let flat = |v: Vector3| Vector2::new(v.dot(self.axes[0]), v.dot(self.axes[1]));
        [flat(p - self.pivot), flat(d1), flat(d2)]
    }

    /// `|z1|² - |z2|²` and `(z1 × z1')(z2 · z2') - (z2 × z2')(z1 · z1')` at `st`, and their
    /// derivatives by `s` and `t`.
    fn equations(&self, st: Point2) -> ([f64; 2], [[f64; 2]; 2]) {
        let [z1, d1, e1] = self.seen(0, st.x);
        let [z2, d2, e2] = self.seen(1, st.y);
        let (turn1, out1) = (z1.perp_dot(d1), z1.dot(d1));
        let (turn2, out2) = (z2.perp_dot(d2), z2.dot(d2));
        let values = [
            z1.length_squared() - z2.length_squared(),
            turn1 * out2 - turn2 * out1,
        ];
        let jacobian = [
            [2. * out1, -2. * out2],
            [
                z1.perp_dot(e1) * out2 - turn2 * (d1.length_squared() + z1.dot(e1)),
                turn1 * (d2.length_squared() + z2.dot(e2)) - z2.perp_dot(e2) * out1,
            ],
        ];
        (values, jacobian)
    }

    /// The angle about the axis from the first point to the second, in `(-π, π]`.
    fn angle(&self, st: Point2) -> f64 {
        let (z1, z2) = (self.seen(0, st.x)[0], self.seen(1, st.y)[0]);
        folded(golf_spaces::real::atan2(z1.perp_dot(z2), z1.dot(z2)))
    }

    /// Whether either point is on the axis, to the rounding of the points and the pivot.
    fn on_axis(&self, st: Point2) -> bool {
        [(0, st.x), (1, st.y)].into_iter().any(|(k, u)| {
            let p = self.curves[k].point(u);
            let z = self.seen(k, u)[0];
            z.length() <= rounding::over(3, rounding::size_of([p, self.pivot]))
        })
    }

    /// Whether the pair at `st` is one point twice: its parameters within twice a solved
    /// parameter's error, or, round a closed curve, its points the same to rounding.
    fn one_point(&self, st: Point2) -> bool {
        let (p, q) = (self.curves[0].point(st.x), self.curves[1].point(st.y));
        (st.x - st.y).abs() <= 2. * self.solved
            || p.distance(q) <= rounding::over(2, rounding::size_of([p, q]))
    }

    /// Whether every point of the first curve seen over the part from `p` to `q` is within
    /// `tolerance` of every point of the second seen over it, proven: the points' distance at the
    /// middle, to its rounding, grown by a bound on each curve's speed over the part times half
    /// the part's width that way, at most `tolerance`.
    fn together(&self, (p, q): (Point2, Point2), tolerance: f64) -> bool {
        let m = (p + q) / 2.;
        let (z1, z2) = (self.seen(0, m.x)[0], self.seen(1, m.y)[0]);
        let (a, b) = (self.curves[0].point(m.x), self.curves[1].point(m.y));
        let size = rounding::size_of([a, b, self.pivot]);
        let reach = |k: usize| match q[k] > p[k] {
            true => speed_bound(self.curves[k], (p[k], q[k])) * (q[k] - p[k]) / 2.,
            false => 0.,
        };
        z1.distance(z2) + rounding::over(4, size) + reach(0) + reach(1) <= tolerance
    }

    /// Whether `st` is in the rectangle, to a solved parameter's error.
    fn within(&self, st: Point2) -> bool {
        (0..2).all(|k| st[k] >= self.lo[k] - self.solved && st[k] <= self.hi[k] + self.solved)
    }

    /// Where Newton steps from `start` settle, leaving where one goes outside `bounds`.
    fn newton(&self, start: Point2, bounds: (Point2, Point2)) -> Option<Point2> {
        let mut st = start;
        for _ in 0..STEPS {
            let (g, [[a, b], [c, d]]) = self.equations(st);
            if g == [0., 0.] {
                return Some(st);
            }
            let det = a * d - b * c;
            let step = Point2::new((-d * g[0] + b * g[1]) / det, (c * g[0] - a * g[1]) / det);
            if !step.is_finite() {
                return None;
            }
            st += step;
            if (0..2).any(|k| st[k] < bounds.0[k] || st[k] > bounds.1[k]) {
                return None;
            }
            if step.length() <= self.stop {
                return Some(st);
            }
        }
        None
    }

    /// The pairs inside from the parts of `boxes`: each point of [`StationaryBoxes::single`], the
    /// middle of each unresolved part, and where Newton steps from the middle and corners of each
    /// wide part settle in the rectangle, its quarters giving starts in turn, up to [`SPLITS`]
    /// times, where none settles in it; and the quarters past that in which none settled.
    fn inside(&self, boxes: &StationaryBoxes) -> (Vec<Point2>, Vec<(Point2, Point2)>) {
        let mut unsettled = Vec::new();
        let mut points = boxes
            .single
            .iter()
            .map(|&(at, _)| at)
            .chain(boxes.unresolved.iter().map(|&(a, b)| (a + b) / 2.))
            .collect::<Vec<_>>();
        let mut wide = boxes
            .wide
            .iter()
            .map(|&(a, b)| (a, b, 0))
            .collect::<Vec<_>>();
        while let Some((a, b, depth)) = wide.pop() {
            let bounds = (a - (b - a), b + (b - a));
            let corners = [a, b, Point2::new(a.x, b.y), Point2::new(b.x, a.y)];
            let settled = core::iter::once((a + b) / 2.)
                .chain(corners.into_iter().filter(|_| depth == 0))
                .filter_map(|start| self.newton(start, bounds))
                .filter(|&st| self.within(st))
                .collect::<Vec<_>>();
            let in_part = settled.iter().any(|st| {
                (0..2).all(|k| st[k] >= a[k] - self.solved && st[k] <= b[k] + self.solved)
            });
            points.extend(settled);
            if !in_part && depth == SPLITS {
                unsettled.push((a, b));
            }
            if !in_part && depth < SPLITS {
                let m = (a + b) / 2.;
                wide.extend([
                    (a, m, depth + 1),
                    (m, b, depth + 1),
                    (Point2::new(m.x, a.y), Point2::new(b.x, m.y), depth + 1),
                    (Point2::new(a.x, m.y), Point2::new(m.x, b.y), depth + 1),
                ]);
            }
        }
        let points = points
            .into_iter()
            .map(|st| st.clamp(self.lo, self.hi))
            .filter(|&st| !self.same || !self.one_point(st))
            .collect();
        (points, unsettled)
    }

    /// The pairs equally far from the axis along the sides of the part from `a` to `b`, from
    /// [`StationaryBoxes::sides`], and the stretches of the sides not narrowed to one. An interval
    /// wider than [`NARROW_SIDE`] of the part is tested again on its own, up to [`CROWDED_DEPTHS`]
    /// times, and is a stretch not narrowed past that, unless testing it again leaves it whole and
    /// it is narrower than [`NARROW_DOUBLE`] of the part. In each narrow interval, the pairs are
    /// where `|z1|² - |z2|²` changes sign, or where it is least in size and zero to rounding: any
    /// other pair there is within the interval's width of one.
    fn on_sides(
        &self,
        boxes: &StationaryBoxes,
        (a, b): (Point2, Point2),
        axis: (Point3, Vector3),
    ) -> (Vec<Point2>, Vec<(Point2, Point2)>) {
        let (mut points, mut unnarrowed) = (Vec::new(), Vec::new());
        let mut pending = boxes
            .sides
            .iter()
            .enumerate()
            .flat_map(|(side, intervals)| joined(intervals).into_iter().map(move |i| (side, i, 0)))
            .collect::<Vec<_>>();
        while let Some((side, (from, to), depth)) = pending.pop() {
            // Sides 0 and 1 hold `s` at `a` or `b`, 2 and 3 hold `t`.
            let (moving, fixed) = match side {
                0 => (1, a.x),
                1 => (1, b.x),
                2 => (0, a.y),
                _ => (0, b.y),
            };
            let held = 1 - moving;
            if self.seams[held] && (fixed == self.lo[held] || fixed == self.hi[held]) {
                continue;
            }
            let at = |u: f64| match moving {
                0 => Point2::new(u, fixed),
                _ => Point2::new(fixed, u),
            };
            let f = |u: f64| {
                let (g, jacobian) = self.equations(at(u));
                (g[0], jacobian[0][moving])
            };
            let error = |u: f64| {
                let st = at(u);
                let (z1, z2) = (self.seen(0, st.x)[0], self.seen(1, st.y)[0]);
                rounding::over(8, z1.length_squared() + z2.length_squared())
            };
            let width = b[moving] - a[moving];
            if to - from > NARROW_SIDE * width {
                if depth == CROWDED_DEPTHS {
                    unnarrowed.push((at(from), at(to)));
                    continue;
                }
                let (mut lo, mut hi) = (a, b);
                (lo[moving], hi[moving]) = (from, to);
                let [c1, c2] = self.curves;
                let again = pivot_boxes(c1, c2, axis, PivotEquations::Touch, lo, hi);
                let narrower = joined(&again.sides[side]);
                // Where testing it again leaves it whole, the equation is zero to rounding over
                // it, as about a pair where it touches zero: such a stretch narrower than
                // `NARROW_DOUBLE` of the part is taken as one, and a wider one is not narrowed.
                let whole = narrower == [(from, to)];
                match (whole, to - from <= NARROW_DOUBLE * width) {
                    (false, _) => {
                        pending.extend(narrower.into_iter().map(|i| (side, i, depth + 1)));
                        continue;
                    }
                    (true, false) => {
                        unnarrowed.push((at(from), at(to)));
                        continue;
                    }
                    (true, true) => {}
                }
            }
            let (fa, fb) = (f(from).0, f(to).0);
            let found = match (fa <= 0.) != (fb <= 0.) || fa == 0. || fb == 0. {
                true if fa == 0. => vec![from],
                true if fb == 0. => vec![to],
                true => vec![solve(&f, (from, fa), (to, fb))],
                // Where the ends have one sign, the pair is where the size is least: zero there
                // to rounding, or, where the sign there is the other, the two either side.
                false => {
                    let (u, _) = least(&|u| (u, f(u).0), from, to);
                    let fu = f(u).0;
                    match ((fu <= 0.) != (fa <= 0.), fu.abs() <= error(u)) {
                        (_, true) => vec![u],
                        (true, false) => {
                            vec![solve(&f, (from, fa), (u, fu)), solve(&f, (u, fu), (to, fb))]
                        }
                        (false, false) => Vec::new(),
                    }
                }
            };
            points.extend(
                found
                    .into_iter()
                    .map(at)
                    .filter(|&st| !self.same || !self.one_point(st)),
            );
        }
        (points, unnarrowed)
    }

    /// `points`, each `true` where it is on a side or crease, as touches, each pair once.
    fn distinct(&self, points: Vec<(Point2, bool)>) -> Vec<Stationary<UVmm>> {
        self.distinct_points(points)
            .into_iter()
            .map(|(st, boundary)| Stationary {
                at: UVmm(st),
                value: self.angle(st),
                kind: match boundary {
                    _ if self.on_axis(st) => StationaryKind::Root,
                    true => StationaryKind::Boundary,
                    false => self.kind(st),
                },
            })
            .collect()
    }

    /// `points` with those within twice a solved parameter's error of one before it left out,
    /// each `true` where any of those it stands for is.
    fn distinct_points(&self, mut points: Vec<(Point2, bool)>) -> Vec<(Point2, bool)> {
        points.sort_by(|p, q| p.0.x.total_cmp(&q.0.x).then(p.0.y.total_cmp(&q.0.y)));
        let twin = 2. * self.solved;
        let mut kept: Vec<(Point2, bool)> = Vec::new();
        for (st, boundary) in points {
            let near = kept
                .iter_mut()
                .rev()
                .take_while(|(k, _)| st.x - k.x <= twin)
                .find(|(k, _)| (st.y - k.y).abs() <= twin);
            match near {
                Some((_, b)) => *b |= boundary,
                None => kept.push((st, boundary)),
            }
        }
        kept
    }

    /// The kind of the touch at `st`: from the angle a short step each way along the pairs
    /// equally far from the axis.
    fn kind(&self, st: Point2) -> StationaryKind {
        let (_, [[a, b], _]) = self.equations(st);
        let Some(along) = Point2::new(b, -a).try_normalize() else {
            return StationaryKind::Saddle;
        };
        let here = self.angle(st);
        let step = NEARBY * self.width;
        let [ahead, behind] = [step, -step].map(|h| {
            let at = self.onto_level(st + along * h);
            folded(self.angle(at) - here)
        });
        match (ahead >= 0. && behind >= 0., ahead <= 0. && behind <= 0.) {
            (true, _) => StationaryKind::Minimum,
            (_, true) => StationaryKind::Maximum,
            _ => StationaryKind::Saddle,
        }
    }

    /// `st` taken by Newton steps along the gradient of `|z1|² - |z2|²` onto where it is zero.
    fn onto_level(&self, mut st: Point2) -> Point2 {
        for _ in 0..STEPS {
            let (g, [gradient, _]) = self.equations(st);
            let gradient = Point2::from_array(gradient);
            let step = gradient * (-g[0] / gradient.length_squared());
            if !step.is_finite() {
                break;
            }
            st += step;
            if step.length() <= self.stop {
                break;
            }
        }
        st
    }
}

/// Whether `b` is within `tolerance` of `a` at each parameter: their knots and weights are the
/// same and their control points within `tolerance`, so each point of `b`, a weighted mean of its
/// control points, is within `tolerance` of the same mean of `a`'s.
fn within(a: &NurbsCurve<Vector3>, b: &NurbsCurve<Vector3>, tolerance: f64) -> bool {
    let (p, q) = (a.homogeneous(), b.homogeneous());
    a.knots() == b.knots()
        && p.len() == q.len()
        && p.iter()
            .zip(q)
            .all(|(x, y)| x.weight == y.weight && x.point().distance(y.point()) <= tolerance)
}

/// A proven bound on `curve`'s speed from `from` to `to`, and so on its speed seen along any
/// axis: the largest bound on the first derivative over the Bézier pieces of that part, from their
/// control points. Infinite where the part has no such bound.
fn speed_bound(curve: &NurbsCurve<Vector3>, (from, to): (f64, f64)) -> f64 {
    let Ok(part) = curve.segment(from, to) else {
        return f64::INFINITY;
    };
    part.bezier_segments()
        .iter()
        .map(|piece| {
            piece
                .derivative_bounds::<2>()
                .map_or(f64::INFINITY, |[_, speed]| speed)
        })
        .fold(0., f64::max)
}

/// Whether `range` is the whole domain of `curve`, and the curve's ends there meet with tangents
/// along each other, to rounding.
fn seam(curve: &NurbsCurve<Vector3>, range: (f64, f64)) -> bool {
    if range != curve.domain() {
        return false;
    }
    let [p, d] = curve.derivatives::<2>(range.0);
    let [q, e] = curve.derivatives::<2>(range.1);
    let size = rounding::size_of([p, q]);
    p.distance(q) <= rounding::over(2, size)
        && d.dot(e) > 0.
        && d.cross(e).length() <= rounding::over(4, d.length() * e.length())
}

/// An angle in `(-3π, 3π)` taken into `(-π, π]` by whole turns.
fn folded(angle: f64) -> f64 {
    let turned = match angle {
        a if a > PI => a - 2. * PI,
        a if a <= -PI => a + 2. * PI,
        a => a,
    };
    match turned <= -PI {
        true => PI,
        false => turned,
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Point3;
    use golf_spaces::Vector3;

    use super::Pair;
    use crate::nurbs::NurbsCurve;

    /// The quadratic Bézier curve that runs along x from `x` to the middle of `x` and `turn` and
    /// back, stopping at the middle.
    fn out_and_back(x: f64, turn: f64) -> NurbsCurve<Vector3> {
        let (end, far) = (Vector3::new(x, 0., 0.), Vector3::new(turn, 0., 0.));
        NurbsCurve::bezier(vec![end, far, end]).expect("a quadratic")
    }

    #[test]
    fn curves_stationary_and_equal_at_the_middle_but_apart_at_the_ends_are_not_together() {
        // Both curves are at (2, 0, 0) and stopped at the middle; their ends are 2 apart.
        let (c1, c2) = (out_and_back(1., 3.), out_and_back(3., 1.));
        let (lo, hi) = (Point2::new(0., 0.), Point2::new(1., 1.));
        let pair = Pair {
            curves: [&c1, &c2],
            pivot: Point3::ZERO,
            axes: [Vector3::X, Vector3::Y],
            lo,
            hi,
            width: 1.,
            stop: 0.,
            solved: 0.,
            same: false,
            seams: [false, false],
        };
        assert!(!pair.together((lo, hi), 1.));
        // Over a small enough part about the middle they are within the tolerance.
        let middle = Point2::new(0.5, 0.5);
        assert!(pair.together((middle - 0.01, middle + 0.01), 1.));
    }
}
