/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Curves fitted along a canal whose errors are proven, not sampled: cubics through points at equal
//! steps of a parameter, with the `s` of the ball each point is measured to fitted alongside on the
//! same knots, so that every bound is of polynomials in one parameter.

use golf_core::nurbs::Spline;
use golf_spaces::Point3;
use golf_spaces::Vector1;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::Canal;
use super::FIRST_CUT_STEPS;
use super::MOST_CUT_STEPS;
use super::Poly2;
use super::Radius;
use super::bezier_part;
use super::joined;
use super::power;
use crate::InvalidInput;
use crate::SurfacingError;
use crate::UnsupportedInput;

/// A cubic through points of a curve at equal steps of its parameter, the `s` of the ball each of
/// its points is measured to as a cubic of the same knots, and the curve's proven error.
#[derive(Clone, Debug)]
pub struct BallFit {
    /// The fitted cubic.
    pub curve: Spline<Vector3>,
    /// The `s` of the ball each point of the curve is measured to, on the same knots.
    pub balls: Spline<Vector1>,
    /// How far, in millimetres, the curve may be from the curve it fits, proven.
    pub error: f64,
}

/// A fit of the curve whose point and ball's `s` at `u` are `point(u)`, from the first of `nodes`
/// to the last: a cubic B-spline through points of the curve, with its knot repeated three times
/// at each node, and the balls' `s` as a cubic on the same knots. `error` bounds a Bézier piece's
/// distance from the curve, given its range of `u` and the control points of the piece and of the
/// balls' `s` over it. Every piece of the fit is within `need` by that bound, and the fit's
/// [`BallFit::error`] is the largest bound.
///
/// # Errors
///
/// [`Invalid`](crate::SurfacingError::Invalid) where `nodes` has fewer than two values or does
/// not increase, and [`Unsupported`](crate::SurfacingError::Unsupported) where 512 steps between
/// each pair of nodes do not bring every piece within `need`. Errors of `point` and `error` are
/// passed on.
pub fn fit_on_balls<E: From<SurfacingError>>(
    nodes: &[f64],
    point: impl Fn(f64) -> Result<(Point3, f64), E>,
    error: impl Fn((f64, f64), &[Vector3], &[f64]) -> Result<f64, E>,
    need: f64,
) -> Result<BallFit, E> {
    if nodes.len() < 2
        || nodes
            .windows(2)
            .any(|w| w[0].partial_cmp(&w[1]) != Some(core::cmp::Ordering::Less))
    {
        return Err(SurfacingError::Invalid(InvalidInput::FitRange).into());
    }
    let mut steps = FIRST_CUT_STEPS;
    loop {
        let mut curves = Vec::with_capacity(nodes.len() - 1);
        let mut values = Vec::with_capacity(nodes.len() - 1);
        for w in nodes.windows(2) {
            let (u0, u1) = (w[0], w[1]);
            let parameters = (0..=steps)
                .map(|j| match j == steps {
                    true => u1,
                    false => u0 + (u1 - u0) * j as f64 / steps as f64,
                })
                .collect::<Vec<_>>();
            let samples = parameters
                .iter()
                .map(|u| point(*u))
                .collect::<Result<Vec<_>, E>>()?;
            let points = samples.iter().map(|(p, _)| *p).collect::<Vec<_>>();
            let ss = samples
                .iter()
                .map(|(_, s)| Vector1::new(*s))
                .collect::<Vec<_>>();
            curves.push(
                Spline::interpolate(&parameters, &points, 3, [None, None])
                    .map_err(SurfacingError::from)?,
            );
            values.push(
                Spline::interpolate(&parameters, &ss, 3, [None, None])
                    .map_err(SurfacingError::from)?,
            );
        }
        let curve = joined(curves)?;
        let balls = joined(values)?;
        let mut worst = 0_f64;
        for (piece, s) in curve.bezier_segments().iter().zip(balls.bezier_segments()) {
            let x = piece.points.iter().map(|h| h.point()).collect::<Vec<_>>();
            let s = s.points.iter().map(|h| h.point().0).collect::<Vec<_>>();
            worst = worst.max(error(piece.domain, &x, &s)?);
            if !matches!(
                worst.partial_cmp(&need),
                Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
            ) {
                break;
            }
        }
        if worst <= need {
            return Ok(BallFit {
                curve,
                balls,
                error: worst,
            });
        }
        if steps >= MOST_CUT_STEPS {
            return Err(SurfacingError::Unsupported(UnsupportedInput::CanalCurveFit).into());
        }
        steps *= 2;
    }
}

