/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Reading Parasolid XT transmit files into the nodes the file's schema describes, and a typed
//! model of their topology and geometry. It uses no Parasolid library.
//!
//! [`XtFile::parse`] reads text files (`.x_t`), neutral binary files (`.x_b`) and bare binary
//! data, after the text keyword header when there is one. It finds the encoding from the data.
//! [`XtFile::parse_partial`] also keeps the nodes read before a break in the node data.
//!
//! An [`XtFile`] holds the [`Header`], a [`NodeDef`] for each node type the file uses, and every
//! [`Node`] by its index. A node holds one [`Value`] for each transmitted field of its type, as
//! written: nothing is interpreted, and unset values stay [`NULL_INT`] or [`NULL_REAL`]. A
//! [`NodeRef`] reads a node's fields by name and follows its pointers. Node types are defined by
//! the base schema [`SCH_13006`], as changed by the schema a file embeds, or by the crate's table
//! for the file's schema number ([`known_schemas`]). Anything read that does not match the format
//! is an [`Issue`] in [`XtFile::issues`].
//!
//! The [`model`] module builds bodies, faces, edges, curves and surfaces from an [`XtFile`], and
//! evaluates and projects onto its curves and surfaces. Lengths are as the file writes them, in
//! metres.
//!
//! No input makes the reader panic, recurse or allocate more than the input allows.
//!
//! # Examples
//!
//! ```
//! use golf_xt::XtFile;
//! use golf_xt::model::BodyId;
//! use golf_xt::model::Model;
//! use golf_xt::model::Part;
//!
//! # let data = concat!(
//! #     "T51 : TRANSMIT FILE created by modeller version 120000017 SCH_1200000_120060 ",
//! #     "12 1 12 0 11 0 0 0 0 1e3 1e-8 0 0 0 1 0 3 1 3 10 9 0 2 8 0 ",
//! #     "19 2 2 0 1 0 0 3 V",
//! #     "13 3 3 0 1 0 4 0 0 2 4 ",
//! #     "14 4 4 13 ?0 0 5 3 10 +0 0 0 0 3 ",
//! #     "15 5 5 0 6 4 17 ",
//! #     "17 6 0 5 6 6 0 7 8 0 0 +",
//! #     "17 7 0 0 0 0 0 6 8 0 0 -",
//! #     "16 8 6 0 ?6 0 18 9 0 0 1 ",
//! #     "31 9 7 0 8 19 0 0 +1 2 0 0 0 1 1 0 0 3 ",
//! #     "50 10 8 0 4 0 0 0 +1 2 0 0 0 1 1 0 0 ",
//! #     "70 11 0 1 0 0 4 1 20 8 12 12 1 T",
//! #     "74 20 12 1 0 13 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 ",
//! #     "15 17 10 0 20 4 0 ",
//! #     "16 18 11 0 ?20 8 0 19 0 0 1 ",
//! #     "31 19 12 0 18 0 9 0 +1 2 0 0 0 1 1 0 0 1 ",
//! #     "17 20 0 17 20 20 0 21 18 0 0 -",
//! #     "17 21 0 0 0 0 0 20 18 0 0 +",
//! #     "81 1 13 9 15 4 0 0 0 0 16 ",
//! #     "79 15 14 SDL/TYSA_COLOUR",
//! #     "80 1 15 0 14 8001 0 0 0 0 3 5 0 0 FFFFTFTFFFFFFF2 ",
//! #     "83 3 16 0.25 0.75 0.5 ",
//! #     "1 0 ",
//! # );
//! // `data` is a text file of a flat sheet with one face, between circles of radius 3 and 1.
//! let file = XtFile::parse(data.as_bytes())?;
//! let root = file.root().ok_or("no node at index 1")?;
//! assert_eq!(root.type_name(), "BODY");
//! let radii: Vec<_> = file
//!     .nodes_named("CIRCLE")
//!     .map(|circle| circle.real("radius"))
//!     .collect();
//! assert_eq!(radii, [Some(3.0), Some(1.0)]);
//!
//! let model = Model::build(&file);
//! assert_eq!(model.parts(), [Part::Body(BodyId(1))]);
//! assert_eq!(model.faces().count(), 1);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod check;
mod deltas;
mod error;
mod file;
mod header;
mod input;
mod known;
pub mod model;
mod read;
mod sch_13006;
mod schema;
mod value;

pub use check::BadPointer;
pub use check::PointerCheck;
pub use deltas::Delta;
pub use deltas::NodeName;
pub use error::Issue;
pub use error::IssueKind;
pub use error::ParseError;
pub use error::StreamBreak;
pub use file::Node;
pub use file::NodeRef;
pub use file::XtFile;
pub use header::Encoding;
pub use header::Guise;
pub use header::Header;
pub use header::Keywords;
pub use header::SchemaName;
pub use known::known_schemas;
pub use sch_13006::SCH_13006;
pub use sch_13006::base_def;
pub use schema::Count;
pub use schema::FieldDef;
pub use schema::FieldType;
pub use schema::NodeDef;
pub use schema::class_members;
pub use value::Array;
pub use value::NULL_INT;
pub use value::NULL_REAL;
pub use value::Value;
