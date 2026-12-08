/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! golf is a CAD kernel: it makes and changes solid models as boundary representations (B-reps).
//! A B-rep is exact curves and surfaces joined into faces, edges and bodies.
//!
//! It reads and writes STEP files, reads Parasolid XT files and the Parasolid data inside
//! SolidWorks, Solid Edge and NX files, and measures, checks and compares parts. golf is early
//! software: its API changes often.
//!
//! # Where to start
//!
//! Start with [`modelling_api`]. Its [`Part`](crate::modelling_api::Part) is a solid made from
//! primitives and sketches, changed by Booleans, fillets and other operations, whose faces and
//! edges keep their ids from run to run. The other modules are the layers below it:
//!
//! - [`part`]: the boundary representation. The kernel's lower-level
//!   [`Part`](crate::part::Part) holds the records, and an
//!   [`Operation`](crate::part::Operation) edits them.
//! - [`geometry`]: curves, surfaces, pcurves and face domains.
//! - [`ops`]: modelling operations on the lower-level [`Part`](crate::part::Part): primitives,
//!   extrusions, Booleans, blends.
//! - [`sketch`] and [`surfacing`]: sketches, lofts and sweeps.
//! - [`features`]: features found from a part's faces and edges, such as what a machine would
//!   cut or a mould would form.
//! - [`clearance`], [`inspect`] and [`visibility`]: distances and contacts between parts, checks
//!   and reports, and the regions of faces seen from a direction.
//! - [`nurbs`], [`intersect`], [`mesh`] and [`body_mesh`]: NURBS, intersections and meshes.
//! - [`spaces`], [`bvh`] and [`facets`]: points and vectors typed by their space, bounding volume
//!   hierarchies, and mesh bodies.
//!
//! # Files
//!
//! - [`step_io`] reads and writes STEP files (ISO 10303-21) as assemblies of parts; [`step`]
//!   reads and writes their entities without making parts.
//! - [`xt_io`] reads Parasolid XT files (`.x_t`, `.x_b`) and the Parasolid data in SolidWorks,
//!   Solid Edge and NX files.
//! - [`transfer`] reads and writes golf's own transfer files: exact geometry, ids and a mesh of
//!   each face.
//!
//! # Units
//!
//! Lengths are in millimetres. The modelling API takes angles in degrees; the lower modules take
//! them in radians, and each item says which.
//!
//! # Example
//!
//! A plate with a hole, written as STEP:
//!
//! ```
//! use golf::modelling_api::{Location, Part, export_step};
//!
//! let mut plate = Part::cuboid(100., 60., 5., None)?;
//! let hole = Part::cylinder(3., 10., Some(&Location::translation(40., 20., 0.)?))?;
//! plate.cut(&hole)?;
//! assert!(plate.volume()? < 100. * 60. * 5.);
//! let step = export_step(&[&plate])?;
//! assert!(step.starts_with("ISO-10303-21;"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Other languages
//!
//! The same modelling API is in Python, as
//! [`golf_py`](https://github.com/designonce/DesignOnce/blob/main/bindings/python/golf_py/README.md),
//! and in JavaScript through WebAssembly, as
//! [`golf_js`](https://github.com/designonce/DesignOnce/blob/main/bindings/wasm/golf_js/README.md).
//! The [`golf` command](https://github.com/designonce/DesignOnce/blob/main/golf_live/README.md)
//! runs Python CAD scripts, saves and checks the models, and serves a live page that AI agents
//! use.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub use golf_internal::*;
