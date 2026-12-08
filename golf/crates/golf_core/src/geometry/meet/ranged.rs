/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A track's leaves over a range of its parameter, in the track's frame: its curve's hierarchy,
//! placed by the curve's isometry, once for each turn of a closed curve the range runs into, with
//! the end leaves cut at the range's ends; or, for a track with no curve of its own or a range
//! past its curve's span, leaves built for the range.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::ops::Range;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_spaces::Coords;
use golf_spaces::rounding;

use super::Track;
use crate::geometry::ChordBounds;
use crate::geometry::ChordLeaf;
use crate::geometry::Curve;
use crate::geometry::CurveHierarchy;
use crate::geometry::ESTIMATED_LIMITS;
use crate::geometry::WAVE_LIMITS;
use crate::geometry::curve::hierarchy::estimated_bounds;
use crate::geometry::curve::hierarchy::estimated_second;
use crate::geometry::curve::hierarchy::first_ranges;
use crate::geometry::curve::hierarchy::halved;
use crate::geometry::curve::hierarchy::second_bounds;

/// The share of a point's distance from the origin, or of one where that is less, by which a line's
/// or conic's nearest point may be further than a distance by rounding and still be within it.
const NEAR_ROUNDING: f64 = 1e-12;

/// How a track's leaves are bounded, and so how a part of one is.
#[derive(Clone, Copy, Debug)]
enum Bounding<'a, V: Coords> {
    /// By its curve, placed by an isometry.
    Curve(&'a Curve<V>, golf_spaces::Rigid<V::Isometry>),
    /// As leaves built for the range are.
    Built(Built),
}

/// How the leaves of a track with no curve covering a range are bounded.
#[derive(Clone, Copy, Debug)]
enum Built {
    /// By a bound on the length of its second derivative everywhere.
    Second(f64),
    /// From samples of its tangent.
    Estimated,
}

impl Built {
    /// The bounds of `track` over `range`.
    fn bounds<V: Coords>(self, track: &impl Track<V>, (lo, hi): (f64, f64)) -> ChordBounds<V> {
        match self {
            Built::Second(most) => second_bounds(track.along((lo + hi) / 2.), hi - lo, most),
            Built::Estimated => estimated_bounds(&|u| track.along(u), (lo, hi)),
        }
    }
}

/// A track and how its leaves over a range are bounded.
pub(super) struct Bounded<'a, V: Coords, T: Track<V>> {
    pub track: &'a T,
    bounding: Bounding<'a, V>,
}

impl<'a, V: Coords, T: Track<V>> Bounded<'a, V, T> {
    /// The track, with how its leaves over `range` are bounded.
    pub fn new(track: &'a T, range: (f64, f64)) -> Self {
        let origin = track.origin();
        let bounding = match track.curve() {
            Some((curve, isometry)) if covers(curve, range, origin) => {
                Bounding::Curve(curve, isometry)
            }
            _ => Bounding::Built(match track.sinusoid() {
                Some((s, _)) => Built::Second(s.second_most_by_sum()),
                None if track.straight_between_breaks() => Built::Second(0.),
                None => Built::Estimated,
            }),
        };
        Self { track, bounding }
    }

    /// The part of `leaf` over `range`, which is inside the leaf's, its ends the track's points.
    pub fn part(&self, leaf: &ChordLeaf<V>, (lo, hi): (f64, f64)) -> ChordLeaf<V> {
        match self.bounding {
            Bounding::Curve(curve, isometry) => {
                let origin = self.track.origin();
                let back = origin + turns_back(curve, (lo + hi) / 2. - origin);
                let own = ChordLeaf {
                    domain: (leaf.domain.0 - back, leaf.domain.1 - back),
                    ..*leaf
                };
                let part = curve.part(&isometry, &own, (lo - back, hi - back));
                ChordLeaf {
                    domain: (lo, hi),
                    ..part
                }
            }
            Bounding::Built(built) => ChordLeaf {
                domain: (lo, hi),
                ends: [self.track.at(lo), self.track.at(hi)],
                bounds: built.bounds(self.track, (lo, hi)),
            },
        }
    }

