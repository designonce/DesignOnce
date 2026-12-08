/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Exact solution of three equations in a circle's centre `(x, y)` and radius `r`, each of the
//! form `a (x² + y²) + b r² + l · (x, y, r) + k = 0`, and Newton's method for the systems that also
//! hold curve parameters.

use golf_spaces::Coords;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
use nalgebra::DMatrix;
use nalgebra::DVector;
use nalgebra::Matrix3;

/// `a (x² + y²) + b r² + l · (x, y, r) + k = 0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Quadric {
    pub a: f64,
    pub b: f64,
    pub l: Vector3,
    pub k: f64,
}

/// Relative size under which a coefficient or singular value counts as zero.
const ZERO: f64 = 1e-11;
/// Newton steps polishing a solution of the equations.
const POLISH_STEPS: usize = 16;
/// Newton steps for a system with curve parameters.
const NEWTON_STEPS: usize = 60;
/// How near zero, relative to the size of the unknowns, the residual of a root Newton's method
/// finds must be.
const RESIDUAL: f64 = 1e-10;

impl Quadric {
    pub fn linear(l: Vector3, k: f64) -> Self {
        Self { a: 0., b: 0., l, k }
    }

    pub fn value(&self, z: &Vector3) -> f64 {
        self.a * (z.x * z.x + z.y * z.y) + self.b * z.z * z.z + self.l.dot(*z) + self.k
    }

    fn gradient(&self, z: &Vector3) -> Vector3 {
        Vector3::new(2. * self.a * z.x, 2. * self.a * z.y, 2. * self.b * z.z) + self.l
    }

    /// Along `z0 + s u`, the coefficients of `s²`, `s` and 1.
    fn along(&self, z0: &Vector3, u: &Vector3) -> [f64; 3] {
        let d = Vector3::new(self.a, self.a, self.b);
        [
            (*u * d).dot(*u),
            2. * (*z0 * d).dot(*u) + self.l.dot(*u),
            self.value(z0),
        ]
    }

    /// On the plane `z0 + w1 u + w2 v`, the coefficients of `w1²`, `w1 w2`, `w2²`, `w1`, `w2`
    /// and 1.
    fn on_plane(&self, z0: &Vector3, u: &Vector3, v: &Vector3) -> [f64; 6] {
        let d = Vector3::new(self.a, self.a, self.b);
        [
            (*u * d).dot(*u),
            2. * (*u * d).dot(*v),
            (*v * d).dot(*v),
            2. * (*z0 * d).dot(*u) + self.l.dot(*u),
            2. * (*z0 * d).dot(*v) + self.l.dot(*v),
            self.value(z0),
        ]
    }

    fn leading_size(&self, u: &Vector3) -> f64 {
        let d = Vector3::new(self.a.abs(), self.a.abs(), self.b.abs());
        (*u * d).dot(*u)
    }

    fn scaled(&self, by: f64) -> Self {
        Self {
            a: self.a * by,
            b: self.b * by,
            l: self.l * by,
            k: self.k * by,
        }
    }

    fn minus(&self, other: &Self, times: f64) -> Self {
        Self {
            a: self.a - other.a * times,
            b: self.b - other.b * times,
            l: self.l - other.l * times,
            k: self.k - other.k * times,
        }
    }
}

/// The equations hold along a curve or over a surface of `(x, y, r)`, not at isolated points.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Family {
    /// Some points of it, where they are known.
    pub points: Vec<Vector3>,
    /// Where it is a line through its points, the line's direction.
    pub direction: Option<Vector3>,
}

