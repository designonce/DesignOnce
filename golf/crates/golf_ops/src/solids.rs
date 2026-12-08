/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The solids of a part: each shell that faces out, with the voids inside it.

use std::collections::HashSet;

use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::ShellKey;
use itertools::Itertools;

use crate::OpError;

/// The shells of each solid of `part`, in the order of its outer shells: the outer shell, then each
/// void it holds nearest, in key order.
///
/// # Errors
///
/// [`OpError::Operation`] when `part` comes from an aborted operation.
pub fn solids(part: &Part) -> Result<Vec<Vec<ShellKey>>, OpError> {
    part.solid_shells().map_err(Into::into)
}

/// Forks one body into its own part and returns the map from the source version.
///
/// # Errors
///
/// [`OpError::Operation`] when `key` is not a body of `source`, or a record of `source` cannot be
/// read or copied.
pub fn fork_body(
    source: &Part,
    key: golf_core::part::BodyKey,
) -> Result<(Part, golf_core::part::ChangeMap), OpError> {
    source.fork_bodies(&[key]).map_err(Into::into)
}

/// Removes every shell but `shells`, every face not in them, and the edges and vertices only those
/// faces used.
///
/// # Errors
///
/// [`OpError::Operation`] when a key of `shells` is not a shell of the part, or a record cannot be
/// read or removed.
pub fn keep_shells(part: &mut Part, shells: &[ShellKey]) -> Result<OperationRecord, OpError> {
    part.edit_with_report(|operation| retain_shells(operation, shells))
}

/// Keeps the selected shells in an open edit, reusing its cache.
///
/// # Errors
///
/// The errors of [`keep_shells`].
pub fn retain_shells(operation: &mut Operation, shells: &[ShellKey]) -> Result<(), OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let kept = shells
            .iter()
            .map(|&s| Ok(part.shell(s)?.face_keys().collect::<Vec<_>>()))
            .collect::<Result<Vec<_>, OpError>>()?
            .into_iter()
            .flatten()
            .collect::<HashSet<_>>();
        let gone = part
            .shells()
            .filter(|(s, _)| !shells.contains(s))
            .map(|(s, _)| s)
            .collect::<Vec<_>>();
        let faces = part
            .faces()
            .map(|(f, _)| f)
            .filter(|f| !kept.contains(f))
            .collect::<Vec<_>>();
        let owners = part
            .bodies()
            .filter(|(_, body)| body.shells().any(|key| gone.contains(&key)))
            .map(|(key, body)| {
                (
                    key,
                    shells.contains(&body.bounding).then(|| {
                        (
                            body.bounding,
                            body.voids
                                .iter()
                                .copied()
                                .filter(|key| shells.contains(key))
                                .collect::<Vec<_>>(),
                        )
                    }),
                )
            })
            .collect::<Vec<_>>();
        let others =
            part.sheets()
                .map(|(key, sheet)| (golf_core::part::Owner::Sheet(key), sheet.shell))
                .chain(part.wireframes().map(|(key, wireframe)| {
                    (golf_core::part::Owner::Wireframe(key), wireframe.shell)
                }))
                .filter(|(_, shell)| gone.contains(shell))
                .map(|(owner, _)| owner)
                .collect::<Vec<_>>();
        let mut batch = operation.batch()?;
        for owner in others {
            let owner = batch.owner(owner)?;
            batch.remove_owner(owner)?;
        }
        for (key, retained) in owners {
            let body = batch.body(key)?;
            if let Some((bounding, voids)) = retained {
                let bounding = batch.shell(bounding)?;
                let voids = voids
                    .into_iter()
                    .map(|key| batch.shell(key))
                    .collect::<Result<_, _>>()?;
                batch.set_body_shells(body, bounding, voids)?;
            } else {
                batch.remove_body(body)?;
            }
        }
        for key in gone {
            let reference = batch.shell(key)?;
            batch.remove_shell(reference)?;
        }
        for key in faces {
            let reference = batch.face(key)?;
            batch.remove_face(reference)?;
        }
        batch.materialize()?;
        operation.remove_unused()?;
        Ok(())
    })
}

/// Runs each selected body's edit on its own records, in one transaction.
pub(crate) fn selected<K: Copy>(
    operation: &mut Operation,
    keys: &[K],
    owner: impl Fn(&Part, K) -> Result<golf_core::part::Owner, OpError>,
    edit: impl Fn(&mut Operation, &[K]) -> Result<(), OpError>,
) -> Result<(), OpError> {
    selected_of(operation, keys, owner, false, edit)
}

