/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Rotation2;
use golf_spaces::Vector2;
use golf_spaces::rounding;

use crate::geometry::Curve;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::UVmm;
use crate::geometry::Umm;

/// The most times [`Pcurve::reach`] halves a NURBS piece that may reach further than the curve's
/// points found so far. Each halving takes the control points about four times closer to the curve.
const REACH_HALVINGS: usize = 8;

/// A pcurve: a curve in a surface's parameters, placed by its isometry, sharing its edge's `u`.
#[derive(Clone, Debug, PartialEq)]
pub struct Pcurve {
    curve: Curve<Vector2>,
    /// From the pcurve's standard position to the surface's parameters.
    isometry: golf_spaces::Rigid<Isometry<2>>,
    /// Edge parameter `u` at `curve`'s `u = 0`; finite, `0.` when unshifted.
    origin: f64,
}

fn check_origin_domain(origin: f64, span: f64) -> Result<f64, GeometryError> {
    let origin = if origin == 0. { 0. } else { origin };
    let end = origin + span;
    if !(origin.is_finite() && span.is_finite() && end.is_finite() && end > origin) {
        return Err(GeometryError::Coefficient);
    }
    Ok(origin)
}

/// Checks that `range` is a finite, ordered, non-degenerate parameter interval for a curve with
/// `span` and optional `period`: within `[0, span]`, or no wider than one period, up to rounding.
///
/// # Errors
///
/// [`GeometryError::ParameterRange`] when it is not.
pub fn check_parameter_range(
    span: f64,
    period: Option<f64>,
    range: (Umm, Umm),
) -> Result<(), GeometryError> {
    let (Umm(from), Umm(to)) = range;
    let width = to - from;
    if !(span.is_finite() && from.is_finite() && to.is_finite() && width.is_finite()) {
        return Err(GeometryError::ParameterRange { from, to, span });
    }
    let size = rounding::range_size(from, to);
    let inside = match period {
        Some(period) => {
            period.is_finite()
                && period > 0.
                && width <= period + rounding::period_margin(from, to, period)
        }
        None => {
            let slack = rounding::of(size.max(span.abs()));
            from >= -slack && to <= span + slack
        }
    };
    match width > rounding::of(size) && inside {
        true => Ok(()),
        false => Err(GeometryError::ParameterRange { from, to, span }),
    }
}

/// Whether `[lo, hi]` lies inside `[dom_lo, dom_hi]` up to edge-frame parameter rounding.
pub(in crate::geometry) fn domain_contains(dom_lo: f64, dom_hi: f64, lo: f64, hi: f64) -> bool {
    let size = rounding::range_size(lo, hi).max(rounding::range_size(dom_lo, dom_hi));
    let slack = rounding::of(size);
    lo >= dom_lo - slack && hi <= dom_hi + slack
}

/// Returns `(lap_shift, leaf)` pairs over `range`, folding non-analytic periodic curves lap-by-lap
/// into their stored period.
pub(in crate::geometry) fn curve_chord_leaves<V: golf_spaces::Coords>(
    curve: &Curve<V>,
    range: (f64, f64),
    limits: &crate::geometry::LeafLimits,
) -> Vec<(f64, crate::geometry::ChordLeaf<V>)> {
    let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
    let analytic = matches!(
        curve,
        Curve::Line(_)
            | Curve::Circle(_)
            | Curve::Ellipse(_)
            | Curve::Sinusoid(_)
            | Curve::Spiral(_)
    );
    if !analytic
        && let Some(period) = curve.period().filter(|&p| p.is_finite() && p > 0.)
        && lo.is_finite()
        && hi.is_finite()
    {
        let first = (lo / period).floor() as i64;
        let last = (hi / period).ceil() as i64;
        return (first..=last)
            .flat_map(|turn| {
                let lap = turn as f64 * period;
                let a = lo.max(lap) - lap;
                let b = hi.min(lap + period) - lap;
                if a >= b {
                    return Vec::new();
                }
                curve
                    .chord_leaves((a, b), limits)
                    .into_iter()
                    .map(|leaf| (lap, leaf))
                    .collect()
            })
            .collect();
    }
    curve
        .chord_leaves((lo, hi), limits)
        .into_iter()
        .map(|leaf| (0., leaf))
        .collect()
}

impl Pcurve {
    /// `curve`, placed in the surface's parameters by `isometry`, with its `u` the edge's `u`.
    pub fn new(curve: Curve<Vector2>, isometry: golf_spaces::Rigid<Isometry<2>>) -> Self {
        Self {
            curve,
            isometry,
            origin: 0.,
        }
    }

    /// `curve`, placed in the surface's parameters by `isometry`, with the curve's `u = 0` at the
    /// edge's `u = origin`.
    ///
    /// # Errors
    ///
    /// [`GeometryError::Coefficient`] when `origin` or the end of the curve's span after it is not
    /// finite, or the span is not positive.
    pub fn at_origin(
        curve: Curve<Vector2>,
        isometry: golf_spaces::Rigid<Isometry<2>>,
        origin: f64,
    ) -> Result<Self, GeometryError> {
        let origin = check_origin_domain(origin, curve.span())?;
        Ok(Self {
            curve,
            isometry,
            origin,
        })
    }

    /// Identical UV geometry with its parameter origin reset to `0.` without trimming.
    pub fn rebased(self) -> Self {
        Self { origin: 0., ..self }
    }

    /// The curve in its standard position.
    pub fn curve(&self) -> &Curve<Vector2> {
        &self.curve
    }

    /// The isometry from the curve's standard position to the surface's parameters.
    pub fn isometry(&self) -> golf_spaces::Rigid<Isometry<2>> {
        self.isometry
    }

    /// The edge's `u` at the curve's `u = 0`; zero unless made by [`Self::at_origin`].
    pub fn origin(&self) -> f64 {
        self.origin
    }

    /// The edge's `u` at the start and end of the curve's span.
    pub fn domain(&self) -> (Umm, Umm) {
        (Umm(self.origin), Umm(self.origin + self.curve.span()))
    }

