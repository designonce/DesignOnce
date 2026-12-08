/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::error::Error;
use std::io;

use golf_simulation_system::RECORDING_FILE_FORMAT;
use golf_simulation_system::RECORDING_FILE_VERSION;
use golf_simulation_system::SystemRecordingFile;

fn main() -> Result<(), Box<dyn Error>> {
    let mut recording: SystemRecordingFile = serde_json::from_reader(io::stdin().lock())?;
    if recording.format != RECORDING_FILE_FORMAT || ![1, 2].contains(&recording.version) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a version 1 or 2 system recording",
        )
        .into());
    }
    recording.version = RECORDING_FILE_VERSION;
    serde_json::to_writer(io::stdout().lock(), &recording)?;
    Ok(())
}
