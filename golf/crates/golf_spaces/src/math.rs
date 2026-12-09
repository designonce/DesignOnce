/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The kernel's points, vectors, rotations and isometries: glam's `DVec2` and `DVec3`, and glamx's
//! rotations and poses, the types Bevy and rapier use. A point is a vector from the origin.
//!
//! Code generic over the dimension is generic over the vector type, `V: Coords`, and reaches the
//! rotation and isometry of that dimension through it, as `V::Rotation` and `V::Isometry`. Code of
//! one dimension can also name its types by number, as `Isometry<3>`.

use core::fmt::Debug;
use core::ops::Add;
use core::ops::AddAssign;
use core::ops::Div;
use core::ops::DivAssign;
use core::ops::Index;
use core::ops::IndexMut;
use core::ops::Mul;
use core::ops::MulAssign;
use core::ops::Neg;
use core::ops::Sub;
use core::ops::SubAssign;

pub use glam::DMat2 as Matrix2;
pub use glam::DMat3 as Matrix3;
pub use glam::DVec2 as Vector2;
pub use glam::DVec3 as Vector3;
pub use glamx::DPose2 as Isometry2;
pub use glamx::DPose3 as Isometry3;
pub use glamx::DRot2 as Rotation2;
pub use glamx::DRot3 as Rotation3;

use crate::real;

/// Whether `placement` is finite and its rotation has unit length to rounding.
pub fn is_rigid(placement: Isometry3) -> bool {
    placement.translation.is_finite()
        && placement.rotation.is_finite()
        && (placement.rotation.length() - 1.).abs() <= crate::rounding::ROUNDING
}

/// `placement` with its rotation as [`canonical_rotation`] gives it, where the placement is finite
/// and glam's `is_normalized` allowance accepts its rotation; `None` otherwise. A placement stored
/// this way stays within rounding of unit length when it is composed again.
pub fn canonical_rigid(mut placement: Isometry3) -> Option<Isometry3> {
    if !(placement.translation.is_finite()
        && placement.rotation.is_finite()
        && placement.rotation.is_normalized())
    {
        return None;
    }
    placement.rotation = Rotation3::from_array(canonical_rotation(placement.rotation.to_array()));
    Some(placement)
}

/// Returns the original placement when [`canonical_rigid`] refuses it.
pub fn canonical_if_rigid(placement: Isometry3) -> Isometry3 {
    canonical_rigid(placement).unwrap_or(placement)
}

fn canonical_product3(placement: Isometry3) -> Option<Isometry3> {
    is_rigid(placement).then(|| canonical_if_rigid(placement))
}

/// Whether rotation components are within [`rounding::floor`](crate::rounding::floor) of unit
/// length, the error of a rotation the kernel made by normalising or composing rotations.
pub fn is_unit_rotation<const N: usize>(components: [f64; N]) -> bool {
    (unit_length(components) - 1.).abs() <= crate::rounding::floor(1.)
}

fn unit_length<const N: usize>(components: [f64; N]) -> f64 {
    components.iter().map(|v| v * v).sum::<f64>().sqrt()
}

/// `components` as they are where [`is_unit_rotation`] accepts them, so that they keep their last
/// bits; otherwise scaled to unit length.
pub fn canonical_rotation<const N: usize>(components: [f64; N]) -> [f64; N] {
    match is_unit_rotation(components) {
        true => components,
        false => {
            let length = unit_length(components);
            components.map(|v| v / length)
        }
    }
}

/// `placement` with its rotation as [`canonical_rotation2`] gives it, where the translation is
/// finite and glam's `is_normalized` allowance accepts the rotation; `None` otherwise. The 2D form
/// of [`canonical_rigid`].
pub(crate) fn canonical_rigid2(mut placement: Isometry2) -> Option<Isometry2> {
    placement.rotation = canonical_rotation2(placement.rotation)?;
    placement.translation.is_finite().then_some(placement)
}

