/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! NURBS curves and surfaces as XT stores them, evaluated by de Boor's algorithm.

use crate::model::vec::Vec3;

/// Why NURBS data cannot be used.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NurbsError {
    /// The degree, given, is 0 or above [`MAX_DEGREE`].
    #[error("degree {0} is not between 1 and {MAX_DEGREE}")]
    Degree(usize),
    /// The multiplicities do not add up to `vertices + degree + 1`, or there are no more vertices
    /// than the degree.
    #[error("{knots} knots do not suit {vertices} vertices of degree {degree}")]
    KnotCount {
        /// The sum of the multiplicities.
        knots: usize,
        /// The number of vertices.
        vertices: usize,
        /// The degree.
        degree: usize,
    },
    /// The knot values do not increase strictly or are not finite, a multiplicity is 0, or there
    /// are not as many multiplicities as values.
    #[error("knots decrease, or a multiplicity is 0")]
    Knots,
    /// The number of vertex values is not the number of vertices times `dim`.
    #[error("{values} values do not make {vertices} vertices of dimension {dim}")]
    VertexCount {
        /// The number of values given.
        values: usize,
        /// The number of vertices the knots are for.
        vertices: usize,
        /// The number of values per vertex.
        dim: usize,
    },
    /// The number of values per vertex, given, does not give 2D or 3D points (with one more for
    /// the weight of a rational spline), or a surface's points are not 3D.
    #[error("vertex dimension {0} is not 2, 3 or 4")]
    Dimension(usize),
    /// A weight is not positive, a value is not finite, or the vertex count overflows.
    #[error("a weight is not positive, or a value is not finite")]
    Value,
    /// The first and last knots of the valid range are equal.
    #[error("the valid parameter range is empty")]
    EmptyRange,
}

/// The highest degree read: Parasolid allows 25; this also bounds the work of one evaluation.
pub const MAX_DEGREE: usize = 32;
const CUBIC_BASIS_SIZE: usize = 4;

/// A knot vector as XT stores it, distinct values with multiplicities, and its expansion.
#[derive(Clone, Debug, PartialEq)]
pub struct Knots {
    /// The degree of the spline, from 1 to [`MAX_DEGREE`].
    pub degree: usize,
    /// The distinct knots, increasing.
    pub values: Vec<f64>,
    /// How many times each of `values` is repeated in the expanded vector; none is 0.
    pub multiplicities: Vec<usize>,
    /// Whether the spline is periodic: [`wrap`](Self::wrap) then moves a parameter by whole
    /// periods instead of clamping it.
    pub periodic: bool,
    expanded: Vec<f64>,
}

impl Knots {
    /// Checks the knots against the number of vertices: the expanded vector has `vertices +
    /// degree + 1` entries.
    pub fn new(
        degree: usize,
        values: Vec<f64>,
        multiplicities: Vec<usize>,
        vertices: usize,
        periodic: bool,
    ) -> Result<Self, NurbsError> {
        if degree == 0 || degree > MAX_DEGREE {
            return Err(NurbsError::Degree(degree));
        }
        if values.len() != multiplicities.len()
            || values.iter().any(|v| !v.is_finite())
            || values.windows(2).any(|w| w[0] >= w[1])
            || multiplicities.contains(&0)
        {
            return Err(NurbsError::Knots);
        }
        let total = multiplicities
            .iter()
            .try_fold(0_usize, |total, &m| total.checked_add(m))
            .ok_or(NurbsError::Knots)?;
        if Some(total) != vertices.checked_add(degree + 1) || vertices <= degree {
            return Err(NurbsError::KnotCount {
                knots: total,
                vertices,
                degree,
            });
        }
        let expanded: Vec<f64> = values
            .iter()
            .zip(&multiplicities)
            .flat_map(|(&value, &m)| std::iter::repeat_n(value, m))
            .collect();
        let knots = Self {
            degree,
            values,
            multiplicities,
            periodic,
            expanded,
        };
        let [lo, hi] = knots.range();
        if lo >= hi {
            return Err(NurbsError::EmptyRange);
        }
        Ok(knots)
    }

    /// The knot vector with each knot repeated by its multiplicity.
    pub fn expanded(&self) -> &[f64] {
        &self.expanded
    }

    /// The valid range, from knot `degree` to knot `n_knots - 1 - degree` of the expanded vector.
    pub fn range(&self) -> [f64; 2] {
        let k = &self.expanded;
        [k[self.degree], k[k.len() - 1 - self.degree]]
    }

    /// The number of vertices these knots are for.
    pub fn vertices(&self) -> usize {
        self.expanded.len() - self.degree - 1
    }

