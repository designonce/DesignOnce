/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The `f64` functions that the system math library and the `libm` crate round differently, from
//! the `libm` crate on every target, so a native build and a wasm32 build compute the same bits.
//! The kernel calls these in place of the methods of `f64`. Rotations come from the `cos` and
//! `sin` here, never from glam's or glamx's own constructors.

use crate::Rotation2;
use crate::Rotation3;
use crate::Vector3;

/// The sine of `x` radians.
pub fn sin(x: f64) -> f64 {
    libm::sin(x)
}

/// The cosine of `x` radians.
pub fn cos(x: f64) -> f64 {
    libm::cos(x)
}

/// `(sin(x), cos(x))`.
pub fn sin_cos(x: f64) -> (f64, f64) {
    libm::sincos(x)
}

/// The tangent of `x` radians.
pub fn tan(x: f64) -> f64 {
    libm::tan(x)
}

/// The angle in radians, from -π/2 to π/2, whose sine is `x`; NaN outside `[-1, 1]`.
pub fn asin(x: f64) -> f64 {
    libm::asin(x)
}

/// The angle in radians, from 0 to π, whose cosine is `x`; NaN outside `[-1, 1]`.
pub fn acos(x: f64) -> f64 {
    libm::acos(x)
}

/// The angle in radians, from -π/2 to π/2, whose tangent is `x`.
pub fn atan(x: f64) -> f64 {
    libm::atan(x)
}

/// The angle of the point `(x, y)`, which is `atan(y / x)` placed in the right quadrant.
pub fn atan2(y: f64, x: f64) -> f64 {
    libm::atan2(y, x)
}

/// `sqrt(x² + y²)`, without overflow or underflow in the squares.
pub fn hypot(x: f64, y: f64) -> f64 {
    libm::hypot(x, y)
}

/// 2 to the power `x`.
pub fn exp2(x: f64) -> f64 {
    libm::exp2(x)
}

/// The base-2 logarithm of `x`.
pub fn log2(x: f64) -> f64 {
    libm::log2(x)
}

/// `x` to the power `y`.
pub fn powf(x: f64, y: f64) -> f64 {
    libm::pow(x, y)
}

/// `e` to the power `x`.
pub fn exp(x: f64) -> f64 {
    libm::exp(x)
}

/// `e` to the power `x`, less one.
pub fn exp_m1(x: f64) -> f64 {
    libm::expm1(x)
}

/// The natural logarithm of `x`.
pub fn ln(x: f64) -> f64 {
    libm::log(x)
}

/// The natural logarithm of `1 + x`.
pub fn ln_1p(x: f64) -> f64 {
    libm::log1p(x)
}

/// The base-10 logarithm of `x`.
pub fn log10(x: f64) -> f64 {
    libm::log10(x)
}

/// The cube root of `x`.
pub fn cbrt(x: f64) -> f64 {
    libm::cbrt(x)
}

/// The hyperbolic sine of `x`.
pub fn sinh(x: f64) -> f64 {
    libm::sinh(x)
}

/// The hyperbolic cosine of `x`.
pub fn cosh(x: f64) -> f64 {
    libm::cosh(x)
}

/// The hyperbolic tangent of `x`.
pub fn tanh(x: f64) -> f64 {
    libm::tanh(x)
}

/// The inverse hyperbolic sine of `x`.
pub fn asinh(x: f64) -> f64 {
    libm::asinh(x)
}

/// The inverse hyperbolic cosine of `x`; NaN below 1.
pub fn acosh(x: f64) -> f64 {
    libm::acosh(x)
}

/// The inverse hyperbolic tangent of `x`; NaN outside `[-1, 1]`.
pub fn atanh(x: f64) -> f64 {
    libm::atanh(x)
}

/// The turn by `angle` radians, built from [`sin_cos`].
pub fn rotation2(angle: f64) -> Rotation2 {
    let (sin, cos) = sin_cos(angle);
    Rotation2::from_cos_sin_unchecked(cos, sin)
}

/// The turn by `angle` radians about the unit vector `axis`, built from [`sin_cos`].
pub fn rotation3(axis: Vector3, angle: f64) -> Rotation3 {
    let (sin, cos) = sin_cos(angle * 0.5);
    let v = axis * sin;
    Rotation3::from_xyzw(v.x, v.y, v.z, cos)
}

/// The angle in radians of `rotation`, from [`atan2`].
pub fn angle2(rotation: Rotation2) -> f64 {
    atan2(rotation.im, rotation.re)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a rotated unit vector may be from its closed form, by rounding.
    const ROUNDING: f64 = 1e-15;

    #[test]
    fn a_quarter_turn_takes_x_to_y() {
        let turned = rotation2(core::f64::consts::FRAC_PI_2) * crate::Vector2::X;
        assert!(turned.distance(crate::Vector2::Y) <= ROUNDING);
        let turned = rotation3(Vector3::Z, core::f64::consts::FRAC_PI_2) * Vector3::X;
        assert!(turned.distance(Vector3::Y) <= ROUNDING);
    }

    #[test]
    fn the_angle_of_a_rotation_is_the_angle_it_was_made_from() {
        assert!((angle2(rotation2(0.7)) - 0.7).abs() <= ROUNDING);
    }

    #[test]
    fn the_exponential_and_logarithm_functions_undo_each_other() {
        assert!((ln(exp(0.7)) - 0.7).abs() <= ROUNDING);
        assert!((ln_1p(exp_m1(0.7)) - 0.7).abs() <= ROUNDING);
        assert!((powf(cbrt(27.), 3.) - 27.).abs() <= 1e-13);
        assert!((log10(1000.) - 3.).abs() <= ROUNDING);
        assert!((atanh(tanh(0.5)) - 0.5).abs() <= ROUNDING);
        assert!((asinh(sinh(0.5)) - 0.5).abs() <= ROUNDING);
        assert!((acosh(cosh(0.5)) - 0.5).abs() <= ROUNDING);
    }
}