    /// The leaf halved at the middle of its range.
    pub fn halves(&self, leaf: &ChordLeaf<V>) -> [ChordLeaf<V>; 2] {
        let (lo, hi) = leaf.domain;
        let m = (lo + hi) / 2.;
        [self.part(leaf, (lo, m)), self.part(leaf, (m, hi))]
    }

    /// A bound on the length of the second derivative over `range`, where one is known rather
    /// than estimated.
    pub fn second_most(&self, (lo, hi): (f64, f64)) -> Option<f64> {
        match self.bounding {
            Bounding::Curve(curve, _) => {
                let origin = self.track.origin();
                let back = origin + turns_back(curve, (lo + hi) / 2. - origin);
                curve.second_most((lo - back, hi - back))
            }
            Bounding::Built(Built::Second(most)) => Some(most),
            Bounding::Built(Built::Estimated) => None,
        }
    }

    /// Whether the distance from `p` stops falling or rising at most once on `leaf`: where the
    /// tangent cone certifies strictly monotone distance, or where the squared distance is convex
    /// using a known second-derivative bound or (when all non-smooth breaks are known directly)
    /// [`estimated_second`].
    pub fn turns_at_most_once(&self, leaf: &ChordLeaf<V>, p: V) -> bool {
        let (lo, hi) = leaf.domain;
        let exact_breaks = match self.bounding {
            Bounding::Curve(curve, _) => curve.breaks_exact(),
            Bounding::Built(Built::Second(_)) => true,
            Bounding::Built(Built::Estimated) => true,
        };
        if exact_breaks
            && leaf.bounds.spread >= 0.
            && leaf.bounds.spread < core::f64::consts::FRAC_PI_2
            && let Some(h) = leaf.bounds.heading.try_normalize()
        {
            let mid = (leaf.ends[0] + leaf.ends[1]) * 0.5;
            let v0 = mid - p;
            let r = 0.5 * leaf.ends[0].distance(leaf.ends[1]) + leaf.bounds.sag;
            let margin = v0.length() * (2. * golf_spaces::real::sin(0.5 * leaf.bounds.spread)) + r;
            if v0.dot(h).abs() > margin {
                return true;
            }
        }
        let convex = |most: f64| {
            let slowest = self.track.along((lo + hi) / 2.).length() - (hi - lo) / 2. * most;
            let furthest =
                leaf.ends.iter().map(|e| e.distance(p)).fold(0., f64::max) + leaf.bounds.sag;
            slowest > 0. && slowest * slowest > furthest * most
        };
        if let Some(most) = self.second_most((lo, hi)) {
            return convex(most);
        }
        exact_breaks && convex(estimated_second(&|u| self.track.along(u), (lo, hi)))
    }
}

/// The period of `curve` where it is a closed NURBS: its span is one whole turn.
fn closed_period<V: Coords>(curve: &Curve<V>) -> Option<f64> {
    match curve {
        Curve::Nurbs(n) => n.period().filter(|&period| period > 0.),
        _ => None,
    }
}

/// Whether the leaves of `curve`, shifted by `origin`, cover `[lo, hi]`.
fn covers<V: Coords>(curve: &Curve<V>, (lo, hi): (f64, f64), origin: f64) -> bool {
    let dom_hi = origin + curve.span();
    built_over_ranges(curve)
        || closed_period(curve).is_some()
        || (dom_hi.is_finite() && crate::geometry::placed::domain_contains(origin, dom_hi, lo, hi))
}

