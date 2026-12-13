/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use itertools::Itertools;

use super::*;

mod recovery;
mod sheets;
mod snapshots;
mod tracking;

#[test]
fn wire_and_point_owners_survive_cleanup_and_follow_their_vertices() -> Result<(), OperationError> {
    let mut operation = Operation::construction()?;
    let mut batch = operation.batch()?;
    let a = batch.add_vertex(Point3::ZERO, TOLERANCE)?;
    let b = batch.add_vertex(Point3::X, TOLERANCE)?;
    let c = batch.add_vertex(Point3::Y, TOLERANCE)?;
    let curve = batch.add_free_curve(Arc::new(Curve::Line(
        crate::geometry::Line::new(1.).expect("unit line"),
    )))?;
    let edge = batch.add_edge(
        curve,
        golf_spaces::Isometry3::IDENTITY,
        (Umm(0.), Umm(1.)),
        [a, b],
        TOLERANCE,
    )?;
    let wire = batch.add_shell_contents(ShellContents::Wire(vec![edge]))?;
    let point = batch.add_shell_contents(ShellContents::Point(c))?;
    let wire_body = batch.add_body(wire, vec![], None)?;
    let point_body = batch.add_body(point, vec![], None)?;
    let installed = batch.materialize()?;
    let (wire_body, point_body) = (installed.body(wire_body)?, installed.body(point_body)?);
    let (a, c) = (installed.vertex(a)?, installed.vertex(c)?);
    operation.remove_unused()?;
    let (mut part, _) = operation.commit()?;
    let before = part.snapshot().expect("complete part snapshot");
    let bounds = before.bounds()?.expect("the wire and point have bounds");
    assert_eq!(
        (bounds.min, bounds.max),
        (Point3::ZERO, Point3::X + Point3::Y)
    );
    let (_, changes) = part.edit(|op| {
        let mut batch = op.batch()?;
        let a = batch.vertex(a)?;
        let c = batch.vertex(c)?;
        batch.set_vertex_tolerance(a, TOLERANCE, true)?;
        batch.set_vertex_point(c, Point3::Z)?;
        batch.materialize()
    })?;
    let wire = part
        .body(changes.body(wire_body)?.expect("wire successor"))?
        .bounding;
    let point = part
        .body(changes.body(point_body)?.expect("point successor"))?
        .bounding;
    let a = changes.vertex(a)?.expect("wire vertex successor");
    let c = changes.vertex(c)?.expect("point vertex successor");
    assert_eq!(part.vertex_shells(a)?, &BTreeSet::from([wire]));
    assert_eq!(part.vertex_shells(c)?, &BTreeSet::from([point]));
    let after = part.bounds()?.expect("both revised bodies have bounds");
    assert_eq!(
        (after.min, after.max),
        (Point3::ZERO, Point3::X + Point3::Z)
    );
    assert_indexes(&before);
    assert_indexes(&part);
    assert_eq!(before.bounds()?, Some(bounds));
    Ok(())
}

#[test]
fn a_body_follows_shell_revisions_and_rejects_a_second_owner() -> Result<(), OperationError> {
    let Triangle {
        mut part,
        shell,
        vertex,
        ..
    } = triangle();
    let body = part.shell_body(shell)?.expect("sheet owner");
    let before = part.snapshot().expect("complete part snapshot");
    let (_, changes) = part.edit(|op| {
        let mut batch = op.batch()?;
        let vertex = batch.vertex(vertex)?;
        batch.set_vertex_tolerance(vertex, TOLERANCE, true)?;
        batch.materialize()
    })?;
    let revised = changes.body(body)?.expect("the revised body survives");
    let bounding = changes.shell(shell)?.expect("the revised shell survives");
    assert_ne!(body, revised);
    assert_eq!(part.body(revised)?.bounding, bounding);
    assert_eq!(part.shell_body(bounding)?, Some(revised));
    assert_eq!(before.shell_body(shell)?, Some(body));
    assert_indexes(&part);
    let mut reassigned = part.fork()?.0;
    reassigned.edit(|op| {
        let mut batch = op.batch()?;
        let old = batch.body(revised)?;
        batch.remove_body(old)?;
        let shell = batch.shell(bounding)?;
        batch.add_body(shell, vec![], None)?;
        batch.materialize()
    })?;
    assert_indexes(&reassigned);
    assert_ne!(reassigned.shell_body(bounding)?, Some(revised));
    let version = part.key();
    let duplicate = part.edit(|op| {
        let mut batch = op.batch()?;
        let shell = batch.shell(bounding)?;
        batch.add_body(shell, vec![], None)?;
        batch.materialize()
    });
    assert_eq!(duplicate.err(), Some(OperationError::SharedShell(bounding)));
    assert_eq!(part.key(), version);
    let placed = part.edit(|op| {
        let mut batch = op.batch()?;
        let body = batch.body(revised)?;
        batch.set_body_placement(
            body,
            golf_spaces::typed::Isometry::translation_by(1., 0., 0.)
                .expect("finite fixture placement"),
        )?;
        batch.materialize()
    });
    let (_, changes) = placed?;
    let moved = changes.body(revised)?.expect("the body survives");
    assert_ne!(moved, revised);
    assert_eq!(part.shell_body(bounding)?, Some(moved));
    assert_indexes(&part);
    Ok(())
}

#[test]
fn a_placed_part_checks_the_composed_coordinates() {
    let translation = crate::geometry::Isometry::<3>::translation(f64::MAX, 0., 0.);
    let mut part = triangle().part;
    part.edit(|operation| operation.move_by(&translation))
        .expect("the first translation stays finite");
    assert_eq!(
        crate::part::PlacedPart::new(&part, translation).err(),
        Some(crate::geometry::AccessError::InvalidPlacement),
    );
}

#[test]
fn rigid_moves_reject_overflowed_edge_placements_before_installation() {
    let mut construction = Operation::construction().expect("start construction");
    let mut batch = construction.batch().expect("the wire can be staged");
    let start = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("finite start");
    let end = batch.add_vertex(Point3::Y, TOLERANCE).expect("finite end");
    let curve = batch
        .add_free_curve(Arc::new(Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                Point3::new(-f64::MAX, 0., 0.),
                Point3::new(-f64::MAX, 1., 0.),
            ])
            .expect("the finite local segment has unit length"),
        )))
        .expect("the curve registers");
    let placement = crate::geometry::Isometry::<3>::translation(f64::MAX, 0., 0.);
    assert!(golf_spaces::is_rigid(placement));
    let edge = batch
        .add_edge(
            curve,
            placement,
            (Umm(0.), Umm(1.)),
            [start, end],
            TOLERANCE,
        )
        .expect("an isolated edge with finite placement has valid structure");
    let shell = batch
        .add_shell_contents(ShellContents::Wire(vec![edge]))
        .expect("wire shell");
    batch.add_body(shell, vec![], None).expect("wire owner");
    let edge = batch
        .materialize()
        .expect("the wire materializes")
        .edge(edge)
        .expect("the edge resolves");
    let mut part = construction
        .commit()
        .expect("structural construction accepts")
        .0;
    assert_eq!(part.validate_structure(), Vec::new());
    assert_eq!(part.validate_geometry(), Vec::new());
    let mut operation = part.start_edit().expect("the wire is current");
    assert_eq!(
        operation.move_by(&placement).map(|_| ()),
        Err(OperationError::InvalidPlacement)
    );
    assert_eq!(
        operation.commit().err(),
        Some(OperationError::InvalidPlacement)
    );
    assert!(golf_spaces::is_rigid(
        *part
            .edge(edge)
            .expect("source edge stays")
            .placement_local
            .raw()
    ));
}

/// A quarter turn about z and a move by (1, 2, 3), its rotation written to 7 digits, which leaves
/// it about 1e-8 from unit length.
fn written_quarter_turn() -> crate::geometry::Isometry<3> {
    let digits = (core::f64::consts::FRAC_1_SQRT_2 * 1e7).round() / 1e7;
    crate::geometry::Isometry::<3>::from_parts(
        golf_spaces::Vector3::new(1., 2., 3.),
        golf_spaces::Rotation3::from_xyzw(0., 0., digits, digits),
    )
}

/// Where [`written_quarter_turn`] takes `Point3::X`.
const TURNED_X: Point3 = Point3::new(1., 3., 3.);

#[test]
fn a_move_by_a_rotation_written_to_seven_digits_stores_a_rigid_placement() {
    let placement = written_quarter_turn();
    assert!(!golf_spaces::is_rigid(placement));
    let Triangle { mut part, .. } = triangle();
    let mut operation = part.start_edit().expect("the triangle is current");
    operation
        .move_by(&placement)
        .expect("a 7-digit rotation is accepted");
    let (moved, _) = operation.commit().expect("the move commits");
    let (_, body) = moved.bodies().next().expect("one body");
    let stored = *body.placement.rigid().raw();
    assert!(golf_spaces::is_rigid(stored));
    let error = (stored * Point3::X - TURNED_X).length();
    assert!(error <= golf_spaces::rounding::of(3.), "{error}");
}

#[test]
fn an_edge_added_with_a_rotation_written_to_seven_digits_stores_a_rigid_placement() {
    let mut construction = Operation::construction().expect("start construction");
    let mut batch = construction.batch().expect("the edge can be staged");
    let vertex = batch
        .add_vertex(TURNED_X, TOLERANCE)
        .expect("finite vertex");
    let curve = batch
        .add_free_curve(Arc::new(Curve::Polyline(
            crate::geometry::Polyline::new(vec![Point3::X, Point3::new(1., 1., 0.), Point3::X])
                .expect("a closed polyline"),
        )))
        .expect("the curve registers");
    let edge = batch
        .add_edge(
            curve,
            written_quarter_turn(),
            (Umm(0.), Umm(2.)),
            [vertex, vertex],
            TOLERANCE,
        )
        .expect("a 7-digit rotation is accepted");
    own(&mut batch, ShellContents::Wire(vec![edge]));
    let edge = batch
        .materialize()
        .expect("the edge materializes")
        .edge(edge)
        .expect("the edge resolves");
    let (part, _) = construction.commit().expect("the edge commits");
    let stored = *part
        .edge(edge)
        .expect("the edge stays")
        .placement_local
        .raw();
    assert!(golf_spaces::is_rigid(stored));
    let error = (stored * Point3::X - TURNED_X).length();
    assert!(error <= golf_spaces::rounding::of(3.), "{error}");
}

#[test]
fn setting_the_same_seven_digit_rotation_again_leaves_the_placement_unchanged() {
    let Triangle { mut part, .. } = triangle();
    let mut operation = part.start_edit().expect("the triangle is current");
    operation
        .move_by(&written_quarter_turn())
        .expect("a 7-digit rotation is accepted");
    operation
        .express_in_frame(crate::geometry::BodyPlacement::identity())
        .expect("express the moved records in the part frame");
    part = operation.commit().expect("the move commits").0;
    let [(edge, _)] = part
        .edges()
        .collect::<Vec<_>>()
        .try_into()
        .expect("one edge");
    let [(face, _)] = part
        .faces()
        .collect::<Vec<_>>()
        .try_into()
        .expect("one face");
    let mut operation = part.start_edit().expect("the moved triangle is current");
    let mut batch = operation.batch().expect("placement batch");
    let reference = batch.edge(edge).expect("existing edge");
    let record = part.edge(edge).expect("edge record");
    let curve = batch.curve(record.curve_key()).expect("existing curve");
    batch
        .set_edge_curve(reference, curve, written_quarter_turn(), record.range())
        .expect("the same placement is accepted");
    let staged = batch.edges[&reference.id]
        .as_ref()
        .expect("the edge is staged");
    assert!(!staged.affected.placement);
    let reference = batch.face(face).expect("existing face");
    let surface = batch
        .surface(part.face(face).expect("face record").surface_key())
        .expect("existing surface");
    batch
        .set_face_surface(reference, surface, written_quarter_turn(), true)
        .expect("the same placement is accepted");
    let staged = batch.faces[&reference.id]
        .as_ref()
        .expect("the face is staged");
    assert!(!staged.affected.placement);
}

#[test]
fn two_moves_by_a_rotation_just_inside_rounding_compose_to_a_rigid_placement() {
    let off = crate::geometry::Isometry::<3>::from_parts(
        golf_spaces::Vector3::ZERO,
        golf_spaces::Rotation3::from_xyzw(0., 0., 0., 1. + 0.8e-12),
    );
    assert!(golf_spaces::is_rigid(off));
    let Triangle { mut part, .. } = triangle();
    for _ in 0..2 {
        let mut operation = part.start_edit().expect("the triangle is current");
        operation
            .move_by(&off)
            .expect("a rotation within rounding of unit length is accepted");
        part = operation.commit().expect("the move commits").0;
    }
    let (_, body) = part.bodies().next().expect("one body");
    assert!(golf_spaces::is_rigid(*body.placement.rigid().raw()));
}

#[test]
fn many_moves_by_a_rotation_kept_as_received_keep_the_placements_rigid() {
    // 13 ulps longer than unit length: within the floor, so a move keeps it as it is.
    let off = crate::geometry::Isometry::<3>::from_parts(
        golf_spaces::Vector3::ZERO,
        golf_spaces::Rotation3::from_xyzw(0., 0., 0., 1. + 13. * f64::EPSILON),
    );
    assert_eq!(golf_spaces::canonical_rigid(off), Some(off));
    let Triangle { mut part, .. } = triangle();
    for _ in 0..1000 {
        let mut operation = part.start_edit().expect("the triangle is current");
        operation
            .move_by(&off)
            .expect("a rotation within the floor of unit length is accepted");
        part = operation.commit().expect("the move commits").0;
    }
    assert!(
        part.bodies()
            .all(|(_, body)| golf_spaces::is_rigid(*body.placement.rigid().raw()))
    );
}

#[test]
fn a_composed_placement_scaled_by_a_billionth_is_refused() {
    let scaled = crate::geometry::Isometry::<3>::from_parts(
        golf_spaces::Vector3::ZERO,
        golf_spaces::Rotation3::from_xyzw(0., 0., 0., 1. + 1e-9),
    );
    assert!(golf_spaces::Pose::canonical_product(scaled).is_none());
}

#[test]
fn an_empty_part_measures_zero_until_its_version_is_revoked() {
    let accepted = Part::new().expect("empty part");
    assert_eq!(
        accepted.mass_properties().expect("valid empty part").volume,
        0.
    );
    let mut op = Operation::new(accepted).expect("start the edit");
    let mut batch = op.batch().expect("editable batch");
    batch.set_colour(None).expect("metadata edit");
    batch.materialize().expect("candidate");
    let pending = op.snapshot().expect("working version");
    drop(op);
    assert!(matches!(
        pending.mass_properties(),
        Err(crate::geometry::DomainError::Access(
            crate::geometry::AccessError::Context(ContextError::Aborted)
        ))
    ));
}

#[test]
fn invalid_movement_of_an_empty_part_fails_the_whole_operation() {
    let mut part = Part::new().expect("a part stream can be allocated");
    let mut operation = part.start_edit().expect("the empty part is current");
    let movement = crate::geometry::Isometry::<3>::translation(f64::NAN, 0., 0.);
    assert_eq!(
        operation.move_by(&movement).map(|_| ()),
        Err(OperationError::InvalidPlacement)
    );
    assert_eq!(
        operation.commit().err(),
        Some(OperationError::InvalidPlacement)
    );
    part.check_committed_source()
        .expect("original part stays committed");
}

const TOLERANCE: f64 = 1e-7;

fn drop_shell(batch: &mut Batch<'_>, shell: ShellKey) -> Result<(), OperationError> {
    let owner = batch
        .operation
        .part()?
        .shell_body(shell)?
        .expect("fixture owner");
    let body = batch.body(owner)?;
    batch.remove_body(body)?;
    let shell = batch.shell(shell)?;
    batch.remove_shell(shell)
}

fn drop_point_shell(batch: &mut Batch<'_>, vertex: VertexKey) {
    let [shell] = batch
        .operation
        .part()
        .expect("fixture")
        .vertex_shells(vertex)
        .expect("point")
        .iter()
        .copied()
        .collect_array()
        .expect("one shell");
    drop_shell(batch, shell).expect("remove point owner");
}

fn own(batch: &mut Batch<'_>, contents: ShellInput) {
    let shell = batch.add_shell_contents(contents).expect("fixture shell");
    batch.add_body(shell, vec![], None).expect("fixture body");
}

#[test]
fn face_metadata_replacements_share_bindings_after_a_rigid_rekey() {
    let Triangle { mut part, face, .. } = triangle();
    let domain = part
        .face(face)
        .expect("the source face binds")
        .bound_domain()
        .expect("the source domain computes");

    let (_, changes) = part
        .edit(|op| op.move_by(&crate::geometry::Isometry::<3>::translation(2., 3., 4.)))
        .expect("the triangle moves");
    let mut face = changes
        .face(face)
        .expect("the move map is valid")
        .expect("the face survives");
    let bindings = part
        .face(face)
        .expect("the moved face binds")
        .bound_domain()
        .expect("the retained IDs bind the moved boundary")
        .bindings;
    let colour = Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    for colour in [Some(colour), None] {
        let mut next = part;
        let ((), changes) = next
            .edit(|operation| {
                let mut batch = operation.batch()?;
                let reference = batch.face(face)?;
                batch.set_face_colour(reference, colour)?;
                batch.set_face_tolerance(reference, TOLERANCE, colour.is_some())?;
                batch.materialize()?;
                Ok::<_, OperationError>(())
            })
            .expect("the metadata edit accepts");
        let next_face = changes
            .face(face)
            .expect("the edit map is valid")
            .expect("the face survives");
        assert_ne!(next_face, face);
        let query = next.face(next_face).expect("the replacement binds");
        let bound = query.bound_domain().expect("the retained bindings resolve");
        assert!(Arc::ptr_eq(&bound.domain, &domain.domain));
        assert!(Arc::ptr_eq(&bound.bindings, &bindings));
        bound.bindings.edges.values().for_each(|handle| {
            assert!(std::ptr::eq(
                &**handle,
                next.edge_record(handle.key).expect("the bound edge exists")
            ));
        });
        assert_eq!(query.bounds_local(), query.uncached().bounds_local());
        assert_eq!(next.validate_structure(), Vec::<crate::part::Issue>::new());
        part = next;
        face = next_face;
    }
}

#[test]
fn exclusive_edits_carry_the_warm_owner_through_successive_batches() {
    let Triangle {
        mut part, mut face, ..
    } = triangle();

    let owner = std::ptr::from_ref(part.cache());
    let warm = part
        .face(face)
        .expect("triangle face")
        .domain()
        .expect("closed domain");
    part.edit(|operation| {
        for maximum in [true, false] {
            let mut batch = operation.batch()?;
            let reference = batch.face(face)?;
            batch.set_face_tolerance(reference, TOLERANCE, maximum)?;
            face = batch.materialize()?.face(reference)?;
            let candidate = operation.part()?;
            assert!(std::ptr::eq(owner, candidate.cache()));
            let domain = candidate
                .face(face)
                .expect("current face")
                .domain()
                .expect("closed domain");
            assert!(Arc::ptr_eq(&warm, &domain));
        }
        Ok::<_, OperationError>(())
    })
    .expect("two batches commit");
    assert!(std::ptr::eq(owner, part.cache()));
    assert!(Arc::ptr_eq(
        &warm,
        &part
            .face(face)
            .expect("committed face")
            .domain()
            .expect("closed domain")
    ));
}

#[test]
fn exclusive_edits_restore_the_accepted_model_on_error_and_unwind() {
    let Triangle { mut part, face, .. } = triangle();

    let source = part.key();
    for unwind in [false, true] {
        let mut snapshot = None;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            part.edit(|operation| {
                let mut batch = operation.batch()?;
                let reference = batch.face(face)?;
                batch.set_face_tolerance(reference, TOLERANCE, true)?;
                batch.materialize()?;
                snapshot = Some(operation.snapshot()?);
                if unwind {
                    panic!("edit callback unwinds");
                }
                Err::<(), _>(OperationError::InvalidPlacement)
            })
        }));
        if unwind {
            assert!(result.is_err());
        } else {
            assert_eq!(
                result.expect("the callback returns").err(),
                Some(OperationError::InvalidPlacement)
            );
        }
        let candidate = snapshot.expect("candidate was materialized");
        assert!(!candidate.context().is_valid());
        assert_eq!(part.key(), source);
        assert!(!part.face(face).expect("original face survives").maximum);
    }
    part.edit(|_| Ok::<_, OperationError>(()))
        .expect("source can edit again");
}

#[test]
fn a_cold_snapshot_reports_the_records_of_its_source() {
    let part = triangle().part;
    let cold = part
        .snapshot()
        .expect("complete part snapshot")
        .with_empty_cache_for_test();
    assert!(cold.cache.get().is_none());
    assert_eq!(cold.records(), part.records());
}

#[test]
fn materialized_snapshots_share_domains_with_the_candidate() {
    let Triangle { mut part, face, .. } = triangle();
    let warm = part
        .face(face)
        .expect("source face")
        .domain()
        .expect("closed triangle");
    let mut operation = part.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("metadata batch");
    let f = batch.face(face).expect("source face");
    batch.set_face_colour(f, None).expect("face recoloured");
    let face = batch
        .materialize()
        .expect("candidate installed")
        .face(f)
        .expect("current face");
    let snapshot = operation.snapshot().expect("candidate snapshot");
    let candidate = operation.part().expect("materialized model");
    assert!(Arc::ptr_eq(&snapshot.geometry, &candidate.geometry));
    let shared = snapshot
        .face(face)
        .expect("snapshot face")
        .domain()
        .expect("closed snapshot");
    assert!(Arc::ptr_eq(&warm, &shared));
    assert!(Arc::ptr_eq(
        &warm,
        &candidate
            .face(face)
            .expect("candidate face")
            .domain()
            .expect("retained domain")
    ));
}