    /// Moves the pcurve by `shift` in the surface's parameters.
    ///
    /// # Errors
    ///
    /// The [`PlacementError`](golf_spaces::PlacementError) when the moved placement is not
    /// finite.
    pub fn translate(&mut self, shift: Vector2) -> Result<(), golf_spaces::PlacementError> {
        self.isometry = self.isometry.translated(shift)?;
        Ok(())
    }

    /// The same pcurve, moved by `shift` in the surface's parameters.
    ///
    /// # Errors
    ///
    /// The [`PlacementError`](golf_spaces::PlacementError) when the moved placement is not
    /// finite.
    pub fn translated(&self, shift: Vector2) -> Result<Self, golf_spaces::PlacementError> {
        Ok(Self {
            curve: self.curve.clone(),
            isometry: self.isometry.translated(shift)?,
            origin: self.origin,
        })
    }

    /// The same curve and origin, placed by `isometry` instead.
    pub fn with_isometry(&self, isometry: golf_spaces::Rigid<Isometry<2>>) -> Self {
        Self {
            curve: self.curve.clone(),
            isometry,
            origin: self.origin,
        }
    }

    /// Whether `range` lies inside [`Self::domain`] up to edge-frame parameter rounding,
    /// without extrapolating periodic curves past their stored span.
    pub fn within_domain(&self, range: (Umm, Umm)) -> bool {
        let (Umm(lo), Umm(hi)) = range;
        if !(lo.is_finite() && hi.is_finite() && (hi - lo).is_finite() && lo <= hi) {
            return false;
        }
        let (Umm(dom_lo), Umm(dom_hi)) = self.domain();
        domain_contains(dom_lo, dom_hi, lo, hi)
    }

    /// Whether this pcurve is defined over `range`: any interval up to one period for a periodic
    /// curve, and otherwise within [`Self::domain`] up to edge-frame parameter rounding.
    pub fn defined_over(&self, range: (Umm, Umm)) -> bool {
        let (Umm(lo), Umm(hi)) = range;
        let width = hi - lo;
        if !(lo.is_finite() && hi.is_finite() && width.is_finite() && lo <= hi) {
            return false;
        }
        if let Some(period) = self.curve.period() {
            return period.is_finite()
                && period > 0.
                && width <= period + rounding::period_margin(lo, hi, period);
        }
        let (Umm(dom_lo), Umm(dom_hi)) = self.domain();
        domain_contains(dom_lo, dom_hi, lo, hi)
    }

    /// The curve's leaves over `range` in edge parameters, transformed into surface parameters.
    pub fn chord_leaves(&self, range: (f64, f64)) -> Vec<crate::geometry::ChordLeaf<Vector2>> {
        let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
        let local = (lo - self.origin, hi - self.origin);
        let placement = self.isometry;
        let limits = self.curve.leaf_limits();
        curve_chord_leaves(&self.curve, local, &limits)
            .into_iter()
            .map(|(lap, leaf)| {
                let shift = self.origin + lap;
                crate::geometry::ChordLeaf {
                    domain: (leaf.domain.0 + shift, leaf.domain.1 + shift),
                    ends: leaf.ends.map(|p| placement * p),
                    bounds: crate::geometry::ChordBounds {
                        heading: placement.rotation() * leaf.bounds.heading,
                        ..leaf.bounds
                    },
                }
            })
            .collect()
    }

    /// The pcurve on a surface whose lengths and parameters are `by` times as large, along an edge
    /// whose `u` runs `by` times as far.
    pub fn sized(&self, by: f64) -> Result<Self, GeometryError> {
        let placement = self.isometry;
        let curve = self.curve.sized(by)?;
        let origin = check_origin_domain(self.origin * by, curve.span())?;
        Ok(Self {
            curve,
            isometry: golf_spaces::Rigid::new(golf_spaces::Isometry2::from_parts(
                placement.translation() * by,
                placement.rotation(),
            ))?,
            origin,
        })
    }

    /// The curve scaled about its own origin by `scale`, placed at `isometry`, keeping parameter
    /// units and origin unchanged.
    pub(in crate::geometry) fn scaled_at(
        &self,
        scale: f64,
        isometry: golf_spaces::Rigid<Isometry<2>>,
    ) -> Result<Self, GeometryError> {
        Ok(Self {
            curve: self.curve.scaled(scale)?,
            isometry,
            origin: self.origin,
        })
    }

    /// A bound on how far the pcurve reaches along coordinate `axis`, either way, exact for lines.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::reach`].
    pub fn reach_along(&self, axis: usize) -> Result<f64, GeometryError> {
        self.reach(|p| p[axis].abs())
    }

