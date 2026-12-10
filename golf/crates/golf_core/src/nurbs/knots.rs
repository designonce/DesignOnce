/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Knot vectors and the B-spline basis functions they define.

use crate::error::GeometryError;

/// The highest degree a knot vector may have. The basis functions are evaluated in fixed-size
/// arrays of `MAX_DEGREE + 1`, so this bounds their size.
pub const MAX_DEGREE: usize = 15;

/// The length of a basis function array.
pub(in crate::nurbs) const BASIS_LEN: usize = MAX_DEGREE + 1;
/// The arrays the basis functions of degree 3 or less are worked out in, so that the common cubic
/// does not fill tables sized for [`MAX_DEGREE`].
pub(in crate::nurbs) const SMALL_LEN: usize = 4;

/// `BINOMIAL[n][k]` is n choose k.
pub(in crate::nurbs) const BINOMIAL: [[f64; BASIS_LEN]; BASIS_LEN] = {
    let mut table = [[0.; BASIS_LEN]; BASIS_LEN];
    let mut n = 0;
    while n < BASIS_LEN {
        table[n][0] = 1.;
        let mut k = 1;
        while k <= n {
            table[n][k] = table[n - 1][k - 1] + table[n - 1][k];
            k += 1;
        }
        n += 1;
    }
    table
};

/// A linear map of parameters from one domain onto another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParameterMap {
    /// The domain mapped from, start and end.
    pub from: (f64, f64),
    /// The domain mapped onto: `from.0` goes to `to.0` and `from.1` to `to.1`.
    pub to: (f64, f64),
}

impl ParameterMap {
    /// `t`, a parameter of [`from`](Self::from), mapped onto [`to`](Self::to). Not finite when
    /// `from` has no width.
    pub fn apply(&self, t: f64) -> f64 {
        let scale = (self.to.1 - self.to.0) / (self.from.1 - self.from.0);
        self.to.0 + (t - self.from.0) * scale
    }

    /// The map back, from [`to`](Self::to) onto [`from`](Self::from).
    pub fn inverse(&self) -> Self {
        Self {
            from: self.to,
            to: self.from,
        }
    }
}

/// The knots of one parameter direction, with its degree.
#[derive(Clone, Debug, PartialEq)]
pub struct KnotVector {
    knots: Vec<f64>,
    degree: usize,
    /// Parameters outside the domain wrap around instead of clamping.
    closed: bool,
    /// The creases inside the domain, in order: see [`Self::with_creases`].
    creases: Vec<f64>,
}

impl KnotVector {
    /// Knots of `degree`, which are clamped unless `closed`. Knots equal within rounding where
    /// they must be equal or in order are made so: the first and last `degree + 1` of clamped
    /// knots take the ends of the domain, and a knot a little below the one before takes its
    /// value.
    pub fn new(knots: Vec<f64>, degree: usize, closed: bool) -> Result<Self, GeometryError> {
        Self::checked(knots, degree, closed, !closed)
    }

    /// Open knots of `degree`, whose ends need not be clamped, as STEP allows: parameters outside
    /// the domain are clamped into it, but a curve on them need not start or end at a control
    /// point. Knots a little below the one before take its value.
    pub fn unclamped(knots: Vec<f64>, degree: usize) -> Result<Self, GeometryError> {
        Self::checked(knots, degree, false, false)
    }

    /// Knots checked as [`Self::new`] checks them, except that the ends need not be clamped.
    /// Parameters outside the domain wrap where `closed`.
    pub(in crate::nurbs) fn in_order(
        knots: Vec<f64>,
        degree: usize,
        closed: bool,
    ) -> Result<Self, GeometryError> {
        Self::checked(knots, degree, closed, false)
    }

    /// [`Self::new`], with the ends checked to be clamped only where `clamped`.
    fn checked(
        mut knots: Vec<f64>,
        degree: usize,
        closed: bool,
        clamped: bool,
    ) -> Result<Self, GeometryError> {
        if degree == 0 || degree > MAX_DEGREE {
            return Err(GeometryError::Degree { degree });
        }
        let needed = 2 * (degree + 1);
        if knots.len() < needed {
            return Err(GeometryError::TooFewKnots {
                degree,
                needed,
                got: knots.len(),
            });
        }
        if let Some(index) = knots.iter().position(|knot| !knot.is_finite()) {
            return Err(GeometryError::KnotNotFinite { index });
        }

        let first = knots[0];
        let last = knots[knots.len() - 1];
        let padding = if clamped { degree + 1 } else { 1 };
        if !knots[..padding]
            .iter()
            .all(|&knot| nearly_equal(knot, first))
        {
            return Err(GeometryError::UnclampedStart { count: padding });
        }
        if !knots[knots.len() - padding..]
            .iter()
            .all(|&knot| nearly_equal(knot, last))
        {
            return Err(GeometryError::UnclampedEnd { count: padding });
        }
        for index in padding..knots.len() - padding {
            let knot = knots[index];
            if knot < first || knot > last {
                return Err(GeometryError::KnotOutOfRange { index });
            }
            if knot < knots[index - 1] && !nearly_equal(knot, knots[index - 1]) {
                return Err(GeometryError::KnotsDecrease { index });
            }
        }
        let count = knots.len();
        let (start, end) = (knots[degree], knots[count - degree - 1]);
        if start >= end {
            return Err(GeometryError::EmptyDomain);
        }
        if clamped {
            knots
                .iter_mut()
                .for_each(|knot| *knot = knot.clamp(start, end));
            knots[..degree].fill(start);
            knots[count - degree..].fill(end);
        }
        for index in 1..knots.len() {
            knots[index] = knots[index].max(knots[index - 1]);
        }

        let vector = Self::with_creases(knots, degree, closed);
        let (min, max) = vector.domain();
        if min >= max {
            return Err(GeometryError::EmptyDomain);
        }
        Ok(vector)
    }

    /// The knots of a single Bézier span over `[0, 1]`.
    pub fn bezier(degree: usize) -> Result<Self, GeometryError> {
        if degree > MAX_DEGREE {
            return Err(GeometryError::Degree { degree });
        }
        let knots = std::iter::repeat_n(0., degree + 1)
            .chain(std::iter::repeat_n(1., degree + 1))
            .collect();
        Self::new(knots, degree, false)
    }

