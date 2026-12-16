/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Finding the line, circle, ellipse or helix that a NURBS curve is.

use core::f64::consts::TAU;

use golf_spaces::Coords;
use golf_spaces::Error;
use golf_spaces::Pose;
use golf_spaces::Vector2;
use golf_spaces::real;
use golf_spaces::rounding;
use itertools::Itertools;
use nalgebra::DMatrix;
use nalgebra::DVector;
use nalgebra::Matrix2;

use super::Circle;
use super::Curve;
use super::Ellipse;
use super::Line;
use super::NurbsCurve;
use super::Sinusoid;
use crate::geometry::GeometryError;
use crate::geometry::ProjectionRequest;
use crate::geometry::Umm;

/// How many equal steps along each knot span a NURBS is compared with a candidate at.
const STEPS_PER_SPAN: usize = 16;

impl<V: Coords> Curve<V> {
    /// `nurbs` as a line, a circular arc or an elliptical arc where it is one to within a tenth of
    /// `tolerance` and has at most 256 spans, as a helix where it is one to within a
    /// tenth of `tolerance`, and otherwise as [`NurbsCurve::standardised`] makes it; with the
    /// isometry that places it, and the furthest the NURBS was found from it at samples, an
    /// estimate, or zero for the NURBS itself.
    ///
    /// A line, circle, ellipse or helix has its own `u`, which is not the NURBS's.
    pub fn recognised(
        nurbs: crate::nurbs::Spline<V>,
        tolerance: f64,
    ) -> Result<(Self, V::Isometry, Error), GeometryError> {
        let limit = SHARE * tolerance;
        let params = parameters(&nurbs);
        let samples = params.iter().map(|&t| nurbs.point(t)).collect_vec();
        let conics = (nurbs.knots().spans().count() <= MAX_SPANS)
            .then(|| [line(&samples), circle(&samples, limit), ellipse(&samples)]);
        let found = conics
            .into_iter()
            .flatten()
            .flatten()
            .chain(std::iter::once_with(|| helix(&nurbs, &params, &samples, limit)).flatten())
            .find_map(|(curve, isometry)| {
                follows(&curve, &isometry, &samples, limit)
                    .map(|apart| (curve, isometry, Error::estimated(apart)))
            });
        match found {
            Some(found) => Ok(found),
            None => {
                let (curve, isometry) = NurbsCurve::standardised(nurbs)?;
                Ok((Curve::Nurbs(curve), isometry, Error::ZERO))
            }
        }
    }
}

impl Sinusoid<golf_spaces::Vector3> {
    /// The circular helix [`Curve::recognised`] tries for `nurbs`, with the translation that
    /// places it, where the NURBS turns one way about the helix's axis; not checked against the
    /// NURBS. Its `u` is its own.
    pub fn nearest_helix(
        nurbs: &crate::nurbs::Spline<golf_spaces::Vector3>,
    ) -> Option<(Self, golf_spaces::Isometry3)> {
        let params = parameters(nurbs);
        let samples = params.iter().map(|&t| nurbs.point(t)).collect_vec();
        match helix(nurbs, &params, &samples, 0.)? {
            (Curve::Sinusoid(helix), isometry) => Some((helix, isometry)),
            _ => None,
        }
    }
}

/// The share of a tolerance a recognised curve may be from the NURBS.
const SHARE: f64 = 0.1;

/// The most spans a NURBS curve can have and be looked at as a line, circle or ellipse. One
/// written as a NURBS has a few. A helix can have many turns, so has no such limit.
const MAX_SPANS: usize = 256;

/// The most points an ellipse is fitted to.
const FIT_POINTS: usize = 64;

/// Parameters along `nurbs` in order, at equal steps along each knot span.
fn parameters<V: Coords>(nurbs: &crate::nurbs::Spline<V>) -> Vec<f64> {
    let breaks = nurbs.knots().breakpoints().collect_vec();
    breaks
        .iter()
        .array_windows()
        .flat_map(|[&a, &b]| {
            (0..STEPS_PER_SPAN).map(move |i| a + (b - a) * i as f64 / STEPS_PER_SPAN as f64)
        })
        .chain(breaks.last().copied())
        .collect()
}

