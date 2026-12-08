/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::OnceLock;

use golf_spaces::Coords;
use golf_spaces::Vector1;
use golf_spaces::real;
use golf_spaces::rounding;
use itertools::Either;
use itertools::Itertools;
use nalgebra::DMatrix;
use nalgebra::DVector;

use super::Curve;
use super::lsq;
use super::lsq::FitPoint;
use crate::geometry::CurveHierarchy;
use crate::geometry::GeometryError;
use crate::geometry::ProjectError;
use crate::geometry::ProjectionRequest;
use crate::geometry::Umm;
use crate::geometry::curve::KeptHierarchy;
use crate::nurbs::IndexedCurve;
use crate::nurbs::NurbsError;

/// A curve whose `u` runs along `shape` at a rate of its own: the point at `u` is the shape's at
/// `map(u)`. The shape is exact; an error in the map moves a point along the shape, never off it.
#[derive(Clone, Debug, PartialEq)]
pub struct Mapped<V: Coords> {
    shape: Box<Curve<V>>,
    /// From zero to the span, one way.
    map: Map,
    hierarchy: KeptHierarchy<V>,
}

/// How a mapped curve's `u` is taken to its shape's.
#[derive(Clone, Debug)]
pub enum Map {
    /// A NURBS of one coordinate.
    Nurbs(Box<NurbsMap>),
    /// In pieces, each a linear fractional function of the tangent of half an angle that turns at
    /// a steady rate: exact for a circle's angle along a rational quadratic arc.
    Turning(Turning),
    /// In pieces, each an angle whose half has a tangent linear fractional in `u`: exact for the
    /// angle round its centre of a point running along a rational quadratic arc.
    Angle(Angle),
}

impl PartialEq for Map {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Map::Nurbs(a), Map::Nurbs(b)) => a.curve == b.curve,
            (Map::Turning(a), Map::Turning(b)) => a == b,
            (Map::Angle(a), Map::Angle(b)) => a == b,
            _ => false,
        }
    }
}

/// A NURBS map of one coordinate, with its hierarchy for projection made the first time it is
/// projected onto.
#[derive(Clone, Debug)]
pub struct NurbsMap {
    curve: crate::nurbs::NurbsCurve<Vector1>,
    index: OnceLock<IndexedCurve<Vector1>>,
}

impl NurbsMap {
    /// The NURBS of one coordinate that gives the shape's parameter at `u`.
    pub fn curve(&self) -> &crate::nurbs::NurbsCurve<Vector1> {
        &self.curve
    }

    fn index(&self) -> &IndexedCurve<Vector1> {
        self.index
            .get_or_init(|| IndexedCurve::new(self.curve.clone()))
    }
}

/// A map in pieces, each `(a·T + b) / (c·T + 1)`. `T` is `tan((ω·u − offset) / 2)`, or, where `ω`
/// is zero, `u − offset`.
#[derive(Clone, Debug, PartialEq)]
pub struct Turning {
    omega: f64,
    /// From zero to the span, one more than the pieces.
    breaks: Vec<f64>,
    pieces: Vec<Piece>,
}

/// One piece of a [`Turning`] map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// In a [`Turning`] map, the value `ω·u` takes where `T` is zero; in an [`Angle`] map, the
    /// angle in the middle of the piece, in radians.
    pub offset: f64,
    /// The coefficient of `T` (or `τ`) in the numerator.
    pub a: f64,
    /// The constant term of the numerator.
    pub b: f64,
    /// The coefficient of `T` (or `τ`) in the denominator, whose constant term is 1.
    pub c: f64,
}

impl Turning {
    /// The rate `ω` at which the angle turns per unit of `u`, in radians; zero where `T` is
    /// `u − offset`.
    pub fn omega(&self) -> f64 {
        self.omega
    }

    /// The values of `u` where the pieces meet, from zero to the span: one more than the pieces.
    pub fn breaks(&self) -> &[f64] {
        &self.breaks
    }

    /// The pieces, one between each two breaks.
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// The map of `pieces` between `breaks`, which increase from zero; there must be at least one
    /// piece, and one more break than pieces.
    pub fn new(omega: f64, breaks: Vec<f64>, pieces: Vec<Piece>) -> Result<Self, GeometryError> {
        let ordered = breaks.first() == Some(&0.)
            && breaks.iter().array_windows().all(|[a, b]| a < b)
            && !pieces.is_empty()
            && breaks.len() == pieces.len() + 1;
        if !(ordered && omega.is_finite()) {
            return Err(GeometryError::Coefficient);
        }
        Ok(Self {
            omega,
            breaks,
            pieces,
        })
    }

    /// The piece `(a, b, c)` nearest `points`, each a `u` and the map there, in least squares of
    /// `a·T + b − c·T·s = s`, with its offset at `offset`.
    pub fn fit_piece(omega: f64, offset: f64, points: &[(f64, f64)]) -> Option<Piece> {
        let half = |u: f64| half_angle(omega, offset, u);
        let rows = points.len();
        let design = DMatrix::from_fn(rows, 3, |i, j| {
            let (u, s) = points[i];
            let t = half(u);
            [t, 1., -t * s][j]
        });
        let targets = DVector::from_fn(rows, |i, _| points[i].1);
        let svd = design.try_svd(
            true,
            true,
            crate::geometry::SVD_EPSILON,
            crate::geometry::MAX_SVD_STEPS,
        )?;
        let cut = 1e-14 * svd.singular_values.max();
        let solved = svd.solve(&targets, cut).ok()?;
        let [a, b, c] = [solved[0], solved[1], solved[2]];
        [a, b, c]
            .iter()
            .all(|x| x.is_finite())
            .then_some(Piece { offset, a, b, c })
    }

    fn piece(&self, u: f64) -> usize {
        self.breaks
            .partition_point(|&b| b <= u)
            .saturating_sub(1)
            .min(self.pieces.len() - 1)
    }

    fn at(&self, u: f64) -> f64 {
        self.at_in(self.piece(u), u)
    }

    /// Piece `k` at `u`.
    fn at_in(&self, k: usize, u: f64) -> f64 {
        let p = self.pieces[k];
        let t = half_angle(self.omega, p.offset, u);
        (p.a * t + p.b) / (p.c * t + 1.)
    }

    fn rate(&self, u: f64) -> f64 {
        let p = self.pieces[self.piece(u)];
        let t = half_angle(self.omega, p.offset, u);
        let by_t = (p.a - p.b * p.c) / (p.c * t + 1.).powi(2);
        let t_by_u = match self.omega {
            0. => 1.,
            omega => omega / 2. * (1. + t * t),
        };
        by_t * t_by_u
    }

    /// The `u` at which the map is `s`, in the piece whose ends hold it, or the nearest end.
    fn unmap(&self, s: f64) -> f64 {
        let k = match inverse_piece(&self.breaks, s, |k, u| self.at_in(k, u)) {
            Either::Left(k) => k,
            Either::Right(end) => return end,
        };
        let p = self.pieces[k];
        let t = (s - p.b) / (p.a - p.c * s);
        let u = match self.omega {
            0. => t + p.offset,
            omega => (2. * real::atan(t) + p.offset) / omega,
        };
        u.clamp(self.breaks[k], self.breaks[k + 1])
    }
}

