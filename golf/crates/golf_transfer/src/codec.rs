/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::io::Cursor;
use std::io::Write;

use crate::Error;
use crate::File;
use crate::Part;
use crate::PartRevision;
use crate::RecordError;
use crate::SplitError;
use crate::TreeError;

/// Any schema change increments this: records are written as arrays of their fields in order.
pub const VERSION: u16 = 23;
const MAGIC: &[u8; 8] = b"GOLFTRNS";
const HEADER: usize = MAGIC.len() + size_of::<u16>();

impl File {
    /// The parts the file holds: a model's parts, a part file's part, or a change's added records
    /// and added parts.
    fn parts(&self) -> Vec<&Part> {
        match self {
            File::Model { model } => model.parts.iter().collect(),
            File::Index { .. } => Vec::new(),
            File::Part { part, .. } => vec![part.as_ref()],
            File::Change { change } => change
                .parts
                .iter()
                .map(|part| &part.added)
                .chain(
                    change
                        .occurrences
                        .iter()
                        .flat_map(|occurrences| occurrences.added_parts.iter()),
                )
                .collect(),
        }
    }

    /// Refuses a body whose bounding shell is open, a wire or a point: such a shell belongs to a
    /// sheet or wireframe. Refuses a model's slot table without script uses, or without one entry
    /// per part. Refuses an index or part file that breaks a split-format rule.
    fn check_tables(&self) -> Result<(), Error> {
        let open_body = |part: &&Part| {
            part.ownership.bodies.iter().any(|body| {
                !body.bounding.closed || !matches!(body.bounding.contents, crate::Members::Faces(_))
            })
        };
        if self.parts().iter().any(open_body) {
            return Err(Error::Records(RecordError::OpenBody));
        }
        match self {
            File::Model { model } => {
                model.check_identities()?;
                if let Some(slots) = &model.script_slots
                    && (model.script_uses.is_none() || slots.len() != model.parts.len())
                {
                    return Err(Error::Tree(TreeError::ScriptSlots));
                }
                model.validate_layout()?;
            }
            File::Index { index } => index.check_tables()?,
            File::Part { part, .. } => {
                if part.ownership.part != PartRevision::file_local(1) {
                    return Err(Error::Split(SplitError::PartRevision));
                }
                if part
                    .ownership
                    .product
                    .as_deref()
                    .is_some_and(|chosen| !part.ownership.is_chosen(chosen))
                {
                    return Err(Error::Records(RecordError::ChosenOwner));
                }
            }
            File::Change { .. } => {}
        }
        Ok(())
    }

    /// The file's bytes, as [`write_to`](Self::write_to) writes them.
    ///
    /// # Errors
    ///
    /// Those of [`write_to`](Self::write_to) but [`Error::Write`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        self.check_tables()?;
        let mut output = Vec::new();
        output.extend_from_slice(MAGIC);
        output.extend_from_slice(&VERSION.to_le_bytes());
        rmp_serde::encode::write(&mut output, self)?;
        Ok(output)
    }

    /// Writes the header `GOLFTRNS`, [`VERSION`] as a little-endian `u16`, and the file as one
    /// MessagePack value.
    ///
    /// # Errors
    ///
    /// - [`RecordError::OpenBody`] when a body's bounding shell is
    ///   open, a wire or a point.
    /// - [`TreeError::ScriptSlots`] when a model's
    ///   [`script_slots`](crate::Model::script_slots) has no script uses or not one row per part.
    /// - [`SplitError`] when an [`Index`](crate::Index) or [`File::Part`] breaks a split-format
    ///   rule.
    /// - The errors of [`Model::validate_layout`](crate::Model::validate_layout).
    /// - [`Error::Encode`] or [`Error::Write`] when encoding or writing fails.
    pub fn write_to(&self, output: &mut impl Write) -> Result<(), Error> {
        let bytes = self.to_bytes()?;
        output.write_all(&bytes)?;
        Ok(())
    }

    /// The file, with its header, version and every byte checked. References are checked when a
    /// model is read into parts.
    ///
    /// # Errors
    ///
    /// - [`Error::OlderVersion`] or [`Error::Version`] for a file of another version.
    /// - [`Error::Decode`] when the value is cut short or has a record with fields it should not
    ///   have.
    /// - [`Error::NotTransferFile`] when the bytes do not start with the header, and
    ///   [`Error::TrailingBytes`] when there are bytes after the value.
    /// - The errors of [`write_to`](Self::write_to) for a rule of the tables it checks.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER || &bytes[..MAGIC.len()] != MAGIC {
            return Err(Error::NotTransferFile);
        }
        let version = u16::from_le_bytes([bytes[MAGIC.len()], bytes[MAGIC.len() + 1]]);
        if (2..VERSION).contains(&version) {
            return Err(Error::OlderVersion(version));
        }
        if version != VERSION {
            return Err(Error::Version(version));
        }
        let mut cursor = Cursor::new(&bytes[HEADER..]);
        let file: Self = rmp_serde::from_read(&mut cursor)?;
        file.check_tables()?;
        if cursor.position() != (bytes.len() - HEADER) as u64 {
            return Err(Error::TrailingBytes);
        }
        Ok(file)
    }
}