/// How far `curve`, placed by `isometry`, is from `samples` at most, where it starts and ends where
/// they do and passes within `tolerance` of each of them in order.
fn follows<V: Coords>(
    curve: &Curve<V>,
    isometry: &V::Isometry,
    samples: &[V],
    tolerance: f64,
) -> Option<f64> {
    let at = |u: Umm| *isometry * curve.point(u);
    let (first, last) = (samples.first()?, samples.last()?);
    let ends = (at(Umm(0.)) - *first)
        .length()
        .max((at(Umm(curve.span())) - *last).length());
    if ends > tolerance {
        return None;
    }
    let span = curve.span();
    samples
        .iter()
        .try_fold((Umm(0.), ends), |(hint, apart), p| {
            // The samples are close together, so the point near the last one's is enough.
            let local = isometry.inverse_transform_point(*p);
            let u = match curve {
                Curve::Sinusoid(c) => super::refine_projection(
                    local,
                    hint,
                    span,
                    false,
                    ProjectionRequest::Foot(tolerance),
                    |u| Some(c.derivatives(u)),
                )
                .unwrap_or_else(|| c.nearby(&local, hint)),
                _ => curve
                    .project_for_or(&local, Some(hint), ProjectionRequest::Foot(tolerance))
                    .ok()?,
            };
            let off = (at(u) - *p).length();
            let near = off <= tolerance
                && -tolerance <= u.0
                && u.0 <= span + tolerance
                && hint.0 - tolerance <= u.0;
            near.then_some((u, apart.max(off)))
        })
        .map(|(_, apart)| apart)
}

/// The line from the first sample to the last.
fn line<V: Coords>(samples: &[V]) -> Option<(Curve<V>, V::Isometry)> {
    let (line, isometry) = Line::between(samples.first()?, samples.last()?).ok()?;
    Some((Curve::Line(line), isometry))
}

/// The arc through the first, middle and last of `samples`, or where those are within
/// `tolerance` of each other, the whole circle through the first and the samples a third and two
/// thirds of the way along.
fn circle<V: Coords>(samples: &[V], tolerance: f64) -> Option<(Curve<V>, V::Isometry)> {
    let (first, last) = (samples.first()?, samples.last()?);
    let at = |fraction: f64| samples.get((samples.len() as f64 * fraction) as usize);
    if (*last - *first).length() > tolerance {
        let (circle, isometry) = Circle::through(first, at(0.5)?, last).ok()?;
        return Some((Curve::Circle(circle), isometry));
    }
    let (part, isometry) = Circle::through(first, at(1. / 3.)?, at(2. / 3.)?).ok()?;
    let whole = Circle::new(part.radius(), part.arc().signum() * part.period()).ok()?;
    Some((Curve::Circle(whole), isometry))
}

/// The ellipse nearest `samples` in the plane they lie in, from the first sample to the last.
fn ellipse<V: Coords>(samples: &[V]) -> Option<(Curve<V>, V::Isometry)> {
    let Flat {
        x_axis,
        y_axis,
        centroid,
        points: flat,
    } = Flat::new(samples)?;
    // The conic is fitted to points spread evenly along the samples, and checked against all of
    // them by the caller.
    let step = flat.len().div_ceil(FIT_POINTS).max(1);
    let last = flat.len().saturating_sub(1);
    let spread = (0..flat.len())
        .filter(|&i| i % step == 0 || i == last)
        .map(|i| flat[i])
        .collect_vec();
    let ellipse = PlaneEllipse::fit(&spread)?;
    let along = |p: Vector2| x_axis * p.x + y_axis * p.y;
    let centre = centroid + along(ellipse.centre);
    let (first, second) = (along(ellipse.axes[0]), along(ellipse.axes[1]));
    let [x_radius, y_radius] = ellipse.radii;
    // The eccentric angle at each sample.
    let angles = continuous(flat.iter().map(|p| {
        let local = p - ellipse.centre;
        real::atan2(
            local.dot(ellipse.axes[1]) / y_radius,
            local.dot(ellipse.axes[0]) / x_radius,
        )
    }));
    let (Some(&start), Some(&end)) = (angles.first(), angles.last()) else {
        return None;
    };
    let scale = (x_radius + y_radius) / 2.;
    let (ellipse, isometry) = Ellipse::from_centre(
        &centre,
        &first,
        &second,
        (x_radius, y_radius),
        start,
        (end - start) * scale,
    )
    .ok()?;
    Some((Curve::Ellipse(ellipse), isometry))
}

