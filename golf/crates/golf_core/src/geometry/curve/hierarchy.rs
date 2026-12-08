/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Each curve cut into leaves by one rule: a leaf is flat enough when its bounds meet a pair of
//! limits ([`LeafLimits`]), its tangents within a turn of its heading and the curve within a share
//! of its chord's length of its chord. Each kind of curve has its own pair, and the cutting takes
//! any pair as an argument. The leaves and the hierarchy they make are in the curve's own frame.
//!
//! The bounds are exact for lines, circle arcs, ellipse arcs and polylines; proven for sinusoids,
//! from the most their second derivative can be, and for a NURBS, from its control points while it
//! is cut and from its spans' bounds on the second derivative for a part of a leaf. For any other
//! curve they are estimated from samples of the tangent.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::FRAC_PI_4;
use core::f64::consts::PI;
use std::borrow::Cow;
use std::sync::Arc;
use std::sync::OnceLock;

use golf_spaces::Coords;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_spaces::segment_distance;
use itertools::Itertools;

use crate::geometry::Circle;
use crate::geometry::Curve;
use crate::geometry::Ellipse;
use crate::geometry::NurbsCurve;
use crate::geometry::Polyline;
use crate::geometry::Sinusoid;
use crate::geometry::Spiral;
use crate::geometry::Umm;
pub use crate::nurbs::ChordBounds;
pub use crate::nurbs::ChordLeaf;
pub use crate::nurbs::CurveHierarchy;
pub use crate::nurbs::LeafLimits;
pub use crate::nurbs::NURBS_LIMITS;
use crate::nurbs::middle;
use crate::nurbs::too_narrow;

/// Limits for a circle, on its exact bounds. The turn is `sin(0.35) / 2`.
pub const CIRCLE_LIMITS: LeafLimits = LeafLimits {
    turn: 0.171_448_903_727_725_67,
    sag: 0.1,
};
/// Limits for a line, and for a sinusoid of constant speed, whose bounds come from the most its
/// second derivative can be. The turn is `asin(sin(0.35) / 2)`.
pub const HELIX_LIMITS: LeafLimits = LeafLimits {
    turn: 0.172_300_161_574_991_3,
    sag: 0.05,
};
/// Limits for an ellipse, and for a sinusoid whose speed changes, met by the bounds that
/// `ω² (|a| + |b|)`, a bound on its second derivative, gives about the tangent at a leaf's middle.
/// Each leaf keeps the curve's own bounds, which meet the limits too.
pub const WAVE_LIMITS: LeafLimits = LeafLimits {
    turn: 0.35,
    sag: 0.1,
};
/// Limits for a curve whose bounds are estimated from samples.
pub const ESTIMATED_LIMITS: LeafLimits = LeafLimits {
    turn: 0.35,
    sag: 0.1,
};

/// The most a line's, conic's or sinusoid's first parts turn, before they are cut finer.
const FIRST_TURN: f64 = FRAC_PI_4;
/// The most halvings of a piece while cutting.
const BUILD_DEPTH: usize = 16;
/// Samples of the tangent in a piece whose second derivative is estimated.
const ESTIMATE_SAMPLES: usize = 6;
/// How many times the largest change of the tangent between samples an estimated second
/// derivative is taken as.
const ESTIMATE_MARGIN: f64 = 2.;

