/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A face cut along its sections into regions, traced in its parameters inside one period of
//! them.
//!
//! The face's domain loops, its sections cut where they cross the period window's sides, and the
//! window's sides cut where sections end on them, make a graph of curves in the parameters.
//! Tracing it with each region on the left gives each region's boundary; leaving out the window's
//! sides and joining the pieces of a curve that cross them gives its loops.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use golf_core::geometry::ChordLeaf;
use golf_core::geometry::CoedgeKind;
use golf_core::geometry::Curve;
use golf_core::geometry::Domain;
use golf_core::geometry::DomainCoedge;
use golf_core::geometry::DomainCovertex;
use golf_core::geometry::DomainLoop;
use golf_core::geometry::Location;
use golf_core::geometry::LoopKind;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Ranged;
use golf_core::part::Part;
use golf_core::part::edge_key;
use golf_core::part::vertex_key;
use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use golf_spaces::segment_distance;

use super::FaceId;
use super::OperandEdge;
use super::sections::Found;
use super::sections::Section;
use super::sections::SectionCurve;
use super::sections::geometry;
use super::tolerances::CLEAR;
use super::tolerances::LEAST_CLEAR;
use super::tolerances::Own;
use super::tolerances::Tolerances;
use crate::OpError;
use crate::assemble::adjacent_cells;
use crate::assemble::join;
use crate::assemble::root;

/// The angle within which two ways out of a node are taken to leave in one direction, so that how
/// they turn orders them: wider than a fitted pcurve's tangent is known to.
const TANGENT_TIE: f64 = 1e-4;
/// Smallest cosine of two departures considered side by side in a failed walk.
const ALONG_CHORD: f64 = 0.999;
/// The same for a line, circle or ellipse, whose tangent is exact to rounding: two such curves that
/// cross at a small angle, as arcs through rounded points do, are ordered by it.
const EXACT_TANGENT_TIE: f64 = 1e-7;
/// The widest angle between two ways out of a node that turn towards each other and cross within
/// the node's reach along them, so that they are taken to leave in one direction.
const CROSS_TIE: f64 = 1e-2;
/// The most a pcurve's tangent at an end may turn from its chord over a short step into the piece,
/// in radians, for the tangent to be its heading there.
const HOOK_TURN: f64 = 0.1;
/// How near two ends at different points must be on the face, as a share of the nodes' nearness,
/// to be at one place there.
const ONE_PLACE: f64 = 1e-3;
/// How much further than a point's spread, measured in space, two ends at the point may be apart
/// on the surface, as a factor, for the places the ends are put on the surface.
const SPREAD_SLACK: f64 = 1.01;
/// The difference in how fast two curves turn within which they turn alike.
const EQUAL_TURN: f64 = 1e-12;
/// How many points along each of two ways between the same nodes give which side of the other it
/// lies on.
const WAY_SAMPLES: usize = 16;
/// The share of a piece's range stepped along it to find how fast its direction turns, where its
/// pcurve gives no second derivative.
const TURN_STEP: f64 = 1e-4;
/// The angle either side of a right angle to an item at which lines are tried for a point inside
/// a region, where none at a right angle is clear enough.
const TURN: f64 = core::f64::consts::FRAC_PI_6;
/// The shares of the way along each item of a hole at which a point is tried for the outer
/// boundary around it: its middle and quarters, then two shares no small fraction is near, for a
/// hole that touches the boundary at each of those, as a circle in a square touching its four sides
/// does.
const OWNER_SHARES: [f64; 5] = [0.5, 0.25, 0.75, 0.381_966, 0.618_034];
/// Maximum adaptive leaf halvings when locating period-window wall crossings.
const MAX_WINDOW_HALVINGS: usize = 20;
/// Dense local sub-samples used on a residual wall-straddling interval after the halving budget,
/// or as a compatibility fallback when a pcurve's leaves are estimated or incomplete.
const FALLBACK_WINDOW_SUBSAMPLES: usize = 16;
/// Compatibility fallback total samples when a pcurve's leaves are estimated or incomplete.
const FALLBACK_WINDOW_SAMPLES: usize = 512;
/// Bisections refining a crossing.
const BISECTIONS: usize = 60;
/// The maximum deviation from a secant, as a share of the second derivative bound times span squared.
const SECANT_SECOND_SHARE: f64 = 0.125;
/// The most parts of chords looked at to find whether a piece runs within a distance of another.
const WITHIN_PARTS: usize = 4096;

/// What a piece of a region's boundary runs along, from `from` to `to` in that curve's `u`.
#[derive(Clone, Debug)]
pub(crate) enum PieceKind {
    Edge(OperandEdge),
    Section(usize),
}

#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub kind: PieceKind,
    pub from: f64,
    pub to: f64,
    /// Its pcurve on the region's face, sharing the curve's `u`.
    pub pcurve: Arc<Pcurve>,
}

/// A region of a face, between its sections.
#[derive(Clone, Debug)]
pub(crate) struct Region {
    pub face: FaceId,
    /// In the face's own sense, as its loops run.
    pub loops: Vec<Vec<Piece>>,
    /// A point inside the region.
    pub inside: Point3,
    /// The region's parts in the face's parameters; empty where the region is the whole face.
    pub domains: Vec<Domain>,
    /// For each section bounding the region: the section, a point on it, and the direction into
    /// the region there.
    pub across: Vec<(usize, Point3, Vector3)>,
}

#[derive(Clone, Debug)]
enum ItemKind {
    Edge(OperandEdge, Arc<Pcurve>),
    Limit(Arc<Pcurve>),
    Section(usize, Arc<Pcurve>),
}

/// A curve between two nodes of the graph: its kind, its range in its curve's `u`, how it leaves
/// each end, and whether it is crossed both ways.
#[derive(Clone, Debug)]
struct Item {
    kind: ItemKind,
    from: f64,
    to: f64,
    /// What moves its pcurve into the window.
    shift: Vector2,
    /// How it leaves its start and its end, into it.
    headings: [Heading; 2],
    nodes: [usize; 2],
    both: bool,
}

impl Item {
    fn pcurve(&self) -> &Arc<Pcurve> {
        match &self.kind {
            ItemKind::Edge(_, p) | ItemKind::Limit(p) | ItemKind::Section(_, p) => p,
        }
    }

    fn chart_ends(&self) -> (f64, f64) {
        let pcurve = self.pcurve();
        (chart_param(pcurve, self.from), chart_param(pcurve, self.to))
    }

    /// The point at `t` of its curve's `u`, in the window.
    fn point(&self, t: f64) -> Point2 {
        let pcurve = self.pcurve();
        pcurve.point(Umm(chart_param(pcurve, t))).0 + self.shift
    }

    /// Its curve's leaves over its range, in order along it, as chords in the window.
    fn chords(&self) -> Vec<Chord> {
        let (a, b) = self.chart_ends();
        self.chords_over((a.min(b), a.max(b)))
    }

    /// Its curve's leaves over `range` of its pcurve's parameter, in order along it, as chords in
    /// the window.
    fn chords_over(&self, range: (f64, f64)) -> Vec<Chord> {
        self.pcurve()
            .chord_leaves(range)
            .into_iter()
            .map(|leaf| Chord {
                domain: leaf.domain,
                ends: leaf.ends.map(|p| p + self.shift),
                sag: leaf.bounds.sag,
                spread: leaf.bounds.spread,
            })
            .collect()
    }

    /// Its parameter and point halfway along, and the unit direction to their left as it is
    /// crossed, forwards or back.
    fn middle(&self, forward: bool) -> (f64, Point2, Option<Vector2>) {
        let pcurve = self.pcurve();
        let (a, b) = self.chart_ends();
        let u = (a + b) / 2.;
        let along = pcurve.tangent(Umm(u))
            * if (self.to > self.from) == forward {
                1.
            } else {
                -1.
            };
        let into = Vector2::new(-along.y, along.x).try_normalize_over(f64::MIN_POSITIVE);
        (u, self.point(u), into)
    }
}

/// Clamps `t` strictly into `pcurve.domain()` for non-periodic curves so trimmed cut-piece
/// pcurves are never evaluated outside their stored domain; periodic curves stay unwrapped.
fn chart_param(pcurve: &Pcurve, t: f64) -> f64 {
    if pcurve
        .curve()
        .period()
        .is_some_and(|period| period.is_finite() && period > 0.)
    {
        return t;
    }
    let (Umm(lo), Umm(hi)) = pcurve.domain();
    t.clamp(lo, hi)
}

/// A chord of a leaf of a piece's curve, in the window.
#[derive(Clone, Copy, Debug)]
struct Chord {
    /// The leaf's range of its pcurve's parameter.
    domain: (f64, f64),
    ends: [Point2; 2],
    /// The furthest the leaf is from the chord.
    sag: f64,
    /// The most the leaf's tangent turns from one direction, in radians.
    spread: f64,
}

impl Chord {
    /// The most the leaf is long: its tangent is within its spread of one direction.
    fn most_length(&self) -> f64 {
        let cos = real::cos(self.spread);
        match cos > 0. {
            true => (self.ends[1] - self.ends[0]).length() / cos,
            false => f64::INFINITY,
        }
    }
}

/// The least and the most that `uv` may be from the curve whose leaves are `chords`.
fn distance_bounds(chords: &[Chord], uv: Point2) -> (f64, f64) {
    chords
        .iter()
        .fold((f64::INFINITY, f64::INFINITY), |(least, most), c| {
            let d = segment_distance(&c.ends, uv);
            (least.min(d - c.sag), most.min(d + c.sag))
        })
}

/// The leaves of `item`'s curve over each half of `chord`'s range, in order along it.
fn halves(item: &Item, chord: &Chord) -> Vec<Chord> {
    let (lo, hi) = chord.domain;
    let middle = (lo + hi) / 2.;
    [(lo, middle), (middle, hi)]
        .into_iter()
        .flat_map(|range| item.chords_over(range))
        .collect()
}

/// Ways out of a node in their new order, and the heading of the way back.
type Reordered = (Vec<(usize, bool, Heading)>, Heading);

/// How a curve leaves a point on it: the direction it runs in, as an angle, and how fast that
/// direction turns anticlockwise per unit of length in the parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Heading {
    angle: f64,
    turn: f64,
    /// The angle within which this tangent is taken to be another's.
    tie: f64,
    /// How far to the left of its direction the curve is taken to lie, where it runs along
    /// another: 1 or -1 for a section moved a little into the other part, else 0. It orders curves
    /// whose angles and turns are equal.
    lateral: f64,
    /// How far to the left of its direction the curve is taken to lie where its angle, turn and
    /// lateral are all another's, as where two operand edges lie along each other: the item's
    /// number leaving its start, and minus it leaving its end, so both ends order the curves the
    /// same way.
    rank: f64,
}

impl Heading {
    /// How the piece of `pcurve` from `from` to `to` leaves each end, into the piece.
    fn of(pcurve: &Pcurve, from: f64, to: f64) -> [Self; 2] {
        Self::of_reaching(pcurve, from, to, 0.)
    }

    /// [`Self::of`], where an end's tangent is checked against the chord over `reach` into the
    /// piece, at most half of it.
    fn of_reaching(pcurve: &Pcurve, from: f64, to: f64, reach: f64) -> [Self; 2] {
        let from = chart_param(pcurve, from);
        let to = chart_param(pcurve, to);
        [(from, to), (to, from)].map(|(at, toward)| Self::at(pcurve, at, toward, reach))
    }

    /// How `pcurve` leaves `at` towards `toward`.
    fn at(pcurve: &Pcurve, at: f64, toward: f64, reach: f64) -> Self {
        let sign = if toward > at { 1. } else { -1. };
        // At a knot or a corner a curve gives its derivatives to the right: leaving one to the
        // left, they are taken just inside the piece.
        let at = match toward < at && on_a_break(pcurve.curve(), at - pcurve.origin()) {
            true => at - Tolerances::same_parameter(at - toward).min((at - toward) / 2.),
            false => at,
        };
        let tie = match pcurve.curve() {
            Curve::Line(_) | Curve::Circle(_) | Curve::Ellipse(_) => EXACT_TANGENT_TIE,
            _ => TANGENT_TIE,
        };
        // A fitted pcurve may hook at its end, its tangent there turned from the way it runs: the
        // heading is then taken over a short step into the piece.
        let span = (toward - at).abs();
        let step = (TURN_STEP * span).max(reach.min(span / 2.));
        let point = |t: f64| pcurve.point(Umm(t)).0;
        let chord = point(at + sign * step) - point(at);
        let hooked = |d1: Vector2| {
            chord.length() > 0.
                && real::acos(
                    (d1 * sign)
                        .normalize()
                        .dot(chord.normalize())
                        .clamp(-1., 1.),
                ) > HOOK_TURN
        };
        match pcurve.derivatives::<3>(Umm(at)) {
            Some([_, d1, d2]) if d1.length() > 0. && !hooked(d1) => {
                return Self {
                    angle: angle(d1 * sign),
                    turn: sign * d1.perp_dot(d2) / d1.length().powi(3),
                    tie,
                    lateral: 0.,
                    rank: 0.,
                };
            }
            Some([_, d1, _]) if d1.length() > 0. => {
                let next = point(at + 2. * sign * step) - point(at + sign * step);
                let turned = (angle(next) - angle(chord) + PI).rem_euclid(TAU) - PI;
                return Self {
                    angle: angle(chord),
                    turn: turned / chord.length(),
                    tie,
                    lateral: 0.,
                    rank: 0.,
                };
            }
            _ => {}
        }
        let step = sign * TURN_STEP * (toward - at).abs();
        let (here, there) = (at, at + step);
        let direction = |t: f64| match pcurve.tangent(Umm(t)) * sign {
            d if d.length() > 0. => d,
            _ => pcurve.point(Umm(t + step)).0 - pcurve.point(Umm(t)).0,
        };
        let (a, b) = (angle(direction(here)), angle(direction(there)));
        let length = (pcurve.point(Umm(there)).0 - pcurve.point(Umm(here)).0).length();
        let turned = (b - a + PI).rem_euclid(TAU) - PI;
        Self {
            angle: a,
            turn: if length > 0. { turned / length } else { 0. },
            tie,
            lateral: 0.,
            rank: 0.,
        }
    }

    /// How far clockwise `self` is from `back`, in `(0, TAU]`, as an angle and how much more
    /// `back` turns anticlockwise; a way out along `back` is at 0 where it turns to its right, and
    /// at `TAU` otherwise.
    fn clockwise_from(self, back: Self, reach: f64) -> (f64, f64, (f64, f64)) {
        let angle = (back.angle - self.angle).rem_euclid(TAU);
        let turn = back.turn - self.turn;
        let lateral = (back.lateral - self.lateral, back.rank - self.rank);
        let tie = self.tie.max(back.tie);
        // Equal turns are ordered by which curve lies to the right.
        let right = turn > EQUAL_TURN
            || (turn.abs() <= EQUAL_TURN
                && (lateral.0 > 0. || (lateral.0 == 0. && lateral.1 > 0.)));
        let close = angle <= tie || TAU - angle <= tie || self.cross_within(back, reach);
        match close {
            true if right => (0., turn, lateral),
            true => (TAU, turn, lateral),
            false => (angle, turn, lateral),
        }
    }

    /// Which of `self` and `other` leaves the node first clockwise from `back`: by angle, or by
    /// [`Self::clockwise_from`]'s turns where their angles are within [`TANGENT_TIE`], or
    /// [`EXACT_TANGENT_TIE`] for exact curves, or where they stay within `reach` of each other
    /// until they cross.
    fn clockwise_order(self, other: Self, back: Self, reach: f64) -> std::cmp::Ordering {
        let (a, b) = (
            self.clockwise_from(back, reach),
            other.clockwise_from(back, reach),
        );
        let close = (a.0 - b.0).abs() <= self.tie.max(other.tie) || self.cross_within(other, reach);
        match close {
            true if (a.1 - b.1).abs() <= EQUAL_TURN => {
                a.2.0.total_cmp(&b.2.0).then(a.2.1.total_cmp(&b.2.1))
            }
            true => a.1.total_cmp(&b.1),
            false => a.0.total_cmp(&b.0),
        }
    }

    /// Whether `self` and `other` leave within [`CROSS_TIE`] of one angle, and turn towards each
    /// other so that they cross before they are `reach` apart.
    fn cross_within(self, other: Self, reach: f64) -> bool {
        let angle = (other.angle - self.angle + PI).rem_euclid(TAU) - PI;
        let turn = other.turn - self.turn;
        angle * turn < 0. && angle.abs() <= CROSS_TIE && angle * angle <= 2. * turn.abs() * reach
    }
}

/// Whether `at` is inside the curve's span where its derivatives may jump: a NURBS's knot or a
/// polyline's corner.
fn on_a_break(curve: &Curve<Vector2>, at: f64) -> bool {
    let (breaks, at) = match curve {
        Curve::Nurbs(n) => {
            let knots = n.spline().knots();
            let at = match knots.wrap(at) {
                Some(wrapped) => wrapped,
                None => {
                    let (min, max) = knots.domain();
                    if !(min < at && at < max) {
                        return false;
                    }
                    at
                }
            };
            (knots.knots(), at)
        }
        Curve::Polyline(p) => {
            if !(0. < at && at < p.span()) {
                return false;
            }
            (p.corners(), at)
        }
        _ => return false,
    };
    breaks.binary_search_by(|k| k.total_cmp(&at)).is_ok()
}

#[derive(Clone, Copy, Debug)]
struct Node {
    uv: Point2,
    vertex: Option<usize>,
    /// The largest reach of the curves ending at it.
    reach: f64,
}

struct Graph<'f> {
    nodes: Vec<Node>,
    items: Vec<Item>,
    /// How near two ends must be to be one node.
    epsilon: f64,
    /// The nodes by the cell of a grid `epsilon` wide that they are in.
    cells: HashMap<[i64; 2], Vec<usize>>,
    /// The face's surface, on which ends at one point are one node within either's reach.
    surface: Option<&'f Surface>,
    /// The values of each parameter where the surface collapses to a point, as
    /// `Surface::singularities` gives them.
    singular: [[Option<f64>; 2]; 2],
    /// The nodes at each point.
    at_point: HashMap<usize, Vec<usize>>,
    /// The points the nodes are at, by which ends at two points at one place on the face are one
    /// node.
    points: Option<&'f super::sections::Points>,
    /// [`super::sections::Found::corners`].
    corners: Option<&'f HashSet<usize>>,
}

impl<'f> Graph<'f> {
    fn new(epsilon: f64, surface: Option<&'f Surface>) -> Self {
        Self {
            nodes: Vec::new(),
            items: Vec::new(),
            epsilon,
            cells: HashMap::new(),
            surface,
            at_point: HashMap::new(),
            singular: surface.map_or([[None; 2]; 2], |s| s.singularities(epsilon)),
            points: None,
            corners: None,
        }
    }

    /// The most a piece whose leaves are `chords` is long on the surface, with each leaf's
    /// greatest stretch taken at its ends and middle; in the parameters where there is no surface.
    fn most_length_on(&self, chords: &[Chord]) -> f64 {
        chords
            .iter()
            .map(|c| {
                let [a, b] = c.ends;
                let stretch = self.surface.map_or(1., |surface| {
                    [a, (a + b) / 2., b]
                        .map(|uv| super::tolerances::widest_stretch(surface, UVmm(uv)))
                        .into_iter()
                        .fold(0., f64::max)
                });
                c.most_length() * stretch
            })
            .sum()
    }

    /// Whether every point of item `s`, whose leaves are `s_chords`, is within `reach` on the
    /// surface of item `e`, whose leaves are `e_chords`, or within the nodes' nearness of it in the
    /// parameters. A step in the parameters is taken at its greatest stretch at the ends of the
    /// leaf looked at. `false` where that is not shown within [`WITHIN_PARTS`] leaves.
    fn runs_within(
        &self,
        (s, s_chords): (&Item, &[Chord]),
        (e, e_chords): (&Item, &[Chord]),
        reach: f64,
    ) -> bool {
        // A leaf with both ends within a distance of one chord of `e`, less its sag, is all within
        // it, as the distance from a segment is convex and a leaf crosses each line across its
        // chord, so it is within its sag of each point of the chord. Where that is not shown, the
        // leaf is split in two; or the leaf of `e` nearest it, where only that one's sag, larger
        // than the leaf's, keeps it from being shown.
        if s_chords.is_empty() || e_chords.is_empty() {
            return false;
        }
        let mut along = e_chords.to_vec();
        let mut parts = s_chords.to_vec();
        parts.reverse();
        let mut looked = 0;
        while let Some(part) = parts.pop() {
            looked += 1;
            let [a, b] = part.ends;
            let limit = self
                .reach_in_window(a, reach)
                .min(self.reach_in_window(b, reach));
            let off = |c: &Chord| {
                [a, b]
                    .into_iter()
                    .map(|p| segment_distance(&c.ends, p))
                    .fold(0., f64::max)
            };
            if along.iter().any(|c| off(c) + c.sag + part.sag <= limit) {
                continue;
            }
            let least = [a, b]
                .map(|p| distance_bounds(&along, p).0)
                .into_iter()
                .fold(f64::NEG_INFINITY, f64::max);
            if least - part.sag > limit || looked >= WITHIN_PARTS {
                return false;
            }
            let nearest = (0..along.len())
                .min_by(|&i, &j| off(&along[i]).total_cmp(&off(&along[j])))
                .filter(|&k| along[k].sag > part.sag && off(&along[k]) + part.sag <= limit);
            let finer = match nearest {
                Some(k) => halves(e, &along[k]),
                None => halves(s, &part),
            };
            if finer.is_empty() {
                return false;
            }
            match nearest {
                Some(k) => {
                    along.splice(k..=k, finer);
                    parts.push(part);
                }
                None => parts.extend(finer.into_iter().rev()),
            }
        }
        true
    }