#[test]
fn vertex_input_changes_in_a_metadata_batch_invalidate_the_face_domain() {
    let Triangle {
        mut part,
        vertex,
        face,
        ..
    } = triangle();
    let domain = part
        .face(face)
        .expect("the source face binds")
        .bound_domain()
        .expect("the source domain computes");

    let ((), changes) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(face)?;
            batch.set_face_colour(face, None)?;
            let vertex = batch.vertex(vertex)?;
            batch.set_vertex_tolerance(vertex, 2. * TOLERANCE, false)?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })
        .expect("the combined edit accepts");
    let face = changes
        .face(face)
        .expect("the edit map is valid")
        .expect("the face survives");
    let query = part.face(face).expect("the replacement face binds");
    let bound = query.bound_domain().expect("the new domain binds");
    assert!(!Arc::ptr_eq(&bound.domain, &domain.domain));
    assert_eq!(query.bounds_local(), query.uncached().bounds_local());
    assert_eq!(part.validate_structure(), Vec::<crate::part::Issue>::new());
}

#[test]
fn queries_and_bindings_of_an_aborted_snapshot_report_the_abort() {
    let Triangle {
        part,
        vertex,
        edge,
        face,
        shell,
    } = triangle();
    let mut operation = Operation::new(part).expect("start the edit");
    let movement = operation
        .move_by(&crate::geometry::Isometry::<3>::translation(2., 3., 4.))
        .expect("the candidate moves");
    let snapshot = operation
        .snapshot()
        .expect("the candidate snapshot is retained");
    let vertex = movement
        .changes()
        .vertex(vertex)
        .expect("valid map")
        .expect("vertex survives");
    let edge = movement
        .changes()
        .edge(edge)
        .expect("valid map")
        .expect("edge survives");
    let face_key = movement
        .changes()
        .face(face)
        .expect("valid map")
        .expect("face survives");
    let shell = movement
        .changes()
        .shell(shell)
        .expect("valid map")
        .expect("shell survives");
    let face = snapshot.face(face_key).expect("the candidate face binds");
    let identity = face.identity().expect("the candidate identity is valid");
    let handle = face.handle().expect("the candidate face has a handle");
    let other = triangle();
    let foreign = other
        .part
        .face(other.face)
        .expect("the other triangle has its face")
        .identity()
        .expect("the other triangle's identity is valid");
    drop(operation);
    let aborted = Some(crate::geometry::AccessError::Context(ContextError::Aborted));
    assert_eq!(face.body_placement().err(), aborted);
    assert_eq!(
        face.bounds().err(),
        aborted.map(crate::geometry::DomainError::Access)
    );
    assert_eq!(face.identity().err(), aborted);
    assert_eq!(snapshot.face(face_key).err(), aborted);
    assert!(snapshot.face_record(face_key).is_ok());
    assert_eq!(
        crate::geometry::FaceQuery::bind(foreign, snapshot.view()).err(),
        Some(crate::geometry::AccessError::OtherPart)
    );
    assert_eq!(snapshot.vertex_query(vertex).err(), aborted);
    assert_eq!(snapshot.edge(edge).err(), aborted);
    assert_eq!(snapshot.shell(shell).err(), aborted);
    assert_eq!(
        crate::geometry::FaceQuery::bind(identity, snapshot.view()).err(),
        aborted
    );
    assert_eq!(
        crate::geometry::FaceQuery::attach(&handle, snapshot.view()).err(),
        aborted
    );
}

/// A snapshot of an edit of `part` that ends without a commit.
fn aborted_snapshot(part: Part) -> Arc<Part> {
    let mut operation = Operation::new(part).expect("start the edit");
    operation
        .snapshot()
        .expect("the candidate snapshot is retained")
}

#[test]
fn domain_failures_of_an_aborted_snapshot_leave_out_faces_it_does_not_hold() {
    let Triangle { part, face, .. } = triangle();
    let snapshot = aborted_snapshot(part);
    assert_eq!(
        snapshot.domain_failures(&[face, FaceKey::null()]),
        vec![(
            face,
            crate::geometry::DomainError::Access(crate::geometry::AccessError::Context(
                ContextError::Aborted
            ))
        )]
    );
}

#[test]
fn walls_of_no_shells_or_faces_check_the_read_session() {
    let Triangle {
        part, face, shell, ..
    } = triangle();
    let below = Point3::new(0.25, 0.25, -1.);
    let up = golf_spaces::Vector3::Z;
    let walls = part
        .shell_walls_local([], TOLERANCE)
        .expect("the live part gives walls");
    assert_eq!(walls.crossed(&below, &up), Some(Vec::new()));
    let walls = part
        .shell_walls_local([shell], TOLERANCE)
        .expect("the live part gives walls");
    assert_eq!(walls.crossed(&below, &up), Some(vec![face]));
    let empty = Part::new().expect("empty part");
    let walls = empty
        .face_walls_local(TOLERANCE)
        .expect("the live empty part gives walls");
    assert_eq!(walls.crossed(&below, &up), Some(Vec::new()));

    let aborted = Some(crate::geometry::AccessError::Context(ContextError::Aborted));
    let snapshot = aborted_snapshot(part);
    assert_eq!(snapshot.shell_walls_local([], TOLERANCE).err(), aborted);
    let empty = aborted_snapshot(empty);
    assert_eq!(empty.face_walls_local(TOLERANCE).err(), aborted);
}

#[test]
fn mesh_slots_of_an_aborted_snapshot_report_the_abort_before_an_unknown_key() {
    let Triangle { part, .. } = triangle();
    assert_eq!(
        part.face_meshes(FaceKey::null()).err(),
        Some(part.missing(crate::geometry::Entity::Face(FaceKey::null())))
    );
    assert_eq!(
        part.edge_plans(EdgeKey::null()).err(),
        Some(part.missing(crate::geometry::Entity::Edge(EdgeKey::null())))
    );
    let snapshot = aborted_snapshot(part);
    let aborted = Some(crate::geometry::AccessError::Context(ContextError::Aborted));
    assert_eq!(snapshot.face_meshes(FaceKey::null()).err(), aborted);
    assert_eq!(snapshot.edge_plans(EdgeKey::null()).err(), aborted);
}

#[test]
fn a_moved_face_shares_what_its_source_holds_and_makes_the_source_compute_nothing() {
    use crate::part::PlacedPart;
    let Triangle { part, face, .. } = triangle();
    let shift = crate::geometry::Isometry::<3>::translation(5., 0., 0.);
    let source_leaves = || {
        part.cache()
            .face_values(part.context(), face)
            .expect("the triangle has cache values")
            .leaves
            .get()
            .cloned()
    };
    let cold_part = PlacedPart::new(&part, shift).expect("the triangle moves");
    let cold = cold_part.view();
    let moved = cold.face(face).expect("the moved face binds");
    let moved_domain = moved.domain().expect("the moved face's domain");
    let domain = part
        .face(face)
        .expect("the triangle has its face")
        .domain()
        .expect("the triangle's domain closes");
    assert!(Arc::ptr_eq(&moved_domain, &domain));
    moved.leaves().expect("the moved face's leaves");
    assert!(source_leaves().is_none());

    let source = part.face(face).expect("the triangle has its face");
    let leaves = source.leaves().expect("the source's leaves");
    let warm_part = PlacedPart::new(&part, shift).expect("the triangle moves");
    let warm = warm_part.view();
    let carried = warm.face(face).expect("the moved face binds");
    assert!(Arc::ptr_eq(
        &carried.leaves().expect("the source's leaves, carried"),
        &leaves
    ));
    assert!(source_leaves().is_some_and(|held| Arc::ptr_eq(&held, &leaves)));
    let (from, to) = (
        source.bounds_local().expect("the source's bounds"),
        carried.bounds_local().expect("the moved bounds"),
    );
    let step = golf_spaces::Vector3::new(5., 0., 0.);
    assert_eq!(
        to,
        golf_bvh::Aabb {
            min: from.min + step,
            max: from.max + step,
        }
    );
}

#[test]
fn identities_sort_by_part_then_by_entity() {
    let [first, second] = [triangle(), triangle()];
    let parts = [first.part.key(), second.part.key()];
    let entities = [Entity::Vertex(first.vertex), Entity::Face(first.face)];
    let [low, high] = [parts.iter().min(), parts.iter().max()].map(|key| *key.expect("two parts"));
    let [lesser, greater] =
        [entities.iter().min(), entities.iter().max()].map(|entity| *entity.expect("two entities"));
    assert_ne!(low, high);
    assert_ne!(lesser, greater);
    let identity = |part, key| EntityIdentity { part, key };
    let mut identities = vec![
        identity(high, lesser),
        identity(low, greater),
        identity(high, greater),
        identity(low, lesser),
    ];
    identities.sort();
    assert_eq!(
        identities,
        [
            identity(low, lesser),
            identity(low, greater),
            identity(high, lesser),
            identity(high, greater),
        ]
    );
}

struct Triangle {
    part: Part,
    vertex: VertexKey,
    edge: EdgeKey,
    face: FaceKey,
    shell: ShellKey,
}

fn triangle() -> Triangle {
    let surface = Surface::Plane(crate::geometry::Plane);
    let shape = Arc::new(Curve::Polyline(
        crate::geometry::Polyline::new(vec![Point3::ZERO, Point3::X, Point3::Y, Point3::ZERO])
            .expect("closed planar triangle"),
    ));
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("construction batch");
    let vertex = batch.add_vertex(Point3::ZERO, TOLERANCE).expect("endpoint");
    let curve = batch.add_free_curve(shape.clone()).expect("triangle curve");
    let edge = batch
        .add_edge(
            curve,
            crate::geometry::Isometry::<3>::IDENTITY,
            (Umm(0.), Umm(shape.span())),
            [vertex, vertex],
            TOLERANCE,
        )
        .expect("closed edge");
    let surface = batch.add_surface(Arc::new(surface)).expect("plane");
    let face = batch
        .add_face(
            surface,
            crate::geometry::Isometry::<3>::IDENTITY,
            true,
            vec![vec![Coedge::new(edge, false)]],
            TOLERANCE,
        )
        .expect("face");
    let shell = batch.add_shell(vec![face]).expect("open shell");
    batch
        .add_body(shell, Vec::new(), None)
        .expect("sheet owner");
    let result = batch.materialize().expect("construction materializes");
    let vertex = result.vertex(vertex).expect("vertex key");
    let edge = result.edge(edge).expect("edge key");
    let face = result.face(face).expect("face key");
    let shell = result.shell(shell).expect("shell key");
    let (part, _) = operation.commit().expect("construction accepts");
    Triangle {
        part,
        vertex,
        edge,
        face,
        shell,
    }
}

/// A plan to fill an edge's cache entry with, told from others by its chord.
pub(in crate::part) fn edge_plan(chord: f64) -> Arc<crate::mesh::EdgePlan> {
    Arc::new(crate::mesh::EdgePlan {
        tolerance: crate::mesh::Tolerance::new(chord, 0.5),
        range: (0., 1.),
        params: golf_spaces::Toleranced::exact(vec![0., 1.]),
    })
}

/// The mesh of `face` at the part's base tolerance, made on a copy so that `part` keeps nothing.
fn face_mesh(part: &Part, face: FaceKey) -> Arc<crate::mesh::KeptFaceMesh> {
    let (copy, _) = part.detach().expect("a readable part detaches");
    let owner = copy
        .owners()
        .find(|&owner| {
            copy.owner_members(owner)
                .is_ok_and(|members| members.faces.contains(&face))
        })
        .expect("the face is in an owner");
    let meshed = crate::mesh::mesh_faces(
        &copy,
        owner,
        &[face],
        &crate::mesh::base_tolerance(&copy, owner).expect("the owner has a size"),
        crate::mesh::UvSource::Pcurve,
    )
    .expect("the part can be read");
    assert_eq!(meshed.failed, Vec::new(), "the face meshes");
    copy.face_meshes(face)
        .expect("the face exists")
        .kept()
        .expect("valid cache context")
        .base
        .expect("the mesh is kept at the base tolerance")
}

/// A mesh of the triangle's face.
pub(in crate::part) fn triangle_mesh() -> Arc<crate::mesh::KeptFaceMesh> {
    let Triangle { part, face, .. } = triangle();
    face_mesh(&part, face)
}

#[test]
fn dependency_edits_leave_final_loop_and_range_checks_to_explicit_validation() {
    let Triangle {
        mut part,
        face,
        edge,
        vertex,
        ..
    } = triangle();
    let curve_key = part.edge(edge).expect("triangle edge").curve.key;
    let mut operation = part.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("valid batch");
    let edge_ref = batch.edge(edge).expect("original edge");
    let start = batch.vertex(vertex).expect("original endpoint");
    let end = batch
        .add_vertex(Point3::X, TOLERANCE)
        .expect("new endpoint");
    batch
        .set_edge_ends(edge_ref, [start, end])
        .expect("valid vertex identities");
    let curve = batch.curve(curve_key).expect("original curve");
    let shorter =
        crate::geometry::Polyline::new(vec![Point3::ZERO, Point3::X]).expect("unit segment");
    batch
        .replace_free_curve(curve, Arc::new(Curve::Polyline(shorter)))
        .expect("valid geometry");
    let updated = batch
        .materialize()
        .expect("all dependent records still resolve");
    let edge = updated.edge(edge_ref).expect("replacement edge");
    let face = updated
        .changes()
        .face(face)
        .expect("valid map")
        .expect("replacement face");
    let expected = vec![
        crate::part::Issue::Range { edge },
        crate::part::Issue::Unjoined {
            face,
            r#loop: 0,
            after: 0,
        },
    ];
    assert_eq!(
        operation.part().expect("candidate").validate_structure(),
        expected
    );
    let (accepted, _) = operation
        .commit()
        .expect("low-level commit accepts the materialized graph");
    assert_eq!(accepted.validate_structure(), expected);
}

fn off_curve_validator_fixture() -> (Part, EdgeKey) {
    let mut operation = Operation::construction().expect("new fixture stream");
    let mut batch = operation.batch().expect("fixture batch");
    let start = batch.add_vertex(Point3::ZERO, TOLERANCE).expect("start");
    let end = batch.add_vertex(Point3::X, TOLERANCE).expect("end");
    let curve = batch
        .add_free_curve(Arc::new(Curve::Line(
            crate::geometry::Line::new(1.).expect("positive span"),
        )))
        .expect("line");
    let edge = batch
        .add_edge(
            curve,
            crate::geometry::Isometry::<3>::IDENTITY,
            (Umm(0.), Umm(1.)),
            [start, end],
            TOLERANCE,
        )
        .expect("valid edge");
    let wire = batch
        .add_shell_contents(ShellContents::Wire(vec![edge]))
        .expect("wire");
    batch.add_body(wire, Vec::new(), None).expect("owner");
    let result = batch.materialize().expect("valid fixture graph");
    let start = result.vertex(start).expect("start key");
    let edge = result.edge(edge).expect("edge key");
    let (mut part, _) = operation.commit().expect("valid fixture accepts");

    let vertex = Arc::new(Vertex {
        point_local: Point3::Y,
        tolerance: TOLERANCE,
        maximum: false,
    });
    *Arc::make_mut(&mut part.geometry)
        .vertices
        .get_mut(start)
        .expect("fixture start") = vertex.clone();
    Arc::make_mut(
        Arc::make_mut(&mut part.geometry)
            .edges
            .get_mut(edge)
            .expect("fixture edge"),
    )
    .ends[0] = Handle::new(start, vertex);
    (part, edge)
}

#[test]
fn validation_separates_graph_consistency_endpoint_geometry_and_closed_edge_use() {
    let (part, edge) = off_curve_validator_fixture();
    let geometry = crate::part::Issue::VertexOff {
        edge,
        end: 0,
        distance: 1.,
        allowed: 2. * TOLERANCE,
    };
    let closure = crate::part::Issue::Unpaired { edge, uses: 0 };
    let stale = crate::part::Issue::StaleShellHandle {
        shell: part.shells().next().expect("wire shell").0,
    };
    assert_eq!(part.validate_structure(), vec![stale.clone()]);
    assert_eq!(part.validate_geometry(), vec![geometry.clone()]);
    assert_eq!(part.validate_closure(), vec![closure.clone()]);
    assert_eq!(part.validate(), vec![geometry, closure, stale]);
    assert_eq!(part.validate(), part.validate());
}

#[test]
fn revision_maps_compose_from_a_helper_candidate_and_check_qualified_origins() {
    let part = Part::new().expect("new stream");
    let original = part.snapshot().expect("complete part snapshot");
    let mut operation = Operation::new(part).expect("start the edit");
    let retained = operation.snapshot().expect("unchanged snapshot");
    assert_eq!(retained.key(), original.key());
    assert!(Arc::ptr_eq(&retained.geometry, &original.geometry));
    assert!(retained.cache.get().is_none());
    assert!(!retained.holds_bounds());
    assert!(retained.cache.get().is_none());
    assert_eq!(retained.bounds(), Ok(None));
    assert!(std::ptr::eq(retained.cache(), original.cache()));
    let mut batch = operation.batch().expect("first phase");
    let vertex = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("new vertex");
    own(&mut batch, ShellContents::Point(vertex));
    let first = batch.materialize().expect("first candidate");
    let vertex = first.vertex(vertex).expect("first key");
    let snapshot = operation.snapshot().expect("explicit retained candidate");
    assert!(Arc::ptr_eq(
        &snapshot.geometry,
        &operation.part().expect("current candidate").geometry
    ));
    assert_eq!(
        snapshot.fork().expect("fork of candidate").0.origin(),
        Some(snapshot.key())
    );
    let mut helper = ChangeMap::identity(snapshot.as_ref());
    let mut batch = operation.batch().expect("second phase");
    let vertex_ref = batch.vertex(vertex).expect("current vertex");
    batch
        .set_vertex_point(vertex_ref, Point3::X)
        .expect("replacement");
    let second = batch.materialize().expect("second candidate");
    let next = second.vertex(vertex_ref).expect("second key");
    helper
        .then(second.changes())
        .expect("helper map starts at first candidate");
    assert_eq!(helper.vertex(vertex).expect("valid helper map"), Some(next));
    assert_eq!(
        snapshot.vertex(vertex).expect("retained input").point_local,
        Point3::ZERO
    );
    let input = EntityIdentity {
        part: snapshot.key(),
        key: Entity::Vertex(vertex),
    };
    assert_eq!(
        helper.convert(input).expect("qualified conversion"),
        Some(EntityIdentity {
            part: second.changes().target(),
            key: Entity::Vertex(next),
        })
    );
    let before = helper.target();
    assert_eq!(
        helper.then(first.changes()),
        Err(OperationError::UnrelatedChanges {
            expected: before,
            actual: first.changes().source(),
        })
    );
    assert_eq!(
        helper.target(),
        before,
        "failed composition does not alter the map"
    );
    let foreign = EntityIdentity {
        part: original.key(),
        key: Entity::Vertex(vertex),
    };
    assert_eq!(
        helper.convert(foreign),
        Err(OperationError::UnrelatedChanges {
            expected: snapshot.key(),
            actual: original.key(),
        })
    );
    let (mut part, _, report) = operation.commit_with_report().expect("accepts");
    assert_eq!(
        report.changed,
        Vec::<Entity>::new(),
        "a replacement of an addition is still made"
    );
    assert_eq!(report.made, part.entities().collect::<Vec<_>>());
    assert_eq!(report.revisions.target(), part.key());
    let mut operation = part.start_edit().expect("next operation");
    let mut aborted = ChangeMap::identity(&part);
    let mut batch = operation.batch().expect("removal phase");
    drop_point_shell(&mut batch, next);
    let vertex_ref = batch.vertex(next).expect("current vertex");
    batch
        .remove_vertex(vertex_ref)
        .expect("remove isolated vertex");
    let result = batch.materialize().expect("removed candidate");
    aborted.then(result.changes()).expect("composed removal");
    assert_eq!(aborted.vertex(next).expect("valid removal"), None);
    drop(operation);
    assert_eq!(aborted.vertex(next), Err(ContextError::Aborted.into()));
}

