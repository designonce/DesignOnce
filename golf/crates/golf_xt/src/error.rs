/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

/// Why a file could not be read.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ParseError {
    /// The data is not XT: after any text header, the node data starts with neither `T`, `PS` nor
    /// `B`, or the text header has no `**END_OF_HEADER`. The text says which.
    #[error("not an XT transmit file: {0}")]
    NotXt(String),
    /// A variant of the format this reader does not read: a binary flag sequence that starts
    /// `PS` but is not `PS\0\0`. The text names it.
    #[error("{0} is not supported")]
    Unsupported(&'static str),
    /// The modeller version and schema strings after the flag sequence, or the numbers that
    /// follow them, could not be read, or the user field size is more than 1024.
    #[error("header at byte {offset}: {message}")]
    Header {
        /// Where reading failed, counted as [`StreamBreak::offset`] is.
        offset: usize,
        /// What was expected or found there.
        message: String,
    },
    /// The node sequence could not be followed to its terminator.
    #[error("node stream at byte {}, after {} nodes: {}", .0.offset, .0.nodes_read, .0.message)]
    Stream(StreamBreak),
}

/// Where and why reading the node sequence stopped before its terminator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamBreak {
    /// The byte offset in the node data: in a text file, in the data with line breaks and the
    /// spaces before them removed; in a binary file, from the start of the file.
    pub offset: usize,
    /// The number of nodes read in full before the break.
    pub nodes_read: usize,
    /// The node being read, when its index was reached.
    pub index: Option<u32>,
    /// The type of the node being read, when it was reached.
    pub node_type: Option<u16>,
    /// What was expected or found at the break.
    pub message: String,
}

/// Something read but not kept as written, or a part of the file that does not match the format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// What kind of issue it is.
    pub kind: IssueKind,
    /// The node the issue is about, when there is one.
    pub index: Option<u32>,
    /// A description for people, with the values involved.
    pub message: String,
}

/// What an [`Issue`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IssueKind {
    /// A keyword in the text header that is not `NAME=VALUE`.
    HeaderKeyword,
    /// The file names a schema that is neither the base schema nor known, and embeds no
    /// description of it, so the base schema was used.
    UnknownSchema,
    /// An embedded schema edit sequence whose field count differs from the count it declares.
    SchemaCount,
    /// A second node with an index already used; it is left out.
    DuplicateIndex,
    /// A node with index 0, which no pointer can reach.
    ZeroIndex,
    /// A backslash in text followed by a character that is not an escape; both are kept.
    UnknownEscape,
    /// Bytes after the terminator.
    TrailingData,
    /// The records of a deltas file after its first section could not be followed to the end;
    /// the records read before the break are kept.
    DeltasBreak,
}
