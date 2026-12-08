/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::array::from_fn;

use golf_spaces::Coords;
use itertools::Itertools;

use super::NurbsCurve;
use crate::geometry::GeometryError;
use crate::geometry::Umm;

/// The spans an approximation starts with.
const FIRST_SPANS: usize = 8;
/// The most spans an approximation may have: none is shorter than its range over this.
pub const MOST_APPROXIMATION_SPANS: usize = 1 << 16;
/// Points fitted in each span of an approximation.
const POINTS_PER_SPAN: usize = 6;
/// Where between two fitted points an approximation is checked, as shares of the step.
const CHECKED: [f64; 3] = [0.25, 0.5, 0.75];
/// The share of the tolerance an approximation is within where it is checked, which keeps a fit
/// of a smooth curve within the tolerance between the checks.
const CHECKED_SHARE: f64 = 0.5;

/// A clamped cubic B-spline fitted to a curve by [`NurbsCurve::approximate`].
#[derive(Clone, Debug)]
pub struct Approximation<V: Coords> {
    /// The fit, its `u` the curve's less `start`, moved so its control points' box is centred on
    /// the origin.
    pub curve: NurbsCurve<V>,
    /// Moves `curve` back to the curve.
    pub isometry: V::Isometry,
    /// The curve's `u` at the start of `curve`.
    pub start: Umm,
    /// The furthest the fit was found from the curve where it was checked.
    pub error: f64,
}

impl<V: Coords> Approximation<V> {
    /// The fit's point at the curve's `u`.
    pub fn point(&self, u: Umm) -> V {
        self.isometry * self.curve.point(Umm(u.0 - self.start.0))
    }
}