#[test]
fn releasing_mesh_levels_preserves_model_versions_and_retained_values() {
    let Triangle {
        part: original,
        vertex,
        edge,
        face,
        shell,
    } = triangle();
    let domain = original
        .face(face)
        .expect("source face")
        .domain()
        .expect("source domain");
    let mesh = face_mesh(&original, face);
    original
        .face_meshes(face)
        .expect("source face")
        .keep(crate::part::KeptSlot::Base, mesh.clone())
        .expect("valid cache context");
    let parameters = edge_plan(11.);
    original
        .edge_plans(edge)
        .expect("source edge")
        .keep(crate::part::KeptSlot::Base, parameters.clone())
        .expect("valid cache context");
    let (fork, _) = original.fork().expect("explicit cache-owning branch");
    let mut part = fork;
    let key = part.key();
    let retained_face = part
        .geometry
        .faces
        .get(face)
        .expect("the face exists")
        .clone();
    let retained_shell = part
        .geometry
        .shells
        .get(shell)
        .expect("the shell exists")
        .clone();
    assert!(Arc::ptr_eq(
        &retained_face,
        part.geometry.faces.get(face).expect("the face remains")
    ));
    assert!(Arc::ptr_eq(
        &retained_shell,
        part.geometry.shells.get(shell).expect("the shell remains")
    ));
    assert!(part.holds(crate::part::Level::FaceMesh, face));
    assert!(part.holds(crate::part::Level::EdgePoints, face));
    assert_eq!(
        part.domain_failures(&[face, face, FaceKey::null()]),
        Vec::new()
    );
    let fork_domain = |part: &Part| {
        part.face(face)
            .expect("forked face")
            .domain()
            .expect("shared domain")
    };
    assert!(Arc::ptr_eq(&domain, &fork_domain(&part)));
    part.release(crate::part::Level::FaceMesh, &[face])
        .expect("mesh maintenance");
    assert!(!part.holds(crate::part::Level::FaceMesh, face));
    assert!(Arc::ptr_eq(&domain, &fork_domain(&part)));
    part.release(crate::part::Level::EdgePoints, &[face])
        .expect("edge maintenance");
    assert!(!part.holds(crate::part::Level::EdgePoints, face));
    assert!(Arc::ptr_eq(&domain, &fork_domain(&part)));
    let kept_mesh = original
        .face_meshes(face)
        .expect("source face")
        .kept()
        .expect("valid cache context")
        .base
        .expect("the source keeps its mesh");
    assert!(Arc::ptr_eq(&mesh, &kept_mesh));
    let kept_plan = original
        .edge_plans(edge)
        .expect("source edge")
        .kept()
        .expect("valid cache context")
        .base
        .expect("the source keeps its plan");
    assert!(Arc::ptr_eq(&parameters, &kept_plan));
    assert!(original.holds(crate::part::Level::FaceMesh, face));
    assert!(original.holds(crate::part::Level::EdgePoints, face));
    assert_eq!(part.key(), key);
    assert_eq!(
        part.vertex(vertex).expect("point remains").point_local,
        Point3::ZERO
    );
    assert_eq!(
        part.edge(edge).expect("range remains").range,
        original.edge(edge).expect("source range").range
    );
    assert_eq!(
        part.edge(edge).expect("curve remains").curve.key,
        original.edge(edge).expect("source curve").curve.key
    );
    assert_eq!(
        part.face(face).expect("placement remains").placement_local,
        golf_spaces::Rigid::IDENTITY
    );
    assert_eq!(
        part.shell(shell)
            .expect("shell remains")
            .face_keys()
            .collect::<Vec<_>>(),
        vec![face]
    );
    part.face(face)
        .expect("rebound face")
        .bound_domain()
        .expect("edge bindings refresh");
    assert_eq!(part.validate_structure(), Vec::<crate::part::Issue>::new());
    assert_eq!(part.validate_geometry(), Vec::<crate::part::Issue>::new());

    let saved = part.snapshot().expect("complete part snapshot");
    let mut operation = Operation::new(part).expect("current version");
    assert_eq!(saved.domain_failures(&[face]), Vec::new());
    let mut batch = operation.batch().expect("metadata phase");
    batch
        .set_colour(Some(Colour {
            red: 1.,
            green: 0.,
            blue: 0.,
            alpha: None,
        }))
        .expect("part colour");
    batch.materialize().expect("metadata candidate");
    let (successor, _) = operation.commit().expect("commit the edit");
    assert_ne!(successor.key(), key);
    assert_eq!(saved.key(), key);
    assert_eq!(saved.colour(), None);
    assert!(Arc::ptr_eq(
        &saved
            .face(face)
            .expect("saved face")
            .domain()
            .expect("saved domain"),
        &successor
            .face(face)
            .expect("successor face")
            .domain()
            .expect("successor domain")
    ));
    assert_eq!(saved.validate_structure(), Vec::<crate::part::Issue>::new());
}

#[test]
fn placed_curve_registration_rejects_a_free_curve_or_another_support_allocation() {
    for free in [false, true] {
        let mut original = Part::new().expect("new stream");
        let mut operation = original.start_edit().expect("start the edit");
        let mut batch = operation.batch().expect("registration batch");
        let support = batch
            .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
            .expect("requested support");
        let curve = if free {
            crate::geometry::SpaceCurve::free(
                Curve::Line(crate::geometry::Line::new(1.).expect("positive span")),
                golf_spaces::Rigid::IDENTITY,
            )
        } else {
            crate::geometry::SpaceCurve::on_surface(
                Arc::new(crate::geometry::Placed::new(
                    Surface::Plane(crate::geometry::Plane),
                    golf_spaces::Rigid::IDENTITY,
                )),
                Pcurve::new(
                    Curve::Line(crate::geometry::Line::new(1.).expect("positive span")),
                    golf_spaces::Rigid::IDENTITY,
                ),
            )
            .expect("different support allocation")
        };
        assert_eq!(
            batch.add_placed_curve_with_surface(&curve, support).err(),
            Some(OperationError::MismatchedCurveSupport)
        );
        assert_eq!(
            batch.materialize().err(),
            Some(OperationError::MismatchedCurveSupport)
        );
        assert_eq!(
            operation.commit().err(),
            Some(OperationError::MismatchedCurveSupport)
        );
        assert_eq!(original.geometry.surfaces.len(), 0);
        assert!(original.start_edit().is_ok());
    }
}

#[test]
fn splitting_a_face_keeps_metadata_and_adds_the_result_to_its_shell() {
    let points = [Point3::ZERO, Point3::X, Point3::X + Point3::Y, Point3::Y];
    let colour = Some(Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    });
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("construction batch");
    let vertices = points.map(|point| batch.add_vertex(point, TOLERANCE).expect("square corner"));
    let edges = (0..4)
        .map(|i| {
            let j = (i + 1) % 4;
            let (line, placement) =
                crate::geometry::Line::between(&points[i], &points[j]).expect("distinct corners");
            let curve = batch
                .add_free_curve(Arc::new(Curve::Line(line)))
                .expect("side curve");
            batch
                .add_edge(
                    curve,
                    placement,
                    (Umm(0.), Umm(1.)),
                    [vertices[i], vertices[j]],
                    TOLERANCE,
                )
                .expect("side edge")
        })
        .collect::<Vec<_>>();
    let surface = batch
        .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
        .expect("plane");
    let face = batch
        .add_face(
            surface,
            crate::geometry::Isometry::<3>::IDENTITY,
            true,
            vec![edges.iter().map(|&edge| Coedge::new(edge, false)).collect()],
            TOLERANCE,
        )
        .expect("square face");
    batch.set_face_colour(face, colour).expect("face colour");
    batch
        .set_face_tolerance(face, TOLERANCE, true)
        .expect("face maximum");
    let shell = batch.add_shell(vec![face]).expect("face shell");
    batch.add_body(shell, vec![], None).expect("sheet body");
    let result = batch.materialize().expect("construction materializes");
    let face = result.face(face).expect("face key");
    let edges = edges
        .into_iter()
        .map(|edge| result.edge(edge).expect("edge key"))
        .collect::<Vec<_>>();
    let vertices = vertices.map(|v| result.vertex(v).expect("corner"));
    let shells = [result.shell(shell).expect("shell key")];
    let (mut original, _) = operation.commit().expect("construction accepts");
    let source_domain = original
        .face(face)
        .expect("source face")
        .domain()
        .expect("source domain");
    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("cutting batch");
    let vertices = vertices.map(|v| batch.vertex(v).expect("corner"));
    let (line, placement) =
        crate::geometry::Line::between(&points[0], &points[2]).expect("diagonal");
    let span = line.length();
    let curve = batch
        .add_free_curve(Arc::new(Curve::Line(line)))
        .expect("diagonal curve");
    let diagonal = batch
        .add_edge(
            curve,
            placement,
            (Umm(0.), Umm(span)),
            [vertices[0], vertices[2]],
            TOLERANCE,
        )
        .expect("cutting chain");
    let diagonal = batch
        .materialize()
        .expect("cutting chain")
        .edge(diagonal)
        .expect("diagonal key");
    let split = operation
        .split_face(face, 0, [3, 1], vec![Coedge::new(diagonal, false)])
        .expect("two complete triangular faces");
    assert_eq!(split.kept.version(), face.version() + 2);
    let part = operation.part().expect("materialized query phase");
    let kept = part.face(split.kept).expect("kept triangle");
    let made = part.face(split.made).expect("new triangle");
    assert_eq!(
        kept.key_loops()[0]
            .iter()
            .map(|coedge| (coedge.edge, coedge.reversed))
            .collect::<Vec<_>>(),
        vec![(edges[0], false), (edges[1], false), (diagonal, true)]
    );
    assert_eq!(
        made.key_loops()[0]
            .iter()
            .map(|coedge| (coedge.edge, coedge.reversed))
            .collect::<Vec<_>>(),
        vec![(edges[2], false), (edges[3], false), (diagonal, false)]
    );
    for (key, record) in [(split.kept, kept), (split.made, made)] {
        assert_eq!(part.own_face_colour(key), colour);
        assert!(record.maximum);
        assert_eq!(record.tolerance, TOLERANCE);
        let bound = part
            .face(key)
            .expect("the triangle exists")
            .bound_domain()
            .expect("triangle domain binds");
        assert!(!Arc::ptr_eq(&bound.domain, &source_domain));
    }
    for shell in shells {
        let next = split
            .changes
            .shell(shell)
            .expect("valid map")
            .expect("shell survives");
        assert_eq!(next.version(), shell.version() + 2);
        assert_eq!(
            part.shell(next)
                .expect("updated shell")
                .face_keys()
                .collect::<Vec<_>>(),
            vec![split.kept, split.made]
        );
    }
    assert_eq!(
        part.edge_faces(diagonal).expect("shared cut"),
        &BTreeSet::from([split.kept, split.made])
    );
    assert_eq!(part.validate_structure(), Vec::<crate::part::Issue>::new());
    assert_eq!(part.validate_geometry(), Vec::<crate::part::Issue>::new());
    let (mut part, _, report) = operation.commit_with_report().expect("split accepts");
    assert_eq!(
        report
            .sources
            .iter()
            .filter(|(entity, _)| *entity == Entity::Face(split.made))
            .copied()
            .collect::<Vec<_>>(),
        vec![(
            Entity::Face(split.made),
            EntityIdentity {
                part: original.key(),
                key: Entity::Face(face)
            }
        )]
    );
    assert_eq!(
        original.face(face).expect("source remains square").loops[0].len(),
        4
    );
    let mut operation = part.start_edit().expect("next operation");
    assert_eq!(
        operation
            .split_face(split.kept, 1, [0, 1], Vec::new())
            .err(),
        Some(crate::part::PartError::NoLoop(1).into())
    );
    assert_eq!(
        operation.commit().err(),
        Some(crate::geometry::ContextError::Failed.into())
    );
    assert!(part.start_edit().is_ok());
    let mut operation = part.start_edit().expect("merge source");
    let mut batch = operation.batch().expect("tolerance phase");
    let other = batch.face(split.made).expect("split-off face");
    let marks = [0.25, 0.75].map(|y| {
        crate::geometry::Mark::new(
            Pcurve::new(
                Curve::Line(crate::geometry::Line::new(0.1).expect("positive mark span")),
                golf_spaces::Rigid::new(golf_spaces::Isometry2::translation(0.25, y))
                    .expect("finite placement"),
            ),
            (Umm(0.), Umm(0.1)),
            TOLERANCE,
        )
        .expect("a short mark")
    });
    let kept = batch.face(split.kept).expect("retained half");
    batch
        .set_face_marks(
            kept,
            vec![crate::part::MarkInput::Made(marks[0].clone(), Vec::new())],
        )
        .expect("first mark");
    batch
        .set_face_marks(
            other,
            vec![crate::part::MarkInput::Made(marks[1].clone(), Vec::new())],
        )
        .expect("second mark");
    batch
        .raise_face_tolerance(other, 2. * TOLERANCE, crate::part::Reason::Fit)
        .expect("new fit uncertainty");
    let tolerance_result = batch.materialize().expect("tolerance propagates");
    let other = tolerance_result.face(other).expect("current other face");
    let kept = tolerance_result.face(kept).expect("current retained face");
    let keys = {
        let part = operation.part().expect("marked part");
        [part.face_mark_keys(kept), part.face_mark_keys(other)].concat()
    };
    let merged = operation
        .merge_faces(kept, other)
        .expect("merge the split back");
    assert_eq!(merged.changes.face(other).expect("removed face"), None);
    assert_eq!(
        merged.changes.edge(diagonal).expect("unused shared edge"),
        None
    );
    let (mut restored, _, report) = operation.commit_with_report().expect("merge accepts");
    let face_record = restored.face(merged.face).expect("restored square");
    assert_eq!(restored.own_face_colour(merged.face), colour);
    assert_eq!(
        restored.face_marks(merged.face).collect::<Vec<_>>(),
        keys.iter().copied().zip(&marks).collect::<Vec<_>>()
    );
    assert_eq!(face_record.tolerance, 2. * TOLERANCE);
    assert!(face_record.maximum);
    assert_eq!(
        face_record.key_loops()[0]
            .iter()
            .map(|coedge| coedge.edge)
            .collect::<Vec<_>>(),
        edges
    );
    face_record.bound_domain().expect("restored square domain");
    assert_eq!(restored.geometry.faces.len(), 1);
    assert_eq!(restored.geometry.edges.len(), 4);
    assert_eq!(restored.geometry.vertices.len(), 4);
    assert_eq!(
        restored
            .face_shells(merged.face)
            .expect("shell membership")
            .len(),
        1
    );
    restored.geometry.shells.iter().for_each(|(_, shell)| {
        assert_eq!(shell.face_keys().collect::<Vec<_>>(), vec![merged.face]);
    });
    assert_eq!(
        restored.validate_structure(),
        Vec::<crate::part::Issue>::new()
    );
    assert_eq!(
        restored.validate_geometry(),
        Vec::<crate::part::Issue>::new()
    );
    let mut origins = [split.kept, split.made]
        .map(|face| EntityIdentity {
            part: part.key(),
            key: Entity::Face(face),
        })
        .to_vec();
    origins.sort();
    let reported = report
        .sources
        .iter()
        .filter_map(|(entity, source)| (*entity == Entity::Face(merged.face)).then_some(*source))
        .collect::<Vec<_>>();
    assert_eq!(reported, origins);
    assert_eq!(
        report
            .tolerances
            .iter()
            .map(|event| event.reason)
            .collect::<Vec<_>>(),
        vec![
            Some(crate::part::Reason::Fit),
            Some(crate::part::Reason::Merge)
        ]
    );
    let mut operation = restored.start_edit().expect("next operation");
    assert_eq!(
        operation.merge_faces(merged.face, merged.face).err(),
        Some(OperationError::RecordAt {
            part: restored.key(),
            source: crate::part::PartError::Unmergeable(merged.face, merged.face)
        })
    );
    assert_eq!(
        operation.commit().err(),
        Some(crate::geometry::ContextError::Failed.into())
    );
    assert!(Operation::new(restored).is_ok());
}

#[test]
fn splitting_an_edge_rebuilds_both_loop_directions_and_their_shell_once() {
    let shape = Arc::new(Curve::Polyline(
        crate::geometry::Polyline::new(vec![Point3::ZERO, Point3::X, Point3::Y, Point3::ZERO])
            .expect("closed triangle"),
    ));
    let span = shape.span();
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("construction batch");
    let vertex = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("closed edge endpoint");
    let curve = batch.add_free_curve(shape).expect("triangle curve");
    let edge = batch
        .add_edge(
            curve,
            crate::geometry::Isometry::<3>::IDENTITY,
            (Umm(0.), Umm(span)),
            [vertex, vertex],
            TOLERANCE,
        )
        .expect("closed edge");
    batch
        .set_edge_tolerance(edge, TOLERANCE, true)
        .expect("maximum flag");
    let surface = batch
        .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
        .expect("plane");
    let faces = [false, true].map(|reversed| {
        batch
            .add_face(
                surface,
                crate::geometry::Isometry::<3>::IDENTITY,
                !reversed,
                vec![vec![Coedge::new(edge, reversed)]],
                TOLERANCE,
            )
            .expect("oriented face")
    });
    let shell = batch.add_shell(faces.to_vec()).expect("shell");
    batch
        .add_body(shell, Vec::new(), None)
        .expect("shell owner");
    let result = batch.materialize().expect("construction materializes");
    let edge = result.edge(edge).expect("edge key");
    let faces = faces.map(|face| result.face(face).expect("face key"));
    let shell = result.shell(shell).expect("shell key");
    let (mut original, _) = operation.commit().expect("construction accepts");
    let source_domains = faces.map(|face| {
        original
            .face(face)
            .expect("source face")
            .domain()
            .expect("source domain")
    });
    let mut operation = original.start_edit().expect("start the edit");
    let split = operation
        .split_edge(edge, Umm(0.5 * span))
        .expect("split and propagate");
    assert_eq!(split.before.index(), edge.index());
    assert_eq!(split.before.version(), edge.version() + 2);
    let part = operation.part().expect("materialized split");
    assert_indexes(part);
    let before = part.edge(split.before).expect("first piece");
    let after = part.edge(split.after).expect("second piece");
    assert_eq!(before.range, (Umm(0.), Umm(0.5 * span)));
    assert_eq!(after.range, (Umm(0.5 * span), Umm(span)));
    assert_eq!(before.ends()[1], split.vertex);
    assert_eq!(after.ends()[0], split.vertex);
    assert!(before.maximum && after.maximum);
    for (index, &face) in faces.iter().enumerate() {
        let next = split
            .changes
            .face(face)
            .expect("valid map")
            .expect("face survives");
        assert_eq!(next.index(), face.index());
        assert_eq!(next.version(), face.version() + 2);
        let record = part.face(next).expect("rebuilt face");
        let keys = record.key_loops()[0]
            .iter()
            .map(|coedge| (coedge.edge, coedge.reversed))
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            match index {
                0 => vec![(split.before, false), (split.after, false)],
                _ => vec![(split.after, true), (split.before, true)],
            }
        );
        let bound = part
            .face(next)
            .expect("the split face exists")
            .bound_domain()
            .expect("split domain binds to both pieces");
        assert!(!Arc::ptr_eq(&bound.domain, &source_domains[index]));
    }
    let next_shell = split
        .changes
        .shell(shell)
        .expect("valid map")
        .expect("shell survives");
    assert_eq!(next_shell.version(), shell.version() + 2);
    assert_eq!(part.validate(), Vec::<crate::part::Issue>::new());
    let second = operation
        .split_edge(split.before, Umm(0.25 * span))
        .expect("next dependent split");
    let (mut part, changes, report) = operation.commit_with_report().expect("splits accept once");
    assert_indexes(&part);
    assert_eq!(
        changes.edge(edge).expect("composed map"),
        Some(second.before)
    );
    assert_eq!(part.validate(), Vec::<crate::part::Issue>::new());
    assert_eq!(
        original.edge(edge).expect("source remains whole").range,
        (Umm(0.), Umm(span))
    );
    let origin = EntityIdentity {
        part: original.key(),
        key: Entity::Edge(edge),
    };
    assert_eq!(
        report
            .sources
            .iter()
            .filter(|(entity, _)| *entity == Entity::Edge(second.after))
            .copied()
            .collect::<Vec<_>>(),
        vec![(Entity::Edge(second.after), origin)]
    );
    assert_eq!(
        report
            .sources
            .iter()
            .filter(|(entity, _)| *entity == Entity::Vertex(second.vertex))
            .copied()
            .collect::<Vec<_>>(),
        vec![(Entity::Vertex(second.vertex), origin)]
    );
    let mut operation = part.start_edit().expect("next operation");
    assert_eq!(
        operation.split_edge(second.before, Umm(0.)).err(),
        Some(
            crate::part::PartError::SplitPoint {
                at: 0.,
                from: 0.,
                to: 0.25 * span
            }
            .into()
        )
    );
    assert_eq!(
        operation.commit().err(),
        Some(crate::geometry::ContextError::Failed.into())
    );
    assert!(
        part.start_edit().is_ok(),
        "bad split releases the accepted source"
    );
    let whole = original.edge(edge).expect("original edge");
    let curve = whole.curve_data().placed(whole.placement_local);
    let mut operation = part.start_edit().expect("join source");
    let joined = operation
        .join_edges(
            second.before,
            second.after,
            second.vertex,
            &curve,
            (Umm(0.), Umm(0.5 * span)),
            |_, _| None,
        )
        .expect("join the second split back");
    assert_indexes(operation.part().expect("first join installed"));
    assert_eq!(
        joined.changes.edge(second.before).expect("first removal"),
        None
    );
    assert_eq!(
        joined.changes.edge(second.after).expect("second removal"),
        None
    );
    assert_eq!(
        joined.changes.vertex(second.vertex).expect("joint removal"),
        None
    );
    assert_eq!(
        operation.part().expect("joined query phase").validate(),
        Vec::<crate::part::Issue>::new()
    );
    let restored = operation
        .join_edges(
            joined.edge,
            split.after,
            split.vertex,
            &curve,
            (Umm(0.), Umm(span)),
            |_, _| None,
        )
        .expect("join the first split back");
    let (restored_part, _, report) = operation.commit_with_report().expect("joins accept once");
    assert_indexes(&restored_part);
    assert_eq!(restored_part.geometry.edges.len(), 1);
    assert_eq!(restored_part.geometry.vertices.len(), 1);
    assert_eq!(
        restored_part
            .edge(restored.edge)
            .expect("restored edge")
            .range,
        (Umm(0.), Umm(span))
    );
    assert!(
        restored_part
            .edge(restored.edge)
            .expect("restored edge")
            .maximum
    );
    assert_eq!(restored_part.validate(), Vec::<crate::part::Issue>::new());
    let mut sources = [second.before, second.after, split.after]
        .map(|edge| EntityIdentity {
            part: part.key(),
            key: Entity::Edge(edge),
        })
        .to_vec();
    sources.sort();
    let reported = report
        .sources
        .iter()
        .filter_map(|(entity, source)| (*entity == Entity::Edge(restored.edge)).then_some(*source))
        .collect::<Vec<_>>();
    assert_eq!(reported, sources);
}

#[test]
fn an_unsupported_reflection_aborts_earlier_successful_candidates() {
    let facets =
        golf_facets::FacetBody::new(vec![Point3::ZERO, Point3::X, Point3::Y], vec![[0, 1, 2]])
            .expect("triangle indexes its points");
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("construction batch");
    let surface = batch
        .add_surface(Arc::new(Surface::Mesh(Arc::new(
            crate::geometry::MeshPatch::new(facets),
        ))))
        .expect("mesh surface");
    let face = batch
        .add_face(
            surface,
            crate::geometry::Isometry::<3>::IDENTITY,
            true,
            Vec::new(),
            TOLERANCE,
        )
        .expect("mesh face");
    own(&mut batch, ShellContents::Faces(vec![face]));
    let result = batch.materialize().expect("construction materializes");
    let face = result.face(face).expect("face key");
    let (mut original, _) = operation.commit().expect("construction accepts");
    let mut operation = original.start_edit().expect("start the edit");
    operation
        .move_by(&crate::geometry::Isometry::<3>::translation(1., 0., 0.))
        .expect("earlier successful candidate");
    let candidate = operation.part().expect("query phase").context().clone();
    let mirror = crate::geometry::Mirror::new(Point3::ZERO, Point3::X).expect("unit normal");
    assert_eq!(
        operation.mirror_by(&mirror).err(),
        Some(
            crate::part::PartError::Geometry(crate::geometry::GeometryError::UnsupportedSurface,)
                .into()
        )
    );
    assert_eq!(operation.commit().err(), Some(ContextError::Failed.into()));
    assert!(!candidate.is_valid());
    assert_eq!(
        original
            .face(face)
            .expect("accepted face remains")
            .placement_local,
        golf_spaces::Rigid::IDENTITY
    );
    assert!(
        Operation::new(original).is_ok(),
        "the original part remains editable"
    );
}