/// A map in pieces, each `scale · (offset + 2·atan((a·τ + b) / (c·τ + 1)))`, with `τ` the
/// distance of `u` from the middle of the piece.
#[derive(Clone, Debug, PartialEq)]
pub struct Angle {
    scale: f64,
    /// From zero to the span, one more than the pieces.
    breaks: Vec<f64>,
    pieces: Vec<Piece>,
}

impl Angle {
    /// The factor from an angle, in radians, to the shape's parameter.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// The values of `u` where the pieces meet, from zero to the span: one more than the pieces.
    pub fn breaks(&self) -> &[f64] {
        &self.breaks
    }

    /// The pieces, one between each two breaks.
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// The map of `pieces` between `breaks`, which increase from zero; there must be at least one
    /// piece, and one more break than pieces. Each piece's offset is its angle in the middle.
    pub fn new(scale: f64, breaks: Vec<f64>, pieces: Vec<Piece>) -> Result<Self, GeometryError> {
        let ordered = breaks.first() == Some(&0.)
            && breaks.iter().array_windows().all(|[a, b]| a < b)
            && !pieces.is_empty()
            && breaks.len() == pieces.len() + 1;
        if !(ordered && scale.is_finite() && scale > 0.) {
            return Err(GeometryError::Coefficient);
        }
        Ok(Self {
            scale,
            breaks,
            pieces,
        })
    }

    /// The piece nearest `points`, each a `u` and the map there, between `from` and `to`, in least
    /// squares of `a·τ + b − c·τ·q = q`, where `q` is the tangent of half the angle from the one in
    /// the middle.
    pub fn fit_piece(scale: f64, from: f64, to: f64, points: &[(f64, f64)]) -> Option<Piece> {
        let middle = (from + to) / 2.;
        // The angle in the middle, from the point there or nearest it.
        let offset = points
            .iter()
            .min_by(|a, b| (a.0 - middle).abs().total_cmp(&(b.0 - middle).abs()))?
            .1
            / scale;
        let rows = points
            .iter()
            .map(|&(u, s)| (u - middle, real::tan((s / scale - offset) / 2.)))
            .collect::<Vec<_>>();
        let design = DMatrix::from_fn(rows.len(), 3, |i, j| {
            let (tau, q) = rows[i];
            [tau, 1., -tau * q][j]
        });
        let targets = DVector::from_fn(rows.len(), |i, _| rows[i].1);
        let svd = design.try_svd(
            true,
            true,
            crate::geometry::SVD_EPSILON,
            crate::geometry::MAX_SVD_STEPS,
        )?;
        let cut = 1e-14 * svd.singular_values.max();
        let solved = svd.solve(&targets, cut).ok()?;
        let [a, b, c] = [solved[0], solved[1], solved[2]];
        [a, b, c]
            .iter()
            .all(|x| x.is_finite())
            .then_some(Piece { offset, a, b, c })
    }

    fn piece(&self, u: f64) -> usize {
        self.breaks
            .partition_point(|&b| b <= u)
            .saturating_sub(1)
            .min(self.pieces.len() - 1)
    }

    /// At `u`: the tangent of half the angle from the piece's offset, the piece, and how far `u`
    /// is from the piece's middle.
    fn half(&self, u: f64) -> (f64, Piece, f64) {
        self.half_in(self.piece(u), u)
    }

    /// [`Self::half`] in piece `k`.
    fn half_in(&self, k: usize, u: f64) -> (f64, Piece, f64) {
        let p = self.pieces[k];
        let tau = u - (self.breaks[k] + self.breaks[k + 1]) / 2.;
        ((p.a * tau + p.b) / (p.c * tau + 1.), p, tau)
    }

    fn at(&self, u: f64) -> f64 {
        self.at_in(self.piece(u), u)
    }

    /// Piece `k` at `u`.
    fn at_in(&self, k: usize, u: f64) -> f64 {
        let (q, p, _) = self.half_in(k, u);
        self.scale * (p.offset + 2. * real::atan(q))
    }

    fn rate(&self, u: f64) -> f64 {
        let (q, p, tau) = self.half(u);
        let q_by_u = (p.a - p.b * p.c) / (p.c * tau + 1.).powi(2);
        self.scale * 2. / (1. + q * q) * q_by_u
    }

    /// The `u` at which the map is `s`, in the piece whose ends hold it, or the nearest end.
    fn unmap(&self, s: f64) -> f64 {
        let k = match inverse_piece(&self.breaks, s, |k, u| self.at_in(k, u)) {
            Either::Left(k) => k,
            Either::Right(end) => return end,
        };
        let p = self.pieces[k];
        let q = real::tan((s / self.scale - p.offset) / 2.);
        let tau = (q - p.b) / (p.a - p.c * q);
        let middle = (self.breaks[k] + self.breaks[k + 1]) / 2.;
        (tau + middle).clamp(self.breaks[k], self.breaks[k + 1])
    }
}

/// The first piece containing `s`, or the break whose one-sided value is nearest to `s`.
fn inverse_piece(breaks: &[f64], s: f64, at: impl Fn(usize, f64) -> f64) -> Either<usize, f64> {
    let mut nearest = breaks[0];
    let mut distance = f64::INFINITY;
    for (k, &[lo, hi]) in breaks.array_windows().enumerate() {
        let (from, to) = (at(k, lo), at(k, hi));
        if s == from {
            return Either::Right(lo);
        }
        if s == to {
            return Either::Right(hi);
        }
        if from.min(to) <= s && s <= from.max(to) {
            return Either::Left(k);
        }
        for (u, value) in [(lo, from), (hi, to)] {
            let gap = (s - value).abs();
            if gap < distance {
                distance = gap;
                nearest = u;
            }
        }
    }
    Either::Right(nearest)
}

/// `T` of a [`Turning`] piece at `u`.
fn half_angle(omega: f64, offset: f64, u: f64) -> f64 {
    match omega {
        0. => u - offset,
        omega => real::tan((omega * u - offset) / 2.),
    }
}

fn values_range(values: impl Iterator<Item = Vector1>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), p| {
        (low.min(p.0), high.max(p.0))
    })
}

/// The least and the most a map in monotone pieces between `breaks`, valued by `at_in`, reaches
/// from `lo` to `hi`.
fn pieces_range(breaks: &[f64], lo: f64, hi: f64, at_in: impl Fn(usize, f64) -> f64) -> (f64, f64) {
    let last = breaks.len() - 2;
    (0..=last)
        .filter_map(|k| {
            let from = if k == 0 { lo } else { lo.max(breaks[k]) };
            let to = if k == last { hi } else { hi.min(breaks[k + 1]) };
            // Each piece is monotone, and pieces fitted one by one need not meet at their breaks.
            (from <= to).then(|| [at_in(k, from), at_in(k, to)])
        })
        .flatten()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), s| {
            (low.min(s), high.max(s))
        })
}

