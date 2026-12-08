/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A face's boundary in its periodic parameters: the source's loops with the coedges along the
//! cuts left out, the pieces of each edge joined back across them, and the pieces along a pole
//! joined into one run, reading the loops from a [`MeshSource`].

use golf_spaces::Coords;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::rounding;

use super::Corner;
use super::Curves;
use crate::mesh::Boundary;
use crate::mesh::MeshSource;
use crate::mesh::SourceCoedge;
use crate::mesh::SourceKind;
use crate::mesh::SurfaceMap;
use crate::mesh::TriangulationError;

/// How far apart two parameters of an edge can be and still be one place, relative to the larger
/// of the parameter's size and 1.
const ROUNDING: f64 = 1e-9;

/// What a constraint edge of a face's triangulation lies along.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in crate::mesh) enum Chord<E> {
    /// Not a constraint.
    #[default]
    Interior,
    /// The part of `edge` from parameter `from` to `to`, in the direction the triangulation's
    /// edge runs.
    Edge { edge: E, from: f64, to: f64 },
    /// Along a pole or an apex, where every point is one vertex.
    Pole,
}

/// A coedge of a face's loops other than one along a cut.
struct Piece<V, E> {
    /// Its loop and place in the loop.
    at: (usize, usize),
    kind: SourceKind<E>,
    start: Point2,
    /// Where the loop leaves the coedge: the next coedge's start.
    end: Point2,
    start_vertex: Option<Corner<V, E>>,
    /// Whether the next coedge runs along a cut, so that this piece continues past it.
    to_cut: bool,
    /// The piece after it, in its own loop or past a cut.
    next: usize,
}

/// How far apart, as a share of the face's extent in its parameters, two covertices of one vertex
/// can be and be one point, if they are also within its tolerance in space.
const SAME_PLACE: f64 = 1e-4;

/// Where each edge a face uses lies in its parameters.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(in crate::mesh) struct EdgeUses<E> {
    pieces: Vec<EdgePiece<E>>,
}

/// A piece of an edge in a face's loops.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct EdgePiece<E> {
    edge: E,
    from: f64,
    to: f64,
    /// Its loop and place in the loop.
    at: (usize, usize),
    /// How far its pcurve's ends are from where it starts and ends in the parameters.
    gaps: Option<[Vector2; 2]>,
}

impl<E> Default for EdgeUses<E> {
    fn default() -> Self {
        Self { pieces: Vec::new() }
    }
}

impl<E: Copy + PartialEq> EdgeUses<E> {
    pub fn try_rebind<X>(&mut self, edge: impl Fn(E) -> Result<E, X>) -> Result<(), X> {
        self.pieces.iter_mut().try_for_each(|piece| {
            piece.edge = edge(piece.edge)?;
            Ok(())
        })
    }

    /// The face's parameters at parameter `t` of `edge`, nearest copy to `near`.
    pub fn uv<S: MeshSource<Edge = E>>(
        &self,
        source: &S,
        face: S::Face,
        edge: E,
        t: f64,
        near: Point2,
        periods: [Option<f64>; 2],
    ) -> Option<Point2> {
        // A face using the edge twice has two pieces at `t`: the one nearer `near`, which a
        // period does not always tell apart, as on a surface closed on itself without one.
        self.pieces
            .iter()
            .filter(|p| {
                let (lo, hi) = (p.from.min(p.to), p.from.max(p.to));
                let close = ROUNDING * hi.abs().max(1.);
                p.edge == edge && t >= lo - close && t <= hi + close
            })
            .filter_map(|p| {
                let uv = blended_uv(source, face, p.at, (p.from, p.to), p.gaps?, t, near)?;
                Some(nearest(uv, near, periods))
            })
            .min_by(|a, b| (a - near).length().total_cmp(&(b - near).length()))
    }
}

