/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::nurbs::KnotVector;
use golf_core::nurbs::MAX_DEGREE;
use golf_core::nurbs::NurbsCurve;
use golf_spaces::Coords;

use crate::ErrorKind;
use crate::ModelError;
use crate::Result;
use crate::sketch::JOIN;

/// How a spline's parameters are spaced where its points are given without them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Spacing {
    /// One apart.
    Uniform,
    /// The distance from each point to the next.
    #[default]
    ChordLength,
    /// The square root of the distance from each point to the next.
    Centripetal,
}

/// Where a spline's knots go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Knots {
    /// One knot at each parameter between the first and last, which needs one end derivative
    /// fewer than the degree.
    #[default]
    AtParameters,
    /// Each knot between the ends the mean of `degree` parameters in a row, an end derivative
    /// counting as one more parameter at its end.
    Averaged,
}

/// What a spline does at one of its ends.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum EndCondition<V> {
    /// No condition on the end's derivative.
    #[default]
    Free,
    /// This derivative, with respect to the parameters.
    Derivative(V),
    /// The derivative of the polynomial through the `degree + 1` points nearest the end at their
    /// parameters, or through all the points where there are fewer.
    Estimated,
}

/// The points and settings of a spline through points, which [`build`](Self::build) makes. It
/// starts cubic, with chord-length parameters, knots at the parameters and free ends.
#[derive(Clone, Debug, PartialEq)]
pub struct SplineBuilder<V> {
    /// Each point, with its parameter where one is given.
    points: Vec<(V, Option<f64>)>,
    degree: usize,
    spacing: Spacing,
    knots: Knots,
    ends: [EndCondition<V>; 2],
}

impl<V: Coords> Default for SplineBuilder<V> {
    fn default() -> Self {
        Self {
            points: Vec::new(),
            degree: 3,
            spacing: Spacing::default(),
            knots: Knots::default(),
            ends: [EndCondition::Free; 2],
        }
    }
}

impl<V: Coords> SplineBuilder<V> {
    /// A builder with no points, of degree 3, with chord-length parameters, knots at the parameters
    /// and free ends.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `point` after the others.
    pub fn point(mut self, point: V) -> Self {
        self.points.push((point, None));
        self
    }

    /// Adds `points` after the others, in order.
    pub fn points(mut self, points: impl IntoIterator<Item = V>) -> Self {
        self.points.extend(points.into_iter().map(|p| (p, None)));
        self
    }

    /// Adds `point` at `parameter`. Either every point has a parameter or none has.
    pub fn point_at(mut self, point: V, parameter: f64) -> Self {
        self.points.push((point, Some(parameter)));
        self
    }

    /// Sets the spline's degree.
    pub fn degree(mut self, degree: usize) -> Self {
        self.degree = degree;
        self
    }

    /// Sets how the points' parameters are spaced where none are given.
    pub fn spacing(mut self, spacing: Spacing) -> Self {
        self.spacing = spacing;
        self
    }

    /// Sets how the knots are placed.
    pub fn knots(mut self, knots: Knots) -> Self {
        self.knots = knots;
        self
    }

    /// Sets what the spline does at its start.
    pub fn start(mut self, condition: EndCondition<V>) -> Self {
        self.ends[0] = condition;
        self
    }

    /// Sets what the spline does at its end.
    pub fn end(mut self, condition: EndCondition<V>) -> Self {
        self.ends[1] = condition;
        self
    }