/// The helix through the first and last of `samples`, which are `nurbs` at `params`, on the
/// cylinder nearest them, where they turn about its axis in one direction.
fn helix<V: Coords>(
    nurbs: &crate::nurbs::Spline<V>,
    params: &[f64],
    samples: &[V],
    tolerance: f64,
) -> Option<(Curve<V>, V::Isometry)> {
    if V::DIM < 3 || samples.len() < 6 {
        return None;
    }
    let bounds = nurbs
        .bezier_segments()
        .into_iter()
        .map(|span| {
            (
                span.domain.1,
                span.derivative_bounds::<2>().map(|b| rounding::of(b[1])),
            )
        })
        .collect_vec();
    let tangents = params
        .iter()
        .map(|&t| {
            let k = bounds.partition_point(|&(end, _)| end <= t);
            let bound = bounds
                .get(k)
                .or_else(|| bounds.last())
                .and_then(|&(_, b)| b);
            nurbs.derivatives::<2>(t)[1].try_normalize_over(bound.unwrap_or(f64::MIN_POSITIVE))
        })
        .collect::<Option<Vec<_>>>()?;
    // A helix's tangents all make one angle with its axis, so they spread across the axis and
    // not along it. The axis is then tilted until the samples' centres across it stop moving
    // as they rise.
    let mut axes = spread(&tangents)?;
    // Most curves are not helices, and turn back about this axis as about the true one.
    Section::new(&axes, samples).turning()?;
    // The axis is stored with the helix, so its tilt, in radians, stops at the floor.
    for _ in 0..AXIS_STEPS {
        let drift = Section::new(&axes, samples).drift()?;
        axes = tilted(&axes, drift)?;
        if drift.length() <= rounding::floor(1.) {
            break;
        }
    }
    let [x_axis, y_axis, axis] = axes;
    let section = Section::new(&axes, samples);
    let (centre, radius, angles) = section.turning()?;
    let (first, last) = (angles[0], angles[angles.len() - 1]);
    let turn = last - first;
    let heights = (section.heights.first()?, section.heights.last()?);
    let rise = (heights.1 - heights.0) / turn;
    // The length of the helix per radian, which is the same all along it.
    let length = real::hypot(radius, rise);
    let omega = 1. / length;
    let (sin, cos) = real::sin_cos(first);
    let a = (x_axis * cos + y_axis * sin) * radius;
    let b = (y_axis * cos - x_axis * sin) * (radius * turn.signum());
    let d = axis * (rise * turn.signum() * omega);
    let sinusoid = Sinusoid::new(d, a, b, omega, turn.abs() * length).ok()?;
    let origin = section.centroid + x_axis * centre.x + y_axis * centre.y + axis * *heights.0;
    let isometry = V::Isometry::from_translation(origin);
    let points = angles
        .iter()
        .zip(samples)
        .map(|(angle, p)| ((angle - first).abs() * length, *p))
        .collect_vec();
    Some(
        sinusoid
            .simplified(&golf_spaces::Rigid::new(isometry).ok()?, &points, tolerance)
            .unwrap_or((Curve::Sinusoid(sinusoid), isometry)),
    )
}

/// The most times a helix's axis is tilted.
const AXIS_STEPS: usize = 8;

/// Points in the coordinates of three unit axes at right angles about their centroid: across the
/// last, and along it.
struct Section<V: Coords> {
    centroid: V,
    flat: Vec<Vector2>,
    heights: Vec<f64>,
}