/// The real `(x, y, r)` where all three equations hold, as candidates for the caller to check, or
/// [`Family`] where the solutions are not isolated points.
pub(super) fn solve(equations: &[Quadric; 3]) -> Result<Vec<Vector3>, Family> {
    let mut rows = equations
        .iter()
        .map(|q| {
            let size = q.a.abs().max(q.b.abs()).max(q.l.abs().max_element());
            if size > 0. { q.scaled(1. / size) } else { *q }
        })
        .collect::<Vec<_>>();
    // Eliminate x² + y², then r², leaving the rows that are linear.
    let mut quadrics = Vec::new();
    for column in [0, 1] {
        let coefficient = |q: &Quadric| if column == 0 { q.a } else { q.b };
        let Some(pivot) = (0..rows.len())
            .filter(|&i| coefficient(&rows[i]).abs() > ZERO)
            .max_by(|&i, &j| {
                coefficient(&rows[i])
                    .abs()
                    .total_cmp(&coefficient(&rows[j]).abs())
            })
        else {
            continue;
        };
        let pivot = rows.remove(pivot);
        rows = rows
            .iter()
            .map(|row| row.minus(&pivot, coefficient(row) / coefficient(&pivot)))
            .collect();
        quadrics.push(pivot);
    }
    let mut linear = Vec::new();
    for row in rows {
        let size = row.l.length();
        if size > rounding::of(1.) {
            linear.push(Quadric::linear(row.l / size, row.k / size));
        } else if row.k.abs() > rounding::of(1. + row.k.abs()) {
            return Ok(Vec::new());
        }
    }
    let Some((z0, basis)) = affine_solutions(&linear) else {
        return Ok(Vec::new());
    };
    let candidates = match basis.as_slice() {
        [] => vec![z0],
        [u] => {
            let along = quadrics.iter().map(|q| q.along(&z0, u)).collect::<Vec<_>>();
            match along
                .iter()
                .zip(&quadrics)
                .filter(|([a, b, _], q)| {
                    let d = Vector3::new(q.a.abs(), q.a.abs(), q.b.abs());
                    let u = u.abs();
                    a.abs() > rounding::of((u * d).dot(u))
                        || b.abs() > rounding::of((2. * z0.abs() * d + q.l.abs()).dot(u))
                })
                .max_by(|(p, _), (q, _)| {
                    p[0].abs()
                        .max(p[1].abs())
                        .total_cmp(&q[0].abs().max(q[1].abs()))
                }) {
                Some((&[a, b, c], q)) => quadratic_roots(a, b, c, q.leading_size(u))
                    .into_iter()
                    .map(|s| z0 + u * s)
                    .collect(),
                // Every quadric is constant along the line: it holds everywhere or nowhere.
                None if along.iter().all(|[_, _, c]| c.abs() <= ZERO) => {
                    return Err(Family {
                        points: vec![z0],
                        direction: Some(*u),
                    });
                }
                None => Vec::new(),
            }
        }
        [u, v] if quadrics.len() == 2 => plane_candidates(&quadrics, &z0, u, v)?,
        _ => {
            return Err(Family {
                points: family_points(equations, &quadrics, &z0, &basis),
                direction: None,
            });
        }
    };
    Ok(candidates
        .into_iter()
        .map(|z| polish(equations, z))
        .collect())
}

/// Points of a family of solutions, the affine solutions of the linear equations being `z0` and
/// the span of `basis`: where the first quadric is met along each basis direction from `z0`, of
/// those where every equation holds.
fn family_points(
    equations: &[Quadric; 3],
    quadrics: &[Quadric],
    z0: &Vector3,
    basis: &[Vector3],
) -> Vec<Vector3> {
    let Some(first) = quadrics.first() else {
        return vec![*z0];
    };
    basis
        .iter()
        .flat_map(|u| {
            let [a, b, c] = first.along(z0, u);
            quadratic_roots(a, b, c, first.leading_size(u))
                .into_iter()
                .map(move |s| polish(equations, z0 + u * s))
        })
        .filter(|z| {
            let size = 1. + z.length();
            equations.iter().all(|q| q.value(z).abs() <= ZERO * size)
        })
        .collect()
}