impl Map {
    /// The map times `by`, at the same `u`.
    pub(in crate::geometry) fn scaled(&self, by: f64) -> Result<Self, GeometryError> {
        Ok(match self {
            Map::Nurbs(m) => Map::nurbs(m.curve.scaled(by)?)?,
            Map::Turning(m) => Map::Turning(Turning {
                pieces: m
                    .pieces
                    .iter()
                    .map(|p| Piece {
                        a: by * p.a,
                        b: by * p.b,
                        ..*p
                    })
                    .collect(),
                ..m.clone()
            }),
            Map::Angle(m) => Map::Angle(Angle {
                scale: by * m.scale,
                ..m.clone()
            }),
        })
    }

    /// `map`, with its knots moved to start at zero.
    pub fn nurbs(map: crate::nurbs::NurbsCurve<Vector1>) -> Result<Self, GeometryError> {
        let (min, max) = map.domain();
        let map = match min == 0. {
            true => map,
            false => map.reparameterized(0., max - min)?,
        };
        Ok(Map::Nurbs(Box::new(NurbsMap {
            curve: map,
            index: OnceLock::new(),
        })))
    }

    /// The clamped cubic map with a knot at each of `breaks`, through the first and last of
    /// `points` and nearest the others in least squares. `points` are each a `u` and the map there,
    /// in increasing `u` from the first break to the last, with enough in each span to fix the map
    /// there.
    pub fn fit(breaks: &[f64], points: &[(f64, f64)]) -> Result<Self, GeometryError> {
        let spans = breaks.len().saturating_sub(1);
        let (Some(&first), Some(&last)) = (breaks.first(), breaks.last()) else {
            return Err(NurbsError::EmptyDomain.into());
        };
        if spans == 0 {
            return Err(NurbsError::EmptyDomain.into());
        }
        // Also rejects NaN.
        if let Some(&(t, _)) = points.iter().find(|(t, _)| !(first <= *t && *t <= last)) {
            return Err(NurbsError::ParameterOutsideDomain { t }.into());
        }
        let points = points
            .iter()
            .map(|&(t, s)| FitPoint {
                span: breaks
                    .partition_point(|&b| b <= t)
                    .saturating_sub(1)
                    .min(spans - 1),
                t,
                point: Vector1::new(s),
            })
            .collect::<Vec<_>>();
        Self::nurbs(lsq::fit(breaks, &points)?)
    }

    /// The span of `u`: the map runs from zero to it.
    pub fn span(&self) -> f64 {
        match self {
            Map::Nurbs(m) => m.curve.domain().1,
            Map::Turning(m) => m.breaks[m.breaks.len() - 1],
            Map::Angle(m) => m.breaks[m.breaks.len() - 1],
        }
    }

    /// The shape's parameter at `u`.
    pub fn at(&self, u: f64) -> f64 {
        match self {
            Map::Nurbs(m) => m.curve.point(u).0,
            Map::Turning(m) => m.at(u),
            Map::Angle(m) => m.at(u),
        }
    }

    /// The derivative of the shape's parameter by `u`, at `u`.
    pub fn rate(&self, u: f64) -> f64 {
        match self {
            Map::Nurbs(m) => m.curve.derivatives::<2>(u)[1].0,
            Map::Turning(m) => m.rate(u),
            Map::Angle(m) => m.rate(u),
        }
    }

    pub(super) fn second(&self, u: f64) -> f64 {
        match self {
            Map::Nurbs(m) => m.curve.derivatives::<3>(u)[2].0,
            Map::Turning(m) => {
                let p = m.pieces[m.piece(u)];
                let t = half_angle(m.omega, p.offset, u);
                let dt = if m.omega == 0. {
                    1.
                } else {
                    m.omega / 2. * (1. + t * t)
                };
                m.rate(u) * (m.omega * t - 2. * p.c * dt / (1. + p.c * t))
            }
            Map::Angle(m) => {
                let (_, p, t) = m.half(u);
                let (a, b) = (p.a * t + p.b, p.c * t + 1.);
                -2. * m.rate(u) * (a * p.a + b * p.c) / (a * a + b * b)
            }
        }
    }

