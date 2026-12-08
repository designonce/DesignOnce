/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;
use golf_spaces::Pose;
use golf_spaces::Vector3;

use super::Curve;
use super::lsq;
use super::lsq::FitPoint;
use crate::geometry::GeometryError;
use crate::geometry::Umm;
use crate::nurbs::IndexedCurve;
use crate::nurbs::NurbsError;

/// A NURBS curve whose knots are its `u`, from zero to its span.
#[derive(Clone, Debug)]
pub struct NurbsCurve<V: Coords = Vector3> {
    curve: IndexedCurve<V>,
}

impl<V: Coords> PartialEq for NurbsCurve<V> {
    fn eq(&self, other: &Self) -> bool {
        self.curve.curve() == other.curve.curve()
    }
}

impl<V: Coords> NurbsCurve<V> {
    /// `curve` with its knots moved to start at zero. They keep their spacing, so they should
    /// already be about a millimetre per unit.
    pub fn new(curve: crate::nurbs::NurbsCurve<V>) -> Result<Self, GeometryError> {
        let (min, max) = curve.domain();
        let curve = match min == 0. {
            true => curve,
            false => curve.reparameterized(0., max - min)?,
        };
        Ok(Self {
            curve: IndexedCurve::new(curve),
        })
    }

    /// `curve` with its knots scaled to run from zero to about its length, and moved so its
    /// control points' box is centred on the origin, and the isometry that moves it back.
    pub fn standardised(
        curve: crate::nurbs::NurbsCurve<V>,
    ) -> Result<(Self, V::Isometry), GeometryError> {
        let (by_length, _) = curve.parameterized_by_length()?;
        let (centred, translation) = by_length.recentred()?;
        let back = V::Isometry::from_translation(-translation);
        Ok((
            Self {
                curve: IndexedCurve::new(centred),
            },
            back,
        ))
    }

    /// The clamped cubic with a knot at each of `breaks`, through the first and last of `points`
    /// and nearest the others in least squares, moved so its control points' box is centred on
    /// the origin; and the isometry that moves it back.
    ///
    /// `points` are each a `u` and a point, in increasing `u` from the first break to the last,
    /// with enough in each span to fix the curve there. The curve keeps their `u`, less the first
    /// break, rather than being scaled by its length: a pcurve shares its edge's `u`.
    pub fn fit_and_standardised(
        breaks: &[f64],
        points: &[(f64, V)],
    ) -> Result<(Curve<V>, V::Isometry), GeometryError> {
        let (fitted, back) = Self::fit_standardised(breaks, points)?;
        Ok((Curve::Nurbs(fitted), back))
    }

    /// [`Self::fit_and_standardised`] as a NURBS curve.
    pub(super) fn fit_standardised(
        breaks: &[f64],
        points: &[(f64, V)],
    ) -> Result<(Self, V::Isometry), GeometryError> {
        let spans = breaks.len().saturating_sub(1);
        let (Some(&first), Some(&last)) = (breaks.first(), breaks.last()) else {
            return Err(NurbsError::EmptyDomain.into());
        };
        if spans == 0 {
            return Err(NurbsError::EmptyDomain.into());
        }
        // Also rejects NaN.
        if let Some(&(t, _)) = points.iter().find(|(t, _)| !(first <= *t && *t <= last)) {
            return Err(NurbsError::ParameterOutsideDomain { t }.into());
        }
        let points = points
            .iter()
            .map(|&(t, p)| FitPoint {
                // A point on a break starts the span after it, and the last ends the last span.
                span: breaks
                    .partition_point(|&b| b <= t)
                    .saturating_sub(1)
                    .min(spans.saturating_sub(1)),
                t,
                point: p,
            })
            .collect::<Vec<_>>();
        let (centred, translation) = lsq::fit(breaks, &points)?.recentred()?;
        let back = V::Isometry::from_translation(-translation);
        Ok((Self::new(centred)?, back))
    }

    /// The curve's hierarchy, built the first time it is asked for and shared by its clones
    /// ([`crate::nurbs::IndexedCurve::hierarchy`]).
    pub fn hierarchy(&self) -> &crate::nurbs::CurveHierarchy<V> {
        self.curve.hierarchy()
    }

    /// The curve's spans' second-derivative bounds, built the first time they are needed and kept
    /// ([`crate::nurbs::IndexedCurve::span_bounds`]).
    pub fn span_bounds(&self) -> &[crate::nurbs::SpanBound] {
        self.curve.span_bounds()
    }

    /// The [`NurbsCurve`](crate::nurbs::NurbsCurve) this curve holds; its parameter is this curve's
    /// `u`.
    pub fn nurbs(&self) -> &crate::nurbs::NurbsCurve<V> {
        &self.curve
    }

