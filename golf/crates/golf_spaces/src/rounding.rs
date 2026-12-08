/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Bounds on the error that floating-point arithmetic adds to a value, and the decisions made with
//! them.
//!
//! A bound is the [`ROUNDING`] share of a size: the magnitude of the operands, in the frame the
//! arithmetic is done in. For points this is their largest coordinate, and for a parameter it is
//! the size of its range. A squared quantity is compared with the square of its bound, by
//! [`squared`].

use crate::Matrix2;
use crate::Matrix3;
use crate::Point3;
use crate::Vector3;
use crate::math::Coords;
use crate::real;

/// The share of a value's size that rounding can take it from its exact value.
pub const ROUNDING: f64 = 1e-12;

/// The share of a reader's need for accuracy at which a solver stops.
pub const SOLVER_SHARE: f64 = 0.1;

/// The least share of the values' size a solver may stop at.
pub const SOLVER_FLOOR: f64 = 16. * f64::EPSILON;

/// How far rounding can take a value of `size` from its exact value.
pub fn of(size: f64) -> f64 {
    ROUNDING * size.abs()
}

/// The rounding of a sum of `count` terms, each of at most `size`.
pub fn over(count: usize, size: f64) -> f64 {
    count as f64 * of(size)
}

/// A length `gap` measured among values of `size`, grown by their rounding: the error of a value
/// the site measured to be `gap` from what it stands for, such as the gap between the ends of two
/// pieces that should meet, or a search radius that must reach what lies `gap` away.
pub fn with_gap(gap: f64, size: f64) -> f64 {
    gap + of(size)
}

/// The rounding of the cross product of two differences of points, of lengths `a` and `b`, whose
/// corners have coordinates up to `corner`.
pub fn of_cross(corner: f64, a: f64, b: f64) -> f64 {
    of(corner) * (a + b) + of(a * b)
}

/// The rounding of the cross product of the sides from the first of `corners` to the other two.
pub fn of_triangle([a, b, c]: [Point3; 3]) -> f64 {
    of_cross(size_of([a, b, c]), (b - a).length(), (c - a).length())
}

/// The threshold for comparing a squared value against zero, where the value's square root is
/// compared against `bound`. It is not the error of a squared value, which is about `2 |x| e`.
pub fn squared(bound: f64) -> f64 {
    bound * bound
}

/// The largest coordinate of `points`; 0 for no points.
pub fn size_of<V: Coords>(points: impl IntoIterator<Item = V>) -> f64 {
    points
        .into_iter()
        .map(|p| p.abs().max_element())
        .fold(0., f64::max)
}

/// The size of a parameter range: the larger magnitude of its ends.
pub fn range_size(lo: f64, hi: f64) -> f64 {
    lo.abs().max(hi.abs())
}

/// The least a solver may stop at for values of `size`.
pub fn floor(size: f64) -> f64 {
    SOLVER_FLOOR * size.abs()
}

/// The stop of a solver whose reader needs its result within `need`, for values of `size`.
pub fn stop(need: f64, size: f64) -> f64 {
    (SOLVER_SHARE * need).max(floor(size))
}

/// The error of a value of `size` read from a solver that stopped at `stop`.
pub fn solved(size: f64, stop: f64) -> f64 {
    of(size).max(stop)
}

/// The sign of a value whose error is at most `error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// Below zero by more than its error.
    Negative,
    /// Within its error of zero.
    Zero,
    /// Above zero by more than its error.
    Positive,
    /// The value is NaN, or its error is not finite.
    Unknown,
}

/// The sign of `value` within `error`. An infinite value with a finite error keeps its sign.
pub fn sign(value: f64, error: f64) -> Sign {
    match value {
        _ if value.is_nan() || !error.is_finite() => Sign::Unknown,
        _ if value > error => Sign::Positive,
        _ if value < -error => Sign::Negative,
        _ => Sign::Zero,
    }
}

/// Where a parameter lies against a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Before the range's start by more than rounding.
    Before,
    /// Within rounding of the range's start.
    Start,
    /// Inside the range by more than rounding.
    Inside,
    /// Within rounding of the range's end.
    End,
    /// After the range's end by more than rounding.
    After,
}

