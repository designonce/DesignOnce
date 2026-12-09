/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::geometry::Entity;
use crate::geometry::MOST_APPROXIMATION_SPANS;
use crate::geometry::PartKey;
use crate::nurbs::NurbsError;

/// Why a read or edit of a part cannot use the [`Operation`](crate::part::Operation) it comes
/// from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ContextError {
    /// The operation, or one it was made inside, was aborted: dropped before it committed, or
    /// stopped by a failed command.
    #[error("the originating operation was aborted")]
    Aborted,
    /// The operation is no longer working: it has committed or failed, or the operation it was
    /// made inside did not commit.
    #[error("the editing operation has failed")]
    Failed,
    /// One of the part's internal tables lacks an entry it should hold, or cannot be built from
    /// the part's records. This is a fault in golf, not in the caller's input.
    #[error("the part's internal tables do not match its records")]
    Inconsistent,
    /// No more part keys, versions or internal ids can be given out.
    #[error("part identities are exhausted")]
    Exhausted,
    /// A lock on one of the part's caches was poisoned by a panic on another thread.
    #[error("the cache lock was poisoned")]
    Poisoned,
}

/// The error of a read of a part's records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AccessError {
    /// The part's operation cannot be read: [`ContextError::Aborted`] when it was aborted,
    /// [`ContextError::Failed`] when it is no longer working, and [`ContextError::Inconsistent`]
    /// when an internal table lacks an entry.
    #[error(transparent)]
    Context(#[from] ContextError),
    /// A placement given to place a part or view is not finite or not rigid.
    #[error("the placement must give finite points and rigid record placements")]
    InvalidPlacement,
    /// No body or edit frame gives the placement of this record.
    #[error("no body or working frame supplies the placement of {0:?}")]
    MissingFrame(Entity),
    /// A query with no part was asked for something only a part has (its key, handle, identity,
    /// placement, adjacency or colour), or a moved view was asked for an identity.
    #[error("the read is not of a part version")]
    Detached,
    /// The part has no record with this key: it was removed or never existed.
    #[error("part {part} has no record {entity:?}")]
    Missing {
        /// The part that was read.
        part: PartKey,
        /// The record that was asked for.
        entity: Entity,
    },
    /// An edge or vertex id in a face's domain has no record bound to it, or two ids are bound to
    /// one record.
    #[error("the numerical id is not bound to {0:?}")]
    Unbound(Entity),
    /// The identity names a record of another part than the one read.
    #[error("the identity belongs to another part")]
    OtherPart,
    /// The handle's record is not the one the part holds for the handle's key, so the handle is
    /// from another version.
    #[error("the loaded record does not belong to the selected part: {0:?}")]
    MismatchedRecord(Entity),
}

