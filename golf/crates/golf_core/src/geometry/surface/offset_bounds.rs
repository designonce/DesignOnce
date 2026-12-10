/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Proven bounds on the derivatives of extrusions, revolutions, lofts and sweeps over a box of
//! their parameters, from bounds on their curves' derivatives, for proving their offsets regular.

use golf_spaces::Coords;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::Extrusion;
use super::Loft;
use super::LoftSection;
use super::Revolution;
use super::Surface;
use super::Sweep;
use super::offset::ROUNDING;
use super::offset::basis_derivative_sums;
use crate::geometry::Curve;
use crate::geometry::GeometryError;
use crate::geometry::UVmm;
use crate::geometry::Umm;

/// Bounds on a surface's derivatives over a box, and on the rounding in them evaluated inside it.
pub(super) struct BoxBounds {
    /// `[i][j]` bounds `|∂ⁱ/∂uⁱ ∂ʲ/∂vʲ S|` for `1 <= i + j <= 3`.
    pub derivatives: [[f64; 4]; 4],
    /// The rounding in `S_u` and `S_v`.
    pub first_error: [f64; 2],
    /// The rounding in `S_uu`, `S_uv` and `S_vv`.
    pub second_error: [f64; 3],
}

/// A surface whose derivatives are bounded over boxes from its curves' bounds.
pub(super) enum Bounded<'a> {
    Extrusion(&'a Extrusion),
    Revolution(&'a Revolution),
    Loft(&'a Loft),
    Sweep(&'a Sweep),
}

impl<'a> Bounded<'a> {
    /// [`UnsupportedOffset`](GeometryError::UnsupportedOffset) for other kinds of surface.
    pub fn new(base: &'a Surface) -> Result<Self, GeometryError> {
        Ok(match base {
            Surface::Extrusion(e) => Self::Extrusion(e),
            Surface::Revolution(r) => Self::Revolution(r),
            Surface::Loft(l) => Self::Loft(l),
            Surface::Sweep(s) => Self::Sweep(s),
            _ => return Err(GeometryError::UnsupportedOffset),
        })
    }

    /// The lowest and highest parameters the bounds hold over, infinite where they hold for any.
    pub fn domain(&self) -> [Vector2; 2] {
        let everywhere = [
            Vector2::splat(f64::NEG_INFINITY),
            Vector2::splat(f64::INFINITY),
        ];
        let [mut lo, mut hi] = everywhere;
        match self {
            Self::Extrusion(e) => {
                if let Some(span) = open_nurbs_span(e.section()) {
                    (lo.x, hi.x) = (0., span);
                }
            }
            Self::Revolution(r) => {
                if let Some(span) = open_nurbs_span(r.profile()) {
                    (lo.y, hi.y) = (0., span);
                }
            }
            Self::Loft(l) => {
                let [a, b] = l.rectangle();
                (lo.y, hi.y) = (a.v(), b.v());
                if l.periods()[0].is_none() {
                    (lo.x, hi.x) = (a.u(), b.u());
                }
            }
            Self::Sweep(s) => {
                let [a, b] = s.rectangle();
                (lo.y, hi.y) = (a.v(), b.v());
                if s.periods()[0].is_none() {
                    (lo.x, hi.x) = (a.u(), b.u());
                }
            }
        }
        [lo, hi]
    }

    /// Where, strictly inside `range`, the surface's second derivatives may jump, along `u` and
    /// along `v`, in order. [`OffsetContinuity`](GeometryError::OffsetContinuity) where its first
    /// derivatives may jump there, and [`UnsupportedOffset`](GeometryError::UnsupportedOffset) for
    /// a curve whose breaks are not known.
    pub fn breaks(&self, [lo, hi]: [UVmm; 2]) -> Result<[Vec<f64>; 2], GeometryError> {
        let (us, vs) = (lo.u()..hi.u(), lo.v()..hi.v());
        let mut breaks = match self {
            Self::Extrusion(e) => [curve_breaks(e.section(), (lo.u(), hi.u()))?, Vec::new()],
            Self::Revolution(r) => [Vec::new(), curve_breaks(r.profile(), (lo.v(), hi.v()))?],
            Self::Loft(l) => {
                // Where the loft's `u` comes round, a section that does not go round with it is
                // a break, and one whose ends meet at an angle a corner.
                let turn = l.periods()[0].filter(|_| !l.sections().iter().all(goes_round));
                let mut along = Vec::new();
                let mut windows = vec![(lo.u(), hi.u())];
                if let Some(period) = turn {
                    let first = (lo.u() / period).floor();
                    let seams = (1..)
                        .map(|k| (first + k as f64) * period)
                        .take_while(|seam| *seam < hi.u())
                        .collect::<Vec<_>>();
                    let whole = rounding::is_whole_period(lo.u(), hi.u(), period);
                    if (whole || !seams.is_empty()) && !l.sections().iter().all(closes_smoothly) {
                        return Err(GeometryError::OffsetContinuity);
                    }
                    windows = std::iter::once(lo.u())
                        .chain(seams.iter().copied())
                        .zip(seams.iter().copied().chain([hi.u()]))
                        .collect();
                    along.extend(seams);
                }
                for section in l.sections() {
                    let (a, b) = section.range;
                    for &(from, to) in &windows {
                        let (t0, t1, shift) = section_range(l, section, from, to);
                        let breaks = curve_breaks(&section.curve, (t0, t1))?;
                        along.extend(
                            breaks
                                .into_iter()
                                .map(|t| (t - a) / (b - a) * l.length() + shift),
                        );
                    }
                }
                let across = l
                    .weight_breaks()
                    .iter()
                    .copied()
                    .filter(|v| vs.contains(v) && *v != lo.v())
                    .collect::<Vec<_>>();
                if let Some(spline) = l.v_spline() {
                    let knots = &spline.knots;
                    let tangent_jumps = across.iter().any(|v| {
                        let repeated = knots.knots().iter().filter(|k| *k == v).count();
                        knots.degree().saturating_sub(repeated) < 1
                    });
                    if tangent_jumps {
                        return Err(GeometryError::OffsetContinuity);
                    }
                }
                [along, across]
            }
            Self::Sweep(s) => s.derivative_breaks(),
        };
        for (axis, range) in [us, vs].into_iter().enumerate() {
            breaks[axis].retain(|b| range.contains(b) && *b != range.start);
            breaks[axis].sort_by(f64::total_cmp);
            breaks[axis].dedup();
        }
        Ok(breaks)
    }

    /// Bounds over the box from `lo` to `hi`, inside [`Self::domain`]; `None` where a curve has
    /// none or they are not finite.
    pub fn bounds(&self, [lo, hi]: [UVmm; 2]) -> Option<BoxBounds> {
        let bounds = match self {
            Self::Extrusion(e) => extrusion(e, lo, hi)?,
            Self::Revolution(r) => revolution(r, lo, hi)?,
            Self::Loft(l) => loft(l, lo, hi)?,
            Self::Sweep(s) => sweep(s, lo, hi)?,
        };
        let finite = bounds
            .derivatives
            .iter()
            .flatten()
            .chain(&bounds.first_error)
            .chain(&bounds.second_error)
            .all(|b| b.is_finite());
        finite.then_some(bounds)
    }
}

/// Whether a loft's section is a periodic curve over a whole period of it, so that it goes round
/// as the loft does.
fn goes_round(section: &LoftSection) -> bool {
    let (a, b) = section.range;
    section
        .curve
        .period()
        .is_some_and(|p| rounding::is_whole_period(a.min(b), a.max(b), p))
}

/// Whether a loft's section goes round, or its ends meet, to rounding, with one first derivative,
/// so that a closed loft's tangent along `u` does not jump where its `u` comes round.
fn closes_smoothly(section: &LoftSection) -> bool {
    if goes_round(section) {
        return true;
    }
    let (a, b) = section.range;
    let (Some([pa, da]), Some([pb, db])) = (
        section.curve.derivatives::<2>(Umm(a)),
        section.curve.derivatives::<2>(Umm(b)),
    ) else {
        return false;
    };
    let near =
        |x: Vector3, y: Vector3| (x - y).length() <= rounding::of(x.length().max(y.length()));
    near(pa, pb) && near(da, db)
}

/// The range of `section`'s parameter, in order, over the loft's `u` from `lo` to `hi`, and the
/// whole turns taken off `u` for it. A closed loft's box inside one turn is taken round into
/// the range of a section that does not go round with the loft.
fn section_range(l: &Loft, section: &LoftSection, lo: f64, hi: f64) -> (f64, f64, f64) {
    let (a, b) = section.range;
    let rate = (b - a) / l.length();
    let turn = l.periods()[0].filter(|_| !goes_round(section));
    let shift = turn.map_or(0., |period| {
        ((lo + (hi - lo) / 2.) / period).floor() * period
    });
    let (t0, t1) = (a + rate * (lo - shift), a + rate * (hi - shift));
    let (t0, t1) = (t0.min(t1), t0.max(t1));
    match turn {
        // The box's ends are inside the turn to rounding.
        Some(_) => (t0.max(a.min(b)), t1.min(a.max(b)), shift),
        None => (t0, t1, shift),
    }
}

/// The span of a NURBS curve that is not periodic, outside which it has no bounds.
fn open_nurbs_span<V: Coords>(curve: &Curve<V>) -> Option<f64> {
    match curve {
        Curve::Nurbs(n) if n.period().is_none() => Some(n.span()),
        _ => None,
    }
}

/// Where `curve`'s second derivatives may jump strictly between `lo` and `hi`, repeated each period
/// for a periodic curve, whose seam is one; [`OffsetContinuity`](GeometryError::OffsetContinuity)
/// where its tangent may jump there, or at an end of a range of a whole period.
fn curve_breaks<V: Coords>(
    curve: &Curve<V>,
    (lo, hi): (f64, f64),
) -> Result<Vec<f64>, GeometryError> {
    let mut breaks = curve.derivative_breaks();
    let period = curve.period().filter(|p| p.is_finite() && *p > 0.);
    if let (Curve::Nurbs(n), Some(_)) = (curve, period) {
        let knots = n.spline().knots();
        let (min, max) = knots.domain();
        let repeats = |at: f64| knots.knots().iter().filter(|&&k| k == at).count();
        let continuity = knots.degree() as isize - repeats(min).max(repeats(max)) as isize;
        breaks.push((Umm(min), continuity));
    }
    // Over a whole period the offset goes round, so its ends meet at a break there.
    let whole = period.is_some_and(|p| rounding::is_whole_period(lo, hi, p));
    let size = rounding::range_size(lo, hi);
    let at_end =
        |t: f64| rounding::params_equal(t, lo, size) || rounding::params_equal(t, hi, size);
    let mut found = Vec::new();
    for (Umm(at), continuity) in breaks {
        let (first, last) = match period {
            Some(p) => (((lo - at) / p).floor(), ((hi - at) / p).ceil()),
            None => (0., 0.),
        };
        let mut k = first;
        while k <= last {
            let t = at + k * period.unwrap_or(0.);
            let inside = lo < t && t < hi;
            if (inside || whole && at_end(t)) && continuity < 1 {
                return Err(GeometryError::OffsetContinuity);
            }
            if inside {
                found.push(t);
            }
            k += 1.;
        }
    }
    Ok(found)
}

/// Bounds on a curve's derivatives over a range of its parameter, and on the rounding in them.
pub(in crate::geometry) struct CurveBounds {
    /// Bounds on `|C|`, `|C'|`, `|C''|` and `|C'''|`.
    pub derivatives: [f64; 4],
    /// The rounding in `C`, `C'` and `C''` evaluated in the range.
    pub errors: [f64; 3],
}

/// Bounds over `lo` to `hi`, which is inside the span of a NURBS that is not periodic; `None` for
/// curves with no derivatives, and outside that span.
pub(in crate::geometry) fn curve_bounds<V: Coords>(
    curve: &Curve<V>,
    (lo, hi): (f64, f64),
) -> Option<CurveBounds> {
    let reach = lo.abs().max(hi.abs());
    let half = (hi - lo) / 2.;
    let point = |speed: f64| curve.point(Umm(lo + half)).length() + speed * half;
    match curve {
        Curve::Nurbs(n) => {
            let nurbs = n.spline();
            let inside = 0. <= lo && hi <= n.span();
            if !inside && n.period().is_none() {
                return None;
            }
            let segments = nurbs
                .bezier_segments()
                .into_iter()
                .filter(|s| !inside || (s.domain.1 >= lo && s.domain.0 <= hi))
                .collect::<Vec<_>>();
            let mut derivatives = [0f64; 4];
            let mut sums = [0f64; 2];
            for segment in &segments {
                let bounds = segment.derivative_bounds::<4>()?;
                derivatives = std::array::from_fn(|i| derivatives[i].max(bounds[i]));
                let middle = (segment.domain.0 + segment.domain.1) / 2.;
                let [first, second] = basis_derivative_sums(nurbs.knots(), middle);
                sums = [sums[0].max(first), sums[1].max(second)];
            }
            if segments.is_empty() {
                return None;
            }
            let (least, most) = nurbs
                .homogeneous()
                .iter()
                .fold((f64::INFINITY, 0_f64), |(lo, hi), h| {
                    (lo.min(h.weight), hi.max(h.weight))
                });
            let size = nurbs
                .homogeneous()
                .iter()
                .map(|h| h.point().length())
                .fold(0_f64, f64::max);
            let weight_ratio = most / least;
            let rational = match least == most {
                true => 1.,
                false => 2. * weight_ratio,
            };
            let point_error = ROUNDING * (nurbs.degree() + 1) as f64 * size * weight_ratio;
            Some(CurveBounds {
                derivatives,
                errors: [
                    point_error,
                    point_error * sums[0] * rational,
                    point_error * sums[1] * rational * rational,
                ],
            })
        }
        Curve::Spiral(s) => {
            let range = (lo, hi);
            let speed = s.speed_most(range);
            let derivatives = [
                point(speed),
                speed,
                s.second_most(range),
                s.third_most(range),
            ];
            let phase = 1. + s.omega() * reach;
            Some(CurveBounds {
                derivatives,
                errors: std::array::from_fn(|k| ROUNDING * derivatives[k] * phase),
            })
        }
        _ => {
            let wave = curve.sinusoid()?;
            let (omega, drift) = (wave.omega(), wave.d().length());
            // The most `|a cos θ + b sin θ|` is: the larger singular value of `[a b]`.
            let (aa, bb, ab) = (
                wave.a().dot(wave.a()),
                wave.b().dot(wave.b()),
                wave.a().dot(wave.b()),
            );
            let amplitude = ((aa + bb) / 2. + real::hypot((aa - bb) / 2., ab)).sqrt();
            let amplitude = amplitude + rounding::of(amplitude);
            let speed = drift + omega * amplitude;
            let phase = 1. + omega * reach;
            Some(CurveBounds {
                derivatives: [
                    point(speed),
                    speed,
                    omega.powi(2) * amplitude,
                    omega.powi(3) * amplitude,
                ],
                errors: [
                    ROUNDING * (drift * reach + amplitude * phase),
                    ROUNDING * (drift + omega * amplitude * phase),
                    ROUNDING * omega.powi(2) * amplitude * phase,
                ],
            })
        }
    }
}

/// `S = (P C(u), v)` with `P` the section's placement: only `S_v = z` and the derivatives by `u`
/// are not zero.
fn extrusion(e: &Extrusion, lo: UVmm, hi: UVmm) -> Option<BoxBounds> {
    let c = curve_bounds(e.section(), (lo.u(), hi.u()))?;
    let mut derivatives = [[0.; 4]; 4];
    for (i, row) in derivatives.iter_mut().enumerate().skip(1) {
        row[0] = c.derivatives[i];
    }
    derivatives[0][1] = 1.;
    Some(BoxBounds {
        derivatives,
        first_error: [c.errors[1] + ROUNDING * c.derivatives[1], 0.],
        second_error: [c.errors[2] + ROUNDING * c.derivatives[2], 0., 0.],
    })
}

/// `S = (x cos θ, x sin θ, y)` with `(x, y)` the placed profile at `v` and `θ = u / s`:
/// `∂ⁱ/∂uⁱ ∂ʲ/∂vʲ S` is at most `|p⁽ʲ⁾| / sⁱ`.
fn revolution(r: &Revolution, lo: UVmm, hi: UVmm) -> Option<BoxBounds> {
    let c = curve_bounds(r.profile(), (lo.v(), hi.v()))?;
    let half = (hi.v() - lo.v()) / 2.;
    let [middle] = r.section_derivatives::<1>(lo.v() + half)?;
    let mut profile = c.derivatives;
    profile[0] = middle.length() + c.derivatives[1] * half;
    // Turning moves the profile's distance from the axis, `x`, and not its height.
    let radial = middle.x.abs() + c.derivatives[1] * half;
    let s = r.u_scale();
    let turn_error = ROUNDING * (1. + lo.u().abs().max(hi.u().abs()) / s);
    let derivatives = std::array::from_fn(|i| {
        std::array::from_fn(|j| match (i + j <= 3, i, j) {
            (false, _, _) => 0.,
            (true, 1.., 0) => radial / s.powi(i as i32),
            (true, _, _) => profile[j] / s.powi(i as i32),
        })
    });
    let error = |i: i32, j: usize| {
        (c.errors[j] + ROUNDING * profile[j] + profile[j] * turn_error) / s.powi(i)
    };
    Some(BoxBounds {
        derivatives,
        first_error: [error(1, 0), error(0, 1)],
        second_error: [error(2, 0), error(1, 1), error(0, 2)],
    })
}

/// `S = Σ wₖ(v) Pₖ Cₖ(aₖ + (bₖ - aₖ) u / L)` over the sections `k`, placed by `Pₖ`, with weights
/// `wₖ`. Each bound is the smaller of the sum of the sections' bounds and the bound on the
/// weighted sum of the sections, [`weighted_sum`].
fn loft(l: &Loft, lo: UVmm, hi: UVmm) -> Option<BoxBounds> {
    let weights = l.weight_bounds(lo.v(), hi.v());
    let terms = l.sections().len() as f64 + 1.;
    let half_u = (hi.u() - lo.u()) / 2.;
    let mut derivatives = [[0.; 4]; 4];
    let mut first_error = [0.; 2];
    let mut second_error = [0.; 3];
    let mut sections = Vec::with_capacity(l.sections().len());
    for (section, w) in l.sections().iter().zip(weights) {
        let (a, b) = section.range;
        let rate = (b - a) / l.length();
        let (t0, t1, shift) = section_range(l, section, lo.u(), hi.u());
        let c = curve_bounds(&section.curve, (t0, t1))?;
        let half = (t1 - t0) / 2.;
        let middle = section.isometry * section.curve.point(Umm(t0 + half));
        let mut curve = c.derivatives;
        curve[0] = middle.length() + c.derivatives[1] * half;
        let scale = |i: usize| rate.abs().powi(i as i32);
        for (i, row) in derivatives.iter_mut().enumerate() {
            for (j, d) in row.iter_mut().enumerate().take(4 - i) {
                *d += w[j] * scale(i) * curve[i];
            }
        }
        let error =
            |i: usize, j: usize| scale(i) * w[j] * (c.errors[i] + ROUNDING * terms * curve[i]);
        first_error = [first_error[0] + error(1, 0), first_error[1] + error(0, 1)];
        second_error = [
            second_error[0] + error(2, 0),
            second_error[1] + error(1, 1),
            second_error[2] + error(0, 2),
        ];
        // The section's point and first two derivatives by the loft's `u` at the box's middle in
        // `u`, and the bound on its third.
        let [p, d1, d2] = section
            .curve
            .derivatives::<3>(Umm(a + rate * (lo.u() + half_u - shift)))?;
        let rotation = section.isometry.rotation();
        sections.push(Section {
            at: [
                section.isometry * p,
                rotation * d1 * rate,
                rotation * d2 * (rate * rate),
            ],
            third: scale(3) * c.derivatives[3],
        });
    }
    let spans = l.weight_spans(lo.v(), hi.v());
    for (i, row) in derivatives.iter_mut().enumerate() {
        for (j, d) in row.iter_mut().enumerate().take(4 - i) {
            if i + j > 0 {
                *d = d.min(weighted_sum(&sections, &spans, i, j, half_u, terms));
            }
        }
    }
    Some(BoxBounds {
        derivatives,
        first_error,
        second_error,
    })
}

/// A loft's section by the loft's `u` over a box: its placed point and first two derivatives at
/// the box's middle, and the most its third derivative is over the box.
struct Section {
    at: [Vector3; 3],
    third: f64,
}

/// The most `|∂ⁱ/∂uⁱ ∂ʲ/∂vʲ S|` is over the box, from the sections' derivatives at its middle in
/// `u` and the weights' spans over it.
fn weighted_sum(
    sections: &[Section],
    spans: &[(f64, Vec<[f64; 4]>)],
    i: usize,
    j: usize,
    half_u: f64,
    terms: f64,
) -> f64 {
    // Over each span of the weights, `∂ʲ/∂vʲ` of each weight is a mean of the Bézier coefficients
    // of its derivative, so `∂ⁱ/∂uⁱ ∂ʲ/∂vʲ S` is a mean of the sums of the sections' `i`th
    // derivatives weighted by them. Each such sum is within its Taylor polynomial at the box's
    // middle in `u`, with the third derivative's bound as remainder. Summing the sections before
    // taking sizes keeps their cancelling: the weights' derivatives sum to zero.
    let factorial = |n: usize| (1..=n).product::<usize>() as f64;
    spans
        .iter()
        .flat_map(|(h, pieces)| {
            // The Bézier coefficients of each weight's `j`th derivative across the span.
            let derived = pieces
                .iter()
                .map(|c| {
                    let mut c = c.to_vec();
                    for order in 0..j {
                        let scale = (3 - order) as f64 / h;
                        c = c.windows(2).map(|w| (w[1] - w[0]) * scale).collect();
                    }
                    c
                })
                .collect::<Vec<_>>();
            (0..=3 - j).map(move |m| {
                let taylor = (i..3).fold(0., |sum, p| {
                    let (total, sizes) = sections.iter().zip(&derived).fold(
                        (Vector3::ZERO, 0.),
                        |(total, sizes), (s, c)| {
                            (total + s.at[p] * c[m], sizes + (s.at[p] * c[m]).length())
                        },
                    );
                    let reach = half_u.powi((p - i) as i32) / factorial(p - i);
                    sum + (total.length() + ROUNDING * terms * sizes) * reach
                });
                let rest = sections
                    .iter()
                    .zip(&derived)
                    .map(|(s, c)| s.third * c[m].abs())
                    .sum::<f64>();
                taylor + rest * half_u.powi((3 - i) as i32) / factorial(3 - i)
            })
        })
        .fold(0., f64::max)
}

/// `S = O(v) + x(u) X(v) + y(u) Y(v)` with `(x, y)` the placed profile and `X`, `Y` the frame's
/// transverse axes, which are at right angles and of unit length.
fn sweep(s: &Sweep, lo: UVmm, hi: UVmm) -> Option<BoxBounds> {
    let profile = s.profile();
    let c = curve_bounds(profile.curve(), (lo.u(), hi.u()))?;
    let half = (hi.u() - lo.u()) / 2.;
    let middle = profile.isometry() * profile.curve().point(Umm(lo.u() + half));
    let mut curve = c.derivatives;
    curve[0] = middle.length() + c.derivatives[1] * half;
    let frame = s.frame().bounds(Umm(lo.v()), Umm(hi.v()))?;
    let across = |j: usize| match j {
        0 => 1.,
        _ => real::hypot(frame.axes[0][j - 1], frame.axes[1][j - 1]),
    };
    let derivatives: [[f64; 4]; 4] = std::array::from_fn(|i| {
        std::array::from_fn(|j| match (i + j <= 3, i, j) {
            (false, _, _) => 0.,
            (true, 0, 1..) => frame.origin[j - 1] + curve[0] * across(j),
            (true, _, _) => curve[i] * across(j),
        })
    });
    let error = |i: usize, j: usize| {
        (c.errors[i] + ROUNDING * curve[i]) * across(j) + ROUNDING * derivatives[i][j]
    };
    Some(BoxBounds {
        derivatives,
        first_error: [error(1, 0), error(0, 1)],
        second_error: [error(2, 0), error(1, 1), error(0, 2)],
    })
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry3;
    use golf_spaces::Point3;
    use golf_spaces::Rigid;

    use super::*;
    use crate::geometry::NurbsCurve;

    /// A clamped cubic loop through `(2, 0)` whose end first derivatives are equal.
    fn loop_section(middle: [(f64, f64); 3], z: f64) -> LoftSection {
        let points = [(2., 0.), (2., 1.)]
            .into_iter()
            .chain(middle)
            .chain([(2., -1.), (2., 0.)])
            .map(|(x, y)| Point3::new(x, y, 0.))
            .collect();
        let knots = crate::nurbs::KnotVector::new(
            vec![0., 0., 0., 0., 1., 2., 3., 4., 4., 4., 4.],
            3,
            false,
        )
        .expect("four clamped cubic spans");
        let nurbs = crate::nurbs::Spline::new(knots, points, None).expect("a cubic");
        let (curve, back) = NurbsCurve::standardised(nurbs).expect("a long curve");
        let span = curve.span();
        LoftSection {
            curve: Curve::Nurbs(curve),
            isometry: Rigid::new(Isometry3::translation(0., 0., z) * back).expect("a placement"),
            range: (0., span),
        }
    }

    #[test]
    fn a_closed_lofts_bounds_hold_on_boxes_past_its_seam() {
        const GRID: usize = 8;
        let sections = vec![
            loop_section([(2., 3.), (-3., 0.), (2., -3.)], 0.),
            loop_section([(0., 2.), (-2., 0.), (0., -2.)], 4.),
        ];
        let length = 4.;
        let loft = Loft::new(sections, vec![0., 4.], length, true, None).expect("a loft");
        // Each box is inside the first or the last span of the sections' knots, a turn away.
        let boxes = [
            (1.1, 1.2),
            (1.175, 1.2),
            (1., 1.05),
            (-0.2, -0.1),
            (-0.05, 0.),
        ];
        for (from, to) in boxes {
            let (lo, hi) = (UVmm::new(from * length, 0.), UVmm::new(to * length, 4.));
            let bounds = Bounded::Loft(&loft)
                .bounds([lo, hi])
                .expect("the sections have bounds");
            for k in 0..=GRID {
                for m in 0..=GRID {
                    let share = |n: usize| n as f64 / GRID as f64;
                    let uv = UVmm::new(
                        lo.u() + (hi.u() - lo.u()) * share(k),
                        lo.v() + (hi.v() - lo.v()) * share(m),
                    );
                    let d = loft
                        .partial_derivatives::<4>(uv)
                        .expect("the sections have derivatives");
                    for (i, row) in d.iter().enumerate() {
                        for (j, d) in row
                            .iter()
                            .enumerate()
                            .take(4 - i)
                            .filter(|(j, _)| i + j > 0)
                        {
                            let bound = bounds.derivatives[i][j];
                            assert!(
                                d.length() <= bound + rounding::of(bound),
                                "box {from}..{to}, {uv:?}, [{i}][{j}]: {} above {bound}",
                                d.length()
                            );
                        }
                    }
                }
            }
        }
    }
}
