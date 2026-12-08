/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Golf's transfer files: parts and assemblies with their exact geometry, the ids scripts use, and
//! a mesh of each face, in a versioned MessagePack format: each record an array of its fields in
//! order, and mesh and line points as packed little-endian bytes. A viewer can draw a model
//! without the kernel, and the kernel can rebuild it exactly.
//!
//! - A [`File`] is a whole [`Model`] or a [`Change`] from one model to the next.
//!   [`File::to_bytes`] and [`File::write_to`] write one; [`File::from_bytes`] reads one, of
//!   [`VERSION`] only.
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
//! let bytes = File::Model { model }.to_bytes()?;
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
/// The records of curves and surfaces in a transfer file, each matching a kernel geometry type.
pub mod geometry;
mod ownership;
mod packed;
mod read;
mod schema;
mod snapshot;
mod topology;
mod write;

pub use codec::VERSION;
pub use definitions::AssemblyDefinition;
pub use definitions::AssemblyLayout;
pub use definitions::Definition;
pub use definitions::PlacementRecord;
pub use read::AssemblyRead;
pub use read::IdMap;
pub use schema::*;
pub use snapshot::PartGeometrySnapshot;
pub use snapshot::PartQuerySnapshot;
pub use snapshot::PartSnapshot;
pub use write::Options;

/// Why writing, reading or applying a transfer file failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A placement in the file or the assembly is not a rigid placement
    /// ([`PlacementError`](golf_spaces::PlacementError)).
    #[error(transparent)]
    Placement(#[from] golf_spaces::PlacementError),
    /// The kernel refused to build or read the assembly
    /// ([`AssemblyError`](golf_core::part::AssemblyError)).
    #[error(transparent)]
    Assembly(#[from] golf_core::part::AssemblyError),
    /// The kernel refused to read or rebuild a part
    /// ([`OperationError`](golf_core::part::OperationError)), such as a part that is not
    /// committed when it is written.
    #[error(transparent)]
    Operation(#[from] golf_core::part::OperationError),
    /// A record refers to a table index past the end of its table.
    #[error("invalid {kind} reference {index} (table length {len})")]
    Reference {
        /// What refers, such as "edge curve".
        kind: &'static str,
        /// The index.
        index: u32,
        /// The table's length.
        len: usize,
    },
    /// The file is of an older version, from 2 to one below [`VERSION`]: run the script again
    /// with the current tool.
    #[error(
        "transfer version {0} came from an older golf-live; \
         rerun the script with the current tool"
    )]
    OlderVersion(u16),
    /// The file is of a version this reader does not read, other than an older one.
    #[error("unsupported transfer version {0}; this reader reads version {VERSION}")]
    Version(u16),
    /// The file, model or change breaks a rule of the format; the text says which. For example,
    /// the bytes are not a transfer file, a body's bounding shell is not closed, or a change does
    /// not fit the model it is applied to.
    #[error("invalid transfer: {0}")]
    Invalid(&'static str),
    /// A part holds geometry the format cannot write, such as an offset surface that needs more
    /// patches than the reader allows.
    #[error("unsupported geometry: {0}")]
    Unsupported(&'static str),
    /// The kernel refused a curve or surface read from the file
    /// ([`GeometryError`](golf_core::geometry::GeometryError)).
    #[error(transparent)]
    Geometry(#[from] golf_core::geometry::GeometryError),
    /// The kernel refused a NURBS read from the file
    /// ([`NurbsError`](golf_core::nurbs::NurbsError)).
    #[error(transparent)]
    Nurbs(#[from] golf_core::nurbs::NurbsError),
    /// A mesh surface read from the file is not a valid mesh body
    /// ([`FacetError`](golf_facets::FacetError)).
    #[error(transparent)]
    Facets(#[from] golf_facets::FacetError),
    /// The kernel refused a part read from the file ([`PartError`](golf_core::part::PartError)).
    #[error(transparent)]
    Part(#[from] golf_core::part::PartError),
    /// A part read from the file is not valid; the value lists each
    /// [`Issue`](golf_core::part::Issue).
    #[error("the part read is not valid: {0:?}")]
    Issues(Vec<golf_core::part::Issue>),
    /// Meshing a part's faces or edges failed
    /// ([`BodyMeshError`](golf_core::body_mesh::BodyMeshError)).
    #[error(transparent)]
    Mesh(#[from] golf_core::body_mesh::BodyMeshError),
    /// A table index or count does not fit in a `u32`.
    #[error("transfer index exceeds u32")]
    Index(#[from] std::num::TryFromIntError),
    /// MessagePack could not encode the file.
    #[error(transparent)]
    Encode(#[from] rmp_serde::encode::Error),
    /// Writing the bytes failed.
    #[error(transparent)]
    Write(#[from] std::io::Error),
    /// The bytes after the header are not a file of this version: they are cut short, a record has
    /// fields it should not, or a value has the wrong type.
    #[error(transparent)]
    Decode(#[from] rmp_serde::decode::Error),
}

impl From<golf_core::geometry::AccessError> for Error {
    fn from(error: golf_core::geometry::AccessError) -> Self {
        Self::Operation(error.into())
    }
}
