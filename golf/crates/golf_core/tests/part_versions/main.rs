/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The publishing, versions and shells parts of the contract in src/part/CONTRACT.md.

#[path = "../part_contract/common.rs"]
pub mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use golf_core::geometry::AccessError;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Entity;
use golf_core::part::Part;
use golf_core::part::PartError;
use golf_core::part::Reason;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use itertools::Itertools;

use crate::common::AREA_ROUNDING;
use crate::common::ROUNDING;
use crate::common::add_line_pcurves;
use crate::common::assert_handles_match_tables;
use crate::common::cube;
use crate::common::line;
use crate::common::snapshot;
use crate::common::split_top;
use crate::common::vertex;

#[test]
fn the_first_bound_read_after_two_rigid_moves_resolves_original_ids_to_current_records() {
    let (source, faces) = cube();
    let mut face = faces[0];
    let domain = source
        .face(face)
        .expect("source face")
        .domain()
        .expect("numerical domain");
    let shift = golf_spaces::Isometry3::translation(2., 3., 4.);
    let mut current = source;
    let mut correspondence = Vec::new();
    for _ in 0..2 {
        let mut moved = current;
        let (_, changes) = moved.edit(|op| op.move_by(&shift)).expect("rigid movement");
        face = changes
            .face(face)
            .expect("valid map")
            .expect("surviving face");
        correspondence.push(changes);
        current = moved;
    }
    let bound = current
        .face(face)
        .expect("final face")
        .bound_domain()
        .expect("current bindings");
    assert!(Arc::ptr_eq(&domain, &bound.domain));
    assert_eq!(bound.bindings.edges.len(), 4);
    assert_eq!(bound.bindings.vertices.len(), 4);
    for (id, handle) in &bound.bindings.edges {
        let key = correspondence
            .iter()
            .fold(golf_core::geometry::edge_key(*id), |key, changes| {
                changes
                    .edge(key)
                    .expect("valid map")
                    .expect("surviving edge")
            });
        assert_eq!(handle.key, key);
        assert!(std::ptr::eq(
            &**handle,
            current.edge_record(key).expect("final edge")
        ));
    }
    for (id, handle) in &bound.bindings.vertices {
        let key =
            correspondence
                .iter()
                .fold(golf_core::geometry::vertex_key(*id), |key, changes| {
                    changes
                        .vertex(key)
                        .expect("valid map")
                        .expect("surviving vertex")
                });
        assert_eq!(handle.key, key);
        assert!(std::ptr::eq(
            &**handle,
            current.vertex(key).expect("final vertex")
        ));
    }
}

#[test]
fn retained_bindings_and_concurrent_queries_share_one_domain_on_current_records_after_a_move() {
    let (before, faces) = cube();
    before
        .face(faces[0])
        .expect("source face")
        .bound_domain()
        .expect("source domain");
    let mut moved = before;
    let (_, changes) = moved
        .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(2., 3., 4.)))
        .expect("rigid movement");
    let face = changes
        .face(faces[0])
        .expect("valid mapping")
        .expect("surviving face");
    let retained = moved
        .face(face)
        .expect("transferred face")
        .bound_domain()
        .expect("current binding");
    let start = std::sync::Barrier::new(2);
    let read = || {
        start.wait();
        moved
            .face(face)
            .expect("current face")
            .bound_domain()
            .expect("fresh result")
    };
    let (fresh, other) = std::thread::scope(|scope| {
        let reader = scope.spawn(read);
        (read(), reader.join().expect("reader completes"))
    });
    assert!(Arc::ptr_eq(&fresh.domain, &other.domain));
    assert!(Arc::ptr_eq(&fresh.bindings, &other.bindings));
    assert!(Arc::ptr_eq(&retained.domain, &fresh.domain));
    for result in [retained, fresh] {
        assert_eq!(result.bindings.edges.len(), 4);
        assert_eq!(result.bindings.vertices.len(), 4);
        for handle in result.bindings.edges.values() {
            assert!(std::ptr::eq(
                Arc::as_ptr(&handle.pointer),
                moved.edge_record(handle.key).expect("current edge")
            ));
        }
    }
}

#[test]
fn immutable_part_versions_share_records_and_isolate_successful_and_failed_edits() {
    let (live, faces) = cube();
    let before = Arc::new(live.snapshot().expect("complete part snapshot"));
    let original = snapshot(&before);
    let vertex = vertex(&before, 0);
    let incident = before
        .vertex_edges(vertex)
        .expect("the vertex belongs to the cube")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let copy = before.clone();
    assert!(Arc::ptr_eq(&before, &copy));
    let (sibling, _) = before.fork().expect("the sibling forks before either edit");
    let (failure_base, _) = before
        .fork()
        .expect("the failure trial forks before either edit");
    let weak = Arc::downgrade(&before);
    let mut next = live;
    let (_, changes) = next
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let reference = batch.vertex(vertex)?;
            batch.raise_vertex_tolerance(reference, 1e-4, Reason::Gap)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the vertex tolerance edit accepts");
    let current = changes
        .vertex(vertex)
        .expect("the map is valid")
        .expect("the vertex remains");
    assert_ne!(current, vertex);
    assert_eq!(
        next.vertex(current)
            .expect("the revised vertex exists")
            .tolerance(),
        1e-4
    );
    assert_eq!(
        next.vertex(vertex).err(),
        Some(golf_core::geometry::AccessError::Missing {
            part: next.key(),
            entity: Entity::Vertex(vertex)
        })
    );
    for edge in incident {
        let replaced = changes
            .edge(edge)
            .expect("the map is valid")
            .expect("the incident edge remains");
        assert_ne!(replaced, edge);
        assert!(
            next.edge(replaced)
                .expect("the revised edge exists")
                .ends()
                .contains(&current)
        );
        for &face in before
            .edge_faces(edge)
            .expect("the old edge belongs to the cube")
        {
            let revised = changes
                .face(face)
                .expect("the map is valid")
                .expect("the incident face remains");
            assert_ne!(revised, face);
            assert!(
                next.face(revised)
                    .expect("the revised face exists")
                    .edges()
                    .expect("current face edges")
                    .contains(&replaced)
            );
        }
    }
    assert!(std::ptr::eq(
        before.face_record(faces[1]).expect("the top exists"),
        next.face_record(faces[1])
            .expect("the opposite top is unchanged")
    ));
    assert_eq!(snapshot(&before), original);
    let mut branch = sibling;
    let (_, branch_changes) = branch
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let reference = batch.vertex(vertex)?;
            batch.raise_vertex_tolerance(reference, 2e-4, Reason::Gap)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the explicit sibling accepts independently");
    let branch_vertex = branch_changes
        .vertex(vertex)
        .expect("the map is valid")
        .expect("the vertex remains");
    assert_eq!(
        branch
            .vertex(branch_vertex)
            .expect("the sibling vertex exists")
            .tolerance(),
        2e-4
    );
    assert_eq!(
        next.vertex(current)
            .expect("the first sibling remains")
            .tolerance(),
        1e-4
    );
    assert_eq!(branch.validate(), vec![]);
    let failure = failure_base;
    let failure_base = failure.snapshot().expect("complete part snapshot");
    let failure_snapshot = snapshot(&failure_base);
    let mut failure =
        golf_core::part::Operation::new(failure).expect("the failure base is current");
    let mut batch = failure.batch().expect("the operation is editable");
    let reference = batch.vertex(vertex).expect("the original vertex exists");
    batch
        .raise_vertex_tolerance(reference, 1e-3, Reason::Gap)
        .expect("the first candidate is valid");
    batch
        .materialize()
        .expect("the first candidate materializes");
    let current = failure
        .part()
        .expect("the candidate can be queried")
        .vertices()
        .next()
        .expect("the cube has vertices")
        .0;
    let mut batch = failure.batch().expect("the next phase can be staged");
    let reference = batch.vertex(current).expect("the current vertex exists");
    assert!(matches!(
        batch.raise_vertex_tolerance(reference, -1., Reason::Gap),
        Err(golf_core::part::OperationError::Record(
            PartError::Tolerance(-1.)
        ))
    ));
    drop(batch);
    assert_eq!(
        failure.commit().err(),
        Some(golf_core::part::OperationError::Record(
            PartError::Tolerance(-1.)
        ))
    );
    assert_eq!(snapshot(&failure_base), failure_snapshot);
    assert_eq!(snapshot(&before), original);
    drop(copy);
    let restored = before.clone();
    drop(before);
    assert!(weak.upgrade().is_some());
    assert_eq!(snapshot(&restored), original);
    drop(restored);
    assert!(weak.upgrade().is_none());
}

