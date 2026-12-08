/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Converts Parasolid XT files into STEP data (AP214, millimetres), entity by entity, without
//! building golf parts.
//!
//! - [`convert`] takes one parsed [`XtFile`].
//! - [`convert_bytes`] takes any file [`golf_xt_extract`] reads, and converts every stream that
//!   holds the part into one STEP file.
//! - [`convert_path`] also reads a SolidWorks assembly and the component files it names.
//!
//! Each written body is one product with its own shape representation; each assembly is a product
//! that places its instances' parts. Geometry is written exactly where possible. An edge curve or
//! blend surface that STEP cannot hold exactly is fitted within [`Options::fit_tolerance`]. The
//! [`Report`] in each [`Converted`] counts what was written, fitted and left out.
//!
//! XT lengths are in metres, and so are the tolerances and distances in [`Options`] and
//! [`Report`]; the STEP data is in millimetres.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod convert;
mod fit;
mod report;
mod solidworks;
mod writer;

// Buck's unit-test target receives the integration test dependencies too.
use std::fs;
use std::path::Path;
use std::path::PathBuf;

use golf_step::StepData;
#[cfg(test)]
use golf_step_io as _;
#[cfg(test)]
use golf_test_data as _;
use golf_xt::XtFile;
use golf_xt_extract::Extracted;
use golf_xt_extract::PartSource;
use golf_xt_extract::XtStream;
pub use report::BlendFits;
pub use report::BodyForm;
pub use report::BodySkip;
pub use report::FitSource;
pub use report::Omission;
pub use report::Report;
pub use report::SolidWorksReport;
pub use report::WrittenBody;

/// The most control points a fitted edge curve may have; an edge that needs more is left out
/// with [`Omission::FitTooLarge`].
pub const MAX_FIT_CONTROL_POINTS: usize = fit::MAX_CONTROL_POINTS;

/// The default [`Options::fit_tolerance`], in metres (1e-4 mm): how far a fitted edge curve or
/// blend surface may be from the curve or surface it replaces. A design value, not a rounding
/// bound.
pub const DEFAULT_FIT_TOLERANCE: f64 = 1e-7;

/// Settings for a conversion. The default names the file `golf_xt_step` and uses
/// [`DEFAULT_FIT_TOLERANCE`].
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// The name in the header's `FILE_NAME`.
    pub name: String,
    /// The fit tolerance in metres for edge curves and blend surfaces.
    pub fit_tolerance: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            name: "golf_xt_step".to_owned(),
            fit_tolerance: DEFAULT_FIT_TOLERANCE,
        }
    }
}

/// The STEP data and what went into it.
#[derive(Clone, Debug)]
pub struct Converted {
    /// The STEP data, ready for [`StepData::write`].
    pub step: StepData,
    /// What the conversion wrote, fitted and left out.
    pub report: Report,
}

