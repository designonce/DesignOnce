/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::io::Cursor;
use std::io::Write;

use crate::Error;
use crate::File;
use crate::Part;

/// Any schema change increments this: records are written as arrays of their fields in order.
pub const VERSION: u16 = 14;
const MAGIC: &[u8; 8] = b"GOLFTRNS";
const HEADER: usize = MAGIC.len() + size_of::<u16>();

impl File {
    /// The parts the file holds: a model's parts, or a change's added records and added parts.
    fn parts(&self) -> Vec<&Part> {
        match self {
            File::Model { model } => model.parts.iter().collect(),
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
    /// per part.
    fn check_tables(&self) -> Result<(), Error> {
        let open_body = |part: &&Part| {
            part.ownership.bodies.iter().any(|body| {
                !body.bounding.closed || !matches!(body.bounding.contents, crate::Members::Faces(_))
            })
        };
        if self.parts().iter().any(open_body) {
            return Err(Error::Invalid(
                "a body whose bounding shell is open, a wire or a point",
            ));
        }
        if let File::Model { model } = self
            && let Some(slots) = &model.script_slots
            && (model.script_uses.is_none() || slots.len() != model.parts.len())
        {
            return Err(Error::Invalid("invalid script topology layout table"));
        }
        if let File::Model { model } = self {
            model.validate_layout()?;
        }
        Ok(())
    }

    /// The file's bytes, as [`write_to`](Self::write_to) writes them.
    ///
    /// # Errors
    ///
    /// Those of [`write_to`](Self::write_to) but [`Error::Write`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        let mut output = Vec::new();
        self.write_to(&mut output)?;
        Ok(output)
    }

    /// Writes the header `GOLFTRNS`, [`VERSION`] as a little-endian `u16`, and the file as one
    /// MessagePack value.
    ///
    /// # Errors
    ///
    /// - [`Error::Invalid`] when a body's bounding shell is open, a wire or a point; when a
    ///   model's [`script_slots`](crate::Model::script_slots) has no script uses or not one row
    ///   per part; or when [`Model::validate_layout`](crate::Model::validate_layout) fails.
    /// - [`Error::Encode`] or [`Error::Write`] when encoding or writing fails.
    pub fn write_to(&self, output: &mut impl Write) -> Result<(), Error> {
        self.check_tables()?;
        output.write_all(MAGIC)?;
        output.write_all(&VERSION.to_le_bytes())?;
        rmp_serde::encode::write(output, self)?;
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
    /// - [`Error::Invalid`] when the bytes are not a transfer file, there are bytes after the
    ///   value, or the tables break a rule [`write_to`](Self::write_to) checks.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER || &bytes[..MAGIC.len()] != MAGIC {
            return Err(Error::Invalid("not a transfer file"));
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
            return Err(Error::Invalid("bytes after the end of the file"));
        }
        Ok(file)
    }
}
