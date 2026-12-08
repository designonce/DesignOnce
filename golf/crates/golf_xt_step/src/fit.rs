/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Clamped cubic B-splines fitted to a curve given as a function of its parameter.
//!
//! The fit has a knot at each break between spans and is the least-squares fit of
//! `golf_core::geometry`'s `NurbsCurve::fit_and_standardised` through points of the curve in each
//! span, passing exactly through the curve's points at the two ends. It is measured at the points
//! fitted and at the quarters and middle of each step between them; a span where it is further
//! than half the tolerance from the curve is halved, until every span is within it or the fit
//! would need more than [`MAX_CONTROL_POINTS`].

use std::collections::HashMap;

use golf_core::geometry::Curve;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Umm;
use golf_spaces::Vector3;
use golf_xt::model::Vec3;

/// The spans a fit starts with.
const FIRST_SPANS: usize = 2;
/// The most control points a fit may have. A cubic with this many spans of equal length fits
/// any curve whose fourth derivative is bounded well beyond what a CAD edge has; a fit that
/// needs more meets a curve that is not smooth where the model evaluates it.
pub(crate) const MAX_CONTROL_POINTS: usize = 1024;
/// Points of the curve fitted in each span: the span's start and the steps after it.
const POINTS_PER_SPAN: usize = 6;
/// The most times a first span may be halved. Halving only where the fit is not within the
/// tolerance costs one more span each time, so a corner in the curve is fitted by halving down
/// to it; a jump never is, and this stops the halving there.
const MAX_HALVINGS: u32 = 30;
/// Where between two fitted points the fit is measured, as shares of the step.
const CHECKED: [f64; 3] = [0.25, 0.5, 0.75];
/// The share of the tolerance the fit must be within where it is measured, which keeps it within
/// the tolerance between the measured points on a smooth curve.
const CHECKED_SHARE: f64 = 0.5;
/// The degree of every fit.
pub(crate) const DEGREE: usize = 3;

/// A fitted clamped cubic B-spline over `[0, length]`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fit {
    pub(crate) points: Vec<Vec3>,
    /// The distinct knots, increasing, and how often each repeats.
    pub(crate) knots: Vec<f64>,
    pub(crate) multiplicities: Vec<usize>,
    /// The furthest the fit was found from the curve where it was measured.
    pub(crate) deviation: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FitError {
    /// The curve gave no point, or a point that is not finite, where it was asked for one.
    NotEvaluated,
    /// Within the tolerance the fit would need more than [`MAX_CONTROL_POINTS`], or a span
    /// halved more than [`MAX_HALVINGS`] times.
    TooLarge,
    /// The range or tolerance defines no fit, or the least-squares solve failed.
    Degenerate,
}

/// One knot interval of a fit, with the curve's points where it is fitted and measured.
struct Span {
    from: f64,
    to: f64,
    /// How many times a first span was halved to make it.
    depth: u32,
    /// The curve at the interval's start and the steps after it, not at its end.
    fitted: Vec<(f64, Vec3)>,
    /// The curve at the quarters and middle of each step.
    checked: Vec<(f64, Vec3)>,
}

impl Span {
    fn new(
        curve: &mut impl FnMut(f64) -> Option<Vec3>,
        from: f64,
        to: f64,
        depth: u32,
    ) -> Result<Self, FitError> {
        let at = |k: usize| match k == POINTS_PER_SPAN {
            true => to,
            false => from + (to - from) * k as f64 / POINTS_PER_SPAN as f64,
        };
        let mut point = |u: f64| -> Result<(f64, Vec3), FitError> {
            match curve(u) {
                Some(p) if p.iter().all(|x| x.is_finite()) => Ok((u, p)),
                _ => Err(FitError::NotEvaluated),
            }
        };
        let fitted = (0..POINTS_PER_SPAN)
            .map(|k| point(at(k)))
            .collect::<Result<Vec<_>, _>>()?;
        let checked = (0..POINTS_PER_SPAN)
            .flat_map(|k| CHECKED.iter().map(move |c| at(k) + (at(k + 1) - at(k)) * c))
            .map(point)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            from,
            to,
            depth,
            fitted,
            checked,
        })
    }

    fn halves(&self, curve: &mut impl FnMut(f64) -> Option<Vec3>) -> Result<[Self; 2], FitError> {
        if self.depth >= MAX_HALVINGS {
            return Err(FitError::TooLarge);
        }
        let middle = 0.5 * (self.from + self.to);
        Ok([
            Self::new(curve, self.from, middle, self.depth + 1)?,
            Self::new(curve, middle, self.to, self.depth + 1)?,
        ])
    }
}

fn vector(p: Vec3) -> Vector3 {
    Vector3::new(p[0], p[1], p[2])
}

