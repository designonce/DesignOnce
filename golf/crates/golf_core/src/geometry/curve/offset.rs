/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Coords;
use golf_spaces::Pose;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::Approximation;
use super::Curve;
use super::NurbsCurve;
use super::Sinusoid;
use crate::geometry::GeometryError;
use crate::geometry::Umm;
use crate::geometry::meet::Track;
use crate::geometry::meet::placed;

/// A base curve moved a signed distance along the unit vector `t × n` at each of its points, `t`
/// its tangent and `n` a unit normal, at the base curve's parameters.
///
/// In a plane with normal `n`, a positive distance moves the curve to its right, seen from the side
/// `n` points to. In two dimensions `n` is `+z` or `-z`.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetCurve<V: Coords = Vector3> {
    base: Base<V>,
    /// Of unit length; `±z` for a curve in fewer than three dimensions.
    normal: Vector3,
    distance: f64,
    /// Increasing and finite.
    range: (f64, f64),
    /// Whether `u` runs the other way through `range` from the base's parameter.
    reversed: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Base<V: Coords> {
    Curve {
        curve: Curve<V>,
        isometry: Rigid<V::Isometry>,
    },
    Offset(Box<OffsetCurve<V>>),
}

/// Vectors of a curve at one parameter, with the sizes their rounding is relative to.
struct Vectors<V> {
    /// The point and the derivatives after it.
    vectors: Vec<V>,
    /// The largest coordinate magnitude the curve is evaluated from, in its own frame.
    size: f64,
    /// The length of parameter its derivatives are taken over.
    span: f64,
}

impl<V: Coords> Vectors<V> {
    /// The rounding of the derivative of `order`.
    fn rounding(&self, order: usize) -> f64 {
        rounding::of(self.vectors[order].length() + self.size / self.span.powi(order as i32))
    }
}

impl<V: Coords> OffsetCurve<V> {
    /// `curve`, placed by `isometry`, moved by `distance` along `t × normal`, over the curve's
    /// span. A `normal` of no length is [`ZeroAxis`](GeometryError::ZeroAxis), as is one with no
    /// `z` in fewer than three dimensions, a distance that is not finite is
    /// [`Coefficient`](GeometryError::Coefficient), and an `isometry` that is not a rigid motion is
    /// [`Placement`](GeometryError::Placement).
    pub fn new(
        curve: Curve<V>,
        isometry: V::Isometry,
        normal: Vector3,
        distance: f64,
    ) -> Result<Self, GeometryError> {
        let range = (0., curve.span());
        let isometry = Rigid::new(isometry)?;
        Self::over(Base::Curve { curve, isometry }, range, normal, distance)
    }

    /// `inner` moved again by `distance` along `t × normal`, `t` its own tangent, over its range
    /// and at its parameters. Errors as [`Self::new`].
    pub fn of_offset(inner: Self, normal: Vector3, distance: f64) -> Result<Self, GeometryError> {
        let range = inner.range;
        Self::over(Base::Offset(Box::new(inner)), range, normal, distance)
    }

    fn over(
        base: Base<V>,
        range: (f64, f64),
        normal: Vector3,
        distance: f64,
    ) -> Result<Self, GeometryError> {
        if !distance.is_finite() {
            return Err(GeometryError::Coefficient);
        }
        let normal = match V::DIM >= 3 {
            true => normal.try_normalize(),
            false => (normal.z.is_finite() && normal.z != 0.)
                .then(|| Vector3::new(0., 0., normal.z.signum())),
        }
        .ok_or(GeometryError::ZeroAxis)?;
        Ok(Self {
            base,
            normal,
            distance,
            range,
            reversed: false,
        })
    }

    /// The signed distance the base curve is moved, in millimetres: positive to its right.
    pub fn distance(&self) -> f64 {
        self.distance
    }

    /// The unit normal `n`; `±z` for a curve in fewer than three dimensions.
    pub fn normal(&self) -> Vector3 {
        self.normal
    }

    /// The parameters the curve is used over: those its reversal mirrors about and its
    /// approximation fits. Points outside it are evaluated as inside.
    pub fn range(&self) -> (f64, f64) {
        self.range
    }

    /// The same curve over `(from, to)`, with its parameters unchanged. A range that is not finite
    /// and increasing is [`ParameterRange`](GeometryError::ParameterRange).
    pub fn trimmed(&self, from: f64, to: f64) -> Result<Self, GeometryError> {
        if !(from.is_finite() && to.is_finite() && from < to) {
            return Err(GeometryError::ParameterRange {
                from,
                to,
                span: to - from,
            });
        }
        Ok(Self {
            range: (from, to),
            ..self.clone()
        })
    }

