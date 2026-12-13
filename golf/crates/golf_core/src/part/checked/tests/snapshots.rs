/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

#[test]
fn snapshots_refuse_all_edit_entry_points() {
    let Triangle { part, .. } = triangle();
    let mut frozen = part.snapshot().expect("complete part snapshot");
    assert!(frozen.frozen());
    assert_eq!(frozen.key(), part.key());
    assert_eq!(frozen.origin(), part.origin());
    let no_edit = |_: &mut Operation| -> Result<(), OperationError> { panic!("snapshot admitted") };
    assert_eq!(frozen.edit(no_edit).err(), Some(OperationError::Frozen));
    assert_eq!(
        frozen.edit_with_report(no_edit).err(),
        Some(OperationError::Frozen)
    );
    assert_eq!(Operation::new(frozen).err(), Some(OperationError::Frozen));
}

#[test]
fn forked_candidates_depend_on_the_parent_operation() {
    for materialize in [false, true] {
        for accept in [false, true] {
            let Triangle { part, vertex, .. } = triangle();
            let mut parent = Operation::new(part).expect("edit source");
            if materialize {
                let mut batch = parent.batch().expect("begin batch");
                batch.set_colour(None).expect("metadata command");
                batch.materialize().expect("issue candidate key");
            }
            let pending = parent.snapshot().expect("operation snapshot");
            let (mut fork, map) = pending.fork().expect("fork the candidate");
            assert_eq!(fork.origin(), Some(pending.key()));
            assert_eq!(map.source(), pending.key());
            assert_eq!(map.target(), fork.key());
            assert_ne!(fork.key().stream(), pending.key().stream());
            let mut child = fork.fork().expect("another fork").0;
            for copy in [&mut fork, &mut child] {
                assert_eq!(
                    copy.check_committed_source(),
                    Err(OperationError::UnacceptedSource)
                );
                let mut foreign = Operation::construction().expect("foreign stream");
                let mut batch = foreign.batch().expect("foreign batch");
                let target = batch.add_vertex(Point3::ZERO, TOLERANCE).expect("vertex");
                let source = copy.source(Entity::Vertex(vertex)).expect("pending source");
                assert_eq!(
                    batch.add_source(BatchEntity::Vertex(target), source),
                    Err(OperationError::UnacceptedSource)
                );
                let edit = copy.start_edit().expect("private working edit");
                assert!(edit.commit().is_err());
            }
            let mut edited = child.start_edit().expect("edit pending fork");
            let mut batch = edited.batch().expect("batch");
            batch.set_colour(None).expect("metadata");
            batch.materialize().expect("candidate on dependent stream");
            let dependent = edited.snapshot().expect("candidate snapshot");
            if accept {
                parent.commit().expect("accept the source");
                assert_eq!(fork.check_committed_source(), Ok(()));
                assert_eq!(child.check_committed_source(), Ok(()));
                edited.commit().expect("dependent edit can now commit");
                assert_eq!(dependent.check_committed_source(), Ok(()));
            } else {
                drop(parent);
                for copy in [&fork, &child, &dependent] {
                    assert_eq!(
                        copy.check_committed_source(),
                        Err(ContextError::Aborted.into())
                    );
                    assert_eq!(copy.bounds(), Err(ContextError::Aborted.into()));
                }
                assert_eq!(edited.commit().err(), Some(ContextError::Aborted.into()));
                assert!(map.vertex(vertex).is_err());
            }
        }
    }
}

fn bound_to_records(part: &Part, face: FaceKey) -> crate::geometry::BoundDomain {
    let bound = part
        .face(face)
        .expect("face")
        .bound_domain()
        .expect("domain");
    assert!(!bound.bindings.edges.is_empty());
    assert!(!bound.bindings.vertices.is_empty());
    for handle in bound.bindings.edges.values() {
        assert!(std::ptr::eq(
            part.edge_record(handle.key).expect("canonical edge"),
            handle.pointer.as_ref()
        ));
    }
    for handle in bound.bindings.vertices.values() {
        assert!(std::ptr::eq(
            part.vertex(handle.key).expect("canonical vertex"),
            handle.pointer.as_ref()
        ));
    }
    bound
}