/// How far the start and the end of the coedge at `(l, i)`, over `from..to`, must move to be at
/// `start` and `end`.
fn end_gaps<S: MeshSource>(
    source: &S,
    face: S::Face,
    (l, i): (usize, usize),
    (from, to): (f64, f64),
    start: Point2,
    end: Point2,
) -> Option<[Vector2; 2]> {
    let a = source.coedge_uv(face, l, i, from, start)?;
    let b = source.coedge_uv(face, l, i, to, end)?;
    Some([start - a, end - b])
}

/// The coedge's point at `t`, the copy nearest `near`, moved so that it starts and ends exactly at
/// its covertices: by [`end_gaps`] at each end, in proportion between.
fn blended_uv<S: MeshSource>(
    source: &S,
    face: S::Face,
    (l, i): (usize, usize),
    (from, to): (f64, f64),
    [at_start, at_end]: [Vector2; 2],
    t: f64,
    near: Point2,
) -> Option<Point2> {
    let s = match to == from {
        true => 0.,
        false => (t - from) / (to - from),
    };
    let p = source.coedge_uv(face, l, i, t, near)?;
    Some(p + at_start * (1. - s) + at_end * s)
}

/// The copy of `p`, by whole periods, nearest `near`.
pub(in crate::mesh) fn nearest(p: Point2, near: Point2, periods: [Option<f64>; 2]) -> Point2 {
    Vector2::from_fn(|i| match periods[i] {
        Some(period) => p[i] + period * ((near[i] - p[i]) / period).round(),
        None => p[i],
    })
}

/// Whether `a` and `b` are one place, a whole number of periods apart.
fn same_place(a: Point2, b: Point2, periods: [Option<f64>; 2]) -> bool {
    let near = nearest(b, a, periods);
    (near - a).length() <= 1e-9 * (1. + a.length())
}

/// The face's boundary loops, ready for [`crate::mesh::TriMesh::from_boundaries`], and where its
/// edges lie.
pub(in crate::mesh) struct FaceBoundary<V, E> {
    pub boundaries: Vec<Boundary<Corner<V, E>, Chord<E>>>,
    pub uses: EdgeUses<E>,
}

/// Resolves the point at a pole or apex: the source's vertex within its own tolerance of it, or
/// within `tolerance` where that is larger, else one of the face's own pole points, which are one
/// within `tolerance`.
pub(in crate::mesh) struct Poles {
    pub tolerance: f64,
    pub made: Vec<Point3>,
}

impl Poles {
    pub fn new(tolerance: f64) -> Self {
        Self {
            tolerance,
            made: Vec::new(),
        }
    }

    fn corner<V: Copy, E>(
        &mut self,
        vertices: &[super::curves::PlanVertex<V>],
        at: Point3,
    ) -> Corner<V, E> {
        if let Some(&(v, ..)) = vertices
            .iter()
            .find(|(_, p, own)| (p - at).length() <= self.tolerance.max(*own))
        {
            return Corner::Vertex(v);
        }
        if let Some(k) = self
            .made
            .iter()
            .position(|p| (p - at).length() <= self.tolerance)
        {
            return Corner::Pole(k as u32);
        }
        self.made.push(at);
        Corner::Pole(self.made.len() as u32 - 1)
    }
}

/// A point of a loop, and the edge and parameter it is at.
struct LoopPoint<V, E> {
    uv: Point2,
    vertex: Corner<V, E>,
    on: Option<(E, f64)>,
    /// For the last point of an edge's run, the parameter the run ends at.
    run_end: Option<f64>,
}

/// A face of a source on a surface, as the source gives it.
pub(in crate::mesh) struct SurfaceFace<'a, 's, S: MeshSource + 's> {
    pub source: &'a S,
    pub face: S::Face,
    pub surface: &'a S::Surface<'s>,
    /// Whether the face's normal is the surface's.
    pub same_sense: bool,
    pub loops: &'a [Vec<SourceCoedge<S::Edge, S::Vertex>>],
}

