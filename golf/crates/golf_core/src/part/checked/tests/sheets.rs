/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

/// The triangle's shell moved from its body to a new sheet in one batch.
fn triangle_sheet() -> Result<(Part, SheetKey, ShellKey, VertexKey), OperationError> {
    let Triangle {
        mut part,
        shell,
        vertex,
        ..
    } = triangle();
    let body = part.shell_body(shell)?.expect("the fixture's body");
    let (sheet, _) = part.edit(|op| {
        let mut batch = op.batch()?;
        let body = batch.body(body)?;
        batch.remove_body(body)?;
        let shell = batch.shell(shell)?;
        let sheet = batch.add_sheet(shell, None)?;
        batch.materialize()?.sheet(sheet)
    })?;
    Ok((part, sheet, shell, vertex))
}

#[test]
fn a_shell_moves_from_a_body_to_a_sheet_in_one_batch() -> Result<(), OperationError> {
    let (part, sheet, shell, _) = triangle_sheet()?;
    assert_eq!(part.bodies().count(), 0);
    assert_eq!(
        part.sheets().map(|(key, _)| key).collect::<Vec<_>>(),
        [sheet]
    );
    assert_eq!(part.sheet(sheet)?.shell, shell);
    assert_eq!(part.shell_owner(shell)?, Some(Owner::Sheet(sheet)));
    assert_eq!(part.shell_sheet(shell)?, Some(sheet));
    assert_eq!(part.shell_body(shell)?, None);
    assert_eq!(part.shell_kind(shell)?, Some(ShellKind::Outer));
    part.check_ownership()?;
    assert_indexes(&part);
    Ok(())
}

#[test]
fn a_sheet_follows_shell_revisions_through_edits_and_snapshots() -> Result<(), OperationError> {
    let (mut part, sheet, shell, vertex) = triangle_sheet()?;
    let before = part.snapshot()?;
    let (_, changes) = part.edit(|op| {
        let mut batch = op.batch()?;
        let vertex = batch.vertex(vertex)?;
        batch.set_vertex_tolerance(vertex, TOLERANCE, true)?;
        batch.materialize()
    })?;
    let revised = changes.sheet(sheet)?.expect("the revised sheet survives");
    let bounding = changes.shell(shell)?.expect("the revised shell survives");
    assert_ne!(revised, sheet);
    assert_eq!(part.sheet(revised)?.shell, bounding);
    assert_eq!(part.sheet(revised)?.first_key, Some(sheet));
    assert_eq!(part.shell_sheet(bounding)?, Some(revised));
    assert_eq!(before.shell_sheet(shell)?, Some(sheet));
    assert_eq!(
        part.successors_since(&before),
        Some(Successors::from([(
            Owner::Sheet(sheet),
            BTreeSet::from([Owner::Sheet(revised)])
        )]))
    );
    assert_indexes(&before);
    assert_indexes(&part);

    let (_, changes) = part.edit(|op| {
        let mut batch = op.batch()?;
        let owner = batch.sheet(revised)?;
        batch.set_owner_placement(
            owner.into(),
            golf_spaces::typed::Isometry::translation_by(1., 0., 0.)
                .expect("finite fixture placement"),
        )?;
        batch.materialize()
    })?;
    let moved = changes.sheet(revised)?.expect("the moved sheet survives");
    assert_ne!(moved, revised);
    assert_eq!(part.shell_sheet(bounding)?, Some(moved));
    assert_eq!(
        part.owner_placement(Owner::Sheet(moved))?,
        golf_spaces::typed::Isometry::translation_by(1., 0., 0.).expect("finite fixture placement")
    );
    let forked = part.fork()?.0;
    assert_eq!(forked.shell_sheet(bounding)?, Some(moved));
    assert_indexes(&forked);

    let version = part.key();
    let duplicate = part.edit(|op| {
        let mut batch = op.batch()?;
        let shell = batch.shell(bounding)?;
        batch.add_body(shell, vec![], None)?;
        batch.materialize()
    });
    assert_eq!(duplicate.err(), Some(OperationError::SharedShell(bounding)));
    assert_eq!(part.key(), version);
    Ok(())
}