impl<V: Coords> Section<V> {
    fn new([x_axis, y_axis, axis]: &[V; 3], points: &[V]) -> Self {
        let centroid = points.iter().fold(V::ZERO, |sum, p| sum + *p) / points.len() as f64;
        let (flat, heights) = points
            .iter()
            .map(|p| {
                let d = *p - centroid;
                (Vector2::new(d.dot(*x_axis), d.dot(*y_axis)), d.dot(*axis))
            })
            .unzip();
        Self {
            centroid,
            flat,
            heights,
        }
    }

    /// The centre and radius of the circle across the axis nearest the points, and the angle of
    /// each about it, where those turn one way.
    fn turning(&self) -> Option<(Vector2, f64, Vec<f64>)> {
        let (centre, radius) = plane_circle(&self.flat)?;
        let angles = continuous(
            self.flat
                .iter()
                .map(|p| real::atan2(p.y - centre.y, p.x - centre.x)),
        );
        let turn = angles.last()? - angles.first()?;
        angles
            .iter()
            .array_windows()
            .all(|[a, b]| (b - a) * turn.signum() > 0.)
            .then_some((centre, radius, angles))
    }

    /// How far the centre of the circles across the axis nearest the points moves for each unit
    /// they rise, in least squares of `x² + y²`.
    fn drift(&self) -> Option<Vector2> {
        // Scaled to about a unit, so the five coefficients are of a size.
        let size = self
            .flat
            .iter()
            .zip(&self.heights)
            .map(|(p, h)| p.length().max(h.abs()))
            .fold(0., f64::max);
        if size <= 0. {
            return None;
        }
        let rows = self.flat.iter().zip(&self.heights).map(|(p, h)| {
            let (p, h) = (p / size, h / size);
            ([p.x, p.x * h, p.y, p.y * h, 1.], -p.length_squared())
        });
        let solved = least_squares(rows)?;
        // `x² + y² + (d₀ + d₁h)·x + (e₀ + e₁h)·y + f = 0`, about the centre `-(d, e) / 2`.
        Some(Vector2::new(-solved[1], -solved[3]) / 2.)
    }
}

/// A least-squares fit drops singular values smaller than this fraction of the largest.
const RELATIVE_CUT: f64 = 1e-12;

/// `axes` with the last tilted by `drift` along the first two, and the first two made across it
/// again.
fn tilted<V: Coords>([x_axis, y_axis, axis]: &[V; 3], drift: Vector2) -> Option<[V; 3]> {
    let axis = (*axis + *x_axis * drift.x + *y_axis * drift.y)
        .try_normalize_over(rounding::floor(1_f64.max(drift.length())))?;
    let x_axis = (*x_axis - axis * axis.dot(*x_axis)).try_normalize_over(rounding::floor(1.))?;
    let y_axis = (*y_axis - axis * axis.dot(*y_axis) - x_axis * x_axis.dot(*y_axis))
        .try_normalize_over(rounding::floor(1.))?;
    Some([x_axis, y_axis, axis])
}

/// The directions `vectors` spread along about their mean, furthest first.
fn spread<V: Coords, const N: usize>(vectors: &[V]) -> Option<[V; N]> {
    let mean = vectors.iter().fold(V::ZERO, |sum, v| sum + *v) / vectors.len() as f64;
    let scatter = vectors
        .iter()
        .fold(DMatrix::zeros(V::DIM, V::DIM), |sum, v| {
            let d = *v - mean;
            sum + DMatrix::from_fn(V::DIM, V::DIM, |i, j| d[i] * d[j])
        });
    let svd = scatter.try_svd(
        false,
        true,
        crate::geometry::SVD_EPSILON,
        crate::geometry::MAX_SVD_STEPS,
    )?;
    let v_t = svd.v_t?;
    let order = (0..V::DIM)
        .sorted_by(|&a, &b| svd.singular_values[b].total_cmp(&svd.singular_values[a]))
        .collect_vec();
    if V::DIM < N || svd.singular_values[order[0]] <= 0. {
        return None;
    }
    Some(core::array::from_fn(|k| V::from_fn(|j| v_t[(order[k], j)])))
}

