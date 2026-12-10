/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::Toleranced;
use golf_spaces::quadrature::doubling_rule;

use crate::nurbs::Spline;
use crate::nurbs::SplineSurface;

impl<V: Coords> Spline<V> {
    /// The length of the curve, with the error estimated from the last two rules of each knot
    /// span. Each span is integrated with rules of increasing degree until two agree within its
    /// share of `tolerance`; where they never do, the error is larger than `tolerance`.
    pub fn arc_length(&self, tolerance: f64) -> Toleranced<f64> {
        let knots = self.knots().knots();
        let speed = |t: f64| self.derivatives::<2>(t)[1].length();
        let share = tolerance / self.knots().spans().count() as f64;
        let (length, error) = self
            .knots()
            .spans()
            .map(|i| {
                let (a, b) = (knots[i], knots[i + 1]);
                let mut estimates = (0..)
                    .map_while(doubling_rule)
                    .map(|rule| rule.integrate(a, b, speed));
                let first = estimates.next().unwrap_or(0.);
                let mut last = (first, f64::INFINITY);
                for estimate in estimates {
                    last = (estimate, (estimate - last.0).abs());
                    if last.1 <= share {
                        break;
                    }
                }
                last
            })
            .fold((0., 0.), |(length, error), (span, apart)| {
                (length + span, error + apart)
            });
        Toleranced::new(length, Error::estimated(error))
    }
}

impl SplineSurface {
    /// The length of the longest isocurve along u and of the longest along v, of those through
    /// each knot. Each length is found as [`Spline::arc_length`] finds it.
    pub fn isocurve_lengths(&self, tolerance: f64) -> (f64, f64) {
        let longest = |curves: &mut dyn Iterator<Item = Spline>| {
            curves
                .map(|curve| curve.arc_length(tolerance).value)
                .fold(0., f64::max)
        };
        (
            longest(&mut self.v_knots().breakpoints().map(|v| self.isocurve_v(v))),
            longest(&mut self.u_knots().breakpoints().map(|u| self.isocurve_u(u))),
        )
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Point3;

    use crate::nurbs::KnotVector;
    use crate::nurbs::Spline;
    use crate::nurbs::SplineSurface;

    #[test]
    fn a_quarter_circle() {
        let circle = Spline::new(
            KnotVector::bezier(2).expect("valid"),
            vec![
                Point2::new(1., 0.),
                Point2::new(1., 1.),
                Point2::new(0., 1.),
            ],
            Some(vec![1., std::f64::consts::FRAC_1_SQRT_2, 1.]),
        )
        .expect("valid");
        const TOLERANCE: f64 = 1e-12;
        let length = circle.arc_length(TOLERANCE);
        assert!(length.error.bound() <= TOLERANCE, "{length:?}");
        assert!(
            (length.value - std::f64::consts::FRAC_PI_2).abs() <= TOLERANCE,
            "{length:?}"
        );
    }

    #[test]
    fn isocurve_lengths_of_a_flat_patch() {
        let patch = SplineSurface::new(
            KnotVector::bezier(1).expect("valid"),
            KnotVector::bezier(1).expect("valid"),
            vec![
                Point3::new(0., 0., 0.),
                Point3::new(0., 7., 0.),
                Point3::new(3., 0., 0.),
                Point3::new(3., 7., 0.),
            ],
            None,
        )
        .expect("valid");
        assert_eq!(patch.isocurve_lengths(1e-9), (3., 7.));
    }
}