#[test]
fn a_wireframe_owns_a_point_shell_and_follows_its_vertex() -> Result<(), OperationError> {
    let mut operation = Operation::construction()?;
    let mut batch = operation.batch()?;
    let point = batch.add_vertex(Point3::ZERO, TOLERANCE)?;
    let shell = batch.add_shell_contents(ShellContents::Point(point))?;
    let wireframe = batch.add_wireframe(shell, None)?;
    let installed = batch.materialize()?;
    let (wireframe, shell, point) = (
        installed.wireframe(wireframe)?,
        installed.shell(shell)?,
        installed.vertex(point)?,
    );
    let (mut part, _) = operation.commit()?;
    assert_eq!(part.shell_wireframe(shell)?, Some(wireframe));
    assert_eq!(part.shell_kind(shell)?, Some(ShellKind::Outer));
    let before = part.snapshot()?;
    let (_, changes) = part.edit(|op| {
        let mut batch = op.batch()?;
        let point = batch.vertex(point)?;
        batch.set_vertex_point(point, Point3::Z)?;
        batch.materialize()
    })?;
    let revised = changes
        .wireframe(wireframe)?
        .expect("the wireframe survives");
    let shell = changes.shell(shell)?.expect("the point shell survives");
    assert_ne!(revised, wireframe);
    assert_eq!(part.wireframe(revised)?.shell, shell);
    assert_eq!(part.shell_wireframe(shell)?, Some(revised));
    assert_eq!(
        part.successors_since(&before),
        Some(Successors::from([(
            Owner::Wireframe(wireframe),
            BTreeSet::from([Owner::Wireframe(revised)])
        )]))
    );
    assert_indexes(&part);
    Ok(())
}

#[test]
fn a_reserved_frame_finishes_as_a_sheet_at_its_placement() -> Result<(), OperationError> {
    let mut op = Operation::construction()?;
    let mut batch = op.batch()?;
    let placement =
        golf_spaces::typed::Isometry::translation_by(0., 0., 2.).expect("finite fixture placement");
    let frame = batch.reserve_body(placement)?;
    let vertex = batch.add_vertex(Point3::X, TOLERANCE)?;
    let shell = batch.add_shell_contents(ShellContents::Point(vertex))?;
    let sheet = batch.finish_sheet(frame, shell, None)?;
    let result = batch.materialize()?;
    let (sheet, vertex) = (result.sheet(sheet)?, result.vertex(vertex)?);
    let part = Arc::new(op.commit()?.0);
    assert_eq!(part.sheet(sheet)?.placement, placement);
    assert_eq!(
        part.vertex_query(vertex)?.point()?.raw(),
        Point3::new(1., 0., 2.)
    );
    Ok(())
}

#[test]
fn a_detached_copy_keeps_its_keys_and_outlives_the_edit_it_came_from() -> Result<(), OperationError>
{
    let (mut part, _, _, vertex) = triangle_sheet()?;
    let before = part.key();
    let mut detached = None;
    let failed = part.edit(|op| {
        let mut batch = op.batch()?;
        let moved = batch.vertex(vertex)?;
        batch.set_vertex_point(moved, Point3::new(0., 0., 3.))?;
        let result = batch.materialize()?;
        let keys = (
            result.vertex(moved)?,
            op.part()?.sheets().next().map(|(k, s)| (k, s.shell)),
        );
        detached = Some((op.part()?.detach()?.0, keys));
        Err::<(), _>(OperationError::Removed)
    });
    assert_eq!(failed, Err(OperationError::Removed));
    assert_eq!(part.key(), before);
    let (detached, (vertex, sheet)) = detached.expect("the copy made in the edit");
    let (sheet, shell) = sheet.expect("the edited sheet");
    assert_eq!(detached.sheet(sheet)?.shell, shell);
    assert_eq!(detached.shell(shell)?.face_keys().count(), 1);
    assert_eq!(
        detached.vertex(vertex)?.point_local(),
        Point3::new(0., 0., 3.)
    );
    Ok(())
}