/// The coefficients that come nearest solving each row's equation, `row · x = target`, in least
/// squares, without the parts the rows hardly fix.
fn least_squares<const N: usize>(rows: impl Iterator<Item = ([f64; N], f64)>) -> Option<[f64; N]> {
    let (rows, targets): (Vec<_>, Vec<_>) = rows.unzip();
    // The design is decomposed itself, not its normal equations, which square its condition: a
    // short arc's columns are nearly dependent.
    let design = DMatrix::from_fn(rows.len(), N, |i, j| rows[i][j]);
    let svd = design.try_svd(
        true,
        true,
        crate::geometry::SVD_EPSILON,
        crate::geometry::MAX_SVD_STEPS,
    )?;
    let cut = RELATIVE_CUT * svd.singular_values.max();
    let solved = svd.solve(&DVector::from_vec(targets), cut).ok()?;
    solved
        .iter()
        .all(|x| x.is_finite())
        .then(|| core::array::from_fn(|i| solved[i]))
}

/// The centre and radius of the circle nearest `points` in least squares of `x² + y²`.
fn plane_circle(points: &[Vector2]) -> Option<(Vector2, f64)> {
    // Scaled to about a unit, so the three coefficients are of a size.
    let size = points.iter().map(|p| p.length()).fold(0., f64::max);
    if size <= 0. {
        return None;
    }
    let rows = points.iter().map(|p| {
        let p = p / size;
        ([p.x, p.y, 1.], -p.length_squared())
    });
    let solved = least_squares(rows)?;
    // `x² + y² + d·x + e·y + f = 0`.
    let centre = Vector2::new(-solved[0], -solved[1]) / 2.;
    let radius = (centre.length_squared() - solved[2]).sqrt();
    (radius.is_finite() && radius > 0.).then(|| (centre * size, radius * size))
}

/// `angles` moved by whole turns so that each is within half a turn of the one before.
fn continuous(angles: impl Iterator<Item = f64>) -> Vec<f64> {
    angles
        .scan(None, |previous: &mut Option<f64>, angle| {
            let angle = match *previous {
                Some(before) => angle + TAU * ((before - angle) / TAU).round(),
                None => angle,
            };
            *previous = Some(angle);
            Some(angle)
        })
        .collect()
}

/// Points in the plane nearest them.
struct Flat<V: Coords> {
    /// Orthonormal, and across the plane.
    x_axis: V,
    y_axis: V,
    centroid: V,
    /// Each point's coordinates along the axes from the centroid.
    points: Vec<Vector2>,
}

impl<V: Coords> Flat<V> {
    fn new(points: &[V]) -> Option<Self> {
        // The six coefficients of a conic need six points.
        if V::DIM < 2 || points.len() < 6 {
            return None;
        }
        let centroid = points.iter().fold(V::ZERO, |sum, p| sum + *p) / points.len() as f64;
        // The scatter of the points about their centroid, whose eigenvectors are the directions
        // they spread along.
        let scatter = points
            .iter()
            .fold(DMatrix::zeros(V::DIM, V::DIM), |sum, p| {
                let d = *p - centroid;
                sum + DMatrix::from_fn(V::DIM, V::DIM, |i, j| d[i] * d[j])
            });
        let svd = scatter.try_svd(
            false,
            true,
            crate::geometry::SVD_EPSILON,
            crate::geometry::MAX_SVD_STEPS,
        )?;
        let v_t = svd.v_t?;
        // The two directions the points spread furthest along.
        let order = (0..V::DIM)
            .sorted_by(|&a, &b| svd.singular_values[b].total_cmp(&svd.singular_values[a]))
            .collect_vec();
        let direction = |k: usize| V::from_fn(|j| v_t[(order[k], j)]);
        let (x_axis, y_axis) = (direction(0), direction(1));
        let flat = points
            .iter()
            .map(|p| Vector2::new((*p - centroid).dot(x_axis), (*p - centroid).dot(y_axis)))
            .collect();
        Some(Self {
            x_axis,
            y_axis,
            centroid,
            points: flat,
        })
    }
}

