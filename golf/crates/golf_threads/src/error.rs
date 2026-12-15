/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

/// Why a thread could not be named, made or changed.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ThreadError {
    /// The text is not a designation in any series's spelling.
    #[error("`{text}` is not a thread designation: {expected}")]
    Syntax {
        /// The text as given.
        text: String,
        /// What was expected where the text stopped making sense.
        expected: String,
    },
    /// The designation is well formed, but its standard does not list the size, or the size with
    /// that pitch or series.
    #[error("{standard} does not list {thread}: {listed}")]
    NotListed {
        /// The thread that was asked for, as written.
        thread: String,
        /// The standard whose list was searched.
        standard: &'static str,
        /// The nearest threads the standard does list.
        listed: String,
    },
    /// The class is not one of the series's classes, or its standard gives no tolerance for it at
    /// this size.
    #[error("`{class}` is not a class of {thread}: {reason}")]
    Class {
        /// The thread the class was given for.
        thread: String,
        /// The class as given.
        class: String,
        /// Why it does not apply.
        reason: String,
    },
    /// The number of starts, or the lead, does not fit the thread.
    #[error("{thread} cannot have that lead: {reason}")]
    Starts {
        /// The thread the lead was given for.
        thread: String,
        /// Why it does not fit.
        reason: String,
    },
    /// A number is outside the range it must be in.
    #[error("{what} must be {requirement}; it is {value}")]
    Value {
        /// What the number is.
        what: &'static str,
        /// The range it must be in.
        requirement: &'static str,
        /// The number given.
        value: f64,
    },
}