/// `rotation` with its cosine and sine as [`canonical_rotation`] gives them, where glam's
/// `is_normalized` allowance accepts it; `None` otherwise.
pub(crate) fn canonical_rotation2(rotation: Rotation2) -> Option<Rotation2> {
    rotation.is_normalized().then(|| {
        let [cos, sin] = canonical_rotation([rotation.cos(), rotation.sin()]);
        Rotation2::from_cos_sin_unchecked(cos, sin)
    })
}

/// The unsigned rotation angle between two normalized rotations, in radians.
pub fn rotation_distance(a: Rotation3, b: Rotation3) -> f64 {
    let q = (a.inverse() * b).to_array();
    /// A quaternion stores half the rotation angle.
    const HALF_ANGLE: f64 = 2.;
    HALF_ANGLE * real::atan2(Vector3::new(q[0], q[1], q[2]).length(), q[3].abs())
}

/// A position in 2D: the vector to it from the origin.
pub type Point2 = Vector2;
/// A position in 3D: the vector to it from the origin.
pub type Point3 = Vector3;

/// The dimension `D`, for naming its types by number through [`Dim`].
pub struct Const<const D: usize>;

/// The vector type of a dimension.
pub trait Dim {
    /// The vector type: [`Vector1`], [`Vector2`] or [`Vector3`].
    type Vector: Coords;
}

impl Dim for Const<2> {
    type Vector = Vector2;
}

impl Dim for Const<3> {
    type Vector = Vector3;
}

/// A displacement in `D` dimensions.
pub type Vector<const D: usize> = <Const<D> as Dim>::Vector;
/// A position in `D` dimensions: the vector to it from the origin.
pub type Point<const D: usize> = Vector<D>;
/// A rotation in `D` dimensions.
pub type Rotation<const D: usize> = <Vector<D> as Coords>::Rotation;
/// A rotation then a translation.
pub type Isometry<const D: usize> = <Vector<D> as Coords>::Isometry;

/// What code generic over the dimension does with a vector. Each method is glam's of the same
/// name.
pub trait Coords:
    Copy
    + Debug
    + Default
    + PartialEq
    + Send
    + Sync
    + 'static
    + Add<Output = Self>
    + Sub<Output = Self>
    + Neg<Output = Self>
    + Mul<f64, Output = Self>
    + Mul<Self, Output = Self>
    + Div<f64, Output = Self>
    + AddAssign
    + SubAssign
    + MulAssign<f64>
    + DivAssign<f64>
    + Index<usize, Output = f64>
    + IndexMut<usize>
{
    /// The number of coordinates.
    const DIM: usize;
    /// The zero vector.
    const ZERO: Self;

    /// The coordinates as an array, `[f64; DIM]`.
    type Array: Copy
        + Debug
        + PartialEq
        + Send
        + Sync
        + 'static
        + Index<usize, Output = f64>
        + IndexMut<usize>
        + AsRef<[f64]>
        + AsMut<[f64]>
        + IntoIterator<Item = f64>;
    /// The rotation of this dimension.
    type Rotation: Rotate<Vector = Self>;
    /// The isometry of this dimension: a rotation then a translation.
    type Isometry: Pose<Vector = Self, Rotation = Self::Rotation>;

    /// The vector with every coordinate `value`.
    fn splat(value: f64) -> Self;
    /// The vector with these coordinates.
    fn from_array(coords: Self::Array) -> Self;
    /// The coordinates.
    fn to_array(&self) -> Self::Array;
    /// The vector whose coordinates are `f` of each index.
    fn from_fn(f: impl FnMut(usize) -> f64) -> Self;
    /// The dot product.
    fn dot(self, other: Self) -> f64;
    /// The length.
    fn length(self) -> f64;
    /// The square of the length.
    fn length_squared(self) -> f64;
    /// The distance between the two, as points.
    fn distance(self, other: Self) -> f64;
    /// The square of the distance between the two, as points.
    fn distance_squared(self, other: Self) -> f64;
    /// The vector scaled to length one. The result is not finite where the length is zero or not
    /// finite.
    fn normalize(self) -> Self;
    /// The vector scaled to length one; `None` where the length is zero, too small to divide by, or
    /// not finite.
    fn try_normalize(self) -> Option<Self>;
    /// The smaller of each pair of coordinates.
    fn min(self, other: Self) -> Self;
    /// The larger of each pair of coordinates.
    fn max(self, other: Self) -> Self;
    /// The absolute value of each coordinate.
    fn abs(self) -> Self;
    /// The smallest coordinate.
    fn min_element(self) -> f64;
    /// The largest coordinate.
    fn max_element(self) -> f64;
    /// The point a share `t` of the way from this to `other`: this at 0, `other` at 1.
    fn lerp(self, other: Self, t: f64) -> Self;
    /// The point halfway between the two.
    fn midpoint(self, other: Self) -> Self;
    /// Whether every coordinate is finite.
    fn is_finite(self) -> bool;
    /// Whether any coordinate is NaN.
    fn is_nan(self) -> bool;
    /// The index of the largest coordinate.
    fn max_position(self) -> usize;
    /// The index of the smallest coordinate.
    fn min_position(self) -> usize;
    /// The sum of the coordinates.
    fn element_sum(self) -> f64;
    /// The vector with `f` applied to each coordinate.
    fn map(self, f: impl FnMut(f64) -> f64) -> Self;

    /// The angle between the two, from 0 to π: 0 where either has no length.
    fn angle(self, other: Self) -> f64 {
        let (a, b) = (self.length(), other.length());
        match a == 0. || b == 0. {
            true => 0.,
            false => {
                // Kahan's form, which keeps its precision near 0 and π.
                let (a, b) = (self / a, other / b);
                2. * real::atan2((a - b).length(), (a + b).length())
            }
        }
    }

    /// The vector scaled to length one, where its length is finite and over `min_length`.
    fn try_normalize_over(self, min_length: f64) -> Option<Self> {
        let length = self.length();
        (length > min_length && length.is_finite()).then(|| self / length)
    }
}

