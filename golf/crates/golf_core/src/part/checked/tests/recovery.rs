/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use itertools::Itertools;

use super::*;

fn compare_reads(part: &Part, control: &Part) {
    assert!(Arc::ptr_eq(&part.geometry, &control.geometry));
    assert_eq!(part.validate(), control.validate());
    assert_indexes(part);
    assert_eq!(part.bounds(), control.bounds());
    for (key, _) in part.edges() {
        assert_eq!(
            part.edge(key).expect("edge exists").bounds_local(),
            control
                .edge(key)
                .expect("control edge exists")
                .bounds_local()
        );
    }
    for (key, _) in part.faces() {
        let domains = [part, control].map(|part| {
            part.face(key)
                .expect("live face")
                .domain()
                .expect("valid domain")
        });
        assert_same_domain(domains.each_ref().map(Arc::as_ref));
    }
    for (key, _) in part.shells() {
        let [a, b] = [part, control].map(|part| {
            part.shell(key)
                .expect("live shell")
                .face_tree_local()
                .expect("valid tree")
        });
        assert_eq!(a.len(), b.len());
        for i in 0..a.len() {
            assert_eq!(a.aabb(i), b.aabb(i));
        }
    }
    assert_eq!(part.records(), control.records());
}

#[derive(Debug, Clone, Copy)]
enum Failure {
    Returned,
    Caught,
    Finish,
    Panic,
    Install,
    SecondInstall,
    PanicAfterInstall,
}

#[test]
fn failed_edits_restore_records_and_rebuild_from_them() {
    for failure in [
        Failure::Returned,
        Failure::Caught,
        Failure::Finish,
        Failure::Panic,
        Failure::Install,
        Failure::SecondInstall,
        Failure::PanicAfterInstall,
    ] {
        let Triangle {
            mut part,
            vertex,
            face,
            ..
        } = triangle();

        let plane = part
            .face_record(face)
            .expect("triangle face")
            .surface
            .pointer
            .clone();
        let pcurve = Arc::new(Pcurve::new(
            Curve::Line(crate::geometry::Line::new(1.).expect("unit span")),
            golf_spaces::Rigid::IDENTITY,
        ));
        let ((surface, supported), _) = part
            .edit(|op| {
                let mut b = op.batch()?;
                let s = b.add_surface(plane.clone())?;
                let c = b.add_surface_curve(s, pcurve.clone())?;
                let installed = b.materialize()?;
                Ok::<_, OperationError>((installed.surface(s)?, installed.curve(c)?))
            })
            .expect("install an extra curve on the face's support");
        let start = part.key();
        let snapshot = part.snapshot().expect("complete part snapshot");
        let mut control = part.fork().expect("independent fork").0;
        compare_reads(&part, &control);
        compare_reads(&snapshot, &control);
        let kept_domain = snapshot
            .face(face)
            .expect("snapshot face")
            .domain()
            .expect("warm domain");
        let geometry = plane.clone();
        let replace_support = |op: &mut Operation| {
            let mut b = op.batch()?;
            let same = b.add_surface(geometry.clone())?;
            let other = b.add_surface(Arc::new((*geometry).clone()))?;
            let s = b.surface(surface)?;
            assert_eq!(same, s);
            assert_ne!(other, s);
            let old = b.add_surface_curve(s, pcurve.clone())?;
            assert_eq!(old, b.curve(supported)?);
            b.replace_surface(s, geometry.clone())?;
            b.remove_curve(old)?;
            let c = b.add_surface_curve(s, pcurve.clone())?;
            let installed = b.materialize()?;
            Ok::<_, OperationError>((
                installed.surface(s)?,
                installed.surface(other)?,
                installed.curve(c)?,
            ))
        };
        let mut issued = start.version();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            part.edit(|op| {
                if matches!(failure, Failure::SecondInstall | Failure::PanicAfterInstall) {
                    replace_support(op)?;
                    issued = op.part()?.key().version();
                }
                match failure {
                    Failure::Returned => Err(OperationError::InvalidPoint),
                    Failure::Caught => {
                        assert_eq!(
                            op.step(|_| Err::<(), _>(OperationError::InvalidPoint)),
                            Err(OperationError::InvalidPoint)
                        );
                        Ok(())
                    }
                    Failure::Finish => {
                        // Fail at commit, after the closure and its step both succeed.
                        op.edit.validity().abort();
                        Ok(())
                    }
                    Failure::Panic | Failure::PanicAfterInstall => panic!("unwind the edit"),
                    Failure::Install | Failure::SecondInstall => {
                        let mut b = op.batch()?;
                        let v = b.vertex(vertex)?;
                        b.remove_vertex(v)?;
                        // Install removes the vertex before it resolves the edge's ends.
                        b.materialize()?;
                        Ok(())
                    }
                }
            })
        }));
        match failure {
            Failure::Panic | Failure::PanicAfterInstall => assert!(outcome.is_err()),
            _ => {
                let error = outcome
                    .expect("the edit returned")
                    .expect_err("edit must fail");
                match failure {
                    Failure::Returned => assert_eq!(error, OperationError::InvalidPoint),
                    Failure::Install | Failure::SecondInstall => {
                        assert_eq!(error, OperationError::Removed)
                    }
                    _ => assert_eq!(error, ContextError::Failed.into()),
                }
            }
        }
        assert_eq!(part.key(), start);
        assert!(part.derived.get().is_none());
        assert!(part.cache.get().is_none());
        assert!(Arc::ptr_eq(
            &kept_domain,
            &snapshot
                .face(face)
                .expect("snapshot face")
                .domain()
                .expect("kept domain")
        ));
        compare_reads(&part, &control);
        compare_reads(&snapshot, &control);
        let (keys, changes) = part.edit(replace_support).expect("retry accepts");
        assert_eq!(
            keys,
            control.edit(replace_support).expect("control accepts").0
        );
        assert_eq!(
            part.entities().collect::<Vec<_>>(),
            control.entities().collect::<Vec<_>>()
        );
        assert_indexes(&part);
        assert_eq!(changes.target(), part.key());
        assert!(part.key().version() > issued);
        if matches!(failure, Failure::Install | Failure::SecondInstall) {
            assert_eq!(
                part.key().version(),
                issued + 4,
                "the failed install consumed a version"
            );
        }
    }
}