    /// A bound on the largest of zero and the `measure` of the pcurve's points, exact for lines
    /// and close for NURBS, for a convex `measure` that changes by no more than the distance moved,
    /// such as the length, one coordinate's size, or one coordinate.
    ///
    /// # Errors
    ///
    /// - [`GeometryError::UnsupportedCurve`] for curves other than lines, circles, ellipses and
    ///   NURBS.
    /// - [`GeometryError::Coefficient`] where the bound is not finite.
    pub fn reach(&self, measure: impl Fn(Vector2) -> f64) -> Result<f64, GeometryError> {
        let placement = self.isometry;
        let centre = measure(placement.translation());
        let reach = match &self.curve {
            Curve::Line(_) => {
                let (lo, hi) = self.domain();
                measure(self.point(lo).0).max(measure(self.point(hi).0))
            }
            Curve::Circle(c) => centre + c.radius(),
            Curve::Ellipse(e) => centre + e.x_radius().max(e.y_radius()),
            Curve::Nurbs(n) => {
                if !n
                    .spline()
                    .control_points()
                    .all(|p| measure(placement * p).is_finite())
                {
                    return Err(GeometryError::Coefficient);
                }
                // A piece with positive weights lies in the hull of its control points, where a
                // seminorm is largest at one of them, and its ends are on the curve. Pieces that
                // cannot reach past an end found are dropped; the rest are halved.
                let most = |piece: &[crate::nurbs::Homogeneous<Vector2>]| {
                    piece
                        .iter()
                        .map(|p| measure(placement * p.point()))
                        .fold(0f64, f64::max)
                };
                let ends = |pieces: &[Vec<crate::nurbs::Homogeneous<Vector2>>]| {
                    pieces
                        .iter()
                        .flat_map(|piece| piece.first().into_iter().chain(piece.last()))
                        .map(|p| measure(placement * p.point()))
                        .fold(0f64, f64::max)
                };
                let mut pieces = n
                    .spline()
                    .bezier_segments()
                    .into_iter()
                    .map(|s| s.points)
                    .collect::<Vec<_>>();
                let mut reached = ends(&pieces);
                for _ in 0..REACH_HALVINGS {
                    pieces = pieces
                        .iter()
                        .filter(|piece| most(piece) > reached)
                        .flat_map(|piece| {
                            let (low, high) = crate::nurbs::bezier_split(piece, 0.5);
                            [low, high]
                        })
                        .collect();
                    reached = reached.max(ends(&pieces));
                }
                pieces
                    .iter()
                    .map(|piece| most(piece))
                    .fold(reached, f64::max)
            }
            _ => return Err(GeometryError::UnsupportedCurve),
        };
        match reach.is_finite() {
            true => Ok(reach),
            false => Err(GeometryError::Coefficient),
        }
    }

    /// The part of a zero-origin pcurve from `from` to `to` of its `u`, `from` before `to`, with
    /// `u` from zero there. Lines, circles, ellipses, polylines and NURBS can be trimmed; other
    /// curves are [`GeometryError::UnsupportedCurve`], and shifted pcurves are
    /// [`GeometryError::Start`].
    pub fn trimmed(&self, from: f64, to: f64) -> Result<Pcurve, GeometryError> {
        if self.origin != 0. {
            return Err(GeometryError::Start(self.origin));
        }
        let span = self.curve.span();
        if !(0. <= from && from < to && to <= span) {
            return Err(GeometryError::ParameterRange { from, to, span });
        }
        let (curve, local) = self.trim_local(from, to, to - from)?;
        Ok(Pcurve::new(
            curve,
            self.isometry.compose(golf_spaces::Rigid::new(local)?)?,
        ))
    }

    /// The part of this pcurve over `[from, to]` in edge parameters, keeping the edge parameter
    /// frame (`origin = from`). Lines, circles, ellipses, polylines and non-wrapping NURBS slices
    /// are supported; other curves are [`GeometryError::UnsupportedCurve`].
    pub fn piece(&self, from: f64, to: f64) -> Result<Pcurve, GeometryError> {
        let span = self.curve.span();
        let len = to - from;
        let local_from = from - self.origin;
        let local_to = to - self.origin;
        if !(from.is_finite()
            && to.is_finite()
            && len.is_finite()
            && len > 0.
            && local_from.is_finite()
            && local_to.is_finite())
        {
            return Err(GeometryError::ParameterRange { from, to, span });
        }
        match &self.curve {
            Curve::Circle(_) | Curve::Ellipse(_) => {
                if !self.defined_over((Umm(from), Umm(to))) {
                    return Err(GeometryError::ParameterRange { from, to, span });
                }
            }
            Curve::Line(_) => {
                if !self.within_domain((Umm(from), Umm(to))) {
                    return Err(GeometryError::ParameterRange { from, to, span });
                }
            }
            Curve::Polyline(_) | Curve::Nurbs(_) => {
                if !(local_from >= 0. && local_to <= span && local_from < local_to) {
                    return Err(GeometryError::ParameterRange { from, to, span });
                }
            }
            _ => return Err(GeometryError::UnsupportedCurve),
        }
        let (curve, local) = match &self.curve {
            Curve::Polyline(p) => {
                self.trim_polyline_exact(p, from, to, local_from, local_to, len)?
            }
            _ => self.trim_local(local_from, local_to, len)?,
        };
        let out = Pcurve::at_origin(
            curve,
            self.isometry.compose(golf_spaces::Rigid::new(local)?)?,
            from,
        )?;
        // The part ends at its start plus its length, which may round to a neighbour of `to` but
        // no further.
        let end = from + len;
        let near = end == to || end == to.next_up() || end == to.next_down();
        if !near || out.domain() != (Umm(from), Umm(end)) {
            return Err(GeometryError::ParameterRange { from, to, span });
        }
        Ok(out)
    }

    fn trim_polyline_exact(
        &self,
        p: &crate::geometry::Polyline<Vector2>,
        from: f64,
        to: f64,
        local_from: f64,
        local_to: f64,
        len: f64,
    ) -> Result<(Curve<Vector2>, Isometry<2>), GeometryError> {
        let span = p.span();
        let (start, end) = (p.point(Umm(local_from)), p.point(Umm(local_to)));
        let mut params = vec![0.];
        let mut points = vec![start];
        for (&q, &c) in p.points().iter().zip(p.corners()) {
            let edge_c = self.origin + c;
            let interior_local = local_from < c && c < local_to;
            let interior_edge = from < edge_c && edge_c < to;
            if !interior_local && !interior_edge {
                continue;
            }
            let u = edge_c - from;
            if !(interior_edge
                && edge_c.is_finite()
                && edge_c - self.origin == c
                && u > params[params.len() - 1]
                && u < len
                && from + u == edge_c)
            {
                return Err(GeometryError::ParameterRange { from, to, span });
            }
            params.push(u);
            points.push(q);
        }
        params.push(len);
        points.push(end);
        if let Ok(poly) = crate::geometry::Polyline::new(points.clone())
            && poly.span() == len
            && poly.corners() == params.as_slice()
        {
            return Ok((Curve::Polyline(poly), Isometry::<2>::IDENTITY));
        }
        let mut knots = Vec::with_capacity(params.len() + 2);
        knots.push(0.);
        knots.extend_from_slice(&params);
        knots.push(len);
        let kv = crate::nurbs::KnotVector::new(knots, 1, false)?;
        let nurbs = crate::nurbs::Spline::new(kv, points, None)?;
        Ok((
            Curve::Nurbs(crate::geometry::NurbsCurve::new(nurbs)?),
            Isometry::<2>::IDENTITY,
        ))
    }