/// An ellipse in the plane.
struct PlaneEllipse {
    centre: Vector2,
    /// Unit and perpendicular.
    axes: [Vector2; 2],
    radii: [f64; 2],
}

impl PlaneEllipse {
    /// The ellipse whose implicit equation `points` fit best, or `None` where that is not an
    /// ellipse.
    fn fit(points: &[Vector2]) -> Option<Self> {
        // Scaled to about a unit, so the six coefficients are of a size.
        let size = points.iter().map(|p| p.length()).fold(0., f64::max);
        if size <= 0. {
            return None;
        }
        let design = DMatrix::from_fn(points.len(), 6, |i, j| {
            let (x, y) = (points[i].x / size, points[i].y / size);
            [x * x, x * y, y * y, x, y, 1.][j]
        });
        let svd = design.try_svd(
            false,
            true,
            crate::geometry::SVD_EPSILON,
            crate::geometry::MAX_SVD_STEPS,
        )?;
        let v_t = svd.v_t?;
        let smallest = svd.singular_values.imin();
        let [a, b, c, d, e, f] = [0, 1, 2, 3, 4, 5].map(|j| v_t[(smallest, j)]);
        let quadratic = Matrix2::new(a, b / 2., b / 2., c);
        let centre = quadratic.try_inverse()? * nalgebra::Vector2::new(-d / 2., -e / 2.);
        let at_centre = f + (d * centre.x + e * centre.y) / 2.;
        let eigen = quadratic.symmetric_eigen();
        let radii = [0, 1].map(|k| (-at_centre / eigen.eigenvalues[k]).sqrt() * size);
        if !radii.iter().all(|r| r.is_finite() && *r > 0.) {
            return None;
        }
        let axes =
            [0, 1].map(|k| Vector2::new(eigen.eigenvectors[(0, k)], eigen.eigenvectors[(1, k)]));
        Some(Self {
            centre: Vector2::new(centre.x, centre.y) * size,
            axes,
            radii,
        })
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_1_SQRT_2;

    use golf_spaces::Point3;
    use golf_spaces::Vector3;

    use super::*;
    use crate::geometry::Isometry;
    use crate::nurbs::KnotVector;

    const TOLERANCE: f64 = 1e-8;

    /// Takes the xy plane to a tilted plane through `(100, -200, 300)`.
    fn tilted() -> Isometry<3> {
        crate::geometry::isometry_from_axes(
            Point3::new(100., -200., 300.),
            Vector3::new(1., 2., 2.),
            Vector3::new(2., -1., 0.),
        )
        .expect("the axes are independent")
    }

    /// A rational quadratic through `points`, in the xy plane placed by [`tilted`], with
    /// `weights`, on `knots`.
    fn nurbs(knots: Vec<f64>, points: &[(f64, f64)], weights: Vec<f64>) -> NurbsCurve3 {
        let placed = points
            .iter()
            .map(|&(x, y)| tilted() * Point3::new(x, y, 0.))
            .collect();
        crate::nurbs::Spline::new(
            KnotVector::new(knots, 2, false).expect("valid knots"),
            placed,
            Some(weights),
        )
        .expect("valid control points")
    }

    type NurbsCurve3 = crate::nurbs::Spline<Vector3>;

    fn recognised(nurbs: NurbsCurve3) -> (Curve, Isometry<3>) {
        recognised_within(nurbs, TOLERANCE)
    }

    fn recognised_within(nurbs: NurbsCurve3, tolerance: f64) -> (Curve, Isometry<3>) {
        let (curve, isometry, error) =
            Curve::recognised(nurbs, tolerance).expect("the curve has length");
        assert!(error.bound() <= SHARE * tolerance);
        (curve, isometry)
    }

    #[test]
    fn rational_quarter_circle_is_a_circle() {
        // The circle through three points of the arc, which rounding puts a little off radius 2.
        let expected =
            Circle::new(2.0000000000000604, 3.1415926535897656).expect("the arc is not zero");
        let arc = nurbs(
            vec![0., 0., 0., 1., 1., 1.],
            &[(2., 0.), (2., 2.), (0., 2.)],
            vec![1., FRAC_1_SQRT_2, 1.],
        );
        assert_eq!(recognised(arc).0, Curve::Circle(expected));
    }

    #[test]
    fn rational_full_circle_is_a_whole_circle() {
        let expected =
            Circle::new(0.9999999999999921, 6.2831853071795365).expect("the arc is not zero");
        let w = FRAC_1_SQRT_2;
        let circle = nurbs(
            vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.],
            &[
                (1., 0.),
                (1., 1.),
                (0., 1.),
                (-1., 1.),
                (-1., 0.),
                (-1., -1.),
                (0., -1.),
                (1., -1.),
                (1., 0.),
            ],
            vec![1., w, 1., w, 1., w, 1., w, 1.],
        );
        assert_eq!(recognised(circle).0, Curve::Circle(expected));
    }

