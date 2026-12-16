/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Edge curves as curves of their own, and their pcurves on other faces.

use std::borrow::Cow;

use golf_core::geometry::Curve;
use golf_core::geometry::FitOptions;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::ProjectError;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::SpaceCurveRef;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_spaces::MeshTolerance;
use golf_spaces::rounding;

use crate::OpError;

/// The most, in radians, an edge's tangent turns between the points at which it is compared with
/// another edge.
const COMPARE_TURN: f64 = 0.1;
/// Minimum requested error for numerically fitted intersection pcurves, in millimetres.
const MIN_PCURVE_TOLERANCE: f64 = 1e-8;

/// How far an edge's curve and a face's surface may be from where they are: the edge's tolerance
/// and the face's.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Uncertainty {
    pub curve: f64,
    pub surface: f64,
}

/// The pcurve of `curve` on `surface`, sharing the curve's `u`, and how far it was found from the
/// curve: its own where it is built on that surface, with no error, otherwise fitted within
/// `tolerance`, or within the `uncertainty` of the curve and surface where that is larger, the
/// error the larger of the fit's and the curve's gap from the surface, plus how far a free copy of
/// a curve built on another surface was found from it.
pub(crate) fn pcurve_on<'a, 's>(
    surface: impl Into<golf_core::geometry::PlacedOwnerRef<'s, Surface>>,
    curve: impl Into<golf_core::geometry::SpaceCurveRef<'a>>,
    tolerance: f64,
    uncertainty: Uncertainty,
) -> Result<(Pcurve, f64), OpError> {
    fit_pcurve_impl(surface.into(), curve.into(), None, tolerance, uncertainty)
}

/// [`pcurve_on`] over `range` of `curve`, measuring fit error and gap strictly over `range`.
pub(crate) fn pcurve_over<'a, 's>(
    surface: impl Into<golf_core::geometry::PlacedOwnerRef<'s, Surface>>,
    curve: impl Into<golf_core::geometry::SpaceCurveRef<'a>>,
    range: (Umm, Umm),
    tolerance: f64,
    uncertainty: Uncertainty,
) -> Result<(Pcurve, f64), OpError> {
    fit_pcurve_impl(
        surface.into(),
        curve.into(),
        Some(range),
        tolerance,
        uncertainty,
    )
}

fn fit_pcurve_impl<'a, 's>(
    surface: golf_core::geometry::PlacedOwnerRef<'s, Surface>,
    curve: golf_core::geometry::SpaceCurveRef<'a>,
    range: Option<(Umm, Umm)>,
    tolerance: f64,
    uncertainty: Uncertainty,
) -> Result<(Pcurve, f64), OpError> {
    if let golf_core::geometry::SpaceCurveRef::OnSurface {
        surface: own,
        pcurve,
        ..
    } = curve
        && own.same_geometry(&surface)
    {
        return Ok((pcurve.clone(), 0.));
    }
    let tolerance = tolerance.max(MIN_PCURVE_TOLERANCE);
    fn unfitted<E>(_: E) -> OpError {
        OpError::Unsupported("a pcurve that does not fit")
    }
    let (geometry, isometry, copied, fit_range, shift_origin) = match curve.as_free() {
        Some((geometry, isometry)) => (geometry, isometry, 0., range, None),
        None => {
            let approx_range = match range {
                Some(r) => {
                    golf_core::geometry::check_parameter_range(curve.span(), curve.period(), r)
                        .map_err(unfitted)?;
                    r
                }
                None => (Umm(0.), Umm(curve.span())),
            };
            let approx =
                NurbsCurve::approximate(|u| curve.point(u), approx_range, COPY_SHARE * tolerance)
                    .map_err(unfitted)?;
            (
                Cow::Owned(Curve::Nurbs(approx.curve)),
                golf_spaces::Rigid::new(approx.isometry).map_err(unfitted)?,
                approx.error,
                range.map(|(a, b)| (Umm(0.), Umm(b.0 - a.0))),
                range.map(|(a, _)| a.0),
            )
        }
    };
    let view = golf_core::geometry::Placed::borrowing(geometry.as_ref(), isometry);
    let options = FitOptions {
        tolerance: tolerance - copied,
        curve_tolerance: uncertainty.curve,
        surface_tolerance: uncertainty.surface,
        keep_best: true,
        ..FitOptions::default()
    };
    let fitted = match fit_range {
        None => {
            golf_core::geometry::fit_pcurve(surface.geometry, &surface.isometry, view, &options)
                .map_err(unfitted)?
        }
        Some(r) => golf_core::geometry::fit_pcurve_range(
            surface.geometry,
            &surface.isometry,
            view,
            r,
            &options,
        )
        .map_err(unfitted)?,
    };
    let error = fitted.error.max(fitted.gap) + copied;
    let pcurve = match shift_origin {
        Some(origin) => Pcurve::at_origin(
            fitted.pcurve.curve().clone(),
            fitted.pcurve.isometry(),
            origin,
        )
        .map_err(unfitted)?,
        None => fitted.toleranced(options.tolerance).value,
    };
    Ok((pcurve, error))
}