#[test]
fn populated_dependency_caches_are_shared_while_composition_and_clearing_are_independent() {
    let (part, faces) = cube();
    let before = part;
    let live_before = before;
    let before = live_before.snapshot().expect("complete part snapshot");
    let face = faces[0];
    let view = before.face(face).expect("the face exists");
    view.domain().expect("the cube face closes");
    view.leaves().expect("the face has leaves");
    view.edges().expect("the edge list computes");
    view.bound_domain()
        .expect("the bindings complete before copying");
    before.bounds().expect("the part bounds compute");
    let vertex = view.loops()[0][0].edge.key;
    let vertex = before
        .edge(vertex)
        .expect("the boundary edge exists")
        .ends()[0];
    let incident = before
        .vertex_edges(vertex)
        .expect("the vertex belongs to the cube")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let mut copy = before.fork().expect("independent fork").0;
    let copied = copy.face(face).expect("the unchanged face exists");
    assert!(Arc::ptr_eq(
        &(view.domain().expect("the domain is held")),
        &(copied.domain().expect("the domain is copied"))
    ));
    assert!(Arc::ptr_eq(
        &(view.leaves().expect("the leaves are held")),
        &(copied.leaves().expect("the leaves are copied"))
    ));
    assert_eq!(view.edges(), copied.edges());
    assert!(Arc::ptr_eq(
        &view.bound_domain().expect("the bindings exist").bindings,
        &copied
            .bound_domain()
            .expect("the bindings are copied")
            .bindings
    ));
    assert!(std::ptr::eq(
        before
            .vertex_edges(vertex)
            .expect("the original vertex exists")
            .iter()
            .next()
            .expect("the cube vertex has an edge"),
        copy.vertex_edges(vertex)
            .expect("the copied vertex exists")
            .iter()
            .next()
            .expect("the copied vertex has the edge")
    ));
    copy.release_bounds();
    assert!(before.holds_bounds());
    assert!(!copy.holds_bounds());
    assert!(Arc::ptr_eq(
        &(view.domain().expect("the domain is held")),
        &(copy
            .face(face)
            .expect("the face remains")
            .domain()
            .expect("the domain is kept"))
    ));
    let mut next = live_before;
    let (added, versions) = next
        .edit(|operation| {
            let point = operation.part()?.vertex(vertex)?.point_local();
            let mut batch = operation.batch()?;
            let start = batch.add_vertex(point, BASE_TOLERANCE)?;
            let other = batch.add_vertex(point + Vector3::Z, BASE_TOLERANCE)?;
            let (curve, range) = line(point, point + Vector3::Z);
            let edge = batch.add_placed_edge(&curve, range, [start, other], BASE_TOLERANCE)?;
            common::own(&mut batch, golf_core::part::ShellInput::Wire(vec![edge]));
            let result = batch.materialize()?;
            result.edge(edge)
        })
        .expect("the extra edge is valid");
    assert_eq!(versions.face(face), Ok(Some(face)));
    assert_eq!(
        before
            .vertex_edges(vertex)
            .expect("the original vertex exists")
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        incident
    );
    assert_eq!(
        next.vertex_edges(vertex)
            .expect("the cube vertex exists")
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        incident
    );
    let start = next.edge(added).expect("the wire edge exists").ends()[0];
    assert_eq!(
        next.vertex_edges(start).expect("the wire vertex exists"),
        &BTreeSet::from([added])
    );
    assert!(Arc::ptr_eq(
        &(before
            .face(face)
            .expect("the face remains")
            .domain()
            .expect("the old domain is held")),
        &(next
            .face(face)
            .expect("the unchanged face remains")
            .domain()
            .expect("the unchanged domain is reused"))
    ));
}

#[test]
fn shared_children_retain_their_dependencies_without_retaining_parents() {
    let (part, faces) = cube();
    let face = part.face_handle(faces[0]).expect("the face exists");
    let edge = face.pointer.loops[0][0].edge.clone();
    let vertex = edge.pointer.ends[0].clone();
    let weak_face = Arc::downgrade(&face.pointer);
    let weak_edge = Arc::downgrade(&edge.pointer);
    let weak_vertex = Arc::downgrade(&vertex.pointer);
    let copy = part.snapshot().expect("complete part snapshot");
    assert!(Arc::ptr_eq(
        &face.pointer,
        &copy
            .face_handle(faces[0])
            .expect("the clone has the face")
            .pointer
    ));
    drop(part);
    drop(copy);
    assert!(weak_face.upgrade().is_some());
    drop(face);
    assert!(weak_face.upgrade().is_none());
    assert!(weak_edge.upgrade().is_some());
    drop(edge);
    assert!(weak_edge.upgrade().is_none());
    assert!(weak_vertex.upgrade().is_some());
    drop(vertex);
    assert!(weak_vertex.upgrade().is_none());
}

#[test]
fn transformations_reconnect_loaded_children_to_the_transformed_tables() {
    let (part, _) = cube();
    let live_part = part;
    let part = live_part.snapshot().expect("complete part snapshot");
    let mut moved = part
        .fork()
        .expect("movement and reflection fork up front")
        .0;
    moved
        .edit(|op| op.move_by(&golf_spaces::Isometry3::from_translation(Vector3::X)))
        .expect("the movement is rigid");
    assert_handles_match_tables(&moved);
    let mirror = golf_core::geometry::Mirror::new(Point3::ZERO, Vector3::X)
        .expect("the mirror normal is nonzero");
    let mut mirrored = live_part;
    mirrored
        .edit(|op| op.mirror_by(&mirror))
        .expect("planes and lines can be reflected");
    assert_handles_match_tables(&mirrored);
    assert_handles_match_tables(&part);
}

#[test]
fn publication_tracks_new_dependencies_through_successive_topology_edits() {
    let (before, _) = cube();
    let live_before = before;
    let before = live_before.snapshot().expect("complete part snapshot");
    let edge = before.edges().next().expect("the cube has edges").0;
    let mut split = live_before;
    let (result, _) = split
        .edit(|operation| operation.split_edge(edge, Umm(0.5)))
        .expect("the midpoint is inside the edge");
    assert_eq!(split.validate(), vec![]);
    let new_edge = result.after;
    let vertex = result.vertex;
    let mut next = split;
    let split = next.snapshot().expect("complete part snapshot");
    let (_, changes) = next
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::raise(operation, Entity::Vertex(vertex), 1e-4, Reason::Gap)?;
            Ok(())
        })
        .expect("the new vertex is editable");
    assert_eq!(next.validate(), vec![]);
    assert_ne!(changes.edge(new_edge), Ok(Some(new_edge)));
    for (vertex, _) in next.vertices() {
        let mut expected = next
            .edges()
            .filter(|(_, edge)| edge.ends().contains(&vertex))
            .map(|(key, _)| key)
            .collect::<Vec<_>>();
        expected.sort();
        assert_eq!(
            next.vertex_edges(vertex)
                .expect("the vertex exists")
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            expected
        );
    }
    let face = next.faces().next().expect("the cube has faces").0;
    let old_face = next.face(face).expect("the face exists");
    let surface = old_face.owned_surface_local();
    let same_sense = old_face.same_sense;
    let loops = old_face.key_loops();
    let parents = next
        .face_shells(face)
        .expect("the face exists")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let mut removed = next;
    let (_, changes) = removed
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::remove_face(operation, face)?;
            Ok(())
        })
        .expect("the face and its memberships can be removed together");
    let parents = parents
        .into_iter()
        .map(|key| {
            changes
                .shell(key)
                .expect("the map is valid")
                .expect("the shell remains")
        })
        .collect::<Vec<_>>();
    let mut restored = removed;
    let (replacement, _) = restored
        .edit(|operation| {
            let parent_faces = parents
                .iter()
                .map(|&key| {
                    Ok((
                        key,
                        operation
                            .part()?
                            .shell(key)?
                            .face_keys()
                            .collect::<Vec<_>>(),
                    ))
                })
                .collect::<Result<Vec<_>, golf_core::part::OperationError>>()?;
            let mut batch = operation.batch()?;
            let loops = common::bind_loops(&mut batch, loops)?;
            let replacement = batch.add_placed_face(&surface, same_sense, loops, BASE_TOLERANCE)?;
            for (shell, faces) in parent_faces {
                let mut faces = faces
                    .into_iter()
                    .map(|face| batch.face(face))
                    .collect::<Result<Vec<_>, _>>()?;
                faces.push(replacement);
                let shell = batch.shell(shell)?;
                batch.set_shell_faces(shell, faces)?;
            }
            batch.materialize()?.face(replacement)
        })
        .expect("the same boundary can be reinserted into its shells");
    assert_ne!(replacement, face);
    assert_eq!(
        restored.face(face).err(),
        Some(golf_core::geometry::AccessError::Missing {
            part: restored.key(),
            entity: Entity::Face(face)
        })
    );
    assert_eq!(restored.validate(), vec![]);
    assert_eq!(before.validate(), vec![]);
    assert_eq!(split.validate(), vec![]);
}

#[test]
fn publishing_moved_geometry_preserves_a_consistent_graph_without_a_prebuilt_vertex_index() {
    let (before, _) = cube();
    let mut after = before;
    let before = after.snapshot().expect("complete part snapshot");
    after
        .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(1., 2., 3.)))
        .expect("the movement is rigid");
    assert_eq!(before.validate(), vec![]);
    assert_eq!(after.validate(), vec![]);
}

#[test]
fn sibling_edits_keep_changed_dependency_caches_independent_and_share_unchanged_faces() {
    let (part, faces) = cube();
    let before = part;
    let vertex = vertex(&before, 0);
    let changed_face = faces[0];
    let kept_face = faces[1];
    for face in [changed_face, kept_face] {
        before
            .face(face)
            .expect("the cube face exists")
            .domain()
            .expect("the cube domain closes");
    }
    let (a_base, _) = before
        .fork()
        .expect("the first sibling forks before editing");
    let (b_base, _) = before
        .fork()
        .expect("the second sibling forks before editing");
    let branch = |mut base: Part, tolerance| {
        let (_, changes) = base
            .edit(|operation| {
                common::raise(operation, Entity::Vertex(vertex), tolerance, Reason::Gap)
            })
            .expect("the tolerance edit succeeds");
        (base, changes)
    };
    let (a, va) = branch(a_base, 1e-4);
    let (b, vb) = branch(b_base, 2e-4);
    let face_a = va
        .face(changed_face)
        .expect("the map is valid")
        .expect("the face remains");
    let face_b = vb
        .face(changed_face)
        .expect("the map is valid")
        .expect("the face remains");
    let view_a = a.face(face_a).expect("the first branch face exists");
    let view_b = b.face(face_b).expect("the second branch face exists");
    assert!(!Arc::ptr_eq(
        &(view_a.domain().expect("the first domain closes")),
        &(view_b.domain().expect("the second domain closes"))
    ));
    assert!(Arc::ptr_eq(
        &(before
            .face(kept_face)
            .expect("the retained face exists")
            .domain()
            .expect("the retained domain closes")),
        &(a.face(kept_face)
            .expect("the unchanged face exists")
            .domain()
            .expect("the unchanged domain closes"))
    ));
    let original = before
        .face(changed_face)
        .expect("the retained face exists")
        .domain()
        .expect("the retained domain closes");
    for view in [&view_a, &view_b] {
        assert!(!Arc::ptr_eq(
            &original,
            &view.domain().expect("the branch domain closes")
        ));
    }
}

