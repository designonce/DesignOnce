/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A curve cut into leaves: parts close enough to straight to stand for by their chords, each with
//! bounds on how far it is from its chord and which way its tangents point, and a BVH of the boxes
//! those bounds give.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use std::ops::Range;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_spaces::Coords;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_spaces::segment_distance;
use itertools::Itertools;

use crate::nurbs::Homogeneous;
use crate::nurbs::NurbsCurve;

/// How flat a leaf must be: its tangents within `turn` of its heading, and the curve within `sag`
/// times its chord's length of its chord.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeafLimits {
    /// The largest angle, in radians, a leaf's tangents may turn from its heading.
    pub turn: f64,
    /// The furthest the curve may be from a leaf's chord, as a share of the chord's length.
    pub sag: f64,
}

impl LeafLimits {
    /// Whether `bounds`, over the chord between `ends`, meet the limits, or the leaf's chord and
    /// sag are within the rounding of its ends, so that it stays at one point.
    #[inline]
    pub fn met_by<V: Coords>(&self, bounds: &ChordBounds<V>, ends: [V; 2]) -> bool {
        let chord = ends[0].distance(ends[1]);
        let at_one_point = rounding::of(rounding::size_of(ends));
        (chord <= at_one_point && bounds.sag <= at_one_point)
            || (bounds.sag <= self.sag * chord && bounds.spread <= self.turn)
    }
}

/// The limits a NURBS's own leaves are cut to.
pub const NURBS_LIMITS: LeafLimits = LeafLimits {
    turn: 0.35,
    sag: 0.1,
};

/// How far a NURBS leaf's point halfway through its domain may be from its chord's middle, as a
/// fraction of the chord's length, for its first [`EVEN_DEPTH`] halvings.
const CURVE_EVENNESS: f64 = 0.1;
/// The halvings of a Bézier piece within which its leaves must also run evenly.
const EVEN_DEPTH: usize = 8;
/// The most times a Bézier piece is halved into leaves.
const CHORD_DEPTH: usize = 24;
/// The most leaves of one Bézier piece of a curve. A piece of a valid curve needs far fewer; one
/// with a control point far beyond the others, as in a damaged file, would take every halving.
const MAX_SEGMENT_LEAVES: usize = 4096;

/// The middle of the range from `lo` to `hi`, which does not overflow for finite ends.
#[inline]
pub fn middle((lo, hi): (f64, f64)) -> f64 {
    lo / 2. + hi / 2.
}

/// Whether `lo` to `hi` is too narrow to halve: no number lies between its ends, so that its
/// [`middle`] is one of them.
#[inline]
pub(crate) fn too_narrow((lo, hi): (f64, f64)) -> bool {
    let middle = middle((lo, hi));
    !(lo < middle && middle < hi)
}

/// Bounds on a curve over the chord between two of its points.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChordBounds<V: Coords> {
    /// The furthest any point of the curve over the chord is from it.
    pub sag: f64,
    /// A unit direction every tangent over the chord is within `spread` of; a spread of `PI` says
    /// nothing.
    pub heading: V,
    /// The largest angle, in radians, between `heading` and any tangent over the chord.
    pub spread: f64,
}

/// A part of a curve close enough to straight to stand for by its chord.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChordLeaf<V: Coords> {
    /// The curve's parameters over the leaf, from start to end.
    pub domain: (f64, f64),
    /// The curve's points at the ends of the domain.
    pub ends: [V; 2],
    /// How far the curve over the leaf is from its chord, and which way it heads.
    pub bounds: ChordBounds<V>,
}

impl<V: Coords> ChordLeaf<V> {
    /// The box of the chord grown by the sag, which holds the leaf.
    #[inline]
    pub fn aabb(&self) -> Aabb<V> {
        Aabb::around(self.ends.into_iter()).grown(self.bounds.sag)
    }

    /// The length of the leaf's chord.
    #[inline]
    pub fn chord(&self) -> f64 {
        self.ends[0].distance(self.ends[1])
    }

    /// Whether the leaf is flat enough for `limits`, as [`LeafLimits::met_by`] decides.
    #[inline]
    pub fn meets(&self, limits: &LeafLimits) -> bool {
        limits.met_by(&self.bounds, self.ends)
    }
}

/// A curve cut into leaves in order along it, and a BVH of their boxes, in the curve's own frame.
#[derive(Clone, Debug)]
pub struct CurveHierarchy<V: Coords> {
    /// In order along the curve, each starting where the one before ends.
    leaves: Vec<ChordLeaf<V>>,
    /// One item for each leaf: its [`ChordLeaf::aabb`].
    bvh: Bvh<V>,
    /// Whether every leaf's bounds are proven rather than estimated.
    proven: bool,
}