    /// The parameter of each point: those given, or else spaced from the first at zero. Fewer
    /// than two points, points that are not finite, a point within the join distance of the one
    /// before, and given parameters that do not increase are refused.
    pub fn parameters(&self) -> Result<Vec<f64>> {
        let points = self.points.iter().map(|(p, _)| *p).collect::<Vec<_>>();
        if points.len() < 2 {
            return Err(ModelError::invalid(
                "spline",
                "a spline needs two or more points",
            ));
        }
        if points.iter().any(|p| !p.is_finite()) {
            return Err(ModelError::invalid("spline", "a point is not finite"));
        }
        if points.windows(2).any(|w| w[0].distance(w[1]) <= JOIN) {
            return Err(ModelError::invalid(
                "spline",
                "a point is within the join distance of the one before",
            ));
        }
        let given = self
            .points
            .iter()
            .filter_map(|(_, t)| *t)
            .collect::<Vec<_>>();
        if given.len() == points.len() {
            if given.iter().any(|t| !t.is_finite()) || given.windows(2).any(|w| w[1] <= w[0]) {
                return Err(ModelError::invalid(
                    "spline",
                    "the parameters must be finite and increase",
                ));
            }
            return Ok(given);
        }
        if !given.is_empty() {
            return Err(ModelError::invalid(
                "spline",
                "give a parameter for every point or for none",
            ));
        }
        let steps = points.windows(2).map(|w| match self.spacing {
            Spacing::Uniform => 1.,
            Spacing::ChordLength => w[0].distance(w[1]),
            Spacing::Centripetal => w[0].distance(w[1]).sqrt(),
        });
        Ok(core::iter::once(0.)
            .chain(steps.scan(0., |t, step| {
                *t += step;
                Some(*t)
            }))
            .collect())
    }

    /// The spline through the points at their parameters, with the end conditions asked for.
    /// Settings that do not fix one curve are refused.
    pub fn build(&self) -> Result<NurbsCurve<V>> {
        let parameters = self.parameters()?;
        let points = self.points.iter().map(|(p, _)| *p).collect::<Vec<_>>();
        let degree = self.degree;
        if degree == 0 || degree > MAX_DEGREE {
            return Err(ModelError::invalid(
                "spline",
                format!("the degree must be from 1 to {MAX_DEGREE}"),
            ));
        }
        let nearest = (degree + 1).min(points.len());
        let ends = [
            (&parameters[..nearest], &points[..nearest], parameters[0]),
            (
                &parameters[parameters.len() - nearest..],
                &points[points.len() - nearest..],
                parameters[parameters.len() - 1],
            ),
        ];
        let derivatives = [0, 1].map(|end| match self.ends[end] {
            EndCondition::Free => Ok(None),
            EndCondition::Derivative(d) if d.is_finite() => Ok(Some(d)),
            EndCondition::Derivative(_) => Err(ModelError::invalid(
                "spline",
                "an end derivative is not finite",
            )),
            EndCondition::Estimated => {
                let (ts, ps, at) = ends[end];
                Ok(Some(polynomial_slope(ts, ps, at)))
            }
        });
        let [start, end] = derivatives;
        let derivatives = [start?, end?];
        let conditions = derivatives.iter().flatten().count();
        let failed = |e: golf_core::nurbs::NurbsError| {
            ModelError::new(ErrorKind::Failed, "spline", e.to_string())
        };
        let curve = match self.knots {
            Knots::Averaged => {
                if points.len() + conditions <= degree {
                    return Err(ModelError::invalid(
                        "spline",
                        format!("a spline of degree {degree} needs more points"),
                    ));
                }
                NurbsCurve::interpolate(&parameters, &points, degree, derivatives)
            }
            Knots::AtParameters => {
                if conditions + 1 != degree {
                    return Err(ModelError::invalid(
                        "spline",
                        format!(
                            "knots at the parameters of a spline of degree {degree} need {} end \
                             derivatives",
                            degree - 1
                        ),
                    ));
                }
                let (first, last) = (parameters[0], parameters[parameters.len() - 1]);
                let knots = KnotVector::new(
                    core::iter::repeat_n(first, degree)
                        .chain(parameters.iter().copied())
                        .chain(core::iter::repeat_n(last, degree))
                        .collect(),
                    degree,
                    false,
                )
                .map_err(failed)?;
                NurbsCurve::interpolate_on(knots, &parameters, &points, derivatives)
            }
        }
        .map_err(failed)?;
        if parameters
            .into_iter()
            .zip(points)
            .any(|(t, p)| curve.point(t).distance(p) > JOIN)
        {
            return Err(ModelError::invalid(
                "spline",
                "the curve misses an interpolation point by more than the join distance",
            ));
        }
        Ok(curve)
    }
}

