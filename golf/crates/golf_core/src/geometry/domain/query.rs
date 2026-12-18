/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where a point of a face's parameters is, from the boundary curves themselves: each coedge's
//! pcurve as leaves (from its hierarchy, [`crate::geometry::CurveHierarchy`]), parts close enough
//! to straight to stand for by their chords with bounds on how far they stray and which way they
//! point, in one BVH.
//!
//! A ray along +u counts a leaf's crossings from its ends alone where the leaf lies wholly to the
//! ray's side of the point it starts from, and a leaf whose tangent is never level crosses a line
//! of constant `v` at most once; only the leaves near the point that are neither are halved.

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Vector2;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_spaces::segment_distance;

use super::DomainCoedge;
use super::Location;
use super::Placement;
use crate::geometry::ChordLeaf;
use crate::geometry::Pcurve;
use crate::geometry::Umm;
use crate::geometry::meet::Meet;
use crate::geometry::meet::halves;
use crate::geometry::meet::leaf_distance;

fn cmp_f64_i32(a: &(f64, i32), b: &(f64, i32)) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0)
}

/// Where loops cross.
#[derive(Clone, Debug, PartialEq)]
pub enum LoopCrossing {
    /// At a point, where they pass through each other.
    At(crate::geometry::UVmm),
    /// Along a stretch where they run along each other: points evenly along it, from end to end.
    Along(Vec<crate::geometry::UVmm>),
}

/// The chords a stretch where loops run along each other is given by.
const ALONG_SAMPLES: usize = 16;

/// Halvings of a leaf's range when finding where it crosses a line.
const HALVINGS: usize = 52;
/// Halvings of a leaf, past which its chord stands for it.
const MOST_HALVINGS: usize = 40;
/// The share of its chord within which a leaf strays from it for the chord to stand for it.
const STRAIGHT_SHARE: f64 = 1e-12;
/// How far across a stretch of `v` the line an interior point is looked for on runs: not half way,
/// where shapes with mirror symmetry put loops' extremes, which the line would only touch.
const BETWEEN_ENDS: f64 = 0.381_966_011_250_105_2;
/// The most lines of constant `v` tried for an interior point.
const MOST_LINES: usize = 63;
/// The share of the boundary's size within which two pcurves meeting are taken to meet, to tell
/// that loops cross.
const CROSSING_SHARE: f64 = 1e-12;
/// The share of a coedge's range, or of one where that is shorter, within which of its ends a
/// meeting is at that end, as at a vertex it shares.
const AT_END_SHARE: f64 = 1e-9;

/// A domain's boundary as the leaves of its coedges' pcurves, and a BVH of their boxes.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Boundary {
    leaves: Vec<BoundaryLeaf>,
    index: Bvh<Vector2>,
    /// The largest `u` of any leaf's box.
    right: f64,
}

/// A leaf of a coedge's pcurve.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct BoundaryLeaf {
    /// The loop and coedge it is part of.
    coedge: (usize, usize),
    leaf: ChordLeaf<Vector2>,
    /// Whether the loop runs along the leaf from the end of its range to the start.
    reversed: bool,
}

impl BoundaryLeaf {
    /// Where the loop enters and leaves the leaf.
    fn ends(&self) -> [Point2; 2] {
        let [a, b] = self.leaf.ends;
        match self.reversed {
            true => [b, a],
            false => [a, b],
        }
    }

    /// The leaf halved, its outer ends kept where they were, as one may have been moved to the
    /// next coedge's start.
    fn halves(&self, pcurve: &Pcurve) -> [Self; 2] {
        let [mut lo, mut hi] = halves(pcurve, &self.leaf);
        for (half, end, at) in [
            (&mut lo, 0, self.leaf.ends[0]),
            (&mut hi, 1, self.leaf.ends[1]),
        ] {
            half.bounds.sag += half.ends[end].distance(at);
            half.ends[end] = at;
        }
        [lo, hi].map(|leaf| Self {
            coedge: self.coedge,
            leaf,
            reversed: self.reversed,
        })
    }

    /// The direction every tangent of the leaf is within its spread of, the way the loop runs.
    fn heading_along_loop(&self) -> Vector2 {
        match self.reversed {
            true => -self.leaf.bounds.heading,
            false => self.leaf.bounds.heading,
        }
    }

    /// Whether this leaf and `next`, which the loop runs along after it, meet only where one ends
    /// and the other starts. Each lies within its spread of its heading from that point, behind it
    /// for this leaf and ahead of it for `next`, so they meet nowhere else where the angle between
    /// their headings and both spreads come to less than a half turn.
    fn meets_next_only_at_its_start(&self, next: &Self) -> bool {
        let (a, b) = (self.heading_along_loop(), next.heading_along_loop());
        let turn = real::acos(a.dot(b).clamp(-1., 1.));
        turn + self.leaf.bounds.spread + next.leaf.bounds.spread < core::f64::consts::PI
    }

    /// Whether the leaf's tangent is never along `line`, so that it only crosses the line one way.
    fn steady_across(&self, line: &impl CrossedLine) -> bool {
        let leaf = &self.leaf;
        leaf.bounds.spread < core::f64::consts::FRAC_PI_2
            && line.across(leaf.bounds.heading).abs() > real::sin(leaf.bounds.spread)
    }

    /// How far along `line` the leaf, steady across it and with its ends either side of it, reaches
    /// it.
    fn along_at(&self, pcurve: &Pcurve, line: &impl CrossedLine) -> f64 {
        let (lo, hi) = self.leaf.domain;
        let rising = line.left(self.leaf.ends[1]) > line.left(self.leaf.ends[0]);
        let (mut below, mut above) = match rising {
            true => (lo, hi),
            false => (hi, lo),
        };
        for _ in 0..HALVINGS {
            let m = (below + above) / 2.;
            if m == below || m == above {
                break;
            }
            match line.left(pcurve.point(Umm(m)).0) > 0. {
                true => above = m,
                false => below = m,
            }
        }
        line.along(pcurve.point(Umm((below + above) / 2.)).0)
    }

    /// The distance from `p` to the leaf: to its curve or, nearer still, its ends.
    fn distance(&self, pcurve: &Pcurve, p: Point2) -> f64 {
        self.leaf
            .ends
            .iter()
            .map(|e| e.distance(p))
            .fold(leaf_distance(pcurve, &self.leaf, p), f64::min)
    }
}

/// How many times the loop of `coedges` runs anticlockwise round a point inside the region it
/// bounds, by the signed crossings of a ray along +u from its interior point: 1 for a loop that
/// does not cross itself run anticlockwise, -1 clockwise. `None` where it has no interior point,
/// as for a loop that bounds nothing.
pub(super) fn loop_winding(coedges: &[DomainCoedge]) -> Option<i32> {
    let loops = [coedges];
    let boundary = Boundary::new(&loops);
    let p = boundary.interior_point(&loops)?;
    Some(boundary.winding(&loops, p))
}