    #[test]
    fn rational_quarter_ellipse_is_an_ellipse() {
        // Fitted to the arc's implicit equation, which rounding leaves about 1e-12 off the radii
        // 3 and 1.
        let expected = Ellipse::new(
            2.99999999999892,
            0.9999999999996735,
            1.1102230246255196e-14,
            3.141592653589466,
        )
        .expect("the arc is valid");
        let arc = nurbs(
            vec![0., 0., 0., 1., 1., 1.],
            &[(3., 0.), (3., 1.), (0., 1.)],
            vec![1., FRAC_1_SQRT_2, 1.],
        );
        assert_eq!(recognised(arc).0, Curve::Ellipse(expected));
    }

    /// Over a short arc, ellipses with somewhat different radii all pass within the tolerance, so
    /// the one found is within the tolerance of the arc but its radii are less certain: here about
    /// 3e-10 of them, against 4e-13 for a quarter. Over 0.2° it is a circle of the curvature
    /// there.
    #[test]
    fn short_elliptical_arc_is_an_ellipse_near_it() {
        let expected = Ellipse::new(
            50.000000008379644,
            100.00000003343324,
            1.5707963267999943,
            -6.544984695707869,
        )
        .expect("the arc is valid");
        let half = 5_f64.to_radians() / 2.;
        let arc = nurbs(
            vec![0., 0., 0., 1., 1., 1.],
            &[
                (100., 0.),
                (100., 50. * real::tan(half)),
                (100. * real::cos(2. * half), 50. * real::sin(2. * half)),
            ],
            vec![1., real::cos(half), 1.],
        );
        assert_eq!(recognised(arc).0, Curve::Ellipse(expected));
    }

    /// Six turns of radius 2.5 rising 0.8 a turn, about the axis of [`tilted`], as a file writes
    /// a helix: arcs of 60°, each a rational quadratic whose middle control point rises halfway.
    /// The arcs rise unevenly along their length, up to 1.2e-3 from a helix.
    fn arcs_rising() -> NurbsCurve3 {
        const ARCS: usize = 36;
        let (radius, rise) = (2.5, 0.8 / 6.);
        let half = 30_f64.to_radians();
        let points = (0..=2 * ARCS)
            .map(|k| {
                let angle = half * k as f64;
                let reach = match k % 2 {
                    0 => radius,
                    _ => radius / real::cos(half),
                };
                tilted()
                    * Point3::new(
                        reach * real::cos(angle),
                        reach * real::sin(angle),
                        rise * k as f64 / 2.,
                    )
            })
            .collect();
        let weights = (0..=2 * ARCS)
            .map(|k| match k % 2 {
                0 => 1.,
                _ => real::cos(half),
            })
            .collect();
        let knots = [0., 0., 0.]
            .into_iter()
            .chain((1..ARCS).flat_map(|i| [i as f64; 2]))
            .chain([ARCS as f64; 3])
            .collect();
        crate::nurbs::Spline::new(
            KnotVector::new(knots, 2, false).expect("valid knots"),
            points,
            Some(weights),
        )
        .expect("valid control points")
    }

