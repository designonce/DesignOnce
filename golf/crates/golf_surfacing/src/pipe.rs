/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::GeometryError;
use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::InvalidInput;
use crate::SurfacingError;
use crate::UnsupportedInput;

/// A piece of a path: a line, or an arc turning by `angle` radians anticlockwise about `axis`
/// through `centre`, from `from`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathSegment {
    /// A straight piece.
    Line {
        /// Where it starts.
        from: Point3,
        /// Where it ends.
        to: Point3,
    },
    /// A circular arc.
    Arc {
        /// A point on the axis.
        centre: Point3,
        /// The axis's direction, of unit length.
        axis: Vector3,
        /// Where it starts.
        from: Point3,
        /// How far it turns, in radians, anticlockwise about `axis`.
        angle: f64,
    },
}

impl PathSegment {
    /// Where the piece starts.
    pub fn start(&self) -> Point3 {
        match self {
            PathSegment::Line { from, .. } | PathSegment::Arc { from, .. } => *from,
        }
    }

    /// The motion along the piece: a translation along a line, a turn about an arc's axis.
    pub fn motion(&self) -> Result<Rigid<Isometry3>, GeometryError> {
        Ok(Rigid::new(match *self {
            PathSegment::Line { from, to } => Isometry3::from_parts(to - from, Rotation3::IDENTITY),
            PathSegment::Arc {
                centre,
                axis,
                angle,
                ..
            } => {
                let turn = real::rotation3(axis, angle);
                let shift = centre - turn * centre;
                Isometry3::from_parts(shift, turn)
            }
        })?)
    }

    /// Where the piece ends.
    ///
    /// # Errors
    ///
    /// As [`motion`](Self::motion).
    pub fn end(&self) -> Result<Point3, GeometryError> {
        Ok(self.motion()? * self.start())
    }

    /// The piece's length, in millimetres.
    pub fn length(&self) -> f64 {
        match *self {
            PathSegment::Line { from, to } => (to - from).length(),
            PathSegment::Arc {
                centre,
                axis,
                from,
                angle,
            } => axis.cross(from - centre).length() * angle.abs(),
        }
    }

    /// The unit direction the path runs at its start and at its end. `None` for a piece of no
    /// length, which an arc whose angle is zero or not finite is.
    pub fn directions(&self) -> Option<[Vector3; 2]> {
        match *self {
            PathSegment::Line { from, to } => {
                let d = (to - from).try_normalize_over(f64::MIN_POSITIVE)?;
                Some([d, d])
            }
            PathSegment::Arc {
                centre,
                axis,
                from,
                angle,
            } => {
                if !angle.is_finite() || angle == 0. {
                    return None;
                }
                let start = axis
                    .cross(from - centre)
                    .try_normalize_over(f64::MIN_POSITIVE)?
                    * angle.signum();
                Some([start, self.motion().ok()?.transform_vector(start)])
            }
        }
    }
}

/// Where each piece of the path starts, as the motion that carries a profile from the start of the
/// path there: the motions of the pieces before it, one after another. Along a line a profile is
/// moved without turning and along an arc it turns with the arc, so a profile across the path at
/// its start stays across it. The path must run on smoothly from each piece to the next: each piece
/// starting within `tolerance` of where the one before ends, and turning from it by so little that
/// carrying on along either moves the longer piece's far end by no more than `tolerance`.
pub fn stations(
    path: &[PathSegment],
    tolerance: f64,
) -> Result<Vec<Rigid<Isometry3>>, SurfacingError> {
    let mut at = golf_spaces::Rigid::IDENTITY;
    let mut stations = Vec::new();
    for (k, piece) in path.iter().enumerate() {
        let [start, _] = piece
            .directions()
            .ok_or(SurfacingError::Invalid(InvalidInput::PathPieceLength))?;
        if k > 0 {
            let before = &path[k - 1];
            let [_, end] = before
                .directions()
                .ok_or(SurfacingError::Invalid(InvalidInput::PathPieceLength))?;
            if (before.end()? - piece.start()).length() > tolerance {
                return Err(SurfacingError::Invalid(InvalidInput::PathGap));
            }
            let longer = before.length().max(piece.length());
            if end.cross(start).length() * longer > tolerance || end.dot(start) < 0. {
                return Err(SurfacingError::Unsupported(UnsupportedInput::PathCorner));
            }
        }
        stations.push(at);
        at = piece.motion()?.compose(at).map_err(GeometryError::from)?;
    }
    Ok(stations)
}
