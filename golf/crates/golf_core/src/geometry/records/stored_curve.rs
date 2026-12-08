/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Rigid;
use golf_spaces::Vector3;

use crate::geometry::Curve;
use crate::geometry::Isometry;
use crate::geometry::Pcurve;
use crate::geometry::Placed;
use crate::geometry::SpaceCurve;
use crate::geometry::SpaceCurveRef;

/// A curve record of a part: a curve in space, or a pcurve on a surface record.
///
/// [`borrowed`](Self::borrowed) and [`placed`](Self::placed) give it as a
/// [`SpaceCurveRef`] or [`SpaceCurve`] at a placement.
#[derive(Clone, Debug)]
pub enum StoredCurve {
    /// A curve in space, in its own frame.
    Free(Arc<Curve<Vector3>>),
    /// A pcurve on a surface record, exactly on the surface.
    OnSurface {
        /// The surface record the curve lies on.
        surface: crate::geometry::SurfaceHandle,
        /// The curve in the surface's parameters, with its parameter starting at zero.
        pcurve: Arc<Pcurve>,
        /// How many levels of geometry the curve is built on: one more than its surface. At most
        /// [`MAX_DEPTH`](crate::geometry::MAX_DEPTH).
        depth: u8,
        /// The same curve in space over the pcurve's span, with the same parameter, where one is
        /// known.
        free: Option<Arc<Placed<Curve<Vector3>>>>,
    },
}

impl StoredCurve {
    /// The key of the surface record the curve lies on, or `None` for a curve in space.
    pub fn supporting_surface(&self) -> Option<crate::geometry::SurfaceKey> {
        match self {
            Self::Free(_) => None,
            Self::OnSurface { surface, .. } => Some(surface.key),
        }
    }

    /// How many levels of geometry the curve is built on: zero for a curve in space.
    pub fn depth(&self) -> u8 {
        self.borrowed(Rigid::IDENTITY).depth()
    }

    /// The length of the curve's parameter domain.
    pub fn span(&self) -> f64 {
        self.borrowed(Rigid::IDENTITY).span()
    }

    /// The period of the curve's parameter where the curve is closed, or `None`.
    pub fn period(&self) -> Option<f64> {
        self.borrowed(Rigid::IDENTITY).period()
    }

    /// The same curve on `surface` in place of its surface record. A curve in space stays as it
    /// is.
    pub fn with_support(&self, surface: crate::geometry::SurfaceHandle) -> StoredCurve {
        match self {
            Self::Free(curve) => StoredCurve::Free(curve.clone()),
            Self::OnSurface {
                pcurve,
                depth,
                free,
                ..
            } => StoredCurve::OnSurface {
                surface,
                pcurve: pcurve.clone(),
                depth: *depth,
                free: free.clone(),
            },
        }
    }

    /// The curve of `pcurve` on `surface`, with `depth` as its [`depth`](Self::depth).
    ///
    /// # Errors
    ///
    /// [`GeometryError::Start`](crate::geometry::GeometryError::Start) when the pcurve's parameter
    /// does not start at zero.
    pub fn on_surface_at_depth(
        surface: crate::geometry::SurfaceHandle,
        pcurve: Arc<Pcurve>,
        depth: u8,
    ) -> Result<Self, crate::geometry::GeometryError> {
        if pcurve.origin() != 0. {
            return Err(crate::geometry::GeometryError::Start(pcurve.origin()));
        }
        let placed = Placed::borrowing(surface.pointer.as_ref(), Rigid::IDENTITY);
        let free = crate::geometry::meet::Raised {
            surface: &placed,
            pcurve: &pcurve,
        }
        .as_free()
        .map(|(curve, placement)| Arc::new(Placed::new(curve, placement)));
        Ok(Self::OnSurface {
            surface,
            pcurve,
            depth,
            free,
        })
    }

    /// The curve, borrowed and moved by `placement`. When the curve in space cannot be moved to
    /// a finite placement, the result reads the curve through its surface and pcurve instead.
    pub fn borrowed(&self, placement: Rigid<Isometry<3>>) -> SpaceCurveRef<'_> {
        match self {
            Self::Free(curve) => SpaceCurveRef::Free(Placed::borrowing(curve, placement)),
            Self::OnSurface {
                surface,
                pcurve,
                depth,
                free,
            } => SpaceCurveRef::OnSurface {
                surface: Placed::borrowing(&surface.pointer, placement),
                pcurve,
                depth: *depth,
                free: free
                    .as_deref()
                    .and_then(|curve| moved_free(&curve.as_ref(), placement)),
            },
        }
    }

    /// The curve, sharing its parts, moved by `placement`.
    pub fn placed(&self, placement: Rigid<Isometry<3>>) -> SpaceCurve {
        match self {
            Self::Free(curve) => {
                SpaceCurve::Free(Arc::new(Placed::from_storage(curve.clone(), placement)))
            }
            Self::OnSurface {
                surface,
                pcurve,
                depth,
                free,
            } => SpaceCurve::OnSurface {
                surface: Arc::new(Placed::from_storage(surface.pointer.clone(), placement)),
                pcurve: pcurve.clone(),
                depth: *depth,
                free: free
                    .as_ref()
                    .and_then(|curve| moved_free(curve, placement))
                    .map(Arc::new),
            },
        }
    }
}

/// A free form is optional when its placement cannot be represented in the requested frame.
fn moved_free<G, S: Clone>(
    curve: &Placed<G, S>,
    placement: Rigid<Isometry<3>>,
) -> Option<Placed<G, S>> {
    curve.moved(placement).ok()
}