    /// The same points run the other way through the range: the point at `u` is the one at
    /// `from + to - u`. The side the curve is moved to does not change.
    pub fn reversed(&self) -> Self {
        Self {
            reversed: !self.reversed,
            ..self.clone()
        }
    }

    /// The curve moved by `by`. A `by` that is not a rigid motion, or that moves the curve past
    /// what `f64` holds, is [`Placement`](GeometryError::Placement).
    pub fn transformed(&self, by: V::Isometry) -> Result<Self, GeometryError> {
        let base = match &self.base {
            Base::Curve { curve, isometry } => Base::Curve {
                curve: curve.clone(),
                isometry: Rigid::new(by)?.compose(*isometry)?,
            },
            Base::Offset(inner) => Base::Offset(Box::new(inner.transformed(by)?)),
        };
        let normal = match V::DIM >= 3 {
            true => lift(by.transform_vector(lower(self.normal))),
            false => self.normal,
        };
        Ok(Self {
            base,
            normal,
            ..self.clone()
        })
    }

    /// The base curve's parameter at `u`.
    fn base_u(&self, u: f64) -> f64 {
        match self.reversed {
            true => self.range.0 + self.range.1 - u,
            false => u,
        }
    }

    /// The point at `u`. Where the base's tangent has no length, the direction is from its second
    /// derivative, the limit from inside the range. `None` where that has none either, or where
    /// it is along the normal.
    pub fn point(&self, u: Umm) -> Option<V> {
        let t = self.base_u(u.0);
        let base = self.base.vectors(t, 2)?;
        let binormal = across(base.vectors[1], self.normal);
        let still = rounding::sign(
            base.vectors[1].length(),
            rounding::of(base.size / base.span),
        ) == rounding::Sign::Zero;
        let direction = match binormal.try_normalize_over(base.rounding(1)) {
            Some(direction) => direction,
            None if !still => return None,
            None => {
                let base = self.base.vectors(t, 3)?;
                let bent =
                    across(base.vectors[2], self.normal).try_normalize_over(base.rounding(2))?;
                match t < self.range.1 {
                    true => bent,
                    false => -bent,
                }
            }
        };
        Some(base.vectors[0] + direction * self.distance)
    }

    /// The point at `u` and the next `COUNT - 1` derivatives by `u`, exact for the base's. `None`
    /// where the base's tangent has no length or is along the normal, where the base gives no
    /// derivatives of that order ([`Curve::derivatives`]), and for `COUNT` above
    /// `crate::nurbs::MAX_DEGREE + 1` less the number of offsets.
    pub fn derivatives<const COUNT: usize>(&self, u: Umm) -> Option<[V; COUNT]> {
        let vectors = self.vectors(u.0, COUNT)?.vectors;
        vectors.try_into().ok()
    }

    fn vectors(&self, u: f64, count: usize) -> Option<Vectors<V>> {
        let base = self.base.vectors(self.base_u(u), count + 1)?;
        let binormal = base.vectors[1..]
            .iter()
            .map(|&v| across(v, self.normal))
            .collect::<Vec<_>>();
        let units = unit_derivatives(&binormal, base.rounding(1))?;
        let vectors = base
            .vectors
            .iter()
            .zip(units)
            .enumerate()
            .map(|(order, (&b, unit))| {
                let v = b + unit * self.distance;
                match self.reversed && order % 2 == 1 {
                    true => -v,
                    false => v,
                }
            })
            .collect();
        Some(Vectors {
            vectors,
            size: base.size + self.distance.abs(),
            span: base.span,
        })
    }

    /// The curve as a line or sinusoid, at the same `u`, placed by an isometry: where the base is
    /// a line, or a circle or helix about an axis along the normal, and the curve is not reversed.
    /// A circle moved onto its centre has none.
    pub fn exact(&self) -> Option<(Curve<V>, V::Isometry)> {
        let (wave, placement) = self.sinusoid_placed()?;
        let isometry = *placement.raw();
        match &self.base {
            Base::Curve {
                curve: Curve::Line(line),
                ..
            } => Some((Curve::Line(*line), isometry)),
            _ => Some((Curve::Sinusoid(wave), isometry)),
        }
    }

