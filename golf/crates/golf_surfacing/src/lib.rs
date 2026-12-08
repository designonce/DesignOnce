/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Surfaces through curves: lofts through sections, the places along a path a swept profile is
//! carried to, and the geometry of blends between planes.
//!
//! - Lofts: [`compatible`] splits sections so that their pieces match, and [`loft_faces`] builds
//!   the [`LoftFace`]s through them.
//! - Caps: [`fill`] makes a [`Fill`], a surface across a closed loop of curves.
//! - Sweeps: [`rotation_minimizing_frame`] carries a profile along a path without twist,
//!   [`stations`] places it along a path of [`PathSegment`]s, and
//!   [`validate_sweep_separation`] proves that the swept sections do not meet.
//!   [`fit_surface`] fits a B-spline surface to a sweep or an offset.
//! - Blends: [`Canal`] is the surface of a rolling ball between two planes, and [`circle_arc`],
//!   [`ellipse_arc`] and [`cylinder_plane_arc`] are where a blend meets a face.
//!
//! Lengths are in millimetres and angles in radians. Errors are [`SurfacingError`]s.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod blend;
mod canal;
mod fill;
mod fit;
mod loft;
mod pipe;
mod separation;
mod transport;

pub use blend::Through;
pub use blend::circle_arc;
pub use blend::corner_centre;
pub use blend::cylinder_plane_arc;
pub use blend::ellipse_arc;
pub use blend::fillet_axis;
pub use canal::BallFit;
pub use canal::Canal;
pub use canal::Implicit;
pub use canal::PlaneCut;
pub use canal::Radius;
pub use canal::fit_on_balls;
pub use canal::implicit_error;
pub use canal::radius_at;
pub use canal::tube_error;
pub use fill::Fill;
pub use fill::Side;
pub use fill::fill;
pub use fit::SurfaceFitOptions;
pub use fit::fit_surface;
pub use loft::LoftFace;
pub use loft::LoftMatching;
pub use loft::LoftPath;
pub use loft::Piece;
pub use loft::compatible;
pub use loft::compatible_open;
pub use loft::linear_pcurve;
pub use loft::loft_face;
pub use loft::loft_faces;
pub use loft::loft_spline;
pub use loft::simpler;
pub use loft::spacing;
pub use loft::turning;
pub use pipe::PathSegment;
pub use pipe::stations;
pub use separation::SeparationOptions;
pub use separation::validate_closed_sweep_separation;
pub use separation::validate_sweep_separation;
pub use transport::FrameOptions;
pub use transport::rotation_minimizing_frame;

/// Why a surface or a curve on one could not be built.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SurfacingError {
    /// A curve, surface or placement could not be built from the values found.
    #[error(transparent)]
    Geometry(#[from] golf_core::geometry::GeometryError),
    /// A NURBS curve or surface could not be built or joined.
    #[error(transparent)]
    Nurbs(#[from] golf_core::nurbs::NurbsError),
    /// The input needs something golf does not do yet, which the text names, such as a path with
    /// a corner or a closed path for [`rotation_minimizing_frame`].
    #[error("{0} is not supported yet")]
    Unsupported(&'static str),
    /// The input cannot give a surface, as the text says: fewer than two loft sections, a piece of
    /// no length, an edge between parallel faces.
    #[error("invalid input: {0}")]
    Invalid(&'static str),
    /// [`rotation_minimizing_frame`] did not reach its tolerance within
    /// [`FrameOptions::max_intervals`].
    #[error("frame regularity or accuracy did not settle within the resource limits")]
    FrameUnsettled,
    /// The path may turn more tightly than the profile's reach, so that the sweep meets itself,
    /// or the proof may have run out of steps.
    #[error(
        "the sweep's sections could not be proven apart: the path may turn too tightly for the \
         profile's reach, or the proof ran out of steps"
    )]
    SeparationUnsettled,
    /// [`fit_surface`] did not meet its tolerance within [`SurfaceFitOptions::max_patches`] or
    /// its limit on refinements.
    #[error("surface fitting did not meet its tolerance within the resource limits")]
    SurfaceFitUnsettled,
}
