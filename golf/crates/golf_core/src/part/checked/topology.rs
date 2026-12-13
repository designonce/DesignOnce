/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

/// The result of [`Operation::split_edge`].
pub struct EdgeSplit {
    /// The edge from the start of the old edge's range to the split point.
    pub before: EdgeKey,
    /// The new edge from the split point to the end of the old edge's range.
    pub after: EdgeKey,
    /// The new vertex at the split point.
    pub vertex: VertexKey,
    /// The map from the part's keys before the split to its keys after.
    pub changes: ChangeMap,
}

/// The result of [`Operation::join_edges`].
pub struct EdgeJoin {
    /// The edge that replaces the two.
    pub edge: EdgeKey,
    /// The map from the part's keys before the join to its keys after.
    pub changes: ChangeMap,
}

/// The result of [`Operation::merge_faces`].
pub struct FaceMerge {
    /// The face that replaces the two.
    pub face: FaceKey,
    /// The map from the part's keys before the merge to its keys after.
    pub changes: ChangeMap,
}

/// The result of [`Operation::split_face`].
pub struct FaceSplit {
    /// The face on one side of the split, which keeps the face's other loops.
    pub kept: FaceKey,
    /// The new face on the other side of the split.
    pub made: FaceKey,
    /// The map from the part's keys before the split to its keys after.
    pub changes: ChangeMap,
}

fn wire_members(
    part: &Part,
    edge: EdgeKey,
) -> Result<Vec<(ShellKey, Vec<EdgeKey>)>, OperationError> {
    let mut wires = Vec::new();
    for &key in part.edge_shells(edge)? {
        if let ShellContents::Wire(edges) = part.shell_record(key)?.contents() {
            wires.push((key, edges.iter().map(|edge| edge.key).collect()));
        }
    }
    Ok(wires)
}