    fn sinusoid_placed(&self) -> Option<(Sinusoid<V>, Rigid<V::Isometry>)> {
        let Base::Curve { curve, isometry } = &self.base else {
            return None;
        };
        if self.reversed {
            return None;
        }
        let wave = curve.sinusoid()?;
        let normal = match V::DIM >= 3 {
            true => lift(isometry.raw().inverse_transform_vector(lower(self.normal))),
            false => self.normal,
        };
        let (d, a, b) = (wave.d(), wave.a(), wave.b());
        if wave.omega() == 0. {
            let shift = across(d, normal).try_normalize_over(rounding::of(d.length()))?;
            let shift = Rigid::new(V::Isometry::from_translation(shift * self.distance)).ok()?;
            let moved = isometry.compose(shift).ok()?;
            return Some((wave, moved));
        }
        let radius = a.length();
        let error = rounding::of(radius.max(b.length()));
        let zero = |value: f64, error: f64| rounding::sign(value, error) == rounding::Sign::Zero;
        let round = zero(radius - b.length(), error)
            && zero(a.dot(b), error * radius)
            && zero(lift(a).dot(normal), error)
            && zero(lift(b).dot(normal), error)
            && zero(lift(d).cross(normal).length(), rounding::of(d.length()));
        if !round {
            return None;
        }
        // The unit binormal is `a cos + b sin` over the radius, or its opposite.
        let side = match lift(b).cross(normal).dot(lift(a)) > 0. {
            true => 1.,
            false => -1.,
        };
        let scale = 1. + side * self.distance / radius;
        let moved = Sinusoid::new(d, a * scale, b * scale, wave.omega(), wave.span()).ok()?;
        Some((moved, *isometry))
    }

    /// A clamped cubic within `tolerance` of the curve over its range, as
    /// [`NurbsCurve::approximate`] fits it. A point with no direction ([`Self::point`]) is
    /// [`NotFinite`](GeometryError::NotFinite).
    pub fn approximate(&self, tolerance: f64) -> Result<Approximation<V>, GeometryError> {
        NurbsCurve::approximate(
            |u| self.point(u).unwrap_or(V::splat(f64::NAN)),
            (Umm(self.range.0), Umm(self.range.1)),
            tolerance,
        )
    }

    /// The curve placed by an isometry, and the `u` its own starts at: [`Self::exact`] where there
    /// is one, starting at zero, and otherwise [`Self::approximate`], starting at the range's
    /// start.
    pub fn as_curve(&self, tolerance: f64) -> Result<(Curve<V>, V::Isometry, Umm), GeometryError> {
        if let Some((curve, isometry)) = self.exact() {
            return Ok((curve, isometry, Umm(0.)));
        }
        let fit = self.approximate(tolerance)?;
        Ok((Curve::Nurbs(fit.curve), fit.isometry, fit.start))
    }

    /// A proven upper bound on the distance from `from` over `range`.
    /// Returns `None` when no proven bound is available.
    pub fn farthest_bound(&self, range: (f64, f64), from: V) -> Option<f64> {
        let (lo, hi) = range;
        let Base::Curve { curve, isometry } = &self.base else {
            return None;
        };
        if !(lo.is_finite() && hi.is_finite() && lo < hi) {
            return None;
        }
        let (a, b) = match self.reversed {
            true => (self.base_u(hi), self.base_u(lo)),
            false => (lo, hi),
        };
        if !curve.hierarchy().proven() {
            return None;
        }
        let leaves = match curve {
            Curve::Nurbs(c) => c
                .spline()
                .segment(a, b)
                .ok()?
                .chord_leaves(&curve.leaf_limits()),
            _ => curve.chord_leaves((a, b), &curve.leaf_limits()),
        };
        let covered = leaves.first().is_some_and(|l| l.domain.0 <= a)
            && leaves.last().is_some_and(|l| l.domain.1 >= b);
        if !covered {
            return None;
        }
        let pose = isometry.raw();
        leaves
            .iter()
            .map(|leaf| {
                let heading = pose.transform_vector(leaf.bounds.heading);
                // The unit vector `t × n` turns with `t` in two dimensions, so it is within the
                // chord of the spread's angle of the heading's; in three it may be anywhere.
                let (moved, turned) = match across(heading, self.normal).try_normalize() {
                    Some(unit) if V::DIM < 3 => {
                        let spread = leaf.bounds.spread.min(core::f64::consts::PI);
                        (unit * self.distance, 2. * real::sin(spread / 2.))
                    }
                    _ => (V::splat(0.), 1.),
                };
                let target = from - moved;
                let ends = leaf.ends.map(|p| pose.transform_point(p).distance(target));
                let gap = ends[0].max(ends[1]) + leaf.bounds.sag + self.distance.abs() * turned;
                let size = rounding::size_of(leaf.ends.map(|p| pose.transform_point(p)))
                    .max(rounding::size_of([from]))
                    + self.distance.abs();
                rounding::with_gap(gap, size)
            })
            .try_fold(0_f64, |most, reach| {
                reach.is_finite().then_some(most.max(reach))
            })
    }