/// Whether the curve is a line, circle, ellipse, sinusoid or spiral, whose hierarchy is built over
/// each range asked for, with proven bounds.
fn built_over_ranges<V: Coords>(curve: &Curve<V>) -> bool {
    matches!(
        curve,
        Curve::Line(_)
            | Curve::Circle(_)
            | Curve::Ellipse(_)
            | Curve::Sinusoid(_)
            | Curve::Spiral(_)
    )
}

/// The whole turns of `curve`, where it is a closed NURBS, that take `u` back into its span;
/// nothing otherwise.
fn turns_back<V: Coords>(curve: &Curve<V>, u: f64) -> f64 {
    closed_period(curve).map_or(0., |period| (u / period).floor() * period)
}

/// A track over a range of its parameter. Its leaves over the range are found the first time a
/// query needs them, and kept while it lives.
pub struct Ranged<'a, V: Coords, T: Track<V>> {
    pub(super) bounded: Bounded<'a, V, T>,
    /// From the lower end to the higher.
    pub(super) range: (f64, f64),
    index: OnceCell<Index<'a, V>>,
    /// The leaves in the track's frame, cut to the range, in order.
    placed: OnceCell<Vec<ChordLeaf<V>>>,
}

/// The leaves a track's leaves over a range are read from, and where they are among them.
struct Index<'a, V: Coords> {
    source: Source<'a, V>,
    /// From the leaves' frame to the track's.
    isometry: golf_spaces::Rigid<V::Isometry>,
    /// For each turn of the curve the range runs into, in order, the whole turns its parameter is
    /// ahead of the leaves', and the leaves that overlap the range in that turn.
    turns: Vec<(f64, Range<usize>)>,
}

/// Leaves, in order along a curve, and a BVH of their boxes.
enum Source<'a, V: Coords> {
    /// A curve's hierarchy over its span.
    Hierarchy(Cow<'a, CurveHierarchy<V>>),
    /// Leaves built for the range, whose BVH is made the first time a query needs it.
    Built {
        leaves: Vec<ChordLeaf<V>>,
        bvh: OnceCell<Bvh<V>>,
        /// Whether every leaf's bounds are proven rather than estimated.
        proven: bool,
    },
}

impl<V: Coords> Source<'_, V> {
    fn built((leaves, proven): (Vec<ChordLeaf<V>>, bool)) -> Self {
        Source::Built {
            leaves,
            bvh: OnceCell::new(),
            proven,
        }
    }

    fn proven(&self) -> bool {
        match self {
            Source::Hierarchy(hierarchy) => hierarchy.proven(),
            Source::Built { proven, .. } => *proven,
        }
    }

    fn leaves(&self) -> &[ChordLeaf<V>] {
        match self {
            Source::Hierarchy(hierarchy) => hierarchy.leaves(),
            Source::Built { leaves, .. } => leaves,
        }
    }

    /// One item for each leaf: its [`ChordLeaf::aabb`].
    fn bvh(&self) -> &Bvh<V> {
        match self {
            Source::Hierarchy(hierarchy) => hierarchy.bvh(),
            Source::Built { leaves, bvh, .. } => bvh
                .get_or_init(|| Bvh::new(&leaves.iter().map(ChordLeaf::aabb).collect::<Vec<_>>())),
        }
    }

    /// The leaves that overlap `range`, which built leaves cover exactly.
    fn overlapping(&self, range: (f64, f64)) -> Range<usize> {
        match self {
            Source::Hierarchy(hierarchy) => hierarchy.overlapping(range),
            Source::Built { leaves, .. } => 0..leaves.len(),
        }
    }
}

impl<'a, V: Coords, T: Track<V>> Ranged<'a, V, T> {
    /// The track over the range between the two parameters, in either order.
    pub fn new(track: &'a T, (lo, hi): (f64, f64)) -> Self {
        let range = (lo.min(hi), lo.max(hi));
        Self {
            bounded: Bounded::new(track, range),
            range,
            index: OnceCell::new(),
            placed: OnceCell::new(),
        }
    }

