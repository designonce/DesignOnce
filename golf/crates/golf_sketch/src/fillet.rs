/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Rounding the corners of regions with arcs.

use core::f64::consts::TAU;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::nearest;
use golf_spaces::Point2;
use golf_spaces::real;

use crate::Region;
use crate::SketchError;
use crate::Wire;
use crate::WireCurve;
use crate::combine::part;
use crate::combine::wires_of;
use crate::constraints::Contact;
use crate::constraints::Tangency;
use crate::constraints::Target;
use crate::constraints::Touch;
use crate::constraints::circles_tangent_to_two_with_radius;
use crate::regions;
use crate::smooth;
use crate::wire::domain_of;
use crate::wire::joined;

/// The regions with each corner of their wires rounded by an arc of `radius` touching the curves
/// either side, on the side of each curve the corner turns towards.
///
/// # Errors
///
/// - [`Radius`](crate::SketchError::Radius) where `radius` is not finite and above zero.
/// - [`TooLarge`](crate::SketchError::TooLarge) where an arc would reach past either curve's
///   other end, or past the arc at that end's corner.
/// - [`Crossing`](crate::SketchError::Crossing) where the arcs cross another loop.
pub fn fillet_corners(
    regions_in: &[Region],
    radius: f64,
    tolerance: f64,
) -> Result<Vec<Region>, SketchError> {
    if !(radius > 0. && radius.is_finite()) {
        return Err(SketchError::Radius(radius));
    }
    let pcurves = regions_in
        .iter()
        .flat_map(wires_of)
        .map(|w| rounded(w, radius, tolerance))
        .collect::<Result<Vec<_>, _>>()?
        .concat();
    let wires = joined(&pcurves, tolerance)?;
    if wires.iter().any(|w| !w.closed) || domain_of(&wires.iter().collect::<Vec<_>>()).loops_cross()
    {
        return Err(SketchError::Crossing);
    }
    // Rounding corners changes no region's holes: an arc that passes a hole by, leaving it outside
    // its region, does.
    let out = regions(&wires);
    let holes = |r: &[Region]| (r.len(), r.iter().map(|r| r.holes.len()).sum::<usize>());
    match holes(&out) == holes(regions_in) {
        true => Ok(out),
        false => Err(SketchError::Crossing),
    }
}

/// Where a corner's arc touches the curves either side of it, and the arc.
struct Round {
    /// On the curve into the corner.
    from: Point2,
    /// On the curve out of it.
    to: Point2,
    arc: Pcurve,
}

