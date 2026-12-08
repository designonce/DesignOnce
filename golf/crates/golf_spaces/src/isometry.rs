/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::fmt;
use core::marker::PhantomData;
use core::ops::Mul;

use crate::PlacementError;
use crate::Rigid;
use crate::Space;
use crate::math::Const;
use crate::math::Dim;
use crate::math::Pose;
use crate::point::Point;
use crate::point::Vector;

type Raw<const N: usize> = crate::math::Isometry<N>;
type RawVector<const N: usize> = crate::math::Vector<N>;
type RawRotation<const N: usize> = crate::math::Rotation<N>;

/// An isometry from space `A` to space `B`. Equality compares the stored rotation and translation,
/// so in 3D the quaternions `q` and `-q`, which are the same rotation, compare unequal.
pub struct Isometry<A: Space<N>, B: Space<N>, const N: usize>(
    Rigid<Raw<N>>,
    PhantomData<fn(A) -> B>,
)
where
    Const<N>: Dim;

impl<A: Space<N>, B: Space<N>, const N: usize> Isometry<A, B, N>
where
    Const<N>: Dim,
{
    /// The isometry that moves nothing.
    pub fn identity() -> Self {
        Self(Rigid::IDENTITY, PhantomData)
    }

    /// `pose`, typed as a map from `A` to `B`.
    pub fn from_rigid(pose: Rigid<Raw<N>>) -> Self {
        Self(pose, PhantomData)
    }

    /// The checked isometry, without its spaces.
    pub fn rigid(&self) -> Rigid<Raw<N>> {
        self.0
    }

    /// `raw`, checked as [`Rigid::new`] checks it.
    ///
    /// # Errors
    ///
    /// [`PlacementError::Invalid`] where the translation is not finite or the rotation is not
    /// near unit length.
    pub fn from_raw(raw: Raw<N>) -> Result<Self, PlacementError> {
        Ok(Self(Rigid::new(raw)?, PhantomData))
    }

    /// The isometry that rotates by `rotation`, then moves by `translation`.
    ///
    /// # Errors
    ///
    /// As [`from_raw`](Self::from_raw).
    pub fn from_parts(
        translation: RawVector<N>,
        rotation: RawRotation<N>,
    ) -> Result<Self, PlacementError> {
        Self::from_raw(Raw::<N>::from_parts(translation, rotation))
    }

    /// The isometry, without its spaces.
    pub fn raw(&self) -> &Raw<N> {
        self.0.raw()
    }

    /// The rotation part.
    pub fn rotation(&self) -> RawRotation<N> {
        self.raw().turn()
    }

    /// The translation part, applied after the rotation, in space `B`.
    pub fn translation(&self) -> Vector<B, N> {
        Vector::from_raw(self.raw().shift())
    }

    /// The map from `C` to `B` that applies `inner` first, then this one.
    ///
    /// # Errors
    ///
    /// As [`Rigid::compose`].
    pub fn compose<C: Space<N>>(
        &self,
        inner: Isometry<C, A, N>,
    ) -> Result<Isometry<C, B, N>, PlacementError> {
        Ok(Isometry(self.0.compose(inner.0)?, PhantomData))
    }

    /// The map from `B` back to `A`.
    ///
    /// # Errors
    ///
    /// [`PlacementError::Overflow`] where the inverse is not finite.
    pub fn inverse(&self) -> Result<Isometry<B, A, N>, PlacementError> {
        Ok(Isometry(self.0.inverse()?, PhantomData))
    }

    /// The same map, seen as between two other spaces: the named way to change what the types say.
    pub fn retyped<C: Space<N>, D: Space<N>>(&self) -> Isometry<C, D, N> {
        Isometry(self.0, PhantomData)
    }
}

impl<A: Space<3>, B: Space<3>> Isometry<A, B, 3> {
    /// The translation by `(x, y, z)`, in millimetres.
    ///
    /// # Errors
    ///
    /// [`PlacementError::Invalid`] where a coordinate is not finite.
    pub fn translation_by(x: f64, y: f64, z: f64) -> Result<Self, PlacementError> {
        Self::from_raw(crate::math::Isometry3::translation(x, y, z))
    }
}

impl<A: Space<N>, B: Space<N>, const N: usize> Clone for Isometry<A, B, N>
where
    Const<N>: Dim,
{
    fn clone(&self) -> Self {
        *self
    }
}

impl<A: Space<N>, B: Space<N>, const N: usize> Copy for Isometry<A, B, N> where Const<N>: Dim {}

impl<A: Space<N>, B: Space<N>, const N: usize> PartialEq for Isometry<A, B, N>
where
    Const<N>: Dim,
{
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<A: Space<N>, B: Space<N>, const N: usize> fmt::Debug for Isometry<A, B, N>
where
    Const<N>: Dim,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Isometry").field(&self.0).finish()
    }
}

impl<A: Space<N>, B: Space<N>, const N: usize> Mul<Point<A, N>> for Isometry<A, B, N>
where
    Const<N>: Dim,
{
    type Output = Point<B, N>;

    fn mul(self, p: Point<A, N>) -> Point<B, N> {
        Point::from_raw(self.0.transform_point(p.raw()))
    }
}

impl<A: Space<N>, B: Space<N>, const N: usize> Mul<Vector<A, N>> for Isometry<A, B, N>
where
    Const<N>: Dim,
{
    type Output = Vector<B, N>;

    fn mul(self, v: Vector<A, N>) -> Vector<B, N> {
        Vector::from_raw(self.0.transform_vector(v.raw()))
    }
}
