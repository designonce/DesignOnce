/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::Pose;

/// Why a [`Rigid`] placement could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PlacementError {
    /// The translation is not finite, or the rotation is not within glam's `is_normalized`
    /// allowance of unit length.
    #[error("a rigid placement requires a finite translation and a unit rotation")]
    Invalid,
    /// The result's translation is too large to be finite.
    #[error("the rigid placement exceeds the finite coordinate range")]
    Overflow,
}

/// A rigid placement: an isometry `P` whose translation is finite and whose rotation is stored as
/// [`canonical_rigid`](crate::canonical_rigid) gives it, so that it stays within rounding of unit
/// length when composed.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(transparent)]
pub struct Rigid<P: Pose>(P);

impl<P: Pose> Rigid<P> {
    /// The placement that moves nothing.
    pub const IDENTITY: Self = Self(P::IDENTITY);

    /// `raw` with its rotation made canonical.
    ///
    /// # Errors
    ///
    /// [`PlacementError::Invalid`] where the translation is not finite or the rotation is not
    /// near unit length.
    pub fn new(raw: P) -> Result<Self, PlacementError> {
        raw.canonical_rigid()
            .map(Self)
            .ok_or(PlacementError::Invalid)
    }

    /// The isometry this holds.
    pub fn raw(&self) -> &P {
        &self.0
    }

    /// The placement that applies `inner` first, then this one.
    ///
    /// # Errors
    ///
    /// [`PlacementError::Overflow`] where the translation is not finite, and
    /// [`PlacementError::Invalid`] where the composed rotation is not near unit length.
    pub fn compose(self, inner: Self) -> Result<Self, PlacementError> {
        let product = self.0 * inner.0;
        if !crate::Coords::is_finite(product.shift()) {
            return Err(PlacementError::Overflow);
        }
        product
            .canonical_product()
            .map(Self)
            .ok_or(PlacementError::Invalid)
    }

    /// This placement moved by `offset`, a displacement in the frame it places into.
    ///
    /// # Errors
    ///
    /// [`PlacementError::Overflow`] where the new translation is not finite.
    pub fn translated(self, offset: P::Vector) -> Result<Self, PlacementError> {
        let translation = self.translation() + offset;
        if !crate::Coords::is_finite(translation) {
            return Err(PlacementError::Overflow);
        }
        Ok(Self(P::from_parts(translation, self.rotation())))
    }

    /// The placement that moves back.
    ///
    /// # Errors
    ///
    /// [`PlacementError::Overflow`] where the inverse is not finite.
    pub fn inverse(self) -> Result<Self, PlacementError> {
        Self::new(self.0.inverse()).map_err(|_| PlacementError::Overflow)
    }

    /// The rotation part.
    pub fn rotation(self) -> P::Rotation {
        self.0.turn()
    }

    /// The translation part, applied after the rotation.
    pub fn translation(self) -> P::Vector {
        self.0.shift()
    }

    /// The point that [`transform_point`](Self::transform_point) moves to `point`.
    #[inline]
    pub fn inverse_transform_point(self, point: P::Vector) -> P::Vector {
        self.0.inverse_transform_point(point)
    }

    /// The vector that [`transform_vector`](Self::transform_vector) moves to `vector`.
    #[inline]
    pub fn inverse_transform_vector(self, vector: P::Vector) -> P::Vector {
        self.0.inverse_transform_vector(vector)
    }

    /// `point` rotated, then translated.
    #[inline]
    pub fn transform_point(self, point: P::Vector) -> P::Vector {
        self.0.transform_point(point)
    }

    /// `vector` rotated; a translation does not move a vector.
    #[inline]
    pub fn transform_vector(self, vector: P::Vector) -> P::Vector {
        self.0.transform_vector(vector)
    }
}

impl<P: Pose> core::ops::Mul<P::Vector> for Rigid<P> {
    type Output = P::Vector;

    #[inline]
    fn mul(self, point: P::Vector) -> Self::Output {
        self.transform_point(point)
    }
}

impl<P: Pose> core::ops::Mul<P::Vector> for &Rigid<P> {
    type Output = P::Vector;

    #[inline]
    fn mul(self, point: P::Vector) -> Self::Output {
        self.transform_point(point)
    }
}

impl TryFrom<crate::Isometry3> for Rigid<crate::Isometry3> {
    type Error = PlacementError;

    fn try_from(pose: crate::Isometry3) -> Result<Self, Self::Error> {
        Self::new(pose)
    }
}

#[cfg(test)]
#[test]
fn a_finite_product_with_an_invalid_rotation_reports_invalid() {
    use crate::Isometry3;
    use crate::Rotation3;
    // Supply a noncanonical operand inside the module to exercise the product check.
    let w = 1. + 2. * crate::rounding::ROUNDING;
    let operand = Rigid(Isometry3::from_rotation(Rotation3::from_array([
        0., 0., 0., w,
    ])));
    assert_eq!(
        operand.compose(Rigid::IDENTITY),
        Err(PlacementError::Invalid)
    );
}