    fn trim_local(
        &self,
        from: f64,
        to: f64,
        len: f64,
    ) -> Result<(Curve<Vector2>, Isometry<2>), GeometryError> {
        let at = |u: f64| -> Vector2 { self.curve.point(Umm(u)) };
        let turned = |angle: f64| Isometry::<2>::from_parts(Vector2::ZERO, Rotation2::new(angle));
        match &self.curve {
            Curve::Line(_) => Ok((
                Curve::Line(crate::geometry::Line::new(len)?),
                Isometry::<2>::translation(from, 0.),
            )),
            Curve::Circle(c) => {
                let way = c.arc().signum();
                Ok((
                    Curve::Circle(crate::geometry::Circle::new(c.radius(), way * len)?),
                    turned(way * from / c.radius()),
                ))
            }
            Curve::Ellipse(e) => {
                let way = e.arc().signum();
                let start = e.start() + way * from / e.scale();
                Ok((
                    Curve::Ellipse(crate::geometry::Ellipse::new(
                        e.x_radius(),
                        e.y_radius(),
                        start,
                        way * len,
                    )?),
                    Isometry::<2>::IDENTITY,
                ))
            }
            Curve::Polyline(p) => {
                let (start, end) = (at(from), at(to));
                let mut points = vec![start];
                for (&q, &c) in p.points().iter().zip(p.corners()) {
                    if rounding::splits(c, from, to) {
                        points.push(q);
                    }
                }
                points.push(end);
                Ok((
                    Curve::Polyline(crate::geometry::Polyline::new(points)?),
                    Isometry::<2>::IDENTITY,
                ))
            }
            Curve::Nurbs(n) => Ok((
                Curve::Nurbs(crate::geometry::NurbsCurve::new(
                    n.spline().segment(from, to)?.reparameterized(0., len)?,
                )?),
                Isometry::<2>::IDENTITY,
            )),
            _ => Err(GeometryError::UnsupportedCurve),
        }
    }

    /// The point at the edge's `u`, in the surface's parameters.
    pub fn point(&self, u: Umm) -> UVmm {
        UVmm(self.isometry * self.curve.point(Umm(u.0 - self.origin)))
    }

    /// The derivative of [`Self::point`] by `u`.
    pub fn tangent(&self, u: Umm) -> Vector2 {
        self.isometry.rotation() * self.curve.tangent(Umm(u.0 - self.origin))
    }

    /// [`Curve::derivatives`], placed.
    pub fn derivatives<const COUNT: usize>(&self, u: Umm) -> Option<[Vector2; COUNT]> {
        let values = self.curve.derivatives::<COUNT>(Umm(u.0 - self.origin))?;
        let placement = self.isometry;
        Some(std::array::from_fn(|i| match i {
            0 => placement.transform_point(values[i]),
            _ => placement.rotation() * values[i],
        }))
    }

    /// The length of the curve's parameter domain.
    pub fn span(&self) -> f64 {
        self.curve.span()
    }

    /// The point at `u = 0` and the velocity, where a zero-origin pcurve is a line run at a steady
    /// rate: a line, or a line through a map of degree one.
    pub(in crate::geometry) fn straight(&self) -> Option<(Vector2, Vector2)> {
        if self.origin != 0. {
            return None;
        }
        let steady = match &self.curve {
            Curve::Line(_) => true,
            Curve::Mapped(m) => {
                matches!(m.shape(), Curve::Line(_))
                    && matches!(m.map(), crate::geometry::Map::Nurbs(n)
                        if n.spline().degree() == 1
                            && n.spline().control_points().len() == 2
                            && !n.spline().is_rational())
            }
            _ => false,
        };
        steady.then(|| (self.point(Umm(0.)).0, self.tangent(Umm(0.))))
    }

    /// Where the pcurve runs along `u` or `v`, the parameter it holds fixed (0 for `u`, 1 for `v`)
    /// and the value it holds it at: a line whose direction across it is within rounding of its
    /// length, or a NURBS whose control points are within the rounding of their coordinates of one
    /// value of it, and spread wider than that.
    pub(in crate::geometry) fn iso(&self) -> Option<(usize, f64)> {
        match &self.curve {
            Curve::Line(_) => {
                let origin = Umm(self.origin);
                let (start, d) = (self.point(origin).0, self.tangent(origin));
                (0..2)
                    .find(|&k| d[k].abs() <= rounding::of(d.length()))
                    .map(|k| (k, start[k]))
            }
            Curve::Nurbs(n) => {
                let placement = self.isometry;
                let points = n
                    .spline()
                    .control_points()
                    .map(|p| placement.transform_point(p))
                    .collect::<Vec<_>>();
                let (lo, hi) =
                    points
                        .iter()
                        .fold(None, |held: Option<(Vector2, Vector2)>, &p| {
                            Some(held.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))))
                        })?;
                let spread = (hi - lo).length();
                let held = rounding::of(rounding::size_of(points.iter().copied()));
                (0..2)
                    .find(|&k| hi[k] - lo[k] <= held && spread > held)
                    .map(|k| (k, (lo[k] + hi[k]) / 2.))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Polyline;

    #[test]
    fn a_trim_keeps_its_ends_and_only_distinct_corners() {
        let points = vec![Vector2::ZERO, Vector2::X, Vector2::ONE, Vector2::Y];
        let pcurve = Pcurve::new(
            Curve::Polyline(Polyline::new(points).expect("distinct points")),
            golf_spaces::Rigid::IDENTITY,
        );
        for (gap, count) in [(1e-12, 2), (4e-12, 4)] {
            let (from, to) = (1. - gap, 2. + gap);
            let trim = pcurve.trimmed(from, to).expect("ordered trim");
            let Curve::Polyline(line) = trim.curve() else {
                panic!("polyline trim")
            };
            assert_eq!(line.points().len(), count);
            assert_eq!(line.points().first(), Some(&pcurve.point(Umm(from)).0));
            assert_eq!(line.points().last(), Some(&pcurve.point(Umm(to)).0));
        }
    }

