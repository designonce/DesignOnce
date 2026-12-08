/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Finding and decompressing the Parasolid XT streams stored inside SolidWorks, Solid Edge and NX
//! files, with every other section of the container kept too.
//!
//! - [`sniff`] names a file's [`Format`] from its first bytes.
//! - [`extract`] reads the container and returns an [`Extracted`]: its [`Section`]s, decompressed,
//!   and the [`XtStream`]s found in them. [`extract_with`] does the same within the size limits of
//!   an [`Options`].
//! - [`Extracted::part`] is a [`PartChoice`]: the streams that hold the part as the user last saw
//!   it, and why. [`Extracted::main_streams`] gives those streams.
//!
//! The crate reads SolidWorks files in the OLE compound file format (2014 and earlier) and in the
//! format of 2015 and later; Solid Edge and NX parts in the OLE format; NX parts that start
//! `SPLMSSTR`; and plain XT text and binary files. A part of the file that cannot be read is
//! listed as an [`Issue`], and the rest is kept. The XT bytes are not parsed beyond their header,
//! except to count the bodies and faces of each [`Candidate`].
//!
//! # Examples
//!
//! ```no_run
//! let bytes = std::fs::read("bracket.sldprt")?;
//! let extracted = golf_xt_extract::extract(&bytes)?;
//! for stream in extracted.main_streams() {
//!     println!("{}: {} bytes", stream.name, stream.size);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod block;
mod checksum;
mod choice;
mod error;
mod inflate;
mod ole;
mod section;
mod solidworks;
mod sw2015;
mod xt;

pub use choice::Bodies;
pub use choice::BodyFaces;
pub use choice::Candidate;
pub use choice::ConfigurationBasis;
pub use choice::PartChoice;
pub use choice::PartSource;
pub use error::ExtractError;
pub use section::SectionKind;
pub use xt::XtEncoding;
pub use xt::XtGuise;
pub use xt::XtHeader;

/// The kind of file, from its first bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// A Parasolid text transmit file (`.x_t`).
    XtText,
    /// A Parasolid binary transmit file (`.x_b`), neutral or bare.
    XtBinary,
    /// An OLE2 compound file: SolidWorks 2014 and earlier, Solid Edge, NX.
    Ole,
    /// The container SolidWorks 2015 and later write.
    SolidWorks2015,
    /// An NX part starting `SPLMSSTR` (NX 12 and later). Its container is not
    /// read; its XT streams are found as zlib data anywhere in the file.
    Splmsstr,
    /// None of the others.
    Unknown,
}

/// The format of `bytes`, from their start; it does not check the rest.
pub fn sniff(bytes: &[u8]) -> Format {
    if bytes.starts_with(&ole::SIGNATURE) {
        Format::Ole
    } else if sw2015::looks_like(bytes) {
        Format::SolidWorks2015
    } else if bytes.starts_with(b"SPLMSSTR") {
        Format::Splmsstr
    } else {
        match xt::sniff(bytes) {
            Some(XtEncoding::Text) => Format::XtText,
            Some(XtEncoding::NeutralBinary | XtEncoding::BareBinary) => Format::XtBinary,
            None => Format::Unknown,
        }
    }
}

/// Limits on what [`extract_with`] decompresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// The largest decompressed size of one section or XT stream. A larger one
    /// is listed with `data: None` and an issue.
    pub max_stream_bytes: usize,
    /// The largest total of decompressed bytes kept for one file. Sections
    /// and streams past it are listed with `data: None` and an issue.
    pub max_total_bytes: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            max_stream_bytes: 512 << 20,
            max_total_bytes: 2 << 30,
        }
    }
}

