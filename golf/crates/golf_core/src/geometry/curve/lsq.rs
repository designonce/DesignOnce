/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Least-squares fitting of clamped cubic B-splines.

use std::iter::repeat_n;

use golf_spaces::Coords;
use golf_spaces::real;

use crate::nurbs::KnotVector;
use crate::nurbs::NurbsCurve;
use crate::nurbs::NurbsError;

const DEGREE: usize = 3;
const ORDER: usize = DEGREE + 1;

/// One point to fit: the span it is in, counted from zero, its parameter and its position.
#[derive(Clone, Copy, Debug)]
pub(in crate::geometry) struct FitPoint<V: Coords> {
    pub span: usize,
    pub t: f64,
    pub point: V,
}

/// The clamped cubic with a knot at each of `breaks`, starting exactly at the first point and
/// ending exactly at the last, and nearest the others in least squares.
///
/// `points` must increase in parameter and run from the first break to the last, with enough
/// in each span to fix its control points.
pub(in crate::geometry) fn fit<V: Coords>(
    breaks: &[f64],
    points: &[FitPoint<V>],
) -> Result<NurbsCurve<V>, NurbsError> {
    let (Some(&a), Some(&b)) = (breaks.first(), breaks.last()) else {
        return Err(NurbsError::EmptyDomain);
    };
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Err(NurbsError::EmptyDomain);
    };
    let knots: Vec<f64> = repeat_n(a, DEGREE)
        .chain(breaks.iter().copied())
        .chain(repeat_n(b, DEGREE))
        .collect();
    let count = knots.len() - ORDER;
    // Fitting what is left after taking off the line between the ends keeps the numbers small,
    // and fixes the end control points at zero, so only the ones between are unknown.
    let line = |t: f64| first.point + (last.point - first.point) * ((t - a) / (b - a));

    let mut band = Band::new(count - 2);
    for point in points {
        let basis = cubic_basis(&knots, point.span + DEGREE, point.t);
        // Basis function k belongs to control point `span + k`, which is unknown `span + k - 1`.
        let first_unknown = point.span.saturating_sub(1);
        let mut row = [0.; ORDER];
        for (k, value) in basis.into_iter().enumerate() {
            let control = point.span + k;
            if (1..count - 1).contains(&control) {
                row[control - 1 - first_unknown] = value;
            }
        }
        band.add_row(first_unknown, row, point.point - line(point.t));
    }

    let inner = band.solve();
    let control_points = (0..count)
        .map(|i| {
            let greville = knots[i + 1..=i + DEGREE].iter().sum::<f64>() / DEGREE as f64;
            let offset = match i {
                0 => V::ZERO,
                i if i == count - 1 => V::ZERO,
                i => inner[i - 1],
            };
            line(greville) + offset
        })
        .collect();
    NurbsCurve::new(KnotVector::new(knots, DEGREE, false)?, control_points, None)
}

/// The cubic basis functions that are non-zero on the span starting at `knots[span]`, at `t`.
fn cubic_basis(knots: &[f64], span: usize, t: f64) -> [f64; ORDER] {
    let mut n = [1., 0., 0., 0.];
    let mut left = [0.; ORDER];
    let mut right = [0.; ORDER];
    for j in 1..ORDER {
        left[j] = t - knots[span + 1 - j];
        right[j] = knots[span + j] - t;
        let mut saved = 0.;
        for r in 0..j {
            let temp = n[r] / (right[r + 1] + left[j - r]);
            n[r] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        n[j] = saved;
    }
    n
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