    #[test]
    fn shifted_pcurve_validates_origin_scales_rebases_and_checks_coverage() {
        let line = Curve::Line(crate::geometry::Line::new(2.).expect("positive span"));
        let placed = golf_spaces::Rigid::new(Isometry::<2>::new(Vector2::new(3., -1.), 0.5))
            .expect("valid rigid");

        // Construction, -0.0 normalization, and domain.
        let zero_neg = Pcurve::at_origin(line.clone(), placed, -0.0).expect("zero origin");
        assert!(zero_neg.origin().is_sign_positive() && zero_neg.origin() == 0.);
        let shifted = Pcurve::at_origin(line.clone(), placed, 10.).expect("valid origin");
        assert_eq!(shifted.domain(), (Umm(10.), Umm(12.)));
        assert_eq!(shifted.point(Umm(10.5)), zero_neg.point(Umm(0.5)));
        assert_eq!(shifted.tangent(Umm(10.5)), zero_neg.tangent(Umm(0.5)));
        assert_eq!(
            shifted.derivatives::<3>(Umm(10.5)),
            zero_neg.derivatives::<3>(Umm(0.5))
        );
        assert!(shifted.straight().is_none());

        // Non-finite, overflowing, or cancelled origins fail.
        assert_eq!(
            Pcurve::at_origin(line.clone(), placed, f64::NAN),
            Err(GeometryError::Coefficient)
        );
        assert_eq!(
            Pcurve::at_origin(line.clone(), placed, f64::INFINITY),
            Err(GeometryError::Coefficient)
        );
        assert_eq!(
            Pcurve::at_origin(line.clone(), placed, f64::MAX),
            Err(GeometryError::Coefficient)
        );
        assert_eq!(
            Pcurve::at_origin(line.clone(), placed, 1e18),
            Err(GeometryError::Coefficient)
        );

        // Rebase resets origin without changing geometry; trimmed rejects nonzero origin.
        assert_eq!(shifted.clone().rebased().origin(), 0.);
        assert_eq!(shifted.trimmed(10., 11.), Err(GeometryError::Start(10.)));

        const POINT_ROUNDING: f64 = 1e-12;

        // Scaling scales origin and span together.
        let doubled = shifted.sized(2.).expect("scaled pcurve");
        assert_eq!(doubled.origin(), 20.);
        assert_eq!(doubled.domain(), (Umm(20.), Umm(24.)));
        assert!(
            (doubled.point(Umm(21.)).0 - shifted.point(Umm(10.5)).0 * 2.).length()
                <= POINT_ROUNDING
        );

        // reach evaluates at domain(), not 0..span.
        let reach_x = shifted.reach_along(0).expect("line has reach");
        let expected_x = shifted
            .point(Umm(10.))
            .0
            .x
            .abs()
            .max(shifted.point(Umm(12.)).0.x.abs());
        assert_eq!(reach_x, expected_x);

        // chord_leaves shifts domains into edge frame and places ends.
        let leaves = shifted.chord_leaves((10.25, 11.75));
        assert_eq!(leaves.len(), 1);
        assert!((leaves[0].domain.0 - 10.25).abs() <= POINT_ROUNDING);
        assert!((leaves[0].domain.1 - 11.75).abs() <= POINT_ROUNDING);
        assert!((leaves[0].ends[0] - shifted.point(Umm(10.25)).0).length() <= POINT_ROUNDING);

        // defined_over on both sides for nonperiodic curves at ordinary and large origins.
        for origin in [0., 1e6, (1u64 << 30) as f64] {
            let p = Pcurve::at_origin(line.clone(), placed, origin).expect("valid origin");
            let (lo, hi) = (origin, origin + 2.);
            let slack = rounding::of(rounding::range_size(lo, hi));
            assert!(p.defined_over((Umm(lo - 0.5 * slack), Umm(hi + 0.5 * slack))));
            assert!(!p.defined_over((Umm(lo - 2. * slack), Umm(hi))));
            assert!(!p.defined_over((Umm(lo), Umm(hi + 2. * slack))));
            assert!(!p.defined_over((Umm(hi), Umm(lo))));
            assert!(!p.defined_over((Umm(f64::NAN), Umm(hi))));
        }

        // Overflowing widths and extreme valid domains do not wrap to +inf slack.
        let extreme_line = Curve::Line(crate::geometry::Line::new(1e308).expect("positive span"));
        let extreme = Pcurve::at_origin(extreme_line, placed, -1e308).expect("finite domain end");
        assert!(!extreme.defined_over((Umm(-1e308), Umm(1e308))));
        assert!(!extreme.within_domain((Umm(-1e308), Umm(1e308))));
        assert!(check_parameter_range(1., Some(1.), (Umm(-1e308), Umm(1e308))).is_err());

        // defined_over on periodic curves accepts wrapped/shifted ranges up to period + margin.
        let circle = Curve::Circle(crate::geometry::Circle::full(2.).expect("positive radius"));
        let period = circle.period().expect("circle is periodic");
        let pc = Pcurve::at_origin(circle, placed, 100.).expect("valid origin");
        let margin = rounding::period_margin(-5., -5. + period, period);
        assert!(pc.defined_over((Umm(-5.), Umm(-5. + period + 0.5 * margin))));
        assert!(!pc.defined_over((Umm(-5.), Umm(-5. + period + 2. * margin))));
        assert!(!pc.defined_over((Umm(-1e308), Umm(1e308))));
    }

