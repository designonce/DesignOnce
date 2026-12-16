/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Moving the second operand's vertices and edges that lie within reach of the first's onto them,
//! so that where the operands are copies of one shape they share its geometry exactly.

use core::f64::consts::PI;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::sync::Arc;

use golf_core::geometry::Coedge;
use golf_core::geometry::Curve;
use golf_core::geometry::Placed;
use golf_core::geometry::ProjectError;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::SpaceCurveRef;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Ranged;
use golf_core::part::ChangeMap;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::Reason;
use golf_core::part::SourceEntity;
use golf_core::part::VertexKey;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_spaces::segment_distance;

use super::Copied;
use super::tolerances::Own;
use super::tolerances::Tolerances;
use crate::OpError;
use crate::assemble::adjacent_cells;
use crate::curves::apart;

/// Points along an edge at which it is checked for being straight, as shares of the way along.
const COMPARE_SHARES: [f64; 3] = [0.25, 0.5, 0.75];
/// Steps along a curve at which its distance from a face's surface is measured.
const GAP_SAMPLES: usize = 8;
/// How many times the furthest an edge or vertex moved a face beside it is carried on past its
/// sides.
const EXTEND_FACTOR: f64 = 2.;

/// `b` with its vertices and edges within reach of `a`'s moved onto them, as the crate's CONTRACT.md
/// sets out; `None` where nothing would change.
pub(crate) fn snap(
    a: &Part,
    b: &Part,
    tolerances: Tolerances,
) -> Result<Option<(Part, ChangeMap)>, OpError> {
    // An edge's reach, with the recorded tolerances of the faces it bounds where looser: not a
    // face's raised to its loosest edge's, which would reach every corner of the face.
    let edge_reach = |part: &Part, e: EdgeKey| {
        let own = part.edge_record(e).map_or(Own::of(0.), Own::edge);
        tolerances.reach(
            faces_of(part, e)
                .iter()
                .filter_map(|&f| part.face_record(f).ok())
                .map(Own::face)
                .fold(own, Own::looser),
        )
    };
    let vertex_reach = |part: &Part, v: VertexKey| {
        let own = part.vertex(v).map_or(Own::of(0.), Own::vertex);
        edges_at(part, v)
            .iter()
            .map(|&e| edge_reach(part, e))
            .fold(tolerances.reach(own), f64::max)
    };
    let moves = vertex_moves(a, b, vertex_reach);
    if moves.is_empty() {
        return Ok(None);
    }
    // Operand `a`'s edges by their ends.
    let by_ends = a.edges().fold(
        HashMap::<[VertexKey; 2], Vec<EdgeKey>>::new(),
        |mut map, (e, rec)| {
            map.entry(rec.ends()).or_default().push(e);
            map
        },
    );
    let curves = b
        .edges()
        .filter_map(|(e, rec)| {
            let [s, t] = rec.ends().map(|v| moves.get(&v).map(|m| (m.0, m.1)));
            let (s, t) = (s?, t?);
            if s.0 == t.0 {
                return None;
            }
            let reach = edge_reach(b, e);
            let along = |ends: [VertexKey; 2], back: bool| {
                by_ends.get(&ends)?.iter().find_map(|&other| {
                    let theirs = a.edge_record(other).ok()?;
                    let within = reach.max(edge_reach(a, other));
                    let apart = apart(
                        (rec.curve_local(), rec.range()),
                        (theirs.curve_local(), theirs.range()),
                    )?;
                    (apart <= within).then(|| (e, other, back, apart.max(s.1).max(t.1)))
                })
            };
            along([s.0, t.0], false).or_else(|| along([t.0, s.0], true))
        })
        // Exactly the other edge already: nothing to take.
        .filter(|&(_, _, _, moved)| moved > 0.)
        .collect::<Vec<_>>();
    // Vertices exactly on the other's keep their place, though they count for the edges above.
    let mut moves = moves
        .into_iter()
        .filter(|(_, (_, moved))| *moved > 0.)
        .collect::<HashMap<_, _>>();
    let mut curves = curves;
    // A vertex moved further than its own reach, so only within the other's, moves only where its
    // edges' gaps from faces that stay as they are then need no more reach than the move took.
    let limits = moves
        .iter()
        .filter(|&(&v, &(_, moved))| moved > vertex_reach(b, v))
        .map(|(&v, &(other, _))| (v, vertex_reach(a, other)))
        .collect::<HashMap<_, _>>();
    loop {
        if moves.is_empty() && curves.is_empty() {
            return Ok(None);
        }
        // Each face beside an edge that takes a curve, or round a moved vertex, carried on by the
        // furthest it moved.
        let mut margins = HashMap::new();
        let mut widen = |f, moved: f64| {
            let margin = margins.entry(f).or_insert(0f64);
            *margin = margin.max(EXTEND_FACTOR * moved.max(tolerances.base()));
        };
        for &(e, _, _, moved) in &curves {
            for f in faces_of(b, e) {
                widen(f, moved);
            }
        }
        for (&v, &(_, moved)) in &moves {
            for e in edges_at(b, v) {
                for f in faces_of(b, e) {
                    widen(f, moved);
                }
            }
        }
        let change = Change {
            moves: &moves,
            curves: &curves,
            margins: &margins,
            limits: &limits,
        };
        let (first, changes, over) = apply(a, b, &change, &BTreeSet::new(), tolerances)?;
        // A face whose surface carried on gives it no domain keeps its own surface.
        let failing = margins
            .keys()
            .filter(|&&f| {
                changes
                    .face(f)
                    .ok()
                    .flatten()
                    .is_some_and(|f| first.face(f).is_ok_and(|rec| rec.domain().is_err()))
            })
            .copied()
            .collect::<BTreeSet<_>>();
        let (out, changes, over) = match failing.is_empty() {
            true => (first, changes, over),
            false => apply(a, b, &change, &failing, tolerances)?,
        };
        if over.is_empty() {
            return Ok(Some((out, changes)));
        }
        moves.retain(|v, _| !over.contains(v));
        curves.retain(|c| {
            b.edge_record(c.0)
                .is_ok_and(|rec| rec.ends().iter().all(|v| !over.contains(v)))
        });
    }
}