impl<V: Coords> Curve<V> {
    /// The curve's hierarchy over its span, cut to its kind's limits: kept on a NURBS, a mapped
    /// curve, a curve of separate coordinates and a polyline, and shared by their clones; built for
    /// this call for other curves.
    pub fn hierarchy(&self) -> Cow<'_, CurveHierarchy<V>> {
        match self {
            Curve::Nurbs(c) => Cow::Borrowed(c.hierarchy()),
            Curve::Mapped(c) => Cow::Borrowed(c.hierarchy()),
            Curve::Coordinates(c) => Cow::Borrowed(c.hierarchy()),
            Curve::Polyline(c) => Cow::Borrowed(c.hierarchy()),
            Curve::Line(_)
            | Curve::Circle(_)
            | Curve::Ellipse(_)
            | Curve::Sinusoid(_)
            | Curve::Spiral(_) => Cow::Owned(self.built((0., self.span()), &self.leaf_limits())),
        }
    }

    /// The limits on the leaves of this curve's hierarchy, chosen by its kind: for example
    /// [`CIRCLE_LIMITS`] for a circle and [`ESTIMATED_LIMITS`] for kinds whose bounds come from
    /// samples.
    pub fn leaf_limits(&self) -> LeafLimits {
        match self {
            Curve::Nurbs(_) => NURBS_LIMITS,
            Curve::Circle(_) => CIRCLE_LIMITS,
            Curve::Line(_) => HELIX_LIMITS,
            Curve::Sinusoid(s) if s.constant_speed().is_some() => HELIX_LIMITS,
            Curve::Ellipse(_) | Curve::Sinusoid(_) | Curve::Spiral(_) => WAVE_LIMITS,
            Curve::Polyline(_) | Curve::Mapped(_) | Curve::Coordinates(_) => ESTIMATED_LIMITS,
        }
    }

    /// The curve's leaves over `range`, in order along it, cut to `limits`. A line, circle, ellipse
    /// or sinusoid is cut over `range`, which may run past its span. Other kinds are cut over their
    /// span: a leaf `range` cuts is a part ([`Self::part`]), and a range with width that overlaps
    /// no leaf has none.
    pub fn chord_leaves(&self, range: (f64, f64), limits: &LeafLimits) -> Vec<ChordLeaf<V>> {
        let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
        let whole = match self {
            Curve::Line(_)
            | Curve::Circle(_)
            | Curve::Ellipse(_)
            | Curve::Sinusoid(_)
            | Curve::Spiral(_) => {
                return self.built_leaves((lo, hi), limits).0;
            }
            Curve::Nurbs(c) if *limits == NURBS_LIMITS => Cow::Borrowed(c.hierarchy()),
            Curve::Mapped(c) if *limits == ESTIMATED_LIMITS => Cow::Borrowed(c.hierarchy()),
            Curve::Coordinates(c) if *limits == ESTIMATED_LIMITS => Cow::Borrowed(c.hierarchy()),
            Curve::Polyline(c) => Cow::Borrowed(c.hierarchy()),
            Curve::Nurbs(_) | Curve::Mapped(_) | Curve::Coordinates(_) => {
                Cow::Owned(self.built((0., self.span()), limits))
            }
        };
        whole.leaves()[whole.overlapping((lo, hi))]
            .iter()
            .map(|leaf| match leaf.domain.0 < lo || leaf.domain.1 > hi {
                true => {
                    let range = (leaf.domain.0.max(lo), leaf.domain.1.min(hi));
                    self.part(&golf_spaces::Rigid::IDENTITY, leaf, range)
                }
                false => *leaf,
            })
            .collect()
    }

    /// The hierarchy over `range` cut to `limits`.
    fn built(&self, range: (f64, f64), limits: &LeafLimits) -> CurveHierarchy<V> {
        let (leaves, proven) = self.built_leaves(range, limits);
        CurveHierarchy::new(leaves, proven)
    }

    /// The leaves over `range` cut to `limits`, in order, and whether their bounds are proven.
    fn built_leaves(&self, range: (f64, f64), limits: &LeafLimits) -> (Vec<ChordLeaf<V>>, bool) {
        let at = |u: f64| self.point(Umm(u));
        match self.bounded() {
            Bounds::Nurbs(c) => (c.nurbs().chord_leaves(limits), true),
            Bounds::Polyline(c) => (polyline_leaves(c), true),
            Bounds::Wave(wave) => {
                let bounds = |range: (f64, f64), ends: [V; 2]| wave.bounds(range, ends);
                let omega = match wave {
                    Wave::Spiral(s) => s.omega(),
                    _ => self.sinusoid().map_or(0., |s| s.omega()),
                };
                let ranges = first_ranges(range, [], omega);
                let leaves = match wave.steady() {
                    true => evenly_halved(&ranges, &at, &bounds, limits),
                    false => {
                        let by_sum = self.sinusoid().map_or(0., |s| s.second_most_by_sum());
                        halved(&ranges, &at, &bounds, |leaf| {
                            let (a, b) = leaf.domain;
                            let middle = self.tangent(Umm((a + b) / 2.));
                            let most = match wave {
                                Wave::Spiral(s) => s.second_most(leaf.domain),
                                _ => by_sum,
                            };
                            limits.met_by(&second_bounds(middle, b - a, most), leaf.ends)
                        })
                    }
                };
                (leaves, true)
            }
            Bounds::Estimated => {
                let breaks = self.interior_breaks(range.0, range.1);
                (
                    estimated_leaves(at, |u| self.tangent(Umm(u)), range, &breaks, limits),
                    false,
                )
            }
        }
    }

    /// The leaves over `range`, cut for it to the curve's own limits, with whether their bounds
    /// are proven, where they are not read from the curve's own hierarchy: for a line, circle,
    /// ellipse or sinusoid, over a range that may run past its span, and for a curve whose bounds
    /// are estimated, over a range short of its span, which is sampled over the range itself.
    /// `None` otherwise.
    pub(in crate::geometry) fn leaves_over(
        &self,
        range: (f64, f64),
    ) -> Option<(Vec<ChordLeaf<V>>, bool)> {
        match self.bounded() {
            Bounds::Wave(_) => Some(self.built_leaves(range, &self.leaf_limits())),
            Bounds::Estimated if range.0 > 0. || range.1 < self.span() => {
                Some(self.built_leaves(range, &self.leaf_limits()))
            }
            Bounds::Nurbs(_) | Bounds::Polyline(_) | Bounds::Estimated => None,
        }
    }

    /// A bound on the length of the second derivative over `range`, inside the span, where one is
    /// known rather than estimated.
    pub(in crate::geometry) fn second_most(&self, (lo, hi): (f64, f64)) -> Option<f64> {
        match self.bounded() {
            Bounds::Wave(wave) => Some(wave.second_most((lo, hi))),
            Bounds::Polyline(_) => Some(0.),
            Bounds::Nurbs(c) => Some(span_most(c, (lo + hi) / 2.)),
            Bounds::Estimated => match self {
                Curve::Coordinates(c) => c.second_most((lo, hi)),
                _ => None,
            },
        }
    }

    /// Whether every non-smooth break of `self` is reported directly without numerical map
    /// inversion.
    pub(in crate::geometry) fn breaks_exact(&self) -> bool {
        match self {
            Curve::Mapped(m) => matches!(
                m.shape(),
                Curve::Line(_) | Curve::Circle(_) | Curve::Ellipse(_) | Curve::Sinusoid(_)
            ),
            _ => true,
        }
    }

    /// Parameters in `(lo, hi)` where the curve may not be smooth, repeating periodic NURBS
    /// breakpoints across every lap intersecting `(lo, hi)`.
    pub(in crate::geometry) fn interior_breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        let within = |t: &f64| *t > lo && *t < hi;
        match self {
            Curve::Nurbs(n) => {
                let knots = n.nurbs().knots();
                let (dom_lo, dom_hi) = knots.domain();
                let period = dom_hi - dom_lo;
                if knots.is_closed() && period.is_finite() && period > 0. {
                    let first_turn = ((lo - dom_lo) / period).floor();
                    let last_turn = ((hi - dom_lo) / period).floor();
                    if !first_turn.is_finite() || !last_turn.is_finite() {
                        return Vec::new();
                    }
                    let base: Vec<f64> = knots
                        .breakpoints()
                        .filter(|&t| t >= dom_lo && t < dom_hi)
                        .collect();
                    let mut out = Vec::new();
                    for turn in first_turn as i64..=last_turn as i64 {
                        let shift = turn as f64 * period;
                        out.extend(base.iter().map(|&t| t + shift).filter(within));
                    }
                    out
                } else {
                    knots
                        .breakpoints()
                        .filter(|t| within(t) && *t > dom_lo && *t < dom_hi)
                        .collect()
                }
            }
            Curve::Polyline(p) => {
                let corners = p.corners();
                let interior = if corners.len() > 2 {
                    &corners[1..corners.len() - 1]
                } else {
                    &[]
                };
                interior.iter().copied().filter(within).collect()
            }
            Curve::Mapped(m) => m.interior_breaks(lo, hi),
            Curve::Coordinates(c) => c.interior_breaks(lo, hi),
            Curve::Line(_)
            | Curve::Circle(_)
            | Curve::Ellipse(_)
            | Curve::Sinusoid(_)
            | Curve::Spiral(_) => Vec::new(),
        }
    }

    /// How the bounds of the curve's leaves are found.
    fn bounded(&self) -> Bounds<'_, V> {
        match self {
            Curve::Line(_) => Bounds::Wave(Wave::Line(self.tangent(Umm(0.)))),
            Curve::Circle(c) => Bounds::Wave(Wave::Circle(c)),
            Curve::Ellipse(c) => Bounds::Wave(Wave::Ellipse(c)),
            Curve::Sinusoid(s) => Bounds::Wave(Wave::Sinusoid(s)),
            Curve::Spiral(s) => Bounds::Wave(Wave::Spiral(s)),
            Curve::Nurbs(c) => Bounds::Nurbs(c),
            Curve::Polyline(c) => Bounds::Polyline(c),
            Curve::Mapped(_) | Curve::Coordinates(_) => Bounds::Estimated,
        }
    }

    /// The part over `range`, which is inside the leaf's, of `leaf`: a leaf of the curve or a part
    /// of one, both placed by `isometry`. Its ends are the curve's points at the range's ends,
    /// placed.
    pub fn part(
        &self,
        isometry: &golf_spaces::Rigid<V::Isometry>,
        leaf: &ChordLeaf<V>,
        (lo, hi): (f64, f64),
    ) -> ChordLeaf<V> {
        let ends = [lo, hi].map(|u| self.point(Umm(u)));
        let placed = |bounds: ChordBounds<V>| ChordBounds {
            heading: isometry.transform_vector(bounds.heading),
            ..bounds
        };
        let bounds = match self.bounded() {
            Bounds::Nurbs(c) => nurbs_part(c, &leaf.bounds, (lo, hi)),
            Bounds::Wave(wave) => placed(wave.bounds((lo, hi), ends)),
            Bounds::Polyline(c) => placed(polyline_bounds(c, (lo, hi), ends)),
            Bounds::Estimated => placed(estimated_bounds(&|u| self.tangent(Umm(u)), (lo, hi))),
        };
        ChordLeaf {
            domain: (lo, hi),
            ends: ends.map(|p| isometry.transform_point(p)),
            bounds,
        }
    }
}