#[test]
fn ordinary_placement_edits_version_parents_and_preserve_retained_shapes() {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    let (mut before, mut faces) = cube();
    add_line_pcurves(&mut before, &mut faces);
    let (edge_base, _) = before
        .fork()
        .expect("the edge branch forks before either edit");
    let live_edge_base = edge_base;
    let edge_base = live_edge_base.snapshot().expect("complete part snapshot");
    let (face_base, _) = before
        .fork()
        .expect("the face branch forks before either edit");
    let (edge, old_edge) = before.edges().next().expect("the cube has edges");
    let curve = old_edge.curve.pointer.clone();
    let old_placement = old_edge.placement_local;
    let endpoints = old_edge.end_points_local();
    let parents = before
        .edge_faces(edge)
        .expect("the edge belongs to the cube")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let shell = before.shells().next().expect("the cube has a shell").0;
    for &face in &parents {
        before
            .face(face)
            .expect("the parent exists")
            .domain()
            .expect("the parent domain closes");
    }
    let placement = old_placement
        .compose(
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::ZERO,
                Rotation3::from_rotation_x(0.4),
            ))
            .expect("finite motion"),
        )
        .expect("finite composition");
    let mut after = live_edge_base;
    let (_, changes) = after
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let reference = batch.edge(edge)?;
            let curve = batch.curve(old_edge.curve.key)?;
            batch.set_edge_curve(reference, curve, placement, old_edge.range())?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the edge placement edit accepts");
    let current_edge = changes
        .edge(edge)
        .expect("the map is valid")
        .expect("the edge remains");
    assert_ne!(current_edge, edge);
    assert_ne!(changes.shell(shell).expect("the map is valid"), Some(shell));
    assert_eq!(after.key().stream(), edge_base.key().stream());
    assert_ne!(after.key(), edge_base.key());
    let current = after.edge(current_edge).expect("the revised edge exists");
    assert_eq!(current.curve.key, old_edge.curve.key);
    assert_eq!(current.placement_local, placement);
    assert!(Arc::ptr_eq(&curve, &current.curve.pointer));
    for (actual, expected) in current.end_points_local().into_iter().zip(endpoints) {
        assert!((actual - expected).length() <= ROUNDING);
    }
    for face in parents {
        let current_face = changes
            .face(face)
            .expect("the map is valid")
            .expect("the parent remains");
        assert_ne!(current_face, face);
        assert!(
            after
                .face(current_face)
                .expect("the parent exists")
                .loops()
                .iter()
                .flatten()
                .filter(|coedge| coedge.edge.key == current_edge)
                .all(|coedge| coedge.pcurve.is_none())
        );
        assert!(!Arc::ptr_eq(
            &after
                .face(current_face)
                .expect("the parent exists")
                .domain()
                .expect("the revised parent domain closes"),
            &before
                .face(face)
                .expect("the old parent exists")
                .domain()
                .expect("the old parent domain closes")
        ));
    }
    assert_eq!(old_edge.placement_local, old_placement);
    assert_eq!(after.validate(), vec![]);
    let face = faces[0];
    let old_face = before.face(face).expect("the plane face exists");
    let shape = old_face.surface.pointer.clone();
    let placement = old_face
        .placement_local
        .compose(
            golf_spaces::Rigid::new(Isometry3::translation(1., 0., 0.)).expect("finite motion"),
        )
        .expect("finite composition");
    old_face.domain().expect("the source plane domain closes");
    let mut after = face_base;
    let (_, changes) = after
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let reference = batch.face(face)?;
            let surface = batch.surface(old_face.surface.key)?;
            batch.set_face_surface(reference, surface, placement, old_face.same_sense())?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the face placement edit accepts");
    let current_face = changes
        .face(face)
        .expect("the map is valid")
        .expect("the face remains");
    assert_ne!(current_face, face);
    assert_ne!(changes.shell(shell).expect("the map is valid"), Some(shell));
    assert_eq!(changes.edge(edge), Ok(Some(edge)));
    let current = after
        .face(current_face)
        .expect("the revised plane face exists");
    assert_eq!(current.surface.key, old_face.surface.key);
    assert_eq!(current.placement_local, placement);
    assert!(
        current
            .loops()
            .iter()
            .flatten()
            .all(|coedge| coedge.pcurve.is_none())
    );
    assert!(Arc::ptr_eq(&shape, &current.surface.pointer));
    assert!(!Arc::ptr_eq(
        &current
            .domain()
            .expect("the translated plane domain closes"),
        &old_face.domain().expect("the source plane domain closes")
    ));
    assert_eq!(after.validate(), vec![]);
    assert!(
        (current.area().expect("the translated plane domain closes") - 1.).abs() <= AREA_ROUNDING
    );
}

#[test]
fn binding_checks_identity_and_uses_current_dependency_records() {
    use golf_core::geometry::FaceQuery;
    use golf_core::geometry::Identity;
    let (old, faces) = cube();
    let live_old = old;
    let old = live_old.snapshot().expect("complete part snapshot");
    let face = faces[0];
    let copy = old.snapshot().expect("complete part snapshot");
    let snapshot = copy.face(face).expect("the face exists");
    let identity = snapshot
        .identity()
        .expect("the snapshot has a full part identity");
    let vertex = old.face(face).expect("the face exists").loops()[0][0]
        .edge
        .ends()[0];
    let mut part = live_old;
    let (_, changes) = part
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::raise(operation, Entity::Vertex(vertex), 1e-4, Reason::Gap)?;
            Ok(())
        })
        .expect("the tolerance edit accepts");
    assert!(matches!(
        golf_core::geometry::FaceQuery::bind(identity, part.view()),
        Err(AccessError::OtherPart)
    ));
    let current_face = changes
        .face(face)
        .expect("the map is valid")
        .expect("the face remains");
    let current_vertex = changes
        .vertex(vertex)
        .expect("the map is valid")
        .expect("the vertex remains");
    let current = FaceQuery::bind(
        Identity {
            part: part.key(),
            key: current_face,
        },
        part.view(),
    )
    .expect("the current identity binds");
    assert_eq!(
        part.vertex(current_vertex)
            .expect("the current vertex exists")
            .tolerance,
        1e-4
    );
    assert_eq!(
        old.vertex(vertex).expect("the old vertex exists").tolerance,
        BASE_TOLERANCE
    );
    let current_domain = current.bound_domain().expect("the current graph binds");
    assert_eq!(
        current_domain
            .vertex(golf_core::geometry::vertex_id(current_vertex))
            .expect("the current vertex binds")
            .tolerance(),
        1e-4
    );
    let retained = golf_core::geometry::FaceQuery::bind(identity, old.view())
        .expect("the old identity still binds its snapshot");
    let retained_domain = retained.bound_domain().expect("the old graph binds");
    assert_eq!(
        retained_domain
            .vertex(golf_core::geometry::vertex_id(vertex))
            .expect("the old vertex binds")
            .tolerance(),
        BASE_TOLERANCE
    );
    assert!(!Arc::ptr_eq(
        &current_domain.domain,
        &retained_domain.domain
    ));
    let (other, _) = cube();
    assert!(matches!(
        golf_core::geometry::FaceQuery::bind(identity, other.view()),
        Err(AccessError::OtherPart)
    ));
}

#[test]
fn current_binding_rejects_replaced_and_tombstoned_keys() {
    use golf_core::geometry::Identity;
    let (original, faces) = cube();
    let live = original;
    let original = live.snapshot().expect("complete part snapshot");
    let face = faces[0];
    let view_part = original.snapshot().expect("complete part snapshot");
    let view = view_part.face(face).expect("the face exists");
    let identity = view.identity().expect("the view has a part identity");
    let mut part = live;
    let (_, changes) = part
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::mark_maximum(operation, Entity::Face(face))?;
            Ok(())
        })
        .expect("the maximum mark accepts");
    assert!(matches!(
        golf_core::geometry::FaceQuery::bind(identity, part.view()),
        Err(AccessError::OtherPart)
    ));
    assert!(
        matches!(golf_core::geometry::FaceQuery::bind(Identity { part: part.key(), key: face }, part.view()), Err(AccessError::Missing { part: owner, entity: Entity::Face(key) }) if owner == part.key() && key == face)
    );
    let face = changes
        .face(face)
        .expect("the map is valid")
        .expect("the face remains");
    let mut removed = part;
    removed
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::remove_face(operation, face)?;
            Ok(())
        })
        .expect("the face and its memberships can be removed together");
    assert!(
        matches!(removed.face(face), Err(AccessError::Missing { part: owner, entity: Entity::Face(key) }) if owner == removed.key() && key == face)
    );
    assert!(original.face(faces[0]).is_ok());
}

#[test]
fn a_standalone_view_keeps_its_graph_and_slots_when_the_part_changes() {
    let (before, faces) = cube();
    let face = faces[0];
    let vertex = before.face(face).expect("the face exists").loops()[0][0]
        .edge
        .ends()[0];
    let saved = before.snapshot().expect("complete part snapshot");
    let snapshot = saved.face(face).expect("the standalone face binds");

    let original = snapshot.bound_domain().expect("the standalone graph binds");
    let original_domain = &original.domain;
    let vertex_id = golf_core::geometry::vertex_id(vertex);
    let mut part = before;
    let (_, changes) = part
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::raise(operation, Entity::Vertex(vertex), 1e-3, Reason::Gap)?;
            Ok(())
        })
        .expect("the tolerance edit accepts");
    let face = changes
        .face(face)
        .expect("the map is valid")
        .expect("the face remains");
    let vertex = changes
        .vertex(vertex)
        .expect("the map is valid")
        .expect("the vertex remains");

    assert!(Arc::ptr_eq(
        original_domain,
        &(snapshot.domain().expect("the retained domain stays warm"))
    ));
    assert_eq!(
        original
            .vertex(vertex_id)
            .expect("the old vertex remains bound")
            .tolerance(),
        BASE_TOLERANCE
    );
    let current = part.face(face).expect("the current face exists");
    assert_eq!(
        current
            .bound_domain()
            .expect("the current graph binds")
            .vertex(golf_core::geometry::vertex_id(vertex))
            .expect("the revised vertex binds")
            .tolerance(),
        1e-3
    );
}

