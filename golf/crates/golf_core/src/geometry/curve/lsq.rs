/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Least-squares fitting of clamped cubic B-splines.

use std::iter::repeat_n;

use golf_spaces::Coords;
use golf_spaces::real;

use crate::geometry::GeometryError;
use crate::nurbs::KnotVector;
use crate::nurbs::Spline;

const DEGREE: usize = 3;
const ORDER: usize = DEGREE + 1;

/// The clamped cubic with a knot at each of `breaks`, starting exactly at the first of `points`
/// and ending exactly at the last, and nearest the others in least squares.
///
/// `points` are each a parameter and a point, in increasing parameter from the first break to the
/// last, with enough in each span to fix its control points. `breaks` increase.
pub(in crate::geometry) fn fit<V: Coords>(
    breaks: &[f64],
    points: &[(f64, V)],
) -> Result<Spline<V>, GeometryError> {
    let &[a, .., b] = breaks else {
        return Err(GeometryError::EmptyDomain);
    };
    // Also rejects NaN.
    if let Some(&(t, _)) = points.iter().find(|(t, _)| !(a <= *t && *t <= b)) {
        return Err(GeometryError::ParameterOutsideDomain { t });
    }
    let (Some(&(_, first)), Some(&(_, last))) = (points.first(), points.last()) else {
        return Err(GeometryError::EmptyDomain);
    };
    let knots = KnotVector::new(
        repeat_n(a, DEGREE)
            .chain(breaks.iter().copied())
            .chain(repeat_n(b, DEGREE))
            .collect(),
        DEGREE,
        false,
    )?;
    let count = knots.control_point_count();
    // Fitting what is left after taking off the line between the ends keeps the numbers small,
    // and fixes the end control points at zero, so only the ones between are unknown.
    let line = |t: f64| first + (last - first) * ((t - a) / (b - a));

    let mut band = Band::new(count - 2);
    for &(t, point) in points {
        // A point on a break starts the span after it, and the last ends the last span.
        let span = knots.span(t);
        let basis = knots.basis(span, t);
        // Basis function k belongs to control point `first_control + k`, which is unknown
        // `first_control + k - 1`.
        let first_control = span - DEGREE;
        let first_unknown = first_control.saturating_sub(1);
        let mut row = [0.; ORDER];
        for (k, &value) in basis[..ORDER].iter().enumerate() {
            let control = first_control + k;
            if (1..count - 1).contains(&control) {
                row[control - 1 - first_unknown] = value;
            }
        }
        band.add_row(first_unknown, row, point - line(t));
    }

    let inner = band.solve();
    let control_points = (0..count)
        .map(|i| {
            let greville = knots.knots()[i + 1..=i + DEGREE].iter().sum::<f64>() / DEGREE as f64;
            let offset = match i {
                0 => V::ZERO,
                i if i == count - 1 => V::ZERO,
                i => inner[i - 1],
            };
            line(greville) + offset
        })
        .collect();
    Spline::new(knots, control_points, None)
}

/// An upper-triangular banded system, built a row at a time with Givens rotations.
// Rotating rows in avoids forming the normal equations, which would square the condition number.
struct Band<V: Coords> {
    /// `r[i][k]` is the coefficient of unknown `i + k` in row `i`.
    r: Vec<[f64; ORDER]>,
    rhs: Vec<V>,
}

impl<V: Coords> Band<V> {
    fn new(unknowns: usize) -> Self {
        Self {
            r: vec![[0.; ORDER]; unknowns],
            rhs: vec![V::ZERO; unknowns],
        }
    }

    /// Adds the equation `Σ row[k] x[first + k] = rhs`.
    fn add_row(&mut self, first: usize, mut row: [f64; ORDER], mut rhs: V) {
        for i in first..(first + ORDER).min(self.r.len()) {
            let pivot = row[0];
            if pivot != 0. {
                let diagonal = self.r[i][0];
                let length = real::hypot(diagonal, pivot);
                let (cos, sin) = (diagonal / length, pivot / length);
                self.r[i][0] = length;
                for (above, below) in self.r[i][1..].iter_mut().zip(&mut row[1..]) {
                    (*above, *below) = (cos * *above + sin * *below, cos * *below - sin * *above);
                }
                let above = self.rhs[i];
                self.rhs[i] = above * cos + rhs * sin;
                rhs = rhs * cos - above * sin;
            }
            row = [row[1], row[2], row[3], 0.];
        }
    }

    /// The unknowns, by back substitution. They are not finite where a row was never filled.
    fn solve(&self) -> Vec<V> {
        let n = self.r.len();
        let mut x = vec![V::ZERO; n];
        for i in (0..n).rev() {
            let sum = (1..ORDER)
                .filter(|k| i + k < n)
                .fold(self.rhs[i], |sum, k| sum - x[i + k] * self.r[i][k]);
            x[i] = sum / self.r[i][0];
        }
        x
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;

    use super::*;

    /// A cubic with five spans of different widths is fitted from its own points to its own
    /// control points.
    #[test]
    fn a_cubic_spline_fits_its_own_control_points() {
        /// How far a control point may move by rounding in the rotations and back substitution.
        const FIT_ROUNDING: f64 = 1e-12;
        const BREAKS: [f64; 6] = [0., 0.5, 1.5, 2., 3.25, 4.];
        let control_points = vec![
            Point2::new(0., 0.),
            Point2::new(1., 2.),
            Point2::new(2., -1.),
            Point2::new(3., 3.),
            Point2::new(4., 0.5),
            Point2::new(5., -2.),
            Point2::new(6., 1.),
            Point2::new(7., 0.),
        ];
        let knots = repeat_n(BREAKS[0], DEGREE)
            .chain(BREAKS)
            .chain(repeat_n(BREAKS[5], DEGREE))
            .collect();
        let spline = Spline::new(
            KnotVector::new(knots, DEGREE, false).expect("clamped cubic knots"),
            control_points.clone(),
            None,
        )
        .expect("a finite net of the right size");
        let points = (0..=40)
            .map(|i| f64::from(i) / 10.)
            .map(|t| (t, spline.point(t)))
            .collect::<Vec<_>>();
        let fitted = fit(&BREAKS, &points).expect("enough points in each span");
        assert_eq!(fitted.knots(), spline.knots());
        fitted
            .control_points()
            .zip(control_points)
            .for_each(|(got, expected)| {
                assert!(
                    (got - expected).length() <= FIT_ROUNDING,
                    "{got:?} is not {expected:?}"
                );
            });
    }
}