    /// Clamped knots for `control_points` control points, with single interior knots at unit
    /// spacing (STEP's `QUASI_UNIFORM`).
    pub fn quasi_uniform(degree: usize, control_points: usize) -> Result<Self, GeometryError> {
        if degree > MAX_DEGREE {
            return Err(GeometryError::Degree { degree });
        }
        let spans = control_points.saturating_sub(degree);
        let knots = std::iter::repeat_n(0., degree + 1)
            .chain((1..spans).map(|span| span as f64))
            .chain(std::iter::repeat_n(spans as f64, degree + 1))
            .collect();
        Self::new(knots, degree, false)
    }

    /// Clamped knots for a chain of Bézier spans, with interior knots of multiplicity `degree` at
    /// unit spacing (STEP's `BEZIER`). `control_points` must be `k * degree + 1`.
    pub fn piecewise_bezier(degree: usize, control_points: usize) -> Result<Self, GeometryError> {
        if degree == 0 || control_points < 2 || !(control_points - 1).is_multiple_of(degree) {
            return Err(GeometryError::NotPiecewiseBezier {
                degree,
                control_points,
            });
        }
        let spans = (control_points - 1) / degree;
        let knots = std::iter::repeat_n(0., degree + 1)
            .chain((1..spans).flat_map(|span| std::iter::repeat_n(span as f64, degree)))
            .chain(std::iter::repeat_n(spans as f64, degree + 1))
            .collect();
        Self::new(knots, degree, false)
    }

    /// The knots, in order, `degree + 1` more than the control points they take.
    pub fn knots(&self) -> &[f64] {
        &self.knots
    }

    /// The degree, from 1 to [`MAX_DEGREE`].
    pub fn degree(&self) -> usize {
        self.degree
    }

    /// Whether parameters outside the domain wrap around, rather than being clamped into it.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The number of control points these knots take.
    pub fn control_point_count(&self) -> usize {
        self.knots.len() - self.degree - 1
    }

    /// The first and last parameter values, `knots[degree]` and `knots[len - degree - 1]`.
    pub fn domain(&self) -> (f64, f64) {
        (
            self.knots[self.degree],
            self.knots[self.knots.len() - self.degree - 1],
        )
    }

    /// Wraps `u` into `[min, max)` for a closed knot vector with a positive finite period.
    /// Returns `None` for open knots, non-finite inputs, or non-positive/non-finite periods.
    pub fn wrap(&self, u: f64) -> Option<f64> {
        if !self.closed {
            return None;
        }
        let (min, max) = self.domain();
        let period = max - min;
        if !(period.is_finite() && period > 0. && u.is_finite()) {
            return None;
        }
        if u >= min && u < max {
            return Some(u);
        }
        let p = two_sum(max, -min);
        let shifted = if p.1 == 0. {
            let d = two_sum(u, -min);
            let rem = if d.0.is_finite() && d.1.is_finite() {
                (d.0.rem_euclid(period) + d.1 % period).rem_euclid(period)
            } else {
                (u.rem_euclid(period) - min.rem_euclid(period)).rem_euclid(period)
            };
            min + rem
        } else {
            wrap_exact(u, min, max)
        };
        let wrapped = if shifted >= max { min } else { shifted };
        (wrapped.is_finite() && wrapped >= min && wrapped < max).then_some(wrapped)
    }

