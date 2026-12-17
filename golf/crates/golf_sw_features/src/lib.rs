/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reading the feature tree (the operation history) of SolidWorks part and assembly files into
//! data.
//!
//! [`read`] takes a file's bytes, and [`from_extracted`] takes a container that
//! [`golf_xt_extract`] has read. Both return a [`Document`], which holds:
//!
//! - the feature list of `swXmlContents/KeyWords`, as a [`KeywordList`];
//! - one [`FeatureTree`] per configuration: the [`Record`]s of its objects that own a name, with
//!   their [`Parameter`]s, [`Sketch`]es and [`FaceRef`]s, its [`HoleWizard`]s and its
//!   [`CosmeticThread`]s;
//! - the SolidWorks attributes of the part stream's faces and edges, as a [`PartitionTopology`];
//! - an assembly's components, as an [`Assembly`] ([`read_assembly`] reads only these);
//! - the colours of the active configuration, as [`Appearance`]s ([`appearances`] reads only
//!   these).
//!
//! [`threads`] reads only the threads of the active configuration's tapped holes and cosmetic
//! threads.
//!
//! [`operation_listing`] gives a rough operation sequence with sources and unresolved values.
//! [`check`] compares the decoded data with the file's other sources and returns [`Checks`].
//! [`to_json`] writes a [`Document`] as JSON. The [`archive`] module reads the object encoding of
//! the feature sections.
//!
//! The format has no published description. Values decoded from their position in the bytes say
//! how sure they are with a [`Certainty`]. Lengths are in metres and angles in radians, as the
//! file stores them, unless a field says otherwise.
//!
//! # Examples
//!
//! ```no_run
//! let bytes = std::fs::read("bracket.sldprt")?;
//! let document = golf_sw_features::read(&bytes)?;
//! for tree in document.trees.iter().filter(|tree| tree.active) {
//!     for record in tree.records.iter().filter(|record| record.id.is_some()) {
//!         println!("{} ({:?})", record.name, record.class_name);
//!     }
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod appearance;
pub mod archive;
mod assembly;
mod check;
pub mod classes;
mod holes;
mod json;
mod keywords;
mod listing;
mod sketch;
mod threads;
mod topology;
mod tree;
mod walk;
mod xml;

pub use appearance::Appearance;
pub use appearance::AppearanceTarget;
pub use appearance::appearances;
pub use assembly::Assembly;
pub use assembly::Component;
pub use assembly::read_assembly;
pub use assembly::read_assembly_for_configuration;
pub use check::Checks;
pub use check::check;
use golf_xt_extract::Extracted;
pub use holes::HoleThread;
pub use holes::HoleWizard;
pub use holes::ThreadLength;
pub use json::to_json;
pub use keywords::KeywordConfiguration;
pub use keywords::KeywordDimension;
pub use keywords::KeywordFeature;
pub use keywords::KeywordList;
pub use listing::OperationCounts;
pub use listing::OperationListing;
pub use listing::operation_listing;
pub use sketch::Sketch;
pub use sketch::SketchArc;
pub use sketch::SketchLine;
pub use sketch::SketchPoint;
pub use threads::CosmeticThread;
pub use threads::PartThreads;
pub use threads::StandaloneThread;
pub use threads::ThreadEnd;
pub use threads::threads;
pub use topology::AttributeValue;
pub use topology::EntityAttributes;
pub use topology::FaceId;
pub use topology::FaceRef;
pub use topology::FeatureEntity;
pub use topology::PartitionTopology;
pub use topology::XtAttribute;
pub use tree::ArchiveInfo;
pub use tree::ClassSource;
pub use tree::FeatureTree;
pub use tree::Parameter;
pub use tree::ParameterKind;
pub use tree::Record;
pub use tree::StreamName;
pub use walk::StreamRead;

/// How sure a decoded value is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Certainty {
    /// The layout was read and checked against another source in the file.
    Sure,
    /// The layout was read on several files and is consistent, but not checked.
    Likely,
    /// Inferred from order or position.
    Guess,
}

/// Everything read from one file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    /// The document version, from the `_MO_VERSION_<n>` folder.
    pub document_version: Option<u32>,
    /// The SolidWorks release (a year) of the document version, from [`release_of`].
    pub release: Option<u32>,
    /// The feature list of `swXmlContents/KeyWords`; `None` when the file has none that reads.
    pub keywords: Option<KeywordList>,
    /// One tree per configuration that has a `Config-<n>` or
    /// `Config-<n>-ResolvedFeatures` section, by configuration id.
    pub trees: Vec<FeatureTree>,
    /// The attributes of the first stream that holds the part, as
    /// [`Extracted::main_stream`] gives it, read with [`golf_xt`].
    pub partition: Option<PartitionTopology>,
    /// An assembly's components, from `swXmlContents/COMPINSTANCETREE`.
    pub assembly: Option<Assembly>,
    /// The colours of the active configuration's display state.
    pub appearances: Vec<Appearance>,
    /// What could not be decoded, with the rest kept.
    pub issues: Vec<Issue>,
}

/// Something in a file that could not be decoded.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// The section it concerns, when there is one.
    pub section: Option<String>,
    /// What could not be decoded.
    pub message: String,
}

/// Why a SolidWorks file could not be read.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// [`golf_xt_extract`] could not read the container. Wraps any
    /// [`ExtractError`](golf_xt_extract::ExtractError).
    #[error("could not read the container")]
    Container(#[from] golf_xt_extract::ExtractError),
}

/// The feature data of a SolidWorks file's bytes. What cannot be decoded is left out or listed in
/// [`Document::issues`].
///
/// # Errors
///
/// [`ReadError::Container`] when [`golf_xt_extract`] cannot read the container.
pub fn read(bytes: &[u8]) -> Result<Document, ReadError> {
    Ok(from_extracted(&golf_xt_extract::extract(bytes)?))
}

/// The feature data of a container that [`golf_xt_extract`] has read.
pub fn from_extracted(extracted: &Extracted) -> Document {
    let mut doc = Document {
        document_version: extracted.document_version,
        release: extracted.document_version.and_then(release_of),
        ..Document::default()
    };
    doc.keywords = keyword_list(extracted);
    doc.assembly = read_assembly(extracted, None);
    doc.appearances = appearances(extracted);
    let active = extracted.active_configuration().map(|c| c.id);
    doc.trees = tree::read_trees(extracted, doc.keywords.as_ref(), active, &mut doc.issues);
    doc.partition = extracted
        .main_stream()
        .and_then(|s| s.data.as_deref().map(|d| (s.name.clone(), d)))
        .and_then(|(name, data)| topology::read_partition(&name, data, &mut doc.issues));
    doc
}

/// The SolidWorks release (a year) of a document version, where it is known: a few listed
/// versions before 5000, and `2007 + version / 1000` for a multiple of 1000 from 5000.
pub fn release_of(version: u32) -> Option<u32> {
    match version {
        3100 => Some(2006),
        3400 => Some(2007),
        4100 => Some(2009),
        4400 => Some(2010),
        4700 => Some(2011),
        v if v >= 5000 && v % 1000 == 0 => Some(2007 + v / 1000),
        _ => None,
    }
}

fn keyword_list(extracted: &Extracted) -> Option<KeywordList> {
    extracted
        .sections
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case("swXmlContents/KeyWords"))
        .and_then(|s| s.data.as_deref())
        .and_then(keywords::parse)
}