/// Where `t` lies against the range from `lo` to `hi`, to the rounding of the range's size. A
/// parameter within rounding of both ends is at the nearer. `None` where `t` is NaN.
pub fn place(t: f64, lo: f64, hi: f64) -> Option<Place> {
    let margin = of(range_size(lo, hi));
    let (from_lo, from_hi) = (t - lo, hi - t);
    match () {
        _ if t.is_nan() => None,
        _ if from_lo.abs() <= margin
            && (from_hi.abs() > margin || from_lo.abs() <= from_hi.abs()) =>
        {
            Some(Place::Start)
        }
        _ if from_hi.abs() <= margin => Some(Place::End),
        _ if from_lo < 0. => Some(Place::Before),
        _ if from_hi < 0. => Some(Place::After),
        _ => Some(Place::Inside),
    }
}

/// The margin to which the width of the range from `lo` to `hi` is compared with `period`. It is
/// the rounding of the range's size and the period where that is under half a period, so that it
/// cannot take the width to another whole number of periods. Otherwise it is the rounding of the
/// width and the period alone: the error of the width as computed from the ends, in a frame at the
/// range's start.
pub fn period_margin(lo: f64, hi: f64, period: f64) -> f64 {
    let margin = of(range_size(lo, hi).max(period.abs()));
    match 2. * margin < period.abs() {
        true => margin,
        false => of((hi - lo).abs().max(period.abs())),
    }
}

/// Whether the range from `lo` to `hi` spans one whole `period`, to [`period_margin`].
pub fn is_whole_period(lo: f64, hi: f64, period: f64) -> bool {
    ((hi - lo) - period).abs() <= period_margin(lo, hi, period)
}

/// Whether two parameters of a range of `size` are the same to rounding.
pub fn params_equal(a: f64, b: f64, size: f64) -> bool {
    (a - b).abs() <= of(size)
}

/// `value` moved to the one target within rounding of `size` of it, or unchanged where none is.
/// `None` where two targets are within rounding of it.
pub fn snap(value: f64, targets: impl IntoIterator<Item = f64>, size: f64) -> Option<f64> {
    let mut near = targets
        .into_iter()
        .filter(|&target| params_equal(value, target, size));
    match (near.next(), near.next()) {
        (None, _) => Some(value),
        (Some(target), None) => Some(target),
        (Some(_), Some(_)) => None,
    }
}

/// The range from `lo` to `hi`, in a domain of `size`, with each end moved to a target within
/// rounding of it. `None` where an end is within rounding of two targets, or where the ends would
/// no longer be distinct and in order.
pub fn snap_range(lo: f64, hi: f64, targets: &[f64], size: f64) -> Option<[f64; 2]> {
    let lo = snap(lo, targets.iter().copied(), size)?;
    let hi = snap(hi, targets.iter().copied(), size)?;
    (lo < hi).then_some([lo, hi])
}

/// Whether `t` lies inside the range from `lo` to `hi` by more than rounding, so that it splits
/// the range into two ranges whose ends are distinct.
pub fn splits(t: f64, lo: f64, hi: f64) -> bool {
    place(t, lo, hi) == Some(Place::Inside) && lo < t && t < hi
}

/// The parameter change along a curve that moves `length` at `speed`. `None` where the speed is
/// not positive and finite.
pub fn to_t(length: f64, speed: f64) -> Option<f64> {
    (speed > 0. && speed.is_finite()).then(|| length / speed)
}

/// The most the parameters of a surface can change for a move of `length` on it, where a step of
/// the parameters stretches at least `least`. A step of this size can move further than `length`
/// where the surface stretches more. `None` where `least` is not positive and finite.
pub fn to_uv(length: f64, least: f64) -> Option<f64> {
    to_t(length, least)
}

/// The most a parameter step of `step` moves on a surface where a step stretches at most
/// `greatest`.
pub fn from_uv(step: f64, greatest: f64) -> f64 {
    step * greatest
}