    /// The distinct knot values inside the domain, in order, from its start to its end.
    pub fn breakpoints(&self) -> impl Iterator<Item = f64> + '_ {
        self.spans()
            .map(|i| self.knots[i])
            .chain(std::iter::once(self.domain().1))
    }

    /// The creases, where a curve or surface may turn sharply: knots inside the domain repeated as
    /// many times as the degree, and the start of a closed domain where it or its end is one, in
    /// order.
    pub fn creases(&self) -> &[f64] {
        &self.creases
    }

    /// The ends of the span holding `t` that are creases, where a curve or surface may turn
    /// sharply: knots inside the domain repeated as many times as the degree, or the start of a
    /// closed domain, which is also its end. Each with the span's width.
    pub fn creases_beside(&self, t: f64) -> impl Iterator<Item = (f64, f64)> + '_ {
        let (min, max) = self.domain();
        let span = self.span(t);
        let width = self.knots[span + 1] - self.knots[span];
        [self.knots[span], self.knots[span + 1]]
            .into_iter()
            .filter(move |&knot| {
                let repeats = self.knots.iter().filter(|&&other| other == knot).count();
                repeats >= self.degree
                    && ((min < knot && knot < max) || (self.closed && (knot == min || knot == max)))
            })
            .map(move |knot| {
                (
                    if self.closed && knot == max {
                        min
                    } else {
                        knot
                    },
                    width,
                )
            })
    }

    /// Knots that need no checking, with their creases found: where a curve or surface may turn
    /// sharply, knots inside the domain repeated as many times as the degree. The start of a
    /// closed domain is one where it, or its end, is.
    fn with_creases(knots: Vec<f64>, degree: usize, closed: bool) -> Self {
        let (min, max) = (knots[degree], knots[knots.len() - degree - 1]);
        let mut creases = knots
            .chunk_by(|a, b| a == b)
            .filter(|run| {
                let knot = run[0];
                run.len() >= degree
                    && ((min < knot && knot < max) || (closed && (knot == min || knot == max)))
            })
            .map(|run| if run[0] == max { min } else { run[0] })
            .collect::<Vec<_>>();
        creases.sort_by(f64::total_cmp);
        creases.dedup();
        Self {
            knots,
            degree,
            closed,
            creases,
        }
    }

    /// The parameters around `t`, which must be inside the domain, over which curves and surfaces
    /// on these knots are smooth: from the crease at or before `t`, or the start of the domain, to
    /// just short of the next crease after it, or the end of the domain. A closed domain with
    /// creases is cut at its start and end too, and one without is unbounded.
    pub(in crate::nurbs) fn smooth_stretch(&self, t: f64) -> (f64, f64) {
        let (min, max) = self.domain();
        if self.closed && self.creases.is_empty() {
            return (f64::NEG_INFINITY, f64::INFINITY);
        }
        let after = self.creases.partition_point(|&crease| crease <= t);
        (
            after
                .checked_sub(1)
                .map_or(min, |at| self.creases[at].max(min)),
            self.creases
                .get(after)
                .map_or(max, |crease| crease.next_down()),
        )
    }

    /// The parameter just past the `high` or low end of `stretch`, a stretch from
    /// [`Self::smooth_stretch`], where a search held against that end carries on. Across the start
    /// and end of a closed domain it wraps round. `None` at the ends of an open domain.
    pub(in crate::nurbs) fn past(&self, (lo, hi): (f64, f64), high: bool) -> Option<f64> {
        let (min, max) = self.domain();
        match high {
            true if hi < max => Some(hi.next_up()),
            false if lo > min => Some(lo.next_down()),
            true if self.closed => Some(min),
            false if self.closed => Some(max),
            _ => None,
        }
    }

    /// Whether the first `degree + 1` knots are equal, or the last where `high`, so that a curve
    /// on them starts, or ends, at its first, or last, control point.
    pub(crate) fn clamped_at(&self, high: bool) -> bool {
        let ends = match high {
            false => &self.knots[..=self.degree],
            true => &self.knots[self.knots.len() - self.degree - 1..],
        };
        ends.iter().all(|&knot| knot == ends[0])
    }

    /// The knots in reverse order, over the same domain up to rounding.
    pub fn reversed(&self) -> Self {
        let (min, max) = self.domain();
        Self::with_creases(
            self.knots
                .iter()
                .rev()
                .map(|knot| min + (max - knot))
                .collect(),
            self.degree,
            self.closed,
        )
    }

    /// The knots mapped linearly so the domain runs from `min` to `max`. The domain is read back
    /// from the mapped knots, so its ends can differ from `min` and `max` by rounding.
    pub fn reparameterized(&self, min: f64, max: f64) -> Result<Self, GeometryError> {
        if !(min.is_finite() && max.is_finite() && min < max) {
            return Err(GeometryError::InvalidDomain { min, max });
        }
        let map = ParameterMap {
            from: self.domain(),
            to: (min, max),
        };
        let knots = self.knots.iter().map(|&knot| map.apply(knot)).collect();
        Self::in_order(knots, self.degree, self.closed)
    }

    /// `t` moved into the domain: wrapped around when closed, clamped otherwise.
    pub fn constrain(&self, t: f64) -> f64 {
        let (min, max) = self.domain();
        if self.closed && !(min..=max).contains(&t) {
            // rem_euclid can round up to the divisor itself, so clamp again.
            (min + (t - max).rem_euclid(max - min)).clamp(min, max)
        } else {
            t.clamp(min, max)
        }
    }

    /// The index `i` of the span `knots[i] <= t < knots[i + 1]`, kept within the domain. At the
    /// end of the domain it is the last span of non-zero width.
    pub fn span(&self, t: f64) -> usize {
        let last = self.control_point_count() - 1;
        let inner = &self.knots[self.degree..=last];
        let max = self.knots[last + 1];
        let below = match t >= max {
            true => inner.partition_point(|&knot| knot < max),
            false => inner.partition_point(|&knot| t >= knot),
        };
        self.degree + below.saturating_sub(1)
    }

    /// The index of the last span of non-zero width that starts below `t`, for `t` inside the
    /// domain; at either end of the domain, [`Self::span`], the span of non-zero width inside it.
    pub(crate) fn span_from_left(&self, t: f64) -> usize {
        let (min, max) = self.domain();
        match min < t && t < max {
            // `knots[degree]` is below `t` and `knots[control_point_count]` is not.
            true => self.knots.partition_point(|&knot| knot < t) - 1,
            false => self.span(t),
        }
    }

    /// The index of every span of non-zero width inside the domain.
    pub fn spans(&self) -> impl Iterator<Item = usize> + '_ {
        (self.degree..self.control_point_count()).filter(|&i| self.knots[i] < self.knots[i + 1])
    }

    /// The `degree + 1` basis functions that are non-zero on `span`, at `t`, in the first
    /// `degree + 1` entries.
    pub(crate) fn basis(&self, span: usize, t: f64) -> [f64; BASIS_LEN] {
        match self.degree < SMALL_LEN {
            true => self.basis_in::<SMALL_LEN>(span, t),
            false => self.basis_in::<BASIS_LEN>(span, t),
        }
    }

    /// The value of each basis function at `t`: the `degree + 1` of [`Self::span`]`(t)` at
    /// `span - degree..=span`, and zero for the others; all zero for a `t` outside the domain or
    /// NaN.
    pub fn basis_values(&self, t: f64) -> Vec<f64> {
        let mut values = vec![0.; self.control_point_count()];
        let (min, max) = self.domain();
        if (min..=max).contains(&t) {
            let span = self.span(t);
            values[span - self.degree..=span].copy_from_slice(&self.basis(span, t)[..=self.degree]);
        }
        values
    }

    /// [`Self::basis`], working in arrays of `N`, which must be more than the degree.
    fn basis_in<const N: usize>(&self, span: usize, t: f64) -> [f64; BASIS_LEN] {
        let p = self.degree;
        let knots = &self.knots;
        let mut left = [0.; N];
        let mut right = [0.; N];
        let mut basis = [0.; N];
        basis[0] = 1.;
        for j in 1..=p {
            left[j] = t - knots[span + 1 - j];
            right[j] = knots[span + j] - t;
            let mut saved = 0.;
            for r in 0..j {
                let temp = basis[r] / (right[r + 1] + left[j - r]);
                basis[r] = saved + right[r + 1] * temp;
                saved = left[j - r] * temp;
            }
            basis[j] = saved;
        }
        let mut out = [0.; BASIS_LEN];
        out[..N].copy_from_slice(&basis);
        out
    }

    /// Whether the basis functions fit arrays of [`SMALL_LEN`].
    pub(in crate::nurbs) fn small(&self) -> bool {
        self.degree < SMALL_LEN
    }

    /// The `degree + 1` basis functions that are non-zero on `span`, and their first derivatives,
    /// at `t`, in arrays of `N`, which must be more than the degree.
    pub(in crate::nurbs) fn basis_and_derivative<const N: usize>(
        &self,
        span: usize,
        t: f64,
    ) -> ([f64; N], [f64; N]) {
        let p = self.degree;
        let knots = &self.knots;
        let mut left = [0.; N];
        let mut right = [0.; N];
        let mut basis = [0.; N];
        let mut derivative = [0.; N];
        basis[0] = 1.;
        for j in 1..=p {
            left[j] = t - knots[span + 1 - j];
            right[j] = knots[span + j] - t;
            let mut saved = 0.;
            for r in 0..j {
                // On the last row, `temp` is a basis function of one degree less over its knots'
                // width, and each derivative is the difference of two of them times the degree.
                let temp = basis[r] / (right[r + 1] + left[j - r]);
                if j == p {
                    derivative[r] -= temp;
                    derivative[r + 1] = temp;
                }
                basis[r] = saved + right[r + 1] * temp;
                saved = left[j - r] * temp;
            }
            basis[j] = saved;
        }
        let degree = p as f64;
        derivative[..=p].iter_mut().for_each(|d| *d *= degree);
        (basis, derivative)
    }

    /// `ders[k][j]` is the `k`th derivative of the `j`th basis function that is non-zero on
    /// `span`, at `t`, for `k < COUNT`. Derivatives above the degree are zero.
    pub(in crate::nurbs) fn basis_derivatives<const COUNT: usize>(
        &self,
        span: usize,
        t: f64,
    ) -> [[f64; BASIS_LEN]; COUNT] {
        match self.degree < SMALL_LEN {
            true => self
                .basis_derivatives_in::<SMALL_LEN, COUNT>(span, t)
                .map(|row| {
                    let mut padded = [0.; BASIS_LEN];
                    padded[..SMALL_LEN].copy_from_slice(&row);
                    padded
                }),
            false => self.basis_derivatives_in::<BASIS_LEN, COUNT>(span, t),
        }
    }

    /// [`Self::basis_derivatives`], working in arrays of `N`, which must be more than the degree.
    pub(in crate::nurbs) fn basis_derivatives_in<const N: usize, const COUNT: usize>(
        &self,
        span: usize,
        t: f64,
    ) -> [[f64; N]; COUNT] {
        const { assert!(COUNT >= 1 && COUNT <= BASIS_LEN) };
        let p = self.degree;
        let knots = &self.knots;

        // The lower triangle holds the basis functions of each degree, and the upper the knot
        // differences between them.
        let mut ndu = [[0.; N]; N];
        let mut left = [0.; N];
        let mut right = [0.; N];
        ndu[0][0] = 1.;
        for j in 1..=p {
            left[j] = t - knots[span + 1 - j];
            right[j] = knots[span + j] - t;
            let mut saved = 0.;
            for r in 0..j {
                ndu[j][r] = right[r + 1] + left[j - r];
                let temp = ndu[r][j - 1] / ndu[j][r];
                ndu[r][j] = saved + right[r + 1] * temp;
                saved = left[j - r] * temp;
            }
            ndu[j][j] = saved;
        }

        let mut ders = [[0.; N]; COUNT];
        for j in 0..=p {
            ders[0][j] = ndu[j][p];
        }

        let n = (COUNT - 1).min(p);
        let mut a = [[0.; N]; 2];
        for r in 0..=p {
            let (mut s1, mut s2) = (0, 1);
            a[0][0] = 1.;
            for k in 1..=n {
                let mut d = 0.;
                let rk = r as isize - k as isize;
                let pk = p - k;
                if r >= k {
                    a[s2][0] = a[s1][0] / ndu[pk + 1][r - k];
                    d = a[s2][0] * ndu[r - k][pk];
                }
                let j1 = if rk >= -1 { 1 } else { (-rk) as usize };
                let j2 = if r <= pk + 1 { k - 1 } else { p - r };
                for j in j1..=j2 {
                    let rkj = (rk + j as isize) as usize;
                    a[s2][j] = (a[s1][j] - a[s1][j - 1]) / ndu[pk + 1][rkj];
                    d += a[s2][j] * ndu[rkj][pk];
                }
                if r <= pk {
                    a[s2][k] = -a[s1][k - 1] / ndu[pk + 1][r];
                    d += a[s2][k] * ndu[r][pk];
                }
                ders[k][r] = d;
                std::mem::swap(&mut s1, &mut s2);
            }
        }

        let mut factor = p as f64;
        for (k, row) in ders.iter_mut().enumerate().take(n + 1).skip(1) {
            row[..=p].iter_mut().for_each(|der| *der *= factor);
            factor *= (p - k) as f64;
        }
        ders
    }
}