/// A point and a basis of the solutions of the linear equations, or `None` where they disagree.
fn affine_solutions(linear: &[Quadric]) -> Option<(Vector3, Vec<Vector3>)> {
    let mut matrix = Matrix3::zeros();
    let mut rhs = nalgebra::Vector3::zeros();
    for (i, row) in linear.iter().take(3).enumerate() {
        matrix.set_row(i, &nalgebra::Vector3::from(row.l).transpose());
        rhs[i] = -row.k;
    }
    let svd = matrix.svd(true, true);
    let (u, v_t) = (svd.u?, svd.v_t?);
    let mut z0 = Vector3::ZERO;
    let mut basis = Vec::new();
    for i in 0..3 {
        let sigma = svd.singular_values[i];
        let direction = Vector3::from(v_t.row(i).transpose());
        if sigma > ZERO {
            z0 += direction * (u.column(i).dot(&rhs) / sigma);
        } else {
            basis.push(direction);
        }
    }
    let consistent = linear
        .iter()
        .all(|row| row.value(&z0).abs() <= 1e-9 * (1. + z0.length()));
    consistent.then_some((z0, basis))
}

/// The roots of `a s² + b s + c`, with the turning point standing in for a double root that
/// rounding has pushed off the axis.
fn quadratic_roots(a: f64, b: f64, c: f64, leading_size: f64) -> Vec<f64> {
    if a.abs() <= rounding::floor(leading_size) {
        return if b == 0. { Vec::new() } else { vec![-c / b] };
    }
    let discriminant = b * b - 4. * a * c;
    if discriminant < 0. {
        return vec![-b / (2. * a)];
    }
    let q = -0.5 * (b + discriminant.sqrt().copysign(b));
    if q == 0. {
        vec![0.]
    } else {
        vec![q / a, c / q]
    }
}

/// The points where two conics on the plane `z0 + w1 u + w2 v` meet, from the resultant that
/// eliminates `w2`.
fn plane_candidates(
    quadrics: &[Quadric],
    z0: &Vector3,
    u: &Vector3,
    v: &Vector3,
) -> Result<Vec<Vector3>, Family> {
    // A turn of the basis by an angle no input favours keeps the w2² terms from vanishing.
    let (sin, cos) = real::sin_cos(0.613_f64);
    let (u, v) = (u * cos + v * sin, v * cos - u * sin);
    let [p, q] = [quadrics[0], quadrics[1]].map(|quadric| quadric.on_plane(z0, &u, &v));
    // Each conic as α w2² + β(w1) w2 + γ(w1), β and γ polynomials in w1, highest first.
    let alpha = |c: &[f64; 6]| c[2];
    let beta = |c: &[f64; 6]| vec![c[1], c[4]];
    let gamma = |c: &[f64; 6]| vec![c[0], c[3], c[5]];
    let eliminate = |p: [f64; 6], q: [f64; 6], op: fn(f64, f64) -> f64| {
        let combine = |p: &[f64], q: &[f64]| poly_combine(p, q, op);
        let ag = combine(
            &poly_scale(&gamma(&q), alpha(&p)),
            &poly_scale(&gamma(&p), alpha(&q)),
        );
        let ab = combine(
            &poly_scale(&beta(&q), alpha(&p)),
            &poly_scale(&beta(&p), alpha(&q)),
        );
        let bg = combine(
            &poly_mul(&beta(&p), &gamma(&q)),
            &poly_mul(&beta(&q), &gamma(&p)),
        );
        combine(&poly_mul(&ag, &ag), &poly_mul(&ab, &bg))
    };
    let resultant = eliminate(p, q, std::ops::Sub::sub);
    // With absolute factors and additions, each coefficient sums its products before cancellation.
    let products = eliminate(p.map(f64::abs), q.map(f64::abs), std::ops::Add::add);
    let largest_sum = products.iter().copied().fold(0., f64::max);
    let size = resultant.iter().fold(0f64, |m, c| m.max(c.abs()));
    // The two conics share a curve.
    if size <= rounding::of(largest_sum) {
        return Err(Family::default());
    }
    Ok(real_roots(&resultant, &products)
        .into_iter()
        .flat_map(|w1| {
            [
                (p, quadrics[0].leading_size(&v)),
                (q, quadrics[1].leading_size(&v)),
            ]
            .into_iter()
            .flat_map(move |(c, leading_size)| {
                let b = c[1] * w1 + c[4];
                let g = c[0] * w1 * w1 + c[3] * w1 + c[5];
                let size = (c[1] * w1).abs() + c[4].abs() + c[2].abs();
                match c[2].abs().max(b.abs()) > rounding::of(size) {
                    true => quadratic_roots(c[2], b, g, leading_size)
                        .into_iter()
                        .map(|w2| (w1, w2))
                        .collect::<Vec<_>>(),
                    false => Vec::new(),
                }
            })
        })
        .map(|(w1, w2)| z0 + u * w1 + v * w2)
        .collect())
}

