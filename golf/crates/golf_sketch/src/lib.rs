/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! 2D sketches before any part exists: curves on a plane or a surface, joined end to end into
//! wires, and closed wires nested into regions.
//!
//! A [`Sketch`] holds points, and lines, arcs and circles that refer to them, with constraints
//! between them. A sketch's curves are in its surface's parameters: on a plane, the plane's
//! coordinates in millimetres; on any other surface, its [`UVmm`](golf_spaces::UVmm). So each
//! curve is the exact pcurve of the edge it becomes.
//!
//! - [`solve`] moves a sketch's points until its [`Constraint`]s hold.
//! - [`wires`] joins the curves end to end into [`Wire`]s, and [`regions`] nests closed wires into
//!   [`Region`]s: an outer loop with its holes.
//! - [`combine`] fuses, cuts or intersects regions; [`offset`] and [`offset_with`] move their
//!   boundaries in or out; [`fillet_corners`] rounds their corners.
//! - [`constraints`] finds lines and circles touching curves and passing through points.
//!
//! Errors are [`SketchError`]s. Lengths are in millimetres and angles in radians.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod combine;
pub mod constraints;
mod entity;
mod fillet;
mod graph;
mod offset;
mod region;
mod solve;
mod wire;

pub use combine::Combine;
pub use combine::Side;
pub use combine::combine;
pub use combine::keeps;
pub use entity::Constraint;
pub use entity::Entity;
pub use entity::EntityId;
pub use entity::Sketch;
pub use entity::SketchSurface;
pub use fillet::fillet_corners;
pub use offset::Corners;
pub use offset::OffsetOptions;
pub use offset::OffsetPath;
pub use offset::OffsetPiece;
pub use offset::Offsets;
pub use offset::Sides;
pub use offset::offset;
pub use offset::offset_chains;
pub use offset::offset_wires;
pub use offset::offset_with;
pub use offset::raw_offsets;
pub use offset::trim_offsets;
pub use region::Profile;
pub use region::Region;
pub use region::regions;
pub use solve::SolveError;
pub use solve::SolveReport;
pub use solve::solve;
pub use wire::Wire;
pub use wire::WireCurve;
pub use wire::wires;

/// How near to one direction, as the sine of the angle between them, the curves' tangents at a join
/// must be for the join to be smooth rather than a corner.
const SMOOTH: f64 = 1e-9;

/// Whether a wire running along `a` and on along `b` turns there by an angle whose sine is at most
/// 1e-9 and runs on forwards, rather than at a corner.
pub fn smooth(a: golf_spaces::Vector2, b: golf_spaces::Vector2) -> bool {
    a.perp_dot(b).abs() <= SMOOTH && a.dot(b) > 0.
}

/// Why a sketch could not be solved, joined into wires and regions, combined, offset or filleted.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SketchError {
    /// A curve could not be built, such as an arc whose points are in a line, or a pcurve that
    /// does not start at parameter 0.
    #[error(transparent)]
    Geometry(#[from] golf_core::geometry::GeometryError),
    /// There are no curves to join, or an offset leaves nothing.
    #[error("a sketch with no curves")]
    Empty,
    /// A line, arc, circle or constraint names an entity the sketch does not have.
    #[error("the sketch has no entity {0:?}")]
    NoEntity(EntityId),
    /// A line, arc or circle, or a constraint, names an entity that should be a point but is not.
    #[error("entity {0:?} is not a point")]
    NotAPoint(EntityId),
    /// An odd number of curve ends meet at the point, with no curve leading from it to a free end.
    #[error("an odd number of curve ends meet at {0}")]
    Branch(golf_spaces::Point2),
    /// The curves meet in a way that does not split into loops: some cross or overlap away from
    /// their ends.
    #[error("the curves cross or overlap away from their ends")]
    Crossing,
    /// The curve is no longer than the tolerance.
    #[error("entity {0:?} is no longer than the tolerance")]
    Short(EntityId),
    /// A loop through the entity encloses no area wider than the tolerance.
    #[error("the loop through entity {0:?} is no wider than the tolerance")]
    NoWidth(EntityId),
    /// Combined regions that leave a part no wider than the tolerance.
    #[error("the combined regions leave a part no wider than the tolerance")]
    Sliver,
    /// A fillet radius, in millimetres, that is not finite and above zero.
    #[error("a radius of {0} is not positive")]
    Radius(f64),
    /// An offset distance that is not finite.
    #[error("a distance of {0} is not finite")]
    Distance(f64),
    /// An offset piece names an original curve that is not among the originals.
    #[error("there is no original curve {0}")]
    Source(usize),
    /// No arc of the radius rounds the corner at the point without reaching past a curve beside
    /// it.
    #[error("no arc of the radius fits the corner at {0}")]
    TooLarge(golf_spaces::Point2),
    /// The corner at the point is beside a curve that is not a line or an arc, which
    /// [`fillet_corners`] cannot round yet.
    #[error("the corner at {0} is beside a curve that is not a line or an arc")]
    CornerCurve(golf_spaces::Point2),
}
