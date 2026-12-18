/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Where the two parts' faces cross, and where that splits their edges.

mod events;

use core::f64::consts::FRAC_PI_2;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_core::geometry::EdgeBounds;
use golf_core::geometry::FaceGeometry;
use golf_core::geometry::Pcurve;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::SpaceCurveRef;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::Ranged;
use golf_core::geometry::meet::intersections;
use golf_core::geometry::meet::placed;
use golf_core::intersect::CurveSurfaceMeeting;
use golf_core::intersect::Meeting;
use golf_core::part::PartView;
use golf_core::part::VertexKey;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::FaceId;
use super::OperandEdge;
use super::mapping::EdgeAlong;
use super::mapping::Mapping;
use super::mapping::VertexMatch;
use super::tolerances::Own;
use super::tolerances::Owns;
use super::tolerances::Tolerances;
use crate::OpError;
use crate::assemble::adjacent_cells;
use crate::curves::Uncertainty;
use crate::curves::pcurve_covers_edge;
use crate::curves::pcurve_on;
use crate::curves::pcurve_over;

/// The result's points: the operands' vertices, then the ends of the sections, each point once.
pub(crate) struct Points {
    pub points: Vec<Point3>,
    /// Original corners and active subdivisions, once all cuts are known.
    fixed: HashSet<usize>,
    /// How near another point must be to each point to be it: the reach of its own entity's
    /// tolerance.
    reach: Vec<f64>,
    /// The furthest a point merged into each point was from it, and the largest tolerance of the
    /// entities merged there.
    spread: Vec<f64>,
    own: Vec<f64>,
    /// The least maximum of the entities merged at each point.
    most: Vec<f64>,
    tolerances: Tolerances,
    /// The points by the cell of the grid that they are in.
    cells: HashMap<[i64; 3], Vec<usize>>,
    /// Points found to be one after they were made, each to the one it was joined to, and how far
    /// the points joined at each are from it at most.
    joined: RefCell<(HashMap<usize, usize>, HashMap<usize, f64>)>,
    /// The width of a cell: at least the reach of every point and of every search so far, so a
    /// search looks only in the cells next to its own.
    width: f64,
}

impl Points {
    pub fn new(tolerances: Tolerances) -> Self {
        Self {
            points: Vec::new(),
            fixed: HashSet::new(),
            reach: Vec::new(),
            spread: Vec::new(),
            own: Vec::new(),
            most: Vec::new(),
            tolerances,
            cells: HashMap::new(),
            width: tolerances.merge(),
            joined: RefCell::new((HashMap::new(), HashMap::new())),
        }
    }

    /// The point `n` is one with: itself, or the lowest of those it was joined to.
    pub fn root(&self, mut n: usize) -> usize {
        let joined = self.joined.borrow();
        while let Some(&up) = joined.0.get(&n) {
            n = up;
        }
        n
    }

    pub(super) fn compatible(&self, a: usize, b: usize) -> bool {
        let (a, b) = (self.root(a), self.root(b));
        a == b || !self.fixed.contains(&a) || !self.fixed.contains(&b)
    }

    /// Makes points `a` and `b` one, at the lower of their roots.
    pub fn join(&self, a: usize, b: usize) {
        let (ra, rb) = (self.root(a), self.root(b));
        self.join_under(ra.max(rb), ra.min(rb));
    }

    /// [`Self::join`], with `keep`'s point the one they are made.
    pub fn join_into(&self, a: usize, keep: usize) {
        let (ra, rk) = (self.root(a), self.root(keep));
        self.join_under(ra, rk);
    }

    /// Puts root `high` under root `low`.
    fn join_under(&self, high: usize, low: usize) {
        if self.fixed.contains(&high) && !self.fixed.contains(&low) {
            self.join_under(low, high);
            return;
        }
        if high == low || !self.compatible(high, low) {
            return;
        }
        self.combine(high, low);
    }
    fn combine(&self, high: usize, low: usize) {
        let mut joined = self.joined.borrow_mut();
        // The points joined to `high` are within its spread of it, so that far further from `low`.
        let spread = joined.1.get(&high).copied().unwrap_or(0.);
        let reach =
            (self.points[high] - self.points[low]).length() + self.tolerance(high).max(spread);
        joined.0.insert(high, low);
        let at = joined.1.entry(low).or_insert(0.);
        *at = at.max(reach);
    }

    /// The tolerance the point that `n` is one with needs, with the points joined to it.
    pub fn joined_tolerance(&self, n: usize) -> f64 {
        let root = self.root(n);
        let joined = self.joined.borrow();
        self.tolerance(root)
            .max(joined.1.get(&root).copied().unwrap_or(0.))
    }

    fn cell(&self, p: &Point3) -> [i64; 3] {
        [0, 1, 2].map(|k| (p[k] / self.width).floor() as i64)
    }

    /// Makes the cells at least `reach` wide, at least doubling their width when it changes.
    fn widen(&mut self, reach: f64) {
        if reach <= self.width {
            return;
        }
        self.width = reach.max(2. * self.width);
        self.cells = (0..self.points.len()).fold(HashMap::new(), |mut cells, n| {
            cells
                .entry(self.cell(&self.points[n]))
                .or_insert_with(Vec::new)
                .push(n);
            cells
        });
    }

    /// The point within the merging distance of `p`, made where there is none.
    pub fn id(&mut self, p: Point3) -> usize {
        self.id_within(p, Own::of(0.))
    }

    /// The nearest point that `p`, of an entity with tolerance `own`, is within the reach of either
    /// of, but no further than either's maximum; made where there is none.
    pub fn id_within(&mut self, p: Point3, own: Own) -> usize {
        let reach = self.tolerances.reach(own);
        self.widen(reach);
        let [x, y, z] = self.cell(&p);
        let mut best: Option<(f64, usize)> = None;
        for i in adjacent_cells(x) {
            for j in adjacent_cells(y) {
                for k in adjacent_cells(z) {
                    for &n in self.cells.get(&[i, j, k]).into_iter().flatten() {
                        let d = (self.points[n] - p).length();
                        let within = reach
                            .max(self.reach[n])
                            .min(own.most.min(self.most[n]).max(self.tolerances.base()));
                        if d <= within && best.is_none_or(|(b, _)| d < b) {
                            best = Some((d, n));
                        }
                    }
                }
            }
        }
        match best {
            Some((d, n)) => {
                self.spread[n] = self.spread[n].max(d);
                self.own[n] = self.own[n].max(own.tolerance);
                self.most[n] = self.most[n].min(own.most);
                self.grow_joined(n);
                n
            }
            None => {
                let n = self.points.len();
                self.points.push(p);
                self.reach.push(reach);
                self.spread.push(0.);
                self.own.push(own.tolerance);
                self.most.push(own.most);
                let cell = self.cell(&p);
                self.cells.entry(cell).or_default().push(n);
                n
            }
        }
    }

    /// Records that a curve which ends at point `n` passes `distance` from it there.
    fn reached(&mut self, n: usize, distance: f64) {
        self.spread[n] = self.spread[n].max(distance);
        self.grow_joined(n);
    }

    /// Grows the spread of each point that `n` is joined under to hold `n`'s tolerance after it
    /// grew.
    fn grow_joined(&mut self, n: usize) {
        let (links, spreads) = self.joined.get_mut();
        let mut child = n;
        while let Some(&up) = links.get(&child) {
            let reach = (self.points[child] - self.points[up]).length()
                + (self.own[child] + self.spread[child])
                    .max(spreads.get(&child).copied().unwrap_or(0.));
            let at = spreads.entry(up).or_insert(0.);
            if *at >= reach {
                break;
            }
            *at = reach;
            child = up;
        }
    }

    /// The tolerance point `n` needs: the largest of the entities merged there, and how far from it
    /// any was.
    pub fn tolerance(&self, n: usize) -> f64 {
        self.own[n] + self.spread[n]
    }

    /// Whether points `a` and `b` are within the merging distance, either's tolerance or
    /// `tolerance`, that of a curve through both, of each other.
    pub fn near(&self, a: usize, b: usize, tolerance: f64) -> bool {
        self.compatible(a, b)
            && (self.points[a] - self.points[b]).length()
                <= self
                    .tolerance(a)
                    .max(self.tolerance(b))
                    .max(self.tolerances.merge())
                    .max(tolerance)
    }
}

/// Shares of the way along a piece at which it is compared with the point as far from its other
/// end, to tell one that runs out and back along itself.
const DOUBLED_SHARES: [f64; 3] = [0.125, 0.25, 0.375];

/// What a section runs along.
#[derive(Clone, Debug)]
pub(crate) enum SectionCurve {
    /// A new curve where two faces cross, from `u = 0` to its span.
    New(Arc<SpaceCurve>),
    /// Part of an edge of one operand that lies on a face of the other.
    Edge(OperandEdge),
}

/// A curve along which a face is cut.
#[derive(Clone, Debug)]
pub(crate) struct Section {
    pub curve: SectionCurve,
    /// In the curve's `u`, increasing.
    pub range: (f64, f64),
    /// The points at the start and end of the range; the same for a closed section.
    pub ends: [usize; 2],
    pub closed: bool,
    /// The faces it cuts, each with the face of the other operand it comes from, and its pcurve
    /// on the face it cuts, sharing the curve's `u`.
    pub cuts: Vec<(FaceId, FaceId, Pcurve)>,
    /// The tolerance its edge needs: the operation's, or what was measured where larger.
    pub tolerance: f64,
    /// Whether the faces only touch along it, rather than crossing there: it separates nothing.
    pub touching: bool,
    /// Where it bounds the part of the faces that are one surface, within the tolerance: how far
    /// the first face is from the second's surface along it
    /// ([`golf_core::intersect::Segment::apart`]).
    pub apart: Option<f64>,
}

impl Section {
    /// The section in parts between `cuts`, parameters inside its range and the points there, in
    /// increasing order.
    pub fn parts(&self, cuts: impl IntoIterator<Item = (f64, usize)>) -> Vec<Section> {
        let (r0, r1) = self.range;
        let stops = std::iter::once((r0, self.ends[0]))
            .chain(cuts)
            .chain([(r1, self.ends[1])])
            .collect::<Vec<_>>();
        stops
            .windows(2)
            .map(|w| Section {
                range: (w[0].0, w[1].0),
                ends: [w[0].1, w[1].1],
                closed: self.closed && stops.len() == 2,
                ..self.clone()
            })
            .collect()
    }

    pub fn curve<'b>(
        &self,
        operands: [PartView<'b>; 2],
    ) -> Option<golf_core::geometry::SpaceCurveRef<'b>> {
        match &self.curve {
            SectionCurve::New(_) => None,
            SectionCurve::Edge(OperandEdge(o, e)) => {
                operands[*o].edge_record(*e).ok().map(|r| r.curve_local())
            }
        }
    }

    /// The point at `u`; `None` where the section is along an edge the parts do not have.
    pub fn point(&self, operands: [PartView<'_>; 2], u: f64) -> Option<Point3> {
        match &self.curve {
            SectionCurve::New(c) => Some(c.point(Umm(u))),
            SectionCurve::Edge(_) => self.curve(operands).map(|c| c.point(Umm(u))),
        }
    }
}

/// Everything the later stages need from the faces' crossings.
pub(crate) struct Found {
    pub points: Points,
    /// The point of each vertex of each operand. Ordered, so that where two vertices share a
    /// point, collecting them by point keeps the same one every time.
    pub vertices: BTreeMap<(usize, VertexKey), usize>,
    pub sections: Vec<Section>,
    /// Incident source faces for each clipped edge. There is only one cut
    /// on the destination even where both neighbours nominate it.
    pub contributors: HashMap<(FaceId, OperandEdge), Vec<FaceId>>,
    /// Where each edge is split: each parameter and the point there, increasing.
    pub splits: BTreeMap<OperandEdge, Vec<(f64, usize)>>,
    /// Faces of the two operands on one surface, and whether they face the same way.
    pub coincident: Vec<(FaceId, FaceId, bool)>,
    /// Faces that touch a face of the other operand somewhere, without crossing it there.
    pub touching: HashSet<FaceId>,
    /// The points of vertices of the two operands within the capped reach of either
    /// of each other, made one: those within the merging distance already one point, and those
    /// further apart, as two files' copies of one corner are.
    pub corners: HashSet<usize>,
    /// What each operand's entities are in the other.
    pub mapping: Mapping,
    /// The tolerance of each of the operands' entities.
    pub owns: Owns,
    /// Points, each with its reach, where the result keeps any vertex it has: where a mark meets
    /// what the faces are cut along.
    pub kept_points: Vec<(Point3, f64)>,
    /// The first section that is a part of a mark: every section from it on is one.
    pub first_mark: usize,
    /// The face and the mark that each section from `first_mark` on is a part of, in the same
    /// order as those sections.
    pub mark_places: Vec<(FaceId, golf_core::part::MarkKey)>,
}

impl Found {
    /// The sections that cut `face`, with their pcurves on it.
    pub fn on(&self, face: FaceId) -> impl Iterator<Item = (usize, &Section, &Pcurve)> {
        self.sections.iter().enumerate().flat_map(move |(i, s)| {
            s.cuts
                .iter()
                .filter(move |(f, ..)| *f == face)
                .map(move |(_, _, p)| (i, s, p))
        })
    }

    /// The point at parameter `t` of the edge: a vertex at an end of its range, a split point, or
    /// none.
    pub fn point_at(
        &self,
        operands: [PartView<'_>; 2],
        edge: OperandEdge,
        t: f64,
    ) -> Option<usize> {
        let rec = operands[edge.0].edge_record(edge.1).ok()?;
        let (from, to) = rec.range();
        let near = Tolerances::same_parameter(to.0 - from.0);
        let ends = rec.ends();
        if (t - from.0).abs() <= near {
            return self.vertices.get(&(edge.0, ends[0])).copied();
        }
        if (t - to.0).abs() <= near {
            return self.vertices.get(&(edge.0, ends[1])).copied();
        }
        self.splits
            .get(&edge)?
            .iter()
            .find(|(s, _)| (s - t).abs() <= near)
            .map(|&(_, v)| v)
    }
}

/// Whether an edge along `curve` is proven to stay within `reach` of `face`'s surface from its
/// parameter `s` to `t`, so that where it meets the surface there, crossing or touching it, cannot
/// be told from its point at `s`; and its point at `t` is within [`SNAP_REACHES`] reaches of its
/// point at `s`.
fn stays_within(
    curve: &SpaceCurveRef<'_>,
    face: &FaceGeometry<'_>,
    (s, t): (f64, f64),
    reach: f64,
) -> bool {
    let start = curve.point(Umm(s));
    if (curve.point(Umm(t)) - start).length() > SNAP_REACHES * reach {
        return false;
    }
    let surface = face.surface;
    let Ok(uv) = surface.project(&start, None) else {
        return false;
    };
    let (Some(normal), Some(tangent)) = (
        surface.normal(uv).try_normalize_over(f64::MIN_POSITIVE),
        curve.tangent(Umm(s)).try_normalize_over(f64::MIN_POSITIVE),
    ) else {
        return false;
    };
    let Some((free, placement)) = curve.as_free() else {
        return false;
    };
    let leaves = free.chord_leaves((s.min(t), s.max(t)), &free.leaf_limits());
    if leaves.is_empty() || leaves.iter().any(|l| l.bounds.spread >= FRAC_PI_2) {
        return false;
    }
    // A leaf's tangents are within its spread of its heading, so it is at most its chord over the
    // spread's cosine long, and its unit tangent at most its heading's distance from the start's
    // plus the spread from the start's.
    let length = leaves
        .iter()
        .map(|l| (l.ends[1] - l.ends[0]).length() / golf_spaces::real::cos(l.bounds.spread))
        .sum::<f64>();
    let turn = leaves
        .iter()
        .map(|l| (placement.rotation() * l.bounds.heading - tangent).length() + l.bounds.spread)
        .fold(0., f64::max);
    // The principal curvatures bound how fast the normal at the nearest point turns, over where the
    // nearest points of the stretch are: on a clamped rectangle where projections stay inside one,
    // and otherwise within twice the stretch's length of the face, since the nearest point moves
    // at most `1 / (1 - bend · reach)` as fast as the edge's point, at most twice as fast here, and
    // a step of these surfaces' parameters moves their point at least as far.
    let rectangle = surface.geometry.clamped_rectangle().or_else(|| {
        let (lo, hi) = face.domain.parameter_box()?;
        let grown = golf_spaces::Vector2::splat(FEET_TRAVEL * length);
        Some([
            golf_core::geometry::UVmm(lo - grown),
            golf_core::geometry::UVmm(hi + grown),
        ])
    });
    let Some(bend) = rectangle.and_then(|[lo, hi]| surface.geometry.curvature_bound(lo, hi)) else {
        return false;
    };
    if bend * reach * FEET_TRAVEL > 1. {
        return false;
    }
    let tilt = bend * length / (1. - bend * reach);
    // The distance from the surface changes at the dot product of its normal at the nearest point
    // and the unit tangent, which is within `turn + tilt` of the rate at `s`.
    let rate = normal.dot(tangent).abs();
    let drift = turn + tilt + rounding::of(UNIT_TERMS);
    let off = (surface.point(uv) - start).length();
    if off + (rate + drift) * length <= reach {
        return true;
    }
    // Or by the leaves' chords, where a leaf's tangents spread too far to show it over a stretch
    // much shorter than the leaf: each leaf lies within its sag of its chord, and a straight line
    // whose ends are within `o` of a surface bent by at most `bend` is within
    // `o + bend c^2 / 8 / (1 - bend reach)` of it over its length `c`, the most the surface can
    // bow away between them.
    let bow = bend / (1. - bend * reach) / 8.;
    leaves.iter().all(|l| {
        let ends = [l.domain.0, l.domain.1].map(|u| curve.point(Umm(u)));
        let off = ends.iter().try_fold(0., |most: f64, p| {
            let w = surface.project(p, Some(uv)).ok()?;
            Some(most.max((surface.point(w) - *p).length()))
        });
        let chord = (ends[1] - ends[0]).length();
        off.is_some_and(|off| {
            off + l.bounds.sag + bow * chord * chord + rounding::of(UNIT_TERMS) <= reach
        })
    })
}

/// The most reaches of an edge a section's end is moved along it to the edge's vertex or split
/// where the edge stays within its reach of the other surface ([`stays_within`]).
const SNAP_REACHES: f64 = 256.;

/// How many times as fast as an edge's point its nearest point on a surface may move.
const FEET_TRAVEL: f64 = 2.;

/// How many unit-sized terms the rate an edge leaves a surface at and its drift are made from.
const UNIT_TERMS: f64 = 8.;

/// A face's surface, domain and kept box, for `golf_core::intersect`.
pub(crate) fn geometry<'b>(
    part: PartView<'b>,
    face: golf_core::part::FaceKey,
) -> Option<FaceGeometry<'b>> {
    part.face(face).ok()?.ray_geometry_local()
}

/// Whether some point of `surface` is within `tolerance` of `p` ([`Surface::comes_within`]).
pub(super) fn on_surface(
    surface: golf_core::geometry::PlacedOwnerRef<'_, Surface>,
    p: &Point3,
    tolerance: f64,
) -> bool {
    surface
        .geometry
        .comes_within(&surface.isometry.inverse_transform_point(*p), tolerance)
}

/// Where an edge is carried on onto a face from the face across one of its edges: at the edge's
/// parameter `at`, and whether its end past there may end it there (see
/// `Builder::carry_across`).
#[derive(Clone, Copy, Debug)]
struct Carried {
    at: f64,
    end_ends: bool,
}

struct ProjectedExit {
    at: f64,
    end: f64,
    rim: OperandEdge,
    along: f64,
    neighbour: FaceId,
}

impl ProjectedExit {
    /// Whether a meeting cuts the tail away from both the handoff and the endpoint.
    fn meets_inside(&self, t: f64, end_reach: f64, point: impl Fn(f64) -> Point3) -> bool {
        let margin = Tolerances::same_parameter((self.end - self.at).abs());
        self.at.min(self.end) + margin < t
            && t < self.at.max(self.end) - margin
            && (point(t) - point(self.end)).length() > end_reach
    }
}

/// The parameter of `segment`, `span` long, nearest `p`, by Newton steps from `u`.
fn nearest(segment: &golf_core::intersect::Segment, p: Point3, u: f64, span: f64) -> f64 {
    let h = DIFFERENCE_STEP * span;
    (0..NEAREST_STEPS).fold(u, |u, _| {
        let tangent = (segment.point(u + h) - segment.point(u - h)) / (2. * h);
        let step = (segment.point(u) - p).dot(tangent) / tangent.length_squared();
        match step.is_finite() {
            true => (u - step).clamp(0., span),
            false => u,
        }
    })
}

/// Steps from a point of a line where faces touch to an edge, each on both surfaces for the edge to
/// be in contact with it.
const CONTACT_SAMPLES: usize = 4;

/// Newton steps taking a parameter to the point of a segment nearest a vertex.
const NEAREST_STEPS: usize = 4;

/// The step of the central difference that gives a segment's tangent, as a share of its length.
const DIFFERENCE_STEP: f64 = 1e-7;

/// A stretch of a traced segment, by its parameters, and the points it ends at.
#[derive(Clone, Copy)]
struct Stretch {
    range: (f64, f64),
    ends: [Point3; 2],
}

/// The share of an edge's length under which a section along it may only touch it.
#[cfg(debug_assertions)]
const TOUCH_SHARE: f64 = 0.01;

/// A test of where along an edge a part of it on a face starts or stops, the fewest samples in a
/// row it must hold for, and whether it is the test of leaving the face's surface.
type BreakTest<'a> = (&'a dyn Fn(f64) -> bool, usize, bool);

/// Samples along a traced segment, or a part of an edge on a face, looking for where it runs along
/// an edge.
const ALONG_SAMPLES: usize = 64;
/// The shares of the way along a stretch of an edge between its meetings with a face's boundary
/// at which it is looked for on the boundary.
const ALONG_SHARES: [f64; 3] = [0.25, 0.5, 0.75];
/// How many times looser than another an edge must be to run beside it.
const BESIDE_LOOSER: f64 = 10.;
/// How near an edge runs beside another, as a share of the looser of their reaches.
const BESIDE_SHARE: f64 = 0.5;
/// The sine of the most an edge may turn from another and run beside it.
const BESIDE_TURN: f64 = 0.05;
/// How many samples in a row an edge must be on a face's surface for, for the stretch there to
/// be on it: one alone may be where the edge only passes through the surface.
const ON_SURFACE_RUN: usize = 2;
/// Points along a gap between a segment's own stretches looked at for the edges it runs along.
const GAP_SAMPLES: usize = 32;
/// Bisections that find where an edge starts or stops running beside another.
const BESIDE_BISECTIONS: usize = 40;
/// Halvings finding where a traced segment leaves or joins an edge.
const ALONG_HALVINGS: usize = 50;
/// How many of an edge's reaches a segment may stay within its reach for and still cross it.
const ALONG_REACHES: f64 = 4.;
/// How far the edge's nearest points move, as a share of how far a segment moves, for the segment
/// to run along the edge rather than cross it: the cosine of the angle between them.
const ALONG_SHARE: f64 = 0.95;
/// The most sample spacings long a stretch along an edge found between two samples is.
const SHORT_SPACINGS: f64 = 2.;
/// How many of an edge's reaches from its vertex a segment leaving the edge there may be: past the
/// edge's end by up to the reach, and the curve's end up to the reach from the vertex.
const END_REACHES: f64 = 2.;