fn poly_scale(p: &[f64], by: f64) -> Vec<f64> {
    p.iter().map(|c| c * by).collect()
}

/// Combines polynomials aligned at their constant terms.
fn poly_combine(p: &[f64], q: &[f64], op: fn(f64, f64) -> f64) -> Vec<f64> {
    let n = p.len().max(q.len());
    let at = |s: &[f64], i: usize| {
        if i + s.len() >= n {
            s[i + s.len() - n]
        } else {
            0.
        }
    };
    (0..n).map(|i| op(at(p, i), at(q, i))).collect()
}

fn poly_mul(p: &[f64], q: &[f64]) -> Vec<f64> {
    let mut product = vec![0.; p.len() + q.len() - 1];
    for (i, a) in p.iter().enumerate() {
        for (j, b) in q.iter().enumerate() {
            product[i + j] += a * b;
        }
    }
    product
}

/// The real roots of a polynomial, highest coefficient first, from its companion matrix. Roots of
/// a pair that rounding has pushed just off the real axis are kept, as their real part.
fn real_roots(coefficients: &[f64], sizes: &[f64]) -> Vec<f64> {
    let size = coefficients.iter().fold(0f64, |m, c| m.max(c.abs()));
    let Some(lead) = coefficients.iter().position(|c| c.abs() > 1e-13 * size) else {
        return Vec::new();
    };
    let p = &coefficients[lead..];
    match p.len() {
        0 | 1 => Vec::new(),
        2 => vec![-p[1] / p[0]],
        3 => quadratic_roots(p[0], p[1], p[2], sizes[lead]),
        n => {
            let degree = n - 1;
            let companion = DMatrix::from_fn(degree, degree, |i, j| match (i, j) {
                (0, j) => -p[j + 1] / p[0],
                (i, j) if i == j + 1 => 1.,
                _ => 0.,
            });
            companion
                .complex_eigenvalues()
                .iter()
                .filter(|root| root.im.abs() <= 1e-5 * (1. + root.re.abs()))
                .map(|root| polish_root(p, root.re))
                .collect()
        }
    }
}

fn polish_root(p: &[f64], mut t: f64) -> f64 {
    for _ in 0..8 {
        let (value, slope) = p.iter().fold((0., 0.), |(v, d), c| (v * t + c, d * t + v));
        if slope == 0. {
            break;
        }
        let next = t - value / slope;
        if !next.is_finite() {
            break;
        }
        t = next;
    }
    t
}

/// `z` moved by Newton's method on the equations while that brings them closer to holding.
fn polish(equations: &[Quadric; 3], mut z: Vector3) -> Vector3 {
    let residual = |z: &Vector3| Vector3::from_fn(|i| equations[i].value(z));
    for _ in 0..POLISH_STEPS {
        let now = residual(&z);
        let jacobian = Matrix3::from_fn(|i, j| equations[i].gradient(&z)[j]);
        let Some(step) = jacobian.lu().solve(&nalgebra::Vector3::from(-now)) else {
            break;
        };
        let next = z + Vector3::from(step);
        if residual(&next).length() >= now.length() {
            break;
        }
        z = next;
    }
    z
}