/// Equal within `f64::EPSILON`, absolutely or relative to the larger of the two.
fn nearly_equal(a: f64, b: f64) -> bool {
    let difference = (a - b).abs();
    difference <= f64::EPSILON || difference <= f64::EPSILON * a.abs().max(b.abs())
}

fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let v = s - a;
    (s, (a - (s - v)) + (b - v))
}

const MANTISSA_BITS: u32 = f64::MANTISSA_DIGITS - 1;
const EXPONENT_MASK: u64 = 0x7ff;
const EXPONENT_BIAS: i32 = 1023;
const SUBNORMAL_EXP: i32 = 1 - EXPONENT_BIAS - MANTISSA_BITS as i32;
const IMPLICIT_BIT: u64 = 1u64 << MANTISSA_BITS;
const MANTISSA_MASK: u64 = IMPLICIT_BIT - 1;
/// Exact bit span of all finite `f64` magnitudes plus carry headroom during doubling.
const EXACT_LIMBS: usize =
    ((EXPONENT_BIAS - SUBNORMAL_EXP) as usize + f64::MANTISSA_DIGITS as usize + 64) / 64;

#[derive(Clone, Copy)]
struct BigNat([u64; EXACT_LIMBS]);

impl BigNat {
    const ZERO: Self = Self([0; EXACT_LIMBS]);