#[test]
fn reflections_replace_supported_and_free_geometry_and_prune_only_unused_geometry() {
    const RETAINED_DEPTH: u8 = 4;
    const ROUNDING: f64 = 1e-12;
    for supported in [false, true] {
        let pcurve = Arc::new(Pcurve::new(
            Curve::Polyline(
                crate::geometry::Polyline::new(vec![
                    golf_spaces::Point2::X,
                    2. * golf_spaces::Point2::X,
                    golf_spaces::Point2::X + golf_spaces::Point2::Y,
                    golf_spaces::Point2::X,
                ])
                .expect("closed triangle"),
            ),
            golf_spaces::Rigid::IDENTITY,
        ));
        let mut operation = Operation::construction().expect("new stream");
        let mut batch = operation.batch().expect("construction batch");
        let surface = batch
            .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
            .expect("plane");
        let unused_surface = batch
            .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
            .expect("unused plane");
        let unused_curve = batch
            .add_surface_curve(unused_surface, pcurve.clone())
            .expect("unused supported curve");
        let vertex = batch.add_vertex(Point3::X, TOLERANCE).expect("loop start");
        let orphan = batch
            .add_vertex(Point3::Z, TOLERANCE)
            .expect("unconnected vertex remains");
        let curve = if supported {
            batch
                .add_surface_curve_at_depth(surface, pcurve.clone(), RETAINED_DEPTH)
                .expect("supported triangle")
        } else {
            batch
                .add_free_curve(Arc::new(Curve::Polyline(
                    crate::geometry::Polyline::new(vec![
                        Point3::X,
                        2. * Point3::X,
                        Point3::X + Point3::Y,
                        Point3::X,
                    ])
                    .expect("closed free triangle"),
                )))
                .expect("free triangle")
        };
        let edge = batch
            .add_edge(
                curve,
                crate::geometry::Isometry::<3>::IDENTITY,
                (Umm(0.), Umm(pcurve.span())),
                [vertex, vertex],
                TOLERANCE,
            )
            .expect("closed edge");
        let face = batch
            .add_face(
                surface,
                crate::geometry::Isometry::<3>::IDENTITY,
                true,
                vec![vec![
                    Coedge::new(edge, false).with_pcurve(Some(pcurve.clone())),
                ]],
                TOLERANCE,
            )
            .expect("face");
        own(&mut batch, ShellContents::Faces(vec![face]));
        own(&mut batch, ShellContents::Point(orphan));
        let result = batch.materialize().expect("construction materializes");
        let unused_surface = result.surface(unused_surface).expect("unused surface key");
        let unused_curve = result.curve(unused_curve).expect("unused curve key");
        let edge = result.edge(edge).expect("edge key");
        let face = result.face(face).expect("face key");
        let orphan = result.vertex(orphan).expect("orphan key");
        let (original, _) = operation.commit().expect("construction accepts");
        let live_original = original;
        let original = live_original.snapshot().expect("complete part snapshot");
        let original_face = original.face(face).expect("source face");
        original_face.bound_domain().expect("warm source domain");
        original
            .edge_plans(edge)
            .expect("source edge")
            .keep(crate::part::KeptSlot::Base, edge_plan(1.))
            .expect("valid cache context");
        let mirror = crate::geometry::Mirror::new(Point3::ZERO, Point3::X).expect("unit normal");
        let mut part = live_original;
        let (_, changes) = part
            .edit(|op| op.mirror_by(&mirror))
            .expect("explicit support replacement");
        let next_edge = changes
            .edge(edge)
            .expect("valid map")
            .expect("surviving edge");
        let next_face = changes
            .face(face)
            .expect("valid map")
            .expect("surviving face");
        assert_eq!(
            changes.surface(unused_surface).expect("valid removal"),
            None
        );
        assert_eq!(changes.curve(unused_curve).expect("valid removal"), None);
        assert_eq!(
            changes.vertex(orphan).expect("valid unchanged point"),
            Some(orphan)
        );
        assert_eq!(
            part.vertex(orphan).expect("retained orphan").point_local,
            Point3::Z
        );
        assert_eq!(part.geometry.curves.len(), 1);
        assert_eq!(part.geometry.surfaces.len(), 1);
        let edge_record = part.edge(next_edge).expect("reflected edge");
        assert!(
            part.edge_plans(next_edge)
                .expect("reflected cache")
                .kept()
                .expect("valid cache context")
                .is_empty()
        );
        for parameter in [Umm(0.), Umm(0.5 * pcurve.span()), Umm(pcurve.span())] {
            let expected = mirror.point(
                original
                    .edge(edge)
                    .expect("source edge")
                    .curve_local()
                    .point(parameter),
            );
            assert!((edge_record.curve_local().point(parameter) - expected).length() <= ROUNDING);
        }
        assert_eq!(
            edge_record.vertex_positions_local(),
            [-Point3::X, -Point3::X]
        );
        assert_eq!(
            edge_record.curve_data().depth(),
            if supported { RETAINED_DEPTH } else { 0 }
        );
        let reflected = part.face(next_face).expect("reflected face");
        assert_eq!(reflected.key_loops()[0][0].edge, next_edge);
        assert!(reflected.key_loops()[0][0].reversed);
        reflected
            .bound_domain()
            .expect("recomputed mirrored domain binds");
        assert!(!Arc::ptr_eq(
            &(original_face.domain().expect("source domain")),
            &(reflected.domain().expect("new domain"))
        ));
        assert_eq!(part.validate_structure(), Vec::<crate::part::Issue>::new());
        assert_eq!(part.validate_geometry(), Vec::<crate::part::Issue>::new());
        assert_eq!(original.geometry.curves.len(), 2);
        assert_eq!(original.geometry.surfaces.len(), 2);
    }
}