/// How the bounds of a curve's leaves are found.
#[derive(Clone, Copy)]
enum Bounds<'c, V: Coords> {
    /// From the range alone.
    Wave(Wave<'c, V>),
    /// From the control points while the curve is cut, and its spans' bounds on the second
    /// derivative for a part of a leaf.
    Nurbs(&'c NurbsCurve<V>),
    /// From its corners.
    Polyline(&'c Polyline<V>),
    /// From samples of the tangent.
    Estimated,
}

/// A line, circle, ellipse, sinusoid or spiral.
#[derive(Clone, Copy)]
enum Wave<'c, V: Coords> {
    /// A line, with its tangent.
    Line(V),
    Circle(&'c Circle),
    Ellipse(&'c Ellipse),
    Sinusoid(&'c Sinusoid<V>),
    Spiral(&'c Spiral<V>),
}

impl<V: Coords> Wave<'_, V> {
    /// The bounds over `range`, whose ends are at `ends`.
    fn bounds(&self, range: (f64, f64), ends: [V; 2]) -> ChordBounds<V> {
        match *self {
            Wave::Line(tangent) => ChordBounds {
                sag: 0.,
                heading: tangent,
                spread: 0.,
            },
            Wave::Circle(c) => circle_bounds(c, range, ends),
            Wave::Ellipse(c) => ellipse_bounds(c, range, ends).unwrap_or_else(|| {
                let most = c.x_radius().max(c.y_radius()) / (c.scale() * c.scale());
                let middle = c.tangent(Umm((range.0 + range.1) / 2.));
                second_bounds(middle, range.1 - range.0, most)
            }),
            Wave::Sinusoid(s) => second_bounds(
                s.tangent(Umm((range.0 + range.1) / 2.)),
                range.1 - range.0,
                s.second_most(),
            ),
            Wave::Spiral(s) => second_bounds(
                s.tangent(Umm((range.0 + range.1) / 2.)),
                range.1 - range.0,
                s.second_most(range),
            ),
        }
    }

    /// A bound on the length of the second derivative over `range`.
    fn second_most(&self, range: (f64, f64)) -> f64 {
        match *self {
            Wave::Line(_) => 0.,
            Wave::Circle(c) => 1. / c.radius(),
            Wave::Ellipse(c) => c.x_radius().max(c.y_radius()) / (c.scale() * c.scale()),
            Wave::Sinusoid(s) => s.second_most(),
            Wave::Spiral(s) => s.second_most(range),
        }
    }

    /// Whether every part of one width has the same bounds: a line, a circle, or a sinusoid that
    /// runs at one speed.
    fn steady(&self) -> bool {
        match self {
            Wave::Line(_) | Wave::Circle(_) => true,
            Wave::Sinusoid(s) => s.constant_speed().is_some(),
            Wave::Ellipse(_) | Wave::Spiral(_) => false,
        }
    }
}

/// The ranges from `lo` to `hi` between the ends and `breaks` inside them, and, for `omega` above
/// nothing, between as many equal parts as are no longer than [`FIRST_TURN`] at `omega` radians
/// for each unit of the parameter; for a range of no width, that one.
pub(in crate::geometry) fn first_ranges(
    (lo, hi): (f64, f64),
    breaks: impl IntoIterator<Item = f64>,
    omega: f64,
) -> Vec<(f64, f64)> {
    if hi <= lo {
        return vec![(lo, lo)];
    }
    /// Maximum share of a range width within which two breaks are merged as one.
    const BREAK_MERGE_SHARE: f64 = 1e-9;
    let min_gap = golf_spaces::rounding::of(golf_spaces::rounding::range_size(lo, hi))
        .min(BREAK_MERGE_SHARE * (hi - lo));
    let mut cuts = vec![lo, hi];
    cuts.extend(
        breaks
            .into_iter()
            .filter(|&b| b > lo + min_gap && b < hi - min_gap),
    );
    if omega > 0. {
        let n = ((hi - lo) / (FIRST_TURN / omega)).ceil().max(1.) as usize;
        cuts.extend((1..n).map(|k| lo + (hi - lo) * k as f64 / n as f64));
    }
    cuts.sort_by(f64::total_cmp);
    let mut merged: Vec<f64> = Vec::with_capacity(cuts.len());
    for c in cuts {
        if merged.last().is_none_or(|&prev| c - prev > min_gap) {
            merged.push(c);
        }
    }
    if merged.len() < 2 {
        merged.push(hi);
    } else if let Some(last) = merged.last_mut()
        && *last < hi
    {
        *last = hi;
    }
    merged
        .into_iter()
        .tuple_windows()
        .filter(|(a, b)| b > a)
        .collect()
}

/// The leaves over `ranges`, in order: each halved until `settled` holds of it, it is
/// [`BUILD_DEPTH`] halvings deep, or it is too narrow to halve.
pub(in crate::geometry) fn halved<V: Coords>(
    ranges: &[(f64, f64)],
    at: &impl Fn(f64) -> V,
    bounds: &impl Fn((f64, f64), [V; 2]) -> ChordBounds<V>,
    settled: impl Fn(&ChordLeaf<V>) -> bool,
) -> Vec<ChordLeaf<V>> {
    let leaf = |domain: (f64, f64), ends: [V; 2]| ChordLeaf {
        domain,
        ends,
        bounds: bounds(domain, ends),
    };
    let mut leaves = Vec::new();
    for &(lo, hi) in ranges {
        let mut pending = vec![(leaf((lo, hi), [at(lo), at(hi)]), 0)];
        while let Some((piece, depth)) = pending.pop() {
            let (lo, hi) = piece.domain;
            if depth == BUILD_DEPTH || too_narrow((lo, hi)) || settled(&piece) {
                leaves.push(piece);
                continue;
            }
            let middle = middle((lo, hi));
            let at_middle = at(middle);
            pending.push((leaf((middle, hi), [at_middle, piece.ends[1]]), depth + 1));
            pending.push((leaf((lo, middle), [piece.ends[0], at_middle]), depth + 1));
        }
    }
    leaves
}

/// The leaves over `ranges`, of equal width, each halved as many times as the first part of the
/// first range must be to meet `limits`, or [`BUILD_DEPTH`] times, or until it is too narrow.
fn evenly_halved<V: Coords>(
    ranges: &[(f64, f64)],
    at: &impl Fn(f64) -> V,
    bounds: &impl Fn((f64, f64), [V; 2]) -> ChordBounds<V>,
    limits: &LeafLimits,
) -> Vec<ChordLeaf<V>> {
    let Some(&(lo, first_hi)) = ranges.first() else {
        return Vec::new();
    };
    let start = at(lo);
    let mut hi = first_hi;
    let mut depth = 0;
    while depth < BUILD_DEPTH && !too_narrow((lo, hi)) {
        let ends = [start, at(hi)];
        if limits.met_by(&bounds((lo, hi), ends), ends) {
            break;
        }
        hi = middle((lo, hi));
        depth += 1;
    }
    // Each range's cuts after its first, which is the one before's last.
    let cuts = core::iter::once(lo)
        .chain(ranges.iter().flat_map(|&(lo, hi)| {
            (0..depth)
                .fold(vec![lo, hi], |cuts, _| {
                    let middles = cuts.iter().tuple_windows().map(|(&a, &b)| middle((a, b)));
                    cuts.iter().copied().interleave(middles).collect::<Vec<_>>()
                })
                .into_iter()
                .skip(1)
        }))
        .collect::<Vec<_>>();
    let points = cuts.iter().map(|&u| at(u)).collect::<Vec<_>>();
    cuts.iter()
        .zip(&points)
        .tuple_windows()
        .map(|((&lo, &p), (&hi, &q))| ChordLeaf {
            domain: (lo, hi),
            ends: [p, q],
            bounds: bounds((lo, hi), [p, q]),
        })
        .collect()
}

/// The leaves of a curve over `range` with bounds estimated from samples of its tangent, cut to
/// `limits`, splitting at `breaks` inside `range`.
fn estimated_leaves<V: Coords>(
    at: impl Fn(f64) -> V,
    along: impl Fn(f64) -> V,
    range: (f64, f64),
    breaks: &[f64],
    limits: &LeafLimits,
) -> Vec<ChordLeaf<V>> {
    halved(
        &first_ranges(range, breaks.iter().copied(), 0.),
        &at,
        &|range, _| estimated_bounds(&along, range),
        |leaf| leaf.meets(limits),
    )
}

/// A polyline's segments, each a leaf.
pub(in crate::geometry) fn polyline_leaves<V: Coords>(curve: &Polyline<V>) -> Vec<ChordLeaf<V>> {
    curve
        .corners()
        .iter()
        .zip(curve.points())
        .tuple_windows()
        .map(|((&lo, &p), (&hi, &q))| ChordLeaf {
            domain: (lo, hi),
            ends: [p, q],
            bounds: ChordBounds {
                sag: 0.,
                heading: (q - p).normalize(),
                spread: 0.,
            },
        })
        .collect()
}

/// An arc of a circle turning through `θ`: `r (1 - cos(θ / 2))` from its chord, and its tangents
/// within `θ / 2` of the chord's direction. Exact for an arc of at most a half turn.
fn circle_bounds<V: Coords>(circle: &Circle, (lo, hi): (f64, f64), ends: [V; 2]) -> ChordBounds<V> {
    let turn = (hi - lo) / circle.radius();
    let quarter = real::sin(turn / 4.);
    let chord = ends[1] - ends[0];
    let (heading, spread) = match chord.try_normalize_over(rounding::of(rounding::size_of(ends))) {
        Some(direction) => (direction, turn / 2.),
        None => (circle.tangent(Umm(lo)), turn),
    };
    ChordBounds {
        sag: 2. * circle.radius() * quarter * quarter,
        heading,
        spread,
    }
}

/// An arc of an ellipse that turns less than a half turn: its tangents between those at its ends,
/// about their bisector. Where both end tangents run forward along the chord, the arc is as far
/// from its chord as its point at the middle of its range, whose tangent is along the chord, as on
/// the circle it is the image of; otherwise it is within the triangle of its chord and its end
/// tangents. `None` where the arc turns too far.
fn ellipse_bounds<V: Coords>(
    ellipse: &Ellipse,
    (lo, hi): (f64, f64),
    ends: [V; 2],
) -> Option<ChordBounds<V>> {
    if (hi - lo) / ellipse.scale() >= PI {
        return None;
    }
    let first = ellipse.tangent::<V>(Umm(lo)).try_normalize()?;
    let last = ellipse.tangent::<V>(Umm(hi)).try_normalize()?;
    let chord = ends[1] - ends[0];
    let along = chord.try_normalize_over(rounding::of(rounding::size_of(ends)))?;
    let heading = (first + last).try_normalize_over(rounding::of(1.))?;
    let spread = first.angle(last) / 2.;
    if first.dot(along) >= 0. && last.dot(along) >= 0. {
        let middle = ellipse.point::<V>(Umm((lo + hi) / 2.));
        return Some(ChordBounds {
            sag: segment_distance(&ends, middle),
            heading,
            spread,
        });
    }
    // The sine and cosine of the angle each end tangent makes with the chord.
    let to_chord = |t: V| ((t - along * t.dot(along)).length(), t.dot(along));
    let ((sin_a, cos_a), (sin_b, cos_b)) = (to_chord(first), to_chord(last));
    let sin_sum = sin_a * cos_b + cos_a * sin_b;
    if sin_sum.is_nan() || sin_sum <= 0. {
        return None;
    }
    // The end tangents meet at the triangle's apex, by the sines of its angles.
    let apex = ends[0] + first * (chord.length() * sin_b / sin_sum);
    Some(ChordBounds {
        sag: segment_distance(&ends, apex),
        heading,
        spread,
    })
}

/// A range of width `h` of a curve whose tangent at its middle is `middle` and whose second
/// derivative is never longer than `most`: within `M h² / 8` of its chord, and its tangents within
/// `M h / 2` of the one at the middle.
pub(in crate::geometry) fn second_bounds<V: Coords>(
    middle: V,
    h: f64,
    most: f64,
) -> ChordBounds<V> {
    let reach = h / 2. * most;
    let speed = middle.length();
    let (heading, spread) = match middle.try_normalize_over(rounding::of(h * most)) {
        Some(heading) if reach < speed => (heading, real::asin(reach / speed)),
        Some(heading) => (heading, PI),
        None => (V::ZERO, PI),
    };
    ChordBounds {
        sag: h * h * most / 8.,
        heading,
        spread,
    }
}

/// A range of a polyline: as far from its chord as its furthest corner, and its tangents those of
/// its segments.
fn polyline_bounds<V: Coords>(
    polyline: &Polyline<V>,
    (lo, hi): (f64, f64),
    ends: [V; 2],
) -> ChordBounds<V> {
    let corners = polyline
        .corners()
        .iter()
        .zip(polyline.points())
        .filter(|&(&u, _)| u > lo && u < hi)
        .map(|(_, &p)| p)
        .collect::<Vec<_>>();
    let sag = corners
        .iter()
        .map(|&p| segment_distance(&ends, p))
        .fold(0., f64::max);
    let directions = core::iter::once(ends[0])
        .chain(corners)
        .chain([ends[1]])
        .tuple_windows()
        .map(|(p, q)| (q - p).try_normalize_over(rounding::of(rounding::size_of([p, q]))))
        .collect::<Option<Vec<_>>>();
    let Some(directions) = directions else {
        return ChordBounds {
            sag,
            heading: V::ZERO,
            spread: PI,
        };
    };
    let heading = directions
        .iter()
        .fold(V::ZERO, |sum, &d| sum + d)
        .try_normalize_over(rounding::over(directions.len(), 1.));
    match heading {
        Some(heading) => ChordBounds {
            sag,
            heading,
            spread: directions
                .iter()
                .map(|d| heading.angle(*d))
                .fold(0., f64::max),
        },
        None => ChordBounds {
            sag,
            heading: polyline.tangent(Umm((lo + hi) / 2.)),
            spread: PI,
        },
    }
}

/// A part of a NURBS leaf: `M h² / 8` from its chord, for `M` its span's bound on the second
/// derivative, and its tangents within the leaf's spread of the leaf's heading.
fn nurbs_part<V: Coords>(
    curve: &NurbsCurve<V>,
    leaf: &ChordBounds<V>,
    (lo, hi): (f64, f64),
) -> ChordBounds<V> {
    let h = hi - lo;
    ChordBounds {
        sag: h * h * span_most(curve, (lo + hi) / 2.) / 8.,
        ..*leaf
    }
}

/// The bound on the length of the second derivative over the span of `curve` that holds `u`.
fn span_most<V: Coords>(curve: &NurbsCurve<V>, u: f64) -> f64 {
    let spans = curve.span_bounds();
    let span = spans
        .partition_point(|s| s.domain.1 < u)
        .min(spans.len().saturating_sub(1));
    spans.get(span).map_or(f64::INFINITY, |s| s.bound)
}

/// The sampled tangents and per-step changes in tangent across `(lo, hi)`.
fn sampled_tangents_and_changes<V: Coords>(
    along: &impl Fn(f64) -> V,
    (lo, hi): (f64, f64),
) -> (V, [V; ESTIMATE_SAMPLES]) {
    let step = (hi - lo) / ESTIMATE_SAMPLES as f64;
    if step <= 0. {
        return (along((lo + hi) / 2.), [V::ZERO; ESTIMATE_SAMPLES]);
    }
    let samples: [V; ESTIMATE_SAMPLES + 1] = std::array::from_fn(|k| {
        let u = if k == ESTIMATE_SAMPLES {
            hi
        } else {
            lo + step * k as f64
        };
        along(u)
    });
    let middle = if ESTIMATE_SAMPLES.is_multiple_of(2) {
        samples[ESTIMATE_SAMPLES / 2]
    } else {
        along((lo + hi) / 2.)
    };
    let changes = std::array::from_fn(|k| (samples[k + 1] - samples[k]) / step);
    (middle, changes)
}

/// A bound on the length of the second derivative over `range` estimated from
/// [`ESTIMATE_SAMPLES`] samples of the tangent: [`ESTIMATE_MARGIN`] times the largest change
/// between them.
pub(in crate::geometry) fn estimated_second<V: Coords>(
    along: &impl Fn(f64) -> V,
    range: (f64, f64),
) -> f64 {
    sampled_tangents_and_changes(along, range)
        .1
        .into_iter()
        .map(|change| change.length())
        .fold(0., f64::max)
        * ESTIMATE_MARGIN
}

/// A range whose second derivative is estimated from [`ESTIMATE_SAMPLES`] samples of the tangent,
/// [`ESTIMATE_MARGIN`] times the largest change between them: its sag from the part across the
/// curve.
pub(in crate::geometry) fn estimated_bounds<V: Coords>(
    along: &impl Fn(f64) -> V,
    (lo, hi): (f64, f64),
) -> ChordBounds<V> {
    let h = hi - lo;
    // The second derivative, and its part across the curve's direction at the middle, which alone
    // takes the curve off its chord where it never turns back along that direction: a curve that
    // only runs faster or slower, as a line through a map does, stays on it. One whose tangents
    // may turn back can also run past the chord's ends. Its tangent's direction is bounded from
    // the whole, as where it runs slowly the part across turns it further.
    let (middle, changes) = sampled_tangents_and_changes(along, (lo, hi));
    let most = changes.iter().map(|v| v.length()).fold(0., f64::max);
    let bounds = second_bounds(middle, h, most * ESTIMATE_MARGIN);
    if bounds.heading == V::ZERO || bounds.spread >= FRAC_PI_2 {
        return bounds;
    }
    let most_across = changes
        .into_iter()
        .map(|v| (v - bounds.heading * v.dot(bounds.heading)).length())
        .fold(0., f64::max);
    ChordBounds {
        sag: h * h * most_across * ESTIMATE_MARGIN / 8.,
        ..bounds
    }
}

/// A curve's hierarchy, built the first time it is asked for and shared by the curve's clones,
/// whether made before or after it was built.
#[derive(Clone)]
pub(in crate::geometry) struct KeptHierarchy<V: Coords>(Arc<OnceLock<CurveHierarchy<V>>>);

impl<V: Coords> KeptHierarchy<V> {
    pub(in crate::geometry) fn get_or_init(
        &self,
        build: impl FnOnce() -> CurveHierarchy<V>,
    ) -> &CurveHierarchy<V> {
        self.0.get_or_init(build)
    }

    /// The hierarchy of a curve over 0 to `span` with bounds estimated from samples of its
    /// tangent, built the first time it is asked for.
    pub(in crate::geometry) fn estimated(
        &self,
        at: impl Fn(f64) -> V,
        along: impl Fn(f64) -> V,
        span: f64,
        breaks: impl FnOnce() -> Vec<f64>,
    ) -> &CurveHierarchy<V> {
        self.0.get_or_init(|| {
            let cuts = breaks();
            let leaves = estimated_leaves(at, along, (0., span), &cuts, &ESTIMATED_LIMITS);
            CurveHierarchy::new(leaves, false)
        })
    }
}

impl<V: Coords> Default for KeptHierarchy<V> {
    fn default() -> Self {
        Self(Arc::new(OnceLock::new()))
    }
}

/// Made from its curve, a kept hierarchy never tells two curves apart.
impl<V: Coords> PartialEq for KeptHierarchy<V> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<V: Coords> core::fmt::Debug for KeptHierarchy<V> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("KeptHierarchy").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Vector2;

    use super::*;

    #[test]
    fn a_clipped_polyline_segment_keeps_all_directions_when_its_chord_is_unresolved() {
        let polyline = Polyline::new(vec![Vector2::X, 2. * Vector2::X]).expect("distinct corners");
        let curve = Curve::Polyline(polyline);
        let bound = rounding::of(1.);
        for (end, expected) in [(0.5 * bound, PI), (2. * bound, 0.)] {
            let leaves = curve.chord_leaves((0., end), &ESTIMATED_LIMITS);
            assert_eq!(leaves[0].bounds.spread, expected);
        }
    }

    #[test]
    fn an_unresolved_middle_tangent_keeps_the_full_sag_estimate() {
        let bounds = |speed| estimated_bounds(&|u| Vector2::X * (u + speed), (-0.5, 0.5));
        let slow = bounds(1e-12);
        assert_eq!(slow.heading, Vector2::ZERO);
        assert!(slow.sag > 0.);
        // Its tangent turns back at -4e-12, so that it runs to 0.125 past its chord's ends and
        // back.
        let back = bounds(4e-12);
        assert_eq!(back.heading, Vector2::X);
        assert!(back.sag >= 0.125, "{back:?}");
        let fast = bounds(2.);
        assert_eq!(fast.heading, Vector2::X);
        assert_eq!(fast.sag, 0.);
    }

    #[test]
    fn a_circle_far_from_its_parameter_origin_is_cut_to_its_limits() {
        // A circle of radius 1e-8 over 1e-7 of its parameter turns through 10 rad. At 1e6 the
        // parameter's rounding is 1e-6, wider than the range, but its leaves are still halved.
        let curve = Curve::<Vector2>::Circle(Circle::full(1e-8).expect("positive radius"));
        let near = curve.chord_leaves((0., 1e-7), &CIRCLE_LIMITS);
        let far = curve.chord_leaves((1e6, 1e6 + 1e-7), &CIRCLE_LIMITS);
        assert!(
            near.iter()
                .chain(&far)
                .all(|leaf| leaf.meets(&CIRCLE_LIMITS))
        );
        assert_eq!(far.len(), near.len());
    }

    #[test]
    fn a_circle_leaf_covers_the_turn_about_its_fallback_tangent() {
        let curve = Curve::<Vector2>::Circle(Circle::full(1.).expect("positive radius"));
        for (arc, spread) in [(0.5e-12, 0.5e-12), (2e-12, 1e-12)] {
            let leaves = curve.chord_leaves((0., arc), &CIRCLE_LIMITS);
            let [leaf] = leaves.as_slice() else {
                panic!("one short arc")
            };
            assert_eq!(leaf.bounds.spread, spread);
        }
    }

    #[test]
    fn mapped_and_coordinates_seed_map_and_shape_breaks_and_match_track_breaks() {
        use crate::geometry::Coordinates;
        use crate::geometry::Map;
        use crate::geometry::Mapped;
        use crate::geometry::meet::Track;
        use crate::geometry::meet::placed;

        const BREAK_ROUNDING: f64 = 1e-12;
        // Polyline with a sharp corner at s = 1.0 (from (0,0) -> (1,0) -> (1,1)).
        let poly = Curve::Polyline(
            Polyline::new(vec![
                Vector2::new(0., 0.),
                Vector2::new(1., 0.),
                Vector2::new(1., 1.),
            ])
            .expect("valid L-polyline"),
        );

        // 1. Reversed linear NURBS map s(u) = 2 - u on [0, 2]: hits corner s = 1 at u = 1.
        let rev_map = crate::nurbs::NurbsCurve::new(
            crate::nurbs::KnotVector::new(vec![0., 0., 2., 2.], 1, false).expect("linear knots"),
            vec![golf_spaces::Vector1::new(2.), golf_spaces::Vector1::new(0.)],
            None,
        )
        .expect("reversed map");
        let mapped_rev = Curve::Mapped(Mapped::new(poly.clone(), rev_map).expect("mapped rev"));
        let rev_breaks = placed(&mapped_rev, golf_spaces::Rigid::IDENTITY).breaks(0., 2.);
        assert_eq!(rev_breaks.len(), 1);
        assert!((rev_breaks[0] - 1.0).abs() <= BREAK_ROUNDING);
        assert!(
            mapped_rev
                .hierarchy()
                .leaves()
                .iter()
                .any(|l| (l.domain.1 - 1.0).abs() <= BREAK_ROUNDING)
        );

        // 2. Non-monotone quadratic NURBS map s(u) = 8 u (1 - u) on [0, 1]: hits s = 1 twice,
        // at u = (1 ± sqrt(1/2)) / 2 ≈ 0.1464466 and 0.8535534.
        let non_mono = crate::nurbs::NurbsCurve::bezier(vec![
            golf_spaces::Vector1::new(0.),
            golf_spaces::Vector1::new(4.),
            golf_spaces::Vector1::new(0.),
        ])
        .expect("quadratic hump");
        let mapped_nm = Curve::Mapped(Mapped::new(poly, non_mono).expect("mapped non-monotone"));
        let nm_breaks = placed(&mapped_nm, golf_spaces::Rigid::IDENTITY).breaks(0., 1.);
        assert_eq!(
            nm_breaks.len(),
            2,
            "expected two preimages, got {nm_breaks:?}"
        );
        let expected_a = 0.5 - (0.5f64).sqrt() / 2.;
        let expected_b = 0.5 + (0.5f64).sqrt() / 2.;
        assert!((nm_breaks[0] - expected_a).abs() <= BREAK_ROUNDING);
        assert!((nm_breaks[1] - expected_b).abs() <= BREAK_ROUNDING);
        let derivative = mapped_nm.derivative_breaks();
        assert_eq!(derivative.len(), 2, "both corners, not {derivative:?}");
        for ((u, order), expected) in derivative.iter().zip([expected_a, expected_b]) {
            assert!((u.0 - expected).abs() <= BREAK_ROUNDING, "{u:?}");
            assert_eq!(*order, 0);
        }
        assert!(
            mapped_nm
                .hierarchy()
                .leaves()
                .iter()
                .any(|l| (l.domain.1 - expected_a).abs() <= BREAK_ROUNDING)
        );
        assert!(
            mapped_nm
                .hierarchy()
                .leaves()
                .iter()
                .any(|l| (l.domain.1 - expected_b).abs() <= BREAK_ROUNDING)
        );

        // 3. Coordinates with interior knot break at u = 0.7.
        let mx = Map::nurbs(
            crate::nurbs::NurbsCurve::new(
                crate::nurbs::KnotVector::new(vec![0., 0., 0.7, 2., 2.], 1, false).expect("knots"),
                vec![
                    golf_spaces::Vector1::new(0.),
                    golf_spaces::Vector1::new(0.7),
                    golf_spaces::Vector1::new(2.),
                ],
                None,
            )
            .expect("x map"),
        )
        .expect("map x");
        let my = Map::nurbs(
            crate::nurbs::NurbsCurve::new(
                crate::nurbs::KnotVector::new(vec![0., 0., 0.7, 2., 2.], 1, false).expect("knots"),
                vec![
                    golf_spaces::Vector1::new(0.),
                    golf_spaces::Vector1::new(1.5),
                    golf_spaces::Vector1::new(0.),
                ],
                None,
            )
            .expect("y map"),
        )
        .expect("map y");
        let coords = Curve::Coordinates(Coordinates::<Vector2>::new(vec![mx, my]).expect("coords"));
        let coord_breaks = placed(&coords, golf_spaces::Rigid::IDENTITY).breaks(0., 2.);
        assert_eq!(coord_breaks, vec![0.7]);
        assert!(
            coords
                .hierarchy()
                .leaves()
                .iter()
                .any(|l| (l.domain.1 - 0.7).abs() <= BREAK_ROUNDING)
        );

        // 4. Near-coincident breaks within parameter rounding do not emit micro-leaves.
        let ranges = first_ranges((0., 50.), [10., 10. + 4e-14, 50. - 1e-14], 0.);
        assert_eq!(ranges, vec![(0., 10.), (10., 50.)]);
    }
}