/// The least and the greatest a step of the parameters is stretched by where a surface's
/// derivatives are `su` and `sv`: the singular values of the matrix of the two. Both are 0 where
/// the derivatives are 0.
pub fn stretches([su, sv]: [Vector3; 2]) -> [f64; 2] {
    let (a, b, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let most = (a + c + real::hypot(a - c, 2. * b)) / 2.;
    match most > 0. {
        true => [su.cross(sv).length() / most.sqrt(), most.sqrt()],
        false => [0., 0.],
    }
}

/// An estimate of the condition number of `m`: how many times the relative error of a right-hand
/// side the solution of `m x = b` can carry. Infinite where `m` is singular or not finite. It is
/// the same for `m` times any scale, but not for one column scaled: a caller whose unknowns differ
/// in scale scales the columns first.
pub fn condition2(m: Matrix2) -> f64 {
    let largest = m
        .x_axis
        .abs()
        .max_element()
        .max(m.y_axis.abs().max_element());
    if !(largest.is_finite() && largest > 0.) {
        return f64::INFINITY;
    }
    let m = Matrix2::from_cols(m.x_axis / largest, m.y_axis / largest);
    let det = m.determinant().abs();
    let norm = m.x_axis.length_squared() + m.y_axis.length_squared();
    match det > 0. {
        true => norm / det,
        false => f64::INFINITY,
    }
}

/// An estimate of the condition number of `m`, as [`condition2`].
pub fn condition3(m: Matrix3) -> f64 {
    let largest = [m.x_axis, m.y_axis, m.z_axis]
        .iter()
        .map(|column| column.abs().max_element())
        .fold(0., f64::max);
    if !(largest.is_finite() && largest > 0.) {
        return f64::INFINITY;
    }
    let [a, b, c] = [m.x_axis, m.y_axis, m.z_axis].map(|column| column / largest);
    let det = a.dot(b.cross(c)).abs();
    let norm = (a.length_squared() + b.length_squared() + c.length_squared()).sqrt();
    let inverse =
        (b.cross(c).length_squared() + c.cross(a).length_squared() + a.cross(b).length_squared())
            .sqrt();
    match det > 0. {
        true => norm * inverse / det,
        false => f64::INFINITY,
    }
}

/// How far rounding can take the solution of a system of `condition` from its exact value, where
/// the solution's size is `size`.
pub fn solution_error(condition: f64, size: f64) -> f64 {
    condition * f64::EPSILON * size.abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value of size one, a little more and a little less than its rounding from zero.
    const OVER: f64 = 1.5e-12;
    const UNDER: f64 = 0.5e-12;

    #[test]
    fn a_sign_switches_at_the_error() {
        assert_eq!(sign(OVER, of(1.)), Sign::Positive);
        assert_eq!(sign(UNDER, of(1.)), Sign::Zero);
        assert_eq!(sign(-UNDER, of(1.)), Sign::Zero);
        assert_eq!(sign(-OVER, of(1.)), Sign::Negative);
    }

    #[test]
    fn a_sign_is_unknown_for_nan_or_an_error_that_is_not_finite() {
        assert_eq!(sign(f64::NAN, of(1.)), Sign::Unknown);
        assert_eq!(sign(1., f64::NAN), Sign::Unknown);
        assert_eq!(sign(1., f64::INFINITY), Sign::Unknown);
    }

    #[test]
    fn an_infinite_value_keeps_its_sign() {
        assert_eq!(sign(f64::INFINITY, of(1.)), Sign::Positive);
        assert_eq!(sign(f64::NEG_INFINITY, of(1.)), Sign::Negative);
    }

    #[test]
    fn a_parameter_is_placed_to_the_rounding_of_a_translated_range() {
        let (lo, hi) = (1e6, 1e6 + 1.);
        // The range's rounding is 1e-6.
        assert_eq!(place(lo - 2e-6, lo, hi), Some(Place::Before));
        assert_eq!(place(lo - 0.5e-6, lo, hi), Some(Place::Start));
        assert_eq!(place(lo + 0.5e-6, lo, hi), Some(Place::Start));
        assert_eq!(place(lo + 2e-6, lo, hi), Some(Place::Inside));
        assert_eq!(place(hi - 0.5e-6, lo, hi), Some(Place::End));
        assert_eq!(place(hi + 2e-6, lo, hi), Some(Place::After));
        assert_eq!(place(f64::NAN, lo, hi), None);
    }

    #[test]
    fn a_parameter_is_placed_to_the_rounding_of_a_range_from_zero() {
        assert_eq!(place(-UNDER, 0., 1.), Some(Place::Start));
        assert_eq!(place(-OVER, 0., 1.), Some(Place::Before));
        assert_eq!(place(1. + UNDER, 0., 1.), Some(Place::End));
        assert_eq!(place(1. + OVER, 0., 1.), Some(Place::After));
    }

    #[test]
    fn a_parameter_of_a_range_narrower_than_its_rounding_is_at_the_nearer_end() {
        let (lo, hi) = (1e6, 1e6 + 1e-7);
        assert_eq!(place(lo + 2e-8, lo, hi), Some(Place::Start));
        assert_eq!(place(hi - 2e-8, lo, hi), Some(Place::End));
        assert!(!splits(lo + 5e-8, lo, hi));
    }

    #[test]
    fn a_whole_period_is_found_at_a_translated_range() {
        let period = core::f64::consts::TAU;
        assert!(is_whole_period(1e6, 1e6 + period, period));
        assert!(!is_whole_period(1e6, 1e6 + period - 1e-5, period));
        assert!(is_whole_period(0., period - UNDER, period));
        assert!(!is_whole_period(0., period - 2. * of(period), period));
    }

    #[test]
    fn turns_are_counted_at_a_parameter_origin_whose_rounding_covers_a_period() {
        // At 1e12 the range's rounding is 1, four periods; each width below is exact.
        let (origin, period) = (1e12, 0.25);
        assert!(is_whole_period(origin, origin + period, period));
        assert!(!is_whole_period(origin, origin + 0.125, period));
        assert!(!is_whole_period(origin, origin + 4.5 * period, period));
        assert!(!is_whole_period(origin, origin + 2. * period, period));
    }

    #[test]
    fn a_snap_moves_a_value_to_the_one_target_within_rounding() {
        assert_eq!(snap(1. + UNDER, [0., 1.], 1.), Some(1.));
        assert_eq!(snap(1. + OVER, [0., 1.], 1.), Some(1. + OVER));
        assert_eq!(snap(1., [1. - UNDER, 1. + UNDER], 1.), None);
    }

    #[test]
    fn a_range_that_rounding_would_empty_is_refused() {
        assert_eq!(snap_range(-UNDER, 0., &[0.], 1.), None);
        assert_eq!(snap_range(-UNDER, 1., &[0.], 1.), Some([0., 1.]));
        assert_eq!(snap_range(-OVER, 0., &[0.], 1.), Some([-OVER, 0.]));
    }

    #[test]
    fn two_ordered_constraints_a_rounding_apart_are_not_snapped_apart() {
        let (a, b) = (1., 1. + UNDER);
        assert_eq!(snap_range(a, b, &[1.], 1.), None);
        assert!(params_equal(a, b, 1.));
    }

    #[test]
    fn an_apex_splits_a_range_only_inside_it_by_more_than_rounding() {
        assert!(splits(0.5, 0., 1.));
        assert!(splits(OVER, 0., 1.));
        assert!(!splits(UNDER, 0., 1.));
        assert!(!splits(-OVER, 0., 1.));
        assert!(!splits(1. - UNDER, 0., 1.));
    }

    #[test]
    fn a_conversion_has_no_value_at_a_zero_speed() {
        assert_eq!(to_t(1., 2.), Some(0.5));
        assert_eq!(to_t(1., 0.), None);
        assert_eq!(to_uv(1., f64::NAN), None);
        assert_eq!(from_uv(1e-3, 1000.), 1.);
    }

    #[test]
    fn a_patch_stretched_unequally_has_its_least_and_greatest_stretch() {
        assert_eq!(stretches([Vector3::X * 1000., Vector3::Y]), [1., 1000.]);
        assert_eq!(stretches([Vector3::ZERO; 2]), [0., 0.]);
        let [least, greatest] = stretches([Vector3::X, Vector3::X * 2.]);
        assert_eq!(least, 0.);
        assert!(
            (greatest - 5_f64.sqrt()).abs() <= of(greatest),
            "{greatest}"
        );
    }

    #[test]
    fn scaling_a_system_leaves_its_condition_as_it_was() {
        let m = Matrix2::from_cols_array(&[2., 1., 1., 3.]);
        let ratio = condition2(m * 1e-6) / condition2(m);
        assert!((ratio - 1.).abs() <= of(1.), "{ratio}");
        let n = Matrix3::from_cols_array(&[2., 1., 0., 1., 3., 1., 0., 1., 4.]);
        let ratio = condition3(n * 1e-6) / condition3(n);
        assert!((ratio - 1.).abs() <= of(1.), "{ratio}");
    }

    #[test]
    fn the_identity_has_one_condition_at_every_scale() {
        for power in [-1000, -600, -200, 0, 200, 600, 1000] {
            let scale = 2_f64.powi(power);
            let (two, three) = (
                condition2(Matrix2::IDENTITY * scale),
                condition3(Matrix3::IDENTITY * scale),
            );
            assert!((two - 2.).abs() <= of(2.), "2^{power}: {two}");
            assert!((three - 3.).abs() <= of(3.), "2^{power}: {three}");
        }
    }

    #[test]
    fn a_nearly_singular_system_has_a_large_condition() {
        let m = Matrix2::from_cols(crate::Vector2::new(1., 0.), crate::Vector2::new(2., 1e-9));
        assert!(condition2(m) > 1e9, "{}", condition2(m));
        assert_eq!(condition2(Matrix2::ZERO), f64::INFINITY);
        assert_eq!(condition3(Matrix3::ZERO), f64::INFINITY);
    }

    #[test]
    fn a_stop_is_a_share_of_the_need_above_the_floor() {
        assert_eq!(stop(1e-6, 1.), SOLVER_SHARE * 1e-6);
        assert_eq!(stop(0., 1e3), floor(1e3));
        assert!(floor(1.) < of(1.));
    }

    #[test]
    fn a_placement_received_is_normalised_and_a_composed_one_is_tested_at_rounding() {
        use crate::Isometry3;
        use crate::Rotation3;
        // A quarter turn written to 7 digits, about 1e-8 from unit length.
        let digits = (core::f64::consts::FRAC_1_SQRT_2 * 1e7).round() / 1e7;
        let written = Rotation3::from_xyzw(0., 0., digits, digits);
        let read = Isometry3::from_parts(Vector3::new(1., 2., 3.), written);
        assert!(!crate::is_rigid(read));
        let placement = crate::canonical_rigid(read).expect("a 7-digit rotation is accepted");
        assert!(crate::is_rigid(placement));
        let scaled =
            Isometry3::from_parts(Vector3::ZERO, Rotation3::from_xyzw(0., 0., 0., 1. + 1e-9));
        assert!(!crate::is_rigid(scaled));
        let composed =
            Isometry3::from_parts(Vector3::ZERO, Rotation3::from_xyzw(0., 0., 0., 1. + 2e-12));
        assert!(!crate::is_rigid(composed));
        // Within rounding of unit length, so rigid, but two of them composed are not.
        let near = Isometry3::from_parts(
            Vector3::ZERO,
            Rotation3::from_xyzw(0., 0., 0., 1. + 0.8e-12),
        );
        assert!(crate::is_rigid(near) && !crate::is_rigid(near * near));
        let near = crate::canonical_rigid(near).expect("a near-unit rotation is accepted");
        assert!(crate::is_rigid(near * near * near));
        let exact = Isometry3::from_parts(Vector3::X, Rotation3::from_xyzw(0., 0., 1., 0.));
        assert_eq!(crate::canonical_rigid(exact), Some(exact));
    }

    #[test]
    fn a_placement_composed_many_times_and_stored_canonically_stays_rigid() {
        use crate::Isometry3;
        use crate::Rotation3;
        // 13 ulps longer than unit length, within the floor.
        let off = Isometry3::from_parts(
            Vector3::ZERO,
            Rotation3::from_xyzw(0., 0., 0., 1. + 13. * f64::EPSILON),
        );
        assert_eq!(crate::canonical_if_rigid(off), off);
        let stored = (0..1000).fold(off, |stored, _| crate::canonical_if_rigid(off * stored));
        assert!(crate::is_rigid(stored));
    }
}