    /// The parameter moved into the valid range by whole periods when periodic, else clamped.
    pub fn wrap(&self, t: f64) -> f64 {
        let [lo, hi] = self.range();
        if self.periodic {
            let period = hi - lo;
            let wrapped = lo + (t - lo).rem_euclid(period);
            if wrapped >= hi { lo } else { wrapped }
        } else {
            t.clamp(lo, hi)
        }
    }

    /// The span `s` with `expanded[s] <= t < expanded[s + 1]` inside the valid range, for `t` in
    /// the valid range.
    fn span(&self, t: f64) -> usize {
        let k = &self.expanded;
        let lo = self.degree;
        let hi = k.len() - 2 - self.degree;
        // The last span whose start is at or below t, kept inside [lo, hi].
        let after = k[lo..=hi].partition_point(|&knot| knot <= t);
        (lo + after).saturating_sub(1).clamp(lo, hi)
    }

    /// The non-zero basis functions at `t` and their first derivatives, with the span they start
    /// at: `values[j]` belongs to vertex `span - degree + j`.
    fn basis<const N: usize>(&self, t: f64) -> (usize, [f64; N], [f64; N]) {
        let p = self.degree;
        let k = &self.expanded;
        let s = self.span(t);
        // In A2.3 of The NURBS Book, each column needs only the preceding column. The first
        // derivatives use the quotients already computed in the last iteration.
        let mut values = [0.0; N];
        let mut derivs = [0.0; N];
        let mut left = [0.0; N];
        let mut right = [0.0; N];
        values[0] = 1.0;
        for j in 1..=p {
            left[j] = t - k[s + 1 - j];
            right[j] = k[s + j] - t;
            let mut saved = 0.0;
            for r in 0..j {
                let denominator = right[r + 1] + left[j - r];
                let quotient = if denominator == 0.0 {
                    0.0
                } else {
                    values[r] / denominator
                };
                derivs[r] = quotient;
                values[r] = saved + right[r + 1] * quotient;
                saved = left[j - r] * quotient;
            }
            values[j] = saved;
        }
        let mut previous = 0.0;
        for derivative in &mut derivs[..=p] {
            let quotient = *derivative;
            *derivative = ((0.0 + previous) - quotient) * p as f64;
            previous = quotient;
        }
        (s, values, derivs)
    }
}

