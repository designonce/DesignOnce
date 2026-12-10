/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;
use std::sync::OnceLock;

use golf_bvh::Aabb;
use golf_spaces::Coords;
use golf_spaces::Pose;
use golf_spaces::Vector3;

use super::NURBS_LIMITS;
use super::lsq;
use crate::geometry::GeometryError;
use crate::geometry::Umm;
use crate::nurbs::CurveHierarchy;
use crate::nurbs::SpanBound;
use crate::nurbs::Spline;
use crate::nurbs::default_tolerance;

/// A NURBS curve whose knots are its `u`, from zero to its span, with what searching it needs,
/// worked out the first time it is needed and shared by its clones.
#[derive(Clone, Debug)]
pub struct NurbsCurve<V: Coords = Vector3> {
    shared: Arc<CurveData<V>>,
}

#[derive(Debug)]
struct CurveData<V: Coords> {
    spline: Spline<V>,
    control_box: Aabb<V>,
    hierarchy: OnceLock<CurveHierarchy<V>>,
    bounds: OnceLock<Vec<SpanBound>>,
    tolerance: f64,
}

impl<V: Coords> PartialEq for NurbsCurve<V> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared) || self.shared.spline == other.shared.spline
    }
}

impl<V: Coords> NurbsCurve<V> {
    /// `curve` with its knots moved to start at zero. They keep their spacing, so they should
    /// already be about a millimetre per unit.
    pub fn new(curve: Spline<V>) -> Result<Self, GeometryError> {
        let (min, max) = curve.domain();
        let curve = match min == 0. {
            true => curve,
            false => curve.reparameterized(0., max - min)?,
        };
        Ok(Self::from_spline(curve))
    }

    /// `spline`, whose knots start at zero, with the tolerance [`default_tolerance`] gives for its
    /// control points' box.
    fn from_spline(spline: Spline<V>) -> Self {
        let control_box = spline.control_box();
        let tolerance = default_tolerance(&control_box);
        Self {
            shared: Arc::new(CurveData {
                spline,
                control_box,
                hierarchy: OnceLock::new(),
                bounds: OnceLock::new(),
                tolerance,
            }),
        }
    }

    /// `spline`, whose knots start at zero, with `tolerance` in place of the default.
    #[cfg(test)]
    fn with_tolerance(spline: Spline<V>, tolerance: f64) -> Self {
        let mut curve = Self::from_spline(spline);
        Arc::get_mut(&mut curve.shared)
            .expect("nothing else holds the data of a curve just made")
            .tolerance = tolerance;
        curve
    }

    /// `curve` with its knots scaled to run from zero to about its length, and moved so its
    /// control points' box is centred on the origin, and the isometry that moves it back.
    pub fn standardised(curve: Spline<V>) -> Result<(Self, V::Isometry), GeometryError> {
        let (by_length, _) = curve.parameterized_by_length()?;
        let (centred, translation) = by_length.recentred()?;
        let back = V::Isometry::from_translation(-translation);
        Ok((Self::from_spline(centred), back))
    }

    /// The clamped cubic with a knot at each of `breaks`, through the first and last of `points`
    /// and nearest the others in least squares, moved so its control points' box is centred on
    /// the origin; and the isometry that moves it back.
    ///
    /// `points` are each a `u` and a point, in increasing `u` from the first break to the last,
    /// with enough in each span to fix the curve there. The curve keeps their `u`, less the first
    /// break, rather than being scaled by its length: a pcurve shares its edge's `u`.
    ///
    /// # Errors
    ///
    /// - [`GeometryError::EmptyDomain`] for fewer than two breaks, no points, or a first break
    ///   equal to the last.
    /// - [`GeometryError::ParameterOutsideDomain`] for a `u` outside the breaks, which every `u` is
    ///   where the first or last break is NaN.
    /// - [`GeometryError::KnotNotFinite`] for a break that is infinite, or NaN between the first
    ///   and last.
    /// - [`GeometryError::KnotOutOfRange`] for a break outside the first and last, and
    ///   [`GeometryError::KnotsDecrease`] for one below the break before it.
    /// - [`GeometryError::ControlPointNotFinite`] where the points do not fix a finite curve, or
    ///   its control points' box is too far out to centre.
    pub fn fit_and_standardised(
        breaks: &[f64],
        points: &[(f64, V)],
    ) -> Result<(Self, V::Isometry), GeometryError> {
        let (centred, translation) = lsq::fit(breaks, points)?.recentred()?;
        let back = V::Isometry::from_translation(-translation);
        Ok((Self::new(centred)?, back))
    }

    /// The curve's leaves cut to [`NURBS_LIMITS`], with a BVH of their boxes, built the first
    /// time they are asked for and shared by its clones.
    pub fn hierarchy(&self) -> &CurveHierarchy<V> {
        self.shared
            .hierarchy
            .get_or_init(|| CurveHierarchy::new(self.spline().chord_leaves(&NURBS_LIMITS), true))
    }