macro_rules! coords {
    ($t:ty, $d:literal, $r:ty, $i:ty) => {
        impl Coords for $t {
            const DIM: usize = $d;
            const ZERO: Self = <$t>::ZERO;

            type Array = [f64; $d];
            type Rotation = $r;
            type Isometry = $i;

            fn splat(value: f64) -> Self {
                <$t>::splat(value)
            }
            fn from_array(coords: [f64; $d]) -> Self {
                <$t>::from_array(coords)
            }
            fn to_array(&self) -> [f64; $d] {
                <$t>::to_array(self)
            }
            fn from_fn(f: impl FnMut(usize) -> f64) -> Self {
                <$t>::from_array(core::array::from_fn(f))
            }
            fn dot(self, other: Self) -> f64 {
                <$t>::dot(self, other)
            }
            fn length(self) -> f64 {
                <$t>::length(self)
            }
            fn length_squared(self) -> f64 {
                <$t>::length_squared(self)
            }
            fn distance(self, other: Self) -> f64 {
                <$t>::distance(self, other)
            }
            fn distance_squared(self, other: Self) -> f64 {
                <$t>::distance_squared(self, other)
            }
            fn normalize(self) -> Self {
                <$t>::normalize(self)
            }
            fn try_normalize(self) -> Option<Self> {
                <$t>::try_normalize(self)
            }
            fn min(self, other: Self) -> Self {
                <$t>::min(self, other)
            }
            fn max(self, other: Self) -> Self {
                <$t>::max(self, other)
            }
            fn abs(self) -> Self {
                <$t>::abs(self)
            }
            fn min_element(self) -> f64 {
                <$t>::min_element(self)
            }
            fn max_element(self) -> f64 {
                <$t>::max_element(self)
            }
            fn lerp(self, other: Self, t: f64) -> Self {
                <$t>::lerp(self, other, t)
            }
            fn midpoint(self, other: Self) -> Self {
                <$t>::midpoint(self, other)
            }
            fn is_finite(self) -> bool {
                <$t>::is_finite(self)
            }
            fn is_nan(self) -> bool {
                <$t>::is_nan(self)
            }
            fn max_position(self) -> usize {
                <$t>::max_position(self)
            }
            fn min_position(self) -> usize {
                <$t>::min_position(self)
            }
            fn element_sum(self) -> f64 {
                <$t>::element_sum(self)
            }
            fn map(self, f: impl FnMut(f64) -> f64) -> Self {
                <$t>::map(self, f)
            }
        }
    };
}

