/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What a region must be to be extruded, checked before anything is built.

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Line;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placement;
use golf_core::geometry::Umm;
use golf_core::geometry::meet;
use golf_core::part::BASE_TOLERANCE;
use golf_sketch::Region;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_spaces::Point2;
use golf_spaces::Vector2;

use crate::OpError;

/// `Invalid` where a loop is open or has no curves, a loop crosses itself, two loops meet, a hole
/// is outside the outer loop, or a hole is inside another.
pub(crate) fn check(region: &Region) -> Result<(), OpError> {
    let wires = std::iter::once(&region.outer)
        .chain(&region.holes)
        .collect::<Vec<_>>();
    if wires.iter().any(|w| !w.closed || w.curves.is_empty()) {
        return Err(OpError::Invalid(
            "profile loops must be closed and have curves",
        ));
    }
    let ranged = wires
        .iter()
        .map(|w| {
            w.curves
                .iter()
                .map(|c| meet::Ranged::new(&c.pcurve, (0., c.pcurve.span())))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let meeting = ranged.iter().enumerate().any(|(i, a)| {
        ranged[i + 1..].iter().flatten().any(|b| {
            a.iter()
                .any(|a| !a.intersections(b, BASE_TOLERANCE).is_empty())
        })
    });
    if meeting || wires.iter().any(|w| w.domain().loops_cross()) {
        return Err(OpError::Invalid("profile loops intersect or touch"));
    }
    let outer = region.outer.domain();
    let domains = region.holes.iter().map(Wire::domain).collect::<Vec<_>>();
    for (i, hole) in region.holes.iter().enumerate() {
        let first = &hole.curves[0].pcurve;
        let at = first.point(Umm(first.span() / 2.));
        if !matches!(outer.placement(at, BASE_TOLERANCE), Placement::Inside(_)) {
            return Err(OpError::Invalid(
                "a profile hole lies outside its outer loop",
            ));
        }
        let nested = domains.iter().enumerate().any(|(j, other)| {
            j != i && matches!(other.placement(at, BASE_TOLERANCE), Placement::Inside(_))
        });
        if nested {
            return Err(OpError::Invalid("profile holes are nested"));
        }
    }
    Ok(())
}

/// `Invalid` where `chain` is closed, has no curves, or meets itself other than where consecutive
/// curves join.
pub(crate) fn check_chain(chain: &Wire) -> Result<(), OpError> {
    if chain.closed || chain.curves.is_empty() {
        return Err(OpError::Invalid(
            "an open profile must be an open chain of curves",
        ));
    }
    let ranged = chain
        .curves
        .iter()
        .map(|c| meet::Ranged::new(&c.pcurve, (0., c.pcurve.span())))
        .collect::<Vec<_>>();
    let ends = chain.curves.iter().map(WireCurve::ends).collect::<Vec<_>>();
    let near = |p: Point2, q: Point2| (p - q).length() <= BASE_TOLERANCE;
    let crossing = ranged
        .iter()
        .any(|c| !c.self_intersections(BASE_TOLERANCE).is_empty())
        || (0..ranged.len()).any(|i| {
            (i + 1..ranged.len()).any(|j| {
                ranged[i]
                    .intersections(&ranged[j], BASE_TOLERANCE)
                    .iter()
                    .any(|m| match m {
                        meet::Meet::Point { point, .. } => j != i + 1 || !near(*point, ends[i][1]),
                        meet::Meet::Overlap { .. } => true,
                    })
            })
        });
    if crossing || near(ends[0][0], ends[ends.len() - 1][1]) {
        return Err(OpError::Invalid("an open profile meets itself"));
    }
    Ok(())
}

/// `region` with each run of consecutive curves on one line, or on one circle turning one way,
/// replaced by a single curve, so that each run sweeps one side face. The corners between curves
/// of a run are not corners of the profile. Curves that join with a gap are kept apart.
pub(crate) fn merged(region: &Region) -> Region {
    Region {
        outer: merged_wire(&region.outer),
        holes: region.holes.iter().map(merged_wire).collect(),
    }
}

/// `wire` with its runs of curves joined as [`merged`] joins a region's.
pub(crate) fn merged_wire(wire: &Wire) -> Wire {
    let mut curves = wire.curves.clone();
    'again: while curves.len() > 1 {
        let gaps = Wire {
            curves: curves.clone(),
            closed: wire.closed,
        }
        .gaps();
        for i in 0..curves.len() {
            let j = (i + 1) % curves.len();
            if (j == 0 && !wire.closed) || gaps[j] > BASE_TOLERANCE {
                continue;
            }
            let Some(joined) = join(&curves[i], &curves[j]) else {
                continue;
            };
            curves[i] = joined;
            curves.remove(j);
            continue 'again;
        }
        break;
    }
    Wire {
        curves,
        closed: wire.closed,
    }
}

/// The unit direction the wire runs along `c` at its start or end.
fn direction(c: &WireCurve, end: bool) -> Vector2 {
    let span = c.pcurve.span();
    let u = if end != c.reversed { span } else { 0. };
    let t = c.pcurve.tangent(Umm(u));
    if c.reversed { -t } else { t }
}

/// The curve `a` then `b` as one, where both are on one line, or both are arcs of one circle, run
/// the same way, and together turn no more than once round.
fn join(a: &WireCurve, b: &WireCurve) -> Option<WireCurve> {
    let start = a.ends()[0];
    let end = b.ends()[1];
    let (ta, tb) = (direction(a, true), direction(b, false));
    if ta.perp_dot(tb).abs() > 1e-9 || ta.dot(tb) <= 0. {
        return None;
    }
    let pcurve = match (a.pcurve.curve(), b.pcurve.curve()) {
        (Curve::Line(_), Curve::Line(_)) => {
            let off = (end - start).perp_dot(ta).abs();
            if off > BASE_TOLERANCE {
                return None;
            }
            let (line, isometry) = Line::between(&start, &end).ok()?;
            Pcurve::new(Curve::Line(line), golf_spaces::Rigid::new(isometry).ok()?)
        }
        (Curve::Circle(ca), Curve::Circle(cb)) => {
            let centre = |p: &Pcurve| p.isometry() * Point2::ZERO;
            let (ma, mb) = (centre(&a.pcurve), centre(&b.pcurve));
            if (ma - mb).length() > BASE_TOLERANCE
                || (ca.radius() - cb.radius()).abs() > BASE_TOLERANCE
            {
                return None;
            }
            let total = ca.span() + cb.span();
            if total > ca.period() + BASE_TOLERANCE {
                return None;
            }
            let (circle, isometry) =
                Circle::from_centre(&ma, &start, &direction(a, false), total).ok()?;
            Pcurve::new(
                Curve::Circle(circle),
                golf_spaces::Rigid::new(isometry).ok()?,
            )
        }
        _ => return None,
    };
    Some(WireCurve {
        pcurve,
        reversed: false,
    })
}