/// Homogeneous control points: `[w x, w y, w z, w]`, with `w = 1` for a non-rational spline.
fn homogeneous(
    values: &[f64],
    count: usize,
    vertex_dim: usize,
    rational: bool,
) -> Result<(Vec<[f64; 4]>, usize), NurbsError> {
    let space_dim = if rational {
        vertex_dim.checked_sub(1)
    } else {
        Some(vertex_dim)
    };
    let space_dim = match space_dim {
        Some(d @ (2 | 3)) => d,
        _ => return Err(NurbsError::Dimension(vertex_dim)),
    };
    if Some(values.len()) != count.checked_mul(vertex_dim) {
        return Err(NurbsError::VertexCount {
            values: values.len(),
            vertices: count,
            dim: vertex_dim,
        });
    }
    let points = values
        .chunks_exact(vertex_dim)
        .map(|c| {
            let w = if rational { c[vertex_dim - 1] } else { 1.0 };
            let mut h = [0.0, 0.0, 0.0, w];
            h[..space_dim].copy_from_slice(&c[..space_dim]);
            if h.iter().any(|x| !x.is_finite()) || w <= 0.0 {
                return Err(NurbsError::Value);
            }
            Ok(h)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((points, space_dim))
}

/// A B-spline curve, rational or not, in 3D or in a surface's parameter plane (2D).
#[derive(Clone, Debug, PartialEq)]
pub struct NurbsCurve {
    /// The knots, which give the number of vertices.
    pub knots: Knots,
    /// 2 for a curve in a parameter plane, whose points have z = 0; else 3.
    pub dim: usize,
    /// Whether the vertices have weights.
    pub rational: bool,
    /// The NURBS node's `closed`; `false` when unset.
    pub closed: bool,
    /// `knot_type` as stored: 1 unset, 2 non-uniform, 3 uniform, 4 quasi-uniform, 5 piecewise
    /// Bezier, 6 Bezier ends.
    pub knot_type: Option<i64>,
    /// `curve_form` as stored: 1 unset, 2 arbitrary, 3 polyline, 4 circular arc, 5 elliptic arc,
    /// 6 parabolic arc, 7 hyperbolic arc.
    pub curve_form: Option<i64>,
    homogeneous: Vec<[f64; 4]>,
}

impl NurbsCurve {
    /// A curve from XT's vertex array: `vertex_dim` values per vertex, the last of which is the
    /// weight when `rational`, with the others multiplied by it.
    pub fn new(
        knots: Knots,
        vertex_values: &[f64],
        vertex_dim: usize,
        rational: bool,
    ) -> Result<Self, NurbsError> {
        let (homogeneous, dim) =
            homogeneous(vertex_values, knots.vertices(), vertex_dim, rational)?;
        Ok(Self {
            knots,
            dim,
            rational,
            closed: false,
            knot_type: None,
            curve_form: None,
            homogeneous,
        })
    }

    /// The control points, divided by their weights.
    pub fn poles(&self) -> Vec<Vec3> {
        self.homogeneous
            .iter()
            .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
            .collect()
    }

    /// The weights, all 1 for a non-rational curve.
    pub fn weights(&self) -> Vec<f64> {
        self.homogeneous.iter().map(|h| h[3]).collect()
    }

    /// The point and first derivative at `t`, moved into the valid range as [`Knots::wrap`] does.
    pub fn eval(&self, t: f64) -> (Vec3, Vec3) {
        if self.knots.degree < CUBIC_BASIS_SIZE {
            self.eval_with_basis::<CUBIC_BASIS_SIZE>(t)
        } else {
            self.eval_with_basis::<{ MAX_DEGREE + 1 }>(t)
        }
    }

    fn eval_with_basis<const N: usize>(&self, t: f64) -> (Vec3, Vec3) {
        let t = self.knots.wrap(t);
        let p = self.knots.degree;
        let (s, n, dn) = self.knots.basis::<N>(t);
        let mut h = [0.0; 4];
        let mut dh = [0.0; 4];
        for j in 0..=p {
            let c = self.homogeneous[s - p + j];
            for i in 0..4 {
                h[i] += n[j] * c[i];
                dh[i] += dn[j] * c[i];
            }
        }
        rational_point(h, dh)
    }
}

/// The Cartesian point and derivative from a homogeneous point and its derivative.
fn rational_point(h: [f64; 4], dh: [f64; 4]) -> (Vec3, Vec3) {
    let w = h[3];
    let p = [h[0] / w, h[1] / w, h[2] / w];
    let d = [
        (dh[0] - p[0] * dh[3]) / w,
        (dh[1] - p[1] * dh[3]) / w,
        (dh[2] - p[2] * dh[3]) / w,
    ];
    (p, d)
}

/// A B-spline surface, rational or not. Vertices are stored with u varying slowest, as XT
/// stores them: vertex `(i, j)` is at `i * n_v + j`.
#[derive(Clone, Debug, PartialEq)]
pub struct NurbsSurface {
    /// The knots in `u`, which give [`n_u`](Self::n_u).
    pub u_knots: Knots,
    /// The knots in `v`, which give [`n_v`](Self::n_v).
    pub v_knots: Knots,
    /// Whether the vertices have weights.
    pub rational: bool,
    /// The NURBS node's `u_closed`; `false` when unset.
    pub u_closed: bool,
    /// The NURBS node's `v_closed`; `false` when unset.
    pub v_closed: bool,
    /// `surface_form` as stored: 1 unset, 2 arbitrary, 3 planar, 4 cylindrical, 5 conical,
    /// 6 spherical, 7 toroidal, 8 surface of revolution, 9 ruled, 10 quadric, 11 swept.
    pub surface_form: Option<i64>,
    /// `u_knot_type` as stored, with the codes of [`NurbsCurve::knot_type`].
    pub u_knot_type: Option<i64>,
    /// `v_knot_type` as stored, with the codes of [`NurbsCurve::knot_type`].
    pub v_knot_type: Option<i64>,
    homogeneous: Vec<[f64; 4]>,
}

impl NurbsSurface {
    /// A surface from XT's vertex array of `n_u * n_v` vertices: `vertex_dim` values per vertex,
    /// the last of which is the weight when `rational`, with the others multiplied by it. The
    /// points must be 3D. `closed`, `surface_form` and the knot types start unset.
    ///
    /// # Errors
    ///
    /// [`NurbsError::Dimension`] when the points are not 3D, [`NurbsError::VertexCount`] when
    /// there are not `n_u * n_v` vertices, and [`NurbsError::Value`] for a weight that is not
    /// positive or a value that is not finite.
    pub fn new(
        u_knots: Knots,
        v_knots: Knots,
        vertex_values: &[f64],
        vertex_dim: usize,
        rational: bool,
    ) -> Result<Self, NurbsError> {
        let count = u_knots
            .vertices()
            .checked_mul(v_knots.vertices())
            .ok_or(NurbsError::Value)?;
        let (homogeneous, dim) = homogeneous(vertex_values, count, vertex_dim, rational)?;
        if dim != 3 {
            return Err(NurbsError::Dimension(vertex_dim));
        }
        Ok(Self {
            u_knots,
            v_knots,
            rational,
            u_closed: false,
            v_closed: false,
            surface_form: None,
            u_knot_type: None,
            v_knot_type: None,
            homogeneous,
        })
    }

    /// The number of vertices in `u`.
    pub fn n_u(&self) -> usize {
        self.u_knots.vertices()
    }

    /// The number of vertices in `v`.
    pub fn n_v(&self) -> usize {
        self.v_knots.vertices()
    }

    /// The control point `(i, j)`, divided by its weight, and the weight.
    pub fn pole(&self, i: usize, j: usize) -> Option<(Vec3, f64)> {
        if j >= self.n_v() {
            return None;
        }
        let h = self.homogeneous.get(i * self.n_v() + j)?;
        Some(([h[0] / h[3], h[1] / h[3], h[2] / h[3]], h[3]))
    }

    /// The point and first partial derivatives at `(u, v)`, each moved into its valid range as
    /// [`Knots::wrap`] does.
    pub fn eval(&self, u: f64, v: f64) -> (Vec3, Vec3, Vec3) {
        if self.u_knots.degree.max(self.v_knots.degree) < CUBIC_BASIS_SIZE {
            self.eval_with_basis::<CUBIC_BASIS_SIZE>(u, v)
        } else {
            self.eval_with_basis::<{ MAX_DEGREE + 1 }>(u, v)
        }
    }

    fn eval_with_basis<const N: usize>(&self, u: f64, v: f64) -> (Vec3, Vec3, Vec3) {
        let u = self.u_knots.wrap(u);
        let v = self.v_knots.wrap(v);
        let (pu, pv) = (self.u_knots.degree, self.v_knots.degree);
        let (su, nu, dnu) = self.u_knots.basis::<N>(u);
        let (sv, nv, dnv) = self.v_knots.basis::<N>(v);
        let n_v = self.n_v();
        let mut h = [0.0; 4];
        let mut hu = [0.0; 4];
        let mut hv = [0.0; 4];
        for a in 0..=pu {
            let row = (su - pu + a) * n_v;
            for b in 0..=pv {
                let c = self.homogeneous[row + sv - pv + b];
                let (w, wu, wv) = (nu[a] * nv[b], dnu[a] * nv[b], nu[a] * dnv[b]);
                for i in 0..4 {
                    h[i] += w * c[i];
                    hu[i] += wu * c[i];
                    hv[i] += wv * c[i];
                }
            }
        }
        let (p, du) = rational_point(h, hu);
        let (_, dv) = rational_point(h, hv);
        (p, du, dv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::vec;

    /// How far a point evaluated on a spline of unit size may be from its closed form by rounding.
    const ROUNDING: f64 = 1e-14;

    /// A quarter circle of radius 1 as a rational quadratic Bezier curve.
    fn quarter_circle() -> NurbsCurve {
        let knots = Knots::new(2, vec![0.0, 1.0], vec![3, 3], 3, false).expect("valid knots");
        let w = std::f64::consts::FRAC_1_SQRT_2;
        // XT stores x, y, z multiplied by the weight, then the weight.
        let values = [1.0, 0.0, 0.0, 1.0, w, w, 0.0, w, 0.0, 1.0, 0.0, 1.0];
        NurbsCurve::new(knots, &values, 4, true).expect("valid curve")
    }

    #[test]
    fn a_rational_quadratic_traces_a_circle() {
        let curve = quarter_circle();
        assert_eq!(curve.weights(), [1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]);
        assert_eq!(curve.poles()[1], [1.0, 1.0, 0.0]);
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let (p, d) = curve.eval(t);
            assert!(
                (vec::norm(p) - 1.0).abs() <= ROUNDING,
                "{p:?} is on the circle"
            );
            assert!(vec::dot(p, d).abs() <= ROUNDING, "{d:?} is tangent");
        }
        let (mid, _) = curve.eval(0.5);
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!(vec::dist(mid, [half, half, 0.0]) <= ROUNDING, "{mid:?}");
    }

    #[test]
    fn the_derivative_matches_a_difference_of_points() {
        // A cubic with an interior knot of multiplicity 1.
        let knots =
            Knots::new(3, vec![0.0, 0.4, 1.0], vec![4, 1, 4], 5, false).expect("valid knots");
        let values = [
            0.0, 0.0, 0.0, 1.0, 2.0, 0.0, 2.0, -1.0, 1.0, 3.0, 0.5, 0.0, 4.0, 0.0, 2.0,
        ];
        let curve = NurbsCurve::new(knots, &values, 3, false).expect("valid curve");
        // The difference quotient's own error for this curve's third derivative at this step.
        const DIFFERENCE: f64 = 1e-7;
        for t in [0.1, 0.39, 0.41, 0.8] {
            let h = 1e-5;
            let (a, _) = curve.eval(t - h);
            let (b, _) = curve.eval(t + h);
            let (_, d) = curve.eval(t);
            let quotient = vec::scale(vec::sub(b, a), 0.5 / h);
            assert!(
                vec::dist(d, quotient) <= DIFFERENCE,
                "{t}: {d:?} {quotient:?}"
            );
        }
        // A clamped curve starts and ends at its end vertices.
        assert_eq!(curve.eval(0.0).0, [0.0, 0.0, 0.0]);
        assert!(vec::dist(curve.eval(1.0).0, [4.0, 0.0, 2.0]) <= ROUNDING);
    }

    #[test]
    fn a_periodic_curve_repeats_every_period() {
        // Degree 2, 5 vertices with the first 2 repeated at the end, uniform knots: the stored
        // form of a periodic curve, whose valid range is [0, 3].
        let knots = Knots::new(2, (-2..=5).map(f64::from).collect(), vec![1; 8], 5, true)
            .expect("valid knots");
        assert_eq!(knots.range(), [0.0, 3.0]);
        let values = [0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0];
        let curve = NurbsCurve::new(knots, &values, 2, false).expect("valid curve");
        let (a, da) = curve.eval(0.7);
        let (b, db) = curve.eval(3.7);
        let (c, _) = curve.eval(-2.3);
        assert!(vec::dist(a, b) <= ROUNDING && vec::dist(a, c) <= ROUNDING);
        assert!(vec::dist(da, db) <= ROUNDING);
    }

    #[test]
    fn bad_counts_are_refused() {
        assert_eq!(
            Knots::new(2, vec![0.0, 1.0], vec![3, 3], 4, false),
            Err(NurbsError::KnotCount {
                knots: 6,
                vertices: 4,
                degree: 2
            })
        );
        assert_eq!(
            Knots::new(2, vec![1.0, 0.0], vec![3, 3], 3, false),
            Err(NurbsError::Knots)
        );
        let knots = Knots::new(1, vec![0.0, 1.0], vec![2, 2], 2, false).expect("valid knots");
        assert_eq!(
            NurbsCurve::new(knots.clone(), &[0.0; 5], 3, false),
            Err(NurbsError::VertexCount {
                values: 5,
                vertices: 2,
                dim: 3
            })
        );
        assert_eq!(
            NurbsCurve::new(knots, &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, -1.0], 4, true),
            Err(NurbsError::Value)
        );
    }

    #[test]
    fn a_bilinear_patch_has_its_closed_form_partials() {
        let k = || Knots::new(1, vec![0.0, 1.0], vec![2, 2], 2, false).expect("valid knots");
        // Vertex (i, j) at i * n_v + j: u varies slowest.
        let values = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 2.0, 0.0, 0.0, 2.0, 1.0, 1.0];
        let surface = NurbsSurface::new(k(), k(), &values, 3, false).expect("valid surface");
        let (p, du, dv) = surface.eval(0.5, 0.5);
        assert!(vec::dist(p, [1.0, 0.5, 0.25]) <= ROUNDING, "{p:?}");
        assert!(vec::dist(du, [2.0, 0.0, 0.5]) <= ROUNDING, "{du:?}");
        assert!(vec::dist(dv, [0.0, 1.0, 0.5]) <= ROUNDING, "{dv:?}");
        assert_eq!(surface.pole(1, 1), Some(([2.0, 1.0, 1.0], 1.0)));
    }

    #[test]
    fn a_quartic_bezier_line_has_a_constant_derivative() {
        let knots = Knots::new(4, vec![0.0, 1.0], vec![5, 5], 5, false)
            .expect("a quartic Bézier knot vector");
        let curve = NurbsCurve::new(
            knots,
            &[0.0, 0.0, 0.25, 0.0, 0.5, 0.0, 0.75, 0.0, 1.0, 0.0],
            2,
            false,
        )
        .expect("five control points on a 2D line");
        assert_eq!(curve.eval(0.5), ([0.5, 0.0, 0.0], [1.0, 0.0, 0.0]));
    }
}