coords!(Vector2, 2, Rotation2, Isometry2);
coords!(Vector3, 3, Rotation3, Isometry3);

/// What code generic over the dimension does with a rotation.
pub trait Rotate: Copy + Debug + PartialEq + Send + Sync + 'static + Mul<Output = Self> {
    /// The vector type it rotates.
    type Vector: Coords;

    /// The rotation that turns nothing.
    const IDENTITY: Self;

    /// The rotation whose matrix has `columns`, which form a right-handed orthonormal frame and
    /// are as many as the dimension.
    fn from_columns(columns: &[Self::Vector]) -> Self;
    /// The rotation that turns back.
    fn inverse(self) -> Self;
    /// `v` rotated.
    fn transform_vector(&self, v: Self::Vector) -> Self::Vector;
}

impl Rotate for Rotation2 {
    type Vector = Vector2;

    const IDENTITY: Self = Rotation2::IDENTITY;

    fn from_columns(columns: &[Vector2]) -> Self {
        let matrix = Matrix2::from_cols(columns[0], columns[1]);
        debug_assert!(matrix.determinant() > 0., "a left-handed frame {columns:?}");
        Rotation2::from_matrix_unchecked(matrix)
    }
    fn inverse(self) -> Self {
        Rotation2::inverse(self)
    }
    fn transform_vector(&self, v: Vector2) -> Vector2 {
        Rotation2::transform_vector(self, v)
    }
}

impl Rotate for Rotation3 {
    type Vector = Vector3;

    const IDENTITY: Self = Rotation3::IDENTITY;

    fn from_columns(columns: &[Vector3]) -> Self {
        let matrix = Matrix3::from_cols(columns[0], columns[1], columns[2]);
        debug_assert!(matrix.determinant() > 0., "a left-handed frame {columns:?}");
        Rotation3::from_mat3(&matrix)
    }
    fn inverse(self) -> Self {
        Rotation3::inverse(self)
    }
    fn transform_vector(&self, v: Vector3) -> Vector3 {
        self.mul_vec3(v)
    }
}

/// What code generic over the dimension does with an isometry.
pub trait Pose:
    Copy
    + Debug
    + PartialEq
    + Send
    + Sync
    + 'static
    + Mul<Output = Self>
    + Mul<Self::Vector, Output = Self::Vector>
{
    /// The vector type it moves.
    type Vector: Coords;
    /// The rotation part's type.
    type Rotation: Rotate<Vector = Self::Vector>;

    /// The isometry that moves nothing.
    const IDENTITY: Self;

    /// This isometry with its rotation scaled to unit length, as [`canonical_rigid`] does in 3D;
    /// `None` where it is not finite or its rotation is not near unit length.
    fn canonical_rigid(self) -> Option<Self>;

    /// Checks a product of canonical placements before normalizing its rotation.
    fn canonical_product(self) -> Option<Self> {
        self.canonical_rigid()
    }

    /// The isometry that rotates by `rotation`, then moves by `translation`.
    fn from_parts(translation: Self::Vector, rotation: Self::Rotation) -> Self;
    /// The isometry that moves by `translation` and does not rotate.
    fn from_translation(translation: Self::Vector) -> Self;
    /// The translation part, applied after the rotation.
    fn shift(&self) -> Self::Vector;
    /// The rotation part.
    fn turn(&self) -> Self::Rotation;
    /// The isometry that moves back.
    fn inverse(&self) -> Self;
    /// The point `p` rotated, then translated.
    fn transform_point(&self, p: Self::Vector) -> Self::Vector;
    /// The vector `v` rotated; a translation does not move a vector.
    fn transform_vector(&self, v: Self::Vector) -> Self::Vector;
    /// The point that [`transform_point`](Self::transform_point) moves to `p`.
    fn inverse_transform_point(&self, p: Self::Vector) -> Self::Vector;
    /// The vector that [`transform_vector`](Self::transform_vector) moves to `v`.
    fn inverse_transform_vector(&self, v: Self::Vector) -> Self::Vector;
}

