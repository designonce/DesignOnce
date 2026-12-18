/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::geometry::FaceKey;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::Mirror;

/// Where a [`ThreadNote`]'s band starts or stops, along its frame's z, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ThreadBound {
    /// At this distance, whatever the cylinder does there.
    At(f64),
    /// At the end of the cylinder, which was at this distance when the thread was placed.
    End(f64),
}

impl ThreadBound {
    /// The distance along the frame's z.
    pub fn at(self) -> f64 {
        match self {
            Self::At(at) | Self::End(at) => at,
        }
    }
}

/// How a thread asked for its groove to end at one end of its band.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadEnd {
    /// At full depth to the end.
    Through,
    /// Rising out of the face over the last pitch.
    RunOut,
    /// At full depth to the end, after the open end of the cylinder is chamfered.
    Chamfer,
}

/// A thread that a part records on a cylinder, or for a taper thread on a cone, and does not
/// model: the faces stay plain, as a drawing's thread note leaves them.
///
/// A taper thread's cone widens along the frame's z by its standard's
/// [`RATE`](golf_threads::Taper::RATE) of diameter per unit of length, so the frame's z points to
/// the cone's wide end whichever end the thread was placed from.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadNote {
    /// The faces of the thread's cylinder, each a face of the part. Empty only where an edit
    /// removed them all and no settle pass has run since.
    pub faces: Vec<FaceKey>,
    /// The thread.
    pub spec: golf_threads::Spec,
    /// On a shaft or in a hole.
    pub side: golf_threads::Side,
    /// In the part's frame: the origin on the axis, z the way the thread runs along it (for a
    /// taper thread, towards the cone's wide end), and x where the middle of a ridge (external)
    /// or of a groove (internal) crosses the xy plane at [`phase`](Self::phase).
    pub frame: golf_spaces::Rigid<Isometry<3>>,
    /// The radius of the cylinder, or of the cone in the frame's xy plane, in millimetres.
    pub radius: f64,
    /// Where the thread starts and stops along the frame's z.
    pub band: [ThreadBound; 2],
    /// How the groove ends at each end of the band, as asked; `None` where the caller left it to
    /// the default.
    pub ends: [Option<ThreadEnd>; 2],
    /// Where along the frame's z the middle of the ridge or groove crosses the frame's +x side,
    /// in millimetres.
    pub phase: f64,
}

impl ThreadNote {
    /// How much the radius of the thread's faces grows for each millimetre along the frame's z:
    /// half its standard's [`RATE`](golf_threads::Taper::RATE) for a taper thread, 0 for a
    /// parallel one.
    pub fn slope(&self) -> f64 {
        match self.spec.taper() {
            Some(_) => golf_threads::Taper::RATE / 2.,
            None => 0.,
        }
    }

    /// The radius of the thread's faces `z` millimetres along the frame's z.
    pub fn radius_at(&self, z: f64) -> f64 {
        self.radius + self.slope() * z
    }

    /// The note with its frame moved by `motion`.
    ///
    /// # Errors
    ///
    /// [`GeometryError`] where the moved frame is not finite.
    pub fn moved(&self, motion: golf_spaces::Rigid<Isometry<3>>) -> Result<Self, GeometryError> {
        Ok(Self {
            frame: motion.compose(self.frame)?,
            ..self.clone()
        })
    }

    /// The note reflected in `mirror`: its frame's origin, x and z are reflected, and its spec,
    /// hand included, is kept.
    ///
    /// # Errors
    ///
    /// [`GeometryError`] where the reflected frame is not finite.
    pub fn mirrored(&self, mirror: &Mirror) -> Result<Self, GeometryError> {
        Ok(Self {
            frame: mirror.plane(self.frame)?,
            ..self.clone()
        })
    }
}