/// Whether `pcurve` is valid over `range` of `curve`: either `range` lies within its stored
/// domain, or both `pcurve` and `curve` share a full period over which `pcurve` was validated.
pub(crate) fn pcurve_covers_edge(
    pcurve: &Pcurve,
    curve: SpaceCurveRef<'_>,
    range: (Umm, Umm),
) -> bool {
    if pcurve.within_domain(range) {
        return true;
    }
    let (Umm(dom_lo), Umm(dom_hi)) = pcurve.domain();
    matches!(
        (pcurve.curve().period(), curve.period()),
        (Some(pp), Some(cp))
            if pp == cp
                && golf_spaces::rounding::is_whole_period(dom_lo, dom_hi, pp)
                && pcurve.defined_over(range)
    )
}

/// The share of a pcurve's tolerance the free copy of its curve may take.
const COPY_SHARE: f64 = 0.5;

/// A curve and its range on it.
pub(crate) type Span<'a> = (SpaceCurveRef<'a>, (Umm, Umm));

/// The furthest either curve is from the other over its range, measured at points between which
/// its tangent turns at most [`COMPARE_TURN`], and halfway between them, to the nearest point of
/// the other within its range. `None` where a point does not project.
pub(crate) fn apart(ours: Span, theirs: Span) -> Option<f64> {
    let one_way = |(curve, range): &Span, (other, (from, to)): &Span| {
        let need = rounding::of(rounding::range_size(from.0, to.0));
        let plan = curve
            .plan(*range, &MeshTolerance::new(0., COMPARE_TURN))
            .value;
        let halves = plan.windows(2).map(|w| 0.5 * (w[0] + w[1]));
        plan.iter()
            .copied()
            .chain(halves)
            .map(|t| {
                let p = curve.point(Umm(t));
                let request = ProjectionRequest::Parameter(need);
                // A point every parameter is equally near, as a circle's centre, is as far from
                // each, so the middle of the range serves.
                let u = match other.project_for_or(&p, None, request) {
                    Err(ProjectError::Ambiguous) => {
                        other.project_for_or(&p, Some(Umm(0.5 * (from.0 + to.0))), request)
                    }
                    found => found,
                }
                .ok()?
                .0;
                let near = |u: f64| (other.point(Umm(u.clamp(from.0, to.0))) - p).length();
                // On a curve with a period the nearest point may be a period away from the range.
                Some(match other.period() {
                    Some(period) => {
                        let u = from.0 + (u - from.0).rem_euclid(period);
                        near(u).min(near(u - period))
                    }
                    None => near(u),
                })
            })
            .try_fold(0f64, |most, d| Some(most.max(d?)))
    };
    Some(one_way(&ours, &theirs)?.max(one_way(&theirs, &ours)?))
}

pub(crate) enum EdgeAgreement {
    Within(f64),
    Apart,
    Unresolved,
    Estimated,
}