macro_rules! pose {
    ($t:ty, $v:ty, $r:ty, $canonical:path, $product:path) => {
        impl Pose for $t {
            type Vector = $v;
            type Rotation = $r;

            const IDENTITY: Self = <$t>::IDENTITY;

            #[inline]
            fn canonical_rigid(self) -> Option<Self> {
                $canonical(self)
            }
            #[inline]
            fn canonical_product(self) -> Option<Self> {
                $product(self)
            }
            #[inline]
            fn from_parts(translation: $v, rotation: $r) -> Self {
                <$t>::from_parts(translation, rotation)
            }
            #[inline]
            fn from_translation(translation: $v) -> Self {
                <$t>::from_translation(translation)
            }
            #[inline]
            fn shift(&self) -> $v {
                self.translation
            }
            #[inline]
            fn turn(&self) -> $r {
                self.rotation
            }
            #[inline]
            fn inverse(&self) -> Self {
                <$t>::inverse(self)
            }
            #[inline]
            fn transform_point(&self, p: $v) -> $v {
                <$t>::transform_point(self, p)
            }
            #[inline]
            fn transform_vector(&self, v: $v) -> $v {
                <$t>::transform_vector(self, v)
            }
            #[inline]
            fn inverse_transform_point(&self, p: $v) -> $v {
                <$t>::inverse_transform_point(self, p)
            }
            #[inline]
            fn inverse_transform_vector(&self, v: $v) -> $v {
                <$t>::inverse_transform_vector(self, v)
            }
        }
    };
}

pose!(
    Isometry2,
    Vector2,
    Rotation2,
    canonical_rigid2,
    canonical_rigid2
);
pose!(
    Isometry3,
    Vector3,
    Rotation3,
    canonical_rigid,
    canonical_product3
);

/// A coordinate in one dimension, as a curve parameter mapped to another is.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
#[repr(transparent)]
pub struct Vector1(pub f64);

impl Vector1 {
    /// The coordinate 0.
    pub const ZERO: Self = Self(0.);
    /// The coordinate 1: the unit vector.
    pub const X: Self = Self(1.);

    /// The coordinate `x`.
    pub fn new(x: f64) -> Self {
        Self(x)
    }
}

macro_rules! vector1_op {
    ($trait:ident, $method:ident, $assign:ident, $assign_method:ident, $op:tt) => {
        impl $trait for Vector1 {
            type Output = Self;
            fn $method(self, other: Self) -> Self {
                Self(self.0 $op other.0)
            }
        }
        impl $assign for Vector1 {
            fn $assign_method(&mut self, other: Self) {
                self.0 = self.0 $op other.0;
            }
        }
    };
}

vector1_op!(Add, add, AddAssign, add_assign, +);
vector1_op!(Sub, sub, SubAssign, sub_assign, -);
vector1_op!(Mul, mul, MulAssign, mul_assign, *);

impl Mul<f64> for Vector1 {
    type Output = Self;
    fn mul(self, k: f64) -> Self {
        Self(self.0 * k)
    }
}

impl Div<f64> for Vector1 {
    type Output = Self;
    fn div(self, k: f64) -> Self {
        Self(self.0 / k)
    }
}

impl MulAssign<f64> for Vector1 {
    fn mul_assign(&mut self, k: f64) {
        self.0 *= k;
    }
}

impl DivAssign<f64> for Vector1 {
    fn div_assign(&mut self, k: f64) {
        self.0 /= k;
    }
}