#[test]
fn retained_handles_keep_geometry_until_the_last_one_drops() {
    let (part, faces) = cube();
    let original = part.shells().next().expect("the cube has a shell").0;
    let live = part;
    let owner = live.snapshot().expect("complete part snapshot");
    let face = owner
        .face_handle(faces[0])
        .expect("the cube has a bottom face");
    let leaf = Arc::downgrade(&face.surface.pointer);
    let shell = owner.shell(original).expect("the shell exists").handle();
    let edge_key = owner
        .face(faces[0])
        .expect("the face exists")
        .edges()
        .expect("current face edges")[0];
    let edge = owner
        .edge_handle(edge_key)
        .expect("the boundary edge exists");
    let vertex_key = edge.ends()[0];
    let vertex = owner
        .vertex_handle(vertex_key)
        .expect("the endpoint exists");
    let point = vertex.point_local();
    let ends = edge.end_points_local();
    let mut changed = live;
    changed
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::remove_face(operation, faces[0])?;
            Ok(())
        })
        .expect("the bottom face and its memberships can be removed");
    assert_eq!(
        changed.face_record(faces[0]).map(|_| ()),
        Err(golf_core::geometry::AccessError::Missing {
            part: changed.key(),
            entity: Entity::Face(faces[0])
        })
    );
    drop(changed);
    drop(owner);
    assert!(
        (face
            .uncached()
            .area()
            .expect("the cold domain can still be computed")
            - 1.)
            .abs()
            <= AREA_ROUNDING
    );
    assert_eq!(vertex.point_local(), point);
    assert_eq!(edge.end_points_local(), ends);
    assert!(shell.closed_by_face_uses());
    drop(face);
    drop(edge);
    drop(vertex);
    assert!(leaf.upgrade().is_some());
    drop(shell);
    assert!(leaf.upgrade().is_none());
}

#[test]
fn publishing_rejects_shared_faces_repeated_members_and_empty_shells() {
    let (mut part, faces) = cube();
    let original = part.key();
    for membership in [vec![faces[0]], vec![faces[0], faces[0]], vec![]] {
        let result = part.edit(|operation| {
            let mut batch = operation.batch()?;
            let faces = membership
                .into_iter()
                .map(|key| batch.face(key))
                .collect::<Result<_, _>>()?;
            common::own(&mut batch, golf_core::part::ShellInput::Faces(faces));
            batch.materialize()
        });
        assert!(matches!(
            result,
            Err(golf_core::part::OperationError::IncompleteOwnership { .. })
        ));
        assert_eq!(part.key(), original);
        assert_eq!(part.shells().count(), 1);
    }
}

#[test]
fn shell_handles_follow_draft_edits_without_changing_retained_shells() {
    let (before, faces) = cube();
    let shell = before.shells().next().expect("the cube has a shell").0;
    let retained = before
        .shell(shell)
        .expect("the shell exists")
        .handle()
        .pointer;
    let original = before
        .face_handle(faces[0])
        .expect("the face exists")
        .pointer;
    let mut part = before;
    let (_, changes) = part
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::raise(operation, Entity::Face(faces[0]), 1e-4, Reason::Fit)?;
            Ok(())
        })
        .expect("the face tolerance edit accepts");
    let shell = changes
        .shell(shell)
        .expect("the map is valid")
        .expect("the shell remains");
    let face = changes
        .face(faces[0])
        .expect("the map is valid")
        .expect("the face remains");
    let current = part.shell_record(shell).expect("the revised shell exists");
    assert!(!std::ptr::eq(current, Arc::as_ptr(&retained)));
    assert!(Arc::ptr_eq(&retained.face_handles()[0].pointer, &original));
    assert!(std::ptr::eq(
        Arc::as_ptr(&current.face_handles()[0].pointer),
        part.face_record(face).expect("the revised face exists")
    ));
    assert_eq!(
        retained.face_handles()[0].pointer.tolerance(),
        BASE_TOLERANCE
    );
    assert_eq!(current.face_handles()[0].pointer.tolerance(), 1e-4);
    assert!(current.closed_by_face_uses());
    assert_eq!(
        current.face_keys().collect::<Vec<_>>(),
        faces
            .iter()
            .map(|&key| changes
                .face(key)
                .expect("the map is valid")
                .expect("each face remains"))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        part.face_shells(face).expect("the face exists"),
        &BTreeSet::from([shell])
    );
    assert_eq!(part.validate(), vec![]);
}

#[test]
fn shell_handles_follow_movement_and_survive_releasing_shell_trees() {
    let (part, faces) = cube();
    let shell = part.shells().next().expect("the cube has a shell").0;
    let retained = part
        .shell(shell)
        .expect("the shell exists")
        .handle()
        .pointer;
    let original_bounds = common::shell_bounds(&retained).expect("the cube has bounds");
    let mut cleared = part.fork().expect("independent fork").0;
    let mut moved = part;
    let part = moved.snapshot().expect("complete part snapshot");
    let (_, changes) = moved
        .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(2., 3., 4.)))
        .expect("the movement is rigid");
    let moved_shell = changes
        .shell(shell)
        .expect("the map is valid")
        .expect("the shell remains");
    part.face(faces[0])
        .expect("the face exists")
        .domain()
        .expect("the domain closes");
    cleared.release_shell_trees();
    for (changed, shell) in [(&moved, moved_shell), (&cleared, shell)] {
        let record = changed
            .shell_record(shell)
            .expect("the current shell exists");
        record.face_handles().iter().for_each(|handle| {
            assert!(std::ptr::eq(
                Arc::as_ptr(&handle.pointer),
                changed
                    .face_record(handle.key)
                    .expect("the face the handle names exists")
            ))
        });
        assert_eq!(changed.validate(), vec![]);
        assert!(record.closed_by_face_uses());
    }
    let moved_bounds = moved
        .shell(moved_shell)
        .expect("the shell exists")
        .bounds()
        .expect("the moved bounds compute")
        .expect("the shell has faces")
        .raw();
    let bounds = original_bounds.expect("the original shell has faces");
    let translation = Vector3::new(2., 3., 4.);
    assert!((moved_bounds.min - bounds.min - translation).length() <= ROUNDING);
    assert!((moved_bounds.max - bounds.max - translation).length() <= ROUNDING);
    assert!(Arc::ptr_eq(
        &part
            .face(faces[0])
            .expect("the face exists")
            .domain()
            .expect("the domain closes"),
        &cleared
            .face(faces[0])
            .expect("the fork keeps the face")
            .domain()
            .expect("the fork keeps the domain")
    ));
    assert_eq!(
        common::shell_bounds(&retained).expect("the old graph remains usable"),
        original_bounds
    );
}

#[test]
fn splitting_and_removing_faces_update_every_shell_membership() {
    let (before, faces) = cube();
    let first = before.shells().next().expect("the cube has a shell").0;
    let mut part = before;
    let split = split_top(&mut part, faces[1]);
    let first = split
        .changes
        .shell(first)
        .expect("the map is valid")
        .expect("the shell remains");
    assert_eq!(
        part.face_shells(split.made).expect("new face"),
        &BTreeSet::from([first])
    );
    assert_eq!(
        part.face_shells(split.kept).expect("retained face"),
        &BTreeSet::from([first])
    );
    assert_eq!(part.validate(), vec![]);
    let (_, changes) = part
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            common::remove_face(operation, split.kept)?;
            Ok(())
        })
        .expect("the remaining faces still form a sheet");
    let second = changes
        .shell(first)
        .expect("valid map")
        .expect("the shell survives");
    assert_eq!(
        part.face_shells(split.kept),
        Err(golf_core::geometry::AccessError::Missing {
            part: part.key(),
            entity: Entity::Face(split.kept)
        })
    );
    assert_eq!(
        part.face_shells(split.made).expect("the new face remains"),
        &BTreeSet::from([second])
    );
    assert_eq!(
        part.shell(second)
            .expect("the revised shell exists")
            .face_keys()
            .count(),
        6
    );
}

#[test]
fn clearing_shared_edge_caches_preserves_all_shell_and_face_handles() {
    let (part, faces) = cube();
    let owner = part;
    let second = owner.shells().next().expect("the cube shell").0;
    let bottom = faces[0];
    let side = faces[2];
    let retained = owner
        .shell(second)
        .expect("the shell exists")
        .handle()
        .pointer;
    let mut cleared = owner.fork().expect("independent fork").0;
    let key = cleared.key();
    cleared
        .release(golf_core::part::Level::EdgePoints, &[bottom])
        .expect("idle cache maintenance succeeds");
    let current = cleared
        .shell_record(second)
        .expect("the other shell remains");
    assert!(std::ptr::eq(Arc::as_ptr(&retained), current));
    assert!(Arc::ptr_eq(
        &retained.face_handles()[2].pointer,
        &current.face_handles()[2].pointer
    ));
    assert!(std::ptr::eq(
        Arc::as_ptr(&current.face_handles()[2].pointer),
        cleared.face_record(side).expect("the side is canonical")
    ));
    assert_eq!(cleared.key(), key);
    assert_eq!(cleared.validate(), vec![]);
}

#[test]
fn setting_an_edge_placement_keeps_the_draft_shells_current() {
    let (original, _) = cube();
    let live_original = original;
    let original = live_original.snapshot().expect("complete part snapshot");
    let (edge, record) = original.edges().next().expect("the cube has edges");
    let mut draft = live_original;
    draft
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let edge = batch.edge(edge)?;
            let curve = batch.curve(record.curve.key)?;
            batch.set_edge_curve(edge, curve, record.placement_local, record.range())?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the edge placement edit accepts");
    assert_eq!(draft.validate(), vec![]);
}

fn one_vertex_operation() -> (golf_core::part::Operation, golf_core::part::VertexKey) {
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut batch = operation.batch().expect("the operation is editable");
    let vertex = batch
        .add_vertex(Point3::ZERO, BASE_TOLERANCE)
        .expect("the point is finite");
    common::own(&mut batch, golf_core::part::ShellInput::Point(vertex));
    let result = batch.materialize().expect("the vertex has valid structure");
    (
        operation,
        result.vertex(vertex).expect("the vertex was installed"),
    )
}

fn point_entities(part: &Part, vertex: golf_core::part::VertexKey) -> Vec<Entity> {
    let shell = part
        .vertex_shells(vertex)
        .expect("point vertex")
        .iter()
        .copied()
        .collect_array::<1>()
        .expect("point shell")[0];
    vec![
        Entity::Vertex(vertex),
        Entity::Shell(shell),
        Entity::Body(part.shell_body(shell).expect("shell").expect("owner")),
    ]
}