    /// Where the map's rate may jump, from zero to its span: its knots, or the ends of its
    /// pieces.
    pub fn breaks(&self) -> impl Iterator<Item = f64> + '_ {
        match self {
            Map::Nurbs(m) => Either::Left(m.curve.knots().breakpoints()),
            Map::Turning(Turning { breaks, .. }) | Map::Angle(Angle { breaks, .. }) => {
                Either::Right(breaks.iter().copied())
            }
        }
    }

    /// Interior knot breakpoints in `(lo, hi)` suitable for seeding hierarchy leaves.
    ///
    /// [`Map::Turning`] and [`Map::Angle`] piece boundaries are intentionally excluded: pieces are
    /// fitted independently and need not meet continuously (and may include narrow end stubs), so
    /// forcing right-continuous piece seams as leaf boundaries contaminates leaf endpoints and
    /// finite-difference tangent bounds.
    pub(in crate::geometry) fn hierarchy_breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        match self {
            Map::Nurbs(m) => m
                .curve
                .knots()
                .breakpoints()
                .filter(|&t| lo < t && t < hi)
                .collect(),
            Map::Turning(_) | Map::Angle(_) => Vec::new(),
        }
    }

    /// Proven bound on `|f''(u)|` over `[lo, hi]` when `self` is a NURBS map and `[lo, hi]` stays
    /// inside a single smooth knot span.
    pub(in crate::geometry) fn nurbs_second_most(&self, lo: f64, hi: f64) -> Option<f64> {
        let Map::Nurbs(m) = self else {
            return None;
        };
        let spans = m.index().span_bounds();
        let mid = 0.5 * (lo + hi);
        let idx = spans
            .partition_point(|s| s.domain.1 < mid)
            .min(spans.len().saturating_sub(1));
        let span = spans.get(idx)?;
        let slack = golf_spaces::rounding::of(golf_spaces::rounding::range_size(lo, hi));
        (lo >= span.domain.0 - slack && hi <= span.domain.1 + slack && span.bound.is_finite())
            .then_some(span.bound)
    }

    /// The map with its value negated at every `u`.
    pub fn negated(&self) -> Result<Self, GeometryError> {
        let pieces = |pieces: &[Piece], offset: f64| {
            pieces
                .iter()
                .map(|p| Piece {
                    offset: offset * p.offset,
                    a: -p.a,
                    b: -p.b,
                    c: p.c,
                })
                .collect()
        };
        Ok(match self {
            Map::Nurbs(m) => {
                let net = m
                    .curve
                    .homogeneous()
                    .iter()
                    .map(|h| crate::nurbs::Homogeneous {
                        weighted: -h.weighted,
                        weight: h.weight,
                    })
                    .collect();
                Self::nurbs(crate::nurbs::NurbsCurve::from_homogeneous(
                    m.curve.knots().clone(),
                    net,
                )?)?
            }
            // `T` does not change, so only the value's numerator turns over.
            Map::Turning(m) => Map::Turning(Turning::new(
                m.omega,
                m.breaks.clone(),
                pieces(&m.pieces, 1.),
            )?),
            // The arctangent is odd, so the offset turns over with the numerator.
            Map::Angle(m) => Map::Angle(Angle::new(
                m.scale,
                m.breaks.clone(),
                pieces(&m.pieces, -1.),
            )?),
        })
    }

    /// A bound for all map values in the requested interval, including either side of a pole.
    pub(in crate::geometry) fn enclosing_range(&self, from: f64, to: f64) -> Option<(f64, f64)> {
        if !from.is_finite() || !to.is_finite() {
            return None;
        }
        match self {
            Map::Nurbs(n) => {
                let (a, b) = n.curve.domain();
                if from.min(to) < a || from.max(to) > b {
                    return None;
                }
                let bounds = n.curve.control_box();
                Some((bounds.min.0, bounds.max.0))
            }
            Map::Angle(m) => {
                // atan stays between -pi/2 and pi/2 even when the half-angle changes branch.
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;
                for piece in &m.pieces {
                    if ![piece.offset, piece.a, piece.b, piece.c]
                        .into_iter()
                        .all(f64::is_finite)
                    {
                        return None;
                    }
                    lo = lo.min(m.scale * (piece.offset - core::f64::consts::PI));
                    hi = hi.max(m.scale * (piece.offset + core::f64::consts::PI));
                }
                Some((lo, hi))
            }
            Map::Turning(_) => None,
        }
    }

    /// The least and the most the map reaches.
    pub fn range(&self) -> (f64, f64) {
        match self {
            Map::Nurbs(m) => {
                let aabb = m.curve.control_box();
                (aabb.min.0, aabb.max.0)
            }
            Map::Turning(_) | Map::Angle(_) => self.range_over(0., self.span()),
        }
    }

    /// The least and the most the map reaches for `u` from `from` to `to`, either way, to the
    /// rounding of a NURBS map's control points.
    pub fn range_over(&self, from: f64, to: f64) -> (f64, f64) {
        let (lo, hi) = (from.min(to), from.max(to));
        match self {
            Map::Nurbs(m) => {
                let (min, max) = m.curve.domain();
                if min <= lo
                    && lo < hi
                    && hi <= max
                    && let Ok(part) = m.curve.segment(lo, hi)
                {
                    return values_range(part.control_points());
                }
                let knots = m.curve.knots();
                let first = knots.span(lo).saturating_sub(knots.degree());
                let last = knots.span(hi);
                values_range(m.curve.control_points().take(last + 1).skip(first))
            }
            Map::Turning(m) => pieces_range(&m.breaks, lo, hi, |k, u| m.at_in(k, u)),
            Map::Angle(m) => pieces_range(&m.breaks, lo, hi, |k, u| m.at_in(k, u)),
        }
    }

    /// Pole-checked [`Self::range_over`] on `[from, to]`, returning `None` for any singular or
    /// non-finite piece.
    pub(in crate::geometry) fn certified_range_over(
        &self,
        from: f64,
        to: f64,
    ) -> Option<(f64, f64)> {
        if !(from.is_finite() && to.is_finite()) {
            return None;
        }
        let (lo, hi) = (from.min(to), from.max(to));
        match self {
            Map::Nurbs(_) => {
                let (min, max) = self.range_over(lo, hi);
                (min.is_finite() && max.is_finite()).then_some((min, max))
            }
            Map::Turning(m) => {
                let last = m.pieces.len() - 1;
                if !m.omega.is_finite() {
                    return None;
                }
                for (k, p) in m.pieces.iter().enumerate() {
                    let p_lo = if k == 0 { lo } else { lo.max(m.breaks[k]) };
                    let p_hi = if k == last {
                        hi
                    } else {
                        hi.min(m.breaks[k + 1])
                    };
                    if p_lo > p_hi {
                        continue;
                    }
                    if ![p.offset, p.a, p.b, p.c].into_iter().all(f64::is_finite) {
                        return None;
                    }
                    if m.omega != 0. {
                        let th_a = (m.omega * p_lo - p.offset) / 2.;
                        let th_b = (m.omega * p_hi - p.offset) / 2.;
                        let (th_lo, th_hi) = (th_a.min(th_b), th_a.max(th_b));
                        if !th_lo.is_finite()
                            || !th_hi.is_finite()
                            || (th_lo / core::f64::consts::PI - 0.5).ceil()
                                <= (th_hi / core::f64::consts::PI - 0.5).floor()
                        {
                            return None;
                        }
                    }
                    let t_a = half_angle(m.omega, p.offset, p_lo);
                    let t_b = half_angle(m.omega, p.offset, p_hi);
                    let d_a = p.c * t_a + 1.;
                    let d_b = p.c * t_b + 1.;
                    if !(t_a.is_finite()
                        && t_b.is_finite()
                        && d_a.is_finite()
                        && d_b.is_finite()
                        && d_a * d_b > 0.)
                    {
                        return None;
                    }
                }
                let (min, max) = self.range_over(lo, hi);
                (min.is_finite() && max.is_finite()).then_some((min, max))
            }
            Map::Angle(m) => {
                let last = m.pieces.len() - 1;
                if !m.scale.is_finite() {
                    return None;
                }
                for (k, p) in m.pieces.iter().enumerate() {
                    let p_lo = if k == 0 { lo } else { lo.max(m.breaks[k]) };
                    let p_hi = if k == last {
                        hi
                    } else {
                        hi.min(m.breaks[k + 1])
                    };
                    if p_lo > p_hi {
                        continue;
                    }
                    if ![p.offset, p.a, p.b, p.c].into_iter().all(f64::is_finite) {
                        return None;
                    }
                    let center = 0.5 * (m.breaks[k] + m.breaks[k + 1]);
                    let d_a = p.c * (p_lo - center) + 1.;
                    let d_b = p.c * (p_hi - center) + 1.;
                    if !(d_a.is_finite() && d_b.is_finite() && d_a * d_b > 0.) {
                        return None;
                    }
                }
                let (min, max) = self.range_over(lo, hi);
                (min.is_finite() && max.is_finite()).then_some((min, max))
            }
        }
    }

    /// All preimages in `(lo, hi)` where `self` hits a shape break returned by `shape_breaks`.
    pub(in crate::geometry) fn preimages_in(
        &self,
        lo: f64,
        hi: f64,
        shape_breaks: &dyn Fn(f64, f64) -> Vec<f64>,
    ) -> Vec<f64> {
        /// Bisection steps isolating one preimage on a monotone NURBS map segment.
        const PREIMAGE_BISECT_STEPS: usize = 64;
        /// Maximum segment halvings isolating monotone sub-intervals of a NURBS map.
        const MAX_PREIMAGE_HALVINGS: u8 = 16;

        if !(lo.is_finite() && hi.is_finite() && lo < hi) {
            return Vec::new();
        }
        // A hit on a piece's own end counts where that end is inside `(lo, hi)`, so a shape break
        // at an internal piece boundary is kept; both pieces may report it.
        let inside = |u: f64, p_lo: f64, p_hi: f64| lo < u && u < hi && p_lo <= u && u <= p_hi;
        let mut found = Vec::new();
        match self {
            Map::Turning(m) => {
                let last = m.pieces.len() - 1;
                for (k, p) in m.pieces.iter().enumerate() {
                    let p_lo = if k == 0 { lo } else { lo.max(m.breaks[k]) };
                    let p_hi = if k == last {
                        hi
                    } else {
                        hi.min(m.breaks[k + 1])
                    };
                    if p_lo >= p_hi {
                        continue;
                    }
                    let pole_free = [p.offset, p.a, p.b, p.c, m.omega]
                        .into_iter()
                        .all(f64::is_finite)
                        && (m.omega == 0. || {
                            let th_a = (m.omega * p_lo - p.offset) / 2.;
                            let th_b = (m.omega * p_hi - p.offset) / 2.;
                            let (th_lo, th_hi) = (th_a.min(th_b), th_a.max(th_b));
                            th_lo.is_finite()
                                && th_hi.is_finite()
                                && (th_lo / core::f64::consts::PI - 0.5).ceil()
                                    > (th_hi / core::f64::consts::PI - 0.5).floor()
                        })
                        && {
                            let d_a = p.c * half_angle(m.omega, p.offset, p_lo) + 1.;
                            let d_b = p.c * half_angle(m.omega, p.offset, p_hi) + 1.;
                            d_a.is_finite() && d_b.is_finite() && d_a * d_b > 0.
                        };
                    if !pole_free {
                        continue;
                    }
                    let (s0, s1) = (m.at_in(k, p_lo), m.at_in(k, p_hi));
                    let (s_lo, s_hi) = (s0.min(s1), s0.max(s1));
                    if !s_lo.is_finite() || !s_hi.is_finite() || s_lo >= s_hi {
                        continue;
                    }
                    let branch = if m.omega == 0. {
                        0.
                    } else {
                        ((m.omega * 0.5 * (p_lo + p_hi) - p.offset) / core::f64::consts::TAU)
                            .round()
                            * core::f64::consts::TAU
                    };
                    for s in shape_breaks(s_lo, s_hi) {
                        let u = if s == s0 {
                            p_lo
                        } else if s == s1 {
                            p_hi
                        } else {
                            let denom = p.a - p.c * s;
                            if denom == 0. {
                                continue;
                            }
                            let t = (s - p.b) / denom;
                            match m.omega {
                                0. => t + p.offset,
                                omega => (2. * real::atan(t) + p.offset + branch) / omega,
                            }
                        };
                        if inside(u, p_lo, p_hi) {
                            found.push(u);
                        }
                    }
                }
            }
            Map::Angle(m) => {
                let last = m.pieces.len() - 1;
                for (k, p) in m.pieces.iter().enumerate() {
                    let p_lo = if k == 0 { lo } else { lo.max(m.breaks[k]) };
                    let p_hi = if k == last {
                        hi
                    } else {
                        hi.min(m.breaks[k + 1])
                    };
                    if p_lo >= p_hi {
                        continue;
                    }
                    let center = 0.5 * (m.breaks[k] + m.breaks[k + 1]);
                    let d_a = p.c * (p_lo - center) + 1.;
                    let d_b = p.c * (p_hi - center) + 1.;
                    let pole_free = [p.offset, p.a, p.b, p.c, m.scale]
                        .into_iter()
                        .all(f64::is_finite)
                        && d_a.is_finite()
                        && d_b.is_finite()
                        && d_a * d_b > 0.;
                    if !pole_free {
                        continue;
                    }
                    let (s0, s1) = (m.at_in(k, p_lo), m.at_in(k, p_hi));
                    let (s_lo, s_hi) = (s0.min(s1), s0.max(s1));
                    if !s_lo.is_finite() || !s_hi.is_finite() || s_lo >= s_hi {
                        continue;
                    }
                    for s in shape_breaks(s_lo, s_hi) {
                        let u = if s == s0 {
                            p_lo
                        } else if s == s1 {
                            p_hi
                        } else {
                            let q = real::tan((s / m.scale - p.offset) / 2.);
                            let denom = p.a - p.c * q;
                            if !q.is_finite() || denom == 0. {
                                continue;
                            }
                            (q - p.b) / denom + center
                        };
                        if inside(u, p_lo, p_hi) {
                            found.push(u);
                        }
                    }
                }
            }
            Map::Nurbs(nm) => {
                let inner = nm.curve();
                let (dom_lo, dom_hi) = inner.domain();
                let (c_lo, c_hi) = (lo.max(dom_lo), hi.min(dom_hi));
                if c_lo >= c_hi {
                    return Vec::new();
                }
                let (s_lo, s_hi) = self.range_over(c_lo, c_hi);
                let targets = shape_breaks(s_lo, s_hi);
                if targets.is_empty() {
                    return Vec::new();
                }
                let raw_knots = inner.knots().knots();
                let deg = inner.degree();
                let bisect = |mut a: f64, mut b: f64, s: f64| -> f64 {
                    let fa = inner.point(a).0 - s;
                    for _ in 0..PREIMAGE_BISECT_STEPS {
                        let mid = 0.5 * (a + b);
                        if mid == a || mid == b {
                            break;
                        }
                        let fm = inner.point(mid).0 - s;
                        if fm == 0. {
                            return mid;
                        }
                        if (fa < 0.) == (fm < 0.) {
                            a = mid;
                        } else {
                            b = mid;
                        }
                    }
                    0.5 * (a + b)
                };
                for span in inner.knots().spans() {
                    let a = c_lo.max(raw_knots[span]);
                    let b = c_hi.min(raw_knots[span + 1]);
                    if a >= b {
                        continue;
                    }
                    let first = span.saturating_sub(deg);
                    let (span_min, span_max) = inner
                        .control_points()
                        .skip(first)
                        .take(span.saturating_sub(first) + 1)
                        .map(|p| p.0)
                        .fold((f64::INFINITY, f64::NEG_INFINITY), |(mn, mx), v| {
                            (mn.min(v), mx.max(v))
                        });
                    for &s in targets.iter().filter(|&&s| s >= span_min && s <= span_max) {
                        let mut stack = vec![(a, b, 0u8)];
                        while let Some((seg_a, seg_b, depth)) = stack.pop() {
                            let cps: Vec<f64> = match inner.segment(seg_a, seg_b) {
                                Ok(seg) => seg.control_points().map(|p| p.0).collect(),
                                Err(_) => {
                                    let f = inner.knots().span(seg_a).saturating_sub(deg);
                                    let l = inner.knots().span(seg_b);
                                    inner
                                        .control_points()
                                        .skip(f)
                                        .take(l.saturating_sub(f) + 1)
                                        .map(|p| p.0)
                                        .collect()
                                }
                            };
                            let (cp_min, cp_max) = cps
                                .iter()
                                .copied()
                                .fold((f64::INFINITY, f64::NEG_INFINITY), |(mn, mx), v| {
                                    (mn.min(v), mx.max(v))
                                });
                            if s < cp_min || s > cp_max {
                                continue;
                            }
                            let monotone = cps.windows(2).all(|w| w[0] <= w[1])
                                || cps.windows(2).all(|w| w[0] >= w[1]);
                            if !monotone && depth < MAX_PREIMAGE_HALVINGS {
                                let mid = 0.5 * (seg_a + seg_b);
                                if mid > seg_a && mid < seg_b {
                                    stack.push((mid, seg_b, depth + 1));
                                    stack.push((seg_a, mid, depth + 1));
                                }
                                continue;
                            }
                            let fa = inner.point(seg_a).0 - s;
                            let fb = inner.point(seg_b).0 - s;
                            // An end where the map reaches `s` is the hit, kept only inside
                            // `(lo, hi)`; bisection runs only between strictly opposite signs.
                            if fa == 0. || fb == 0. {
                                found.extend(
                                    [(fa, seg_a), (fb, seg_b)]
                                        .into_iter()
                                        .filter(|&(f, u)| f == 0. && lo < u && u < hi)
                                        .map(|(_, u)| u),
                                );
                            } else if (fa < 0.) != (fb < 0.) {
                                let u = bisect(seg_a, seg_b, s);
                                if lo < u && u < hi {
                                    found.push(u);
                                }
                            }
                        }
                    }
                }
            }
        }
        found
    }

    /// The `u` at which the map is nearest `s`, near `hint` where there is one.
    pub(in crate::geometry) fn unmap(&self, s: f64, hint: Option<f64>) -> f64 {
        match self {
            Map::Nurbs(m) => {
                crate::geometry::project_nurbs(m.index(), &Vector1::new(s), hint, 0.).t
            }
            Map::Turning(m) => m.unmap(s),
            Map::Angle(m) => m.unmap(s),
        }
    }

    /// [`Self::unmap`], settled as `request` asks for a NURBS map.
    pub(in crate::geometry) fn unmap_for(
        &self,
        s: f64,
        hint: Option<f64>,
        request: ProjectionRequest,
    ) -> Result<f64, ProjectError> {
        match self {
            Map::Nurbs(m) => {
                let need = match request {
                    ProjectionRequest::Parameter(_) => request,
                    _ => {
                        let (lo, hi) = self.range();
                        ProjectionRequest::Foot(rounding::of(
                            rounding::range_size(lo, hi).max(s.abs()),
                        ))
                    }
                };
                Ok(crate::geometry::project_nurbs_for(m.index(), &Vector1::new(s), hint, need)?.t)
            }
            Map::Turning(_) | Map::Angle(_) => Ok(self.unmap(s, hint)),
        }
    }
}