/// The changes [`apply`] makes: the vertices' moves, the edges that take curves, how far each
/// face is carried on, and the most reach each moved vertex's edges may need.
struct Change<'a> {
    moves: &'a HashMap<VertexKey, (VertexKey, f64)>,
    curves: &'a [Taken],
    margins: &'a HashMap<FaceKey, f64>,
    limits: &'a HashMap<VertexKey, f64>,
}

/// Each entity of the copy of `b` that `changes` made, with the sources of the entity of `b` it
/// stands for: those `sources` gives, or else `b`'s own.
pub(crate) fn sources(
    b: &Part,
    changes: &ChangeMap,
    sources: Option<&Copied>,
) -> Result<Copied, OpError> {
    let of = |entity: Entity| -> Result<Vec<SourceEntity>, OpError> {
        Ok(match sources.and_then(|map| map.get(&entity)) {
            Some(sources) => sources.clone(),
            None => vec![b.source(entity)?],
        })
    };
    let mut map = Copied::new();
    for (k, _) in b.vertices() {
        if let Some(n) = changes.vertex(k)? {
            map.insert(Entity::Vertex(n), of(Entity::Vertex(k))?);
        }
    }
    for (k, _) in b.curves() {
        if let Some(n) = changes.curve(k)? {
            map.insert(Entity::Curve(n), of(Entity::Curve(k))?);
        }
    }
    for (k, _) in b.surfaces() {
        if let Some(n) = changes.surface(k)? {
            map.insert(Entity::Surface(n), of(Entity::Surface(k))?);
        }
    }
    for (k, _) in b.edges() {
        if let Some(n) = changes.edge(k)? {
            map.insert(Entity::Edge(n), of(Entity::Edge(k))?);
        }
    }
    for (k, _) in b.faces() {
        if let Some(n) = changes.face(k)? {
            map.insert(Entity::Face(n), of(Entity::Face(k))?);
        }
    }
    for (k, _) in b.shells() {
        if let Some(n) = changes.shell(k)? {
            map.insert(Entity::Shell(n), of(Entity::Shell(k))?);
        }
    }
    for (key, _) in b.bodies() {
        if let Some(new) = changes.body(key)? {
            map.insert(Entity::Body(new), of(Entity::Body(key))?);
        }
    }
    for (key, _) in b.threads() {
        if let Some(new) = changes.thread(key)? {
            map.insert(Entity::Thread(new), of(Entity::Thread(key))?);
        }
    }
    Ok(map)
}