#[test]
fn failed_edits_recover_the_receiver_and_retained_snapshots_fork_independently() {
    #[derive(Debug, PartialEq, thiserror::Error)]
    enum Refusal {
        #[error(transparent)]
        Operation(#[from] OperationError),
        #[error("the query refused the candidate")]
        Query,
    }
    let original = Part::new().expect("new stream");
    let mut part = original;
    let original = part.snapshot().expect("complete part snapshot");
    let (vertex, changes) = part
        .edit(|operation| -> Result<_, Refusal> {
            let mut batch = operation.batch()?;
            let vertex = batch.add_vertex(Point3::X, TOLERANCE)?;
            own(&mut batch, ShellContents::Point(vertex));
            let result = batch.materialize()?;
            Ok(result.vertex(vertex)?)
        })
        .expect("complete construction succeeds");
    assert_eq!(changes.target.key(), part.key());
    assert_eq!(original.geometry.vertices.len(), 0);
    let mut candidate_context = None;
    let result = part.edit(|operation| -> Result<(), Refusal> {
        let mut batch = operation.batch()?;
        let vertex_ref = batch.vertex(vertex)?;
        batch.set_vertex_point(vertex_ref, Point3::Y)?;
        batch.materialize()?;
        candidate_context = Some(operation.part()?.context().clone());
        assert_eq!(
            operation
                .part()?
                .vertices()
                .next()
                .map(|(_, record)| record.point_local),
            Some(Point3::Y)
        );
        Err(Refusal::Query)
    });
    assert_eq!(result.err(), Some(Refusal::Query));
    assert!(
        !candidate_context
            .expect("query observed a candidate")
            .is_valid()
    );
    assert_eq!(
        part.vertex(vertex)
            .expect("accepted vertex remains")
            .point_local,
        Point3::X
    );
    let movement = crate::geometry::Isometry::<3>::translation(0., 1., 0.);
    let mut moved = part;
    let part = moved.snapshot().expect("complete part snapshot");
    let (_, revisions) = moved
        .edit(|op| op.move_by(&movement))
        .expect("edit the original after failure");
    let next_vertex = revisions
        .vertex(vertex)
        .expect("valid map")
        .expect("survives");
    assert_eq!(
        moved
            .vertex_query(next_vertex)
            .expect("moved vertex")
            .point()
            .expect("owned vertex")
            .raw(),
        Point3::X + Point3::Y
    );
    let (fork, _) = part.fork().expect("explicit fork of retained snapshot");
    let mut moved_fork = fork;
    let (_, _) = moved_fork
        .edit(|op| op.move_by(&movement))
        .expect("independent stream");
    assert_eq!(
        moved_fork
            .vertex_query(next_vertex)
            .expect("fork vertex")
            .point()
            .expect("owned vertex")
            .raw(),
        Point3::X + Point3::Y
    );
    assert_ne!(moved_fork.key(), moved.key());
}

#[test]
fn rigid_moves_share_local_records_domains_and_bounds() {
    const ROUNDING: f64 = 1e-12;
    for warm in [false, true] {
        let Triangle {
            part: original,
            vertex,
            edge,
            face,
            ..
        } = triangle();
        let live_original = original;
        let original = live_original.snapshot().expect("complete part snapshot");
        let original_face = original.face(face).expect("source face");
        assert_eq!(
            original_face.edges().expect("valid face edges").as_slice(),
            &[edge]
        );
        let parameters = edge_plan(1.);
        original
            .edge_plans(edge)
            .expect("source cache")
            .keep(crate::part::KeptSlot::Base, parameters.clone())
            .expect("valid cache context");
        if warm {
            original_face.bound_domain().expect("warm source bindings");
            original_face
                .bounds_local()
                .expect("warm source world bounds");
            original
                .edge(edge)
                .expect("source cache binding")
                .bounds_local()
                .expect("source context is valid")
                .expect("warm source edge bounds");
        }
        let source_domain = original_face
            .domain()
            .expect("the source domain is made on install");
        let movement = crate::geometry::Isometry::<3>::translation(2., 3., 4.);
        let mut operation = Operation::new(live_original).expect("start the edit");
        let first = operation.move_by(&movement).expect("first move");
        let first_face = first
            .changes()
            .face(face)
            .expect("valid map")
            .expect("face survives");
        let first_edge = first
            .changes()
            .edge(edge)
            .expect("valid map")
            .expect("edge survives");
        let current = operation.part().expect("materialized query phase");
        let moved = current.face(first_face).expect("moved face");
        let first_domain = moved.domain().expect("the moved domain computes");
        assert!(Arc::ptr_eq(&source_domain, &first_domain));
        assert_eq!(first_face, face);
        assert_eq!(first_edge, edge);
        let source_bounds = original_face.bounds_local().expect("source bounds");
        assert_eq!(moved.bounds_local().expect("local bounds"), source_bounds);
        let bounds = moved.bounds().expect("placed bounds").raw();
        let shift = Point3::new(2., 3., 4.);
        assert!((bounds.min - source_bounds.min - shift).length() <= ROUNDING);
        assert!((bounds.max - source_bounds.max - shift).length() <= ROUNDING);
        assert_eq!(
            moved.edges().expect("valid face edges").as_slice(),
            &[first_edge]
        );
        let bindings = moved
            .bound_domain()
            .expect("old domain IDs bind to current records");
        assert_eq!(
            bindings.bindings.edges[&crate::geometry::edge_id(edge)].key,
            first_edge
        );
        assert_eq!(
            bindings
                .vertex(crate::geometry::vertex_id(vertex))
                .expect("moved vertex")
                .point_local,
            Point3::ZERO
        );
        assert!(Arc::ptr_eq(
            &parameters,
            &current
                .edge_plans(first_edge)
                .expect("moved edge")
                .kept()
                .expect("valid cache context")
                .base
                .expect("the moved edge keeps its plan")
        ));
        assert_eq!(
            current.validate_structure(),
            Vec::<crate::part::Issue>::new()
        );
        assert_eq!(
            current.validate_geometry(),
            Vec::<crate::part::Issue>::new()
        );
        let second = operation.move_by(&movement).expect("second move");
        let last_face = second
            .changes()
            .face(first_face)
            .expect("valid map")
            .expect("face survives");
        let (mut part, changes) = operation.commit().expect("moves accept once");
        assert_eq!(changes.face(face).expect("composed map"), Some(last_face));
        let moved = part.face(last_face).expect("twice moved face");
        assert!(Arc::ptr_eq(
            &first_domain,
            &moved
                .domain()
                .expect("the completed domain transfers again")
        ));
        let bindings = moved
            .bound_domain()
            .expect("domain aliases compose across moves");
        assert_eq!(
            bindings
                .vertex(crate::geometry::vertex_id(vertex))
                .expect("twice moved vertex")
                .point_local,
            Point3::ZERO
        );
        let next_vertex = changes
            .vertex(vertex)
            .expect("valid mapping")
            .expect("vertex survives");
        assert_eq!(
            bindings
                .vertex(crate::geometry::vertex_id(vertex))
                .map(|record| record.point_local)
                .ok(),
            part.vertex(next_vertex)
                .map(|record| record.point_local)
                .ok()
        );
        let mut identity = part.start_edit().expect("start the edit");
        let unchanged = identity
            .move_by(&crate::geometry::Isometry::<3>::IDENTITY)
            .expect("identity move");
        assert_eq!(
            unchanged
                .changes()
                .face(last_face)
                .expect("identity mapping"),
            Some(last_face)
        );
        let (same, _) = identity.commit().expect("identity accepts");
        assert_eq!(same.key(), part.key());
        assert_eq!(part.validate_structure(), Vec::<crate::part::Issue>::new());
        assert_eq!(part.validate_geometry(), Vec::<crate::part::Issue>::new());
        assert_eq!(
            original.vertex(vertex).expect("source vertex").point_local,
            Point3::ZERO
        );
    }
}

#[test]
fn supported_curves_preserve_explicit_depth_in_registration_and_replacement() {
    const RETAINED_DEPTH: u8 = 4;
    let plane = Arc::new(Surface::Plane(crate::geometry::Plane));
    let pcurve = Arc::new(Pcurve::new(
        Curve::Line(crate::geometry::Line::new(1.).expect("positive span")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("construction batch");
    let surface = batch.add_surface(plane.clone()).expect("plane");
    let derived = batch
        .add_surface_curve(surface, pcurve.clone())
        .expect("derived depth");
    let retained = batch
        .add_surface_curve_at_depth(surface, pcurve.clone(), RETAINED_DEPTH)
        .expect("retained depth");
    let same = batch
        .add_surface_curve_at_depth(surface, pcurve.clone(), RETAINED_DEPTH)
        .expect("same explicit identity");
    let placement =
        golf_spaces::Rigid::new(crate::geometry::Isometry::<3>::translation(2., 3., 4.))
            .expect("finite placement");
    let placed = crate::geometry::SpaceCurve::on_surface_at_depth(
        Arc::new(crate::geometry::Placed::from_storage(
            plane.clone(),
            placement,
        )),
        pcurve.clone(),
        RETAINED_DEPTH,
    )
    .expect("zero-origin pcurve");
    let (placed_ref, returned_placement) = batch
        .add_placed_curve(&placed)
        .expect("register existing placed curve");
    let (explicit_ref, explicit_placement) = batch
        .add_placed_curve_with_surface(&placed, surface)
        .expect("explicit shared support");
    assert_eq!(returned_placement, placement);
    assert_eq!(explicit_placement, placement);
    let result = batch.materialize().expect("curve construction");
    assert_eq!(
        result.curve(placed_ref).expect("placed key"),
        result.curve(retained).expect("retained key")
    );
    assert_eq!(
        result.curve(explicit_ref).expect("explicit support key"),
        result.curve(retained).expect("retained key")
    );
    let surface = result.surface(surface).expect("surface key");
    let derived = result.curve(derived).expect("derived key");
    let retained = result.curve(retained).expect("retained key");
    assert_ne!(derived, retained);
    assert_eq!(result.curve(same).expect("reused key"), retained);
    let (mut original, _) = operation.commit().expect("construction accepts");
    assert_eq!(original.curve(derived).expect("derived curve").depth(), 1);
    assert_eq!(
        original.curve(retained).expect("retained curve").depth(),
        RETAINED_DEPTH
    );

    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("replacement batch");
    let support = batch.surface(surface).expect("support");
    let default_curve = batch.curve(derived).expect("default curve");
    let retained_curve = batch.curve(retained).expect("retained curve");
    batch
        .replace_surface(support, plane)
        .expect("explicit support replacement");
    batch
        .replace_surface_curve(default_curve, support, pcurve.clone())
        .expect("default replacement");
    batch
        .replace_surface_curve_at_depth(retained_curve, support, pcurve.clone(), RETAINED_DEPTH)
        .expect("preserved depth replacement");
    let same = batch
        .add_surface_curve_at_depth(support, pcurve.clone(), RETAINED_DEPTH)
        .expect("reuses staged replacement");
    let result = batch.materialize().expect("explicit support handling");
    let retained_next = result.curve(retained_curve).expect("retained replacement");
    assert_eq!(
        result.curve(same).expect("same replacement key"),
        retained_next
    );
    let (mut part, _) = operation.commit().expect("replacement accepts");
    assert_indexes(&part);
    assert_eq!(
        part.curve(retained_next).expect("new curve").depth(),
        RETAINED_DEPTH
    );
    assert_eq!(part.validate_structure(), Vec::<crate::part::Issue>::new());
    assert_eq!(
        original.curve(retained).expect("snapshot curve").depth(),
        RETAINED_DEPTH
    );

    let mut operation = part.start_edit().expect("next edit");
    let mut batch = operation.batch().expect("invalid command batch");
    let support = batch
        .surface(
            part.curve(retained_next)
                .expect("curve")
                .supporting_surface()
                .expect("supported curve"),
        )
        .expect("current support");
    let depth = crate::geometry::MAX_DEPTH + 1;
    let error = OperationError::Record(crate::part::PartError::Geometry(
        crate::geometry::GeometryError::Depth(depth),
    ));
    assert_eq!(
        batch
            .add_surface_curve_at_depth(support, pcurve, depth)
            .err(),
        Some(error.clone())
    );
    drop(batch);
    assert_eq!(operation.commit().err(), Some(error));
    assert!(Operation::new(part).is_ok(), "failure releases the stream");
}

#[test]
fn geometry_registration_shares_arcs_within_and_between_batches_without_merging_equal_shapes() {
    let plane = Arc::new(Surface::Plane(crate::geometry::Plane));
    let line = Arc::new(Curve::Line(
        crate::geometry::Line::new(1.).expect("positive span"),
    ));
    let pcurve = Arc::new(Pcurve::new(
        Curve::Line(crate::geometry::Line::new(1.).expect("positive span")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("construction batch");
    let surface = batch.add_surface(plane.clone()).expect("surface");
    let same_surface = batch.add_surface(plane.clone()).expect("same Arc");
    let other_surface = batch
        .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
        .expect("equal separate shape");
    let free = batch.add_free_curve(line.clone()).expect("free curve");
    let same_free = batch.add_free_curve(line.clone()).expect("same curve Arc");
    let other_free = batch
        .add_free_curve(Arc::new(Curve::Line(
            crate::geometry::Line::new(1.).expect("positive span"),
        )))
        .expect("equal separate curve");
    let supported = batch
        .add_surface_curve(surface, pcurve.clone())
        .expect("supported curve");
    let same_supported = batch
        .add_surface_curve(surface, pcurve.clone())
        .expect("same support and pcurve");
    let other_support = batch
        .add_surface_curve(other_surface, pcurve.clone())
        .expect("different support record");
    let other_pcurve = batch
        .add_surface_curve(surface, Arc::new(pcurve.as_ref().clone()))
        .expect("equal separate pcurve");
    let result = batch.materialize().expect("registered construction");
    let surface = result.surface(surface).expect("surface key");
    let free = result.curve(free).expect("free key");
    let supported = result.curve(supported).expect("supported key");
    assert_eq!(
        result.surface(same_surface).expect("same surface key"),
        surface
    );
    assert_ne!(
        result.surface(other_surface).expect("other surface key"),
        surface
    );
    assert_eq!(result.curve(same_free).expect("same free key"), free);
    assert_ne!(result.curve(other_free).expect("other free key"), free);
    assert_eq!(
        result.curve(same_supported).expect("same supported key"),
        supported
    );
    assert_ne!(
        result.curve(other_support).expect("different support key"),
        supported
    );
    assert_ne!(
        result.curve(other_pcurve).expect("different pcurve key"),
        supported
    );
    let (original, _) = operation.commit().expect("construction accepts");
    assert_eq!(original.geometry.surfaces.len(), 2);
    assert_eq!(original.geometry.curves.len(), 5);

    let part = original;
    let original = part.snapshot().expect("complete part snapshot");
    let mut operation = Operation::new(part).expect("start the edit");
    let mut batch = operation.batch().expect("registration batch");
    let surface_ref = batch.add_surface(plane).expect("already stored surface");
    let free_ref = batch
        .add_free_curve(line.clone())
        .expect("already stored free curve");
    let supported_ref = batch
        .add_surface_curve(surface_ref, pcurve)
        .expect("already stored supported curve");
    let result = batch.materialize().expect("no new records required");
    assert_eq!(result.surface(surface_ref).expect("surface key"), surface);
    assert_eq!(result.curve(free_ref).expect("free key"), free);
    assert_eq!(
        result.curve(supported_ref).expect("supported key"),
        supported
    );
    let (mut part, _) = operation.commit().expect("registration accepts");
    assert!(Arc::ptr_eq(
        &part.derived().expect("valid derived tables").registration,
        &original
            .derived()
            .expect("valid derived tables")
            .registration
    ));
    assert_eq!(part.geometry.curves.len(), 5);

    let mut operation = part.start_edit().expect("next edit");
    let mut batch = operation.batch().expect("replacement batch");
    let free_ref = batch.curve(free).expect("stored free curve");
    batch
        .replace_free_curve(
            free_ref,
            Arc::new(Curve::Line(
                crate::geometry::Line::new(2.).expect("positive span"),
            )),
        )
        .expect("replace shape");
    let restored = batch
        .add_free_curve(line.clone())
        .expect("old Arc becomes a separate record");
    let same_restored = batch
        .add_free_curve(line)
        .expect("deduplicate staged old Arc");
    let result = batch.materialize().expect("replacement and addition");
    let changed = result.curve(free_ref).expect("replacement key");
    let restored = result.curve(restored).expect("restored shape key");
    assert_eq!(
        result.curve(same_restored).expect("same restored key"),
        restored
    );
    assert_ne!(changed, restored);
    let (changed_part, _) = operation.commit().expect("replacement accepts");
    assert_eq!(changed_part.curve(changed).expect("new curve").span(), 2.);
    assert_eq!(changed_part.curve(restored).expect("old shape").span(), 1.);
    assert_eq!(part.curve(free).expect("retained curve").span(), 1.);
    assert!(!Arc::ptr_eq(
        &changed_part
            .derived()
            .expect("valid derived tables")
            .registration,
        &part.derived().expect("valid derived tables").registration
    ));
}

#[test]
fn registration_does_not_reuse_unmigrated_curves_on_a_replaced_surface() {
    let plane = Arc::new(Surface::Plane(crate::geometry::Plane));
    let pcurve = Arc::new(Pcurve::new(
        Curve::Line(crate::geometry::Line::new(1.).expect("positive span")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("construction batch");
    let surface = batch.add_surface(plane.clone()).expect("surface");
    let curve = batch
        .add_surface_curve(surface, pcurve.clone())
        .expect("supported curve");
    let result = batch.materialize().expect("construction");
    let surface = result.surface(surface).expect("surface key");
    let curve = result.curve(curve).expect("curve key");
    let (mut original, _) = operation.commit().expect("construction accepts");
    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("replacement batch");
    let surface_ref = batch.surface(surface).expect("surface exists");
    batch
        .replace_surface(surface_ref, plane)
        .expect("replacement even with same Arc");
    let replacement = batch
        .add_surface_curve(surface_ref, pcurve)
        .expect("new curve on replacement support");
    let old = batch
        .curve(curve)
        .expect("old curve still needs explicit handling");
    batch.remove_curve(old).expect("explicit removal");
    let result = batch.materialize().expect("complete explicit handling");
    let new_surface = result.surface(surface_ref).expect("replacement surface");
    let new_curve = result
        .curve(replacement)
        .expect("new curve survives old removal");
    assert_ne!(new_surface, surface);
    assert_ne!(new_curve, curve);
    let (part, _) = operation.commit().expect("replacement accepts");
    assert_indexes(&part);
    assert_eq!(
        part.curve(new_curve)
            .expect("new curve")
            .supporting_surface(),
        Some(new_surface)
    );
    assert_eq!(part.geometry.curves.len(), 1);
    assert_eq!(
        original
            .curve(curve)
            .expect("retained source")
            .supporting_surface(),
        Some(surface)
    );
}

#[test]
fn staged_curve_registration_tracks_support_replacement_and_deletion() {
    let plane = Arc::new(Surface::Plane(crate::geometry::Plane));
    let pcurve = Arc::new(Pcurve::new(
        Curve::Line(crate::geometry::Line::new(1.).expect("positive span")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("construction batch");
    let surface = batch.add_surface(plane.clone()).expect("surface");
    let curve = batch
        .add_surface_curve(surface, pcurve.clone())
        .expect("supported draft");
    batch
        .replace_surface(
            surface,
            Arc::new(Surface::Cylinder(
                crate::geometry::Cylinder::new(2.).expect("positive radius"),
            )),
        )
        .expect("change staged support");
    let duplicate = batch
        .add_surface_curve(surface, pcurve.clone())
        .expect("same final support inputs");
    let result = batch.materialize().expect("construction on final support");
    let curve = result.curve(curve).expect("curve key");
    assert_eq!(result.curve(duplicate).expect("duplicate key"), curve);
    let surface = result.surface(surface).expect("surface key");
    assert_eq!(
        operation.part().expect("query phase").geometry.curves.len(),
        1
    );

    let mut batch = operation.batch().expect("remove and add batch");
    let old_surface = batch.surface(surface).expect("surface exists");
    let old_curve = batch.curve(curve).expect("curve exists");
    batch.remove_surface(old_surface).expect("remove support");
    batch
        .remove_curve(old_curve)
        .expect("remove supported curve");
    let surface = batch.add_surface(plane).expect("fresh plane record");
    let curve = batch
        .add_surface_curve(surface, pcurve)
        .expect("fresh curve record");
    let result = batch.materialize().expect("replacement graph");
    assert_eq!(result.surface(old_surface), Err(OperationError::Removed));
    assert_eq!(result.curve(old_curve), Err(OperationError::Removed));
    let surface = result.surface(surface).expect("new surface key");
    let curve = result.curve(curve).expect("new curve key");
    let (part, _) = operation.commit().expect("operation accepts");
    assert_eq!(part.geometry.curves.len(), 1);
    assert_eq!(part.geometry.surfaces.len(), 1);
    assert_eq!(
        part.curve(curve).expect("curve").supporting_surface(),
        Some(surface)
    );
}

#[test]
fn nested_step_failure_cannot_be_recovered_by_an_outer_success() {
    let mut original = Part::new().expect("new stream");
    let mut operation = original.start_edit().expect("start the edit");
    let result = operation.step(|outer| {
        let result = outer.step::<(), OperationError>(|inner| {
            let mut batch = inner.batch()?;
            batch.add_vertex(Point3::ZERO, TOLERANCE)?;
            batch.materialize()?;
            Err(OperationError::InvalidPoint)
        });
        assert_eq!(result, Err(OperationError::InvalidPoint));
        Ok::<_, OperationError>(())
    });
    assert_eq!(result, Err(ContextError::Failed.into()));
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(ContextError::Failed.into())
    );
    assert_eq!(original.vertices().count(), 0);
    assert!(original.start_edit().is_ok());
}

#[test]
fn unwinding_a_step_revokes_earlier_candidates_even_when_the_operation_is_retained() {
    let mut original = Part::new().expect("new stream");
    let mut operation = original.start_edit().expect("start the edit");
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = operation.step::<(), OperationError>(|operation| {
            let mut batch = operation.batch()?;
            batch.add_vertex(Point3::ZERO, TOLERANCE)?;
            batch.materialize()?;
            panic!("modelling helper failed after materialization");
        });
    }));
    assert!(caught.is_err());
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(ContextError::Failed.into())
    );
    assert_eq!(original.vertices().count(), 0);
    assert!(original.start_edit().is_ok());
}

#[test]
fn explicit_pruning_keeps_sheet_faces_and_live_curve_supports() {
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("construction batch");
    let vertex = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("loop endpoint");
    let extra_end = batch
        .add_vertex(Point3::X, TOLERANCE)
        .expect("orphan endpoint");
    batch
        .add_vertex(5. * Point3::Y, TOLERANCE)
        .expect("unused vertex");
    let plane = || Arc::new(Surface::Plane(crate::geometry::Plane));
    let surface = batch.add_surface(plane()).expect("face surface");
    let support = batch.add_surface(plane()).expect("curve support");
    let unused_support = batch.add_surface(plane()).expect("unused curve support");
    batch
        .add_surface(plane())
        .expect("standalone unused surface");
    let pcurve = Arc::new(Pcurve::new(
        Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                golf_spaces::Vector2::ZERO,
                golf_spaces::Vector2::X,
                golf_spaces::Vector2::Y,
                golf_spaces::Vector2::ZERO,
            ])
            .expect("closed planar triangle"),
        ),
        golf_spaces::Rigid::IDENTITY,
    ));
    let curve = batch
        .add_surface_curve(support, pcurve.clone())
        .expect("supported curve");
    batch
        .add_surface_curve(unused_support, pcurve.clone())
        .expect("unused supported curve");
    let free = batch
        .add_free_curve(Arc::new(Curve::Line(
            crate::geometry::Line::new(1.).expect("positive span"),
        )))
        .expect("unused edge curve");
    batch
        .add_free_curve(Arc::new(Curve::Line(
            crate::geometry::Line::new(2.).expect("positive span"),
        )))
        .expect("standalone unused curve");
    let edge = batch
        .add_edge(
            curve,
            crate::geometry::Isometry::<3>::IDENTITY,
            (Umm(0.), Umm(pcurve.span())),
            [vertex, vertex],
            TOLERANCE,
        )
        .expect("closed triangle edge");
    batch
        .add_edge(
            free,
            crate::geometry::Isometry::<3>::IDENTITY,
            (Umm(0.), Umm(1.)),
            [vertex, extra_end],
            TOLERANCE,
        )
        .expect("orphan edge");
    let face = batch
        .add_face(
            surface,
            crate::geometry::Isometry::<3>::IDENTITY,
            true,
            vec![vec![Coedge::new(edge, false).with_pcurve(Some(pcurve))]],
            TOLERANCE,
        )
        .expect("unattached face");
    let shell = batch.add_shell(vec![face]).expect("open shell");
    batch.add_body(shell, vec![], None).expect("sheet body");
    let result = batch
        .materialize()
        .expect("construction keeps unused records");
    let vertex = result.vertex(vertex).expect("vertex key");
    let curve = result.curve(curve).expect("curve key");
    let support = result.surface(support).expect("support key");
    let surface = result.surface(surface).expect("surface key");
    let edge = result.edge(edge).expect("edge key");
    let face = result.face(face).expect("face key");
    let shell = result.shell(shell).expect("shell key");
    let original = operation.part().expect("local candidate");
    let retained_face = original.face_handle(face).expect("face");
    let counts = |part: &Part| {
        [
            part.geometry.vertices.len(),
            part.geometry.curves.len(),
            part.geometry.surfaces.len(),
            part.geometry.edges.len(),
            part.geometry.faces.len(),
            part.geometry.shells.len(),
        ]
    };
    assert_eq!(counts(original), [3, 4, 4, 2, 1, 1]);

    let cleanup = operation.remove_unused().expect("shared-session cleanup");
    let key = cleanup.changes().target();
    assert_eq!(
        counts(operation.part().expect("query phase")),
        [1, 1, 2, 1, 1, 1]
    );
    assert_indexes(operation.part().expect("query phase"));
    let repeated = operation.remove_unused().expect("already clean");
    assert_eq!(
        repeated.changes().target(),
        key,
        "an empty cleanup reserves no new candidate"
    );
    let (part, _, report) = operation
        .commit_with_report()
        .expect("cleanup accepts once");
    assert!(report.removed.is_empty());
    assert_eq!(report.changed, Vec::<Entity>::new());
    assert_eq!(report.made.len(), part.entities().count());
    for entity in [
        Entity::Vertex(vertex),
        Entity::Curve(curve),
        Entity::Surface(surface),
        Entity::Surface(support),
        Entity::Edge(edge),
        Entity::Face(face),
        Entity::Shell(shell),
    ] {
        assert_eq!(
            cleanup.changes().entity(entity).expect("valid mapping"),
            Some(entity)
        );
    }
    assert_eq!(
        part.curve(curve)
            .expect("live supported curve")
            .supporting_surface(),
        Some(support)
    );
    assert_eq!(
        part.face_shells(face).expect("sheet face"),
        &BTreeSet::from([shell])
    );
    assert!(std::ptr::eq(
        part.face_record(face).expect("face"),
        retained_face.pointer.as_ref()
    ));
}

#[test]
fn tolerance_events_keep_command_order_across_record_kinds_and_keep_maximum_marks() {
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("healthy session");
    let start = batch.add_vertex(Point3::ZERO, TOLERANCE).expect("start");
    let end = batch.add_vertex(Point3::X, TOLERANCE).expect("end");
    let curve = batch
        .add_free_curve(Arc::new(Curve::Line(
            crate::geometry::Line::new(1.).expect("positive span"),
        )))
        .expect("line");
    let edge = batch
        .add_edge(
            curve,
            crate::geometry::Isometry::<3>::IDENTITY,
            (Umm(0.), Umm(1.)),
            [start, end],
            TOLERANCE,
        )
        .expect("edge");
    let surface = batch
        .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
        .expect("plane");
    let face = batch
        .add_face(
            surface,
            crate::geometry::Isometry::<3>::IDENTITY,
            true,
            Vec::new(),
            TOLERANCE,
        )
        .expect("unbounded face");
    batch
        .set_vertex_tolerance(start, TOLERANCE, true)
        .expect("vertex mark");
    batch
        .set_edge_tolerance(edge, TOLERANCE, true)
        .expect("edge mark");
    batch
        .set_face_tolerance(face, TOLERANCE, true)
        .expect("face mark");
    batch
        .raise_face_tolerance(face, 2. * TOLERANCE, crate::part::Reason::Gap)
        .expect("face raise");
    batch
        .raise_vertex_tolerance(start, 3. * TOLERANCE, crate::part::Reason::Fit)
        .expect("vertex raise");
    batch
        .raise_edge_tolerance(edge, 4. * TOLERANCE, crate::part::Reason::Sampled)
        .expect("edge raise");
    batch
        .raise_vertex_tolerance(start, TOLERANCE, crate::part::Reason::Merge)
        .expect("a raise does not lower");
    own(&mut batch, ShellContents::Faces(vec![face]));
    own(&mut batch, ShellContents::Wire(vec![edge]));
    let result = batch.materialize().expect("consistent candidate");
    let start = result.vertex(start).expect("vertex key");
    let edge = result.edge(edge).expect("edge key");
    let face = result.face(face).expect("face key");
    let (part, _, report) = operation.commit_with_report().expect("accepted report");
    assert_eq!(
        report.tolerances,
        vec![
            ToleranceEvent {
                target: EntityIdentity {
                    part: part.key(),
                    key: Entity::Face(face)
                },
                from: TOLERANCE,
                to: 2. * TOLERANCE,
                reason: Some(crate::part::Reason::Gap)
            },
            ToleranceEvent {
                target: EntityIdentity {
                    part: part.key(),
                    key: Entity::Vertex(start)
                },
                from: TOLERANCE,
                to: 3. * TOLERANCE,
                reason: Some(crate::part::Reason::Fit)
            },
            ToleranceEvent {
                target: EntityIdentity {
                    part: part.key(),
                    key: Entity::Edge(edge)
                },
                from: TOLERANCE,
                to: 4. * TOLERANCE,
                reason: Some(crate::part::Reason::Sampled)
            },
        ]
    );
    assert_eq!(
        part.vertex(start).expect("vertex").tolerance,
        3. * TOLERANCE
    );
    assert_eq!(part.edge(edge).expect("edge").tolerance, 4. * TOLERANCE);
    assert_eq!(part.face(face).expect("face").tolerance, 2. * TOLERANCE);
    assert!(part.vertex(start).expect("vertex").maximum);
    assert!(part.edge(edge).expect("edge").maximum);
    assert!(part.face(face).expect("face").maximum);
}

#[test]
fn tolerance_history_survives_later_removal_without_inventing_keys_for_discarded_drafts() {
    let (mut original, [key]) = point_part([Point3::ZERO]);
    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("first batch");
    let point = batch.vertex(key).expect("point exists");
    batch
        .raise_vertex_tolerance(point, 2. * TOLERANCE, crate::part::Reason::Fit)
        .expect("first raise");
    batch
        .raise_vertex_tolerance(point, 3. * TOLERANCE, crate::part::Reason::Gap)
        .expect("second raise");
    let temporary = batch
        .add_vertex(Point3::Y, TOLERANCE)
        .expect("temporary point");
    batch
        .raise_vertex_tolerance(temporary, 2. * TOLERANCE, crate::part::Reason::Gap)
        .expect("temporary raise");
    batch
        .remove_vertex(temporary)
        .expect("discard before installation");
    let first = batch.materialize().expect("first candidate");
    let point_key = first.vertex(point).expect("surviving point");
    let target = EntityIdentity {
        part: first.changes().target(),
        key: Entity::Vertex(point_key),
    };
    let mut batch = operation.batch().expect("removal batch");
    drop_point_shell(&mut batch, point_key);
    let point = batch.vertex(point_key).expect("current point");
    batch
        .set_vertex_tolerance(point, 4. * TOLERANCE, false)
        .expect("explicit field replacement");
    batch
        .remove_vertex(point)
        .expect("remove the materialized record");
    batch.materialize().expect("empty final graph");
    let (part, _, report) = operation.commit_with_report().expect("accepted history");
    assert_eq!(part.vertices().count(), 0);
    assert!(report.removed.contains(&Entity::Vertex(key)));
    assert_eq!(report.made, Vec::<Entity>::new());
    assert_eq!(
        report.tolerances,
        vec![
            ToleranceEvent {
                target,
                from: TOLERANCE,
                to: 2. * TOLERANCE,
                reason: Some(crate::part::Reason::Fit)
            },
            ToleranceEvent {
                target,
                from: 2. * TOLERANCE,
                to: 3. * TOLERANCE,
                reason: Some(crate::part::Reason::Gap)
            },
            ToleranceEvent {
                target,
                from: 3. * TOLERANCE,
                to: 4. * TOLERANCE,
                reason: None
            },
        ]
    );
    assert_eq!(
        original.vertex(key).expect("original point").tolerance,
        TOLERANCE
    );
}

#[test]
fn forgetting_an_open_batch_cannot_accept_earlier_partial_work() {
    let mut original = Part::new().expect("new stream");
    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("first batch");
    let point = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("first candidate point");
    let first = batch.materialize().expect("first candidate");
    let key = first.vertex(point).expect("first key");
    let mut batch = operation.batch().expect("second batch");
    let point = batch.vertex(key).expect("candidate point");
    batch
        .set_vertex_point(point, Point3::X)
        .expect("pending change");
    std::mem::forget(batch);
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(OperationError::BatchOpen)
    );
    assert_eq!(
        first.changes().vertex(key),
        Err(ContextError::Aborted.into())
    );
    assert_eq!(original.vertices().count(), 0);
    assert!(
        original.start_edit().is_ok(),
        "failed commit still releases the stream"
    );
}

fn point_part<const N: usize>(points: [Point3; N]) -> (Part, [VertexKey; N]) {
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("healthy session");
    let references = points.map(|point| batch.add_vertex(point, TOLERANCE).expect("finite point"));
    for reference in references {
        let shell = batch
            .add_shell_contents(ShellContents::Point(reference))
            .expect("point shell");
        batch
            .add_body(shell, Vec::new(), None)
            .expect("point owner");
    }
    let result = batch.materialize().expect("consistent point records");
    let keys = references.map(|reference| result.vertex(reference).expect("point key"));
    let (part, _) = operation.commit().expect("point construction accepts");
    (part, keys)
}

#[test]
fn speculative_foreign_sources_and_foreign_batch_targets_abort_the_owner() {
    let (mut tool, [key]) = point_part([Point3::ZERO]);
    let mut tool_operation = tool.start_edit().expect("tool edit");
    let mut batch = tool_operation.batch().expect("tool batch");
    let point = batch.vertex(key).expect("tool point");
    batch
        .set_vertex_point(point, Point3::X)
        .expect("tool candidate");
    let candidate = batch.materialize().expect("tool candidate materializes");
    let key = candidate.vertex(point).expect("candidate key");
    let source = tool_operation
        .part()
        .expect("tool query")
        .source(Entity::Vertex(key))
        .expect("speculative source");
    let mut operation = Operation::construction().expect("target stream");
    let mut batch = operation.batch().expect("target batch");
    let target = batch
        .add_vertex(Point3::X, TOLERANCE)
        .expect("target point");
    assert_eq!(
        batch.add_source(BatchEntity::Vertex(target), source.clone()),
        Err(OperationError::UnacceptedSource)
    );
    drop(batch);
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(OperationError::UnacceptedSource)
    );
    drop(tool_operation);

    let mut operation = Operation::construction().expect("another target stream");
    let mut batch = operation.batch().expect("target batch");
    let target = batch
        .add_vertex(Point3::X, TOLERANCE)
        .expect("target point");
    assert_eq!(
        batch.add_source(BatchEntity::Vertex(target), source),
        Err(ContextError::Aborted.into())
    );
    drop(batch);
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(ContextError::Aborted.into())
    );

    let (original, [key]) = point_part([Point3::ZERO]);
    let source = original
        .source(Entity::Vertex(key))
        .expect("committed source");
    let mut operation = Operation::new(original).expect("start the edit");
    let mut batch = operation.batch().expect("first batch");
    let target = batch.vertex(key).expect("point");
    batch.materialize().expect("empty batch resolves bindings");
    let mut batch = operation.batch().expect("next batch");
    assert_eq!(
        batch.add_source(BatchEntity::Vertex(target), source),
        Err(OperationError::ForeignBatch)
    );
    drop(batch);
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(OperationError::ForeignBatch)
    );
}

#[test]
fn provenance_composes_splits_merges_and_operands_without_intermediate_entities() {
    let (mut original, [a, b]) = point_part([Point3::ZERO, Point3::X]);
    let (tool, [t]) = point_part([Point3::Z]);
    let source_a = original.source(Entity::Vertex(a)).expect("input A");
    let source_b = original.source(Entity::Vertex(b)).expect("input B");
    let source_t = tool.source(Entity::Vertex(t)).expect("tool input");
    let tool = Arc::new(tool);
    let tool_owner = Arc::downgrade(&tool);
    drop(tool);
    assert!(
        tool_owner.upgrade().is_none(),
        "provenance retains identity, not the source store"
    );
    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("first batch");
    let a_ref = batch.vertex(a).expect("A exists");
    let b_ref = batch.vertex(b).expect("B exists");
    batch
        .set_vertex_point(a_ref, 2. * Point3::X)
        .expect("replacement");
    batch
        .add_source(BatchEntity::Vertex(a_ref), source_b.clone())
        .expect("merge source");
    drop_point_shell(&mut batch, b);
    batch.remove_vertex(b_ref).expect("merge removes B");
    let split = batch
        .add_vertex(Point3::Y, TOLERANCE)
        .expect("split output");
    own(&mut batch, ShellContents::Point(split));
    batch
        .add_source(BatchEntity::Vertex(split), source_a.clone())
        .expect("split source");
    batch
        .add_source(BatchEntity::Vertex(split), source_t.clone())
        .expect("tool source");
    let first = batch.materialize().expect("first candidate");
    let first_a = first.vertex(a_ref).expect("first successor");
    let split = first.vertex(split).expect("split key");
    let from_a = operation
        .part()
        .expect("query phase")
        .source(Entity::Vertex(first_a))
        .expect("candidate A source");
    let from_split = operation
        .part()
        .expect("query phase")
        .source(Entity::Vertex(split))
        .expect("candidate split source");

    let mut batch = operation.batch().expect("second batch");
    let a_ref = batch.vertex(first_a).expect("current A");
    batch
        .set_vertex_point(a_ref, 3. * Point3::X)
        .expect("second replacement");
    drop_point_shell(&mut batch, split);
    let split_ref = batch.vertex(split).expect("split survives until merge");
    batch
        .remove_vertex(split_ref)
        .expect("temporary split removed");
    let merged = batch
        .add_vertex(Point3::Z, TOLERANCE)
        .expect("merged output");
    own(&mut batch, ShellContents::Point(merged));
    batch
        .add_source(BatchEntity::Vertex(merged), from_a)
        .expect("trace first branch");
    batch
        .add_source(BatchEntity::Vertex(merged), from_split)
        .expect("trace split branch");
    let second = batch.materialize().expect("second candidate");
    let final_a = second.vertex(a_ref).expect("final A");
    let merged = second.vertex(merged).expect("final merged key");
    let report = operation.report().expect("metadata report");
    let vertices = |entities: &[Entity]| {
        entities
            .iter()
            .copied()
            .filter(|e| matches!(e, Entity::Vertex(_)))
            .collect::<Vec<_>>()
    };
    assert_eq!(vertices(&report.made), [Entity::Vertex(merged)]);
    assert_eq!(vertices(&report.changed), [Entity::Vertex(final_a)]);
    assert_eq!(vertices(&report.removed), [Entity::Vertex(b)]);
    assert_eq!(
        report
            .sources
            .iter()
            .copied()
            .filter(|(e, _)| matches!(e, Entity::Vertex(_)))
            .collect::<Vec<_>>(),
        vec![
            (Entity::Vertex(final_a), source_a.identity()),
            (Entity::Vertex(final_a), source_b.identity()),
            (Entity::Vertex(merged), source_a.identity()),
            (Entity::Vertex(merged), source_b.identity()),
            (Entity::Vertex(merged), source_t.identity()),
        ]
    );
    let (part, revisions, accepted_report) =
        operation.commit_with_report().expect("operation accepts");
    assert_eq!(accepted_report, report);
    assert_eq!(report.input, original.key());
    assert_eq!(report.output, part.key());
    assert_eq!(
        revisions
            .entity(Entity::Vertex(a))
            .expect("revision mapping"),
        Some(Entity::Vertex(final_a))
    );
    assert_eq!(
        revisions
            .entity(Entity::Vertex(b))
            .expect("revision removal"),
        None
    );
}

#[test]
fn provenance_uses_the_source_candidate_before_later_metadata_changes() {
    let (original, [a, b]) = point_part([Point3::ZERO, Point3::X]);
    let source_a = original.source(Entity::Vertex(a)).expect("input A");
    let source_b = original.source(Entity::Vertex(b)).expect("input B");
    let mut operation = Operation::new(original).expect("start the edit");
    let mut batch = operation.batch().expect("first batch");
    let a_ref = batch.vertex(a).expect("A exists");
    batch
        .set_vertex_point(a_ref, Point3::Y)
        .expect("replacement");
    let first = batch.materialize().expect("first candidate");
    let a = first.vertex(a_ref).expect("first successor");
    let earlier = operation
        .part()
        .expect("query phase")
        .source(Entity::Vertex(a))
        .expect("earlier source");

    let mut batch = operation.batch().expect("metadata batch");
    let a_ref = batch.vertex(a).expect("unchanged key");
    batch
        .add_source(BatchEntity::Vertex(a_ref), source_b.clone())
        .expect("additional origin");
    batch.materialize().expect("metadata candidate");
    let later = operation
        .part()
        .expect("query phase")
        .source(Entity::Vertex(a))
        .expect("later source");

    let mut batch = operation.batch().expect("output batch");
    let old = batch
        .add_vertex(Point3::Z, TOLERANCE)
        .expect("old-derived output");
    let new = batch
        .add_vertex(2. * Point3::Z, TOLERANCE)
        .expect("new-derived output");
    batch
        .add_source(BatchEntity::Vertex(old), earlier)
        .expect("historical source");
    batch
        .add_source(BatchEntity::Vertex(new), later)
        .expect("current source");
    own(&mut batch, ShellContents::Point(old));
    own(&mut batch, ShellContents::Point(new));
    let result = batch.materialize().expect("final candidate");
    let old = result.vertex(old).expect("old-derived key");
    let new = result.vertex(new).expect("new-derived key");
    let report = operation.report().expect("metadata report");
    let origins = |key| {
        report
            .sources
            .iter()
            .filter_map(|(entity, source)| (*entity == Entity::Vertex(key)).then_some(*source))
            .collect::<Vec<_>>()
    };
    assert_eq!(origins(old), vec![source_a.identity()]);
    assert_eq!(origins(new), vec![source_a.identity(), source_b.identity()]);
    operation.commit().expect("operation accepts");
}

#[test]
fn invalid_tolerance_commands_for_each_record_kind_poison_the_operation() {
    enum Kind {
        Vertex,
        Edge,
        Face,
    }
    for raising in [false, true] {
        for kind in [Kind::Vertex, Kind::Edge, Kind::Face] {
            let mut operation = Operation::construction().expect("new stream");
            let mut batch = operation.batch().expect("healthy session");
            let start = batch.add_vertex(Point3::ZERO, TOLERANCE).expect("start");
            let end = batch.add_vertex(Point3::X, TOLERANCE).expect("end");
            let curve = batch
                .add_free_curve(Arc::new(Curve::Line(
                    crate::geometry::Line::new(1.).expect("positive span"),
                )))
                .expect("line");
            let edge = batch
                .add_edge(
                    curve,
                    crate::geometry::Isometry::<3>::IDENTITY,
                    (Umm(0.), Umm(1.)),
                    [start, end],
                    TOLERANCE,
                )
                .expect("edge");
            let surface = batch
                .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
                .expect("plane");
            let face = batch
                .add_face(
                    surface,
                    crate::geometry::Isometry::<3>::IDENTITY,
                    true,
                    Vec::new(),
                    TOLERANCE,
                )
                .expect("unbounded face");
            let error = OperationError::Record(crate::part::PartError::Tolerance(-1.));
            let rejected = match (raising, kind) {
                (false, Kind::Vertex) => batch.set_vertex_tolerance(start, -1., true),
                (false, Kind::Edge) => batch.set_edge_tolerance(edge, -1., true),
                (false, Kind::Face) => batch.set_face_tolerance(face, -1., true),
                (true, Kind::Vertex) => {
                    batch.raise_vertex_tolerance(start, -1., crate::part::Reason::Gap)
                }
                (true, Kind::Edge) => {
                    batch.raise_edge_tolerance(edge, -1., crate::part::Reason::Gap)
                }
                (true, Kind::Face) => {
                    batch.raise_face_tolerance(face, -1., crate::part::Reason::Gap)
                }
            };
            assert_eq!(rejected, Err(error.clone()));
            assert_eq!(
                batch.set_vertex_tolerance(start, TOLERANCE, false),
                Err(error.clone())
            );
            assert_eq!(batch.materialize().map(|_| ()), Err(error.clone()));
            assert_eq!(operation.commit().map(|_| ()), Err(error));
        }
    }
}

#[test]
fn an_aborted_identity_cannot_bind_to_a_retry_that_reuses_the_record_key() {
    let mut original = Part::new().expect("new stream");
    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("healthy session");
    let vertex = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("valid point");
    let first = batch.materialize().expect("first candidate");
    let failed_key = first.vertex(vertex).expect("candidate key");
    let view = operation
        .part()
        .expect("query phase")
        .vertex_query(failed_key)
        .expect("candidate view");
    let failed_identity = view.identity().expect("candidate-qualified identity");
    let retained = view.handle();
    let mut batch = operation.batch().expect("next batch");
    let vertex = batch.vertex(failed_key).expect("candidate vertex");
    assert_eq!(
        batch.set_vertex_point(vertex, Point3::splat(f64::NAN)),
        Err(OperationError::InvalidPoint)
    );
    drop(batch);
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(OperationError::InvalidPoint)
    );
    assert_eq!(
        first.changes().vertex(failed_key),
        Err(ContextError::Aborted.into())
    );

    let mut operation = original
        .start_edit()
        .expect("edit the original after failure");
    let mut batch = operation.batch().expect("retry batch");
    let vertex = batch
        .add_vertex(Point3::Y, TOLERANCE)
        .expect("different valid geometry");
    own(&mut batch, ShellContents::Point(vertex));
    let result = batch.materialize().expect("retry candidate");
    let retry_key = result.vertex(vertex).expect("retry key");
    assert_eq!(retry_key, failed_key, "rollback can reuse raw record keys");
    let (part, _) = operation.commit().expect("retry accepts");
    assert_eq!(
        crate::geometry::VertexQuery::bind(failed_identity, part.view()).map(|_| ()),
        Err(crate::geometry::AccessError::OtherPart)
    );
    assert_eq!(
        part.vertex(retry_key).expect("retry record").point_local,
        Point3::Y
    );
    assert_eq!(
        retained.point_local,
        Point3::ZERO,
        "retained speculative geometry stays independently readable"
    );
}