/// How far the Bézier piece with control points `x`, over `range` of the parameter of `spine`, may
/// be from the pipe of `radius` about `spine`: the surface of the circles of that radius about
/// each of its points, square to it there. `size` is the size of the coordinates. Refuses a
/// rational `spine` and a range outside its domain.
///
/// For the point `c` of the spine at the same parameter, `Ψ = |x - c|² - radius²` and
/// `Γ = (x - c) · c'` are polynomials of the parameter, bounded by their Bernstein coefficients on
/// each piece of the spine the range crosses. `x` is `h = |Γ| / |c'|` from the circle's plane,
/// `|c'|` at least the least of the spine's derivative's Bernstein coefficients along their
/// average direction, and its foot in that plane is within `(|Ψ| + h²) / radius` of the circle, so
/// `x` is within `h + (|Ψ| + h²) / radius` of the pipe. Where the derivative's coefficients do not
/// all point one way, the bound is infinite.
pub fn tube_error(
    spine: &Spline<Vector3>,
    (u0, u1): (f64, f64),
    x: &[Vector3],
    radius: f64,
    size: f64,
) -> Result<f64, SurfacingError> {
    if spine.is_rational() {
        return Err(SurfacingError::Invalid(InvalidInput::RationalPipeCurve));
    }
    let (start, end) = spine.domain();
    if u0 < start || u1 > end || u0.partial_cmp(&u1) != Some(core::cmp::Ordering::Less) {
        return Err(SurfacingError::Invalid(InvalidInput::OutsidePipeRange));
    }
    let local = |u: f64, (a, b): (f64, f64)| (u - a) / (b - a);
    let size_range = rounding::range_size(start, end);
    let parts = spine
        .bezier_segments()
        .iter()
        .filter_map(|segment| {
            let (a, b) = (segment.domain.0.max(u0), segment.domain.1.min(u1));
            (a < b).then(|| {
                let part = bezier_part(x, local(a, (u0, u1)), local(b, (u0, u1)));
                let c = segment.points.iter().map(|h| h.point()).collect::<Vec<_>>();
                // Take differences before restricting the spine. At a turn
                // of the foot, a long section of the curve can project to
                // a tiny interval. Differencing its endpoints loses the
                // tangent. Its constant scale cancels in |Γ| / |c'|.
                let d = c.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>();
                if d.is_empty() {
                    return (false, part, c, vec![Vector3::ZERO]);
                }
                let restrict = |p: &[Vector3]| {
                    bezier_part(p, local(a, segment.domain), local(b, segment.domain))
                };
                (
                    rounding::params_equal(a, b, size_range),
                    part,
                    restrict(&c),
                    restrict(&d),
                )
            })
        })
        .collect::<Vec<_>>();
    let bounds = parts
        .iter()
        .map(|(sliver, part, c, d)| (!sliver).then(|| tube_piece_error(part, c, d, radius, size)))
        .collect::<Vec<_>>();
    // A part within rounding of one knot, its bounds dominated by rounding, is bounded through a
    // part beside it that is not: its points are within their spread of that part's end.
    let error = parts
        .iter()
        .enumerate()
        .map(|(i, (_, part, c, d))| match bounds[i] {
            Some(bound) => bound,
            None => {
                let beside = [i.checked_sub(1), Some(i + 1)]
                    .into_iter()
                    .flatten()
                    .filter_map(|j| bounds.get(j).copied().flatten())
                    .fold(None, |most: Option<f64>, b| {
                        Some(most.map_or(b, |m| m.max(b)))
                    });
                let spread = part
                    .iter()
                    .map(|p| (*p - part[0]).length())
                    .fold(0., f64::max);
                match beside {
                    Some(bound) => bound + spread + rounding::of(size),
                    None => tube_piece_error(part, c, d, radius, size),
                }
            }
        })
        .fold(0_f64, f64::max);
    Ok(error)
}

