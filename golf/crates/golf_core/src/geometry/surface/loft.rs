/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use nalgebra::DMatrix;

use super::cells;
use super::cells::CellSurface;
use super::hierarchy::SurfaceHierarchy;
use super::search;
use crate::geometry::Curve;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::ProjectError;
use crate::geometry::Sinusoid;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::geometry::kept_hierarchy::KeptHierarchy;
use crate::nurbs::KnotVector;

/// One section of a loft: a curve, placed, from `range.0` to `range.1` of its `u`, either way.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftSection {
    /// The curve, before it is placed.
    pub curve: Curve<Vector3>,
    /// The rigid motion that places the curve.
    pub isometry: golf_spaces::Rigid<Isometry<3>>,
    /// The curve's `u` where the section starts and ends; the start may be the larger.
    pub range: (f64, f64),
}

impl LoftSection {
    /// Checks that the range is finite, holds more than one point, and lies in the curve's span,
    /// or within one period on a closed curve; otherwise [`GeometryError::ParameterRange`].
    pub fn validate_range(&self) -> Result<(), GeometryError> {
        let (from, to) = self.range;
        let span = self.curve.span();
        let (lo, hi) = (from.min(to), from.max(to));
        let valid = match self.curve.period() {
            Some(period) => hi - lo <= period + rounding::period_margin(lo, hi, period),
            None => lo >= 0. && hi <= span,
        };
        let distinct = !rounding::params_equal(lo, hi, rounding::range_size(lo, hi));
        if !from.is_finite() || !to.is_finite() || !distinct || !valid {
            return Err(GeometryError::ParameterRange { from, to, span });
        }
        Ok(())
    }

    /// The section with each end of an open curve's range within rounding of the curve's ends
    /// moved to them.
    fn snapped(mut self) -> Self {
        let (from, to) = self.range;
        let span = self.curve.span();
        if self.curve.period().is_none()
            && let Some([lo, hi]) =
                rounding::snap_range(from.min(to), from.max(to), &[0., span], span)
        {
            self.range = if from < to { (lo, hi) } else { (hi, lo) };
        }
        self
    }

    /// The point a share `s` of the way along the section.
    fn point(&self, s: f64) -> Point3 {
        let (a, b) = self.range;
        self.isometry * self.curve.point(Umm(a + (b - a) * s))
    }

    /// The point a share `s` of the way along the section, and its first and second derivatives
    /// by `s`: the second exactly where the curve gives it, otherwise from differences of the
    /// first.
    fn second(&self, s: f64) -> (Point3, Vector3, Vector3) {
        let (a, b) = self.range;
        let rotation = self.isometry.rotation();
        let t = Umm(a + (b - a) * s);
        // A circle, by its length, turns towards its centre at the origin.
        let exact = match &self.curve {
            Curve::Line(_) => Some([self.curve.point(t), self.curve.tangent(t), Vector3::ZERO]),
            Curve::Circle(c) => {
                let p: Vector3 = c.point(t);
                Some([p, c.tangent(t), -p / (c.radius() * c.radius())])
            }
            _ => self.curve.derivatives::<3>(t),
        };
        match exact {
            Some([p, d, dd]) => (
                self.isometry * p,
                rotation * d * (b - a),
                rotation * dd * ((b - a) * (b - a)),
            ),
            None => {
                let (p, d) = self.at(s);
                let turn =
                    (self.at(s + DIFFERENCE).1 - self.at(s - DIFFERENCE).1) / (2. * DIFFERENCE);
                (p, d, turn)
            }
        }
    }

    /// The point a share `s` of the way along the section, and its derivative by `s`.
    fn at(&self, s: f64) -> (Point3, Vector3) {
        let (a, b) = self.range;
        let t = Umm(a + (b - a) * s);
        (
            self.isometry * self.curve.point(t),
            self.isometry.rotation() * self.curve.tangent(t) * (b - a),
        )
    }
}

/// The surface through a sequence of sections. At `v = v[j]` it is section `j`, with `u` from 0 to
/// `length` the same share of the way along each section's range. Between sections each point
/// follows the spline through the sections' points at its `u`: a line for two sections, otherwise
/// the interpolating cubic, or quadratic for three. A loft through whole closed sections goes all
/// the way round, with `length` its period in `u`.
#[derive(Clone, Debug)]
pub struct Loft {
    sections: Vec<LoftSection>,
    v: Vec<f64>,
    length: f64,
    closed: bool,
    /// For three or more sections, the spline through them in `v`.
    spline: Option<LoftSpline>,
    /// Each section's weight in `v`, from the spline, shared by the pieces of one loft.
    blend: Arc<Blend>,
    /// The loft as a sum of terms, where every section is a line or an arc.
    expanded: Option<Expanded>,
    hierarchy: KeptHierarchy<SurfaceHierarchy>,
}

/// The highest degree of a loft's spline: [`Blend`] keeps each section's weight as a cubic per
/// span.
const MOST_DEGREE: usize = 3;

/// Each section's weight in `v`: in each span of the spline through the sections a cubic, and past
/// the first and last sections running on straight from there.
#[derive(Clone, Debug)]
struct Blend {
    /// Where the spans start and end, from the first section's `v` to the last's.
    breaks: Vec<f64>,
    /// For each section, then each span, the Bézier coefficients of its weight across the span,
    /// which are its values at the span's ends and at its thirds.
    weights: Vec<Vec<[f64; 4]>>,
}

impl Blend {
    /// The weights between sections at `v`: linear for two, and otherwise those `spline` gives.
    fn new(v: &[f64], spline: Option<&LoftSpline>) -> Self {
        let (first, last) = (v[0], v[v.len() - 1]);
        let Some(LoftSpline { knots, inverse }) = spline else {
            return Self {
                breaks: vec![first, last],
                weights: vec![
                    vec![[1., 2. / 3., 1. / 3., 0.]],
                    vec![[0., 1. / 3., 2. / 3., 1.]],
                ],
            };
        };
        let n = v.len();
        let mut breaks = knots
            .knots()
            .iter()
            .copied()
            .filter(|&k| k > first && k < last)
            .collect::<Vec<_>>();
        breaks.insert(0, first);
        breaks.push(last);
        breaks.dedup();
        let mut weights = vec![Vec::with_capacity(breaks.len() - 1); n];
        for span in breaks.windows(2) {
            // The spline at the span's ends and thirds, the same from either side at a knot. The
            // ends are the stored breaks, as a share of the way across could round past the last.
            let [one, two] = [1. / 3., 2. / 3.].map(|t| span[0] + (span[1] - span[0]) * t);
            let at = [span[0], one, two, span[1]].map(|t| knots.basis_values(t));
            for (j, weight) in weights.iter_mut().enumerate() {
                let [w0, w1, w2, w3] = at
                    .each_ref()
                    .map(|b| (0..n).map(|i| b[i] * inverse[(i, j)]).sum::<f64>());
                // `w1` and `w2` are `(8 b0 + 12 b1 + 6 b2 + b3) / 27` and its mirror.
                let (a, b) = (27. * w1 - 8. * w0 - w3, 27. * w2 - w0 - 8. * w3);
                weight.push([w0, (2. * a - b) / 18., (2. * b - a) / 18., w3]);
            }
        }
        Self { breaks, weights }
    }