#[test]
fn forks_share_domains_with_their_source_and_keep_them_through_moves() {
    for empty_cache in [false, true] {
        let Triangle { part, face, .. } = triangle();
        let mut source = match empty_cache {
            true => part.with_empty_cache_for_test(),
            false => part,
        };
        let (mut fork, _) = source.fork().expect("independent stream");

        let first = bound_to_records(&fork, face);
        let second = bound_to_records(&source, face);
        assert!(Arc::ptr_eq(&first.domain, &second.domain));
        let other = triangle();
        assert_eq!(other.face, face);
        assert!(!Arc::ptr_eq(
            &first.domain,
            &bound_to_records(&other.part, face).domain
        ));
        for (part, delta) in [(&mut source, 1.), (&mut fork, 2.)] {
            let (_, changes) = part
                .edit(|op| op.move_by(&crate::geometry::Isometry::<3>::translation(delta, 0., 0.)))
                .expect("independent move");
            let key = changes.face(face).expect("valid map").expect("moved face");
            let moved = bound_to_records(part, key);
            assert!(Arc::ptr_eq(&moved.domain, &first.domain));
            assert_eq!(
                part.vertex_query(part.vertices().next().expect("vertex").0)
                    .expect("vertex view")
                    .point()
                    .expect("owned vertex")
                    .raw(),
                Point3::X * delta
            );
        }
    }
}

#[test]
fn a_metadata_edit_leaves_both_caches_unprepared() {
    let mut part = triangle().part.with_empty_cache_for_test();
    let snapshot = part.snapshot().expect("complete part snapshot");
    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.set_colour(None)?;
        batch.materialize()?;
        Ok::<_, OperationError>(())
    })
    .expect("install on the working part");
    assert!(snapshot.cache.get().is_none());
    assert!(part.cache.get().is_none());
}

#[test]
fn an_install_copies_only_completed_cells_while_a_snapshot_computes_tight_bounds() {
    use std::sync::mpsc::sync_channel;
    use std::time::Duration;

    let Triangle { part, face, .. } = triangle();
    let mut part = part.with_empty_cache_for_test();
    let snapshot = part.snapshot().expect("complete part snapshot");
    let expected = snapshot
        .face_record(face)
        .expect("triangle")
        .uncached()
        .tight_bounds_local()
        .expect("fresh bounds");
    let (started, waiting) = sync_channel(0);
    let (resume, proceed) = sync_channel(0);
    std::thread::scope(|scope| {
        let reader = scope.spawn(move || {
            let entry = snapshot
                .cache()
                .face_values(snapshot.context(), face)
                .expect("face cache");
            let held = *entry.tight_bounds.get_or_init(|| {
                started.send(()).expect("writer waiting");
                proceed
                    .recv_timeout(Duration::from_secs(10))
                    .expect("install can finish during computation");
                expected
            });
            (held, bound_to_records(&snapshot, face))
        });
        waiting.recv().expect("reader started");
        let ((), changes) = part
            .edit(|op| {
                let mut batch = op.batch()?;
                let reference = batch.face(face)?;
                batch.set_face_tolerance(reference, TOLERANCE, true)?;
                batch.materialize()?;
                Ok::<_, OperationError>(())
            })
            .expect("mark the face during computation");
        let next = changes.face(face).expect("valid map").expect("kept face");
        assert_ne!(next, face);
        let values = part
            .cache()
            .face_values(part.context(), next)
            .expect("replacement cache");
        assert_eq!(values.tight_bounds.get(), None);
        let new = bound_to_records(&part, next);
        resume.send(()).expect("reader waiting");
        let (held, old) = reader.join().expect("reader finishes");
        assert_eq!(held, expected);
        assert!(Arc::ptr_eq(&old.domain, &new.domain));
        assert_eq!(
            part.face(next)
                .expect("replacement face")
                .tight_bounds_local(),
            Ok(expected)
        );
    });
}