/// The boundary of the face. A run along a pole gets a point at least every `pole_step` of a
/// period, so that the triangles reaching it turn no further round it than the rings near it.
pub(in crate::mesh) fn face_boundary<S: MeshSource>(
    input: &SurfaceFace<'_, '_, S>,
    curves: &mut Curves<'_, S>,
    poles: &mut Poles,
    pole_step: f64,
) -> Result<FaceBoundary<S::Vertex, S::Edge>, TriangulationError> {
    let &SurfaceFace {
        source,
        face,
        surface,
        same_sense,
        loops,
    } = input;
    let periods = surface.periods();
    let mut pieces = Vec::new();
    let mut at = Vec::new();
    for (li, l) in loops.iter().enumerate() {
        let n = l.len();
        let mut slots = Vec::with_capacity(n);
        for (i, coedge) in l.iter().enumerate() {
            if let SourceKind::Period { .. } = coedge.kind {
                slots.push(None);
                continue;
            }
            let next = &l[(i + 1) % n];
            slots.push(Some(pieces.len()));
            pieces.push(Piece {
                at: (li, i),
                kind: coedge.kind,
                start: coedge.start,
                end: next.start,
                start_vertex: coedge.start_vertex.map(Corner::Vertex),
                to_cut: matches!(next.kind, SourceKind::Period { .. }),
                next: usize::MAX,
            });
        }
        at.push(slots);
    }
    // Each piece's successor: the next coedge of its loop, or, past a cut, the piece carrying on
    // from the same place on the other side.
    for (li, l) in loops.iter().enumerate() {
        let n = l.len();
        for i in 0..n {
            let Some(p) = at[li][i] else {
                continue;
            };
            let next = match pieces[p].to_cut {
                false => at[li][(i + 1) % n],
                true => continuation(&pieces, p, periods, |e| curves.closed(e)),
            };
            pieces[p].next = next.ok_or(TriangulationError::Unjoined)?;
        }
    }

    let gaps = pieces
        .iter()
        .map(|piece| match piece.kind {
            SourceKind::Edge { from, to, .. } => {
                end_gaps(source, face, piece.at, (from, to), piece.start, piece.end)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut uses = EdgeUses::default();
    for (piece, &gaps) in pieces.iter().zip(&gaps) {
        if let SourceKind::Edge { edge, from, to } = piece.kind {
            uses.pieces.push(EdgePiece {
                edge,
                from,
                to,
                at: piece.at,
                gaps,
            });
        }
    }

    let mut seen = vec![false; pieces.len()];
    let mut boundaries = Vec::new();
    for start in 0..pieces.len() {
        if seen[start] {
            continue;
        }
        let mut cycle = Vec::new();
        let mut p = start;
        while !seen[p] {
            seen[p] = true;
            cycle.push(p);
            p = pieces[p].next;
        }
        if p != start {
            return Err(TriangulationError::Unjoined);
        }
        // Start the cycle where a piece does not carry on from a cut.
        let carried = |k: usize| {
            let before = cycle[(k + cycle.len() - 1) % cycle.len()];
            pieces[before].to_cut
        };
        if let Some(k) = (0..cycle.len()).find(|&k| !carried(k)) {
            cycle.rotate_left(k);
        } else if let Some(k) = (0..cycle.len()).find(|&k| pieces[cycle[k]].start_vertex.is_some())
        {
            cycle.rotate_left(k);
        }
        let mut points: Vec<LoopPoint<S::Vertex, S::Edge>> = Vec::new();
        let mut cursor: Option<Point2> = None;
        let mut k = 0;
        while k < cycle.len() {
            let mut run = vec![cycle[k]];
            while k + run.len() < cycle.len() && pieces[run[run.len() - 1]].to_cut {
                run.push(cycle[k + run.len()]);
            }
            let closed = run.len() == cycle.len() && pieces[run[run.len() - 1]].to_cut;
            k += run.len();
            let first = &pieces[run[0]];
            match first.kind {
                SourceKind::Edge {
                    edge,
                    from: t_start,
                    ..
                } => {
                    let t_end = match pieces[run[run.len() - 1]].kind {
                        SourceKind::Edge { to, .. } => to,
                        _ => t_start,
                    };
                    // How far each piece of the run is moved, unwrapped past each cut it crosses.
                    let mut end = cursor.unwrap_or(first.start);
                    let moved = run
                        .iter()
                        .map(|&r| {
                            let piece = &pieces[r];
                            let a = nearest(piece.start, end, periods);
                            end = a + (piece.end - piece.start);
                            a - piece.start
                        })
                        .collect::<Vec<_>>();
                    cursor = Some(end);
                    points.push(LoopPoint {
                        uv: first.start + moved[0],
                        vertex: curves.corner_at(edge, t_start),
                        on: Some((edge, t_start)),
                        run_end: None,
                    });
                    let (lo, hi) = (t_start.min(t_end), t_start.max(t_end));
                    // A planned point within rounding of an end of the run is that end's point.
                    let close = ROUNDING * hi.abs().max(1.);
                    let size = rounding::range_size(lo, hi);
                    let mut inside = curves
                        .params(edge)
                        .iter()
                        .copied()
                        .filter(|&t| t > lo + close && t < hi - close)
                        .collect::<Vec<_>>();
                    if t_end < t_start {
                        inside.reverse();
                    }
                    for t in inside {
                        // Near the point before it: a closed edge starts and ends at one place,
                        // so a blend of its ends would put a point half a period on at the wrong
                        // copy.
                        let previous = points.last().map(|p| p.uv);
                        // The piece holding `t`, with `t` moved to an end of the piece it is
                        // within rounding of, so that a gap of rounding between pieces holds no
                        // point.
                        let uv = run
                            .iter()
                            .zip(&moved)
                            .find_map(|(&r, &by)| {
                                let SourceKind::Edge { from, to, .. } = pieces[r].kind else {
                                    return None;
                                };
                                let (a, b) = (from.min(to), from.max(to));
                                let at = rounding::snap(t, [a, b], size)?;
                                (a..=b).contains(&at).then_some((r, by, (from, to), at))
                            })
                            .and_then(|(r, by, (from, to), at)| {
                                let piece = &pieces[r];
                                blended_uv(
                                    source,
                                    face,
                                    piece.at,
                                    (from, to),
                                    gaps[r]?,
                                    at,
                                    previous.map_or(piece.start, |q| q - by),
                                )
                                .map(|uv| uv + by)
                            })
                            .ok_or(TriangulationError::NoUv)?;
                        points.push(LoopPoint {
                            uv,
                            vertex: curves.corner_at(edge, t),
                            on: Some((edge, t)),
                            run_end: None,
                        });
                    }
                    let last_point = points.len() - 1;
                    points[last_point].run_end = Some(t_end);
                }
                SourceKind::Pole { .. } | SourceKind::Period { .. } => {
                    let start = nearest(first.start, cursor.unwrap_or(first.start), periods);
                    let vertex = match first.start_vertex {
                        Some(v) => v,
                        None => poles.corner(curves.plans().vertices(), surface.point(start)),
                    };
                    let mut end = start;
                    for &r in &run {
                        let piece = &pieces[r];
                        let a = nearest(piece.start, end, periods);
                        end = a + (piece.end - piece.start);
                    }
                    cursor = Some(end);
                    let along = end - start;
                    let longest = (0..2)
                        .filter_map(|i| periods[i].map(|p| along[i].abs() / (p * pole_step)))
                        .fold(0., f64::max);
                    let steps = match closed {
                        true => (longest.ceil() as usize).max(3),
                        false => (longest.ceil() as usize).max(1),
                    };
                    for s in 0..steps {
                        points.push(LoopPoint {
                            uv: start + along * (s as f64 / steps as f64),
                            vertex,
                            on: None,
                            run_end: None,
                        });
                    }
                }
            }
        }
        let shift = match (points.first(), cursor) {
            (Some(first), Some(end)) => Vector2::from_fn(|i| match periods[i] {
                Some(period) => period * ((end[i] - first.uv[i]) / period).round(),
                None => 0.,
            }),
            _ => Vector2::ZERO,
        };
        boundaries.push((points, shift));
    }

    // A vertex the loops pass more than once in one place is one point: its covertices can differ
    // by the pcurves' fit, within the vertex's own tolerance in space. On a surface closed on
    // itself with no period, as at a seam, it can be in two places, a width of the face apart.
    let (lo, hi) = boundaries.iter().flat_map(|(points, _)| points).fold(
        (Point2::from([f64::MAX; 2]), Point2::from([f64::MIN; 2])),
        |(lo, hi), p| (lo.min(p.uv), hi.max(p.uv)),
    );
    let one_place = SAME_PLACE * (hi - lo).length();
    let plans = curves.plans();
    let within = |corner: Corner<S::Vertex, S::Edge>| {
        let own = match corner {
            Corner::Vertex(v) => plans
                .vertices()
                .iter()
                .find(|&&(u, ..)| u == v)
                .map_or(0., |&(.., own)| own),
            Corner::Edge(edge, _) => plans.tolerance(edge),
            _ => 0.,
        };
        own.max(poles.tolerance)
    };
    snap_covertices(
        boundaries.iter_mut().flat_map(|(points, _)| points),
        surface,
        periods,
        one_place,
        within,
    );
    let boundaries = boundaries
        .into_iter()
        .map(|(points, shift)| {
            let n = points.len();
            let chords = (0..n)
                .map(|i| match (points[i].on, points[i].run_end) {
                    (Some((edge, from)), Some(to)) => Chord::Edge { edge, from, to },
                    (Some((edge, from)), None) => match points[(i + 1) % n].on {
                        Some((e, to)) if e == edge => Chord::Edge { edge, from, to },
                        _ => Chord::Pole,
                    },
                    (None, _) => Chord::Pole,
                })
                .collect::<Vec<_>>();
            let mut b = Boundary {
                points: points.iter().map(|p| (p.uv, p.vertex)).collect(),
                segments: chords,
            };
            let shift = match same_sense {
                true => shift,
                false => reverse(&mut b, shift),
            };
            close_on_shortest(&mut b, shift, periods);
            b
        })
        .collect();
    Ok(FaceBoundary { boundaries, uses })
}

/// Moves each point of a loop on an edge to the first place before it of the same point of the
/// mesh, by whole periods, that is within `one_place` of it in parameters and within `tolerance` of
/// that point in space.
fn snap_covertices<'a, V, E, M: SurfaceMap>(
    points: impl Iterator<Item = &'a mut LoopPoint<V, E>>,
    surface: &M,
    periods: [Option<f64>; 2],
    one_place: f64,
    tolerance: impl Fn(Corner<V, E>) -> f64,
) where
    V: Copy + Eq + core::hash::Hash + 'a,
    E: Copy + Eq + core::hash::Hash + 'a,
{
    let mut places = std::collections::HashMap::<Corner<V, E>, Vec<Point2>>::new();
    for point in points.filter(|p| p.on.is_some()) {
        let seen = places.entry(point.vertex).or_default();
        match seen
            .iter()
            .map(|&first| nearest(first, point.uv, periods))
            .find(|&at| {
                (at - point.uv).length() <= one_place
                    && (surface.point(at) - surface.point(point.uv)).length()
                        <= tolerance(point.vertex)
            }) {
            Some(at) => point.uv = at,
            None => seen.push(point.uv),
        }
    }
}

/// The same loop run the other way, for a face whose normal is against its surface's, given the
/// whole periods round it. Returns the whole periods round the reversed loop.
fn reverse<V: Copy, E: Copy>(b: &mut Boundary<Corner<V, E>, Chord<E>>, shift: Vector2) -> Vector2 {
    let n = b.points.len();
    let points = (0..n)
        .map(|i| match i {
            0 => b.points[0],
            i => (b.points[n - i].0 - shift, b.points[n - i].1),
        })
        .collect();
    let segments = (0..n)
        .map(|i| match b.segments[(2 * n - 1 - i) % n] {
            Chord::Edge { edge, from, to } => Chord::Edge {
                edge,
                from: to,
                to: from,
            },
            other => other,
        })
        .collect();
    b.points = points;
    b.segments = segments;
    -shift
}

/// Starts the loop just after its shortest segment across the periods, given the whole periods
/// round it. The segment closing a loop is taken to be the shortest way round.
fn close_on_shortest<V: Copy, E: Copy>(
    b: &mut Boundary<Corner<V, E>, Chord<E>>,
    shift: Vector2,
    periods: [Option<f64>; 2],
) {
    let n = b.points.len();
    if n < 2 || periods.iter().all(Option::is_none) {
        return;
    }
    let point = |i: usize| match i < n {
        true => b.points[i].0,
        false => b.points[i - n].0 + shift,
    };
    let span = |i: usize| {
        let d = point(i + 1) - point(i);
        (0..2)
            .filter_map(|a| periods[a].map(|p| d[a].abs() / p))
            .fold(0., f64::max)
    };
    let Some(shortest) = (0..n).min_by(|&x, &y| span(x).total_cmp(&span(y))) else {
        return;
    };
    let r = (shortest + 1) % n;
    if r == 0 {
        return;
    }
    let points = (r..r + n).map(|i| (point(i), b.points[i % n].1)).collect();
    b.points = points;
    b.segments.rotate_left(r);
}

/// The piece that carries on from piece `p` past the cut it reaches: of the same edge, from where
/// `p` ends, or from the other end of the range of an edge that starts and ends at one vertex, as
/// `closed` gives it; or along the same pole from the same place.
fn continuation<V, E: Copy + PartialEq>(
    pieces: &[Piece<V, E>],
    p: usize,
    periods: [Option<f64>; 2],
    closed: impl Fn(E) -> Option<(f64, f64)>,
) -> Option<usize> {
    let piece = &pieces[p];
    match piece.kind {
        SourceKind::Edge { edge, from, to } => {
            let close = ROUNDING * to.abs().max(1.);
            let forward = to >= from;
            let wrapped = closed(edge).and_then(|(lo, hi)| match forward {
                true => ((to - hi).abs() <= close).then_some(lo),
                false => ((to - lo).abs() <= close).then_some(hi),
            });
            let starts_there = |qf: f64| {
                (qf - to).abs() <= close || wrapped.is_some_and(|w| (qf - w).abs() <= close)
            };
            pieces.iter().position(|q| match q.kind {
                SourceKind::Edge {
                    edge: e,
                    from: qf,
                    to: qt,
                } => e == edge && (qt >= qf) == forward && starts_there(qf),
                _ => false,
            })
        }
        SourceKind::Pole { axis } | SourceKind::Period { axis } => pieces.iter().position(|q| {
            let along = match q.kind {
                SourceKind::Pole { axis: a } | SourceKind::Period { axis: a } => a == axis,
                SourceKind::Edge { .. } => false,
            };
            along && same_place(q.start, piece.end, periods)
        }),
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Vector3;

    use super::*;

    /// A plane whose parameters are a thousandth of its lengths.
    struct Fast;

    impl SurfaceMap for Fast {
        fn point(&self, uv: Point2) -> Point3 {
            Point3::new(1000. * uv.x, 1000. * uv.y, 0.)
        }

        fn normal(&self, _uv: Point2) -> Option<Vector3> {
            Some(Vector3::Z)
        }
    }

    fn at_vertex(x: f64) -> LoopPoint<u32, u32> {
        LoopPoint {
            uv: Point2::new(x, 0.),
            vertex: Corner::Vertex(0),
            on: Some((0, 0.)),
            run_end: None,
        }
    }

    #[test]
    fn covertices_join_only_within_the_vertex_tolerance_in_space() {
        // All three are within a share of the face of each other in parameters; the second is
        // 0.5 from the first in space, the third 2.
        let mut points = [at_vertex(0.), at_vertex(0.0005), at_vertex(0.002)];
        snap_covertices(points.iter_mut(), &Fast, [None, None], 0.01, |_| 1.);
        assert_eq!(points.map(|p| p.uv.x), [0., 0., 0.002]);
    }
}