impl<V: Coords> CurveHierarchy<V> {
    /// The hierarchy of `leaves`, which are in order along the curve.
    pub fn new(mut leaves: Vec<ChordLeaf<V>>, proven: bool) -> Self {
        leaves.shrink_to_fit();
        let boxes = leaves.iter().map(ChordLeaf::aabb).collect::<Vec<_>>();
        Self {
            bvh: Bvh::new(&boxes),
            leaves,
            proven,
        }
    }

    /// The leaves, in order along the curve, each starting where the one before ends.
    #[inline]
    pub fn leaves(&self) -> &[ChordLeaf<V>] {
        &self.leaves
    }

    /// A BVH with one item for each leaf, by its index in [`leaves`](Self::leaves): its
    /// [`ChordLeaf::aabb`].
    #[inline]
    pub fn bvh(&self) -> &Bvh<V> {
        &self.bvh
    }

    /// Whether every leaf's bounds are proven, rather than estimated from samples.
    #[inline]
    pub fn proven(&self) -> bool {
        self.proven
    }

    /// The leaves whose domains overlap `lo` to `hi`, in order: none for a range with width that
    /// overlaps none, and for a range of no width, the one holding it, or the nearest end leaf.
    pub fn overlapping(&self, (lo, hi): (f64, f64)) -> Range<usize> {
        let count = self.leaves.len();
        let first = self.leaves.partition_point(|leaf| leaf.domain.1 <= lo);
        let last = self.leaves.partition_point(|leaf| leaf.domain.0 < hi);
        match (first < last, lo < hi) {
            (true, _) => first..last,
            (false, true) => first..first,
            (false, false) => {
                let k = first.min(count.saturating_sub(1));
                k..(k + 1).min(count)
            }
        }
    }
}

impl<V: Coords> NurbsCurve<V> {
    /// The curve's leaves, in order along its domain, with bounds proven from the control points.
    /// Each Bézier piece is halved until it meets `limits` and, for its first eight halvings, its
    /// point halfway through its domain is within a tenth of its chord's length of the chord's
    /// middle. A piece of no length is one leaf. A Bézier piece gives at most 4096 leaves.
    pub fn chord_leaves(&self, limits: &LeafLimits) -> Vec<ChordLeaf<V>> {
        let mut leaves = Vec::new();
        for segment in self.bezier_segments() {
            let first = leaves.len();
            let mut pieces = vec![(segment.domain, segment.points, 0)];
            while let Some((domain, points, depth)) = pieces.pop() {
                let (ends, bounds) = bezier_bounds(&points);
                let (left, right) = bezier_split(&points, 0.5);
                let chord = ends[0].distance(ends[1]);
                let uneven = left[left.len() - 1]
                    .point()
                    .distance(ends[0].midpoint(ends[1]));
                let even = depth >= EVEN_DEPTH || uneven <= CURVE_EVENNESS * chord;
                let settled = limits.met_by(&bounds, ends) && even;
                let narrow = depth >= EVEN_DEPTH && too_narrow(domain);
                let full = leaves.len() - first + pieces.len() + 1 >= MAX_SEGMENT_LEAVES;
                if settled || narrow || full || depth == CHORD_DEPTH {
                    leaves.push(ChordLeaf {
                        domain,
                        ends,
                        bounds,
                    });
                    continue;
                }
                let (lo, hi) = domain;
                let middle = middle(domain);
                pieces.push(((middle, hi), right, depth + 1));
                pieces.push(((lo, middle), left, depth + 1));
            }
        }
        leaves
    }
}

/// The unit vector along `direction`; `None` where its squared length is zero, subnormal or not
/// finite.
pub(in crate::nurbs) fn cone_unit<V: Coords>(direction: V) -> Option<V> {
    direction
        .try_normalize()
        .filter(|_| direction.length_squared().is_normal())
}

/// The chord of the Bézier piece whose control points, all of positive weight, are `points`, and
/// the piece's bounds about it, proven from the control points: the furthest control point from
/// the chord, and the directions between any two control points.
fn bezier_bounds<V: Coords>(points: &[Homogeneous<V>]) -> ([V; 2], ChordBounds<V>) {
    let at = points.iter().map(Homogeneous::point).collect::<Vec<_>>();
    let ends = [at[0], at[at.len() - 1]];
    let sag = at
        .iter()
        .map(|&p| segment_distance(&ends, p))
        .fold(0., f64::max);
    let Some(directions) = at
        .iter()
        .array_combinations()
        .map(|[a, b]| *b - *a)
        .filter(|d| *d != V::ZERO)
        .map(cone_unit)
        .collect::<Option<Vec<_>>>()
    else {
        return (
            ends,
            ChordBounds {
                sag,
                heading: V::ZERO,
                spread: PI,
            },
        );
    };
    let sum = directions.iter().fold(V::ZERO, |sum, &d| sum + d);
    let (heading, spread) = match cone_unit(sum) {
        Some(heading) => {
            let spread = directions
                .iter()
                .map(|d| real::acos(d.dot(heading).clamp(-1., 1.)))
                .fold(0., f64::max);
            (heading, spread)
        }
        None => (V::ZERO, PI),
    };
    let spread = match spread < FRAC_PI_2 {
        true => spread,
        false => PI,
    };
    (
        ends,
        ChordBounds {
            sag,
            heading,
            spread,
        },
    )
}