#[test]
fn snapshot_tight_bounds_follow_its_rotation_during_body_moves() {
    let Triangle { mut part, face, .. } = triangle();
    let body = part.bodies().next().expect("triangle body").0;
    // A rotation, so that the face's tight bounds are kept for the body's pose.
    let turn = golf_spaces::Isometry3::from_parts(
        Point3::new(2., -1., 3.),
        golf_spaces::Rotation3::from_rotation_z(0.4),
    );
    let (_, revisions) = part
        .edit(|op| op.move_owner_by(Owner::Body(body), &turn))
        .expect("rotate triangle");
    let body = revisions
        .body(body)
        .expect("valid revisions")
        .expect("moved triangle");
    part.cache();
    let expected = |part: &Part| {
        let face = part.face(face).expect("triangle face");
        let pose = face.body_placement().expect("owned face").rigid();
        let surface = face.surface_local();
        let at = pose
            .compose(surface.isometry)
            .expect("fixture surface placement");
        let domain = face.domain().expect("prepared triangle");
        let crate::geometry::FaceDomain::Parametric(triangle) = domain.as_ref() else {
            panic!("triangle has a planar domain");
        };
        // The edges' curves placed as the body is, as the face's own query places them.
        let edges = |id| {
            let key = crate::geometry::edge_key(id);
            let (_, edge) = part.edges().find(|(k, _)| *k == key)?;
            edge.curve_local().moved(pose).ok()
        };
        crate::geometry::tight_face_bounds(surface.geometry.as_ref(), &at, &triangle.domain, &edges)
    };
    let read = |part: &Part| {
        part.face(face)
            .expect("triangle face")
            .tight_bounds()
            .expect("rotated tight bounds")
            .raw()
    };
    let snapshot = part.snapshot().expect("rotated snapshot");
    let original = expected(&snapshot);
    assert_eq!(read(&snapshot), original);
    part.edit(|op| op.move_owner_by(Owner::Body(body), &turn))
        .expect("move after the snapshot reads");
    let moved = read(&part);
    assert_eq!(moved, expected(&part));
    assert_ne!(original, moved);
    assert_eq!(read(&snapshot), original);
    assert_eq!(read(&part), moved);
}

