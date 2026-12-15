/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::geometry::Surface;

/// The kind of a [`Surface`]: one value for each of its variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceKind {
    /// A [`Surface::Plane`].
    Plane,
    /// A [`Surface::Cylinder`].
    Cylinder,
    /// A [`Surface::Cone`].
    Cone,
    /// A [`Surface::Sphere`].
    Sphere,
    /// A [`Surface::Torus`].
    Torus,
    /// A [`Surface::Revolution`].
    Revolution,
    /// A [`Surface::Extrusion`].
    Extrusion,
    /// A [`Surface::Loft`].
    Loft,
    /// A [`Surface::Sweep`].
    Sweep,
    /// A [`Surface::Helicoid`].
    Helicoid,
    /// A [`Surface::Offset`].
    Offset,
    /// A [`Surface::Nurbs`].
    Nurbs,
    /// A [`Surface::Mesh`].
    Mesh,
}

impl Surface {
    /// Which variant this is, as a [`SurfaceKind`] without its data.
    pub fn kind(&self) -> SurfaceKind {
        match self {
            Self::Plane(_) => SurfaceKind::Plane,
            Self::Cylinder(_) => SurfaceKind::Cylinder,
            Self::Cone(_) => SurfaceKind::Cone,
            Self::Sphere(_) => SurfaceKind::Sphere,
            Self::Torus(_) => SurfaceKind::Torus,
            Self::Revolution(_) => SurfaceKind::Revolution,
            Self::Extrusion(_) => SurfaceKind::Extrusion,
            Self::Loft(_) => SurfaceKind::Loft,
            Self::Sweep(_) => SurfaceKind::Sweep,
            Self::Helicoid(_) => SurfaceKind::Helicoid,
            Self::Offset(_) => SurfaceKind::Offset,
            Self::Mesh(_) => SurfaceKind::Mesh,
            Self::Nurbs(_) => SurfaceKind::Nurbs,
        }
    }

    /// The radius in millimetres of a cylinder or a sphere; `None` for any other kind.
    pub fn radius(&self) -> Option<f64> {
        match self {
            Self::Cylinder(c) => Some(c.radius()),
            Self::Sphere(s) => Some(s.radius()),
            _ => None,
        }
    }
}