/// The wire's curves, each cut back to the arcs at its ends, and the arcs.
fn rounded(wire: &Wire, radius: f64, tolerance: f64) -> Result<Vec<Pcurve>, SketchError> {
    let n = wire.curves.len();
    // The corner before each curve, between it and the one before.
    let corners = (0..n)
        .map(|i| {
            corner(
                &wire.curves[(i + n - 1) % n],
                &wire.curves[i],
                radius,
                tolerance,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::new();
    for (i, c) in wire.curves.iter().enumerate() {
        let span = c.pcurve.span();
        // Where along the curve's own `u` the wire enters and leaves what is kept of it.
        let at = |p: Point2| nearest(&c.pcurve, (0., span), p).u;
        let (start, end) = match c.reversed {
            false => (0., span),
            true => (span, 0.),
        };
        let enter = corners[i].as_ref().map_or(start, |r| at(r.to));
        let leave = corners[(i + 1) % n].as_ref().map_or(end, |r| at(r.from));
        let (lo, hi) = (enter.min(leave), enter.max(leave));
        // The kept part runs the wire's way along the curve; where the arcs at its ends meet,
        // nothing of it is left.
        if hi - lo > tolerance {
            if (leave - enter) * (end - start) < 0. {
                return Err(SketchError::TooLarge(c.ends()[1]));
            }
            out.push(part(&c.pcurve, (lo, hi))?);
        }
        if let Some(r) = &corners[(i + 1) % n] {
            out.push(r.arc.clone());
        }
    }
    Ok(out)
}

/// How an arc rounding a corner beside `c` touches it: on the region's side where `inside`, else
/// off it. A line or an arc is touched in closed form; another curve is searched along its whole
/// span, on either side, as which side its parameter's left is depends on how the wire runs it.
fn touch(c: &WireCurve, inside: bool) -> Touch<'_> {
    let heading = c.heading(false);
    let side = |region_side: bool| match region_side == inside {
        true => Tangency::Enclosed,
        false => Tangency::Outside,
    };
    match c.pcurve.curve() {
        Curve::Line(_) => Touch::new(
            Target::Line {
                origin: c.ends()[0],
                direction: heading,
            },
            side(true),
        ),
        Curve::Circle(circle) => {
            let centre = c.pcurve.isometry() * Point2::ZERO;
            // The region is inside the circle where the wire runs anticlockwise round it.
            let anticlockwise = (c.ends()[0] - centre).perp_dot(heading) > 0.;
            Touch::new(
                Target::Circle {
                    centre,
                    radius: circle.radius(),
                },
                side(anticlockwise),
            )
        }
        _ => Touch::any(Target::Curve {
            curve: &c.pcurve,
            span: (0., c.pcurve.span()),
        }),
    }
}

/// The arc rounding the corner from `a` into `b`, or `None` where they run on smoothly.
fn corner(
    a: &WireCurve,
    b: &WireCurve,
    radius: f64,
    tolerance: f64,
) -> Result<Option<Round>, SketchError> {
    let x = a.ends()[1];
    let (ta, tb) = (a.heading(true), b.heading(false));
    let turn = ta.perp_dot(tb);
    // The arc's length is the radius times the angle the corner turns through.
    if smooth(ta, tb) || radius * real::atan2(turn, ta.dot(tb)).abs() <= tolerance {
        return Ok(None);
    }
    // A corner turning the way the wire runs round its region (left, as the region is on the
    // left) has its arc on the region's side of both curves; one turning the other way, off it.
    let inside = turn > 0.;
    let solutions =
        circles_tangent_to_two_with_radius(&touch(a, inside), &touch(b, inside), radius, tolerance)
            .map_err(|_| SketchError::TooLarge(x))?;
    // A curve other than a line or an arc is touched on either side: the arc's centre is on the
    // side of the wire the corner turns towards. It is the radius from the contact, square to the
    // curve there, so the test needs no bound.
    let beside = |c: &WireCurve, contact: &Contact, centre: Point2| match c.pcurve.curve() {
        Curve::Line(_) | Curve::Circle(_) => true,
        _ => {
            let tangent = c.pcurve.tangent(Umm(contact.on_target));
            let heading = if c.reversed { -tangent } else { tangent };
            heading.perp_dot(centre - contact.point) * turn > 0.
        }
    };
    // Of the circles, the one touching both curves themselves, nearest the corner.
    let on = |c: &WireCurve, p: Point2| {
        nearest(&c.pcurve, (0., c.pcurve.span()), p).distance <= tolerance
    };
    let (centre, from, to) = solutions
        .iter()
        .filter_map(|s| match s.contacts.as_slice() {
            [Some(p), Some(q)]
                if on(a, p.point)
                    && on(b, q.point)
                    && beside(a, p, s.centre)
                    && beside(b, q, s.centre) =>
            {
                Some((s.centre, p.point, q.point))
            }
            _ => None,
        })
        .min_by(|p, q| {
            let far = |(_, f, t): &(Point2, Point2, Point2)| (*f - x).length() + (*t - x).length();
            far(p).total_cmp(&far(q))
        })
        .ok_or(SketchError::TooLarge(x))?;
    // From `from` to `to` round the centre, turning the way the corner turns.
    let (u, v) = (from - centre, to - centre);
    let between = real::atan2(u.perp_dot(v), u.dot(v));
    let sweep = match (inside, between > 0.) {
        (true, true) | (false, false) => between.abs(),
        _ => TAU - between.abs(),
    };
    let towards = u.perp() * turn.signum();
    let (circle, isometry) = Circle::from_centre(&centre, &from, &towards, radius * sweep)?;
    Ok(Some(Round {
        from,
        to,
        arc: Pcurve::new(
            Curve::Circle(circle),
            golf_spaces::Rigid::new(isometry).map_err(golf_core::geometry::GeometryError::from)?,
        ),
    }))
}
