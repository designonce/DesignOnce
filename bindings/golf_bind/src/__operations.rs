/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A record of Python calls that make a part or sketch or edit a part. It keeps each call's
//! name, arguments, time and outcome, and the parts it took and made, in the order they ran. Only
//! the thread that starts recording is recorded.

// The JavaScript wrappers do not record.
#![cfg_attr(not(feature = "python"), allow(dead_code))]

use std::cell::RefCell;
use std::time::Instant;

use crate::api;

struct Operation {
    owner: &'static str,
    name: &'static str,
    args: Vec<(&'static str, String)>,
    /// The file and line of the Python code that called it.
    caller: Option<(String, u32)>,
    millis: f64,
    /// A summary of what it made, or the error.
    outcome: Result<String, String>,
    /// The parts it took, as indexes into `Recording::parts`.
    inputs: Vec<usize>,
    /// The part it made, where it made one part.
    output: Option<usize>,
}

#[derive(Default)]
struct Recording {
    operations: Vec<Operation>,
    /// Snapshots of distinct input and output states, in the order first seen.
    parts: Vec<api::Part>,
}

impl Recording {
    /// Returns the index of this part version. Adds a snapshot on its first use.
    fn index(&mut self, part: &api::Part) -> usize {
        match self
            .parts
            .iter()
            .position(|p| p.part().key() == part.part().key())
        {
            Some(i) => i,
            None => {
                self.parts.push(part.snapshot());
                self.parts.len() - 1
            }
        }
    }
}

thread_local! {
    /// `None` when not recording.
    static RECORDED: RefCell<Option<Recording>> = const { RefCell::new(None) };
    /// The parts of the recording `take` gave last.
    static TAKEN: RefCell<Vec<api::Part>> = const { RefCell::new(Vec::new()) };
}

/// A call being recorded.
pub struct Started {
    owner: &'static str,
    name: &'static str,
    args: Vec<(&'static str, String)>,
    inputs: Vec<usize>,
    caller: Option<(String, u32)>,
    at: Instant,
}

/// Starts recording, forgetting what was recorded before.
pub fn start() {
    RECORDED.with_borrow_mut(|r| *r = Some(Recording::default()));
}

/// The operations recorded since `start`, as a JSON list, and stops recording.
pub fn take() -> String {
    let recording = RECORDED.with_borrow_mut(Option::take).unwrap_or_default();
    TAKEN.with_borrow_mut(|t| *t = recording.parts);
    serde_json::Value::Array(
        recording
            .operations
            .into_iter()
            .map(|op| {
                let (made, error) = match op.outcome {
                    Ok(made) => (Some(made), None),
                    Err(error) => (None, Some(error)),
                };
                serde_json::json!({
                    "owner": op.owner,
                    "name": op.name,
                    "args": op.args
                        .into_iter()
                        .map(|(name, value)| serde_json::json!([name, value]))
                        .collect::<Vec<_>>(),
                    "file": op.caller.as_ref().map(|(file, _)| file),
                    "line": op.caller.as_ref().map(|&(_, line)| line),
                    "millis": op.millis,
                    "made": made,
                    "error": error,
                    "inputs": op.inputs,
                    "output": op.output,
                })
            })
            .collect(),
    )
    .to_string()
}

/// The parts of the recording `take` gave last, which its operations' `inputs` and `output` index.
pub fn parts() -> api::Result<Vec<api::Part>> {
    TAKEN.with_borrow(|parts| parts.iter().map(api::Part::fork).collect())
}

/// The file and line that the innermost Python frame is at.
#[cfg(feature = "python")]
fn caller() -> Option<(String, u32)> {
    use pyo3::prelude::*;
    Python::attach(|py| {
        let frame = py
            .import("sys")
            .ok()?
            .call_method1("_getframe", (0,))
            .ok()?;
        let line = frame.getattr("f_lineno").ok()?.extract::<u32>().ok()?;
        let file = frame
            .getattr("f_code")
            .and_then(|code| code.getattr("co_filename"))
            .and_then(|f| f.extract::<String>())
            .ok()?;
        Some((file, line))
    })
}

#[cfg(not(feature = "python"))]
fn caller() -> Option<(String, u32)> {
    None
}

/// `None` when not recording, so `args` and `inputs` are not called.
pub fn begin<'a>(
    owner: &'static str,
    name: &'static str,
    args: impl FnOnce() -> Vec<(&'static str, String)>,
    inputs: impl FnOnce() -> Vec<&'a api::Part>,
) -> Option<Started> {
    let inputs = RECORDED.with_borrow_mut(|r| {
        let r = r.as_mut()?;
        Some(inputs().iter().map(|p| r.index(p)).collect())
    })?;
    Some(Started {
        owner,
        name,
        args: args(),
        inputs,
        caller: caller(),
        at: Instant::now(),
    })
}

pub fn finish(started: Option<Started>, outcome: Result<String, String>, part: Option<&api::Part>) {
    let Some(started) = started else {
        return;
    };
    let millis = started.at.elapsed().as_secs_f64() * 1e3;
    RECORDED.with_borrow_mut(|r| {
        if let Some(r) = r {
            let output = part.map(|p| r.index(p));
            if started.name == "move_by"
                && output.is_some()
                && started.inputs.first().copied() == output
            {
                return;
            }
            r.operations.push(Operation {
                owner: started.owner,
                name: started.name,
                args: started.args,
                caller: started.caller,
                millis,
                outcome,
                inputs: started.inputs,
                output,
            });
        }
    });
}

/// What an operation made, in a few words, and the parts in it.
pub trait Shape {
    fn summary(&self) -> String;

    /// The part, where it is one part.
    fn part(&self) -> Option<&api::Part> {
        None
    }

    /// Every part in it.
    fn parts(&self) -> Vec<&api::Part> {
        self.part().into_iter().collect()
    }
}

impl Shape for api::Part {
    fn summary(&self) -> String {
        format!("{} faces, {} edges", self.num_faces(), self.num_edges())
    }

    fn part(&self) -> Option<&api::Part> {
        Some(self)
    }
}

impl Shape for api::Sketch {
    fn summary(&self) -> String {
        "sketch".to_owned()
    }
}

impl<T: Shape> Shape for Vec<T> {
    fn summary(&self) -> String {
        format!("{} shapes", self.len())
    }

    fn parts(&self) -> Vec<&api::Part> {
        self.iter().flat_map(Shape::parts).collect()
    }
}

impl<T: Shape> Shape for &T {
    fn summary(&self) -> String {
        (**self).summary()
    }

    fn part(&self) -> Option<&api::Part> {
        (**self).part()
    }

    fn parts(&self) -> Vec<&api::Part> {
        (**self).parts()
    }
}

impl<T: Shape> Shape for Option<T> {
    fn summary(&self) -> String {
        self.as_ref()
            .map_or_else(|| "none".to_owned(), Shape::summary)
    }

    fn parts(&self) -> Vec<&api::Part> {
        self.as_ref().map_or_else(Vec::new, Shape::parts)
    }
}