    fn from_shifted(mant: u64, shift: usize) -> Self {
        let mut out = Self::ZERO;
        if mant == 0 {
            return out;
        }
        let word = shift / 64;
        let bit = shift % 64;
        out.0[word] = mant << bit;
        if bit > 0 {
            out.0[word + 1] = mant >> (64 - bit);
        }
        out
    }

    fn is_zero(&self) -> bool {
        self.0.iter().all(|&w| w == 0)
    }

    fn ge(&self, rhs: &Self) -> bool {
        self.0.iter().rev().cmp(rhs.0.iter().rev()) != core::cmp::Ordering::Less
    }

    fn add_one(&mut self) {
        let mut carry = 1u128;
        for w in &mut self.0 {
            let sum = u128::from(*w) + carry;
            *w = sum as u64;
            carry = sum >> 64;
            if carry == 0 {
                break;
            }
        }
    }

    fn add_assign(&mut self, rhs: &Self) {
        let mut carry = 0u128;
        for (a, &b) in self.0.iter_mut().zip(&rhs.0) {
            let sum = u128::from(*a) + u128::from(b) + carry;
            *a = sum as u64;
            carry = sum >> 64;
        }
    }

    fn sub_assign(&mut self, rhs: &Self) {
        let mut borrow = 0u128;
        for (a, &b) in self.0.iter_mut().zip(&rhs.0) {
            let sub = u128::from(b) + borrow;
            if u128::from(*a) >= sub {
                *a = (u128::from(*a) - sub) as u64;
                borrow = 0;
            } else {
                *a = ((1u128 << 64) + u128::from(*a) - sub) as u64;
                borrow = 1;
            }
        }
    }

    fn shl1(&mut self) {
        let mut carry = 0u64;
        for w in &mut self.0 {
            let next = *w >> 63;
            *w = (*w << 1) | carry;
            carry = next;
        }
    }

    fn rem_shifted(mant: u64, shift: usize, modulus: &Self) -> Self {
        let mut acc = Self::ZERO;
        if mant == 0 {
            return acc;
        }
        let top = u64::BITS - mant.leading_zeros();
        for bit in (0..top).rev() {
            acc.shl1();
            if ((mant >> bit) & 1) != 0 {
                acc.add_one();
            }
            if acc.ge(modulus) {
                acc.sub_assign(modulus);
            }
        }
        for _ in 0..shift {
            acc.shl1();
            if acc.ge(modulus) {
                acc.sub_assign(modulus);
            }
        }
        acc
    }

    fn rem_signed(negative: bool, mant: u64, shift: usize, modulus: &Self) -> Self {
        let mut rem = Self::rem_shifted(mant, shift, modulus);
        if negative && !rem.is_zero() {
            let mut neg = *modulus;
            neg.sub_assign(&rem);
            rem = neg;
        }
        rem
    }

    fn msb(&self) -> Option<usize> {
        self.0.iter().enumerate().rev().find_map(|(i, &w)| {
            (w != 0).then(|| i * 64 + (u64::BITS - 1 - w.leading_zeros()) as usize)
        })
    }

    fn bit(&self, index: usize) -> bool {
        ((self.0[index / 64] >> (index % 64)) & 1) != 0
    }

    fn any_below(&self, count: usize) -> bool {
        let full = count / 64;
        let rem = count % 64;
        self.0[..full].iter().any(|&w| w != 0)
            || (rem > 0 && (self.0[full] & ((1u64 << rem) - 1)) != 0)
    }

    fn slice_u64(&self, start: usize) -> u64 {
        let word = start / 64;
        let bit = start % 64;
        let lo = self.0[word] >> bit;
        if bit == 0 || word + 1 >= EXACT_LIMBS {
            lo
        } else {
            lo | (self.0[word + 1] << (64 - bit))
        }
    }

    fn as_f64_signed(&self, negative: bool, base_exp: i32) -> f64 {
        let Some(msb) = self.msb() else {
            return 0.;
        };
        let e_lead = base_exp + msb as i32;
        let mut lsb_exp = (e_lead - MANTISSA_BITS as i32).max(SUBNORMAL_EXP);
        let mut sig = if lsb_exp > base_exp {
            let drop = (lsb_exp - base_exp) as usize;
            let mut s = self.slice_u64(drop);
            let guard = self.bit(drop - 1);
            let sticky = self.any_below(drop - 1);
            if guard && (sticky || (s & 1) != 0) {
                s += 1;
            }
            s
        } else {
            self.0[0] << (base_exp - lsb_exp)
        };
        if sig == (IMPLICIT_BIT << 1) {
            sig >>= 1;
            lsb_exp += 1;
        }
        let (raw_exp, frac) = if lsb_exp == SUBNORMAL_EXP && sig < IMPLICIT_BIT {
            (0u64, sig)
        } else {
            (
                (lsb_exp + MANTISSA_BITS as i32 + EXPONENT_BIAS) as u64,
                sig & MANTISSA_MASK,
            )
        };
        f64::from_bits((u64::from(negative) << 63) | (raw_exp << MANTISSA_BITS) | frac)
    }
}

fn decode_f64(x: f64) -> (bool, u64, i32) {
    let bits = x.to_bits();
    let negative = (bits >> 63) != 0;
    let raw_exp = ((bits >> MANTISSA_BITS) & EXPONENT_MASK) as i32;
    let frac = bits & MANTISSA_MASK;
    if raw_exp == 0 && frac == 0 {
        (false, 0, 0)
    } else if raw_exp == 0 {
        (negative, frac, SUBNORMAL_EXP)
    } else {
        (
            negative,
            frac | IMPLICIT_BIT,
            raw_exp - EXPONENT_BIAS - MANTISSA_BITS as i32,
        )
    }
}

