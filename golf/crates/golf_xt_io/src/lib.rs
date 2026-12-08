/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reads Parasolid XT files, and the SolidWorks, Solid Edge and NX files that hold XT data, into
//! golf assemblies.
//!
//! It converts the file to STEP data in memory with [`golf_xt_step`], then reads that data with
//! [`golf_step_io`]. So an [`XtRead`] holds the same [`StepRead`] as a STEP import, with the
//! converter's [`Report`] beside it.
//!
//! - [`read`] takes the bytes of a file: XT text (`.x_t`, `.xmt_txt`) or binary (`.x_b`,
//!   `.xmt_bin`), or a part file that holds XT (`.sldprt`, `.par`, `.psm`, an NX `.prt`).
//! - [`read_path`] takes a path. It also reads a SolidWorks assembly (`.sldasm`) and the
//!   component files it names, from the assembly's folder and the folders below.
//! - [`opens`] says whether [`read_path`] reads a path.
//!
//! Lengths in the assembly are in millimetres. The converter's fit tolerance and the distances in
//! its report are in metres, as in XT.
//!
//! # Examples
//!
//! ```no_run
//! use std::path::Path;
//!
//! use golf_xt_io::ReadOptions;
//!
//! let imported = golf_xt_io::read_path(Path::new("bracket.x_t"), &ReadOptions::default())?;
//! if !imported.is_complete() {
//!     eprintln!("some of the model was left out:\n{}", imported.report);
//! }
//! for (_, part) in imported.step.assembly.parts() {
//!     println!("a part with {} faces", part.faces().count());
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::path::Path;

use golf_step_io::StepRead;
use golf_xt_step::BodySkip;
use golf_xt_step::Report;

/// Settings for the converter and the STEP reader. The default uses the defaults of both.
#[derive(Clone, Debug, Default)]
pub struct ReadOptions {
    /// The converter's settings, with its fit tolerance in metres.
    pub convert: golf_xt_step::Options,
    /// The STEP reader's settings, with its lengths in millimetres.
    pub step: golf_step_io::ReadOptions,
}

/// An imported file: the STEP reader's result and the converter's report.
#[derive(Clone, Debug)]
pub struct XtRead {
    /// The assembly, names, colours and warnings the STEP reader made from the converted data.
    pub step: StepRead,
    /// What the converter wrote and what it left out.
    pub report: Report,
}

impl XtRead {
    /// Whether the converter kept every face and component and skipped only wires or acorns.
    /// The STEP reader's warnings, in [`StepRead::warnings`], are not part of this.
    pub fn is_complete(&self) -> bool {
        self.report.faces_left_out.is_empty()
            && self
                .report
                .solidworks_assembly
                .as_ref()
                .is_none_or(|assembly| {
                    assembly.components_left_out.is_empty() && !assembly.tree_truncated
                })
            && self
                .report
                .bodies_skipped
                .keys()
                .all(|reason| matches!(reason, BodySkip::Wire | BodySkip::Acorn))
    }
}

/// Why a file could not be imported.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The file could not be read, or converted to STEP data. Wraps any
    /// [`ConvertError`](golf_xt_step::ConvertError).
    #[error("XT conversion failed: {0}")]
    Convert(#[from] golf_xt_step::ConvertError),
    /// The converted STEP data could not be read. Wraps any
    /// [`ReadError`](golf_step_io::ReadError) of the STEP reader.
    #[error("STEP import failed: {0}")]
    Step(#[from] golf_step_io::ReadError),
}

/// The assembly in the bytes of an XT file, or of a part file that holds XT data.
///
/// # Errors
///
/// - [`ReadError::Convert`] when the bytes hold no CAD file this crate reads, no part, or a
///   SolidWorks assembly, whose parts are in other files: use [`read_path`] for one.
/// - [`ReadError::Step`] when the STEP reader refuses the converted data.
pub fn read(bytes: &[u8], options: &ReadOptions) -> Result<XtRead, ReadError> {
    let converted = golf_xt_step::convert_bytes(bytes, &options.convert)?;
    read_converted(converted, options)
}

/// The assembly in the file at `path`, read as [`read`] reads bytes. A SolidWorks assembly is
/// read with the component files it names. A component whose file is missing is left out and
/// counted in the [`Report`].
///
/// # Errors
///
/// - [`ReadError::Convert`] when the file cannot be read from disk (see
///   [`is_file_error`](ReadError::is_file_error)), holds no part, or no assembly component could
///   be placed.
/// - [`ReadError::Step`] when the STEP reader refuses the converted data.
pub fn read_path(path: &Path, options: &ReadOptions) -> Result<XtRead, ReadError> {
    let converted = golf_xt_step::convert_path(path, &options.convert)?;
    read_converted(converted, options)
}

/// The extensions of the files [`read_path`] reads: XT, and the containers that hold it.
const EXTENSIONS: [&str; 9] = [
    "x_t", "x_b", "xmt_txt", "xmt_bin", "sldprt", "sldasm", "par", "psm", "prt",
];

/// The first bytes of an OLE compound file.
const OLE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Whether [`read_path`] reads the file at `path`, by its extension, in any case. A `.prt` is
/// read only where it is an NX part, an OLE or `SPLMSSTR` container; a Creo part is text. Only a
/// `.prt` file is opened, to read its first eight bytes.
pub fn opens(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    if !EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(extension)) {
        return false;
    }
    if !extension.eq_ignore_ascii_case("prt") {
        return true;
    }
    let mut start = [0; 8];
    std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut start))
        .is_ok_and(|()| start == OLE || &start == b"SPLMSSTR")
}

impl ReadError {
    /// Whether the file could not be read from disk, as opposed to read and refused.
    pub fn is_file_error(&self) -> bool {
        matches!(self, Self::Convert(golf_xt_step::ConvertError::File { .. }))
    }
}

fn read_converted(
    converted: golf_xt_step::Converted,
    options: &ReadOptions,
) -> Result<XtRead, ReadError> {
    let step = golf_step_io::read_data(&converted.step, &options.step)?;
    Ok(XtRead {
        step,
        report: converted.report,
    })
}