    /// The span of `u`: the curve runs from zero to it.
    pub fn span(&self) -> f64 {
        self.curve.domain().1
    }

    /// The span, where the curve is closed; `None` where it is not.
    pub fn period(&self) -> Option<f64> {
        self.curve.knots().is_closed().then(|| self.span())
    }

    /// The point at `u`.
    pub fn point(&self, u: Umm) -> V {
        self.curve.point(u.0)
    }

    /// The derivative of the point by `u`, at `u`.
    pub fn tangent(&self, u: Umm) -> V {
        self.curve.derivatives::<2>(u.0)[1]
    }

    pub(super) fn project_for(
        &self,
        p: &V,
        hint: Option<Umm>,
        request: crate::nurbs::ProjectionRequest,
    ) -> Result<Umm, crate::geometry::ProjectError> {
        super::project_nurbs_for(&self.curve, p, hint.map(|h| h.0), request)
            .map(|found| Umm(found.t))
    }

    /// The parameter of the nearest point to `p`, to the larger of `tolerance` and the curve's own
    /// ([`crate::geometry::project_nurbs`]).
    pub(super) fn project(&self, p: &V, hint: Option<Umm>, tolerance: f64) -> Umm {
        Umm(crate::geometry::project_nurbs(&self.curve, p, hint.map(|h| h.0), tolerance).t)
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Vector2;

    use super::*;

    #[test]
    fn a_fine_parameter_request_searches_past_a_coarse_hint() {
        let raw = crate::nurbs::NurbsCurve::new(
            crate::nurbs::KnotVector::new(vec![0., 0., 1., 2., 3., 3.], 1, false)
                .expect("linear spans"),
            vec![
                Point2::ZERO,
                Point2::X,
                Point2::new(1., 0.01),
                Point2::new(0., 0.01),
            ],
            None,
        )
        .expect("three straight segments");
        let curve = Curve::Nurbs(NurbsCurve {
            curve: IndexedCurve::with_tolerance(raw, 0.1),
        });
        let p = Point2::new(0.5, 0.01);
        let hint = Some(Umm(0.5));
        assert_eq!(curve.project(&p, hint), Ok(Umm(0.5)));
        assert_eq!(
            curve.project_for(
                &p,
                hint,
                crate::geometry::ProjectionRequest::Parameter(1e-8)
            ),
            Ok(Umm(2.5))
        );
    }

    /// A cubic is fitted exactly by a cubic, wherever it is.
    #[test]
    fn a_cubic_far_from_the_origin_fits_itself() {
        // The middle of the control points' box.
        const EXPECTED_TRANSLATION: Vector2 = Vector2::new(1000000.5, -999999.);
        // The cubic at 1.5.
        const EXPECTED_MIDDLE: Point2 = Point2::new(1000000.9375, -999999.15625);
        let cubic = |u: f64| Point2::new(1e6 + u - u * u / 4., -1e6 + u * u * u / 4.);
        let points = (0..=20)
            .map(|i| i as f64 / 10.)
            .map(|u| (u, cubic(u)))
            .collect::<Vec<_>>();
        let (curve, isometry) =
            NurbsCurve::fit_and_standardised(&[0., 1., 2.], &points).expect("enough points");
        assert_eq!(isometry.translation, EXPECTED_TRANSLATION);
        assert_eq!(
            isometry * curve.point(crate::geometry::Umm(1.5)),
            EXPECTED_MIDDLE
        );
    }

    #[test]
    fn a_hint_that_settles_on_the_point_leaves_the_hierarchy_unbuilt() {
        const EXPECTED: Umm = Umm(0.5);
        let line = NurbsCurve::new(
            crate::nurbs::NurbsCurve::bezier(vec![Point2::ZERO, Point2::ONE]).expect("a line"),
        )
        .expect("the domain starts at zero");
        assert_eq!(
            line.project(&Point2::splat(0.5), Some(EXPECTED), 0.),
            EXPECTED
        );
        assert!(line.curve.built_hierarchy().is_none());
        assert_eq!(line.project(&Point2::new(0.5, 0.), None, 0.), Umm(0.25));
        assert!(line.curve.built_hierarchy().is_some());
    }

    #[test]
    fn a_point_outside_the_breaks_is_refused() {
        const EXPECTED: Result<(), GeometryError> =
            Err(GeometryError::Nurbs(NurbsError::ParameterOutsideDomain {
                t: 2.5,
            }));
        let points = [0., 1., 2., 2.5].map(|u| (u, Point2::new(u, 0.)));
        let fitted = NurbsCurve::fit_and_standardised(&[0., 2.], &points).map(|_| ());
        assert_eq!(fitted, EXPECTED);
    }
}