/// A surface in its own frame, about the z axis: the plane z = 0, the cylinder or sphere of
/// `radius`, the cone whose radius at height z is `radius + slope z`, and the torus whose tube of
/// radius `minor` runs round the circle of radius `major` in the plane z = 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Implicit {
    /// The plane z = 0.
    Plane,
    /// The cylinder about the z axis.
    Cylinder {
        /// The radius, in millimetres.
        radius: f64,
    },
    /// The sphere about the origin.
    Sphere {
        /// The radius, in millimetres.
        radius: f64,
    },
    /// The cone about the z axis.
    Cone {
        /// The radius at z = 0, in millimetres.
        radius: f64,
        /// How much the radius grows for each millimetre of z.
        slope: f64,
    },
    /// The torus about the z axis.
    Torus {
        /// The radius of the circle the tube runs round, in millimetres.
        major: f64,
        /// The tube's radius, in millimetres.
        minor: f64,
    },
}

/// How far the Bézier piece with control points `x`, in the surface's frame, may be from
/// `surface`; `size` is the size of the coordinates. Each distance is a polynomial `g` of the
/// point, bounded by its Bernstein coefficients, over a lower bound of the factor that makes it a
/// distance: a plane's `z`; a cylinder's or sphere's `ρ² - r²` over `r`, `ρ` the distance from the
/// axis or centre; a cone's `ρ² - L²` over the least of `L = radius + slope z`, the distance along
/// the radial line to the cone at the same height; a torus's `w² - 4 major² ρ²` with
/// `w = |x|² + major² - minor²`, over `minor` times the least of `w`. The bound is infinite where
/// that least may not be positive.
pub fn implicit_error(surface: Implicit, x: &[Vector3], size: f64) -> f64 {
    let p = Poly2::along_u(power(x));
    let coordinate = |k: usize| p.product(&Poly2::constant(1.), move |v: Vector3, s: f64| v[k] * s);
    let [px, py, pz] = [coordinate(0), coordinate(1), coordinate(2)];
    let bernstein = |q: &Poly2<f64>| q.bernstein(q.degrees().0, 0).c;
    let largest = |q: &Poly2<f64>| {
        bernstein(q)
            .iter()
            .map(|row| row[0].abs())
            .fold(0., f64::max)
    };
    let least = |q: &Poly2<f64>| {
        bernstein(q)
            .iter()
            .map(|row| row[0])
            .fold(f64::INFINITY, f64::min)
    };
    // Each coefficient is a sum of products of the coordinates' coefficients, then a sum of those
    // in the change to Bernstein coefficients.
    let rounded = |q: &Poly2<f64>, scale: f64| rounding::over(q.count() * x.len() * x.len(), scale);
    let radial = px
        .product(&px, |a, b| a * b)
        .sum(&py.product(&py, |a, b| a * b));
    match surface {
        Implicit::Plane => largest(&pz) + rounded(&pz, size),
        Implicit::Cylinder { radius } => {
            let g = radial.sum(&Poly2::constant(-radius * radius));
            let radial_size = rounding::size_of(x.iter().map(|p| Vector3::new(p.x, p.y, 0.)));
            (largest(&g) + rounded(&g, radial_size * radial_size + radius * radius)) / radius
        }
        Implicit::Sphere { radius } => {
            let g = radial
                .sum(&pz.product(&pz, |a, b| a * b))
                .sum(&Poly2::constant(-radius * radius));
            (largest(&g) + rounded(&g, size * size + radius * radius)) / radius
        }
        Implicit::Cone { radius, slope } => {
            let along = Poly2::constant(radius).sum(&pz.times(slope));
            let way = match least(&along) > 0. {
                true => 1.,
                false => -1.,
            };
            let along = along.times(way);
            let reach = least(&along) - rounded(&along, size * (1. + slope.abs()));
            if reach.is_nan() || reach <= 0. {
                return f64::INFINITY;
            }
            let g = radial.sum(&along.product(&along, |a, b| a * b).times(-1.));
            (largest(&g) + rounded(&g, size * size * (1. + slope * slope))) / reach
        }
        Implicit::Torus { major, minor } => {
            // Write the same quartic as q² + 4 R² (z² - r²), q = w - 2 R².
            // Work about a nearby point on the major circle. For a thin
            // tube the products then have size R² r² instead of R⁴.
            let origin = Vector3::new(x[0].x, x[0].y, 0.).normalize_or(Vector3::X) * major;
            let shifted = x.iter().map(|p| *p - origin).collect::<Vec<_>>();
            let extent = rounding::size_of(shifted.iter().copied());
            let delta = Poly2::along_u(power(&shifted));
            let q = delta
                .dot(&delta)
                .sum(&delta.product(&Poly2::constant(origin), |a, b| 2. * a.dot(b)))
                .sum(&Poly2::constant(-minor * minor));
            let scale = extent * extent + 2. * major * extent + minor * minor;
            let reach = least(&q) + 2. * major * major - rounded(&q, scale + 2. * major * major);
            if reach.is_nan() || reach <= 0. {
                return f64::INFINITY;
            }
            let z = pz
                .product(&pz, |a, b| a * b)
                .sum(&Poly2::constant(-minor * minor));
            let g = q
                .product(&q, |a, b| a * b)
                .sum(&z.times(4. * major * major));
            let terms = scale * scale + 4. * major * major * (extent * extent + minor * minor);
            (largest(&g) + rounded(&g, terms)) / (minor * reach) + rounding::over(4, size + major)
        }
    }
}