/// The root of `f` that Newton's method reaches from `z`, with a forward-difference Jacobian and
/// steps halved until the residual falls, each component `j` of `spans` kept inside its span;
/// `None` unless the residual is within [`RESIDUAL`] of zero, relative to `z`, where it settles.
pub(super) fn newton(
    f: impl Fn(&DVector<f64>) -> DVector<f64>,
    mut z: DVector<f64>,
    spans: &[(usize, (f64, f64))],
) -> Option<DVector<f64>> {
    let met = |value: &DVector<f64>, z: &DVector<f64>| value.norm() <= RESIDUAL * (1. + z.norm());
    let inside = |mut z: DVector<f64>| {
        for &(j, (a, b)) in spans {
            z[j] = z[j].clamp(a.min(b), a.max(b));
        }
        z
    };
    let mut now = f(&z);
    for _ in 0..NEWTON_STEPS {
        if now.norm() <= 1e-14 * (1. + z.norm()) {
            return Some(z);
        }
        let n = z.len();
        let mut jacobian = DMatrix::zeros(now.len(), n);
        for j in 0..n {
            let h = 1e-7 * (1. + z[j].abs());
            let mut moved = z.clone();
            moved[j] += h;
            jacobian.set_column(j, &((f(&moved) - &now) / h));
        }
        let step = jacobian.svd(true, true).solve(&-&now, 1e-14).ok()?;
        let mut scale = 1.;
        let (next, value) = loop {
            let next = inside(&z + &step * scale);
            let value = f(&next);
            if value.norm() < now.norm() || scale < 1e-3 {
                break (next, value);
            }
            scale *= 0.5;
        };
        let settled = (&next - &z).norm() <= 1e-15 * (1. + z.norm());
        z = next;
        now = value;
        if settled {
            break;
        }
    }
    met(&now, &z).then_some(z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_root_survives_when_the_leading_term_exceeds_its_error() {
        let cone = Quadric {
            a: 1.,
            b: -1.,
            l: Vector3::X,
            k: 0.,
        };
        for (tilt, count) in [(0., 1), (64. * f64::EPSILON, 2)] {
            let roots = solve(&[
                cone,
                Quadric::linear(Vector3::Y, 0.),
                Quadric::linear(Vector3::new(1., 0., -1. - tilt), 0.),
            ])
            .expect("a line crosses the quadric at isolated points");
            assert_eq!(roots.len(), count);
            assert!(roots.contains(&Vector3::ZERO));
        }
    }

    #[test]
    fn an_eliminated_row_can_still_fix_a_coordinate_or_exclude_all_roots() {
        let first = Quadric {
            a: 1.,
            b: 0.,
            l: Vector3::ZERO,
            k: 0.,
        };
        let plane = Quadric::linear(Vector3::Z, 0.);
        for delta in [0.5e-12, 2e-12] {
            let row = Quadric {
                l: Vector3::X * delta,
                ..first
            };
            let roots = solve(&[first, row, plane]);
            if delta < 1e-12 {
                assert!(roots.is_err());
            } else {
                assert_eq!(roots, Ok(vec![Vector3::ZERO]));
            }
            let row = Quadric { k: delta, ..first };
            let roots = solve(&[first, row, plane]);
            if delta < 1e-12 {
                assert!(roots.is_err());
            } else {
                assert_eq!(roots, Ok(Vec::new()));
            }
        }
    }

    #[test]
    fn a_line_within_rounding_of_the_cone_has_a_family_of_solutions() {
        let cone = Quadric {
            a: 1.,
            b: -1.,
            l: Vector3::ZERO,
            k: 0.,
        };
        let intersections = |tilt| {
            solve(&[
                cone,
                Quadric::linear(Vector3::Y, 0.),
                Quadric::linear(Vector3::new(1., 0., -1. - tilt), 0.),
            ])
        };
        assert!(intersections(0.5e-12).is_err());
        assert_eq!(intersections(2e-12), Ok(vec![Vector3::ZERO]));
    }

    #[test]
    fn conics_with_a_common_line_give_a_family() {
        // On y = 0 these factor as (x-r)(x+r) and (x-r)(x+r+1.3).
        let first = Quadric {
            a: 1.,
            b: -1.,
            l: Vector3::ZERO,
            k: 0.,
        };
        let second = Quadric {
            l: Vector3::new(1.3, 0., -1.3),
            ..first
        };
        let intersections = |offset| {
            plane_candidates(
                &[
                    first,
                    Quadric {
                        k: offset,
                        ..second
                    },
                ],
                &Vector3::ZERO,
                &Vector3::X,
                &Vector3::Z,
            )
        };
        assert_eq!(intersections(0.), Err(Family::default()));
        assert_eq!(intersections(0.5e-12), Err(Family::default()));
        assert!(intersections(1e-10).is_ok());
    }
}