/// The Bézier control points of the piece whose control points are `points` split at `t` of the
/// way along its domain: before and after.
pub fn bezier_split<V: Coords>(
    points: &[Homogeneous<V>],
    t: f64,
) -> (Vec<Homogeneous<V>>, Vec<Homogeneous<V>>) {
    let n = points.len();
    let mut b = points.to_vec();
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);
    left.push(b[0]);
    right.push(b[n - 1]);
    for k in 1..n {
        for i in 0..n - k {
            b[i] = b[i] * (1. - t) + b[i + 1] * t;
        }
        left.push(b[0]);
        right.push(b[n - 1 - k]);
    }
    right.reverse();
    (left, right)
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;

    use super::*;
    use crate::nurbs::KnotVector;

    /// How far past its sag a point of the piece may be, and past its spread a tangent, by
    /// rounding.
    const BOUND_ROUNDING: f64 = 1e-12;

    #[test]
    fn a_nonzero_edge_too_short_to_normalize_prevents_a_tangent_bound() {
        let spread = |height| {
            let points =
                [Point2::ZERO, Point2::new(0., height), Point2::X].map(|p| Homogeneous::new(p, 1.));
            bezier_bounds(&points).1.spread
        };
        assert_eq!(spread(0.), 0.);
        assert_eq!(spread(1e-200), PI);
        assert_eq!(spread(2e-162), PI);
    }

    #[test]
    fn a_rational_piece_with_sharply_skewed_weights_keeps_within_its_bounds_unhalved() {
        // A rational cubic whose middle weights differ by a factor of 800.
        let points = [(0., 0.), (1., 0.3), (2., -0.2), (3., 0.1)].map(|(x, y)| Point2::new(x, y));
        let weights = [1., 40., 0.05, 2.];
        let curve = NurbsCurve::new(
            KnotVector::bezier(3).expect("a cubic's knots"),
            points.to_vec(),
            Some(weights.to_vec()),
        )
        .expect("four points for a cubic");
        let net = points
            .iter()
            .zip(weights)
            .map(|(&p, w)| Homogeneous::new(p, w))
            .collect::<Vec<_>>();
        let (ends, bounds) = bezier_bounds(&net);
        // The control points all run one way along x, so the spread bounds the tangents.
        assert!(bounds.spread < FRAC_PI_2, "{bounds:?}");
        for k in 0..=1000 {
            let t = f64::from(k) / 1000.;
            let off = segment_distance(&ends, curve.point(t));
            assert!(
                off <= bounds.sag + BOUND_ROUNDING,
                "{t}: {off} past {bounds:?}"
            );
            if k > 0 && k < 1000 {
                let angle = curve.derivatives::<2>(t)[1].angle(bounds.heading);
                assert!(
                    angle <= bounds.spread + BOUND_ROUNDING,
                    "{t}: {angle} past {bounds:?}"
                );
            }
        }
    }

    /// A control point so far out that halving cannot bring the curve within its limits.
    #[test]
    fn a_piece_that_cannot_meet_its_limits_stops_at_the_most_leaves() {
        let points = [(0., 0.), (1., 1e305), (2., 0.), (3., 0.)].map(|(x, y)| Point2::new(x, y));
        let curve = NurbsCurve::new(
            KnotVector::bezier(3).expect("a cubic's knots"),
            points.to_vec(),
            None,
        )
        .expect("four points for a cubic");
        let leaves = curve.chord_leaves(&crate::nurbs::NURBS_LIMITS);
        assert_eq!(leaves.len(), MAX_SEGMENT_LEAVES);
    }

    #[test]
    fn a_range_is_too_narrow_to_halve_only_where_its_middle_is_not_between_its_ends() {
        // Far from zero, a range narrower than its ends' rounding of 1e-6 is still halved while
        // a number lies between its ends.
        assert!(!too_narrow((1e6, 1e6 + 1e-7)));
        let next = |t: f64| f64::from_bits(t.to_bits() + 1);
        assert!(!too_narrow((1e6, next(next(1e6)))));
        assert!(too_narrow((1e6, next(1e6))));
        assert!(!too_narrow((0., 1e-14)));
        assert!(too_narrow((1., 1.)));
        assert!(!too_narrow((f64::MAX / 2., f64::MAX)));
        assert_eq!(middle((f64::MAX / 2., f64::MAX)), 0.75 * f64::MAX);
    }
}
