/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_bvh::Aabb;
use golf_spaces::Coords;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::error::GeometryError;
use crate::nurbs::Homogeneous;
use crate::nurbs::KnotVector;
use crate::nurbs::bezier;
use crate::nurbs::knots::BINOMIAL;

/// A NURBS curve in `D` dimensions.
#[derive(Clone, Debug, PartialEq)]
pub struct Spline<V: Coords = Vector3> {
    knots: KnotVector,
    points: Vec<Homogeneous<V>>,
    /// False when every weight is one.
    rational: bool,
}

/// One Bézier piece of a curve, over the part of the curve's domain it covers.
#[derive(Clone, Debug, PartialEq)]
pub struct BezierSegment<V: Coords> {
    /// The parameters of the curve the piece covers, from start to end.
    pub domain: (f64, f64),
    /// The piece's control points, one more than the curve's degree.
    pub points: Vec<Homogeneous<V>>,
}

impl<V: Coords> Spline<V> {
    /// A curve through `points`, which are not multiplied by their weights.
    pub fn new(
        knots: KnotVector,
        points: Vec<V>,
        weights: Option<Vec<f64>>,
    ) -> Result<Self, GeometryError> {
        let points = crate::nurbs::homogeneous_points(points, weights)?;
        Self::from_homogeneous(knots, points)
    }

    /// A curve through the homogeneous `points`. Where every weight is the same, the points are
    /// divided by it, which leaves the shape alone, and the curve is not rational.
    pub fn from_homogeneous(
        knots: KnotVector,
        points: Vec<Homogeneous<V>>,
    ) -> Result<Self, GeometryError> {
        crate::nurbs::check_count(knots.control_point_count(), points.len())?;
        crate::nurbs::check_points(&points)?;
        Ok(Self::from_valid(knots, points))
    }

    /// A single Bézier span over `[0, 1]`, of degree one less than the number of points.
    pub fn bezier(points: Vec<V>) -> Result<Self, GeometryError> {
        let knots = KnotVector::bezier(points.len().saturating_sub(1))?;
        Self::new(knots, points, None)
    }

    /// The arc `centre + axes[0] cos θ + axes[1] sin θ` from `θ = from` to `θ = to`, as a rational
    /// quadratic in pieces of at most a quarter turn, each with its middle control point where its
    /// end tangents meet. Its knots run from 0 to the number of pieces, one per piece; `closed`
    /// makes the knot vector closed, for a whole turn.
    pub fn arc(
        centre: V,
        axes: [V; 2],
        from: f64,
        to: f64,
        closed: bool,
    ) -> Result<Self, GeometryError> {
        let pieces = ((to - from).abs() / core::f64::consts::FRAC_PI_2)
            .ceil()
            .max(1.) as usize;
        let step = (to - from) / pieces as f64;
        let toward = |angle: f64| axes[0] * real::cos(angle) + axes[1] * real::sin(angle);
        let weight = real::cos(step / 2.);
        let mut points = vec![Homogeneous::new(centre + toward(from), 1.)];
        let mut knots = vec![0.; 3];
        for i in 0..pieces {
            let (a, b) = (from + step * i as f64, from + step * (i + 1) as f64);
            points.push(Homogeneous::new(
                centre + toward((a + b) / 2.) * (1. / weight),
                weight,
            ));
            points.push(Homogeneous::new(centre + toward(b), 1.));
            let knot = (i + 1) as f64;
            let count = if i + 1 == pieces { 3 } else { 2 };
            knots.extend(std::iter::repeat_n(knot, count));
        }
        Self::from_homogeneous(KnotVector::new(knots, 2, closed)?, points)
    }

    /// The caller guarantees one point per control point, each with a finite positive weight.
    pub(in crate::nurbs) fn from_valid(knots: KnotVector, mut points: Vec<Homogeneous<V>>) -> Self {
        let rational = crate::nurbs::normalize_weights(&mut points);
        Self {
            knots,
            points,
            rational,
        }
    }

    /// The knots, which also give the degree and the domain.
    pub fn knots(&self) -> &KnotVector {
        &self.knots
    }

    /// The polynomial degree of each span, from 1 to [`MAX_DEGREE`](crate::nurbs::MAX_DEGREE).
    pub fn degree(&self) -> usize {
        self.knots.degree()
    }

    /// The first and last parameters of the curve, as [`KnotVector::domain`] gives them.
    pub fn domain(&self) -> (f64, f64) {
        self.knots.domain()
    }