/// A spline over the trim in traversal order. Its normalized parameter need only
/// traverse the edge once. A rational arc has a different speed from its circle.
fn spline_trim(
    curve: SpaceCurveRef<'_>,
    from: f64,
    to: f64,
) -> Option<golf_core::nurbs::Spline<golf_spaces::Vector3>> {
    use golf_core::nurbs::Spline as Net;
    use golf_spaces::Vector3;
    use golf_spaces::real;
    fn restrict<V: golf_spaces::Coords>(net: &Net<V>, from: f64, to: f64) -> Option<Net<V>> {
        let (lo, hi) = (from.min(to), from.max(to));
        let cut = if net.domain() == (lo, hi) {
            net.clone()
        } else {
            net.segment(lo, hi).ok()?
        };
        let ordered = if from > to { cut.reversed() } else { cut };
        ordered.reparameterized(0., 1.).ok()
    }
    fn placed<V: golf_spaces::Coords>(
        net: Net<V>,
        lift: impl Fn(V) -> Vector3,
    ) -> Option<Net<Vector3>> {
        Net::from_homogeneous(
            net.knots().clone(),
            net.homogeneous()
                .iter()
                .map(|h| golf_core::nurbs::Homogeneous::new(lift(h.point()), h.weight))
                .collect(),
        )
        .ok()
    }
    fn arc<V: golf_spaces::Coords>(
        c: &golf_core::geometry::Circle,
        from: f64,
        to: f64,
        x: V,
        y: V,
    ) -> Option<Net<V>> {
        let scale = c.arc().signum() / c.radius();
        if (to - from).abs() > core::f64::consts::TAU * c.radius() {
            return None;
        }
        Net::arc(
            x * 0.,
            [x * c.radius(), y * c.radius()],
            from * scale,
            to * scale,
            false,
        )
        .ok()?
        .reparameterized(0., 1.)
        .ok()
    }
    let flat = |profile: &Curve<golf_spaces::Point2>, a, b| match profile {
        Curve::Nurbs(n) => restrict(n.spline(), a, b),
        Curve::Circle(c) => arc(c, a, b, golf_spaces::Point2::X, golf_spaces::Point2::Y),
        _ => None,
    };
    match curve {
        SpaceCurveRef::Free(c) => {
            let net = match c.as_geometry() {
                Curve::Nurbs(n) => restrict(n.spline(), from, to)?,
                Curve::Circle(n) => arc(n, from, to, Vector3::X, Vector3::Y)?,
                _ => return None,
            };
            placed(net, |p| c.isometry * p)
        }
        SpaceCurveRef::OnSurface {
            surface, pcurve, ..
        } => {
            if matches!(*surface.as_geometry(), Surface::Plane(_)) {
                let net = flat(pcurve.curve(), from - pcurve.origin(), to - pcurve.origin())?;
                return placed(net, |p| {
                    surface.isometry * (pcurve.isometry() * p).extend(0.)
                });
            }
            if !matches!(pcurve.curve(), Curve::Line(_)) {
                return None;
            }
            let a = pcurve.point(Umm(from)).0;
            let b = pcurve.point(Umm(to)).0;
            match surface.as_geometry() {
                Surface::Nurbs(s) => {
                    let n = s.spline();
                    let (lo, hi) = n.domain();
                    let axis = (0..2).find(|&k| {
                        a[k] == b[k]
                            || (s.periods()[k].is_none()
                                && a[k].clamp(lo[k], hi[k]) == b[k].clamp(lo[k], hi[k]))
                    })?;
                    let net = if axis == 0 {
                        n.isocurve_u(a.x)
                    } else {
                        n.isocurve_v(a.y)
                    };
                    let net = restrict(&net, a[1 - axis], b[1 - axis])?;
                    placed(net, |p| surface.isometry * p)
                }
                Surface::Extrusion(s) if a.y == b.y => placed(flat(s.section(), a.x, b.x)?, |p| {
                    surface.isometry * (s.placed() * p).extend(a.y)
                }),
                Surface::Revolution(s) if a.x == b.x => {
                    let (sin, cos) = real::sin_cos(a.x / s.u_scale());
                    placed(flat(s.profile(), a.y, b.y)?, |p| {
                        let p = s.placed() * p;
                        surface.isometry * Vector3::new(p.x * cos, p.x * sin, p.y)
                    })
                }
                _ => None,
            }
        }
    }
}