impl<V: Coords> Mapped<V> {
    /// `shape` at the parameters `map` gives, refused past [`crate::geometry::MAX_DEPTH`].
    pub fn with_map(shape: Curve<V>, map: Map) -> Result<Self, GeometryError> {
        Ok(Self {
            shape: shallow(shape)?,
            map,
            hierarchy: KeptHierarchy::default(),
        })
    }

    /// The curve scaled by `by` about its origin, at the same `u`.
    pub(in crate::geometry) fn scaled(&self, by: f64) -> Result<Self, GeometryError> {
        match &*self.shape {
            Curve::Line(_) | Curve::Circle(_) | Curve::Ellipse(_) => {
                Self::with_map(self.shape.sized(by)?, self.map.scaled(by)?)
            }
            shape => Self::with_map(shape.scaled(by)?, self.map.clone()),
        }
    }

    /// `shape` at the parameters `map` gives, with `map`'s knots moved to start at zero. One deeper
    /// than `shape`, and refused past [`crate::geometry::MAX_DEPTH`].
    pub fn new(
        shape: Curve<V>,
        map: crate::nurbs::NurbsCurve<Vector1>,
    ) -> Result<Self, GeometryError> {
        Ok(Self {
            shape: shallow(shape)?,
            map: Map::nurbs(map)?,
            hierarchy: KeptHierarchy::default(),
        })
    }

