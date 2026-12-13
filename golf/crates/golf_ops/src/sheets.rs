/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Operations that make sheets: faces on surfaces and sketch regions, faces sewn together, and
//! bodies turned into sheets on request or where an operation's result would leave one open.

mod combine;
mod region;
mod sew;
mod thicken;
pub(crate) mod trimmed;

use std::collections::HashSet;
use std::sync::Arc;

pub use combine::apply_combine_sheets;
pub use combine::combine_sheets;
pub(crate) use combine::plane_of;
pub use combine::region_of_face;
use golf_core::geometry::BodyPlacement as Placement;
use golf_core::part::Batch;
use golf_core::part::BatchEntity;
use golf_core::part::BatchOwner;
use golf_core::part::BatchRef;
use golf_core::part::BodyKey;
use golf_core::part::Colour;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::Sheet;
use golf_core::part::SheetKey;
use golf_core::part::ShellContents;
use golf_core::part::ShellKey;
pub use region::face_from_region;
pub use sew::SewLimits;
pub use sew::apply_into_solid;
pub use sew::into_solid;
pub use sew::sew;
pub use sew::sew_limited;
pub use sew::sew_solid;
pub(crate) use thicken::apply_offset_sheets;
pub use thicken::apply_thicken;
pub use thicken::thicken;
pub use trimmed::face_on_domain;
pub use trimmed::face_on_surface;

use crate::OpError;
use crate::check::Empty;

/// An operation's result that would leave a body open: the whole result, with each such body
/// turned into sheets, as a detached copy whose records keep their keys; the operation's record;
/// and the sheets it made.
#[derive(Clone, Debug)]
pub struct Opened {
    /// The whole result, with each open body turned into sheets.
    pub part: Arc<Part>,
    /// The record of the operation.
    pub record: OperationRecord,
    /// The sheets the open bodies were turned into.
    pub sheets: Vec<SheetKey>,
}

/// Two results are equal where they are the same part version, record and sheets.
impl PartialEq for Opened {
    fn eq(&self, other: &Self) -> bool {
        self.part.key() == other.part.key()
            && self.record == other.record
            && self.sheets == other.sheets
    }
}

/// `body` as sheets, one for each of its shells, or for each set of a shell's faces that join
/// through edges or vertices they share, each with the body's placement and colour. The sheets
/// are in the order of the body's shells.
///
/// # Errors
///
/// [`OpError::Operation`] when `body` is not a body of the part. Other errors when a record of the
/// part cannot be read or the result is not valid.
pub fn into_sheet(
    part: &mut Part,
    body: BodyKey,
) -> Result<(Vec<SheetKey>, OperationRecord), OpError> {
    let mut sheets = Vec::new();
    let record = part.edit_with_report(|operation| {
        sheets = apply_into_sheet(operation, body)?;
        Ok::<_, OpError>(())
    })?;
    Ok((sheets, record))
}

/// [`into_sheet`] in the caller's operation, validating its result.
///
/// # Errors
///
/// The errors of [`into_sheet`].
pub fn apply_into_sheet(
    operation: &mut Operation,
    body: BodyKey,
) -> Result<Vec<SheetKey>, OpError> {
    operation.step(|operation| {
        let sheets = as_sheets(operation, &[body])?;
        crate::check::validate(operation, Empty::Allowed)?;
        Ok(sheets)
    })
}

