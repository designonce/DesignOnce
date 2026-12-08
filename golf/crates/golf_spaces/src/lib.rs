/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The coordinate types, units and error bounds that every golf crate shares.
//!
//! Lengths are in millimetres and angles in radians.
//!
//! - **Points and vectors**: [`Vector2`] and [`Vector3`] are glam's `DVec2` and `DVec3`; a
//!   [`Point3`] is the vector to it from the origin. [`Rotation3`] and [`Isometry3`] (a rotation
//!   then a translation) are glamx's. [`Coords`], [`Rotate`] and [`Pose`] let code be generic over
//!   the dimension. [`Rigid`] is an isometry checked to be finite with a unit rotation.
//!   [`along_segment`], [`segment_distance`] and [`segments_nearest`] find nearest points on
//!   straight segments.
//! - **Typed coordinates**: the [`typed`] module's points, vectors and isometries carry the
//!   [`Space`] they are in, such as [`Part`] or [`UVmm`], so the compiler refuses a point of one
//!   frame where another is needed.
//! - **Parameters**: a curve's parameter is an [`Umm`], scaled so that a step of one moves about
//!   one millimetre along the curve; a surface's parameters are in [`UVmm`] in the same way.
//!   [`U01`] and [`UV01`] run from 0 to 1 over a span.
//! - **Error bounds**: an [`Error`] bounds how far a value is from what it stands for, in
//!   millimetres. A [`Toleranced`] value carries its [`Error`] and the [`Record`] of the
//!   approximations and repairs behind it.
//! - **Tolerances**: a [`Tolerance`] is how far apart an operation may take two points to be one;
//!   a [`MeshTolerance`] is how closely a mesh must follow the shape.
//! - **Rounding**: the [`rounding`] module bounds floating-point error, with [`ROUNDING`] the
//!   share of a value's size that rounding can change it by.
//! - **Same results on every target**: [`real`] holds `sin`, `cos` and the other functions whose
//!   results would differ between platforms; [`quadrature`] integrates with them.
//!
//! A tolerance is a distance chosen for the model; a rounding bound is the error of floating-point
//! arithmetic. They are different values.
//!
//! [`ROUNDING`]: rounding::ROUNDING

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod isometry;
mod math;
mod params;
mod point;
pub mod quadrature;
pub mod real;
mod rigid;
pub mod rounding;
mod segment;
mod space;
mod tolerance;

pub use math::Const;
pub use math::Coords;
pub use math::Dim;
pub use math::Isometry;
pub use math::Isometry1;
pub use math::Isometry2;
pub use math::Isometry3;
pub use math::Matrix2;
pub use math::Matrix3;
pub use math::Point;
pub use math::Point2;
pub use math::Point3;
pub use math::Pose;
pub use math::Rotate;
pub use math::Rotation;
pub use math::Rotation1;
pub use math::Rotation2;
pub use math::Rotation3;
pub use math::Vector;
pub use math::Vector1;
pub use math::Vector2;
pub use math::Vector3;
pub use math::canonical_if_rigid;
pub use math::canonical_rigid;
pub use math::canonical_rigid2;
pub use math::canonical_rotation;
pub use math::canonical_rotation2;
pub use math::is_rigid;
pub use math::is_unit_rotation;
pub use math::rotation_distance;
pub use params::U01;
pub use params::Umm;
pub use rigid::PlacementError;
pub use rigid::Rigid;
pub use segment::along_segment;
pub use segment::segment_distance;
pub use segment::segments_nearest;
pub use space::Body;
pub use space::Local;
pub use space::Part;
pub use space::Sketch;
pub use space::Space;
pub use space::UV01;
pub use space::UVmm;
pub use space::World;
pub use tolerance::Error;
pub use tolerance::Event;
pub use tolerance::EventKind;
pub use tolerance::IntoTolerance;
pub use tolerance::MeshTolerance;
pub use tolerance::MissingRecordEvent;
pub use tolerance::Positive;
pub use tolerance::Record;
pub use tolerance::RecordEventIndex;
pub use tolerance::RecordEventTable;
pub use tolerance::Tolerance;
pub use tolerance::ToleranceError;
pub use tolerance::Toleranced;

/// Points, vectors and transforms typed by the space they are in.
pub mod typed {
    pub use crate::isometry::Isometry;
    pub use crate::point::Point;
    pub use crate::point::Vector;
    use crate::space::Part;
    use crate::space::UVmm;

    /// A position in a part's frame, in millimetres.
    pub type PartPoint = Point<Part, 3>;
    /// A displacement in a part's frame, in millimetres.
    pub type PartVector = Vector<Part, 3>;
    /// A point in a surface's parameters, in [`UVmm`].
    pub type UvPoint = Point<UVmm, 2>;
    /// A step in a surface's parameters, in [`UVmm`].
    pub type UvVector = Vector<UVmm, 2>;
}