    /// The span holding `v`, its width, how far across it `v` is as a share, and how far past the
    /// first or last section `v` runs.
    fn locate(&self, v: f64) -> (usize, f64, f64, f64) {
        let (first, last) = (self.breaks[0], self.breaks[self.breaks.len() - 1]);
        let end = v.clamp(first, last);
        let spans = self.breaks.len() - 1;
        let span = self
            .breaks
            .partition_point(|&b| b <= end)
            .saturating_sub(1)
            .min(spans - 1);
        let h = self.breaks[span + 1] - self.breaks[span];
        (span, h, (end - self.breaks[span]) / h, v - end)
    }

    /// The span holding `v`, and the weights of its Bézier coefficients in a cubic's value, slope
    /// and bend there, running on straight past the ends as [`Self::at`] does.
    fn basis(&self, v: f64) -> (usize, CubicBasis) {
        let (span, h, t, run) = self.locate(v);
        let s = 1. - t;
        let value = [s * s * s, 3. * s * s * t, 3. * s * t * t, t * t * t];
        let slope = [-s * s, s * s - 2. * s * t, 2. * s * t - t * t, t * t].map(|x| 3. * x / h);
        let bend = [s, t - 2. * s, s - 2. * t, t].map(|x| 6. * x / (h * h));
        match run == 0. {
            true => (span, [value, slope, bend]),
            false => {
                let value = std::array::from_fn(|i| value[i] + run * slope[i]);
                (span, [value, slope, [0.; 4]])
            }
        }
    }

    /// Each section's weight at `v` and its first and second derivatives, in order.
    fn at(&self, v: f64) -> impl Iterator<Item = [f64; 3]> + '_ {
        let (span, basis) = self.basis(v);
        self.weights.iter().map(move |pieces| {
            basis.map(|weights| pieces[span].iter().zip(weights).map(|(c, w)| c * w).sum())
        })
    }

    /// Each section's weight at `v` and its first three derivatives, in order.
    fn at_to_third(&self, v: f64) -> impl Iterator<Item = [f64; 4]> + '_ {
        let (span, [value, slope, bend]) = self.basis(v);
        let (_, h, _, run) = self.locate(v);
        let third = match run == 0. {
            true => [-1., 3., -3., 1.].map(|x| 6. * x / h.powi(3)),
            false => [0.; 4],
        };
        let basis = [value, slope, bend, third];
        self.weights.iter().map(move |pieces| {
            basis.map(|weights| pieces[span].iter().zip(weights).map(|(c, w)| c * w).sum())
        })
    }

    /// For each section, bounds on the size of its weight and of its first three derivatives over
    /// the spans that meet `lo` to `hi`, both between the first section's `v` and the last's.
    fn bounds(&self, lo: f64, hi: f64) -> Vec<[f64; 4]> {
        let (first, _, _, _) = self.locate(lo);
        let (last, _, _, _) = self.locate(hi);
        self.weights
            .iter()
            .map(|pieces| {
                (first..=last).fold([0f64; 4], |most, span| {
                    let h = self.breaks[span + 1] - self.breaks[span];
                    // A Bézier cubic's derivatives are cubics of lower degree whose coefficients
                    // are its coefficients' scaled differences, and each is within its own.
                    let mut c = pieces[span].to_vec();
                    let mut scale = 1.;
                    std::array::from_fn(|order| {
                        let size = c.iter().fold(0f64, |m, x| m.max(x.abs())) * scale;
                        scale *= c.len().saturating_sub(1) as f64 / h;
                        c = c.windows(2).map(|w| w[1] - w[0]).collect();
                        most[order].max(size)
                    })
                })
            })
            .collect()
    }

    fn weighted(
        &self,
        span: usize,
        points: impl Iterator<Item = (usize, Vector3)>,
    ) -> [Vector3; 4] {
        points.fold([Vector3::ZERO; 4], |mut coefficients, (section, point)| {
            coefficients
                .iter_mut()
                .zip(self.weights[section][span])
                .for_each(|(c, w)| *c += point * w);
            coefficients
        })
    }
}

/// A loft of lines and arcs as `A(v) + s B(v) + Σ cos(ωs) X(v) + sin(ωs) Y(v)`.
#[derive(Clone, Debug)]
struct Expanded {
    /// Each distinct rate an arc turns at, by `s`; arcs that turn at one rate share its terms.
    rates: Vec<f64>,
    /// For each span of the blend, the Bézier coefficients in `v` of `A`, `B`, and then the `X` and
    /// `Y` of each rate.
    spans: Vec<Vec<[Vector3; 4]>>,
}

/// The weights of a span's four Bézier coefficients in a cubic's value, slope and bend at `v`.
type CubicBasis = [[f64; 4]; 3];