    /// How far from `uv` in the window a point may be and be within `reach` of it on the surface,
    /// with a step taken at its greatest stretch there, or within the nodes' nearness.
    fn reach_in_window(&self, uv: Point2, reach: f64) -> f64 {
        let stretch = self.surface.map_or(1., |surface| {
            super::tolerances::widest_stretch(surface, UVmm(uv))
        });
        match stretch > 0. {
            true => self.epsilon.max(reach / stretch),
            false => f64::INFINITY,
        }
    }

    /// How far apart `a` and `b` are on the surface; `None` where they are on a side the surface
    /// collapses along, as at a pole, or are a period or more apart round it, on the window's two
    /// sides.
    fn apart_on(&self, surface: &Surface, a: Point2, b: Point2) -> Option<f64> {
        let collapsed = (0..2).any(|axis| {
            self.singular[axis].into_iter().flatten().any(|at| {
                (a[axis] - at).abs() <= self.epsilon && (b[axis] - at).abs() <= self.epsilon
            })
        });
        let periods = surface.periods();
        let round = (0..2).any(|k| periods[k].is_some_and(|p| (a[k] - b[k]).abs() >= p / 2.));
        (!collapsed && !round).then(|| (surface.point(UVmm(a)) - surface.point(UVmm(b))).length())
    }

    /// How many ends of the items `keep` keeps, taken in order, are at each node.
    fn ends(&self, mut keep: impl FnMut(&Item) -> bool) -> Vec<usize> {
        self.items.iter().filter(|item| keep(item)).fold(
            vec![0; self.nodes.len()],
            |mut ends, item| {
                ends[item.nodes[0]] += 1;
                ends[item.nodes[1]] += 1;
                ends
            },
        )
    }

    fn cell(&self, uv: Point2) -> [i64; 2] {
        [0, 1].map(|k| (uv[k] / self.epsilon).floor() as i64)
    }

    fn boundary_node(
        &mut self,
        uv: Point2,
        vertex: Option<usize>,
        reach: f64,
        corner: Option<DomainCovertex>,
    ) -> usize {
        // A plane has one chart. Both incident pcurves meet at the loop's corner even
        // when their evaluated ends miss each other by more than a short edge's reach.
        let uv = match (self.surface, corner) {
            (Some(Surface::Plane(_)), Some(c)) if c.vertex.is_some() => c.uv,
            _ => uv,
        };
        self.node(uv, vertex, reach)
    }

    /// The node at `uv`, made where there is none, of the end of a curve of `reach` at point
    /// `vertex` where it has one.
    fn node(&mut self, uv: Point2, vertex: Option<usize>, reach: f64) -> usize {
        let [x, y] = self.cell(uv);
        // The first node made that is near, as nodes are numbered in the order they are made.
        let found = adjacent_cells(x)
            .flat_map(|i| adjacent_cells(y).map(move |j| [i, j]))
            .flat_map(|c| self.cells.get(&c).into_iter().flatten().copied())
            .filter(|&i| {
                let n = &self.nodes[i];
                // Two points at one place on the face, within the curves' reach of each other
                // off it, are one.
                let one_point = match (vertex, n.vertex) {
                    (Some(a), Some(b)) => {
                        a == b
                            || self.points.is_some_and(|points| {
                                points.root(a) == points.root(b)
                                    || (n.uv - uv).length() <= ONE_PLACE * self.epsilon
                                        && points.near(a, b, reach.max(n.reach))
                            })
                    }
                    _ => true,
                };
                (n.uv - uv).length() <= self.epsilon && one_point
            })
            .min()
            .or_else(|| self.at(uv, vertex?, reach))
            .or_else(|| self.at_joined(uv, vertex?, reach));
        match found {
            Some(i) => {
                let node = &mut self.nodes[i];
                if node.vertex.is_none() {
                    node.vertex = vertex;
                }
                // Ends at two points at one node are at one point.
                if let (Some(a), Some(b), Some(points)) = (vertex, node.vertex, self.points) {
                    points.join(a, b);
                }
                node.reach = node.reach.max(reach);
                // Ends at the point, which may be another than the node's, find it from there.
                if let Some(id) = vertex {
                    let at = self.at_point.entry(id).or_default();
                    if !at.contains(&i) {
                        at.push(i);
                    }
                }
                i
            }
            None => {
                self.nodes.push(Node { uv, vertex, reach });
                let n = self.nodes.len() - 1;
                let cell = self.cell(uv);
                self.cells.entry(cell).or_default().push(n);
                if let Some(id) = vertex {
                    self.at_point.entry(id).or_default().push(n);
                }
                n
            }
        }
    }

    /// The first node at point `id`. Off a plane it must also lie within its reach or
    /// `reach` of `uv` on the surface. Ends on a
    /// side where the surface collapses to a point, as at a pole, are at that point wherever they
    /// are along it, so they are not found this way.
    fn at(&self, uv: Point2, id: usize, reach: f64) -> Option<usize> {
        let surface = self.surface?;
        self.at_point.get(&id)?.iter().copied().find(|&i| {
            let node = &self.nodes[i];
            // On a plane the same topological point has only one chart
            // position, even for a section arriving on the displaced side.
            if matches!(surface, Surface::Plane(_)) {
                return true;
            }
            let Some(apart) = self.apart_on(surface, node.uv, uv) else {
                return false;
            };
            let stretch = super::tolerances::stretch(surface, UVmm((node.uv + uv) / 2.));
            // As far as the curves ending at the point pass from it, too, on the surface.
            let spread = self.points.map_or(0., |points| points.tolerance(id));
            stretch > 0. && stretch * (node.uv - uv).length() <= node.reach.max(reach)
                || spread > 0. && apart <= SPREAD_SLACK * spread
        })
    }
}

impl Graph<'_> {
    /// The first node at a corner point joined to corner point `id`, within the joined points'
    /// spread and the curves' reach, its or `reach`, of `uv` on the surface.
    fn at_joined(&self, uv: Point2, id: usize, reach: f64) -> Option<usize> {
        let (surface, points) = (self.surface?, self.points?);
        let root = points.root(id);
        let spread = points.joined_tolerance(root);
        self.at_point
            .iter()
            .filter(|&(&other, _)| other != id && points.root(other) == root)
            .flat_map(|(_, nodes)| nodes.iter().copied())
            .filter(|&i| {
                let node = &self.nodes[i];
                self.apart_on(surface, node.uv, uv)
                    .is_some_and(|apart| apart <= spread + node.reach.max(reach))
            })
            .min()
    }
}

/// One non-vertex endpoint of an edge occurrence that meets a periodic window wall.
#[derive(Clone, Copy, Debug)]
struct WindowCutEnd<'a> {
    lo: f64,
    hi: f64,
    end: f64,
    reversed: bool,
    uv: Point2,
    axis: usize,
    side_at: f64,
    entering: bool,
    pcurve: &'a Pcurve,
}

/// Start and end periodic window-cut records for coedge `i` of `coedges`, if it is an edge
/// meeting a periodic wall without a vertex.
fn loop_window_cut_ends<'a>(
    coedges: &'a [golf_core::geometry::DomainCoedge],
    i: usize,
) -> Option<(golf_core::geometry::EdgeId, [Option<WindowCutEnd<'a>>; 2])> {
    let n = coedges.len();
    let c = &coedges[i];
    let CoedgeKind::Edge { edge, reversed, .. } = c.kind else {
        return None;
    };
    let period_limit = |kind: CoedgeKind| match kind {
        CoedgeKind::Limit(golf_core::geometry::Limit::Period { axis, at }) => Some((axis, at)),
        _ => None,
    };
    let (a, b) = c.ends();
    let (lo, hi) = (a.0.min(b.0), a.0.max(b.0));
    let prev = &coedges[(i + n - 1) % n];
    let next = &coedges[(i + 1) % n];
    let make = |end: f64, uv: Point2, kind: CoedgeKind, entering: bool| {
        period_limit(kind).map(|(axis, side_at)| WindowCutEnd {
            lo,
            hi,
            end,
            reversed,
            uv,
            axis,
            side_at,
            entering,
            pcurve: &c.pcurve,
        })
    };
    let start = c
        .start
        .vertex
        .is_none()
        .then(|| make(a.0, c.start.uv, prev.kind, true))
        .flatten();
    let end = next
        .start
        .vertex
        .is_none()
        .then(|| make(b.0, next.start.uv, next.kind, false))
        .flatten();
    Some((edge, [start, end]))
}

struct WindowSplitQuery<'a> {
    pcurve: &'a Pcurve,
    occ: (f64, f64),
    edge_range: Option<(Umm, Umm)>,
    siblings: &'a [WindowCutEnd<'a>],
    splits: &'a [(f64, usize)],
    epsilon: f64,
}

/// Picks the nearest qualifying split for non-vertex endpoint `end` of `query.occ`: inside
/// `query.occ` first, else inside a matching opposite-wall periodic sibling meeting `end`.
fn pick_window_split(
    query: &WindowSplitQuery<'_>,
    end: f64,
    cut_end: Option<WindowCutEnd<'_>>,
) -> Option<(f64, usize)> {
    let (from, to) = query.occ;
    let (occ_lo, occ_hi) = (from.min(to), from.max(to));
    let occ_size = golf_spaces::rounding::range_size(occ_lo, occ_hi);
    let near = golf_spaces::rounding::of(occ_size);
    let point = query.pcurve.point(Umm(end)).0;
    let half_span = (to - from).abs() / 2.;
    let pcurve_periodic = |pc: &Pcurve| {
        pc.curve()
            .period()
            .is_some_and(|period| period.is_finite() && period > 0.)
    };
    let in_pcurve_interval = |pc: &Pcurve, lo: f64, hi: f64, slack: f64, t: f64| {
        if pcurve_periodic(pc) {
            t >= lo - slack && t <= hi + slack && pc.defined_over((Umm(t), Umm(t)))
        } else {
            let (Umm(dom_lo), Umm(dom_hi)) = pc.domain();
            t >= lo && t <= hi && t >= dom_lo && t <= dom_hi
        }
    };
    let in_edge_near = query.splits.iter().copied().filter(|&(t, _)| {
        let in_edge = query.edge_range.is_none_or(|(Umm(lo), Umm(hi))| {
            let slack = golf_spaces::rounding::of(golf_spaces::rounding::range_size(lo, hi));
            t >= lo - slack && t <= hi + slack
        });
        in_edge && (t - end).abs() < half_span
    });
    if let Some(inside) = in_edge_near
        .clone()
        .filter(|&(t, _)| {
            in_pcurve_interval(query.pcurve, occ_lo, occ_hi, near, t)
                && (query.pcurve.point(Umm(t)).0 - point).length() <= query.epsilon
        })
        .min_by(|a, b| (a.0 - end).abs().total_cmp(&(b.0 - end).abs()))
    {
        return Some(inside);
    }
    let cut = cut_end?;
    let free_axis = 1 - cut.axis;
    in_edge_near
        .filter(|&(t, _)| {
            query.siblings.iter().any(|other| {
                if other.reversed != cut.reversed
                    || other.entering == cut.entering
                    || other.axis != cut.axis
                    || other.side_at == cut.side_at
                {
                    return false;
                }
                let other_size = golf_spaces::rounding::range_size(other.lo, other.hi);
                let meet_size = occ_size.max(other_size);
                if !golf_spaces::rounding::params_equal(other.end, cut.end, meet_size) {
                    return false;
                }
                if (other.uv[free_axis] - cut.uv[free_axis]).abs() > query.epsilon {
                    return false;
                }
                let other_near = golf_spaces::rounding::of(other_size);
                in_pcurve_interval(other.pcurve, other.lo, other.hi, other_near, t)
                    && (other.pcurve.point(Umm(t)).0 - other.pcurve.point(Umm(other.end)).0)
                        .length()
                        <= query.epsilon
            })
        })
        .min_by(|a, b| (a.0 - end).abs().total_cmp(&(b.0 - end).abs()))
}