/// Fits `curve` over `[0, length]` within `tolerance`, in the curve's own units. The fit starts
/// at `curve(0)` and ends at `curve(length)` exactly, to the rounding of the least-squares solve.
pub(crate) fn fit(
    mut curve: impl FnMut(f64) -> Option<Vec3>,
    length: f64,
    tolerance: f64,
) -> Result<Fit, FitError> {
    if !(length.is_finite() && length > 0.0 && tolerance.is_finite() && tolerance > 0.0) {
        return Err(FitError::Degenerate);
    }
    // A halved span can reuse its parent's samples at exactly matching parameters.
    let mut samples = HashMap::new();
    let mut sample = |u: f64| *samples.entry(u.to_bits()).or_insert_with(|| curve(u));
    let part = |k: usize| match k == FIRST_SPANS {
        true => length,
        false => length * k as f64 / FIRST_SPANS as f64,
    };
    let end = match sample(length) {
        Some(p) if p.iter().all(|x| x.is_finite()) => (length, p),
        _ => return Err(FitError::NotEvaluated),
    };
    let mut spans = (0..FIRST_SPANS)
        .map(|k| Span::new(&mut sample, part(k), part(k + 1), 0))
        .collect::<Result<Vec<_>, _>>()?;
    loop {
        let breaks: Vec<f64> = spans.iter().map(|s| s.from).chain([length]).collect();
        let points: Vec<(f64, Vector3)> = spans
            .iter()
            .flat_map(|s| &s.fitted)
            .chain([&end])
            .map(|&(u, p)| (u, vector(p)))
            .collect();
        let (fitted, back) =
            NurbsCurve::fit_and_standardised(&breaks, &points).map_err(|_| FitError::Degenerate)?;
        let Curve::Nurbs(fitted) = fitted else {
            return Err(FitError::Degenerate);
        };
        let errors = spans
            .iter()
            .map(|s| {
                s.fitted
                    .iter()
                    .chain(&s.checked)
                    .try_fold(0f64, |worst, &(u, p)| {
                        let error = (back * fitted.point(Umm(u)) - vector(p)).length();
                        match error.is_finite() {
                            true => Ok(worst.max(error)),
                            false => Err(FitError::Degenerate),
                        }
                    })
            })
            .collect::<Result<Vec<f64>, _>>()?;
        let over = |error: f64| error > CHECKED_SHARE * tolerance;
        if !errors.iter().copied().any(over) {
            let nurbs = fitted.nurbs();
            let points = nurbs
                .control_points()
                .map(|p| {
                    let p = back * p;
                    [p[0], p[1], p[2]]
                })
                .collect();
            let (knots, multiplicities) = distinct(nurbs.knots().knots());
            return Ok(Fit {
                points,
                knots,
                multiplicities,
                deviation: errors.into_iter().fold(0.0, f64::max),
            });
        }
        let halving = errors.iter().filter(|&&e| over(e)).count();
        if spans.len() + halving + DEGREE > MAX_CONTROL_POINTS {
            return Err(FitError::TooLarge);
        }
        let mut next = Vec::with_capacity(spans.len() + halving);
        for (span, error) in spans.into_iter().zip(errors) {
            if over(error) {
                next.extend(span.halves(&mut sample)?);
            } else {
                next.push(span);
            }
        }
        spans = next;
    }
}

/// The distinct values of a knot vector and how often each repeats.
fn distinct(knots: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let mut values: Vec<f64> = Vec::new();
    let mut counts: Vec<usize> = Vec::new();
    for &k in knots {
        match (values.last(), counts.last_mut()) {
            (Some(&last), Some(count)) if last == k => *count += 1,
            _ => {
                values.push(k);
                counts.push(1);
            }
        }
    }
    (values, counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_circle_fits_within_the_tolerance_with_its_ends_kept() {
        let radius = 10.0;
        let length = std::f64::consts::PI * radius;
        let mut sampled = std::collections::HashSet::new();
        let circle = |s: f64| {
            assert!(sampled.insert(s.to_bits()), "sampled {s} twice");
            let a = s / radius;
            Some([radius * libm::cos(a), radius * libm::sin(a), 0.0])
        };
        let tolerance = 1e-4;
        let fit = fit(circle, length, tolerance).expect("a circle fits");
        assert!(fit.deviation <= 0.5 * tolerance, "{}", fit.deviation);
        let first = fit.points[0];
        let last = fit.points[fit.points.len() - 1];
        assert!((first[0] - radius).abs() < 1e-12 && first[1].abs() < 1e-12);
        assert!((last[0] + radius).abs() < 1e-12 && last[1].abs() < 1e-12);
        assert_eq!(fit.multiplicities.first(), Some(&(DEGREE + 1)));
        assert_eq!(
            fit.multiplicities.iter().sum::<usize>(),
            fit.points.len() + DEGREE + 1
        );
    }

    #[test]
    fn a_corner_is_fitted_by_halving_down_to_it() {
        let corner = |s: f64| Some([s, (s - 0.3).abs(), 0.0]);
        let fit = fit(corner, 1.0, 1e-9).expect("a corner fits");
        assert!(fit.deviation <= 0.5e-9, "{}", fit.deviation);
        assert!(
            fit.points.len() <= MAX_CONTROL_POINTS,
            "{}",
            fit.points.len()
        );
    }

    #[test]
    fn a_wavy_curve_or_a_jump_is_too_large_and_one_not_finite_is_not_evaluated() {
        let wavy = |s: f64| Some([s, libm::sin(200.0 * s), 0.0]);
        assert_eq!(fit(wavy, 1.0, 1e-9), Err(FitError::TooLarge));
        let jump = |s: f64| Some([s, if s < 0.3 { 0.0 } else { 1.0 }, 0.0]);
        assert_eq!(fit(jump, 1.0, 1e-6), Err(FitError::TooLarge));
        let broken = |s: f64| (s < 0.7).then_some([s, 0.0, 0.0]);
        assert_eq!(fit(broken, 1.0, 1e-6), Err(FitError::NotEvaluated));
    }
}
