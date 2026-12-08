/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;

use crate::geometry::Curve;

/// The kind of a [`Curve`], with sinusoids and spirals together as helices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CurveKind {
    /// A [`Curve::Line`].
    Line,
    /// A [`Curve::Circle`].
    Circle,
    /// A [`Curve::Ellipse`].
    Ellipse,
    /// A [`Curve::Nurbs`].
    Nurbs,
    /// A [`Curve::Sinusoid`] or a [`Curve::Spiral`].
    Helix,
    /// A [`Curve::Polyline`].
    Polyline,
    /// A [`Curve::Mapped`] or a [`Curve::Coordinates`].
    Other,
}

impl<V: Coords> Curve<V> {
    /// The curve's kind, with its radius in millimetres where it is a circle.
    pub fn shape(&self) -> (CurveKind, Option<f64>) {
        match self {
            Curve::Circle(c) => (CurveKind::Circle, Some(c.radius())),
            _ => (self.kind(), None),
        }
    }

    /// Which variant this is, as a [`CurveKind`] without its data; sinusoids and spirals are both
    /// [`CurveKind::Helix`].
    pub fn kind(&self) -> CurveKind {
        match self {
            Curve::Line(_) => CurveKind::Line,
            Curve::Circle(_) => CurveKind::Circle,
            Curve::Ellipse(_) => CurveKind::Ellipse,
            Curve::Nurbs(_) => CurveKind::Nurbs,
            Curve::Sinusoid(_) | Curve::Spiral(_) => CurveKind::Helix,
            Curve::Polyline(_) => CurveKind::Polyline,
            _ => CurveKind::Other,
        }
    }
}