impl Expanded {
    /// `None` unless every section is a line or an arc.
    fn new(sections: &[LoftSection], blend: &Blend) -> Option<Self> {
        let mut rates: Vec<f64> = Vec::new();
        let mut parts: Vec<Vec<(usize, Vector3)>> = vec![Vec::new(), Vec::new()];
        for (j, section) in sections.iter().enumerate() {
            let (a, b) = section.range;
            let rotation = section.isometry.rotation();
            match &section.curve {
                Curve::Line(_) => {
                    parts[0].push((j, section.isometry * section.curve.point(Umm(a))));
                    parts[1].push((j, rotation * (section.curve.tangent(Umm(a)) * (b - a))));
                }
                Curve::Circle(c) => {
                    // At `a` the arc is `r (cos φ, sin φ)` and turns towards `r (-sin φ, cos φ)`.
                    let sign = c.arc().signum();
                    let rate = sign * (b - a) / c.radius();
                    let k = match rates.iter().position(|&r| r == rate) {
                        Some(k) => k,
                        None => {
                            rates.push(rate);
                            parts.extend([Vec::new(), Vec::new()]);
                            rates.len() - 1
                        }
                    };
                    let start: Vector3 = c.point(Umm(a));
                    let turned: Vector3 = c.tangent::<Vector3>(Umm(a)) * (sign * c.radius());
                    parts[0].push((j, section.isometry.translation()));
                    parts[2 + 2 * k].push((j, rotation * start));
                    parts[3 + 2 * k].push((j, rotation * turned));
                }
                _ => return None,
            }
        }
        let spans = (0..blend.breaks.len() - 1)
            .map(|span| {
                parts
                    .iter()
                    .map(|part| blend.weighted(span, part.iter().copied()))
                    .collect()
            })
            .collect();
        Some(Self { rates, spans })
    }

    /// The point at share `s` and `v`, with the loft's `blend`.
    fn point(&self, blend: &Blend, s: f64, v: f64) -> Point3 {
        let (span, [value, _, _]) = blend.basis(v);
        let terms = &self.spans[span];
        let p = combined(&terms[0], &value) + combined(&terms[1], &value) * s;
        self.rates.iter().enumerate().fold(p, |p, (k, &rate)| {
            let (sin, cos) = golf_spaces::real::sin_cos(rate * s);
            p + (combined(&terms[2 + 2 * k], &value) * cos
                + combined(&terms[3 + 2 * k], &value) * sin)
        })
    }

    /// The point, derivatives by `s` and `v`, and second derivatives in order `ss`, `sv`, `vv`.
    /// The second derivatives are computed only when `second` is true.
    fn evaluate(
        &self,
        blend: &Blend,
        s: f64,
        v: f64,
        second: bool,
    ) -> (Point3, [Vector3; 2], [Vector3; 3]) {
        let (span, [value, slope, bend]) = blend.basis(v);
        let terms = &self.spans[span];
        let term = |k: usize| {
            let t = &terms[k];
            [
                combined(t, &value),
                combined(t, &slope),
                match second {
                    true => combined(t, &bend),
                    false => Vector3::ZERO,
                },
            ]
        };
        let ([a, av, avv], [b, bv, bvv]) = (term(0), term(1));
        let (mut p, mut ds, mut dv) = (a + b * s, b, av + bv * s);
        let (mut dss, mut dsv, mut dvv) = (Vector3::ZERO, bv, avv + bvv * s);
        for (k, &rate) in self.rates.iter().enumerate() {
            let (sin, cos) = golf_spaces::real::sin_cos(rate * s);
            let ([x, xv, xvv], [y, yv, yvv]) = (term(2 + 2 * k), term(3 + 2 * k));
            p += x * cos + y * sin;
            ds += (y * cos - x * sin) * rate;
            dv += xv * cos + yv * sin;
            if second {
                dss -= (x * cos + y * sin) * (rate * rate);
                dsv += (yv * cos - xv * sin) * rate;
                dvv += xvv * cos + yvv * sin;
            }
        }
        (p, [ds, dv], [dss, dsv, dvv])
    }
}

fn combined(c: &[Vector3; 4], weights: &[f64; 4]) -> Vector3 {
    c[0] * weights[0] + c[1] * weights[1] + c[2] * weights[2] + c[3] * weights[3]
}

/// The spline a loft through three or more sections follows in `v`: its knots, and the inverse of
/// the matrix of its basis at the sections, which turns the basis into one function per section.
/// The `golf_surfacing` crate makes it.
#[derive(Clone, Debug)]
pub struct LoftSpline {
    /// The knots of the spline in `v`, open and clamped at both ends. Their degree, at most 3, is
    /// the spline's.
    pub knots: KnotVector,
    /// The inverse of the matrix of the spline's basis at the sections' `v`: its row `k` gives
    /// control point `k` as a sum of the sections.
    pub inverse: DMatrix<f64>,
}

/// Cells each way of the grid projections start from.
const SEED_CELLS: usize = 16;
/// The step, as a share of the way along the sections, over which second derivatives are
/// differenced.
const DIFFERENCE: f64 = 1e-6;
/// How far, from rounding, a straight pcurve may lean across a parameter, as a share of its speed
/// along the other, or miss a section's `v`, as a share of the loft's height, and be taken as along
/// the other parameter or at that section.
pub(super) const ACROSS: f64 = 1e-12;
/// Rounding allowed at a ruling's endpoints, as a share of its parameter span.
const ENDPOINT_ROUNDING: f64 = 1e-12;

impl Loft {
    /// The loft through `sections` at increasing `v`, its `u` running from 0 to `length`, round
    /// and round where `closed`, for sections that are each a whole closed curve. Three or more
    /// sections need `spline`, the spline through them; two take none.
    ///
    /// # Errors
    ///
    /// - [`GeometryError::ParameterRange`] for a section whose range
    ///   [`LoftSection::validate_range`] refuses.
    /// - [`GeometryError::Loft`] for fewer than two sections, a `v` that is not one increasing
    ///   value for each section, a `length` that is not finite and positive, a `spline` given for
    ///   two sections or missing for more, a `spline` of degree above 3 or with other than one
    ///   control point and one row and column of its inverse for each section, its knots closed
    ///   or not clamped at both ends, and a domain that does not hold every section's `v`.
    /// - [`GeometryError::Depth`] when a section's curve nests too deep.
    pub fn new(
        sections: Vec<LoftSection>,
        v: Vec<f64>,
        length: f64,
        closed: bool,
        spline: Option<LoftSpline>,
    ) -> Result<Self, GeometryError> {
        let sections = sections
            .into_iter()
            .map(LoftSection::snapped)
            .collect::<Vec<_>>();
        for section in &sections {
            section.validate_range()?;
        }
        let n = sections.len();
        let increasing = v.windows(2).all(|w| w[1] > w[0]);
        if n < 2 || v.len() != n || !increasing || !(length.is_finite() && length > 0.) {
            return Err(GeometryError::Loft);
        }
        let fits = match (&spline, n) {
            (None, 2) => true,
            (Some(s), n) if n > 2 => {
                let knots = &s.knots;
                knots.degree() <= MOST_DEGREE
                    && s.inverse.shape() == (n, n)
                    && knots.control_point_count() == n
                    && !knots.is_closed()
                    && knots.clamped_at(false)
                    && knots.clamped_at(true)
                    && knots.domain().0 <= v[0]
                    && v[n - 1] <= knots.domain().1
            }
            _ => false,
        };
        if !fits {
            return Err(GeometryError::Loft);
        }
        let depth = sections
            .iter()
            .map(|s| crate::geometry::Depth::depth(&s.curve))
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        if depth > crate::geometry::MAX_DEPTH {
            return Err(GeometryError::Depth(depth));
        }
        let blend = Arc::new(Blend::new(&v, spline.as_ref()));
        let expanded = Expanded::new(&sections, &blend);
        Ok(Self {
            sections,
            v,
            length,
            closed,
            spline,
            blend,
            expanded,
            hierarchy: KeptHierarchy::default(),
        })
    }