    #[test]
    fn closed_nurbs_chord_leaves_cover_negative_laps_and_seam_crossings() {
        const POINT_ROUNDING: f64 = 1e-12;
        const SEGMENTS: usize = 8;
        let pts = (0..SEGMENTS)
            .map(|i| {
                let a = core::f64::consts::TAU * i as f64 / SEGMENTS as f64;
                Vector2::new(
                    2. * golf_spaces::real::cos(a),
                    2. * golf_spaces::real::sin(a),
                )
            })
            .collect::<Vec<_>>();
        let knots = (0..=SEGMENTS + 6).map(|i| i as f64).collect::<Vec<_>>();
        let ctrl = pts
            .iter()
            .copied()
            .chain(pts.iter().take(3).copied())
            .collect::<Vec<_>>();
        let periodic = crate::nurbs::Spline::new(
            crate::nurbs::KnotVector::new(knots, 3, true).expect("periodic cubic knots"),
            ctrl,
            None,
        )
        .expect("closed cubic nurbs");
        let curve = Curve::Nurbs(crate::geometry::NurbsCurve::new(periodic).expect("valid nurbs"));
        let period = curve.period().expect("periodic nurbs");
        let origin = 10.;
        let pcurve = Pcurve::at_origin(
            curve,
            golf_spaces::Rigid::new(Isometry::<2>::translation(1., -2.)).expect("valid rigid"),
            origin,
        )
        .expect("valid origin");

        for (a, b, expected_leaves) in [
            (origin - 1.5 * period, origin - 1.25 * period, 4),
            (origin + 0.75 * period, origin + 1.25 * period, 8),
            (origin + 1.25 * period, origin + 1.5 * period, 4),
        ] {
            let leaves = pcurve.chord_leaves((a, b));
            assert_eq!(leaves.len(), expected_leaves);
            assert!((leaves[0].domain.0 - a).abs() <= POINT_ROUNDING);
            assert!((leaves.last().expect("leaf").domain.1 - b).abs() <= POINT_ROUNDING);
            assert!((leaves[0].ends[0] - pcurve.point(Umm(a)).0).length() <= POINT_ROUNDING);
            assert!(
                (leaves.last().expect("leaf").ends[1] - pcurve.point(Umm(b)).0).length()
                    <= POINT_ROUNDING
            );
            for pair in leaves.windows(2) {
                assert!((pair[0].domain.1 - pair[1].domain.0).abs() <= POINT_ROUNDING);
            }
        }
    }