impl Neg for Vector1 {
    type Output = Self;
    fn neg(self) -> Self {
        Self(-self.0)
    }
}

/// # Panics
///
/// When the index is not 0.
impl Index<usize> for Vector1 {
    type Output = f64;
    fn index(&self, i: usize) -> &f64 {
        match i {
            0 => &self.0,
            _ => panic!("index {i} out of range for a 1D vector"),
        }
    }
}

/// # Panics
///
/// When the index is not 0.
impl IndexMut<usize> for Vector1 {
    fn index_mut(&mut self, i: usize) -> &mut f64 {
        match i {
            0 => &mut self.0,
            _ => panic!("index {i} out of range for a 1D vector"),
        }
    }
}

/// The only rotation in one dimension: none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rotation1;

impl Mul for Rotation1 {
    type Output = Self;
    fn mul(self, _: Self) -> Self {
        Self
    }
}

impl Rotate for Rotation1 {
    type Vector = Vector1;

    const IDENTITY: Self = Rotation1;

    fn from_columns(_: &[Vector1]) -> Self {
        Self
    }
    fn inverse(self) -> Self {
        Self
    }
    fn transform_vector(&self, v: Vector1) -> Vector1 {
        v
    }
}

/// An isometry in one dimension: a translation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Isometry1 {
    /// How far it moves a point.
    pub translation: Vector1,
}

impl Mul for Isometry1 {
    type Output = Self;
    fn mul(self, other: Self) -> Self {
        Self::from_translation(self.transform_point(other.translation))
    }
}

impl Mul<Vector1> for Isometry1 {
    type Output = Vector1;
    fn mul(self, p: Vector1) -> Vector1 {
        self.transform_point(p)
    }
}

impl Pose for Isometry1 {
    type Vector = Vector1;
    type Rotation = Rotation1;

    const IDENTITY: Self = Self {
        translation: Vector1::ZERO,
    };

    fn canonical_rigid(self) -> Option<Self> {
        self.translation.is_finite().then_some(self)
    }

    fn from_parts(translation: Vector1, _: Rotation1) -> Self {
        Self { translation }
    }
    fn from_translation(translation: Vector1) -> Self {
        Self { translation }
    }
    fn shift(&self) -> Vector1 {
        self.translation
    }
    fn turn(&self) -> Rotation1 {
        Rotation1
    }
    fn inverse(&self) -> Self {
        Self {
            translation: -self.translation,
        }
    }
    fn transform_point(&self, p: Vector1) -> Vector1 {
        p + self.translation
    }
    fn transform_vector(&self, v: Vector1) -> Vector1 {
        v
    }
    fn inverse_transform_point(&self, p: Vector1) -> Vector1 {
        p - self.translation
    }
    fn inverse_transform_vector(&self, v: Vector1) -> Vector1 {
        v
    }
}

impl Coords for Vector1 {
    const DIM: usize = 1;
    const ZERO: Self = Self(0.);

    type Array = [f64; 1];
    type Rotation = Rotation1;
    type Isometry = Isometry1;