pub(super) struct Builder<'b> {
    pub(super) discover: bool,
    allow_recovery: bool,
    missing: Vec<events::Missing>,
    verified: Vec<events::Verified>,
    events: RefCell<events::Events>,
    operands: [PartView<'b>; 2],
    tolerances: Tolerances,
    found: Found,
    /// Edge sections already made, by the face they cut, the edge and the ends of their range.
    clipped: HashSet<(OperandEdge, FaceId)>,
    made: HashSet<(FaceId, OperandEdge, i64, i64)>,
    /// Each edge's box, grown by the reach of its tolerance. `edge_box` gives an estimated box
    /// where no proven one is known; where only a proven box may skip an edge, read `proven`.
    edge_boxes: EdgeBoxes,
    /// Native parameters of candidates. They become splits only where a
    /// section actually needs them. A point contact alone leaves no history.
    stops: BTreeMap<OperandEdge, Vec<(f64, usize)>>,
    active: Vec<Option<usize>>,
    budgets: HashMap<(OperandEdge, usize), f64>,
    /// Full edge against the destination surface in the common frame.
    crossings: HashMap<(OperandEdge, FaceId), Vec<CurveSurfaceMeeting>>,
    /// Each face's leaves, cut to its box of parameters, made the first time the face is met;
    /// `None` for a face with no hierarchy.
    face_leaves: HashMap<FaceId, Option<Rc<golf_core::geometry::FaceLeafParts<'b>>>>,
}

/// The sections where the parts' faces cross, and the splits they make.
pub(crate) fn sections(
    operands: [PartView<'_>; 2],
    tolerances: Tolerances,
    mapping: Mapping,
) -> Result<Found, OpError> {
    let mut b = Builder::new(operands, tolerances, mapping)?;
    b.discover = true;
    b.join_near_vertices()?;
    let pairs = face_pairs(operands, tolerances, &b.found.owns);
    let keys = pairs
        .iter()
        .map(|&(fa, fb)| (fa.1, fb.1))
        .collect::<Vec<_>>();
    let mut mapping = std::mem::take(&mut b.found.mapping);
    b.classify(&mut mapping, &keys)?;
    b.found.mapping = mapping;
    #[cfg(debug_assertions)]
    b.check_vertex_mapping();
    b.finish(&pairs, true)
}

impl Builder<'_> {
    fn freeze_vertices(&mut self) {
        self.found.points.fixed = self
            .found
            .vertices
            .values()
            .map(|&id| self.found.points.root(id))
            .collect();
    }

    fn finish(
        mut self,
        pairs: &[(FaceId, FaceId)],
        allow_recovery: bool,
    ) -> Result<Found, OpError> {
        self.allow_recovery = allow_recovery;
        self.freeze_vertices();
        // Discover every boundary hit before activating any cut. Coincident
        // faces use their trim intersections instead of surface seeds.
        for &(a, b) in pairs {
            if !self
                .found
                .mapping
                .face(0, a.1)
                .is_some_and(|v| v.iter().any(|s| s.face == b.1))
            {
                self.boundary_points(a, b);
            }
        }
        self.index_events();
        for &(a, b) in pairs {
            if self.prepare(a, b)? {
                self.pair(a, b, |a, b, seeds, known, reach, tolerance| {
                    golf_core::intersect::face_face_given(a, b, seeds, known, reach, tolerance)
                })?;
            }
        }
        if !self.missing.is_empty() {
            if !allow_recovery {
                return Err(self.missing[0].error());
            }
            return self.recover(pairs);
        }
        self.cut_at_touching();
        self.cut_at_other_ends();
        self.split_beside();
        self.propagate()?;
        for list in self.found.splits.values_mut() {
            list.sort_by(|x, y| x.0.total_cmp(&y.0));
            list.dedup_by(|x, y| x.1 == y.1);
        }
        self.reconcile();
        self.partition();
        self.found.points.fixed = self
            .found
            .vertices
            .values()
            .copied()
            .chain(self.found.splits.values().flatten().map(|x| x.1))
            .map(|id| self.found.points.root(id))
            .collect();
        Ok(self.found)
    }
}

