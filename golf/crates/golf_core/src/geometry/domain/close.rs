/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Closing a face's loops inside one period of its parameters.
//!
//! Each periodic parameter is cut at a value clear of the face's vertices and of the loops that do
//! not wrap round. Every pcurve is split where it crosses a cut, and each piece is moved by whole
//! periods into the cell between the cuts. A piece that reaches a side of the cell, by crossing a
//! cut or by arriving at a singularity, is joined to the next piece that leaves from the sides by
//! coedges along them. Walking the sides with the face on the left, the next piece is the first
//! one met.

use std::collections::HashMap;

use golf_spaces::Coords;
use golf_spaces::Isometry2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotate;
use golf_spaces::Vector2;
use golf_spaces::real;
use golf_spaces::rounding;

use super::CoedgeKind;
use super::DomainCoedge as Coedge;
use super::DomainCovertex;
use super::DomainError;
use super::EdgeId;
use super::Limit;
use super::LoopKind;
use super::VertexId;
use crate::geometry::Curve;
use crate::geometry::Line;
use crate::geometry::Pcurve;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::meet::leaves;

/// A closed loop as it is built, before its kind is known.
struct Loop {
    coedges: Vec<Coedge>,
}

/// The narrowest gap beside the loops that do not wrap round that a cut is made in, as a
/// fraction of the period.
const MIN_GAP: f64 = 1e-3;

/// How many equal steps along a pcurve start the search for where it crosses a cut.
const STEPS: usize = 16;
/// How many times a step is halved where it moves too far to tell which cell it ends in.
const MAX_HALVINGS: usize = 10;
const BISECTIONS: usize = 64;

/// Points along a pcurve, each with its `u`.
type Samples = Vec<(f64, Point2)>;

/// An edge coedge of a loop, with its pcurve, before the loop is closed.
#[derive(Clone, Debug)]
pub struct Open {
    /// The caller's identifier for the edge.
    pub edge: EdgeId,
    /// Whether the loop runs along the edge from its end to its start.
    pub reversed: bool,
    /// The edge's pcurve on the face's surface, sharing the edge's `u`.
    pub pcurve: Pcurve,
    /// The part of the edge the loop uses, in increasing `u`.
    pub range: (f64, f64),
    /// Where the loop arrives at the coedge.
    pub start: VertexId,
    /// Where the loop leaves the coedge.
    pub end: VertexId,
    /// Where the vertex the loop arrives at is, in the surface's standard position, where known.
    pub start_at: Option<Point3>,
}

impl Open {
    /// The `u` the loop runs along the pcurve from, and to.
    fn ends(&self) -> (f64, f64) {
        let (low, high) = self.range;
        match self.reversed {
            true => (high, low),
            false => (low, high),
        }
    }

    fn at(&self, u: f64) -> Point2 {
        self.pcurve.point(Umm(u)).0
    }

    /// Points along the loop's way through the pcurve, close enough that no periodic parameter
    /// moves more than a quarter of its period from one to the next.
    pub(super) fn samples(&self, periods: [Option<f64>; 2]) -> Samples {
        let (from, to) = self.ends();
        sample_pcurve(&self.pcurve, from, to, periods)
    }
}

/// Samples `pcurve` from `from` to `to`, subdividing steps past
/// [`crate::geometry::pcurve::fit::MAX_PERIOD_STEP`] up to the halving budget.
pub(super) fn sample_pcurve(
    pcurve: &Pcurve,
    from: f64,
    to: f64,
    periods: [Option<f64>; 2],
) -> Samples {
    let far = |a: &Point2, b: &Point2| {
        crate::geometry::pcurve::fit::uv_step_far(UVmm(*a), UVmm(*b), periods)
    };
    let at = |u: f64| pcurve.point(Umm(u)).0;
    let mut samples = vec![(from, at(from))];
    for k in 1..=STEPS {
        let t = from + (to - from) * k as f64 / STEPS as f64;
        refine_pcurve(
            &at,
            samples[samples.len() - 1],
            (t, at(t)),
            &far,
            0,
            &mut samples,
        );
    }
    samples
}

fn refine_pcurve(
    at: &impl Fn(f64) -> Point2,
    a: (f64, Point2),
    b: (f64, Point2),
    far: &impl Fn(&Point2, &Point2) -> bool,
    depth: usize,
    out: &mut Samples,
) {
    if depth < MAX_HALVINGS && far(&a.1, &b.1) {
        let t = (a.0 + b.0) / 2.;
        let middle = (t, at(t));
        refine_pcurve(at, a, middle, far, depth + 1, out);
        refine_pcurve(at, middle, b, far, depth + 1, out);
    } else {
        out.push(b);
    }
}

/// The limits of one parameter of a face.
#[derive(Clone, Copy, Debug)]
pub(super) enum ParameterLimits {
    /// The cell runs from `start` to `start + period`.
    Periodic { start: f64, period: f64 },
    /// Where the surface collapses to a point, as at a pole, if it does.
    Open { low: Option<f64>, high: Option<f64> },
}

impl ParameterLimits {
    /// Which period `x` is in.
    pub(super) fn cell(&self, x: f64) -> i64 {
        match *self {
            ParameterLimits::Periodic { start, period } => ((x - start) / period).floor() as i64,
            ParameterLimits::Open { .. } => 0,
        }
    }

    pub(super) fn low(&self) -> Option<f64> {
        match *self {
            ParameterLimits::Periodic { start, .. } => Some(start),
            ParameterLimits::Open { low, .. } => low,
        }
    }

    pub(super) fn high(&self) -> Option<f64> {
        match *self {
            ParameterLimits::Periodic { start, period } => Some(start + period),
            ParameterLimits::Open { high, .. } => high,
        }
    }
}

/// A side of the cell. Walking the sides in this order goes anticlockwise round it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// Lowest `v`.
    Bottom,
    /// Highest `u`.
    Right,
    /// Highest `v`.
    Top,
    /// Lowest `u`.
    Left,
}

const SIDES: [Side; 4] = [Side::Bottom, Side::Right, Side::Top, Side::Left];

impl Side {
    /// The parameter that is constant along the side.
    pub(super) fn axis(self) -> usize {
        match self {
            Side::Bottom | Side::Top => 1,
            Side::Left | Side::Right => 0,
        }
    }

    fn turned(self, anticlockwise: bool) -> Self {
        let i = SIDES.iter().position(|&s| s == self).unwrap_or(0);
        SIDES[match anticlockwise {
            true => (i + 1) % 4,
            false => (i + 3) % 4,
        }]
    }

    /// The side at the end of `axis` that `direction` leaves by.
    pub(super) fn leaving(axis: usize, direction: i64) -> Self {
        match (axis, direction > 0) {
            (0, true) => Side::Right,
            (0, false) => Side::Left,
            (_, true) => Side::Top,
            (_, false) => Side::Bottom,
        }
    }

    pub(super) fn opposite(self) -> Self {
        self.turned(true).turned(true)
    }
}

/// The cell of a face's parameters that its loops are closed in.
pub(super) struct Cell<'a> {
    pub(super) surface: &'a Surface,
    pub(super) axes: [ParameterLimits; 2],
    pub(super) anticlockwise: bool,
    pub(super) tolerance: f64,
}

impl Cell<'_> {
    pub(super) fn cell_coords(&self, p: &Point2) -> [i64; 2] {
        [self.axes[0].cell(p.x), self.axes[1].cell(p.y)]
    }

    /// Cell coordinates of the interior sample farthest from every periodic cut on each axis.
    pub(super) fn interior_cell(
        &self,
        points: impl IntoIterator<Item = Point2>,
        fallback: Point2,
    ) -> [i64; 2] {
        let mut best_dist = [-1.0_f64; 2];
        let mut best_val = [fallback.x, fallback.y];
        for p in points {
            for axis in 0..2 {
                let ParameterLimits::Periodic { start, period } = self.axes[axis] else {
                    continue;
                };
                let rel = (p[axis] - start).rem_euclid(period);
                let dist = rel.min(period - rel);
                if dist > best_dist[axis] {
                    best_dist[axis] = dist;
                    best_val[axis] = p[axis];
                }
            }
        }
        [
            self.axes[0].cell(best_val[0]),
            self.axes[1].cell(best_val[1]),
        ]
    }

    pub(super) fn period_shift(&self, k: [i64; 2]) -> Vector2 {
        Vector2::from_fn(|i| match self.axes[i] {
            ParameterLimits::Periodic { period, .. } => -(k[i] as f64) * period,
            ParameterLimits::Open { .. } => 0.,
        })
    }

    fn exists(&self, side: Side) -> bool {
        let axis = self.axes[side.axis()];
        match side {
            Side::Bottom | Side::Left => axis.low().is_some(),
            Side::Top | Side::Right => axis.high().is_some(),
        }
    }

    /// The constant parameter along `side`.
    pub(super) fn value(&self, side: Side) -> f64 {
        let axis = self.axes[side.axis()];
        match side {
            Side::Bottom | Side::Left => axis.low(),
            Side::Top | Side::Right => axis.high(),
        }
        .unwrap_or(f64::NAN)
    }

    fn limit(&self, side: Side) -> Limit {
        let axis = side.axis();
        match self.axes[axis] {
            ParameterLimits::Periodic { .. } => Limit::Period {
                axis,
                at: self.value(side),
            },
            ParameterLimits::Open { .. } => Limit::Singularity {
                axis,
                at: self.value(side),
            },
        }
    }

    /// How far along `side` `p` is, anticlockwise.
    fn position(&self, side: Side, p: &Point2) -> f64 {
        match side {
            Side::Bottom => p.x,
            Side::Right => p.y,
            Side::Top => -p.x,
            Side::Left => -p.y,
        }
    }

    /// The corner at the end of `side`, going round the way loops go.
    fn corner(&self, side: Side) -> Point2 {
        let (u, v) = match (side, self.anticlockwise) {
            (Side::Bottom, true) | (Side::Right, false) => (Side::Right, Side::Bottom),
            (Side::Right, true) | (Side::Top, false) => (Side::Right, Side::Top),
            (Side::Top, true) | (Side::Left, false) => (Side::Left, Side::Top),
            (Side::Left, true) | (Side::Bottom, false) => (Side::Left, Side::Bottom),
        };
        Point2::new(self.value(u), self.value(v))
    }

    /// The singular side `p` is on, if any.
    fn singular_side(&self, p: &Point2) -> Option<Side> {
        SIDES.into_iter().find(|&side| {
            matches!(self.axes[side.axis()], ParameterLimits::Open { .. }) && self.exists(side) && {
                let mut on = *p;
                on[side.axis()] = self.value(side);
                (self.surface.point(UVmm(on)) - self.surface.point(UVmm(*p))).length()
                    <= self.tolerance
            }
        })
    }

    pub(super) fn snapped(&self, side: Side, p: Point2) -> Point2 {
        let mut p = p;
        p[side.axis()] = self.value(side);
        p
    }
}