    fn splat(value: f64) -> Self {
        Self(value)
    }
    fn from_array(coords: [f64; 1]) -> Self {
        Self(coords[0])
    }
    fn to_array(&self) -> [f64; 1] {
        [self.0]
    }
    fn from_fn(mut f: impl FnMut(usize) -> f64) -> Self {
        Self(f(0))
    }
    fn dot(self, other: Self) -> f64 {
        self.0 * other.0
    }
    fn length(self) -> f64 {
        self.0.abs()
    }
    fn length_squared(self) -> f64 {
        self.0 * self.0
    }
    fn distance(self, other: Self) -> f64 {
        (self.0 - other.0).abs()
    }
    fn distance_squared(self, other: Self) -> f64 {
        (self.0 - other.0) * (self.0 - other.0)
    }
    fn normalize(self) -> Self {
        Self(self.0 / self.0.abs())
    }
    fn try_normalize(self) -> Option<Self> {
        let recip = self.0.abs().recip();
        (recip.is_finite() && recip > 0.).then(|| self * recip)
    }
    fn min(self, other: Self) -> Self {
        Self(self.0.min(other.0))
    }
    fn max(self, other: Self) -> Self {
        Self(self.0.max(other.0))
    }
    fn abs(self) -> Self {
        Self(self.0.abs())
    }
    fn min_element(self) -> f64 {
        self.0
    }
    fn max_element(self) -> f64 {
        self.0
    }
    fn lerp(self, other: Self, t: f64) -> Self {
        Self(self.0 * (1. - t) + other.0 * t)
    }
    fn midpoint(self, other: Self) -> Self {
        Self((self.0 + other.0) * 0.5)
    }
    fn is_finite(self) -> bool {
        self.0.is_finite()
    }
    fn is_nan(self) -> bool {
        self.0.is_nan()
    }
    fn max_position(self) -> usize {
        0
    }
    fn min_position(self) -> usize {
        0
    }
    fn element_sum(self) -> f64 {
        self.0
    }
    fn map(self, mut f: impl FnMut(f64) -> f64) -> Self {
        Self(f(self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far an angle may be from its closed form by rounding, as a share of the angle.
    const ANGLE_ROUNDING: f64 = 4. * f64::EPSILON;

    #[test]
    fn a_small_angle_keeps_its_precision() {
        const SMALL: f64 = 1e-8;
        let turned = Vector3::new(real::cos(SMALL), real::sin(SMALL), 0.);
        let angle = Vector3::X.angle(turned);
        assert!((angle - SMALL).abs() <= ANGLE_ROUNDING * SMALL, "{angle}");
    }

    #[test]
    fn angles_run_from_zero_to_pi() {
        assert_eq!(Vector2::X.angle(Vector2::X * 3.), 0.);
        assert_eq!(Vector2::X.angle(-Vector2::X), core::f64::consts::PI);
        let quarter = Vector2::X.angle(Vector2::new(1., 1.));
        let error = (quarter - core::f64::consts::FRAC_PI_4).abs();
        assert!(
            error <= ANGLE_ROUNDING * core::f64::consts::FRAC_PI_4,
            "{quarter}"
        );
        assert_eq!(Vector1(2.).angle(Vector1(-1.)), core::f64::consts::PI);
        assert_eq!(Vector3::ZERO.angle(Vector3::X), 0.);
    }

    #[test]
    fn one_dimensional_isometries_compose_and_invert() {
        let a = Isometry1::from_translation(Vector1(2.));
        let b = Isometry1::from_translation(Vector1(-5.));
        assert_eq!((a * b).transform_point(Vector1(1.)), Vector1(-2.));
        assert_eq!(a.inverse().transform_point(Vector1(2.)), Vector1(0.));
        assert_eq!(a.transform_vector(Vector1(3.)), Vector1(3.));
    }

    #[test]
    fn a_one_dimensional_vector_lerps_and_normalizes_as_glam_does() {
        assert_eq!(Vector1(-0.1).lerp(Vector1(0.3), 1.), Vector1(0.3));
        assert_eq!(Vector1(f64::MIN_POSITIVE / 4.).try_normalize(), None);
        assert_eq!(Vector1(-3.).try_normalize(), Some(Vector1(-1.)));
    }

    #[test]
    fn a_vector_of_infinite_length_has_no_direction() {
        assert_eq!(Vector3::new(1e200, 1e200, 0.).try_normalize_over(0.), None);
        assert_eq!(Vector2::new(f64::INFINITY, 0.).try_normalize_over(0.), None);
        assert_eq!(Vector1(f64::NEG_INFINITY).try_normalize_over(0.), None);
    }

    #[test]
    fn a_vector_over_the_least_length_is_scaled_to_length_one() {
        assert_eq!(
            Vector2::new(0., 3.).try_normalize_over(1.),
            Some(Vector2::Y)
        );
        assert_eq!(Vector2::new(0., 1.).try_normalize_over(1.), None);
    }
}