fn remove_point(
    operation: &mut golf_core::part::Operation,
    vertex: golf_core::part::VertexKey,
) -> Result<(), golf_core::part::OperationError> {
    let part = operation.part()?;
    let [shell] = part
        .vertex_shells(vertex)?
        .iter()
        .copied()
        .collect_array()
        .expect("one point shell");
    let body = part.shell_body(shell)?.expect("owner");
    let mut batch = operation.batch()?;
    let body = batch.body(body)?;
    let shell = batch.shell(shell)?;
    let vertex = batch.vertex(vertex)?;
    batch.remove_body(body)?;
    batch.remove_shell(shell)?;
    batch.remove_vertex(vertex)?;
    batch.materialize()?;
    Ok(())
}

fn raised(
    operation: &mut golf_core::part::Operation,
    vertex: golf_core::part::VertexKey,
    to: f64,
) -> golf_core::part::VertexKey {
    let mut batch = operation.batch().expect("the operation is editable");
    let reference = batch.vertex(vertex).expect("the current vertex exists");
    batch
        .raise_vertex_tolerance(reference, to, Reason::Gap)
        .expect("the tolerance is a length");
    batch
        .materialize()
        .expect("the tolerance edit has valid structure")
        .vertex(reference)
        .expect("the vertex remains")
}

#[test]
fn successive_batches_name_a_made_and_changed_record_by_its_current_key() {
    let (mut operation, vertex) = one_vertex_operation();
    let current = raised(&mut operation, vertex, 1e-4);
    let (part, _, report) = operation
        .commit_with_report()
        .expect("the complete construction accepts");
    assert_ne!(current, vertex);
    assert!(part.vertex(current).is_ok());
    assert_eq!(report.made, point_entities(&part, current));
    assert_eq!(report.changed, vec![]);
    assert_eq!(report.removed, vec![]);
}

#[test]
fn successive_batches_name_changes_by_the_first_and_last_keys_and_keep_historical_events() {
    let (construction, vertex) = one_vertex_operation();
    let (original, _) = construction.commit().expect("the initial vertex accepts");
    let live_original = original;
    let original = live_original.snapshot().expect("complete part snapshot");
    let mut operation =
        golf_core::part::Operation::new(live_original).expect("the original is current");
    let between = raised(&mut operation, vertex, 1e-4);
    let middle = operation
        .part()
        .expect("the candidate can be queried")
        .key();
    let current = raised(&mut operation, between, 1e-3);
    let (part, changes, report) = operation
        .commit_with_report()
        .expect("the complete edit accepts");
    assert_eq!(report.made, vec![]);
    assert_eq!(report.changed, point_entities(&part, current));
    assert_eq!(report.removed, vec![]);
    assert_eq!(changes.vertex(vertex), Ok(Some(current)));
    assert_eq!(
        report.sources,
        point_entities(&part, current)
            .into_iter()
            .zip(point_entities(&original, vertex))
            .map(|(target, entity)| (
                target,
                golf_core::part::EntityIdentity {
                    part: original.key(),
                    key: entity
                }
            ))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        report
            .tolerances
            .iter()
            .map(|event| event.target)
            .collect::<Vec<_>>(),
        vec![
            golf_core::part::EntityIdentity {
                part: middle,
                key: Entity::Vertex(between)
            },
            golf_core::part::EntityIdentity {
                part: part.key(),
                key: Entity::Vertex(current)
            },
        ]
    );
    assert_eq!(
        original
            .vertex(vertex)
            .expect("the original is retained")
            .tolerance(),
        BASE_TOLERANCE
    );
}

#[test]
fn successive_batches_that_make_change_and_remove_a_record_leave_no_final_record() {
    let (mut operation, vertex) = one_vertex_operation();
    let current = raised(&mut operation, vertex, 1e-4);
    remove_point(&mut operation, current).expect("the point and its owners are removed");
    let (part, _, report) = operation
        .commit_with_report()
        .expect("the construction accepts");
    assert_eq!(part.vertices().count(), 0);
    assert_eq!(report.made, vec![]);
    assert_eq!(report.changed, vec![]);
    assert_eq!(report.removed, vec![]);
    assert_eq!(report.tolerances.len(), 1);
}

#[test]
fn successive_batches_that_change_and_remove_name_the_original_record() {
    let (construction, vertex) = one_vertex_operation();
    let (original, _) = construction.commit().expect("the initial vertex accepts");
    let live_original = original;
    let original = live_original.snapshot().expect("complete part snapshot");
    let mut operation =
        golf_core::part::Operation::new(live_original).expect("the original is current");
    let current = raised(&mut operation, vertex, 1e-4);
    remove_point(&mut operation, current).expect("the point and its owners are removed");
    let (part, changes, report) = operation
        .commit_with_report()
        .expect("the complete edit accepts");
    assert_eq!(part.vertices().count(), 0);
    assert_eq!(report.changed, vec![]);
    assert_eq!(report.removed, point_entities(&original, vertex));
    assert_eq!(changes.vertex(vertex), Ok(None));
    assert!(original.vertex(vertex).is_ok());
}

#[test]
fn reports_name_current_records_and_qualify_sources_with_their_input_keys() {
    let (part, faces) = cube();
    let live_part = part;
    let part = live_part.snapshot().expect("complete part snapshot");
    let face = faces[0];
    let shell = part.shells().next().expect("the cube has a shell").0;
    let mut operation = golf_core::part::Operation::new(live_part).expect("the part is current");
    let mut batch = operation.batch().expect("the operation is editable");
    let reference = batch.face(face).expect("the face exists");
    batch
        .raise_face_tolerance(reference, 1e-4, Reason::Gap)
        .expect("the tolerance is a length");
    batch
        .materialize()
        .expect("the tolerance edit has valid structure");
    let history = operation.report().expect("the edit history is available");
    let candidate = operation.part().expect("the candidate is queryable");
    let faces = candidate.faces().map(|(key, _)| key).collect::<Vec<_>>();
    assert!(candidate.domain_failures(&faces).is_empty());
    assert_eq!(
        operation
            .report()
            .expect("history survives reading domains"),
        history
    );
    let (next, changes, report) = operation.commit_with_report().expect("the edit accepts");
    assert_eq!(report, history);
    let new_face = changes
        .face(face)
        .expect("the map is valid")
        .expect("the face remains");
    let new_shell = changes
        .shell(shell)
        .expect("the map is valid")
        .expect("the shell remains");
    assert_ne!(new_face, face);
    assert_ne!(new_shell, shell);
    assert!(next.face(new_face).is_ok());
    assert_eq!(
        report.changed,
        vec![
            Entity::Face(new_face),
            Entity::Shell(new_shell),
            Entity::Body(next.shell_body(new_shell).expect("shell").expect("body"))
        ]
    );
    assert_eq!(
        report.sources,
        vec![
            (
                Entity::Face(new_face),
                golf_core::part::EntityIdentity {
                    part: part.key(),
                    key: Entity::Face(face)
                }
            ),
            (
                Entity::Shell(new_shell),
                golf_core::part::EntityIdentity {
                    part: part.key(),
                    key: Entity::Shell(shell)
                }
            ),
            (
                Entity::Body(next.shell_body(new_shell).expect("shell").expect("body")),
                golf_core::part::EntityIdentity {
                    part: part.key(),
                    key: Entity::Body(part.shell_body(shell).expect("shell").expect("body"))
                }
            ),
        ]
    );
    assert_eq!(
        report.tolerances[0].target,
        golf_core::part::EntityIdentity {
            part: next.key(),
            key: Entity::Face(new_face)
        }
    );
}

#[test]
fn a_part_split_in_one_operation_validates_and_its_shells_hold_current_faces() {
    let (mut part, faces) = cube();
    let split = split_top(&mut part, faces[1]);
    assert_eq!(part.validate(), vec![]);
    assert_handles_match_tables(&part);
    let shell = part.shells().next().expect("the cube has a shell").1;
    assert_eq!(shell.face_keys().count(), 7);
    assert!(shell.face_keys().any(|face| face == split.kept));
    assert!(shell.face_keys().any(|face| face == split.made));
}

#[test]
fn a_snapshot_keeps_its_bounds_when_the_part_releases_its_own() {
    let (mut part, faces) = cube();
    let key = part.key();
    assert!(!part.holds_bounds());
    let expected = part.bounds().expect("the accepted part context is valid");
    assert!(part.holds_bounds());
    let copied = part.snapshot().expect("complete part snapshot");
    assert_eq!(copied.key(), key);
    assert!(copied.holds_bounds());
    assert!(std::ptr::eq(
        part.face_record(faces[0]).expect("source face"),
        copied.face_record(faces[0]).expect("copied model face")
    ));
    part.release_bounds();
    assert!(!part.holds_bounds());
    assert!(copied.holds_bounds());
    assert_eq!(part.bounds(), Ok(expected));
    assert_eq!(copied.bounds(), Ok(expected));
    assert_eq!(part.key(), key);
    let (mut fork, _) = part.fork().expect("the accepted part forks");
    assert_ne!(fork.key().stream(), key.stream());
    assert_eq!(fork.bounds(), Ok(expected));
    fork.release_bounds();
    assert!(!fork.holds_bounds());
    assert!(copied.holds_bounds());
}

#[test]
fn a_fork_of_a_stream_being_edited_keeps_its_keys_and_edits_on_its_own() {
    let (part, faces) = cube();
    let live_part = part;
    let part = live_part.snapshot().expect("complete part snapshot");
    let vertex = part.vertices().next().expect("the cube has vertices").0;
    let point = part
        .vertex(vertex)
        .expect("the vertex exists")
        .point_local();
    let operation = golf_core::part::Operation::new(live_part).expect("the source is current");
    assert_eq!(
        part.fork().expect("fork during edit").0.origin(),
        Some(part.key())
    );
    let fork = part.fork().expect("fork while editing").0;
    assert_ne!(fork.key().stream(), part.key().stream());
    assert!(std::ptr::eq(
        part.face_record(faces[0]).expect("source face"),
        fork.face_record(faces[0]).expect("forked model face")
    ));
    let mut moved = fork;
    let (_, changes) = moved
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let reference = batch.vertex(vertex)?;
            batch.set_vertex_point(reference, point + Vector3::X)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("edit the fork");
    let moved_vertex = changes
        .vertex(vertex)
        .expect("the change map is valid")
        .expect("the vertex is kept");
    assert_eq!(
        moved
            .vertex(moved_vertex)
            .expect("the moved vertex exists")
            .point_local(),
        point + Vector3::X
    );
    assert_eq!(
        part.vertex(vertex)
            .expect("the source keeps it")
            .point_local(),
        point
    );
    drop(operation);
}

