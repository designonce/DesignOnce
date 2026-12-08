/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Triangle meshes of any boundary representation, read through traits. It uses no other module of
//! `golf_core`: a body is given as a [`MeshSource`], its curves as [`CurveMap`] and its surfaces as
//! [`SurfaceMap`].
//!
//! A body is meshed in three levels: [`EdgePlans`] plans each edge's points once, [`mesh_face`]
//! meshes each face on its own, and [`stitch`] joins the faces; [`mesh`] runs the last two. Each
//! face is a [`TriMesh`] in its surface's parameters, which may be periodic in one or both, refined
//! by splitting edges and flipping diagonals.
//!
//! How closely a mesh follows its surfaces is a [`Tolerance`], which is
//! [`MeshTolerance`](golf_spaces::MeshTolerance). A body that cannot be meshed gives a
//! [`MeshError`].

mod body;
mod domain;
mod earcut;
mod output;
mod plan;
mod predicates;
pub mod refine;
mod sag;
mod source;
mod start;
#[cfg(test)]
mod tests;
mod tri_mesh;
mod unfold;

pub use body::DroppedTriangle;
pub use body::EdgePlans;
pub use body::FaceMesh;
pub use body::Joining;
pub use body::Meshing;
pub use body::NotJoined;
pub use body::OverTolerance;
pub use body::PartialMesh;
pub use body::PartialMeshing;
pub use body::PartialStitching;
pub use body::PointOrigin;
pub use body::Provenance;
pub use body::ProvenanceMeshing;
pub use body::ProvenanceStitching;
pub use body::accept;
pub use body::join_partial;
pub use body::mesh;
pub use body::mesh_face;
pub use body::mesh_partial;
pub use body::mesh_with_provenance;
pub use body::omitted;
pub use body::stitch;
pub use body::stitch_partial;
pub use body::stitch_with_provenance;
pub use domain::Axis;
pub use domain::Domain;
pub use domain::Offset;
pub use earcut::EarError;
pub use output::Mesh;
pub use output::MeshError;
pub use output::MeshIssue;
pub use output::Triangle;
pub use output::TriangulationError;
pub use plan::Density;
pub use plan::DensityError;
pub use plan::Plan;
pub use predicates::incircle;
pub use predicates::orient;
pub use sag::CurveMap;
pub use sag::Sag;
pub use sag::SurfaceMap;
pub use sag::Tolerance;
pub use sag::curve_plan;
pub use sag::distance_to_segment;
pub use sag::sampled_plan;
pub use source::EdgeSource;
pub use source::FaceSource;
pub use source::MeshSource;
pub use source::SourceCoedge;
pub use source::SourceKind;
pub use start::Boundary;
pub use start::Place;
pub use start::StartError;
pub use tri_mesh::AssembleError;
pub use tri_mesh::EdgeId;
pub use tri_mesh::EditError;
pub use tri_mesh::InvalidMesh;
pub use tri_mesh::Quad;
pub use tri_mesh::Split;
pub use tri_mesh::TriId;
pub use tri_mesh::TriMesh;
pub use tri_mesh::VertexId;