/// Why a curve, surface or frame cannot be built from the given values.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum GeometryError {
    /// The placement is not a finite isometry; see
    /// [`PlacementError`](golf_spaces::PlacementError).
    #[error(transparent)]
    Placement(#[from] golf_spaces::PlacementError),
    /// An axis or direction has zero length.
    #[error("an axis or direction is zero")]
    ZeroAxis,
    /// Two directions that should fix a frame's axes are parallel.
    #[error("the x axis is parallel to the z axis")]
    ParallelAxes,
    /// Three points that should fix a circle or plane are on one line.
    #[error("the points are on one line")]
    Collinear,
    /// A frame in one dimension was asked to reverse its axis, which no rotation does.
    #[error("in one dimension no rotation reverses the axis")]
    Reversed,
    /// The radius, in millimetres, is not finite and positive.
    #[error("radius {0} is not finite and positive")]
    Radius(f64),
    /// The length, in millimetres, is not finite and positive.
    #[error("length {0} is not finite and positive")]
    Length(f64),
    /// The angle, in radians, is not finite.
    #[error("angle {0} is not finite")]
    Angle(f64),
    /// The arc or number of turns, in radians or turns, is not finite or is zero.
    #[error("arc {0} is not finite and non-zero")]
    Arc(f64),
    /// The half angle of a cone, in radians, is not inside (-π/2, π/2).
    #[error("half angle {0} is not inside (-π/2, π/2)")]
    HalfAngle(f64),
    /// A cone with a zero half angle, which is a cylinder, has a radius that is not positive.
    #[error("a cone with a zero half angle needs a positive radius, not {0}")]
    FlatCone(f64),
    /// The frequency of a sinusoid or spiral is not finite and positive, and the curve is not
    /// straight.
    #[error("frequency {0} is not finite and positive, or zero for a straight curve")]
    Frequency(f64),
    /// A coefficient of a pcurve is not finite.
    #[error("a coefficient is not finite")]
    Coefficient,
    /// A spiral's amplitudes do not grow from turn to turn.
    #[error("a spiral's amplitudes do not grow")]
    NoGrowth,
    /// The operation does not accept this kind of curve.
    #[error("this curve kind is not supported by the operation")]
    UnsupportedCurve,
    /// The path or frame has no defined direction at some point, such as where its tangent is zero.
    #[error("the path or frame is numerically degenerate")]
    UndefinedFrame,
    /// The samples of a frame are not valid, or its path does not have C2 continuity.
    #[error("invalid frame samples or a path without C2 continuity")]
    FrameSamples,
    /// The frame could not be shown to be regular on this parameter interval.
    #[error("frame regularity is unresolved on [{from}, {to}]")]
    FrameInterval {
        /// The start of the interval.
        from: f64,
        /// The end of the interval.
        to: f64,
    },
    /// A swept surface could not be shown to have parameter directions that cross everywhere.
    #[error("a sweep's parameters could not be shown to run across each other everywhere")]
    SweepRegularity,
    /// The parameter interval is not inside the curve's span.
    #[error("parameter interval [{from}, {to}] is not inside [0, {span}]")]
    ParameterRange {
        /// The start of the interval.
        from: f64,
        /// The end of the interval.
        to: f64,
        /// The length of the curve's parameter span, which starts at zero.
        span: f64,
    },
    /// An offset surface cannot be built on this kind of surface.
    #[error("this surface kind is not supported as an offset base")]
    UnsupportedOffset,
    /// The operation does not accept this kind of surface.
    #[error("this surface kind is not supported by the operation")]
    UnsupportedSurface,
    /// The base surface of an offset does not have C2 continuity inside the domain.
    #[error("the offset base does not have C2 continuity inside the domain")]
    OffsetContinuity,
    /// An offset surface could not be shown to have parameter directions that cross everywhere.
    #[error("an offset's parameters could not be shown to run across each other everywhere")]
    OffsetRegularity,
    /// An offset surface was not shown to be regular before its search split the domain into
    /// the number of boxes held.
    #[error("an offset was not proven regular within {0} boxes")]
    OffsetPatchLimit(usize),
    /// The base surface of an offset has a point where its parameter directions do not cross.
    #[error("the offset base's parameters do not run across each other everywhere")]
    OffsetBaseIrregular,
    /// The parameter rectangle is not finite and ordered, or not inside the surface's domain.
    #[error(
        "the parameter rectangle is not finite and ordered, or not inside the surface's domain"
    )]
    SurfaceDomain,
    /// A pcurve raised onto a surface starts at the parameter held, not at zero.
    #[error("the first parameter is {0}, not zero")]
    Start(f64),
    /// There are no points to fit a curve through.
    #[error("there are no points to fit")]
    NoPoints,
    /// The tolerance, in millimetres, is not finite, or is not above zero (below zero for a
    /// [`Mark`](crate::geometry::Mark)).
    #[error("tolerance {0} is not finite and positive")]
    Tolerance(f64),
    /// A point on the curve that is fitted or checked is not finite.
    #[error("a point of the curve is not finite")]
    NotFinite,
    /// No cubic curve with at most [`MOST_APPROXIMATION_SPANS`] spans is within the tolerance
    /// held, in millimetres, of the curve.
    #[error("no cubic of at most {MOST_APPROXIMATION_SPANS} spans is within {0} of the curve")]
    Approximation(f64),
    /// A loft has fewer than two sections, sections at parameters that do not increase, or a length
    /// that is not positive.
    #[error("a loft needs two or more sections at increasing parameters and a positive length")]
    Loft,
    /// The major radius of a torus is not larger than its minor radius.
    #[error("major radius {major} is not larger than minor radius {minor}")]
    TorusRadii {
        /// The radius of the circle the tube's centre follows, in millimetres.
        major: f64,
        /// The radius of the tube, in millimetres.
        minor: f64,
    },
    /// The geometry is built on other geometry more than [`MAX_DEPTH`] levels deep.
    #[error("geometry {0} deep is past the limit of {MAX_DEPTH}; approximate it instead")]
    Depth(u8),
    /// A curve on a surface is given a depth that is not more than the surface's.
    #[error("a curve on a surface of depth {} cannot have depth {depth}", least - 1)]
    ShallowDepth {
        /// The depth given.
        depth: u8,
        /// The least depth the curve can have: one more than the surface's.
        least: u8,
    },
    /// A canal surface record has numbers that are not finite, directions that are not unit, or
    /// pieces that are empty or do not join end to end.
    #[error(
        "a canal record whose numbers are not finite, whose directions are not unit, or whose \
         pieces are empty or do not run on from each other"
    )]
    CanalRecord,
    /// A NURBS curve or surface is not valid; see [`NurbsError`].
    #[error(transparent)]
    Nurbs(#[from] NurbsError),
}

/// The deepest geometry built on other geometry may be.
pub const MAX_DEPTH: u8 = 32;

/// `radius`, if it is finite and positive.
pub(in crate::geometry) fn positive_radius(radius: f64) -> Result<f64, GeometryError> {
    match radius.is_finite() && radius > 0. {
        true => Ok(radius),
        false => Err(GeometryError::Radius(radius)),
    }
}

/// Why the nearest parameter to a point on a curve or surface cannot be found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProjectError {
    /// The point is where more than one parameter is equally near, such as on the axis of a
    /// cylinder or at the pole of a sphere, and there was no hint to choose between them.
    #[error("the nearest parameter is not unique and there was no hint")]
    Ambiguous,
    /// The search for the nearest parameter did not settle within its steps.
    #[error("the search for the nearest parameter did not settle")]
    Unsettled,
    /// The search for the nearest parameter examined more parts of the surface than its limit,
    /// the value held.
    #[error("the search for the nearest parameter examined more than {0} parts of the surface")]
    SearchLimit(usize),
}

/// Why a surface's normal at the point nearest a given point cannot be found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NormalError {
    /// The nearest parameter cannot be found; see [`ProjectError`].
    #[error(transparent)]
    Project(#[from] ProjectError),
    /// The surface has no normal at the nearest point, such as at the apex of a cone.
    #[error("the surface has no normal there")]
    NoNormal,
}
