/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::fmt;
use core::marker::PhantomData;
use core::ops::Add;
use core::ops::AddAssign;
use core::ops::Div;
use core::ops::Mul;
use core::ops::Neg;
use core::ops::Sub;
use core::ops::SubAssign;

use crate::Space;
use crate::math::Const;
use crate::math::Coords;
use crate::math::Dim;

type Raw<const N: usize> = crate::math::Vector<N>;

/// A position in space `S`.
#[repr(transparent)]
pub struct Point<S: Space<N>, const N: usize>(Raw<N>, PhantomData<fn() -> S>)
where
    Const<N>: Dim;

/// A displacement in space `S`.
#[repr(transparent)]
pub struct Vector<S: Space<N>, const N: usize>(Raw<N>, PhantomData<fn() -> S>)
where
    Const<N>: Dim;

macro_rules! common {
    ($t:ident) => {
        impl<S: Space<N>, const N: usize> $t<S, N>
        where
            Const<N>: Dim,
        {
            /// From raw coordinates: the named way into the typed spaces.
            pub fn from_raw(coords: Raw<N>) -> Self {
                Self(coords, PhantomData)
            }

            /// The raw coordinates: the named way out of the typed spaces.
            pub fn raw(&self) -> Raw<N> {
                self.0
            }
        }

        impl<S: Space<2>> $t<S, 2> {
            /// The coordinates `(x, y)`.
            pub fn new(x: f64, y: f64) -> Self {
                Self::from_raw(crate::math::Vector2::new(x, y))
            }
        }

        impl<S: Space<3>> $t<S, 3> {
            /// The coordinates `(x, y, z)`.
            pub fn new(x: f64, y: f64, z: f64) -> Self {
                Self::from_raw(crate::math::Vector3::new(x, y, z))
            }
        }

        impl<S: Space<N>, const N: usize> Clone for $t<S, N>
        where
            Const<N>: Dim,
        {
            fn clone(&self) -> Self {
                *self
            }
        }

        impl<S: Space<N>, const N: usize> Copy for $t<S, N> where Const<N>: Dim {}

        impl<S: Space<N>, const N: usize> PartialEq for $t<S, N>
        where
            Const<N>: Dim,
        {
            fn eq(&self, other: &Self) -> bool {
                self.0 == other.0
            }
        }

        impl<S: Space<N>, const N: usize> fmt::Debug for $t<S, N>
        where
            Const<N>: Dim,
        {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let space = core::any::type_name::<S>();
                let space = space.rsplit("::").next().unwrap_or(space);
                write!(f, "{}<{}>{:?}", stringify!($t), space, self.0.to_array())
            }
        }
    };
}

common!(Point);
common!(Vector);

impl<S: Space<N>, const N: usize> Point<S, N>
where
    Const<N>: Dim,
{
    /// The origin of space `S`.
    pub fn origin() -> Self {
        Self::from_raw(Raw::<N>::ZERO)
    }

    /// The distance to `other`.
    pub fn distance(&self, other: &Self) -> f64 {
        (self.0 - other.0).length()
    }
}

impl<S: Space<N>, const N: usize> Vector<S, N>
where
    Const<N>: Dim,
{
    /// The zero vector.
    pub fn zeros() -> Self {
        Self::from_raw(Raw::<N>::ZERO)
    }

    /// The dot product.
    pub fn dot(&self, other: &Self) -> f64 {
        self.0.dot(other.0)
    }
}

impl<S: Space<3>> Vector<S, 3> {
    /// The cross product.
    pub fn cross(&self, other: &Self) -> Self {
        Self::from_raw(self.0.cross(other.0))
    }
}

impl<S: Space<N>, const N: usize> Sub for Point<S, N>
where
    Const<N>: Dim,
{
    type Output = Vector<S, N>;

    fn sub(self, other: Self) -> Vector<S, N> {
        Vector::from_raw(self.0 - other.0)
    }
}

impl<S: Space<N>, const N: usize> Add<Vector<S, N>> for Point<S, N>
where
    Const<N>: Dim,
{
    type Output = Self;

    fn add(self, v: Vector<S, N>) -> Self {
        Self::from_raw(self.0 + v.0)
    }
}

impl<S: Space<N>, const N: usize> Sub<Vector<S, N>> for Point<S, N>
where
    Const<N>: Dim,
{
    type Output = Self;

    fn sub(self, v: Vector<S, N>) -> Self {
        Self::from_raw(self.0 - v.0)
    }
}

impl<S: Space<N>, const N: usize> AddAssign<Vector<S, N>> for Point<S, N>
where
    Const<N>: Dim,
{
    fn add_assign(&mut self, v: Vector<S, N>) {
        self.0 += v.0;
    }
}

impl<S: Space<N>, const N: usize> SubAssign<Vector<S, N>> for Point<S, N>
where
    Const<N>: Dim,
{
    fn sub_assign(&mut self, v: Vector<S, N>) {
        self.0 -= v.0;
    }
}

impl<S: Space<N>, const N: usize> Add for Vector<S, N>
where
    Const<N>: Dim,
{
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::from_raw(self.0 + other.0)
    }
}

impl<S: Space<N>, const N: usize> Sub for Vector<S, N>
where
    Const<N>: Dim,
{
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self::from_raw(self.0 - other.0)
    }
}

impl<S: Space<N>, const N: usize> Neg for Vector<S, N>
where
    Const<N>: Dim,
{
    type Output = Self;

    fn neg(self) -> Self {
        Self::from_raw(-self.0)
    }
}

impl<S: Space<N>, const N: usize> Mul<f64> for Vector<S, N>
where
    Const<N>: Dim,
{
    type Output = Self;

    fn mul(self, k: f64) -> Self {
        Self::from_raw(self.0 * k)
    }
}

impl<S: Space<N>, const N: usize> Div<f64> for Vector<S, N>
where
    Const<N>: Dim,
{
    type Output = Self;

    fn div(self, k: f64) -> Self {
        Self::from_raw(self.0 / k)
    }
}
