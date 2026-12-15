/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The checks both bindings make on points, colours and ids, so a bad value gives the same error
//! in both. `operation` is the method the value was given to.

use crate::api;

pub(crate) fn invalid(operation: &'static str, message: impl Into<String>) -> api::ModelError {
    api::ModelError::new(api::ErrorKind::InvalidArgument, operation, message)
}

fn finite(operation: &'static str, numbers: &[f64]) -> api::Result<()> {
    match numbers.iter().all(|n| n.is_finite()) {
        true => Ok(()),
        false => Err(invalid(operation, "every number must be finite")),
    }
}

/// `tolerance` millimetres, which must be finite and above zero.
pub fn tolerance(operation: &'static str, tolerance: f64) -> api::Result<api::Tolerance> {
    api::Tolerance::given(tolerance).map_err(|e| invalid(operation, e.to_string()))
}

pub fn vector3(operation: &'static str, p: &[f64]) -> api::Result<api::Vector3> {
    finite(operation, p)?;
    match *p {
        [x, y, z] => Ok(api::Vector3::new(x, y, z)),
        _ => Err(invalid(
            operation,
            format!("a point or vector needs three numbers, not {}", p.len()),
        )),
    }
}

pub fn vector2(operation: &'static str, p: &[f64]) -> api::Result<api::Vector2> {
    finite(operation, p)?;
    match *p {
        [x, y] => Ok(api::Vector2::new(x, y)),
        _ => Err(invalid(
            operation,
            format!("a sketch point needs two numbers, not {}", p.len()),
        )),
    }
}

/// A colour from red, green and blue, and an opacity where given, each from 0 to 1.
pub fn colour(operation: &'static str, rgba: &[f64]) -> api::Result<api::Colour> {
    let colour = |[red, green, blue]: [f64; 3], alpha: Option<f64>| api::Colour {
        red: red as f32,
        green: green as f32,
        blue: blue as f32,
        alpha: alpha.map(|a| a as f32),
    };
    if !rgba.iter().all(|n| (0. ..=1.).contains(n)) {
        return Err(invalid(
            operation,
            "each of a colour's numbers is from 0 to 1",
        ));
    }
    match *rgba {
        [r, g, b] => Ok(colour([r, g, b], None)),
        [r, g, b, a] => Ok(colour([r, g, b], Some(a))),
        _ => Err(invalid(
            operation,
            "a colour is red, green and blue, and an opacity, from 0 to 1",
        )),
    }
}

/// The wrapper of an enumeration of the API, which a description takes by value; it takes every
/// other class by reference.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is a class, not an enumeration: take it by reference, as `&api::X`"
)]
pub trait Enumeration {}

/// Compiles only for an enumeration's wrapper.
pub fn enumeration<T: Enumeration>() {}

pub fn entity_id(operation: &'static str, text: &str) -> api::Result<api::EntityId> {
    text.parse()
        .map_err(|e: api::ParseEntityIdError| invalid(operation, e.to_string()))
}

/// A count given as a JavaScript number: a whole number from 0 to `i32::MAX`.
pub fn count(operation: &'static str, n: f64) -> api::Result<usize> {
    match n.fract() == 0. && (0. ..=f64::from(i32::MAX)).contains(&n) {
        true => Ok(n as usize),
        false => Err(invalid(operation, format!("{n} is not a count"))),
    }
}

/// A count given as a Python integer: from 0 to `i32::MAX`, as in JavaScript.
pub fn whole(operation: &'static str, n: i64) -> api::Result<usize> {
    match (0..=i64::from(i32::MAX)).contains(&n) {
        true => Ok(n as usize),
        false => Err(invalid(operation, format!("{n} is not a count"))),
    }
}

/// Points given as one flat array of `n` numbers each.
pub fn points<P>(
    operation: &'static str,
    flat: &[f64],
    n: usize,
    make: impl Fn(&'static str, &[f64]) -> api::Result<P>,
) -> api::Result<Vec<P>> {
    if !flat.len().is_multiple_of(n) {
        return Err(invalid(
            operation,
            format!("points need {n} numbers each, in one flat array"),
        ));
    }
    flat.chunks(n).map(|p| make(operation, p)).collect()
}

/// Warns in the calling language once for each ambiguous alignment issue of a new comparison.
/// An exception a Python warning filter raises is left set, for `__py::error` to raise.
pub fn warn_ambiguous(matches: &api::EntityMatches) -> api::Result<()> {
    matches
        .issues()
        .iter()
        .filter(|issue| issue.code == api::MatchIssueCode::AmbiguousAlignment)
        .try_for_each(|issue| warn("compare_entities", &issue.message))
}

#[cfg_attr(not(feature = "python"), allow(unused_variables))]
fn warn(operation: &'static str, message: &str) -> api::Result<()> {
    #[cfg(feature = "python")]
    crate::__py::warn(operation, message)?;
    #[cfg(feature = "js")]
    crate::__js::warn(message);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(message: &str) -> api::ModelError {
        invalid("test", message.to_owned())
    }

    #[test]
    fn a_count_is_a_whole_number_from_zero_to_i32_max() {
        assert_eq!(count("test", 3.), Ok(3));
        assert_eq!(count("test", f64::from(i32::MAX)), Ok(i32::MAX as usize));
        for n in [1.5, -1., f64::NAN, f64::from(i32::MAX) + 1.] {
            assert_eq!(
                count("test", n),
                Err(refused(&format!("{n} is not a count")))
            );
        }
        assert_eq!(whole("test", 5), Ok(5));
        for n in [-1, i64::from(i32::MAX) + 1] {
            assert_eq!(
                whole("test", n),
                Err(refused(&format!("{n} is not a count")))
            );
        }
    }

    #[test]
    fn points_need_their_numbers_each_and_finite() {
        assert_eq!(
            points("test", &[0., 1., 2., 3.], 3, vector3),
            Err(refused("points need 3 numbers each, in one flat array"))
        );
        assert_eq!(
            points("test", &[0., 1., 2., 3.], 2, vector2),
            Ok(vec![api::Vector2::new(0., 1.), api::Vector2::new(2., 3.)])
        );
        assert_eq!(
            vector3("test", &[0., f64::INFINITY, 1.]),
            Err(refused("every number must be finite"))
        );
    }

    #[test]
    fn a_colour_is_three_or_four_numbers_from_zero_to_one() {
        assert_eq!(colour("test", &[1., 0., 0.5]).map(|c| c.alpha), Ok(None));
        assert_eq!(
            colour("test", &[0., 0., 0., 1.]).map(|c| c.alpha),
            Ok(Some(1.))
        );
        for rgba in [
            &[1.5, 0., 0.][..],
            &[-0.1, 0., 0.],
            &[0., 0., 0., 2.],
            &[0., f64::NAN, 0.],
        ] {
            assert_eq!(
                colour("test", rgba),
                Err(refused("each of a colour's numbers is from 0 to 1"))
            );
        }
        assert_eq!(
            colour("test", &[1., 0.]),
            Err(refused(
                "a colour is red, green and blue, and an opacity, from 0 to 1"
            ))
        );
    }
}