    /// The base's point at `u`, where the curve has none.
    fn base_point(&self, u: f64) -> V {
        self.base
            .vectors(self.base_u(u), 1)
            .map_or(V::splat(f64::NAN), |b| b.vectors[0])
    }
}

impl<V: Coords> Base<V> {
    fn vectors(&self, u: f64, count: usize) -> Option<Vectors<V>> {
        match self {
            Base::Curve { curve, isometry } => {
                let local = match count {
                    0..=2 => [curve.point(Umm(u)), curve.tangent(Umm(u))][..count].to_vec(),
                    3..=4 => curve.derivatives::<4>(Umm(u))?[..count].to_vec(),
                    _ => curve
                        .derivatives::<{ crate::nurbs::MAX_DEGREE + 1 }>(Umm(u))?
                        .get(..count)?
                        .to_vec(),
                };
                let size = local[0].length();
                let vectors = local
                    .iter()
                    .enumerate()
                    .map(|(order, &v)| match order {
                        0 => isometry.raw().transform_point(v),
                        _ => isometry.raw().transform_vector(v),
                    })
                    .collect();
                Some(Vectors {
                    vectors,
                    size,
                    span: curve.span(),
                })
            }
            Base::Offset(inner) => inner.vectors(u, count),
        }
    }
}

/// The derivatives of `b / |b|` from those of `b`, `None` where `|b|` is within `error` of
/// zero.
fn unit_derivatives<V: Coords>(b: &[V], error: f64) -> Option<Vec<V>> {
    let s0 = b[0].length();
    if rounding::sign(s0, error) != rounding::Sign::Positive {
        return None;
    }
    // With `s = |b|` and `b = s u`, Leibniz's rule gives `b⁽ⁿ⁾ = Σ C(n, k) s⁽ᵏ⁾ u⁽ⁿ⁻ᵏ⁾` and, from
    // `s² = b · b`, `Σ C(n, k) s⁽ᵏ⁾ s⁽ⁿ⁻ᵏ⁾ = Σ C(n, k) b⁽ᵏ⁾ · b⁽ⁿ⁻ᵏ⁾`; each is solved for its `n`th
    // term.
    let mut units = vec![b[0] / s0];
    let mut lengths = vec![s0];
    for n in 1..b.len() {
        let choose = binomials(n);
        let squares = (0..=n).map(|k| choose[k] * b[k].dot(b[n - k])).sum::<f64>();
        let lengths_inner = (1..n)
            .map(|k| choose[k] * lengths[k] * lengths[n - k])
            .sum::<f64>();
        lengths.push((squares - lengths_inner) / (2. * s0));
        let rest = (1..=n).fold(b[n], |v, k| v - units[n - k] * (choose[k] * lengths[k]));
        units.push(rest / s0);
    }
    Some(units)
}

/// `C(n, k)` for `k` from 0 to `n`.
fn binomials(n: usize) -> Vec<f64> {
    (0..=n)
        .scan(1., |c, k| {
            let value = *c;
            *c = *c * (n - k) as f64 / (k + 1) as f64;
            Some(value)
        })
        .collect()
}

/// `v`, its coordinates padded with zeros to three, crossed with `normal`, and cut back.
fn across<V: Coords>(v: V, normal: Vector3) -> V {
    lower(lift(v).cross(normal))
}

fn lift<V: Coords>(v: V) -> Vector3 {
    Vector3::from_array(std::array::from_fn(|i| match i < V::DIM {
        true => v[i],
        false => 0.,
    }))
}

fn lower<V: Coords>(v: Vector3) -> V {
    V::from_fn(|i| v[i])
}

impl<V: Coords> Track<V> for OffsetCurve<V> {
    fn at(&self, u: f64) -> V {
        self.point(Umm(u)).unwrap_or_else(|| self.base_point(u))
    }

    fn along(&self, u: f64) -> V {
        self.vectors(u, 2)
            .map_or(V::splat(f64::NAN), |v| v.vectors[1])
    }

    fn sinusoid(&self) -> Option<(Sinusoid<V>, Rigid<V::Isometry>)> {
        self.sinusoid_placed()
    }

    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        let (a, b) = match self.reversed {
            true => (self.base_u(hi), self.base_u(lo)),
            false => (lo, hi),
        };
        let on_base = match &self.base {
            Base::Curve { curve, isometry } => placed(curve, *isometry).breaks(a, b),
            Base::Offset(inner) => inner.breaks(a, b),
        };
        let mut breaks = on_base
            .into_iter()
            .map(|t| self.base_u(t))
            .collect::<Vec<_>>();
        breaks.sort_by(f64::total_cmp);
        breaks
    }
}