    /// This curve's map with `shape`, which may be of other coordinates, in place of its own.
    pub fn reshaped<W: Coords>(&self, shape: Curve<W>) -> Result<Mapped<W>, GeometryError> {
        Ok(Mapped {
            shape: shallow(shape)?,
            map: self.map.clone(),
            hierarchy: KeptHierarchy::default(),
        })
    }

    /// `shape` at the parameters `map` gives, refused past [`crate::geometry::MAX_DEPTH`].
    pub fn turning(shape: Curve<V>, map: Turning) -> Result<Self, GeometryError> {
        Ok(Self {
            shape: shallow(shape)?,
            map: Map::Turning(map),
            hierarchy: KeptHierarchy::default(),
        })
    }

    /// `shape` with the map [`Map::fit`] fits to `points`, refused past
    /// [`crate::geometry::MAX_DEPTH`].
    pub fn fit(
        shape: Curve<V>,
        breaks: &[f64],
        points: &[(f64, f64)],
    ) -> Result<Self, GeometryError> {
        Ok(Self {
            shape: shallow(shape)?,
            map: Map::fit(breaks, points)?,
            hierarchy: KeptHierarchy::default(),
        })
    }

    /// The curve the mapped curve runs along.
    pub fn shape(&self) -> &Curve<V> {
        &self.shape
    }

    /// The map from this curve's `u` to the shape's parameter.
    pub fn map(&self) -> &Map {
        &self.map
    }

    /// The span of `u`: the curve runs from zero to it.
    pub fn span(&self) -> f64 {
        self.map.span()
    }

    /// The curve's hierarchy, with bounds estimated from samples, built the first time it is asked
    /// for and shared by its clones.
    pub fn hierarchy(&self) -> &CurveHierarchy<V> {
        let span = self.span();
        self.hierarchy.estimated(
            |u| self.point(Umm(u)),
            |u| self.tangent(Umm(u)),
            span,
            || self.interior_breaks(0., span),
        )
    }

    /// Parameters in `(lo, hi)` where the map or its shape has a break.
    pub(in crate::geometry) fn interior_breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        let mut breaks = match self.shape.as_ref() {
            Curve::Line(_) | Curve::Circle(_) | Curve::Ellipse(_) | Curve::Sinusoid(_) => {
                Vec::new()
            }
            _ => self
                .map
                .preimages_in(lo, hi, &|s_lo, s_hi| self.shape.interior_breaks(s_lo, s_hi)),
        };
        breaks.extend(self.map.hierarchy_breaks(lo, hi));
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        breaks
    }

    /// The shape's parameter at `u`.
    pub fn along(&self, u: Umm) -> Umm {
        Umm(self.map.at(u.0))
    }

    /// The point at `u`: the shape's point at [`along`](Self::along)`(u)`.
    pub fn point(&self, u: Umm) -> V {
        self.shape.point(self.along(u))
    }

    /// The derivative of the point by `u`: the shape's tangent times the map's rate.
    pub fn tangent(&self, u: Umm) -> V {
        self.shape.tangent(self.along(u)) * self.map.rate(u.0)
    }

    /// The `u` where the map reaches the shape's nearest point to `p`. On a closed shape that
    /// point is taken by whole periods into the map's range, nearest the hint's place there.
    pub(super) fn project(&self, p: &V, hint: Option<Umm>) -> Result<Umm, ProjectError> {
        self.project_with(p, hint, None)
    }

    pub(super) fn project_with(
        &self,
        p: &V,
        hint: Option<Umm>,
        request: Option<ProjectionRequest>,
    ) -> Result<Umm, ProjectError> {
        let near = hint.map(|h| self.along(h));
        let along = match request {
            None => self.shape.project(p, near)?.0,
            // The shape and the mapped curve have the same points, so a foot or a distance is the
            // same request on either. A parameter is resolved on the shape to its rounding, and
            // to the request when the map is inverted.
            Some(request) => {
                let shape_request = match request {
                    ProjectionRequest::Parameter(_) => {
                        ProjectionRequest::Parameter(rounding::of(self.shape.span()))
                    }
                    _ => request,
                };
                self.shape.project_for(p, near, shape_request)?.0
            }
        };
        let along = match self.shape.period() {
            Some(period) if period > 0. => {
                let (low, high) = self.map.range();
                let target = near.map_or((low + high) / 2., |n| n.0.clamp(low, high));
                along + ((target - along) / period).round() * period
            }
            _ => along,
        };
        let hint = hint.map(|h| h.0);
        Ok(Umm(match request {
            Some(request) => self.map.unmap_for(along, hint, request)?,
            None => self.map.unmap(along, hint),
        }))
    }
}