/// [`tube_error`]'s bound for the Bézier piece `x` about the Bézier piece `c` of the spine over
/// the same range.
fn tube_piece_error(x: &[Vector3], c: &[Vector3], d: &[Vector3], radius: f64, size: f64) -> f64 {
    // Worked relative to the piece's first point, so that the rounding is of the pipe's size.
    let origin = x[0];
    let shift =
        |p: &[Vector3]| Poly2::along_u(power(&p.iter().map(|q| *q - origin).collect::<Vec<_>>()));
    let (xp, cp) = (shift(x), shift(c));
    let q = xp.sum(&cp.times(-1.));
    let dc = Poly2::along_u(power(d));
    let psi = q.dot(&q).sum(&Poly2::constant(-radius * radius));
    let gamma = q.dot(&dc);
    let hodograph = dc.bernstein(dc.degrees().0, 0);
    let coefficients = hodograph.c.iter().map(|row| row[0]).collect::<Vec<_>>();
    let mean = coefficients.iter().fold(Vector3::ZERO, |sum, v| sum + *v);
    let Some(m) = mean.try_normalize() else {
        return f64::INFINITY;
    };
    let d_most = dc.max_abs();
    let least = coefficients
        .iter()
        .map(|v| v.dot(m))
        .fold(f64::INFINITY, f64::min)
        - rounding::over(coefficients.len() * dc.count(), d_most);
    if least.is_nan() || least <= 0. {
        return f64::INFINITY;
    }
    let largest = |p: &Poly2<f64>| p.bernstein(p.degrees().0, 0).max_abs();
    // Each coefficient is a sum of products of the factors' coefficients, then a sum of those in
    // the change to Bernstein coefficients; and the first point's place adds its rounding to `q`.
    let q_most = q.max_abs();
    let terms = q.count();
    let placed = rounding::over(x.len() + c.len(), size);
    let psi_error = rounding::over(psi.count() * terms, q_most * q_most + radius * radius)
        + 2. * q_most * placed;
    let gamma_error = rounding::over(gamma.count() * terms, q_most * d_most) + d_most * placed;
    let h = (largest(&gamma) + gamma_error) / least;
    let psi = largest(&psi) + psi_error;
    h + (psi + h * h) / radius
}