/// Keeps only `faces` of the part, as sheets, and removes every other owner, shell and face. Each
/// sheet is one set of faces that join through shared edges or vertices, with their owner's
/// placement and colour. The sheets are in the order of their first faces. The part keeps its
/// product choice: an explicit product follows its owners to the sheets that continue them.
///
/// # Errors
///
/// [`OpError::Invalid`] when `faces` is empty. [`OpError::Operation`] when a key of `faces` is not
/// a face of the part. Other errors when a record of the part cannot be read or the result is not
/// valid.
pub fn apply_sheets_from_faces(
    operation: &mut Operation,
    faces: &[FaceKey],
) -> Result<Vec<SheetKey>, OpError> {
    if faces.is_empty() {
        return Err(OpError::Invalid("no faces given"));
    }
    operation.step(|operation| {
        let part = operation.part()?;
        let mut kept = HashSet::new();
        let unique = faces
            .iter()
            .copied()
            .filter(|&face| kept.insert(face))
            .collect::<Vec<_>>();
        // Faces that join share an edge or vertex, which has one owner, so they are of one owner.
        let plan = part
            .joined_faces(&unique)?
            .into_iter()
            .filter_map(|set| Some((*set.first()?, set)))
            .map(|(first, set)| {
                let owner = crate::solids::face_owner(part, first)?;
                // A sheet's faces continue it; a body's faces are of another kind.
                let from = match owner {
                    golf_core::part::Owner::Sheet(_) => MadeFrom::Piece(Entity::from(owner)),
                    _ => MadeFrom::Source(Entity::from(owner)),
                };
                Ok::<_, OpError>((
                    from,
                    part.owner_placement(owner)?,
                    part.owner_colour(owner)?,
                    set,
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let owners = part.owners().collect::<Vec<_>>();
        let shells = part.shells().map(|(key, _)| key).collect::<Vec<_>>();
        let others = part
            .faces()
            .map(|(key, _)| key)
            .filter(|key| !kept.contains(key))
            .collect::<Vec<_>>();
        let mut batch = operation.batch()?;
        for owner in owners {
            let owner = batch.owner(owner)?;
            batch.remove_owner(owner)?;
        }
        for shell in shells {
            let shell = batch.shell(shell)?;
            batch.remove_shell(shell)?;
        }
        for face in others {
            let face = batch.face(face)?;
            batch.remove_face(face)?;
        }
        let made = plan
            .into_iter()
            .map(|(from, placement, colour, set)| {
                add_sheet_of(&mut batch, set, placement, colour, from)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let sheets = installed_sheets(batch, made)?;
        operation.remove_unused()?;
        crate::check::validate(operation, Empty::Refused)?;
        Ok(sheets)
    })
}

/// The result of a builder that leaves its profile's ends open: each body `operation` made turned
/// into sheets, as [`as_sheets`] turns one, then checked as sheets.
pub(crate) fn opened(mut operation: Operation) -> Result<(Part, OperationRecord), OpError> {
    let bodies = operation
        .part()?
        .bodies()
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    as_sheets(&mut operation, &bodies)?;
    crate::check::checked(operation, Empty::Refused)
}

/// What one shell of a body becomes: sheets of these sets of its faces, or a wireframe.
enum Becomes {
    Sheets(Vec<Vec<FaceKey>>),
    Wireframe,
}

/// Replaces each of `bodies` with sheets, as [`into_sheet`] does, and gives the sheets made. A
/// shell of a wire or point becomes a wireframe.
pub(crate) fn as_sheets(
    operation: &mut Operation,
    bodies: &[BodyKey],
) -> Result<Vec<SheetKey>, OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let plan = bodies
            .iter()
            .map(|&key| {
                let body = part.body(key)?;
                let shells = body
                    .shells()
                    .map(|shell| {
                        let record = part.shell_record(shell)?;
                        Ok::<_, OpError>(match record.contents() {
                            ShellContents::Faces(_) => {
                                let faces = record.face_keys().collect::<Vec<_>>();
                                (shell, Becomes::Sheets(part.joined_faces(&faces)?))
                            }
                            ShellContents::Wire(_) | ShellContents::Point(_) => {
                                (shell, Becomes::Wireframe)
                            }
                        })
                    })
                    .collect::<Result<Vec<(ShellKey, Becomes)>, _>>()?;
                Ok::<_, OpError>((key, body.placement, body.colour, shells))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut batch = operation.batch()?;
        let mut made = Vec::new();
        for (key, placement, colour, shells) in plan {
            let source = Entity::Body(key);
            let body = batch.body(key)?;
            batch.remove_body(body)?;
            for (shell, becomes) in shells {
                let reference = batch.shell(shell)?;
                match becomes {
                    Becomes::Wireframe => {
                        let wireframe = batch.add_wireframe(reference, colour)?;
                        place(
                            &mut batch,
                            wireframe.into(),
                            placement,
                            MadeFrom::Source(source),
                        )?;
                    }
                    Becomes::Sheets(sets) if sets.len() == 1 => {
                        let sheet = batch.add_sheet(reference, colour)?;
                        place(
                            &mut batch,
                            sheet.into(),
                            placement,
                            MadeFrom::Source(source),
                        )?;
                        made.push(sheet);
                    }
                    Becomes::Sheets(sets) => {
                        batch.remove_shell(reference)?;
                        for faces in sets {
                            made.push(add_sheet_of(
                                &mut batch,
                                faces,
                                placement,
                                colour,
                                MadeFrom::Source(source),
                            )?);
                        }
                    }
                }
            }
        }
        installed_sheets(batch, made)
    })
}

/// What a new owner is to the record it was made from.
#[derive(Clone, Copy)]
pub(crate) enum MadeFrom {
    /// Made from a record of another kind, which keeps no identity in it.
    Source(Entity),
    /// A piece of a record of the same kind, which leads to it.
    Piece(Entity),
}

/// Gives `owner` `placement` and records what it was made from.
fn place(
    batch: &mut Batch<'_>,
    owner: BatchOwner,
    placement: Placement,
    from: MadeFrom,
) -> Result<(), OpError> {
    batch.set_owner_placement(owner, placement)?;
    match from {
        MadeFrom::Source(source) => batch.add_local_source(BatchEntity::from(owner), source)?,
        MadeFrom::Piece(source) => {
            batch.add_local_continuation(BatchEntity::from(owner), source)?
        }
    }
    Ok(())
}

/// A new sheet of one new shell of `faces`, as [`place`] places it.
pub(crate) fn add_sheet_of(
    batch: &mut Batch<'_>,
    faces: Vec<FaceKey>,
    placement: Placement,
    colour: Option<Colour>,
    from: MadeFrom,
) -> Result<BatchRef<Sheet>, OpError> {
    let faces = faces
        .into_iter()
        .map(|face| batch.face(face))
        .collect::<Result<Vec<_>, _>>()?;
    let shell = batch.add_shell(faces)?;
    let sheet = batch.add_sheet(shell, colour)?;
    place(batch, sheet.into(), placement, from)?;
    Ok(sheet)
}

pub(crate) fn installed_sheets(
    batch: Batch<'_>,
    made: Vec<BatchRef<Sheet>>,
) -> Result<Vec<SheetKey>, OpError> {
    let installed = batch.materialize()?;
    made.into_iter()
        .map(|sheet| installed.sheet(sheet).map_err(OpError::from))
        .collect()
}
