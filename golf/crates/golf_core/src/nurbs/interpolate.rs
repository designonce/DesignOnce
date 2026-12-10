/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;
use golf_spaces::rounding;
use golf_spaces::rounding::Place;
use itertools::Itertools;
use nalgebra::DMatrix;

use crate::error::GeometryError;
use crate::nurbs::CurveEnd;
use crate::nurbs::KnotVector;
use crate::nurbs::MAX_DEGREE;
use crate::nurbs::Spline;

/// The smallest admitted singular value relative to the largest.
const CONDITION_FLOOR: f64 = 1e-12;
/// Relative convergence threshold for the singular value decomposition.
const SVD_EPSILON: f64 = 5. * f64::EPSILON;
/// The decomposition's iteration limit.
const MAX_SVD_STEPS: usize = 1000;

impl<V: Coords> Spline<V> {
    /// A curve of `degree` through each of `points` at its parameter, the parameters strictly
    /// increasing, with the derivative at either end where one is given. An end derivative is with
    /// respect to the given parameters, not a unit tangent.
    ///
    /// The curve is checked against each point to the rounding of the solved control points and the
    /// points, [`GeometryError::InterpolationResidual`] where it misses one by more. That is not a
    /// caller's accuracy: where the solve is poorly conditioned the control points are large, and
    /// so is the miss allowed. A caller that needs the curve within a distance of its points checks
    /// that itself, as `golf_modelling_api`'s `SplineBuilder` does.
    pub fn interpolate(
        parameters: &[f64],
        points: &[V],
        degree: usize,
        end_derivatives: [Option<V>; 2],
    ) -> Result<Self, GeometryError> {
        check_interpolation(parameters, points, end_derivatives)?;
        if degree == 0 || degree > MAX_DEGREE {
            return Err(GeometryError::Degree { degree });
        }
        let start = parameters[0];
        let end = parameters[parameters.len() - 1];
        let width = end - start;
        if !width.is_finite() {
            return Err(GeometryError::InvalidDomain {
                min: start,
                max: end,
            });
        }
        let sites = end_derivatives[0]
            .map(|_| 0.)
            .into_iter()
            .chain(parameters.iter().map(|t| (t - start) / width))
            .chain(end_derivatives[1].map(|_| 1.))
            .collect::<Vec<_>>();
        let count = sites.len();
        if count <= degree {
            return Err(GeometryError::ControlPointCount {
                expected: degree + 1,
                got: count,
            });
        }
        let unit = KnotVector::new(
            std::iter::repeat_n(0., degree + 1)
                .chain(
                    (1..count - degree)
                        .map(|i| sites[i..i + degree].iter().sum::<f64>() / degree as f64),
                )
                .chain(std::iter::repeat_n(1., degree + 1))
                .collect(),
            degree,
            false,
        )?;
        let knots = unit.reparameterized(start, end)?;
        solve(
            &unit,
            knots,
            (start, width),
            parameters,
            points,
            end_derivatives,
        )
    }