/// Everything read from one file.
#[derive(Clone, Debug)]
pub struct Extracted {
    /// The kind of file, as [`sniff`] gives it.
    pub format: Format,
    /// Every section or stream of the container, in file order (2015 format)
    /// or directory order (OLE). A plain XT file is one section.
    pub sections: Vec<Section>,
    /// Every XT transmit stream found in the sections, in section order.
    pub streams: Vec<XtStream>,
    /// The configurations the file names, by increasing id.
    pub configurations: Vec<Configuration>,
    /// The SolidWorks document version, from the `_MO_VERSION_<n>` folder
    /// (e.g. 9000), when there is one.
    pub document_version: Option<u32>,
    /// What could not be read, with the rest kept.
    pub issues: Vec<Issue>,
    /// The streams that hold the part as the user last saw it, and why.
    pub part: PartChoice,
}

/// One section (2015 format) or stream (OLE) of the container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// The path, with `/` between storage names, and a trailing `__ZLB`
    /// removed (as in the 2015 format, which has none).
    pub name: String,
    /// What the section holds, from its name.
    pub kind: SectionKind,
    /// The configuration id in a name such as `Contents/Config-2-Partition`.
    pub configuration: Option<u32>,
    /// How the section's bytes are stored in the file.
    pub encoding: SectionEncoding,
    /// The file offset of the section's header (2015 format); `None` in an
    /// OLE file, where a stream's sectors need not be contiguous.
    pub offset: Option<u64>,
    /// The size as stored in the file.
    pub stored_size: u64,
    /// The size once decoded, as the container states it.
    pub size: u64,
    /// The decoded bytes; `None` when over a limit or damaged, with an issue.
    pub data: Option<Vec<u8>>,
}

/// How a section's bytes are stored in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionEncoding {
    /// As they are: a plain OLE stream or a plain XT file.
    Stored,
    /// Raw deflate in a 2015-format record.
    Deflate,
    /// An OLE stream named `...__ZLB`, holding one SolidWorks zlib block.
    SolidWorksZlib,
}

/// One XT transmit stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XtStream {
    /// The section name, with `#<n>` added for the n-th stream (from 1) of a
    /// section that holds more than one.
    pub name: String,
    /// Index into [`Extracted::sections`].
    pub section: usize,
    /// Where the stream starts in the section's data: its SolidWorks zlib
    /// block, or the stream itself when stored uncompressed.
    pub offset: usize,
    /// What the stream holds, from its section and its header.
    pub kind: StreamKind,
    /// The configuration id of its section, as [`Section::configuration`].
    pub configuration: Option<u32>,
    /// What the start of the stream says about it.
    pub header: XtHeader,
    /// The decompressed size: as its SolidWorks block states, or the length
    /// of an uncompressed stream.
    pub size: u64,
    /// False for an uncompressed stream whose length is not stored: it then
    /// runs to the next stream or the end of its section, and may end with
    /// bytes that are not XT.
    pub length_known: bool,
    /// The XT bytes, exactly as Parasolid wrote them; `None` when over a limit.
    pub data: Option<Vec<u8>>,
}

/// What an XT stream holds, from its section and its header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StreamKind {
    /// A configuration's model: the partition in `Config-<n>-Partition`.
    Partition,
    /// The deltas after a partition, which Parasolid uses to roll it back.
    Deltas,
    /// The partition in `Config-<n>-GhostPartition`.
    GhostPartition,
    /// Deltas in `Config-<n>-GhostPartition`.
    GhostDeltas,
    /// A body stored with the features (`ResolvedFeatures`, or `Config-<n>`
    /// in older files).
    FeatureBody,
    /// A body stored with an assembly's mates (`Config-<n>-MatesList`).
    MateBody,
    /// A plain XT file passed to [`extract`].
    File,
    /// A whole model as one part (Solid Edge's `PARASOLID/STREAM<n>.X_B`).
    Model,
    /// Solid Edge's sketch partition.
    Sketch,
    /// Any other pairing of section and header.
    Other,
}

/// A configuration named by the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Configuration {
    /// The id in section names (`Contents/Config-<id>`).
    pub id: u32,
    /// The name the file gives it, when it gives one.
    pub name: Option<String>,
    /// Whether the file records this as the configuration last active.
    pub active: bool,
}

/// Something that could not be read; the rest of the file is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// The section it concerns, when there is one.
    pub section: Option<String>,
    /// What could not be read.
    pub kind: IssueKind,
}