/// The pairs of faces, the first operand's and the second's, whose boxes, grown by the reach of
/// each face's tolerance or its edges' where larger, overlap; in the order of the faces.
pub(super) fn face_pairs(
    operands: [PartView<'_>; 2],
    tolerances: Tolerances,
    owns: &Owns,
) -> Vec<(FaceId, FaceId)> {
    let boxes = |o: usize| {
        operands[o]
            .faces()
            .filter_map(|(f, _)| {
                let g = geometry(operands[o], f)?;
                let own = owns.face(o, f);
                Some((f, g.bounds().grown(tolerances.reach(own))))
            })
            .collect::<Vec<_>>()
    };
    let (ba, bb) = (boxes(0), boxes(1));
    let tree = Bvh::new(&bb.iter().map(|&(_, b)| b).collect::<Vec<_>>());
    let mut pairs = Vec::new();
    tree.pairs(&ba.iter().map(|&(_, b)| b).collect::<Vec<_>>(), |i, j| {
        pairs.push((i, j))
    });
    // In the order of the faces, as the pairs' sections are numbered in it.
    pairs.sort();
    pairs
        .into_iter()
        .map(|(i, j)| (FaceId(0, ba[i].0), FaceId(1, bb[j].0)))
        .collect()
}

/// Each edge's cached box, grown by the reach of its tolerance.
fn edge_boxes(
    operands: [PartView<'_>; 2],
    tolerances: Tolerances,
    owns: &Owns,
) -> Result<EdgeBoxes, OpError> {
    let mut boxes = EdgeBoxes::default();
    for (o, part) in operands.iter().enumerate() {
        for (e, _) in part.edges() {
            let Some(EdgeBounds {
                aabb: bounds,
                proven,
            }) = part.edge(e)?.bounds_local()?
            else {
                continue;
            };
            let reach = tolerances.reach(owns.edge(o, e));
            let id = OperandEdge(o, e);
            let size = bounds.max.distance(bounds.min);
            let margin = match proven {
                true => {
                    boxes.proven.insert(id, bounds.grown(reach));
                    0.
                }
                false => {
                    boxes
                        .estimated
                        .insert(id, bounds.grown(reach + ESTIMATED_MARGIN * size));
                    LEAF_MARGIN * size
                }
            };
            boxes.reaches.insert(id, reach + margin);
        }
    }
    Ok(boxes)
}

/// Each edge's box from its record, grown by the reach of its tolerance: proven where the leaves'
/// bounds are, and otherwise estimated and grown by a share of its size as well.
#[derive(Default)]
struct EdgeBoxes {
    proven: HashMap<OperandEdge, Aabb<Vector3>>,
    estimated: HashMap<OperandEdge, Aabb<Vector3>>,
    /// How near a point must come to the box of one of each edge's leaves to be on the edge.
    reaches: HashMap<OperandEdge, f64>,
}

/// The share of an edge's size its estimated box is grown by.
const ESTIMATED_MARGIN: f64 = 0.05;
/// The share of an edge's size a point may be off its estimated leaves' boxes and still be on it.
const LEAF_MARGIN: f64 = 0.01;

impl<'b> Builder<'b> {
    fn geometry(&self, face: FaceId) -> Option<FaceGeometry<'b>> {
        let mut g = geometry(self.operands[face.0], face.1)?;
        g.trim_precision = self.found.owns.trim_precision(face.0, face.1);
        Some(g)
    }

    /// A builder of the parts' sections, with none found yet.
    pub(super) fn new(
        operands: [PartView<'b>; 2],
        tolerances: Tolerances,
        mapping: Mapping,
    ) -> Result<Self, OpError> {
        let owns = Owns::new(operands)?;
        let edge_boxes = edge_boxes(operands, tolerances, &owns)?;
        let mut points = Points::new(tolerances);
        let mut vertices = BTreeMap::new();
        for (o, part) in operands.iter().enumerate() {
            for (v, rec) in part.vertices() {
                vertices.insert(
                    (o, v),
                    points.id_within(rec.point_local(), owns.vertex(o, v)),
                );
            }
        }
        Ok(Self {
            operands,
            tolerances,
            found: Found {
                points,
                vertices,
                sections: Vec::new(),
                contributors: HashMap::new(),
                splits: BTreeMap::new(),
                coincident: Vec::new(),
                touching: HashSet::new(),
                corners: HashSet::new(),
                mapping,
                owns,
                kept_points: Vec::new(),
                first_mark: usize::MAX,
                mark_places: Vec::new(),
            },
            made: HashSet::new(),
            clipped: HashSet::new(),
            allow_recovery: false,
            missing: Vec::new(),
            verified: Vec::new(),
            discover: false,
            events: RefCell::default(),
            edge_boxes,
            stops: BTreeMap::new(),
            active: Vec::new(),
            budgets: HashMap::new(),
            crossings: HashMap::new(),
            face_leaves: HashMap::new(),
        })
    }
    pub(super) fn operands(&self) -> [PartView<'b>; 2] {
        self.operands
    }

    /// What is found so far: before any pair of faces, the operands' vertices as points.
    pub(super) fn into_found(self) -> Found {
        self.found
    }

    pub(super) fn owns(&self) -> &Owns {
        &self.found.owns
    }

    /// Whether `p` comes near enough the edge, whose curve over its range is `curve`, to be on it,
    /// where the edge has a box.
    pub(super) fn near_edge(
        &self,
        edge: OperandEdge,
        curve: &Ranged<'_, Vector3, SpaceCurveRef<'_>>,
        p: &Point3,
    ) -> bool {
        self.edge_boxes
            .reaches
            .get(&edge)
            .is_none_or(|reach| curve.comes_within(*p, *reach))
    }

    /// The edge's box grown by the reach of its tolerance, proven where its leaves' bounds are and
    /// estimated otherwise.
    pub(super) fn edge_box(&self, edge: OperandEdge) -> Option<Aabb<Vector3>> {
        self.edge_boxes
            .proven
            .get(&edge)
            .or_else(|| self.edge_boxes.estimated.get(&edge))
            .copied()
    }

    /// How near a point must be to an entity of tolerance `own` to be on it.
    pub(super) fn reach_of(&self, own: Own) -> f64 {
        self.tolerances.reach(own)
    }

    pub(super) fn base_tolerance(&self) -> f64 {
        self.tolerances.base()
    }

    /// Each tool vertex the mapping finds at a target vertex is merged with it.
    #[cfg(debug_assertions)]
    fn check_vertex_mapping(&self) {
        for (v, _) in self.operands[1].vertices() {
            if let Some(super::mapping::VertexMatch::Vertex(w)) = self.found.mapping.vertex(1, v) {
                debug_assert_eq!(
                    self.found
                        .vertices
                        .get(&(1, v))
                        .map(|&id| self.found.points.root(id)),
                    self.found
                        .vertices
                        .get(&(0, w))
                        .map(|&id| self.found.points.root(id)),
                    "the mapping puts a tool vertex at a target vertex it is not merged with"
                );
            }
        }
    }

    fn edges_of(&self, face: FaceId) -> Vec<OperandEdge> {
        self.operands[face.0]
            .face(face.1)
            .and_then(|r| r.edges())
            .map(|edges| edges.iter().map(|&e| OperandEdge(face.0, e)).collect())
            .unwrap_or_default()
    }

    /// The edges of `face` but its seams, the edges it uses twice, which its domain leaves out: a
    /// seam bounds no region of the face, which lies on both sides of it.
    fn domain_edges(&self, face: FaceId) -> Vec<OperandEdge> {
        let Ok(r) = self.operands[face.0].face_record(face.1) else {
            return Vec::new();
        };
        let uses = r
            .loops()
            .iter()
            .flatten()
            .map(|c| c.edge_key())
            .collect::<Vec<_>>();
        uses.iter()
            .filter(|&&e| uses.iter().filter(|&&u| u == e).count() == 1)
            .map(|&e| OperandEdge(face.0, e))
            .collect()
    }

    /// How far apart two faces' surfaces may be and still meet: the operation's tolerance, or
    /// either face's or one of its edges' where larger.
    pub(super) fn pair_tolerance(&self, fa: FaceId, fb: FaceId) -> Own {
        [fa, fb]
            .into_iter()
            .map(|f| self.found.owns.face(f.0, f.1))
            .fold(Own::of(self.tolerances.base()), Own::looser)
    }

    /// The parameter of `p` on the edge, where the edge passes within the tolerance of it.
    pub(super) fn on_edge(&self, edge: OperandEdge, p: &Point3) -> Option<f64> {
        self.on_edge_from(edge, p, None)
    }

    /// [`Self::on_edge`], projecting from `hint` first, a parameter of the edge near `p`.
    fn on_edge_from(&self, edge: OperandEdge, p: &Point3, hint: Option<f64>) -> Option<f64> {
        if self
            .edge_boxes
            .proven
            .get(&edge)
            .is_some_and(|b| b.distance_squared(p) > 0.)
        {
            return None;
        }
        let rec = self.operands[edge.0].edge_record(edge.1).ok()?;
        let (from, to) = rec.range();
        let reach = self.tolerances.reach(self.found.owns.edge(edge.0, edge.1));
        // A point a little past an end of the range, where the range ends short of the vertex
        // within the edge's tolerance, is at that end.
        let near = |hint: Option<f64>| {
            let t = rec.curve_local().project(p, hint.map(Umm)).ok()?.0;
            let t = in_range(t, (from.0, to.0), rec.curve_local().period());
            ((rec.curve_local().point(Umm(t)) - p).length() <= reach).then_some(t)
        };
        // Steps from the hint may settle on a point that is not the nearest.
        hint.and_then(|h| near(Some(h))).or_else(|| near(None))
    }

    /// Whether the nearest point of `edge` to `p`, a point of a line running along `tangent`, is
    /// beside the line rather than along it, and it and the points between them are on both
    /// `surfaces` within `reach`.
    fn in_contact(
        &self,
        edge: OperandEdge,
        p: &Point3,
        tangent: Vector3,
        surfaces: [golf_core::geometry::PlacedOwnerRef<'_, Surface>; 2],
        reach: f64,
    ) -> bool {
        let Ok(rec) = self.operands[edge.0].edge_record(edge.1) else {
            return false;
        };
        let (from, to) = rec.range();
        let Ok(t) = rec
            .curve_local()
            .project_for_or(p, None, ProjectionRequest::Foot(reach))
        else {
            return false;
        };
        let t = in_range(t.0, (from.0, to.0), rec.curve_local().period());
        let q = rec.curve_local().point(Umm(t));
        let Some(along) = tangent.try_normalize_over(f64::MIN_POSITIVE) else {
            return false;
        };
        if (q - p).dot(along).abs() > reach {
            return false;
        }
        (0..=CONTACT_SAMPLES).all(|k| {
            let x = p.lerp(q, k as f64 / CONTACT_SAMPLES as f64);
            surfaces.iter().all(|s| on_surface(*s, &x, reach))
        })
    }

    /// The point already on one of `edges` that passes through `p`, its vertex or where it is
    /// split, nearest `p` along the edge: within the edge's reach of it there, or, for a split at no
    /// vertex of either part, where the edge stays within its reach of the surface of the other of
    /// `faces` from there to `p` ([`stays_within`]).
    fn on_edges_near(
        &self,
        edges: &[OperandEdge],
        faces: [FaceId; 2],
        p: &Point3,
    ) -> Option<usize> {
        self.nearest_stop(edges, faces, p).map(|(_, _, id)| id)
    }

    fn nearest_stop(
        &self,
        edges: &[OperandEdge],
        faces: [FaceId; 2],
        p: &Point3,
    ) -> Option<(OperandEdge, f64, usize)> {
        edges
            .iter()
            .filter_map(|&e| {
                Some((
                    e,
                    self.on_edge(e, p)?,
                    self.operands[e.0].edge_record(e.1).ok()?,
                ))
            })
            .flat_map(|(e, t, rec)| {
                let reach = self.tolerances.reach(self.found.owns.edge(e.0, e.1));
                let other = std::cell::OnceCell::new();
                let curve = rec.curve_local();
                let (from, to) = rec.range();
                let crossing = move |s: f64| {
                    other
                        .get_or_init(|| {
                            faces
                                .into_iter()
                                .find(|f| f.0 != e.0)
                                .and_then(|f| self.geometry(f))
                        })
                        .as_ref()
                        .is_some_and(|g| stays_within(&curve, g, (s, t), reach))
                };
                let ends = [from.0, to.0]
                    .into_iter()
                    .zip(rec.ends())
                    .filter_map(move |(s, v)| Some((s, *self.found.vertices.get(&(e.0, v))?)));
                let splits = self.found.splits.get(&e).into_iter().flatten().copied();
                // Only another section's end is where this one ends, though further along the edge
                // than its reach: both are where the edge meets the other face, found to within
                // how slowly it leaves it. A vertex of either part is a point of its own.
                let vertex = |id: usize| self.found.vertices.values().any(|&v| v == id);
                ends.chain(splits)
                    .map(move |(s, id)| (id, (s - t).abs(), s))
                    .filter(move |&(id, d, s)| d <= reach || (!vertex(id) && crossing(s)))
                    .map(move |(id, d, s)| ((e, s, id), d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(stop, _)| stop)
    }

    /// Each section cut where a section along a line where faces only touch meets it inside it, on
    /// a face both cut: as where such a line ends on, or runs across, a curve where another face of
    /// the other part crosses the face, which meets that face only at a point and so is not cut
    /// there by any edge. A new section is cut into parts; an edge is split.
    fn cut_at_touching(&mut self) {
        let touching = (0..self.found.sections.len())
            .filter(|&i| self.found.sections[i].touching)
            .collect::<Vec<_>>();
        if touching.is_empty() {
            return;
        }
        let operands = self.operands;
        let mut stops: HashMap<usize, Vec<(f64, usize)>> = HashMap::new();
        for &t in &touching {
            for s in 0..self.found.sections.len() {
                let (a, b) = (&self.found.sections[t], &self.found.sections[s]);
                if s == t || !a.cuts.iter().any(|x| b.cuts.iter().any(|y| x.0 == y.0)) {
                    continue;
                }
                let curve_of = |section: &Section| match &section.curve {
                    SectionCurve::New(c) => Some(c.clone()),
                    SectionCurve::Edge(e) => operands[e.0]
                        .edge_record(e.1)
                        .ok()
                        .map(|r| r.owned_curve_local()),
                };
                let (Some(ca), Some(cb)) = (curve_of(a), curve_of(b)) else {
                    continue;
                };
                let reach = self.tolerances.reach(Own::of(a.tolerance.max(b.tolerance)));
                let meets = intersections(&*ca, a.range, &*cb, b.range, reach);
                let (ra, rb) = (a.range, b.range);
                let (ends_a, ends_b) = (a.ends, b.ends);
                for m in meets {
                    let Meet::Point { a: ua, b: ub, .. } = m else {
                        continue;
                    };
                    let id = self.found.points.id(ca.point(Umm(ua)));
                    for (k, u, range, ends) in [(t, ua, ra, ends_a), (s, ub, rb, ends_b)] {
                        let near = Tolerances::same_parameter(range.1 - range.0);
                        if u - range.0 > near && range.1 - u > near && !ends.contains(&id) {
                            stops.entry(k).or_default().push((u, id));
                        }
                    }
                }
            }
        }
        self.cut_sections(stops);
    }

    /// Cuts each section at the stops given for its index: the parameters inside its range and the
    /// points there. A section along an edge splits the edge instead.
    fn cut_sections(&mut self, mut stops: HashMap<usize, Vec<(f64, usize)>>) {
        let sections = std::mem::take(&mut self.found.sections);
        for (k, section) in sections.into_iter().enumerate() {
            let Some(mut cuts) = stops.remove(&k) else {
                self.found.sections.push(section);
                continue;
            };
            if let SectionCurve::Edge(e) = section.curve {
                for (_, id) in cuts {
                    let p = self.found.points.points[id];
                    self.split(&[e], &p, id);
                }
                self.found.sections.push(section);
                continue;
            }
            cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
            cuts.dedup_by(|a, b| a.1 == b.1);
            self.found.sections.extend(section.parts(cuts));
        }
    }

    /// Makes the point of each vertex of the second operand one with the nearest vertex of the
    /// first within their capped vertex reach, as two files' copies of one
    /// corner are; the first operand's point stays.
    fn join_near_vertices(&mut self) -> Result<(), OpError> {
        let points = &self.found.points.points;
        let of = |o: usize| {
            self.found
                .vertices
                .iter()
                .filter(|((p, _), _)| *p == o)
                .map(|(&(_, v), &id)| (id, points[id], self.found.owns.vertex(o, v)))
                .collect::<Vec<_>>()
        };
        let (first, second) = (of(0), of(1));
        // The first operand's vertices in cells as wide as the largest reach, so that the nearest
        // within any reach is in the cells next to a point's own.
        let width = first
            .iter()
            .chain(&second)
            .map(|v| self.tolerances.reach(v.2))
            .fold(self.tolerances.merge(), f64::max);
        let cell = |p: Point3| [p.x, p.y, p.z].map(|x| (x / width).floor() as i64);
        let mut cells = HashMap::<[i64; 3], Vec<usize>>::new();
        for (k, &(_, q, _)) in first.iter().enumerate() {
            cells.entry(cell(q)).or_default().push(k);
        }
        for (id, p, own) in second {
            let [x, y, z] = cell(p);
            let nearest = adjacent_cells(x)
                .flat_map(|i| {
                    adjacent_cells(y).flat_map(move |j| adjacent_cells(z).map(move |k| [i, j, k]))
                })
                .flat_map(|c| cells.get(&c).into_iter().flatten())
                .map(|&k| (first[k], (first[k].1 - p).length()))
                .filter(|((_, _, other), d)| *d <= self.tolerances.reach(own.looser(*other)))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some(((other, _, _), _)) = nearest {
                self.found.points.join_into(id, other);
                self.found.corners.extend([id, other]);
            }
        }
        Ok(())
    }

    /// Splits each edge, of either operand, at the points other edges are split at that lie on it
    /// within its reach and short of its ends by more than that: where edges run along each other,
    /// as one tangent to another from a vertex they share, each is then split where the others
    /// are, so that their pieces pair up.
    fn split_beside(&mut self) {
        // Each split point, with the loosest reach of the edges split there.
        let points = self.found.splits.iter().fold(
            BTreeMap::<usize, Own>::new(),
            |mut points, (&e, splits)| {
                let own = self.found.owns.edge(e.0, e.1);
                for &(_, id) in splits {
                    points
                        .entry(id)
                        .and_modify(|v| *v = v.looser(own))
                        .or_insert(own);
                }
                points
            },
        );
        let points = points
            .into_iter()
            .map(|(id, theirs)| (id, self.found.points.points[id], theirs))
            .collect::<Vec<_>>();
        let loosest = points
            .iter()
            .map(|p| self.tolerances.reach(p.2))
            .fold(0., f64::max);
        let mut adds = Vec::new();
        for o in 0..2 {
            for (k, rec) in self.operands[o].edges() {
                let e = OperandEdge(o, k);
                let Some(bounds) = self.edge_box(e).map(|b| b.grown(loosest)) else {
                    continue;
                };
                let ends = rec
                    .ends()
                    .map(|v| self.operands[o].vertex(v).map(|v| v.point_local()).ok());
                let (from, to) = rec.range();
                let short = Tolerances::same_parameter((to.0 - from.0).abs());
                // The points it already stops at: its vertices' and its splits'.
                let stops = rec
                    .ends()
                    .iter()
                    .filter_map(|&v| self.found.vertices.get(&(o, v)).copied())
                    .chain(
                        self.found
                            .splits
                            .get(&e)
                            .into_iter()
                            .flatten()
                            .map(|&(_, id)| id),
                    )
                    .collect::<Vec<_>>();
                let own = self.tolerances.reach(self.found.owns.edge(o, k));
                for &(id, p, theirs) in &points {
                    if bounds.distance_squared(&p) > 0. {
                        continue;
                    }
                    // A point within the edge's own reach of it is split there short of its ends
                    // and stops by more than that reach; one further off, but within the looser
                    // reach of the edges split at it, only where it is that far from them too.
                    let wide = self
                        .tolerances
                        .reach(self.found.owns.edge(o, k).looser(theirs));
                    let own = own.min(wide);
                    let Some((t, near)) = self
                        .within_edge(e, &p, own)
                        .map(|t| (t, own))
                        .or_else(|| Some((self.within_edge(e, &p, wide)?, wide)))
                    else {
                        continue;
                    };
                    // Where it passes the point, the edge is within that reach of an end or stop
                    // too, the point is beside that end or stop, not the edge between.
                    let foot = rec.curve_local().point(Umm(t));
                    let near_to = |q: Point3| (q - p).length().min((q - foot).length()) <= near;
                    if ends.iter().flatten().any(|&end| near_to(end))
                        || stops.iter().any(|&s| {
                            self.found.points.root(s) == self.found.points.root(id)
                                || near_to(self.found.points.points[s])
                        })
                    {
                        continue;
                    }
                    if t - from.0.min(to.0) > short && from.0.max(to.0) - t > short {
                        adds.push((e, t, id));
                    }
                }
            }
        }
        for (e, t, id) in adds {
            self.split_at(e, t, id);
        }
    }

    /// Cuts each section at the ends of other sections of a face it cuts that lie inside its
    /// range, as where curves of two faces' crossing meet at a point of a section of a third pair:
    /// each section then ends where another meets it.
    fn cut_at_other_ends(&mut self) {
        let operands = self.operands;
        let mut stops: HashMap<usize, Vec<(f64, usize)>> = HashMap::new();
        for (s, a) in self.found.sections.iter().enumerate() {
            let curve = match &a.curve {
                SectionCurve::New(c) => Some(c.clone()),
                SectionCurve::Edge(e) => operands[e.0]
                    .edge_record(e.1)
                    .ok()
                    .map(|r| r.owned_curve_local()),
            };
            let Some(curve) = curve else {
                continue;
            };
            let reach = self.tolerances.reach(Own::of(a.tolerance));
            let near = Tolerances::same_parameter(a.range.1 - a.range.0);
            for (t, b) in self.found.sections.iter().enumerate() {
                if t == s || !a.cuts.iter().any(|x| b.cuts.iter().any(|y| x.0 == y.0)) {
                    continue;
                }
                for &id in &b.ends {
                    if a.ends.contains(&id) {
                        continue;
                    }
                    let p = self.found.points.points[id];
                    let Ok(u) = curve.borrowed().project_for_or(
                        &p,
                        None,
                        ProjectionRequest::Parameter(near),
                    ) else {
                        continue;
                    };
                    let u = in_range(u.0, a.range, curve.period());
                    let interior = u - a.range.0 > near && a.range.1 - u > near;
                    let mut cut = interior;
                    // A tighter connector joins the loose edge at a shared
                    // corner. Preserve its far end when the loose curve meets
                    // the corner to the connector's precision. Reconcile a
                    // displaced corner even for a square connector projecting
                    // exactly onto the endpoint.
                    if let (SectionCurve::Edge(e), SectionCurve::Edge(c)) = (&a.curve, &b.curve)
                        && e.0 == c.0
                        && e != c
                        && let Some(&corner) = a.ends.iter().find(|v| b.ends.contains(v))
                    {
                        let gap = (p - self.found.points.points[corner]).length();
                        let tight = self.tolerances.reach(self.found.owns.edge(c.0, c.1));
                        let loose = self.tolerances.reach(self.found.owns.edge(e.0, e.1));
                        if gap <= loose && gap > tight {
                            let end = if a.ends[0] == corner {
                                a.range.0
                            } else {
                                a.range.1
                            };
                            let miss =
                                (curve.point(Umm(end)) - self.found.points.points[corner]).length();
                            cut = miss > tight && interior;
                            // At an existing endpoint split_at has nothing to split.
                            // Join only a compatible stop, never two fixed vertices.
                            // The full edge can have a larger parameter margin
                            // than this clipped section. Ask the splitter which
                            // point it would reuse, respecting the edge cap too.
                            if miss > tight
                                && ((u - end).abs() <= near
                                    || self.found.point_at(self.operands, *e, u).is_some_and(
                                        |hit| {
                                            self.found.points.root(hit)
                                                == self.found.points.root(corner)
                                        },
                                    ))
                                && (curve.point(Umm(u)) - p).length() <= reach.min(loose)
                                && self.found.points.compatible(corner, id)
                            {
                                self.found.points.join(id, corner);
                                cut = false;
                            }
                        }
                    }
                    if cut && (curve.point(Umm(u)) - p).length() <= reach {
                        stops.entry(s).or_default().push((u, id));
                    }
                }
            }
        }
        if !stops.is_empty() {
            self.cut_sections(stops);
        }
    }

    /// [`Self::split`], or where no edge passes within its reach of `p`, the nearest that passes
    /// within `reach` of it.
    fn split_within(&mut self, edges: &[OperandEdge], p: &Point3, id: usize, reach: f64) {
        if edges.iter().any(|&e| self.on_edge(e, p).is_some()) {
            return self.split(edges, p, id);
        }
        let nearest = edges
            .iter()
            .filter_map(|&e| {
                let t = self.within_edge(e, p, reach)?;
                let rec = self.operands[e.0].edge_record(e.1).ok()?;
                Some((e, t, (rec.curve_local().point(Umm(t)) - p).length()))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((e, t, _)) = nearest {
            self.split_at(e, t, id);
        }
    }

    /// Splits each of `edges` that passes through `p` there, unless at an end.
    fn split(&mut self, edges: &[OperandEdge], p: &Point3, id: usize) {
        for &e in edges {
            if let Some(t) = self.on_edge(e, p) {
                self.split_at(e, t, id);
            }
        }
    }

    /// Splits `e` at `t`, at point `id`, unless it is split there or ends there already.
    fn split_at(&mut self, e: OperandEdge, t: f64, id: usize) {
        self.split_with_limit(e, t, id, f64::INFINITY);
    }

    fn split_with_limit(&mut self, e: OperandEdge, t: f64, id: usize, limit: f64) {
        let t = self.activate(e, t, id);
        if self.found.point_at(self.operands, e, t).is_some() {
            return;
        }
        let Ok(rec) = self.operands[e.0].edge_record(e.1) else {
            return;
        };
        let ends = rec
            .ends()
            .map(|v| self.found.vertices.get(&(e.0, v)).copied());
        if ends.contains(&Some(id)) {
            return;
        }
        // A point within the edge's reach of an end is that end.
        let reach = self
            .tolerances
            .reach(self.found.owns.edge(e.0, e.1))
            .min(limit);
        let p = self.found.points.points[id];
        if let Some(end) = ends.into_iter().flatten().find(|&end| {
            self.found.points.compatible(id, end)
                && (self.found.points.points[end] - p).length() <= reach
        }) {
            self.found.points.join(id, end);
            return;
        }
        // The edge may pass up to its reach from the point, where its pieces then end.
        let distance = (rec.curve_local().point(Umm(t)) - self.found.points.points[id]).length();
        self.found.points.reached(id, distance);
        self.found.splits.entry(e).or_default().push((t, id));
    }

    /// The parameter of `p` on `edge`, where the edge passes within `reach` of it.
    fn within_edge(&self, edge: OperandEdge, p: &Point3, reach: f64) -> Option<f64> {
        let rec = self.operands[edge.0].edge_record(edge.1).ok()?;
        let (from, to) = rec.range();
        let t = rec.curve_local().project(p, None).ok()?.0;
        let t = in_range(t, (from.0, to.0), rec.curve_local().period());
        ((rec.curve_local().point(Umm(t)) - p).length() <= reach).then_some(t)
    }

    /// Whether `edge` at `t` runs beside one of `edges` at least [`BESIDE_LOOSER`] times tighter:
    /// within [`BESIDE_SHARE`] of its reach, and along it to within [`BESIDE_TURN`], as the sine
    /// of the angle between them.
    fn beside_edge(&self, edge: OperandEdge, t: f64, edges: &[OperandEdge]) -> bool {
        let Ok(rec) = self.operands[edge.0].edge_record(edge.1) else {
            return false;
        };
        let (from, to) = rec.range();
        let h = DIFFERENCE_STEP * (to.0 - from.0).abs();
        let x = rec.curve_local().point(Umm(t));
        let along = rec.curve_local().point(Umm(t + h)) - rec.curve_local().point(Umm(t - h));
        let own = self.tolerances.reach(self.found.owns.edge(edge.0, edge.1));
        edges.iter().any(|&e| {
            let Ok(other) = self.operands[e.0].edge_record(e.1) else {
                return false;
            };
            // Only where the edge is far looser than the other, as a part from another source
            // beside one of a tighter part: of edges alike, one beside the other within its reach
            // is on it or crosses it.
            let theirs = self.tolerances.reach(self.found.owns.edge(e.0, e.1));
            if own < BESIDE_LOOSER * theirs {
                return false;
            }
            let reach = BESIDE_SHARE * own;
            let Some(u) = self.within_edge(e, &x, reach) else {
                return false;
            };
            let (a, b) = other.range();
            let k = DIFFERENCE_STEP * (b.0 - a.0).abs();
            let theirs =
                other.curve_local().point(Umm(u + k)) - other.curve_local().point(Umm(u - k));
            along
                .normalize_or_zero()
                .cross(theirs.normalize_or_zero())
                .length()
                <= BESIDE_TURN
        })
    }

    // A shallow crossing also stays inside the tolerance band for a stretch.
    // Suppress tracing only for the same supported runs used in clipping.
    fn resolved_stretch(
        &self,
        edge: OperandEdge,
        onto: FaceId,
        hit: &CurveSurfaceMeeting,
    ) -> Option<(f64, f64)> {
        let CurveSurfaceMeeting::Stretch {
            t: (a, b), points, ..
        } = *hit
        else {
            return None;
        };
        let reach = self.edge_face_reach(edge, onto);
        if (points[1] - points[0]).length() <= 2. * reach {
            return None;
        }
        let g = self.geometry(onto)?;
        let c = self.operands[edge.0]
            .edge_record(edge.1)
            .ok()?
            .curve_local();
        ALONG_SHARES
            .iter()
            .all(|&f| {
                let t = Umm(a + f * (b - a));
                let p = c.point(t);
                g.surface.project(&p, None).is_ok_and(|uv| {
                    (g.surface.point(uv) - p).length() <= self.tolerances.base()
                        && c.tangent(t)
                            .normalize_or_zero()
                            .dot(g.surface.normal(uv).normalize_or_zero())
                            .abs()
                            <= f64::EPSILON.sqrt()
                        && g.contains_trim(&p, reach)
                })
            })
            .then_some((a, b))
    }

    /// The edges of each of the two faces that the mapping puts on the other face's surface or
    /// along its edges, with that other face and the stretch of the edge's parameters on it.
    fn known_edges(&self, fa: FaceId, fb: FaceId) -> Vec<(OperandEdge, FaceId, (f64, f64))> {
        let mut known = Vec::new();
        for (face, other) in [(fa, fb), (fb, fa)] {
            let bounding = self.edges_of(other);
            for e in self.domain_edges(face) {
                let (Some(found), Ok(rec)) = (
                    self.found.mapping.edge(e.0, e.1),
                    self.operands[e.0].edge_record(e.1),
                ) else {
                    continue;
                };
                let whole = (rec.range().0.0, rec.range().1.0);
                if found.on_faces.contains(&other.1) {
                    known.push((e, other, whole));
                    continue;
                }
                for m in self.crossings.get(&(e, other)).into_iter().flatten() {
                    if let Some(t) = self.resolved_stretch(e, other, m) {
                        known.push((e, other, t));
                    }
                }
                for along in &found.along {
                    if !bounding.contains(&OperandEdge(other.0, along.edge())) {
                        continue;
                    }
                    let range = match *along {
                        EdgeAlong::Whole { .. } => whole,
                        EdgeAlong::Part { own, .. } => own,
                    };
                    known.push((e, other, range));
                }
            }
        }
        known
    }

    /// Where the edges of each of the two faces meet the other face, inside it, but for edges on
    /// the other face's surface or along its edges.
    pub(super) fn boundary_points(&mut self, fa: FaceId, fb: FaceId) -> Vec<Point3> {
        let mut found = Vec::new();
        for (face, other) in [(fa, fb), (fb, fa)] {
            for e in self.edges_of(face) {
                if self.found.mapping.edge_on(self.operands, e.0, e.1, other.1) {
                    continue;
                }
                let key = (e, other);
                if !self.crossings.contains_key(&key) {
                    let met = self.edge_meets(e, other, self.edge_face_reach(e, other));
                    self.crossings.insert(key, met);
                }
                found.extend(
                    self.crossings[&key]
                        .iter()
                        .filter_map(|m| m.as_point().map(|p| p.point)),
                );
            }
        }
        found
    }

    /// Refuses with [`OpError::UntracedSection`] an end of an open segment that is inside both
    /// faces with no boundary point of the pair within the reach of it, none of the faces' edges
    /// ([`Self::on_edges_near`]) and none of the `known` edges through it: a segment traced short
    /// of where the faces stop meeting. A segment that runs along an edge of either face, as where
    /// a face only touches an edge, and one where the faces only touch, which separates nothing,
    /// are not looked at.
    fn check_boundary_points(
        &mut self,
        fa: FaceId,
        fb: FaceId,
        segments: &[golf_core::intersect::Segment],
        known: &[OperandEdge],
    ) -> Result<(), OpError> {
        let reach = self.tolerances.reach(self.pair_tolerance(fa, fb));
        let boundary = self.boundary_points(fa, fb);
        let edges = [self.edges_of(fa), self.edges_of(fb)].concat();
        for segment in segments.iter().filter(|s| !s.closed && !s.touching) {
            let middle = segment.point(segment.curve.span() / 2.);
            if edges.iter().any(|&e| self.on_edge(e, &middle).is_some()) {
                continue;
            }
            let missing = segment
                .ends()
                .into_iter()
                .filter(|end| {
                    !boundary.iter().any(|b| (b - end).length() <= reach)
                        && self.on_edges_near(&edges, [fa, fb], end).is_none()
                        && !known.iter().any(|&e| self.on_edge(e, end).is_some())
                        && self.on_both([fa, fb], end)
                })
                .collect::<Vec<_>>();
            for at in missing {
                let hit = events::Missing {
                    faces: [fa, fb],
                    at,
                };
                if !self.allow_recovery {
                    return Err(hit.error());
                }
                self.missing.push(hit);
            }
        }
        Ok(())
    }

    fn edge_face_reach(&self, e: OperandEdge, face: FaceId) -> f64 {
        self.tolerances.reach(
            self.found
                .owns
                .edge(e.0, e.1)
                .looser(self.found.owns.face(face.0, face.1)),
        )
    }

    /// Where edge `e` meets face `other` within `tolerance` of its surface, inside it.
    fn edge_meets(
        &mut self,
        e: OperandEdge,
        other: FaceId,
        tolerance: f64,
    ) -> Vec<CurveSurfaceMeeting> {
        let (Ok(rec), Some(g)) = (self.operands[e.0].edge_record(e.1), self.geometry(other)) else {
            return Vec::new();
        };
        if self
            .edge_box(e)
            .is_some_and(|b| !b.overlaps(&g.bounds().grown(tolerance)))
        {
            return Vec::new();
        }
        let (from, to) = rec.range();
        let curve = rec.curve_local();
        let range = (from.0, to.0);
        match self.leaf_parts(other, &g) {
            None => golf_core::intersect::section_events(curve, range, g.surface, tolerance),
            Some(parts) => golf_core::intersect::section_events_near(
                curve, range, g.surface, &parts, tolerance,
            ),
        }
        .into_iter()
        .filter(|m| {
            m.as_point()
                .is_none_or(|m| g.contains_trim(&m.point, tolerance))
        })
        .collect()
    }

    /// Face `face`'s leaves cut to its box of parameters, whose geometry is `g`, made the first
    /// time they are asked for.
    fn leaf_parts(
        &mut self,
        face: FaceId,
        g: &FaceGeometry<'b>,
    ) -> Option<Rc<golf_core::geometry::FaceLeafParts<'b>>> {
        self.face_leaves
            .entry(face)
            .or_insert_with(|| g.leaf_parts().map(|parts| Rc::new(parts.into_owned())))
            .clone()
    }

    /// Clip this pair's original boundaries before tracing it. All pairs'
    /// geometric events are known, but cuts are activated in face order so
    /// a later pair cannot seed a dormant seam on an earlier face.
    fn prepare(&mut self, fa: FaceId, fb: FaceId) -> Result<bool, OpError> {
        let pair_tolerance = self.pair_tolerance(fa, fb);
        let shared = self
            .found
            .mapping
            .face(0, fa.1)
            .and_then(|s| s.iter().find(|s| s.face == fb.1))
            .map(|s| s.same_direction);
        if let Some(same) = shared {
            self.found.coincident.push((fa, fb, same));
            let reach = self.tolerances.reach(pair_tolerance);
            self.edges_onto(fb, fa, reach)?;
            self.edges_onto(fa, fb, reach)?;
            return Ok(false);
        }
        // An edge of either face that lies on the other face's surface is where the faces meet
        // already: it is a section of the other face where it is inside it, and no piece is
        // traced along it. Of two edges along one curve, only the first face's is imprinted on
        // the other face.
        let known = self.known_edges(fa, fb);
        let mut imprinted = HashSet::new();
        for &(e, onto, _) in &known {
            if !imprinted.insert(e) {
                continue;
            }
            let from = if onto == fb { fa } else { fb };
            let along_first = onto == fa
                && self.found.mapping.edge(e.0, e.1).is_some_and(|m| {
                    m.along.iter().any(|a| {
                        matches!(a, EdgeAlong::Whole { .. })
                            && self.edges_of(fa).contains(&OperandEdge(fa.0, a.edge()))
                    })
                });
            if !along_first {
                self.parts_on_within(e, onto, from, None)?;
            }
        }
        Ok(true)
    }

    fn pair(
        &mut self,
        fa: FaceId,
        fb: FaceId,
        mut intersect: impl FnMut(
            FaceGeometry<'_>,
            FaceGeometry<'_>,
            &mut dyn FnMut() -> Vec<Point3>,
            &[golf_core::intersect::Known<'_>],
            f64,
            f64,
        ) -> Result<Meeting, golf_core::intersect::IntersectError>,
    ) -> Result<(), OpError> {
        let (Some(ga), Some(gb)) = (self.geometry(fa), self.geometry(fb)) else {
            return Ok(());
        };
        let parts = [self.leaf_parts(fa, &ga), self.leaf_parts(fb, &gb)];
        let [ga, gb] = [(ga, &parts[0]), (gb, &parts[1])].map(|(g, parts)| FaceGeometry {
            parts: parts.as_deref(),
            ..g
        });
        let pair_tolerance = self.pair_tolerance(fa, fb);
        let known = self.known_edges(fa, fb);
        // Curves in closed form are cut where the faces' edges meet the other face and at the
        // ends of the known edges, so their pieces never run partly along an edge.
        let reach = self.tolerances.reach(pair_tolerance);
        let cut = golf_core::intersect::meet_in_closed_form(
            ga.surface,
            gb.surface,
            pair_tolerance.bounded(),
        )?;
        let operands = self.operands;
        let stretches = known
            .iter()
            .filter_map(|&(e, _, range)| {
                let rec = operands[e.0].edge_record(e.1).ok()?;
                Some(golf_core::intersect::Known {
                    curve: rec.curve_local(),
                    range,
                    bounds: self.edge_boxes.proven.get(&e).copied(),
                    reach: self
                        .tolerances
                        .reach(self.found.owns.edge(e.0, e.1).looser(pair_tolerance)),
                })
            })
            .collect::<Vec<_>>();
        let surfaces = [ga.surface, gb.surface];
        let without_measurements = [fa, fb]
            .into_iter()
            .map(|f| self.found.owns.face_without_measurements(f.0, f.1))
            .fold(Own::of(self.tolerances.base()), Own::looser)
            .bounded();
        let mut trace = |tolerance: f64| {
            intersect(
                ga.clone(),
                gb.clone(),
                &mut || self.boundary_points(fa, fb),
                &stretches,
                reach,
                tolerance,
            )
        };
        // Where the faces' measured distances ask for closer tracing than it reaches, failing or
        // leaving a piece that is neither complete nor where the faces touch, the pair is traced
        // again to the tolerance its edges' tolerances alone give.
        let first = trace(pair_tolerance.bounded());
        let short = match &first {
            Ok(Meeting::Segments(segments)) => segments.iter().any(|s| !s.complete && !s.touching),
            Ok(Meeting::Coincident) => false,
            Err(_) => true,
        };
        let meeting = traced_again(
            first,
            short && pair_tolerance.bounded() < without_measurements,
            || trace(without_measurements),
        )
        .map_err(|_| OpError::Unsupported("an intersection that could not be traced"))?;
        let segments = match meeting {
            Meeting::Coincident => {
                // At a point on the first face, rather than its centre of area, which on a whole
                // cylinder is on its axis, where its normal is not defined.
                let probe = ga
                    .domain
                    .interior_point()
                    .map(|uv| surfaces[0].isometry * surfaces[0].geometry.point(uv));
                let same = probe
                    .and_then(|p| {
                        let na = self.operands[0]
                            .face_record(fa.1)
                            .ok()?
                            .surface_normal_at_local(p)
                            .ok()?;
                        let nb = self.operands[1]
                            .face_record(fb.1)
                            .ok()?
                            .surface_normal_at_local(p)
                            .ok()?;
                        Some(na.dot(nb) > 0.)
                    })
                    .ok_or(OpError::Invalid(
                        "coincident faces whose directions cannot be compared",
                    ))?;
                self.found.coincident.push((fa, fb, same));
                let reach = self.tolerances.reach(pair_tolerance);
                self.edges_onto(fb, fa, reach)?;
                self.edges_onto(fa, fb, reach)?;
                return Ok(());
            }
            Meeting::Segments(s) => s,
        };
        // Faces that are one over part of them are on each other there, as coincident faces are
        // where they overlap; the pieces of curve bound that part.
        if let Some(bound) = segments.iter().find(|s| s.apart.is_some()) {
            let p = bound.point(bound.curve.span() / 2.);
            let same = [fa, fb]
                .map(|f| {
                    self.operands[f.0]
                        .face_record(f.1)
                        .ok()
                        .and_then(|face| face.surface_normal_at_local(p).ok())
                })
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .map(|n| n[0].dot(n[1]) > 0.)
                .ok_or(OpError::Invalid(
                    "faces one over part of them whose directions cannot be compared",
                ))?;
            self.found.coincident.push((fa, fb, same));
        }
        if !cut {
            let known = known.iter().map(|&(e, _, _)| e).collect::<Vec<_>>();
            let pending = self.missing.len();
            self.check_boundary_points(fa, fb, &segments, &known)?;
            if self.missing.len() != pending {
                return Ok(());
            }
        }
        let edges = [self.domain_edges(fa), self.domain_edges(fb)].concat();
        // Faces that only touch at a point meet in a piece no longer than the reach of a point of
        // their tolerance, whose ends are one point; or in one that runs out and back along
        // itself to that point, which encloses nothing.
        let point = |segment: &golf_core::intersect::Segment| {
            let span = segment.curve.span();
            let at = |share: f64| segment.point(span * share);
            !segment.closed
                && (span <= reach
                    || (at(0.) - at(1.)).length() <= reach
                        && DOUBLED_SHARES
                            .iter()
                            .all(|&share| (at(share) - at(1. - share)).length() <= reach))
        };
        // A piece traced short of its box, or fitted short of the tolerance, is not used: it is
        // refused before the segments' crossings, which build the leaves of its curve.
        if segments.iter().any(|segment| {
            !segment.complete
                && !segment.touching
                && !point(segment)
                && self.edge_along(segment, &edges, reach).is_none()
                && self
                    .edge_in_band(segment, &edges, [fa, fb], pair_tolerance.bounded())
                    .is_none()
        }) {
            return Err(OpError::Unsupported(
                "a section that could not be traced to the tolerance",
            ));
        }
        if segments.iter().any(|s| s.touching) {
            self.found.touching.extend([fa, fb]);
        }
        // Whether a piece where the faces cross runs anywhere but along the pair's known edges.
        let mut crossed = false;
        let crossings = crossings(&segments, self.tolerances.base());
        for (segment, mut cuts) in segments.into_iter().zip(crossings) {
            cuts.extend(self.touches(&segment, &edges));
            cuts.sort_by(f64::total_cmp);
            let span = segment.curve.span();
            let [p, q] = segment.ends();
            if point(&segment) {
                continue;
            }
            let along = self.edge_along(&segment, &edges, reach);
            // A piece fitted short of the tolerance within its band of an edge is that edge; so is
            // a whole piece where the faces cross within the band of an edge that lies on the
            // other face, as where they are near tangent along it.
            let banded = match (along, segment.complete) {
                (None, false) => {
                    self.edge_in_band(&segment, &edges, [fa, fb], pair_tolerance.bounded())
                }
                (None, true) if !segment.touching => {
                    // The edge lies on the other face where the piece runs beside it.
                    let span = segment.curve.span();
                    let quarters = [0.25, 0.5, 0.75].map(|f| segment.point(span * f));
                    let on_other = known
                        .iter()
                        .filter(|&&(e, onto, _)| {
                            let (Some(g), Ok(rec)) =
                                (self.geometry(onto), self.operands[e.0].edge_record(e.1))
                            else {
                                return false;
                            };
                            let reach = self.tolerances.reach(self.found.owns.edge(e.0, e.1));
                            let (from, to) = rec.range();
                            quarters.iter().all(|x| {
                                rec.curve_local()
                                    .project_for_or(x, None, ProjectionRequest::Foot(reach))
                                    .is_ok_and(|t| {
                                        let t = in_range(
                                            t.0,
                                            (from.0, to.0),
                                            rec.curve_local().period(),
                                        );
                                        on_surface(
                                            g.surface,
                                            &rec.curve_local().point(Umm(t)),
                                            reach,
                                        )
                                    })
                            })
                        })
                        .map(|&(e, _, _)| e)
                        .collect::<Vec<_>>();
                    self.edge_in_band(&segment, &on_other, [fa, fb], pair_tolerance.bounded())
                }
                _ => None,
            };
            // Faces that touch along an edge of one of them, as the pieces of a sweep do, are
            // handled as the edge; touching anywhere else is a section that separates nothing, so
            // that the result has an edge there where the faces either side of it need one.
            // Where the faces only touch, the line is known only to within the band in which their
            // surfaces are within reach of each other, which is far wider than the reach: where an
            // edge lies inside that band, the edge is already there and the line adds nothing.
            // The edges may be a chain of them, as round a corner.
            let beside = || {
                [0.25, 0.5, 0.75].into_iter().all(|f| {
                    let h = DIFFERENCE_STEP * span;
                    let tangent = segment.point(span * f + h) - segment.point(span * f - h);
                    let x = segment.point(span * f);
                    edges
                        .iter()
                        .any(|&e| self.in_contact(e, &x, tangent, surfaces, reach))
                })
            };
            // A piece where the faces only touch, traced short of where it ends, separates nothing
            // and is not known well enough to be an edge.
            if segment.touching && along.is_none() && (!segment.complete || beside()) {
                continue;
            }
            // Stretches of an open segment along an edge of either face are that edge; only the
            // rest are new sections.
            // A segment along edges all the way is the edge its quarter points are on, as where
            // edges of both operands lie along it only one is imprinted on the other's face.
            let (own, alongside) = match (along.or(banded), segment.closed) {
                // Neither is known well enough to leave the edge anywhere.
                (Some(e), false) if banded.is_some() || segment.touching && !segment.complete => {
                    (Vec::new(), vec![e])
                }
                (Some(e), false) => match self.own_stretches(&segment, [fa, fb], &edges, span) {
                    (own, _) if own.is_empty() => (own, vec![e]),
                    split => split,
                },
                (None, false) if cut => (
                    vec![Stretch {
                        range: (0., span),
                        ends: [p, q],
                    }],
                    Vec::new(),
                ),
                (None, false) => self.own_stretches(&segment, [fa, fb], &edges, span),
                (Some(e), true) => (Vec::new(), vec![e]),
                (None, true) => (
                    vec![Stretch {
                        range: (0., span),
                        ends: [p, q],
                    }],
                    Vec::new(),
                ),
            };
            crossed |= !segment.touching
                && !(own.is_empty()
                    && !alongside.is_empty()
                    && alongside.iter().all(|e| known.iter().any(|(k, ..)| k == e)));
            #[cfg(debug_assertions)]
            for &e in &alongside {
                let other = if e.0 == 0 { fb } else { fa };
                // A section is along an edge within the edge's reach of it, and on the other
                // surface within its fit, so the edge where the section runs may be up to about
                // twice the reach from that surface; the edge may leave the surface past the
                // section. A section much shorter than the edge may only touch it, as a blend's
                // surface touches a straight edge, without the edge lying on that surface.
                let near = || {
                    let rec = self.operands[e.0].edge_record(e.1).ok()?;
                    let g = self.geometry(other)?;
                    let (from, to) = rec.range();
                    let curve = rec.curve_local();
                    // The edge's point nearest the segment, where the segment runs along it.
                    let p = (0..=ALONG_SAMPLES)
                        .map(|k| segment.point(span * k as f64 / ALONG_SAMPLES as f64))
                        .filter_map(|q| {
                            let t = curve.project(&q, None).ok()?.0;
                            let p = curve.point(Umm(in_range(t, (from.0, to.0), curve.period())));
                            Some(((p - q).length(), p))
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0))?
                        .1;
                    let touches = span < TOUCH_SHARE * (to.0 - from.0).abs();
                    Some(
                        touches
                            || on_surface(
                                g.surface,
                                &p,
                                2. * self.tolerances.reach(pair_tolerance),
                            ),
                    )
                };
                debug_assert!(
                    self.found.mapping.edge_on(self.operands, e.0, e.1, other.1)
                        || self.edges_of(other).contains(&e)
                        || near() == Some(true),
                    "an edge a section runs along that the mapping does not put on the other face"
                );
            }
            // Where stretches of the segment leave the edge, the edge is a section only along the
            // stretches that run along it: the others are sections of their own, which an edge
            // part beside them would only make a sliver with.
            let gaps = self.gaps_between(&own, span, [p, q]);
            for e in alongside {
                let ranges = match own.is_empty() {
                    true => vec![None],
                    false => self.edge_ranges(&segment, e, &gaps),
                };
                for (face, other) in [(fa, fb), (fb, fa)] {
                    if !self.edges_of(face).contains(&e) {
                        for &within in &ranges {
                            self.parts_on_within(e, face, other, within)?;
                        }
                    }
                }
            }
            let curve = Arc::new(SpaceCurve::free(segment.curve.clone(), segment.isometry));
            for stretch in own {
                self.new_sections(&segment, &curve, [fa, fb], (&edges, &cuts, !cut), stretch);
            }
        }
        // Faces that meet only along edges of theirs that lie on the other face touch there.
        if !known.is_empty() && !crossed {
            self.found.touching.extend([fa, fb]);
        }
        Ok(())
    }

    /// The sections of `segment` over `stretch`, on `curve`, split where it crosses the pair's
    /// other segments at `cuts`, and the pair's `edges` its ends are on split there.
    fn new_sections(
        &mut self,
        segment: &golf_core::intersect::Segment,
        curve: &Arc<SpaceCurve>,
        [fa, fb]: [FaceId; 2],
        (edges, cuts, traced): (&[OperandEdge], &[f64], bool),
        Stretch {
            range: (u0, u1),
            ends: [p, q],
        }: Stretch,
    ) {
        let mut endpoint = |x| {
            self.verified_end(
                [fa, fb],
                if traced && !segment.closed {
                    edges
                } else {
                    &[]
                },
                x,
            )
            .unwrap_or_else(|| {
                (
                    x,
                    self.on_edges_near(edges, [fa, fb], &x)
                        .unwrap_or_else(|| self.found.points.id(x)),
                )
            })
        };
        let (first, start) = endpoint(p);
        let (last, end) = if segment.closed {
            (first, start)
        } else {
            endpoint(q)
        };
        // The ends may be put at a point of an edge up to its reach away.
        for (x, id) in [(p, start), (q, end)] {
            let distance = (self.found.points.points[id] - x).length();
            self.found.points.reached(id, distance);
        }
        // An open stretch whose ends are one point is that point, unless it goes round from it and
        // back, as a curve traced from where it touches a face's boundary does.
        let one_point = !segment.closed && start == end;
        let round = one_point
            && (segment.point((u0 + u1) / 2.) - p).length() > self.tolerances.reach(Own::of(0.));
        if one_point && !round {
            return;
        }
        if !segment.closed {
            // An end is on the faces' boundary within their reach, which may be wider than an
            // edge's own.
            let reach = self.tolerances.reach(self.pair_tolerance(fa, fb));
            self.split_within(edges, &first, start, reach);
            self.split_within(edges, &last, end, reach);
        }
        let [pa, pb] = &segment.pcurves;
        let mut stops = vec![(u0, start)];
        for &u in cuts.iter().filter(|&&u| u > u0 && u < u1) {
            let id = self.found.points.id(segment.point(u));
            if stops.last().is_some_and(|&(_, last)| last == id) || id == end {
                continue;
            }
            stops.push((u, id));
        }
        stops.push((u1, end));
        let closed = (segment.closed || round) && stops.len() == 2;
        // How far each end is from the point it ends at, which may be another curve's end on the
        // same edge.
        let gap = [(p, start), (q, end)]
            .map(|(x, id)| (self.found.points.points[id] - x).length())
            .into_iter()
            .fold(0., f64::max);
        for pair in stops.windows(2) {
            self.found.sections.push(Section {
                curve: SectionCurve::New(curve.clone()),
                range: (pair[0].0, pair[1].0),
                ends: [pair[0].1, pair[1].1],
                closed,
                cuts: vec![(fa, fb, pa.clone()), (fb, fa, pb.clone())],
                tolerance: self
                    .tolerances
                    .base()
                    .max(segment.error.bound())
                    .max(segment.curve_error.bound() + segment.apart.map_or(0., f64::abs))
                    .max(gap),
                touching: segment.touching,
                apart: segment.apart,
            });
        }
    }

    /// The edge of `edges` that `segment` runs along: within the edge's reach, or
    /// [`BESIDE_SHARE`] of the faces' `reach`, of it.
    fn edge_along(
        &self,
        segment: &golf_core::intersect::Segment,
        edges: &[OperandEdge],
        reach: f64,
    ) -> Option<OperandEdge> {
        let span = segment.curve.span();
        // A segment may run a little past the faces' boxes, so its ends can be past the edge's; its
        // points a quarter of the way in are not.
        let quarters = [0.25, 0.5, 0.75].map(|f| segment.point(span * f));
        edges.iter().copied().find(|&e| {
            quarters.iter().all(|x| {
                self.on_edge(e, x).is_some()
                    || self.within_edge(e, x, BESIDE_SHARE * reach).is_some()
            })
        })
    }

    /// The edge of `edges` that `segment`, where `faces` are near tangent, is within `tolerance`
    /// of: at its quarter points the surfaces part by less than the tolerance between it and the
    /// edge, the distance times the sine of the angle between their normals, no further than the
    /// segment is long. The edge is beside each quarter point, not along the segment from it, and
    /// it and the points between them are on both faces' surfaces within the reach of the
    /// tolerance or of the edge's.
    fn edge_in_band(
        &self,
        segment: &golf_core::intersect::Segment,
        edges: &[OperandEdge],
        faces: [FaceId; 2],
        tolerance: f64,
    ) -> Option<OperandEdge> {
        let span = segment.curve.span();
        let h = DIFFERENCE_STEP * span;
        let quarters = ALONG_SHARES.map(|f| {
            let u = span * f;
            (
                segment.point(u),
                segment.point(u + h) - segment.point(u - h),
            )
        });
        let [Some(ga), Some(gb)] = faces.map(|f| self.geometry(f)) else {
            return None;
        };
        let sines = quarters.map(|(x, _)| {
            let [na, nb] = faces.map(|f| {
                self.operands[f.0]
                    .face_record(f.1)
                    .ok()
                    .and_then(|face| face.surface_normal_at_local(x).ok())
            });
            na.zip(nb).map(|(na, nb)| na.cross(nb).length())
        });
        // The surfaces part by the distance times the sine, so the edge may be the tolerance over
        // the sine away, where it lies on both.
        let within = |e: OperandEdge, (x, tangent): &(Point3, Vector3), sine: Option<f64>| {
            let reach = self
                .tolerances
                .reach(self.found.owns.edge(e.0, e.1).looser(Own::of(tolerance)));
            sine.is_some_and(|sine| {
                self.within_edge(e, x, (tolerance / sine).min(span))
                    .is_some()
                    && self.in_contact(e, x, *tangent, [ga.surface, gb.surface], reach)
            })
        };
        edges.iter().copied().find(|&e| {
            quarters
                .iter()
                .zip(sines)
                .all(|(x, sine)| within(e, x, sine))
        })
    }

    /// Where a vertex of the pair's `edges` lies on `segment` short of its ends.
    fn touches(&self, segment: &golf_core::intersect::Segment, edges: &[OperandEdge]) -> Vec<f64> {
        let span = segment.curve.span();
        let ends = segment.ends();
        let vertices = edges
            .iter()
            .filter_map(|&e| Some((e.0, self.operands[e.0].edge_record(e.1).ok()?.ends())))
            .flat_map(|(o, ends)| ends.map(|v| (o, v)))
            .collect::<HashSet<_>>();
        vertices
            .into_iter()
            .filter_map(|(o, v)| {
                let p = self.operands[o].vertex(v).ok()?.point_local();
                let reach = self.tolerances.reach(self.found.owns.vertex(o, v));
                if ends.iter().any(|end| (end - p).length() <= reach) {
                    return None;
                }
                let local = segment.isometry.inverse_transform_point(p);
                let u = segment
                    .curve
                    .project_for_or(
                        &local,
                        None,
                        ProjectionRequest::Parameter(rounding::of(span)),
                    )
                    .ok()?
                    .0;
                (u > 0. && u < span && (segment.point(u) - p).length() <= reach).then_some(u)
            })
            .collect()
    }

    /// Whether `p` is on both faces, each within its own tolerance rather than the other's.
    fn on_both(&self, faces: [FaceId; 2], p: &Point3) -> bool {
        faces.iter().all(|&f| {
            let own = self.found.owns.face(f.0, f.1).bounded();
            self.geometry(f)
                .is_some_and(|g| g.contains_trim(p, own.max(self.tolerances.base())))
        })
    }

    /// The stretches of `segment`, `span` long, that run along none of `edges` and whose middles
    /// are on both `faces` ([`Self::on_both`]), and the edges it runs along, where it is on one at
    /// two of [`ALONG_SAMPLES`] in a row and between them, for longer than [`ALONG_REACHES`] of the
    /// edge's reaches or within [`ALONG_SHARE`]'s angle of it. A stretch ends where halving finds the
    /// segment joins or leaves an edge, at the edge's vertex where that is within
    /// [`END_REACHES`] of the edge's reach.
    fn own_stretches(
        &self,
        segment: &golf_core::intersect::Segment,
        faces: [FaceId; 2],
        edges: &[OperandEdge],
        span: f64,
    ) -> (Vec<Stretch>, Vec<OperandEdge>) {
        // The parameter on each edge where a sample was last found on it, as samples along the
        // segment are found on an edge at nearby parameters.
        let hints = RefCell::new(HashMap::new());
        let on = |u: f64| {
            let p = segment.point(u);
            let mut hints = hints.borrow_mut();
            edges.iter().copied().find(|&e| {
                let t = self.on_edge_from(e, &p, hints.get(&e).copied());
                if let Some(t) = t {
                    hints.insert(e, t);
                }
                t.is_some()
            })
        };
        let at = |k: usize| span * k as f64 / ALONG_SAMPLES as f64;
        let marks = (0..=ALONG_SAMPLES).map(|k| on(at(k))).collect::<Vec<_>>();
        let mut along = (0..ALONG_SAMPLES)
            .map(|k| match (marks[k], marks[k + 1]) {
                (Some(a), Some(b)) if a == b && on((at(k) + at(k + 1)) / 2.) == Some(a) => Some(a),
                _ => None,
            })
            .collect::<Vec<_>>();
        // A run no longer than a few of the edge's reaches, whose ends' nearest points on the edge
        // are much nearer each other than the ends are, crosses the edge at an angle within its
        // reach rather than running along it.
        let crosses = |e: OperandEdge, from: f64, to: f64| {
            let (a, b) = (segment.point(from), segment.point(to));
            let Some(rec) = self.operands[e.0].edge_record(e.1).ok() else {
                return false;
            };
            let (Some(s), Some(t)) = (self.on_edge(e, &a), self.on_edge(e, &b)) else {
                return false;
            };
            let along =
                (rec.curve_local().point(Umm(t)) - rec.curve_local().point(Umm(s))).length();
            along < ALONG_SHARE * (b - a).length()
        };
        let mut k = 0;
        while k < along.len() {
            let Some(e) = along[k] else {
                k += 1;
                continue;
            };
            let run = along[k..].iter().take_while(|&&a| a == Some(e)).count();
            let reach = self.tolerances.reach(self.found.owns.edge(e.0, e.1));
            if at(run) <= ALONG_REACHES * reach && crosses(e, at(k), at(k + run)) {
                along[k..k + run].fill(None);
            }
            k += run;
        }
        let [p, q] = segment.ends();
        // A segment can run on a little past an edge's end, or beside an edge, off the face the
        // edge bounds.
        let on_both = |u: f64| self.on_both(faces, &segment.point(u));
        if along.iter().all(Option::is_none) {
            let whole = Stretch {
                range: (0., span),
                ends: [p, q],
            };
            return (
                on_both(span / 2.).then_some(whole).into_iter().collect(),
                Vec::new(),
            );
        }
        // Where the segment leaves or joins `edge` between `lo` and `hi`, starting on it or off it:
        // the end of the last halving that is on the edge, found on it as the later lookups of the
        // stretch's end find it, from no hint, so that it is found on the edge there too.
        let halved = |(mut lo, mut hi): (f64, f64), edge: OperandEdge, from_on: bool| {
            for _ in 0..ALONG_HALVINGS {
                let m = (lo + hi) / 2.;
                let on = self.on_edge(edge, &segment.point(m)).is_some();
                match on == from_on {
                    true => lo = m,
                    false => hi = m,
                }
            }
            if from_on { lo } else { hi }
        };
        let reach = self.tolerances.reach(Own::of(self.tolerances.base()));
        // Where the segment leaves or joins `edge` near `u`: at the edge's vertex there, with the
        // segment's parameter nearest it, or else at `u`. Halving finds where the segment is out of
        // the reach of the edge's curve, which past the edge's end is up to the reach beyond the
        // curve's end, itself up to the reach from the vertex: so within twice the edge's reach.
        let end = |u: f64, edge: OperandEdge| {
            let at = segment.point(u);
            let vertex = self.operands[edge.0]
                .edge_record(edge.1)
                .ok()
                .and_then(|rec| {
                    let near =
                        END_REACHES * self.tolerances.reach(self.found.owns.edge(edge.0, edge.1));
                    rec.ends()
                        .into_iter()
                        .filter_map(|v| self.operands[edge.0].vertex(v).ok())
                        .map(|v| v.point_local())
                        .find(|v| (v - at).length() <= near)
                });
            match vertex {
                Some(v) => (nearest(segment, v, u, span), v),
                None => (u, at),
            }
        };
        let mut own = Vec::new();
        let mut start = along[0].is_none().then_some((0., p));
        for k in 0..ALONG_SAMPLES {
            match (along[k], along.get(k + 1).copied().flatten()) {
                // Leaving an edge after sample k + 1.
                (Some(e), None) if k + 1 < ALONG_SAMPLES => {
                    start = Some(end(halved((at(k + 1), at(k + 2)), e, true), e));
                }
                // Joining an edge before sample k + 1.
                (None, Some(e)) => {
                    if let Some((s, from)) = start.take() {
                        let (u, to) = end(halved((at(k), at(k + 1)), e, false), e);
                        own.push(Stretch {
                            range: (s, u),
                            ends: [from, to],
                        });
                    }
                }
                _ => {}
            }
        }
        if let Some((s, from)) = start {
            own.push(Stretch {
                range: (s, span),
                ends: [from, q],
            });
        }
        // A stretch of no length is where the segment passes from one edge to the next.
        own.retain(|&Stretch { range, .. }| {
            range.1 - range.0 > reach && on_both((range.0 + range.1) / 2.)
        });
        // A stretch along an edge shorter than the samples' spacing is found between them, at most
        // two spacings long, with its middle on the edge; it is that edge.
        let spacing = span / ALONG_SAMPLES as f64;
        let (short, own): (Vec<_>, Vec<_>) = own
            .into_iter()
            .map(|stretch| {
                let (u0, u1) = stretch.range;
                let edge = (u1 - u0 <= SHORT_SPACINGS * spacing)
                    .then(|| on((u0 + u1) / 2.))
                    .flatten();
                (edge, stretch)
            })
            .partition(|(edge, _)| edge.is_some());
        let own = own
            .into_iter()
            .map(|(_, stretch)| stretch)
            .collect::<Vec<_>>();
        let mut alongside = along
            .into_iter()
            .chain(short.into_iter().map(|(edge, _)| edge))
            .flatten()
            .collect::<Vec<_>>();
        alongside.sort();
        alongside.dedup();
        (own, alongside)
    }

    /// The stretches of a segment `span` long, from `p` to `q`, between the new sections in `own`,
    /// which are in order along it.
    fn gaps_between(&self, own: &[Stretch], span: f64, [p, q]: [Point3; 2]) -> Vec<Stretch> {
        let mut gaps = Vec::new();
        let mut from = (0., p);
        for stretch in own {
            gaps.push(Stretch {
                range: (from.0, stretch.range.0),
                ends: [from.1, stretch.ends[0]],
            });
            from = (stretch.range.1, stretch.ends[1]);
        }
        gaps.push(Stretch {
            range: (from.0, span),
            ends: [from.1, q],
        });
        let reach = self.tolerances.reach(Own::of(self.tolerances.base()));
        gaps.retain(|g| g.range.1 - g.range.0 > reach);
        gaps
    }

    /// The parameters of `edge` over each of the `gaps` of `segment` that run along it, from where
    /// the gap's ends project onto the edge.
    fn edge_ranges(
        &self,
        segment: &golf_core::intersect::Segment,
        edge: OperandEdge,
        gaps: &[Stretch],
    ) -> Vec<Option<(f64, f64)>> {
        let Ok(rec) = self.operands[edge.0].edge_record(edge.1) else {
            return Vec::new();
        };
        let (from, to) = rec.range();
        let need = rounding::of(rounding::range_size(from.0, to.0));
        // A gap may run along several edges in turn: each takes the stretch of it on the edge,
        // from the gap's end, or its own end, at either side.
        gaps.iter()
            .filter_map(|g| {
                let (g0, g1) = g.range;
                let on = (0..=GAP_SAMPLES)
                    .filter_map(|k| {
                        let u = g0 + (g1 - g0) * k as f64 / GAP_SAMPLES as f64;
                        self.on_edge(edge, &segment.point(u)).map(|t| (k, t))
                    })
                    .collect::<Vec<_>>();
                let (&first, &last) = (on.first()?, on.last()?);
                // Where the gap's end sample is on the edge, the gap's end is put on it; otherwise
                // the edge ends inside the gap.
                let at_end = |x: &Point3, (k, t): (usize, f64), end: usize| {
                    let projected = (k == end)
                        .then(|| {
                            rec.curve_local()
                                .project_for_or(x, Some(Umm(t)), ProjectionRequest::Parameter(need))
                                .ok()
                        })
                        .flatten()
                        .map(|t| in_range(t.0, (from.0, to.0), rec.curve_local().period()));
                    match projected {
                        Some(t) => t,
                        None if (t - from.0).abs() < (t - to.0).abs() => from.0,
                        None => to.0,
                    }
                };
                let a = at_end(&g.ends[0], first, 0);
                let b = at_end(&g.ends[1], last, GAP_SAMPLES);
                ((a - b).abs() > 0.).then_some(Some((a.min(b), a.max(b))))
            })
            .collect()
    }

    /// Each edge bounding `from` that lies on the surface of `onto`, as sections of `onto` where it
    /// is inside it.
    fn edges_onto(&mut self, from: FaceId, onto: FaceId, reach: f64) -> Result<(), OpError> {
        let Some(g) = geometry(self.operands[onto.0], onto.1) else {
            return Ok(());
        };
        let surface = g.surface;
        for edge in self.edges_of(from) {
            let Ok(rec) = self.operands[edge.0].edge_record(edge.1) else {
                continue;
            };
            let (t0, t1) = (rec.range().0.0, rec.range().1.0);
            let on_surface = (0..=8).all(|k| {
                let p = rec.curve_local().point(Umm(t0 + (t1 - t0) * k as f64 / 8.));
                on_surface(surface, &p, self.tolerances.merge().max(reach))
            });
            if on_surface {
                self.parts_on_within(edge, onto, from, None)?;
            }
        }
        Ok(())
    }

    /// The parts of `edge` on `onto` within the reach of the edge and destination,
    /// and inside it, as sections of it, for the edge's parameters in `within` where given; `from`
    /// is the face the edge bounds. Where the edge leaves `onto` over one of its edges, the parts
    /// of it past there on the face across that edge are sections of that face too.
    fn parts_on_within(
        &mut self,
        edge: OperandEdge,
        onto: FaceId,
        from: FaceId,
        within: Option<(f64, f64)>,
    ) -> Result<(), OpError> {
        self.parts_on(edge, onto, from, within, None)
    }

    /// [`Self::parts_on_within`]; where `carried` on from a face across one of `onto`'s edges,
    /// only a part from where it came on that runs to the edge's end, where that end may end it,
    /// or to where it crosses one of `onto`'s edges, and carried on no further.
    fn parts_on(
        &mut self,
        edge: OperandEdge,
        onto: FaceId,
        from: FaceId,
        within: Option<(f64, f64)>,
        carried: Option<Carried>,
    ) -> Result<(), OpError> {
        let Some(g) = self.geometry(onto) else {
            return Ok(());
        };
        let Ok(rec) = self.operands[edge.0].edge_record(edge.1) else {
            return Ok(());
        };
        // A seam is no boundary of the face it bounds, which lies on both of its sides: it cuts
        // nothing, and where another edge lies along it, that edge is the one that does.
        if let Ok(face) = self.operands[from.0].face_record(from.1)
            && face
                .loops()
                .iter()
                .flatten()
                .filter(|c| c.edge_key() == edge.1)
                .count()
                > 1
        {
            return Ok(());
        }
        let sources = self.found.contributors.entry((onto, edge)).or_default();
        if !sources.contains(&from) {
            sources.push(from);
        }
        if self.clipped.contains(&(edge, onto)) {
            return Ok(());
        }
        if within.is_none() {
            self.clipped.insert((edge, onto));
        }
        let (mut t0, mut t1) = (rec.range().0.0, rec.range().1.0);
        if let Some((a, b)) = within {
            (t0, t1) = (t0.max(a), t1.min(b));
            if t1 <= t0 {
                return Ok(());
            }
        }
        // On the face's boundary counts as on it: a part along one of its edges is one. A part off
        // the face's surface is not on it, though a segment taken for the edge, as a short one by
        // the edge's end, can bring an edge only part of which lies on it.
        let reach = self.edge_face_reach(edge, onto);
        // Where the edge may enter or leave the face: where it meets the face's boundary edges,
        // and where it crosses one within both their reaches, as an edge within its reach of the
        // surface passes the face's edges no nearer than that, but for a crossing within that of
        // a meeting or an end, which is that one.
        let mut breaks = vec![t0, t1];
        // A measured on-surface run can be shorter than two samples of
        // the full edge. Preserve it as an interval in the common clip.
        for hit in self.crossings.get(&(edge, onto)).into_iter().flatten() {
            if let Some((a, b)) = self.resolved_stretch(edge, onto, hit)
                && b - a <= (t1 - t0) * ON_SURFACE_RUN as f64 / ALONG_SAMPLES as f64
            {
                breaks.extend([a, b]);
            }
        }
        let mut crossed = Vec::new();
        let onto_part = self.operands[onto.0];
        let merge = self.tolerances.merge();
        let edge_box = self.edge_box(edge).map(|bounds| bounds.grown(merge));
        let nearby = |other| {
            edge_box
                .zip(self.edge_box(other))
                .is_none_or(|(a, b)| a.overlaps(&b))
        };
        if let Ok(face) = onto_part.face_record(onto.1) {
            for c in face.loops().iter().flatten() {
                let e = OperandEdge(onto.0, c.edge_key());
                if nearby(e) {
                    self.breaks(edge, e, &mut breaks, &mut crossed);
                }
            }
        }
        Self::retain_crossings(&mut crossed, &breaks, |t| rec.curve_local().point(Umm(t)));
        let mut crossings = crossed
            .into_iter()
            .filter(|&(t, ..)| (t0..=t1).contains(&t))
            .map(|(t, e, u, _)| (t, e, u))
            .collect::<Vec<_>>();
        breaks.extend(crossings.iter().map(|c| c.0));
        breaks.retain(|t| (t0..=t1).contains(t));
        breaks.sort_by(f64::total_cmp);
        breaks.dedup_by(|a, b| (*a - *b).abs() <= f64::EPSILON * (t1 - t0).abs());
        let inside = |a: f64, b: f64| {
            let p = rec.curve_local().point(Umm((a + b) / 2.));
            g.contains_trim(&p, self.tolerances.base())
                && ALONG_SHARES.iter().all(|f| {
                    on_surface(
                        g.surface,
                        &rec.curve_local().point(Umm(a + (b - a) * f)),
                        reach,
                    )
                })
        };
        // A stretch along the face's boundary is kept apart from the stretches either side of it
        // inside the face: it only splits the boundary, where they are sections.
        let boundary = self
            .edges_of(onto)
            .into_iter()
            .filter(|&other| nearby(other))
            .collect::<Vec<_>>();
        // Where the edge runs beside one of the boundary's within the looser of their reaches, it
        // is along it there: the stretch's ends are breaks too.
        let beside = |t: f64| self.beside_edge(edge, t, &boundary);
        // Where the edge leaves or joins the face's surface for more than one sample is a break
        // too, so that only the stretch of an edge that lies on the surface is a part of it.
        let on = |t: f64| on_surface(g.surface, &rec.curve_local().point(Umm(t)), reach);
        // Only an edge off the surface somewhere is looked at all along: one on it at its ends,
        // quarters and middle is taken to be on it.
        let partly = [0., 1.]
            .iter()
            .chain(&ALONG_SHARES)
            .any(|f| !on(t0 + (t1 - t0) * f));
        let tests: Vec<BreakTest> = match partly {
            true => vec![(&beside, 1, false), (&on, ON_SURFACE_RUN, true)],
            false => vec![(&beside, 1, false)],
        };
        // Where the edge leaves the surface within its reach and a boundary edge's of that edge,
        // and as near an end or a meeting with the boundary, it leaves at that end or meeting.
        let met = breaks
            .iter()
            .map(|&t| rec.curve_local().point(Umm(t)))
            .collect::<Vec<_>>();
        for (test, least, leaves) in tests {
            let flags = (0..=ALONG_SAMPLES)
                .map(|k| t0 + (t1 - t0) * k as f64 / ALONG_SAMPLES as f64)
                .map(|t| (t, test(t)))
                .collect::<Vec<_>>();
            // Each sample's flag, false where it is true for fewer than `least` in a row.
            let runs = flags
                .chunk_by(|a, b| a.1 == b.1)
                .flat_map(|run| {
                    let keep = !run[0].1 || run.len() >= least;
                    run.iter().map(move |&(t, flag)| (t, flag && keep))
                })
                .collect::<Vec<_>>();
            for w in runs.windows(2).filter(|w| w[0].1 != w[1].1) {
                let (mut lo, mut hi) = (w[0].0, w[1].0);
                for _ in 0..BESIDE_BISECTIONS {
                    let middle = (lo + hi) / 2.;
                    match test(middle) == w[0].1 {
                        true => lo = middle,
                        false => hi = middle,
                    }
                }
                let t = (lo + hi) / 2.;
                let p = rec.curve_local().point(Umm(t));
                let touching = boundary.iter().find_map(|&e| {
                    let both = reach + self.tolerances.reach(self.found.owns.edge(e.0, e.1));
                    self.within_edge(e, &p, both).map(|_| both)
                });
                if !leaves
                    || touching.is_none_or(|both| met.iter().all(|m| (m - p).length() > both))
                {
                    breaks.push(t);
                }
            }
        }
        breaks.sort_by(f64::total_cmp);
        breaks.dedup_by(|a, b| (*a - *b).abs() <= f64::EPSILON * (t1 - t0).abs());
        let real_crossings = crossings.len();
        let mut tails = Vec::new();
        if carried.is_none()
            && breaks.len() >= 2
            && reach > merge
            && self
                .found
                .mapping
                .edge(edge.0, edge.1)
                .is_some_and(|m| m.on_faces.contains(&onto.1))
        {
            let last = breaks.len() - 1;
            for (end, next) in [(breaks[0], breaks[1]), (breaks[last], breaks[last - 1])] {
                let p = rec.curve_local().point(Umm(end));
                if !on(end) || g.contains(&p, self.tolerances.base()) || !inside(end, next) {
                    continue;
                }
                if let Some(exit) = self.projected_exit(edge, onto, &g, end, next)? {
                    tails.push(exit);
                }
            }
            for exit in &tails {
                breaks.push(exit.at);
                crossings.push((exit.at, exit.rim, exit.along));
            }
            breaks.sort_by(f64::total_cmp);
        }
        let along_boundary = |a: f64, b: f64| {
            ALONG_SHARES.iter().all(|f| {
                let t = a + (b - a) * f;
                let p = rec.curve_local().point(Umm(t));
                boundary.iter().any(|&e| self.on_edge(e, &p).is_some()) || beside(t)
            })
        };
        let mut parts: Vec<(f64, f64, bool)> = Vec::new();
        let within_face = breaks
            .windows(2)
            .map(|w| {
                // A projected exit assigns its tail to the neighbouring face, even when the
                // original face's trim allowance still contains it.
                tails
                    .iter()
                    .all(|exit| w[1] <= exit.at.min(exit.end) || w[0] >= exit.at.max(exit.end))
                    && inside(w[0], w[1])
            })
            .collect::<Vec<_>>();
        // Each stretch off the face beside one on it, with the break between them.
        let past = (0..within_face.len())
            .filter(|&k| !within_face[k])
            .flat_map(|k| {
                let before = (k > 0 && within_face[k - 1]).then_some(breaks[k]);
                let after = within_face.get(k + 1).copied().unwrap_or(false);
                let after = after.then_some(breaks[k + 1]);
                let (a, b) = (breaks[k], breaks[k + 1]);
                [before, after]
                    .into_iter()
                    .flatten()
                    .map(move |at| (a, b, at))
            })
            .collect::<Vec<_>>();
        let connected = |t| self.connected_corner(edge, t, onto, &boundary);
        for (k, w) in breaks.windows(2).enumerate() {
            if !within_face[k] {
                continue;
            }
            let along = along_boundary(w[0], w[1]) && !connected(w[0]) && !connected(w[1]);
            match parts.last_mut() {
                Some(last) if last.1 == w[0] && last.2 == along => last.1 = w[1],
                _ => parts.push((w[0], w[1], along)),
            }
        }
        parts.retain(|(s0, s1, _)| s1 - s0 > self.tolerances.base());
        let parts = parts
            .into_iter()
            .map(|(s0, s1, _)| {
                let beside_all = ALONG_SHARES.iter().all(|f| beside(s0 + (s1 - s0) * f));
                (s0, s1, beside_all && !connected(s0) && !connected(s1))
            })
            .collect::<Vec<_>>();
        // Carried on from another face, the edge runs on over this one only from where it came
        // on to where it crosses one of the face's edges into a face the mapping puts it on, or to
        // its own end where that may end it: a part that leaves the surface, or runs along the
        // face's edge, or crosses into a face it is not on, would be left loose.
        let (from_t, to_t) = (rec.range().0.0, rec.range().1.0);
        let at = |s: f64, t: f64| (s - t).abs() <= self.tolerances.base();
        let on_faces = self
            .found
            .mapping
            .edge(edge.0, edge.1)
            .map(|m| m.on_faces.clone())
            .unwrap_or_default();
        let crosses = |t: f64| {
            let p = rec.curve_local().point(Umm(t));
            let h = DIFFERENCE_STEP * (to_t - from_t).abs();
            let along = rec.curve_local().point(Umm(t + h)) - rec.curve_local().point(Umm(t - h));
            boundary.iter().any(|&e| {
                let both = reach + self.tolerances.reach(self.found.owns.edge(e.0, e.1));
                let (Some(u), Ok(other), Ok(faces)) = (
                    self.within_edge(e, &p, both),
                    self.operands[e.0].edge_record(e.1),
                    self.operands[e.0].edge_faces(e.1),
                ) else {
                    return false;
                };
                if !faces.iter().any(|f| *f != onto.1 && on_faces.contains(f)) {
                    return false;
                }
                let (a, b) = other.range();
                let k = DIFFERENCE_STEP * (b.0 - a.0).abs();
                let theirs =
                    other.curve_local().point(Umm(u + k)) - other.curve_local().point(Umm(u - k));
                along
                    .normalize_or_zero()
                    .cross(theirs.normalize_or_zero())
                    .length()
                    > BESIDE_TURN
            })
        };
        let ends_it =
            |c: Carried, o: f64| ((at(o, from_t) || at(o, to_t)) && c.end_ends) || crosses(o);
        let parts = match carried {
            Some(c) => parts
                .into_iter()
                .filter(|&(s0, s1, _)| {
                    (at(s0, c.at) && ends_it(c, s1)) || (at(s1, c.at) && ends_it(c, s0))
                })
                .collect(),
            None => parts,
        };
        let ends = parts
            .iter()
            .flat_map(|&(s0, s1, _)| [s0, s1])
            .collect::<Vec<_>>();
        for (s0, s1, beside_all) in parts {
            self.edge_part(edge, (s0, s1), (onto, from), beside_all, &crossings)?;
        }
        if carried.is_none() {
            for exit in tails {
                let range = (exit.at.min(exit.end), exit.at.max(exit.end));
                self.edge_part(
                    edge,
                    range,
                    (exit.neighbour, from),
                    false,
                    &[(exit.at, exit.rim, exit.along)],
                )?;
            }
            self.carry_across(edge, onto, from, (&past, &boundary))?;
            self.turn_at_crossings(edge, onto, &ends, &crossings[..real_crossings])?;
        }
        Ok(())
    }

    /// Where a part of `edge` on `onto`, whose surface the mapping puts the edge on all along,
    /// ends at one of the `crossings` with an edge of onto's boundary, the stretch of that
    /// boundary edge from the crossing to its own end is a section of each face `edge` bounds
    /// whose surface it lies on all the way, where the mapping puts that end on the face's
    /// boundary or another edge from it on its surface. The region of `onto` the part bounds
    /// lies on that face up to the boundary edge, as a fillet's strip beside its tangent line
    /// lies on a floor a little wider than its own: the face then has a region the same shape.
    fn turn_at_crossings(
        &mut self,
        edge: OperandEdge,
        onto: FaceId,
        ends: &[f64],
        crossings: &[(f64, OperandEdge, f64)],
    ) -> Result<(), OpError> {
        if !self
            .found
            .mapping
            .edge(edge.0, edge.1)
            .is_some_and(|m| m.on_faces.contains(&onto.1))
        {
            return Ok(());
        }
        let base = self.tolerances.base();
        let p = {
            crossings
                .iter()
                .filter(|&&(t, ..)| ends.iter().any(|&s| (s - t).abs() <= base))
                .map(|&(_, e, u)| (e, u))
                .collect::<Vec<_>>()
        };
        let faces = self.operands[edge.0]
            .edge_faces(edge.1)?
            .iter()
            .map(|&f| FaceId(edge.0, f))
            .collect::<Vec<_>>();
        for (e, u) in p {
            let (a, b) = {
                let rec = self.operands[e.0].edge_record(e.1)?;
                (rec.range().0.0, rec.range().1.0)
            };
            for &face in &faces {
                for (within, end) in [((a, u), a), ((u, b), b)] {
                    if within.1 - within.0 <= base || !self.end_on(e, end, face)? {
                        continue;
                    }
                    let carried = Carried {
                        at: u,
                        end_ends: true,
                    };
                    self.parts_on(e, face, onto, Some(within), Some(carried))?;
                }
            }
        }
        Ok(())
    }

    /// The part of `edge` over each stretch of it `past` the face `onto`, from a part on it, on
    /// the face across an edge of `boundary`, onto's, that the stretch leaves onto from within
    /// reach: an edge the mapping puts on onto's surface all along can run down the face and over
    /// its edge onto the next one, as a line beside a cylinder's tangent edge runs onto a fillet
    /// below it. The part runs on to where it crosses an edge of the face across, or to the
    /// edge's own end where the mapping puts that on the face's boundary or another edge from it
    /// on the face's surface all along. Not onto a face the mapping puts the edge on, whose parts
    /// are found from that face. Each stretch is given as its range and the break at the part on
    /// the face.
    fn carry_across(
        &mut self,
        edge: OperandEdge,
        onto: FaceId,
        from: FaceId,
        (past, boundary): (&[(f64, f64, f64)], &[OperandEdge]),
    ) -> Result<(), OpError> {
        let Ok(rec) = self.operands[edge.0].edge_record(edge.1) else {
            return Ok(());
        };
        let Some(found) = self.found.mapping.edge(edge.0, edge.1) else {
            return Ok(());
        };
        if !found.on_faces.contains(&onto.1) {
            return Ok(());
        }
        let on_faces = found.on_faces.clone();
        let reach = self.tolerances.reach(self.found.owns.edge(edge.0, edge.1));
        let point = |t: f64| rec.curve_local().point(Umm(t));
        let mut onward: Vec<(golf_core::part::FaceKey, (f64, f64), Carried)> = Vec::new();
        for &(a, b, t) in past {
            let p = point(t);
            let end = if t == a { b } else { a };
            for &e in boundary {
                // A stretch within reach of one point is at that point, which runs onto nothing.
                let both = reach + self.tolerances.reach(self.found.owns.edge(e.0, e.1));
                if self.within_edge(e, &p, both).is_none() || (point(a) - point(b)).length() <= both
                {
                    continue;
                }
                for &f in self.operands[e.0].edge_faces(e.1)? {
                    if f != onto.1
                        && !on_faces.contains(&f)
                        && !onward.iter().any(|o| o.0 == f && o.1 == (a, b))
                    {
                        let end_ends = self.end_on(edge, end, FaceId(onto.0, f))?;
                        onward.push((f, (a, b), Carried { at: t, end_ends }));
                    }
                }
            }
        }
        for (f, within, carried) in onward {
            self.parts_on(edge, FaceId(onto.0, f), from, Some(within), Some(carried))?;
        }
        Ok(())
    }

    /// Whether `edge` has an end at `t` that the mapping puts on an edge of `face`, or another
    /// edge from which it puts on the surface of `face` all along, which a stretch of the edge
    /// on that face then runs on into.
    fn end_on(&self, edge: OperandEdge, t: f64, face: FaceId) -> Result<bool, OpError> {
        let own = self.operands[edge.0];
        let other = self.operands[face.0];
        let rec = own.edge_record(edge.1)?;
        let Some((_, v)) = [rec.range().0.0, rec.range().1.0]
            .into_iter()
            .zip(rec.ends())
            .find(|&(end, _)| (t - end).abs() <= self.tolerances.base())
        else {
            return Ok(false);
        };
        let onward = own.vertex_edges(v)?.iter().any(|&g| {
            g != edge.1
                && self
                    .found
                    .mapping
                    .edge(edge.0, g)
                    .is_some_and(|m| m.on_faces.contains(&face.1))
        });
        let edges = other.face(face.1)?.edges()?;
        Ok(onward
            || match self.found.mapping.vertex(edge.0, v) {
                Some(VertexMatch::OnEdge { edge: g, .. }) => edges.contains(&g),
                Some(VertexMatch::Vertex(w)) => edges
                    .iter()
                    .filter_map(|&g| other.edge_record(g).ok())
                    .any(|g| g.ends().contains(&w)),
                _ => false,
            })
    }

    // An isolated transverse crossing counts even outside the strict merge distance.
    // Near an end or an existing stop, keep the more precise event.
    fn retain_crossings(
        crossed: &mut Vec<(f64, OperandEdge, f64, f64)>,
        breaks: &[f64],
        point: impl Fn(f64) -> Point3,
    ) {
        let met_at = breaks.iter().map(|&t| point(t)).collect::<Vec<_>>();
        crossed.retain(|&(t, _, _, both)| {
            let p = point(t);
            met_at.iter().all(|m| (m - p).length() > both)
        });
    }

    // The edge can clear the rim in 3D while its projection leaves the trim. Only
    // carry the remaining arc when its end connects on the neighbouring face.
    fn projected_exit(
        &self,
        edge: OperandEdge,
        onto: FaceId,
        g: &FaceGeometry<'_>,
        end: f64,
        next: f64,
    ) -> Result<Option<ProjectedExit>, OpError> {
        let curve = self.operands[edge.0].edge_record(edge.1)?.curve_local();
        let point = |t| curve.point(Umm(t));
        let base = self.tolerances.base();
        let reach = self.edge_face_reach(edge, onto);
        let mut outside = end;
        let mut inside = (end + next) / 2.;
        for _ in 0..BESIDE_BISECTIONS {
            let mid = (inside + outside) / 2.;
            if g.contains(&point(mid), base) {
                inside = mid;
            } else {
                outside = mid;
            }
        }
        let at = (inside + outside) / 2.;
        let x = point(at);
        if (x - point(end)).length() <= reach || (x - point(next)).length() <= reach {
            return Ok(None);
        }
        let part = self.operands[onto.0];
        let nearest = self
            .domain_edges(onto)
            .into_iter()
            .filter_map(|rim| {
                let along = self.within_edge(rim, &x, reach)?;
                let gap = (part
                    .edge_record(rim.1)
                    .ok()?
                    .curve_local()
                    .point(Umm(along))
                    - x)
                    .length();
                Some((rim, along, gap))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((rim, along, gap)) = nearest else {
            return Ok(None);
        };
        let both = self.tolerances.reach(self.found.owns.edge(edge.0, edge.1))
            + self.tolerances.reach(self.found.owns.edge(rim.0, rim.1));
        if gap <= both {
            return Ok(None);
        }
        for &f in part.edge_faces(rim.1)? {
            let neighbour = FaceId(onto.0, f);
            if f == onto.1
                || self
                    .found
                    .mapping
                    .edge(edge.0, edge.1)
                    .is_some_and(|m| m.on_faces.contains(&f))
                || !self.end_on(edge, end, neighbour)?
            {
                continue;
            }
            let Some(h) = geometry(part, f) else {
                continue;
            };
            // The carried section starts off the rim by the measured gap. Bound
            // its departure from the next surface by that gap and its own reach.
            let adjacent = self.edge_face_reach(edge, neighbour);
            // A continuation must change surfaces. A curve already on the
            // neighbour is clipped by that face in its own right.
            if on_surface(h.surface, &point((at + next) / 2.), adjacent) {
                continue;
            }
            let allowance = gap + adjacent;
            let exit = ProjectedExit {
                at,
                end,
                rim,
                along,
                neighbour,
            };
            // Decline a second rim crossing. The continuation has only one handoff.
            let mut hits = Vec::new();
            let mut crossed = Vec::new();
            for other in self.domain_edges(neighbour) {
                if other != rim {
                    self.breaks(edge, other, &mut hits, &mut crossed);
                }
            }
            // Use the same isolated crossings as clipping. A stop so near
            // the endpoint that split_at takes it as the end is not another exit.
            let mut stops = vec![at, end];
            stops.extend_from_slice(&hits);
            Self::retain_crossings(&mut crossed, &stops, point);
            hits.extend(crossed.into_iter().map(|c| c.0));
            let end_reach = self.tolerances.reach(self.found.owns.edge(edge.0, edge.1));
            if hits.iter().any(|&t| exit.meets_inside(t, end_reach, point)) {
                continue;
            }
            if (0..=ALONG_SAMPLES).all(|i| {
                let p = point(at + (end - at) * i as f64 / ALONG_SAMPLES as f64);
                let trim_reach = if i == ALONG_SAMPLES { end_reach } else { base };
                (i == 0 || h.contains(&p, trim_reach)) && on_surface(h.surface, &p, allowance)
            }) {
                return Ok(Some(exit));
            }
        }
        Ok(None)
    }

    // A tight edge leaving this corner can cross the rim separately, even
    // within the loose edge's reach. Look up the crossing before either
    // section is drawn so the result is independent of face order.
    fn connected_corner(
        &self,
        edge: OperandEdge,
        t: f64,
        face: FaceId,
        boundary: &[OperandEdge],
    ) -> bool {
        let part = self.operands[edge.0];
        let Ok(record) = part.edge_record(edge.1) else {
            return false;
        };
        let (a, b) = record.range();
        let Some((_, vertex)) = [a.0, b.0]
            .into_iter()
            .zip(record.ends())
            .find(|(s, _)| (*s - t).abs() <= Tolerances::same_parameter(b.0 - a.0))
        else {
            return false;
        };
        let reach = self.tolerances.reach(self.found.owns.edge(edge.0, edge.1));
        let x = record.curve_local().point(Umm(t));
        if boundary.iter().any(|&rim| self.on_edge(rim, &x).is_some()) {
            return false;
        }
        let Some(g) = geometry(self.operands[face.0], face.1) else {
            return false;
        };
        let Ok(incident) = part.vertex_edges(vertex) else {
            return false;
        };
        incident.iter().any(|&k| {
            let connector = OperandEdge(edge.0, k);
            let tight = self.tolerances.reach(self.found.owns.edge(edge.0, k));
            if tight >= reach {
                return false;
            }
            let Ok(other) = part.edge_record(k) else {
                return false;
            };
            let start = if other.ends()[0] == vertex {
                other.range().0.0
            } else {
                other.range().1.0
            };
            let corner = other.curve_local().point(Umm(start));
            boundary.iter().any(|&rim| {
                if self.within_edge(rim, &corner, reach).is_none() {
                    return false;
                }
                let mut hits = Vec::new();
                let mut crossed = Vec::new();
                self.breaks(connector, rim, &mut hits, &mut crossed);
                let (lo, hi) = other.range();
                let mut stops = vec![lo.0, hi.0];
                stops.extend_from_slice(&hits);
                Self::retain_crossings(&mut crossed, &stops, |u| other.curve_local().point(Umm(u)));
                hits.extend(crossed.into_iter().map(|c| c.0));
                hits.into_iter().any(|u| {
                    let gap = (other.curve_local().point(Umm(u)) - corner).length();
                    if gap <= tight || gap > reach {
                        return false;
                    }
                    let mid = other.curve_local().point(Umm((u + start) / 2.));
                    g.contains(&mid, self.tolerances.base())
                        && on_surface(g.surface, &mid, self.edge_face_reach(connector, face))
                })
            })
        })
    }

    /// Part of `edge` as a section of `face`, which `other`, the face the edge bounds, lies on or
    /// crosses; only a split of the boundary where the part runs `beside` it. `crossings` are
    /// where the edge crosses edges of the face's boundary within the reach given with each.
    fn edge_part(
        &mut self,
        edge: OperandEdge,
        (s0, s1): (f64, f64),
        (face, other): (FaceId, FaceId),
        beside: bool,
        crossings: &[(f64, OperandEdge, f64)],
    ) -> Result<(), OpError> {
        let key = (
            face,
            edge,
            (s0 / self.tolerances.base()).round() as i64,
            (s1 / self.tolerances.base()).round() as i64,
        );
        if !self.made.insert(key) {
            return Ok(());
        }
        let Ok(rec) = self.operands[edge.0].edge_record(edge.1) else {
            return Ok(());
        };
        let curve = rec.curve_local();
        // Along the boundary of `face`, over one of its edges or several, the part only splits
        // them at the part's own edge's vertices, which are exact where the part's ends are not.
        let [p, q] = [s0, s1].map(|t| curve.point(Umm(t)));
        let boundary = self.edges_of(face);
        for &other in &boundary {
            for [t, u] in self.strip_crossings(edge, other) {
                if !(s0..=s1).contains(&t) {
                    continue;
                }
                let id = self
                    .active(edge, t)
                    .unwrap_or_else(|| self.found.points.id(curve.point(Umm(t))));
                self.split_at(edge, t, id);
                self.split_at(other, u, id);
            }
        }
        let along_boundary = beside
            || (0..=ALONG_SAMPLES).all(|k| {
                let x = curve.point(Umm(s0 + (s1 - s0) * k as f64 / ALONG_SAMPLES as f64));
                boundary.iter().any(|&e| self.on_edge(e, &x).is_some())
            });
        if along_boundary {
            // A vertex beside one of the boundary's within the part's reach is at it: the
            // boundary is not split again there.
            let reach = self.tolerances.reach(self.found.owns.edge(edge.0, edge.1));
            let corners = boundary
                .iter()
                .filter_map(|&e| {
                    self.operands[e.0]
                        .edge_record(e.1)
                        .ok()
                        .map(|r| (e.0, r.ends()))
                })
                .flat_map(|(o, ends)| {
                    ends.map(|v| self.operands[o].vertex(v).map(|v| v.point_local()))
                })
                .collect::<Result<Vec<_>, _>>()?;
            for v in rec.ends() {
                let (Ok(vertex), Some(&id)) = (
                    self.operands[edge.0].vertex(v),
                    self.found.vertices.get(&(edge.0, v)),
                ) else {
                    continue;
                };
                let p = vertex.point_local();
                if corners.iter().any(|c| (c - p).length() <= reach) {
                    continue;
                }
                self.split(&boundary, &p, id);
            }
            return Ok(());
        }
        let (from, to) = rec.range();
        let closed = rec.ends()[0] == rec.ends()[1]
            && (s0 - from.0).abs() <= self.tolerances.base()
            && (s1 - to.0).abs() <= self.tolerances.base();
        // At an end of the edge, the part's end is the edge's vertex, as the edge's stops are.
        let vertex_at = |s: f64| {
            [from.0, to.0]
                .into_iter()
                .zip(rec.ends())
                .find(|&(t, _)| (s - t).abs() <= self.tolerances.base())
                .and_then(|(_, v)| self.found.vertices.get(&(edge.0, v)).copied())
        };
        // Where the edge is split already within its reach, as where a section traced across the
        // face ends on it, the part's end is that split's point: the edge has one point there.
        let reach = self.tolerances.reach(self.found.owns.edge(edge.0, edge.1));
        let split_at = |s: f64| {
            let at = curve.point(Umm(s));
            self.found
                .splits
                .get(&edge)
                .into_iter()
                .flatten()
                .map(|&(t, id)| ((curve.point(Umm(t)) - at).length(), id))
                .filter(|&(d, _)| d <= reach)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, id)| id)
        };
        let start = vertex_at(s0)
            .or_else(|| self.active(edge, s0))
            .or_else(|| split_at(s0))
            .unwrap_or_else(|| self.found.points.id(p));
        let end = match closed {
            true => start,
            false => vertex_at(s1)
                .or_else(|| self.active(edge, s1))
                .or_else(|| split_at(s1))
                .unwrap_or_else(|| self.found.points.id(q)),
        };
        // A part whose ends are one point is that point.
        if !closed && start == end {
            return Ok(());
        }
        let boundary = self.edges_of(face);
        if !closed {
            self.split_at(edge, s0, start);
            self.split_at(edge, s1, end);
            // An end where the edge leaves the boundary beside it is within the edge's reach of
            // it; one where it crosses a boundary edge within both their reaches is on that edge.
            for (x, id, s) in [(p, start, s0), (q, end, s1)] {
                match crossings
                    .iter()
                    .find(|c| (c.0 - s).abs() <= self.tolerances.base())
                {
                    Some(&(_, e, t)) => self.split_at(e, t, id),
                    None if self.connected_corner(edge, s, face, &boundary) => (),
                    None => self.split_within(&boundary, &x, id, reach),
                }
            }
        }
        let on = self.operands[face.0].face_record(face.1)?;
        let surface = on.owned_surface_local();
        let uncertainty = Uncertainty {
            curve: rec.tolerance(),
            surface: on.tolerance(),
        };
        let whole_edge = (s0 - from.0).abs() <= self.tolerances.base()
            && (s1 - to.0).abs() <= self.tolerances.base();
        // A part short of an edge that leaves the surface past it, so far that no pcurve of the
        // whole curve fits, has one of its own stretch. So does a part of a periodic curve that
        // runs past the end of the period the pcurve of the whole curve was fitted over.
        let part = (Umm(s0), Umm(s1));
        let (pcurve, whole) = match pcurve_on(&surface, curve, self.tolerances.base(), uncertainty)
        {
            Ok((pcurve, error)) if pcurve_covers_edge(&pcurve, curve, part) => (pcurve, error),
            Err(e) if whole_edge => return Err(e),
            _ => pcurve_over(&surface, curve, part, self.tolerances.base(), uncertainty)?,
        };
        // The fit's error is over the whole edge, which may leave the surface past the part: a
        // part short of the edge takes its own, measured at samples along it.
        let error = match whole_edge {
            true => whole,
            false => (0..=ALONG_SAMPLES)
                .map(|k| s0 + (s1 - s0) * k as f64 / ALONG_SAMPLES as f64)
                .map(|t| {
                    let uv = pcurve.point(Umm(t));
                    let on = surface.isometry * surface.geometry.point(uv);
                    (curve.point(Umm(t)) - on).length()
                })
                .fold(0., f64::max)
                .min(whole),
        };
        self.found.sections.push(Section {
            curve: SectionCurve::Edge(edge),
            range: (s0, s1),
            ends: [start, end],
            closed,
            cuts: vec![(face, other, pcurve)],
            tolerance: rec.tolerance().max(error),
            touching: false,
            apart: None,
        });
        Ok(())
    }
}

/// Where each segment crosses the others, as increasing parameters along it. The segments of one
/// pair of faces cross only where the surfaces touch.
fn crossings(segments: &[golf_core::intersect::Segment], tolerance: f64) -> Vec<Vec<f64>> {
    let tracks = segments
        .iter()
        .map(|s| placed(&s.curve, s.isometry))
        .collect::<Vec<_>>();
    let ranged = segments
        .iter()
        .zip(&tracks)
        .map(|(s, track)| Ranged::new(track, (0., s.curve.span())))
        .collect::<Vec<_>>();
    let mut found = vec![Vec::new(); segments.len()];
    for i in 0..segments.len() {
        for j in i + 1..segments.len() {
            for m in ranged[i].intersections(&ranged[j], tolerance) {
                found[i].extend(m.on_a());
                found[j].extend(m.on_b());
            }
        }
    }
    for (list, segment) in found.iter_mut().zip(segments) {
        let span = segment.curve.span();
        list.retain(|&u| u > tolerance && u < span - tolerance);
        list.sort_by(f64::total_cmp);
        list.dedup_by(|x, y| (*x - *y).abs() <= tolerance);
    }
    found
}

/// The parameter `t` taken into `range`: for a curve of `period`, into the period from the range's
/// start first, and past the range's end, to whichever end is nearer round the period.
pub(crate) fn in_range(t: f64, (from, to): (f64, f64), period: Option<f64>) -> f64 {
    let t = match period {
        Some(period) => {
            let t = from + (t - from).rem_euclid(period);
            match t > to && from + period - t < t - to {
                true => from,
                false => t,
            }
        }
        None => t,
    };
    t.clamp(from, to)
}

/// `first`, or where `retry` is true, what `again` gives, unless that fails and `first` did not.
fn traced_again<T, E>(
    first: Result<T, E>,
    retry: bool,
    again: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    if !retry {
        return first;
    }
    match (first, again()) {
        (Ok(first), Err(_)) => Ok(first),
        (_, again) => again,
    }
}

#[cfg(test)]
mod retry_tests {
    #[test]
    fn pair_retries_the_intersection_with_the_same_trim_allowances() {
        use super::*;
        let (mut part, _) = crate::primitives::cuboid(1., 1., 1.).expect("cube");
        let edge = part.edges().next().expect("cube edge").0;
        part.edit(|op| -> Result<(), golf_core::part::OperationError> {
            let mut batch = op.batch()?;
            let edge = batch.edge(edge)?;
            batch.raise_edge_tolerance(edge, 1e-3, golf_core::part::Reason::Gap)?;
            batch.materialize().map(|_| ())
        })
        .expect("raise one edge");
        let mut builder = Builder::new(
            [part.view(), part.view()],
            Tolerances::new(1e-7),
            Mapping::default(),
        )
        .expect("section builder");
        let faces = part
            .faces()
            .filter(|(f, _)| {
                builder.owns().face_without_measurements(0, *f).bounded()
                    > builder.owns().face(0, *f).bounded()
            })
            .map(|(f, _)| f)
            .collect::<Vec<_>>();
        let [f, other] = faces[..] else {
            panic!("the loose edge bounds two precise faces");
        };
        let expected = [(0, f), (1, other)].map(|(o, f)| {
            builder
                .owns()
                .trim_precision(o, f)
                .expect("local trim allowances")
                .coedges
                .clone()
        });
        let measured = builder
            .pair_tolerance(FaceId(0, f), FaceId(1, other))
            .bounded();
        let without = builder.owns().face_without_measurements(0, f).bounded();
        assert!(without > measured);
        let mut calls = Vec::new();
        builder
            .pair(
                FaceId(0, f),
                FaceId(1, other),
                |a, b, seeds, known, reach, tolerance| {
                    let allowances = [&a, &b].map(|g| {
                        g.trim_precision
                            .as_ref()
                            .expect("intersection receives trim precision")
                            .coedges
                            .clone()
                    });
                    assert_eq!(allowances, expected);
                    calls.push(tolerance);
                    if calls.len() == 1 {
                        // Force one failed solve; the retry calls the real intersector.
                        return Err(golf_core::intersect::IntersectError::Unresolved(
                            golf_core::intersect::UnresolvedSection::StoppedShort,
                        ));
                    }
                    let meeting = golf_core::intersect::face_face_given(
                        a, b, seeds, known, reach, tolerance,
                    )?;
                    let Meeting::Segments(segments) = &meeting else {
                        panic!("perpendicular planes cross");
                    };
                    assert_eq!(segments.len(), 1);
                    assert!(segments[0].complete);
                    Ok(meeting)
                },
            )
            .expect("the real retried intersection succeeds");
        assert_eq!(calls, [measured, without]);
        assert_eq!(builder.found.coincident, []);
    }

    #[test]
    fn a_trace_is_kept_where_no_retry_is_asked_for() {
        let traced = super::traced_again::<_, ()>(Ok("first"), false, || panic!("not retraced"));
        assert_eq!(traced, Ok("first"));
    }

    #[test]
    fn a_retried_trace_takes_the_second_where_it_succeeds() {
        assert_eq!(
            super::traced_again::<_, ()>(Ok("first"), true, || Ok("again")),
            Ok("again")
        );
        assert_eq!(
            super::traced_again(Err("first"), true, || Ok("again")),
            Ok("again")
        );
    }

    #[test]
    fn a_retried_trace_keeps_the_first_where_only_the_second_fails() {
        assert_eq!(
            super::traced_again(Ok("first"), true, || Err("again")),
            Ok("first")
        );
        assert_eq!(
            super::traced_again::<&str, _>(Err("first"), true, || Err("again")),
            Err("again")
        );
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::PI;

    use golf_core::part::Part;
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;

    use super::*;

    #[test]
    fn the_edge_foot_locates_a_near_point_and_a_point_far_from_the_curve() {
        let ellipse = golf_core::geometry::Ellipse::full(1., 1.).expect("unit ellipse");
        let curve = SpaceCurve::free(
            golf_core::geometry::Curve::Ellipse(ellipse),
            golf_spaces::Rigid::IDENTITY,
        );
        let foot = curve.point(Umm(0.7));
        let hint = Some(Umm(1.));
        for (query, need) in [(foot, 1e-8), (foot * 1e-10, 1e-3)] {
            let t = curve
                .borrowed()
                .project_for_or(&query, hint, ProjectionRequest::Foot(need))
                .expect("resolvable edge foot");
            assert!(curve.point(t).distance(foot) <= need);
        }
    }

    #[test]
    fn a_point_joined_after_others_were_joined_to_it_keeps_them_within_its_spread() {
        // Three points along x, each further apart than the merge distance: the third is joined
        // to the second, then the second to the first, so the third ends up 0.03 from the root.
        let mut points = Points::new(Tolerances::new(golf_core::part::BASE_TOLERANCE));
        let [a, b, c] = [0., 0.01, 0.03].map(|x| points.id(Point3::new(x, 0., 0.)));
        points.join(b, c);
        points.join(a, b);
        assert_eq!(points.root(c), a);
        assert!(
            points.joined_tolerance(a)
                >= (points.points[c] - points.points[a]).length() + points.tolerance(c),
            "the root's spread holds the third point and its tolerance"
        );
    }

    #[test]
    fn an_edge_that_only_touches_a_face_by_its_end_makes_no_section_of_it() {
        // A unit cube turned a sixth of a turn about x, its corner at the middle of the top of a
        // cube of side 2: its edge along its own y rises from that corner, over the top face.
        let base = crate::cuboid(2., 2., 2.).expect("the box is valid").0;
        let turn = Isometry3::from_parts(
            Vector3::new(1., 1., 2.),
            Rotation3::from_axis_angle(Vector3::X, PI / 6.),
        );
        let mut tilted = crate::cuboid(1., 1., 1.).expect("the box is valid").0;
        tilted
            .edit(|op| {
                op.move_by(&turn)?;
                op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
            })
            .expect("rigid placement");
        let corner = Point3::new(1., 1., 2.);
        let far = Point3::new(
            1.,
            1. + golf_spaces::real::cos(PI / 6.),
            2. + golf_spaces::real::sin(PI / 6.),
        );
        let at = |part: &Part, v: VertexKey| part.vertex(v).map(|r| r.point_local()).ok();
        let near = |p: Option<Point3>, q: Point3| p.is_some_and(|p| (p - q).length() <= 1e-9);
        let (edge, _) = tilted
            .edges()
            .find(|(_, rec)| {
                let [a, b] = rec.ends().map(|v| at(&tilted, v));
                near(a, corner) && near(b, far) || near(a, far) && near(b, corner)
            })
            .expect("the edge from the corner");
        let from = tilted
            .faces()
            .map(|(f, _)| f)
            .find(|&f| {
                tilted
                    .face(f)
                    .is_ok_and(|face| face.loops().iter().flatten().any(|c| c.edge_key() == edge))
            })
            .expect("a face the edge bounds");
        let top = base
            .faces()
            .map(|(f, _)| f)
            .find(|&f| {
                geometry(base.view(), f).is_some_and(|g| {
                    g.domain
                        .interior_point()
                        .map(|uv| g.surface.isometry * g.surface.geometry.point(uv))
                        .is_some_and(|p| (p.z - 2.).abs() <= 1e-9)
                })
            })
            .expect("the top face");
        let mut b = Builder::new(
            [base.view(), tilted.view()],
            Tolerances::new(golf_core::part::BASE_TOLERANCE),
            Mapping::new(),
        )
        .expect("complete operands");
        b.parts_on_within(OperandEdge(1, edge), FaceId(0, top), FaceId(1, from), None)
            .expect("the edge is looked at");
        assert!(b.found.sections.is_empty(), "{:?}", b.found.sections.len());
    }

    #[test]
    fn a_parameter_just_outside_a_closed_curve_s_range_is_at_the_nearer_end() {
        // Three quarters of a circle of radius 10, its parameter the length along it.
        let (range, period) = ((0., 15. * PI), Some(20. * PI));
        assert_eq!(in_range(-1e-6, range, period), 0.);
        assert_eq!(in_range(20. * PI - 1e-6, range, period), 0.);
        assert_eq!(in_range(15. * PI + 1e-6, range, period), 15. * PI);
        assert_eq!(in_range(35. * PI + 1., range, period), 15. * PI);
        assert_eq!(in_range(-1e-6, range, None), 0.);
    }

    /// The face of `part` whose point inside `keep` accepts.
    pub(super) fn face_where(
        part: &Part,
        keep: impl Fn(Point3) -> bool,
    ) -> golf_core::part::FaceKey {
        part.faces()
            .map(|(f, _)| f)
            .find(|&f| {
                geometry(part.view(), f).is_some_and(|g| {
                    g.domain
                        .interior_point()
                        .map(|uv| g.surface.isometry * g.surface.geometry.point(uv))
                        .is_some_and(&keep)
                })
            })
            .expect("the face")
    }

    #[test]
    fn a_section_traced_short_of_the_faces_boundaries_is_refused() {
        // A cube of side 10 and a slab across its top, x from 4 to 6: the slab's face x = 4 meets
        // the cube's top along y from 0 to 10. Traced only to y = 5, inside both faces, the
        // section is refused there; traced across, it is not.
        let mut cube = crate::cuboid(10., 10., 10.).expect("the box is valid").0;
        let (rim, _) = edge_between(&cube, Point3::new(0., 10., 10.), Point3::new(10., 10., 10.));
        cube.edit(|op| {
            let mut batch = op.batch()?;
            let edge = batch.edge(rim)?;
            batch.set_edge_tolerance(edge, 0.001, false)?;
            batch.materialize()
        })
        .expect("loose rim on accurate faces");
        let mut slab = crate::cuboid(2., 20., 20.).expect("the box is valid").0;
        slab.edit(|op| {
            op.move_by(&Isometry3::translation(4., -5., 5.))?;
            op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
        })
        .expect("rigid placement");
        let top = face_where(&cube, |p| (p.z - 10.).abs() <= 1e-9);
        let side = face_where(&slab, |p| (p.x - 4.).abs() <= 1e-9);
        let mut b = Builder::new(
            [cube.view(), slab.view()],
            Tolerances::new(golf_core::part::BASE_TOLERANCE),
            Mapping::new(),
        )
        .expect("complete operands");
        let (fa, fb) = (FaceId(0, top), FaceId(1, side));
        let [ga, gb] = [(cube.view(), top), (slab.view(), side)]
            .map(|(part, f)| geometry(part, f).expect("the face has geometry"));
        let Meeting::Segments(segments) = golf_core::intersect::face_face_given(
            ga,
            gb,
            Vec::new,
            &[],
            0.,
            golf_core::part::BASE_TOLERANCE,
        )
        .expect("the faces meet") else {
            panic!("the faces cross")
        };
        let [across] = segments.as_slice() else {
            panic!("one section: {segments:?}")
        };
        let traced_to = |end: Point3| {
            let (line, placed) =
                golf_core::geometry::Line::between(&Point3::new(4., 0., 10.), &end)
                    .expect("the ends differ");
            golf_core::intersect::Segment {
                curve: golf_core::geometry::Curve::Line(line),
                isometry: golf_spaces::Rigid::new(placed).expect("a rigid placement"),
                ..across.clone()
            }
        };
        assert_eq!(
            b.check_boundary_points(fa, fb, &[traced_to(Point3::new(4., 10., 10.))], &[]),
            Ok(())
        );
        let short = traced_to(Point3::new(4., 5., 10.));
        assert_eq!(
            b.check_boundary_points(fa, fb, core::slice::from_ref(&short), &[]),
            Err(OpError::UntracedSection {
                faces: [top, side],
                at: short.ends()[1],
            })
        );

        let edges = [b.edges_of(fa), b.edges_of(fb)].concat();
        let delta = b.tolerances.base() * 0.75;
        let displaced = Point3::new(4. + delta, 10., 10.);
        let (point, id) = b
            .verified_end([fa, fb], &edges, displaced)
            .expect("known rim hit");
        assert!((point.x - 4.).abs() < 1e-12);
        assert!(
            b.found
                .splits
                .iter()
                .any(|(&e, stops)| stops.iter().any(|&(t, i)| i == id
                    && (b.operands[e.0]
                        .edge_record(e.1)
                        .expect("rim")
                        .curve_local()
                        .point(Umm(t))
                        .x
                        - 4.)
                        .abs()
                        < 1e-12))
        );
        let curve = Arc::new(SpaceCurve::free(across.curve.clone(), across.isometry));
        let (rim, _) = edge_between(&cube, Point3::new(0., 10., 10.), Point3::new(10., 10., 10.));
        let drift = 0.0001;
        assert!(drift > b.tolerances.reach(b.pair_tolerance(fa, fb)));
        assert!(drift < b.tolerances.reach(b.found.owns.edge(0, rim)));
        for dx in [-delta, delta, -drift, drift] {
            let mut ends = across.ends();
            let last = usize::from(ends[1].y > ends[0].y);
            ends[last].x += dx;
            b.new_sections(
                across,
                &curve,
                [fa, fb],
                (&edges, &[], true),
                Stretch {
                    range: (0., across.curve.span()),
                    ends,
                },
            );
            let rim = b
                .found
                .splits
                .iter()
                .find(|(_, stops)| stops.iter().any(|&(_, i)| i == id))
                .expect("rim stop");
            assert_eq!(rim.1.len(), 1);
            let point = b.operands[rim.0.0]
                .edge_record(rim.0.1)
                .expect("rim")
                .curve_local()
                .point(Umm(rim.1[0].0));
            assert!((point.x - 4.).abs() < 1e-12);
        }
        b.found.sections.clear();
        b.found.splits.clear();

        // Simulate a missed leaf. The complete curve query verifies the
        // two real endpoints but refuses a point in the middle of the face.
        for hits in b.crossings.values_mut() {
            hits.clear();
        }
        b.allow_recovery = true;
        b.check_boundary_points(fa, fb, &[traced_to(Point3::new(4., 10., 10.))], &[])
            .expect("collected for verification");
        assert_eq!(b.missing.len(), 2);
        b.missing[1].at.x += b.tolerances.base() * 0.75;
        let mut invalid = Builder::new(b.operands, b.tolerances, Mapping::new()).expect("operands");
        invalid.missing.push(events::Missing {
            faces: [fa, fb],
            at: short.ends()[1],
        });
        assert!(matches!(
            invalid.recover(&[(fa, fb)]),
            Err(OpError::UntracedSection { .. })
        ));
        let found = b
            .recover(&[(fa, fb)])
            .expect("both ends verified in one pass");
        assert_eq!(found.on(fa).count(), 1);
        assert_eq!(found.on(fb).count(), 1);
        for &id in &found.sections[0].ends {
            assert!((found.points.points[id].x - 4.).abs() < 1e-10);
            assert!(
                found
                    .splits
                    .values()
                    .flatten()
                    .any(|&(_, i)| found.points.root(i) == found.points.root(id))
            );
        }
    }

    /// The edge of `part` between points within 1e-9 of `a` and `b`, and a face it bounds.
    fn edge_between(
        part: &Part,
        a: Point3,
        b: Point3,
    ) -> (golf_core::part::EdgeKey, golf_core::part::FaceKey) {
        let at = |v: VertexKey| part.vertex(v).map(|r| r.point_local()).ok();
        let near = |p: Option<Point3>, q: Point3| p.is_some_and(|p| (p - q).length() <= 1e-9);
        let (edge, _) = part
            .edges()
            .find(|(_, rec)| {
                let [p, q] = rec.ends().map(at);
                near(p, a) && near(q, b) || near(p, b) && near(q, a)
            })
            .expect("the edge");
        let face = part
            .faces()
            .map(|(f, _)| f)
            .find(|&f| {
                part.face(f)
                    .is_ok_and(|face| face.loops().iter().flatten().any(|c| c.edge_key() == edge))
            })
            .expect("a face the edge bounds");
        (edge, face)
    }

    #[test]
    fn an_edge_that_crosses_a_face_halfway_along_makes_no_section_of_it() {
        // A unit cube turned a twelfth of a turn about x, its edge along its own y crossing the top
        // of a cube of side 2 at its middle, (1, 1, 2).
        let base = crate::cuboid(2., 2., 2.).expect("the box is valid").0;
        let along = Vector3::new(
            0.,
            golf_spaces::real::cos(PI / 6.),
            golf_spaces::real::sin(PI / 6.),
        );
        let start = Point3::new(1., 1., 2.) - along / 2.;
        let turn = Isometry3::from_parts(start, Rotation3::from_axis_angle(Vector3::X, PI / 6.));
        let mut tilted = crate::cuboid(1., 1., 1.).expect("the box is valid").0;
        tilted
            .edit(|op| {
                op.move_by(&turn)?;
                op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
            })
            .expect("the fixture moves rigidly");
        let (edge, from) = edge_between(&tilted, start, start + along);
        let top = face_where(&base, |p| (p.z - 2.).abs() <= 1e-9);
        let mut b = Builder::new(
            [base.view(), tilted.view()],
            Tolerances::new(golf_core::part::BASE_TOLERANCE),
            Mapping::new(),
        )
        .expect("complete operands");
        b.parts_on_within(OperandEdge(1, edge), FaceId(0, top), FaceId(1, from), None)
            .expect("the edge is looked at");
        assert!(b.found.sections.is_empty(), "{:?}", b.found.sections.len());
    }

    #[test]
    fn the_part_of_an_edge_on_a_face_is_a_section_within_its_own_distance_of_it() {
        // A prism whose bottom has a side from (10, 2) to (4, 2), along the face y = 2 of a box,
        // that then curves away from it to (0, 4).
        let p = golf_spaces::Point2::new;
        let bend = golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false)
                .expect("valid knots"),
            vec![p(10., 2.), p(6., 2.), p(2., 2.), p(0., 4.)],
            None,
        )
        .expect("four points make two spans");
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch.segment(p(0., 0.), p(10., 0.));
        sketch.segment(p(10., 0.), p(10., 2.));
        sketch.add(golf_sketch::Entity::Spline(bend));
        sketch.segment(p(0., 4.), p(0., 0.));
        let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid"))
            .pop()
            .expect("the curves bound a region");
        let prism = crate::extrude(&region, &Isometry3::IDENTITY, 5.)
            .expect("it extrudes")
            .0;
        let mut base = crate::cuboid(13., 2., 2.).expect("the box is valid").0;
        base.edit(|op| {
            op.move_by(&Isometry3::translation(-1., 2., -1.))?;
            op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
        })
        .expect("the fixture moves rigidly");
        let (edge, from) = edge_between(&prism, Point3::new(10., 2., 0.), Point3::new(0., 4., 0.));
        let side = face_where(&base, |p| (p.y - 2.).abs() <= 1e-9);
        let mut b = Builder::new(
            [base.view(), prism.view()],
            Tolerances::new(golf_core::part::BASE_TOLERANCE),
            Mapping::new(),
        )
        .expect("complete operands");
        b.parts_on_within(OperandEdge(1, edge), FaceId(0, side), FaceId(1, from), None)
            .expect("the edge is looked at");
        let [section] = &b.found.sections[..] else {
            panic!("{} sections", b.found.sections.len());
        };
        // It runs from the side's start to where the curve is the edge's reach off the face, just
        // past the side's end, and is within that reach of the face.
        let reach = b.tolerances.reach(b.found.owns.edge(1, edge));
        let mut ends = section.ends.map(|id| b.found.points.points[id]);
        ends.sort_by(|a, b| b.x.total_cmp(&a.x));
        assert!(
            (ends[0] - Point3::new(10., 2., 0.)).length() <= b.tolerances.base()
                && (ends[1].y - 2. - reach).abs() <= b.tolerances.base()
                && section.tolerance <= reach,
            "{ends:?} {} against reach {reach}",
            section.tolerance
        );
    }

    /// The top z = 10 of a box of side 10, with the reach of an edge of the base tolerance.
    fn box_top() -> (Part, golf_core::part::FaceKey, f64) {
        let cube = crate::cuboid(10., 10., 10.).expect("the box is valid").0;
        let top = face_where(&cube, |p| (p.z - 10.).abs() <= 1e-9);
        let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
        (
            cube,
            top,
            tolerances.reach(Own::of(golf_core::part::BASE_TOLERANCE)),
        )
    }

    #[test]
    fn a_projected_exit_continues_across_a_trim_without_an_edge_hit() {
        projected_tail(4., true);
        // The projected end can miss the trim within the edge reach.
        projected_tail(-5. * golf_core::part::BASE_TOLERANCE, true);
        projected_tail(-0.0005, false);
    }

    fn projected_tail(x: f64, accepted: bool) {
        // The line runs just under the lid, leaving it in projection at x=4.
        // Its end is on a line mapped to the front. No point hits the rim in 3D.
        let (mut base, top, _) = box_top();
        base.edit(|op| {
            let mut batch = op.batch()?;
            let face = batch.face(top)?;
            batch.set_face_tolerance(face, 0.0001, false)?;
            batch.materialize()
        })
        .expect("loose lid");
        let top = face_where(&base, |p| (p.z - 10.).abs() <= 1e-9);
        let front = face_where(&base, |p| p.y.abs() <= 1e-9);
        let gap = 0.00005;
        let turn = Rotation3::from_axis_angle(Vector3::Z, 0.01);
        let start = Point3::new(x, -gap, 10. - gap);
        let pose = Isometry3::from_parts(start, turn);
        let mut tool = crate::cuboid(2., 1., 1.).expect("box").0;
        tool.edit(|op| {
            op.move_by(&pose)?;
            op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
        })
        .expect("move");
        let (line, from) = edge_between(&tool, start, pose * Point3::new(2., 0., 0.));
        let (next, _) = edge_between(&tool, start, pose * Point3::Z);
        let mut mapping = Mapping::new();
        for (edge, face) in [(line, top), (next, front)] {
            mapping.set_edge(
                1,
                edge,
                crate::boolean::EdgeMatch {
                    along: vec![],
                    on_faces: vec![face],
                },
            );
        }
        let mut b = Builder::new(
            [base.view(), tool.view()],
            Tolerances::new(golf_core::part::BASE_TOLERANCE),
            mapping,
        )
        .expect("operands");
        let edge = OperandEdge(1, line);
        let rim = OperandEdge(
            0,
            edge_between(&base, Point3::new(0., 0., 10.), Point3::new(10., 0., 10.)).0,
        );
        b.parts_on_within(edge, FaceId(0, top), FaceId(1, from), None)
            .expect("clip");
        if x == 4. {
            let exit = ProjectedExit {
                at: 0.005,
                end: 0.,
                rim,
                along: x,
                neighbour: FaceId(0, front),
            };
            let reach = b.tolerances.reach(b.found.owns.edge(1, line));
            let point = |t| pose * Point3::new(t, 0., 0.);
            let margin = Tolerances::same_parameter(exit.at - exit.end);
            assert!(!exit.meets_inside(exit.at - margin / 2., reach, point));
            assert!(exit.meets_inside(exit.at - 2. * margin, reach, point));
            assert!(!exit.meets_inside(reach / 2., reach, point));
            assert!(exit.meets_inside(2. * reach, reach, point));
        }
        let sections = &b.found.sections;
        if !accepted {
            assert!(sections.iter().all(|s| s.cuts[0].0 != FaceId(0, front)));
            return;
        }
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].cuts[0].0, FaceId(0, top));
        assert_eq!(sections[1].cuts[0].0, FaceId(0, front));
        let id = b.found.splits[&rim][0].1;
        assert_eq!(b.found.splits[&rim].len(), 1);
        assert_eq!(b.found.splits[&edge].len(), 1);
        assert!(
            sections.iter().all(|s| s.ends.contains(&id)),
            "the sections must meet at the projected exit for x={x}"
        );
    }

    #[test]
    fn a_short_crossing_keeps_the_next_section_off_the_rim() {
        short_crossing(0., 0.001, 0., false);
        // The rim hit projects strictly inside the loose edge at this acute corner.
        short_crossing(0., 0.001, 1., false);
        short_crossing(0., 0.001, 1., true);
        short_crossing(0., 0.001, 0., true);
        short_crossing(0., 0.001, 0.0004, true);
        short_crossing(0., 0.001, 0.0004, false);
        short_crossing(0., std::f64::consts::FRAC_PI_4, 0., false);
        short_crossing(0., 0., 0., false);
        short_crossing(0.0000015, 0.001, 0., false);
    }

    fn short_crossing(offset: f64, turn: f64, slope: f64, displaced: bool) {
        let (base, top, _) = box_top();
        let start = Point3::new(4., 0.00005, 10. - offset);
        let pose = Isometry3::from_parts(start, Rotation3::from_axis_angle(Vector3::Z, turn));
        // Clip a long edge so its native endpoint margin exceeds the
        // section's. The shallow hit lies between the two margins.
        let length = if displaced && slope == 0.0004 {
            40.
        } else {
            2.
        };
        let p = golf_spaces::Point2::new;
        let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        sketch.polygon(&[p(0., 0.), p(slope, -1.), p(length, -1.), p(length, 0.)]);
        let wires = golf_sketch::wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("closed");
        let region = golf_sketch::regions(&wires).remove(0);
        let mut tool = crate::extrude(&region, &pose, 1.).expect("prism").0;
        let end = pose * Point3::new(length, 0., 0.);
        let (line, _) = edge_between(&tool, start, end);
        tool.edit(|op| {
            let mut batch = op.batch()?;
            let key = batch.edge(line)?;
            batch.set_edge_tolerance(key, 0.000025, false)?;
            batch.materialize()
        })
        .expect("loose edge");
        let (line, from) = edge_between(&tool, start, end);
        let (cross, side) = edge_between(&tool, start, pose * Point3::new(slope, -1., 0.));
        let order = [(cross, side), (line, from)];
        for edges in [order, [order[1], order[0]]] {
            let mut b = Builder::new(
                [base.view(), tool.view()],
                Tolerances::new(golf_core::part::BASE_TOLERANCE),
                Mapping::new(),
            )
            .expect("operands");
            let edge = OperandEdge(1, line);
            let rim = OperandEdge(
                0,
                edge_between(&base, Point3::new(0., 0., 10.), Point3::new(10., 0., 10.)).0,
            );
            for (edge, face) in edges {
                b.parts_on_within(OperandEdge(1, edge), FaceId(0, top), FaceId(1, face), None)
                    .expect("clip");
            }
            if displaced {
                // Simulate a recorded corner nine nanometres from the loose
                // line, within its tolerance but outside the connector's reach.
                // Only the recorded position at finalisation differs.
                let corner = *b.found.sections[0]
                    .ends
                    .iter()
                    .find(|id| b.found.sections[1].ends.contains(id))
                    .expect("shared corner");
                let hit = b.found.splits[&rim][0].1;
                b.found.points.points[corner] -= Vector3::Y * 0.000009;
                b.freeze_vertices();
                assert_ne!(b.found.points.root(corner), b.found.points.root(hit));
                b.cut_at_other_ends();
                assert_eq!(b.found.points.root(corner), b.found.points.root(hit));
                continue;
            }
            b.freeze_vertices();
            b.cut_at_other_ends();
            b.split_beside();
            b.propagate().expect("stops");
            b.reconcile();
            b.partition();
            assert_eq!(b.found.sections.len(), 2);
            assert_eq!(
                b.found.splits[&rim].len(),
                1,
                "turn {turn}, offset {offset}"
            );
            assert!(!b.found.splits.contains_key(&edge));
            let end_id = b.found.sections[0]
                .ends
                .iter()
                .find(|id| b.found.sections[1].ends.contains(id))
                .expect("shared corner");
            assert_ne!(
                b.found.points.root(*end_id),
                b.found.points.root(b.found.splits[&rim][0].1)
            );
        }
    }

    #[test]
    fn an_edge_on_a_face_ends_at_the_point_its_edge_is_split_at_already() {
        // A cube of side 2 turned an eighth of a turn about y, its edge along y lying on the top of
        // a box of side 10 from (4, -1, 10) to (4, 1, 10), across the top's side y = 0.
        let (base, top, _) = box_top();
        let mut leaning = crate::cuboid(2., 2., 2.).expect("the box is valid").0;
        let start = Point3::new(4., -1., 10.);
        leaning
            .edit(|op| {
                op.move_by(&Isometry3::from_parts(
                    start,
                    Rotation3::from_axis_angle(Vector3::Y, -PI / 4.),
                ))?;
                op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
            })
            .expect("the fixture moves rigidly");
        let (edge, from) = edge_between(&leaning, start, Point3::new(4., 1., 10.));
        let (side, _) = edge_between(&base, Point3::new(0., 0., 10.), Point3::new(10., 0., 10.));
        let mut b = Builder::new(
            [base.view(), leaning.view()],
            Tolerances::new(golf_core::part::BASE_TOLERANCE),
            Mapping::new(),
        )
        .expect("complete operands");
        // A section traced across the top ends on both edges two reaches along the side from where
        // they cross, as where it runs into the side tangent to it, and splits both there.
        let reach = b.tolerances.reach(b.found.owns.edge(1, edge));
        let crossing = Point3::new(4., 0., 10.);
        let traced = b.found.points.id(crossing + Vector3::X * (2. * reach));
        let along = |part: &Part, e: golf_core::part::EdgeKey, p: Point3| {
            let rec = part.edge_record(e).expect("the edge exists");
            rec.curve_local().project(&p, None).expect("it projects").0
        };
        let t = along(&leaning, edge, crossing);
        b.found
            .splits
            .insert(OperandEdge(1, edge), vec![(t, traced)]);
        let off = along(&base, side, b.found.points.points[traced]);
        b.found
            .splits
            .insert(OperandEdge(0, side), vec![(off, traced)]);
        b.parts_on_within(OperandEdge(1, edge), FaceId(0, top), FaceId(1, from), None)
            .expect("the edge is looked at");
        let [section] = &b.found.sections[..] else {
            panic!("{} sections", b.found.sections.len());
        };
        assert!(section.ends.contains(&traced), "{:?}", section.ends);
        let splits = b
            .found
            .splits
            .get(&OperandEdge(0, side))
            .expect("the side is split where the edge crosses it");
        assert!(splits.iter().all(|&(_, id)| id == traced), "{splits:?}");
    }

    /// The line from `from` along the unit `direction`, its parameter the length from `from`.
    fn ray(from: Point3, direction: Vector3) -> SpaceCurve {
        let (line, isometry) =
            golf_core::geometry::Line::between(&from, &(from + direction)).expect("distinct ends");
        SpaceCurve::free(
            golf_core::geometry::Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("a finite placement"),
        )
    }

    #[test]
    fn clipping_a_shallow_crossing_keeps_only_a_resolved_change_of_side() {
        let mut plate = crate::cuboid(10., 10., 10.).expect("plate").0;
        let (rim, _) = edge_between(&plate, Point3::ZERO, 10. * Point3::X);
        plate
            .edit(|op| {
                let mut batch = op.batch()?;
                let e = batch.edge(rim)?;
                batch.set_edge_tolerance(e, 0.001, false)?;
                batch.materialize()
            })
            .expect("loose rim");
        let bottom = face_where(&plate, |p| p.z.abs() <= 1e-9);
        let (rim, _) = edge_between(&plate, Point3::ZERO, 10. * Point3::X);
        for (offset, crosses) in [(0.001, true), (5e-7, false)] {
            let start = Point3::new(0., -offset, 0.);
            let end = Point3::new(10., offset, 0.);
            let mut trim = crate::cuboid((end - start).length(), 1., 1.)
                .expect("trim")
                .0;
            trim.edit(|op| {
                op.move_by(&Isometry3::from_parts(
                    start,
                    Rotation3::from_axis_angle(
                        Vector3::Z,
                        golf_spaces::real::atan2(2. * offset, 10.),
                    ),
                ))?;
                op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
            })
            .expect("position");
            let (edge, from) = edge_between(&trim, start, end);
            for i in [0, 1] {
                let parts = if i == 0 {
                    [&trim, &plate]
                } else {
                    [&plate, &trim]
                };
                let mut b = Builder::new(
                    parts.map(Part::view),
                    Tolerances::new(golf_core::part::BASE_TOLERANCE),
                    Mapping::new(),
                )
                .expect("parts");
                let a = OperandEdge(i, edge);
                let other = OperandEdge(1 - i, rim);
                b.breaks(a, other, &mut Vec::new(), &mut Vec::new());
                b.index_events();
                assert_eq!(!b.strip_crossings(a, other).is_empty(), crosses);
                b.parts_on_within(a, FaceId(1 - i, bottom), FaceId(i, from), None)
                    .expect("clip");
                let stops = [a, other].map(|e| {
                    let t = b.on_edge(e, &(5. * Point3::X)).expect("centre");
                    b.found.point_at(b.operands, e, t)
                });
                assert_eq!(stops[0], stops[1]);
                assert_eq!(stops[0].is_some(), crosses);
            }
        }
    }

    #[test]
    fn a_disc_breaking_through_a_loose_rim_shares_both_stops() {
        let mut plate = crate::cuboid(30., 10., 1.).expect("plate").0;
        let start = 10. * Point3::Y;
        let end = start + 30. * Point3::X;
        let (rim, _) = edge_between(&plate, start, end);
        plate
            .edit(|op| {
                let mut batch = op.batch()?;
                let e = batch.edge(rim)?;
                batch.set_edge_tolerance(e, 0.001, false)?;
                batch.materialize()
            })
            .expect("loose rim");
        let face = face_where(&plate, |p| p.z.abs() <= 1e-9);
        let (rim, _) = edge_between(&plate, start, end);
        let mut disc = crate::cylinder(10., 1.).expect("disc").0;
        disc.edit(|op| {
            op.move_by(&Isometry3::translation(15., 19.998, 0.))?;
            op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
        })
        .expect("position");
        let from = face_where(&disc, |p| p.z.abs() <= 1e-9);
        let arc = disc.face_record(from).expect("disc").loops()[0][0].edge_key();
        for i in [0, 1] {
            let parts = if i == 0 {
                [&disc, &plate]
            } else {
                [&plate, &disc]
            };
            let mut b = Builder::new(
                parts.map(Part::view),
                Tolerances::new(golf_core::part::BASE_TOLERANCE),
                Mapping::new(),
            )
            .expect("parts");
            let a = OperandEdge(i, arc);
            let other = OperandEdge(1 - i, rim);
            b.breaks(a, other, &mut Vec::new(), &mut Vec::new());
            b.index_events();
            let hits = b.strip_crossings(a, other);
            assert_eq!(hits.len(), 2, "{hits:?}");
            b.parts_on_within(a, FaceId(1 - i, face), FaceId(i, from), None)
                .expect("clip");
            let ids = hits
                .iter()
                .map(|&[t, u]| {
                    let id = b.found.point_at(b.operands, a, t).expect("arc stop");
                    assert_eq!(b.found.point_at(b.operands, other, u), Some(id));
                    id
                })
                .collect::<Vec<_>>();
            assert_ne!(ids[0], ids[1]);
        }
    }

    #[test]
    fn a_shallow_crossing_is_not_a_shared_strip() {
        let x = ray(Point3::ZERO, Vector3::X);
        let y = ray(
            Point3::new(0., -5e-7, 0.),
            Vector3::new(1., 1e-6, 0.).normalize(),
        );
        let range = (0., 1.);
        for (a, b) in [(&x, &y), (&y, &x)] {
            let hit = events::transverse(a.into(), b.into(), range, range, 1e-7);
            assert!(
                matches!(hit,Some(Meet::Point{a,b,touching:false,..}) if (a-0.5).abs()<1e-8 && (b-0.5).abs()<1e-8)
            );
            assert!(events::transverse(a.into(), a.into(), range, range, 1e-7).is_none());
        }
    }

    #[test]
    fn an_edge_crossing_a_surface_slowly_is_at_its_vertex_only_within_the_most_reaches() {
        // A line from (5, 5, 10) on the box's top, rising 1e-5 in 1: it stays within its reach of
        // the top for 1e5 reaches, but its point is at its start only within `SNAP_REACHES`.
        let (cube, top, reach) = box_top();
        let face = geometry(cube.view(), top).expect("the top's geometry");
        let slope = 1e-5_f64;
        let line = ray(
            Point3::new(5., 5., 10.),
            Vector3::new(
                golf_spaces::real::cos(slope),
                0.,
                golf_spaces::real::sin(slope),
            ),
        );
        let curve = SpaceCurveRef::from(&line);
        assert!(stays_within(
            &curve,
            &face,
            (0., SNAP_REACHES * reach / 2.),
            reach
        ));
        assert!(!stays_within(
            &curve,
            &face,
            (0., 2. * SNAP_REACHES * reach),
            reach
        ));
    }

    #[test]
    fn an_arc_is_at_its_vertex_only_while_within_its_reach_of_a_surface_all_the_way() {
        // Arcs in the plane y = 5 about centres above (5, 5, 10) on the box's top. One of radius 100
        // reaches touches the top there and runs from 0.04 radians before the touch, a tenth of a
        // reach above the top, to 0.02 radians after it: its point there is at its start. One of
        // radius 1000 reaches crosses the top 0.0632 radians either side of its lowest point, two
        // reaches below the top: its point at the far crossing is not at its start.
        let (cube, top, reach) = box_top();
        let face = geometry(cube.view(), top).expect("the top's geometry");
        let within = |radius: f64, drop: f64, [s, t]: [f64; 2]| {
            let at = |angle: f64| {
                Point3::new(
                    5. + radius * golf_spaces::real::sin(angle),
                    5.,
                    10. - drop + radius * (1. - golf_spaces::real::cos(angle)),
                )
            };
            let (circle, isometry) =
                golf_core::geometry::Circle::through(&at(s), &at(0.), &at(0.5)).expect("an arc");
            let arc = SpaceCurve::free(
                golf_core::geometry::Curve::Circle(circle),
                golf_spaces::Rigid::new(isometry).expect("a finite placement"),
            );
            // The circle's parameter starts at its first point.
            let curve = SpaceCurveRef::from(&arc);
            let t = curve.project(&at(t), None).expect("on it").0;
            stays_within(&curve, &face, (0., t), reach)
        };
        assert!(within(100. * reach, 0., [-0.04, 0.02]));
        let radius = 1000. * reach;
        let angle = 0.0632_f64;
        assert!(!within(
            radius,
            radius * (1. - golf_spaces::real::cos(angle)),
            [-angle, angle]
        ));
    }

    #[test]
    fn an_end_on_an_edge_leaving_a_surface_at_a_small_angle_is_at_another_end_while_beside_it() {
        // A triangle on the plane through (5, 5, 10) tilted about y so that its side along x rises
        // 1 in 50 from that corner, and the top z = 10 of a box of side 10. A point on that side
        // 1e-5 from the corner is five times the side's reach from it, but the side is within a
        // fifth of its reach of the top all the way there: where it meets the top cannot be told
        // from there to the corner. It is not at the corner, a vertex of the triangle's own, but at
        // another section's end on the side 2e-5 from the corner. One 1e-3 along it is not.
        let tilt = Isometry3::from_parts(
            golf_spaces::Vector3::new(5., 5., 10.),
            Rotation3::from_axis_angle(golf_spaces::Vector3::Y, -golf_spaces::real::atan(1. / 50.)),
        );
        let plane = golf_core::geometry::Placed::new(
            Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::new(tilt).expect("a finite placement"),
        );
        let corners = [(0., 0.), (1., 0.), (0., 1.)];
        let sides = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(&(ax, ay), &(bx, by))| {
                let (line, placement) = golf_core::geometry::Line::between(
                    &golf_spaces::Point2::new(ax, ay),
                    &golf_spaces::Point2::new(bx, by),
                )
                .expect("distinct ends");
                Arc::new(Pcurve::new(
                    golf_core::geometry::Curve::Line(line),
                    golf_spaces::Rigid::new(placement).expect("a finite placement"),
                ))
            })
            .collect::<Vec<_>>();
        let tolerance = golf_core::part::BASE_TOLERANCE;
        let triangle = crate::face_on_surface(plane, true, &[sides], tolerance)
            .expect("the triangle")
            .0;
        let cube = crate::cuboid(10., 10., 10.).expect("the box is valid").0;
        let corner = Point3::new(5., 5., 10.);
        let along = tilt * Point3::new(1., 0., 0.);
        let (edge, from) = edge_between(&triangle, corner, along);
        let top = face_where(&cube, |p| (p.z - 10.).abs() <= 1e-9);
        let mut b = Builder::new(
            [triangle.view(), cube.view()],
            Tolerances::new(tolerance),
            Mapping::new(),
        )
        .expect("complete operands");
        let at_corner = b
            .found
            .vertices
            .iter()
            .find(|&(&(o, v), _)| {
                o == 0
                    && triangle
                        .vertex(v)
                        .is_ok_and(|r| (r.point_local() - corner).length() <= 1e-9)
            })
            .map(|(_, &id)| id);
        let faces = [FaceId(0, from), FaceId(1, top)];
        let point = |d: f64| corner + (along - corner).normalize() * d;
        assert!(at_corner.is_some());
        assert_eq!(
            b.on_edges_near(&[OperandEdge(0, edge)], faces, &point(1e-5)),
            None
        );
        let end = b.found.points.id(point(2e-5));
        let t = b
            .on_edge(OperandEdge(0, edge), &point(2e-5))
            .expect("the point is on the side");
        b.split_at(OperandEdge(0, edge), t, end);
        assert_eq!(
            b.on_edges_near(&[OperandEdge(0, edge)], faces, &point(1e-5)),
            Some(end)
        );
        assert_eq!(
            b.on_edges_near(&[OperandEdge(0, edge)], faces, &point(1e-3)),
            None
        );
    }

    #[test]
    fn a_point_joined_to_others_keeps_what_reaches_it_later_within_their_spread() {
        // Three points along x, the third joined to the second and the second to the first. Then a
        // point of tolerance 0.02, 0.125 from the second, merges into it, and a curve ending at the
        // third passes 0.5 from it. The distances are exact in binary.
        let mut points = Points::new(Tolerances::new(golf_core::part::BASE_TOLERANCE));
        let [a, b, c] = [0., 0.25, 0.3125].map(|x| points.id(Point3::new(x, 0., 0.)));
        points.join_into(c, b);
        points.join_into(b, a);
        let held = |points: &Points, n: usize| {
            (points.points[n] - points.points[a]).length() + points.tolerance(n)
        };
        let merged = points.id_within(Point3::new(0.25, 0.125, 0.), Own::of(0.02));
        assert_eq!(merged, b);
        assert_eq!(points.joined_tolerance(a), held(&points, b));
        points.reached(c, 0.5);
        assert_eq!(points.joined_tolerance(a), held(&points, c));
    }

    #[test]
    fn two_interior_circles_do_not_need_boundary_recovery() {
        let sphere = crate::sphere(3.).expect("sphere").0;
        let mut block = crate::cuboid(10., 10., 2.).expect("box").0;
        block
            .edit(|op| {
                op.move_by(&Isometry3::translation(-5., -5., -1.))?;
                op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
            })
            .expect("position");
        let operands = [sphere.view(), block.view()];
        let tol = Tolerances::new(golf_core::part::BASE_TOLERANCE);
        let mut b = Builder::new(operands, tol, Mapping::new()).expect("operands");
        b.discover = true;
        let pairs = face_pairs(operands, tol, &b.found.owns);
        let mut mapping = Mapping::new();
        b.classify(
            &mut mapping,
            &pairs.iter().map(|(a, b)| (a.1, b.1)).collect::<Vec<_>>(),
        )
        .expect("classification");
        b.found.mapping = mapping;
        let found = b.finish(&pairs, false).expect("normal loop creation");
        for z in [-1., 1.] {
            assert!(found.sections.iter().any(|s| {
                s.ends
                    .iter()
                    .all(|&i| (found.points.points[i].z - z).abs() < 1e-8)
            }));
        }
        assert!(found.splits.keys().all(|e| e.0 != 1));
    }

    #[test]
    fn one_wide_witness_has_one_identity_in_both_directions() {
        let mut block = crate::cuboid(2., 2., 2.).expect("block").0;
        let (key, _) = edge_between(&block, Point3::ZERO, 2. * Point3::X);
        block
            .edit(|op| {
                let mut batch = op.batch()?;
                let edge = batch.edge(key)?;
                batch.set_edge_tolerance(edge, 0.001, false)?;
                batch.materialize()
            })
            .expect("loose edge");
        let mut other = block.fork().expect("copy").0;
        other
            .edit(|op| {
                op.move_by(&Isometry3::from_parts(
                    Point3::new(1., -1., 0.005),
                    Rotation3::from_axis_angle(Vector3::Z, PI / 2.),
                ))?;
                op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
            })
            .expect("move");
        for parts in [[&block, &other], [&other, &block]] {
            let mut b = Builder::new(
                parts.map(Part::view),
                Tolerances::new(golf_core::part::BASE_TOLERANCE),
                Mapping::new(),
            )
            .expect("parts");
            let edges = [0, 1].map(|o| {
                let (key, _) = if std::ptr::eq(parts[o], &block) {
                    edge_between(parts[o], Point3::ZERO, 2. * Point3::X)
                } else {
                    edge_between(
                        parts[o],
                        Point3::new(1., -1., 0.005),
                        Point3::new(1., 1., 0.005),
                    )
                };
                OperandEdge(o, key)
            });
            let mut witnesses = Vec::new();
            b.breaks(edges[0], edges[1], &mut Vec::new(), &mut witnesses);
            b.index_events();
            let (t, _, u, _) = witnesses[0];
            let p = parts[0]
                .edge_record(edges[0].1)
                .expect("edge")
                .curve_local()
                .point(Umm(t));
            let id = b.found.points.id(p);
            b.split_at(edges[0], t, id);
            assert_eq!(b.active(edges[1], u), Some(id));
        }
    }

    #[test]
    fn a_precise_corner_just_inside_a_loose_rim_does_not_erase_the_short_piece() {
        let mut plate = crate::cuboid(10., 2., 2.).expect("plate").0;
        let (edge, _) = edge_between(&plate, Point3::ZERO, 10. * Point3::X);
        plate
            .edit(|op| {
                let mut batch = op.batch()?;
                let e = batch.edge(edge)?;
                batch.set_edge_tolerance(e, 0.001, false)?;
                batch.materialize()
            })
            .expect("loose rim");
        let mut tool = crate::cuboid(1., 1., 1.).expect("tool").0;
        tool.edit(|op| {
            op.move_by(&Isometry3::translation(0.005, 0., 0.))?;
            op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
        })
        .expect("position");
        let (rim, _) = edge_between(&plate, Point3::ZERO, 10. * Point3::X);
        let e = OperandEdge(0, rim);
        let mut b = Builder::new(
            [plate.view(), tool.view()],
            Tolerances::new(golf_core::part::BASE_TOLERANCE),
            Mapping::new(),
        )
        .expect("parts");
        b.join_near_vertices().expect("corners");
        b.freeze_vertices();
        let p = 0.005 * Point3::X;
        let id = b.found.points.id(p);
        let start = b.found.points.id(Point3::ZERO);
        let t = b.on_edge(e, &p).expect("on rim");
        b.split_at(e, t, id);
        b.reconcile();
        b.partition();
        assert_ne!(b.found.points.root(id), b.found.points.root(start));
        assert_eq!(b.found.splits[&e], [(t, id)]);
    }

    #[test]
    fn a_stop_reaches_both_reversed_partial_spans_in_either_order() {
        let mut left = crate::cuboid(4., 2., 2.).expect("left").0;
        let (rim, _) = edge_between(&left, Point3::ZERO, 4. * Point3::X);
        left.edit(|op| {
            let mut batch = op.batch()?;
            let edge = batch.edge(rim)?;
            batch.set_edge_tolerance(edge, 0.001, false)?;
            batch.materialize()
        })
        .expect("loose receiver");
        let mut right = crate::cuboid(4., 2., 2.).expect("right").0;
        right
            .edit(|op| {
                op.move_by(&Isometry3::from_parts(
                    Point3::new(5., 0., 0.),
                    Rotation3::from_axis_angle(Vector3::Z, PI),
                ))?;
                op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
            })
            .expect("reverse");
        for parts in [[&left, &right], [&right, &left]] {
            let mut b = Builder::new(
                parts.map(Part::view),
                Tolerances::new(golf_core::part::BASE_TOLERANCE),
                Mapping::new(),
            )
            .expect("operands");
            let edges = [0, 1].map(|o| {
                let x = if std::ptr::eq(parts[o], &left) {
                    0.
                } else {
                    1.
                };
                OperandEdge(
                    o,
                    edge_between(parts[o], Point3::X * x, Point3::X * (x + 4.)).0,
                )
            });
            let ranges = edges.map(|e| {
                let [a, c] = [1., 4.].map(|x| b.on_edge(e, &(Point3::X * x)).expect("overlap"));
                (a.min(c), a.max(c))
            });
            for k in [0, 1] {
                b.found.mapping.set_edge(
                    k,
                    edges[k].1,
                    crate::boolean::EdgeMatch {
                        along: vec![EdgeAlong::Part {
                            edge: edges[1 - k].1,
                            own: ranges[k],
                            other: ranges[1 - k],
                        }],
                        on_faces: Vec::new(),
                    },
                );
            }
            let p = 2. * Point3::X;
            let id = b.found.points.id(p);
            let ts = edges.map(|e| b.on_edge(e, &p).expect("midpoint"));
            b.split_at(edges[0], ts[0], id);
            b.propagate().expect("across");
            b.propagate().expect("idempotent");
            for k in [0, 1] {
                assert_eq!(b.found.splits[&edges[k]].len(), 1);
                assert_eq!(b.found.point_at(b.operands, edges[k], ts[k]), Some(id));
            }
            let precise = usize::from(std::ptr::eq(parts[0], &left));
            let p = 3.995 * Point3::X;
            let id = b.found.points.id(p);
            let ts = edges.map(|e| b.on_edge(e, &p).expect("near the end"));
            b.split_at(edges[precise], ts[precise], id);
            b.propagate().expect("keep the precise stop");
            b.reconcile();
            b.partition();
            for (e, t) in edges.into_iter().zip(ts) {
                assert_eq!(b.found.point_at(b.operands, e, t), Some(id));
            }
        }
    }

    #[test]
    fn split_points_reach_nearby_edges_by_edge_tolerance_not_face_tolerance() {
        const LOOSE: f64 = 0.01;
        const OFFSET: f64 = 0.05;
        for (edge_tolerance, maximum, expected) in [
            (golf_core::part::BASE_TOLERANCE, false, 0),
            (LOOSE, false, 1),
            (LOOSE, true, 0),
        ] {
            let mut source = crate::cuboid(2., 2., 2.).expect("positive box sizes").0;
            let (edge, face) = edge_between(&source, Point3::ZERO, Point3::new(2., 0., 0.));
            source
                .edit(|op| {
                    let mut batch = op.batch()?;
                    let face = batch.face(face)?;
                    batch.set_face_tolerance(face, LOOSE, false)?;
                    let edge = batch.edge(edge)?;
                    batch.set_edge_tolerance(edge, edge_tolerance, false)?;
                    batch.materialize()
                })
                .expect("the tolerances are valid");
            let (edge, _) = edge_between(&source, Point3::ZERO, Point3::new(2., 0., 0.));
            let mut other = crate::cuboid(2., 2., 2.).expect("positive box sizes").0;
            other
                .edit(|op| {
                    op.move_by(&Isometry3::translation(0., OFFSET, 0.))?;
                    op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
                })
                .expect("rigid placement");
            if maximum {
                let (before, _) = edge_between(
                    &other,
                    Point3::new(0., OFFSET, 0.),
                    Point3::new(2., OFFSET, 0.),
                );
                other
                    .edit(|op| {
                        let mut batch = op.batch()?;
                        let e = batch.edge(before)?;
                        batch.set_edge_tolerance(e, golf_core::part::BASE_TOLERANCE, true)?;
                        batch.materialize()
                    })
                    .expect("cap the receiving edge");
            }
            let (nearby, _) = edge_between(
                &other,
                Point3::new(0., OFFSET, 0.),
                Point3::new(2., OFFSET, 0.),
            );
            let mut builder = Builder::new(
                [source.view(), other.view()],
                Tolerances::new(golf_core::part::BASE_TOLERANCE),
                Mapping::new(),
            )
            .expect("complete operands");
            let id = builder.found.points.id(Point3::new(1., 0., 0.));
            builder
                .found
                .splits
                .insert(OperandEdge(0, edge), vec![(1., id)]);
            builder.split_beside();
            let splits = builder
                .found
                .splits
                .get(&OperandEdge(1, nearby))
                .map_or(&[][..], Vec::as_slice);
            assert_eq!(splits.len(), expected);
            if expected == 1 {
                assert_eq!(splits, &[(1., id)]);
            }
        }
    }

    #[test]
    fn a_line_where_faces_are_tangent_is_in_the_band_of_no_edge_off_it() {
        // A cylinder of radius 1 along x lying on the top of a box of 10, along the line y = 5 on
        // it, from x = 2 to x = 8: the faces' normals are parallel all along it.
        let base = crate::cuboid(10., 10., 10.).expect("the box is valid").0;
        let lying = Isometry3::from_parts(
            Vector3::new(2., 5., 11.),
            Rotation3::from_axis_angle(Vector3::Y, PI / 2.),
        );
        let mut roller = crate::cylinder(1., 6.).expect("the cylinder is valid").0;
        roller
            .edit(|op| {
                op.move_by(&lying)?;
                op.express_in_frame(golf_core::geometry::BodyPlacement::identity())
            })
            .expect("the fixture moves rigidly");
        let top = base
            .faces()
            .map(|(f, _)| f)
            .find(|&f| {
                geometry(base.view(), f).is_some_and(|g| {
                    g.domain
                        .interior_point()
                        .map(|uv| g.surface.isometry * g.surface.geometry.point(uv))
                        .is_some_and(|p| (p.z - 10.).abs() <= 1e-9)
                })
            })
            .expect("the top face");
        let side = roller
            .faces()
            .map(|(f, _)| f)
            .find(|&f| {
                geometry(roller.view(), f)
                    .is_some_and(|g| matches!(*g.surface.as_geometry(), Surface::Cylinder(_)))
            })
            .expect("the cylinder's side");
        let [ga, gb] = [(&base, top), (&roller, side)]
            .map(|(b, f)| geometry(b.view(), f).expect("the faces have geometry"));
        let found = match golf_core::intersect::face_face(ga, gb, golf_core::part::BASE_TOLERANCE)
            .expect("the faces meet")
        {
            Meeting::Segments(found) => found,
            Meeting::Coincident => panic!("the faces are not one surface"),
        };
        assert_eq!(found.len(), 1);
        // No edge lies along the line: the cylinder's ends meet it only at its ends, and the
        // box's edges are off it.
        let edges = base
            .edges()
            .map(|(e, _)| OperandEdge(0, e))
            .chain(roller.edges().map(|(e, _)| OperandEdge(1, e)))
            .collect::<Vec<_>>();
        let b = Builder::new(
            [base.view(), roller.view()],
            Tolerances::new(golf_core::part::BASE_TOLERANCE),
            Mapping::new(),
        )
        .expect("complete operands");
        let banded = b.edge_in_band(
            &found[0],
            &edges,
            [FaceId(0, top), FaceId(1, side)],
            golf_core::part::BASE_TOLERANCE,
        );
        assert_eq!(banded, None);
    }

    #[test]
    fn section_edge_boxes_use_the_external_cache_and_agree_with_record_computation() {
        let a = crate::cuboid(2., 3., 4.).expect("positive box sizes").0;
        let b = crate::cuboid(3., 4., 5.).expect("positive box sizes").0;
        for part in [&a, &b] {
            assert!(part.edges().all(|(key, _)| {
                !part
                    .edge(key)
                    .expect("edge binds")
                    .holds_bounds()
                    .expect("valid context")
            }));
        }
        let tolerances = Tolerances::new(golf_core::part::BASE_TOLERANCE);
        let owns = Owns::new([a.view(), b.view()]).expect("complete operands");
        let boxes =
            edge_boxes([a.view(), b.view()], tolerances, &owns).expect("valid operand contexts");
        assert_eq!(boxes.proven.len(), 24);
        assert_eq!(boxes.estimated.len(), 0);
        for (operand, part) in [&a, &b].into_iter().enumerate() {
            for (key, record) in part.edges() {
                let cached = part.edge(key).expect("edge binds");
                assert_eq!(cached.holds_bounds(), Ok(true));
                let expected = record
                    .bounds_uncached_local()
                    .expect("line bounds are proven")
                    .aabb
                    .grown(tolerances.reach(owns.edge(operand, key)));
                assert_eq!(
                    boxes.proven.get(&OperandEdge(operand, key)),
                    Some(&expected)
                );
            }
        }
    }
}