#[test]
fn a_fork_of_an_aborted_candidate_is_refused() {
    let (part, _) = cube();
    let vertex = part.vertices().next().expect("the cube has vertices").0;
    let point = part
        .vertex(vertex)
        .expect("the vertex exists")
        .point_local();
    let mut operation = golf_core::part::Operation::new(part).expect("the source is current");
    let mut batch = operation.batch().expect("the operation is open");
    let reference = batch.vertex(vertex).expect("the vertex binds");
    batch
        .set_vertex_point(reference, point + Vector3::X)
        .expect("the point is finite");
    batch.materialize().expect("the move materializes");
    let snapshot = operation
        .snapshot()
        .expect("the candidate snapshot is available");
    drop(operation);
    assert!(matches!(
        snapshot.fork(),
        Err(golf_core::part::OperationError::Context(
            golf_core::geometry::ContextError::Aborted
        ))
    ));
}

#[test]
fn a_snapshot_keeps_its_bounds_after_a_move() {
    let (old, _) = cube();
    let live_old = old;
    let old = live_old.snapshot().expect("complete part snapshot");
    let old_bounds = old
        .bounds()
        .expect("the accepted context is valid")
        .expect("the cube is bounded");
    let mut new = live_old;
    new.edit(|op| op.move_by(&golf_spaces::Isometry3::translation(2., 3., 4.)))
        .expect("the movement is rigid");
    assert!(!new.holds_bounds());
    let new_bounds = new
        .bounds()
        .expect("the new context is valid")
        .expect("the moved cube is bounded");
    assert_eq!(new_bounds.min, old_bounds.min + Vector3::new(2., 3., 4.));
    assert_eq!(new_bounds.max, old_bounds.max + Vector3::new(2., 3., 4.));
    assert!(old.holds_bounds());
    assert!(new.holds_bounds());
    assert_eq!(old.bounds(), Ok(Some(old_bounds)));
    assert!(old.holds_bounds());
    let copied = old.snapshot().expect("complete part snapshot");
    assert_eq!(copied.key(), old.key());
    assert!(copied.holds_bounds());
    assert_eq!(copied.bounds(), Ok(Some(old_bounds)));
    assert!(copied.holds_bounds());
    assert_eq!(new.bounds(), Ok(Some(new_bounds)));
    assert!(new.holds_bounds());
    let operation = golf_core::part::Operation::new(new).expect("the moved part remains editable");
    drop(operation);
    assert!(copied.holds_bounds());
}

#[test]
fn a_snapshot_and_fork_keep_their_edge_bounds_after_an_aborted_edit() {
    let (source, _) = cube();
    let live_source = source;
    let source = live_source.snapshot().expect("complete part snapshot");
    let edge = source.edges().next().expect("a cube has edges").0;
    let cached = source.edge(edge).expect("the source edge binds");
    let expected = cached.bounds_local().expect("the source context is valid");
    let copied = source.snapshot().expect("complete part snapshot");
    let forked = source.fork().expect("start the edit").0;
    for part in [&copied, &forked] {
        let cached = part.edge(edge).expect("the copied edge binds");
        assert_eq!(cached.holds_bounds(), Ok(true));
        assert_eq!(cached.bounds_local(), Ok(expected));
    }
    let operation = golf_core::part::Operation::new(live_source).expect("the source is current");
    drop(operation);
    assert_eq!(cached.holds_bounds(), Ok(true));
    for part in [&copied, &forked] {
        assert_eq!(
            part.edge(edge)
                .expect("the copied edge binds")
                .holds_bounds(),
            Ok(true)
        );
    }
    assert_eq!(copied.key(), source.key());
    assert_ne!(forked.key().stream(), source.key().stream());
}

#[test]
fn shell_trees_transfer_only_unchanged_ordered_boxes_and_copies_release_independently() {
    let (source, faces) = cube();
    let shell_key = source.shells().next().expect("the cube has one shell").0;
    let cold = source
        .snapshot()
        .expect("complete part snapshot")
        .with_empty_cache_for_test();
    let expected = common::shell_bounds(cold.shell_record(shell_key).expect("shell record"))
        .expect("cube bounds_local");
    assert_eq!(
        cold.shell(shell_key).expect("shell").bounds_local(),
        Ok(expected)
    );
    assert!(cold.domain_failures(&faces).is_empty());
    let mut coloured = source;
    let source = coloured.snapshot().expect("complete part snapshot");
    let retained = source.shell(shell_key).expect("the shell binds");

    assert_eq!(retained.holds_face_tree(), Ok(false));
    let tree = retained
        .face_tree_local()
        .expect("the shell context is valid");
    let copied = source.snapshot().expect("complete part snapshot");
    let forked = source.fork().expect("start the edit").0;

    let (_, changes) = coloured
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(faces[0])?;
            batch.set_face_colour(
                face,
                Some(golf_core::geometry::Colour {
                    red: 1.,
                    green: 0.,
                    blue: 0.,
                    alpha: Some(1.),
                }),
            )?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("a colour change preserves geometry");
    let coloured_key = changes
        .shell(shell_key)
        .expect("the map is valid")
        .expect("the shell remains");
    let coloured_shell = coloured
        .shell(coloured_key)
        .expect("the current shell binds");
    assert_eq!(coloured_shell.holds_face_tree(), Ok(true));
    assert!(Arc::ptr_eq(
        &tree,
        &coloured_shell
            .face_tree_local()
            .expect("the current context is valid")
    ));
    assert_eq!(retained.holds_face_tree(), Ok(true));
    let old_tree = retained
        .face_tree_local()
        .expect("old snapshots remain queryable");
    assert!(Arc::ptr_eq(&tree, &old_tree));
    let mut reordered = coloured;
    let coloured = reordered.snapshot().expect("complete part snapshot");
    let (_, changes) = reordered
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let shell = batch.shell(coloured_key)?;
            let faces = coloured
                .shell(coloured_key)?
                .face_keys()
                .rev()
                .map(|key| batch.face(key))
                .collect::<Result<Vec<_>, _>>()?;
            batch.set_shell_faces(shell, faces)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("shell face order can change");
    let reordered_key = changes
        .shell(coloured_key)
        .expect("valid map")
        .expect("shell remains");
    let reordered_shell = reordered
        .shell(reordered_key)
        .expect("the reordered shell binds");
    assert_eq!(reordered_shell.holds_face_tree(), Ok(false));
    let reordered_tree = reordered_shell
        .face_tree_local()
        .expect("the new tree computes");
    assert!(!Arc::ptr_eq(&tree, &reordered_tree));
    for part in [&copied, &forked] {
        let shell = part.shell(shell_key).expect("the copied shell binds");
        assert!(Arc::ptr_eq(
            &tree,
            &shell
                .face_tree_local()
                .expect("the copied context is valid")
        ));
    }
    let mut moved = forked;
    let (_, moved_changes) = moved
        .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(3., 0., 0.)))
        .expect("the independent fork can move");
    let moved_key = moved_changes
        .shell(shell_key)
        .expect("valid movement map")
        .expect("shell remains");
    let moved_shell = moved.shell(moved_key).expect("the moved shell binds");
    assert!(Arc::ptr_eq(
        &tree,
        &moved_shell.face_tree_local().expect("same local tree")
    ));
    let moved_walls = moved_shell
        .walls_local(BASE_TOLERANCE)
        .expect("the moved context is valid");
    assert_eq!(
        moved_walls.encloses(&Point3::new(3.5, 0.5, 0.5)),
        Some(false)
    );
    assert_eq!(
        moved_walls.encloses(&Point3::new(0.5, 0.5, 0.5)),
        Some(true)
    );
    reordered.release_shell_trees();
    let reordered = Arc::new(reordered);
    let reordered_shell = reordered.shell(reordered_key).expect("reordered shell");
    assert_eq!(reordered_shell.holds_face_tree(), Ok(false));
    assert_eq!(reordered_tree.len(), 6);
    let fresh_tree = common::shell_face_tree(&reordered_shell);
    (0..6).for_each(|index| {
        assert_eq!(reordered_tree.aabb(index), fresh_tree.aabb(index));
    });
    assert!(
        copied
            .shell(shell_key)
            .expect("the copied shell binds")
            .holds_face_tree()
            .expect("valid context")
    );
    let weak = Arc::downgrade(&reordered);
    let walls = reordered_shell
        .walls_local(BASE_TOLERANCE)
        .expect("the shell borrows the active cache");
    assert_eq!(walls.encloses(&Point3::new(0.5, 0.5, 0.5)), Some(true));
    let fresh = common::shell_walls(&reordered_shell, BASE_TOLERANCE);
    for point in [Point3::new(0.5, 0.5, 0.5), Point3::new(2., 2., 2.)] {
        assert_eq!(walls.encloses(&point), fresh.encloses(&point));
    }
    drop(reordered);
    assert!(weak.upgrade().is_none());
    assert_eq!(reordered_tree.len(), 6);
}

