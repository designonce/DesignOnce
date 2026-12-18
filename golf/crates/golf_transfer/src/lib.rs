/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Golf's transfer files: parts and assemblies with their exact geometry, the ids scripts use, and
//! a mesh of each face, in a versioned MessagePack format: each record an array of its fields in
//! order, and mesh and line points as packed little-endian bytes. A viewer can draw a model
//! without the kernel, and the kernel can rebuild it exactly.
//!
//! - A [`File`] is a whole [`Model`], a split [`Index`] referencing part files by SHA-256, one
//!   part file (`File::Part`), or a [`Change`] from one model to the next. [`File::to_bytes`] and
//!   [`File::write_to`] write one; [`File::from_bytes`] reads one, of [`VERSION`] only. [`split`]
//!   and [`join`] convert between a whole [`Model`] and its [`Index`] plus part files.
//! - [`Model::from_assembly`] writes a kernel [`Assembly`](golf_core::part::Assembly): each part
//!   once, as a [`Part`] of record tables, and the tree of nodes and leaves that places them.
//!   [`Options`] chooses whether faces and edges get a mesh.
//! - [`Model::read_assembly`] rebuilds the assembly, and [`Part::to_part`] one part, each with an
//!   [`IdMap`] from the file's ids to the rebuilt keys.
//! - [`PartChange::between`] and [`Change::between_assemblies`] give the change between two
//!   versions, and [`Model::apply`] applies one.
//! - [`geometry`] holds the curve and surface records.
//!
//! Every record has its key as an [`Id`]. Lengths are in millimetres and angles in radians. Mesh
//! and line points are `f32`; everything else is `f64`. Every function that fails gives an
//! [`Error`].
//!
//! # Examples
//!
//! ```
//! use std::sync::Arc;
//!
//! use golf_core::part::{Assembly, Operation, Owner, PlacedBody, ShellContents};
//! use golf_spaces::Point3;
//! use golf_transfer::{File, Model, Options};
//!
//! // A part that holds one point, placed once in an assembly.
//! let mut construction = Operation::construction()?;
//! let mut batch = construction.batch()?;
//! let point = batch.add_vertex(Point3::ZERO, 1e-7)?;
//! let shell = batch.add_shell_contents(ShellContents::Point(point))?;
//! batch.add_wireframe(shell, None)?;
//! batch.materialize()?;
//! let (part, _) = construction.commit()?;
//! let (wireframe, _) = part.wireframes().next().expect("the part has a wireframe");
//! let mut assembly = Assembly::new();
//! let key = assembly.store_part(Arc::new(part))?;
//! assembly.place_body(
//!     assembly.root_key(),
//!     PlacedBody {
//!         part: key,
//!         owner: Owner::Wireframe(wireframe),
//!         name: "point".into(),
//!         colour: None,
//!         placement: golf_spaces::typed::Isometry::identity(),
//!     },
//! )?;
//!
//! // Write it, read it back, and rebuild the assembly.
//! let model = Model::from_assembly(&assembly, &Options::default())?;
//! let bytes = File::Model {
//!     model: Box::new(model),
//! }
//! .to_bytes()?;
//! let File::Model { model } = File::from_bytes(&bytes)? else {
//!     panic!("a model was written");
//! };
//! let read = model.read_assembly()?;
//! assert_eq!(read.parts.len(), 1);
//! assert_eq!(read.leaves.len(), 1);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod assembly;
mod change;
mod codec;
mod definitions;
mod error;
mod face_notes;
/// The records of curves and surfaces in a transfer file, each matching a kernel geometry type.
pub mod geometry;
mod identity;
mod ownership;
mod packed;
mod read;
mod schema;
pub use identity::DefinitionIds;
mod snapshot;
mod split;
mod threads;
mod topology;
mod write;

pub use codec::VERSION;
pub use definitions::AssemblyDefinition;
pub use definitions::AssemblyLayout;
pub use definitions::ChosenBody;
pub use definitions::Definition;
pub use definitions::PlacementRecord;
pub use error::ChangeError;
pub use error::Error;
pub use error::RecordError;
pub use error::SplitError;
pub use error::Table;
pub use error::TreeError;
pub use error::Unsupported;
pub use error::ValueError;
pub use golf_core::part::OccurrenceId;
pub use golf_core::part::OccurrenceRef;
pub use read::AssemblyRead;
pub use read::IdMap;
pub use schema::*;
pub use snapshot::PartGeometrySnapshot;
pub use snapshot::PartQuerySnapshot;
pub use snapshot::PartSnapshot;
pub use split::EncodedPart;
pub use split::join;
pub use split::split;
pub use write::Options;
