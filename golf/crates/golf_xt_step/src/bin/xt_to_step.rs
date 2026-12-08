/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Converts Parasolid XT and supported CAD files to STEP.
//!
//! ```text
//! xt-to-step INPUT -o OUTPUT
//! ```
//!
//! The report goes to stderr. The exit status is non-zero only when nothing could be written.

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use golf_xt_step::Options;
use golf_xt_step::convert_path;

const USAGE: &str = "usage: xt-to-step INPUT -o OUTPUT";

fn main() -> ExitCode {
    let mut input = None;
    let mut output = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "-o" {
            output = args.next().map(PathBuf::from);
        } else if input.is_none() {
            input = Some(PathBuf::from(arg));
        } else {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    }
    let (Some(input), Some(output)) = (input, output) else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let name = input
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let converted = match convert_path(
        &input,
        &Options {
            name,
            ..Options::default()
        },
    ) {
        Ok(converted) => converted,
        Err(e) => {
            eprintln!("xt-to-step: {}: {e}", input.display());
            return ExitCode::FAILURE;
        }
    };
    eprint!("{}", converted.report);
    if converted.report.bodies.is_empty() {
        eprintln!("xt-to-step: {}: no body could be written", input.display());
        return ExitCode::FAILURE;
    }
    let text = match converted.step.write() {
        Ok(text) => text,
        Err(e) => {
            eprintln!("xt-to-step: {}: {e}", input.display());
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = fs::write(&output, text) {
        eprintln!("xt-to-step: {}: {e}", output.display());
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