    /// The curve's [`Spline::second_bounds`], built the first time they are asked for and shared
    /// by its clones.
    pub fn span_bounds(&self) -> &[SpanBound] {
        self.shared
            .bounds
            .get_or_init(|| self.spline().second_bounds())
    }

    /// The bound of the span that holds `u`: the first that ends at or after it, or the last.
    pub(crate) fn span_bound(&self, u: f64) -> Option<&SpanBound> {
        let spans = self.span_bounds();
        let span = spans
            .partition_point(|s| s.domain.1 < u)
            .min(spans.len().saturating_sub(1));
        spans.get(span)
    }

    /// The greatest second-derivative bound of the spans that touch `lo..=hi`; zero where none
    /// does.
    pub(crate) fn second_most(&self, lo: f64, hi: f64) -> f64 {
        self.span_bounds()
            .iter()
            .filter(|s| s.domain.0 <= hi && s.domain.1 >= lo)
            .map(|s| s.bound)
            .fold(0., f64::max)
    }

    /// The box around the control points, which holds the whole curve. Worked out once, when
    /// this is made.
    pub(crate) fn control_box(&self) -> Aabb<V> {
        self.shared.control_box
    }

    /// How near a projection onto the curve comes to the nearest point, and how near the curve a
    /// point on it is, in the curve's units: 1e-11 of the size of the control points' box, or
    /// [`DEFAULT_TOLERANCE`](crate::nurbs::DEFAULT_TOLERANCE) for a box of no size.
    pub fn tolerance(&self) -> f64 {
        self.shared.tolerance
    }

    /// The [`Spline`] this curve holds; its parameter is this curve's `u`.
    pub fn spline(&self) -> &Spline<V> {
        &self.shared.spline
    }

    /// The span of `u`: the curve runs from zero to it.
    pub fn span(&self) -> f64 {
        self.spline().domain().1
    }

    /// The span, where the curve is closed; `None` where it is not.
    pub fn period(&self) -> Option<f64> {
        self.spline().knots().is_closed().then(|| self.span())
    }

    /// The point at `u`.
    pub fn point(&self, u: Umm) -> V {
        self.spline().point(u.0)
    }

    /// The derivative of the point by `u`, at `u`.
    pub fn tangent(&self, u: Umm) -> V {
        self.spline().derivatives::<2>(u.0)[1]
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Vector2;

    use super::*;
    use crate::geometry::Curve;

    #[test]
    fn a_fine_parameter_request_searches_past_a_coarse_hint() {
        let raw = Spline::new(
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
        let curve = Curve::Nurbs(NurbsCurve::with_tolerance(raw, 0.1));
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
        let line =
            NurbsCurve::new(Spline::bezier(vec![Point2::ZERO, Point2::ONE]).expect("a line"))
                .expect("the domain starts at zero");
        assert_eq!(
            line.project(&Point2::splat(0.5), Some(EXPECTED), 0.),
            EXPECTED
        );
        assert!(line.shared.hierarchy.get().is_none());
        assert_eq!(line.project(&Point2::new(0.5, 0.), None, 0.), Umm(0.25));
        assert!(line.shared.hierarchy.get().is_some());
    }

    #[test]
    fn clones_share_preparation_built_before_or_after_cloning() {
        let curve = NurbsCurve::new(
            Spline::bezier(vec![Point2::new(0., 0.), Point2::new(1., 1.)]).expect("two points"),
        )
        .expect("the domain starts at zero");
        let before = curve.clone();
        assert!(curve.shared.hierarchy.get().is_none() && curve.shared.bounds.get().is_none());
        let leaves = curve.hierarchy().leaves().len();
        assert!(curve.shared.hierarchy.get().is_some());
        assert_eq!(curve.span_bounds(), curve.spline().second_bounds());
        assert_eq!(curve.control_box(), curve.spline().control_box());
        [before, curve.clone()].into_iter().for_each(|other| {
            assert!(std::ptr::eq(curve.spline(), other.spline()));
            assert!(std::ptr::eq(curve.hierarchy(), other.hierarchy()));
            assert!(std::ptr::eq(curve.span_bounds(), other.span_bounds()));
            assert_eq!(other.hierarchy().leaves().len(), leaves);
        });
    }

    #[test]
    fn a_point_outside_the_breaks_is_refused() {
        const EXPECTED: Result<(), GeometryError> =
            Err(GeometryError::ParameterOutsideDomain { t: 2.5 });
        let points = [0., 1., 2., 2.5].map(|u| (u, Point2::new(u, 0.)));
        let fitted = NurbsCurve::fit_and_standardised(&[0., 2.], &points).map(|_| ());
        assert_eq!(fitted, EXPECTED);
    }
}