    /// A curve on `knots` through each of `points` at its parameter, the parameters strictly
    /// increasing inside the knots' domain, with the derivative at the first or last parameter
    /// where one is given. The knots must be clamped at both ends and have one control point for
    /// each point and derivative.
    ///
    /// The curve is checked against each point to the rounding of the solved control points and the
    /// points, [`GeometryError::InterpolationResidual`] where it misses one by more. That is not a
    /// caller's accuracy: where the solve is poorly conditioned the control points are large, and
    /// so is the miss allowed. A caller that needs the curve within a distance of its points checks
    /// that itself, as `golf_modelling_api`'s `SplineBuilder` does.
    pub fn interpolate_on(
        knots: KnotVector,
        parameters: &[f64],
        points: &[V],
        end_derivatives: [Option<V>; 2],
    ) -> Result<Self, GeometryError> {
        check_interpolation(parameters, points, end_derivatives)?;
        if knots.is_closed() || !knots.clamped_at(false) {
            return Err(GeometryError::NotClamped {
                end: CurveEnd::Start,
            });
        }
        if !knots.clamped_at(true) {
            return Err(GeometryError::NotClamped { end: CurveEnd::End });
        }
        let expected = points.len() + end_derivatives.iter().flatten().count();
        if knots.control_point_count() != expected {
            return Err(GeometryError::ControlPointCount {
                expected,
                got: knots.control_point_count(),
            });
        }
        let (min, max) = knots.domain();
        let parameters = parameters
            .iter()
            .map(|&t| match rounding::place(t, min, max) {
                Some(Place::Start) => Ok(min),
                Some(Place::End) => Ok(max),
                Some(Place::Inside) => Ok(t),
                _ => Err(GeometryError::ParameterOutsideDomain { t }),
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(index) = parameters.iter().tuple_windows().position(|(a, b)| b <= a) {
            return Err(GeometryError::InterpolationParameter { index: index + 1 });
        }
        let unit = knots.reparameterized(0., 1.)?;
        solve(
            &unit,
            knots,
            (min, max - min),
            &parameters,
            points,
            end_derivatives,
        )
    }
}

/// Checks what both ways of interpolating need of their points, parameters and derivatives.
fn check_interpolation<V: Coords>(
    parameters: &[f64],
    points: &[V],
    end_derivatives: [Option<V>; 2],
) -> Result<(), GeometryError> {
    if points.len() < 2 || parameters.len() != points.len() {
        return Err(GeometryError::InterpolationCount);
    }
    if let Some(index) = parameters
        .iter()
        .enumerate()
        .position(|(i, t)| !t.is_finite() || (i > 0 && *t <= parameters[i - 1]))
    {
        return Err(GeometryError::InterpolationParameter { index });
    }
    if let Some(index) = points.iter().position(|p| !p.is_finite()) {
        return Err(GeometryError::ControlPointNotFinite { index });
    }
    if let Some(end) = end_derivatives
        .iter()
        .position(|d| d.is_some_and(|d| !d.is_finite()))
    {
        return Err(GeometryError::InterpolationDerivative { end });
    }
    Ok(())
}

/// The curve on `knots` through the points with the end derivatives, solved on `unit`, the same
/// knots mapped from the domain of `start` and `width` to 0 to 1.
fn solve<V: Coords>(
    unit: &KnotVector,
    knots: KnotVector,
    (start, width): (f64, f64),
    parameters: &[f64],
    points: &[V],
    end_derivatives: [Option<V>; 2],
) -> Result<Spline<V>, GeometryError> {
    let degree = unit.degree();
    let count = unit.control_point_count();
    let normalized = parameters
        .iter()
        .map(|t| (t - start) / width)
        .collect::<Vec<_>>();
    let ends = [normalized[0], normalized[normalized.len() - 1]];
    let constraints = normalized
        .iter()
        .copied()
        .zip(points.iter().map(|p| *p - points[0]))
        .map(|(t, target)| (t, 0, target))
        .chain(
            end_derivatives
                .into_iter()
                .zip(ends)
                .filter_map(|(d, t)| d.map(|d| (t, 1, d * width))),
        )
        .collect::<Vec<_>>();
    let mut design = DMatrix::zeros(count, count);
    for (row, &(t, order, _)) in constraints.iter().enumerate() {
        let span = unit.span(t);
        let basis = unit.basis_derivatives::<2>(span, t);
        for (j, value) in basis[order].iter().take(degree + 1).enumerate() {
            design[(row, span - degree + j)] = *value;
        }
    }
    let targets = DMatrix::from_fn(count, V::DIM, |i, j| constraints[i].2[j]);
    if !targets.iter().chain(design.iter()).all(|x| x.is_finite()) {
        return Err(GeometryError::InterpolationCondition);
    }
    let singular = design
        .clone()
        .try_svd(false, false, SVD_EPSILON, MAX_SVD_STEPS)
        .ok_or(GeometryError::InterpolationCondition)?
        .singular_values;
    if singular.min() <= CONDITION_FLOOR * singular.max() {
        return Err(GeometryError::InterpolationCondition);
    }
    let lu = design.clone().lu();
    let first = lu
        .solve(&targets)
        .ok_or(GeometryError::InterpolationCondition)?;
    // One step of refinement takes out what rounding in the first solve left.
    let left = &targets - &design * &first;
    let solved = first
        + lu.solve(&left)
            .ok_or(GeometryError::InterpolationCondition)?;
    let curve = Spline::new(
        unit.clone(),
        (0..count).map(|i| V::from_fn(|j| solved[(i, j)])).collect(),
        None,
    )?;
    // The residuals compare the solved curve with the targets: the size is the larger of the two.
    let size = rounding::size_of(curve.control_points())
        .max(targets.iter().map(|x| x.abs()).fold(0., f64::max));
    let allowance = rounding::over(count, size);
    for &(t, order, target) in &constraints {
        let actual = curve.derivatives::<2>(t)[order];
        let residual = (actual - target).length();
        if !residual.is_finite() || residual > allowance {
            return Err(GeometryError::InterpolationResidual {
                residual,
                allowance,
            });
        }
    }
    let restored = Spline::new(
        knots,
        curve.control_points().map(|p| p + points[0]).collect(),
        None,
    )?;
    let allowance = rounding::over(count, size.max(rounding::size_of([points[0]])));
    for (i, &t) in parameters.iter().enumerate() {
        let residual = (restored.point(t) - points[i]).length();
        if !residual.is_finite() || residual > allowance {
            return Err(GeometryError::InterpolationResidual {
                residual,
                allowance,
            });
        }
    }
    for (end, target) in end_derivatives.into_iter().enumerate() {
        if let Some(target) = target {
            let t = parameters[end * (parameters.len() - 1)];
            let residual = ((restored.derivatives::<2>(t)[1] - target) * width).length();
            if !residual.is_finite() || residual > allowance {
                return Err(GeometryError::InterpolationResidual {
                    residual,
                    allowance,
                });
            }
        }
    }
    Ok(restored)
}
