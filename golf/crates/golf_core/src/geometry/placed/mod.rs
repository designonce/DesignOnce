/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Coords;
use golf_spaces::Rigid;

use crate::geometry::Curve;
use crate::geometry::Isometry;
use crate::geometry::Surface;

/// Geometry in its standard position and the isometry that places it in the part. `S` holds the
/// geometry: by default an `Arc` that shares it, or a reference to one or to the geometry.
#[derive(Debug)]
pub struct Placed<G, S = Arc<G>> {
    /// The geometry in its standard position, held as `S` says.
    pub geometry: S,
    /// From the geometry's standard position to the part frame.
    pub isometry: Rigid<Isometry<3>>,
    kind: std::marker::PhantomData<fn() -> G>,
}

/// Where a [`Placed`] keeps its geometry.
pub trait Stored<G> {
    /// The geometry this value holds or refers to.
    fn stored(&self) -> &G;
}

impl<G> Stored<G> for Arc<G> {
    fn stored(&self) -> &G {
        self
    }
}

impl<G> Stored<G> for &Arc<G> {
    fn stored(&self) -> &G {
        self
    }
}

impl<G> Stored<G> for &G {
    fn stored(&self) -> &G {
        self
    }
}

impl<G, S: Clone> Clone for Placed<G, S> {
    fn clone(&self) -> Self {
        Self {
            geometry: self.geometry.clone(),
            isometry: self.isometry,
            kind: std::marker::PhantomData,
        }
    }
}

impl<G, S: Copy> Copy for Placed<G, S> {}

/// A [`Placed`] that borrows its geometry.
pub type PlacedRef<'a, G> = Placed<G, &'a G>;
/// A [`Placed`] that borrows the `Arc` holding its geometry, so it can make an owned [`Placed`]
/// again with [`retained`](Placed::retained).
pub type PlacedOwnerRef<'a, G> = Placed<G, &'a Arc<G>>;

impl<G> Placed<G> {
    /// `geometry`, moved into a new `Arc`, placed by `isometry`.
    pub fn new(geometry: G, isometry: Rigid<Isometry<3>>) -> Self {
        Self::from_storage(Arc::new(geometry), isometry)
    }

    /// The same placed geometry, borrowing this value's `Arc`.
    pub fn borrowed(&self) -> PlacedOwnerRef<'_, G> {
        Placed::from_storage(&self.geometry, self.isometry)
    }
}

impl<G> PlacedOwnerRef<'_, G> {
    /// The same placed geometry, owning a new reference to the borrowed `Arc`.
    pub fn retained(&self) -> Placed<G> {
        Placed::from_storage(Arc::clone(self.geometry), self.isometry)
    }
}

impl<'a, G> PlacedRef<'a, G> {
    /// `geometry`, borrowed, placed by `isometry`.
    pub fn borrowing(geometry: &'a G, isometry: Rigid<Isometry<3>>) -> Self {
        Self::from_storage(geometry, isometry)
    }
}

impl<'a, G> From<&'a Placed<G>> for PlacedOwnerRef<'a, G> {
    fn from(placed: &'a Placed<G>) -> Self {
        placed.borrowed()
    }
}
impl<'a, G> From<&'a Arc<Placed<G>>> for PlacedOwnerRef<'a, G> {
    fn from(placed: &'a Arc<Placed<G>>) -> Self {
        placed.borrowed()
    }
}
impl<'a, G> From<&PlacedOwnerRef<'a, G>> for PlacedOwnerRef<'a, G> {
    fn from(placed: &PlacedOwnerRef<'a, G>) -> Self {
        *placed
    }
}

impl<G, S> Placed<G, S> {
    /// The geometry `geometry` holds, placed by `isometry`.
    pub fn from_storage(geometry: S, isometry: Rigid<Isometry<3>>) -> Self {
        Self {
            geometry,
            isometry,
            kind: std::marker::PhantomData,
        }
    }

    /// The same geometry, moved in the part frame by `isometry` after its own placement.
    ///
    /// # Errors
    ///
    /// The [`PlacementError`](golf_spaces::PlacementError) of composing the two placements.
    pub fn moved(&self, isometry: Rigid<Isometry<3>>) -> Result<Self, golf_spaces::PlacementError>
    where
        S: Clone,
    {
        Ok(Self::from_storage(
            self.geometry.clone(),
            isometry.compose(self.isometry)?,
        ))
    }
}

impl<G, S: Stored<G>> Placed<G, S> {
    /// The geometry in its standard position.
    pub fn as_geometry(&self) -> &G {
        self.geometry.stored()
    }

    /// The same placed geometry, borrowing the geometry itself.
    pub fn as_ref(&self) -> PlacedRef<'_, G> {
        Placed::from_storage(self.geometry.stored(), self.isometry)
    }

    /// Whether both share one geometry allocation and have exactly equal placements. Geometric
    /// equivalence is not tested.
    pub fn same_geometry<T: Stored<G>>(&self, other: &Placed<G, T>) -> bool {
        std::ptr::eq(self.as_geometry(), other.as_geometry()) && self.isometry == other.isometry
    }
}

impl<G: Depth, S: Stored<G>> Placed<G, S> {
    /// The [`Depth`] of the geometry.
    pub fn depth(&self) -> u8 {
        self.as_geometry().depth()
    }
}

/// How deep geometry is built on other geometry: zero for geometry built
/// from numbers alone, and one deeper than its deepest part otherwise.
pub trait Depth {
    /// Zero for geometry built from numbers alone, or one more than the deepest geometry it is
    /// built on.
    fn depth(&self) -> u8;
}

impl<G: Depth + ?Sized> Depth for &G {
    fn depth(&self) -> u8 {
        (**self).depth()
    }
}

impl<G: Depth + ?Sized> Depth for Arc<G> {
    fn depth(&self) -> u8 {
        (**self).depth()
    }
}

impl<V: Coords> Depth for Curve<V> {
    fn depth(&self) -> u8 {
        match self {
            Curve::Mapped(m) => m.shape().depth().saturating_add(1),
            _ => 0,
        }
    }
}

impl Depth for Surface {
    fn depth(&self) -> u8 {
        match self {
            Surface::Loft(l) => l
                .sections()
                .iter()
                .map(|s| s.curve.depth())
                .max()
                .unwrap_or(0)
                .saturating_add(1),
            Surface::Revolution(r) => r.profile().depth().saturating_add(1),
            Surface::Extrusion(e) => e.section().depth().saturating_add(1),
            Surface::Sweep(s) => s.depth(),
            Surface::Helicoid(s) => s.depth(),
            Surface::Offset(s) => s.depth(),
            _ => 0,
        }
    }
}

mod composite;
mod curve;
mod curve_moments;
mod pcurve;
mod surface;

pub use composite::CompositeCurve;
pub use composite::CompositeError;
pub use composite::CompositePiece;
pub use curve::SpaceCurve;
pub use curve::SpaceCurveError;
pub use curve::SpaceCurveRef;
pub use curve_moments::CurveMoments;
pub use pcurve::Pcurve;
pub use pcurve::check_parameter_range;
pub(in crate::geometry) use pcurve::curve_chord_leaves;
pub(in crate::geometry) use pcurve::domain_contains;