/// Whether a point is inside any of `loops`, which run anticlockwise and do not cross, or within
/// `tolerance` of one; their boundary is built once for every point asked about.
pub(super) fn held_by<'l>(
    loops: &'l [&'l [DomainCoedge]],
    tolerance: f64,
) -> impl Fn(Point2) -> bool + 'l {
    let boundary = Boundary::new(loops);
    move |p| boundary.locate(loops, p, tolerance) != Location::Outside
}

impl Boundary {
    pub(super) fn new<L: AsRef<[DomainCoedge]>>(loops: &[L]) -> Self {
        let mut leaves = Vec::new();
        for (l, lp) in loops.iter().enumerate() {
            let coedges = lp.as_ref();
            for (c, coedge) in coedges.iter().enumerate() {
                let (from, to) = coedge.ends();
                let reversed = to.0 < from.0;
                let mut own = crate::geometry::meet::leaves(&coedge.pcurve, (from.0, to.0))
                    .into_iter()
                    .map(|leaf| BoundaryLeaf {
                        coedge: (l, c),
                        leaf,
                        reversed,
                    })
                    .collect::<Vec<_>>();
                // A coedge's leaves end where the next coedge starts, though its pcurve may end a
                // rounding away, so that a ray through that point crosses the loop there once.
                let next = &coedges[(c + 1) % coedges.len()];
                let (first, last) = (0, own.len().saturating_sub(1));
                let (start, end) = match reversed {
                    false => ((first, 0), (last, 1)),
                    true => ((last, 1), (first, 0)),
                };
                for ((at, side), to) in [(start, coedge.start.uv), (end, next.start.uv)] {
                    if let Some(b) = own.get_mut(at) {
                        b.leaf.bounds.sag += b.leaf.ends[side].distance(to);
                        b.leaf.ends[side] = to;
                    }
                }
                leaves.extend(own);
            }
        }
        let boxes = leaves.iter().map(|b| b.leaf.aabb()).collect::<Vec<_>>();
        let right = boxes
            .iter()
            .map(|b| b.max.x)
            .fold(f64::NEG_INFINITY, f64::max);
        Self {
            leaves,
            index: Bvh::new(&boxes),
            right,
        }
    }