/// The faces `e` of `part` bounds; none where it has no edge `e`.
fn faces_of(part: &Part, e: EdgeKey) -> Vec<FaceKey> {
    part.edge_faces(e)
        .map(|faces| faces.iter().copied().collect())
        .unwrap_or_default()
}

/// The edges that end at `v` of `part`; none where it has no vertex `v`.
fn edges_at(part: &Part, v: VertexKey) -> Vec<EdgeKey> {
    part.vertex_edges(v)
        .map(|edges| edges.iter().copied().collect())
        .unwrap_or_default()
}

/// An edge's new curve, its range on it, and the least tolerance the edge needs.
type NewCurve = (EdgeKey, Arc<SpaceCurve>, (Umm, Umm), f64);

/// An edge of `b` that takes the curve of an edge of `a`: its key, the other's, whether it runs
/// the other way, and how far it moved.
type Taken = (EdgeKey, EdgeKey, bool, f64);

/// `b` with `change` made, each face of its margins but `keep` carried on, and the vertices it
/// moves whose edges then need more reach than their limits; see [`snap`].
fn apply(
    a: &Part,
    b: &Part,
    change: &Change,
    keep: &BTreeSet<FaceKey>,
    tolerances: Tolerances,
) -> Result<(Part, ChangeMap, BTreeSet<VertexKey>), OpError> {
    let Change {
        moves,
        curves,
        margins,
        limits,
    } = *change;
    // Each face's surface as it is, and carried on where it can be.
    let own = |f: golf_core::part::FaceKey| {
        let rec = b.face_record(f).ok()?;
        let s = rec.surface_local();
        Some(Placed::from_storage(s.geometry.clone(), s.isometry))
    };
    let carried = margins
        .iter()
        .filter(|(f, _)| !keep.contains(f))
        .filter_map(|(&f, &margin)| {
            let surface = b.face_record(f).ok()?.surface_local();
            let (longer, _) = surface.geometry.extended(margin)?;
            Some((f, Placed::new(longer, surface.isometry)))
        })
        .collect::<HashMap<_, _>>();
    let new_curves = new_curves(a, b, moves, curves, tolerances);
    // A face is carried on only where that brings one of its new curves onto its surface.
    let longer = carried
        .into_iter()
        .filter(|(f, longer)| {
            let Some(surface) = own(*f) else {
                return false;
            };
            new_curves.iter().any(|(e, curve, range, _)| {
                faces_of(b, *e).contains(f)
                    && curve_gap(curve, *range, longer) + tolerances.base()
                        < curve_gap(curve, *range, &surface)
            })
        })
        .collect::<HashMap<_, _>>();
    let surface_of = |f: golf_core::part::FaceKey| longer.get(&f).cloned().or_else(|| own(f));
    let new_curves = new_curves
        .into_iter()
        .map(|(e, curve, range, least)| {
            let gap = faces_of(b, e)
                .iter()
                .filter_map(|&f| Some(curve_gap(&curve, range, &surface_of(f)?)))
                .fold(least, f64::max);
            (e, curve, range, gap)
        })
        .collect::<Vec<_>>();
    let mut over = BTreeSet::new();
    for &(e, _, _, gap) in &new_curves {
        let reach = tolerances.reach(Own::of(gap));
        let fixed = faces_of(b, e).iter().all(|f| !longer.contains_key(f));
        over.extend(b.edge_record(e)?.ends().into_iter().filter(|v| {
            fixed && moves.contains_key(v) && limits.get(v).is_some_and(|&limit| reach > limit)
        }));
    }
    // A face on a new surface loses every pcurve, and one beside an edge on a new curve that
    // edge's: they are fitted again from the new geometry.
    let changed = new_curves.iter().map(|c| c.0).collect::<BTreeSet<_>>();
    let loops = b
        .faces()
        .filter_map(|(f, rec)| {
            let all = longer.contains_key(&f);
            let touched = all
                || rec
                    .loops()
                    .iter()
                    .flatten()
                    .any(|c| changed.contains(&c.edge_key()));
            touched.then(|| {
                let loops = rec
                    .loops()
                    .iter()
                    .map(|l| {
                        l.iter()
                            .map(|c| {
                                Coedge::new(c.edge_key(), c.reversed).with_pcurve(
                                    match all || changed.contains(&c.edge_key()) {
                                        true => None,
                                        false => c.pcurve.clone(),
                                    },
                                )
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>();
                (f, loops)
            })
        })
        .collect::<Vec<_>>();
    let mut operation = Operation::new(b.fork()?.0)?;
    let mut batch = operation.batch()?;
    for (&f, surface) in &longer {
        let face = batch.face(f)?;
        let shape = batch.add_surface(surface.geometry.clone())?;
        batch.set_face_surface(
            face,
            shape,
            surface.isometry,
            b.face_record(f)?.same_sense(),
        )?;
    }
    for (f, loops) in loops {
        let face = batch.face(f)?;
        let loops = loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|c| batch.coedge(c).map_err(OpError::from))
                    .collect::<Result<Vec<_>, OpError>>()
            })
            .collect::<Result<Vec<_>, OpError>>()?;
        batch.set_face_loops(face, loops)?;
    }
    for (&v, &(other, moved)) in moves {
        let point = a.vertex(other)?.point_local();
        let tolerance = moved + b.vertex(v)?.tolerance().max(a.vertex(other)?.tolerance());
        let vertex = batch.vertex(v)?;
        batch.set_vertex_point(vertex, point)?;
        batch.raise_vertex_tolerance(vertex, tolerance, Reason::Gap)?;
    }
    for (e, curve, range, gap) in new_curves {
        let edge = batch.edge(e)?;
        let (stored, placement) = batch.add_placed_curve(&curve)?;
        batch.set_edge_curve(edge, stored, placement, range)?;
        batch.raise_edge_tolerance(edge, gap, Reason::Sampled)?;
    }
    batch.materialize()?;
    let (part, changes) = operation.commit()?;
    Ok((part, changes, over))
}

/// Each edge of `b` that changes, with its new curve and range and the least tolerance it needs:
/// those of `curves` take the other edge's curve, reversed where they run the other way; one
/// with a moved end keeps its own curve over the range whose ends are nearest its vertices,
/// where they lie on it, or, where it is straight, becomes the line between them. At each moved
/// vertex either every edge of the second kind changes, or none.
fn new_curves(
    a: &Part,
    b: &Part,
    moves: &HashMap<VertexKey, (VertexKey, f64)>,
    curves: &[Taken],
    tolerances: Tolerances,
) -> Vec<NewCurve> {
    let taking = curves.iter().map(|c| c.0).collect::<BTreeSet<_>>();
    let refits = b
        .edges()
        .filter(|(e, rec)| !taking.contains(e) && rec.ends().iter().any(|v| moves.contains_key(v)))
        .map(|(e, rec)| {
            let on = rec.tolerance().max(tolerances.base());
            let refit = moved_range(a, rec, moves)
                .filter(|&(_, off)| off <= on)
                .map(|(range, off)| (rec.owned_curve_local(), range, rec.tolerance().max(off)))
                .or_else(|| straightened(a, b, e, moves, on));
            (e, refit)
        })
        .collect::<Vec<_>>();
    let stuck = refits
        .iter()
        .filter(|(_, refit)| refit.is_none())
        .flat_map(|&(e, _)| b.edge_record(e).map(|rec| rec.ends()).into_iter().flatten())
        .collect::<BTreeSet<_>>();
    let kept = refits.into_iter().filter_map(|(e, refit)| {
        let rec = b.edge_record(e).ok()?;
        let (curve, range, least) =
            refit.filter(|_| rec.ends().iter().all(|v| !stuck.contains(v)))?;
        Some((e, curve, range, least))
    });
    let taken = curves.iter().filter_map(|&(e, other, back, _)| {
        let theirs = a.edge_record(other).ok()?;
        let (curve, range) = match back {
            false => (theirs.owned_curve_local(), theirs.range()),
            true => reversed(&theirs.owned_curve_local(), theirs.range())?,
        };
        let least = theirs.tolerance().max(b.edge_record(e).ok()?.tolerance());
        Some((e, curve, range, least))
    });
    kept.chain(taken).collect()
}

/// Each vertex of `b` within the looser of `reach` of it and of `a`'s nearest vertex, with that
/// vertex and how far apart they are.
fn vertex_moves(
    a: &Part,
    b: &Part,
    reach: impl Fn(&Part, VertexKey) -> f64,
) -> HashMap<VertexKey, (VertexKey, f64)> {
    let first = a
        .vertices()
        .map(|(v, rec)| (v, rec.point_local(), reach(a, v)))
        .collect::<Vec<_>>();
    let second = b
        .vertices()
        .map(|(v, rec)| (v, rec.point_local(), reach(b, v)))
        .collect::<Vec<_>>();
    // Cells as wide as the largest reach, so that the nearest within any reach is in the cells
    // next to a point's own.
    let width = first
        .iter()
        .chain(&second)
        .map(|v| v.2)
        .fold(f64::MIN_POSITIVE, f64::max);
    let cell = |p: Point3| [p.x, p.y, p.z].map(|x| (x / width).floor() as i64);
    let mut cells = HashMap::<[i64; 3], Vec<usize>>::new();
    for (k, &(_, p, _)) in first.iter().enumerate() {
        cells.entry(cell(p)).or_default().push(k);
    }
    second
        .into_iter()
        .filter_map(|(v, p, own)| {
            let [x, y, z] = cell(p);
            let (k, d) = adjacent_cells(x)
                .flat_map(|i| {
                    adjacent_cells(y).flat_map(move |j| adjacent_cells(z).map(move |l| [i, j, l]))
                })
                .flat_map(|c| cells.get(&c).into_iter().flatten().copied())
                .map(|k| (k, (first[k].1 - p).length()))
                .min_by(|x, y| x.1.total_cmp(&y.1))?;
            (d <= own.max(first[k].2)).then_some((v, (first[k].0, d)))
        })
        .collect()
}

/// Maximum adaptive leaf halvings when checking whether a curve stays within `on` of its chord.
const MAX_STRAIGHT_HALVINGS: usize = 16;

/// Whether `curve` over `(from, to)` stays within `on` of the finite segment between its endpoints.
fn is_straight_within(curve: &SpaceCurveRef<'_>, (from, to): (Umm, Umm), on: f64) -> bool {
    let [p, q] = [from, to].map(|t| curve.point(t));
    let deg_tol = golf_spaces::rounding::of(golf_spaces::rounding::size_of([p, q]));
    if (q - p).length_squared() <= deg_tol * deg_tol {
        return false;
    }
    let (lo, hi) = (from.0.min(to.0), from.0.max(to.0));
    if curve
        .as_free()
        .is_some_and(|(c, _)| matches!(c.as_ref(), Curve::Line(_)))
    {
        return true;
    }
    if let SpaceCurveRef::OnSurface {
        surface,
        pcurve,
        free,
        ..
    } = curve
    {
        if let Some(c) = free
            && pcurve.origin() == 0.
            && matches!(*c.as_geometry(), Curve::Line(_))
            && lo >= 0.
            && hi <= pcurve.span()
        {
            return true;
        }
        if matches!(*surface.as_geometry(), Surface::Plane(_))
            && matches!(pcurve.curve(), Curve::Line(_))
        {
            return true;
        }
    }
    let seg = [p, q];
    let ranged = Ranged::new(curve, (lo, hi));
    if let Some(leaves) = ranged.proven_leaves() {
        let mut stack: Vec<(golf_core::geometry::ChordLeaf<Vector3>, usize)> =
            leaves.iter().rev().map(|&l| (l, 0)).collect();
        while let Some((leaf, depth)) = stack.pop() {
            let d0 = segment_distance(&seg, leaf.ends[0]);
            let d1 = segment_distance(&seg, leaf.ends[1]);
            if d0 > on || d1 > on {
                return false;
            }
            if d0.max(d1) + leaf.bounds.sag <= on {
                continue;
            }
            if depth >= MAX_STRAIGHT_HALVINGS {
                return false;
            }
            let Some(children) = golf_core::geometry::meet::proven_children(curve, leaf.domain)
            else {
                return false;
            };
            for child in children.into_iter().rev() {
                stack.push((child, depth + 1));
            }
        }
        return true;
    }
    let leaves = ranged.leaves();
    let leaves_ok = leaves.iter().all(|leaf| {
        let mid = curve.point(Umm((leaf.domain.0 + leaf.domain.1) * 0.5));
        segment_distance(&seg, leaf.ends[0]) <= on
            && segment_distance(&seg, leaf.ends[1]) <= on
            && segment_distance(&seg, mid) <= on
    });
    leaves_ok
        && COMPARE_SHARES.iter().all(|&share| {
            let x = curve.point(Umm(from.0 + (to.0 - from.0) * share));
            segment_distance(&seg, x) <= on
        })
}

/// The line between the ends edge `e` of `b` will have once `moves` moves them, where its curve
/// stays within `on` of its finite chord, with its range and the edge's tolerance; `None`
/// otherwise.
fn straightened(
    a: &Part,
    b: &Part,
    e: EdgeKey,
    moves: &HashMap<VertexKey, (VertexKey, f64)>,
    on: f64,
) -> Option<(Arc<SpaceCurve>, (Umm, Umm), f64)> {
    let rec = b.edge_record(e).ok()?;
    let curve = rec.curve_local();
    if !is_straight_within(&curve, rec.range(), on) {
        return None;
    }
    let [s, t] = rec.ends().map(|v| match moves.get(&v) {
        Some((other, _)) => a.vertex(*other).map(|r| r.point_local()).ok(),
        None => b.vertex(v).map(|r| r.point_local()).ok(),
    });
    let line = line_between(s?, t?)?;
    let range = (Umm(0.), Umm(line.span()));
    Some((line, range, rec.tolerance()))
}

/// The line from `p` to `q`; `None` where they are one point.
fn line_between(p: Point3, q: Point3) -> Option<Arc<SpaceCurve>> {
    let (line, isometry) = golf_core::geometry::Line::between(&p, &q).ok()?;
    Some(Arc::new(SpaceCurve::free(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).ok()?,
    )))
}