    fn index(&self) -> &Index<'a, V> {
        self.index.get_or_init(|| {
            let (bounded, range) = (&self.bounded, self.range);
            let (source, isometry, origin, period) = match bounded.bounding {
                Bounding::Curve(curve, isometry) => {
                    let origin = bounded.track.origin();
                    let local = (range.0 - origin, range.1 - origin);
                    match curve.leaves_over(local) {
                        Some(leaves) => (Source::built(leaves), isometry, origin, None),
                        None => (
                            Source::Hierarchy(curve.hierarchy()),
                            isometry,
                            origin,
                            closed_period(curve),
                        ),
                    }
                }
                Bounding::Built(built) => (
                    Source::built((
                        built_leaves(bounded.track, built, range),
                        matches!(built, Built::Second(_)),
                    )),
                    golf_spaces::Rigid::IDENTITY,
                    0.,
                    None,
                ),
            };
            let local = (range.0 - origin, range.1 - origin);
            let turns = match period {
                None => vec![(origin, source.overlapping(local))],
                Some(period) => {
                    let (lo, hi) = local;
                    let (first, last) = ((lo / period).floor(), (hi / period).floor());
                    (first as i64..=last as i64)
                        .map(|turn| turn as f64 * period)
                        .filter_map(|ahead| {
                            let within = (lo.max(ahead) - ahead, hi.min(ahead + period) - ahead);
                            let any = within.0 < within.1 || (lo == hi && within.0 <= within.1);
                            any.then(|| (origin + ahead, source.overlapping(within)))
                        })
                        .collect()
                }
            };
            Index {
                source,
                isometry,
                turns,
            }
        })
    }

    /// The whole track this range is of.
    pub fn track(&self) -> &'a T {
        self.bounded.track
    }

    /// Whether every leaf's bounds are proven rather than estimated.
    pub fn proven(&self) -> bool {
        self.index().source.proven()
    }

    /// Whether [`Self::leaves`] is non-empty and covers the full range without gaps.
    pub fn covers_range(&self) -> bool {
        leaves_cover_range(self.leaves(), self.range)
    }

    /// [`Self::leaves`] when every leaf's bounds are proven and they cover the full range.
    pub fn proven_leaves(&self) -> Option<&[ChordLeaf<V>]> {
        (self.proven() && self.covers_range()).then(|| self.leaves())
    }

    /// Leaf `k` of the hierarchy, `ahead` further along the parameter, in the track's frame and
    /// cut to the range.
    fn leaf(&self, k: usize, ahead: f64) -> ChordLeaf<V> {
        let index = self.index();
        let own = index.source.leaves()[k];
        let leaf = ChordLeaf {
            domain: (own.domain.0 + ahead, own.domain.1 + ahead),
            ends: own.ends.map(|e| index.isometry.transform_point(e)),
            bounds: ChordBounds {
                heading: index.isometry.transform_vector(own.bounds.heading),
                ..own.bounds
            },
        };
        let (lo, hi) = self.range;
        match leaf.domain.0 < lo || leaf.domain.1 > hi {
            true => self
                .bounded
                .part(&leaf, (leaf.domain.0.max(lo), leaf.domain.1.min(hi))),
            false => leaf,
        }
    }

    /// Calls `visit` with each leaf the hierarchy's item `k` stands for over the range.
    fn each_of(&self, k: usize, mut visit: impl FnMut(ChordLeaf<V>)) {
        self.index()
            .turns
            .iter()
            .filter(|(_, leaves)| leaves.contains(&k))
            .for_each(|(ahead, _)| visit(self.leaf(k, *ahead)));
    }

    /// The leaves, in order along the range.
    pub fn leaves(&self) -> &[ChordLeaf<V>] {
        self.placed.get_or_init(|| {
            self.index()
                .turns
                .iter()
                .flat_map(|(ahead, leaves)| leaves.clone().map(|k| self.leaf(k, *ahead)))
                .collect()
        })
    }

    /// The leaves whose hierarchy's boxes come within `reach` of `p`.
    pub(super) fn near(&self, p: V, reach: f64) -> Vec<ChordLeaf<V>> {
        let index = self.index();
        let q = index.isometry.inverse_transform_point(p);
        let mut found = Vec::new();
        index.source.bvh().visit(
            |aabb| aabb.distance_squared(&q) < reach * reach,
            |k| self.each_of(k, |leaf| found.push(leaf)),
        );
        found
    }

    /// Whether the curve may come within `distance` of `p`: for a line or conic, whether its
    /// nearest point over the range does, to rounding; otherwise whether the box of some leaf, in
    /// the hierarchy's frame, does.
    pub fn comes_within(&self, p: V, distance: f64) -> bool {
        let (lo, hi) = self.range;
        let track = self.track();
        if let Some(candidates) = super::analytic::nearest_candidates(track, lo, hi, p) {
            let nearest = candidates
                .into_iter()
                .map(|u| track.at(u).distance(p))
                .fold(track.at(lo).distance(p), f64::min);
            return nearest <= distance + NEAR_ROUNDING * p.length().max(1.);
        }
        let index = self.index();
        let q = index.isometry.inverse_transform_point(p);
        index
            .source
            .bvh()
            .find(
                |b| b.gap(&q) <= distance,
                |k| {
                    let mut within = false;
                    self.each_of(k, |leaf| {
                        within = within || self.own_aabb(&leaf, 0.).gap(&q) <= distance;
                    });
                    within
                },
            )
            .is_some()
    }

    /// The box of `leaf`, in the track's frame, in the hierarchy's frame and grown by `by`.
    fn own_aabb(&self, leaf: &ChordLeaf<V>, by: f64) -> Aabb<V> {
        let isometry = self.index().isometry;
        let ends = leaf.ends.map(|e| isometry.inverse_transform_point(e));
        Aabb::around(ends.into_iter()).grown(leaf.bounds.sag + by)
    }

    /// Calls `visit` with each leaf whose hierarchy's box overlaps the box of one of `others`, in
    /// the track's frame, grown by `by`, and the index of that one, in order of `others`.
    pub(super) fn pairs(
        &self,
        others: &[ChordLeaf<V>],
        by: f64,
        mut visit: impl FnMut(ChordLeaf<V>, usize),
    ) {
        let boxes = others
            .iter()
            .map(|o| self.own_aabb(o, by))
            .collect::<Vec<_>>();
        self.index()
            .source
            .bvh()
            .pairs(&boxes, |j, k| self.each_of(k, |leaf| visit(leaf, j)));
    }

    /// The box round every leaf, in the track's frame, or `None` where there are none.
    pub fn aabb(&self) -> Option<Aabb<V>> {
        self.leaves()
            .iter()
            .map(ChordLeaf::aabb)
            .reduce(|a, b| a.union(&b))
    }

    /// The diagonal of the box round every leaf, or nothing where there are none.
    pub(super) fn size(&self) -> f64 {
        self.aabb().map_or(0., |b| b.max.distance(b.min))
    }
}

