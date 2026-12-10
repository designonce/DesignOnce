/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::f64::consts::FRAC_PI_4;
use core::num::NonZeroUsize;

use golf_spaces::Vector3;
use golf_spaces::quadrature::GaussLegendre;

use super::Curve;
use crate::geometry::Umm;

/// Gauss–Legendre points on each piece of a curve whose integral is not exact.
const ESTIMATE_POINTS: usize = 16;
/// The pieces a curve that is neither a NURBS nor a sinusoid is integrated over.
const ESTIMATE_PIECES: usize = 64;

impl Curve<Vector3> {
    /// Half the integral of `p × dp` along the curve, about the origin of its frame: the vector
    /// area swept by the line from the origin to the curve. Exact for lines and polylines and, to
    /// rounding, for polynomial NURBS; otherwise by Gauss–Legendre quadrature over pieces of at
    /// most a knot span or an eighth of a turn.
    pub fn swept_area(&self) -> Vector3 {
        let along = |u: f64| self.point(Umm(u)).cross(self.tangent(Umm(u)));
        let rule = |points: usize| {
            GaussLegendre::new(NonZeroUsize::new(points).unwrap_or(NonZeroUsize::MIN))
        };
        let integrate = |rule: &GaussLegendre, a: f64, b: f64| {
            Vector3::new(
                rule.integrate(a, b, |u| along(u).x),
                rule.integrate(a, b, |u| along(u).y),
                rule.integrate(a, b, |u| along(u).z),
            )
        };
        let over = |pieces: usize, rule: &GaussLegendre| {
            let span = self.span();
            (0..pieces)
                .map(|k| {
                    let (a, b) = (k as f64, (k + 1) as f64);
                    integrate(rule, span * a / pieces as f64, span * b / pieces as f64)
                })
                .fold(Vector3::ZERO, |sum, v| sum + v)
        };
        let twice = match self {
            Curve::Line(_) => self.point(Umm(0.)).cross(self.point(Umm(self.span()))),
            Curve::Polyline(p) => p
                .points()
                .windows(2)
                .map(|w| w[0].cross(w[1]))
                .fold(Vector3::ZERO, |sum, v| sum + v),
            Curve::Nurbs(n) => {
                let nurbs = n.spline();
                // `p × dp` of a polynomial of degree `d` has degree `2d - 1`, which `d` points
                // integrate exactly.
                let rule = rule(match nurbs.is_rational() {
                    true => ESTIMATE_POINTS,
                    false => nurbs.degree(),
                });
                let knots = nurbs.knots().knots();
                nurbs
                    .knots()
                    .spans()
                    .map(|i| integrate(&rule, knots[i], knots[i + 1]))
                    .fold(Vector3::ZERO, |sum, v| sum + v)
            }
            _ => match self.sinusoid() {
                Some(wave) => {
                    let turns = wave.omega() * wave.span() / FRAC_PI_4;
                    over((turns.ceil() as usize).max(1), &rule(ESTIMATE_POINTS))
                }
                None => over(ESTIMATE_PIECES, &rule(ESTIMATE_POINTS)),
            },
        };
        twice / 2.
    }
}