#[test]
fn a_reported_edit_installs_its_candidate_only_after_commit() {
    let mut part = Part::new().expect("new stream");
    let before = part.key();
    let add_point = |operation: &mut Operation| -> Result<(), OperationError> {
        let mut batch = operation.batch()?;
        let point = batch.add_vertex(Point3::ZERO, TOLERANCE)?;
        own(&mut batch, ShellContents::Point(point));
        batch.materialize()?;
        Ok(())
    };
    let failed = part.edit_with_report(|operation| {
        add_point(operation)?;
        operation.edit.validity().abort();
        Ok::<_, OperationError>(())
    });
    assert_eq!(failed.err(), Some(ContextError::Failed.into()));
    assert_eq!(part.key(), before);
    assert_eq!(part.vertices().count(), 0);

    let report = part.edit_with_report(add_point).expect("retry commits");
    let point = part.vertices().next().expect("accepted point").0;
    assert_eq!(report.input, before);
    assert_eq!(report.output, part.key());
    assert!(report.made.contains(&Entity::Vertex(point)));
    assert_eq!(report.made, part.entities().collect::<Vec<_>>());
}

#[test]
fn a_refused_snapshot_edit_preserves_warm_tables_and_cache() {
    let Triangle { part, face, .. } = triangle();
    let mut part = part.snapshot().expect("complete part snapshot");
    let domain = part
        .face(face)
        .expect("live face")
        .domain()
        .expect("valid domain");
    let tables = Arc::as_ptr(&part.derived);
    assert_eq!(
        part.edit(|_| Ok::<_, OperationError>(()))
            .expect_err("read-only snapshot"),
        OperationError::Frozen
    );
    assert_eq!(tables, Arc::as_ptr(&part.derived));
    assert!(Arc::ptr_eq(
        &domain,
        &part
            .face(face)
            .expect("live face")
            .domain()
            .expect("warm domain")
    ));
}

