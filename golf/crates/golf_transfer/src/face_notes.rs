/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;

use golf_core::geometry as g;
use golf_core::part as b;

use crate::Error;
use crate::FaceNote;
use crate::FaceNoteKind;
use crate::Id;
use crate::RecordError;
use crate::Reference;
use crate::Table;

impl FaceNote {
    /// The row of the kernel's note `key`, with its faces by their index in `faces`.
    ///
    /// # Errors
    ///
    /// [`RecordError::Missing`] where a face of the note is not in `faces`.
    pub(crate) fn from_kernel(
        key: b::FaceNoteKey,
        note: &b::FaceNote,
        faces: &HashMap<g::FaceKey, u32>,
    ) -> Result<Self, Error> {
        Ok(FaceNote {
            id: Id::from(key),
            faces: note
                .faces
                .iter()
                .map(|face| {
                    faces
                        .get(face)
                        .map(|&i| Reference::Index(i))
                        .ok_or(Error::Records(RecordError::Missing(Table::Faces)))
                })
                .collect::<Result<_, Error>>()?,
            kind: match note.kind {
                b::FaceNoteKind::Callout => FaceNoteKind::Callout,
                b::FaceNoteKind::Name => FaceNoteKind::Name,
            },
            text: note.text.clone(),
        })
    }

    /// The kernel's note with no faces, which the caller gives it in the part it rebuilds.
    pub fn to_kernel(&self) -> b::FaceNote {
        b::FaceNote {
            faces: Vec::new(),
            kind: match self.kind {
                FaceNoteKind::Callout => b::FaceNoteKind::Callout,
                FaceNoteKind::Name => b::FaceNoteKind::Name,
            },
            text: self.text.clone(),
        }
    }
}