/// [`selected`], for bodies and, where `sheets` holds, sheets.
pub(crate) fn selected_of<K: Copy>(
    operation: &mut Operation,
    keys: &[K],
    owner: impl Fn(&Part, K) -> Result<golf_core::part::Owner, OpError>,
    sheets: bool,
    edit: impl Fn(&mut Operation, &[K]) -> Result<(), OpError>,
) -> Result<(), OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let mut groups = std::collections::BTreeMap::<_, Vec<_>>::new();
        for &key in keys {
            let owner = match owner(part, key)? {
                body @ golf_core::part::Owner::Body(_) => body,
                sheet @ golf_core::part::Owner::Sheet(_) if sheets => sheet,
                golf_core::part::Owner::Sheet(_) | golf_core::part::Owner::Wireframe(_) => {
                    return Err(OpError::Unsupported(
                        "a solid operation on a sheet or wireframe",
                    ));
                }
            };
            groups.entry(owner).or_default().push(key);
        }
        if part.owners().nth(1).is_none() || keys.is_empty() {
            return edit(operation, keys);
        }
        for (owner, keys) in groups {
            operation.with_owners(&[owner], |op| edit(op, &keys))?;
        }
        Ok(())
    })
}

pub(crate) fn face_owner(
    part: &Part,
    key: golf_core::part::FaceKey,
) -> Result<golf_core::part::Owner, OpError> {
    let [shell] = part
        .face_shells(key)?
        .iter()
        .copied()
        .collect_array::<1>()
        .ok_or(OpError::Invalid("a face must belong to one shell"))?;
    part.shell_owner(shell)?
        .ok_or(OpError::Invalid("a shell must belong to one owner"))
}
pub(crate) fn edge_owner(
    part: &Part,
    key: golf_core::part::EdgeKey,
) -> Result<golf_core::part::Owner, OpError> {
    let [shell] = part
        .edge_shells(key)?
        .iter()
        .copied()
        .collect_array::<1>()
        .ok_or(OpError::Invalid("an edge must belong to one shell"))?;
    part.shell_owner(shell)?
        .ok_or(OpError::Invalid("a shell must belong to one owner"))
}

/// Which owners [`each_owner`] edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owners {
    /// Bodies, sheets and wireframes.
    All,
    /// Bodies, leaving sheets and wireframes as they are.
    Bodies,
}

/// Runs `edit` on each of the chosen owners on its own records, in one transaction.
pub(crate) fn each_owner(
    operation: &mut Operation,
    owners: Owners,
    edit: impl Fn(&mut Operation) -> Result<(), OpError>,
) -> Result<(), OpError> {
    operation.step(|op| {
        let part = op.part()?;
        let all = part.owners().collect::<Vec<_>>();
        let keys = match owners {
            Owners::All => all.clone(),
            Owners::Bodies => part.bodies().map(|(k, _)| k.into()).collect(),
        };
        if all.len() <= 1 && keys.len() == all.len() {
            return edit(op);
        }
        for key in keys {
            op.with_owners(&[key], |op| edit(op))?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Umm;
    use golf_core::part::BASE_TOLERANCE;
    use golf_core::part::ShellInput;
    use golf_spaces::Isometry3;
    use golf_spaces::Point3;

    use super::*;

    #[test]
    fn removing_the_last_wire_and_point_also_removes_their_owners() -> Result<(), OpError> {
        let mut operation = Operation::construction()?;
        let mut batch = operation.batch()?;
        let start = batch.add_vertex(Point3::ZERO, BASE_TOLERANCE)?;
        let end = batch.add_vertex(Point3::X, BASE_TOLERANCE)?;
        let isolated = batch.add_vertex(Point3::Y, BASE_TOLERANCE)?;
        let curve =
            batch.add_free_curve(Arc::new(Curve::Line(Line::new(1.).expect("unit line"))))?;
        let edge = batch.add_edge(
            curve,
            Isometry3::IDENTITY,
            (Umm(0.), Umm(1.)),
            [start, end],
            BASE_TOLERANCE,
        )?;
        let wire = batch.add_shell_contents(ShellInput::Wire(vec![edge]))?;
        let point = batch.add_shell_contents(ShellInput::Point(isolated))?;
        batch.add_wireframe(wire, None)?;
        batch.add_wireframe(point, None)?;
        let result = batch.materialize()?;
        let point = result.shell(point)?;
        let (mut part, _) = operation.commit()?;
        keep_shells(&mut part, &[point])?;
        assert_eq!(part.edges().count(), 0);
        assert_eq!(part.vertices().count(), 1);
        assert_eq!(part.shells().count(), 1);
        assert_eq!(part.wireframes().count(), 1);
        keep_shells(&mut part, &[])?;
        assert_eq!(part.vertices().count(), 0);
        assert_eq!(part.shells().count(), 0);
        assert_eq!(part.wireframes().count(), 0);
        Ok(())
    }
}
