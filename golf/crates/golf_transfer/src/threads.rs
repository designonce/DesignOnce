/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part as b;

use crate::Error;
use crate::Id;
use crate::Reference;
use crate::Thread;
use crate::ThreadEnd;
use crate::ThreadHand;
use crate::ThreadSide;
use crate::ThreadSpec;
use crate::geometry::Transform;

impl ThreadSpec {
    /// The record of `spec`.
    pub fn from_kernel(spec: &golf_threads::Spec) -> Self {
        let record = spec.record();
        match record.thread {
            golf_threads::ThreadRecord::Listed(designation) => Self::Listed {
                designation,
                allowance: record.allowance,
            },
            golf_threads::ThreadRecord::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                class,
            } => Self::IsoForm {
                diameter,
                pitch,
                starts,
                hand: ThreadHand::from_kernel(hand),
                class,
                allowance: record.allowance,
            },
        }
    }

    /// The spec the record holds.
    ///
    /// # Errors
    ///
    /// [`Error::Thread`] where golf does not list the designation, or refuses a number, class or
    /// allowance of the record.
    pub fn to_kernel(&self) -> Result<golf_threads::Spec, Error> {
        let record = match self {
            Self::Listed {
                designation,
                allowance,
            } => golf_threads::SpecRecord {
                thread: golf_threads::ThreadRecord::Listed(designation.clone()),
                allowance: *allowance,
            },
            Self::IsoForm {
                diameter,
                pitch,
                starts,
                hand,
                class,
                allowance,
            } => golf_threads::SpecRecord {
                thread: golf_threads::ThreadRecord::IsoForm {
                    diameter: *diameter,
                    pitch: *pitch,
                    starts: *starts,
                    hand: hand.to_kernel(),
                    class: class.clone(),
                },
                allowance: *allowance,
            },
        };
        Ok(golf_threads::Spec::from_record(&record)?)
    }
}

impl ThreadSide {
    /// The record of `side`.
    pub fn from_kernel(side: golf_threads::Side) -> Self {
        match side {
            golf_threads::Side::External => Self::External,
            golf_threads::Side::Internal => Self::Internal,
        }
    }

    /// The side the record names.
    pub fn to_kernel(self) -> golf_threads::Side {
        match self {
            Self::External => golf_threads::Side::External,
            Self::Internal => golf_threads::Side::Internal,
        }
    }
}

impl ThreadHand {
    /// The record of `hand`.
    pub fn from_kernel(hand: golf_threads::Hand) -> Self {
        match hand {
            golf_threads::Hand::Right => Self::Right,
            golf_threads::Hand::Left => Self::Left,
        }
    }

    /// The hand the record names.
    pub fn to_kernel(self) -> golf_threads::Hand {
        match self {
            Self::Right => golf_threads::Hand::Right,
            Self::Left => golf_threads::Hand::Left,
        }
    }
}

impl ThreadEnd {
    /// The record of `end`.
    pub fn from_kernel(end: b::ThreadEnd) -> Self {
        match end {
            b::ThreadEnd::Through => Self::Through,
            b::ThreadEnd::RunOut => Self::RunOut,
            b::ThreadEnd::Chamfer => Self::Chamfer,
        }
    }

    /// The end the record names.
    pub fn to_kernel(self) -> b::ThreadEnd {
        match self {
            Self::Through => b::ThreadEnd::Through,
            Self::RunOut => b::ThreadEnd::RunOut,
            Self::Chamfer => b::ThreadEnd::Chamfer,
        }
    }
}

impl Thread {
    /// The row of `part`'s thread `key`, in the part's frame, with each face as `face` gives it.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] where `part` has no thread `key`, [`Error::Face`] where its faces'
    /// extent cannot be measured, and the errors of `face`.
    pub fn from_kernel(
        part: &b::Part,
        key: b::ThreadKey,
        face: impl Fn(golf_core::geometry::FaceKey) -> Result<Reference, Error>,
    ) -> Result<Self, Error> {
        let thread = part.thread(key)?;
        let spec = &thread.spec;
        let diameters = spec.diameters(thread.side);
        Ok(Self {
            id: Id::from(key),
            faces: thread
                .faces
                .iter()
                .map(|&f| face(f))
                .collect::<Result<_, Error>>()?,
            spec: ThreadSpec::from_kernel(spec),
            designation: spec.callout(),
            side: ThreadSide::from_kernel(thread.side),
            hand: ThreadHand::from_kernel(spec.hand()),
            starts: spec.starts(),
            pitch: spec.pitch(),
            frame: Transform::from_kernel(thread.frame),
            radius: thread.radius,
            band: thread.band.map(b::ThreadBound::at),
            band_ends: thread
                .band
                .map(|bound| matches!(bound, b::ThreadBound::End(_))),
            ends: thread.ends.map(|end| end.map(ThreadEnd::from_kernel)),
            phase: thread.phase,
            extent: part.thread_extent(key)?,
            major: diameters.major,
            minor: diameters.minor,
        })
    }

    /// The kernel's thread with no faces, which the caller gives it in the part it rebuilds.
    ///
    /// # Errors
    ///
    /// The errors of [`ThreadSpec::to_kernel`], [`Error::Value`] where a number is not finite,
    /// and [`Error::Placement`] where the frame is not rigid.
    pub fn to_kernel(&self) -> Result<b::ThreadNote, Error> {
        if ![self.radius, self.phase, self.band[0], self.band[1]]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(Error::Value(crate::ValueError::NotFinite));
        }
        let bound = |at: f64, end: bool| match end {
            true => b::ThreadBound::End(at),
            false => b::ThreadBound::At(at),
        };
        Ok(b::ThreadNote {
            faces: Vec::new(),
            spec: self.spec.to_kernel()?,
            side: self.side.to_kernel(),
            frame: self.frame.to_kernel()?,
            radius: self.radius,
            band: [
                bound(self.band[0], self.band_ends[0]),
                bound(self.band[1], self.band_ends[1]),
            ],
            ends: self.ends.map(|end| end.map(ThreadEnd::to_kernel)),
            phase: self.phase,
        })
    }
}