impl<V: Coords> NurbsCurve<V> {
    /// A clamped cubic B-spline through `curve`'s points at the ends of `range`, whose point at
    /// each `u` is within half of `tolerance` of `curve(u)` at the fitted points and at the
    /// quarters and middle of each step between them.
    ///
    /// It starts with eight equal spans and halves each span where it is not within that, until it
    /// is. A span that would need to be shorter than the range over [`MOST_APPROXIMATION_SPANS`] is
    /// [`Approximation`](GeometryError::Approximation), and a point that is not finite where the
    /// curve is fitted or checked is [`NotFinite`](GeometryError::NotFinite).
    pub fn approximate(
        curve: impl Fn(Umm) -> V,
        (from, to): (Umm, Umm),
        tolerance: f64,
    ) -> Result<Approximation<V>, GeometryError> {
        if !(from.0.is_finite() && to.0.is_finite() && from.0 < to.0) {
            return Err(GeometryError::ParameterRange {
                from: from.0,
                to: to.0,
                span: to.0 - from.0,
            });
        }
        if !(tolerance.is_finite() && tolerance > 0.) {
            return Err(GeometryError::Tolerance(tolerance));
        }
        let deepest = (MOST_APPROXIMATION_SPANS / FIRST_SPANS).ilog2();
        // The last point and break are the range's end exactly, so the fit's domain covers
        // every point.
        let part = |k: usize| match k == FIRST_SPANS {
            true => to.0,
            false => from.0 + (to.0 - from.0) * k as f64 / FIRST_SPANS as f64,
        };
        let end = (to.0, curve(to));
        if !finite(end.1) {
            return Err(GeometryError::NotFinite);
        }
        let mut spans = (0..FIRST_SPANS)
            .map(|k| Span::new(&curve, part(k), part(k + 1), 0))
            .collect::<Result<Vec<_>, _>>()?;
        loop {
            let breaks = spans.iter().map(|s| s.from).chain([to.0]).collect_vec();
            let points = spans
                .iter()
                .flat_map(|s| s.fitted)
                .chain([end])
                .collect_vec();
            let (fitted, isometry) = NurbsCurve::fit_standardised(&breaks, &points)?;
            let fit = Approximation {
                curve: fitted,
                isometry,
                start: from,
                error: 0.,
            };
            let errors = spans
                .iter()
                .map(|s| {
                    s.fitted
                        .iter()
                        .chain(&s.checked)
                        .try_fold(0f64, |worst, &(u, p)| {
                            let error = (fit.point(Umm(u)) - p).length();
                            match error.is_finite() {
                                true => Ok(worst.max(error)),
                                false => Err(GeometryError::NotFinite),
                            }
                        })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let over = |error: f64| error > CHECKED_SHARE * tolerance;
            if !errors.iter().copied().any(over) {
                let error = errors.into_iter().fold(0., f64::max);
                return Ok(Approximation { error, ..fit });
            }
            let mut halved = Vec::with_capacity(2 * spans.len());
            for (span, error) in spans.into_iter().zip(errors) {
                if !over(error) {
                    halved.push(span);
                } else if span.depth < deepest {
                    halved.extend(span.halves(&curve)?);
                } else {
                    return Err(GeometryError::Approximation(tolerance));
                }
            }
            spans = halved;
        }
    }
}

/// One knot interval of an approximation, with the curve's points where it is fitted and
/// checked.
struct Span<V: Coords> {
    from: f64,
    to: f64,
    /// How many times a first span was halved to make it.
    depth: u32,
    /// The curve at the interval's start and the steps after it, but not at its end.
    fitted: [(f64, V); POINTS_PER_SPAN],
    /// The curve at the quarters and middle of each step.
    checked: [(f64, V); POINTS_PER_SPAN * CHECKED.len()],
}

impl<V: Coords> Span<V> {
    fn new(
        curve: &impl Fn(Umm) -> V,
        from: f64,
        to: f64,
        depth: u32,
    ) -> Result<Self, GeometryError> {
        let at = |k: usize| match k == POINTS_PER_SPAN {
            true => to,
            false => from + (to - from) * k as f64 / POINTS_PER_SPAN as f64,
        };
        let fitted: [(f64, V); POINTS_PER_SPAN] = from_fn(|k| (at(k), curve(Umm(at(k)))));
        if fitted.iter().any(|(_, p)| !finite(*p)) {
            return Err(GeometryError::NotFinite);
        }
        let checked = from_fn(|i| {
            let k = i / CHECKED.len();
            let u = at(k) + (at(k + 1) - at(k)) * CHECKED[i % CHECKED.len()];
            (u, curve(Umm(u)))
        });
        Ok(Self {
            from,
            to,
            depth,
            fitted,
            checked,
        })
    }

    fn halves(&self, curve: &impl Fn(Umm) -> V) -> Result<[Self; 2], GeometryError> {
        let middle = 0.5 * (self.from + self.to);
        Ok([
            Self::new(curve, self.from, middle, self.depth + 1)?,
            Self::new(curve, middle, self.to, self.depth + 1)?,
        ])
    }
}

fn finite<V: Coords>(p: V) -> bool {
    (0..V::DIM).all(|k| p[k].is_finite())
}

#[cfg(test)]
mod tests {
    use golf_spaces::Vector3;

    use super::*;

    #[test]
    fn a_curve_not_finite_where_it_is_checked_is_refused() {
        let count = FIRST_SPANS * POINTS_PER_SPAN;
        // The middle of the first step between fitted points, where the fit is checked.
        let middle = (1. / count as f64) * CHECKED[1];
        let curve = |u: Umm| match u.0 == middle {
            true => Vector3::new(f64::NAN, 0., 0.),
            false => Vector3::new(u.0, 0., 0.),
        };
        assert!(matches!(
            NurbsCurve::approximate(curve, (Umm(0.), Umm(1.)), 1e-6),
            Err(GeometryError::NotFinite)
        ));
    }

    /// The spans of the fit with equal spans, from eight doubling, within half of `tolerance` of
    /// `curve` at the same points as `NurbsCurve::approximate` checks.
    fn equal_spans(
        curve: impl Fn(Umm) -> Vector3,
        (from, to): (f64, f64),
        tolerance: f64,
    ) -> usize {
        let mut count = FIRST_SPANS;
        loop {
            let spans = (0..count)
                .map(|k| {
                    let at = |k: usize| from + (to - from) * k as f64 / count as f64;
                    Span::new(&curve, at(k), at(k + 1), 0).expect("the curve is finite")
                })
                .collect_vec();
            let breaks = spans.iter().map(|s| s.from).chain([to]).collect_vec();
            let points = spans
                .iter()
                .flat_map(|s| s.fitted)
                .chain([(to, curve(Umm(to)))])
                .collect_vec();
            let (fit, isometry) =
                NurbsCurve::fit_standardised(&breaks, &points).expect("the points fit");
            let within = spans
                .iter()
                .flat_map(|s| s.fitted.iter().chain(&s.checked))
                .all(|&(u, p)| {
                    (isometry * fit.point(Umm(u - from)) - p).length() <= CHECKED_SHARE * tolerance
                });
            if within {
                return count;
            }
            count *= 2;
        }
    }

    #[test]
    fn a_curve_with_one_tight_bend_is_halved_only_near_it() {
        /// How far the curve's bend is from a corner.
        const BEND: f64 = 1e-3;
        const TOLERANCE: f64 = 1e-5;
        /// Points checked in each span of the fit, many more than it checks.
        const SAMPLES: usize = 64;
        let curve = |u: Umm| Vector3::new(u.0, (u.0 * u.0 + BEND * BEND).sqrt(), 0.);
        let range = (Umm(-1.), Umm(1.));
        let fit = NurbsCurve::approximate(curve, range, TOLERANCE).expect("a smooth curve fits");
        let breaks = fit
            .curve
            .nurbs()
            .knots()
            .knots()
            .iter()
            .copied()
            .dedup()
            .collect_vec();
        assert_eq!(breaks.len() - 1, 120);
        assert_eq!(equal_spans(curve, (-1., 1.), TOLERANCE), 2048);
        let furthest = breaks
            .iter()
            .tuple_windows()
            .flat_map(|(&a, &b)| {
                (0..SAMPLES).map(move |k| Umm(range.0.0 + a + (b - a) * k as f64 / SAMPLES as f64))
            })
            .map(|u| (fit.point(u) - curve(u)).length())
            .fold(0., f64::max);
        assert!(furthest <= TOLERANCE, "{furthest} past {TOLERANCE}");
    }
}