    #[test]
    fn piece_trims_supported_curves_keeping_edge_parameter_frame() {
        const POINT_ROUNDING: f64 = 1e-12;
        const ORIGIN: f64 = 12.5;
        let placed = golf_spaces::Rigid::new(Isometry::<2>::new(Vector2::new(3., -4.), 0.4))
            .expect("finite placement");

        // Line, Circle, Ellipse, Polyline, and open/closed NURBS all preserve edge parameters.
        let line = Pcurve::at_origin(
            Curve::Line(crate::geometry::Line::new(6.).expect("line")),
            placed,
            ORIGIN,
        )
        .expect("shifted line");
        let circle = Pcurve::at_origin(
            Curve::Circle(crate::geometry::Circle::new(2., 5.).expect("circle")),
            placed,
            ORIGIN,
        )
        .expect("shifted circle");
        let ellipse = Pcurve::at_origin(
            Curve::Ellipse(crate::geometry::Ellipse::new(3., 2., 0.2, 5.).expect("ellipse")),
            placed,
            ORIGIN,
        )
        .expect("shifted ellipse");
        let poly = Pcurve::at_origin(
            Curve::Polyline(
                crate::geometry::Polyline::new(vec![
                    Vector2::new(0., 0.),
                    Vector2::new(2., 0.),
                    Vector2::new(2., 4.),
                ])
                .expect("polyline"),
            ),
            placed,
            ORIGIN,
        )
        .expect("shifted polyline");
        let knots = crate::nurbs::KnotVector::new(vec![0., 0., 0., 6., 6., 6.], 2, false)
            .expect("quadratic knots");
        let nurbs = Pcurve::at_origin(
            Curve::Nurbs(
                crate::geometry::NurbsCurve::new(
                    crate::nurbs::Spline::new(
                        knots,
                        vec![
                            Vector2::new(0., 0.),
                            Vector2::new(3., 2.),
                            Vector2::new(6., 0.),
                        ],
                        None,
                    )
                    .expect("nurbs"),
                )
                .expect("valid nurbs"),
            ),
            placed,
            ORIGIN,
        )
        .expect("shifted nurbs");

        let (a, b) = (ORIGIN + 1.25, ORIGIN + 4.75);
        for parent in [&line, &circle, &ellipse, &poly, &nurbs] {
            let cut = parent.piece(a, b).expect("supported piece");
            assert_eq!(cut.origin(), a);
            assert_eq!(cut.domain(), (Umm(a), Umm(b)));
            for k in 0..=8 {
                let u = Umm(a + (b - a) * k as f64 / 8.);
                assert!(
                    (cut.point(u).0 - parent.point(u).0).length() <= POINT_ROUNDING,
                    "u={u:?}"
                );
            }
        }

        // Closed NURBS: non-wrapping slice succeeds; wrapping past domain returns ParameterRange.
        let closed_knots =
            crate::nurbs::KnotVector::new(vec![-1., 0., 1., 2., 3., 4., 5.], 1, true)
                .expect("closed knots");
        let closed_nurbs = Pcurve::at_origin(
            Curve::Nurbs(
                crate::geometry::NurbsCurve::new(
                    crate::nurbs::Spline::new(
                        closed_knots,
                        vec![
                            Vector2::new(0., 0.),
                            Vector2::new(1., 0.),
                            Vector2::new(1., 1.),
                            Vector2::new(0., 1.),
                            Vector2::new(0., 0.),
                        ],
                        None,
                    )
                    .expect("closed nurbs"),
                )
                .expect("valid closed nurbs"),
            ),
            placed,
            ORIGIN,
        )
        .expect("shifted closed nurbs");
        let closed_full = closed_nurbs
            .piece(ORIGIN, ORIGIN + 4.)
            .expect("full-period closed nurbs slice");
        assert_eq!(closed_full.domain(), (Umm(ORIGIN), Umm(ORIGIN + 4.)));
        assert_eq!(closed_full.curve().period(), Some(4.));
        assert!(closed_full.defined_over((Umm(ORIGIN + 4.), Umm(ORIGIN + 5.))));
        let closed_cut = closed_nurbs
            .piece(ORIGIN + 0.5, ORIGIN + 2.5)
            .expect("non-wrapping closed nurbs slice");
        assert_eq!(closed_cut.domain(), (Umm(ORIGIN + 0.5), Umm(ORIGIN + 2.5)));
        assert_eq!(closed_cut.curve().period(), None);
        for k in 0..=8 {
            let u = Umm(ORIGIN + 0.5 + 2.0 * k as f64 / 8.);
            assert!((closed_cut.point(u).0 - closed_nurbs.point(u).0).length() <= POINT_ROUNDING);
        }
        assert!(matches!(
            closed_nurbs.piece(ORIGIN + 3.5, ORIGIN + 4.5),
            Err(GeometryError::ParameterRange { .. })
        ));

        // Self-revisiting polyline A -> B -> A -> C keeps its interior visit to A.
        let revisit = Pcurve::new(
            Curve::Polyline(
                crate::geometry::Polyline::new(vec![
                    Vector2::new(0., 0.),
                    Vector2::new(1., 0.),
                    Vector2::new(0., 0.),
                    Vector2::new(0., 1.),
                ])
                .expect("revisiting polyline"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let revisit_cut = revisit.piece(0., 3.).expect("full revisit slice");
        assert_eq!(revisit_cut.domain(), (Umm(0.), Umm(3.)));
        assert!((revisit_cut.point(Umm(2.)).0 - Vector2::new(0., 0.)).length() <= POINT_ROUNDING);
        assert!((revisit_cut.point(Umm(1.)).0 - Vector2::new(1., 0.)).length() <= POINT_ROUNDING);

        // At origin = 1e6, lines accept edge-frame slack while preserving `[near_lo, near_hi]`,
        // whereas polylines and NURBS reject out-of-domain endpoints rather than shifting origin.
        const FAR_ORIGIN: f64 = 1e6;
        let far_line = Pcurve::at_origin(
            Curve::Line(crate::geometry::Line::new(1.).expect("unit line")),
            golf_spaces::Rigid::IDENTITY,
            FAR_ORIGIN,
        )
        .expect("far line");
        let slack = rounding::of(FAR_ORIGIN + 1.);
        let near_lo = FAR_ORIGIN - 0.5 * slack;
        let near_hi = FAR_ORIGIN + 1. + 0.5 * slack;
        assert!(far_line.within_domain((Umm(near_lo), Umm(near_hi))));
        let far_cut = far_line
            .piece(near_lo, near_hi)
            .expect("edge-frame slack accepted on line at 1e6");
        assert_eq!(far_cut.origin(), near_lo);
        assert_eq!(far_cut.domain().1.0, near_lo + (near_hi - near_lo));
        assert!(matches!(
            far_line.piece(FAR_ORIGIN - 2. * slack, FAR_ORIGIN + 0.5),
            Err(GeometryError::ParameterRange { .. })
        ));
        let far_poly = Pcurve::at_origin(
            Curve::Polyline(
                crate::geometry::Polyline::new(vec![Vector2::new(0., 0.), Vector2::new(1., 0.)])
                    .expect("unit polyline"),
            ),
            golf_spaces::Rigid::IDENTITY,
            FAR_ORIGIN,
        )
        .expect("far polyline");
        assert!(matches!(
            far_poly.piece(near_lo, FAR_ORIGIN + 0.5),
            Err(GeometryError::ParameterRange { .. })
        ));
        let far_poly_exact = far_poly
            .piece(FAR_ORIGIN, FAR_ORIGIN + 1.)
            .expect("exact polyline bounds succeed");
        assert_eq!(
            far_poly_exact.domain(),
            (Umm(FAR_ORIGIN), Umm(FAR_ORIGIN + 1.))
        );

        // Large negative origin trimmed to a small positive interval preserves exact `[0, 1e-4]`
        // without cancellation in `local_from + len - local_from`, while a trim whose `from + len`
        // cannot represent `to` in binary64 is rejected.
        const SMALL_HI: f64 = 1e-4;
        let neg_line = Pcurve::at_origin(
            Curve::Line(crate::geometry::Line::new(2. * FAR_ORIGIN).expect("long line")),
            golf_spaces::Rigid::IDENTITY,
            -FAR_ORIGIN,
        )
        .expect("large negative origin line");
        let small_cut = neg_line
            .piece(0., SMALL_HI)
            .expect("small positive slice near zero preserves exact length");
        assert_eq!(small_cut.domain(), (Umm(0.), Umm(SMALL_HI)));
        assert_eq!(small_cut.point(Umm(0.)), neg_line.point(Umm(0.)));
        assert_eq!(
            small_cut.point(Umm(SMALL_HI)),
            neg_line.point(Umm(SMALL_HI))
        );
        assert!(matches!(
            neg_line.piece(-FAR_ORIGIN, SMALL_HI),
            Err(GeometryError::ParameterRange { .. })
        ));

        // Diagonal polyline interior slice preserves exact domain and interior corner despite
        // 1-2 ULP `hypot` segment-sum rounding.
        let diag_poly = Pcurve::new(
            Curve::Polyline(
                crate::geometry::Polyline::new(vec![
                    Vector2::new(0., 0.),
                    Vector2::new(1., 1.),
                    Vector2::new(2., 0.),
                ])
                .expect("diagonal polyline"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let diag_slice = diag_poly
            .piece(1.1, 2.47)
            .expect("diagonal polyline interior slice succeeds");
        assert_eq!(diag_slice.domain(), (Umm(1.1), Umm(2.47)));
        let diag_corner = 2.0_f64.sqrt();
        assert_eq!(
            diag_slice.point(Umm(diag_corner)),
            diag_poly.point(Umm(diag_corner))
        );

        // Strictly interior polyline corner within rounding of 1e6 is preserved with exact domain,
        // and a one-segment translated polyline matches the line representability contract.
        const CORNER_H: f64 = 1. / (1_u64 << 21) as f64;
        let corner_poly = Pcurve::new(
            Curve::Polyline(
                crate::geometry::Polyline::new(vec![
                    Vector2::new(0., 0.),
                    Vector2::new(FAR_ORIGIN, 0.),
                    Vector2::new(FAR_ORIGIN, 1.),
                ])
                .expect("corner polyline"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let corner_slice = corner_poly
            .piece(FAR_ORIGIN - CORNER_H, FAR_ORIGIN + CORNER_H)
            .expect("corner polyline slice preserves exact corner and domain");
        assert_eq!(
            corner_slice.domain(),
            (Umm(FAR_ORIGIN - CORNER_H), Umm(FAR_ORIGIN + CORNER_H))
        );
        assert_eq!(
            corner_slice.point(Umm(FAR_ORIGIN)),
            UVmm::new(FAR_ORIGIN, 0.)
        );
        let neg_poly = Pcurve::at_origin(
            Curve::Polyline(
                crate::geometry::Polyline::new(vec![
                    Vector2::new(0., 0.),
                    Vector2::new(2. * FAR_ORIGIN, 0.),
                ])
                .expect("long polyline"),
            ),
            golf_spaces::Rigid::IDENTITY,
            -FAR_ORIGIN,
        )
        .expect("neg origin polyline");
        assert_eq!(
            neg_poly
                .piece(0., SMALL_HI)
                .expect("in-range polyline slice near zero")
                .domain(),
            (Umm(0.), Umm(SMALL_HI))
        );
        assert!(matches!(
            neg_poly.piece(-FAR_ORIGIN, SMALL_HI),
            Err(GeometryError::ParameterRange { .. })
        ));

        // Negative-origin NURBS slice reparameterizes onto `[0, len]` for exact domain equality.
        let neg_knots = crate::nurbs::KnotVector::new(vec![0., 0., 200., 200.], 1, false)
            .expect("neg nurbs knots");
        let neg_nurbs = Pcurve::at_origin(
            Curve::Nurbs(
                crate::geometry::NurbsCurve::new(
                    crate::nurbs::Spline::new(
                        neg_knots,
                        vec![Vector2::new(0., 0.), Vector2::new(200., 0.)],
                        None,
                    )
                    .expect("neg nurbs"),
                )
                .expect("valid neg nurbs"),
            ),
            golf_spaces::Rigid::IDENTITY,
            -100.,
        )
        .expect("negative origin nurbs");
        let nurbs_slice = neg_nurbs
            .piece(0., 0.1)
            .expect("negative origin nurbs slice preserves exact domain");
        assert_eq!(nurbs_slice.domain(), (Umm(0.), Umm(0.1)));

        // Unsupported kinds return UnsupportedCurve; reversed/out-of-domain return ParameterRange.
        let sin = Pcurve::new(
            Curve::Sinusoid(
                crate::geometry::Sinusoid::new(Vector2::X, Vector2::Y, Vector2::ZERO, 1., 4.)
                    .expect("sin"),
            ),
            placed,
        );
        assert!(matches!(
            sin.piece(1., 3.),
            Err(GeometryError::UnsupportedCurve)
        ));
        assert!(matches!(
            line.piece(b, a),
            Err(GeometryError::ParameterRange { .. })
        ));
        assert!(matches!(
            line.piece(ORIGIN - 1., ORIGIN + 1.),
            Err(GeometryError::ParameterRange { .. })
        ));
    }

    #[test]
    fn the_reach_of_a_nurbs_closes_on_its_points_not_its_control_points() {
        /// How far past the curve's reach the bound may be: the halved pieces' control points are
        /// within about a ten-thousandth of the curve.
        const CLOSE: f64 = 1e-3;
        // y = 42 t (1 - t), at most 10.5 at the middle, under control points at 14; moved up 1.
        let arch = crate::nurbs::Spline::bezier(vec![
            Vector2::new(-10., 0.),
            Vector2::new(-10., 14.),
            Vector2::new(10., 14.),
            Vector2::new(10., 0.),
        ])
        .expect("a cubic");
        let pcurve = Pcurve::new(
            Curve::Nurbs(crate::geometry::NurbsCurve::new(arch).expect("zero start parameter")),
            golf_spaces::Rigid::new(Isometry::<2>::translation(0., 1.)).expect("valid rigid"),
        );
        let reach = pcurve.reach_along(1).expect("a finite reach");
        assert!((11.5..=11.5 + CLOSE).contains(&reach), "{reach}");
    }

    #[test]
    fn a_full_turn_uses_the_period_for_rounding() {
        let period = 1000.;
        assert!(check_parameter_range(1., Some(period), (Umm(0.), Umm(period + 5e-10))).is_ok());
        assert!(check_parameter_range(1., Some(period), (Umm(0.), Umm(period + 2e-9))).is_err());
    }

    #[test]
    fn shifted_range_ends_must_be_distinguishable() {
        let start = 1e9;
        assert!(check_parameter_range(1., Some(1.), (Umm(start), Umm(start + 0.0005))).is_err());
        assert!(check_parameter_range(1., Some(1.), (Umm(start), Umm(start + 0.002))).is_ok());
    }

    #[test]
    fn a_range_far_from_zero_is_no_longer_than_one_turn() {
        // At 1e12 a parameter's rounding is 1; each width below is exact.
        let start = 1e12;
        let turn = |period: f64, width: f64| {
            check_parameter_range(period, Some(period), (Umm(start), Umm(start + width)))
        };
        assert!(turn(2., 2.).is_ok());
        assert!(turn(2., 1.5).is_ok());
        assert!(turn(2., 2.5).is_err());
        assert!(turn(0.25, 4.5 * 0.25).is_err());
    }
}