/// What could not be read in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// Over [`Options::max_stream_bytes`] or [`Options::max_total_bytes`].
    OverLimit {
        /// The decompressed size, in bytes, as the file states it.
        size: u64,
    },
    /// Data that did not decompress, or not to the stated size or checksum.
    Damaged {
        /// What was wrong with the data.
        reason: String,
    },
    /// Records in a 2015-format file that look like section headers but do
    /// not hold valid data; SolidWorks writes such records between sections.
    UnusedRecords {
        /// The number of such records.
        count: usize,
    },
    /// A structure of the container (an OLE sector chain or directory, or
    /// the records of a 2015-format file) that could not be followed in full.
    Structure {
        /// What could not be followed.
        reason: String,
    },
}

/// The container in `bytes`, read with the default [`Options`].
///
/// # Errors
///
/// As [`extract_with`].
pub fn extract(bytes: &[u8]) -> Result<Extracted, ExtractError> {
    extract_with(bytes, &Options::default())
}

/// The container in `bytes`: every section, decompressed within the limits of `options`, and
/// every XT stream in them.
///
/// # Errors
///
/// Fails only when the format is not known or its structure cannot be followed at all:
///
/// - [`ExtractError::UnknownFormat`] when [`sniff`] gives [`Format::Unknown`].
/// - [`ExtractError::Ole`] when an OLE file's header or directory is not usable.
/// - [`ExtractError::NoSections`] when a 2015-format file has no section that can be read.
pub fn extract_with(bytes: &[u8], options: &Options) -> Result<Extracted, ExtractError> {
    let format = sniff(bytes);
    let mut budget = section::Budget::new(options);
    let mut extracted = match format {
        Format::XtText | Format::XtBinary | Format::Splmsstr => {
            xt::extract_file(format, bytes, &mut budget)
        }
        Format::Ole => ole::extract(bytes, &mut budget)?,
        Format::SolidWorks2015 => sw2015::extract(bytes, &mut budget)?,
        Format::Unknown => return Err(ExtractError::UnknownFormat),
    };
    if format == Format::Splmsstr {
        block::find_zlib_streams(&mut extracted, &mut budget);
    } else if !matches!(format, Format::XtText | Format::XtBinary) {
        block::unwrap_zlb_sections(&mut extracted, &mut budget);
        block::find_streams(&mut extracted, &mut budget);
        solidworks::describe(&mut extracted);
    }
    extracted.part = choice::choose(&extracted);
    Ok(extracted)
}

impl Extracted {
    pub(crate) fn new(format: Format) -> Extracted {
        Extracted {
            format,
            sections: Vec::new(),
            streams: Vec::new(),
            configurations: Vec::new(),
            document_version: None,
            issues: Vec::new(),
            part: PartChoice {
                source: PartSource::NoPart,
                configuration: None,
                configuration_basis: None,
                streams: Vec::new(),
                candidates: Vec::new(),
            },
        }
    }

    /// The first section with this name.
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|section| section.name == name)
    }

    /// The SolidWorks release (a year) that writes [`document_version`](Self::document_version),
    /// for versions from 5000 (SolidWorks 2012) in steps of 1000, one per year.
    pub fn solidworks_release(&self) -> Option<u32> {
        self.document_version
            .filter(|&version| version >= 5000 && version % 1000 == 0)
            .map(|version| 2007 + version / 1000)
    }

    /// The configuration the file records as last active.
    pub fn active_configuration(&self) -> Option<&Configuration> {
        self.configurations
            .iter()
            .find(|configuration| configuration.active)
    }

    /// The first of [`main_streams`](Self::main_streams); `None` when the file holds no
    /// body ([`PartChoice::source`] says why).
    pub fn main_stream(&self) -> Option<&XtStream> {
        self.main_streams().next()
    }

    /// The streams that together hold the part as the user last saw it, as
    /// [`part`](Self::part) chose them.
    pub fn main_streams(&self) -> impl Iterator<Item = &XtStream> {
        self.part
            .streams
            .iter()
            .filter_map(|&at| self.streams.get(at))
    }
}