/// Whether `leaves` is non-empty and covers `(lo, hi)` end-to-end without gaps past parameter
/// rounding.
pub fn leaves_cover_range<V: Coords>(leaves: &[ChordLeaf<V>], (from, to): (f64, f64)) -> bool {
    let (lo, hi) = (from.min(to), from.max(to));
    let (Some(first), Some(last)) = (leaves.first(), leaves.last()) else {
        return false;
    };
    let slack = rounding::of(rounding::range_size(lo, hi));
    (first.domain.0 - lo).abs() <= slack
        && (last.domain.1 - hi).abs() <= slack
        && leaves
            .windows(2)
            .all(|w| (w[1].domain.0 - w[0].domain.1).abs() <= slack)
}

/// Halves `(a, b)` into proven leaves covering `(a, mid)` and `(mid, b)` in order; `None` if the
/// interval cannot be bisected or either half lacks proven full coverage.
pub fn proven_children<V: Coords, T: Track<V>>(
    track: &T,
    (a, b): (f64, f64),
) -> Option<Vec<ChordLeaf<V>>> {
    let mid = 0.5 * (a + b);
    if !(mid > a && mid < b) {
        return None;
    }
    let left = Ranged::new(track, (a, mid));
    let right = Ranged::new(track, (mid, b));
    let l_leaves = left.proven_leaves()?;
    let r_leaves = right.proven_leaves()?;
    let mut out = Vec::with_capacity(l_leaves.len() + r_leaves.len());
    out.extend_from_slice(l_leaves);
    out.extend_from_slice(r_leaves);
    Some(out)
}

