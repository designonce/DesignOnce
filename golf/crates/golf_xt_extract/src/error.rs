/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

/// Why a file could not be read at all.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExtractError {
    /// The bytes do not start as any format this crate reads.
    #[error("not a Parasolid, OLE or SolidWorks 2015 file")]
    UnknownFormat,
    /// The OLE header or directory is not usable.
    #[error("OLE compound file: {0}")]
    Ole(String),
    /// A file in the SolidWorks 2015 format has no section whose data can be read.
    #[error("SolidWorks 2015 container: no section could be read")]
    NoSections,
}