/// Why a file could not be converted to STEP.
#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    /// A file, or the folder of an assembly, could not be read or found on disk.
    #[error("could not read {path:?}: {source}")]
    File {
        /// The file or folder that could not be read.
        path: PathBuf,
        /// The error from the file system.
        #[source]
        source: std::io::Error,
    },
    /// The file is not a container [`golf_xt_extract`] can read, or its XT data could not be
    /// taken out of it. Wraps any [`ExtractError`](golf_xt_extract::ExtractError).
    #[error(transparent)]
    Extract(#[from] golf_xt_extract::ExtractError),
    /// The STEP data could not be written as text. Wraps any
    /// [`WriteError`](golf_step::WriteError).
    #[error(transparent)]
    Write(#[from] golf_step::WriteError),
    /// The bytes hold a SolidWorks assembly, whose components are in other files: convert it with
    /// [`convert_path`].
    #[error("pass a file path to convert a SolidWorks assembly and locate its components")]
    AssemblyNeedsPath,
    /// A SolidWorks assembly holds no component tree that could be read.
    #[error("no readable SolidWorks assembly component tree")]
    NoComponentTree,
    /// No component of a SolidWorks assembly could be placed. The [`Report`] says why each one
    /// was left out.
    #[error("no SolidWorks component could be placed\n{0}")]
    EmptyAssembly(Box<Report>),
    /// An XT stream could not be parsed, even as far as its data reads.
    #[error("XT stream {stream}: {source}")]
    Parse {
        /// The name of the stream in its container.
        stream: String,
        /// The error from the XT parser.
        #[source]
        source: golf_xt::ParseError,
    },
    /// An XT stream that should hold the part has no data.
    #[error("XT stream {stream} holds no data")]
    NoData {
        /// The name of the stream in its container.
        stream: String,
    },
    /// The streams that could hold the part were read and none has a face.
    #[error("the file holds no body: no stream that could hold the part has a face")]
    NoBody,
    /// No stream could hold a part, as in an assembly file, whose geometry is in other files.
    #[error("the file holds no part: no stream could hold one")]
    NoPart,
}

/// The STEP data of the bodies and assemblies of one XT stream.
///
/// # Errors
///
/// Always returns `Ok`: a body or face that cannot be written is counted in the [`Report`]
/// instead.
pub fn convert(file: &XtFile, options: &Options) -> Result<Converted, ConvertError> {
    let mut writer = writer::Writer::new(&options.name);
    let mut report = Report::default();
    convert::stream(
        file,
        0,
        options.fit_tolerance,
        &[],
        &mut writer,
        &mut report,
    );
    Ok(Converted {
        step: writer.finish(),
        report,
    })
}

/// The STEP data of a Parasolid file, or of the streams of a SolidWorks, Solid Edge or NX file
/// that hold its part. A stream whose node data breaks is converted as far as it reads, and
/// counted in [`Report::streams_cut_short`].
///
/// # Errors
///
/// - [`ConvertError::Extract`] when the bytes are not a file [`golf_xt_extract`] reads.
/// - [`ConvertError::AssemblyNeedsPath`] for a SolidWorks assembly.
/// - [`ConvertError::NoBody`] or [`ConvertError::NoPart`] when no stream holds a part.
/// - [`ConvertError::NoData`] or [`ConvertError::Parse`] when a stream that holds the part
///   cannot be read.
pub fn convert_bytes(bytes: &[u8], options: &Options) -> Result<Converted, ConvertError> {
    let extracted = golf_xt_extract::extract(bytes)?;
    if extracted.is_solidworks_assembly() {
        return Err(ConvertError::AssemblyNeedsPath);
    }
    convert_extracted(&extracted, options)
}

/// The STEP data of the CAD file at `path`, as [`convert_bytes`] gives it. A SolidWorks assembly
/// (a `.sldasm` file, or a file that holds an assembly's component tree) is converted with the
/// component files found in the folder that holds it and the folders below.
///
/// # Errors
///
/// The errors of [`convert_bytes`] except [`ConvertError::AssemblyNeedsPath`], and:
///
/// - [`ConvertError::File`] when the file, or an assembly's folder, cannot be read.
/// - [`ConvertError::NoComponentTree`] or [`ConvertError::EmptyAssembly`] for an assembly with
///   no component tree, or with no component that could be placed.
pub fn convert_path(path: &Path, options: &Options) -> Result<Converted, ConvertError> {
    let extracted = extract_path(path)?;
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("sldasm"))
        || extracted.is_solidworks_assembly()
    {
        return solidworks::convert_assembly(path, &extracted, options);
    }
    convert_extracted(&extracted, options)
}

/// The STEP text and [`Report`] of the SolidWorks assembly at `path`, converted as
/// [`convert_path`] converts it, whatever the file's extension.
///
/// # Errors
///
/// - [`ConvertError::File`] or [`ConvertError::Extract`] when the file cannot be read.
/// - [`ConvertError::NoComponentTree`] or [`ConvertError::EmptyAssembly`] as for
///   [`convert_path`].
/// - [`ConvertError::Write`] when the STEP data cannot be written as text.
pub fn convert_assembly(path: &Path, options: &Options) -> Result<(String, Report), ConvertError> {
    let converted = solidworks::convert_assembly(path, &extract_path(path)?, options)?;
    Ok((converted.step.write()?, converted.report))
}

fn extract_path(path: &Path) -> Result<Extracted, ConvertError> {
    let bytes = fs::read(path).map_err(|source| ConvertError::File {
        path: path.to_owned(),
        source,
    })?;
    Ok(golf_xt_extract::extract(&bytes)?)
}

fn convert_extracted(extracted: &Extracted, options: &Options) -> Result<Converted, ConvertError> {
    match extracted.part.source {
        PartSource::NoBody => return Err(ConvertError::NoBody),
        PartSource::NoPart => return Err(ConvertError::NoPart),
        PartSource::File
        | PartSource::Partition
        | PartSource::FeatureBodies
        | PartSource::Model => {}
    }
    let mut writer = writer::Writer::new(&options.name);
    let mut report = Report::default();
    let appearances = golf_sw_features::appearances(extracted);
    for (index, stream) in extracted.main_streams().enumerate() {
        let (file, cut_short) = parse_stream(stream)?;
        report.streams_cut_short += usize::from(cut_short);
        convert::stream(
            &file,
            index,
            options.fit_tolerance,
            &appearances,
            &mut writer,
            &mut report,
        );
    }
    Ok(Converted {
        step: writer.finish(),
        report,
    })
}

fn parse_stream(stream: &XtStream) -> Result<(XtFile, bool), ConvertError> {
    let data = stream.data.as_deref().ok_or_else(|| ConvertError::NoData {
        stream: stream.name.clone(),
    })?;
    let parse_error = |source| ConvertError::Parse {
        stream: stream.name.clone(),
        source,
    };
    match XtFile::parse(data) {
        Ok(file) => Ok((file, false)),
        Err(golf_xt::ParseError::Stream(_)) => {
            Ok((XtFile::parse_partial(data).map_err(parse_error)?, true))
        }
        Err(source) => Err(parse_error(source)),
    }
}