    /// Proven bounds on `|S_uu|`, `|S_uv|` and `|S_vv|` everywhere, where the loft is between two
    /// sections of lines and circles: blended linearly in `v`, `S_vv` is zero, and with the
    /// sections' parameters their lengths, `|S_uu|` is at most the largest of each section's
    /// curvature times the square of its share of `u`, and `|S_uv|` the sum of those shares over
    /// the loft's height in `v`. `None` otherwise.
    pub fn proven_second_bounds(&self) -> Option<[f64; 3]> {
        let [a, b] = self.sections.as_slice() else {
            return None;
        };
        let height = self.v[1] - self.v[0];
        if height == 0. || self.length == 0. {
            return None;
        }
        let rate = |c: &LoftSection| (c.range.1 - c.range.0).abs() / self.length;
        let curvature = |c: &LoftSection| match &c.curve {
            crate::geometry::Curve::Line(_) => Some(0.),
            crate::geometry::Curve::Circle(circle) => Some(1. / circle.radius()),
            _ => None,
        };
        let (ka, kb) = (curvature(a)?, curvature(b)?);
        let uu = (ka * rate(a) * rate(a)).max(kb * rate(b) * rate(b));
        let uv = (rate(a) + rate(b)) / height.abs();
        Some([uu, uv, 0.])
    }

    /// This loft through `sections` in place of its own, at the same `v`.
    pub fn with_sections(&self, sections: Vec<LoftSection>) -> Result<Self, GeometryError> {
        Self::new(
            sections,
            self.v.clone(),
            self.length,
            self.closed,
            self.spline.clone(),
        )
    }

    /// Another piece of this loft: the loft through `sections` at the same `v`, its `u` running
    /// from 0 to `length`, for which [`Loft::same_loft`] holds with this one.
    pub fn piece(&self, sections: Vec<LoftSection>, length: f64) -> Result<Self, GeometryError> {
        let mut piece = Self::new(
            sections,
            self.v.clone(),
            length,
            self.closed,
            self.spline.clone(),
        )?;
        piece.blend = self.blend.clone();
        Ok(piece)
    }

    /// Whether `other` is this loft, a copy of it, or a piece of it made by [`Loft::piece`].
    pub fn same_loft(&self, other: &Loft) -> bool {
        Arc::ptr_eq(&self.blend, &other.blend)
    }

    /// The sections, in order of increasing `v`.
    pub fn sections(&self) -> &[LoftSection] {
        &self.sections
    }

    /// The `v` of each section.
    pub fn v(&self) -> &[f64] {
        &self.v
    }

    /// Where `u` ends.
    pub fn length(&self) -> f64 {
        self.length
    }

    /// The period along `u`, where the loft goes round through closed sections, and `None` along
    /// `v`.
    pub fn periods(&self) -> [Option<f64>; 2] {
        [self.closed.then_some(self.length), None]
    }

    /// The lowest and highest parameters: from 0 to `length` in `u`, and from the first section's
    /// `v` to the last's.
    pub fn rectangle(&self) -> [UVmm; 2] {
        [
            UVmm::new(0., self.v[0]),
            UVmm::new(self.length, self.v[self.v.len() - 1]),
        ]
    }

    /// The share of the way along the sections at `u`, taken round where the loft is closed.
    fn share(&self, u: f64) -> f64 {
        match self.closed {
            true => (u / self.length).rem_euclid(1.),
            false => u / self.length,
        }
    }

    /// For three or more sections, the spline in `v`: its knots, and the matrix whose row `k`
    /// gives control point `k` as a sum of the sections. `None` for two sections.
    pub fn v_spline(&self) -> Option<&LoftSpline> {
        self.spline.as_ref()
    }

    /// The point at `uv`.
    pub fn point(&self, uv: UVmm) -> Point3 {
        match &self.expanded {
            Some(e) => e.point(&self.blend, self.share(uv.u()), uv.v()),
            None => self.summed_point(uv),
        }
    }