/// Rounded Euclidean representative of finite `u` in `[min, max]` when `max - min` rounds in `f64`.
fn wrap_exact(u: f64, min: f64, max: f64) -> f64 {
    let (min_neg, min_m, min_e) = decode_f64(min);
    let (max_neg, max_m, max_e) = decode_f64(max);
    let (u_neg, u_m, u_e) = decode_f64(u);
    let base_exp = [(min_m, min_e), (max_m, max_e), (u_m, u_e)]
        .into_iter()
        .filter(|&(m, _)| m != 0)
        .map(|(_, e)| e)
        .min()
        .unwrap_or(0);
    let shift = |m: u64, e: i32| if m == 0 { 0 } else { (e - base_exp) as usize };
    let min_nat = BigNat::from_shifted(min_m, shift(min_m, min_e));
    let max_nat = BigNat::from_shifted(max_m, shift(max_m, max_e));
    let period = match (max_neg, min_neg) {
        (false, false) => {
            let mut p = max_nat;
            p.sub_assign(&min_nat);
            p
        }
        (false, true) => {
            let mut p = max_nat;
            p.add_assign(&min_nat);
            p
        }
        (true, true) => {
            let mut p = min_nat;
            p.sub_assign(&max_nat);
            p
        }
        (true, false) => return min,
    };
    let u_mod = BigNat::rem_signed(u_neg, u_m, shift(u_m, u_e), &period);
    let min_mod = BigNat::rem_signed(min_neg, min_m, shift(min_m, min_e), &period);
    let rem = if u_mod.ge(&min_mod) {
        let mut d = u_mod;
        d.sub_assign(&min_mod);
        d
    } else {
        let mut d = period;
        d.sub_assign(&min_mod);
        d.add_assign(&u_mod);
        d
    };
    let (res_neg, res_nat) = if !min_neg {
        let mut v = min_nat;
        v.add_assign(&rem);
        (false, v)
    } else if rem.ge(&min_nat) {
        let mut v = rem;
        v.sub_assign(&min_nat);
        (false, v)
    } else {
        let mut v = min_nat;
        v.sub_assign(&rem);
        (true, v)
    };
    res_nat.as_f64_signed(res_neg, base_exp)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Degree 2, with a repeated interior knot.
    fn example() -> KnotVector {
        KnotVector::new(vec![0., 0., 0., 1., 2., 3., 4., 4., 5., 5., 5.], 2, false).expect("valid")
    }

    #[test]
    fn spans_around_a_repeated_knot() {
        let knots = example();
        assert_eq!(knots.span(2.5), 4);
        assert_eq!(knots.span(0.), 2);
        assert_eq!(knots.span(4.), 7);
        assert_eq!(
            knots.span(5.),
            7,
            "the end of the domain is in the last span"
        );
        assert_eq!(knots.spans().collect::<Vec<_>>(), vec![2, 3, 4, 5, 7]);
    }

    #[test]
    fn the_basis_worked_in_small_arrays_is_the_basis_worked_in_full_ones() {
        for degree in 1..=7 {
            // Clamped, with an interior knot repeated up to the degree.
            let mut values = vec![0.; degree + 1];
            values.extend([0.5, 1., 1., 2.5, 3.]);
            values.extend(std::iter::repeat_n(3.5, degree.min(3)));
            values.extend(std::iter::repeat_n(5., degree + 1));
            let knots = KnotVector::new(values, degree, false).expect("valid knots");
            let (min, max) = knots.domain();
            for k in 0..=100 {
                let t = min + (max - min) * k as f64 / 100.;
                let span = knots.span(t);
                assert_eq!(
                    knots.basis(span, t),
                    knots.basis_in::<BASIS_LEN>(span, t),
                    "degree {degree} at {t}"
                );
                assert_eq!(
                    knots.basis_derivatives::<4>(span, t),
                    knots.basis_derivatives_in::<BASIS_LEN, 4>(span, t),
                    "degree {degree} at {t}"
                );
            }
        }
    }

    #[test]
    fn the_first_derivative_path_gives_the_basis_and_derivatives_of_the_general_one() {
        /// How far the two paths' derivatives may be apart, relative to the largest, by rounding.
        const DERIVATIVE_ROUNDING: f64 = 1e-14;
        for degree in 1..=7 {
            // Clamped, with an interior knot repeated up to the degree.
            let mut values = vec![0.; degree + 1];
            values.extend([0.5, 1., 1., 2.5, 3.]);
            values.extend(std::iter::repeat_n(3.5, degree.min(3)));
            values.extend(std::iter::repeat_n(5., degree + 1));
            let knots = KnotVector::new(values, degree, false).expect("valid knots");
            let (min, max) = knots.domain();
            for k in 0..=100 {
                let t = min + (max - min) * k as f64 / 100.;
                let span = knots.span(t);
                let (basis, derivative) = knots.basis_and_derivative::<BASIS_LEN>(span, t);
                let [general, general_derivative] = knots.basis_derivatives::<2>(span, t);
                assert_eq!(basis, general, "degree {degree} at {t}");
                let largest = general_derivative.iter().fold(1f64, |m, d| m.max(d.abs()));
                for (got, want) in derivative.iter().zip(&general_derivative) {
                    assert!(
                        (got - want).abs() <= DERIVATIVE_ROUNDING * largest,
                        "degree {degree} at {t}: {derivative:?} against {general_derivative:?}"
                    );
                }
                if knots.small() {
                    let (small, small_derivative) =
                        knots.basis_and_derivative::<SMALL_LEN>(span, t);
                    assert_eq!(small[..], basis[..SMALL_LEN]);
                    assert_eq!(small_derivative[..], derivative[..SMALL_LEN]);
                }
            }
        }
    }

    #[test]
    fn basis_values() {
        let knots = example();
        let basis = knots.basis(4, 2.5);
        assert_eq!(basis[..3], [0.125, 0.75, 0.125]);
    }

    #[test]
    fn at_a_knot_repeated_degree_times_the_basis_is_the_next_span_s_bernstein_basis() {
        let knots = KnotVector::new(vec![0., 0., 0., 1., 1., 2., 2., 2.], 2, false).expect("valid");
        assert_eq!(knots.basis_values(0.5), [0.25, 0.5, 0.25, 0., 0.]);
        assert_eq!(knots.basis_values(1.), [0., 0., 1., 0., 0.]);
        assert_eq!(knots.basis_values(1.5), [0., 0., 0.25, 0.5, 0.25]);
        let line = KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid");
        assert_eq!(line.basis_values(0.25), [0.75, 0.25]);
    }

    #[test]
    fn at_the_last_parameter_the_last_function_of_clamped_knots_is_one() {
        let cubic =
            KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false).expect("valid");
        assert_eq!(cubic.basis_values(2.), [0., 0., 0., 0., 1.]);
        assert_eq!(cubic.basis_values(0.), [1., 0., 0., 0., 0.]);
        // The end knot repeated once more than clamping needs: the last span of non-zero width.
        let repeated = KnotVector::new(vec![0., 0., 1., 1., 1.], 1, false).expect("valid");
        assert_eq!(repeated.basis_values(1.), [0., 1., 0.]);
    }

    #[test]
    fn outside_the_domain_or_at_nan_every_function_is_zero() {
        let knots = KnotVector::new(vec![0., 0., 0., 1., 1., 2., 2., 2.], 2, false).expect("valid");
        for t in [
            -1.,
            -f64::MIN_POSITIVE,
            2. + 4. * f64::EPSILON,
            3.,
            f64::NAN,
        ] {
            assert_eq!(knots.basis_values(t), [0.; 5], "at {t}");
        }
    }

    #[test]
    fn basis_derivative_values() {
        let knots = example();
        let ders = knots.basis_derivatives::<4>(4, 2.5);
        assert_eq!(ders[0][..3], [0.125, 0.75, 0.125]);
        assert_eq!(ders[1][..3], [-0.5, 0., 0.5]);
        assert_eq!(ders[2][..3], [1., -2., 1.]);
        assert_eq!(ders[3][..3], [0., 0., 0.], "above the degree");
    }

    #[test]
    fn binomials() {
        assert_eq!(BINOMIAL[4][..5], [1., 4., 6., 4., 1.]);
        assert_eq!(BINOMIAL[15][7], 6435.);
    }

    #[test]
    fn the_end_of_the_domain_is_in_a_span_of_non_zero_width() {
        let closed = KnotVector::new(vec![0., 0., 1., 2., 2., 3., 3.], 2, true).expect("valid");
        assert_eq!(closed.domain(), (1., 2.));
        assert_eq!(closed.span(2.), 2);
        let repeated = KnotVector::new(vec![0., 0., 1., 1., 1.], 1, false).expect("valid");
        assert_eq!(repeated.span(1.), 1);
    }

    #[test]
    fn breakpoints_reversal_and_reparameterization() {
        let knots = example();
        assert_eq!(
            knots.breakpoints().collect::<Vec<_>>(),
            vec![0., 1., 2., 3., 4., 5.]
        );
        assert_eq!(
            knots.reversed().knots(),
            [0., 0., 0., 1., 1., 2., 3., 4., 5., 5., 5.]
        );
        assert_eq!(
            knots.reparameterized(-1., 1.).expect("valid").knots(),
            [
                -1.,
                -1.,
                -1.,
                -0.6,
                -0.19999999999999996,
                0.20000000000000018,
                0.6000000000000001,
                0.6000000000000001,
                1.,
                1.,
                1.
            ]
        );
        assert_eq!(
            knots.reparameterized(1., 1.),
            Err(GeometryError::InvalidDomain { min: 1., max: 1. })
        );
    }

    #[test]
    fn closed_parameters_wrap_and_open_ones_clamp() {
        let open = KnotVector::new(vec![-1., -1., 3., 3.], 1, false).expect("valid");
        let closed = KnotVector::new(vec![-1., -1., 3., 3.], 1, true).expect("valid");
        assert_eq!(open.constrain(-2.), -1.);
        assert_eq!(closed.constrain(-2.), 2.);
        assert_eq!(closed.constrain(4.), 0.);
        assert_eq!(closed.constrain(1.), 1.);
    }

    #[test]
    fn quasi_uniform_knots() {
        assert_eq!(
            KnotVector::quasi_uniform(1, 4).expect("valid").knots(),
            [0., 0., 1., 2., 3., 3.]
        );
        assert_eq!(
            KnotVector::quasi_uniform(3, 6).expect("valid").knots(),
            [0., 0., 0., 0., 1., 2., 3., 3., 3., 3.]
        );
    }

    #[test]
    fn piecewise_bezier_knots() {
        assert_eq!(
            KnotVector::piecewise_bezier(2, 5).expect("valid").knots(),
            [0., 0., 0., 1., 1., 2., 2., 2.]
        );
        assert_eq!(
            KnotVector::piecewise_bezier(2, 4),
            Err(GeometryError::NotPiecewiseBezier {
                degree: 2,
                control_points: 4
            })
        );
    }

    /// Clamped ends and repeated knots written a rounding apart, made equal to the ends of the
    /// domain and to the knot before.
    #[test]
    fn knots_equal_within_rounding_are_made_equal() {
        let knots = KnotVector::new(
            vec![
                0.,
                1e-17,
                0.,
                1.,
                1.,
                1f64.next_down(),
                2.,
                2f64.next_up(),
                2.,
            ],
            2,
            false,
        )
        .expect("equal within rounding");
        assert_eq!(knots.knots(), [0., 0., 0., 1., 1., 1., 2., 2., 2.]);
        assert!(knots.clamped_at(false) && knots.clamped_at(true));
    }

    /// The stretches between creases found once agree with those found by scanning the knots.
    #[test]
    fn smooth_stretches_agree_with_a_scan_of_the_knots() {
        let scanned = |knots: &KnotVector, t: f64| {
            let (min, max) = knots.domain();
            let creases = knots
                .knots()
                .chunk_by(|a, b| a == b)
                .filter(|run| {
                    let knot = run[0];
                    run.len() >= knots.degree()
                        && ((min < knot && knot < max)
                            || (knots.is_closed() && (knot == min || knot == max)))
                })
                .map(|run| if run[0] == max { min } else { run[0] })
                .collect::<Vec<_>>();
            if knots.is_closed() && creases.is_empty() {
                return (f64::NEG_INFINITY, f64::INFINITY);
            }
            (
                creases
                    .iter()
                    .copied()
                    .filter(|&c| c <= t)
                    .fold(min, f64::max),
                creases
                    .iter()
                    .copied()
                    .filter(|&c| c > t)
                    .reduce(f64::min)
                    .map_or(max, f64::next_down),
            )
        };
        let vectors = [
            example(),
            KnotVector::new(vec![0., 0., 1., 2., 2., 3., 3.], 1, true).expect("valid"),
            KnotVector::new(vec![0., 1., 2., 3., 4., 5.], 1, true).expect("valid"),
            KnotVector::new(vec![0., 1., 2., 3., 4., 5., 6., 7.], 2, true).expect("valid"),
            KnotVector::new(vec![0., 0., 0., 1., 1., 2., 3., 3., 3.], 2, true).expect("valid"),
        ];
        for knots in vectors {
            let (min, max) = knots.domain();
            for k in 0..=40 {
                let t = min + (max - min) * k as f64 / 40.;
                assert_eq!(
                    knots.smooth_stretch(t),
                    scanned(&knots, t),
                    "{knots:?} at {t}"
                );
            }
        }
    }

    #[test]
    fn invalid_knot_vectors() {
        assert_eq!(
            KnotVector::bezier(usize::MAX),
            Err(GeometryError::Degree { degree: usize::MAX })
        );
        assert_eq!(
            KnotVector::quasi_uniform(usize::MAX, 4),
            Err(GeometryError::Degree { degree: usize::MAX })
        );
        assert_eq!(
            KnotVector::new(vec![0., 1e-17, 0., 0.], 1, false),
            Err(GeometryError::EmptyDomain),
            "a domain that runs backwards by rounding"
        );
        assert_eq!(
            KnotVector::new(vec![0., 0., 1., 1.], 0, false),
            Err(GeometryError::Degree { degree: 0 })
        );
        assert_eq!(
            KnotVector::new(vec![0., 0., 0., 1., 1.], 2, false),
            Err(GeometryError::TooFewKnots {
                degree: 2,
                needed: 6,
                got: 5
            })
        );
        assert_eq!(
            KnotVector::new(vec![0., 0.5, 1., 1.], 1, false),
            Err(GeometryError::UnclampedStart { count: 2 })
        );
        assert_eq!(
            KnotVector::new(vec![0., 0., 2., 1., 3., 3.], 1, false),
            Err(GeometryError::KnotsDecrease { index: 3 })
        );
        assert_eq!(
            KnotVector::new(vec![0., 0., 0., 0.], 1, false),
            Err(GeometryError::EmptyDomain)
        );
    }

    #[test]
    fn closed_wrap_handles_half_open_boundary_and_large_finite_operands() {
        let knots = KnotVector::new(vec![-1., 0., 1., 2., 3., 4.], 1, true).expect("closed");
        assert_eq!(knots.wrap(3.), Some(0.));
        assert_eq!(knots.wrap(0.), Some(0.));
        let just_below = (-1e-17_f64).next_down();
        let wrapped = knots.wrap(just_below).expect("wraps below min");
        assert!((0. ..3.).contains(&wrapped), "{wrapped}");
        assert_eq!(knots.wrap(f64::NAN), None);
        assert_eq!(knots.wrap(f64::INFINITY), None);

        // Domain [-1e308, -9e307] has finite period 1e307, while 1e308 - (-1e308) overflows.
        let huge = KnotVector::new(vec![-1.1e308, -1e308, -9.5e307, -9e307, -8.5e307], 1, true)
            .expect("large finite closed knots");
        let w = huge.wrap(1e308).expect("overflow-safe wrap");
        assert!(w.is_finite() && (-1e308..-9e307).contains(&w), "{w}");

        // Interior parameter `u = 0` in `[-1e16, 1)` stays `0` rather than rounding to `-1e16`.
        let asymmetric =
            KnotVector::new(vec![-2e16, -1e16, 0., 1., 2.], 1, true).expect("asymmetric closed");
        assert_eq!(asymmetric.wrap(0.), Some(0.));

        // Large finite exterior input preserves phase against a nonzero domain start.
        let symmetric =
            KnotVector::new(vec![-2., -1., 0., 1., 2.], 1, true).expect("symmetric closed");
        assert_eq!(symmetric.wrap((1u64 << 54) as f64), Some(0.));

        // Asymmetric domain whose `max - min` rounds in `f64` wraps upper endpoint and beyond
        // using the exact domain width.
        let m = (1u64 << 54) as f64;
        let upper = KnotVector::new(vec![-2., -1., 0., m, m + 4.], 1, true)
            .expect("asymmetric upper closed");
        assert_eq!(upper.wrap(m), Some(-1.));
        assert_eq!(upper.wrap(m + 4.), Some(3.));

        let round_down = KnotVector::new(vec![-2e16, -1e16 - 2., 0., 3., 6.], 1, true)
            .expect("round-down closed");
        assert_eq!(round_down.wrap(3.), Some(-1e16 - 2.));

        // Huge finite input over a tiny asymmetric period where `u / period` overflows `f64`.
        let small = 2_f64.powi(-62);
        let wide = KnotVector::new(vec![-1., -small, 0., 2_f64.powi(-8), 1.], 1, true)
            .expect("wide-exponent closed");
        assert_eq!(wide.wrap(2_f64.powi(1018)), Some(small));
        assert_eq!(wide.wrap(-2_f64.powi(1018)), Some(-small));

        // Large non-power-of-two asymmetric period and subnormal lower endpoint at `1e308`.
        const EXPECTED_NON_POW2: f64 = 555_713_609_630_616.;
        const EXPECTED_SUBNORMAL: f64 = 0.999_999_999_999_999_6;
        let p53 = (1u64 << 53) as f64;
        let non_pow2 =
            KnotVector::new(vec![-6., -3., 0., p53, p53 + 2.], 1, true).expect("non-pow2 closed");
        assert_eq!(non_pow2.wrap(1e308), Some(EXPECTED_NON_POW2));

        let sub = f64::from_bits(1);
        let sub_knots =
            KnotVector::new(vec![-1., -sub, 0., 1., 2.], 1, true).expect("subnormal closed");
        assert_eq!(sub_knots.wrap(1e308), Some(EXPECTED_SUBNORMAL));
    }
}