    /// A box round each leaf, which holds the whole leaf.
    pub(super) fn leaf_bounds(&self) -> impl Iterator<Item = Aabb<Vector2>> + '_ {
        self.leaves.iter().map(|b| b.leaf.aabb())
    }

    /// The lowest and highest corners of the leaves' ends; `None` where there are none.
    pub(super) fn ends_box(&self) -> Option<(Point2, Point2)> {
        let mut ends = self.leaves.iter().flat_map(|b| b.leaf.ends);
        let first = ends.next()?;
        Some(ends.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
    }

    fn coedge<'d, L: AsRef<[DomainCoedge]>>(
        loops: &'d [L],
        leaf: &BoundaryLeaf,
    ) -> &'d DomainCoedge {
        &loops[leaf.coedge.0].as_ref()[leaf.coedge.1]
    }

    fn pcurve<'d, L: AsRef<[DomainCoedge]>>(loops: &'d [L], leaf: &BoundaryLeaf) -> &'d Pcurve {
        &Self::coedge(loops, leaf).pcurve
    }

    /// Whether `p` is on the boundary within `tolerance`, by the leaves near it, and otherwise
    /// inside or outside by the signed crossings of a ray along +u with the leaves.
    pub(super) fn locate<L: AsRef<[DomainCoedge]>>(
        &self,
        loops: &[L],
        p: Point2,
        tolerance: f64,
    ) -> Location {
        if self.leaves.is_empty() {
            return Location::Outside;
        }
        let mut on = false;
        self.index.visit_within(&p, tolerance, |i| {
            let b = &self.leaves[i];
            on = on
                || (segment_distance(&b.leaf.ends, p) - b.leaf.bounds.sag <= tolerance
                    && b.distance(Self::pcurve(loops, b), p) <= tolerance);
        });
        if on {
            return Location::On;
        }
        match self.winding(loops, p) != 0 {
            true => Location::Inside,
            false => Location::Outside,
        }
    }

    /// Where `p` is and how far from the boundary: the distance to the nearest leaf, by the BVH;
    /// on the boundary within `tolerance`, and otherwise inside or outside as [`Self::locate`]
    /// finds it.
    pub(super) fn placement<L: AsRef<[DomainCoedge]>>(
        &self,
        loops: &[L],
        p: Point2,
        tolerance: f64,
    ) -> Placement {
        let from = |i: usize| {
            let b = &self.leaves[i];
            b.distance(Self::pcurve(loops, b), p)
        };
        let Some(nearest) = self.index.nearest_by(&p, |i| from(i).powi(2)) else {
            return Placement::Outside(f64::INFINITY);
        };
        let distance = from(nearest);
        if distance <= tolerance {
            return Placement::On;
        }
        match self.winding(loops, p) != 0 {
            true => Placement::Inside(distance),
            false => Placement::Outside(distance),
        }
    }

    /// The signed crossings of a ray along +u from `p` with the boundary: one where it crosses
    /// rising, minus one falling, counting points at `p`'s `v` as below it.
    pub(super) fn winding<L: AsRef<[DomainCoedge]>>(&self, loops: &[L], p: Point2) -> i32 {
        let ray = Aabb {
            min: p,
            max: Point2::new(self.right.max(p.x), p.y),
        };
        let mut winding = 0;
        self.index.overlapping(&ray, |i| {
            let b = &self.leaves[i];
            winding += crossings(Self::pcurve(loops, b), b.clone(), p);
        });
        winding
    }

    /// A point inside the face: the middle of the widest stretch inside it along a line of
    /// constant `v`, the lines tried placed across the loops' range of `v` as [`lines_between`]
    /// places them; or else along the line across the middle of the longest coedge. `None` where
    /// none of them finds a stretch inside.
    pub(super) fn interior_point<L: AsRef<[DomainCoedge]>>(&self, loops: &[L]) -> Option<Point2> {
        let coedges = || loops.iter().flat_map(|l| l.as_ref());
        let (lo, hi) = coedges()
            .map(|c| {
                let (from, to) = c.ends();
                super::pcurve_range_box(&c.pcurve, from, to)
            })
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))?;
        let inside = |p: &Point2| self.locate(loops, *p, 0.) == Location::Inside;
        // Loops level in `v` but for rounding have no stretch inside along any line of constant
        // `v`.
        let level = hi.y - lo.y <= rounding::of((hi - lo).length() + lo.y.abs() + hi.y.abs());
        let across = match level {
            true => None,
            false => lines_between(lo.y, hi.y)
                .filter_map(|v| self.widest_inside(loops, LineOfV(v)))
                .map(|(p, _)| p)
                .find(inside),
        };
        across.or_else(|| {
            let (longest, _) = coedges()
                .map(|c| (c, c.length()))
                .max_by(|a, b| a.1.total_cmp(&b.1))?;
            let (from, to) = longest.ends();
            let middle = Umm((from.0 + to.0) / 2.);
            let tangent = longest.pcurve.tangent(middle);
            let line = LineThrough {
                origin: longest.pcurve.point(middle).0,
                direction: Vector2::new(-tangent.y, tangent.x)
                    .try_normalize_over(f64::MIN_POSITIVE)?,
            };
            self.widest_inside(loops, line)
                .map(|(p, _)| p)
                .filter(inside)
        })
    }

    /// The middle of the widest stretch of `line` inside the face, by where it crosses the
    /// boundary, and the stretch's length.
    pub(super) fn widest_inside<L: AsRef<[DomainCoedge]>>(
        &self,
        loops: &[L],
        line: impl CrossedLine,
    ) -> Option<(Point2, f64)> {
        let mut found = Vec::new();
        line.leaves_across(&self.index, |i| {
            let b = &self.leaves[i];
            across(
                Self::pcurve(loops, b),
                b.clone(),
                &line,
                None,
                |sign, along| {
                    if let Some(along) = along {
                        found.push((along, sign));
                    }
                },
            );
        });
        found.sort_by(cmp_f64_i32);
        // Inside between two crossings where those to its right sum to other than nothing, as in
        // `locate`.
        let mut right = found.iter().map(|&(_, sign)| sign).sum::<i32>();
        let mut widest: Option<(f64, f64)> = None;
        for pair in found.windows(2) {
            right -= pair[0].1;
            let width = pair[1].0 - pair[0].0;
            if right != 0 && widest.is_none_or(|(w, _)| width > w) {
                widest = Some((width, (pair[0].0 + pair[1].0) / 2.));
            }
        }
        widest.map(|(width, along)| (line.point(along), width))
    }

    /// Each coedge with a point within `within` of `p`, by its loop and its place in the loop, and
    /// its distance from `p`.
    pub(super) fn coedges_near<L: AsRef<[DomainCoedge]>>(
        &self,
        loops: &[L],
        p: Point2,
        within: f64,
    ) -> Vec<((usize, usize), f64)> {
        let mut found: Vec<((usize, usize), f64)> = Vec::new();
        self.index.visit_within(&p, within, |i| {
            let b = &self.leaves[i];
            let distance = b.distance(Self::pcurve(loops, b), p);
            if distance > within {
                return;
            }
            match found.iter_mut().find(|(c, _)| *c == b.coedge) {
                Some((_, nearest)) => *nearest = nearest.min(distance),
                None => found.push((b.coedge, distance)),
            }
        });
        found
    }

    /// Where a loop crosses itself or another loop, or runs along either, as a loop turning back
    /// on itself does. Loops that only touch, or meet at the ends of their coedges, do not cross.
    /// Only the first found where `first` says so.
    pub(super) fn crossings<L: AsRef<[DomainCoedge]>>(
        &self,
        loops: &[L],
        first: bool,
    ) -> Vec<LoopCrossing> {
        let size = self
            .leaves
            .iter()
            .map(|b| b.leaf.aabb())
            .reduce(|a, b| a.union(&b))
            .map_or(0., |b| b.max.distance(b.min));
        let epsilon = CROSSING_SHARE * size.max(1.);
        let boxes = self
            .leaves
            .iter()
            .map(|b| b.leaf.aabb().grown(epsilon))
            .collect::<Vec<_>>();
        let mut found = Vec::new();
        self.index.pairs(&boxes, |j, i| {
            if first && !found.is_empty() || i >= j {
                return;
            }
            let next_to = self.next_to(i, j);
            let (x, y) = (&self.leaves[i], &self.leaves[j]);
            let only_where_they_join = match x.ends()[1] == y.ends()[0] {
                true => x.meets_next_only_at_its_start(y),
                false => y.meets_next_only_at_its_start(x),
            };
            if next_to && only_where_they_join {
                return;
            }
            let (px, py) = (Self::pcurve(loops, x), Self::pcurve(loops, y));
            let (cx, cy) = (Self::coedge(loops, x), Self::coedge(loops, y));
            let interior = |u: f64, coedge: &super::DomainCoedge| {
                let (a, b) = coedge.ends();
                let (lo, hi) = (a.0.min(b.0), a.0.max(b.0));
                let slack = AT_END_SHARE * (hi - lo).max(1.);
                u > lo + slack && u < hi - slack
            };
            let meets =
                crate::geometry::meet::intersections(px, x.leaf.domain, py, y.leaf.domain, epsilon);
            // Leaves next to each other meet where one ends, which is no crossing, but may still
            // run back along each other, which bounds nothing between them, as a slit does.
            found.extend(meets.iter().filter_map(|m| {
                match *m {
                    Meet::Point {
                        a,
                        b,
                        touching,
                        point,
                        ..
                    } => (!next_to && !touching && interior(a, cx) && interior(b, cy))
                        .then_some(LoopCrossing::At(crate::geometry::UVmm(point))),
                    Meet::Overlap { a, .. } => Some(LoopCrossing::Along(
                        (0..=ALONG_SAMPLES)
                            .map(|k| {
                                let u = a.0 + (a.1 - a.0) * k as f64 / ALONG_SAMPLES as f64;
                                px.point(Umm(u))
                            })
                            .collect(),
                    )),
                }
            }));
        });
        found
    }

    /// Whether leaves `i` and `j` follow one another along a loop: one ends where the other starts,
    /// as the leaves of a coedge do and a coedge's last leaf and the next one's first are moved to.
    fn next_to(&self, i: usize, j: usize) -> bool {
        let (x, y) = (&self.leaves[i], &self.leaves[j]);
        x.coedge.0 == y.coedge.0 && (x.ends()[1] == y.ends()[0] || y.ends()[1] == x.ends()[0])
    }
}

/// Up to [`MOST_LINES`] values of `v` from `lo` to `hi`: [`BETWEEN_ENDS`] of the way across, then
/// the same share of the way across each stretch the values before leave, in order of how many
/// times the range was cut to make the stretch, lower stretches first.
fn lines_between(lo: f64, hi: f64) -> impl Iterator<Item = f64> {
    let mut stretches = std::collections::VecDeque::from([(lo, hi)]);
    core::iter::from_fn(move || {
        let (a, b) = stretches.pop_front()?;
        let v = a + (b - a) * BETWEEN_ENDS;
        stretches.extend([(a, v), (v, b)]);
        Some(v)
    })
    .take(MOST_LINES)
}

/// The signed crossings of a ray along +u from `p` with leaf `b` of `pcurve`: one where it crosses
/// rising, minus one falling, counting points at `p`'s `v` as below it.
fn crossings(pcurve: &Pcurve, b: BoundaryLeaf, p: Point2) -> i32 {
    let mut total = 0;
    across(pcurve, b, &LineOfV(p.y), Some(p.x), |sign, u| {
        if u.is_none_or(|u| u > p.x) {
            total += sign;
        }
    });
    total
}

/// A line whose crossings with the boundary are found.
pub(super) trait CrossedLine {
    /// Positive to the left of the line, negative to its right, and 0 on it.
    fn left(&self, p: Point2) -> f64;
    /// How far along the line `p` is.
    fn along(&self, p: Point2) -> f64;
    /// The point `along` along the line.
    fn point(&self, along: f64) -> Point2;
    /// The part of `d` across the line, to its left.
    fn across(&self, d: Vector2) -> f64;
    /// How far along the line the chord from `s` to `e`, on either side of it, crosses it.
    fn chord_crossing(&self, s: Point2, e: Point2) -> f64;
    /// The least and greatest of [`Self::left`] and of [`Self::along`] over the box.
    fn ranges(&self, b: &Aabb<Vector2>) -> [(f64, f64); 2];
    /// Visits each leaf of `index` whose box the line may cross.
    fn leaves_across(&self, index: &Bvh<Vector2>, visit: impl FnMut(usize));
}