/// One part of an edge coedge, inside the cell.
#[derive(Clone, Debug)]
pub(super) struct CutPiece {
    pub(super) edge: EdgeId,
    pub(super) reversed: bool,
    pub(super) pcurve: Pcurve,
    /// The `u` the loop runs along the pcurve from, and to.
    pub(super) from: f64,
    pub(super) to: f64,
    pub(super) whole: bool,
    pub(super) points: Vec<Point2>,
    pub(super) start_vertex: Option<VertexId>,
    pub(super) end_vertex: Option<VertexId>,
    /// The side the loop arrives from, where it does.
    pub(super) enters: Option<Side>,
    /// The side the loop leaves by, where it does.
    pub(super) leaves: Option<Side>,
    /// Source `(loop_idx, use_idx)` in the caller's input loops, when tracked for precision.
    pub(super) occ: Option<(usize, usize)>,
}

impl CutPiece {
    fn start(&self) -> Point2 {
        self.points[0]
    }

    fn end(&self) -> Point2 {
        self.points[self.points.len() - 1]
    }

    fn coedge(&self) -> Coedge {
        let (low, high) = (self.from.min(self.to), self.from.max(self.to));
        Coedge {
            kind: CoedgeKind::Edge {
                edge: self.edge,
                reversed: self.reversed,
                range: (!self.whole).then_some((Umm(low), Umm(high))),
            },
            pcurve: self.pcurve.clone(),
            start: DomainCovertex {
                uv: self.start(),
                vertex: self.start_vertex,
            },
        }
    }
}

