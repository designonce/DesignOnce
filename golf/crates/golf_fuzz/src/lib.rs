/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Fuzzing for golf's file readers: STEP, Parasolid XT (text and binary) and SolidWorks parts.
//! Each [`Target`] reads changed copies of the corpus files and fails on a panic or a read that
//! takes too long. See the README for how to run it.

#![forbid(unsafe_code)]

pub mod mutate;

use std::fs;
use std::io;
use std::panic;
use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// A reader to fuzz.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Target {
    /// `golf_step::StepData::parse` on STEP files.
    StepParse,
    /// `golf_step_io::read`: STEP files into parts.
    StepRead,
    /// `golf_xt::XtFile::parse` and `golf_xt::model::Model::build` on XT text and binary files.
    XtParse,
    /// `golf_xt_io::read`: XT files into parts.
    XtRead,
    /// `golf_xt_extract::extract` and `golf_sw_features::from_extracted` on SolidWorks files.
    Sldprt,
    /// `golf_xt_io::read`: SolidWorks files into parts.
    SldprtRead,
}

impl Target {
    /// Whether a corpus file is a seed of this target, by its extension.
    pub fn takes(self, path: &Path) -> bool {
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match self {
            Self::StepParse | Self::StepRead => matches!(extension.as_str(), "step" | "stp"),
            Self::XtParse | Self::XtRead => matches!(extension.as_str(), "x_t" | "x_b"),
            Self::Sldprt | Self::SldprtRead => matches!(extension.as_str(), "sldprt" | "sldasm"),
        }
    }

    /// Whether this target reads whole parts, which is slow on large files.
    pub fn builds_parts(self) -> bool {
        matches!(self, Self::StepRead | Self::XtRead | Self::SldprtRead)
    }

    /// Reads `bytes` as this target does. Errors are expected and ignored; a panic is a failure.
    pub fn run(self, bytes: &[u8]) {
        match self {
            Self::StepParse => {
                let _ = golf_step::StepData::parse(bytes);
            }
            Self::StepRead => {
                let _ = golf_step_io::read(bytes, &Default::default());
            }
            Self::XtParse => {
                if let Ok(file) = golf_xt::XtFile::parse(bytes) {
                    let _ = golf_xt::model::Model::build(&file);
                }
            }
            Self::XtRead | Self::SldprtRead => {
                let _ = golf_xt_io::read(bytes, &Default::default());
            }
            Self::Sldprt => {
                if let Ok(extracted) = golf_xt_extract::extract(bytes) {
                    let _ = golf_sw_features::from_extracted(&extracted);
                }
            }
        }
    }

    /// The seeds of this target in `folders`: its files, and for the XT targets also the XT
    /// streams inside the SolidWorks files there. Files over `max_bytes` are left out.
    pub fn seeds(self, folders: &[PathBuf], max_bytes: usize) -> io::Result<Vec<Seed>> {
        let mut seeds = Vec::new();
        for folder in folders {
            for path in files(folder)? {
                if self.takes(&path) {
                    seeds.push(Seed {
                        name: path.display().to_string(),
                        bytes: fs::read(&path)?,
                    });
                } else if matches!(self, Self::XtParse | Self::XtRead) && Self::Sldprt.takes(&path)
                {
                    seeds.extend(streams(&path)?);
                }
            }
        }
        seeds.retain(|seed| seed.bytes.len() <= max_bytes);
        seeds.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(seeds)
    }
}

/// One input file to start from.
#[derive(Clone, Debug)]
pub struct Seed {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Every file under `folder`, in any depth.
fn files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            found.extend(files(&path)?);
        } else {
            found.push(path);
        }
    }
    Ok(found)
}

/// The XT streams inside the SolidWorks file at `path`.
fn streams(path: &Path) -> io::Result<Vec<Seed>> {
    let Ok(extracted) = golf_xt_extract::extract(&fs::read(path)?) else {
        return Ok(Vec::new());
    };
    Ok(extracted
        .streams
        .into_iter()
        .filter_map(|stream| {
            Some(Seed {
                name: format!("{}:{}", path.display(), stream.name),
                bytes: stream.data?,
            })
        })
        .collect())
}

/// What reading one input did.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Read,
    Panicked(String),
    TimedOut,
}

/// Runs a target's reads on one thread of its own, so a panic is caught and a read that does not
/// finish is noticed.
pub struct Runner {
    inputs: mpsc::Sender<Vec<u8>>,
    outcomes: mpsc::Receiver<Option<String>>,
}

impl Runner {
    pub fn new(target: Target) -> Self {
        let (inputs, received) = mpsc::channel::<Vec<u8>>();
        let (sent, outcomes) = mpsc::channel();
        thread::spawn(move || {
            for input in received {
                let outcome = panic::catch_unwind(|| target.run(&input))
                    .err()
                    .map(|payload| panic_message(payload.as_ref()));
                if sent.send(outcome).is_err() {
                    break;
                }
            }
        });
        Self { inputs, outcomes }
    }

    /// Reads `input`. After [`Outcome::TimedOut`] the runner's thread is still busy, and the
    /// runner gives `TimedOut` for every later input.
    pub fn run(&self, input: Vec<u8>, timeout: Duration) -> Outcome {
        if self.inputs.send(input).is_err() {
            return Outcome::TimedOut;
        }
        match self.outcomes.recv_timeout(timeout) {
            Ok(None) => Outcome::Read,
            Ok(Some(message)) => Outcome::Panicked(message),
            Err(_) => Outcome::TimedOut,
        }
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with no message".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_takes_files_by_extension_in_any_case() {
        assert!(Target::StepParse.takes(Path::new("a/b.STP")));
        assert!(Target::XtRead.takes(Path::new("b.x_b")));
        assert!(Target::Sldprt.takes(Path::new("c.SLDPRT")));
        assert!(!Target::XtParse.takes(Path::new("c.SLDPRT")));
        assert!(!Target::StepRead.takes(Path::new("cube.stl")));
    }

    #[test]
    fn the_runner_reports_a_read_and_rejected_input() {
        let runner = Runner::new(Target::StepParse);
        let second = Duration::from_secs(1);
        assert_eq!(
            runner.run(b"not a STEP file".to_vec(), second),
            Outcome::Read
        );
        assert_eq!(runner.run(Vec::new(), second), Outcome::Read);
    }
}