/// The derivative at `at` of the polynomial through each of `points` at its parameter.
fn polynomial_slope<V: Coords>(parameters: &[f64], points: &[V], at: f64) -> V {
    let others = |skip: [usize; 2]| (0..parameters.len()).filter(move |k| !skip.contains(k));
    parameters
        .iter()
        .zip(points)
        .enumerate()
        .fold(V::ZERO, |sum, (j, (&tj, &pj))| {
            // The derivative of the Lagrange basis polynomial that is one at `tj`.
            let slope = others([j, j])
                .map(|m| {
                    others([j, m])
                        .map(|k| (at - parameters[k]) / (tj - parameters[k]))
                        .product::<f64>()
                        / (tj - parameters[m])
                })
                .sum::<f64>();
            sum + pj * slope
        })
}

/// The sum of the sizes of the components.
fn one_norm<V: Coords>(v: V) -> f64 {
    v.abs().to_array().into_iter().sum()
}

/// The curve build123d's `Spline(*points, tangents=tangents)` makes. Without tangents it is the
/// line through two points, the parabola through three, and through more the cubic with a knot
/// at each chord-length parameter whose ends follow the cubics through the four points nearest
/// them. With tangents it is that cubic for any number of points, its ends along the tangents,
/// whose lengths are ignored. The derivative at an end has the same sum of component sizes as
/// the slope there of the polynomial through the first three points, or two where there are two.
pub(crate) fn build123d_spline<V: Coords>(
    points: &[V],
    tangents: Option<[V; 2]>,
) -> Result<NurbsCurve<V>> {
    let builder = SplineBuilder::new().points(points.iter().copied());
    let Some(tangents) = tangents else {
        return match points.len() {
            0..=3 => builder
                .degree(points.len().max(2) - 1)
                .knots(Knots::Averaged)
                .build(),
            _ => builder
                .start(EndCondition::Estimated)
                .end(EndCondition::Estimated)
                .build(),
        };
    };
    let parameters = builder.parameters()?;
    let guide = parameters.len().min(3);
    let ends = [parameters[0], parameters[parameters.len() - 1]];
    let derivatives = [0, 1].map(|end| {
        let along = tangents[end]
            .try_normalize()
            .ok_or_else(|| ModelError::invalid("spline", "a tangent has no length"))?;
        let slope = polynomial_slope(&parameters[..guide], &points[..guide], ends[end]);
        Ok(along * (one_norm(slope) / one_norm(along)))
    });
    let [start, end] = derivatives;
    builder
        .start(EndCondition::Derivative(start?))
        .end(EndCondition::Derivative(end?))
        .build()
}

#[cfg(test)]
mod tests {
    use golf_spaces::Vector2;
    use golf_spaces::Vector3;

    use super::*;

    /// How far a polynomial's slope found from its points may be from its closed form.
    const SLOPE_ROUNDING: f64 = 1e-12;
    /// How far a spline's knots and control points may be from build123d's, by rounding in either.
    const BUILD123D_ROUNDING: f64 = 1e-12;

    /// Asserts the curve has build123d's degree, knots, each with its multiplicity, and poles.
    fn is_build123ds(
        curve: &NurbsCurve<Vector3>,
        degree: usize,
        knots: &[(f64, usize)],
        poles: &[[f64; 3]],
    ) {
        assert_eq!(curve.degree(), degree);
        let expected = knots
            .iter()
            .flat_map(|&(k, m)| core::iter::repeat_n(k, m))
            .collect::<Vec<_>>();
        assert_eq!(curve.knots().knots().len(), expected.len());
        for (k, e) in curve.knots().knots().iter().zip(&expected) {
            assert!(
                (k - e).abs() <= BUILD123D_ROUNDING,
                "knot {k}, expected {e}"
            );
        }
        assert_eq!(curve.control_points().len(), poles.len());
        for (p, e) in curve.control_points().zip(poles) {
            let e = Vector3::from_array(*e);
            assert!(
                (p - e).length() <= BUILD123D_ROUNDING,
                "pole {p:?}, expected {e:?}"
            );
        }
    }

