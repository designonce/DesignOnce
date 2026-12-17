/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Intersections of curves, surfaces and faces.
//!
//! - [`surfaces`] gives the curves where two placed surfaces meet: in closed form for the pairs of
//!   planes, cylinders, spheres, cones and tori that have one, and by marching otherwise.
//! - [`face_face`] gives the pieces of curve where two faces meet, each with its pcurve on both
//!   faces: from where each face's edges meet the other face, and closed pieces where they can be.
//! - [`curve_face`] gives where a curve crosses a face.
//! - [`curve_surface`] gives where a curve meets a surface.
//! - [`ProjectedCurve`] is a curve projected onto a surface, held as a pcurve there.
//! - [`mesh_face`] gives the polylines where a mesh face's triangles meet another face.

mod analytic;
mod band;
mod branch;
mod closed;
mod crossing;
mod curve;
mod face;
mod march;
mod mesh;
mod pieces;
mod projected;

pub use band::OffsetFace;
pub use band::OffsetFaceError;
pub use band::offset_face;
pub use branch::Branch;
pub use branch::Stop;
pub use branch::hyperbola_arc;
pub use closed::surfaces;
pub use crossing::CurveMeeting;
pub use crossing::CurveSurfaceMeeting;
pub use crossing::curve_surface;
pub use crossing::curve_surface_near;
pub use crossing::section_events;
pub use crossing::section_events_near;
pub use crossing::section_seeds_near;
pub use curve::curve_face;
pub use face::FittedBranch;
pub use face::Known;
pub use face::Meeting;
pub use face::Segment;
pub use face::coincident_refits;
pub use face::face_face;
pub use face::face_face_given;
pub use face::fit_branch_points;
pub use face::meet_in_closed_form;
pub use face::on_one_surface;
pub use mesh::MeshMeeting;
pub use mesh::MeshSection;
pub use mesh::mesh_face;
pub use projected::ProjectedCurve;
pub use projected::ProjectedCurveError;
pub use projected::Projection;
pub use projected::label_runs;
pub use projected::line_surface_nearest;
pub use projected::resolution;

/// The curves where two surfaces meet, near a box.
#[derive(Clone, Debug, Default)]
pub struct SurfaceIntersection {
    /// The curves where the surfaces meet; none where they are one surface or do not meet.
    pub branches: Vec<Branch>,
    /// Whether the surfaces are one surface, there.
    pub coincident: bool,
    /// Whether the surfaces only touch along the branches, rather than crossing there.
    pub touching: bool,
}

impl SurfaceIntersection {
    pub(in crate::intersect) const COINCIDENT: Self = Self {
        branches: Vec::new(),
        coincident: true,
        touching: false,
    };

    pub(in crate::intersect) fn new(branches: Vec<Branch>, touching: bool) -> Self {
        Self {
            branches,
            coincident: false,
            touching,
        }
    }
}

/// Why an intersection could not be found.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum IntersectError {
    /// A curve or surface could not be evaluated, built or placed; see
    /// [`GeometryError`](crate::geometry::GeometryError).
    #[error(transparent)]
    Geometry(#[from] crate::geometry::GeometryError),
    /// A pcurve could not be fitted to a piece of the intersection within the tolerance.
    #[error(transparent)]
    Fit(#[from] crate::geometry::FitError),
    /// The section could not be found to the tolerance, or a point of it could not be placed.
    #[error("the section is not resolved: {0}")]
    Unresolved(UnresolvedSection),
    /// The tolerance given is not finite and above zero.
    #[error(transparent)]
    Tolerance(#[from] golf_spaces::ToleranceError),
}

/// Why the section where surfaces meet could not be found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UnresolvedSection {
    /// The section needs more points than the most allowed for the tolerance.
    #[error("a section too long for the tolerance")]
    TooLong,
    /// A point of a marched section could not be found on both surfaces.
    #[error("a marched section's point not found on both surfaces")]
    OffSurfaces,
    /// A section traced through a mesh triangle stopped before leaving it or closing.
    #[error("a section traced short of leaving a triangle or closing")]
    StoppedInTriangle,
    /// A point of the section has no place in the other face's parameters.
    #[error("a section point the other face's parameters do not reach")]
    OutsideParameters,
    /// A traced branch stopped short and gave no piece of the section.
    #[error("a traced branch stopped short and gave no piece")]
    StoppedShort,
    /// The part has an edge inside the faces, where they are one surface, and no curve was traced along it.
    #[error("the edge of a part where faces are one")]
    CoincidentEdge,
}