#[test]
fn checked_face_queries_share_completed_values_and_payloads_outlive_the_part() {
    let (part, faces) = cube();
    let key = faces[0];
    let part = Arc::new(part);
    let query = part.face(key).expect("the cube face binds");
    let fresh = query.uncached();
    let domain = query.domain().expect("the cube has a domain");
    let bound = query.bound_domain().expect("the domain binds its boundary");
    let leaves = query.leaves().expect("the cube face has leaves");
    assert_eq!(query.bounds_local(), fresh.bounds_local());
    assert_eq!(query.tight_bounds_local(), fresh.tight_bounds_local());
    assert_eq!(query.measure_local(), fresh.measure_local());
    assert_eq!(
        query.try_point_inside_local(),
        fresh.try_point_inside_local()
    );
    assert_eq!(query.parameter_box(), fresh.parameter_box());
    assert_eq!(
        query
            .edges()
            .expect("the query collects its edges")
            .as_slice(),
        query.record().edges_uncached()
    );
    assert_eq!(
        query.extent_along_local(Point3::Z),
        fresh.extent_along_local(Point3::Z)
    );
    assert_eq!(
        query.surface_uv_local(Point3::new(0.25, 0.25, 2.)),
        fresh.surface_uv_local(Point3::new(0.25, 0.25, 2.))
    );
    assert_eq!(
        query.nearest_local(Point3::new(3., 3., 3.)),
        fresh.nearest_local(Point3::new(3., 3., 3.))
    );
    assert_eq!(
        query.foot_local(Point3::new(3., 3., 3.)),
        fresh.foot_local(Point3::new(3., 3., 3.))
    );
    assert_eq!(query.plane_frame_local(), fresh.plane_frame_local());
    assert_eq!(query.axis_local(), fresh.axis_local());
    assert_eq!(query.angular_range(), fresh.angular_range());
    assert_eq!(query.radial_range(), fresh.radial_range());
    assert_eq!(query.curvature(), fresh.curvature());
    assert_eq!(
        query.normal_extent_along_local(Point3::Z),
        fresh.normal_extent_along_local(Point3::Z)
    );
    std::thread::scope(|scope| {
        let domain = &domain;
        let leaves = &leaves;
        (0..4).for_each(|_| {
            let part = &part;
            scope.spawn(move || {
                let query = part.face(key).expect("the shared owner binds");
                assert!(Arc::ptr_eq(
                    &query.domain().expect("the completed domain remains"),
                    domain
                ));
                assert!(Arc::ptr_eq(
                    &query.leaves().expect("the completed leaves remain"),
                    leaves
                ));
            });
        });
    });
    let weak = Arc::downgrade(&part);
    let another = part.face(key).expect("the retained context remains valid");
    assert!(Arc::ptr_eq(
        &another.domain().expect("the domain remains owned"),
        &domain
    ));
    assert!(Arc::ptr_eq(
        &another
            .bound_domain()
            .expect("bindings remain owned")
            .bindings,
        &bound.bindings
    ));
    assert_eq!(another.bounds_local(), fresh.bounds_local());
    drop(part);
    assert!(weak.upgrade().is_none());
    assert!(Arc::ptr_eq(&domain, &bound.domain));
    assert_eq!(bound.bindings.edges.len(), 4);
}

#[test]
fn aborting_an_operation_revokes_retained_face_queries_with_completed_values() {
    let (part, faces) = cube();
    let mut operation = golf_core::part::Operation::new(part).expect("edit the cube");
    let mut batch = operation.batch().expect("the operation is healthy");
    let face = batch.face(faces[0]).expect("the cube face exists");
    batch
        .set_face_colour(
            face,
            Some(golf_core::geometry::Colour {
                red: 1.,
                green: 0.,
                blue: 0.,
                alpha: Some(1.),
            }),
        )
        .expect("the colour is valid");
    let materialized = batch.materialize().expect("the colour edit materializes");
    let face = materialized.face(face).expect("the face resolves");
    let snapshot = operation
        .snapshot()
        .expect("the candidate snapshot is available");
    let retained = snapshot.face(face).expect("the candidate face binds");
    let query = &retained;
    let domain = query.domain().expect("the candidate has a domain");
    let geometry = query
        .ray_geometry_local()
        .expect("the candidate is parametric");
    let bounds = query.bounds_local().expect("the candidate has bounds");
    let measure = query
        .measure_local()
        .expect("the candidate can be measured");
    drop(operation);
    let aborted = golf_core::geometry::DomainError::Access(
        golf_core::geometry::AccessError::Context(golf_core::geometry::ContextError::Aborted),
    );
    assert_eq!(query.domain().err(), Some(aborted.clone()));
    assert_eq!(query.bounds_local(), Err(aborted.clone()));
    assert_eq!(query.measure_local(), Err(aborted.clone()));
    assert_eq!(
        query.axis_local(),
        Err(golf_core::geometry::FaceError::Domain(aborted.clone()))
    );
    assert_eq!(
        query.foot_local(Point3::ZERO),
        Err(golf_core::geometry::FaceError::Domain(aborted))
    );
    assert_eq!(
        snapshot.face(face).err(),
        Some(golf_core::geometry::AccessError::Context(
            golf_core::geometry::ContextError::Aborted
        ))
    );
    assert_eq!(geometry.bounds(), bounds);
    assert_eq!(retained.uncached().measure_local(), Ok(measure));
    assert!(domain.parametric().is_some());
}

#[test]
fn a_held_edge_keeps_its_relations_after_the_edit_is_aborted() {
    let (part, _) = cube();
    let mut operation = golf_core::part::Operation::new(part).expect("edit the cube");
    let snapshot = operation
        .snapshot()
        .expect("the candidate snapshot is available");
    let (key, record) = snapshot.edges().next().expect("the cube has edges");
    let (from, to) = record.range;
    let middle = Umm((from.0 + to.0) / 2.);
    let held = snapshot.edge(key).expect("the candidate edge binds");
    let relations = |edge: &golf_core::geometry::EdgeQuery| {
        (
            edge.dihedral(middle),
            edge.convex_between_planes(),
            edge.bend_across(),
        )
    };
    let before = relations(&held);
    /// How far the angle between two unit cube faces, found from their normals, may be from its
    /// closed form by rounding.
    const ANGLE_ROUNDING: f64 = 4. * f64::EPSILON;
    let angle = before.0.clone().expect("the cube's faces have normals");
    assert!(
        (angle - 3. * core::f64::consts::FRAC_PI_2).abs() <= ANGLE_ROUNDING,
        "{angle}"
    );
    assert_eq!(before.1, Ok(true));
    assert_eq!(before.2, Ok((0., 0.)));
    drop(operation);
    assert_eq!(relations(&held), before);
    assert_eq!(
        held.vertex_positions().err(),
        Some(golf_core::geometry::AccessError::Context(
            golf_core::geometry::ContextError::Aborted
        ))
    );
}

#[test]
fn checked_face_values_follow_metadata_and_rigid_moves_with_current_boundary_bindings() {
    let (source, faces) = cube();
    let key = faces[0];
    let query = source.face(key).expect("the source face binds");
    let domain = query.domain().expect("the source domain computes");
    let leaves = query.leaves().expect("the source leaves compute");
    let bounds = query.bounds_local().expect("the source bounds compute");
    let mut coloured = source;
    let (_, changes) = coloured
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(key)?;
            batch.set_face_colour(
                face,
                Some(golf_core::geometry::Colour {
                    red: 1.,
                    green: 0.,
                    blue: 0.,
                    alpha: Some(1.),
                }),
            )?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the metadata edit accepts");
    let key = changes
        .face(key)
        .expect("the map is valid")
        .expect("the face survives");
    assert_eq!(key, faces[0]);
    let copy = coloured.snapshot().expect("complete part snapshot");
    assert!(Arc::ptr_eq(
        &copy
            .face(key)
            .expect("copied face")
            .domain()
            .expect("copied domain"),
        &domain
    ));
    let query = coloured.face(key).expect("the coloured face binds");
    assert!(Arc::ptr_eq(
        &query.domain().expect("the domain is reused"),
        &domain
    ));
    assert_eq!(query.bounds_local(), Ok(bounds));
    let mut moved = coloured;
    let (_, changes) = moved
        .edit(|op| op.move_by(&golf_spaces::Isometry3::translation(2., 3., 4.)))
        .expect("the rigid move accepts");
    let key = changes
        .face(key)
        .expect("the map is valid")
        .expect("the face survives");
    let query = moved.face(key).expect("the moved face binds");
    assert!(Arc::ptr_eq(
        &query.domain().expect("the domain is reused"),
        &domain
    ));
    assert!(Arc::ptr_eq(
        &query.leaves().expect("the leaves are reused"),
        &leaves
    ));
    let surface = query.record().surface_local();
    let parameters = &domain.parametric().expect("the cube is parametric").domain;
    let fresh_bounds =
        golf_core::geometry::face_bounds(surface.geometry.as_ref(), surface.isometry, parameters);
    let fresh_measure = golf_core::geometry::measure(
        surface.geometry.as_ref(),
        &surface.isometry,
        query.record().same_sense(),
        parameters,
        golf_core::geometry::MEASURE_AGREEMENT,
    );
    assert_eq!(query.bounds_local(), Ok(fresh_bounds));
    // The bare domain provides the integrals. The face query also carries its edges' trim gaps.
    let held = query.measure_local().expect("the moved face measures");
    assert_eq!(held.area, fresh_measure.area);
    assert_eq!(held.area_moment, fresh_measure.area_moment);
    assert_eq!(held.volume, fresh_measure.volume);
    assert_eq!(held.moment, fresh_measure.moment);
    assert_eq!(held.volume_error, fresh_measure.volume_error);
    assert_eq!(held.area_error, fresh_measure.area_error);
    assert_eq!(held.agreement, fresh_measure.agreement);
    assert_eq!(held.converged, fresh_measure.converged);
    assert_eq!(query.bounds_local(), Ok(bounds));
    assert_ne!(query.bounds().map(|b| b.raw()), Ok(bounds));
    let bound = query
        .bound_domain()
        .expect("the retained domain binds current records");
    bound.bindings.edges.values().for_each(|handle| {
        assert!(std::ptr::eq(
            &**handle,
            moved
                .edge_record(handle.key)
                .expect("the bound edge exists")
        ));
    });
    bound.bindings.vertices.values().for_each(|handle| {
        assert!(std::ptr::eq(
            &**handle,
            moved.vertex(handle.key).expect("the bound vertex exists")
        ));
    });
    let mut changed = moved;
    let (_, changes) = changed
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(key)?;
            batch.raise_face_tolerance(face, 1e-4, Reason::Gap)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the changed tolerance accepts");
    let key = changes
        .face(key)
        .expect("the map is valid")
        .expect("the face survives");
    let changed_domain = changed
        .face(key)
        .expect("the changed face binds")
        .domain()
        .expect("the changed domain computes");
    assert!(!Arc::ptr_eq(&changed_domain, &domain));
}

