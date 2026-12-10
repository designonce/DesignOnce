/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::error::GeometryError;
use crate::geometry::Entity;
use crate::geometry::PartKey;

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