/// The line of constant `v` at this `v`, along +u.
#[derive(Clone, Copy, Debug)]
pub(super) struct LineOfV(pub f64);

impl CrossedLine for LineOfV {
    fn left(&self, p: Point2) -> f64 {
        p.y - self.0
    }

    fn along(&self, p: Point2) -> f64 {
        p.x
    }

    fn point(&self, along: f64) -> Point2 {
        Point2::new(along, self.0)
    }

    fn across(&self, d: Vector2) -> f64 {
        d.y
    }

    fn chord_crossing(&self, s: Point2, e: Point2) -> f64 {
        s.x + (self.0 - s.y) / (e.y - s.y) * (e.x - s.x)
    }

    fn ranges(&self, b: &Aabb<Vector2>) -> [(f64, f64); 2] {
        [(b.min.y - self.0, b.max.y - self.0), (b.min.x, b.max.x)]
    }

    fn leaves_across(&self, index: &Bvh<Vector2>, visit: impl FnMut(usize)) {
        let line = Aabb {
            min: Point2::new(f64::MIN, self.0),
            max: Point2::new(f64::MAX, self.0),
        };
        index.overlapping(&line, visit);
    }
}

/// The line through `origin` along unit `direction`, measured along from `origin`.
#[derive(Clone, Copy, Debug)]
pub(super) struct LineThrough {
    pub origin: Point2,
    pub direction: Vector2,
}

impl CrossedLine for LineThrough {
    fn left(&self, p: Point2) -> f64 {
        self.direction.perp_dot(p - self.origin)
    }

    fn along(&self, p: Point2) -> f64 {
        self.direction.dot(p - self.origin)
    }

    fn point(&self, along: f64) -> Point2 {
        self.origin + self.direction * along
    }

    fn across(&self, d: Vector2) -> f64 {
        self.direction.perp_dot(d)
    }

    fn chord_crossing(&self, s: Point2, e: Point2) -> f64 {
        let (ls, le) = (self.left(s), self.left(e));
        let (a, b) = (self.along(s), self.along(e));
        a + ls / (ls - le) * (b - a)
    }

    fn ranges(&self, b: &Aabb<Vector2>) -> [(f64, f64); 2] {
        let corners = [
            b.min,
            Point2::new(b.max.x, b.min.y),
            Point2::new(b.min.x, b.max.y),
            b.max,
        ];
        let range = |f: &dyn Fn(Point2) -> f64| {
            corners
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &c| {
                    (lo.min(f(c)), hi.max(f(c)))
                })
        };
        [range(&|p| self.left(p)), range(&|p| self.along(p))]
    }

    fn leaves_across(&self, index: &Bvh<Vector2>, visit: impl FnMut(usize)) {
        index.visit(
            |b| {
                let [(lo, hi), _] = self.ranges(b);
                lo <= 0. && hi >= 0.
            },
            visit,
        );
    }
}