    /// The helix about the axis of [`arcs_rising`], through both ends, rising at its mean rate,
    /// and its origin.
    fn rising_helix() -> (Sinusoid<Vector3>, Vector3) {
        const ORIGIN: Vector3 =
            Vector3::new(99.99999999997593, -200.00000000004815, 300.0000000000602);
        let helix = Sinusoid::new(
            Vector3::new(
                0.01695455295448995,
                0.033909105908979595,
                0.03390910590897954,
            ),
            Vector3::new(
                2.236067977523861,
                -1.1180339887017576,
                -6.018301648373896e-11,
            ),
            Vector3::new(0.745355992427715, 1.4907119850359658, -1.8633899812498296),
            0.39948224255043296,
            94.36993144524604,
        )
        .expect("the coefficients are valid");
        (helix, ORIGIN)
    }

    #[test]
    fn arcs_rising_round_an_axis_are_a_helix() {
        let (expected, origin) = rising_helix();
        // The arcs are within 2e-3 of the helix, a tenth of the tolerance.
        let (curve, isometry) = recognised_within(arcs_rising(), 2e-2);
        assert_eq!(curve, Curve::Sinusoid(expected));
        assert_eq!(isometry.translation, origin);
    }

    /// The nearest helix is the one recognition tries, whether or not the arcs are within the
    /// tolerance of it.
    #[test]
    fn the_nearest_helix_to_arcs_rising_is_the_one_recognised() {
        let (expected, origin) = rising_helix();
        let (helix, isometry) = Sinusoid::nearest_helix(&arcs_rising()).expect("a helix");
        assert_eq!((helix, isometry.translation), (expected, origin));
    }

    /// The same arcs from their other end, turning the other way round the axis as they fall.
    #[test]
    fn arcs_falling_the_other_way_are_a_helix() {
        // The top of the helix, 4.8 up the axis.
        const EXPECTED_ORIGIN: Vector3 =
            Vector3::new(101.59999759036238, -196.80000481927524, 303.2000060240941);
        let expected = Sinusoid::new(
            Vector3::new(
                -0.01695455295440158,
                -0.03390910590880284,
                -0.03390910590880285,
            ),
            Vector3::new(2.23607038713742, -1.1180291694746354, -6.024094085368355e-6),
            Vector3::new(-0.745348763587033, -1.4907155994563075, 1.8633899812498267),
            0.3994822425483511,
            94.36993144573788,
        )
        .expect("the coefficients are valid");
        let (curve, isometry) = recognised_within(arcs_rising().reversed(), 2e-2);
        assert_eq!(curve, Curve::Sinusoid(expected));
        assert_eq!(isometry.translation, EXPECTED_ORIGIN);
    }

    #[test]
    fn arcs_rising_round_an_axis_are_not_a_helix_within_their_unevenness() {
        let (curve, _) = recognised_within(arcs_rising(), 1e-2);
        assert!(matches!(curve, Curve::Nurbs(_)), "{curve:?}");
    }

    #[test]
    fn straight_nurbs_is_a_line() {
        let expected = Line::new(4.999999999999998).expect("the length is positive");
        let straight = nurbs(
            vec![0., 0., 0., 1., 1., 1.],
            &[(0., 0.), (1., 0.), (5., 0.)],
            vec![1., 1., 1.],
        );
        assert_eq!(recognised(straight).0, Curve::Line(expected));
    }

    #[test]
    fn a_curve_that_doubles_back_is_not_a_line() {
        let back = nurbs(
            vec![0., 0., 0., 1., 1., 1.],
            &[(0., 0.), (8., 0.), (5., 0.)],
            vec![1., 1., 1.],
        );
        let (curve, _) = recognised(back);
        assert!(matches!(curve, Curve::Nurbs(_)), "{curve:?}");
    }

    #[test]
    fn a_parabola_stays_a_nurbs() {
        let parabola = nurbs(
            vec![0., 0., 0., 1., 1., 1.],
            &[(0., 0.), (1., 2.), (2., 0.)],
            vec![1., 1., 1.],
        );
        let (curve, _) = recognised(parabola);
        assert!(matches!(curve, Curve::Nurbs(_)), "{curve:?}");
    }
}