/// A common positive rational basis makes the pointwise difference a convex
/// combination of control-point differences, even on a highly curved seam. Where the weights
/// differ, as the same arc's weights computed two ways may, each point's share of a point of `b`
/// is within a factor `spread` (the largest ratio of the two weights over the smallest) of its
/// share of the point of `a`, so the shares differ by at most `spread - 1` in all, each difference
/// moving `a`'s point by at most its control points' distance from the first. The gap also allows
/// for the rounding of points of the size of the control points.
fn spline_gap(curves: [SpaceCurveRef<'_>; 2], ranges: [(f64, f64); 2]) -> Option<f64> {
    let a = spline_trim(curves[0], ranges[0].0, ranges[0].1)?;
    let b = spline_trim(curves[1], ranges[1].0, ranges[1].1)?;
    if a.knots() != b.knots() {
        return None;
    }
    let (a, b) = (a.homogeneous(), b.homogeneous());
    let ratios = a
        .iter()
        .zip(b)
        .map(|(p, q)| (p.weight > 0. && q.weight > 0.).then(|| q.weight / p.weight))
        .collect::<Option<Vec<_>>>()?;
    let least = ratios.iter().copied().fold(f64::INFINITY, f64::min);
    let most = ratios.iter().copied().fold(0_f64, f64::max);
    let first = a.first()?.point();
    let reach = a
        .iter()
        .map(|p| p.point().distance(first))
        .fold(0_f64, f64::max);
    let moved = a
        .iter()
        .zip(b)
        .map(|(p, q)| p.point().distance(q.point()))
        .fold(0_f64, f64::max);
    let size = rounding::size_of(a.iter().chain(b).map(|p| p.point()));
    Some(rounding::with_gap(
        moved + (most / least - 1.) * reach,
        size,
    ))
}

/// Straight UV trims on single bilinear patches are quadratic in a common, normalized
/// traversal parameter. Split at clamped domain ends before bounding the difference by
/// the convex hull of its three Bézier control vectors.
fn bilinear_gap(curves: [SpaceCurveRef<'_>; 2], ranges: [(f64, f64); 2]) -> Option<f64> {
    let mut breaks = vec![0., 1.];
    for (curve, (from, to)) in curves.iter().zip(ranges) {
        let SpaceCurveRef::OnSurface {
            surface, pcurve, ..
        } = curve
        else {
            return None;
        };
        let Surface::Nurbs(ref surface) = *surface.as_geometry() else {
            return None;
        };
        let net = surface.spline();
        if !matches!(pcurve.curve(), golf_core::geometry::Curve::Line(_))
            || net.is_rational()
            || net.counts() != (2, 2)
            || [net.u_knots(), net.v_knots()]
                .iter()
                .any(|k| k.degree() != 1 || k.is_closed())
        {
            return None;
        }
        let (lo, hi) = net.domain();
        let a = pcurve.point(Umm(from)).0;
        let b = pcurve.point(Umm(to)).0;
        for axis in 0..2 {
            for end in [lo[axis], hi[axis]] {
                let t = (end - a[axis]) / (b[axis] - a[axis]);
                if t > 0. && t < 1. {
                    breaks.push(t);
                }
            }
        }
    }
    breaks.sort_by(f64::total_cmp);
    let difference = |t: f64| {
        let point = |i: usize| {
            let (a, b) = ranges[i];
            curves[i].point(Umm((b - a).mul_add(t, a)))
        };
        point(0) - point(1)
    };
    Some(breaks.windows(2).fold(0_f64, |bound, pair| {
        let a = difference(pair[0]);
        let b = difference(pair[1]);
        let middle = difference((pair[0] + pair[1]) * 0.5) * 2. - (a + b) * 0.5;
        bound.max(a.length()).max(middle.length()).max(b.length())
    }))
}

/// Compares ordered trims. Each accepted pair covers both traces in their traversal order.
pub(crate) fn agreement(
    a: &crate::assemble::Run,
    b: &crate::assemble::Run,
    reversed: bool,
    tolerance: f64,
) -> EdgeAgreement {
    use EdgeAgreement::*;
    use golf_core::geometry::meet::Ranged;
    use golf_core::geometry::meet::Track;
    use golf_spaces::Point3;
    use golf_spaces::real;
    use golf_spaces::segment_distance;
    let ar = (a.from, a.to);
    let br = if reversed {
        (b.to, b.from)
    } else {
        (b.from, b.to)
    };
    if ar == br && a.curve.same_curve(&b.curve) {
        return Within(0.);
    }
    let curves = [a.curve.borrowed(), b.curve.borrowed()];
    let endpoint_gap = a
        .start()
        .distance(b.curve.point(Umm(br.0)))
        .max(a.end().distance(b.curve.point(Umm(br.1))));
    if endpoint_gap > tolerance {
        return Apart;
    }
    let waves = |i: usize, (lo, hi): (f64, f64)| {
        let (s, placement) = curves[i].sinusoid()?;
        let span = hi - lo;
        let (sin, cos) = real::sin_cos(s.omega() * (lo - curves[i].origin()));
        let frequency = s.omega() * span;
        Some((
            frequency.abs(),
            placement.transform_point(s.d() * (lo - curves[i].origin())),
            placement.transform_vector(s.d() * span),
            placement.transform_vector(s.a() * cos + s.b() * sin),
            placement.transform_vector((s.b() * cos - s.a() * sin) * frequency.signum()),
        ))
    };
    if let (Some((fa, ca, da, xa, ya)), Some((fb, cb, db, xb, yb))) = (waves(0, ar), waves(1, br)) {
        if fa == 0. && fb == 0. {
            return Within(endpoint_gap);
        }
        // Compare coefficients after placing each start at phase zero. The angular drift
        // contributes at most the drift times the maximum derivative by phase.
        let gap = (ca - cb).length().max((ca - cb + da - db).length())
            + (xa - xb).length()
            + (ya - yb).length()
            + (fa - fb).abs() * (xb.length() + yb.length());
        if (fa - fb).abs() >= core::f64::consts::TAU {
            return Unresolved;
        }
        if gap <= tolerance {
            return Within(gap.max(endpoint_gap));
        }
    }
    // A planar lifted spline can supply a proven free form even when its raised track
    // has only estimated leaves.
    let free = curves.each_ref().map(|c| c.as_free());
    let tracks: [_; 2] = std::array::from_fn(|i| match &free[i] {
        Some((curve, placement)) => SpaceCurveRef::Free(golf_core::geometry::Placed::borrowing(
            curve.as_ref(),
            *placement,
        )),
        None => curves[i],
    });
    const MAX_PAIRS: usize = 128;
    let mut work = vec![(ar, br)];
    let mut gap = endpoint_gap;
    for iteration in 0..MAX_PAIRS {
        let Some((ra, rb)) = work.pop() else {
            return Within(gap);
        };
        let ranges = [ra, rb];
        let ranged = [Ranged::new(&tracks[0], ra), Ranged::new(&tracks[1], rb)];
        let (Some(la), Some(lb)) = (ranged[0].proven_leaves(), ranged[1].proven_leaves()) else {
            return match bilinear_gap(curves, [ar, br]).or_else(|| spline_gap(curves, [ar, br])) {
                Some(bound) if bound <= tolerance => Within(bound.max(endpoint_gap)),
                _ => Estimated,
            };
        };
        let ends: [[Point3; 2]; 2] =
            std::array::from_fn(|i| [tracks[i].at(ranges[i].0), tracks[i].at(ranges[i].1)]);
        let sag = |i: usize, leaves: &[golf_core::nurbs::ChordLeaf<Point3>]| {
            let chord = ends[i];
            let dir = (chord[1] - chord[0]).try_normalize()? * (ranges[i].1 - ranges[i].0).signum();
            let mut sag = 0_f64;
            for leaf in leaves {
                if leaf.bounds.spread >= core::f64::consts::FRAC_PI_2
                    || dir.dot(leaf.bounds.heading) <= real::sin(leaf.bounds.spread)
                {
                    return None;
                }
                let offset = leaf
                    .ends
                    .iter()
                    .map(|&p| segment_distance(&chord, p))
                    .fold(0., f64::max);
                sag = sag.max(offset + leaf.bounds.sag);
            }
            Some(sag)
        };
        if let (Some(sa), Some(sb)) = (sag(0, la), sag(1, lb)) {
            let bound = sa
                + sb
                + ends[0][0]
                    .distance(ends[1][0])
                    .max(ends[0][1].distance(ends[1][1]));
            if bound <= tolerance {
                gap = gap.max(bound);
                continue;
            }
        }
        if iteration == 0
            && let Some(bound) = spline_gap(curves, [ar, br])
            && bound <= tolerance
        {
            return Within(bound.max(endpoint_gap));
        }
        // A distant candidate projection is inconclusive. Reject only if all chord
        // enclosures exclude this point.
        let mid = ra.0 + (ra.1 - ra.0) / 2.;
        let p = tracks[0].at(mid);
        if lb
            .iter()
            .all(|l| segment_distance(&l.ends, p) > tolerance + l.bounds.sag)
        {
            return Apart;
        }
        let other = ranged[1].nearest(p);
        if other.distance > tolerance
            || mid == ra.0
            || mid == ra.1
            || other.u <= rb.0.min(rb.1)
            || other.u >= rb.0.max(rb.1)
        {
            return Unresolved;
        }
        work.extend([
            ((mid, ra.1), (other.u, rb.1)),
            ((ra.0, mid), (rb.0, other.u)),
        ]);
    }
    Unresolved
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Sphere;
    use golf_core::geometry::isometry_from_axes;
    use golf_spaces::Isometry3;
    use golf_spaces::Vector3;
    use golf_spaces::real;

    use super::*;

    #[test]
    fn a_rational_quarter_arc_and_a_circle_have_the_same_trim() {
        let angle = std::f64::consts::FRAC_PI_2;
        let net = golf_core::nurbs::Spline::arc(
            Vector3::ZERO,
            [Vector3::X, Vector3::Y],
            0.,
            angle,
            false,
        )
        .expect("quarter arc");
        let run = |curve, to| crate::assemble::Run {
            curve: Arc::new(SpaceCurve::free(curve, golf_spaces::Rigid::IDENTITY)),
            from: 0.,
            to,
            pcurve: None,
            source: None,
        };
        let a = run(Curve::Nurbs(NurbsCurve::new(net).expect("unit domain")), 1.);
        let b = run(Curve::Circle(Circle::full(1.).expect("circle")), angle);
        assert!(matches!(
            agreement(&a, &b, false, 1e-7),
            EdgeAgreement::Within(_)
        ));
        assert!(matches!(
            agreement(&b, &a, false, 1e-7),
            EdgeAgreement::Within(_)
        ));
    }

    #[test]
    fn the_gap_between_two_copies_of_a_spline_allows_for_rounding() {
        // A quarter arc of radius 15 about (1000, 0, 0): its largest coordinate is 1015.
        let net = golf_core::nurbs::Spline::arc(
            Vector3::X * 1000.,
            [Vector3::X * 15., Vector3::Y * 15.],
            0.,
            std::f64::consts::FRAC_PI_2,
            false,
        )
        .expect("an arc");
        let copy = || {
            SpaceCurve::free(
                Curve::Nurbs(NurbsCurve::new(net.clone()).expect("unit domain")),
                golf_spaces::Rigid::IDENTITY,
            )
        };
        let (a, b) = (copy(), copy());
        let gap = spline_gap([a.borrowed(), b.borrowed()], [(0., 1.); 2]).expect("a gap");
        assert_eq!(gap, rounding::of(1015.));
    }

    #[test]
    fn a_rational_arc_whose_weight_differs_by_rounding_has_the_trim_of_its_circle() {
        // An arc of radius 15 over 3π / 8, as a turned corner sweeps, its middle weight one unit
        // in the last place from the one its circle gives.
        let (radius, angle) = (15., 0.375 * std::f64::consts::PI);
        let net = golf_core::nurbs::Spline::arc(
            Vector3::ZERO,
            [Vector3::X * radius, Vector3::Y * radius],
            0.,
            angle,
            false,
        )
        .expect("an arc");
        let mut points = net.homogeneous().to_vec();
        points[1].weight = points[1].weight.next_up();
        let net = golf_core::nurbs::Spline::from_homogeneous(net.knots().clone(), points)
            .expect("positive weights");
        let run = |curve, to| crate::assemble::Run {
            curve: Arc::new(SpaceCurve::free(curve, golf_spaces::Rigid::IDENTITY)),
            from: 0.,
            to,
            pcurve: None,
            source: None,
        };
        let a = run(Curve::Nurbs(NurbsCurve::new(net).expect("unit domain")), 1.);
        let b = run(
            Curve::Circle(Circle::full(radius).expect("circle")),
            radius * angle,
        );
        for (a, b) in [(&a, &b), (&b, &a)] {
            assert!(matches!(
                agreement(a, b, false, 1e-7),
                EdgeAgreement::Within(_)
            ));
        }
    }

    #[test]
    fn matching_trimmed_circles_requires_the_same_arc_and_winding() {
        use crate::assemble::Run;
        let curve = Arc::new(SpaceCurve::free(
            Curve::Circle(Circle::full(1.).expect("unit circle")),
            golf_spaces::Rigid::IDENTITY,
        ));
        let run = |from, to| Run {
            curve: curve.clone(),
            from,
            to,
            pcurve: None,
            source: None,
        };
        let half = std::f64::consts::PI;
        let turn = std::f64::consts::TAU;
        assert!(matches!(
            agreement(&run(0., half), &run(half, turn), true, 1e-6),
            EdgeAgreement::Apart | EdgeAgreement::Unresolved
        ));
        assert!(matches!(
            agreement(&run(0., turn), &run(2. * turn, 0.), true, 1e-6),
            EdgeAgreement::Apart | EdgeAgreement::Unresolved
        ));
        assert!(matches!(
            agreement(&run(0., turn), &run(turn, 0.), true, 1e-6),
            EdgeAgreement::Within(0.)
        ));
    }

    #[test]
    fn shared_surface_wrappers_preserve_the_pcurve_only_in_the_same_frame() {
        const TOLERANCE: f64 = 1e-7;
        const PARAMETER_ROUNDING: f64 = 1e-12;
        let own = Arc::new(Placed::new(
            Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::IDENTITY,
        ));
        let pcurve = Pcurve::new(
            Curve::Line(golf_core::geometry::Line::new(4.).expect("the length is positive")),
            golf_spaces::Rigid::IDENTITY,
        );
        let curve =
            SpaceCurve::on_surface(own.clone(), pcurve.clone()).expect("the plane is shallow");
        for shift in [0., 1.] {
            let target = Arc::new(Placed::from_storage(
                own.geometry.clone(),
                golf_spaces::Rigid::new(Isometry3::translation(shift, 0., 0.))
                    .expect("finite placement"),
            ));
            let (projected, _) = pcurve_on(
                &target,
                &curve,
                TOLERANCE,
                Uncertainty {
                    curve: 0.,
                    surface: 0.,
                },
            )
            .expect("the curve lies on both placements of the plane");
            for u in [0., 2., 4.] {
                let expected = golf_spaces::Point2::new(u - shift, 0.);
                assert!(
                    (projected.point(golf_core::geometry::Umm(u)).0 - expected).length()
                        <= PARAMETER_ROUNDING
                );
            }
            if shift == 0. {
                assert_eq!(projected, pcurve);
            }
        }
    }

    #[test]
    fn an_edge_on_a_circle_that_leaves_the_surface_past_its_ends_holds_only_its_own_range() {
        // A circle of the cylinder's radius, its centre 0.01 off the axis: it crosses the cylinder
        // a quarter of the way round and is 0.01 from it at its start.
        let surface = Arc::new(Placed::new(
            Surface::Cylinder(golf_core::geometry::Cylinder::new(10.).expect("positive radius")),
            golf_spaces::Rigid::IDENTITY,
        ));
        let curve = SpaceCurve::free(
            Curve::Circle(Circle::full(10.).expect("positive radius")),
            golf_spaces::Rigid::new(Isometry3::translation(0.01, 0., 0.))
                .expect("finite placement"),
        );
        let certain = Uncertainty {
            curve: 0.,
            surface: 0.,
        };
        let quarter = curve.span() / 4.;
        let range = (Umm(quarter - 0.05), Umm(quarter + 0.05));
        let (_, whole) = pcurve_on(&surface, &curve, 1e-7, certain).expect("the circle fits");
        let (pcurve, error) =
            pcurve_over(&surface, &curve, range, 1e-7, certain).expect("the circle fits");
        assert!(whole > 5e-3, "{whole}");
        assert!(error < 1e-4, "{error}");
        for k in 0..=64 {
            let t = Umm(range.0.0 + (range.1.0 - range.0.0) * f64::from(k) / 64.);
            let raised = surface.isometry * surface.geometry.point(pcurve.point(t));
            let off = (raised - curve.point(t)).length();
            assert!(off <= 2. * error.max(1e-7), "{off} at {t:?}");
        }
    }

    #[test]
    fn smaller_operation_tolerances_preserve_the_pcurve_fitting_floor() {
        const FLOOR: f64 = 1e-8;
        let surface = Arc::new(Placed::new(
            Surface::Sphere(Sphere::new(10.).expect("positive radius")),
            golf_spaces::Rigid::IDENTITY,
        ));
        let normal = Vector3::new(real::sin(1_f64), 0., real::cos(1_f64));
        let placement =
            isometry_from_axes(8. * normal, normal, Vector3::Y).expect("independent axes");
        let curve = SpaceCurve::free(
            Curve::Circle(Circle::full(6.).expect("positive radius")),
            golf_spaces::Rigid::new(placement).expect("finite placement"),
        );
        let certain = Uncertainty {
            curve: 0.,
            surface: 0.,
        };
        let reference =
            pcurve_on(&surface, &curve, FLOOR, certain).expect("the circle fits on its sphere");
        let tighter =
            pcurve_on(&surface, &curve, 1e-12, certain).expect("the fitting floor still applies");
        assert!(matches!(reference.0.curve(), Curve::Nurbs(_)));
        assert_eq!(tighter, reference);
        assert!(tighter.1 <= FLOOR);
    }

    #[test]
    fn an_edge_running_past_its_surface_within_its_uncertainty_fits_as_a_line() {
        use golf_core::geometry::Line;
        use golf_core::geometry::Loft;
        use golf_core::geometry::LoftSection;
        use golf_spaces::Point3;
        // A flat strip 3 long and 2 wide, lofted between two lines, which a point projects onto
        // only inside it; and an edge along it that runs 1e-4 past its end, its uncertainty 1e-2,
        // as a file can give.
        let side = |y: f64| LoftSection {
            curve: Curve::Line(Line::new(3.).expect("the length is positive")),
            isometry: golf_spaces::Rigid::new(Isometry3::translation(0., y, 0.))
                .expect("finite section placement"),
            range: (0., 3.),
        };
        let strip = Loft::new(vec![side(0.), side(2.)], vec![0., 2.], 3., false, None)
            .expect("the sides are apart");
        let surface = Arc::new(Placed::new(
            Surface::Loft(Box::new(strip)),
            golf_spaces::Rigid::IDENTITY,
        ));
        let (line, placement) =
            Line::between(&Point3::new(1., 1., 0.), &Point3::new(3. + 1e-4, 1., 0.))
                .expect("the ends are apart");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(placement).expect("finite placement"),
        );
        let uncertain = Uncertainty {
            curve: 1e-2,
            surface: 0.,
        };
        let (pcurve, error) =
            pcurve_on(&surface, &curve, 1e-7, uncertain).expect("the edge fits within it");
        assert!(
            matches!(pcurve.curve(), Curve::Line(_)),
            "{:?}",
            pcurve.curve()
        );
        assert!(error <= uncertain.curve, "{error}");
        // Held to 1e-7 instead, the fit follows the edge's nearest points where they stop at the
        // strip's end.
        let certain = Uncertainty {
            curve: 0.,
            surface: 0.,
        };
        let strict = pcurve_on(&surface, &curve, 1e-7, certain).map(|(p, _)| p.curve().clone());
        assert!(!matches!(strict, Ok(Curve::Line(_))), "{strict:?}");
    }

    #[test]
    fn a_curve_built_on_a_surface_has_a_pcurve_on_an_equal_one_held_apart() {
        const TOLERANCE: f64 = 1e-7;
        let sphere = || {
            Arc::new(Placed::new(
                Surface::Sphere(Sphere::new(10.).expect("positive radius")),
                golf_spaces::Rigid::IDENTITY,
            ))
        };
        let (own, other) = (sphere(), sphere());
        // A slanting line in the sphere's parameters, a curve that is no circle in space.
        let (line, isometry) = golf_core::geometry::Line::between(
            &golf_spaces::Point2::new(0.2, -0.4),
            &golf_spaces::Point2::new(2.5, 0.9),
        )
        .expect("the ends differ");
        let curve = SpaceCurve::on_surface(
            own,
            Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
            ),
        )
        .expect("the sphere is not built on another surface");
        let (pcurve, error) = pcurve_on(
            &other,
            &curve,
            TOLERANCE,
            Uncertainty {
                curve: 0.,
                surface: 0.,
            },
        )
        .expect("the curve has a pcurve on the sphere");
        assert!(error <= TOLERANCE, "{error}");
        let span = curve.span();
        for k in 0..=64 {
            let t = Umm(span * f64::from(k) / 64.);
            let raised = other.isometry * other.geometry.point(pcurve.point(t));
            let off = (raised - curve.point(t)).length();
            assert!(off <= TOLERANCE, "{off} at {t:?}");
        }
    }

    #[test]
    fn pcurve_over_fits_foreign_supported_curve_strictly_over_range() {
        const TOLERANCE: f64 = 1e-7;
        let sphere = || {
            Arc::new(Placed::new(
                Surface::Sphere(Sphere::new(10.).expect("positive radius")),
                golf_spaces::Rigid::IDENTITY,
            ))
        };
        let (own, other) = (sphere(), sphere());
        // Periodic circle in sphere parameters: has no free representation (`as_free() == None`),
        // and supports negative / wrapped ranges on the foreign sphere.
        let circle = Pcurve::new(
            Curve::Circle(Circle::full(1.).expect("radius 1")),
            golf_spaces::Rigid::new(golf_spaces::Isometry2::new(
                golf_spaces::Vector2::new(2., 0.),
                0.,
            ))
            .expect("rigid"),
        );
        let curve = SpaceCurve::on_surface(own, circle).expect("depth 1");
        assert!(curve.borrowed().as_free().is_none());
        let period = curve.period().expect("periodic on-surface curve");
        for range in [
            (Umm(0.5), Umm(2.0)),
            (Umm(-1.0), Umm(0.5)),
            (Umm(period - 0.5), Umm(period + 0.5)),
        ] {
            let (pcurve, error) = pcurve_over(
                &other,
                &curve,
                range,
                TOLERANCE,
                Uncertainty {
                    curve: 0.,
                    surface: 0.,
                },
            )
            .expect("foreign range fit");
            assert!(error <= TOLERANCE, "{range:?}: {error}");
            assert_eq!(pcurve.origin(), range.0.0);
            for k in 0..=16 {
                let u = Umm(range.0.0 + (range.1.0 - range.0.0) * f64::from(k) / 16.);
                let raised = other.isometry * other.geometry.point(pcurve.point(u));
                assert!((raised - curve.point(u)).length() <= TOLERANCE);
            }
        }
    }

    #[test]
    fn arcs_of_one_circle_across_its_seam_are_not_apart() {
        use std::f64::consts::TAU;
        const HALF: f64 = 0.5;
        let circle = SpaceCurve::free(
            Curve::Circle(Circle::full(1.).expect("positive radius")),
            golf_spaces::Rigid::IDENTITY,
        );
        // One arc names the seam crossing past the period, the other before zero; a projection in
        // `[0, period)` lands outside both ranges.
        let past = (Umm(TAU - HALF), Umm(TAU + HALF));
        let before = (Umm(-HALF), Umm(HALF));
        let gap = apart((circle.borrowed(), past), (circle.borrowed(), before))
            .expect("every point of a circle projects onto it");
        assert!(gap <= rounding::of(TAU + HALF), "{gap}");
    }

    #[test]
    fn a_point_at_a_circles_centre_is_its_radius_from_the_circle() {
        use std::f64::consts::FRAC_PI_2;
        const HEIGHT: f64 = 1.;
        let circle = SpaceCurve::free(
            Curve::Circle(Circle::full(1.).expect("positive radius")),
            golf_spaces::Rigid::IDENTITY,
        );
        // A segment up the circle's axis from its centre: every circle parameter is equally near
        // each of its points, and its top is sqrt(1 + HEIGHT^2) from the circle.
        let (line, placed) = golf_core::geometry::Line::between(
            &golf_spaces::Point3::new(0., 0., 0.),
            &golf_spaces::Point3::new(0., 0., HEIGHT),
        )
        .expect("distinct ends");
        let span = line.length();
        let axis = SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(placed).expect("rigid"),
        );
        let gap = apart(
            (axis.borrowed(), (Umm(0.), Umm(span))),
            (circle.borrowed(), (Umm(0.), Umm(FRAC_PI_2))),
        )
        .expect("a point on the axis projects with a hint");
        let expected = real::hypot(1., HEIGHT);
        assert!((gap - expected).abs() <= rounding::of(expected), "{gap}");
    }

    #[test]
    fn pcurve_covers_edge_distinguishes_partial_and_full_period_periodic_fits() {
        let circle = golf_core::geometry::SpaceCurve::free(
            golf_core::geometry::Curve::Circle(
                golf_core::geometry::Circle::full(1.).expect("radius 1"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let period = circle.period().expect("periodic");
        // A partial periodic arc fitted only over [0, 1] does not cover [0, 3].
        let partial = golf_core::geometry::Pcurve::new(
            golf_core::geometry::Curve::Circle(
                golf_core::geometry::Circle::new(1., 1.).expect("arc 1"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(pcurve_covers_edge(
            &partial,
            circle.borrowed(),
            (Umm(0.), Umm(1.))
        ));
        assert!(!pcurve_covers_edge(
            &partial,
            circle.borrowed(),
            (Umm(0.), Umm(3.))
        ));
        // A full-period circle pcurve with matching period covers a wrapped range.
        let full = golf_core::geometry::Pcurve::new(
            golf_core::geometry::Curve::Circle(
                golf_core::geometry::Circle::full(1.).expect("full circle"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(pcurve_covers_edge(
            &full,
            circle.borrowed(),
            (Umm(period - 1.), Umm(period + 1.))
        ));
        // Close-but-unequal periods are rejected on distant laps to prevent phase drift.
        let slightly_different = golf_core::geometry::Pcurve::new(
            golf_core::geometry::Curve::Circle(
                golf_core::geometry::Circle::full(1. + 1e-13).expect("slightly larger radius"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!(!pcurve_covers_edge(
            &slightly_different,
            circle.borrowed(),
            (Umm(1e9), Umm(1e9 + 1.))
        ));
    }
}