/// Gives `each` the sign of each crossing of `line` by leaf `b` of `pcurve`, as in [`crossings`]
/// with `line`'s left for above, and how far along `line` it is. Past `from` along the line, where
/// there is one, a crossing wholly beyond it is given without how far along it is, and one wholly
/// behind it not at all.
fn across(
    pcurve: &Pcurve,
    b: BoundaryLeaf,
    line: &impl CrossedLine,
    from: Option<f64>,
    mut each: impl FnMut(i32, Option<f64>),
) {
    let mut stack = vec![(b, 0usize)];
    while let Some((b, depth)) = stack.pop() {
        let [(left_lo, left_hi), (along_lo, along_hi)] = line.ranges(&b.leaf.aabb());
        if left_lo > 0. || left_hi <= 0. || from.is_some_and(|x| along_hi <= x) {
            continue;
        }
        let [s, e] = b.ends();
        let sign = match (line.left(s) > 0., line.left(e) > 0.) {
            (false, true) => 1,
            (true, false) => -1,
            _ => 0,
        };
        if from.is_some_and(|x| along_lo > x) {
            each(sign, None);
            continue;
        }
        if b.steady_across(line) {
            if sign != 0 {
                each(sign, Some(b.along_at(pcurve, line)));
            }
            continue;
        }
        // Halved this far, or as straight as rounding allows, as a leaf lying along the line is,
        // the chord stands for the leaf.
        if depth >= MOST_HALVINGS || b.leaf.bounds.sag <= STRAIGHT_SHARE * b.leaf.chord() {
            if sign != 0 {
                each(sign, Some(line.chord_crossing(s, e)));
            }
            continue;
        }
        for half in b.halves(pcurve) {
            stack.push((half, depth + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry2;

    use super::super::Domain;
    use super::*;
    use crate::geometry::Circle;
    use crate::geometry::CoedgeKind;
    use crate::geometry::Curve;
    use crate::geometry::DomainCoedge;
    use crate::geometry::DomainCovertex;
    use crate::geometry::DomainLoop;
    use crate::geometry::EdgeId;
    use crate::geometry::LoopKind;

    /// How far an answer may be from its closed form, by rounding.
    const ROUNDING: f64 = 1e-12;
    /// The tolerance points are placed to, within which they are on the boundary.
    const TOLERANCE: f64 = 1e-10;

    /// A loop of `pcurves`, each an edge of its own, run backwards where `reversed`.
    fn loop_of(pcurves: Vec<Pcurve>, reversed: bool) -> DomainLoop {
        DomainLoop {
            kind: match reversed {
                true => LoopKind::Inner,
                false => LoopKind::Outer,
            },
            coedges: pcurves
                .into_iter()
                .enumerate()
                .map(|(i, pcurve)| {
                    let u = match reversed {
                        true => pcurve.span(),
                        false => 0.,
                    };
                    DomainCoedge {
                        kind: CoedgeKind::Edge {
                            edge: EdgeId(i as u64),
                            reversed,
                            range: None,
                        },
                        start: DomainCovertex {
                            uv: pcurve.point(Umm(u)).0,
                            vertex: None,
                        },
                        pcurve,
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn points_between_the_old_samples_of_two_circles_are_placed_by_the_circles() {
        let circle = |r| {
            Pcurve::new(
                Curve::Circle(Circle::full(r).expect("a positive radius")),
                golf_spaces::Rigid::IDENTITY,
            )
        };
        let domain = Domain::new(vec![
            loop_of(vec![circle(2.)], false),
            loop_of(vec![circle(1.)], true),
        ]);
        // Half way between two of the 32 samples of each circle.
        let angle = std::f64::consts::PI / 32.;
        let at = |r: f64| Point2::new(r * real::cos(angle), r * real::sin(angle));
        for (p, expected) in [
            (at(1.999), Location::Inside),
            (at(2.), Location::On),
            (at(2.001), Location::Outside),
            (at(0.999), Location::Outside),
            (at(1.), Location::On),
            (at(1.001), Location::Inside),
            (Point2::new(-3., 2.), Location::Outside),
            (Point2::new(0., 0.), Location::Outside),
            (Point2::new(1.5, 0.), Location::Inside),
        ] {
            assert_eq!(
                domain.locate(crate::geometry::UVmm(p), TOLERANCE),
                expected,
                "{p:?}"
            );
        }
    }

    #[test]
    fn a_nurbs_arch_is_crossed_twice_and_touched_at_its_top() {
        let arch = crate::nurbs::Spline::bezier(vec![
            Point2::new(-1., 0.),
            Point2::new(0., 2.),
            Point2::new(1., 0.),
        ])
        .expect("a quadratic");
        let arch = Pcurve::new(
            Curve::Nurbs(crate::geometry::NurbsCurve::new(arch).expect("a valid curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let (line, isometry) =
            crate::geometry::Line::between(&Point2::new(1., 0.), &Point2::new(-1., 0.))
                .expect("the ends differ");
        let base = Pcurve::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        );
        let domain = Domain::new(vec![loop_of(vec![arch, base], false)]);
        for (p, expected) in [
            (Point2::new(-2., 0.5), Location::Outside),
            (Point2::new(0., 0.5), Location::Inside),
            (Point2::new(0., 0.99999), Location::Inside),
            (Point2::new(0., 1.), Location::On),
            (Point2::new(-2., 1.), Location::Outside),
            (Point2::new(0., 1.00001), Location::Outside),
            (Point2::new(0., 0.), Location::On),
        ] {
            assert_eq!(
                domain.locate(crate::geometry::UVmm(p), TOLERANCE),
                expected,
                "{p:?}"
            );
        }
    }

    #[test]
    fn an_interior_point_is_inside_the_nurbs_arch_whose_ends_are_level() {
        let arch = crate::nurbs::Spline::bezier(vec![
            Point2::new(-1., 0.),
            Point2::new(0., 2.),
            Point2::new(1., 0.),
        ])
        .expect("a quadratic");
        let arch = Pcurve::new(
            Curve::Nurbs(crate::geometry::NurbsCurve::new(arch).expect("a valid curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let (line, isometry) =
            crate::geometry::Line::between(&Point2::new(1., 0.), &Point2::new(-1., 0.))
                .expect("the ends differ");
        let base = Pcurve::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        );
        let domain = Domain::new(vec![loop_of(vec![arch, base], false)]);
        let p = domain.interior_point().expect("the arch has an inside");
        assert_eq!(domain.locate(p, TOLERANCE), Location::Inside, "{p:?}");
    }

    #[test]
    fn an_interior_point_of_a_thin_arch_whose_ends_differ_by_rounding_is_clear_of_its_base() {
        // The arc is of the circle about the origin of radius 5, over the line `v = 4.97494`, and
        // its ends differ in `v` by 1e-15: level for its bulge of 0.025.
        let low = (25. - 0.25_f64).sqrt();
        let (start, end) = (Point2::new(-0.5, low), Point2::new(0.5, low + 1e-15));
        let (circle, isometry) =
            Circle::through(&start, &Point2::new(0., 5.), &end).expect("three points on a circle");
        let arc = Pcurve::new(
            Curve::Circle(circle),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        );
        let (line, isometry) =
            crate::geometry::Line::between(&end, &start).expect("the ends differ");
        let base = Pcurve::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        );
        let domain = Domain::new(vec![loop_of(vec![arc, base], false)]);
        let interior = domain.interior().expect("the lens has an inside");
        assert!(interior.clearance > 1e-3, "{interior:?}");
    }

    #[test]
    fn an_interior_point_is_half_way_across_the_widest_stretch_of_a_ring() {
        let circle = |r| {
            Pcurve::new(
                Curve::Circle(Circle::full(r).expect("a positive radius")),
                golf_spaces::Rigid::IDENTITY,
            )
        };
        // Either loop first, the line through a circle's first leaf crosses the ring four times,
        // and the point is half way across one of its two stretches inside, as wide as each other.
        for hole_first in [false, true] {
            let mut loops = vec![
                loop_of(vec![circle(2.)], false),
                loop_of(vec![circle(1.)], true),
            ];
            if hole_first {
                loops.reverse();
            }
            let domain = Domain::new(loops);
            let p = domain.interior_point().expect("the ring has an inside").0;
            assert_eq!(
                domain.locate(crate::geometry::UVmm(p), TOLERANCE),
                Location::Inside,
                "{p:?}"
            );
            let (inner, outer) = ((1. - p.y * p.y).sqrt(), (4. - p.y * p.y).sqrt());
            assert!(
                (p.x.abs() - (inner + outer) / 2.).abs() <= ROUNDING,
                "{p:?}"
            );
        }
    }

    #[test]
    fn a_sliver_between_a_sinusoid_and_the_level_line_through_its_ends_winds_anticlockwise() {
        // A region of a cylinder's face cut by a section: the sinusoid dips 0.1 below the line of
        // constant `v` through its ends, along which the loop runs back.
        const TOP: f64 = 100.1349219725039;
        let sinusoid = crate::geometry::Sinusoid::new(
            Vector2::new(0.9005866737314434, 0.),
            Vector2::new(0., -1.8242179757533001),
            Vector2::new(0., -0.6164831007146774),
            0.32748606317507034,
            1.9902782404397081,
        )
        .expect("the sinusoid's span is positive");
        // Each coedge starts where the section's graph has its node, which is a rounding away from
        // its pcurve's end.
        let coedge = |curve: Curve<Vector2>,
                      at: Vector2,
                      reversed: bool,
                      range: (f64, f64),
                      start: Point2| {
            let pcurve = Pcurve::new(
                curve,
                golf_spaces::Rigid::new(Isometry2::new(at, 0.)).expect("finite pcurve placement"),
            );
            DomainCoedge {
                kind: CoedgeKind::Edge {
                    edge: EdgeId(u64::from(reversed)),
                    reversed,
                    range: Some((Umm(range.0), Umm(range.1))),
                },
                pcurve,
                start: DomainCovertex {
                    uv: start,
                    vertex: None,
                },
            }
        };
        let coedges = vec![
            coedge(
                Curve::Sinusoid(sinusoid),
                Vector2::new(20.702240463251027, 101.95913994825716),
                false,
                (0., 1.9902782404397081),
                Point2::new(20.702240463251066, TOP),
            ),
            coedge(
                Curve::Line(
                    crate::geometry::Line::new(17.27875959474386).expect("the length is positive"),
                ),
                Vector2::new(5.759586531581286, TOP),
                true,
                (14.942653931669778, 16.735071992027432),
                Point2::new(22.49465852360872, TOP),
            ),
        ];
        let domain = Domain::new(vec![DomainLoop {
            kind: LoopKind::Outer,
            coedges: coedges.clone(),
        }]);
        let p = domain.interior_point().expect("the sliver has an inside");
        assert_eq!(domain.locate(p, 0.), Location::Inside, "{p:?}");
        assert_eq!(loop_winding(&coedges), Some(1));
    }

    #[test]
    fn a_slice_s_shortest_coedge_is_its_arc_by_the_arc_s_length() {
        // A slice of the unit disc 0.5 rad across: two radii of length 1 and an arc of 0.5,
        // whose leaves' chords add up to less.
        const ARC: f64 = 0.5;
        let line = |a: Point2, b: Point2| {
            let (line, isometry) = crate::geometry::Line::between(&a, &b).expect("the ends differ");
            Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
            )
        };
        let end = Point2::new(real::cos(ARC), real::sin(ARC));
        let arc = Pcurve::new(
            Curve::Circle(Circle::new(1., ARC).expect("a positive radius")),
            golf_spaces::Rigid::IDENTITY,
        );
        let domain = Domain::new(vec![loop_of(
            vec![
                line(Point2::ZERO, Point2::new(1., 0.)),
                arc,
                line(end, Point2::ZERO),
            ],
            false,
        )]);
        let interior = domain.interior().expect("the slice has an inside");
        assert_eq!(interior.shortest_coedge, ARC);
    }

    #[test]
    fn a_coedge_s_length_is_its_pcurve_s_between_its_ends() {
        /// How far an integrated length may be from its closed form, by the rule's error.
        const INTEGRATED_LENGTH: f64 = 1e-12;
        // The parabola v = u² from u = -1 to 1, as a quadratic Bézier curve.
        let parabola = crate::nurbs::Spline::bezier(vec![
            Point2::new(-1., 1.),
            Point2::new(0., -1.),
            Point2::new(1., 1.),
        ])
        .expect("a quadratic");
        let expected = 5f64.sqrt() + real::asinh(2.) / 2.;
        let coedges = loop_of(
            vec![Pcurve::new(
                Curve::Nurbs(crate::geometry::NurbsCurve::new(parabola).expect("a valid curve")),
                golf_spaces::Rigid::IDENTITY,
            )],
            true,
        )
        .coedges;
        let length = coedges[0].length();
        assert!(
            (length - expected).abs() <= INTEGRATED_LENGTH,
            "{length} against {expected}"
        );
        // A line's part from 1 to 3 of its `u`, run backwards.
        let mut line = loop_of(
            vec![Pcurve::new(
                Curve::Line(crate::geometry::Line::new(5.).expect("the length is positive")),
                golf_spaces::Rigid::new(Isometry2::new(Vector2::new(1., 2.), 0.5))
                    .expect("finite pcurve placement"),
            )],
            true,
        )
        .coedges;
        line[0].kind = CoedgeKind::Edge {
            edge: EdgeId(0),
            reversed: true,
            range: Some((Umm(1.), Umm(3.))),
        };
        assert_eq!(line[0].length(), 2.);
    }

    /// A ring between circles of radius 2 and 1 about the origin.
    fn ring() -> Domain {
        let circle = |r| {
            Pcurve::new(
                Curve::Circle(Circle::full(r).expect("a positive radius")),
                golf_spaces::Rigid::IDENTITY,
            )
        };
        Domain::new(vec![
            loop_of(vec![circle(2.)], false),
            loop_of(vec![circle(1.)], true),
        ])
    }

    #[test]
    fn the_widest_stretch_along_a_line_across_a_ring_is_found_at_any_angle() {
        let domain = ring();
        // Clear of the hole: one stretch, between the outer circle's two crossings.
        let (p, width) = domain
            .widest_along(crate::geometry::UVmm::new(1.5, 0.), Vector2::new(0., 1.))
            .expect("the line crosses the ring");
        let half = (4f64 - 1.5 * 1.5).sqrt();
        assert!((width - 2. * half).abs() <= ROUNDING, "{width}");
        assert!(p.0.distance(Point2::new(1.5, 0.)) <= ROUNDING, "{p:?}");
        // Through the hole along a diagonal: two stretches each 1 long, the middle of one taken.
        let (p, width) = domain
            .widest_along(crate::geometry::UVmm::new(0.5, 0.5), Vector2::new(3., 3.))
            .expect("the line crosses the ring");
        assert!((width - 1.).abs() <= ROUNDING, "{width}");
        assert!((p.0.length() - 1.5).abs() <= ROUNDING, "{p:?}");
        assert!((p.0.x - p.0.y).abs() <= ROUNDING, "{p:?}");
        assert_eq!(
            domain.widest_along(crate::geometry::UVmm::new(3., 0.), Vector2::new(0., 1.)),
            None
        );
        assert_eq!(
            domain.widest_along(crate::geometry::UVmm::new(1.5, 0.), Vector2::ZERO),
            None
        );
    }

    #[test]
    fn the_coedges_near_a_point_are_those_within_the_distance_asked() {
        let domain = ring();
        let near = |x: f64, within: f64| {
            let mut found = domain.coedges_near(crate::geometry::UVmm::new(x, 0.), within);
            found.sort_by_key(|&(c, _)| c);
            found
        };
        let between = near(1.5, 0.6);
        assert_eq!(
            between.iter().map(|&(c, _)| c).collect::<Vec<_>>(),
            vec![(0, 0), (1, 0)]
        );
        assert!(
            between.iter().all(|&(_, d)| (d - 0.5).abs() <= ROUNDING),
            "{between:?}"
        );
        assert_eq!(near(1.5, 0.4), Vec::new());
        let by_hole = near(1.2, 0.5);
        assert_eq!(by_hole.len(), 1, "{by_hole:?}");
        assert_eq!(by_hole[0].0, (1, 0));
        assert!((by_hole[0].1 - 0.2).abs() <= ROUNDING, "{by_hole:?}");
    }

    #[test]
    fn a_polyline_face_places_points_at_a_tolerance_of_zero() {
        let square = Pcurve::new(
            Curve::Polyline(
                crate::geometry::Polyline::new(vec![
                    Point2::new(0., 0.),
                    Point2::new(2., 0.),
                    Point2::new(2., 2.),
                    Point2::new(0., 2.),
                    Point2::new(0., 0.),
                ])
                .expect("the corners are apart"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let domain = Domain::new(vec![loop_of(vec![square], false)]);
        for (p, expected) in [
            (Point2::new(1., 0.), Location::On),
            (Point2::new(2., 2.), Location::On),
            (Point2::new(0., 1.5), Location::On),
            (Point2::new(1., 1.), Location::Inside),
            (Point2::new(1., 1e-12), Location::Inside),
            (Point2::new(1., -1e-12), Location::Outside),
            (Point2::new(3., 1.), Location::Outside),
        ] {
            assert_eq!(
                domain.locate(crate::geometry::UVmm(p), 0.),
                expected,
                "{p:?}"
            );
        }
    }

    #[test]
    fn a_ray_between_two_coedges_ends_a_rounding_apart_crosses_the_loop_once() {
        let line = |a: Point2, b: Point2| {
            let (line, isometry) = crate::geometry::Line::between(&a, &b).expect("the ends differ");
            Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
            )
        };
        // A square whose right side is two coedges, the lower ending just short of the upper's
        // start.
        let short = 1. - 4. * f64::EPSILON;
        let corners = [
            Point2::new(0., 0.),
            Point2::new(2., 0.),
            Point2::new(2., short),
            Point2::new(2., 1.),
            Point2::new(2., 2.),
            Point2::new(0., 2.),
        ];
        let pcurves = vec![
            line(corners[0], corners[1]),
            line(corners[1], corners[2]),
            line(corners[3], corners[4]),
            line(corners[4], corners[5]),
            line(corners[5], corners[0]),
        ];
        let below = pcurves[1].point(Umm(pcurves[1].span())).0.y;
        assert!(below < 1., "the lower coedge ends at {below}");
        let domain = Domain::new(vec![loop_of(pcurves, false)]);
        for (p, expected) in [
            (Point2::new(-1., below), Location::Outside),
            (Point2::new(1., below), Location::Inside),
            (Point2::new(3., below), Location::Outside),
        ] {
            assert_eq!(
                domain.locate(crate::geometry::UVmm(p), 0.),
                expected,
                "{p:?}"
            );
        }
    }

    #[test]
    fn a_ray_level_with_where_two_leaves_of_a_cut_coedge_meet_crosses_it_once() {
        // A cubic that rises as it weaves, its coedge starting and ending inside leaves of the
        // curve, closed by a line back down. Worked out again, the curve's points where its leaves
        // meet can differ from the leaves' ends by rounding.
        let bulge = crate::nurbs::Spline::bezier(vec![
            Point2::new(2.76, 0.38),
            Point2::new(0.65, 1.28),
            Point2::new(1.05, 2.01),
            Point2::new(1.44, 3.1),
        ])
        .expect("a cubic");
        let bulge = Pcurve::new(
            Curve::Nurbs(crate::geometry::NurbsCurve::new(bulge).expect("a valid curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        for (lo, hi) in [(0.1, 0.76), (0.11, 0.89), (0.06, 0.98)] {
            let (start, end) = (bulge.point(Umm(lo)).0, bulge.point(Umm(hi)).0);
            let (line, isometry) = crate::geometry::Line::between(&end, &start).expect("apart");
            let back = Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
            );
            let coedge = |edge, pcurve: Pcurve, range: Option<(f64, f64)>, start| DomainCoedge {
                kind: CoedgeKind::Edge {
                    edge: EdgeId(edge),
                    reversed: false,
                    range: range.map(|(a, b)| (Umm(a), Umm(b))),
                },
                start: DomainCovertex {
                    uv: start,
                    vertex: None,
                },
                pcurve,
            };
            let loops = [vec![
                coedge(0, bulge.clone(), Some((lo, hi)), start),
                coedge(1, back, None, end),
            ]];
            let boundary = Boundary::new(&loops);
            let leaves = boundary
                .leaves
                .iter()
                .filter(|b| b.coedge == (0, 0))
                .collect::<Vec<_>>();
            assert!(leaves.len() > 2, "{} leaves over {lo}..{hi}", leaves.len());
            for pair in leaves.windows(2) {
                let joint = pair[0].leaf.ends[1];
                assert_eq!(joint, pair[1].leaf.ends[0], "over {lo}..{hi}");
                let p = Point2::new(-10., joint.y);
                assert_eq!(boundary.winding(&loops, p), 0, "{p:?} over {lo}..{hi}");
            }
        }
    }

    /// A loop of lines through `corners` in order, back to the first: outer, or a hole where
    /// `hole`, its corners then given clockwise.
    fn polygon(corners: &[[f64; 2]], hole: bool) -> DomainLoop {
        let at = |k: usize| Point2::new(corners[k][0], corners[k][1]);
        let n = corners.len();
        let lines = (0..n)
            .map(|k| {
                let (line, isometry) = crate::geometry::Line::between(&at(k), &at((k + 1) % n))
                    .expect("the ends differ");
                Pcurve::new(
                    Curve::Line(line),
                    golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
                )
            })
            .collect::<Vec<_>>();
        let mut l = loop_of(lines, false);
        if hole {
            l.kind = LoopKind::Inner;
        }
        l
    }

    #[test]
    fn a_rectangles_interior_is_kept_with_its_clearance_and_shortest_side() {
        let domain = Domain::new(vec![polygon(
            &[[0., 0.], [4., 0.], [4., 0.5], [0., 0.5]],
            false,
        )]);
        let interior = domain.interior().expect("the rectangle has an inside");
        // On the line of constant `v` part way up a side, half way along it.
        let v = 0.5 * BETWEEN_ENDS;
        assert!(
            interior.point.0.distance(Point2::new(2., v)) <= ROUNDING,
            "{interior:?}"
        );
        assert!((interior.clearance - v).abs() <= ROUNDING, "{interior:?}");
        assert_eq!(interior.shortest_coedge, 0.5);
        assert_eq!(domain.interior(), Some(interior));
    }

    #[test]
    fn loops_cross_where_they_pass_through_each_other_or_turn_back_along_themselves() {
        let crossing = |loops: Vec<DomainLoop>| Domain::new(loops).loops_cross();
        let square = [[0., 0.], [2., 0.], [2., 2.], [0., 2.]];
        assert!(!crossing(vec![polygon(&square, false)]));
        // A figure of eight, its sides crossing at (1, 1).
        assert!(crossing(vec![polygon(
            &[[0., 0.], [2., 2.], [2., 0.], [0., 2.]],
            false
        )]));
        // A slit: the loop runs down from (1, 2) to (1, 1) and back.
        let slit = [
            [0., 0.],
            [2., 0.],
            [2., 2.],
            [1., 2.],
            [1., 1.],
            [1., 2.],
            [0., 2.],
        ];
        assert!(crossing(vec![polygon(&slit, false)]));
        // A hole whose corner is on the outer loop's side touches it there without crossing.
        let touching = [[1., 0.], [0.5, 1.], [1.5, 1.]];
        assert!(!crossing(vec![
            polygon(&square, false),
            polygon(&touching, true)
        ]));
        // A hole reaching past the outer loop crosses it.
        let past = [[1., 1.], [1., 1.5], [3., 1.5], [3., 1.]];
        assert!(crossing(vec![
            polygon(&square, false),
            polygon(&past, true)
        ]));
    }

    #[test]
    fn loops_cross_at_the_points_where_they_pass_through_each_other() {
        let at = |loops: Vec<DomainLoop>| {
            let mut found = Domain::new(loops)
                .loop_crossings()
                .into_iter()
                .map(|c| match c {
                    LoopCrossing::At(uv) => [uv.0.x, uv.0.y],
                    LoopCrossing::Along(_) => panic!("the loops cross at points"),
                })
                .collect::<Vec<_>>();
            found.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
            found
        };
        let square = [[0., 0.], [2., 0.], [2., 2.], [0., 2.]];
        assert_eq!(at(vec![polygon(&square, false)]), Vec::<[f64; 2]>::new());
        assert_eq!(
            at(vec![polygon(
                &[[0., 0.], [2., 2.], [2., 0.], [0., 2.]],
                false
            )]),
            vec![[1., 1.]]
        );
        let past = [[1., 1.], [1., 1.5], [3., 1.5], [3., 1.]];
        assert_eq!(
            at(vec![polygon(&square, false), polygon(&past, true)]),
            vec![[2., 1.], [2., 1.5]]
        );
        // A slit from (1, 2) down to (1, 1) and back: a stretch along itself, from one end of it
        // to the other.
        let slit = [
            [0., 0.],
            [2., 0.],
            [2., 2.],
            [1., 2.],
            [1., 1.],
            [1., 2.],
            [0., 2.],
        ];
        let along = Domain::new(vec![polygon(&slit, false)]).loop_crossings();
        let [LoopCrossing::Along(points)] = along.as_slice() else {
            panic!("the slit runs along itself once: {along:?}");
        };
        let mut ends = [points[0].0.y, points[points.len() - 1].0.y];
        ends.sort_by(f64::total_cmp);
        assert_eq!((points.iter().all(|p| p.0.x == 1.), ends), (true, [1., 2.]));
    }

    #[test]
    fn a_point_s_placement_is_its_distance_to_the_nearer_circle_of_a_ring_inside_or_out() {
        let circle = |r| {
            Pcurve::new(
                Curve::Circle(Circle::full(r).expect("a positive radius")),
                golf_spaces::Rigid::IDENTITY,
            )
        };
        let domain = Domain::new(vec![
            loop_of(vec![circle(2.)], false),
            loop_of(vec![circle(1.)], true),
        ]);
        let at = |r: f64, angle: f64| {
            crate::geometry::UVmm(Point2::new(r * real::cos(angle), r * real::sin(angle)))
        };
        let close = |got: Placement, expected: Placement| match (got, expected) {
            (Placement::Inside(a), Placement::Inside(b))
            | (Placement::Outside(a), Placement::Outside(b)) => (a - b).abs() <= ROUNDING,
            (a, b) => a == b,
        };
        for (r, angle, expected) in [
            (1.25, 0.3, Placement::Inside(0.25)),
            (1.75, 2.1, Placement::Inside(0.25)),
            (2.5, 4.0, Placement::Outside(0.5)),
            (0.25, 1.0, Placement::Outside(0.75)),
            (2., 0.7, Placement::On),
            (1., 5.5, Placement::On),
        ] {
            let got = domain.placement(at(r, angle), TOLERANCE);
            assert!(close(got, expected), "{r} at {angle}: {got:?}");
        }
    }

    #[test]
    fn a_point_s_placement_against_a_nurbs_arch_is_its_distance_to_the_arch_itself() {
        let arch = crate::nurbs::Spline::bezier(vec![
            Point2::new(-1., 0.),
            Point2::new(0., 2.),
            Point2::new(1., 0.),
        ])
        .expect("a quadratic");
        let arch = Pcurve::new(
            Curve::Nurbs(crate::geometry::NurbsCurve::new(arch).expect("a valid curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let (line, isometry) =
            crate::geometry::Line::between(&Point2::new(1., 0.), &Point2::new(-1., 0.))
                .expect("the ends differ");
        let base = Pcurve::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        );
        let domain = Domain::new(vec![loop_of(vec![arch, base], false)]);
        let place = |p| domain.placement(crate::geometry::UVmm(p), TOLERANCE);
        // The arch reaches v = 1 at u = 0; its control point at 2 is not on it.
        assert_eq!(place(Point2::new(0., 1.5)), Placement::Outside(0.5));
        assert_eq!(place(Point2::new(0., 0.75)), Placement::Inside(0.25));
    }

    #[test]
    fn a_line_along_a_straight_edge_through_a_map_level_to_rounding_is_crossed_without_halving() {
        // A square whose bottom edge runs through a map, so its leaves are estimated, and is
        // turned by 1e-16, so its ends differ in `v` by rounding.
        let (line, isometry) =
            crate::geometry::Line::between(&Point2::new(0., 0.), &Point2::new(4., 4e-16))
                .expect("the ends are apart");
        let map =
            crate::nurbs::Spline::bezier([0., 3., 4.].map(golf_spaces::Vector1::new).to_vec())
                .expect("a quadratic");
        let bottom = Pcurve::new(
            Curve::Mapped(
                crate::geometry::Mapped::new(Curve::Line(line), map).expect("the map is in range"),
            ),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        );
        let side = |a: (f64, f64), b: (f64, f64)| {
            let (line, isometry) =
                crate::geometry::Line::between(&Point2::new(a.0, a.1), &Point2::new(b.0, b.1))
                    .expect("the ends are apart");
            Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
            )
        };
        let domain = Domain::new(vec![loop_of(
            vec![
                bottom,
                side((4., 4e-16), (4., 4.)),
                side((4., 4.), (0., 4.)),
                side((0., 4.), (0., 0.)),
            ],
            false,
        )]);
        let p = domain.interior_point().expect("the square has an inside");
        assert_eq!(domain.locate(p, 0.), Location::Inside);
        // A line between the bottom edge's ends in `v`, along it: its leaves straddle the line all
        // the way along and never rise or fall steadily, but are straight however fast the map
        // runs along them, so are taken as their chords rather than halved without end.
        let boundary = Boundary::new(&domain.loops);
        let mut found = Vec::new();
        for b in &boundary.leaves {
            across(
                Boundary::pcurve(&domain.loops, b),
                b.clone(),
                &LineOfV(2e-16),
                None,
                |sign, u| {
                    if let Some(u) = u {
                        found.push((u, sign));
                    }
                },
            );
        }
        let signs = found.iter().map(|&(_, sign)| sign).sum::<i32>();
        assert_eq!(signs, 0, "{found:?}");
    }

    #[test]
    fn a_loop_whose_first_edge_is_level_but_for_rounding_winds_the_way_it_runs() {
        // A rectangle of a file's, run clockwise, whose top and bottom edges are turned by 6e-17
        // and so rise by rounding: a line through the first edge's span of `v` would run along it.
        let line = |angle: f64, at: (f64, f64), length: f64| {
            Pcurve::new(
                Curve::Line(crate::geometry::Line::new(length).expect("the length is positive")),
                golf_spaces::Rigid::new(Isometry2::new(Vector2::new(at.0, at.1), angle))
                    .expect("finite pcurve placement"),
            )
        };
        let (across, up) = (5.551115123125784e-17, core::f64::consts::FRAC_PI_2);
        let width = 9.237604307034012;
        // Each edge with whether the loop runs along it backwards.
        let edges = [
            (
                line(across, (-4.618802153517011, 6.999999999999998), width),
                false,
            ),
            (line(up, (4.618802153516999, 0.), 7.), true),
            (line(across, (-4.618802153517012, 0.), width), true),
            (
                line(up, (-4.618802153517013, -1.7763568394002505e-15), 7.),
                false,
            ),
        ];
        let coedges = edges
            .into_iter()
            .enumerate()
            .map(|(i, (pcurve, reversed))| {
                let u = if reversed { pcurve.span() } else { 0. };
                DomainCoedge {
                    kind: CoedgeKind::Edge {
                        edge: EdgeId(i as u64),
                        reversed,
                        range: None,
                    },
                    start: DomainCovertex {
                        uv: pcurve.point(Umm(u)).0,
                        vertex: None,
                    },
                    pcurve,
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(loop_winding(&coedges), Some(-1));
    }
}