#[test]
fn placed_shell_walls_use_the_placed_faces() {
    let (part, _) = cube();
    let key = part.shells().next().expect("cube shell").0;
    let shell = part.shell(key).expect("the cube has the shell");
    assert!(!shell.holds_face_tree().expect("the shell's tree cell"));
    for _ in 0..2 {
        assert_eq!(shell.crossed_off_local(BASE_TOLERANCE), Ok(Some(vec![])));
        assert!(shell.holds_face_tree().expect("the shell's tree cell"));
    }
    let placed_part =
        golf_core::part::PlacedPart::new(&part, golf_spaces::Isometry3::translation(5., 0., 0.))
            .expect("placed cube");
    let placed = placed_part.view();
    assert_eq!(placed.key(), None);
    let face = part.faces().next().expect("cube face").0;
    assert_eq!(
        placed
            .face(face)
            .expect("the placed view has the face")
            .identity(),
        Err(AccessError::Detached)
    );
    let identity = part
        .face(face)
        .expect("the cube has the face")
        .identity()
        .expect("the cube's identity is valid");
    assert_eq!(
        golf_core::geometry::FaceQuery::bind(identity, placed).err(),
        Some(AccessError::Detached)
    );
    assert_eq!(
        placed.face(FaceKey::null()).err(),
        Some(AccessError::Missing {
            part: part.key(),
            entity: Entity::Face(FaceKey::null()),
        })
    );
    let edge = part.edges().next().expect("cube edge").0;
    assert_eq!(
        placed
            .edge(edge)
            .expect("the placed view has the edge")
            .body_placement(),
        Ok(golf_core::geometry::BodyPlacement::identity())
    );
    let point = Point3::new(5.5, 0.5, 0.5);
    let expected = placed
        .shell(key)
        .expect("the placed view has the shell")
        .walls_local(BASE_TOLERANCE)
        .expect("the placed part supplies walls")
        .encloses(&point);
    assert_eq!(expected, Some(true));
    let view = placed.shell(key).expect("canonical shell view");
    assert_eq!(view.prepared_faces_local().expect("placed faces").len(), 6);
    let bounds = view.bounds_local().expect("placed bounds").expect("cube");
    assert_eq!(bounds.min.x, 5.);
    assert_eq!(bounds.max.x, 6.);
    assert!(Arc::ptr_eq(
        &view.face_tree_local().expect("tree"),
        &placed
            .shell(key)
            .expect("the placed view has the shell")
            .face_tree_local()
            .expect("same tree")
    ));
    assert_eq!(
        view.parametric_walls_local(BASE_TOLERANCE)
            .expect("parametric walls")
            .encloses(&point),
        Some(true)
    );
    assert_eq!(
        view.walls_local(BASE_TOLERANCE)
            .map(|walls| walls.encloses(&point)),
        Ok(expected)
    );
}

#[test]
fn an_edit_callback_cannot_publish_its_working_part() -> Result<(), golf_core::part::OperationError>
{
    use golf_core::geometry::ContextError;
    use golf_core::part::Operation;
    use golf_core::part::OperationError;

    for method in 0..3 {
        let mut receiver = Part::new()?;
        let base = receiver.key();
        let mut candidate = None;
        let result = receiver.edit(|operation| {
            let mut batch = operation.batch()?;
            let vertex = batch.add_vertex(Point3::ZERO, BASE_TOLERANCE)?;
            common::own(&mut batch, golf_core::part::ShellInput::Point(vertex));
            batch.materialize()?;
            candidate = Some(operation.snapshot()?);
            operation.step(|_| Ok::<_, OperationError>(()))?;
            let taken = std::mem::replace(operation, Operation::construction()?);
            let error = match method {
                0 => taken.commit().err(),
                1 => taken.commit_report().err(),
                _ => taken.commit_with_report().err(),
            };
            assert_eq!(error, Some(ContextError::Failed.into()));
            Ok::<_, OperationError>(())
        });
        assert_eq!(result.err(), Some(ContextError::Failed.into()));
        let kept = candidate.expect("kept candidate");
        assert_eq!(
            kept.check_committed_source(),
            Err(ContextError::Aborted.into())
        );
        assert_eq!(receiver.key(), base);
        assert_eq!(receiver.vertices().count(), 0);
        receiver.edit(|_| Ok::<_, OperationError>(()))?;
    }
    Ok(())
}

#[test]
fn swapping_nested_edits_revokes_both_candidates() -> Result<(), golf_core::part::OperationError> {
    use golf_core::geometry::ContextError;
    use golf_core::part::OperationError;

    let mut left = Part::new()?;
    let mut right = Part::new()?;
    let keys = [left.key(), right.key()];
    let mut kept = Vec::new();
    let outer = left.edit(|a| {
        kept.push(a.snapshot()?);
        let inner = right.edit(|b| {
            kept.push(b.snapshot()?);
            std::mem::swap(a, b);
            Ok::<_, OperationError>(())
        });
        assert_eq!(inner.err(), Some(ContextError::Failed.into()));
        Ok::<_, OperationError>(())
    });
    assert_eq!(outer.err(), Some(ContextError::Failed.into()));
    assert_eq!([left.key(), right.key()], keys);
    for snapshot in kept {
        assert_eq!(
            snapshot.check_committed_source(),
            Err(ContextError::Aborted.into())
        );
    }
    Ok(())
}

#[test]
fn snapshots_maps_and_sources_share_the_outcome_of_all_batches()
-> Result<(), golf_core::part::OperationError> {
    use golf_core::geometry::ContextError;
    use golf_core::part::Operation;
    use golf_core::part::OperationError;

    #[derive(Clone, Copy)]
    enum Finish {
        Commit,
        Drop,
        IgnoreError,
        LeaveBatchOpen,
    }
    for finish in [
        Finish::Commit,
        Finish::Drop,
        Finish::IgnoreError,
        Finish::LeaveBatchOpen,
    ] {
        let mut part = Part::new()?;
        let (existing, _) = part.edit(|op| {
            let mut batch = op.batch()?;
            let point = batch.add_vertex(Point3::ZERO, BASE_TOLERANCE)?;
            common::own(&mut batch, golf_core::part::ShellInput::Point(point));
            batch.materialize()?.vertex(point)
        })?;
        let mut op = Operation::new(part)?;
        let initial_map = op.report()?.revisions;
        let mut kept = Vec::new();
        for point in [Point3::X, Point3::Y] {
            let mut batch = op.batch()?;
            let vertex = batch.add_vertex(point, BASE_TOLERANCE)?;
            common::own(&mut batch, golf_core::part::ShellInput::Point(vertex));
            let result = batch.materialize()?;
            let key = result.vertex(vertex)?;
            let snapshot = op.snapshot()?;
            let source = snapshot.source(Entity::Vertex(key))?;
            kept.push((snapshot, result, source));
        }
        let accepted = matches!(finish, Finish::Commit);
        match finish {
            Finish::Commit => {
                op.commit()?;
            }
            Finish::Drop => drop(op),
            Finish::IgnoreError => {
                let _ = op.step(|_| Err::<(), _>(OperationError::InvalidPoint));
                assert_eq!(op.commit().err(), Some(ContextError::Failed.into()));
            }
            Finish::LeaveBatchOpen => {
                std::mem::forget(op.batch()?);
                assert_eq!(op.commit().err(), Some(OperationError::BatchOpen));
            }
        }
        let expected = if accepted {
            Ok(Some(existing))
        } else {
            Err(ContextError::Aborted.into())
        };
        assert_eq!(initial_map.vertex(existing), expected);
        let reader = Operation::construction()?;
        for (snapshot, result, source) in kept {
            if accepted {
                snapshot.check_committed_source()?;
                assert_eq!(result.changes().vertex(existing)?, Some(existing));
                assert_eq!(reader.source_origins(&source)?, vec![source.identity()]);
            } else {
                let aborted = OperationError::from(ContextError::Aborted);
                assert_eq!(snapshot.check_committed_source(), Err(aborted.clone()));
                assert_eq!(result.changes().vertex(existing), Err(aborted.clone()));
                assert_eq!(reader.source_origins(&source), Err(aborted));
            }
        }
    }
    Ok(())
}

#[test]
fn retries_advance_past_both_batches_of_a_failed_edit()
-> Result<(), golf_core::part::OperationError> {
    use golf_core::part::OperationError;
    let mut part = Part::new()?;
    for unwind in [false, true] {
        let base = part.key();
        let mut versions = Vec::new();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            part.edit(|op| {
                for point in [Point3::X, Point3::Y] {
                    let mut batch = op.batch()?;
                    batch.add_vertex(point, BASE_TOLERANCE)?;
                    versions.push(batch.materialize()?.changes().target().version());
                }
                if unwind {
                    panic!("unwind after two batches");
                }
                Err::<(), _>(OperationError::InvalidPoint)
            })
        }));
        if unwind {
            assert!(outcome.is_err());
        } else {
            assert_eq!(
                outcome.expect("returned from the edit").err(),
                Some(OperationError::InvalidPoint)
            );
        }
        assert_eq!(part.key(), base);
        assert_eq!(versions, [base.version() + 1, base.version() + 2]);
        part.edit(|op| {
            let mut batch = op.batch()?;
            let vertex = batch.add_vertex(Point3::Z, BASE_TOLERANCE)?;
            common::own(&mut batch, golf_core::part::ShellInput::Point(vertex));
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })?;
        assert_eq!(part.key().version(), versions[1] + 1);
    }
    Ok(())
}

#[test]
fn a_callback_that_unwinds_after_replacement_revokes_the_escaped_operation()
-> Result<(), golf_core::part::OperationError> {
    use golf_core::geometry::ContextError;
    use golf_core::part::Operation;
    use golf_core::part::OperationError;

    let mut receiver = Part::new()?;
    let original = receiver.key();
    let mut escaped = None;
    let mut kept = None;
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        receiver.edit(|op| -> Result<(), OperationError> {
            kept = Some(op.snapshot()?);
            escaped = Some(std::mem::replace(op, Operation::construction()?));
            panic!("unwind with a replacement in the callback");
        })
    }));
    assert!(outcome.is_err());
    assert_eq!(
        escaped.expect("operation moved out").commit().err(),
        Some(ContextError::Failed.into())
    );
    assert_eq!(
        kept.expect("pending snapshot").check_committed_source(),
        Err(ContextError::Aborted.into())
    );
    assert_eq!(receiver.key(), original);
    receiver.edit(|_| Ok::<_, OperationError>(()))?;
    Ok(())
}