#[test]
fn retry_can_install_before_any_read_rebuilds_the_tables() {
    let Triangle {
        mut part, vertex, ..
    } = triangle();

    let error = part.edit(|_| Err::<(), _>(OperationError::InvalidPoint));
    assert_eq!(error.err(), Some(OperationError::InvalidPoint));
    assert!(part.derived.get().is_none());
    part.edit(|op| {
        let mut batch = op.batch()?;
        let v = batch.vertex(vertex)?;
        batch.set_vertex_tolerance(v, TOLERANCE, true)?;
        batch.materialize()
    })
    .expect("install rebuilds the source indexes");
    assert_indexes(&part);
}

#[test]
fn an_incomplete_rebuild_leaves_the_cell_empty_for_a_retry() {
    let Triangle {
        part, vertex, edge, ..
    } = triangle();
    let mut broken = part.snapshot().expect("complete part snapshot");
    Arc::make_mut(&mut broken.geometry).vertices.remove(vertex);
    broken.derived = Arc::default();
    assert!(
        broken
            .validate()
            .contains(&crate::part::Issue::NoVertex { edge, vertex })
    );
    assert!(broken.derived.get().is_none());
    broken.geometry = part.geometry.clone();
    assert_indexes(&broken);
    assert!(broken.derived.get().is_some());
}

#[test]
fn an_exclusive_edit_keeps_the_tables_until_a_snapshot_shares_them() {
    let Triangle {
        mut part, vertex, ..
    } = triangle();

    let tables = Arc::as_ptr(&part.derived);
    let mut key = vertex;
    for maximum in [true, false] {
        let (next, _) = part
            .edit(|op| {
                let mut b = op.batch()?;
                let v = b.vertex(key)?;
                b.set_vertex_tolerance(v, TOLERANCE, maximum)?;
                b.materialize()?.vertex(v)
            })
            .expect("valid one-vertex edit");
        key = next;
        assert_eq!(Arc::as_ptr(&part.derived), tables);
    }
    let previous = part.snapshot().expect("complete part snapshot");
    part.edit(|op| {
        let mut b = op.batch()?;
        let v = b.vertex(key)?;
        b.set_vertex_tolerance(v, TOLERANCE, true)?;
        b.materialize()
    })
    .expect("the retained source shares until the first install");
    assert_eq!(Arc::as_ptr(&previous.derived), tables);
    assert_ne!(Arc::as_ptr(&part.derived), tables);
    assert_indexes(&previous);
    assert_indexes(&part);
}

#[test]
fn indexes_follow_repeated_edge_uses_and_a_reused_face_slot() {
    let Triangle {
        mut part,
        edge,
        face,
        ..
    } = triangle();

    let surface = part.face_record(face).expect("triangle face").surface.key;
    let (face, _) = part
        .edit(|op| {
            let mut batch = op.batch()?;
            let face = batch.face(face)?;
            let edge = batch.edge(edge)?;
            batch.set_face_loops(
                face,
                vec![vec![Coedge::new(edge, false), Coedge::new(edge, true)]],
            )?;
            batch.materialize()?.face(face)
        })
        .expect("use one edge twice");
    assert_indexes(&part);
    assert_eq!(
        part.edge_faces(edge).expect("live edge"),
        &BTreeSet::from([face])
    );
    let [shell] = part
        .face_shells(face)
        .expect("live face")
        .iter()
        .copied()
        .collect_array()
        .expect("one shell");
    part.edit(|op| {
        let mut batch = op.batch()?;
        drop_shell(&mut batch, shell)?;
        let face = batch.face(face)?;
        batch.remove_face(face)?;
        let batch_edge = batch.edge(edge)?;
        own(&mut batch, ShellContents::Wire(vec![batch_edge]));
        batch.materialize()
    })
    .expect("free the face slot");
    assert_indexes(&part);
    let (replacement, _) = part
        .edit(|op| {
            let mut batch = op.batch()?;
            let surface = batch.surface(surface)?;
            let new = batch.add_face(
                surface,
                crate::geometry::Isometry::<3>::IDENTITY,
                true,
                vec![],
                TOLERANCE,
            )?;
            own(&mut batch, ShellContents::Faces(vec![new]));
            batch.materialize()?.face(new)
        })
        .expect("reuse the face slot with no boundary");
    assert_eq!(replacement.index(), face.index());
    assert_ne!(replacement, face);
    assert_indexes(&part);
}