    /// The derivatives of the point by `u` and by `v` at `uv`.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        self.point_and_derivatives(uv).1
    }

    /// The point at `uv` and its derivatives by `u` and by `v`.
    pub fn point_and_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2]) {
        match &self.expanded {
            Some(e) => {
                let (p, [ds, dv], _) = e.evaluate(&self.blend, self.share(uv.u()), uv.v(), false);
                (p, [ds / self.length, dv])
            }
            None => (self.summed_point(uv), self.summed_derivatives(uv)),
        }
    }

    /// The point at `uv`, its first derivatives, and its second derivatives `S_uu`, `S_uv` and
    /// `S_vv`: exactly, but `S_uu` from differences of the sections' tangents where a section's
    /// curve does not give its second derivative.
    fn second_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2], [Vector3; 3]) {
        match &self.expanded {
            Some(e) => {
                let l = self.length;
                let (p, [ds, dv], [dss, dsv, dvv]) =
                    e.evaluate(&self.blend, self.share(uv.u()), uv.v(), true);
                (p, [ds / l, dv], [dss / (l * l), dsv / l, dvv])
            }
            None => self.summed_second_derivatives(uv),
        }
    }

    fn summed_point(&self, uv: UVmm) -> Point3 {
        let s = self.share(uv.u());
        self.sections
            .iter()
            .zip(self.blend.at(uv.v()))
            .map(|(section, [w, _, _])| section.point(s) * w)
            .sum::<Vector3>()
    }

    fn summed_derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        let s = self.share(uv.u());
        let (mut du, mut dv) = (Vector3::ZERO, Vector3::ZERO);
        for (section, [w, dw, _]) in self.sections.iter().zip(self.blend.at(uv.v())) {
            let (p, d) = section.at(s);
            du += d * (w / self.length);
            dv += p * dw;
        }
        [du, dv]
    }

    fn summed_second_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2], [Vector3; 3]) {
        let s = self.share(uv.u());
        let l = self.length;
        let (mut point, mut du, mut dv) = (Vector3::ZERO, Vector3::ZERO, Vector3::ZERO);
        let (mut duu, mut duv, mut dvv) = (Vector3::ZERO, Vector3::ZERO, Vector3::ZERO);
        for (section, [w, dw, ddw]) in self.sections.iter().zip(self.blend.at(uv.v())) {
            let (p, d, turn) = section.second(s);
            point += p * w;
            du += d * (w / l);
            dv += p * dw;
            duu += turn * (w / (l * l));
            duv += d * (dw / l);
            dvv += p * ddw;
        }
        (point, [du, dv], [duu, duv, dvv])
    }

    /// The loft along the straight pcurve from `start` at `velocity`, over `span` of its parameter,
    /// as a curve of its own with that parameter in the loft's frame, where it is exactly one: at a
    /// section's `v`, that section where it is a line or an arc; and along `v` from the first
    /// section to the last, its cubic in each span of the spline. `None` otherwise.
    pub(in crate::geometry) fn straight(
        &self,
        start: Vector2,
        velocity: Vector2,
        span: f64,
    ) -> Option<(Curve<Vector3>, Isometry<3>)> {
        let [lo, hi] = self.rectangle();
        if velocity.y.abs() <= ACROSS * velocity.x.abs() {
            let height = hi.v() - lo.v();
            let j = self
                .v
                .iter()
                .position(|&v| (v - start.y).abs() <= ACROSS * height)?;
            return self.along_section(&self.sections[j], start.x, velocity.x, span);
        }
        if velocity.x.abs() <= ACROSS * velocity.y.abs() {
            return self.ruling(start, velocity.y, span);
        }
        None
    }

    /// `section` from `u` at `rate` in `u`, over `span`, as a line or a circle.
    fn along_section(
        &self,
        section: &LoftSection,
        u: f64,
        rate: f64,
        span: f64,
    ) -> Option<(Curve<Vector3>, Isometry<3>)> {
        let (a, b) = section.range;
        let scale = (b - a) / self.length;
        // The section's own parameter at the start, and its rate.
        let (at, rate) = (Umm(a + scale * u), scale * rate);
        let rotation = section.isometry.rotation();
        let (sinusoid, shift) = match &section.curve {
            Curve::Line(_) => (
                Sinusoid::new(
                    rotation * (section.curve.tangent(at) * rate),
                    Vector3::ZERO,
                    Vector3::ZERO,
                    0.,
                    span,
                ),
                section.isometry * section.curve.point(at),
            ),
            Curve::Circle(c) => {
                // From `r (cos φ, sin φ)`, turning towards `r (-sin φ, cos φ)` at `omega`.
                let sign = c.arc().signum();
                let omega = sign * rate / c.radius();
                let from: Vector3 = c.point(at);
                let towards = c.tangent::<Vector3>(at) * (sign * c.radius() * omega.signum());
                (
                    Sinusoid::new(
                        Vector3::ZERO,
                        rotation * from,
                        rotation * towards,
                        omega.abs(),
                        span,
                    ),
                    section.isometry.translation(),
                )
            }
            _ => return None,
        };
        Some((
            Curve::Sinusoid(sinusoid.ok()?),
            Isometry3::from_parts(shift, golf_spaces::Rotation3::IDENTITY),
        ))
    }

    /// The loft along `v` as a NURBS, starting at `start` with velocity `rate`.
    /// Returns `None` unless the pcurve runs between the end sections over `span`.
    fn ruling(
        &self,
        start: Vector2,
        rate: f64,
        span: f64,
    ) -> Option<(Curve<Vector3>, Isometry<3>)> {
        let breaks = &self.blend.breaks;
        let at = |v: f64| (v - start.y) / rate;
        let mut knots_at = breaks.iter().map(|&v| at(v)).collect::<Vec<_>>();
        let s = self.share(start.x);
        let points = self.sections.iter().map(|c| c.point(s)).collect::<Vec<_>>();
        let mut spans = (0..breaks.len() - 1)
            .map(|k| self.blend.weighted(k, points.iter().copied().enumerate()))
            .collect::<Vec<_>>();
        if rate < 0. {
            knots_at.reverse();
            spans.reverse();
            spans.iter_mut().for_each(|b| b.reverse());
        }
        let (first, last) = (knots_at[0], knots_at[knots_at.len() - 1]);
        if first.abs() > ENDPOINT_ROUNDING * span || (last - span).abs() > ENDPOINT_ROUNDING * span
        {
            return None;
        }
        let inner = &knots_at[1..knots_at.len() - 1];
        let knots = std::iter::repeat_n(0., 4)
            .chain(inner.iter().flat_map(|&k| [k; 3]))
            .chain(std::iter::repeat_n(span, 4))
            .collect::<Vec<_>>();
        // Each span after the first starts where the one before ends.
        let control = spans[0]
            .iter()
            .chain(spans[1..].iter().flat_map(|b| &b[1..]))
            .copied()
            .collect::<Vec<_>>();
        let knots = crate::nurbs::KnotVector::new(knots, 3, false).ok()?;
        let nurbs = crate::nurbs::Spline::new(knots, control, None).ok()?;
        Some((
            Curve::Nurbs(crate::geometry::NurbsCurve::new(nurbs).ok()?),
            Isometry3::IDENTITY,
        ))
    }

    /// The point and its mixed derivatives by `u` and `v` up to order `COUNT - 1` together, those
    /// of higher order zero, from the right at a break; `None` for `COUNT` above 4 and where a
    /// section's curve has no derivatives.
    pub(in crate::geometry) fn partial_derivatives<const COUNT: usize>(
        &self,
        uv: UVmm,
    ) -> Option<[[Vector3; COUNT]; COUNT]> {
        if COUNT > 4 {
            return None;
        }
        let s = self.share(uv.u());
        let mut out = [[Vector3::ZERO; COUNT]; COUNT];
        for (section, weights) in self.sections.iter().zip(self.blend.at_to_third(uv.v())) {
            let (a, b) = section.range;
            let rate = (b - a) / self.length;
            let along = section.curve.derivatives::<COUNT>(Umm(a + (b - a) * s))?;
            let mut scale = 1.;
            for (i, row) in out.iter_mut().enumerate() {
                let d = match i {
                    0 => section.isometry * along[0],
                    _ => section.isometry.rotation() * along[i] * scale,
                };
                scale *= rate;
                for (j, out) in row.iter_mut().enumerate().take(COUNT - i) {
                    *out += d * weights[j];
                }
            }
        }
        Some(out)
    }

    /// For each section, bounds on the size of its weight in `v` and of its first three
    /// derivatives, for `v` from `lo` to `hi`, both between the first section's `v` and the last's.
    pub(super) fn weight_bounds(&self, lo: f64, hi: f64) -> Vec<[f64; 4]> {
        self.blend.bounds(lo, hi)
    }

    /// For each span of the weights in `v` that meets `lo` to `hi`, both between the first
    /// section's `v` and the last's: its width, and each section's weight across it as the four
    /// Bézier coefficients of a cubic.
    pub(super) fn weight_spans(&self, lo: f64, hi: f64) -> Vec<(f64, Vec<[f64; 4]>)> {
        let (first, _, _, _) = self.blend.locate(lo);
        let (last, _, _, _) = self.blend.locate(hi);
        (first..=last)
            .map(|span| {
                let h = self.blend.breaks[span + 1] - self.blend.breaks[span];
                let pieces = self.blend.weights.iter().map(|w| w[span]).collect();
                (h, pieces)
            })
            .collect()
    }

    /// Where the weights' spans in `v` start and end, from the first section's `v` to the last's.
    pub(super) fn weight_breaks(&self) -> &[f64] {
        &self.blend.breaks
    }

    /// The loft's hierarchy: a grid of `SEED_CELLS` cells each way over its rectangle, built the
    /// first time it is asked for and shared by its clones.
    pub fn hierarchy(&self) -> &SurfaceHierarchy {
        self.hierarchy
            .get_or_init(|| self.grid_over(self.rectangle().map(|uv| uv.0)))
    }

    /// Whether the loft's bounds are estimated and the rectangle from `lo` to `hi` falls short of
    /// its own on some side, so that its leaves there are sampled over that rectangle.
    pub(super) fn short_of_estimated(&self, lo: Point2, hi: Point2) -> bool {
        let [a, b] = self.rectangle();
        self.proven_second_bounds().is_none()
            && (lo.x > a.u() || lo.y > a.v() || hi.x < b.u() || hi.y < b.v())
    }

    /// A grid of [`SEED_CELLS`] each way over the rectangle from `lo` to `hi`.
    pub(super) fn grid_over(&self, [lo, hi]: [Point2; 2]) -> SurfaceHierarchy {
        cells::grid_hierarchy(self, [UVmm(lo), UVmm(hi)], [SEED_CELLS; 2])
    }

    /// The nearest point inside the loft's range of parameters ([`search::project_cells`]).
    pub(super) fn project(&self, p: &Point3, hint: Option<UVmm>) -> Result<UVmm, ProjectError> {
        search::project_cells(self, self.hierarchy(), p, hint)
    }

    /// The point Newton steps from `hint` settle on ([`search::refine_cells`]).
    pub(super) fn refine_from(&self, p: &Point3, hint: UVmm) -> Result<UVmm, ProjectError> {
        search::refine_cells(self, self.hierarchy(), p, hint)
    }
}

