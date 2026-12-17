/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use serde::Deserialize;
use serde::Serialize;

use crate::Phase;

/// Why a request gave no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The script is not valid Python.
    Syntax,
    /// A parameter the script does not have, or a value of another type.
    Parameter,
    /// The script imports a package that is not installed.
    Import,
    /// The script shows no part.
    NoShow,
    /// The script raised an exception.
    Script,
    /// A golf function the script called gave an error.
    Golf,
    /// The kernel panicked; the worker is restarted.
    KernelPanic,
    /// A part was shown twice, or two parts share a name.
    Show,
    /// No part, entity or version of that name or id.
    NotFound,
    /// There is no current version yet.
    NoVersion,
    /// A phase ran past its time limit; the worker is restarted.
    Timeout,
    /// The worker used more memory than its limit; it is restarted.
    OutOfMemory,
    /// The worker stopped without replying; it is restarted.
    Crashed,
    /// The client cancelled the request; the worker is restarted.
    Cancelled,
    /// Reading or writing a file failed.
    Io,
    /// The renderer could not draw the images.
    Render,
    /// The request is not one this program understands.
    BadRequest,
    /// The live page's process may have run the command, and its outcome did not reach this one.
    OutcomeUnknown,
}

impl ErrorKind {
    pub const ALL: [ErrorKind; 18] = [
        ErrorKind::Syntax,
        ErrorKind::Parameter,
        ErrorKind::Import,
        ErrorKind::NoShow,
        ErrorKind::Script,
        ErrorKind::Golf,
        ErrorKind::KernelPanic,
        ErrorKind::Show,
        ErrorKind::NotFound,
        ErrorKind::NoVersion,
        ErrorKind::Timeout,
        ErrorKind::OutOfMemory,
        ErrorKind::Crashed,
        ErrorKind::Cancelled,
        ErrorKind::Io,
        ErrorKind::Render,
        ErrorKind::BadRequest,
        ErrorKind::OutcomeUnknown,
    ];

    /// The commands worth trying next.
    pub fn next(self) -> &'static [&'static str] {
        match self {
            ErrorKind::Syntax
            | ErrorKind::Parameter
            | ErrorKind::Import
            | ErrorKind::NoShow
            | ErrorKind::Script
            | ErrorKind::Show => &["build"],
            ErrorKind::Golf => &["docs", "inspect"],
            ErrorKind::KernelPanic | ErrorKind::Crashed => &["context", "docs"],
            ErrorKind::NotFound => &["context", "inspect"],
            ErrorKind::NoVersion => &["build"],
            ErrorKind::Timeout | ErrorKind::OutOfMemory => &["context", "docs"],
            ErrorKind::Cancelled => &["context"],
            ErrorKind::Io => &["context"],
            ErrorKind::Render => &["context", "inspect"],
            ErrorKind::BadRequest => &["docs"],
            ErrorKind::OutcomeUnknown => &["context"],
        }
    }
}

/// An error reply: its kind, what happened, and what to try next, and where they are known the
/// details.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ErrorReply {
    pub kind: ErrorKind,
    pub message: String,
    #[serde(default)]
    pub next: Vec<String>,
    #[serde(flatten)]
    pub details: Box<Details>,
}

/// Where an error happened, as far as it is known.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Details {
    /// The phase that was running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<Phase>,
    /// The script's line the error is at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    /// The Python traceback, the script's frames only where it is the script's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traceback: Option<String>,
    /// For a golf error: its kind, operation and entity ids.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub golf: Option<GolfErrorDetail>,
    /// What the script printed before the error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// The checks an analysis made before the error, as `check` recorded them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<serde_json::Value>,
}

/// A golf error's kind, operation and the entities it is about. The three lists are aligned: slot
/// `i` of each describes the same entity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GolfErrorDetail {
    pub kind: String,
    pub operation: String,
    /// Each entity's stable ID, or `null` where its history is not known.
    pub entities: Vec<Option<String>>,
    /// Each entity's exact record key, such as `Face(3v1)`, valid only for the revision the error
    /// is about.
    pub debug_record_keys: Vec<String>,
    /// The zero-based operand each entity belongs to, or `null` where it is not known.
    pub operand_indices: Vec<Option<usize>>,
}

impl ErrorReply {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            next: kind.next().iter().map(|s| (*s).to_owned()).collect(),
            details: Box::default(),
        }
    }

    pub fn in_phase(mut self, phase: Phase) -> Self {
        self.details.phase = Some(phase);
        self
    }
}

impl core::fmt::Display for ErrorReply {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ErrorReply {}
