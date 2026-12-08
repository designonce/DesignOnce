/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::value::Id;

/// The error from [`StepData::parse`](crate::StepData::parse) when a file can't be read at all.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ParseError {
    /// The file does not start with `ISO-10303-21;`, after any UTF-8 byte order mark, spaces and
    /// comments.
    #[error("not a STEP physical file: it doesn't start with ISO-10303-21")]
    NotPart21,
    /// The file's sections are not in Part 21's form, outside any one instance or header record.
    #[error("line {line}: {message}")]
    Syntax {
        /// The line of the error, counted from 1.
        line: usize,
        /// What was expected, and the text near the error.
        message: String,
    },
}

/// The error from [`StepData::write`](crate::StepData::write) when data has no Part 21 form. An id
/// of `None` means the header.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum WriteError {
    /// A real that is not finite, which Part 21 has no form for.
    #[error("{} holds a real that is not finite", place(.0))]
    NotFinite(Option<Id>),
    /// An instance with no records.
    #[error("#{0} has no records")]
    NoRecords(Id),
    /// A name or binary value that would not read back as written.
    #[error("{} holds {text:?}, which is not {expected}", place(id))]
    Malformed {
        /// The instance that holds it, or `None` for the header.
        id: Option<Id>,
        /// The name or binary value.
        text: String,
        /// What it should be: a keyword, an enumeration or binary.
        expected: &'static str,
    },
}

/// `#id`, or the header for `None`.
fn place(id: &Option<Id>) -> String {
    match id {
        Some(id) => format!("#{id}"),
        None => "the header".to_string(),
    }
}

/// An instance or header record that was skipped: it couldn't be parsed, or
/// its id was used by an earlier instance, which is kept.
#[derive(Clone, Debug, PartialEq)]
pub struct ParseIssue {
    /// The instance's id, if that much could be read.
    pub id: Option<Id>,
    /// The line the instance starts on, counted from 1.
    pub line: usize,
    /// What was expected, and the text near the error.
    pub message: String,
}

/// The error from the accessors of [`StepData`](crate::StepData), [`Entity`](crate::Entity) and
/// [`Record`](crate::Record) when an entity can't be read as what it was expected to be.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DecodeError {
    /// No instance has the id.
    #[error("#{id} is missing")]
    Missing {
        /// The id looked up.
        id: Id,
    },
    /// The instance has no record with the expected name.
    #[error("#{id} is a {found}, not a {expected}")]
    WrongEntity {
        /// The instance's id.
        id: Id,
        /// The record name looked for.
        expected: String,
        /// The instance's name, as [`Entity::name`](crate::Entity::name) gives it.
        found: String,
    },
    /// A parameter is not of the expected kind.
    #[error("{entity} parameter {index}: expected {expected}, found {found}")]
    WrongValue {
        /// The record's name.
        entity: String,
        /// The parameter's index, from 0.
        index: usize,
        /// The kind of value expected, such as `"a number"`.
        expected: &'static str,
        /// The value found, as [`Value::describe`](crate::Value::describe) gives it, or
        /// `"nothing"`.
        found: String,
    },
    /// The record has fewer parameters than the index asked for.
    #[error("{entity} has no parameter {index}")]
    MissingParameter {
        /// The record's name.
        entity: String,
        /// The parameter's index, from 0.
        index: usize,
    },
}