/// The loops of a face on `surface`, closed inside one period of each periodic parameter.
/// `loops` are the edge coedges of each loop, each ending at the vertex where the next starts.
pub fn close(
    surface: &Surface,
    same_sense: bool,
    loops: &[Vec<Open>],
    tolerance: f64,
) -> Result<super::Domain, DomainError> {
    let periods = surface.periods();
    let samples = loops
        .iter()
        .map(|l| l.iter().map(|o| o.samples(periods)).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let uv_samples = samples
        .iter()
        .map(|l| {
            l.iter()
                .map(|s| s.iter().map(|&(_, p)| p).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let cell = cell_for(surface, same_sense, &uv_samples, tolerance);
    let piece_loops = loops
        .iter()
        .zip(&samples)
        .map(|(l, s)| {
            l.iter()
                .zip(s)
                .try_fold(Vec::new(), |mut acc, (open, samples)| {
                    acc.extend(split_known(&cell, open, samples)?);
                    Ok::<_, DomainError>(acc)
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let loops_given = loops
        .iter()
        .map(|l| l.iter().map(|o| o.edge).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let vertices = loops
        .iter()
        .flatten()
        .filter_map(|o| Some((o.start, o.start_at?)))
        .collect::<HashMap<_, _>>();
    close_pieces(&cell, &loops_given, piece_loops, &vertices)
}

/// Chooses the periodic cell and open-axis singularities for `uv_samples`.
pub(super) fn cell_for<'a>(
    surface: &'a Surface,
    same_sense: bool,
    uv_samples: &[Vec<Vec<Point2>>],
    tolerance: f64,
) -> Cell<'a> {
    let periods = surface.periods();
    let singular = surface.singularities(tolerance);
    let axes = [0, 1].map(|axis| match periods[axis] {
        Some(period) => ParameterLimits::Periodic {
            start: cut(uv_samples, axis, period),
            period,
        },
        None => ParameterLimits::Open {
            low: singular[axis][0],
            high: singular[axis][1],
        },
    });
    Cell {
        surface,
        axes,
        anticlockwise: same_sense,
        tolerance,
    }
}

pub(super) type OccId = (usize, usize);
type ClosedLoop = (Loop, Vec<Option<OccId>>);
pub(super) type OccMap = Vec<Vec<Option<OccId>>>;

pub(super) fn close_pieces(
    cell: &Cell<'_>,
    loops_given: &[Vec<EdgeId>],
    piece_loops: Vec<Vec<CutPiece>>,
    vertices: &HashMap<VertexId, Point3>,
) -> Result<super::Domain, DomainError> {
    Ok(close_pieces_with_map(cell, loops_given, piece_loops, vertices)?.0)
}

pub(super) fn close_pieces_with_map(
    cell: &Cell<'_>,
    loops_given: &[Vec<EdgeId>],
    piece_loops: Vec<Vec<CutPiece>>,
    vertices: &HashMap<VertexId, Point3>,
) -> Result<(super::Domain, OccMap), DomainError> {
    let sense = if cell.anticlockwise { 1. } else { -1. };
    let mut closed = Vec::new();
    let mut chains: Vec<Vec<CutPiece>> = Vec::new();
    for mut pieces in piece_loops {
        if pieces.is_empty() {
            continue;
        }
        mark_singular_joins(cell, &mut pieces);
        mark_period_joins(cell, &mut pieces);
        match pieces.iter().position(|p| p.leaves.is_some()) {
            None => closed.push(pieces),
            Some(first) => {
                pieces.rotate_left(first + 1);
                let mut chain = Vec::new();
                for piece in pieces {
                    let leaves = piece.leaves.is_some();
                    chain.push(piece);
                    if leaves {
                        chains.push(core::mem::take(&mut chain));
                    }
                }
            }
        }
    }

    let mut raw_loops: Vec<ClosedLoop> = closed
        .iter()
        .map(|pieces| {
            (
                Loop {
                    coedges: pieces.iter().map(CutPiece::coedge).collect(),
                },
                pieces.iter().map(|p| p.occ).collect(),
            )
        })
        .collect();
    if chains.is_empty() {
        let outer = raw_loops
            .iter()
            .any(|(l, _)| runs_anticlockwise(&l.coedges, sense));
        // Where the limits cannot make an outer loop, the loops are kept as the edges give
        // them: a face that is a thin sliver, or whose loops a file runs the wrong way, is still
        // the region they bound.
        match (outer, perimeter(cell)) {
            (true, _) => {}
            (false, Ok(round)) => {
                let occs = vec![None; round.coedges.len()];
                raw_loops.push((round, occs));
            }
            (false, Err(_)) if !raw_loops.is_empty() => {}
            (false, Err(error)) => return Err(error),
        }
    } else {
        raw_loops.extend(join(cell, chains)?);
    }

    let mut occ_map = Vec::with_capacity(raw_loops.len());
    let loops = raw_loops
        .into_iter()
        .map(|(l, occs)| {
            occ_map.push(occs);
            Loop {
                coedges: on_covertices(l.coedges, cell, vertices),
            }
        })
        .map(|l| {
            // The face is on the left of an outer loop, so it runs anticlockwise in the surface's
            // own sense.
            let kind = match runs_anticlockwise(&l.coedges, sense) {
                true => LoopKind::Outer,
                false => LoopKind::Inner,
            };
            super::DomainLoop {
                kind,
                coedges: l.coedges,
            }
        })
        .collect::<Vec<_>>();
    // Each inner loop is inside an outer one, where there is one: a point of it is inside an outer
    // loop or within the tolerance of it. Where instead every outer loop is inside an inner one,
    // all the loops run the wrong way, and are kept as they are.
    let of_kind = |kind: LoopKind| {
        loops
            .iter()
            .filter(|l| l.kind == kind)
            .map(|l| l.coedges.as_slice())
            .collect::<Vec<_>>()
    };
    let (outers, inners) = (of_kind(LoopKind::Outer), of_kind(LoopKind::Inner));
    let on = |l: &[Coedge]| {
        let (from, to) = l[0].ends();
        l[0].pcurve.point(Umm((from.0 + to.0) / 2.)).0
    };
    if !outers.is_empty()
        && let Some(loose) = {
            let held = super::query::held_by(&outers, cell.tolerance);
            inners.iter().find(|l| !held(on(l)))
        }
    {
        let held = super::query::held_by(&inners, cell.tolerance);
        if !outers.iter().all(|l| held(on(l))) {
            return Err(DomainError::LooseInner(given(loops_given, loose)));
        }
    }
    Ok((super::Domain::new(loops), occ_map))
}

/// Parameter displacement below which moving a pcurve endpoint is unnecessary.
const ON_COVERTEX: f64 = 1e-9;

pub(super) fn uv_rounding(points: impl IntoIterator<Item = Point2>) -> f64 {
    rounding::of(rounding::size_of(points))
}

/// The loop of `coedges` with each edge's pcurve moved by the similarity taking its ends to the
/// covertices there, where that moves no point of it more than `tolerance`. A corner's covertex is
/// its vertex in `vertices` on the surface beside the coedge's start, on a limit of the surface a
/// coedge there runs along; where there is none, or a coedge there could not be moved, it is where
/// the loop has the coedges meet.
fn on_covertices(
    mut coedges: Vec<Coedge>,
    cell: &Cell<'_>,
    vertices: &HashMap<VertexId, Point3>,
) -> Vec<Coedge> {
    let (surface, tolerance) = (cell.surface, cell.tolerance);
    let n = coedges.len();
    let periods = surface.periods();
    let limits = coedges
        .iter()
        .map(|c| on_limit(surface, c))
        .collect::<Vec<_>>();
    let edge = |k: usize| matches!(coedges[k].kind, CoedgeKind::Edge { .. });
    // A covertex beside a coedge along a cut or a pole stays where that coedge meets its neighbour.
    let mut covertices = (0..n)
        .map(|k| {
            if !edge((k + n - 1) % n) || !edge(k) {
                return None;
            }
            let near = coedges[k].start.uv;
            let at = vertices.get(&coedges[k].start.vertex?)?;
            let uv = surface
                .project_for(
                    at,
                    Some(UVmm(near)),
                    crate::geometry::ProjectionRequest::Parameter(ON_COVERTEX.min(tolerance)),
                )
                .ok()?;
            let mut uv = uv.nearest_period(UVmm(near), periods).0;
            for (axis, limit) in [limits[(k + n - 1) % n], limits[k]].into_iter().flatten() {
                uv[axis] = limit;
            }
            ((uv - near).length() <= tolerance && super::build::cell_overshoot(cell, uv) == 0.)
                .then_some(uv)
        })
        .collect::<Vec<_>>();
    // Each coedge's pcurve and start, moved where it needs moving; `None` where it cannot be. A
    // corner with a coedge that cannot be moved keeps the loop's, and the coedges beside it are
    // tried again; only covertices are given up, so this ends.
    let planned = loop {
        let planned = (0..n)
            .map(|k| {
                let c = &coedges[k];
                if !edge(k) {
                    return Some(None);
                }
                let (from, to) = c.ends();
                let ends = [from, to].map(|u| c.pcurve.point(u).0);
                let next = (k + 1) % n;
                let at = [
                    covertices[k].unwrap_or(c.start.uv),
                    UVmm(covertices[next].unwrap_or(coedges[next].start.uv))
                        .nearest_period(UVmm(ends[1]), periods)
                        .0,
                ];
                let bound = uv_rounding([ends[0], ends[1], at[0], at[1]]);
                if (at[0] - ends[0]).length().max((at[1] - ends[1]).length()) <= bound {
                    return Some(None);
                }
                if super::build::cell_overshoot(cell, at[0]) > 0.
                    || super::build::cell_overshoot(cell, at[1]) > 0.
                {
                    return None;
                }
                let moved = snapped(&c.pcurve, (from.0, to.0), ends, at, tolerance)?;
                let certified =
                    super::build::certify_or_refine_in_cell(cell, &moved, from.0, to.0)?;
                Some(Some((certified, at[0])))
            })
            .collect::<Vec<_>>();
        let mut given_up = false;
        for k in (0..n).filter(|&k| planned[k].is_none()) {
            for corner in [k, (k + 1) % n] {
                given_up |= covertices[corner].take().is_some();
            }
        }
        if !given_up {
            break planned;
        }
    };
    for (c, moved) in coedges.iter_mut().zip(planned) {
        if let Some(Some((pcurve, start))) = moved {
            c.pcurve = pcurve;
            c.start.uv = start;
        }
    }
    coedges
}

/// The limit of `surface`'s parameters that `c` runs along, as its axis and value: a side of a
/// NURBS surface that does not wrap round, which both its ends are on.
fn on_limit(surface: &Surface, c: &Coedge) -> Option<(usize, f64)> {
    let (Surface::Nurbs(nurbs), CoedgeKind::Edge { .. }) = (surface, c.kind) else {
        return None;
    };
    let (low, high) = nurbs.nurbs().domain();
    let (from, to) = c.ends();
    let ends = [from, to].map(|u| c.pcurve.point(u).0);
    let periods = surface.periods();
    (0..2)
        .filter(|&axis| periods[axis].is_none())
        .flat_map(|axis| [(axis, low[axis]), (axis, high[axis])])
        .find(|&(axis, limit)| {
            let bound = rounding::of(rounding::size_of(ends).max(limit.abs()));
            ends.iter().all(|p| (p[axis] - limit).abs() <= bound)
        })
}

/// `pcurve` moved by the similarity that takes its points `from`, at the ends of `range`, to `to`,
/// as [`crate::geometry::Curve::scaled`] keeps its shape. `None` where the similarity could move a
/// point of it over `range` more than `tolerance`, by the boxes round its leaves, or its kind
/// cannot be scaled.
pub(super) fn snapped(
    pcurve: &Pcurve,
    range: (f64, f64),
    from: [Point2; 2],
    to: [Point2; 2],
    tolerance: f64,
) -> Option<Pcurve> {
    if matches!(pcurve.curve(), Curve::Polyline(_)) {
        return None;
    }
    let bound = uv_rounding([from[0], from[1], to[0], to[1]]);
    let (was, now) = (from[1] - from[0], to[1] - to[0]);
    if was.length() <= bound || now.length() <= bound {
        return None;
    }
    let scale = now.length() / was.length();
    let (sin, cos) = real::sin_cos(real::atan2(was.perp_dot(now), was.dot(now)));
    let turned = |v: Vector2| Vector2::new(cos * v.x - sin * v.y, sin * v.x + cos * v.y) * scale;
    let similar = |p: Point2| to[0] + turned(p - from[0]);
    // How far a point moves is convex in the point, so it is largest at a corner of a box round it.
    let moved = leaves(pcurve, range)
        .iter()
        .map(|leaf| leaf.aabb())
        .flat_map(|b| {
            [
                b.min,
                Point2::new(b.min.x, b.max.y),
                Point2::new(b.max.x, b.min.y),
                b.max,
            ]
        })
        .map(|p| (similar(p) - p).length())
        .fold(0., f64::max);
    if moved > tolerance {
        return None;
    }
    // The curve scaled about its own origin, then placed where the similarity takes that origin.
    let placed = pcurve.isometry();
    let x = turned(placed.transform_vector(Vector2::X)) / scale;
    let isometry = Isometry2::from_parts(
        similar(placed.transform_point(Point2::ZERO)),
        Rotate::from_columns(&[x, Vector2::new(-x.y, x.x)]),
    );
    let isometry = golf_spaces::Rigid::new(isometry).ok()?;
    // Unscaled where both its ends are still within the rounding of where they go.
    let unscaled = pcurve.with_isometry(isometry);
    let lands = [range.0, range.1]
        .iter()
        .zip(to)
        .all(|(&u, at)| unscaled.point(Umm(u)).0.distance(at) <= bound);
    match lands {
        true => Some(unscaled),
        false => pcurve.scaled_at(scale, isometry).ok(),
    }
}

/// The place in `given` of the loop that has the first edge of `closed`, a loop closed from them.
fn given(given: &[Vec<EdgeId>], closed: &[Coedge]) -> usize {
    let first = closed.iter().find_map(|c| match c.kind {
        CoedgeKind::Edge { edge, .. } => Some(edge),
        _ => None,
    });
    first
        .and_then(|edge| given.iter().position(|l| l.contains(&edge)))
        .unwrap_or(0)
}

/// Where to cut periodic parameter `axis`: as far as possible from every vertex, and outside the
/// loops that do not wrap round, where there is room.
fn cut(samples: &[Vec<Vec<Point2>>], axis: usize, period: f64) -> f64 {
    let mut spans = Vec::new();
    let mut points = Vec::new();
    for samples in samples {
        let ends = samples
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| (s[0][axis], s[s.len() - 1][axis]))
            .collect::<Vec<_>>();
        if ends.is_empty() {
            continue;
        }
        points.extend(ends.iter().flat_map(|&(a, b)| [a, b]));
        // Along the pcurves, and across each join reduced to within half a period.
        let along = ends.iter().map(|(a, b)| b - a).sum::<f64>();
        let across = (0..ends.len())
            .map(|i| {
                let jump = ends[(i + 1) % ends.len()].0 - ends[i].1;
                jump - (jump / period).round() * period
            })
            .sum::<f64>();
        if (along + across).abs() < period / 2. {
            let values = samples.iter().flatten().map(|p| p[axis]);
            let (low, high) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                (lo.min(x), hi.max(x))
            });
            spans.push((low, high));
        }
    }
    let with_spans = spans
        .iter()
        .copied()
        .chain(points.iter().map(|&x| (x, x)))
        .collect::<Vec<_>>();
    let only_points = points.iter().map(|&x| (x, x)).collect::<Vec<_>>();
    // A loop that covers all but a sliver of a period, such as a strip one turn round a
    // cylinder, is cut, rather than the sliver beside it.
    match largest_gap(&with_spans, period) {
        Some((width, middle)) if width >= MIN_GAP * period => middle,
        _ => largest_gap(&only_points, period).map_or(0., |(_, middle)| middle),
    }
}

/// The length and the middle of the longest part of a circle of length `period` that none of
/// `spans` covers, or `None` where they cover all of it. With no spans, it is all of it, and its
/// middle is 0.
fn largest_gap(spans: &[(f64, f64)], period: f64) -> Option<(f64, f64)> {
    if spans.iter().any(|(low, high)| high - low >= period) {
        return None;
    }
    // Each span as arcs inside one period, an arc that runs past its end split there.
    let mut arcs = spans
        .iter()
        .flat_map(|&(low, high)| {
            let start = low.rem_euclid(period);
            let end = start + (high - low);
            match end > period {
                true => vec![(start, period), (0., end - period)],
                false => vec![(start, end)],
            }
        })
        .collect::<Vec<_>>();
    if arcs.is_empty() {
        return Some((period, 0.));
    }
    arcs.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Merge the arcs, then find the widest gap between one and the next round the circle.
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (start, end) in arcs {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let first = merged[0];
    let last = merged[merged.len() - 1];
    let mut best = (first.0 + period - last.1, (last.1 + first.0 + period) / 2.);
    for (a, b) in merged.iter().zip(merged.iter().skip(1)) {
        let gap = b.0 - a.1;
        if gap > best.0 {
            best = (gap, (a.1 + b.0) / 2.);
        }
    }
    (best.0 > 0.).then_some(best)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct RawCrossing {
    pub(super) t: f64,
    pub(super) axis: usize,
    pub(super) direction: i64,
    pub(super) uv: Point2,
    pub(super) incident_other_cell: i64,
    pub(super) uv_tol: [f64; 2],
    pub(super) spatial_tol: f64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CutTransition {
    pub(super) t: f64,
    pub(super) leave_side: Side,
    pub(super) enter_side: Side,
    pub(super) leave_uv: Point2,
    pub(super) enter_uv: Point2,
}

fn wrap_free_coordinate(
    cell: &Cell<'_>,
    fixed_axis: usize,
    fixed_value: f64,
    value: f64,
    cell_index: i64,
    extra_tol: f64,
    spatial_tol: f64,
) -> f64 {
    let other = 1 - fixed_axis;
    match cell.axes[other] {
        ParameterLimits::Periodic { start, period } => {
            let shifted = value - cell_index as f64 * period;
            let round_bound =
                uv_rounding([Point2::new(shifted, start), Point2::new(start + period, 0.)]);
            let bound = round_bound.max(extra_tol);
            let can_snap = |wall: f64| {
                let dist = (shifted - wall).abs();
                if dist <= round_bound {
                    return true;
                }
                if dist > bound {
                    return false;
                }
                let mut before = Point2::ZERO;
                before[fixed_axis] = fixed_value;
                before[other] = shifted;
                let mut after = before;
                after[other] = wall;
                let p_before = cell.surface.point(UVmm(before));
                let p_after = cell.surface.point(UVmm(after));
                let limit = spatial_tol + rounding::of(rounding::size_of([p_before, p_after]));
                (p_after - p_before).length() <= limit
            };
            if can_snap(start) {
                start
            } else if can_snap(start + period) {
                start + period
            } else {
                let w = start + (shifted - start).rem_euclid(period);
                if w >= start + period { start } else { w }
            }
        }
        ParameterLimits::Open { .. } => value,
    }
}

pub(super) fn strictly_between(t: f64, a: f64, b: f64) -> bool {
    a.min(b) < t && t < a.max(b)
}

fn has_resolved_excursion(
    samples: &[(f64, Point2)],
    t_a: f64,
    t_b: f64,
    ref_uv: Point2,
    uv_tol: [f64; 2],
) -> bool {
    samples.iter().any(|&(ts, ps)| {
        strictly_between(ts, t_a, t_b)
            && ((ps.x - ref_uv.x).abs() > uv_tol[0] || (ps.y - ref_uv.y).abs() > uv_tol[1])
    })
}

fn axis_rounding(a: Point2, b: Point2) -> [f64; 2] {
    [
        rounding::of(a.x.abs().max(b.x.abs())),
        rounding::of(a.y.abs().max(b.y.abs())),
    ]
}

/// Groups coincident crossings into net interior transitions.
pub(super) fn canonical_transitions(
    cell: &Cell<'_>,
    ends: [(f64, Point2); 2],
    samples: &[(f64, Point2)],
    mut raw: Vec<RawCrossing>,
) -> Result<Vec<CutTransition>, DomainError> {
    let [(from, start_uv), (to, end_uv)] = ends;
    let range_size = rounding::range_size(from, to);
    let param_bound = rounding::of(range_size);
    let periods = cell.surface.periods();
    let net_steps = |slice: &[RawCrossing]| -> (i64, i64) {
        slice.iter().fold((0_i64, 0_i64), |(u, v), c| match c.axis {
            0 => (u + c.direction, v),
            _ => (u, v + c.direction),
        })
    };
    let verified_corner_rep =
        |slice: &[RawCrossing], du: i64, dv: i64| -> Option<(RawCrossing, Point2, Point2)> {
            let leave_u = Side::leaving(0, du.signum());
            let leave_v = Side::leaving(1, dv.signum());
            let leave_uv = Point2::new(cell.value(leave_u), cell.value(leave_v));
            let enter_uv = Point2::new(
                cell.value(leave_u.opposite()),
                cell.value(leave_v.opposite()),
            );
            let (rep, _, _) = slice.iter().copied().try_fold(None, |best, c| {
                let snapped = UVmm(leave_uv).nearest_period(UVmm(c.uv), periods);
                let p_raw = cell.surface.point(UVmm(c.uv));
                let p_corner = cell.surface.point(snapped);
                let dist = (p_corner - p_raw).length();
                let limit = c.spatial_tol + rounding::of(rounding::size_of([p_raw, p_corner]));
                if !dist.is_finite() || dist > limit {
                    return None;
                }
                let at_end = c.t == from || c.t == to;
                let replace =
                    best.is_none_or(|(_, best_end, best_dist): (RawCrossing, bool, f64)| {
                        at_end
                            .cmp(&best_end)
                            .then_with(|| dist.total_cmp(&best_dist))
                            .is_lt()
                    });
                Some(if replace {
                    Some((c, at_end, dist))
                } else {
                    best
                })
            })??;
            Some((rep, leave_uv, enter_uv))
        };
    if from <= to {
        raw.sort_by(|a, b| a.t.total_cmp(&b.t));
    } else {
        raw.sort_by(|a, b| b.t.total_cmp(&a.t));
    }

    let mut clustered: Vec<(CutTransition, Point2)> = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let first = raw[i];
        let mut end = i + 1;
        while end < raw.len() {
            let next = raw[end];
            if next.t == first.t {
                end += 1;
                continue;
            }
            let round_uv = axis_rounding(first.uv, next.uv);
            let uv_tol = [
                round_uv[0].max(first.uv_tol[0]).max(next.uv_tol[0]),
                round_uv[1].max(first.uv_tol[1]).max(next.uv_tol[1]),
            ];
            if (next.t - first.t).abs() <= param_bound
                && (next.uv.x - first.uv.x).abs() <= uv_tol[0]
                && (next.uv.y - first.uv.y).abs() <= uv_tol[1]
                && !has_resolved_excursion(samples, first.t, next.t, first.uv, uv_tol)
            {
                end += 1;
            } else {
                break;
            }
        }
        let mut cluster = &raw[i..end];
        let (mut du, mut dv) = net_steps(cluster);
        // Always verify joint corner displacement against local spatial precision and pick a
        // verified member's parameter (closest in 3D, preferring strictly interior parameters)
        // in one pass. Failing distinct-t clusters stay split at the equal-t boundary; failing
        // equal-t clusters cannot be separated without a zero-width piece and return ambiguity.
        let mut corner_rep = (du != 0 && dv != 0)
            .then(|| verified_corner_rep(cluster, du, dv))
            .flatten();
        if du != 0 && dv != 0 && corner_rep.is_none() {
            let all_same_t = cluster.iter().all(|c| c.t == first.t);
            if all_same_t {
                return Err(DomainError::Fit(crate::geometry::FitError::Ambiguous));
            }
            let mut eq_end = i + 1;
            while eq_end < end && raw[eq_end].t == first.t {
                eq_end += 1;
            }
            end = eq_end;
            cluster = &raw[i..end];
            (du, dv) = net_steps(cluster);
            if du != 0 && dv != 0 {
                corner_rep = verified_corner_rep(cluster, du, dv);
                if corner_rep.is_none() {
                    return Err(DomainError::Fit(crate::geometry::FitError::Ambiguous));
                }
            }
        }
        i = end;
        if du == 0 && dv == 0 {
            continue;
        }
        if let Some((rep, leave_uv, enter_uv)) = corner_rep {
            let leave_u = Side::leaving(0, du.signum());
            let enter_u = leave_u.opposite();
            clustered.push((
                CutTransition {
                    t: rep.t,
                    leave_side: leave_u,
                    enter_side: enter_u,
                    leave_uv,
                    enter_uv,
                },
                rep.uv,
            ));
            continue;
        }
        let (axis, net) = if du != 0 { (0, du) } else { (1, dv) };
        let rep = cluster
            .iter()
            .find(|c| c.axis == axis && c.direction.signum() == net.signum())
            .copied()
            .unwrap_or(cluster[0]);
        let leave_side = Side::leaving(axis, net.signum());
        let enter_side = leave_side.opposite();
        let other = 1 - axis;
        let leave_wall = cell.value(leave_side);
        let v_cut = wrap_free_coordinate(
            cell,
            axis,
            leave_wall,
            rep.uv[other],
            rep.incident_other_cell,
            rep.uv_tol[other],
            rep.spatial_tol,
        );
        let mut leave_uv = Point2::ZERO;
        leave_uv[axis] = leave_wall;
        leave_uv[other] = v_cut;
        let mut enter_uv = Point2::ZERO;
        enter_uv[axis] = cell.value(enter_side);
        enter_uv[other] = v_cut;
        clustered.push((
            CutTransition {
                t: rep.t,
                leave_side,
                enter_side,
                leave_uv,
                enter_uv,
            },
            rep.uv,
        ));
    }

    Ok(clustered
        .into_iter()
        .filter(|&(tr, raw_uv)| {
            let start_round = axis_rounding(raw_uv, start_uv);
            let end_round = axis_rounding(raw_uv, end_uv);
            let at_start = tr.t == from
                || ((tr.t - from).abs() <= param_bound
                    && (raw_uv.x - start_uv.x).abs() <= start_round[0]
                    && (raw_uv.y - start_uv.y).abs() <= start_round[1]
                    && !has_resolved_excursion(samples, from, tr.t, start_uv, start_round));
            let at_end = tr.t == to
                || ((tr.t - to).abs() <= param_bound
                    && (raw_uv.x - end_uv.x).abs() <= end_round[0]
                    && (raw_uv.y - end_uv.y).abs() <= end_round[1]
                    && !has_resolved_excursion(samples, tr.t, to, end_uv, end_round));
            !at_start && !at_end
        })
        .map(|(tr, _)| tr)
        .collect())
}

/// Splits `open` at cell cuts, moving and trimming each piece into `cell`.
pub(super) fn split_known(
    cell: &Cell<'_>,
    open: &Open,
    samples: &[(f64, Point2)],
) -> Result<Vec<CutPiece>, DomainError> {
    let mut raw = Vec::new();
    for pair in samples.windows(2) {
        let ((ta, a), (tb, b)) = (pair[0], pair[1]);
        let (ca, cb) = (cell.cell_coords(&a), cell.cell_coords(&b));
        let mid_cell = cell.interior_cell([a, b], (a + b) / 2.);
        let mut found = (0..2)
            .flat_map(|axis| {
                let cuts = match cell.axes[axis] {
                    ParameterLimits::Periodic { start, period } => {
                        let (low, high) = (ca[axis].min(cb[axis]), ca[axis].max(cb[axis]));
                        Some((low + 1..=high).map(move |k| start + k as f64 * period))
                    }
                    ParameterLimits::Open { .. } => None,
                };
                let direction = (cb[axis] - ca[axis]).signum();
                let other = 1 - axis;
                cuts.into_iter().flatten().map(move |boundary| {
                    let t = bisect(ta, tb, |t| open.at(t)[axis] - boundary);
                    RawCrossing {
                        t,
                        axis,
                        direction,
                        uv: open.at(t),
                        incident_other_cell: mid_cell[other],
                        uv_tol: [0., 0.],
                        spatial_tol: cell.tolerance,
                    }
                })
            })
            .collect::<Vec<_>>();
        if ta <= tb {
            found.sort_by(|x, y| x.t.total_cmp(&y.t));
        } else {
            found.sort_by(|x, y| y.t.total_cmp(&x.t));
        }
        raw.extend(found);
    }
    let (from, to) = open.ends();
    let transitions = canonical_transitions(
        cell,
        [(from, open.at(from)), (to, open.at(to))],
        samples,
        raw,
    )?;
    let (dom_lo, dom_hi) = open.pcurve.domain();
    let whole = transitions.is_empty() && open.range == (dom_lo.0, dom_hi.0);
    let count = transitions.len() + 1;
    (0..count)
        .map(|j| {
            let (t0, enters, start_uv) = match j {
                0 => (from, None, None),
                _ => {
                    let tr = transitions[j - 1];
                    (tr.t, Some(tr.enter_side), Some(tr.enter_uv))
                }
            };
            let (t1, leaves, end_uv) = match transitions.get(j) {
                Some(&tr) => (tr.t, Some(tr.leave_side), Some(tr.leave_uv)),
                None => (to, None, None),
            };
            let middle = open.at((t0 + t1) / 2.);
            let interior = samples
                .iter()
                .filter(|(t, _)| strictly_between(*t, t0, t1))
                .map(|&(_, p)| p)
                .chain([middle]);
            let shift = cell.period_shift(cell.interior_cell(interior, middle));
            let moved = open
                .pcurve
                .translated(shift)
                .map_err(crate::geometry::GeometryError::from)?;
            let (t_lo, t_hi) = (t0.min(t1), t0.max(t1));
            let pcurve = if transitions.is_empty() {
                moved
            } else {
                moved.piece(t_lo, t_hi).unwrap_or(moved)
            };
            let mut points = vec![start_uv.unwrap_or_else(|| open.at(t0) + shift)];
            points.extend(
                samples
                    .iter()
                    .filter(|(t, _)| strictly_between(*t, t0, t1))
                    .map(|(_, p)| p + shift),
            );
            points.push(end_uv.unwrap_or_else(|| open.at(t1) + shift));
            Ok(CutPiece {
                edge: open.edge,
                reversed: open.reversed,
                pcurve,
                from: t0,
                to: t1,
                whole,
                points,
                start_vertex: (j == 0).then_some(open.start),
                end_vertex: (j + 1 == count).then_some(open.end),
                enters,
                leaves,
                occ: None,
            })
        })
        .collect()
}

/// Where `f` is zero between `a` and `b`, where it changes sign.
fn bisect(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let (fa, fb) = (f(a), f(b));
    // Where rounding leaves no change of sign, the zero is at the end nearer it.
    if fa == 0. || (fa < 0.) == (fb < 0.) {
        return match fa.abs() <= fb.abs() {
            true => a,
            false => b,
        };
    }
    let (mut a, mut b) = (a, b);
    let negative_at_a = fa < 0.;
    for _ in 0..BISECTIONS {
        let m = (a + b) / 2.;
        if m == a || m == b {
            break;
        }
        let fm = f(m);
        if fm == 0. {
            return m;
        }
        match (fm < 0.) == negative_at_a {
            true => a = m,
            false => b = m,
        }
    }
    (a + b) / 2.
}

/// Marks where one piece ends and the next starts at a singularity with a different free
/// parameter: the loop leaves by that side there and arrives from it again.
fn mark_singular_joins(cell: &Cell, pieces: &mut [CutPiece]) {
    let n = pieces.len();
    for i in 0..n {
        let j = (i + 1) % n;
        if pieces[i].leaves.is_some() {
            continue;
        }
        let (end, start) = (pieces[i].end(), pieces[j].start());
        if (end - start).length() <= cell.tolerance {
            continue;
        }
        if let (Some(side), Some(other)) = (cell.singular_side(&end), cell.singular_side(&start))
            && side == other
        {
            let last = pieces[i].points.len() - 1;
            pieces[i].points[last] = cell.snapped(side, end);
            pieces[i].leaves = Some(side);
            pieces[j].points[0] = cell.snapped(side, start);
            pieces[j].enters = Some(side);
        }
    }
}

/// Marks where one piece ends and the next starts on opposite walls (or corners) of a periodic cut.
fn mark_period_joins(cell: &Cell, pieces: &mut [CutPiece]) {
    let n = pieces.len();
    for i in 0..n {
        let j = (i + 1) % n;
        if pieces[i].leaves.is_some() || pieces[j].enters.is_some() {
            continue;
        }
        let (end, start) = (pieces[i].end(), pieces[j].start());
        let bound = uv_rounding([end, start]).max(cell.tolerance);
        let axis_jump = [0, 1].map(|axis| {
            let ParameterLimits::Periodic { period, .. } = cell.axes[axis] else {
                return None;
            };
            let diff = end[axis] - start[axis];
            if (diff.abs() - period).abs() > bound {
                return None;
            }
            let leave_side = Side::leaving(axis, diff.signum() as i64);
            let enter_side = leave_side.opposite();
            let leave_wall = cell.value(leave_side);
            let enter_wall = cell.value(enter_side);
            if (end[axis] - leave_wall).abs() > bound || (start[axis] - enter_wall).abs() > bound {
                return None;
            }
            let on_wall = |piece: &CutPiece, wall: f64| {
                piece.points.iter().all(|p| (p[axis] - wall).abs() <= bound)
            };
            if on_wall(&pieces[i], leave_wall) || on_wall(&pieces[j], enter_wall) {
                return None;
            }
            Some((leave_side, enter_side, leave_wall, enter_wall))
        });
        let (leave_side, enter_side, leave_uv, enter_uv) = match axis_jump {
            [Some((lu, eu, lwu, ewu)), Some((_, _, lwv, ewv))] => {
                (lu, eu, Point2::new(lwu, lwv), Point2::new(ewu, ewv))
            }
            [Some((leave_side, enter_side, leave_wall, enter_wall)), None] => {
                if (end[1] - start[1]).abs() > bound {
                    continue;
                }
                let v_cut = wrap_free_coordinate(
                    cell,
                    0,
                    leave_wall,
                    0.5 * (end[1] + start[1]),
                    0,
                    bound,
                    cell.tolerance,
                );
                (
                    leave_side,
                    enter_side,
                    Point2::new(leave_wall, v_cut),
                    Point2::new(enter_wall, v_cut),
                )
            }
            [None, Some((leave_side, enter_side, leave_wall, enter_wall))] => {
                if (end[0] - start[0]).abs() > bound {
                    continue;
                }
                let u_cut = wrap_free_coordinate(
                    cell,
                    1,
                    leave_wall,
                    0.5 * (end[0] + start[0]),
                    0,
                    bound,
                    cell.tolerance,
                );
                (
                    leave_side,
                    enter_side,
                    Point2::new(u_cut, leave_wall),
                    Point2::new(u_cut, enter_wall),
                )
            }
            [None, None] => continue,
        };
        let last = pieces[i].points.len() - 1;
        pieces[i].points[last] = leave_uv;
        pieces[i].leaves = Some(leave_side);
        pieces[j].points[0] = enter_uv;
        pieces[j].enters = Some(enter_side);
    }
}

/// Whether the loop of `coedges` runs anticlockwise round the region it bounds, in the sense
/// `sense`, 1 for the surface's own and -1 against it ([`super::query::loop_winding`]). A loop
/// that bounds nothing does not.
fn runs_anticlockwise(coedges: &[Coedge], sense: f64) -> bool {
    super::query::loop_winding(coedges).is_some_and(|w| sense * f64::from(w) > 0.)
}

/// The chains joined into loops by coedges along the sides of the cell.
fn join(cell: &Cell, chains: Vec<Vec<CutPiece>>) -> Result<Vec<ClosedLoop>, DomainError> {
    // Where each chain arrives from the sides, and where along the periodic sides coedges split
    // so that the two sides of each cut match.
    let entries = chains
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let first = &c[0];
            first
                .enters
                .map(|side| (side, cell.position(side, &first.start()), i))
        })
        .collect::<Vec<_>>();
    let breaks = |axis: usize| {
        let along = 1 - axis;
        let mut values = chains
            .iter()
            .flat_map(|c| {
                [
                    (c[0].enters, c[0].start()),
                    (c[c.len() - 1].leaves, c[c.len() - 1].end()),
                ]
            })
            .filter_map(|(side, p)| side.filter(|s| s.axis() == axis).map(|_| p[along]))
            .collect::<Vec<_>>();
        values.sort_by(f64::total_cmp);
        values
    };
    let breaks = [breaks(0), breaks(1)];

    // For each chain, the coedges along the sides after it, and the chain after those.
    let mut after = Vec::with_capacity(chains.len());
    for chain in &chains {
        let last = &chain[chain.len() - 1];
        let side = last.leaves.ok_or(DomainError::Unbounded {
            axis: 0,
            side: "a chain that does not leave",
        })?;
        after.push(walk(
            cell,
            &entries,
            &breaks,
            side,
            last.end(),
            last.end_vertex,
        )?);
    }

    // Each chain must follow exactly one other, or the loops do not close.
    let mut followed = vec![0; chains.len()];
    for (_, next) in &after {
        followed[*next] += 1;
    }
    if followed.iter().any(|&count| count != 1) {
        return Err(DomainError::Unjoined);
    }
    let mut used = vec![false; chains.len()];
    let mut loops = Vec::new();
    for first in 0..chains.len() {
        let mut coedges = Vec::new();
        let mut occs = Vec::new();
        let mut i = first;
        while !used[i] {
            used[i] = true;
            coedges.extend(chains[i].iter().map(CutPiece::coedge));
            occs.extend(chains[i].iter().map(|p| p.occ));
            let (limits, next) = &after[i];
            coedges.extend(limits.iter().cloned());
            occs.extend(core::iter::repeat_n(None, limits.len()));
            i = *next;
        }
        if !coedges.is_empty() {
            loops.push((Loop { coedges }, occs));
        }
    }
    Ok(loops)
}

/// The coedges along the sides from where a chain leaves, at `point` on `side`, to where the next
/// chain arrives, and that chain.
fn walk(
    cell: &Cell,
    entries: &[(Side, f64, usize)],
    breaks: &[Vec<f64>; 2],
    side: Side,
    point: Point2,
    vertex: Option<VertexId>,
) -> Result<(Vec<Coedge>, usize), DomainError> {
    let forwards = |a: f64, b: f64| match cell.anticlockwise {
        true => a < b,
        false => a > b,
    };
    let mut coedges = Vec::new();
    let (mut side, mut point, mut vertex) = (side, point, vertex);
    let mut from_corner = false;
    for _ in 0..=4 {
        let here = cell.position(side, &point);
        let next = entries
            .iter()
            .filter(|(s, at, _)| *s == side && (from_corner || at == &here || forwards(here, *at)))
            .min_by(|a, b| match cell.anticlockwise {
                true => a.1.total_cmp(&b.1),
                false => b.1.total_cmp(&a.1),
            });
        if let Some(&(_, at, chain)) = next {
            let target = cell.snapped(side, position_point(side, at, &point));
            along(cell, breaks, side, point, target, vertex, &mut coedges);
            return Ok((coedges, chain));
        }
        let turned = side.turned(cell.anticlockwise);
        // A singular side is one point in space, so a loop can run along it either way. Where
        // the way round finds no arrival before the side ends, the nearest one back along it is
        // the next.
        let singular = matches!(cell.axes[side.axis()], ParameterLimits::Open { .. });
        let back = entries
            .iter()
            .filter(|(s, _, _)| *s == side)
            .min_by(|a, b| (a.1 - here).abs().total_cmp(&(b.1 - here).abs()));
        if singular
            && !cell.exists(turned)
            && let Some(&(_, at, chain)) = back
        {
            let target = cell.snapped(side, position_point(side, at, &point));
            along(cell, breaks, side, point, target, vertex, &mut coedges);
            return Ok((coedges, chain));
        }
        if !cell.exists(turned) {
            return Err(DomainError::Unbounded {
                axis: 1 - side.axis(),
                side: match side {
                    Side::Bottom | Side::Left => "its low end",
                    Side::Top | Side::Right => "its high end",
                },
            });
        }
        let corner = cell.corner(side);
        along(cell, breaks, side, point, corner, vertex, &mut coedges);
        (side, point, vertex) = (turned, corner, None);
        from_corner = true;
    }
    Err(DomainError::Unbounded {
        axis: 0,
        side: "every side",
    })
}

/// The point on `side` `at` along it, with the other parameter taken from `like`.
fn position_point(side: Side, at: f64, like: &Point2) -> Point2 {
    match side {
        Side::Bottom => Point2::new(at, like.y),
        Side::Right => Point2::new(like.x, at),
        Side::Top => Point2::new(-at, like.y),
        Side::Left => Point2::new(like.x, -at),
    }
}

/// Coedges along `side` from `a` to `b`, split at `breaks` on a periodic side.
fn along(
    cell: &Cell,
    breaks: &[Vec<f64>; 2],
    side: Side,
    a: Point2,
    b: Point2,
    vertex: Option<VertexId>,
    out: &mut Vec<Coedge>,
) {
    let axis = side.axis();
    let other = 1 - axis;
    let (low, high) = (a[other].min(b[other]), a[other].max(b[other]));
    let mut stops = match cell.axes[axis] {
        ParameterLimits::Periodic { .. } => breaks[axis]
            .iter()
            .copied()
            .filter(|&x| low < x && x < high)
            .collect::<Vec<_>>(),
        ParameterLimits::Open { .. } => Vec::new(),
    };
    if b[other] < a[other] {
        stops.reverse();
    }
    let points = core::iter::once(a)
        .chain(stops.into_iter().map(|x| {
            let mut p = a;
            p[other] = x;
            p
        }))
        .chain(core::iter::once(b))
        .collect::<Vec<_>>();
    for (i, pair) in points.windows(2).enumerate() {
        let Ok((line, isometry)) = Line::between(&pair[0], &pair[1]) else {
            continue;
        };
        let Ok(isometry) = golf_spaces::Rigid::new(isometry) else {
            continue;
        };
        out.push(Coedge {
            kind: CoedgeKind::Limit(cell.limit(side)),
            pcurve: Pcurve::new(line.into(), isometry),
            start: DomainCovertex {
                uv: pair[0],
                vertex: if i == 0 { vertex } else { None },
            },
        });
    }
}

/// The loop round every side of the cell, for a face with no outer loop.
fn perimeter(cell: &Cell) -> Result<Loop, DomainError> {
    if SIDES.iter().any(|&s| !cell.exists(s)) {
        return Err(DomainError::NoOuterLoop);
    }
    let start = match cell.anticlockwise {
        true => Side::Bottom,
        false => Side::Left,
    };
    let mut coedges = Vec::new();
    let mut side = start;
    let mut point = cell.corner(start.turned(!cell.anticlockwise));
    let no_breaks = [Vec::new(), Vec::new()];
    for _ in 0..4 {
        let corner = cell.corner(side);
        along(cell, &no_breaks, side, point, corner, None, &mut coedges);
        point = corner;
        side = side.turned(cell.anticlockwise);
    }
    Ok(Loop { coedges })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_beside_arcs_that_meet_at_the_wrap() {
        const PERIOD: f64 = 20.;
        // A loop from -5 to 0, and vertices a rounding error either side of 0.
        let spans = [(-5., 0.), (-1e-15, -1e-15), (1e-15, 1e-15)];
        assert_eq!(
            largest_gap(&spans, PERIOD),
            Some((14.999999999999998, 7.500000000000001))
        );
    }

    #[test]
    fn crossing_at_the_start_of_a_step_is_there() {
        assert_eq!(bisect(2., 3., |t| t - 2.), 2.);
        assert_eq!(bisect(2., 3., |t| t - 3.), 3.);
        // Rounding puts the start a hair past the crossing.
        assert_eq!(bisect(2., 3., |t| t - 1.999_999_999_999_999), 2.);
    }

    #[test]
    fn gap_is_not_inside_a_span_past_the_wrap() {
        // A loop from -5 to 3 wraps to cover 15 to 20 and 0 to 3, and holds vertices at 1 and 3.
        let spans = [(-5., 3.), (1., 1.), (3., 3.), (3.5, 14.5)];
        assert_eq!(largest_gap(&spans, 20.), Some((0.5, 3.25)));
    }

    #[test]
    fn a_step_across_several_cuts_is_split_at_each() {
        // A line from 0.5 to 3.5 along `u`, of period 1, sampled only at its ends.
        let surface = Surface::Plane(crate::geometry::Plane);
        let cell = Cell {
            surface: &surface,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: 1.,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: 1e-9,
        };
        let (a, b) = (Point2::new(0.5, 0.), Point2::new(3.5, 1.));
        let (line, isometry) = Line::between(&a, &b).expect("the ends are apart");
        let span = line.length();
        let open = Open {
            edge: EdgeId(0),
            reversed: false,
            pcurve: Pcurve::new(
                crate::geometry::Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("finite line placement"),
            ),
            range: (0., span),
            start: VertexId(0),
            end: VertexId(1),
            start_at: None,
        };
        let pieces = split_known(&cell, &open, &[(0., a), (span, b)]).expect("split line");
        let ends = pieces
            .iter()
            .map(|p| (p.start().x, p.end().x))
            .collect::<Vec<_>>();
        assert_eq!(ends, [(0.5, 1.), (0., 1.), (0., 1.), (0., 0.5)]);
    }

    #[test]
    fn no_gap_where_spans_cover_the_circle() {
        assert_eq!(largest_gap(&[(0., 12.), (10., 20.)], 20.), None);
    }

    #[test]
    fn covertex_rounding_scales_with_uv_operands_and_trims_supported_known_pieces() {
        // Operand-scaled uv_rounding scales linearly at 1e6 UV translation and checks both sides.
        let near_zero = uv_rounding([Point2::new(0., 0.), Point2::new(1., 0.)]);
        let shifted = uv_rounding([Point2::new(1e6, 0.), Point2::new(1e6 + 1., 0.)]);
        assert_eq!(near_zero, rounding::of(1.));
        assert_eq!(shifted, rounding::of(1e6 + 1.));

        // Snapping skips a displacement under `uv_rounding` at `1e6` and snaps one above it.
        let far_a = Point2::new(1e6, 0.);
        let far_b = Point2::new(1e6 + 2., 0.);
        let (line, iso) = Line::between(&far_a, &far_b).expect("distinct");
        let pcurve = Pcurve::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(iso).expect("finite placement"),
        );
        let under = [far_a, far_b + Vector2::new(0., 0.5 * shifted)];
        let over = [far_a, far_b + Vector2::new(0., 2. * shifted)];
        let plane = Surface::Plane(crate::geometry::Plane);
        let coedge = |target: Point2| Coedge {
            kind: CoedgeKind::Edge {
                edge: EdgeId(0),
                reversed: false,
                range: None,
            },
            pcurve: pcurve.clone(),
            start: DomainCovertex {
                uv: target,
                vertex: None,
            },
        };
        // A 2-coedge loop whose second coedge starts at `under[1]` leaves the pcurve unmoved,
        // whereas `over[1]` moves it onto the covertex.
        let (back, back_iso) = Line::between(&far_b, &far_a).expect("back");
        let back_pc = Pcurve::new(
            Curve::Line(back),
            golf_spaces::Rigid::new(back_iso).expect("finite placement"),
        );
        let loop_under = vec![
            coedge(far_a),
            Coedge {
                kind: CoedgeKind::Edge {
                    edge: EdgeId(1),
                    reversed: false,
                    range: None,
                },
                pcurve: back_pc.clone(),
                start: DomainCovertex {
                    uv: under[1],
                    vertex: None,
                },
            },
        ];
        let plane_cell = Cell {
            surface: &plane,
            axes: [
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: 1e-3,
        };
        let kept = on_covertices(loop_under, &plane_cell, &HashMap::new());
        assert_eq!(kept[0].pcurve, pcurve);

        let loop_over = vec![
            coedge(far_a),
            Coedge {
                kind: CoedgeKind::Edge {
                    edge: EdgeId(1),
                    reversed: false,
                    range: None,
                },
                pcurve: back_pc,
                start: DomainCovertex {
                    uv: over[1],
                    vertex: None,
                },
            },
        ];
        let moved = on_covertices(loop_over, &plane_cell, &HashMap::new());
        assert_ne!(moved[0].pcurve, pcurve);
        assert!(
            moved[0].pcurve.point(Umm(2.)).0.distance(over[1]) <= shifted,
            "moved end missed covertex"
        );

        // split_known trims supported curves via `Pcurve::piece` and falls back for Sinusoid.
        let cell = Cell {
            surface: &plane,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: 1.,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: 1e-6,
        };
        let (la, lb) = (Point2::new(0.5, 0.), Point2::new(1.5, 0.));
        let (seg, seg_iso) = Line::between(&la, &lb).expect("seg");
        let open_line = Open {
            edge: EdgeId(10),
            reversed: false,
            pcurve: Pcurve::new(
                Curve::Line(seg),
                golf_spaces::Rigid::new(seg_iso).expect("finite placement"),
            ),
            range: (0., 1.),
            start: VertexId(0),
            end: VertexId(1),
            start_at: None,
        };
        let line_pieces = split_known(&cell, &open_line, &[(0., la), (1., lb)]).expect("split");
        assert_eq!(line_pieces.len(), 2);
        assert_eq!(line_pieces[0].pcurve.domain(), (Umm(0.), Umm(0.5)));
        assert_eq!(line_pieces[1].pcurve.domain(), (Umm(0.5), Umm(1.)));

        let sin_curve = Curve::Sinusoid(
            crate::geometry::Sinusoid::new(
                Vector2::new(1., 0.),
                Vector2::ZERO,
                Vector2::new(0., 0.1),
                1.,
                1.,
            )
            .expect("sin"),
        );
        let sin_open = Open {
            edge: EdgeId(11),
            reversed: false,
            pcurve: Pcurve::new(
                sin_curve,
                golf_spaces::Rigid::new(Isometry2::translation(0.5, 0.)).expect("finite placement"),
            ),
            range: (0., 1.),
            start: VertexId(0),
            end: VertexId(1),
            start_at: None,
        };
        let sin_samples = sin_open.samples([Some(1.), None]);
        let sin_pieces = split_known(&cell, &sin_open, &sin_samples).expect("split sin");
        assert_eq!(sin_pieces.len(), 2);
        // Sinusoid is unsupported by `Pcurve::piece`, so it keeps its span with `range: Some`.
        assert_eq!(sin_pieces[0].pcurve.domain(), (Umm(0.), Umm(1.)));
        assert!(matches!(
            sin_pieces[0].coedge().kind,
            CoedgeKind::Edge { range: Some(_), .. }
        ));
    }

    #[test]
    fn canonical_transitions_handles_clusters_endpoints_v_cut_and_grazing_cells() {
        let plane = Surface::Plane(crate::geometry::Plane);
        let torus_cell = Cell {
            surface: &plane,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: 1.,
                },
                ParameterLimits::Periodic {
                    start: 0.,
                    period: 1.,
                },
            ],
            anticlockwise: true,
            tolerance: 1e-6,
        };

        // 1. u-graze (+1, -1) + v-cross (+1) at the same t cancels u and emits only v-cross.
        let sample_pair = [(0., Point2::new(0.2, 0.2)), (1., Point2::new(0.2, 1.2))];
        let raw_crossing = |t: f64, axis: usize, direction: i64, uv: Point2| RawCrossing {
            t,
            axis,
            direction,
            uv,
            incident_other_cell: 0,
            uv_tol: [0., 0.],
            spatial_tol: torus_cell.tolerance,
        };
        let transitions = canonical_transitions(
            &torus_cell,
            sample_pair,
            &sample_pair,
            vec![
                raw_crossing(0.5, 0, 1, Point2::new(1., 1.)),
                raw_crossing(0.5, 1, 1, Point2::new(1., 1.)),
                raw_crossing(0.5, 0, -1, Point2::new(1., 1.)),
            ],
        )
        .expect("u-graze cancels");
        assert_eq!(transitions.len(), 1);
        assert_eq!(transitions[0].leave_side, Side::Top);
        assert_eq!(transitions[0].enter_side, Side::Bottom);

        // 2. v_cut near start - 1e-15 in cell 0 snaps to start (0.0), not start + period.
        let near_ends = [(0., Point2::new(0.5, 0.)), (1., Point2::new(1.5, 0.))];
        let near_start = canonical_transitions(
            &torus_cell,
            near_ends,
            &near_ends,
            vec![raw_crossing(0.5, 0, 1, Point2::new(1., -1e-15))],
        )
        .expect("near-start transition");
        assert_eq!(near_start.len(), 1);
        assert_eq!(near_start[0].leave_uv, Point2::new(1., 0.));
        assert_eq!(near_start[0].enter_uv, Point2::new(0., 0.));

        // 3. Equal-t torus corner crossings within spatial tolerance merge into one corner
        // transition rather than emitting a zero-width [t, t] piece.
        let equal_t_ends = [(0., Point2::new(0.5, 0.5)), (1., Point2::new(1.5, 1.5))];
        let equal_t_corner = canonical_transitions(
            &torus_cell,
            equal_t_ends,
            &equal_t_ends,
            vec![
                raw_crossing(0.5, 0, 1, Point2::new(1., 1. + 1e-7)),
                raw_crossing(0.5, 1, 1, Point2::new(1. - 1e-7, 1.)),
            ],
        )
        .expect("verified equal-t corner");
        assert_eq!(equal_t_corner.len(), 1);
        assert_eq!(equal_t_corner[0].leave_uv, Point2::new(1., 1.));
        assert_eq!(equal_t_corner[0].enter_uv, Point2::new(0., 0.));

        // 3b. Exact `tr.t == from` with UV projection drift is dropped so no zero-width [from,
        // from] piece can be emitted.
        let exact_end = canonical_transitions(
            &torus_cell,
            equal_t_ends,
            &equal_t_ends,
            vec![raw_crossing(0., 0, 1, Point2::new(1., 0.5))],
        )
        .expect("exact endpoint crossing dropped");
        assert!(exact_end.is_empty());

        // 4. Exact single-axis and torus-corner joins between adjacent pieces are recovered by
        // `mark_period_joins` without half-period teleportation or o_start branch-cut wraps.
        let make_piece = |edge: u64, a: Point2, b: Point2, len: f64| {
            let (line, iso) = Line::between(&a, &b).expect("valid distinct segment endpoints");
            CutPiece {
                edge: EdgeId(edge),
                reversed: false,
                pcurve: Pcurve::new(
                    Curve::Line(line),
                    golf_spaces::Rigid::new(iso).expect("finite placement"),
                ),
                from: 0.,
                to: len,
                whole: true,
                points: vec![a, b],
                start_vertex: Some(VertexId(0)),
                end_vertex: Some(VertexId(1)),
                enters: None,
                leaves: None,
                occ: None,
            }
        };
        let mut join_pieces = vec![
            make_piece(1, Point2::new(0.5, -1e-15), Point2::new(1.0, -1e-15), 0.5),
            make_piece(2, Point2::new(0.0, -1e-15), Point2::new(0.4, -1e-15), 0.4),
        ];
        mark_period_joins(&torus_cell, &mut join_pieces);
        assert_eq!(join_pieces[0].leaves, Some(Side::Right));
        assert_eq!(join_pieces[1].enters, Some(Side::Left));
        assert_eq!(join_pieces[0].end(), Point2::new(1.0, 0.));
        assert_eq!(join_pieces[1].start(), Point2::new(0.0, 0.));

        // Real torus surface: two diagonal pieces meeting at corner (u_p, v_p) / (0, 0) in both
        // directions snap to opposite corners whose raised 3D points match the shared vertex.
        let torus = Surface::Torus(crate::geometry::Torus::new(3., 1.).expect("valid torus"));
        let [Some(up), Some(vp)] = torus.periods() else {
            panic!("torus is periodic in both axes");
        };
        let real_torus_cell = Cell {
            surface: &torus,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: up,
                },
                ParameterLimits::Periodic {
                    start: 0.,
                    period: vp,
                },
            ],
            anticlockwise: true,
            tolerance: 1e-6,
        };
        let corner_vertex = torus.point(UVmm::new(0., 0.));
        for (a0, b0, a1, b1, exp_leave, exp_enter) in [
            (
                Point2::new(0.5 * up, 0.5 * vp),
                Point2::new(up, vp),
                Point2::new(0., 0.),
                Point2::new(0.4 * up, 0.4 * vp),
                Point2::new(up, vp),
                Point2::new(0., 0.),
            ),
            (
                Point2::new(0.4 * up, 0.4 * vp),
                Point2::new(0., 0.),
                Point2::new(up, vp),
                Point2::new(0.5 * up, 0.5 * vp),
                Point2::new(0., 0.),
                Point2::new(up, vp),
            ),
        ] {
            let mut corner_pieces = vec![make_piece(1, a0, b0, 1.), make_piece(2, a1, b1, 1.)];
            mark_period_joins(&real_torus_cell, &mut corner_pieces);
            assert_eq!(corner_pieces[0].end(), exp_leave);
            assert_eq!(corner_pieces[1].start(), exp_enter);
            assert!(corner_pieces[0].leaves.is_some() && corner_pieces[1].enters.is_some());
            let raised_leave = torus.point(UVmm(corner_pieces[0].end()));
            let raised_enter = torus.point(UVmm(corner_pieces[1].start()));
            let tol = rounding::of(rounding::size_of([
                corner_vertex,
                raised_leave,
                raised_enter,
            ]));
            assert!((raised_leave - corner_vertex).length() <= tol);
            assert!((raised_enter - corner_vertex).length() <= tol);
        }

        // 5. At origin = 1e6, two crossings 1e-8 apart at the SAME UV enclosing a resolved
        // interior sample in the next cell stay distinct in both traversal directions.
        const FAR: f64 = 1e6;
        for reversed in [false, true] {
            let (from, to) = if !reversed {
                (FAR, FAR + 1.)
            } else {
                (FAR + 1., FAR)
            };
            let t1 = FAR + 0.5;
            let t2 = FAR + 0.5 + 1e-8;
            let t_mid = 0.5 * (t1 + t2);
            let mut samples = vec![
                (FAR, Point2::new(0.5, 0.4)),
                (t1, Point2::new(1., 0.4)),
                (t_mid, Point2::new(1.01, 0.4)),
                (t2, Point2::new(1., 0.4)),
                (FAR + 1., Point2::new(0.5, 0.4)),
            ];
            if reversed {
                samples.reverse();
            }
            let far_same_uv = canonical_transitions(
                &torus_cell,
                [(from, Point2::new(0.5, 0.4)), (to, Point2::new(0.5, 0.4))],
                &samples,
                vec![
                    raw_crossing(t1, 0, 1, Point2::new(1., 0.4)),
                    raw_crossing(t2, 0, -1, Point2::new(1., 0.4)),
                ],
            )
            .expect("distinct same-uv crossings");
            assert_eq!(far_same_uv.len(), 2);
        }

        // 5b. Per-crossing local UV and spatial tolerances prevent a loose crossing from snapping
        // a well-resolved free coordinate at another crossing onto a torus wall, and verify raised
        // 3D motion before snapping beyond rounding.
        let local_ends = [
            (0., Point2::new(0.5 * up, 0.01)),
            (1., Point2::new(2.5 * up, 0.01)),
        ];
        let local_trs = canonical_transitions(
            &real_torus_cell,
            local_ends,
            &local_ends,
            vec![
                RawCrossing {
                    t: 0.25,
                    axis: 0,
                    direction: 1,
                    uv: Point2::new(up, 0.01),
                    incident_other_cell: 0,
                    uv_tol: [1e-1, 1e-1],
                    spatial_tol: 1e-6,
                },
                RawCrossing {
                    t: 0.75,
                    axis: 0,
                    direction: 1,
                    uv: Point2::new(2. * up, 0.01),
                    incident_other_cell: 0,
                    uv_tol: [1e-7, 1e-7],
                    spatial_tol: 1e-6,
                },
            ],
        )
        .expect("local tolerance transitions");
        assert_eq!(local_trs.len(), 2);
        // Neither crossing snaps v = 0.01 to 0.0: the first fails the 1e-6 spatial check on the
        // torus (radius 1 -> 0.01 mm > 1e-6), and the second keeps its own tight local tolerance.
        assert_eq!(local_trs[0].leave_uv.y, 0.01);
        assert_eq!(local_trs[1].leave_uv.y, 0.01);

        // 5b-ii. With only U translated to 1e6 and V near 0, two close roots on different axes
        // separated by a 1e-7 V excursion stay separate (U's 1e-6 rounding does not leak into V),
        // distinct-t near-corner roots whose combined corner exceeds `spatial_tol` stay separate
        // on a real torus, and equal-t roots whose single-axis moves each pass (0.8 * tol) but
        // combined corner move exceeds `spatial_tol` (~1.13 * tol) return Ambiguous.
        let shifted_u = (FAR / up).round() * up;
        let t_a = FAR + 0.5;
        let t_b = FAR + 0.5 + 1e-8;
        let t_m = 0.5 * (t_a + t_b);
        let sep_samples = [
            (FAR, Point2::new(shifted_u - 0.1, -0.1)),
            (t_a, Point2::new(shifted_u, -1e-7)),
            (t_m, Point2::new(shifted_u + 1e-7, -5e-8)),
            (t_b, Point2::new(shifted_u + 2e-7, 0.)),
            (FAR + 1., Point2::new(shifted_u + 0.1, 0.1)),
        ];
        let sep_trs = canonical_transitions(
            &real_torus_cell,
            [sep_samples[0], sep_samples[4]],
            &sep_samples,
            vec![
                RawCrossing {
                    t: t_a,
                    axis: 0,
                    direction: 1,
                    uv: Point2::new(shifted_u, -1e-7),
                    incident_other_cell: 0,
                    uv_tol: [0., 0.],
                    spatial_tol: 1e-9,
                },
                RawCrossing {
                    t: t_b,
                    axis: 1,
                    direction: 1,
                    uv: Point2::new(shifted_u + 2e-7, 0.),
                    incident_other_cell: 0,
                    uv_tol: [0., 0.],
                    spatial_tol: 1e-9,
                },
            ],
        )
        .expect("per-axis shifted crossings");
        assert_eq!(sep_trs.len(), 2);
        // Even with generous UV tolerance, merging distinct-t torus roots 1e-4 off the corner
        // fails the 1e-6 raised-point check and keeps both transitions separate.
        let torus_diag_ends = [
            (0., Point2::new(0.5 * up, 0.5 * vp)),
            (1., Point2::new(1.5 * up, 1.5 * vp)),
        ];
        let unmerged_corner = canonical_transitions(
            &real_torus_cell,
            torus_diag_ends,
            &torus_diag_ends,
            vec![
                RawCrossing {
                    t: 0.5,
                    axis: 0,
                    direction: 1,
                    uv: Point2::new(up, vp - 1e-4),
                    incident_other_cell: 0,
                    uv_tol: [1e-3, 1e-3],
                    spatial_tol: 1e-6,
                },
                RawCrossing {
                    t: 0.5 + 1e-13,
                    axis: 1,
                    direction: 1,
                    uv: Point2::new(up + 1e-4, vp),
                    incident_other_cell: 0,
                    uv_tol: [1e-3, 1e-3],
                    spatial_tol: 1e-6,
                },
            ],
        )
        .expect("distinct-t unmerged corner");
        assert_eq!(unmerged_corner.len(), 2);
        // Equal-t torus crossings where each single-axis snap is 0.8 * spatial_tol (so each
        // passes single-axis verification) but the combined 2-axis corner snap is ~1.13 * tol
        // return Ambiguous rather than publishing an off-tolerance corner.
        let derivs_corner = torus.derivatives(UVmm::new(up, vp));
        let du_08 = 0.8 * real_torus_cell.tolerance / derivs_corner[0].length();
        let dv_08 = 0.8 * real_torus_cell.tolerance / derivs_corner[1].length();
        let off_corner_uv = Point2::new(up - du_08, vp - dv_08);
        assert!(matches!(
            canonical_transitions(
                &real_torus_cell,
                torus_diag_ends,
                &torus_diag_ends,
                vec![
                    RawCrossing {
                        t: 0.5,
                        axis: 0,
                        direction: 1,
                        uv: off_corner_uv,
                        incident_other_cell: 0,
                        uv_tol: [1e-3, 1e-3],
                        spatial_tol: real_torus_cell.tolerance,
                    },
                    RawCrossing {
                        t: 0.5,
                        axis: 1,
                        direction: 1,
                        uv: off_corner_uv,
                        incident_other_cell: 0,
                        uv_tol: [1e-3, 1e-3],
                        spatial_tol: real_torus_cell.tolerance,
                    },
                ],
            ),
            Err(DomainError::Fit(crate::geometry::FitError::Ambiguous))
        ));

        // Distinct-t verified torus corner roots emit a verified member's parameter rather than
        // an unverified midpoint, and stay split when an interior sample bows away from the corner.
        let t_r1 = 0.5;
        let t_r2 = 0.5 + 1e-13;
        let t_rmid = 0.5 * (t_r1 + t_r2);
        let verified_u = RawCrossing {
            t: t_r1,
            axis: 0,
            direction: 1,
            uv: Point2::new(up, vp - 1e-7),
            incident_other_cell: 0,
            uv_tol: [1e-6, 1e-6],
            spatial_tol: real_torus_cell.tolerance,
        };
        let verified_v = RawCrossing {
            t: t_r2,
            axis: 1,
            direction: 1,
            uv: Point2::new(up + 1e-7, vp),
            incident_other_cell: 0,
            uv_tol: [1e-6, 1e-6],
            spatial_tol: real_torus_cell.tolerance,
        };
        let merged_member = canonical_transitions(
            &real_torus_cell,
            torus_diag_ends,
            &torus_diag_ends,
            vec![verified_u, verified_v],
        )
        .expect("verified distinct-t corner merges");
        assert_eq!(merged_member.len(), 1);
        // `verified_u` is closer in 3D (~1e-7 along the tube) than `verified_v` (~4/3 * 1e-7).
        assert_eq!(merged_member[0].t, t_r1);

        let bowed_samples = [
            torus_diag_ends[0],
            (t_r1, verified_u.uv),
            (t_rmid, Point2::new(up + 1e-3, vp - 1e-3)),
            (t_r2, verified_v.uv),
            torus_diag_ends[1],
        ];
        let split_bowed = canonical_transitions(
            &real_torus_cell,
            torus_diag_ends,
            &bowed_samples,
            vec![verified_u, verified_v],
        )
        .expect("bowed interior excursion keeps distinct-t roots separate");
        assert_eq!(split_bowed.len(), 2);

        // 5c. `on_covertices` refuses to move a covertex or pcurve outside a periodic cell wall
        // even when the projected vertex lies within `cell.tolerance`.
        let cyl = Surface::Cylinder(crate::geometry::Cylinder::new(1.).expect("valid cylinder"));
        let cyl_period = cyl.periods()[0].expect("cylinder u is periodic");
        let cyl_cell = Cell {
            surface: &cyl,
            axes: [
                ParameterLimits::Periodic {
                    start: 0.,
                    period: cyl_period,
                },
                ParameterLimits::Open {
                    low: None,
                    high: None,
                },
            ],
            anticlockwise: true,
            tolerance: 1e-2,
        };
        let (p_a, p_b) = (Point2::new(1e-4, 0.), Point2::new(1., 1.));
        let (l_ab, iso_ab) = Line::between(&p_a, &p_b).expect("ab");
        let (l_ba, iso_ba) = Line::between(&p_b, &p_a).expect("ba");
        let pc_ab = Pcurve::new(
            Curve::Line(l_ab),
            golf_spaces::Rigid::new(iso_ab).expect("finite placement"),
        );
        let pc_ba = Pcurve::new(
            Curve::Line(l_ba),
            golf_spaces::Rigid::new(iso_ba).expect("finite placement"),
        );
        let outside_vertex = cyl.point(UVmm::new(-1e-3, 0.));
        let mut verts = HashMap::new();
        verts.insert(VertexId(0), outside_vertex);
        let kept_inside = on_covertices(
            vec![
                Coedge {
                    kind: CoedgeKind::Edge {
                        edge: EdgeId(0),
                        reversed: false,
                        range: None,
                    },
                    pcurve: pc_ab.clone(),
                    start: DomainCovertex {
                        uv: p_a,
                        vertex: Some(VertexId(0)),
                    },
                },
                Coedge {
                    kind: CoedgeKind::Edge {
                        edge: EdgeId(1),
                        reversed: false,
                        range: None,
                    },
                    pcurve: pc_ba,
                    start: DomainCovertex {
                        uv: p_b,
                        vertex: None,
                    },
                },
            ],
            &cyl_cell,
            &verts,
        );
        assert_eq!(kept_inside[0].start.uv, p_a);
        assert_eq!(kept_inside[0].pcurve, pc_ab);

        // 6. Grazing from below (`u = 1 - (t - 0.5)^2` touching cut at t = 0.5) picks cell 0,
        // not cell 1 (where the arithmetic midpoint lies on the boundary).
        let below_samples = [
            Point2::new(1. - 0.25, 0.),
            Point2::new(1., 0.5),
            Point2::new(1. - 0.25, 1.),
        ];
        assert_eq!(
            torus_cell.interior_cell(below_samples, Point2::new(1., 0.5)),
            [0, 0]
        );
    }
}