/// The leaves of `track` over `lo` to `hi`, bounded as `built` says: between its breaks, a
/// sinusoid also in eighths of a turn, each halved until its bounds meet the limits of its kind.
fn built_leaves<V: Coords>(
    track: &impl Track<V>,
    built: Built,
    (lo, hi): (f64, f64),
) -> Vec<ChordLeaf<V>> {
    let limits = match built {
        Built::Estimated => ESTIMATED_LIMITS,
        Built::Second(_) => WAVE_LIMITS,
    };
    let omega = track.sinusoid().map_or(0., |(s, _)| s.omega());
    halved(
        &first_ranges((lo, hi), track.breaks(lo, hi), omega),
        &|u| track.at(u),
        &|range, _| built.bounds(track, range),
        |leaf| leaf.meets(&limits),
    )
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Vector1;
    use golf_spaces::Vector2;

    use crate::geometry::Coordinates;
    use crate::geometry::Curve;
    use crate::geometry::Map;
    use crate::geometry::meet::nearest;
    use crate::geometry::meet::placed;

    #[test]
    fn narrow_dip_inside_estimated_coordinates_curve_is_found_by_nearest() {
        // Coordinates curve x = u on [0, 10], y = 2 everywhere except a symmetric narrow bump
        // dipping toward y = 0.2 centered at u = 5.0.
        const DIP_U: f64 = 5.0;
        const DIP_Y: f64 = 0.2;
        const TOL: f64 = 1e-6;
        let xs = crate::nurbs::NurbsCurve::new(
            crate::nurbs::KnotVector::new(vec![0., 0., 10., 10.], 1, false).expect("x knots"),
            vec![Vector1::new(0.), Vector1::new(10.)],
            None,
        )
        .expect("x nurbs");
        let ys = crate::nurbs::NurbsCurve::new(
            crate::nurbs::KnotVector::new(
                vec![0., 0., 0., 0., 4.9, 5.0, 5.1, 10., 10., 10., 10.],
                3,
                false,
            )
            .expect("y knots"),
            vec![
                Vector1::new(2.),
                Vector1::new(2.),
                Vector1::new(2.),
                Vector1::new(DIP_Y),
                Vector1::new(2.),
                Vector1::new(2.),
                Vector1::new(2.),
            ],
            None,
        )
        .expect("y nurbs");
        let curve = Curve::<Vector2>::Coordinates(
            Coordinates::new(vec![
                Map::nurbs(xs).expect("mx"),
                Map::nurbs(ys).expect("my"),
            ])
            .expect("coords"),
        );
        let query = Point2::new(DIP_U, 0.);
        let found = nearest(
            &placed(&curve, golf_spaces::Rigid::IDENTITY),
            (0., 10.),
            query,
        );
        let at_dip = curve.point(crate::geometry::Umm(DIP_U)).distance(query);
        assert!(
            (found.distance - at_dip).abs() <= TOL,
            "expected dip distance {at_dip}, got {found:?}"
        );
        assert!((found.u - DIP_U).abs() <= TOL, "got {found:?}");
    }
}