    /// Whether the weights differ. When they are all equal they are stored as one, and the curve
    /// is a polynomial.
    pub fn is_rational(&self) -> bool {
        self.rational
    }

    /// The control points with their weights, in order.
    pub fn homogeneous(&self) -> &[Homogeneous<V>] {
        &self.points
    }

    /// The control points, not multiplied by their weights, in order.
    pub fn control_points(&self) -> impl ExactSizeIterator<Item = V> + '_ {
        self.points.iter().map(Homogeneous::point)
    }

    /// The box around the control points, which holds the whole curve.
    pub fn control_box(&self) -> Aabb<V> {
        Aabb::around(self.control_points())
    }

    /// The curve with each control point moved by `f`, keeping its weight;
    /// [`GeometryError::ControlPointNotFinite`] where a moved point is not finite.
    pub fn mapped<W: Coords>(&self, f: impl Fn(V) -> W) -> Result<Spline<W>, GeometryError> {
        let points = self
            .points
            .iter()
            .map(|h| Homogeneous::new(f(h.point()), h.weight))
            .collect();
        Spline::from_homogeneous(self.knots.clone(), points)
    }

    /// The curve moved by `offset`.
    pub fn translated(&self, offset: &V) -> Result<Self, GeometryError> {
        let points = self
            .points
            .iter()
            .map(|h| Homogeneous {
                weighted: h.weighted + *offset * h.weight,
                weight: h.weight,
            })
            .collect();
        Self::from_homogeneous(self.knots.clone(), points)
    }

    /// The curve scaled by `factor` about the origin.
    pub fn scaled(&self, factor: f64) -> Result<Self, GeometryError> {
        let points = self
            .points
            .iter()
            .map(|h| Homogeneous {
                weighted: h.weighted * factor,
                weight: h.weight,
            })
            .collect();
        Self::from_homogeneous(self.knots.clone(), points)
    }

    /// The point at `t`, which is first wrapped or clamped into the domain.
    pub fn point(&self, t: f64) -> V {
        let t = self.knots.constrain(t);
        let span = self.knots.span(t);
        let basis = self.knots.basis(span, t);
        let points = &self.points[span - self.degree()..=span];
        let sum = points
            .iter()
            .zip(&basis)
            .fold(Homogeneous::zero(), |sum, (point, n)| sum + *point * *n);
        if self.rational {
            sum.point()
        } else {
            sum.weighted
        }
    }

    /// The point and its first `COUNT - 1` derivatives at `t`, which is first wrapped or clamped
    /// into the domain.
    pub fn derivatives<const COUNT: usize>(&self, t: f64) -> [V; COUNT] {
        self.derivatives_from_left(t, false)
    }

    /// [`Self::derivatives`], taken from the span to the left of an interior knot where `left` is
    /// set. At the domain's ends both use the span of non-zero width inside the domain.
    pub fn derivatives_from_left<const COUNT: usize>(&self, t: f64, left: bool) -> [V; COUNT] {
        let t = self.knots.constrain(t);
        let span = match left {
            true => self.knots.span_from_left(t),
            false => self.knots.span(t),
        };
        let ders = self.knots.basis_derivatives::<COUNT>(span, t);
        let points = &self.points[span - self.degree()..=span];
        let homogeneous: [Homogeneous<V>; COUNT] = std::array::from_fn(|k| {
            points
                .iter()
                .zip(&ders[k])
                .fold(Homogeneous::zero(), |sum, (point, n)| sum + *point * *n)
        });
        if !self.rational {
            return homogeneous.map(|h| h.weighted);
        }

        let mut ders = [V::ZERO; COUNT];
        for k in 0..COUNT {
            let mut v = homogeneous[k].weighted;
            for i in 1..=k {
                v -= ders[k - i] * (BINOMIAL[k][i] * homogeneous[i].weight);
            }
            ders[k] = v / homogeneous[0].weight;
        }
        ders
    }

    /// The curve split into Bézier pieces at its knots.
    pub fn bezier_segments(&self) -> Vec<BezierSegment<V>> {
        let mut segments = Vec::new();
        bezier::decompose(
            self.knots.knots(),
            self.degree(),
            &self.points,
            1,
            |domain, points| {
                segments.push(BezierSegment {
                    domain,
                    points: points.to_vec(),
                });
            },
        );
        segments
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Vector2;

    use super::*;

    /// A quarter of the unit circle, from (1, 0) to (0, 1).
    fn quarter_circle() -> Spline<Vector2> {
        Spline::new(
            KnotVector::bezier(2).expect("valid"),
            vec![
                Point2::new(1., 0.),
                Point2::new(1., 1.),
                Point2::new(0., 1.),
            ],
            Some(vec![1., std::f64::consts::FRAC_1_SQRT_2, 1.]),
        )
        .expect("a rational quadratic Bézier is valid")
    }

    #[test]
    fn a_rational_quarter_circle() {
        let circle = quarter_circle();
        assert!(circle.is_rational());
        assert_eq!(circle.point(0.), Point2::new(1., 0.));
        assert_eq!(circle.point(1.), Point2::new(0., 1.));
        assert_eq!(
            circle.point(0.5),
            Point2::new(0.7071067811865475, 0.7071067811865475)
        );
    }

    #[test]
    fn rational_derivatives() {
        let [point, first, second] = quarter_circle().derivatives::<3>(0.);
        assert_eq!(point, Vector2::new(1., 0.));
        assert_eq!(first, Vector2::new(0., core::f64::consts::SQRT_2));
        assert_eq!(second, Vector2::new(-2., 0.8284271247461898));
    }

    #[test]
    fn equal_weights_are_not_rational() {
        let curve = Spline::new(
            KnotVector::bezier(1).expect("valid"),
            vec![Point2::new(0., 0.), Point2::new(2., 0.)],
            Some(vec![3., 3.]),
        )
        .expect("valid");
        assert!(!curve.is_rational());
        assert_eq!(curve.point(0.25), Point2::new(0.5, 0.));
    }

    #[test]
    fn bezier_segments_of_a_quadratic() {
        let curve = Spline::new(
            KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false).expect("valid"),
            vec![
                Point2::new(0., 0.),
                Point2::new(1., 1.),
                Point2::new(2., 1.),
                Point2::new(3., 0.),
            ],
            None,
        )
        .expect("valid");
        let segments = curve
            .bezier_segments()
            .into_iter()
            .map(|segment| {
                let points = segment.points.iter().map(Homogeneous::point).collect();
                (segment.domain, points)
            })
            .collect::<Vec<(_, Vec<_>)>>();
        assert_eq!(
            segments,
            vec![
                (
                    (0., 1.),
                    vec![
                        Point2::new(0., 0.),
                        Point2::new(1., 1.),
                        Point2::new(1.5, 1.)
                    ]
                ),
                (
                    (1., 2.),
                    vec![
                        Point2::new(1.5, 1.),
                        Point2::new(2., 1.),
                        Point2::new(3., 0.)
                    ]
                ),
            ]
        );
    }

    #[test]
    fn a_curve_moved_by_a_nan_offset_is_refused() {
        assert_eq!(
            quarter_circle().translated(&Point2::new(f64::NAN, 0.)),
            Err(GeometryError::ControlPointNotFinite { index: 0 })
        );
    }

    #[test]
    fn wrong_counts_are_refused() {
        let knots = KnotVector::bezier(2).expect("valid");
        assert_eq!(
            Spline::new(knots.clone(), vec![Point2::new(0., 0.); 2], None),
            Err(GeometryError::ControlPointCount {
                expected: 3,
                got: 2
            })
        );
        assert_eq!(
            Spline::new(
                knots.clone(),
                vec![Point2::new(0., 0.); 3],
                Some(vec![1.; 2])
            ),
            Err(GeometryError::WeightCount {
                expected: 3,
                got: 2
            })
        );
        assert_eq!(
            Spline::new(
                knots.clone(),
                vec![Point2::new(0., 0.); 3],
                Some(vec![1., 0., 1.])
            ),
            Err(GeometryError::Weight {
                index: 1,
                weight: 0.
            })
        );
        assert_eq!(
            Spline::new(
                knots,
                vec![
                    Point2::new(0., 0.),
                    Point2::new(f64::NAN, 0.),
                    Point2::new(0., 0.)
                ],
                None
            ),
            Err(GeometryError::ControlPointNotFinite { index: 1 })
        );
        assert_eq!(
            Spline::new(
                KnotVector::bezier(1).expect("valid"),
                vec![Point2::new(1., 2.); 2],
                Some(vec![1., f64::INFINITY])
            ),
            Err(GeometryError::Weight {
                index: 1,
                weight: f64::INFINITY
            })
        );
    }
}