#[test]
fn releasing_each_cache_level_separates_only_its_holder() {
    use crate::part::Level;
    let Triangle {
        part,
        face,
        edge,
        shell,
        ..
    } = triangle();
    let domain = bound_to_records(&part, face).domain;
    let bounds = part.bounds().expect("triangle bounds");
    let tree = part
        .shell(shell)
        .expect("shell")
        .face_tree_local()
        .expect("face tree");
    let mesh = face_mesh(&part, face);
    part.face_meshes(face)
        .expect("mesh entry")
        .keep(crate::part::KeptSlot::Base, mesh.clone())
        .expect("live cache");
    let plan = edge_plan(2.);
    part.edge_plans(edge)
        .expect("edge entry")
        .keep(crate::part::KeptSlot::Base, plan.clone())
        .expect("live cache");
    for level in [Level::FaceMesh, Level::EdgePoints] {
        let mut copy = part.snapshot().expect("complete part snapshot");
        assert!(copy.holds(level, face));
        copy.release(level, &[face])
            .expect("release separates the cache");
        assert!(!copy.holds(level, face));
        assert!(part.holds(level, face));
        assert!(Arc::ptr_eq(&domain, &bound_to_records(&copy, face).domain));
        match level {
            Level::FaceMesh => {
                assert!(
                    copy.face_meshes(face)
                        .expect("face")
                        .kept()
                        .expect("entry")
                        .is_empty()
                );
                let held = part
                    .face_meshes(face)
                    .expect("face")
                    .kept()
                    .expect("entry")
                    .base
                    .expect("mesh");
                assert!(Arc::ptr_eq(&held, &mesh));
            }
            Level::EdgePoints => {
                assert!(
                    copy.edge_plans(edge)
                        .expect("edge")
                        .kept()
                        .expect("entry")
                        .is_empty()
                );
                let held = part
                    .edge_plans(edge)
                    .expect("edge")
                    .kept()
                    .expect("entry")
                    .base
                    .expect("plan");
                assert!(Arc::ptr_eq(&held, &plan));
            }
        }
    }
    let mut copy = part.snapshot().expect("complete part snapshot");
    copy.release_bounds();
    assert!(!copy.holds_bounds());
    assert!(part.holds_bounds());
    assert_eq!(copy.bounds(), Ok(bounds));
    let mut copy = part.snapshot().expect("complete part snapshot");
    copy.release_shell_trees();
    let shell_of_copy = copy.shell(shell).expect("shell");
    assert_eq!(shell_of_copy.holds_face_tree(), Ok(false));
    assert!(!Arc::ptr_eq(
        &tree,
        &shell_of_copy.face_tree_local().expect("rebuilt tree")
    ));
    assert!(Arc::ptr_eq(
        &tree,
        &part
            .shell(shell)
            .expect("shell")
            .face_tree_local()
            .expect("held tree")
    ));
}

#[test]
fn mesh_updates_and_tighter_measures_survive_separation() {
    let Triangle { part, face, .. } = triangle();
    let original = part.face_meshes(face).expect("face meshes");
    let init = face_mesh(&part, face);
    original
        .keep(crate::part::KeptSlot::Base, init.clone())
        .expect("valid");
    let initial = part
        .face(face)
        .expect("face")
        .measure_to_local(1e-8)
        .expect("measure");
    let mut copy = part.snapshot().expect("complete part snapshot");
    copy.release_bounds();
    let copied = copy.face_meshes(face).expect("copied meshes");
    let updated = Arc::new((*init).clone());
    copied
        .keep(crate::part::KeptSlot::Base, updated.clone())
        .expect("valid");
    let held = copied.kept().expect("valid").base.expect("kept");
    assert!(Arc::ptr_eq(&updated, &held));
    let held = original.kept().expect("valid").base.expect("kept");
    assert!(Arc::ptr_eq(&init, &held));
    let face_of_copy = copy.face(face).expect("face");
    assert_eq!(
        face_of_copy.measure_to_local(1e-4).expect("looser"),
        initial
    );
    let tighter = face_of_copy.measure_to_local(1e-10).expect("tighter");
    assert!(tighter.agreement <= initial.agreement);
    assert_eq!(
        face_of_copy.measure_to_local(1e-4).expect("tightest held"),
        tighter
    );
    assert_eq!(
        part.face(face)
            .expect("face")
            .held_measure_local()
            .expect("valid"),
        Some(initial)
    );
}

#[test]
fn an_unrelated_reader_or_revoked_reader_cannot_attach_cached_handles() {
    let Triangle { mut part, face, .. } = triangle();
    let foreign = triangle();
    let handle = part.face_handle(face).expect("source handle");
    assert_eq!(foreign.face, face);
    assert_eq!(
        crate::geometry::Query::attach(&handle, foreign.part.view()).err(),
        Some(crate::geometry::AccessError::MismatchedRecord(
            Entity::Face(face)
        ))
    );
    let mut op = part.start_edit().expect("source editor");
    let reader = op.snapshot().expect("pending snapshot");
    let held = reader.face(face).expect("live reader");
    drop(op);
    assert!(held.domain().is_err());
    assert_eq!(
        crate::geometry::Query::attach(&handle, reader.view()).err(),
        Some(crate::geometry::AccessError::Context(ContextError::Aborted))
    );
}
