/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::geometry::FaceKey;

/// What a [`FaceNote`]'s text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FaceNoteKind {
    /// A callout or other annotation that points at the faces, such as a drawing's hole note.
    Callout,
    /// The name a file gives the faces.
    Name,
}

/// Text a file gives about some of a part's faces, kept with the faces through later edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceNote {
    /// The faces the text is about, each a face of the part. Empty only where an edit removed
    /// them all and no settle pass has run since.
    pub faces: Vec<FaceKey>,
    /// What the text is.
    pub kind: FaceNoteKind,
    /// The text, as the file gives it.
    pub text: String,
}
