/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::error::Error;
use std::io;

use golf_simulation_system::RECORDING_FILE_VERSION;
use golf_simulation_system::SystemRecordingFile;

fn main() -> Result<(), Box<dyn Error>> {
    // Reading refuses another format or version.
    let mut recording: SystemRecordingFile = serde_json::from_reader(io::stdin().lock())?;
    recording.version = RECORDING_FILE_VERSION;
    serde_json::to_writer(io::stdout().lock(), &recording)?;
    Ok(())
}