impl Canal {
    /// How far the Bézier piece with control points `x`, its parameter running with `s` from `s0`
    /// to `s1` over one piece of `radius`, may be from the points `C(s) + by n(s)` at the same `s`:
    /// the first contacts `C` of the balls moved by `by` along the unit normal `n` of the ruled
    /// surface between the two contacts, `n` the direction of `N = (e + (w + m₀) r') × (m₁ - m₀)`.
    /// The ruled surface moved by `by` is the surface of the lines through those points along
    /// `m₁ - m₀`. `size` is the size of the coordinates.
    ///
    /// With `E = x - C`, `E - by n` is `E` less its part `a` along `n` and `by`. Where
    /// `E · N` keeps the sign of `by`, `|a - by| ≤ (|Ψ| + π) / |by|`, with `Ψ = |E|² - by²` and
    /// `π = |E × N|² / |N|²` the square of the part of `E` across `n`; so the distance is within
    /// `(|Ψ| + π) / |by| + √π`. `Ψ`, `E · N` and `E × N` are polynomials of `s`, bounded by their
    /// Bernstein coefficients, and `|N|` is at least the least of `|A + k B|` over the hull of the
    /// radius's slope `k`. Where `by` is zero the distance is `|E|`. The bound is infinite where
    /// `E · N` may change sign or `N` may vanish.
    pub fn chords_offset_error(
        &self,
        radius: &Radius,
        (s0, s1): (f64, f64),
        x: &[Vector3],
        by: f64,
        size: f64,
    ) -> f64 {
        // Worked relative to the piece's first point, so that the rounding is of the move's size.
        let origin = x[0];
        let xp = Poly2::along_u(power(&x.iter().map(|p| *p - origin).collect::<Vec<_>>()));
        let s = [s0, s1 - s0];
        let r = radius.composed(&s);
        let slope = radius.derivative();
        let k = slope.composed(&s);
        let [m0, m1] = self.contacts;
        let contact = Poly2::constant(self.origin - origin)
            .sum(&Poly2::along_u(s.to_vec()).scaled(self.along))
            .sum(&r.scaled(self.centre + m0));
        let e = xp.sum(&contact.times(-1.));
        let largest = |p: &Poly2<f64>| p.bernstein(p.degrees().0, 0).max_abs();
        let largest_vector = |p: &Poly2<Vector3>| p.bernstein(p.degrees().0, 0).max_abs();
        let e_most = e.max_abs();
        let terms = e.count().max(r.count());
        let placed = rounding::over(x.len(), size);
        if by == 0. {
            return largest_vector(&e) + rounding::over(terms * e.count(), e_most) + placed;
        }
        let across = m1 - m0;
        let (a, b) = (self.along.cross(across), (self.centre + m0).cross(across));
        let (k_least, k_most) = slope.hull(s0, s1);
        let nearest = match b.length_squared() > 0. {
            true => (-a.dot(b) / b.length_squared()).clamp(k_least, k_most),
            false => k_least,
        };
        let steepest = k_least.abs().max(k_most.abs());
        let n_least = (a + b * nearest).length() - rounding::of(a.length() + b.length() * steepest);
        if n_least.is_nan() || n_least <= 0. {
            return f64::INFINITY;
        }
        let n = Poly2::constant(a).sum(&k.scaled(b));
        let n_most = n.max_abs();
        let g = e.dot(&n);
        let g_error = rounding::over(g.count() * terms, e_most * n_most) + n_most * placed;
        let keeps = g
            .bernstein(g.degrees().0, 0)
            .c
            .iter()
            .all(|row| row[0] * by.signum() > g_error);
        if !keeps {
            return f64::INFINITY;
        }
        let psi = e.dot(&e).sum(&Poly2::constant(-by * by));
        let psi_error =
            rounding::over(psi.count() * terms, e_most * e_most + by * by) + 2. * e_most * placed;
        let cross = e
            .cross_with(a)
            .sum(&k.product(&e.cross_with(b), |k, v: Vector3| v * k));
        let cross_error = rounding::over(cross.count() * terms, e_most * n_most) + n_most * placed;
        let part = (largest_vector(&cross) + cross_error) / n_least;
        let psi = largest(&psi) + psi_error;
        (psi + part * part) / by.abs() + part
    }
}