#[test]
fn part_colour_versions_the_context_without_replacing_geometry() {
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("healthy session");
    let surface = batch
        .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
        .expect("plane");
    let face = batch
        .add_face(
            surface,
            crate::geometry::Isometry::<3>::IDENTITY,
            true,
            Vec::new(),
            TOLERANCE,
        )
        .expect("unbounded face");
    own(&mut batch, ShellContents::Faces(vec![face]));
    let result = batch.materialize().expect("consistent graph");
    let face = result.face(face).expect("face key");
    let (original, _) = operation.commit().expect("construction accepts");
    let live_original = original;
    let original = live_original.snapshot().expect("complete part snapshot");
    let original_view = original.face(face).expect("accepted view");
    let identity = original_view.identity().expect("accepted identity");
    assert_eq!(original_view.colour_or_part().expect("part fallback"), None);

    let colour = Some(Colour {
        red: 0.,
        green: 0.,
        blue: 1.,
        alpha: None,
    });
    let mut operation = Operation::new(live_original).expect("start the edit");
    let mut batch = operation.batch().expect("healthy session");
    batch.set_colour(colour).expect("part metadata command");
    let result = batch.materialize().expect("metadata-only candidate");
    assert_eq!(
        result.changes().face(face).expect("valid mapping"),
        Some(face)
    );
    let (part, _) = operation.commit().expect("colour edit accepts");
    assert_ne!(part.key(), original.key());
    assert!(std::ptr::eq(
        part.face_record(face).expect("face"),
        original.face_record(face).expect("retained face")
    ));
    assert_eq!(
        part.face(face)
            .expect("current view")
            .colour_or_part()
            .expect("part fallback"),
        colour
    );
    assert_eq!(
        crate::geometry::FaceQuery::bind(identity, part.view()).map(|_| ()),
        Err(crate::geometry::AccessError::OtherPart)
    );
    assert_eq!(
        original_view.colour_or_part().expect("retained fallback"),
        None
    );
}

pub(super) fn assert_same_domain(domains: [&crate::geometry::FaceDomain; 2]) {
    let [actual, expected] = domains.map(|d| d.parametric().expect("plane domain"));
    assert_eq!(actual.report, expected.report);
    assert!(actual.domain.limits().eq(expected.domain.limits()));
    assert_eq!(actual.domain.loops().len(), expected.domain.loops().len());
    for (a, b) in actual.domain.loops().iter().zip(expected.domain.loops()) {
        assert_eq!(a.kind, b.kind);
        assert_eq!(a.coedges.len(), b.coedges.len());
        for (a, b) in a.coedges.iter().zip(&b.coedges) {
            assert_eq!((a.kind, a.start, &a.pcurve), (b.kind, b.start, &b.pcurve));
        }
    }
}

fn assert_indexes(part: &Part) {
    let tables = part.owner_tables();
    let owners = part
        .owners()
        .flat_map(|owner| {
            let first = tables.first_key(owner).expect("a listed owner");
            let shells = tables.shells(owner).expect("a listed owner");
            shells.into_iter().map(move |shell| (shell, first))
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(*part.shell_owners, owners);
    let rebuilt =
        Derived::from_geometry(&part.geometry).expect("live records can rebuild the tables");
    for derived in [part.derived().expect("installed tables"), &rebuilt] {
        let index = &derived.indexes;
        index.vertex_edges.assert_pairs(
            part.edges()
                .flat_map(|(e, record)| record.ends().into_iter().map(move |v| (v, e))),
        );
        index
            .curve_edges
            .assert_pairs(part.edges().map(|(e, record)| (record.curve.key, e)));
        index.surface_curves.assert_pairs(
            part.geometry
                .curves
                .iter()
                .filter_map(|(c, record)| Some((record.supporting_surface()?, c))),
        );
        index
            .surface_faces
            .assert_pairs(part.faces().map(|(f, record)| (record.surface.key, f)));
        index
            .edge_faces
            .assert_pairs(part.faces().flat_map(|(f, record)| {
                record
                    .loops
                    .iter()
                    .flatten()
                    .map(move |use_| (use_.edge.key, f))
            }));
        index.face_shells.assert_pairs(
            part.shells()
                .flat_map(|(s, record)| record.face_keys().map(move |f| (f, s))),
        );
        index.edge_shells.assert_pairs(
            part.shells()
                .flat_map(|(s, r)| r.edge_keys().map(move |e| (e, s))),
        );
        index.vertex_shells.assert_pairs(
            part.shells()
                .flat_map(|(s, r)| r.vertex_keys().map(move |v| (v, s))),
        );
        derived.registration.assert_records(&part.geometry);
    }
}

#[test]
fn repeated_faces_and_unowned_versions_cannot_escape_an_edit() -> Result<(), OperationError> {
    let mut op = Operation::construction()?;
    let mut batch = op.batch()?;
    let shape = batch.add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))?;
    let face = batch.add_face(
        shape,
        golf_spaces::Isometry3::IDENTITY,
        true,
        vec![],
        TOLERANCE,
    )?;
    let materialized = batch.materialize()?;
    let key = materialized.face(face)?;
    let part = op.part()?;
    let expected = OperationError::IncompleteOwnership {
        part: part.key(),
        empty_shell: None,
    };
    assert_eq!(part.snapshot().unwrap_err(), expected);
    assert_eq!(part.fork().unwrap_err(), expected);
    assert_eq!(part.source(Entity::Face(key)).unwrap_err(), expected);
    assert_eq!(part.check_committed_source().unwrap_err(), expected);
    let mut assembly = crate::part::Assembly::new();
    assert_eq!(
        assembly.store_part(Arc::new(part.shared())),
        Err(crate::part::AssemblyError::Operation(expected.clone()))
    );
    assert_eq!(assembly.parts().count(), 0);
    assert_eq!(op.snapshot().unwrap_err(), expected);
    let mut batch = op.batch()?;
    let face = batch.face(key)?;
    let shell = batch.add_shell(vec![face, face])?;
    batch.add_body(shell, vec![], None)?;
    batch.materialize()?;
    let expected = OperationError::IncompleteOwnership {
        part: op.part()?.key(),
        empty_shell: None,
    };
    assert_eq!(op.commit().unwrap_err(), expected);
    Ok(())
}

#[test]
fn an_ignored_invalid_command_cannot_be_repaired_or_committed() {
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("healthy session");
    let vertex = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("valid vertex");
    assert_eq!(
        batch.set_vertex_point(vertex, Point3::splat(f64::NAN)),
        Err(OperationError::InvalidPoint)
    );
    assert_eq!(
        batch.set_vertex_point(vertex, Point3::X),
        Err(OperationError::InvalidPoint)
    );
    assert_eq!(
        batch.add_shell(Vec::new()).map(|_| ()),
        Err(OperationError::InvalidPoint)
    );
    assert_eq!(
        batch.materialize().map(|_| ()),
        Err(OperationError::InvalidPoint)
    );
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(OperationError::InvalidPoint)
    );
}

#[test]
fn a_curve_change_rebuilds_each_ancestor_once_and_composes_across_query_phases() {
    let curve_shape = |width| {
        Arc::new(Curve::Polyline(
            crate::geometry::Polyline::new(vec![
                Point3::ZERO,
                width * Point3::X,
                Point3::Y,
                Point3::ZERO,
            ])
            .expect("closed triangle"),
        ))
    };
    let shape = curve_shape(1.);
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("healthy session");
    let vertex = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("loop endpoint");
    let curve = batch.add_free_curve(shape.clone()).expect("triangle curve");
    let edge = batch
        .add_edge(
            curve,
            crate::geometry::Isometry::<3>::IDENTITY,
            (Umm(0.), Umm(shape.span())),
            [vertex, vertex],
            TOLERANCE,
        )
        .expect("closed edge");
    let surface = batch
        .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
        .expect("plane");
    let face = batch
        .add_face(
            surface,
            crate::geometry::Isometry::<3>::IDENTITY,
            true,
            vec![vec![Coedge::new(edge, false)]],
            TOLERANCE,
        )
        .expect("closed face loop");
    let shell = batch.add_shell(vec![face]).expect("open shell is allowed");
    batch
        .add_body(shell, Vec::new(), None)
        .expect("sheet owner");
    let result = batch.materialize().expect("consistent graph");
    let curve = result.curve(curve).expect("curve key");
    let edge = result.edge(edge).expect("edge key");
    let face = result.face(face).expect("face key");
    let shell = result.shell(shell).expect("shell key");
    let (mut original, _) = operation.commit().expect("construction accepts");
    assert_indexes(&original);

    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("healthy session");
    let curve_ref = batch.curve(curve).expect("curve exists");
    batch
        .replace_free_curve(curve_ref, curve_shape(1.5))
        .expect("first definition");
    let final_shape = curve_shape(2.);
    batch
        .replace_free_curve(curve_ref, final_shape.clone())
        .expect("last definition");
    let edge_ref = batch.edge(edge).expect("edge exists");
    batch
        .set_edge_curve(
            edge_ref,
            curve_ref,
            crate::geometry::Isometry::<3>::IDENTITY,
            (Umm(0.), Umm(final_shape.span())),
        )
        .expect("range matches replacement");
    let first = batch.materialize().expect("ancestors rebuild");
    let first_face = first
        .changes()
        .face(face)
        .expect("mapping")
        .expect("face survives");
    let first_shell = first
        .changes()
        .shell(shell)
        .expect("mapping")
        .expect("shell survives");
    assert_eq!(first_face.version(), face.version() + 2);
    assert_eq!(first_shell.version(), shell.version() + 2);
    let candidate = operation.part().expect("query phase");
    assert_indexes(candidate);
    let view = candidate.face(first_face).expect("borrowed face view");
    let query = Point3::new(0.5, 0.25, 1.);
    let (_, nearest) = view
        .nearest_local(query)
        .expect("face projection is inside the triangle");
    assert_eq!(nearest, Point3::new(0.5, 0.25, 0.));
    assert_eq!(
        view.shells().expect("borrowed topology traversal"),
        &BTreeSet::from([first_shell])
    );
    let identity = view
        .identity()
        .expect("candidate identity uses its complete part key");
    let crossings = {
        let faces = candidate
            .faces()
            .map(|(key, face)| (key, face.uncached().ray_geometry_local()));
        crate::geometry::FaceWalls::from_prepared(faces, TOLERANCE)
            .crossed(&query, &Point3::NEG_Z)
            .expect("ray crosses the interior of the triangle")
    };
    assert_eq!(crossings, vec![first_face]);
    assert!(std::ptr::eq(
        candidate.shell(first_shell).expect("shell").face_handles()[0]
            .pointer
            .as_ref(),
        candidate.face_record(first_face).expect("face")
    ));

    let mut batch = operation.batch().expect("next phase");
    let face_ref = batch
        .face(crossings[0])
        .expect("current face from the ray query");
    let colour = Some(Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    });
    batch
        .set_face_colour(face_ref, colour)
        .expect("valid colour");
    batch
        .set_face_tolerance(face_ref, 2. * TOLERANCE, true)
        .expect("valid face tolerance");
    let second = batch.materialize().expect("second candidate");
    let final_face = second.face(face_ref).expect("new face");
    let (mut part, changes) = operation.commit().expect("all phases accept together");
    assert_eq!(
        crate::geometry::FaceQuery::bind(identity, part.view()).map(|_| ()),
        Err(crate::geometry::AccessError::OtherPart)
    );
    assert_indexes(&part);
    assert_indexes(&original);
    let final_curve = changes
        .curve(curve)
        .expect("curve mapping")
        .expect("curve survives");
    let final_edge = changes
        .edge(edge)
        .expect("edge mapping")
        .expect("edge survives");
    let final_shell = changes
        .shell(shell)
        .expect("shell mapping")
        .expect("shell survives");
    assert_eq!(
        changes.face(face).expect("composed mapping"),
        Some(final_face)
    );
    assert_eq!(final_curve.version(), curve.version() + 2);
    assert_eq!(final_edge.version(), edge.version() + 2);
    assert_eq!(final_face.version(), face.version() + 4);
    assert_eq!(final_shell.version(), shell.version() + 4);
    let face_record = part.face(final_face).expect("final face");
    assert_eq!(part.own_face_colour(final_face), colour);
    assert_eq!(face_record.tolerance, 2. * TOLERANCE);
    assert!(face_record.maximum);
    assert_eq!(face_record.loops[0][0].edge.key, final_edge);
    assert!(std::ptr::eq(
        face_record.loops[0][0].edge.pointer.as_ref(),
        part.edge_record(final_edge).expect("final edge")
    ));
    assert_eq!(
        part.shell(final_shell)
            .expect("final shell")
            .face_keys()
            .collect::<Vec<_>>(),
        vec![final_face]
    );
    assert_eq!(
        original
            .shell(shell)
            .expect("retained shell")
            .face_keys()
            .collect::<Vec<_>>(),
        vec![face]
    );
    assert_eq!(original.own_face_colour(face), None);
    assert_eq!(
        original.curve(curve).expect("retained curve").span(),
        shape.span()
    );
    assert_eq!(
        part.derived()
            .expect("valid derived tables")
            .indexes
            .curve_edges
            .parents(curve),
        &BTreeSet::new()
    );
    assert_eq!(
        part.derived()
            .expect("valid derived tables")
            .indexes
            .edge_faces
            .parents(edge),
        &BTreeSet::new()
    );
    assert_eq!(
        part.derived()
            .expect("valid derived tables")
            .indexes
            .face_shells
            .parents(face),
        &BTreeSet::new()
    );

    let mut operation = part.start_edit().expect("edit the part");
    let mut batch = operation.batch().expect("healthy session");
    let curve_ref = batch.curve(final_curve).expect("curve exists");
    let edge_ref = batch.edge(final_edge).expect("edge exists");
    let face_ref = batch.face(final_face).expect("face exists");
    drop_shell(&mut batch, final_shell).expect("remove shell and owner");
    let endpoint = part.edge_record(final_edge).expect("final edge").ends()[0];
    let vertex_ref = batch.vertex(endpoint).expect("last endpoint");
    batch.remove_vertex(vertex_ref).expect("remove endpoint");
    batch.remove_curve(curve_ref).expect("curve removal");
    batch.remove_edge(edge_ref).expect("edge removal");
    batch.remove_face(face_ref).expect("face removal");

    batch
        .materialize()
        .expect("all dependents explicitly removed");
    let (pruned, changes) = operation.commit().expect("removals accept");
    assert_indexes(&pruned);
    assert_indexes(&part);
    assert_eq!(changes.curve(final_curve).expect("valid mapping"), None);
    assert_eq!(changes.edge(final_edge).expect("valid mapping"), None);
    assert_eq!(changes.face(final_face).expect("valid mapping"), None);
    assert_eq!(changes.shell(final_shell).expect("valid mapping"), None);
    assert_eq!(
        pruned
            .derived()
            .expect("valid derived tables")
            .indexes
            .curve_edges
            .parents(final_curve),
        &BTreeSet::new()
    );
    assert_eq!(
        pruned
            .derived()
            .expect("valid derived tables")
            .indexes
            .edge_faces
            .parents(final_edge),
        &BTreeSet::new()
    );
    assert_eq!(
        pruned
            .derived()
            .expect("valid derived tables")
            .indexes
            .face_shells
            .parents(final_face),
        &BTreeSet::new()
    );
}