impl CellSurface for Loft {
    fn rectangle(&self) -> [UVmm; 2] {
        Loft::rectangle(self)
    }

    fn closed_u(&self) -> bool {
        self.closed
    }

    fn point(&self, uv: UVmm) -> Point3 {
        Loft::point(self, uv)
    }

    fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        Loft::derivatives(self, uv)
    }

    fn second_derivatives(&self, uv: UVmm) -> (Point3, [Vector3; 2], [Vector3; 3]) {
        Loft::second_derivatives(self, uv)
    }

    fn proven_second_bounds(&self, _: UVmm, _: UVmm) -> Option<[f64; 3]> {
        Loft::proven_second_bounds(self)
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use super::*;
    use crate::geometry::Circle;
    use crate::geometry::Line;

    fn line(a: [f64; 3], b: [f64; 3]) -> LoftSection {
        let (line, isometry) =
            Line::between(&Point3::from(a), &Point3::from(b)).expect("the ends are apart");
        let span = Curve::<Vector3>::Line(line).span();
        LoftSection {
            curve: Curve::Line(line),
            isometry: golf_spaces::Rigid::new(isometry).expect("finite section placement"),
            range: (0., span),
        }
    }

    #[test]
    fn a_section_end_within_rounding_of_its_curve_end_snaps_and_one_beyond_is_refused() {
        let new = |past: f64| {
            let mut first = line([0., 0., 0.], [2., 0., 0.]);
            first.range.1 = 2. + past;
            Loft::new(
                vec![first, line([0., 1., 3.], [4., 1., 3.])],
                vec![0., 3.],
                2.,
                false,
                None,
            )
        };
        let loft = new(2. * f64::EPSILON).expect("an end within rounding of the curve's end");
        assert_eq!(loft.sections()[0].range, (0., 2.));
        assert!(new(1e-9).is_err());
    }

    #[test]
    fn a_shifted_whole_turn_of_a_circle_is_a_valid_section() {
        let circle = Circle::full(2.).expect("the circle is valid");
        let period = Curve::<Vector3>::Circle(circle).span();
        let section = |from: f64, to: f64| LoftSection {
            curve: Curve::Circle(circle),
            isometry: golf_spaces::Rigid::IDENTITY,
            range: (from, to),
        };
        assert!(section(1e6, 1e6 + period).validate_range().is_ok());
        assert!(
            section(1., 1. + period * (1. + 1e-9))
                .validate_range()
                .is_err()
        );
    }

    #[test]
    fn two_lines_make_the_ruled_surface_between_them() {
        let loft = Loft::new(
            vec![
                line([0., 0., 0.], [2., 0., 0.]),
                line([0., 1., 3.], [4., 1., 3.]),
            ],
            vec![0., 3.],
            2.,
            false,
            None,
        )
        .expect("the sections are apart");
        let p = loft.point(UVmm::new(1., 1.5));
        assert!((p - Point3::new(1.5, 0.5, 1.5)).length() <= 1e-15);
        let back = loft.project(&p, None).expect("the point is on the loft");
        assert!((back.u() - 1.).abs() <= 1e-12 && (back.v() - 1.5).abs() <= 1e-12);
    }

    #[test]
    fn sections_of_one_circle_at_heights_make_its_cylinder() {
        let circle = Circle::full(2.).expect("the circle is valid");
        let span = Curve::<Vector3>::Circle(circle).span();
        let at = |z: f64| LoftSection {
            curve: Curve::Circle(circle),
            isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
                .expect("finite section placement"),
            range: (0., span),
        };
        let v = vec![0., 1., 3., 4.];
        // Four sections take one cubic span, with no inner knots.
        let knots = KnotVector::new(vec![0., 0., 0., 0., 4., 4., 4., 4.], 3, false)
            .expect("clamped cubic knots");
        let matrix = DMatrix::from_fn(4, 4, |j, k| knots.basis_values(v[j])[k]);
        let inverse = matrix
            .try_inverse()
            .expect("the basis is independent at the sections");
        let spline = LoftSpline { knots, inverse };
        let loft = Loft::new(
            vec![at(0.), at(1.), at(3.), at(4.)],
            v,
            span,
            true,
            Some(spline),
        )
        .expect("the sections are apart");
        for (u, v) in [(0.3, 0.5), (5., 2.2), (12., 3.9)] {
            let p = loft.point(UVmm::new(u, v));
            assert!((p.truncate().length() - 2.).abs() <= 1e-12);
            assert!((p.z - v).abs() <= 1e-12);
        }
    }

    #[test]
    fn the_second_derivative_along_the_sections_is_how_their_tangents_turn() {
        // A quarter arc about (1, 2) to a line above it, both at a slant.
        let arc = Circle::new(4., core::f64::consts::FRAC_PI_2).expect("a quarter arc is valid");
        let length = Curve::<Vector3>::Circle(arc).span();
        let turned = Isometry3::from_parts(
            Vector3::new(1., 2., 0.),
            golf_spaces::Rotation3::from_axis_angle(Vector3::new(1., 1., 0.).normalize(), 0.3),
        );
        let loft = Loft::new(
            vec![
                LoftSection {
                    curve: Curve::Circle(arc),
                    isometry: golf_spaces::Rigid::new(turned).expect("finite section placement"),
                    range: (0., length),
                },
                line([3., -3., 10.], [3., 3., 12.]),
            ],
            vec![0., 10.],
            length,
            false,
            None,
        )
        .expect("the sections are apart");
        // Central differences of `S_u` are this near `S_uu`, with steps of `H`.
        const H: f64 = 1e-5;
        const DIFFERENCED: f64 = 1e-6;
        for (u, v) in [(0.5, 1.), (3., 4.), (6., 9.5)] {
            let (_, _, [suu, _, _]) = loft.second_derivatives(UVmm::new(u, v));
            let su = |u: f64| loft.derivatives(UVmm::new(u, v))[0];
            let differenced = (su(u + H) - su(u - H)) / (2. * H);
            assert!(
                (suu - differenced).length() <= DIFFERENCED,
                "{suu:?} {differenced:?}"
            );
        }
    }

    /// The interpolating spline through sections at `v`, of degree up to 3, its inner knots
    /// averaging the sections'.
    fn spline(v: &[f64]) -> LoftSpline {
        let (n, degree) = (v.len(), 3.min(v.len() - 1));
        let mut knots = vec![v[0]; degree + 1];
        knots.extend((1..n - degree).map(|j| v[j..j + degree].iter().sum::<f64>() / degree as f64));
        knots.extend(std::iter::repeat_n(v[n - 1], degree + 1));
        let knots = KnotVector::new(knots, degree, false).expect("clamped increasing knots");
        let matrix = DMatrix::from_fn(n, n, |j, k| knots.basis_values(v[j])[k]);
        let inverse = matrix
            .try_inverse()
            .expect("the basis is independent at the sections");
        LoftSpline { knots, inverse }
    }

    /// The arc of radius `r` from length `from` to `to` along it, turned by `angle` about `axis`
    /// and moved to `at`.
    fn arc(
        r: f64,
        (from, to): (f64, f64),
        axis: [f64; 3],
        angle: f64,
        at: [f64; 3],
    ) -> LoftSection {
        LoftSection {
            curve: Curve::Circle(Circle::full(r).expect("the radius is positive")),
            isometry: golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::from(at),
                golf_spaces::Rotation3::from_axis_angle(Vector3::from(axis).normalize(), angle),
            ))
            .expect("finite section placement"),
            range: (from, to),
        }
    }

    /// Lines and arcs of different spans, through a cubic spline.
    fn mixed() -> Loft {
        Loft::new(
            vec![
                line([0., 0., 0.], [3., 1., 0.]),
                arc(9., (2., 4.5), [0., 0., 1.], 0.2, [1., 0., 4.]),
                arc(10., (6., 2.), [1., 0., 1.], -0.1, [0., 1., 9.]),
                line([1., 3., 14.], [-1., 2., 15.]),
                arc(8., (1., 5.), [0., 1., 1.], 0.4, [2., 0., 20.]),
            ],
            vec![0., 4., 9., 14., 20.],
            3.,
            false,
            Some(spline(&[0., 4., 9., 14., 20.])),
        )
        .expect("the sections are apart")
    }

    /// Two arcs that turn at one rate.
    fn one_rate() -> Loft {
        Loft::new(
            vec![
                arc(2., (0., 3.), [0., 0., 1.], 0., [0., 0., 0.]),
                arc(4., (0., 6.), [1., 1., 0.], 0.3, [1., 0., 5.]),
            ],
            vec![0., 5.],
            3.,
            false,
            None,
        )
        .expect("the sections are apart")
    }

    /// Whole circles, all the way round.
    fn closed() -> Loft {
        let full = |r: f64, z: f64| arc(r, (1., 1. + TAU * r), [0., 0., 1.], 0., [0., 0., z]);
        Loft::new(
            vec![full(2., 0.), full(3., 2.), full(2.5, 5.)],
            vec![0., 2., 5.],
            7.,
            true,
            Some(spline(&[0., 2., 5.])),
        )
        .expect("the sections are apart")
    }

    #[test]
    fn a_loft_of_lines_and_arcs_evaluates_as_the_sum_over_its_sections() {
        // Apart from rounding, in sums of terms about this large.
        const ROUNDING: f64 = 1e-12;
        for loft in [mixed(), one_rate(), closed()] {
            assert!(loft.expanded.is_some());
            let [lo, hi] = loft.rectangle();
            for (i, j) in (0..=6).flat_map(|i| (-1..=7).map(move |j| (i, j))) {
                let u = lo.u() + (hi.u() - lo.u()) * i as f64 / 6.;
                let v = lo.v() + (hi.v() - lo.v()) * j as f64 / 6.;
                let uv = UVmm::new(u, v);
                let (p, [du, dv], [duu, duv, dvv]) = loft.second_derivatives(uv);
                let (q, [eu, ev], [euu, euv, evv]) = loft.summed_second_derivatives(uv);
                let near = |a: Vector3, b: Vector3| (a - b).length() <= ROUNDING;
                assert!(near(loft.point(uv), loft.summed_point(uv)), "{uv:?}");
                let [fu, fv] = loft.derivatives(uv);
                let [gu, gv] = loft.summed_derivatives(uv);
                assert!(near(fu, gu) && near(fv, gv), "{uv:?}");
                assert!(near(p, q) && near(du, eu) && near(dv, ev), "{uv:?}");
                assert!(near(duu, euu) && near(duv, euv) && near(dvv, evv), "{uv:?}");
            }
        }
    }

    #[test]
    fn a_straight_pcurve_at_a_section_or_from_end_to_end_is_a_curve_of_its_own() {
        // Apart from rounding, in points and tangents about this large.
        const ROUNDING: f64 = 1e-12;
        for loft in [mixed(), one_rate(), closed()] {
            let [lo, hi] = loft.rectangle();
            let (length, height) = (hi.u() - lo.u(), hi.v() - lo.v());
            // Pcurves as their start, velocity and span: up and down the loft, and along each
            // section either way at other rates.
            let mut lines = vec![
                (
                    Vector2::new(0.3 * length, lo.v()),
                    Vector2::new(0., 0.5),
                    2. * height,
                ),
                (
                    Vector2::new(0.8 * length, hi.v()),
                    Vector2::new(0., -2.),
                    height / 2.,
                ),
            ];
            for &v in loft.v() {
                lines.push((
                    Vector2::new(0.1 * length, v),
                    Vector2::new(1.5, 0.),
                    length / 3.,
                ));
                lines.push((
                    Vector2::new(0.9 * length, v),
                    Vector2::new(-0.7, 0.),
                    length,
                ));
            }
            for (start, velocity, span) in lines {
                let (curve, isometry) = loft
                    .straight(start, velocity, span)
                    .expect("the pcurve is at a section or from end to end");
                for k in 0..=8 {
                    let t = span * k as f64 / 8.;
                    let uv = UVmm(start + velocity * t);
                    let [du, dv] = loft.derivatives(uv);
                    let p = isometry * curve.point(Umm(t));
                    let d = isometry.rotation * curve.tangent(Umm(t));
                    assert!((p - loft.point(uv)).length() <= ROUNDING, "{uv:?}");
                    assert!((d - (du * velocity.x + dv * velocity.y)).length() <= ROUNDING);
                }
            }
            // Between sections, leaning, and up part of the loft.
            let between = Vector2::new(1., (loft.v()[0] + loft.v()[1]) / 2.);
            assert!(loft.straight(between, Vector2::X, 1.).is_none());
            let leaning = Vector2::new(1., 1e-6);
            assert!(
                loft.straight(Vector2::new(1., lo.v()), leaning, 1.)
                    .is_none()
            );
            let part = Vector2::new(1., lo.v());
            assert!(loft.straight(part, Vector2::Y, height / 2.).is_none());
        }
    }

    /// The inner knot at 0.3 leaves the last span from 0.3 to 0.9, whose end, as a share of the
    /// way across it, rounds to past 0.9.
    #[test]
    fn a_loft_through_sections_at_uneven_v_passes_through_its_last_section() {
        /// How far from the section the loft's point may be, by rounding in sums of terms about
        /// this large.
        const ROUNDING: f64 = 1e-12;
        let v = [0., 0.1, 0.3, 0.5, 0.9];
        let sections = v
            .iter()
            .map(|&z| line([1., 2., z], [3. + z, 2., z]))
            .collect();
        let loft = Loft::new(sections, v.to_vec(), 2., false, Some(spline(&v)))
            .expect("the sections are apart");
        for (u, end) in [
            (0., Point3::new(1., 2., 0.9)),
            (2., Point3::new(3.9, 2., 0.9)),
        ] {
            let p = loft.point(UVmm::new(u, 0.9));
            assert!((p - end).length() <= ROUNDING, "{u}: {p:?}");
        }
    }

    /// Each spline below has the sections' `v` in its domain, except where that is what is tested:
    /// on the clamped knots from 0 to 2 the basis at `v = [0, 1, 2]` is the identity.
    #[test]
    fn a_spline_on_closed_or_unclamped_knots_or_short_of_the_sections_is_refused() {
        let sections = || {
            vec![
                line([0., 0., 0.], [2., 0., 0.]),
                line([0., 1., 3.], [4., 1., 3.]),
                line([1., 0., 6.], [3., 2., 6.]),
            ]
        };
        let spline = |knots| LoftSpline {
            knots,
            inverse: DMatrix::identity(3, 3),
        };
        let new =
            |v: [f64; 3], knots| Loft::new(sections(), v.to_vec(), 2., false, Some(spline(knots)));
        // Over 1 to 3.
        let unclamped = KnotVector::unclamped(vec![0., 1., 2., 3., 4.], 1).expect("open knots");
        assert_eq!(
            new([1., 2., 3.], unclamped).err(),
            Some(GeometryError::Loft)
        );
        let closed = KnotVector::new(vec![0., 0., 1., 2., 2.], 1, true).expect("closed knots");
        assert_eq!(new([0., 1., 2.], closed).err(), Some(GeometryError::Loft));
        let open = || KnotVector::new(vec![0., 0., 1., 2., 2.], 1, false).expect("clamped knots");
        assert!(new([0., 1., 2.], open()).is_ok());
        for v in [[0., 3., 6.], [-1., 1., 2.]] {
            assert_eq!(new(v, open()).err(), Some(GeometryError::Loft), "{v:?}");
        }
    }
}