impl Poly2<Vector3> {
    /// The cross product of each coefficient with `v`.
    fn cross_with(&self, v: Vector3) -> Self {
        Self {
            c: self
                .c
                .iter()
                .map(|row| row.iter().map(|x| x.cross(v)).collect())
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use golf_core::nurbs::KnotVector;

    use super::*;

    /// A quarter of the circle of radius 5 in the plane z = 0, as a cubic B-spline on [0, 1].
    fn bent() -> Spline<Vector3> {
        let points = (0..=12)
            .map(|k| {
                let a = core::f64::consts::FRAC_PI_2 * f64::from(k) / 12.;
                Vector3::new(
                    5. * golf_spaces::real::cos(a),
                    5. * golf_spaces::real::sin(a),
                    0.,
                )
            })
            .collect::<Vec<_>>();
        let parameters = (0..=12).map(|k| f64::from(k) / 12.).collect::<Vec<_>>();
        Spline::interpolate(&parameters, &points, 3, [None, None]).expect("the points fit")
    }

    #[test]
    fn a_curve_on_a_pipe_is_within_its_proven_error_and_a_curve_off_it_is_not() {
        let spine = bent();
        let radius = 1.;
        // The spine's points moved by the radius along z, and by a little more.
        for (lift, on) in [(radius, true), (radius * 1.01, false)] {
            let fit = fit_on_balls::<SurfacingError>(
                &[0., 1.],
                |u| Ok((spine.point(u) + Vector3::Z * lift, 0.)),
                |range, x, _| tube_error(&spine, range, x, radius, 10.),
                1e-6,
            );
            match on {
                true => {
                    let fit = fit.expect("the lifted curve is on the pipe");
                    assert!(fit.error <= 1e-6);
                }
                false => assert_eq!(
                    fit.map(|_| ()),
                    Err(SurfacingError::Unsupported(UnsupportedInput::CanalCurveFit))
                ),
            }
        }
    }

    /// A piece of curve on the pipe whose range ends a rounding past a knot of the spine is bounded
    /// as the piece that ends at the knot is: the part of the range past the knot is that point.
    #[test]
    fn a_range_ending_a_rounding_past_a_knot_of_the_spine_is_bounded_as_at_the_knot() {
        let spine = bent();
        let radius = 1.;
        let segments = spine.bezier_segments();
        let bound = rounding::over(64, 10.);
        for segment in &segments[..segments.len() - 1] {
            let (start, knot) = segment.domain;
            // The spine's piece before the knot moved along z by the radius: on the pipe.
            let x = segment
                .points
                .iter()
                .map(|h| h.point() + Vector3::Z * radius)
                .collect::<Vec<_>>();
            let mut end = knot;
            for _ in 0..4 {
                let error = tube_error(&spine, (start, end), &x, radius, 10.).expect("inside");
                assert!(error <= bound, "{knot} to {end}: {error}");
                end = end.next_up();
            }
        }
    }

    #[test]
    fn a_short_pipe_interval_retains_its_tangent() {
        let spine = bent();
        let a = 0.4;
        let b = a + rounding::of(1.);
        let radial = spine.derivatives::<2>(a)[1].cross(Vector3::Z).normalize();
        let x = [spine.point(a), spine.point(b)].map(|p| p + radial);
        let error = tube_error(&spine, (a, b), &x, 1., 10.).expect("inside");
        assert!(error < golf_core::part::BASE_TOLERANCE, "{error}");
    }

    #[test]
    fn a_thin_torus_and_a_long_cylinder_keep_local_bounds() {
        let torus = Implicit::Torus {
            major: 150.,
            minor: 5.,
        };
        let rim = [Vector3::new(155., 0., 0.); 4];
        let cylinder = Implicit::Cylinder { radius: 5. };
        let line = [300., 301., 302., 303.].map(|z| Vector3::new(0., 5., z));
        for (surface, points) in [(torus, rim), (cylinder, line)] {
            let size = rounding::size_of(points);
            let bound = implicit_error(surface, &points, size);
            assert!(
                bound < golf_core::part::BASE_TOLERANCE,
                "{surface:?}: {bound}"
            );
        }
    }

    /// Each surface's bound holds at dense samples of a cubic that wanders near it, measured by
    /// each surface's closed form of a point's distance, and a line on a cylinder is bounded by
    /// rounding.
    #[test]
    fn the_implicit_bound_holds_at_dense_samples() {
        let near = |p: Vector3, surface: Implicit| -> f64 {
            let rho = (p.x * p.x + p.y * p.y).sqrt();
            match surface {
                Implicit::Plane => p.z.abs(),
                Implicit::Cylinder { radius } => (rho - radius).abs(),
                Implicit::Sphere { radius } => (p.length() - radius).abs(),
                Implicit::Cone { radius, slope } => {
                    // The distance from the line of the cone in the half plane through the axis.
                    ((rho - radius - slope * p.z) / (1. + slope * slope).sqrt()).abs()
                }
                Implicit::Torus { major, minor } => {
                    (((rho - major) * (rho - major) + p.z * p.z).sqrt() - minor).abs()
                }
            }
        };
        let cases = [
            (
                Implicit::Plane,
                [
                    [0., 0., 0.01],
                    [1., 2., -0.02],
                    [2., 1., 0.03],
                    [3., 3., 0.],
                ],
            ),
            (
                Implicit::Cylinder { radius: 2. },
                [[2.01, 0., 0.], [2., 1., 1.], [1., 1.8, 2.], [0., 2.02, 3.]],
            ),
            (
                Implicit::Sphere { radius: 3. },
                [
                    [3., 0., 0.],
                    [3., 1.5, 0.2],
                    [1.6, 2.7, 0.1],
                    [0., 3.02, 0.],
                ],
            ),
            (
                Implicit::Cone {
                    radius: 2.,
                    slope: 0.5,
                },
                [[2., 0., 0.], [2.4, 0.9, 1.], [1.4, 2.4, 2.], [0., 3.01, 2.]],
            ),
            (
                Implicit::Torus {
                    major: 5.,
                    minor: 1.,
                },
                [
                    [6., 0., 0.],
                    [5.8, 1.6, 0.4],
                    [4.7, 3.6, 0.2],
                    [3.5, 5., 0.9],
                ],
            ),
        ];
        for (surface, points) in cases {
            let x = points.map(|[a, b, c]| Vector3::new(a, b, c));
            let bound = implicit_error(surface, &x, 10.);
            assert!(bound.is_finite(), "{surface:?}");
            for k in 0..=400 {
                let t = f64::from(k) / 400.;
                let p = bezier_point(&x, t);
                let d = near(p, surface);
                assert!(d <= bound, "{surface:?} at {t}: {d} beyond {bound}");
            }
        }
        // A ruling of the cylinder.
        let line = [0., 1., 2., 3.].map(|z| Vector3::new(0., 2., z));
        let bound = implicit_error(Implicit::Cylinder { radius: 2. }, &line, 10.);
        assert!(bound <= rounding::over(64, 100.), "{bound}");
    }

    /// The point at `t` of the Bézier piece with control points `x`.
    fn bezier_point(x: &[Vector3], t: f64) -> Vector3 {
        let mut level = x.to_vec();
        while level.len() > 1 {
            level = level
                .windows(2)
                .map(|w| w[0] * (1. - t) + w[1] * t)
                .collect();
        }
        level[0]
    }

    /// A piece of curve off the pipe over a range within rounding of a knot, on both sides of it,
    /// is bounded by no less than its distance from the pipe.
    #[test]
    fn a_curve_off_the_pipe_over_a_range_at_a_knot_is_not_bounded_below_its_distance() {
        let spine = bent();
        let radius = 1.;
        let segments = spine.bezier_segments();
        let knot = segments[1].domain.1;
        let (u0, u1) = (knot.next_down(), knot.next_up());
        // The spine's point at the knot lifted by twice the radius: the radius off the pipe.
        let x = vec![spine.point(knot) + Vector3::Z * 2. * radius; 4];
        let error = tube_error(&spine, (u0, u1), &x, radius, 10.).expect("inside");
        assert!(error >= radius, "{error}");
    }

    #[test]
    fn the_pipe_bound_holds_at_dense_samples() {
        let spine = bent();
        let radius = 1.;
        // A curve that wanders off the pipe by up to 0.05 and across its circles' planes.
        let x = [
            Vector3::new(5.5, 0., 0.9),
            Vector3::new(5.3, 1.2, 0.5),
            Vector3::new(4.6, 2.4, 1.),
            Vector3::new(3.5, 3.5, 1.05),
        ];
        let (u0, u1) = (0.2, 0.5);
        let bound = tube_error(&spine, (u0, u1), &x, radius, 10.).expect("the range is inside");
        let piece = Spline::new(
            KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false).expect("knots"),
            x.to_vec(),
            None,
        )
        .expect("the piece");
        for k in 0..=400 {
            let p = piece.point(f64::from(k) / 400.);
            // The distance to the pipe by a scan of the spine and a ternary search.
            let d = |u: f64| (p - spine.point(u)).length();
            let best = (0..=2000)
                .map(|i| f64::from(i) / 2000.)
                .min_by(|a, b| d(*a).total_cmp(&d(*b)))
                .expect("samples");
            let (mut a, mut b) = ((best - 5e-4).max(0.), (best + 5e-4).min(1.));
            for _ in 0..200 {
                let (l, r) = (a + (b - a) / 3., b - (b - a) / 3.);
                match d(l) <= d(r) {
                    true => b = r,
                    false => a = l,
                }
            }
            let gap = (d((a + b) / 2.) - radius).abs();
            assert!(
                gap <= bound + rounding::over(64, 10.),
                "{p:?} is {gap} off, beyond {bound}"
            );
        }
    }

    #[test]
    fn the_bound_on_a_moved_chamfers_contact_holds_at_dense_samples() {
        let canal = Canal::new(
            Point3::ZERO,
            Vector3::Y,
            [-Vector3::X, -Vector3::Z],
            true,
            golf_core::geometry::BASE_TOLERANCE,
        )
        .expect("the planes meet at a right angle");
        let radius = Radius {
            start: 0.,
            coefficients: vec![4., -0.4, 0.02],
        };
        let [m0, m1] = canal.contacts;
        let by = 0.5;
        let normal = |s: f64| {
            let k = radius.slope(s);
            let n = (canal.along + (canal.centre + m0) * k)
                .cross(m1 - m0)
                .normalize();
            canal.contact(0, s, radius.at(s)) + n * by
        };
        let (s0, s1) = (2., 6.);
        // A cubic through the moved contact at its ends, bowed off it in the middle.
        let ends = [normal(s0), normal(s1)];
        let x = [
            ends[0],
            ends[0] * (2. / 3.) + ends[1] / 3. + Vector3::new(0.02, 0., 0.01),
            ends[0] / 3. + ends[1] * (2. / 3.) - Vector3::new(0.01, 0., 0.03),
            ends[1],
        ];
        let bound = canal.chords_offset_error(&radius, (s0, s1), &x, by, 10.);
        assert!(bound.is_finite());
        let piece = Spline::new(
            KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false).expect("knots"),
            x.to_vec(),
            None,
        )
        .expect("the piece");
        let worst = (0..=400)
            .map(|k| {
                let u = f64::from(k) / 400.;
                (piece.point(u) - normal(s0 + (s1 - s0) * u)).length()
            })
            .fold(0., f64::max);
        assert!(worst <= bound, "the piece is {worst} off, beyond {bound}");
        assert!(
            worst > bound / 10.,
            "the bound {bound} is far above {worst}"
        );
    }
}