#[test]
fn editing_both_ends_rebuilds_the_edge_once_and_keeps_unchanged_curve_results() {
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("healthy session");
    let start = batch.add_vertex(Point3::ZERO, TOLERANCE).expect("start");
    let end = batch.add_vertex(Point3::X, TOLERANCE).expect("end");
    let curve = batch
        .add_free_curve(Arc::new(Curve::Line(
            crate::geometry::Line::new(1.).expect("positive span"),
        )))
        .expect("line");
    let edge = batch
        .add_edge(
            curve,
            crate::geometry::Isometry::<3>::IDENTITY,
            (Umm(0.), Umm(1.)),
            [start, end],
            TOLERANCE,
        )
        .expect("complete edge");
    let wire = batch
        .add_shell_contents(ShellContents::Wire(vec![edge]))
        .expect("wire");
    batch.add_body(wire, Vec::new(), None).expect("owner");
    let result = batch.materialize().expect("consistent graph");
    let start = result.vertex(start).expect("start key");
    let end = result.vertex(end).expect("end key");
    let edge = result.edge(edge).expect("edge key");
    let (mut original, _) = operation.commit().expect("construction accepts");
    let bounds = original.edge(edge).expect("edge").bounds_local();
    let parameters = edge_plan(1.);
    original
        .edge_plans(edge)
        .expect("edge cache")
        .keep(crate::part::KeptSlot::Base, parameters.clone())
        .expect("valid context");

    let moved_start = 0.5 * TOLERANCE * Point3::Z;
    let moved_end = Point3::X + 0.5 * TOLERANCE * Point3::Y;
    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("healthy session");
    let a = batch.vertex(start).expect("start exists");
    let b = batch.vertex(end).expect("end exists");
    batch
        .set_vertex_tolerance(a, TOLERANCE, true)
        .expect("vertex maximum flag");
    let edge_ref = batch.edge(edge).expect("edge exists");
    batch
        .set_edge_tolerance(edge_ref, TOLERANCE, true)
        .expect("edge maximum flag");
    batch
        .set_vertex_point(a, 0.25 * TOLERANCE * Point3::Y)
        .expect("first move");
    batch
        .set_vertex_point(a, moved_start)
        .expect("last value wins");
    batch.set_vertex_point(b, moved_end).expect("second move");
    let result = batch.materialize().expect("parents are rebuilt");
    let next_edge = result
        .changes()
        .edge(edge)
        .expect("valid mapping")
        .expect("edge survives");
    assert_eq!(next_edge.index(), edge.index());
    assert_eq!(next_edge.version(), edge.version() + 2);
    let (part, changes) = operation.commit().expect("edit accepts");
    let mut live_part = part;
    let part = live_part.snapshot().expect("complete part snapshot");
    let record = part.edge(next_edge).expect("rebuilt edge");
    assert_indexes(&part);
    assert_eq!(part.validate_geometry(), Vec::<crate::part::Issue>::new());
    assert_eq!(
        record.ends(),
        [
            changes
                .vertex(start)
                .expect("valid")
                .expect("start survives"),
            changes.vertex(end).expect("valid").expect("end survives")
        ]
    );
    assert_eq!(record.vertex_positions_local(), [moved_start, moved_end]);
    assert_eq!(
        part.edge(next_edge)
            .expect("the successor binds")
            .holds_bounds(),
        Ok(true)
    );
    assert_eq!(
        part.edge(next_edge)
            .expect("revised edge cache binding")
            .bounds_local(),
        bounds
    );
    assert!(Arc::ptr_eq(
        &part
            .edge_plans(next_edge)
            .expect("current cache")
            .kept()
            .expect("valid context")
            .base
            .expect("transferred plan"),
        &parameters
    ));
    assert!(record.maximum);
    assert!(record.ends[0].maximum);
    assert!(!original.edge(edge).expect("retained edge").maximum);
    assert_eq!(
        original
            .edge(edge)
            .expect("retained edge")
            .vertex_positions_local(),
        [Point3::ZERO, Point3::X]
    );

    let mut operation = live_part.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("healthy session");
    let start = batch.vertex(record.ends()[0]).expect("start exists");
    batch.remove_vertex(start).expect("removal command");
    assert_eq!(
        batch.materialize().map(|_| ()),
        Err(OperationError::Removed)
    );
    assert_eq!(operation.commit().map(|_| ()), Err(OperationError::Removed));
    assert_eq!(
        part.edge(next_edge)
            .expect("failure preserves part")
            .vertex_positions_local(),
        [moved_start, moved_end]
    );
    assert!(
        Operation::new(live_part).is_ok(),
        "edit the original after failure"
    );
}

#[test]
fn surface_replacement_requires_explicit_curve_handling_and_rebuilds_its_free_form() {
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("healthy session");
    let plane = Arc::new(Surface::Plane(crate::geometry::Plane));
    let surface = batch.add_surface(plane.clone()).expect("valid surface");
    let pcurve = Arc::new(Pcurve::new(
        Curve::Line(crate::geometry::Line::new(1.).expect("positive span")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let curve = batch
        .add_surface_curve(surface, pcurve.clone())
        .expect("registered support");
    let result = batch.materialize().expect("complete graph");
    let surface_key = result.surface(surface).expect("surface resolves");
    let curve_key = result.curve(curve).expect("curve resolves");
    let (mut original, _) = operation.commit().expect("construction succeeds");

    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("healthy session");
    let surface = batch.surface(surface_key).expect("surface exists");
    batch
        .replace_surface(surface, plane)
        .expect("command is valid locally");
    assert_eq!(
        batch.materialize().map(|_| ()),
        Err(OperationError::UnhandledSurfaceCurves {
            part: original.key(),
            surface: surface_key
        })
    );
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(OperationError::UnhandledSurfaceCurves {
            part: original.key(),
            surface: surface_key
        })
    );
    assert_eq!(
        original
            .curve(curve_key)
            .expect("original is intact")
            .supporting_surface(),
        Some(surface_key)
    );

    let mut operation = original
        .start_edit()
        .expect("edit the original after failure");
    let mut batch = operation.batch().expect("healthy session");
    let surface = batch.surface(surface_key).expect("surface exists");
    let cylinder = Arc::new(Surface::Cylinder(
        crate::geometry::Cylinder::new(2.).expect("positive radius"),
    ));
    batch
        .replace_surface(surface, cylinder)
        .expect("valid replacement");
    let curve = batch.curve(curve_key).expect("curve exists");
    batch
        .replace_surface_curve(curve, surface, pcurve)
        .expect("explicitly migrated curve");
    let result = batch.materialize().expect("complete surface migration");
    let new_surface = result.surface(surface).expect("new surface key");
    let new_curve = result.curve(curve).expect("new curve key");
    let (part, changes) = operation.commit().expect("migration accepts");
    assert_indexes(&part);
    assert_eq!(
        changes.surface(surface_key).expect("valid mapping"),
        Some(new_surface)
    );
    assert_eq!(
        changes.curve(curve_key).expect("valid mapping"),
        Some(new_curve)
    );
    let StoredCurve::OnSurface { surface, .. } = part.curve(new_curve).expect("new curve exists")
    else {
        panic!("the replacement must retain its surface representation");
    };
    assert_eq!(surface.key, new_surface);
    assert!(std::ptr::eq(
        surface.pointer.as_ref(),
        part.surface(new_surface).expect("installed support")
    ));
    assert_eq!(
        part.curve(new_curve)
            .expect("new curve")
            .borrowed(golf_spaces::Rigid::IDENTITY)
            .point(Umm(0.)),
        Point3::new(2., 0., 0.)
    );
    assert_eq!(
        original
            .curve(curve_key)
            .expect("old curve")
            .borrowed(golf_spaces::Rigid::IDENTITY)
            .point(Umm(0.)),
        Point3::ZERO
    );
    assert_eq!(
        original
            .curve(curve_key)
            .expect("retained original")
            .supporting_surface(),
        Some(surface_key)
    );
}

#[test]
fn a_fork_can_be_edited_while_its_source_is_being_edited() {
    let mut original = Part::new().expect("new stream");
    let operation = original.start_edit().expect("first editor");
    assert_eq!(
        original.fork().expect("fork during edit").0.origin(),
        Some(original.key())
    );
    drop(operation);
    let (fork, changes) = original.fork().expect("fork the part");
    assert_ne!(fork.key().stream(), original.key().stream());
    assert_eq!(changes.source(), original.key());
    assert_eq!(changes.target(), fork.key());
    let _left = Operation::new(original).expect("edit the source");
    let _right = Operation::new(fork).expect("edit the fork");
}

#[test]
fn two_batches_query_the_working_part_and_commit_one_composed_mapping() {
    let mut operation = Operation::construction().expect("a new part can be edited");
    let mut batch = operation.batch().expect("the session is healthy");
    let vertex = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("valid point");
    own(&mut batch, ShellContents::Point(vertex));
    let first = batch.materialize().expect("the first graph is consistent");
    let key = first
        .vertex(vertex)
        .expect("the reference resolves in its batch");
    assert_eq!(
        operation
            .part()
            .expect("query phase")
            .vertex(key)
            .expect("vertex")
            .point_local,
        Point3::ZERO
    );
    let mut batch = operation
        .batch()
        .expect("another batch can borrow the part");
    let vertex = batch.vertex(key).expect("the first vertex exists");
    batch
        .set_vertex_point(vertex, Point3::X)
        .expect("valid move");
    batch
        .set_vertex_point(vertex, Point3::Y)
        .expect("last setter wins");
    let second = batch.materialize().expect("the second graph is consistent");
    let next = second.vertex(vertex).expect("the replacement resolves");
    assert_eq!(next.index(), key.index());
    assert_eq!(next.version(), key.version() + 2);
    let (part, _) = operation.commit().expect("the complete operation accepts");
    assert_eq!(
        part.vertex(next).expect("final vertex").point_local,
        Point3::Y
    );
    assert_eq!(
        part.vertex(key).err(),
        Some(crate::geometry::AccessError::Missing {
            part: part.key(),
            entity: Entity::Vertex(key)
        })
    );
}

#[test]
fn foreign_references_poison_the_session_and_revoke_earlier_candidates() {
    let mut original = Part::new().expect("new stream");
    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("healthy session");
    let vertex = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("valid point");
    let first = batch.materialize().expect("first candidate");
    let mut batch = operation.batch().expect("second batch");
    assert_eq!(
        batch.set_vertex_point(vertex, Point3::X),
        Err(OperationError::ForeignBatch)
    );
    drop(batch);
    assert_eq!(first.vertex(vertex), Err(ContextError::Aborted.into()));
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(OperationError::ForeignBatch)
    );
    assert_eq!(original.vertices().count(), 0);
    assert!(original.start_edit().is_ok());
}

#[test]
fn a_read_only_batch_resolves_every_reference_and_preserves_the_cold_model() {
    let Triangle {
        part,
        vertex,
        edge,
        face,
        shell,
    } = triangle();
    let curve = part.edge_record(edge).expect("triangle edge").curve.key;
    let surface = part.face_record(face).expect("triangle face").surface.key;
    let mut original = part.with_empty_cache_for_test();
    let mut operation = original.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("healthy session");
    let v = batch.vertex(vertex).expect("vertex reference");
    let e = batch.edge(edge).expect("edge reference");
    let c = batch.curve(curve).expect("curve reference");
    let s = batch.surface(surface).expect("surface reference");
    let f = batch.face(face).expect("face reference");
    let sh = batch.shell(shell).expect("shell reference");
    let installed = batch.materialize().expect("read-only batch");
    assert_eq!(installed.vertex(v), Ok(vertex));
    assert_eq!(installed.edge(e), Ok(edge));
    assert_eq!(installed.curve(c), Ok(curve));
    assert_eq!(installed.surface(s), Ok(surface));
    assert_eq!(installed.face(f), Ok(face));
    assert_eq!(installed.shell(sh), Ok(shell));
    let (result, _) = operation.commit().expect("read-only operation");
    assert!(result.same_model(&original));
    assert!(result.cache.get().is_none());
}

#[test]
fn empty_batches_are_harmless_but_abandoned_submitted_work_aborts() {
    let mut original = Part::new().expect("new stream");
    let mut operation = original.start_edit().expect("start the edit");
    drop(operation.batch().expect("empty batch"));
    let result = operation
        .batch()
        .expect("another empty batch")
        .materialize()
        .expect("empty apply");
    assert_eq!(result.changes().target(), original.key());
    let (mut unchanged, report) = operation.commit_report().expect("no-op operation succeeds");
    assert!(unchanged.same_model(&original));
    assert_eq!(report.input, original.key());
    assert_eq!(report.output, unchanged.key());
    assert_eq!(report.revisions.source(), report.input);
    assert_eq!(report.revisions.target(), report.output);
    let mut operation = unchanged.start_edit().expect("start the edit");
    let mut batch = operation.batch().expect("healthy session");
    let _ = batch
        .add_vertex(Point3::ZERO, TOLERANCE)
        .expect("valid point");
    drop(batch);
    assert_eq!(
        operation.commit().map(|_| ()),
        Err(OperationError::UnmaterializedBatch)
    );
    assert_eq!(unchanged.vertices().count(), 0);
}

#[test]
fn invalid_placements_poison_the_operation_before_any_record_is_replaced() {
    let Triangle {
        mut part,
        edge,
        face,
        ..
    } = triangle();
    let key = part.key();
    for edit_face in [false, true] {
        let mut operation = part.start_edit().expect("start the edit");
        let mut batch = operation.batch().expect("placement batch");
        let placement = crate::geometry::Isometry::<3>::translation(f64::NAN, 0., 0.);
        let result = if edit_face {
            let reference = batch.face(face).expect("existing face");
            let surface = batch
                .surface(part.face(face).expect("face record").surface_key())
                .expect("existing surface");
            batch.set_face_surface(reference, surface, placement, true)
        } else {
            let reference = batch.edge(edge).expect("existing edge");
            let record = part.edge(edge).expect("edge record");
            let curve = batch.curve(record.curve_key()).expect("existing curve");
            batch.set_edge_curve(reference, curve, placement, record.range())
        };
        assert_eq!(result, Err(OperationError::InvalidPlacement));
        drop(batch);
        assert_eq!(
            operation.commit().err(),
            Some(OperationError::InvalidPlacement)
        );
        assert_eq!(part.key(), key);
        assert_eq!(part.validate_structure(), Vec::new());
    }
}

#[test]
fn making_an_occurrence_unique_forks_before_changing_the_assembly() {
    let Triangle { mut part, .. } = triangle();
    let mut assembly = crate::part::Assembly::new();
    let body = part.bodies().next().expect("triangle body").0;
    let key = assembly
        .store_part(part.snapshot().expect("complete snapshot").into())
        .expect("stored part");
    let leaf = assembly
        .place_body(
            assembly.root_key(),
            crate::part::PlacedBody {
                part: key,
                owner: crate::part::Owner::Body(body),
                name: "triangle".into(),
                colour: None,
                placement: golf_spaces::typed::Isometry::identity(),
            },
        )
        .expect("placed triangle");
    let operation = part.start_edit().expect("exclusive source editor");
    let unique = assembly
        .make_unique(leaf)
        .expect("fork while the editor is active");
    assert_eq!(assembly.placed_body(leaf).expect("leaf").part, unique);
    assert_eq!(assembly.parts().count(), 1);
    assert!(assembly.part(key).is_none());
    drop(operation);
    let copy = assembly.part(unique).expect("new part").clone();
    drop(assembly);
    let copy = Arc::try_unwrap(copy).expect("the assembly released its part");
    assert_ne!(copy.key().stream(), part.key().stream());
    assert!(Operation::new(part).is_ok());
    assert!(Operation::new(copy).is_ok());
}

#[test]
fn raw_and_missing_lookups_leave_a_cold_session_unallocated() {
    let Triangle {
        part, edge, face, ..
    } = triangle();
    let cold = part
        .snapshot()
        .expect("complete part snapshot")
        .with_empty_cache_for_test();
    let record = cold.edge_record(edge).expect("the edge exists");
    assert_eq!(
        cold.edge(EdgeKey::null())
            .expect_err("the null edge is missing"),
        crate::geometry::AccessError::Missing {
            part: cold.key(),
            entity: Entity::Edge(EdgeKey::null()),
        }
    );
    let standalone = cold.face_record(face).expect("the face exists").uncached();
    standalone.domain().expect("the triangle has a domain");
    assert_eq!(
        cold.face(FaceKey::null()).err(),
        Some(crate::geometry::AccessError::Missing {
            part: cold.key(),
            entity: Entity::Face(FaceKey::null()),
        })
    );
    assert!(cold.cache.get().is_none());
    assert!(Arc::ptr_eq(
        &cold
            .face(face)
            .expect("the face binds")
            .domain()
            .expect("the cold copy reads the shared domain"),
        &part
            .face(face)
            .expect("the source face binds")
            .domain()
            .expect("the source domain")
    ));
    let cached = cold.edge(edge).expect("the edge binds");
    assert_eq!(cached.holds_bounds(), Ok(false));
    assert_eq!(cached.bounds_local(), Ok(record.bounds_uncached_local()));
    assert_eq!(cold.edge(edge).expect("same edge").holds_bounds(), Ok(true));
}

#[test]
fn borrowed_edge_queries_check_allocations_and_can_retain_records_without_the_part() {
    let Triangle {
        part, edge, vertex, ..
    } = triangle();
    let other = triangle();
    assert_eq!(edge, other.edge);
    let handle = part.edge_handle(edge).expect("source edge");
    assert!(matches!(
        crate::geometry::Query::attach(&handle, other.part.view()),
        Err(crate::geometry::AccessError::MismatchedRecord(Entity::Edge(key))) if key == edge
    ));
    let part = Arc::new(part);
    let weak = Arc::downgrade(&part);
    let cached = part.edge(edge).expect("the source edge binds");
    assert_eq!(cached.holds_bounds(), Ok(false));
    let expected = cached.bounds_uncached_local();
    assert_eq!(cached.bounds_local(), Ok(expected));
    assert_eq!(cached.holds_bounds(), Ok(true));
    let vertices = cached.vertices();
    assert_eq!(vertices.each_ref().map(|vertex| vertex.key()), [vertex; 2]);
    let record = cached.handle();
    let start = vertices[0].handle();
    drop(part);
    assert!(weak.upgrade().is_none());
    assert_eq!(record.bounds_uncached_local(), expected);
    assert_eq!(start.point_local(), Point3::ZERO);
}

#[test]
fn an_aborted_edge_handle_cannot_read_or_write_a_reused_candidate_key() {
    let Triangle { mut part, edge, .. } = triangle();
    let record = part.edge(edge).expect("source edge");
    let curve_key = record.curve.key;
    let placement = record.placement_local;
    let span = record.range().1.0;
    let replace = |operation: &mut Operation, share: f64| {
        let mut batch = operation.batch()?;
        let reference = batch.edge(edge)?;
        let curve = batch.curve(curve_key)?;
        batch.set_edge_curve(reference, curve, placement, (Umm(0.), Umm(share * span)))?;
        batch.materialize()?.edge(reference)
    };
    let mut failed = part.start_edit().expect("start the edit");
    let candidate_edge = replace(&mut failed, 0.5).expect("the first candidate materializes");
    let snapshot = failed.snapshot().expect("candidate snapshot");
    let retained = snapshot.edge(candidate_edge).expect("candidate binding");
    let old_bounds = retained
        .bounds_local()
        .expect("the candidate is valid before abort");
    drop(failed);
    assert_eq!(retained.bounds_local(), Err(ContextError::Aborted.into()));
    let mut retry = part.start_edit().expect("edit the original after failure");
    let new_edge = replace(&mut retry, 0.25).expect("the retry materializes");
    assert_eq!(candidate_edge, new_edge);
    let current = retry
        .part()
        .expect("the retry is queryable")
        .edge(new_edge)
        .expect("current binding");
    let expected = current.bounds_uncached_local();
    assert_ne!(old_bounds, expected);
    assert_eq!(current.bounds_local(), Ok(expected));
    assert_eq!(retained.bounds_local(), Err(ContextError::Aborted.into()));
    assert_eq!(current.bounds_local(), Ok(expected));
    retry.commit().expect("the retry accepts");
}

#[test]
fn aborted_shell_handles_reject_reused_keys_after_revision_with_the_same_faces() {
    let Triangle {
        mut part, shell, ..
    } = triangle();
    let source = part.shell(shell).expect("the original shell binds");
    let source_tree = source.face_tree_local().expect("the source is valid");
    let replace = |operation: &mut Operation| {
        let faces = operation
            .part()?
            .shell_record(shell)?
            .face_keys()
            .collect::<Vec<_>>();
        let mut batch = operation.batch()?;
        let reference = batch.shell(shell)?;
        let faces = faces
            .into_iter()
            .map(|key| batch.face(key))
            .collect::<Result<_, _>>()?;
        batch.set_shell_faces(reference, faces)?;
        batch.materialize()?.shell(reference)
    };
    let mut failed = part.start_edit().expect("start the edit");
    let first_key = replace(&mut failed).expect("the kind change materializes");
    let snapshot = failed.snapshot().expect("candidate snapshot");
    let active = failed
        .part()
        .expect("active part")
        .shell(first_key)
        .expect("active shell");
    let retained = snapshot
        .shell(first_key)
        .expect("the candidate shell binds");
    assert_eq!(active.holds_face_tree(), Ok(true));
    assert_eq!(retained.holds_face_tree(), Ok(true));
    let shared = retained
        .face_tree_local()
        .expect("the snapshot shares the tree");
    let candidate_tree = active.face_tree_local().expect("the candidate is valid");
    assert!(Arc::ptr_eq(&source_tree, &candidate_tree));
    drop(failed);
    assert!(matches!(
        retained.face_tree_local(),
        Err(crate::geometry::AccessError::Context(ContextError::Aborted))
    ));
    assert!(matches!(
        retained.parametric_walls_local(TOLERANCE),
        Err(crate::geometry::AccessError::Context(ContextError::Aborted))
    ));
    let recovered = part.shell(shell).expect("recovered original shell");
    assert_eq!(recovered.holds_face_tree(), Ok(false));
    let retry_tree = recovered.face_tree_local().expect("rebuild after abort");
    assert!(!Arc::ptr_eq(&source_tree, &retry_tree));
    let mut retry = part.start_edit().expect("edit again after abort");
    let second_key = replace(&mut retry).expect("the retry materializes");
    assert_eq!(first_key, second_key);
    let current = retry
        .part()
        .expect("the retry is queryable")
        .shell(second_key)
        .expect("the retry shell binds");
    let current_tree = current
        .face_tree_local()
        .expect("the current context is valid");
    assert!(Arc::ptr_eq(&retry_tree, &current_tree));
    assert!(Arc::ptr_eq(&source_tree, &shared));
    assert!(matches!(
        retained.face_tree_local(),
        Err(crate::geometry::AccessError::Context(ContextError::Aborted))
    ));
    assert!(Arc::ptr_eq(
        &current_tree,
        &current
            .face_tree_local()
            .expect("the current result is retained")
    ));
    retry.commit().expect("the retry accepts");
}

#[test]
fn mesher_values_outlive_the_part_but_aborted_candidates_cannot_access_them() {
    let Triangle {
        part, face, edge, ..
    } = triangle();
    let live_part = part;
    let part = live_part.snapshot().expect("complete part snapshot");
    let face_entry = part.face_meshes(face).expect("face entry");
    let edge_entry = part.edge_plans(edge).expect("edge entry");
    let held = face_mesh(&part, face);
    face_entry
        .keep(crate::part::KeptSlot::Base, held.clone())
        .expect("valid context");
    edge_entry
        .keep(crate::part::KeptSlot::Base, edge_plan(11.))
        .expect("valid context");
    let mut operation = Operation::new(live_part).expect("start the edit");
    let moved = operation
        .move_by(&crate::geometry::Isometry::<3>::translation(2., 3., 4.))
        .expect("rigid candidate");
    let next = moved
        .changes()
        .face(face)
        .expect("valid mapping")
        .expect("surviving face");
    let snapshot = operation.snapshot().expect("candidate snapshot");
    let candidate = snapshot.face_meshes(next).expect("candidate entry");
    candidate
        .keep(crate::part::KeptSlot::Base, held.clone())
        .expect("valid candidate");
    drop(operation);
    assert!(matches!(candidate.kept(), Err(ContextError::Aborted)));
    assert!(matches!(
        candidate.keep(crate::part::KeptSlot::Refined, held.clone()),
        Err(ContextError::Aborted)
    ));
    let kept = face_entry
        .kept()
        .expect("retained accepted context")
        .base
        .expect("the accepted part keeps its mesh");
    assert_eq!(edge_entry.kept().map(|kept| kept.base.is_some()), Ok(true));
    assert!(Arc::ptr_eq(&kept, &held));
    drop(part);
    assert_eq!(held.mesh.face(), face);
}

#[test]
fn aborted_snapshots_report_no_held_levels_for_faces_without_edges() {
    let mut operation = Operation::construction().expect("a new stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let surface = crate::geometry::Placed::new(
        Surface::Plane(crate::geometry::Plane),
        golf_spaces::Rigid::IDENTITY,
    );
    let face = batch
        .add_placed_face(&surface, true, Vec::new(), TOLERANCE)
        .expect("an unbounded face has valid structure");
    own(&mut batch, ShellContents::Faces(vec![face]));
    let face = batch
        .materialize()
        .expect("the face materializes")
        .face(face)
        .expect("the face resolves");
    let snapshot = operation.snapshot().expect("the candidate is retained");
    assert!(snapshot.holds(crate::part::Level::EdgePoints, face));
    drop(operation);
    assert_eq!(
        [crate::part::Level::EdgePoints, crate::part::Level::FaceMesh]
            .map(|level| snapshot.holds(level, face)),
        [false; 2]
    );
}

#[test]
fn setting_a_surface_accepts_an_intermediate_open_loop() {
    for temporarily_open in [false, true] {
        let Triangle {
            mut part,
            face,
            edge,
            vertex,
            ..
        } = triangle();
        let surface = part.face_record(face).expect("face").surface_key();
        let mut operation = part.start_edit().expect("triangle editor");
        let mut batch = operation.batch().expect("batch");
        let face = batch.face(face).expect("face");
        let edge = batch.edge(edge).expect("edge");
        let start = batch.vertex(vertex).expect("start");
        let end = batch.add_vertex(Point3::X, TOLERANCE).expect("end");
        let surface = batch.surface(surface).expect("surface");
        if temporarily_open {
            batch
                .set_edge_ends(edge, [start, end])
                .expect("valid endpoints");
        }
        batch
            .set_face_surface(
                face,
                surface,
                crate::geometry::Isometry::<3>::IDENTITY,
                true,
            )
            .expect("valid surface, frame and orientation");
        if !temporarily_open {
            batch
                .set_edge_ends(edge, [start, end])
                .expect("valid endpoints");
        }
        batch
            .set_edge_ends(edge, [start, start])
            .expect("repair closed edge");
        batch.materialize().expect("complete graph");
        assert_eq!(
            operation.part().expect("candidate").validate_structure(),
            vec![]
        );
    }
}

#[test]
fn setting_edge_ends_accepts_an_intermediate_curve_span() {
    for temporarily_short in [false, true] {
        let Triangle {
            mut part,
            edge,
            vertex,
            ..
        } = triangle();
        let curve_key = part.edge_record(edge).expect("edge").curve.key;
        let mut operation = part.start_edit().expect("triangle editor");
        let mut batch = operation.batch().expect("batch");
        let edge = batch.edge(edge).expect("edge");
        let vertex = batch.vertex(vertex).expect("vertex");
        let curve = batch.curve(curve_key).expect("curve");
        let geometry = |points| {
            Arc::new(Curve::Polyline(
                crate::geometry::Polyline::new(points).expect("polyline"),
            ))
        };
        let short = || geometry(vec![Point3::ZERO, Point3::X]);
        if temporarily_short {
            batch
                .replace_free_curve(curve, short())
                .expect("short curve");
        }
        batch
            .set_edge_ends(edge, [vertex, vertex])
            .expect("valid endpoints");
        if !temporarily_short {
            batch
                .replace_free_curve(curve, short())
                .expect("short curve");
        }
        batch
            .replace_free_curve(
                curve,
                geometry(vec![Point3::ZERO, Point3::X, Point3::Y, Point3::ZERO]),
            )
            .expect("restore original span");
        batch.materialize().expect("complete graph");
        assert_eq!(
            operation.part().expect("candidate").validate_structure(),
            vec![]
        );
    }
}

#[test]
fn a_removed_or_aborted_face_edit_leaves_no_metadata_behind() -> Result<(), OperationError> {
    let Triangle {
        mut part,
        face,
        shell,
        ..
    } = triangle();
    let key = part.key();
    let colour = Some(Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    });
    let failure = part.edit(|op| {
        let mut batch = op.batch()?;
        batch.set_name("trial".into())?;
        batch.set_colour(colour)?;
        let target = batch.face(face)?;
        batch.set_face_colour(target, colour)?;
        batch.set_face_tolerance(target, 2. * TOLERANCE, true)?;
        let changed = batch.materialize()?.face(target)?;
        assert_ne!(changed, face);
        assert_eq!(op.part()?.own_face_colour(changed), colour);
        Err::<(), _>(OperationError::Removed)
    });
    assert_eq!(failure.err(), Some(OperationError::Removed));
    assert_eq!(part.key(), key);
    assert_eq!(part.name(), None);
    assert_eq!(part.colour(), None);
    assert_eq!(part.own_face_colour(face), None);
    part.edit(|op| {
        let mut batch = op.batch()?;
        let target = batch.face(face)?;
        batch.set_face_colour(target, colour)?;
        drop_shell(&mut batch, shell)?;
        batch.remove_face(target)?;
        batch.materialize()?;
        op.remove_unused()?;
        Ok::<_, OperationError>(())
    })?;
    assert!(part.face_record(face).is_err());
    assert!(part.metadata.face_colours.is_empty());
    Ok(())
}