/// `curve` run the other way, a line or a free NURBS curve, with `range` taken onto it; `None`
/// for other curves.
fn reversed(curve: &SpaceCurve, (from, to): (Umm, Umm)) -> Option<(Arc<SpaceCurve>, (Umm, Umm))> {
    let SpaceCurve::Free(placed) = curve else {
        return None;
    };
    let span = curve.span();
    let range = (Umm(span - to.0), Umm(span - from.0));
    let turned = match placed.as_geometry() {
        Curve::Line(line) => {
            // Half a turn about the line's own z, moved along by its length, runs it back.
            let back = Isometry3::from_parts(
                Vector3::new(span, 0., 0.),
                Rotation3::from_axis_angle(Vector3::Z, PI),
            );
            SpaceCurve::free(
                Curve::Line(*line),
                placed
                    .isometry
                    .compose(golf_spaces::Rigid::new(back).ok()?)
                    .ok()?,
            )
        }
        Curve::Nurbs(nurbs) => {
            let back = golf_core::geometry::NurbsCurve::new(nurbs.spline().reversed()).ok()?;
            SpaceCurve::free(Curve::Nurbs(back), placed.isometry)
        }
        _ => return None,
    };
    Some((Arc::new(turned), range))
}

/// `edge`'s range with each end that `moves` moves onto a vertex of `a` taken to the parameter
/// of that vertex's point on the curve, and the furthest such a point is off the curve; `None`
/// where an end does not project, or the range would leave the curve or turn round.
fn moved_range(
    a: &Part,
    edge: &golf_core::part::Edge,
    moves: &HashMap<VertexKey, (VertexKey, f64)>,
) -> Option<((Umm, Umm), f64)> {
    let curve = edge.curve_local();
    let (from, to) = edge.range();
    let [start, end] = edge.ends();
    let need = rounding::of(rounding::range_size(from.0, to.0));
    let ends = [(start, from), (end, to)].map(|(v, hint)| -> Option<Option<(f64, f64)>> {
        let Some((other, _)) = moves.get(&v) else {
            return Some(None);
        };
        let p = a.vertex(*other).ok()?.point_local();
        let t = curve
            .project_for_or(&p, Some(hint), ProjectionRequest::Parameter(need))
            .ok()?
            .0;
        Some(Some((t, (curve.point(Umm(t)) - p).length())))
    });
    let [start, end] = [ends[0]?, ends[1]?];
    let range = (start.map_or(from.0, |s| s.0), end.map_or(to.0, |e| e.0));
    let off = [start, end]
        .into_iter()
        .flatten()
        .map(|e| e.1)
        .fold(0., f64::max);
    let span = curve.span();
    (curve.period().is_none() && 0. <= range.0 && range.0 < range.1 && range.1 <= span)
        .then_some(((Umm(range.0), Umm(range.1)), off))
}