pub(super) enum LooseParts<'a> {
    Imprint(&'a mut Vec<LoosePart>),
    Boolean(&'a mut Vec<LoosePart>),
}

/// The regions of `face`: the whole face where no section cuts it. Ends of curves within `epsilon`
/// of each other in the face's parameters are one node. Adds to `loose` the parts of sections that
/// bound no region of it because an end of each is reached by nothing else, and to `narrow` the
/// regions between two of its edges within their reach of each other, which are left out.
pub(super) fn regions(
    operands: [&Part; 2],
    face: FaceId,
    found: &Found,
    epsilon: f64,
    tolerances: Tolerances,
    loose: LooseParts<'_>,
    narrow: &mut Vec<Narrow>,
) -> Result<Vec<Region>, OpError> {
    let operand = operands[face.0];
    let Some(mut g) = geometry(operand.view(), face.1) else {
        return Err(OpError::Invalid("a face with no domain"));
    };
    let bound = operand.face(face.1)?.bound_domain()?;
    // Numerical IDs and their bindings must come from the same retained result.
    g.domain = bound
        .domain
        .parametric()
        .ok_or(OpError::Invalid("a face with no domain"))?
        .domain
        .clone()
        .into();
    let surface = g.surface;
    let periods = surface.geometry.periods();
    let low = g.low();
    let sections = found.on(face).collect::<Vec<_>>();
    let section_ends = sections
        .iter()
        .flat_map(|(_, s, _)| s.ends)
        .collect::<std::collections::HashSet<_>>();
    let mut graph = Graph::new(epsilon, Some(surface.geometry));
    graph.points = Some(&found.points);
    graph.corners = Some(&found.corners);
    let whole = g.domain.interior().map(|i| i.point);
    let vertex_of =
        |id: Option<golf_core::geometry::VertexId>| -> Result<Option<usize>, OpError> {
            let Some(id) = id else {
                return Ok(None);
            };
            let vertex = bound.bindings.vertices.get(&id).ok_or(
                golf_core::geometry::AccessError::Unbound(golf_core::part::Entity::Vertex(
                    vertex_key(id),
                )),
            )?;
            Ok(found.vertices.get(&(face.0, vertex.key)).copied())
        };
    // Periodic window-cut endpoints across all loops on this face, used to match opposite sides
    // of a genuine window cut without matching unrelated occurrences.
    let window_cuts = g
        .domain
        .loops()
        .iter()
        .flat_map(|l| (0..l.coedges.len()).filter_map(|i| loop_window_cut_ends(&l.coedges, i)))
        .fold(
            HashMap::<golf_core::geometry::EdgeId, Vec<WindowCutEnd>>::new(),
            |mut map, (edge, ends)| {
                map.entry(edge)
                    .or_default()
                    .extend(ends.into_iter().flatten());
                map
            },
        );
    // The domain's loops, each edge's coedge cut at the edge's splits; each loop's kind and its
    // items.
    let mut face_loops = Vec::new();
    for l in g.domain.loops() {
        let first = graph.items.len();
        let n = l.coedges.len();
        for (i, c) in l.coedges.iter().enumerate() {
            let next = &l.coedges[(i + 1) % n];
            let (from, to) = c.ends();
            let (from, to) = (from.0, to.0);
            let start_vertex = vertex_of(c.start.vertex)?;
            let end_vertex = vertex_of(next.start.vertex)?;
            match c.kind {
                CoedgeKind::Edge { edge, .. } => {
                    let key = bound
                        .bindings
                        .edges
                        .get(&edge)
                        .ok_or(golf_core::geometry::AccessError::Unbound(
                            golf_core::part::Entity::Edge(edge_key(edge)),
                        ))?
                        .key;
                    let e = OperandEdge(face.0, key);
                    let edge_record = operand.edge(e.1).ok();
                    let edge_tolerance = edge_record.map_or(0., |r| r.tolerance());
                    let edge_range = edge_record.map(|r| r.range());
                    let pcurve = Arc::new(c.pcurve.clone());
                    // A split at an end of the coedge is that end, where it meets a side of the
                    // window or the next coedge. So is one at the point of that end's vertex, as
                    // where the sections run into a surface that touches the edge's and so are
                    // found a little off along it.
                    let near =
                        golf_spaces::rounding::of(golf_spaces::rounding::range_size(from, to));
                    let siblings = window_cuts.get(&edge).map_or(&[][..], Vec::as_slice);
                    let splits = found.splits.get(&e).map_or(&[][..], Vec::as_slice);
                    let [start_cut, end_cut] =
                        loop_window_cut_ends(&l.coedges, i).map_or([None, None], |(_, ends)| ends);
                    let query = WindowSplitQuery {
                        pcurve: &pcurve,
                        occ: (from, to),
                        edge_range,
                        siblings,
                        splits,
                        epsilon: graph.epsilon,
                    };
                    let at_split = |end: f64, cut: Option<WindowCutEnd<'_>>| {
                        pick_window_split(&query, end, cut)
                    };
                    let end = |vertex: Option<usize>,
                               side: bool,
                               t: f64,
                               cut: Option<WindowCutEnd<'_>>| {
                        match vertex {
                            Some(v) => (t, Some(v)),
                            None => match side.then(|| at_split(t, cut)).flatten() {
                                Some((t, v)) => (t, Some(v)),
                                None => (t, found.point_at(operands.map(|part| part.view()), e, t)),
                            },
                        }
                    };
                    let (from, start_point) =
                        end(start_vertex, c.start.vertex.is_none(), from, start_cut);
                    let (to, end_point) = end(end_vertex, next.start.vertex.is_none(), to, end_cut);
                    let mut cuts = found
                        .splits
                        .get(&e)
                        .into_iter()
                        .flatten()
                        .filter(|(t, _)| (t - from.min(to)) > near && (from.max(to) - t) > near)
                        .filter(|&&(t, v)| {
                            let at_start = (t - from).abs() <= (t - to).abs();
                            let end = if at_start { start_point } else { end_point };
                            // A cut within its tolerance of the end, where no section on this face
                            // ends, is that end: it splits the edge for the face beside it.
                            let at_end =
                                end.is_some_and(|end| found.points.near(v, end, edge_tolerance));
                            let dropped = at_end && !section_ends.contains(&v);
                            if let (true, Some(end)) = (dropped, end) {
                                found.points.join(v, end);
                            }
                            Some(v) != end && !dropped
                        })
                        .copied()
                        .collect::<Vec<_>>();
                    if to < from {
                        cuts.reverse();
                    }
                    let mut stops = vec![(from, start_point, Some(c.start))];
                    stops.extend(cuts.into_iter().map(|(t, v)| (t, Some(v), None)));
                    stops.push((to, end_point, Some(next.start)));
                    let reach = tolerances.reach(found.owns.edge(e.0, e.1));
                    for w in stops.windows(2) {
                        let a_eval = chart_param(&pcurve, w[0].0);
                        let b_eval = chart_param(&pcurve, w[1].0);
                        let a =
                            graph.boundary_node(pcurve.point(Umm(a_eval)).0, w[0].1, reach, w[0].2);
                        let b =
                            graph.boundary_node(pcurve.point(Umm(b_eval)).0, w[1].1, reach, w[1].2);
                        graph.items.push(Item {
                            kind: ItemKind::Edge(e, pcurve.clone()),
                            from: w[0].0,
                            to: w[1].0,
                            shift: Vector2::ZERO,
                            headings: Heading::of(&pcurve, a_eval, b_eval),
                            nodes: [a, b],
                            both: false,
                        });
                    }
                }
                CoedgeKind::Limit(_) => {
                    let pcurve = Arc::new(c.pcurve.clone());
                    let a = graph.node(pcurve.point(Umm(from)).0, start_vertex, 0.);
                    let b = graph.node(pcurve.point(Umm(to)).0, end_vertex, 0.);
                    let headings = Heading::of(&pcurve, from, to);
                    graph.items.push(Item {
                        kind: ItemKind::Limit(pcurve),
                        from,
                        to,
                        shift: Vector2::ZERO,
                        headings,
                        nodes: [a, b],
                        both: false,
                    });
                }
            }
        }
        face_loops.push((l.kind, first..graph.items.len()));
    }
    // Each section, cut where it crosses the window's sides and moved into the window; one along a
    // side, where the face is cut along its period cut, is put on both sides.
    let mut on_sides = Vec::new();
    // A section's own tolerance, or the faces it cuts', within whose reach its ends are points.
    let section_reach = |section: &Section| {
        if let SectionCurve::Edge(edge) = section.curve {
            return tolerances.reach(
                found
                    .owns
                    .edge(edge.0, edge.1)
                    .looser(found.owns.face(face.0, face.1)),
            );
        }
        let own = section
            .cuts
            .iter()
            .flat_map(|&(a, b, _)| [a, b])
            .map(|f| found.owns.face(f.0, f.1))
            .fold(Own::of(section.tolerance), Own::looser);
        tolerances.reach(own)
    };
    for &(index, section, pcurve) in &sections {
        let pcurve = Arc::new(pcurve.clone());
        let reach = section_reach(section);
        match along_side(section, &pcurve, low, periods, graph.epsilon) {
            Some((d, period)) => on_sides.push((index, section, pcurve, d, period)),
            None => {
                for part in split_at_points(section, found, reach) {
                    add_section(&mut graph, index, &part, &pcurve, reach, low, periods);
                }
            }
        }
    }
    // Every imprint section can end in a mark. In a Boolean only existing marks can do so:
    // intersections of the operands must still split the window before loose ends are snapped.
    let (loose, first_mark) = match loose {
        LooseParts::Imprint(parts) => (parts, 0),
        LooseParts::Boolean(parts) => (parts, found.first_mark),
    };
    split_limits(&mut graph, periods, first_mark);
    for (index, section, pcurve, d, period) in on_sides {
        let reach = section_reach(section);
        // Cut where it crosses the sides of the other parameter's period, each piece is moved onto
        // both sides along `d`.
        let across = [0, 1].map(|i| periods[i].filter(|_| i != d));
        let mut replaced = false;
        for (a, b, shift) in pieces_in_window(section, &pcurve, low, across, graph.epsilon) {
            let middle = pcurve.point(Umm((a + b) / 2.)).0;
            let mut side = shift;
            side[d] = -((middle[d] - low[d]) / period).round() * period;
            for along in [0., period] {
                let mut moved = side;
                moved[d] += along;
                replaced |= on_side(&mut graph, index, section, &pcurve, reach, (a, b), moved);
            }
        }
        // One along a side the face does not have there is cut and moved in as any other.
        if !replaced {
            let first = graph.items.len();
            add_section(&mut graph, index, section, &pcurve, reach, low, periods);
            let ends = graph.items[first..]
                .iter()
                .flat_map(|i| i.nodes)
                .collect::<Vec<_>>();
            split_limits_at(&mut graph, &ends);
        }
    }
    // Traced with each region on the left, in parameters turned so the face's outer loop runs
    // anticlockwise: so that the loops wind round a point inside the face anticlockwise.
    let flip = whole.is_some_and(|p| g.domain.winding(p) < 0);
    if flip {
        for item in graph.items.iter_mut().filter(|i| !i.both) {
            item.headings.swap(0, 1);
            item.nodes.swap(0, 1);
            (item.from, item.to) = (item.to, item.from);
        }
    }
    // Sections that run along each other, as where two parts touch along a line, are ordered as
    // if each lay a little inside the other part: the regions between them are outside it.
    for i in 0..graph.items.len() {
        let ItemKind::Section(index, _) = graph.items[i].kind else {
            continue;
        };
        let section = &found.sections[index];
        if matches!(section.curve, SectionCurve::Edge(_)) {
            continue;
        }
        let Some(&(_, other, _)) = section.cuts.iter().find(|(f, ..)| *f == face) else {
            continue;
        };
        let (u, uv, left) = graph.items[i].middle(true);
        let (Some(left), Some(p)) = (left, section.point(operands.map(|part| part.view()), u))
        else {
            continue;
        };
        let Some(n) = operands[other.0]
            .face(other.1)
            .ok()
            .and_then(|f| f.surface_normal_at_local(p).ok())
        else {
            continue;
        };
        let [su, sv] = surface.geometry.derivatives(UVmm(uv));
        let d = surface.isometry.rotation() * (su * left.x + sv * left.y);
        let dot = d.dot(n);
        if dot.abs() <= 1e-9 * d.length() {
            continue;
        }
        // The section lies to the right of its direction where the left points out of the part.
        let inward = left * -dot.signum();
        for heading in &mut graph.items[i].headings {
            heading.lateral = inward.dot(Vector2::new(
                -real::sin(heading.angle),
                real::cos(heading.angle),
            ));
        }
    }
    // A face no section cuts is one region, whose cycles are its own loops: no ends are joined.
    if sections.is_empty()
        && let Some(uv) = whole
    {
        let cycle = |items: &core::ops::Range<usize>| {
            let mut c = items.clone().map(|i| (i, true)).collect::<Vec<_>>();
            if flip {
                c.reverse();
            }
            c
        };
        let of_kind = |kind: LoopKind| {
            face_loops
                .iter()
                .filter(move |(k, _)| *k == kind)
                .map(|(_, items)| cycle(items))
        };
        let outer = of_kind(LoopKind::Outer).collect::<Vec<_>>();
        let outer = outer.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let mut loops = body_loops(&graph, &outer, operands, found, flip)?;
        for hole in of_kind(LoopKind::Inner) {
            loops.extend(body_loops(&graph, &[&hole], operands, found, flip)?);
        }
        return Ok(vec![Region {
            face,
            loops,
            inside: surface.isometry * surface.geometry.point(uv),
            domains: Vec::new(),
            across: Vec::new(),
        }]);
    }
    snap_loose(&mut graph, &found.points);
    let (mut cycles, dropped) =
        trace(&graph).ok_or_else(|| OpError::OpenRegion(face.0, face.1).in_part(operand.key()))?;
    loose.extend(dropped);
    // Between two sections that run along each other there is no region, only the width of their
    // tolerance; unless the window cuts it off a wider region it carries on into across a side.
    let slivers = cycles
        .iter()
        .map(|c| is_sliver(&graph, c))
        .collect::<Vec<_>>();
    let kept = (0..cycles.len())
        .map(|k| {
            !slivers[k]
                || (0..cycles.len()).any(|m| {
                    !slivers[m] && crosses_into(&graph, operands, found, &cycles[k], &cycles[m])
                })
        })
        .collect::<Vec<_>>();
    let mut keep = kept.iter();
    cycles.retain(|_| keep.next().is_some_and(|&k| k));
    // Each item's reach: its edge's or section's, or the face's for a side of the window.
    let item_reaches = graph
        .items
        .iter()
        .map(|item| {
            tolerances.reach(match &item.kind {
                ItemKind::Edge(e, _) => found.owns.edge(e.0, e.1),
                ItemKind::Section(index, _) => Own::of(found.sections[*index].tolerance),
                ItemKind::Limit(_) => found.owns.face(face.0, face.1),
            })
        })
        .collect::<Vec<_>>();
    // Nor is there one between two of the face's own edges within their reach of each other, as
    // near a point where its sides meet tangent.
    let (narrowed, cycles) = cycles
        .into_iter()
        .partition::<Vec<_>, _>(|c| is_narrow(&graph, c, &item_reaches));
    narrow.extend(narrowed.iter().filter_map(|c| {
        let side = |&(i, _): &(usize, bool)| {
            let item = &graph.items[i];
            match item.kind {
                ItemKind::Edge(e, _) => Some((e, item.from.min(item.to), item.from.max(item.to))),
                _ => None,
            }
        };
        let [a, b] = c.as_slice() else {
            return None;
        };
        let uv = graph.nodes[graph.items[a.0].nodes[0]].uv;
        Some(Narrow {
            sides: [side(a)?, side(b)?],
            at: surface.isometry * surface.geometry.point(UVmm(uv)),
        })
    }));
    // Outer boundaries of regions, which run anticlockwise round a point inside them, and holes in
    // the innermost around them.
    let mut anticlockwise = cycles
        .iter()
        .map(|c| {
            let d = domain(&graph, &[c])?;
            Ok::<_, OpError>(d.interior_point().is_some_and(|p| d.winding(p) > 0))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // A sliver kept for the region it carries on into across the window runs as that region does:
    // it has no point inside it of its own.
    for k in 0..cycles.len() {
        if !is_sliver(&graph, &cycles[k]) {
            continue;
        }
        if let Some(m) = (0..cycles.len()).find(|&m| {
            !is_sliver(&graph, &cycles[m])
                && crosses_into(&graph, operands, found, &cycles[k], &cycles[m])
        }) {
            anticlockwise[k] = anticlockwise[m];
        }
    }
    // How many times longer than in the parameters lengths on the surface are, at least, at a
    // point: 1 on planes and cylinders, whose parameters are lengths.
    let stretch = |p: Point2| super::tolerances::stretch(surface.geometry, UVmm(p));
    let mut regions = Vec::new();
    let outers = (0..cycles.len())
        .filter(|&i| anticlockwise[i])
        .collect::<Vec<_>>();
    let mut holes = vec![Vec::new(); outers.len()];
    let hole_cycles = (0..cycles.len())
        .filter(|&i| !anticlockwise[i])
        .collect::<Vec<_>>();
    if !hole_cycles.is_empty() {
        let around = outers
            .iter()
            .map(|&o| domain(&graph, &[&cycles[o]]))
            .collect::<Result<Vec<_>, _>>()?;
        for i in hole_cycles {
            let k = owner(&graph, &cycles, &outers, &around, &cycles[i]).ok_or(
                OpError::Invalid("a hole in a face that no outer boundary holds"),
            )?;
            holes[k].push(i);
        }
    }
    // Outer boundaries that meet the two sides of the window along the same stretch are one
    // region, cut by the window.
    let sides = |c: usize| {
        cycles[c]
            .iter()
            .filter(|&&(i, _)| matches!(graph.items[i].kind, ItemKind::Limit(_)))
            .flat_map(|&(i, _)| {
                // A side of the window is straight, so its ends say where it runs.
                let item = &graph.items[i];
                let ends = [item.point(item.from), item.point(item.to)];
                (0..2).filter_map(move |d| {
                    let period = periods[d]?;
                    let on = |at: f64| ends.iter().all(|p| (p[d] - at).abs() <= graph.epsilon);
                    let high = match (on(low[d]), on(low[d] + period)) {
                        (true, _) => false,
                        (_, true) => true,
                        _ => return None,
                    };
                    let across = ends.iter().map(|p| p[1 - d]);
                    let lo = across.clone().fold(f64::INFINITY, f64::min);
                    let hi = across.fold(f64::NEG_INFINITY, f64::max);
                    Some((d, high, lo, hi))
                })
            })
            .collect::<Vec<_>>()
    };
    let outer_sides = outers.iter().map(|&o| sides(o)).collect::<Vec<_>>();
    let mut group = (0..outers.len()).collect::<Vec<_>>();
    for a in 0..outers.len() {
        for b in 0..outers.len() {
            let meets = outer_sides[a].iter().any(|&(d, high, lo, hi)| {
                !high
                    && outer_sides[b].iter().any(|&(e, other, l, h)| {
                        e == d
                            && other
                            && (l - lo).abs() <= graph.epsilon
                            && (h - hi).abs() <= graph.epsilon
                    })
            });
            // Or where one touches a side at one place, where a curve that bounds it crosses the
            // side at no point of the result and carries on bounding the other: the region left
            // of a curve is the same either side of the window.
            let touches = || {
                crosses_into(
                    &graph,
                    operands,
                    found,
                    &cycles[outers[a]],
                    &cycles[outers[b]],
                )
            };
            if a != b && (meets || touches()) {
                join(&mut group, a, b);
            }
        }
    }
    for k in 0..outers.len() {
        if root(&mut group, k) != k {
            continue;
        }
        let parts = (0..outers.len())
            .filter(|&j| root(&mut group, j) == k)
            .collect::<Vec<_>>();
        let outer_cycles = parts
            .iter()
            .map(|&j| cycles[outers[j]].as_slice())
            .collect::<Vec<_>>();
        let mut loops = body_loops(&graph, &outer_cycles, operands, found, flip)?;
        let hole_cycles = parts
            .iter()
            .flat_map(|&j| holes[j].iter().copied())
            .collect::<Vec<_>>();
        for &h in &hole_cycles {
            loops.extend(body_loops(
                &graph,
                &[cycles[h].as_slice()],
                operands,
                found,
                flip,
            )?);
        }
        let mut across = Vec::new();
        for c in parts
            .iter()
            .map(|&j| outers[j])
            .chain(hole_cycles.iter().copied())
        {
            for &(item, forward) in &cycles[c] {
                let it = &graph.items[item];
                if let ItemKind::Section(index, _) = &it.kind {
                    let (u, uv, into) = it.middle(forward);
                    let into = into.unwrap_or_default();
                    let [su, sv] = surface.geometry.derivatives(UVmm(uv));
                    let d = surface.isometry.rotation() * (su * into.x + sv * into.y);
                    let p = found.sections[*index]
                        .point(operands.map(|part| part.view()), u)
                        .ok_or(OpError::Invalid(
                            "a section along an edge the parts do not have",
                        ))?;
                    across.push((*index, p, d));
                }
            }
        }
        // A point inside the first part where one is found. Where none is clear of every curve's
        // reach, a region a section bounds takes the best one nearer, as long as it is a tolerance
        // from each curve: a sliver between a section and an edge is a real region, and a point a
        // few tolerances from its sides is inside it.
        let part_cycles = parts
            .iter()
            .map(|&j| {
                std::iter::once(outers[j])
                    .chain(holes[j].iter().copied())
                    .map(|c| cycles[c].as_slice())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let domains = part_cycles
            .iter()
            .map(|region| domain(&graph, region))
            .collect::<Result<Vec<_>, _>>()?;
        let find = |least: Option<f64>| {
            part_cycles
                .iter()
                .zip(&domains)
                .find_map(|(region, d)| interior(&graph, region, d, &item_reaches, &stretch, least))
        };
        let inside = find(None)
            .or_else(|| find(Some(tolerances.base())))
            .map(|uv| surface.isometry * surface.geometry.point(UVmm(uv)))
            .ok_or(OpError::Unsupported(
                "a region of a face with no point inside it",
            ))?;
        regions.push(Region {
            face,
            loops,
            inside,
            domains,
            across,
        });
    }
    Ok(regions)
}

/// Fraction of a section's span inset at outer endpoints when probing cell membership (never
/// applied to interior leaf boundaries so adjacent leaves share exact `f64` evaluations).
const OUTER_INSET_SHARE: f64 = 1e-9;

/// The pieces of the section inside the window, each its range and the shift that moves it in.
fn pieces_in_window(
    section: &Section,
    pcurve: &Pcurve,
    low: Point2,
    periods: [Option<f64>; 2],
    epsilon: f64,
) -> Vec<(f64, f64, Vector2)> {
    let (r0, r1) = section.range;
    if periods == [None, None] {
        return vec![(r0, r1, Vector2::ZERO)];
    }
    let cell = |u: f64| {
        let p = pcurve.point(Umm(u)).0;
        [0, 1].map(|i| periods[i].map_or(0, |per| ((p[i] - low[i]) / per).floor() as i64))
    };
    let shift =
        |c: [i64; 2]| Vector2::from_fn(|i| periods[i].map_or(0., |per| -(c[i] as f64) * per));
    let span = r1 - r0;
    if span <= 0. {
        return vec![(r0, r1, shift(cell(r0)))];
    }
    let param_tol = golf_spaces::rounding::of(golf_spaces::rounding::range_size(r0, r1));
    let outer_inset = span * OUTER_INSET_SHARE;
    let bisect_transition = |mut a: f64, mut b: f64, start_cell: [i64; 2]| -> f64 {
        for _ in 0..BISECTIONS {
            if b - a <= param_tol {
                break;
            }
            let m = (a + b) / 2.;
            if m == a || m == b {
                break;
            }
            match cell(m) == start_cell {
                true => a = m,
                false => b = m,
            }
        }
        (a + b) / 2.
    };
    let sample_interval = |a: f64, b: f64, n: usize, out: &mut Vec<f64>| {
        let step = (b - a) / n as f64;
        let mut prev_t = a;
        let start_probe = if a == r0 {
            (r0 + outer_inset).min(b)
        } else {
            a
        };
        let mut prev_c = cell(start_probe);
        for k in 1..=n {
            let t = if k == n { b } else { a + step * k as f64 };
            let probe = if k == n && b == r1 {
                (r1 - outer_inset).max(a)
            } else {
                t
            };
            let c = cell(probe);
            if c != prev_c {
                let cross = bisect_transition(prev_t, t, prev_c);
                if cross > r0 && cross < r1 {
                    out.push(cross);
                }
                prev_c = c;
            }
            prev_t = t;
        }
    };

    let mut crossings = Vec::new();
    if matches!(pcurve.curve(), Curve::Line(_)) {
        let e0 = pcurve.point(Umm(r0)).0;
        let e1 = pcurve.point(Umm(r1)).0;
        for i in 0..2 {
            let Some(per) = periods[i] else {
                continue;
            };
            let delta = e1[i] - e0[i];
            if delta == 0. {
                continue;
            }
            let c0 = ((e0[i] - low[i]) / per).floor() as i64;
            let c1 = ((e1[i] - low[i]) / per).floor() as i64;
            if c0 == c1 {
                continue;
            }
            let (k_lo, k_hi) = (c0.min(c1) + 1, c0.max(c1));
            for k in k_lo..=k_hi {
                let wall = low[i] + k as f64 * per;
                let t = r0 + span * (wall - e0[i]) / delta;
                if t > r0 && t < r1 {
                    crossings.push(t);
                }
            }
        }
    } else {
        let ranged = Ranged::new(pcurve, (r0, r1));
        if let Some(leaves) = ranged.proven_leaves() {
            let mut stack: Vec<(ChordLeaf<Vector2>, usize)> =
                leaves.iter().rev().map(|&l| (l, 0)).collect();
            while let Some((leaf, depth)) = stack.pop() {
                let (a, b) = leaf.domain;
                let sag = leaf.bounds.sag;
                let mut straddling_axis: Option<(usize, i64, i64)> = None;
                let mut multi_straddle = false;
                let mut all_proven_inside = true;
                for i in 0..2 {
                    let Some(per) = periods[i] else {
                        continue;
                    };
                    let lo_v = leaf.ends[0][i].min(leaf.ends[1][i]) - sag;
                    let hi_v = leaf.ends[0][i].max(leaf.ends[1][i]) + sag;
                    let c_lo = ((lo_v - low[i]) / per).floor() as i64;
                    let c_hi = ((hi_v - low[i]) / per).floor() as i64;
                    // Cells are half-open `[wall_lo, wall_lo + per)`: `c_lo == c_hi` certifies the
                    // entire enclosure (including a seam-aligned segment on `wall_lo`) stays in one
                    // cell without crossing into `c_lo - 1` or `c_lo + 1`.
                    if c_lo != c_hi {
                        all_proven_inside = false;
                        if straddling_axis.is_some() {
                            multi_straddle = true;
                        } else {
                            straddling_axis = Some((i, c_lo, c_hi));
                        }
                    }
                }
                if all_proven_inside {
                    continue;
                }
                let ta = if a == r0 {
                    (r0 + outer_inset).min(b)
                } else {
                    a
                };
                let tb = if b == r1 {
                    (r1 - outer_inset).max(a)
                } else {
                    b
                };
                let ca = cell(ta);
                let cb = cell(tb);
                if b - a <= param_tol {
                    if ca != cb {
                        let cross = (a + b) / 2.;
                        if cross > r0 && cross < r1 {
                            crossings.push(cross);
                        }
                    }
                    continue;
                }
                if !multi_straddle
                    && let Some((axis, c_lo, c_hi)) = straddling_axis
                    && c_hi.abs_diff(c_lo) <= 1
                    && leaf.bounds.spread < FRAC_PI_2
                    && leaf.bounds.heading[axis].abs() > real::sin(leaf.bounds.spread)
                {
                    if ca != cb {
                        let cross = bisect_transition(ta, tb, ca);
                        if cross > r0 && cross < r1 {
                            crossings.push(cross);
                        }
                    }
                    continue;
                }
                if depth < MAX_WINDOW_HALVINGS
                    && let Some(children) =
                        golf_core::geometry::meet::proven_children(pcurve, (a, b))
                {
                    for child in children.into_iter().rev() {
                        stack.push((child, depth + 1));
                    }
                    continue;
                }
                sample_interval(a, b, FALLBACK_WINDOW_SUBSAMPLES, &mut crossings);
            }
        } else {
            sample_interval(r0, r1, FALLBACK_WINDOW_SAMPLES, &mut crossings);
        }
    }

    crossings.sort_by(f64::total_cmp);
    crossings.dedup_by(|a, b| (*a - *b).abs() <= param_tol);

    let mut stops = Vec::with_capacity(crossings.len() + 2);
    stops.push(r0);
    stops.extend(crossings);
    stops.push(r1);

    let mut pieces: Vec<(f64, f64, Vector2)> = Vec::new();
    for w in stops.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b <= a {
            continue;
        }
        let s = shift(cell((a + b) * 0.5));
        match pieces.last_mut() {
            Some(last) if last.2 == s => last.1 = b,
            _ => pieces.push((a, b, s)),
        }
    }
    if pieces.is_empty() {
        pieces.push((r0, r1, shift(cell(r0 + outer_inset))));
    }

    // A fitted curve can stray across a side near an end by less than its tolerance while
    // travelling farther along the side. Bound the excursion across the side, not its length.
    let unresolved = |piece: (f64, f64, Vector2), neighbour: Vector2, boundary: f64| {
        let Curve::Nurbs(nurbs) = pcurve.curve() else {
            return false;
        };
        let (a, b, piece_shift) = piece;
        let origin = pcurve.origin();
        let (local_a, local_b) = match nurbs.spline().knots().wrap(a - origin) {
            Some(a_wrapped) => (a_wrapped, a_wrapped + (b - a)),
            None => (a - origin, b - origin),
        };
        let Some(bound) = nurbs
            .span_bounds()
            .iter()
            .find(|s| s.domain.0 <= local_a && local_b <= s.domain.1)
        else {
            return false;
        };
        let stray = SECANT_SECOND_SHARE * bound.bound * (b - a).powi(2);
        let on = pcurve.point(Umm(boundary)).0;
        let ends = [a, b].map(|t| pcurve.point(Umm(t)).0);
        (0..2).filter(|&d| piece_shift[d] != neighbour[d]).all(|d| {
            ends.iter().map(|p| (p[d] - on[d]).abs()).fold(0., f64::max) + stray <= epsilon
        })
    };

    // Whether an interior excursion piece `(a, b, piece_shift)` returning to `neighbour` stays
    // proven within `epsilon` of the crossed wall(s) in every changed coordinate.
    let proven_shallow_excursion = |piece: (f64, f64, Vector2), neighbour: Vector2| -> bool {
        let (a, b, piece_shift) = piece;
        if unresolved(piece, neighbour, a) {
            return true;
        }
        let changed = (0..2)
            .filter(|&d| piece_shift[d] != neighbour[d])
            .collect::<Vec<_>>();
        if changed.is_empty() {
            return true;
        }
        let wall_of = |d: usize| -> f64 {
            let Some(per) = periods[d] else {
                return pcurve.point(Umm(a)).0[d];
            };
            // The boundary wall between `neighbour`'s cell and `piece_shift`'s cell.
            let c_neigh = (-neighbour[d] / per).round() as i64;
            let c_piece = (-piece_shift[d] / per).round() as i64;
            let wall_k = if c_piece > c_neigh {
                c_neigh + 1
            } else {
                c_neigh
            };
            low[d] + wall_k as f64 * per
        };
        let walls: Vec<(usize, f64)> = changed.into_iter().map(|d| (d, wall_of(d))).collect();
        let sub = Ranged::new(pcurve, (a, b));
        let Some(sub_leaves) = sub.proven_leaves() else {
            return false;
        };
        let mut stack: Vec<(ChordLeaf<Vector2>, usize)> =
            sub_leaves.iter().rev().map(|&l| (l, 0)).collect();
        while let Some((leaf, depth)) = stack.pop() {
            let sag = leaf.bounds.sag;
            let mut needs_split = false;
            for &(d, wall) in &walls {
                let d0 = (leaf.ends[0][d] - wall).abs();
                let d1 = (leaf.ends[1][d] - wall).abs();
                if d0 > epsilon || d1 > epsilon {
                    return false;
                }
                if d0.max(d1) + sag > epsilon {
                    needs_split = true;
                }
            }
            if !needs_split {
                continue;
            }
            if depth >= MAX_WINDOW_HALVINGS {
                return false;
            }
            let Some(children) = golf_core::geometry::meet::proven_children(pcurve, leaf.domain)
            else {
                return false;
            };
            for child in children.into_iter().rev() {
                stack.push((child, depth + 1));
            }
        }
        true
    };

    // Merge an interior sliver only when both neighbors share the same cell shift and its
    // excursion is proven within `epsilon`.
    let mut i = 1;
    while i + 1 < pieces.len() {
        if pieces[i - 1].2 == pieces[i + 1].2
            && proven_shallow_excursion(pieces[i], pieces[i - 1].2)
        {
            let after_end = pieces[i + 1].1;
            pieces[i - 1].1 = after_end;
            pieces.drain(i..=i + 1);
            if i > 1 {
                i -= 1;
            }
        } else {
            i += 1;
        }
    }

    if pieces.len() > 1
        && (pieces[0].1 - pieces[0].0 <= epsilon || unresolved(pieces[0], pieces[1].2, pieces[0].1))
    {
        pieces.remove(0);
        pieces[0].0 = r0;
    }
    let n = pieces.len();
    if n > 1
        && (pieces[n - 1].1 - pieces[n - 1].0 <= epsilon
            || unresolved(pieces[n - 1], pieces[n - 2].2, pieces[n - 1].0))
    {
        pieces.pop();
        pieces[n - 2].1 = r1;
    }
    pieces
}

/// A section along an edge in parts between the points where the edge is split inside its range;
/// any other section whole.
fn split_at_points(section: &Section, found: &Found, reach: f64) -> Vec<Section> {
    let SectionCurve::Edge(e) = section.curve else {
        return vec![section.clone()];
    };
    let (r0, r1) = section.range;
    let near = Tolerances::same_parameter(r1 - r0);
    // The splits are in increasing order.
    let cuts = found
        .splits
        .get(&e)
        .into_iter()
        .flatten()
        .filter(|&&(t, v)| t - r0 > near && r1 - t > near && !section.ends.contains(&v))
        // A cut within the section's `reach` of an end is that end.
        .filter(|&&(_, v)| {
            let at = section
                .ends
                .iter()
                .copied()
                .find(|&end| found.points.near(v, end, reach));
            if let Some(end) = at {
                found.points.join(v, end);
            }
            at.is_none()
        })
        .copied();
    section.parts(cuts)
}

/// The section, cut where it crosses the window's sides and moved into the window, crossed both
/// ways.
fn add_section(
    graph: &mut Graph,
    index: usize,
    section: &Section,
    pcurve: &Arc<Pcurve>,
    reach: f64,
    low: Point2,
    periods: [Option<f64>; 2],
) {
    // A piece no longer than the section's reach is its end found a little past a side.
    let short = graph.epsilon.max(reach);
    for (a, b, shift) in pieces_in_window(section, pcurve, low, periods, short) {
        let va = (a == section.range.0).then_some(section.ends[0]);
        let vb = (b == section.range.1).then_some(section.ends[1]);
        let na = graph.node(pcurve.point(Umm(a)).0 + shift, va, reach);
        let nb = graph.node(pcurve.point(Umm(b)).0 + shift, vb, reach);
        graph.items.push(Item {
            kind: ItemKind::Section(index, pcurve.clone()),
            from: a,
            to: b,
            shift,
            headings: Heading::of_reaching(pcurve, a, b, reach),
            nodes: [na, nb],
            both: true,
        });
    }
}

/// The parameter, 0 for `u` or 1 for `v`, along whose period window's sides all of the section
/// lies within `epsilon`, with its period, where there is one.
fn along_side(
    section: &Section,
    pcurve: &Pcurve,
    low: Point2,
    periods: [Option<f64>; 2],
    epsilon: f64,
) -> Option<(usize, f64)> {
    let (r0, r1) = section.range;
    let points = (0..=SIDE_SAMPLES)
        .map(|k| {
            pcurve
                .point(Umm(r0 + (r1 - r0) * k as f64 / SIDE_SAMPLES as f64))
                .0
        })
        .collect::<Vec<_>>();
    (0..2).find_map(|d| {
        periods[d]
            .filter(|&period| {
                points.iter().all(|p| {
                    let x = (p[d] - low[d]).rem_euclid(period);
                    x.min(period - x) <= epsilon
                })
            })
            .map(|period| (d, period))
    })
}

/// Samples along a section to find whether it lies along a side of the window.
const SIDE_SAMPLES: usize = 16;

/// The piece of the section from `r0` to `r1`, moved by `shift` onto a side of the window, in place
/// of the parts of that side it runs along, which are cut where it ends; crossed one way as they
/// were, so that it bounds the regions inside the window alone. Whether any part of the side was
/// replaced.
fn on_side(
    graph: &mut Graph,
    index: usize,
    section: &Section,
    pcurve: &Arc<Pcurve>,
    reach: f64,
    (r0, r1): (f64, f64),
    shift: Vector2,
) -> bool {
    // The piece lies along the side, so between its ends.
    let piece = [r0, r1].map(|t| pcurve.point(Umm(t)).0 + shift);
    let ends = [
        graph.node(
            piece[0],
            (r0 == section.range.0).then_some(section.ends[0]),
            reach,
        ),
        graph.node(
            piece[1],
            (r1 == section.range.1).then_some(section.ends[1]),
            reach,
        ),
    ];
    split_limits_at(graph, &ends);
    // The section's parameter at a point on it in the window.
    let at = |uv: Point2| {
        let distance = |t: f64| (pcurve.point(Umm(t)).0 + shift - uv).length();
        let mut t = (0..=SIDE_SAMPLES)
            .map(|k| r0 + (r1 - r0) * k as f64 / SIDE_SAMPLES as f64)
            .min_by(|&x, &y| distance(x).total_cmp(&distance(y)))
            .unwrap_or(r0);
        let mut step = (r1 - r0) / SIDE_SAMPLES as f64;
        for _ in 0..BISECTIONS {
            step /= 2.;
            t = [t - step, t, t + step]
                .into_iter()
                .map(|x| x.clamp(r0.min(r1), r0.max(r1)))
                .min_by(|&x, &y| distance(x).total_cmp(&distance(y)))
                .unwrap_or(t);
        }
        t
    };
    let mut replaced = false;
    for item in graph.items.iter_mut() {
        if !matches!(item.kind, ItemKind::Limit(_)) {
            continue;
        }
        // A side of the window is straight, so on the piece at its ends and middle.
        let side = [item.point(item.from), item.point(item.to)];
        let on = |p: Point2| segment_distance(&piece, p) <= graph.epsilon;
        if !(on(side[0]) && on(side[1]) && on((side[0] + side[1]) / 2.)) {
            continue;
        }
        let [from, to] = item.nodes.map(|n| at(graph.nodes[n].uv));
        *item = Item {
            kind: ItemKind::Section(index, pcurve.clone()),
            from,
            to,
            shift,
            headings: Heading::of(pcurve, from, to),
            nodes: item.nodes,
            both: false,
        };
        replaced = true;
    }
    replaced
}

/// Cuts the window's sides where pieces of sections end on them, other than at the free ends of
/// [`free_ends`]: a curve that stops there does not cross the side.
fn split_limits(graph: &mut Graph, periods: [Option<f64>; 2], first_mark: usize) {
    let free = free_ends(graph, periods, first_mark);
    let ends = graph
        .items
        .iter()
        .filter(|i| i.both)
        .flat_map(|i| i.nodes)
        .filter(|node| !free.contains(node))
        .collect::<Vec<_>>();
    split_limits_at(graph, &ends);
}

/// The ends of pieces of sections that join nothing: each an end of only one item, on no side the
/// surface collapses along, where every node at its place moved a period along either parameter,
/// as where a piece leaves the window and the next comes back in, is an end of only pieces with
/// such an end. A curve that ends inside the face is free from end to end, however many times it
/// crosses the window's sides.
fn free_ends(graph: &Graph, periods: [Option<f64>; 2], first_mark: usize) -> HashSet<usize> {
    if first_mark == usize::MAX {
        return HashSet::new();
    }
    let mut touching = vec![Vec::new(); graph.nodes.len()];
    for (i, item) in graph.items.iter().enumerate() {
        for &node in &item.nodes {
            touching[node].push(i);
        }
    }
    // On a side the surface collapses along, as at a pole, where ends at any place along it are
    // at one point.
    let collapsed = |node: usize| {
        let uv = graph.nodes[node].uv;
        (0..2).any(|axis| {
            graph.singular[axis]
                .into_iter()
                .flatten()
                .any(|at| (uv[axis] - at).abs() <= graph.epsilon)
        })
    };
    let alone = |node: usize| match touching[node].as_slice() {
        &[i] => {
            matches!(graph.items[i].kind, ItemKind::Section(s, _) if s >= first_mark)
                && !collapsed(node)
        }
        _ => false,
    };
    // For each node an end of one piece only, the nodes at its place across the window.
    let across = (0..graph.nodes.len())
        .filter(|&node| alone(node))
        .map(|node| {
            let uv = graph.nodes[node].uv;
            let others = (0..2)
                .filter_map(|d| periods[d].map(|p| (d, p)))
                .flat_map(|(d, p)| {
                    [p, -p].map(|step| {
                        let mut moved = uv;
                        moved[d] += step;
                        moved
                    })
                })
                .flat_map(|at| {
                    (0..graph.nodes.len())
                        .filter(move |&m| (graph.nodes[m].uv - at).length() <= graph.epsilon)
                })
                .collect::<Vec<_>>();
            (node, others)
        })
        .collect::<Vec<_>>();
    let mut free = HashSet::new();
    let mut loose = HashSet::new();
    loop {
        let before = free.len();
        for (node, others) in &across {
            if free.contains(node) {
                continue;
            }
            if others
                .iter()
                .all(|&m| touching[m].iter().all(|i| loose.contains(i)))
            {
                free.insert(*node);
                loose.extend(touching[*node].iter().copied());
            }
        }
        if free.len() == before {
            return free;
        }
    }
}

/// Cuts the window's sides at `ends`, nodes on them.
fn split_limits_at(graph: &mut Graph, ends: &[usize]) {
    for &node in ends {
        let uv = graph.nodes[node].uv;
        // A side of the window is straight, so runs between its ends.
        let found = graph.items.iter().position(|i| {
            matches!(i.kind, ItemKind::Limit(_))
                && !i.nodes.contains(&node)
                && segment_distance(&[i.point(i.from), i.point(i.to)], uv) <= graph.epsilon
        });
        let Some(index) = found else {
            continue;
        };
        let item = graph.items[index].clone();
        let ItemKind::Limit(pcurve) = &item.kind else {
            continue;
        };
        // The point's place along the side's straight line.
        let (a, b) = (item.point(item.from), item.point(item.to));
        let s = ((uv - a).dot(b - a) / (b - a).length_squared()).clamp(0., 1.);
        let t = item.from + (item.to - item.from) * s;
        let first = Item {
            kind: ItemKind::Limit(pcurve.clone()),
            from: item.from,
            to: t,
            shift: Vector2::ZERO,
            headings: Heading::of(pcurve, item.from, t),
            nodes: [item.nodes[0], node],
            both: false,
        };
        let second = Item {
            kind: ItemKind::Limit(pcurve.clone()),
            from: t,
            to: item.to,
            shift: Vector2::ZERO,
            headings: Heading::of(pcurve, t, item.to),
            nodes: [node, item.nodes[1]],
            both: false,
        };
        graph.items[index] = first;
        graph.items.push(second);
    }
}

/// A direction in the parameters as an angle.
fn angle(v: Vector2) -> f64 {
    real::atan2(v.y, v.x)
}

/// Moves each end of a section that nothing else reaches to the nearest other node, where they are
/// within the reach of either, and makes their points one: as where a section of one operand ends
/// at the other's vertex a little further off than the points are merged.
fn snap_loose(graph: &mut Graph, points: &super::sections::Points) {
    let mut ends = graph.ends(|_| true);
    let on_section = graph
        .ends(|item| matches!(item.kind, ItemKind::Section(..)))
        .into_iter()
        .map(|n| n > 0)
        .collect::<Vec<_>>();
    if !(0..graph.nodes.len()).any(|n| ends[n] == 1 && on_section[n]) {
        return;
    }
    let at = graph
        .nodes
        .iter()
        .map(|node| {
            let uv = node.uv;
            graph
                .surface
                .map(|s| s.point(UVmm(uv)))
                .unwrap_or_else(|| Point3::new(uv.x, uv.y, 0.))
        })
        .collect::<Vec<_>>();
    for n in 0..graph.nodes.len() {
        if ends[n] != 1 || !on_section[n] {
            continue;
        }
        let p = at[n];
        let nearest = (0..graph.nodes.len())
            .filter(|&m| m != n && ends[m] > 0)
            .filter(|&m| {
                graph.nodes[n]
                    .vertex
                    .zip(graph.nodes[m].vertex)
                    .is_none_or(|(a, b)| points.compatible(a, b))
            })
            .map(|m| (m, (at[m] - p).length()))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((m, distance)) = nearest else {
            continue;
        };
        if distance > graph.nodes[n].reach.max(graph.nodes[m].reach) {
            continue;
        }
        for item in &mut graph.items {
            for node in &mut item.nodes {
                if *node == n {
                    *node = m;
                }
            }
        }
        if let (Some(a), Some(b)) = (graph.nodes[n].vertex, graph.nodes[m].vertex) {
            points.join(a, b);
        }
        ends[m] += 1;
        ends[n] = 0;
    }
}

/// Each item of a cycle and whether it is crossed forwards.
type Cycle = Vec<(usize, bool)>;

/// A part of a section that bounds no region of a face: the section's index, and the lower and
/// upper ends of the part's range in its curve's `u`.
pub(crate) type LoosePart = (usize, f64, f64);

/// A region of a face between two of its edges within their reach of each other, which is left out.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Narrow {
    /// The parts of the two edges: each edge, and the lower and upper ends of the part's range in
    /// its curve's `u`.
    pub sides: [(OperandEdge, f64, f64); 2],
    /// A point where the two parts meet.
    pub at: Point3,
}

/// Every cycle of the graph with its region on the left: each item and whether it is crossed
/// forwards, and the parts of sections left out of them because an end of each is reached by
/// nothing else. `None` where a walk does not come back to where it started.
fn trace(graph: &Graph) -> Option<(Vec<Cycle>, Vec<LoosePart>)> {
    walk(graph, false).or_else(|| walk(graph, true))
}

// A short lens can have two different directions at a snapped end. When
// local headings send two walks through the same exit, order those ways
// by their position between the shared ends. Never move or merge nodes.
fn walk(graph: &Graph, by_chord: bool) -> Option<(Vec<Cycle>, Vec<LoosePart>)> {
    // How item `i` leaves its start, or its end, ranked by its number among curves that cannot
    // otherwise be told apart.
    let heading = |i: usize, start: bool| {
        let item = &graph.items[i];
        let (h, rank) = match start {
            true => (item.headings[0], i as f64),
            false => (item.headings[1], -(i as f64)),
        };
        Heading { rank, ..h }
    };
    // Corners made one may be as far apart as their points were, and the curves between them too.
    let spread = |n: usize| {
        graph
            .points
            .zip(graph.corners)
            .zip(graph.nodes[n].vertex)
            .filter(|((_, corners), v)| corners.contains(v))
            .map_or(0., |((points, _), v)| points.joined_tolerance(v))
    };
    let chords = graph.items.iter().map(Item::chords).collect::<Vec<_>>();
    // A section over an edge between the same nodes, all along within their reach of it, adds
    // nothing: the edge is there already.
    let over_edge = |i: usize| {
        let s = &graph.items[i];
        matches!(s.kind, ItemKind::Section(..))
            && graph.items.iter().zip(&chords).any(|(e, along)| {
                matches!(e.kind, ItemKind::Edge(..))
                    && (e.nodes == s.nodes || e.nodes == [s.nodes[1], s.nodes[0]])
                    && graph.runs_within(
                        (s, &chords[i]),
                        (e, along),
                        s.nodes
                            .iter()
                            .map(|&n| graph.nodes[n].reach.max(spread(n)))
                            .fold(0., f64::max),
                    )
            })
    };
    // Every way out of each node: the item, whether forwards, and how it leaves.
    let mut out: Vec<Vec<(usize, bool, Heading)>> = vec![Vec::new(); graph.nodes.len()];
    // A piece from a node back to it is a point where it is no longer than the nodes' nearness in
    // the window, or on the surface than how far apart the points merged at that node were.
    let point = |k: usize| {
        let i = &graph.items[k];
        if i.nodes[0] != i.nodes[1] {
            return false;
        }
        let spread = graph
            .points
            .zip(graph.nodes[i.nodes[0]].vertex)
            .map_or(0., |(points, v)| points.joined_tolerance(v));
        // Where corners were made one, the points' places on the surface may be a little apart.
        let slack = match graph
            .corners
            .zip(graph.nodes[i.nodes[0]].vertex)
            .is_some_and(|(corners, v)| corners.contains(&v))
        {
            true => SPREAD_SLACK,
            false => 1.,
        };
        let in_window = chords[k].iter().map(Chord::most_length).sum::<f64>();
        in_window <= graph.epsilon || graph.most_length_on(&chords[k]) <= slack * spread
    };
    let over = (0..graph.items.len()).map(over_edge).collect::<Vec<_>>();
    // But not a piece the window cuts off a section that leaves the edge elsewhere: where it ends at
    // a side of the window, at no point of the result, the region beyond it there is bounded by
    // the section, which the result cannot change to the edge.
    let section = |i: usize| match graph.items[i].kind {
        ItemKind::Section(s, _) => Some(s),
        _ => None,
    };
    let leaves = (0..graph.items.len())
        .filter(|&i| !over[i])
        .filter_map(section)
        .collect::<HashSet<_>>();
    let mut kept = (0..graph.items.len())
        .map(|i| {
            let cut_off = section(i).is_some_and(|s| leaves.contains(&s))
                && graph.items[i]
                    .nodes
                    .iter()
                    .any(|&n| graph.nodes[n].vertex.is_none());
            (!over[i] || cut_off) && !point(i)
        })
        .collect::<Vec<_>>();
    // So does each piece of a section split along an edge where the edge is not: its ends are the
    // edge's or on it, reached by nothing but the section's pieces, and its middle is on it.
    let ends = |kept: &[bool]| {
        let mut keep = kept.iter();
        graph.ends(|_| keep.next().is_some_and(|&k| k))
    };
    let reached = ends(&kept);
    // Each edge item's box in the parameters, through the points its distance is taken over.
    let boxes = graph
        .items
        .iter()
        .zip(&chords)
        .map(|(e, along)| {
            matches!(e.kind, ItemKind::Edge(..)).then(|| {
                along.iter().fold(
                    (Point2::splat(f64::INFINITY), Point2::splat(-f64::INFINITY)),
                    |b, c| {
                        let sag = Point2::splat(c.sag);
                        (
                            b.0.min(c.ends[0].min(c.ends[1]) - sag),
                            b.1.max(c.ends[0].max(c.ends[1]) + sag),
                        )
                    },
                )
            })
        })
        .collect::<Vec<_>>();
    let along_edge = |i: usize| {
        let s = &graph.items[i];
        let reach = graph.nodes[s.nodes[0]]
            .reach
            .max(graph.nodes[s.nodes[1]].reach);
        let middle = s.middle(true).1;
        let near = Point2::splat(graph.reach_in_window(middle, reach));
        graph
            .items
            .iter()
            .zip(&boxes)
            .zip(&chords)
            .any(|((e, b), along)| {
                b.is_some_and(|(lo, hi)| {
                    middle.cmpge(lo - near).all() && middle.cmple(hi + near).all()
                }) && graph.runs_within((s, &chords[i]), (e, along), reach)
                    && s.nodes.iter().all(|&n| {
                        let uv = graph.nodes[n].uv;
                        e.nodes.contains(&n)
                            || reached[n] == 2
                                && distance_bounds(along, uv).1 <= graph.reach_in_window(uv, reach)
                    })
            })
    };
    let mut chained = graph
        .items
        .iter()
        .enumerate()
        .filter(|&(i, s)| {
            kept[i]
                && matches!(s.kind, ItemKind::Section(..))
                && s.nodes.iter().any(|&n| reached[n] == 2)
                && along_edge(i)
        })
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    // A chain that leaves the boundary must keep every piece that connects it to the boundary.
    loop {
        let ends = chained
            .iter()
            .fold(vec![0; graph.nodes.len()], |mut ends, &i| {
                graph.items[i].nodes.iter().for_each(|&n| ends[n] += 1);
                ends
            });
        let before = chained.len();
        chained.retain(|&i| {
            graph.items[i]
                .nodes
                .iter()
                .all(|&n| reached[n] != 2 || ends[n] == 2)
        });
        if chained.len() == before {
            break;
        }
    }
    chained.iter().for_each(|&i| kept[i] = false);
    // A section with an end that nothing else reaches separates nothing: the face is on both sides
    // of it. Such a section comes of a curve that runs within the reach of a face's boundary, past
    // where the face ends; what it leads to may then end only at it.
    let mut dropped = Vec::new();
    loop {
        let ends = ends(&kept);
        let loose = graph
            .items
            .iter()
            .enumerate()
            .filter(|&(i, item)| {
                kept[i]
                    && matches!(item.kind, ItemKind::Section(..))
                    && item.nodes.iter().any(|&n| ends[n] == 1)
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if loose.is_empty() {
            break;
        }
        loose.iter().for_each(|&i| kept[i] = false);
        dropped.extend(loose);
    }
    dropped.sort();
    for (i, item) in graph.items.iter().enumerate().filter(|&(i, _)| kept[i]) {
        out[item.nodes[0]].push((i, true, heading(i, true)));
        if item.both {
            out[item.nodes[1]].push((i, false, heading(i, false)));
        }
    }
    // The node an item arrives at, and how it leaves that node going back.
    let arrives = |i: usize, forward: bool| {
        let item = &graph.items[i];
        match forward {
            true => (item.nodes[1], heading(i, false)),
            false => (item.nodes[0], heading(i, true)),
        }
    };
    let loose = dropped
        .into_iter()
        .filter_map(|i| {
            let item = &graph.items[i];
            match item.kind {
                ItemKind::Section(index, _) => {
                    Some((index, item.from.min(item.to), item.from.max(item.to)))
                }
                _ => None,
            }
        })
        .collect::<Vec<_>>();
    let mut used = std::collections::HashSet::new();
    let mut cycles = Vec::new();
    // Two edges that run from a node to one only they reach and back bound a region by themselves,
    // as a face's sides do towards a point where they meet tangent. Near that point they may be
    // within the reach of each other, and a node on both then orders them the wrong way round. So
    // do two edges between the same two nodes, one each way, within the nodes' reach of each
    // other, as where both sides are split at the same points near such a point.
    let ends = ends(&kept);
    for (i, item) in graph.items.iter().enumerate().filter(|&(i, _)| kept[i]) {
        let [n, m] = item.nodes;
        if n == m || item.both || !matches!(item.kind, ItemKind::Edge(..)) {
            continue;
        }
        let reach = graph.nodes[n].reach.max(graph.nodes[m].reach);
        let back = out[m].iter().find(|&&(j, forward, _)| {
            forward
                && j != i
                && matches!(graph.items[j].kind, ItemKind::Edge(..))
                && graph.items[j].nodes[1] == n
                && (ends[m] == 2
                    || graph.runs_within((item, &chords[i]), (&graph.items[j], &chords[j]), reach))
        });
        if let Some(&(j, ..)) = back
            && !used.contains(&(i, true))
            && !used.contains(&(j, true))
        {
            used.extend([(i, true), (j, true)]);
            cycles.push(vec![(i, true), (j, true)]);
        }
    }
    for ways in &mut out {
        ways.retain(|&(i, forward, _)| !used.contains(&(i, forward)));
    }
    for start in out
        .iter()
        .flatten()
        .map(|&(i, f, _)| (i, f))
        .collect::<Vec<_>>()
    {
        if used.contains(&start) {
            continue;
        }
        let mut cycle = Vec::new();
        let mut current = start;
        loop {
            if !used.insert(current) {
                return None;
            }
            cycle.push(current);
            let (node, back) = arrives(current.0, current.1);
            let ways = out[node]
                .iter()
                .filter(|&&(i, f, _)| (i, f) != (current.0, !current.1) || out[node].len() == 1)
                .copied()
                .collect::<Vec<_>>();
            let (ways, back) = untied(graph, node, &ways, (current.0, !current.1, back), by_chord)
                .unwrap_or((ways, back));
            // The first way out clockwise from the way back.
            let next = ways
                .iter()
                .min_by(|a, b| a.2.clockwise_order(b.2, back, graph.nodes[node].reach))
                .map(|&(i, f, _)| (i, f));
            match next? {
                n if n == start => break,
                n => current = n,
            }
        }
        cycles.push(cycle);
    }
    Some((cycles, loose))
}

/// Where two of the ways out of `node`, and the way `back`, leave within a tie of each other,
/// widened by how far each way's start was moved onto the node over the way's length, all
/// of them headed to where each is at one distance from its start, moved to start at the node:
/// curves that meet only at their ends cross a circle about it in the order they leave it. The
/// distance doubles from the node's reach until each two tied ways are further apart than that
/// there. `None` where none are tied, or no distance up to half the shortest tied way parts them.
fn untied(
    graph: &Graph,
    node: usize,
    ways: &[(usize, bool, Heading)],
    back: (usize, bool, Heading),
    by_chord: bool,
) -> Option<Reordered> {
    let reach = graph.nodes[node].reach;
    let all = ways
        .iter()
        .copied()
        .chain(std::iter::once(back))
        .collect::<Vec<_>>();
    let at = graph.nodes[node].uv;
    // Each way's start and far end in its curve's `u`, its start's point, and how far its far end
    // is from that.
    let ends = all
        .iter()
        .map(|&(i, forward, _)| {
            let item = &graph.items[i];
            let (from, to) = match forward {
                true => (item.from, item.to),
                false => (item.to, item.from),
            };
            let start = item.point(from);
            (from, to, start, (item.point(to) - start).length())
        })
        .collect::<Vec<_>>();
    // A way whose start was moved onto the node heads, from the node, as much as that move over
    // its length away from where its tangent heads.
    let moved = ends
        .iter()
        .map(|&(_, _, start, far)| match far > 0. {
            true => (start - at).length() / far,
            false => 0.,
        })
        .collect::<Vec<_>>();
    let tied = |a: usize, b: usize| {
        let (ha, hb) = (all[a].2, all[b].2);
        let angle = (ha.angle - hb.angle + PI).rem_euclid(TAU) - PI;
        angle.abs() <= ha.tie.max(hb.tie) + moved[a] + moved[b] || ha.cross_within(hb, reach)
    };
    let pairs = (0..all.len())
        .flat_map(|a| (a + 1..all.len()).map(move |b| (a, b)))
        .filter(|&(a, b)| tied(a, b))
        .collect::<Vec<_>>();
    if by_chord {
        let far = |k: usize| graph.items[all[k].0].nodes[usize::from(all[k].1)];
        let parallel = (0..all.len())
            .flat_map(|a| (a + 1..all.len()).map(move |b| (a, b)))
            .filter(|&(a, b)| {
                far(a) == far(b)
                    && far(a) != node
                    && real::cos(all[a].2.angle - all[b].2.angle) > ALONG_CHORD
            })
            .collect::<Vec<_>>();
        if !parallel.is_empty()
            && pairs.iter().all(|pair| parallel.contains(pair))
            && let Some(order) = beside_to_one_node(graph, node, &all, &parallel)
        {
            return Some(order);
        }
    }
    if pairs.is_empty() {
        return None;
    }
    let most = pairs
        .iter()
        .flat_map(|&(a, b)| [ends[a].3, ends[b].3])
        .fold(f64::INFINITY, f64::min)
        / 2.;
    let apart = graph.reach_in_window(at, reach);
    // Where way `k` first comes to `distance` from its start, by bisection from there, moved as its
    // start is to the node.
    let along = |k: usize, distance: f64| {
        let item = &graph.items[all[k].0];
        let (from, to, start, far) = ends[k];
        let point = match far <= distance {
            true => item.point(to),
            false => {
                let (mut lo, mut hi) = (0., 1.);
                for _ in 0..BISECTIONS {
                    let middle = (lo + hi) / 2.;
                    match (item.point(from + (to - from) * middle) - start).length() < distance {
                        true => lo = middle,
                        false => hi = middle,
                    }
                }
                item.point(from + (to - from) * (lo + hi) / 2.)
            }
        };
        point - start + at
    };
    let Some(points) = std::iter::successors(Some(2. * apart), |d| Some(2. * d))
        .take_while(|&d| d <= most)
        .map(|d| (0..all.len()).map(|k| along(k, d)).collect::<Vec<_>>())
        .find(|points| {
            pairs
                .iter()
                .all(|&(a, b)| (points[a] - points[b]).length() > apart)
        })
    else {
        if let Some(beside) = beside_to_one_node(graph, node, &all, &pairs) {
            return Some(beside);
        }
        // Ways that end where they start, or within reach of it, show nothing of where they run.
        return (2. * most > apart)
            .then(|| bent_apart(&all, &pairs, 2. * most))
            .flatten();
    };
    let mut untied = all
        .iter()
        .zip(&points)
        .map(|(&(i, forward, heading), &p)| {
            let heading = Heading {
                angle: angle(p - at),
                turn: 0.,
                tie: 0.,
                lateral: 0.,
                rank: heading.rank,
            };
            (i, forward, heading)
        })
        .collect::<Vec<_>>();
    let back = untied.pop()?.2;
    Some((untied, back))
}

/// [`untied`]'s ways, where each two tied ways run from `node` to one other node, within its reach
/// of each other all the way: each tied way headed by which side of the chord between the nodes it
/// lies on, on average over [`WAY_SAMPLES`] points along it as they are, not moved to start at the
/// node. Their ends are merged into the nodes up to the reach, so a way's start may lie to one
/// side of the node though its tangent heads it to the other: across a window side, an edge and a
/// section a fraction of the reach apart there, which converge to one node a little further on.
/// The mean offset is the area between two of them over the chord, and the same however the
/// window cuts them. `None` where two tied ways end at different nodes, a chord is shorter than the
/// reach, or two tied ways lie alike.
fn beside_to_one_node(
    graph: &Graph,
    node: usize,
    all: &[(usize, bool, Heading)],
    pairs: &[(usize, usize)],
) -> Option<Reordered> {
    let far = |k: usize| {
        let (i, forward, _) = all[k];
        graph.items[i].nodes[usize::from(forward)]
    };
    if pairs
        .iter()
        .any(|&(a, b)| far(a) != far(b) || far(a) == node)
    {
        return None;
    }
    let at = graph.nodes[node].uv;
    let tied = pairs
        .iter()
        .flat_map(|&(a, b)| [a, b])
        .collect::<HashSet<_>>();
    // Each tied way's mean offset to the left of the chord from the node to its far node.
    let mut offsets = HashMap::new();
    for &k in &tied {
        let chord = graph.nodes[far(k)].uv - at;
        let length = chord.length();
        if length <= graph.nodes[node].reach {
            return None;
        }
        let direction = chord / length;
        let (i, forward, _) = all[k];
        let item = &graph.items[i];
        let (from, to) = match forward {
            true => (item.from, item.to),
            false => (item.to, item.from),
        };
        let mean = (0..WAY_SAMPLES)
            .map(|j| {
                let t = from + (to - from) * (j as f64 + 0.5) / WAY_SAMPLES as f64;
                direction.perp_dot(item.point(t) - at)
            })
            .sum::<f64>()
            / WAY_SAMPLES as f64;
        offsets.insert(k, (angle(chord), mean / length));
    }
    if pairs.iter().any(|&(a, b)| offsets[&a].1 == offsets[&b].1) {
        return None;
    }
    let mut beside = all
        .iter()
        .enumerate()
        .map(|(k, &(i, forward, heading))| match offsets.get(&k) {
            Some(&(chord, offset)) => (
                i,
                forward,
                Heading {
                    angle: chord + offset,
                    turn: 0.,
                    tie: 0.,
                    lateral: 0.,
                    ..heading
                },
            ),
            None => (i, forward, heading),
        })
        .collect::<Vec<_>>();
    let back = beside.pop()?.2;
    Some((beside, back))
}

/// [`untied`]'s ways, where tied ways stay within the node's reach of each other along the
/// shortest of them, whose far end is `length` from its start, further than that reach, and each
/// two turn at different rates: each tied way headed along its chord over `length`, from its angle
/// and turn, `angle + turn * length / 2`. How far apart two ways are at the end of the shorter is
/// then `Δangle * length + Δturn * length² / 2`, so their angles order them where they leave at a
/// small angle, though they turn the other way a little (a fitted section beside an edge it leaves
/// at a small real angle), and their turns where they leave at one angle. `None` where two tied
/// ways turn alike: their laterals and ranks order them.
fn bent_apart(
    all: &[(usize, bool, Heading)],
    pairs: &[(usize, usize)],
    length: f64,
) -> Option<Reordered> {
    if pairs
        .iter()
        .any(|&(a, b)| (all[a].2.turn - all[b].2.turn).abs() <= EQUAL_TURN)
    {
        return None;
    }
    let tied = pairs
        .iter()
        .flat_map(|&(a, b)| [a, b])
        .collect::<HashSet<_>>();
    let mut bent = all
        .iter()
        .enumerate()
        .map(|(k, &(i, forward, heading))| match tied.contains(&k) {
            true => (
                i,
                forward,
                Heading {
                    angle: heading.angle + heading.turn * length / 2.,
                    turn: 0.,
                    tie: 0.,
                    ..heading
                },
            ),
            false => (i, forward, heading),
        })
        .collect::<Vec<_>>();
    let back = bent.pop()?.2;
    Some((bent, back))
}

/// Whether the cycle is two sections along the same curve, one each way, or a section and an edge
/// within its ends' reach of each other: it has no area.
fn is_sliver(graph: &Graph, cycle: &[(usize, bool)]) -> bool {
    let [(a, _), (b, _)] = cycle else {
        return false;
    };
    let (a, b) = (&graph.items[*a], &graph.items[*b]);
    let sections = [a, b]
        .iter()
        .filter(|i| matches!(i.kind, ItemKind::Section(..)))
        .count();
    let ends = a.nodes == b.nodes || a.nodes == [b.nodes[1], b.nodes[0]];
    // A section along an edge is within the reach of its ends of it.
    let reach = match sections {
        2 => 0.,
        1 => graph.nodes[a.nodes[0]]
            .reach
            .max(graph.nodes[a.nodes[1]].reach),
        _ => return false,
    };
    ends && {
        let [ca, cb] = [a, b].map(Item::chords);
        graph.runs_within((a, &ca), (b, &cb), reach) && graph.runs_within((b, &cb), (a, &ca), reach)
    }
}

/// Whether the cycle is two edges between the same nodes within their own `reaches` of each other:
/// a region of the face narrower than reach.
fn is_narrow(graph: &Graph, cycle: &[(usize, bool)], reaches: &[f64]) -> bool {
    let &[(i, _), (j, _)] = cycle else {
        return false;
    };
    let (a, b) = (&graph.items[i], &graph.items[j]);
    let edges = [a, b]
        .iter()
        .all(|item| matches!(item.kind, ItemKind::Edge(..)));
    let ends = a.nodes == b.nodes || a.nodes == [b.nodes[1], b.nodes[0]];
    let reach = reaches[i].max(reaches[j]);
    edges && ends && {
        let [ca, cb] = [a, b].map(Item::chords);
        graph.runs_within((a, &ca), (b, &cb), reach) && graph.runs_within((b, &cb), (a, &ca), reach)
    }
}

/// The cycles as a domain of their exact pcurves, in the window.
fn domain(graph: &Graph, cycles: &[&[(usize, bool)]]) -> Result<Domain, OpError> {
    let coedge = |&(i, forward): &(usize, bool)| {
        let item = &graph.items[i];
        let (a, b) = item.chart_ends();
        let (start, end) = match forward {
            true => (a, b),
            false => (b, a),
        };
        let pcurve = item.pcurve();
        let node = item.nodes[usize::from(!forward)];
        Ok::<_, OpError>(DomainCoedge {
            kind: CoedgeKind::Edge {
                edge: golf_core::geometry::EdgeId(i as u64),
                reversed: end < start,
                range: Some((Umm(start.min(end)), Umm(start.max(end)))),
            },
            pcurve: pcurve
                .translated(item.shift)
                .map_err(golf_core::geometry::GeometryError::from)?,
            start: DomainCovertex {
                uv: graph.nodes[node].uv,
                vertex: None,
            },
        })
    };
    Ok(Domain::new(
        cycles
            .iter()
            .map(|cycle| {
                Ok::<_, OpError>(DomainLoop {
                    kind: LoopKind::Outer,
                    coedges: cycle.iter().map(coedge).collect::<Result<_, _>>()?,
                })
            })
            .collect::<Result<_, _>>()?,
    ))
}

/// The outer boundary that holds `hole`: of those, in `around`, holding a point halfway along one
/// of its items, the one inside the most of the others.
fn owner(
    graph: &Graph,
    cycles: &[Vec<(usize, bool)>],
    outers: &[usize],
    around: &[Domain],
    hole: &[(usize, bool)],
) -> Option<usize> {
    let holds = |k: usize, p: Point2| around[k].locate(UVmm(p), graph.epsilon) == Location::Inside;
    // Points along each item at `OWNER_SHARES`: a hole can touch the outer boundary around it at
    // points, as a closed edge can where it starts and halfway round.
    let on = |cycle: &[(usize, bool)]| {
        cycle
            .iter()
            .flat_map(|&(i, _)| {
                let item = &graph.items[i];
                let (a, b) = item.chart_ends();
                OWNER_SHARES.map(|f| item.point(a + (b - a) * f))
            })
            .collect::<Vec<_>>()
    };
    on(hole).into_iter().find_map(|p| {
        let holding = (0..outers.len())
            .filter(|&k| holds(k, p))
            .collect::<Vec<_>>();
        holding.iter().copied().max_by_key(|&k| {
            let points = on(&cycles[outers[k]]);
            holding
                .iter()
                .filter(|&&j| j != k && points.iter().any(|&q| holds(j, q)))
                .count()
        })
    })
}

/// A point inside `region` that is [`CLEAR`] times each nearby curve's reach from it on the
/// surface, or else the one furthest from the curves for their reaches where at least
/// [`LEAST_CLEAR`] times. With `nearest`, a tolerance, the least is instead that far from the
/// loosest curve's reach. `region`'s coedges are the items of `cycles`, with `reaches`.
fn interior(
    graph: &Graph,
    cycles: &[&[(usize, bool)]],
    region: &Domain,
    reaches: &[f64],
    stretch: &impl Fn(Point2) -> f64,
    nearest: Option<f64>,
) -> Option<Point2> {
    // `domain` names each coedge by the item it runs along.
    let item = |(l, c): (usize, usize)| match region.loops()[l].coedges[c].kind {
        CoedgeKind::Edge { edge, .. } => Some(edge.0 as usize),
        CoedgeKind::Limit(_) => None,
    };
    let loosest = region
        .loops()
        .iter()
        .enumerate()
        .flat_map(|(l, lp)| (0..lp.coedges.len()).map(move |c| (l, c)))
        .filter_map(|c| item(c).map(|i| reaches[i]))
        .fold(0., f64::max);
    // How many times its reach `p` is from the curve nearest it for that, up to `CLEAR`.
    let clearance = |p: Point2| {
        let s = stretch(p);
        let Some(radius) = rounding::to_uv(CLEAR * loosest, s) else {
            return 0.;
        };
        region
            .coedges_near(UVmm(p), rounding::with_gap(radius, rounding::size_of([p])))
            .into_iter()
            .filter_map(|(c, distance)| Some(distance * s / reaches[item(c)?]))
            .fold(CLEAR, f64::min)
    };
    let limit = |i: usize| matches!(graph.items[i].kind, ItemKind::Limit(_));
    // From the middle of each item into the region, the window's sides last.
    let starts = || {
        let items = cycles.iter().copied().flatten();
        items
            .clone()
            .filter(|&&(i, _)| !limit(i))
            .chain(items.filter(|&&(i, _)| limit(i)))
            .filter_map(|&(i, forward)| {
                let (_, from, into) = graph.items[i].middle(forward);
                Some((from, into?))
            })
    };
    let turned = starts().flat_map(|(from, d)| [TURN, -TURN].map(|angle| (from, turned(d, angle))));
    // The middle of the widest stretch of a line across an item, at a right angle to it, then
    // `TURN` either side.
    let mut best: Option<(f64, Point2)> = None;
    for (from, d) in starts().chain(turned) {
        let Some((p, _)) = region.widest_along(UVmm(from), d) else {
            continue;
        };
        let clear = clearance(p.0);
        if clear >= CLEAR {
            return Some(p.0);
        }
        if best.is_none_or(|(b, _)| clear > b) {
            best = Some((clear, p.0));
        }
    }
    // With `nearest`, a tolerance: the point need only be that far from the loosest curve's reach.
    let least = nearest.map_or(LEAST_CLEAR, |tolerance| tolerance / loosest);
    best.filter(|&(clear, _)| clear >= least).map(|(_, p)| p)
}

/// Points inside `domain`, in its parameters: the middle of the widest stretch inside it of the
/// line across the middle of each coedge, at a right angle to the coedge and [`TURN`] either side.
pub(crate) fn points_inside(domain: &Domain) -> impl Iterator<Item = Point2> + '_ {
    domain
        .loops()
        .iter()
        .flat_map(|l| &l.coedges)
        .flat_map(|coedge| {
            let (from, to) = coedge.ends();
            let u = Umm((from.0 + to.0) / 2.);
            let (from, along) = (coedge.pcurve.point(u).0, coedge.pcurve.tangent(u));
            let across = Vector2::new(-along.y, along.x);
            [0., TURN, -TURN].map(|angle| (from, turned(across, angle)))
        })
        .filter_map(|(from, d)| domain.widest_along(UVmm(from), d).map(|(p, _)| p.0))
}

/// `d` turned anticlockwise by `angle`.
fn turned(d: Vector2, angle: f64) -> Vector2 {
    let (cos, sin) = (real::cos(angle), real::sin(angle));
    Vector2::new(cos * d.x - sin * d.y, sin * d.x + cos * d.y)
}

/// The range of a piece's curve, and whether it is closed, so that it wraps from its end to its
/// start.
fn curve_range(
    operands: [&Part; 2],
    found: &Found,
    kind: &PieceKind,
) -> Option<((f64, f64), bool)> {
    match kind {
        PieceKind::Edge(e) => {
            let rec = operands[e.0].edge_record(e.1).ok()?;
            let [a, b] = rec.ends();
            Some(((rec.range().0.0, rec.range().1.0), a == b))
        }
        PieceKind::Section(i) => {
            let s = &found.sections[*i];
            Some((s.range, s.closed))
        }
    }
}

/// Whether `b` carries on from `a` along the same curve: from where it ends, or across a closed
/// curve's wrap. The amount to add to `b`'s parameters to carry on from `a`'s.
fn carries_on(operands: [&Part; 2], found: &Found, a: &Piece, b: &Piece) -> Option<f64> {
    if !same_curve(&a.kind, &b.kind) {
        return None;
    }
    let near = |x: f64, y: f64| (x - y).abs() <= Tolerances::same_parameter(x.abs().max(y.abs()));
    if near(a.to, b.from) {
        return Some(0.);
    }
    let ((lo, hi), closed) = curve_range(operands, found, &a.kind)?;
    let period = hi - lo;
    match closed {
        true if near(a.to - period, b.from) => Some(period),
        true if near(a.to + period, b.from) => Some(-period),
        _ => None,
    }
}

/// The point at a piece's parameter `t`: a vertex, a split point or a section's end, where there
/// is one.
fn piece_vertex(operands: [&Part; 2], found: &Found, kind: &PieceKind, t: f64) -> Option<usize> {
    let ((lo, hi), _) = curve_range(operands, found, kind)?;
    let period = hi - lo;
    // A closed curve's parameter carried past its range.
    let t = match t > hi + Tolerances::same_parameter(period) {
        true => t - period,
        false => match t < lo - Tolerances::same_parameter(period) {
            true => t + period,
            false => t,
        },
    };
    match kind {
        PieceKind::Edge(e) => found.point_at(operands.map(|part| part.view()), *e, t),
        PieceKind::Section(i) => {
            let s = &found.sections[*i];
            let near = |x: f64| (t - x).abs() <= Tolerances::same_parameter(x);
            match (near(s.range.0), near(s.range.1), &s.curve) {
                (true, _, _) => Some(s.ends[0]),
                (_, true, _) => Some(s.ends[1]),
                // A section along an edge is cut where the edge is split.
                (_, _, SectionCurve::Edge(e)) => {
                    found.point_at(operands.map(|part| part.view()), *e, t)
                }
                _ => None,
            }
        }
    }
}

/// The loops of the cycles of one region in the face's own sense: their items other than the
/// window's sides, the pieces of a curve that cross them joined, split where they close.
fn body_loops(
    graph: &Graph,
    cycles: &[&[(usize, bool)]],
    operands: [&Part; 2],
    found: &Found,
    flip: bool,
) -> Result<Vec<Vec<Piece>>, OpError> {
    let mut pieces = Vec::new();
    // Each piece's next in its own cycle, its cycle, and whether a side of the window comes before
    // and after it.
    let mut next = Vec::new();
    let mut sides = Vec::new();
    for (c, cycle) in cycles.iter().enumerate() {
        let first = pieces.len();
        for (piece, before, after) in cycle_pieces(graph, cycle) {
            pieces.push(piece);
            sides.push((c, before, after));
        }
        let count = pieces.len() - first;
        next.extend((0..count).map(|k| first + (k + 1) % count));
    }
    // A piece ending at a point on a side of the window carries on from the piece starting at that
    // point after a side, in another cycle where there is one.
    for i in 0..pieces.len() {
        let (cycle, _, after) = sides[i];
        let Some(v) = after
            .then(|| piece_vertex(operands, found, &pieces[i].kind, pieces[i].to))
            .flatten()
        else {
            continue;
        };
        let starts = (0..pieces.len())
            .filter(|&j| {
                sides[j].1
                    && piece_vertex(operands, found, &pieces[j].kind, pieces[j].from) == Some(v)
            })
            .collect::<Vec<_>>();
        if let Some(&j) = starts
            .iter()
            .find(|&&j| sides[j].0 != cycle)
            .or(starts.first())
        {
            next[i] = j;
        }
    }
    body_loops_of(pieces, &next, operands, found, flip)
}

/// Whether a curve bounding cycle `a` crosses a side of the window at no point of the result,
/// turning there to the next item of `a` rather than running along the side, and carries on in `b`
/// after it, where `b` turns to it there too.
fn crosses_into(
    graph: &Graph,
    operands: [&Part; 2],
    found: &Found,
    a: &[(usize, bool)],
    b: &[(usize, bool)],
) -> bool {
    let (from, to) = (cycle_pieces(graph, a), cycle_pieces(graph, b));
    from.iter()
        .filter(|(p, _, after)| !after && piece_vertex(operands, found, &p.kind, p.to).is_none())
        .any(|(p, ..)| {
            to.iter()
                .any(|(q, before, _)| !before && carries_on(operands, found, p, q).is_some())
        })
}

/// The cycle's items other than the window's sides, as pieces in the cycle's direction, each with
/// whether a side of the window comes before it and after it.
fn cycle_pieces(graph: &Graph, cycle: &[(usize, bool)]) -> Vec<(Piece, bool, bool)> {
    let limit = |k: usize| {
        matches!(
            graph.items[cycle[k % cycle.len()].0].kind,
            ItemKind::Limit(_)
        )
    };
    let mut pieces = Vec::new();
    for (k, &(i, forward)) in cycle.iter().enumerate() {
        let item = &graph.items[i];
        let (from, to) = match forward {
            true => (item.from, item.to),
            false => (item.to, item.from),
        };
        let piece = match &item.kind {
            ItemKind::Limit(_) => continue,
            ItemKind::Edge(e, p) => Piece {
                kind: PieceKind::Edge(*e),
                from,
                to,
                pcurve: p.clone(),
            },
            ItemKind::Section(s, p) => Piece {
                kind: PieceKind::Section(*s),
                from,
                to,
                pcurve: p.clone(),
            },
        };
        pieces.push((piece, limit(k + cycle.len() - 1), limit(k + 1)));
    }
    pieces
}

/// Loops from pieces, each followed by `next` where it ends at a point where curves meet, and by
/// the piece of the same curve carrying on from it after a side of the window otherwise.
fn body_loops_of(
    pieces: Vec<Piece>,
    next: &[usize],
    operands: [&Part; 2],
    found: &Found,
    flip: bool,
) -> Result<Vec<Vec<Piece>>, OpError> {
    let n = pieces.len();
    let ends = pieces
        .iter()
        .map(|p| piece_vertex(operands, found, &p.kind, p.to))
        .collect::<Vec<_>>();
    // What follows each piece: the next in the cycle after a point where curves meet, and the
    // piece of the same curve carrying on from it after a side of the window, with the shift to
    // its parameters.
    let follows = (0..n)
        .map(|i| match ends[i] {
            Some(_) => Some((next[i], None)),
            None => (0..n)
                .filter(|&j| j != i)
                .find_map(|j| {
                    carries_on(operands, found, &pieces[i], &pieces[j]).map(|s| (j, Some(s)))
                })
                .or_else(|| {
                    carries_on(operands, found, &pieces[i], &pieces[i]).map(|s| (i, Some(s)))
                }),
        })
        .collect::<Vec<_>>();
    // Each loop followed from a piece not yet used. Pieces joined past a side of the window are
    // one piece: `carry` is how far the current piece's parameters are shifted to carry on from
    // the loop's last piece.
    let mut used = vec![false; n];
    let mut loops = Vec::new();
    for first in 0..n {
        if used[first] {
            continue;
        }
        let mut l: Vec<Piece> = Vec::new();
        let (mut i, mut carry) = (first, None);
        loop {
            if used[i] {
                if let (true, Some(shift), true) = (i == first, carry, l.len() > 1)
                    && let Some(last) = l.pop()
                {
                    l[0].from = last.from - shift;
                }
                break;
            }
            used[i] = true;
            match (carry, l.last_mut()) {
                (Some(shift), Some(last)) => last.to = pieces[i].to + shift,
                _ => l.push(pieces[i].clone()),
            }
            match follows[i] {
                Some((j, Some(shift))) => {
                    carry = Some(carry.unwrap_or(0.) + shift);
                    i = j;
                }
                Some((j, None)) => {
                    carry = None;
                    i = j;
                }
                None => break,
            }
        }
        loops.push(l);
    }
    Ok(loops
        .into_iter()
        .map(|l| match flip {
            false => l,
            true => l
                .into_iter()
                .rev()
                .map(|p| Piece {
                    from: p.to,
                    to: p.from,
                    ..p
                })
                .collect(),
        })
        .collect())
}

fn same_curve(a: &PieceKind, b: &PieceKind) -> bool {
    match (a, b) {
        (PieceKind::Edge(x), PieceKind::Edge(y)) => x == y,
        (PieceKind::Section(x), PieceKind::Section(y)) => x == y,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_PI_2;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;

    use super::*;

    /// A graph of the window's sides from node to node, each crossed one way.
    fn graph(points: &[Point2], items: &[[usize; 2]]) -> Graph<'static> {
        let pcurve = Arc::new(Pcurve::new(
            Curve::Line(Line::new(1.).expect("a line of length 1 is valid")),
            golf_spaces::Rigid::IDENTITY,
        ));
        let mut g = Graph::new(1e-5, None);
        g.nodes = points
            .iter()
            .map(|&uv| Node {
                uv,
                vertex: None,
                reach: 0.,
            })
            .collect();
        g.items = items
            .iter()
            .map(|&[a, b]| Item {
                kind: ItemKind::Limit(pcurve.clone()),
                from: 0.,
                to: 1.,
                shift: Vector2::ZERO,
                headings: [(a, b), (b, a)].map(|(p, q)| Heading {
                    angle: angle(points[q] - points[p]),
                    turn: 0.,
                    tie: TANGENT_TIE,
                    lateral: 0.,
                    rank: 0.,
                }),
                nodes: [a, b],
                both: false,
            })
            .collect();
        g
    }

    #[test]
    fn a_walk_that_does_not_come_back_to_its_start_is_not_a_cycle() {
        let p = [Point2::ZERO, Point2::new(1., 0.), Point2::new(0., 1.)];
        assert_eq!(
            trace(&graph(&p, &[[0, 1], [1, 2], [2, 0]])).map(|(c, _)| c),
            Some(vec![vec![(0, true), (1, true), (2, true)]])
        );
        assert_eq!(trace(&graph(&p, &[[0, 1], [1, 2]])), None);
    }

    #[test]
    fn curves_along_each_other_are_in_the_same_order_at_both_ends() {
        // Two squares side by side, and between them two sections along the same line from
        // (1, 0) to (1, 1), each crossed both ways, as where two edges of an operand lie along each
        // other. Each square is a cycle, and the two sections a cycle with no area between them.
        let p = [(0., 0.), (1., 0.), (2., 0.), (2., 1.), (1., 1.), (0., 1.)]
            .map(|(x, y)| Point2::new(x, y));
        let mut g = graph(
            &p,
            &[
                [0, 1],
                [1, 2],
                [2, 3],
                [3, 4],
                [4, 5],
                [5, 0],
                [1, 4],
                [1, 4],
            ],
        );
        g.items[6].both = true;
        g.items[7].both = true;
        let (cycles, _) = trace(&g).expect("the regions close");
        let mut sorted = cycles
            .iter()
            .map(|c| {
                let mut items = c.iter().map(|&(i, _)| i).collect::<Vec<_>>();
                items.sort();
                items
            })
            .collect::<Vec<_>>();
        sorted.sort();
        assert_eq!(sorted, [vec![0, 4, 5, 7], vec![1, 2, 3, 6], vec![6, 7]]);
    }

    /// How far an answer may be from its closed form, by rounding.
    const ROUNDING: f64 = 1e-12;

    #[test]
    fn a_circle_turns_left_forwards_and_right_back_and_a_polyline_runs_along_its_sides() {
        let circle = Pcurve::new(
            Curve::Circle(golf_core::geometry::Circle::full(2.).expect("a positive radius")),
            golf_spaces::Rigid::IDENTITY,
        );
        // From (2, 0) anticlockwise half way round to (-2, 0), and back.
        let [start, end] = Heading::of(&circle, 0., circle.span() / 2.);
        let near = |h: Heading, angle: f64, turn: f64| {
            (h.angle - angle).abs() <= ROUNDING && (h.turn - turn).abs() <= ROUNDING
        };
        assert!(near(start, FRAC_PI_2, 0.5), "{start:?}");
        assert!(near(end, FRAC_PI_2, -0.5), "{end:?}");
        // A polyline has no second derivative: its headings come from its first and last sides.
        let corner = Pcurve::new(
            Curve::Polyline(
                golf_core::geometry::Polyline::new(vec![
                    Point2::ZERO,
                    Point2::new(1., 0.),
                    Point2::new(1., 1.),
                ])
                .expect("the corners are apart"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let [start, end] = Heading::of(&corner, 0., corner.span());
        assert!(near(start, 0., 0.), "{start:?}");
        assert!(near(end, -FRAC_PI_2, 0.), "{end:?}");
    }

    #[test]
    fn a_piece_ending_at_a_corner_leaves_it_along_itself() {
        // Along x to (1, 0), then up to (1, 1): a corner at u = 1, a NURBS's knot or a polyline's
        // corner.
        let points = vec![Point2::ZERO, Point2::new(1., 0.), Point2::new(1., 1.)];
        let nurbs = golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 2., 2.], 1, false)
                .expect("valid knots"),
            points.clone(),
            None,
        )
        .expect("three points make two sides");
        let curves = [
            Curve::Nurbs(golf_core::geometry::NurbsCurve::new(nurbs).expect("starts at zero")),
            Curve::Polyline(
                golf_core::geometry::Polyline::new(points).expect("the sides have length"),
            ),
        ];
        for curve in curves {
            let pcurve = Pcurve::new(curve, golf_spaces::Rigid::IDENTITY);
            // Back from the corner it runs west, at an angle of PI or -PI.
            let [start, end] = Heading::of(&pcurve, 0., 1.);
            assert_eq!(
                (start.angle, end.angle.abs()),
                (0., PI),
                "{:?}",
                pcurve.curve()
            );
            let [start, end] = Heading::of(&pcurve, 1., 2.);
            assert_eq!(
                (start.angle, end.angle),
                (FRAC_PI_2, -FRAC_PI_2),
                "{:?}",
                pcurve.curve()
            );
        }
    }

    #[test]
    fn ways_out_along_the_way_back_are_ordered_by_how_they_turn() {
        let heading = |angle: f64, turn: f64| Heading {
            angle,
            turn,
            tie: TANGENT_TIE,
            lateral: 0.,
            rank: 0.,
        };
        // The way back runs east, straight.
        let back = heading(0., 0.);
        let right = heading(0., -1.);
        // Turning right, but a fitted tangent's noise puts it a little left of east.
        let right_by_noise = heading(1e-6, -0.5);
        let south = heading(-FRAC_PI_2, 0.);
        let left = heading(0., 1.);
        let along = heading(0., 0.);
        let mut ways = vec![along, left, south, right_by_noise, right];
        ways.sort_by(|a, b| a.clockwise_order(*b, back, 0.));
        assert_eq!(ways, vec![right_by_noise, right, south, left, along]);
    }

    #[test]
    fn exact_curves_at_a_small_angle_that_cross_within_the_reach_are_ordered_by_turn() {
        let heading = |angle: f64, turn: f64| Heading {
            angle,
            turn,
            tie: EXACT_TANGENT_TIE,
            lateral: 0.,
            rank: 0.,
        };
        let reach = 2e-6;
        // The way back is an arc of radius 8 leaving a little anticlockwise of east, as an arc
        // through rounded points does, and turning right; a line runs east from its end. The arc
        // turns across the line before they are `reach` apart, so the line, which turns left of
        // the arc, comes last.
        let back = heading(1.2e-6, -0.125);
        let east = heading(0., 0.);
        let west = heading(PI, 0.);
        let mut ways = vec![east, west];
        ways.sort_by(|a, b| a.clockwise_order(*b, back, reach));
        assert_eq!(ways, vec![west, east]);
        // Two lines at the same small angle do not cross: the angle orders them.
        let back = heading(1.2e-6, 0.);
        let mut ways = vec![west, east];
        ways.sort_by(|a, b| a.clockwise_order(*b, back, reach));
        assert_eq!(ways, vec![east, west]);
        // Two arcs that both leave along a straight way back and turn right from it, at an angle
        // too wide for them to cross within the reach, are ordered by the angle.
        let back = heading(0., 0.);
        let level = heading(0., -0.085);
        let below = heading(-1.8e-6, -0.0849998);
        let mut ways = vec![below, level];
        ways.sort_by(|a, b| a.clockwise_order(*b, back, reach));
        assert_eq!(ways, vec![level, below]);
    }

    #[test]
    fn a_fitted_endpoint_excursion_across_a_period_cut_is_merged_only_within_its_tolerance() {
        const TOLERANCE: f64 = 1e-9;
        for (excursion_span, expected) in [(1e-5, 1), (0.1, 2)] {
            for reverse in [false, true] {
                let mut points = vec![
                    Point2::ZERO,
                    Point2::new(-excursion_span / 2., 0.5),
                    Point2::new(1. - excursion_span, 1.),
                ];
                if reverse {
                    points.reverse();
                }
                let nurbs = golf_core::nurbs::Spline::new(
                    golf_core::nurbs::KnotVector::bezier(2).expect("quadratic knots are valid"),
                    points,
                    None,
                )
                .expect("three controls make a quadratic");
                let pcurve = Pcurve::new(
                    Curve::Nurbs(
                        golf_core::geometry::NurbsCurve::new(nurbs)
                            .expect("the curve starts at zero"),
                    ),
                    golf_spaces::Rigid::IDENTITY,
                );
                let section = Section {
                    curve: SectionCurve::Edge(OperandEdge(0, golf_core::part::EdgeKey::default())),
                    range: (0., 1.),
                    ends: [0, 1],
                    closed: false,
                    cuts: Vec::new(),
                    tolerance: TOLERANCE,
                    touching: false,
                    apart: None,
                };
                let pieces =
                    pieces_in_window(&section, &pcurve, Point2::ZERO, [Some(1.), None], TOLERANCE);
                assert_eq!(
                    pieces.len(),
                    expected,
                    "span {excursion_span}, reversed {reverse}"
                );
                assert_eq!(pieces[0].0, 0.);
                assert_eq!(pieces.last().expect("the section has a piece").1, 1.);
                if expected == 1 {
                    assert_eq!(pieces[0].2, Vector2::ZERO);
                }
            }
        }
    }

    #[test]
    fn a_blend_reaching_an_edge_at_a_small_angle_that_crosses_it_within_the_reach_is_inside() {
        let heading = |angle: f64, turn: f64, tie: f64| Heading {
            angle,
            turn,
            tie,
            lateral: 0.,
            rank: 0.,
        };
        // Arriving north along a straight edge, the way back is south. A blend of radius 2 meets the
        // edge there 1.14e-4 anticlockwise of it, outside the face, and turns right, back in. It is
        // never further outside than the square of the angle over twice its turn, far less than the
        // reach, so it is inside: the first way out clockwise, before the edge going on north.
        let reach = 9.5e-5;
        let back = heading(-FRAC_PI_2, 0., EXACT_TANGENT_TIE);
        let blend = heading(-FRAC_PI_2 + 1.14e-4, -0.5, TANGENT_TIE);
        let north = heading(FRAC_PI_2, 0., EXACT_TANGENT_TIE);
        let mut ways = vec![north, blend];
        ways.sort_by(|a, b| a.clockwise_order(*b, back, reach));
        assert_eq!(ways, vec![blend, north]);
    }

    #[test]
    fn two_edges_into_a_point_where_a_node_orders_them_the_wrong_way_bound_a_region() {
        // A face's outline: down its left side from (0, 10) to (0, 0), down and right to (5, -4.8),
        // on to a point at (5, -5), back up from it to (5, -4.8) and on up to (5, 10), and back
        // west. Its sides into the point are taken to meet at (5, -4.8), where they leave towards
        // the point the wrong way round: the one from the left runs to the right of the other. A
        // section runs from (0, 2) to (5, -4.8).
        let points = [
            Point2::new(0., 10.),
            Point2::new(0., 2.),
            Point2::new(0., 0.),
            Point2::new(5., -4.8),
            Point2::new(5., -5.),
            Point2::new(5., 10.),
        ];
        let pcurve = Arc::new(Pcurve::new(
            Curve::Line(Line::new(1.).expect("a line of length 1 is valid")),
            golf_spaces::Rigid::IDENTITY,
        ));
        let heading = |angle: f64| Heading {
            angle,
            turn: 0.,
            tie: EXACT_TANGENT_TIE,
            lateral: 0.,
            rank: 0.,
        };
        let item = |[a, b]: [usize; 2], section: bool, headings: Option<[f64; 2]>| Item {
            kind: match section {
                true => ItemKind::Section(0, pcurve.clone()),
                false => ItemKind::Edge(
                    OperandEdge(0, golf_core::part::EdgeKey::default()),
                    pcurve.clone(),
                ),
            },
            from: 0.,
            to: 1.,
            shift: Vector2::ZERO,
            headings: headings
                .unwrap_or([(a, b), (b, a)].map(|(p, q)| angle(points[q] - points[p])))
                .map(heading),
            nodes: [a, b],
            both: section,
        };
        let mut g = Graph::new(1e-5, None);
        g.nodes = points
            .iter()
            .map(|&uv| Node {
                uv,
                vertex: None,
                reach: 0.,
            })
            .collect();
        g.items = vec![
            item([0, 1], false, None),
            item([1, 2], false, None),
            item([2, 3], false, None),
            item([3, 4], false, Some([-FRAC_PI_2 + 0.095, FRAC_PI_2 + 0.095])),
            item([4, 3], false, Some([FRAC_PI_2, -FRAC_PI_2 - 0.0003])),
            item([3, 5], false, None),
            item([5, 0], false, None),
            item([1, 3], true, None),
        ];
        let (mut cycles, loose) = trace(&g).expect("the regions close");
        cycles.iter_mut().for_each(|c| c.sort());
        cycles.sort();
        assert_eq!(
            (cycles, loose),
            (
                vec![
                    vec![(0, true), (5, true), (6, true), (7, true)],
                    vec![(1, true), (2, true), (7, false)],
                    vec![(3, true), (4, true)],
                ],
                Vec::new()
            )
        );
    }

    /// A 10 square from the origin, its sides edges anticlockwise from (0, 0), and `sections`, each
    /// through its points with the parameter at each, and its two nodes, 0 to 3 the square's
    /// corners and 4 on to the points given after them.
    fn square_with(
        extra: &[Point2],
        sections: &[(&[Point2], &[f64], [usize; 2])],
    ) -> Graph<'static> {
        let corners = [
            Point2::new(0., 0.),
            Point2::new(10., 0.),
            Point2::new(10., 10.),
            Point2::new(0., 10.),
        ];
        let pcurve = |points: &[Point2], at: &[f64]| {
            let knots = [&[at[0]], at, &[at[at.len() - 1]]].concat();
            let nurbs = golf_core::nurbs::Spline::new(
                golf_core::nurbs::KnotVector::new(knots, 1, false).expect("valid knots"),
                points.to_vec(),
                None,
            )
            .expect("the points make sides");
            Arc::new(Pcurve::new(
                Curve::Nurbs(golf_core::geometry::NurbsCurve::new(nurbs).expect("starts at zero")),
                golf_spaces::Rigid::IDENTITY,
            ))
        };
        let item = |kind: ItemKind, from: f64, to: f64, nodes: [usize; 2], both: bool| {
            let headings = Heading::of(
                match &kind {
                    ItemKind::Edge(_, p) | ItemKind::Section(_, p) | ItemKind::Limit(p) => p,
                },
                from,
                to,
            );
            Item {
                kind,
                from,
                to,
                shift: Vector2::ZERO,
                headings,
                nodes,
                both,
            }
        };
        let mut g = Graph::new(1e-5, None);
        g.nodes = corners
            .iter()
            .chain(extra)
            .map(|&uv| Node {
                uv,
                vertex: None,
                reach: 0.,
            })
            .collect();
        g.items = (0..4)
            .map(|i| {
                let edge = ItemKind::Edge(
                    OperandEdge(0, golf_core::part::EdgeKey::default()),
                    pcurve(&[corners[i], corners[(i + 1) % 4]], &[0., 10.]),
                );
                item(edge, 0., 10., [i, (i + 1) % 4], false)
            })
            .chain(
                sections
                    .iter()
                    .enumerate()
                    .map(|(k, &(points, at, nodes))| {
                        let section = ItemKind::Section(k, pcurve(points, at));
                        item(section, at[0], at[at.len() - 1], nodes, true)
                    }),
            )
            .collect();
        g
    }

    #[test]
    fn a_section_over_an_edge_between_its_nodes_is_left_out_however_it_is_parametrised() {
        // Along the bottom side, a tenth of the way in halfway along its parameter.
        let along = [
            Point2::new(0., 0.),
            Point2::new(1., 0.),
            Point2::new(10., 0.),
        ];
        let g = square_with(&[], &[(&along, &[0., 5., 10.], [0, 1])]);
        let (cycles, loose) = trace(&g).expect("the square closes");
        assert_eq!(
            (cycles, loose),
            (
                vec![vec![(0, true), (1, true), (2, true), (3, true)]],
                Vec::new()
            )
        );
    }

    #[test]
    fn the_pieces_of_a_section_over_an_edge_split_where_the_edge_is_not_are_left_out() {
        // Along the bottom side in two pieces, split at (4, 0).
        let first = [Point2::new(0., 0.), Point2::new(4., 0.)];
        let second = [Point2::new(4., 0.), Point2::new(10., 0.)];
        let g = square_with(
            &[Point2::new(4., 0.)],
            &[(&first, &[0., 4.], [0, 4]), (&second, &[4., 10.], [4, 1])],
        );
        let (cycles, loose) = trace(&g).expect("the square closes");
        assert_eq!(
            (cycles, loose),
            (
                vec![vec![(0, true), (1, true), (2, true), (3, true)]],
                Vec::new()
            )
        );
    }

    #[test]
    fn a_section_that_converges_on_a_boundary_from_a_displaced_end_closes() {
        let points = [Point2::new(0., 0.0006), Point2::new(10., 0.)];
        let g = square_with(&[], &[(&points, &[0., 10.], [0, 1])]);
        let (cycles, loose) = trace(&g).expect("the strip closes");
        assert_eq!(cycles.len(), 2);
        assert!(loose.is_empty());
    }

    #[test]
    fn sections_near_an_edge_are_kept_when_the_chain_leaves_it() {
        let first = [Point2::new(0., 0.), Point2::new(4., 0.05)];
        let second = [first[1], Point2::new(8., 0.05)];
        let third = [second[1], Point2::new(10., 10.)];
        let mut g = square_with(
            &[first[1], second[1]],
            &[
                (&first, &[0., 4.], [0, 4]),
                (&second, &[0., 4.], [4, 5]),
                (&third, &[0., 10.], [5, 2]),
            ],
        );
        g.nodes.iter_mut().for_each(|n| n.reach = 0.1);
        let (cycles, loose) = trace(&g).expect("both regions close");
        assert_eq!(cycles.len(), 2);
        assert_eq!(loose, Vec::new());
        for section in 4..7 {
            assert_eq!(
                cycles
                    .iter()
                    .flatten()
                    .filter(|(i, _)| *i == section)
                    .count(),
                2
            );
        }
    }

    #[test]
    fn a_planar_corner_connects_both_sides_beyond_the_short_edges_reach() {
        let plane = Surface::Plane(golf_core::geometry::Plane);
        let mut graph = Graph::new(0.00008, Some(&plane));
        let corner = DomainCovertex {
            uv: Point2::ZERO,
            vertex: Some(golf_core::geometry::VertexId(1)),
        };
        let gap = Point2::new(0.0003, 0.);
        let reach = 0.0001;
        let incoming = graph.boundary_node(gap, Some(1), reach, Some(corner));
        let outgoing = graph.boundary_node(Point2::ZERO, Some(1), reach, Some(corner));
        assert_eq!(incoming, outgoing);
        assert_eq!(graph.nodes[incoming].uv, corner.uv);
        assert_eq!(graph.node(gap, Some(1), reach), incoming);
        // An interior split at the same coordinates as the displaced end stays separate.
        assert_ne!(graph.boundary_node(gap, Some(2), reach, None), incoming);
    }

    #[test]
    fn corners_made_one_at_a_cylinders_seam_stay_on_their_own_sides_of_the_window() {
        // Two corners 0.0001 apart along the axis, made one, at u = 0 and u = 2π: one place on
        // the cylinder, but on the window's two sides.
        let cylinder =
            Surface::Cylinder(golf_core::geometry::Cylinder::new(1.).expect("unit radius"));
        let mut points =
            super::super::sections::Points::new(Tolerances::new(golf_core::part::BASE_TOLERANCE));
        let a = points.id(Point3::X);
        let b = points.id(Point3::new(1., 0., 0.0001));
        points.join_into(b, a);
        let corners = HashSet::from([a, b]);
        let mut graph = Graph::new(1e-6, Some(&cylinder));
        graph.points = Some(&points);
        graph.corners = Some(&corners);
        let low = graph.node(Point2::ZERO, Some(a), 0.001);
        let high = graph.node(Point2::new(TAU, 0.0001), Some(b), 0.001);
        let near = graph.node(Point2::new(0., 0.0001), Some(b), 0.001);
        assert_eq!((low, high, near), (0, 1, 0));
        let none = HashSet::new();
        for (first, last) in [(a, b), (b, a)] {
            let mut graph = Graph::new(1e-6, Some(&cylinder));
            graph.points = Some(&points);
            graph.corners = Some(&none);
            assert_eq!(graph.node(Point2::ZERO, Some(first), 0.), 0);
            assert_eq!(graph.node(Point2::new(0., 0.0001), Some(last), 0.), 0);
            assert_eq!(graph.node(Point2::new(TAU, 0.0001), Some(last), 0.), 1);
        }
    }

    /// A section from the square's corner (0, 0) to (10, 0) through `points`, each at its x as
    /// its parameter.
    fn bowed(points: &[(f64, f64)]) -> Graph<'static> {
        let points = points
            .iter()
            .map(|&(x, y)| Point2::new(x, y))
            .collect::<Vec<_>>();
        let at = points.iter().map(|p| p.x).collect::<Vec<_>>();
        square_with(&[], &[(&points, &at, [0, 1])])
    }

    #[test]
    fn a_section_between_two_corners_that_bows_away_from_their_side_cuts_the_square() {
        // Its middle is on the side, the rest 2 from it.
        let graph = bowed(&[(0., 0.), (2.5, 2.), (5., 1e-6), (7.5, 2.), (10., 0.)]);
        let (cycles, loose) = trace(&graph).expect("the regions close");
        assert_eq!((cycles.len(), loose), (2, Vec::new()));
    }

    #[test]
    fn a_section_along_a_side_but_for_a_narrow_spike_cuts_the_square() {
        // Within 1e-6 of the bottom side but for a spike 2 high over x from 4.75 to 4.93: not
        // over the side, however far apart the points looked at along it are.
        let graph = bowed(&[(0., 0.), (4.75, 1e-6), (4.84, 2.), (4.93, 1e-6), (10., 0.)]);
        let (cycles, loose) = trace(&graph).expect("the regions close");
        assert_eq!((cycles.len(), loose), (2, Vec::new()));
    }

    #[test]
    fn a_section_near_a_side_in_the_parameters_but_not_on_the_surface_cuts_the_square() {
        // A flat patch whose parameters, 0 to 10, run 100 times as far on it, and nodes that
        // reach 0.001 on it. The section is 0.0005 from the bottom side in the parameters: 0.05
        // on the patch.
        let corners = [(0., 0.), (0., 1000.), (1000., 0.), (1000., 1000.)]
            .map(|(x, y)| Point3::new(x, y, 0.))
            .to_vec();
        let knots =
            || golf_core::nurbs::KnotVector::new(vec![0., 0., 10., 10.], 1, false).expect("valid");
        let patch = Surface::Nurbs(golf_core::geometry::NurbsSurface::new(
            golf_core::nurbs::SplineSurface::new(knots(), knots(), corners, None)
                .expect("a flat patch"),
        ));
        let mut graph = bowed(&[(0., 0.), (5., 0.0005), (10., 0.)]);
        graph.epsilon = 1e-6;
        graph.surface = Some(&patch);
        graph.nodes.iter_mut().for_each(|n| n.reach = 0.001);
        let (cycles, loose) = trace(&graph).expect("the regions close");
        assert_eq!((cycles.len(), loose), (2, Vec::new()));
    }

    #[test]
    fn shifted_pcurve_heading_and_chords_respect_origin() {
        let poly = golf_core::geometry::Polyline::new(vec![
            Point2::new(0., 0.),
            Point2::new(1., 0.),
            Point2::new(1., 1.),
        ])
        .expect("corner polyline");
        let origin = 10.;
        let pcurve = Pcurve::at_origin(Curve::Polyline(poly), golf_spaces::Rigid::IDENTITY, origin)
            .expect("valid shifted pcurve");
        const ANGLE_ROUNDING: f64 = 1e-9;
        // Heading leaving the corner at u = origin + 1 towards origin uses the incoming segment.
        let [start, end] = Heading::of(&pcurve, origin, origin + 1.);
        assert!((start.angle - 0.).abs() <= ANGLE_ROUNDING);
        assert!((end.angle.abs() - PI).abs() <= ANGLE_ROUNDING);
        let [start2, end2] = Heading::of(&pcurve, origin + 1., origin + 2.);
        assert!((start2.angle - FRAC_PI_2).abs() <= ANGLE_ROUNDING);
        assert!((end2.angle - (-FRAC_PI_2)).abs() <= ANGLE_ROUNDING);
        let headings = Heading::of(&pcurve, origin, origin + 2.);
        let item = Item {
            kind: ItemKind::Limit(Arc::new(pcurve)),
            from: origin,
            to: origin + 2.,
            shift: Vector2::new(5., -3.),
            nodes: [0, 1],
            headings,
            both: false,
        };
        let chords = item.chords();
        assert_eq!(chords.len(), 2);
        assert_eq!(chords[0].ends, [Point2::new(5., -3.), Point2::new(6., -3.)]);
        assert_eq!(chords[1].ends, [Point2::new(6., -3.), Point2::new(6., -2.)]);
    }

    #[test]
    fn window_split_prefers_inside_rejects_unrelated_outside_and_allows_sibling_cut() {
        const EPSILON: f64 = 1e-3;
        let line = golf_core::geometry::Line::new(4.).expect("positive length");
        let pcurve = Pcurve::new(Curve::Line(line), golf_spaces::Rigid::IDENTITY);
        let edge_range = Some((Umm(0.), Umm(4.)));

        let entering_low = WindowCutEnd {
            lo: 2.,
            hi: 3.,
            end: 2.,
            reversed: false,
            uv: Point2::new(0., 1.),
            axis: 0,
            side_at: 0.,
            entering: true,
            pcurve: &pcurve,
        };
        let leaving_high = WindowCutEnd {
            lo: 1.,
            hi: 2.,
            end: 2.,
            reversed: false,
            uv: Point2::new(TAU, 1.),
            axis: 0,
            side_at: TAU,
            entering: false,
            pcurve: &pcurve,
        };
        // An unrelated occurrence ending at 2 on a different v (or without a periodic limit).
        let unrelated_loop = WindowCutEnd {
            uv: Point2::new(TAU, 5.),
            ..leaving_high
        };
        let outside_only = [(1.9999, 10)];

        fn make_query<'a>(
            pcurve: &'a Pcurve,
            occ: (f64, f64),
            edge_range: Option<(Umm, Umm)>,
            siblings: &'a [WindowCutEnd<'a>],
            splits: &'a [(f64, usize)],
        ) -> WindowSplitQuery<'a> {
            WindowSplitQuery {
                pcurve,
                occ,
                edge_range,
                siblings,
                splits,
                epsilon: EPSILON,
            }
        }
        // Isolated non-limit end rejects outside split in both directions.
        let leave_slice = [leaving_high];
        let unrelated_slice = [unrelated_loop];
        assert_eq!(
            pick_window_split(
                &make_query(&pcurve, (2., 3.), edge_range, &leave_slice, &outside_only),
                2.,
                None,
            ),
            None
        );
        assert_eq!(
            pick_window_split(
                &make_query(&pcurve, (3., 2.), edge_range, &leave_slice, &outside_only),
                2.,
                None,
            ),
            None
        );
        // Unrelated loop occurrence ending at 2 with mismatched free UV is also rejected.
        assert_eq!(
            pick_window_split(
                &make_query(
                    &pcurve,
                    (2., 3.),
                    edge_range,
                    &unrelated_slice,
                    &outside_only,
                ),
                2.,
                Some(entering_low),
            ),
            None
        );

        // Competing inside split beats closer outside split even across a genuine cut.
        let cut_siblings = [leaving_high, entering_low];
        let competing = [(1.9999, 10), (2.0005, 11)];
        assert_eq!(
            pick_window_split(
                &make_query(&pcurve, (2., 3.), edge_range, &cut_siblings, &competing),
                2.,
                Some(entering_low),
            ),
            Some((2.0005, 11))
        );
        let rev_siblings = [
            WindowCutEnd {
                reversed: true,
                ..leaving_high
            },
            WindowCutEnd {
                reversed: true,
                ..entering_low
            },
        ];
        assert_eq!(
            pick_window_split(
                &make_query(&pcurve, (3., 2.), edge_range, &rev_siblings, &competing),
                2.,
                Some(WindowCutEnd {
                    reversed: true,
                    ..entering_low
                }),
            ),
            Some((2.0005, 11))
        );

        // Genuine shared split straddling a periodic window cut between opposite walls with
        // independently fitted nonlinear NURBS pieces keeps evaluation inside each piece's domain.
        let edge_id = golf_core::geometry::EdgeId(7);
        let limit = |at: f64, uv: Point2| golf_core::geometry::DomainCoedge {
            kind: CoedgeKind::Limit(golf_core::geometry::Limit::Period { axis: 0, at }),
            pcurve: Pcurve::new(
                Curve::Line(golf_core::geometry::Line::new(1.).expect("limit length")),
                golf_spaces::Rigid::IDENTITY,
            ),
            start: golf_core::geometry::DomainCovertex { uv, vertex: None },
        };
        let nonlinear_piece = |origin: f64, pts: Vec<Point2>| {
            let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
                .expect("quadratic knots");
            let nurbs = golf_core::geometry::NurbsCurve::new(
                golf_core::nurbs::Spline::new(knots, pts, None).expect("quadratic nurbs"),
            )
            .expect("valid nurbs");
            Pcurve::at_origin(Curve::Nurbs(nurbs), golf_spaces::Rigid::IDENTITY, origin)
                .expect("shifted piece")
        };
        let left_pc = nonlinear_piece(
            1.,
            vec![
                Point2::new(TAU - 1., 1.),
                Point2::new(TAU - 0.5, 1.05),
                Point2::new(TAU, 1.),
            ],
        );
        let right_pc = nonlinear_piece(
            2.,
            vec![
                Point2::new(0., 1.),
                Point2::new(0.5, 0.95),
                Point2::new(1., 1.),
            ],
        );
        let loop_coedges = vec![
            golf_core::geometry::DomainCoedge {
                kind: CoedgeKind::Edge {
                    edge: edge_id,
                    reversed: false,
                    range: Some((Umm(1.), Umm(2.))),
                },
                pcurve: left_pc.clone(),
                start: golf_core::geometry::DomainCovertex {
                    uv: Point2::new(TAU - 1., 1.),
                    vertex: None,
                },
            },
            limit(TAU, Point2::new(TAU, 1.)),
            limit(0., Point2::new(0., 2.)),
            golf_core::geometry::DomainCoedge {
                kind: CoedgeKind::Edge {
                    edge: edge_id,
                    reversed: false,
                    range: Some((Umm(2.), Umm(3.))),
                },
                pcurve: right_pc.clone(),
                start: golf_core::geometry::DomainCovertex {
                    uv: Point2::new(0., 1.),
                    vertex: None,
                },
            },
        ];
        let (_, [_, derived_leave]) =
            loop_window_cut_ends(&loop_coedges, 0).expect("piece 0 cut ends");
        let (_, [derived_enter, _]) =
            loop_window_cut_ends(&loop_coedges, 3).expect("piece 1 cut ends");
        let derived_siblings = [
            derived_leave.expect("leaving wall"),
            derived_enter.expect("entering wall"),
        ];
        let right_q = WindowSplitQuery {
            pcurve: &loop_coedges[3].pcurve,
            occ: (2., 3.),
            edge_range,
            siblings: &derived_siblings,
            splits: &outside_only,
            epsilon: EPSILON,
        };
        let left_q = WindowSplitQuery {
            pcurve: &loop_coedges[0].pcurve,
            occ: (1., 2.),
            edge_range,
            siblings: &derived_siblings,
            splits: &outside_only,
            epsilon: EPSILON,
        };
        assert_eq!(
            pick_window_split(&right_q, 2., derived_enter),
            Some((1.9999, 10))
        );
        assert_eq!(
            pick_window_split(&left_q, 2., derived_leave),
            Some((1.9999, 10))
        );
        // Evaluating the right piece and constructing its region domain after attaching the
        // sibling split at 1.9999 keeps both queries and emitted `DomainCoedge` ranges inside
        // `[2, 3]`, never extrapolating the independently fitted quadratic NURBS.
        assert_eq!(chart_param(&right_pc, 1.9999), 2.);
        let mut graph = Graph::new(EPSILON, None);
        let n0 = graph.node(right_pc.point(Umm(2.)).0, Some(10), 0.);
        let n1 = graph.node(right_pc.point(Umm(3.)).0, None, 0.);
        let n2 = graph.node(Point2::new(1., 2.), None, 0.);
        let n3 = graph.node(Point2::new(0., 2.), None, 0.);
        let seg = |a: Point2, b: Point2| {
            let (line, iso) = golf_core::geometry::Line::between(&a, &b).expect("closing segment");
            Arc::new(Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(iso).expect("finite closing segment"),
            ))
        };
        let top_right = seg(Point2::new(1., 1.), Point2::new(1., 2.));
        let top = seg(Point2::new(1., 2.), Point2::new(0., 2.));
        let left_wall = seg(Point2::new(0., 2.), Point2::new(0., 1.));
        graph.items.push(Item {
            kind: ItemKind::Limit(Arc::new(right_pc.clone())),
            from: 1.9999,
            to: 3.,
            shift: Vector2::ZERO,
            headings: Heading::of(&right_pc, 2., 3.),
            nodes: [n0, n1],
            both: false,
        });
        graph.items.push(Item {
            kind: ItemKind::Limit(top_right.clone()),
            from: 0.,
            to: 1.,
            shift: Vector2::ZERO,
            headings: Heading::of(&top_right, 0., 1.),
            nodes: [n1, n2],
            both: false,
        });
        graph.items.push(Item {
            kind: ItemKind::Limit(top.clone()),
            from: 0.,
            to: 1.,
            shift: Vector2::ZERO,
            headings: Heading::of(&top, 0., 1.),
            nodes: [n2, n3],
            both: false,
        });
        graph.items.push(Item {
            kind: ItemKind::Limit(left_wall.clone()),
            from: 0.,
            to: 1.,
            shift: Vector2::ZERO,
            headings: Heading::of(&left_wall, 0., 1.),
            nodes: [n3, n0],
            both: false,
        });
        assert_eq!(graph.items[0].point(1.9999), right_pc.point(Umm(2.)).0);
        assert_eq!(
            graph.items[0].chords()[0].ends[0],
            right_pc.point(Umm(2.)).0
        );
        let cycle = [(0, true), (1, true), (2, true), (3, true)];
        let region_dom = domain(&graph, &[&cycle]).expect("region domain");
        let right_coedge = &region_dom.loops()[0].coedges[0];
        assert_eq!(right_coedge.ends(), (Umm(2.), Umm(3.)));
        assert!(right_coedge.pcurve.within_domain((Umm(2.), Umm(3.))));
        assert_eq!(right_coedge.pcurve.point(Umm(2.)).0, right_coedge.start.uv);
        for c in &region_dom.loops()[0].coedges {
            let (a, b) = c.ends();
            assert!(
                c.pcurve
                    .within_domain((Umm(a.0.min(b.0)), Umm(a.0.max(b.0))))
            );
        }

        // At origin = 1e6, a split 1e-7 below `occ_lo` lies inside parameter rounding slack but
        // outside `[occ_lo, occ_hi]`; if its UV displacement on the owning sibling exceeds
        // `EPSILON`, it must be rejected instead of spuriously matching via the `inside` branch.
        const FAR_ORIGIN: f64 = 1e6;
        const SLACK_STEP: f64 = 1e-7;
        let steep_left = nonlinear_piece(
            FAR_ORIGIN - 1.,
            vec![
                Point2::new(TAU - 1., 1.),
                Point2::new(TAU - 0.5, 5e4),
                Point2::new(TAU, 1.),
            ],
        );
        let flat_right = nonlinear_piece(
            FAR_ORIGIN,
            vec![
                Point2::new(0., 1.),
                Point2::new(0.5, 1.),
                Point2::new(1., 1.),
            ],
        );
        let far_leave = WindowCutEnd {
            lo: FAR_ORIGIN - 1.,
            hi: FAR_ORIGIN,
            end: FAR_ORIGIN,
            reversed: false,
            uv: Point2::new(TAU, 1.),
            axis: 0,
            side_at: TAU,
            entering: false,
            pcurve: &steep_left,
        };
        let far_enter = WindowCutEnd {
            lo: FAR_ORIGIN,
            hi: FAR_ORIGIN + 1.,
            end: FAR_ORIGIN,
            reversed: false,
            uv: Point2::new(0., 1.),
            axis: 0,
            side_at: 0.,
            entering: true,
            pcurve: &flat_right,
        };
        let far_siblings = [far_leave, far_enter];
        let far_split = [(FAR_ORIGIN - SLACK_STEP, 99)];
        assert!(
            (steep_left.point(Umm(FAR_ORIGIN - SLACK_STEP)).0
                - steep_left.point(Umm(FAR_ORIGIN)).0)
                .length()
                > EPSILON
        );
        let far_q = WindowSplitQuery {
            pcurve: &flat_right,
            occ: (FAR_ORIGIN, FAR_ORIGIN + 1.),
            edge_range: Some((Umm(FAR_ORIGIN - 1.), Umm(FAR_ORIGIN + 1.))),
            siblings: &far_siblings,
            splits: &far_split,
            epsilon: EPSILON,
        };
        assert_eq!(pick_window_split(&far_q, FAR_ORIGIN, Some(far_enter)), None);
    }

    #[test]
    fn pieces_in_window_handles_shifted_closed_nurbs_near_wrap_boundary() {
        const ORIGIN: f64 = 10.;
        const EPSILON: f64 = 1e-3;
        // Closed linear NURBS with period 4 (domain [0, 4]). At u = 0 (= 4 mod 4) it sits at
        // x = -0.5 * EPSILON (just left of wall x = 0) and reaches x = 0.0245 at u = 1, crossing
        // x = 0 at u = 0.02 (piece length 0.02 >> EPSILON). `unresolved` merges that initial
        // sliver only when `knots.wrap(4.0)` wraps `a - origin = 4.0` to `0.0` to find span [0, 1].
        let knots = golf_core::nurbs::KnotVector::new(vec![-1., 0., 1., 2., 3., 4., 5.], 1, true)
            .expect("closed knots");
        let nurbs = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::new(
                knots,
                vec![
                    Point2::new(-0.5 * EPSILON, 0.),
                    Point2::new(0.0245, 0.),
                    Point2::new(1., 1.),
                    Point2::new(-0.5 * EPSILON, 1.),
                    Point2::new(-0.5 * EPSILON, 0.),
                ],
                None,
            )
            .expect("closed square"),
        )
        .expect("nurbs curve");
        let pcurve = Pcurve::at_origin(Curve::Nurbs(nurbs), golf_spaces::Rigid::IDENTITY, ORIGIN)
            .expect("shifted closed pcurve");
        let section = Section {
            curve: crate::boolean::sections::SectionCurve::New(Arc::new(
                golf_core::geometry::SpaceCurve::free(
                    Curve::Line(golf_core::geometry::Line::new(1.).expect("line")),
                    golf_spaces::Rigid::IDENTITY,
                ),
            )),
            range: (ORIGIN + 4.0, ORIGIN + 4.2),
            ends: [0, 1],
            closed: false,
            cuts: Vec::new(),
            tolerance: EPSILON,
            touching: false,
            apart: None,
        };
        let pieces = pieces_in_window(&section, &pcurve, Point2::ZERO, [Some(2.), None], EPSILON);
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0], (ORIGIN + 4.0, ORIGIN + 4.2, Vector2::ZERO));
    }

    fn test_section(range: (f64, f64), tolerance: f64) -> Section {
        Section {
            curve: crate::boolean::sections::SectionCurve::New(Arc::new(
                golf_core::geometry::SpaceCurve::free(
                    Curve::Line(golf_core::geometry::Line::new(1.).expect("line")),
                    golf_spaces::Rigid::IDENTITY,
                ),
            )),
            range,
            ends: [0, 1],
            closed: false,
            cuts: Vec::new(),
            tolerance,
            touching: false,
            apart: None,
        }
    }

    #[test]
    fn pieces_in_window_handles_seam_aligned_and_multi_period_lines() {
        const EPSILON: f64 = 1e-6;
        // 1. Line lying directly along the period wall x = 0 (e0.x == e1.x == 0): must keep one
        // piece with zero shift under the half-open floor rule.
        let seam_line = Pcurve::new(
            Curve::Line(golf_core::geometry::Line::new(3.).expect("line")),
            golf_spaces::Rigid::new(golf_spaces::Isometry2::from_parts(
                Vector2::new(0., 0.),
                golf_spaces::Rotation2::from_angle(FRAC_PI_2),
            ))
            .expect("rigid"),
        );
        let seam_pieces = pieces_in_window(
            &test_section((0., 3.), EPSILON),
            &seam_line,
            Point2::ZERO,
            [Some(2.), None],
            EPSILON,
        );
        assert_eq!(seam_pieces.len(), 1);
        assert_eq!(seam_pieces[0].2, Vector2::ZERO);

        // 1b. Non-Line (Polyline) lying directly along the period wall x = 0 must finish in O(1)
        // without splitting the segment.
        let seam_poly = Pcurve::new(
            Curve::Polyline(
                golf_core::geometry::Polyline::new(vec![
                    Point2::new(0., 0.),
                    Point2::new(0., 1.5),
                    Point2::new(0., 3.),
                ])
                .expect("seam polyline"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let poly_pieces = pieces_in_window(
            &test_section((0., 3.), EPSILON),
            &seam_poly,
            Point2::ZERO,
            [Some(2.), None],
            EPSILON,
        );
        assert_eq!(poly_pieces.len(), 1);
        assert_eq!(poly_pieces[0].2, Vector2::ZERO);

        // 1c. Far-from-origin single-wall crossing on a curved NURBS.
        let far_nurbs = golf_core::geometry::NurbsCurve::new(
            golf_core::nurbs::Spline::bezier(vec![
                Point2::new(1e6 - 0.5, 0.),
                Point2::new(1e6, 0.5),
                Point2::new(1e6 + 0.5, 1.),
            ])
            .expect("far bezier"),
        )
        .expect("valid nurbs");
        let far_pc = Pcurve::new(Curve::Nurbs(far_nurbs), golf_spaces::Rigid::IDENTITY);
        let far_pieces = pieces_in_window(
            &test_section((0., 1.), EPSILON),
            &far_pc,
            Point2::new(1e6, 0.),
            [Some(2.), None],
            EPSILON,
        );
        assert_eq!(far_pieces.len(), 2, "{far_pieces:?}");
        assert_eq!(far_pieces[0].2, Vector2::new(2., 0.));
        assert_eq!(far_pieces[1].2, Vector2::ZERO);

        // 2. Multi-period straight line from x = -0.5 to x = 5.5 across period 2 walls at 0, 2, 4.
        let multi = Pcurve::new(
            Curve::Line(golf_core::geometry::Line::new(6.).expect("line")),
            golf_spaces::Rigid::new(golf_spaces::Isometry2::translation(-0.5, 0.)).expect("rigid"),
        );
        let pieces = pieces_in_window(
            &test_section((0., 6.), EPSILON),
            &multi,
            Point2::ZERO,
            [Some(2.), None],
            EPSILON,
        );
        assert_eq!(pieces.len(), 4);
        assert_eq!(pieces[0].2, Vector2::new(2., 0.));
        assert_eq!(pieces[1].2, Vector2::new(0., 0.));
        assert_eq!(pieces[2].2, Vector2::new(-2., 0.));
        assert_eq!(pieces[3].2, Vector2::new(-4., 0.));
    }

    #[test]
    fn pieces_in_window_keeps_distinct_u_v_transitions_and_handles_simultaneous_crossing() {
        const EPSILON: f64 = 1e-4;
        // Closely spaced but distinct U (x=2) and V (y=2) crossings separated by 2e-5 (< epsilon):
        // before.2 != after.2, so the middle piece MUST NOT be merged away!
        let (line_sep, iso_sep) = golf_core::geometry::Line::between(
            &Point2::new(1.5, 1.5),
            &Point2::new(2.5, 2.5 - 2e-5),
        )
        .expect("diagonal line");
        let pcurve_sep = Pcurve::new(
            Curve::Line(line_sep),
            golf_spaces::Rigid::new(iso_sep).expect("rigid"),
        );
        let pieces = pieces_in_window(
            &test_section((0., line_sep.length()), EPSILON),
            &pcurve_sep,
            Point2::ZERO,
            [Some(2.), Some(2.)],
            EPSILON,
        );
        assert_eq!(
            pieces.len(),
            3,
            "distinct nearby U and V transitions must not merge: {pieces:?}"
        );
        assert_eq!(pieces[0].2, Vector2::new(0., 0.));
        assert_eq!(pieces[1].2, Vector2::new(-2., 0.));
        assert_eq!(pieces[2].2, Vector2::new(-2., -2.));

        // Exact simultaneous U + V crossing through (2, 2) produces 2 pieces directly.
        let (line_sim, iso_sim) =
            golf_core::geometry::Line::between(&Point2::new(1.5, 1.5), &Point2::new(2.5, 2.5))
                .expect("diagonal");
        let pcurve_sim = Pcurve::new(
            Curve::Line(line_sim),
            golf_spaces::Rigid::new(iso_sim).expect("rigid"),
        );
        let sim_pieces = pieces_in_window(
            &test_section((0., line_sim.length()), EPSILON),
            &pcurve_sim,
            Point2::ZERO,
            [Some(2.), Some(2.)],
            EPSILON,
        );
        assert_eq!(sim_pieces.len(), 2);
        assert_eq!(sim_pieces[0].2, Vector2::new(0., 0.));
        assert_eq!(sim_pieces[1].2, Vector2::new(-2., -2.));
    }

    #[test]
    fn pieces_in_window_detects_narrow_excursion_and_merges_proven_in_tolerance_graze() {
        const EPSILON: f64 = 1e-4;
        // 1. Narrow (< 1/512 of range) interior excursion across x = 0 with depth 1e-2 >> epsilon:
        // must be detected (3 pieces) and NOT merged.
        let make_bump = |depth: f64| {
            let knots = golf_core::nurbs::KnotVector::new(
                vec![0., 0., 0.5, 0.5005, 0.501, 1., 1.],
                1,
                false,
            )
            .expect("knots");
            let nurbs = golf_core::geometry::NurbsCurve::new(
                golf_core::nurbs::Spline::new(
                    knots,
                    vec![
                        Point2::new(0.5, 0.),
                        Point2::new(0.01, 0.5),
                        Point2::new(-depth, 0.5005),
                        Point2::new(0.01, 0.501),
                        Point2::new(0.5, 1.),
                    ],
                    None,
                )
                .expect("bump nurbs"),
            )
            .expect("valid nurbs");
            Pcurve::new(Curve::Nurbs(nurbs), golf_spaces::Rigid::IDENTITY)
        };
        let deep = make_bump(1e-2);
        let deep_pieces = pieces_in_window(
            &test_section((0., 1.), EPSILON),
            &deep,
            Point2::ZERO,
            [Some(2.), None],
            EPSILON,
        );
        assert_eq!(
            deep_pieces.len(),
            3,
            "narrow >epsilon excursion must be split into 3 pieces: {deep_pieces:?}"
        );
        assert_eq!(deep_pieces[0].2, Vector2::ZERO);
        assert_eq!(deep_pieces[1].2, Vector2::new(2., 0.));
        assert_eq!(deep_pieces[2].2, Vector2::ZERO);

        // 2. Proven in-tolerance excursion-and-return graze (depth 0.5 * EPSILON <= EPSILON):
        // must merge back into 1 piece.
        let graze = make_bump(0.5 * EPSILON);
        let graze_pieces = pieces_in_window(
            &test_section((0., 1.), EPSILON),
            &graze,
            Point2::ZERO,
            [Some(2.), None],
            EPSILON,
        );
        assert_eq!(
            graze_pieces.len(),
            1,
            "proven in-tolerance excursion-and-return graze must merge: {graze_pieces:?}"
        );
        assert_eq!(graze_pieces[0], (0., 1., Vector2::ZERO));
    }
    #[test]
    fn a_line_in_one_saturated_period_cell_stays_whole() {
        // Exercise integer saturation. Distinct periods at this offset share one grid index.
        let pc = Pcurve::new(
            Curve::Line(golf_core::geometry::Line::new(1.).expect("unit line")),
            golf_spaces::Rigid::new(golf_spaces::Isometry2::translation(1e12, 0.))
                .expect("finite translation"),
        );
        let result = pieces_in_window(
            &test_section((0., 1.), 1e-7),
            &pc,
            Point2::ZERO,
            [Some(1e-8), None],
            1e-7,
        );
        assert_eq!(result.len(), 1);
    }
}
