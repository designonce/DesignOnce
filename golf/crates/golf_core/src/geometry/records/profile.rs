/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Isometry3;

use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::Mirror;
use crate::geometry::Pcurve;
use crate::geometry::UvMap;

/// Whether a [`Profile`] is a sketch, which bounds an area, or a chain, which bounds none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProfileKind {
    /// Closed loops; a point is inside where an odd number of them are around it.
    Sketch,
    /// One open run of curves.
    Chain,
}

/// Curves on a plane that a part keeps as construction geometry: a sketch's loops or a chain's
/// run. A profile is in no shell, so nothing that reads faces, edges or owners sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// A sketch or a chain.
    pub kind: ProfileKind,
    /// Where the plane is. The curves are in its x and y.
    pub plane: golf_spaces::Rigid<Isometry<3>>,
    /// The loops of a sketch, each closed, or the one open run of a chain.
    pub wires: Vec<ProfileWire>,
}

/// One loop or run of a [`Profile`].
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileWire {
    /// The curves, in the order the wire runs through them.
    pub curves: Vec<ProfileCurve>,
    /// Whether the last curve's end meets the first curve's start.
    pub closed: bool,
}

/// One curve of a [`ProfileWire`].
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileCurve {
    /// The curve in the plane's x and y, running its own way.
    pub pcurve: Arc<Pcurve>,
    /// Whether the wire runs along the curve from its end to its start.
    pub reversed: bool,
}

impl Profile {
    /// The profile moved by `motion`: its curves keep their place on the plane.
    ///
    /// # Errors
    ///
    /// [`GeometryError`] where the moved plane is not finite.
    pub fn moved(&self, motion: golf_spaces::Rigid<Isometry<3>>) -> Result<Self, GeometryError> {
        Ok(Self {
            plane: motion.compose(self.plane)?,
            ..self.clone()
        })
    }

    /// The profile reflected in `mirror`. Its plane's normal is the reflection of its own, each
    /// loop keeps its sense about the plane's normal, and a chain runs from the reflection of its
    /// start.
    ///
    /// # Errors
    ///
    /// [`GeometryError`] where the reflected plane is not finite or a curve cannot be reflected.
    pub fn mirrored(&self, mirror: &Mirror) -> Result<Self, GeometryError> {
        let wires = self
            .wires
            .iter()
            .map(|wire| {
                let curves = wire
                    .curves
                    .iter()
                    .map(|c| {
                        Ok(ProfileCurve {
                            pcurve: Arc::new(UvMap::NegateV.pcurve(&c.pcurve)?),
                            reversed: c.reversed,
                        })
                    })
                    .collect::<Result<Vec<_>, GeometryError>>()?;
                let wire = ProfileWire {
                    curves,
                    closed: wire.closed,
                };
                Ok(match wire.closed {
                    true => wire.reversed(),
                    false => wire,
                })
            })
            .collect::<Result<_, GeometryError>>()?;
        Ok(Self {
            kind: self.kind,
            plane: mirror.plane(self.plane)?,
            wires,
        })
    }

    /// The profile scaled by `by` about the origin: its plane's origin and every length on it
    /// `by` times their own.
    ///
    /// # Errors
    ///
    /// [`GeometryError`] where a curve cannot be scaled or the scaled plane is not finite.
    pub fn scaled(&self, by: f64) -> Result<Self, GeometryError> {
        let plane = golf_spaces::Rigid::new(Isometry3::from_parts(
            self.plane.translation() * by,
            self.plane.rotation(),
        ))?;
        let wires = self
            .wires
            .iter()
            .map(|wire| {
                Ok(ProfileWire {
                    curves: wire
                        .curves
                        .iter()
                        .map(|c| {
                            Ok(ProfileCurve {
                                pcurve: Arc::new(c.pcurve.sized(by)?),
                                reversed: c.reversed,
                            })
                        })
                        .collect::<Result<_, GeometryError>>()?,
                    closed: wire.closed,
                })
            })
            .collect::<Result<_, GeometryError>>()?;
        Ok(Self {
            kind: self.kind,
            plane,
            wires,
        })
    }
}

impl ProfileWire {
    /// The same wire, run the other way.
    pub fn reversed(&self) -> Self {
        Self {
            curves: self
                .curves
                .iter()
                .rev()
                .map(|c| ProfileCurve {
                    pcurve: c.pcurve.clone(),
                    reversed: !c.reversed,
                })
                .collect(),
            closed: self.closed,
        }
    }
}