/// The furthest `curve` is from `surface` over `range`, at [`GAP_SAMPLES`] steps along it;
/// infinite where a point does not project. A point at a cone's apex or a sphere's pole, where
/// every parameter is equally near, is as far from the surface whichever is taken.
fn curve_gap(curve: &SpaceCurve, (from, to): (Umm, Umm), surface: &Placed<Surface>) -> f64 {
    (0..=GAP_SAMPLES)
        .map(|k| {
            let p = curve.point(Umm(from.0 + (to.0 - from.0) * k as f64 / GAP_SAMPLES as f64));
            surface
                .project(&p, None)
                .or_else(|error| match error {
                    ProjectError::Ambiguous => surface.project(&p, Some(UVmm::new(0., 0.))),
                    other => Err(other),
                })
                .map_or(f64::INFINITY, |uv| {
                    (surface.isometry * surface.geometry.point(uv) - p).length()
                })
        })
        .fold(0., f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_along_a_cone_to_its_apex_lies_on_it() {
        // Radius 2 at z = 0 narrowing to its apex at (0, 0, 2); the line runs up its side there.
        let cone = golf_core::geometry::Cone::new(2., -PI / 4.).expect("a valid cone");
        let surface = Placed::new(Surface::Cone(cone), golf_spaces::Rigid::IDENTITY);
        let (from, apex) = (Point3::new(2., 0., 0.), Point3::new(0., 0., 2.));
        let line = line_between(from, apex).expect("the ends are apart");
        let gap = curve_gap(&line, (Umm(0.), Umm((apex - from).length())), &surface);
        assert!(gap <= 1e-12, "the line is {gap} from the cone");
    }

    #[test]
    fn a_line_is_apart_from_a_spline_with_its_ends_that_bends_away_between_samples() {
        // A spline from (0, 0, 0) to (1, 0, 0) that runs out to y = 1 at an eighth of the way
        // along, back at a quarter, and on along the line from there.
        let p = Point3::new;
        let bend = golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0.125, 0.25, 1., 1.], 1, false)
                .expect("valid knots"),
            vec![
                p(0., 0., 0.),
                p(0.125, 1., 0.),
                p(0.25, 0., 0.),
                p(1., 0., 0.),
            ],
            None,
        )
        .expect("four points make three spans");
        let spline = SpaceCurve::free(
            Curve::Nurbs(golf_core::geometry::NurbsCurve::new(bend).expect("a valid curve")),
            golf_spaces::Rigid::IDENTITY,
        );
        let line = line_between(p(0., 0., 0.), p(1., 0., 0.)).expect("the ends are apart");
        let whole = (Umm(0.), Umm(1.));
        let gap = apart((line.borrowed(), whole), (spline.borrowed(), whole))
            .expect("every point projects");
        assert!(
            (gap - 1.).abs() <= 1e-9,
            "the spline is {gap} from the line"
        );
    }

    #[test]
    fn is_straight_within_accepts_on_surface_lines_and_rejects_bulges_and_overshoots() {
        const TOL: f64 = 1e-4;
        let p = Point3::new;

        // 1. On-surface straight line on a plane (including nonzero origin) -> true.
        let plane = Arc::new(Placed::new(
            Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::IDENTITY,
        ));
        let line_pc = Arc::new(
            golf_core::geometry::Pcurve::at_origin(
                Curve::Line(golf_core::geometry::Line::new(4.).expect("line")),
                golf_spaces::Rigid::IDENTITY,
                2.0,
            )
            .expect("shifted line pcurve"),
        );
        let on_plane_line = SpaceCurve::OnSurface {
            surface: plane.clone(),
            pcurve: line_pc,
            depth: 1,
            free: None,
        };
        assert!(is_straight_within(
            &on_plane_line.borrowed(),
            (Umm(2.0), Umm(6.0)),
            TOL,
        ));

        // 2. S-curve passing through [0.25, 0.5, 0.75] on chord and bulging > tol at 0.125 -> false.
        let s_knots = golf_core::nurbs::KnotVector::new(
            vec![0., 0., 0.125, 0.25, 0.5, 0.75, 1., 1.],
            1,
            false,
        )
        .expect("knots");
        let s_curve = SpaceCurve::free(
            Curve::Nurbs(
                golf_core::geometry::NurbsCurve::new(
                    golf_core::nurbs::Spline::new(
                        s_knots,
                        vec![
                            p(0., 0., 0.),
                            p(0.125, 1e-2, 0.),
                            p(0.25, 0., 0.),
                            p(0.5, 0., 0.),
                            p(0.75, 0., 0.),
                            p(1., 0., 0.),
                        ],
                        None,
                    )
                    .expect("s-curve"),
                )
                .expect("valid nurbs"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(!is_straight_within(
            &s_curve.borrowed(),
            (Umm(0.), Umm(1.)),
            TOL,
        ));

        // 3. Collinear doubled-back overshoot past endpoint q -> false (finite-segment distance!).
        let over_knots =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0.5, 1., 1.], 1, false).expect("knots");
        let overshoot = SpaceCurve::free(
            Curve::Nurbs(
                golf_core::geometry::NurbsCurve::new(
                    golf_core::nurbs::Spline::new(
                        over_knots,
                        vec![p(0., 0., 0.), p(1.5, 0., 0.), p(1., 0., 0.)],
                        None,
                    )
                    .expect("overshoot"),
                )
                .expect("valid nurbs"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(!is_straight_within(
            &overshoot.borrowed(),
            (Umm(0.), Umm(1.)),
            TOL,
        ));

        // 4. Gently curved NURBS staying strictly within `TOL` of its chord -> true.
        let gentle_knots =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
                .expect("knots");
        let gentle = SpaceCurve::free(
            Curve::Nurbs(
                golf_core::geometry::NurbsCurve::new(
                    golf_core::nurbs::Spline::new(
                        gentle_knots,
                        vec![p(0., 0., 0.), p(0.5, 0.5 * TOL, 0.), p(1., 0., 0.)],
                        None,
                    )
                    .expect("gentle"),
                )
                .expect("valid nurbs"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(is_straight_within(
            &gentle.borrowed(),
            (Umm(0.), Umm(1.)),
            TOL,
        ));
    }
}