/// `shape`, boxed, where a curve built on it is no deeper than [`crate::geometry::MAX_DEPTH`].
fn shallow<V: Coords>(shape: Curve<V>) -> Result<Box<Curve<V>>, GeometryError> {
    let depth = crate::geometry::Depth::depth(&shape).saturating_add(1);
    match depth > crate::geometry::MAX_DEPTH {
        true => Err(GeometryError::Depth(depth)),
        false => Ok(Box::new(shape)),
    }
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point2;
    use golf_spaces::Vector2;

    use super::*;
    use crate::geometry::Line;

    #[test]
    fn projection_uses_each_pieces_own_ends() {
        let breaks = vec![0., 1., 2., 3.];
        let pieces = [0., 10., 3.].map(|b| Piece {
            offset: 0.,
            a: 1.,
            b,
            c: 0.,
        });
        let turning = Turning::new(0., breaks.clone(), pieces.to_vec()).expect("three pieces");
        let pieces = [0., 10., 5.5].map(|offset| Piece {
            offset,
            a: 1.,
            b: 0.,
            c: 0.,
        });
        let angle = Angle::new(1., breaks, pieces.to_vec()).expect("three pieces");
        for map in [Map::Turning(turning), Map::Angle(angle)] {
            let line = Curve::Line(Line::new(20.).expect("positive length"));
            let curve = Mapped::with_map(line, map).expect("one map");
            for (x, u) in [(4., 2.), (5.5, 2.5), (7., 3.)] {
                assert_eq!(curve.project(&Point2::new(x, 0.), None), Ok(Umm(u)));
            }
        }
    }

    /// Asserts that `map.second(u)` is the central difference `D(h)` of `map.rate` at each `u`.
    /// `D(h)` is off by `h²/6` times the rate's second derivative, and `D(2h) − D(h)` is three
    /// times that error to first order. The bound is that difference, plus the rounding of the
    /// two rates, `RATE_ROUNDING` times the rate in each, over `2h`.
    fn assert_second_is_the_change_of_rate(map: &Map, us: [f64; 3]) {
        const STEP: f64 = 1e-3;
        const RATE_ROUNDING: f64 = 16. * f64::EPSILON;
        let difference = |u: f64, h: f64| (map.rate(u + h) - map.rate(u - h)) / (2. * h);
        for u in us {
            let [near, far] = [STEP, 2. * STEP].map(|h| difference(u, h));
            let bound = (far - near).abs() + RATE_ROUNDING * map.rate(u).abs() / STEP;
            let second = map.second(u);
            assert!(
                (second - near).abs() <= bound,
                "at {u}: second {second}, difference {near}, bound {bound}"
            );
        }
    }

    #[test]
    fn a_turning_map_s_second_derivative_is_the_change_of_its_rate() {
        let piece = Piece {
            offset: 0.1,
            a: 1.3,
            b: 0.2,
            c: 0.4,
        };
        for omega in [0., 0.5] {
            let turning = Turning::new(omega, vec![0., 2.], vec![piece]).expect("one piece");
            assert_second_is_the_change_of_rate(&Map::Turning(turning), [0.3, 0.9, 1.6]);
        }
    }

    #[test]
    fn an_angle_map_s_second_derivative_is_the_change_of_its_rate() {
        let piece = Piece {
            offset: 0.3,
            a: 0.7,
            b: 0.1,
            c: 0.2,
        };
        let angle = Angle::new(2., vec![0., 2.], vec![piece]).expect("one piece");
        assert_second_is_the_change_of_rate(&Map::Angle(angle), [0.3, 0.9, 1.6]);
    }

    /// A line of length 4 run at the rate `s = u²/4` for `u` from 0 to 4.
    fn quickening() -> Mapped<Vector2> {
        let line = Curve::Line(Line::new(4.).expect("the length is positive"));
        let breaks = [0., 2., 4.];
        let points = (0..=16)
            .map(|i| i as f64 / 4.)
            .map(|u| (u, u * u / 4.))
            .collect::<Vec<_>>();
        Mapped::fit(line, &breaks, &points).expect("enough points")
    }

    /// Along a rational quadratic arc of `2φ` with weights `(1, cos φ, 1)`, the parameter `σ` is
    /// where `tan(ψ/2) = tan(φ/2)·(2σ − 1)`, `ψ` the angle from the arc's middle. So for a circle
    /// of radius 2 run by its length `u`, `σ = 1/2 + tan((u/2 − φ)/2) / (2 tan(φ/2))`.
    #[test]
    fn a_rational_arc_runs_at_a_turning_rate() {
        // `a = 1 / (2 tan(π/8))`, `b = 1/2` and `c = 0`, to rounding.
        const EXPECTED: Piece = Piece {
            offset: core::f64::consts::FRAC_PI_4,
            a: 1.2071067811865477,
            b: 0.49999999999999994,
            c: -1.1102230246251565e-16,
        };
        let phi = core::f64::consts::FRAC_PI_4;
        let sigma = |u: f64| 0.5 + real::tan((u / 2. - phi) / 2.) / (2. * real::tan(phi / 2.));
        let points = (0..=8)
            .map(|i| 4. * phi * i as f64 / 8.)
            .map(|u| (u, sigma(u)))
            .collect::<Vec<_>>();
        assert_eq!(Turning::fit_piece(0.5, phi, &points), Some(EXPECTED));
    }

    /// Along a rational quadratic arc of `2φ` with weights `(1, cos φ, 1)` over `σ` from 0 to 1,
    /// the angle from the arc's middle is `2·atan(tan(φ/2)·(2σ − 1))`: an angle map's piece with
    /// `a = 2 tan(φ/2)` and `b` and `c` zero.
    #[test]
    fn the_angle_along_a_rational_arc_is_an_angle_map() {
        // `a = 2 tan(π/8)`, to rounding.
        const EXPECTED: Piece = Piece {
            offset: 0.,
            a: 0.8284271247461903,
            b: -1.836577544407505e-17,
            c: 1.5939369414034698e-18,
        };
        let phi = core::f64::consts::FRAC_PI_4;
        let angle = |sigma: f64| 2. * real::atan(real::tan(phi / 2.) * (2. * sigma - 1.));
        let points = (0..=8)
            .map(|i| i as f64 / 8.)
            .map(|sigma| (sigma, 3. * angle(sigma)))
            .collect::<Vec<_>>();
        assert_eq!(Angle::fit_piece(3., 0., 1., &points), Some(EXPECTED));
    }

    /// A quadratic map is fitted exactly by a cubic, and the line is the line.
    #[test]
    fn a_line_run_at_a_quickening_rate_is_where_the_rate_puts_it() {
        // 3²/4 along the line.
        const EXPECTED: Point2 = Point2::new(2.25, 0.);
        assert_eq!(quickening().point(Umm(3.)), EXPECTED);
    }

    #[test]
    fn a_mapped_parameter_request_measures_accuracy_after_inverting_the_map() {
        let curve = Curve::Mapped(quickening());
        let u = Umm(3.);
        let foot = curve.point(u);
        let need = 1e-8;
        for query in [foot, foot + 10. * Vector2::Y] {
            let found = curve
                .project_for(&query, None, ProjectionRequest::Parameter(need))
                .expect("regular map at the foot");
            assert!((found.0 - u.0).abs() <= need);
        }
    }

    #[test]
    fn a_point_on_it_projects_to_its_own_u() {
        const EXPECTED: Result<Umm, ProjectError> = Ok(Umm(2.9999999999999996));
        let mapped = quickening();
        let on = mapped.point(Umm(3.));
        assert_eq!(mapped.project(&on, None), EXPECTED);
    }

    #[test]
    fn a_point_on_a_map_across_a_closed_shape_s_period_projects_to_its_own_u() {
        // A circle of radius 1, run from 5 to 8 along it, past its period of 2π.
        const ROUNDING: f64 = 1e-12;
        let circle =
            Curve::<Vector2>::Circle(crate::geometry::Circle::full(1.).expect("positive radius"));
        let knots = crate::nurbs::KnotVector::new(vec![0., 0., 3., 3.], 1, false)
            .expect("clamped linear knots");
        let map =
            crate::nurbs::NurbsCurve::new(knots, vec![Vector1::new(5.), Vector1::new(8.)], None)
                .expect("one point per control point");
        let mapped = Mapped::new(circle, map).expect("under the limit");
        let on = mapped.point(Umm(2.));
        let found = mapped.project(&on, None).expect("the shape projects");
        assert!((found.0 - 2.).abs() <= ROUNDING, "{found:?}");
    }

    #[test]
    fn a_nurbs_map_s_range_over_part_of_a_span_is_its_values_at_the_part_s_ends() {
        // Rounding in knot insertion for the linear map s = 1.5 u.
        const ROUNDING: f64 = 1e-12;
        let knots = crate::nurbs::KnotVector::new(vec![0., 0., 12., 12.], 1, false)
            .expect("clamped linear knots");
        let map =
            crate::nurbs::NurbsCurve::new(knots, vec![Vector1::new(0.), Vector1::new(18.)], None)
                .expect("one point per control point");
        let map = Map::nurbs(map).expect("a valid map");
        for (from, to) in [(3., 12.), (12., 3.)] {
            let (low, high) = map.range_over(from, to);
            assert!((low - 4.5).abs() <= ROUNDING, "{low}");
            assert!((high - 18.).abs() <= ROUNDING, "{high}");
        }
    }

    #[test]
    fn an_angle_map_s_range_holds_each_piece_s_end_where_pieces_do_not_meet() {
        // The first piece rises to `2·atan(1/2)` at the break, where the second starts lower.
        let highest = 2. * real::atan(0.5f64);
        let piece = |offset: f64, a: f64| Piece {
            offset,
            a,
            b: 0.,
            c: 0.,
        };
        let angle = Angle::new(1., vec![0., 1., 2.], vec![piece(0., 1.), piece(-0.1, -1.)])
            .expect("two pieces between three breaks");
        let map = Map::Angle(angle);
        assert_eq!(map.range().1, highest);
        assert_eq!(map.range_over(0.5, 1.5).1, highest);
    }

    #[test]
    fn mapped_shifted_periodic_nurbs_shape_reports_shifted_lap_breaks() {
        const BREAK_ROUNDING: f64 = 1e-12;
        let closed_knots =
            crate::nurbs::KnotVector::new(vec![-1., 0., 1., 2., 3., 4., 5., 6.], 2, true)
                .expect("closed quadratic knots");
        let shape = Curve::Nurbs(
            crate::geometry::NurbsCurve::new(
                crate::nurbs::NurbsCurve::new(
                    closed_knots,
                    vec![
                        Point2::new(1., 0.),
                        Point2::new(1., 1.),
                        Point2::new(-1., 1.),
                        Point2::new(-1., -1.),
                        Point2::new(1., -1.),
                    ],
                    None,
                )
                .expect("closed nurbs"),
            )
            .expect("valid closed nurbs"),
        );
        let period = shape.period().expect("closed period");
        let map_knots = crate::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
            .expect("clamped linear knots");
        let map = crate::nurbs::NurbsCurve::new(
            map_knots,
            vec![Vector1::new(period), Vector1::new(2. * period)],
            None,
        )
        .expect("linear map over second lap");
        let mapped = Mapped::new(shape, map).expect("valid mapped");
        let breaks = mapped.interior_breaks(0., 1.);
        // Closed quadratic knots [-1..=6] have domain [1, 4] (period 3) and interior knots 2, 3,
        // which map across [period, 2 * period] to 1/3 and 2/3.
        let expected = [1. / 3., 2. / 3.];
        assert_eq!(breaks.len(), expected.len(), "got {breaks:?}");
        for (got, want) in breaks.iter().zip(expected) {
            assert!((got - want).abs() <= BREAK_ROUNDING, "{got} vs {want}");
        }
    }

    #[test]
    fn turning_piece_seams_with_narrow_end_stubs_do_not_corrupt_hierarchy_bounds() {
        // Mirrors piecewise `Turning` pcurves fitted on periodic tubular cable faces where narrow
        // end stubs can have discontinuous or reversed-rate coefficients at their piece seams.
        let line: Curve<Vector2> = Curve::Line(Line::new(8.).expect("line"));
        let turning = Turning::new(
            0.4,
            vec![0., 1.5e-13, 7.853981633974456, 7.853981634078769],
            vec![
                Piece {
                    offset: 3e-14,
                    a: 0.,
                    b: 0.,
                    c: 0.,
                },
                Piece {
                    offset: core::f64::consts::FRAC_PI_2,
                    a: 3.926990816874971,
                    b: 3.926990817044134,
                    c: 1.1e-11,
                },
                Piece {
                    offset: core::f64::consts::PI,
                    a: -0.962517369211138,
                    b: 7.853981633836034,
                    c: 7.559593740056402,
                },
            ],
        )
        .expect("turning");
        let mapped = Mapped::turning(line, turning).expect("mapped");
        assert!(mapped.interior_breaks(0., mapped.span()).is_empty());
        let leaves = mapped.hierarchy().leaves();
        assert!(!leaves.is_empty());
        for leaf in leaves {
            assert!(
                leaf.bounds.sag.is_finite() && leaf.bounds.sag < 1.0,
                "leaf sag blew up: {:?}",
                leaf
            );
            let box_ = leaf.aabb();
            assert!(
                box_.min.x >= -1.0 && box_.max.x <= 9.0,
                "leaf aabb escaped curve range: {:?}",
                box_
            );
        }
    }
}