#[test]
fn explicitly_recoloured_rebuilt_faces_remain_command_targets() -> Result<(), OperationError> {
    for split in [false, true] {
        let Triangle {
            part, vertex, face, ..
        } = triangle();
        let mut op = Operation::new(part)?;
        let mut batch = op.batch()?;
        let f = batch.face(face)?;
        batch.set_face_colour(
            f,
            Some(crate::part::Colour {
                red: 1.,
                green: 0.,
                blue: 0.,
                alpha: None,
            }),
        )?;
        if split {
            batch.materialize()?;
            batch = op.batch()?;
        }
        let v = batch.vertex(vertex)?;
        batch.set_vertex_tolerance(v, 2. * TOLERANCE, false)?;
        let result = batch.materialize()?;
        let kept = result.changes().face(face)?.expect("surviving face");
        let v = result.changes().vertex(vertex)?.expect("surviving vertex");
        assert_eq!(
            op.command_targets()?.collect::<BTreeSet<_>>(),
            BTreeSet::from([Entity::Vertex(v), Entity::Face(kept)])
        );
    }
    Ok(())
}

fn assert_one_prepared_row_for_each_face(part: &Part) {
    let mut rows = part
        .derived()
        .expect("the derived tables build")
        .faces
        .keys()
        .collect::<Vec<_>>();
    rows.sort_unstable();
    let mut live = part.faces().map(|(key, _)| key).collect::<Vec<_>>();
    live.sort_unstable();
    assert_eq!(rows, live);
}

#[test]
fn a_part_keeps_one_prepared_row_for_each_live_face_through_edits() {
    let Triangle {
        mut part,
        vertex,
        edge,
        face,
        shell,
    } = triangle();
    assert_one_prepared_row_for_each_face(&part);
    let surface = part.face_record(face).expect("triangle face").surface_key();

    let ((), _) = part
        .edit(|operation| {
            let body = operation
                .part()?
                .bodies()
                .next()
                .expect("the triangle's body")
                .0;
            let mut batch = operation.batch()?;
            let old_body = batch.body(body)?;
            batch.remove_body(old_body)?;
            let old_shell = batch.shell(shell)?;
            batch.remove_shell(old_shell)?;
            let old_face = batch.face(face)?;
            batch.remove_face(old_face)?;
            batch.materialize()?;
            assert_one_prepared_row_for_each_face(operation.part()?);
            assert_eq!(operation.part()?.faces().count(), 0);
            let mut batch = operation.batch()?;
            let surface = batch.surface(surface)?;
            let edge = batch.edge(edge)?;
            let made = batch.add_face(
                surface,
                crate::geometry::Isometry::<3>::IDENTITY,
                true,
                vec![vec![Coedge::new(edge, false)]],
                TOLERANCE,
            )?;
            let shell = batch.add_shell(vec![made])?;
            batch.add_body(shell, Vec::new(), None)?;
            let made = batch.materialize()?.face(made)?;
            assert_eq!(made.index(), face.index());
            assert_ne!(made, face);
            assert_one_prepared_row_for_each_face(operation.part()?);
            Ok::<_, OperationError>(())
        })
        .expect("a face reuses the slot of a removed face");
    assert_one_prepared_row_for_each_face(&part);
    let (face, _) = part.faces().next().expect("the new face");

    let ((), changes) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let vertex = batch.vertex(vertex)?;
            batch.set_vertex_point(vertex, Point3::new(0., 0., 1e-3))?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })
        .expect("moving the vertex the face uses accepts");
    assert_one_prepared_row_for_each_face(&part);
    let face = changes
        .face(face)
        .expect("the edit map is valid")
        .expect("the face is kept");

    part.edit(|operation| {
        let (body, data) = operation.part()?.bodies().next().expect("the face's body");
        let old_shell = data.bounding;
        let mut batch = operation.batch()?;
        let old_body = batch.body(body)?;
        batch.remove_body(old_body)?;
        let old_shell = batch.shell(old_shell)?;
        batch.remove_shell(old_shell)?;
        let face = batch.face(face)?;
        let shell = batch.add_shell(vec![face])?;
        batch.add_body(shell, Vec::new(), None)?;
        batch.materialize()?;
        Ok::<_, OperationError>(())
    })
    .expect("a batch that replaces only the shell and the body accepts");
    assert_one_prepared_row_for_each_face(&part);

    let (vertex, _) = part.vertices().next().expect("the triangle's vertex");
    let error = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let reference = batch.face(face)?;
            batch.set_face_tolerance(reference, TOLERANCE, true)?;
            batch.materialize()?;
            let mut batch = operation.batch()?;
            let vertex = batch.vertex(vertex)?;
            batch.remove_vertex(vertex)?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })
        .expect_err("removing a vertex an edge uses fails the second install");
    assert_eq!(error, OperationError::Removed);
    assert!(part.derived.get().is_none());
    assert_one_prepared_row_for_each_face(&part);
}

#[test]
fn a_failed_edit_rebuilds_the_domains_the_part_had_before() {
    let Triangle {
        mut part,
        vertex,
        face,
        ..
    } = triangle();
    let keyed = |bound: &crate::geometry::BoundDomain| {
        (
            bound
                .bindings
                .edges
                .iter()
                .map(|(&id, handle)| (id, handle.key))
                .collect::<std::collections::BTreeMap<_, _>>(),
            bound
                .bindings
                .vertices
                .iter()
                .map(|(&id, handle)| (id, handle.key))
                .collect::<std::collections::BTreeMap<_, _>>(),
        )
    };
    let before = part
        .face(face)
        .expect("triangle face")
        .bound_domain()
        .expect("the triangle's domain binds");
    let issues = part.validate();
    let error = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let reference = batch.face(face)?;
            batch.set_face_tolerance(reference, TOLERANCE, true)?;
            batch.materialize()?;
            let mut batch = operation.batch()?;
            let vertex = batch.vertex(vertex)?;
            batch.remove_vertex(vertex)?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })
        .expect_err("removing a vertex an edge uses fails the second install");
    assert_eq!(error, OperationError::Removed);
    assert!(part.derived.get().is_none());
    let after = part
        .face(face)
        .expect("the face is kept")
        .bound_domain()
        .expect("the rebuilt domain binds");
    assert_eq!(keyed(&after), keyed(&before));
    assert_same_domain([after.domain.as_ref(), before.domain.as_ref()]);
    assert_eq!(part.validate(), issues);
}

#[test]
fn shifted_coedge_pcurve_installs_and_replaces_cleanly_in_a_part() {
    const ORIGIN: f64 = 1.;
    let mut operation = Operation::construction().expect("new stream");
    let mut batch = operation.batch().expect("batch");
    let surface = batch
        .add_surface(Arc::new(Surface::Plane(crate::geometry::Plane)))
        .expect("plane");
    let v0 = batch
        .add_vertex(Point3::new(1., 0., 0.), TOLERANCE)
        .expect("v0");
    let v1 = batch
        .add_vertex(Point3::new(2., 0., 0.), TOLERANCE)
        .expect("v1");
    let v2 = batch
        .add_vertex(Point3::new(1., 1., 0.), TOLERANCE)
        .expect("v2");
    // Edge 0 uses range [1, 2] on a length-2 line from the origin, so its coedge pcurve has
    // nonzero origin = 1.
    let c0 = batch
        .add_free_curve(Arc::new(Curve::Line(
            crate::geometry::Line::new(2.).expect("len 2"),
        )))
        .expect("c0");
    let e0 = batch
        .add_edge(
            c0,
            crate::geometry::Isometry::<3>::IDENTITY,
            (Umm(ORIGIN), Umm(2.)),
            [v0, v1],
            TOLERANCE,
        )
        .expect("e0");
    let (l1, iso1) =
        crate::geometry::Line::between(&Point3::new(2., 0., 0.), &Point3::new(1., 1., 0.))
            .expect("l1");
    let c1 = batch.add_free_curve(Arc::new(Curve::Line(l1))).expect("c1");
    let e1 = batch
        .add_edge(c1, iso1, (Umm(0.), Umm(l1.length())), [v1, v2], TOLERANCE)
        .expect("e1");
    let (l2, iso2) =
        crate::geometry::Line::between(&Point3::new(1., 1., 0.), &Point3::new(1., 0., 0.))
            .expect("l2");
    let c2 = batch.add_free_curve(Arc::new(Curve::Line(l2))).expect("c2");
    let e2 = batch
        .add_edge(c2, iso2, (Umm(0.), Umm(l2.length())), [v2, v0], TOLERANCE)
        .expect("e2");
    let shifted = Arc::new(
        crate::geometry::Pcurve::at_origin(
            crate::geometry::Curve::Line(crate::geometry::Line::new(1.).expect("len 1")),
            golf_spaces::Rigid::new(golf_spaces::Isometry2::translation(1., 0.)).expect("rigid"),
            ORIGIN,
        )
        .expect("valid shifted pcurve"),
    );
    assert_eq!(shifted.origin(), ORIGIN);
    let f_ref = batch
        .add_face(
            surface,
            crate::geometry::Isometry::<3>::IDENTITY,
            true,
            vec![vec![
                Coedge {
                    edge: e0,
                    reversed: false,
                    pcurve: Some(shifted.clone()),
                },
                Coedge::new(e1, false),
                Coedge::new(e2, false),
            ]],
            TOLERANCE,
        )
        .expect("add_face with shifted coedge pcurve");
    let shell = batch.add_shell(vec![f_ref]).expect("shell");
    // One open face: a sheet, since every body is closed.
    batch.add_sheet(shell, None).expect("sheet owner");
    let mat = batch.materialize().expect("materialize");
    let face = mat.face(f_ref).expect("face key");
    let edge_keys = [
        mat.edge(e0).expect("e0"),
        mat.edge(e1).expect("e1"),
        mat.edge(e2).expect("e2"),
    ];
    let (mut part, _) = operation.commit().expect("commit add_face");
    assert!(part.validate().is_empty());
    part.face(face)
        .expect("added face")
        .domain()
        .expect("added face domain");
    // Replace the face's loops keeping a shifted coedge pcurve.
    let (updated, _) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let f = batch.face(face)?;
            let e0 = batch.edge(edge_keys[0])?;
            let e1 = batch.edge(edge_keys[1])?;
            let e2 = batch.edge(edge_keys[2])?;
            batch.set_face_loops(
                f,
                vec![vec![
                    Coedge {
                        edge: e0,
                        reversed: false,
                        pcurve: Some(shifted.clone()),
                    },
                    Coedge::new(e1, false),
                    Coedge::new(e2, false),
                ]],
            )?;
            let result = batch.materialize()?;
            Ok::<_, OperationError>(result.face(f).expect("replaced face key"))
        })
        .expect("set_face_loops with shifted coedge pcurve");
    assert!(part.validate().is_empty());
    let domain = part
        .face(updated)
        .expect("replaced face")
        .domain()
        .expect("domain builds after set_face_loops");
    assert_eq!(
        domain
            .parametric()
            .expect("parametric domain")
            .domain
            .loops()[0]
            .coedges[0]
            .pcurve
            .origin(),
        ORIGIN
    );
}
