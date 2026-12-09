/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Triangle meshes of a part's bodies, sheets and wireframes: the mesher reads a
//! [`Part`](crate::part::Part) through a [`MeshScope`], which holds the faces one request covers,
//! each read once; their vertices and edges are read from the part. A request ([`mesh`],
//! [`mesh_local`] and the others) meshes one owner of a part and keeps its edge plans and face
//! meshes on the part.
//!
//! A body is meshed in three levels: [`EdgePlans`] plans each edge's points once, [`mesh_face`]
//! meshes each face on its own, and [`stitch_partial`] joins the faces; [`mesh_scope`] runs the
//! last two. Each face is a triangle mesh in its surface's parameters, which may be periodic in one
//! or both, refined by splitting edges and flipping diagonals.
//!
//! How closely a mesh follows its surfaces is a [`Tolerance`], which is
//! [`MeshTolerance`](golf_spaces::MeshTolerance). A body that cannot be meshed gives a
//! [`MeshError`].

mod body;
mod domain;
mod earcut;
mod output;
mod part;
mod predicates;
mod refine;
mod sag;
mod start;
mod surface;
#[cfg(test)]
mod test_parts;
#[cfg(test)]
mod tests;
mod tri_mesh;
mod unfold;

pub use body::BodyMesh;
pub use body::DroppedTriangle;
pub use body::EdgePlan;
pub use body::EdgePlans;
pub use body::FaceMesh;
pub(in crate::mesh) use body::FirstMesh;
pub(in crate::mesh) use body::Joined;
pub use body::KeptFaceMesh;
pub use body::MeshScope;
pub use body::NotJoined;
pub use body::Planned;
pub use body::PointOrigin;
pub use body::Provenance;
pub use body::SideRule;
pub use body::Stitched;
pub use body::UvSource;
pub(in crate::mesh) use body::first_mesh;
pub(in crate::mesh) use body::join_first;
pub use body::join_partial;
pub use body::mesh_face;
pub use body::mesh_scope;
pub use body::stitch_partial;
pub use domain::Axis;
pub use domain::Domain;
pub use domain::Offset;
pub use earcut::EarError;
pub use output::Mesh;
pub use output::MeshError;
pub use output::MeshIssue;
pub use output::StitchReason;
pub use output::Triangle;
pub use output::TriangulationError;
pub use part::FacesMeshed;
pub use part::PartMesh;
pub use part::base_tolerance;
pub use part::edge_lines;
pub use part::edge_lines_local;
pub use part::join_owners;
pub use part::mesh;
pub use part::mesh_faces;
pub use part::mesh_local;
pub use part::mesh_local_with_provenance;
pub use part::size;
pub use predicates::orient;
pub(in crate::mesh) use sag::Sag;
pub use sag::Tolerance;
pub use start::Boundary;
pub use start::Place;
pub use start::StartError;
pub use tri_mesh::AssembleError;
pub use tri_mesh::EdgeId;
pub(crate) use tri_mesh::EditError;
pub use tri_mesh::InvalidMesh;
pub use tri_mesh::Quad;
pub use tri_mesh::Split;
pub use tri_mesh::TriId;
pub(crate) use tri_mesh::TriMesh;
pub use tri_mesh::VertexId;