impl Operation {
    /// Joins two faces on the same placed surface and sense, keeping `a`'s colour and the marks of
    /// both. Shared edges and their vertices are removed only when no remaining face or edge uses
    /// them.
    pub fn merge_faces(&mut self, a: FaceKey, b: FaceKey) -> Result<FaceMerge, OperationError> {
        self.step(|operation| {
            let part = operation.part()?;
            let (first, second) = (part.face_record(a)?, part.face_record(b)?);
            if a == b
                || !first.surface_local().same_geometry(&second.surface_local())
                || first.same_sense != second.same_sense
            {
                return Err(OperationError::RecordAt {
                    part: part.key(),
                    source: crate::part::PartError::Unmergeable(a, b),
                });
            }
            let second_edges = second
                .loops
                .iter()
                .flatten()
                .map(|coedge| coedge.edge.key)
                .collect::<BTreeSet<_>>();
            let shared = first
                .loops
                .iter()
                .flatten()
                .map(|coedge| coedge.edge.key)
                .filter(|key| second_edges.contains(key))
                .collect::<BTreeSet<_>>();
            if shared.is_empty() {
                return Err(OperationError::RecordAt {
                    part: part.key(),
                    source: crate::part::PartError::Apart(a, b),
                });
            }
            let rest = first
                .loops
                .iter()
                .chain(&second.loops)
                .flatten()
                .filter(|coedge| !shared.contains(&coedge.edge.key))
                .map(Coedge::without_handle)
                .collect();
            let loops = crate::part::input::chain(part, rest)?;
            let source = part.local_source(Entity::Face(b))?;
            let tolerance = first.tolerance.max(second.tolerance);
            let maximum = first.maximum || second.maximum;
            // One placed surface, so `b`'s marks hold in `a`'s parameters.
            let marks = (!part.face_mark_keys(b).is_empty()).then(|| {
                part.face_mark_keys(a)
                    .iter()
                    .chain(part.face_mark_keys(b))
                    .map(|&mark| MarkInput::Kept(mark))
                    .collect::<Vec<_>>()
            });
            let shells = part
                .face_shells(b)?
                .iter()
                .map(|&key| {
                    part.shell(key).map(|shell| {
                        (
                            key,
                            shell
                                .face_keys()
                                .filter(|&face| face != b)
                                .collect::<Vec<_>>(),
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let removed_edges = shared
                .into_iter()
                .map(|key| {
                    Ok((
                        key,
                        part.edge_faces(key)?
                            .iter()
                            .all(|&face| face == a || face == b),
                    ))
                })
                .collect::<Result<Vec<_>, OperationError>>()?
                .into_iter()
                .filter_map(|(key, remove)| remove.then_some(key))
                .collect::<BTreeSet<_>>();
            let ends = removed_edges
                .iter()
                .map(|&key| part.edge_record(key).map(Edge::ends))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .collect::<BTreeSet<_>>();
            let removed_vertices = ends
                .into_iter()
                .map(|key| {
                    Ok((
                        key,
                        part.vertex_edges(key)?
                            .iter()
                            .all(|edge| removed_edges.contains(edge)),
                    ))
                })
                .collect::<Result<Vec<_>, OperationError>>()?
                .into_iter()
                .filter_map(|(key, remove)| remove.then_some(key))
                .collect::<Vec<_>>();
            let mut batch = operation.batch()?;
            let kept = batch.face(a)?;
            let removed = batch.face(b)?;
            let loops = loops
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|coedge| {
                            let edge = batch.edge(coedge.edge)?;
                            Ok(coedge.with_edge(edge))
                        })
                        .collect::<Result<Vec<_>, OperationError>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            batch.set_face_loops(kept, loops)?;
            batch.raise_face_tolerance(kept, tolerance, crate::part::Reason::Merge)?;
            batch.set_face_tolerance(kept, tolerance, maximum)?;
            batch.add_continuation(BatchEntity::Face(kept), source)?;
            if let Some(marks) = marks {
                batch.set_face_marks(kept, marks)?;
            }
            batch.remove_face(removed)?;
            shells.into_iter().try_for_each(|(key, faces)| {
                let shell = batch.shell(key)?;
                let faces = faces
                    .into_iter()
                    .map(|key| batch.face(key))
                    .collect::<Result<Vec<_>, _>>()?;
                batch.set_shell_faces(shell, faces)
            })?;
            removed_edges.into_iter().try_for_each(|key| {
                let edge = batch.edge(key)?;
                batch.remove_edge(edge)
            })?;
            removed_vertices.into_iter().try_for_each(|key| {
                let vertex = batch.vertex(key)?;
                batch.remove_vertex(vertex)
            })?;
            let result = batch.materialize()?;
            Ok(FaceMerge {
                face: result.face(kept)?,
                changes: result.changes,
            })
        })
    }

    /// Replaces two edges meeting only each other at `joint` by one edge on the supplied curve.
    /// Each affected loop receives the pcurve returned for its first coedge of the pair.
    pub fn join_edges(
        &mut self,
        a: EdgeKey,
        b: EdgeKey,
        joint: VertexKey,
        curve: &crate::geometry::SpaceCurve,
        range: (Umm, Umm),
        mut pcurve: impl FnMut(FaceKey, &Coedge) -> Option<Arc<Pcurve>>,
    ) -> Result<EdgeJoin, OperationError> {
        self.step(|operation| {
            let part = operation.part()?;
            let (first, second) = (part.edge_record(a)?.clone(), part.edge_record(b)?.clone());
            let faces = part.edge_faces(a)?;
            if a == b
                || !first.ends().contains(&joint)
                || !second.ends().contains(&joint)
                || faces != part.edge_faces(b)?
                || part.vertex_edges(joint)?.len() != 2
            {
                return Err(OperationError::RecordAt {
                    part: part.key(),
                    source: crate::part::PartError::Unjoinable(a, b),
                });
            }
            let far = |edge: &Edge| edge.ends()[usize::from(edge.ends()[0] == joint)];
            let ends = [far(&first), far(&second)];
            if ends.contains(&joint) {
                return Err(OperationError::RecordAt {
                    part: part.key(),
                    source: crate::part::PartError::Unjoinable(a, b),
                });
            }
            let along = [first.ends()[1] == joint, second.ends()[0] == joint];
            let wires = wire_members(part, a)?;
            let sources = [
                part.local_source(Entity::Edge(a))?,
                part.local_source(Entity::Edge(b))?,
            ];
            let faces = faces
                .iter()
                .map(|&key| part.face_record(key).map(|face| (key, face.key_loops())))
                .collect::<Result<Vec<_>, _>>()?;
            let mut batch = operation.batch()?;
            let ends = [batch.vertex(ends[0])?, batch.vertex(ends[1])?];
            let tolerance = first.tolerance.max(second.tolerance);
            let made = batch.add_placed_edge(curve, range, ends, tolerance)?;
            batch.set_edge_tolerance(made, tolerance, first.maximum || second.maximum)?;
            sources
                .into_iter()
                .try_for_each(|source| batch.add_continuation(BatchEntity::Edge(made), source))?;
            for (key, loops) in faces {
                let face = batch.face(key)?;
                let loops = loops
                    .into_iter()
                    .map(|row| {
                        let mut result = Vec::new();
                        for (index, coedge) in row.iter().enumerate() {
                            if coedge.edge != a && coedge.edge != b {
                                result.push(coedge.clone().with_edge(batch.edge(coedge.edge)?));
                                continue;
                            }
                            let previous = &row[(index + row.len() - 1) % row.len()];
                            let first = row.len() == 2 && index == 0;
                            if (previous.edge == a || previous.edge == b) && !first {
                                continue;
                            }
                            result.push(
                                Coedge::new(
                                    made,
                                    coedge.reversed == along[usize::from(coedge.edge == b)],
                                )
                                .with_pcurve(pcurve(key, coedge)),
                            );
                        }
                        Ok(result)
                    })
                    .collect::<Result<Vec<_>, OperationError>>()?;
                batch.set_face_loops(face, loops)?;
            }
            for (key, members) in wires {
                let mut edges = members
                    .into_iter()
                    .filter(|edge| *edge != a && *edge != b)
                    .map(|edge| batch.edge(edge))
                    .collect::<Result<Vec<_>, _>>()?;
                edges.push(made);
                let shell = batch.shell(key)?;
                batch.set_shell_contents(shell, ShellContents::Wire(edges))?;
            }
            for key in [a, b] {
                let edge = batch.edge(key)?;
                batch.remove_edge(edge)?;
            }
            let joint = batch.vertex(joint)?;
            batch.remove_vertex(joint)?;
            let result = batch.materialize()?;
            Ok(EdgeJoin {
                edge: result.edge(made)?,
                changes: result.changes,
            })
        })
    }

    /// Splits a loop along a chain between the ends of the two selected coedges.
    /// The kept face retains its other loops; all its shells also receive the new face.
    pub fn split_face(
        &mut self,
        key: FaceKey,
        row: usize,
        after: [usize; 2],
        along: Vec<Coedge>,
    ) -> Result<FaceSplit, OperationError> {
        self.step(|operation| {
            let part = operation.part()?;
            let face = part.face_handle(key)?.pointer;
            let count = face
                .loops
                .get(row)
                .ok_or(crate::part::PartError::NoLoop(row))?
                .len();
            let [first, last] = after;
            if first >= count || last >= count || first == last || along.is_empty() {
                return Err(crate::part::PartError::Unjoined {
                    r#loop: row,
                    after: first,
                }
                .into());
            }
            let source = part.local_source(Entity::Face(key))?;
            let shells = part
                .face_shells(key)?
                .iter()
                .map(|&key| {
                    part.shell(key)
                        .map(|shell| (key, shell.face_keys().collect::<Vec<_>>()))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mut batch = operation.batch()?;
            let kept = batch.face(key)?;
            let draft = batch.face_draft(&face, batch.operation.part()?.own_face_colour(key));
            let along = along
                .into_iter()
                .map(|coedge| {
                    let edge = batch.edge(coedge.edge)?;
                    Ok(coedge.with_edge(edge))
                })
                .collect::<Result<Vec<_>, OperationError>>()?;
            let run = |from: usize, to: usize| {
                (1..=(to + count - from) % count)
                    .map(|offset| draft.loops[row][(from + offset) % count].clone())
                    .collect::<Vec<_>>()
            };
            let backwards = along
                .iter()
                .rev()
                .map(|coedge| coedge.clone().flipped())
                .collect::<Vec<_>>();
            let kept_loop = [run(first, last), backwards].concat();
            let new_loop = [run(last, first), along].concat();
            let mut kept_loops = draft.loops.clone();
            kept_loops[row] = kept_loop;
            batch.set_face_loops(kept, kept_loops)?;
            let made = batch.add_face(
                draft.surface,
                draft.placement,
                draft.same_sense,
                vec![new_loop],
                draft.tolerance,
            )?;
            batch.set_face_colour(made, draft.colour)?;
            batch.set_face_tolerance(made, draft.tolerance, draft.maximum)?;
            batch.add_continuation(BatchEntity::Face(made), source)?;
            shells.into_iter().try_for_each(|(key, faces)| {
                let shell = batch.shell(key)?;
                let mut faces = faces
                    .into_iter()
                    .map(|key| batch.face(key))
                    .collect::<Result<Vec<_>, _>>()?;
                faces.push(made);
                batch.set_shell_faces(shell, faces)
            })?;
            let result = batch.materialize()?;
            Ok(FaceSplit {
                kept: result.face(kept)?,
                made: result.face(made)?,
                changes: result.changes,
            })
        })
    }

    /// Splits strictly inside the range; every coedge uses both pieces in its original direction.
    pub fn split_edge(&mut self, key: EdgeKey, at: Umm) -> Result<EdgeSplit, OperationError> {
        self.step(|operation| {
            let part = operation.part()?;
            let edge = part.edge_record(key)?.clone();
            let (from, to) = edge.range;
            if !(from.0 < at.0 && at.0 < to.0) {
                return Err(crate::part::PartError::SplitPoint {
                    at: at.0,
                    from: from.0,
                    to: to.0,
                }
                .into());
            }
            let wires = wire_members(part, key)?;
            let point = edge.curve_local().point(at);
            let source = part.local_source(Entity::Edge(key))?;
            let faces = part
                .edge_faces(key)?
                .iter()
                .map(|&key| part.face_handle(key).map(|face| (key, face.pointer)))
                .collect::<Result<Vec<_>, _>>()?;
            let mut batch = operation.batch()?;
            let before = batch.edge(key)?;
            let curve = batch.curve(edge.curve.key)?;
            let start = batch.vertex(edge.ends[0].key)?;
            let end = batch.vertex(edge.ends[1].key)?;
            let vertex = batch.add_vertex(point, crate::part::BASE_TOLERANCE)?;
            let after = batch.add_edge(
                curve,
                edge.placement_local,
                (at, to),
                [vertex, end],
                edge.tolerance,
            )?;
            batch.set_edge_tolerance(after, edge.tolerance, edge.maximum)?;
            batch.set_edge_curve(before, curve, edge.placement_local, (from, at))?;
            batch.set_edge_ends(before, [start, vertex])?;
            batch.add_continuation(BatchEntity::Edge(after), source.clone())?;
            batch.add_source(BatchEntity::Vertex(vertex), source)?;
            faces.into_iter().try_for_each(|(face_key, face)| {
                let mut draft =
                    batch.face_draft(&face, batch.operation.part()?.own_face_colour(face_key));
                draft.loops = draft
                    .loops
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .flat_map(|coedge| {
                                if coedge.edge.id != before.id {
                                    return vec![coedge];
                                }
                                let second = coedge.clone().with_edge(after);
                                match coedge.reversed {
                                    false => vec![coedge, second],
                                    true => vec![second, coedge],
                                }
                            })
                            .collect()
                    })
                    .collect();
                let face_ref = batch.face(face_key)?;
                batch.set_face_loops(face_ref, draft.loops)
            })?;
            for (key, members) in wires {
                let mut edges = members
                    .into_iter()
                    .map(|edge| batch.edge(edge))
                    .collect::<Result<Vec<_>, _>>()?;
                edges.push(after);
                let shell = batch.shell(key)?;
                batch.set_shell_contents(shell, ShellContents::Wire(edges))?;
            }
            let result = batch.materialize()?;
            Ok(EdgeSplit {
                before: result.edge(before)?,
                after: result.edge(after)?,
                vertex: result.vertex(vertex)?,
                changes: result.changes,
            })
        })
    }
}
