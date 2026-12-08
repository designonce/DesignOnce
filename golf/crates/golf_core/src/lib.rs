/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The core of the golf CAD kernel: curves and surfaces, the boundary representation of parts,
//! intersections and meshes.
//!
//! Most users depend on the `golf` crate, which re-exports each module here under the same name.
//!
//! - [`part`]: a [`Part`](crate::part::Part), the records of one boundary representation, and the
//!   [`Operation`](crate::part::Operation) that edits it. Its module page defines the
//!   [terms](crate::part#terms) the other modules use.
//! - [`geometry`]: the [`Curve`](crate::geometry::Curve) and [`Surface`](crate::geometry::Surface) kinds, their
//!   placement in a part, pcurves, face domains and queries that read a part.
//! - [`nurbs`]: NURBS curves and surfaces, with projection.
//! - [`intersect`]: where curves, surfaces and faces meet.
//! - [`mesh`]: triangle meshes of any boundary representation, read through traits.
//! - [`body_mesh`]: meshes of a part's bodies.
//!
//! Lengths are in millimetres and angles in radians. A curve's parameter is an
//! [`Umm`](crate::geometry::Umm) and a surface's an [`UVmm`](crate::geometry::UVmm): one unit of each is about a
//! millimetre on the shape.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod body_mesh;
pub mod geometry;
pub mod intersect;
pub mod mesh;
pub mod nurbs;
pub mod part;