    const FIVE: [[f64; 3]; 5] = [
        [0., 0., 0.],
        [1., 2., 1.],
        [3., 1., -2.],
        [5., 3., 0.],
        [6., 0., 4.],
    ];
    const FIVE_KNOTS: [(f64, usize); 5] = [
        (0., 4),
        (2.449489742783178, 1),
        (6.19114712955712, 1),
        (9.655248744694873, 1),
        (14.754268258287658, 4),
    ];

    fn spline(points: &[[f64; 3]], tangents: Option<[[f64; 3]; 2]>) -> NurbsCurve<Vector3> {
        let points = points
            .iter()
            .map(|p| Vector3::from_array(*p))
            .collect::<Vec<_>>();
        build123d_spline(&points, tangents.map(|t| t.map(Vector3::from_array)))
            .expect("build123d's spline")
    }

    #[test]
    fn without_tangents_three_points_make_a_parabola_and_more_a_cubic() {
        // build123d's `Spline((1, 0, 2), (2, 3, 1), (4, 1, 0))`.
        is_build123ds(
            &spline(&[[1., 0., 2.], [2., 3., 1.], [4., 1., 0.]], None),
            2,
            &[(0., 3), (6.3166247903554, 3)],
            &[
                [1., 0., 2.],
                [1.3467254200815129, 5.4623426473850705, 1.100503781525921],
                [4., 1., 0.],
            ],
        );
        // build123d's `Spline(*FIVE)`.
        is_build123ds(
            &spline(&FIVE, None),
            3,
            &FIVE_KNOTS,
            &[
                [0., 0., 0.],
                [0.2740071423213914, 1.3915761415267889, 1.220322657645821],
                [1.1417060689128857, 2.8317685077753687, 1.7038620889371139],
                [2.8873729727156263, -0.2143075848760407, -3.5490586723767414],
                [5.5075530757970075, 4.148791367366186, 0.5234406864776959],
                [6.3568739202120215, 3.7077831495587086, 3.4655194062287444],
                [6., 0., 4.],
            ],
        );
    }

    #[test]
    fn with_tangents_any_points_make_a_cubic_along_them() {
        // build123d's `Spline((0, 0, 0), (3, 4, 12), tangents=[(1, 0, 0), (0, 2, 1)])`.
        is_build123ds(
            &spline(
                &[[0., 0., 0.], [3., 4., 12.]],
                Some([[1., 0., 0.], [0., 2., 1.]]),
            ),
            3,
            &[(0., 4), (13., 4)],
            &[
                [0., 0., 0.],
                [6.333333333333334, 0., 0.],
                [2.9999999999999996, -0.22222222222222238, 9.888888888888888],
                [3., 4., 12.],
            ],
        );
        // build123d's `Spline(*FIVE, tangents=[(0, 0, -2), (1, 1, 1)])`.
        is_build123ds(
            &spline(&FIVE, Some([[0., 0., -2.], [1., 1., 1.]])),
            3,
            &FIVE_KNOTS,
            &[
                [0., 0., 0.],
                [0., 0., -2.033531729631291],
                [1.424459663271475, 3.9699994053925374, 4.126005428376602],
                [2.3790885516525204, -1.2104000807337643, -4.604011330342144],
                [7.3542587405826145, 7.129747750195041, 2.351528554345139],
                [0.47003245766484036, -5.52996754233516, -1.52996754233516],
                [6., 0., 4.],
            ],
        );
    }

    #[test]
    fn the_slope_through_points_is_that_of_the_polynomial_they_lie_on() {
        let curve = |t: f64| Vector2::new(t * t * t - 2. * t, 3. * t * t + 1.);
        let slope = |t: f64| Vector2::new(3. * t * t - 2., 6. * t);
        let parameters = [-1., 0.5, 2., 4.];
        let points = parameters.map(curve);
        for at in [-1., 0., 4., 5.] {
            let found = polynomial_slope(&parameters, &points, at);
            assert!(
                (found - slope(at)).length() <= SLOPE_ROUNDING,
                "{found:?} at {at}"
            );
        }
    }
}
