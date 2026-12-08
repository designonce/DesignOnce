/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Growing and shrinking regions by a distance.

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Line;
use golf_core::geometry::OffsetCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placement;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::intersections;
use golf_core::geometry::meet::nearest;
use golf_core::geometry::meet::self_intersections;
use golf_spaces::Point2;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::Region;
use crate::SketchError;
use crate::Wire;
use crate::WireCurve;
use crate::combine::meetings;
use crate::combine::part;
use crate::combine::pieces;
use crate::combine::sliver;
use crate::combine::wires_of;
use crate::regions;
use crate::wire::domain_of;
use crate::wire::joined;

mod corner;
mod open;
mod trim;

use corner::Corner;
pub use corner::Corners;
use corner::Fill;
use corner::inside_convex;
pub use open::OffsetOptions;
pub use open::Offsets;
pub use open::Sides;
pub use open::offset_chains;
pub use open::offset_wires;
pub use open::raw_offsets;
pub use trim::OffsetPath;
pub use trim::OffsetPiece;
pub use trim::trim_offsets;

/// The regions grown by `distance`, or shrunk where it is negative, with arcs at the corners the
/// boundary moves away from: [`offset_with`] with [`Corners::Round`].
pub fn offset(
    regions_in: &[Region],
    distance: f64,
    tolerance: f64,
) -> Result<Vec<Region>, SketchError> {
    offset_with(regions_in, distance, Corners::Round, tolerance)
}

/// The regions grown by `distance`, or shrunk where it is negative: bounded by the points that far
/// outside them, or inside, with each corner the boundary moves away from filled by `corners`.
///
/// A curve other than a line or an arc is moved as a cubic within `tolerance` of its offset
/// ([`OffsetCurve::approximate`]). A distance within `tolerance` gives the regions back.
///
/// # Errors
///
/// [`Distance`](crate::SketchError::Distance) where `distance` is not finite, and
/// [`Empty`](crate::SketchError::Empty) where the regions shrink to nothing.
pub fn offset_with(
    regions_in: &[Region],
    distance: f64,
    corners: Corners,
    tolerance: f64,
) -> Result<Vec<Region>, SketchError> {
    if !distance.is_finite() {
        return Err(SketchError::Distance(distance));
    }
    if distance.abs() <= tolerance {
        return Ok(regions_in.to_vec());
    }
    let wires = regions_in.iter().flat_map(wires_of).collect::<Vec<_>>();
    let moved = wires
        .iter()
        .map(|w| moved(w, distance, corners, tolerance))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let [mut cuts, _] = meetings(
        &moved.iter().map(|m| &m.pcurve).collect::<Vec<_>>(),
        None,
        tolerance,
    );
    // A curve moved further than its radius of curvature runs back and crosses itself.
    for (m, at) in moved.iter().zip(&mut cuts) {
        for meeting in self_intersections(&m.pcurve, (0., m.pcurve.span()), tolerance) {
            at.extend(meeting.on_a().chain(meeting.on_b()));
        }
    }
    let domain = domain_of(&wires);
    let kites = moved
        .iter()
        .filter_map(|m| match m.from {
            From::Extension(kite) => Some(kite),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut kept = Vec::new();
    for (m, at) in moved.iter().zip(&cuts) {
        let whole = WireCurve {
            pcurve: m.pcurve.clone(),
            reversed: false,
        };
        for piece in pieces(&whole, at, tolerance)? {
            if m.bounds(&piece.pcurve, &domain, &kites, distance, tolerance) {
                kept.push(piece.pcurve);
            }
        }
    }
    let kept = singles(kept, tolerance);
    if kept.is_empty() {
        return Err(SketchError::Empty);
    }
    let wires = joined(&kept, tolerance).map_err(sliver)?;
    if wires.iter().any(|w| !w.closed) || domain_of(&wires.iter().collect::<Vec<_>>()).loops_cross()
    {
        return Err(SketchError::Crossing);
    }
    Ok(regions(&wires))
}

/// A curve of a wire moved, or a curve filling the gap between two moved curves at a corner.
struct Moved<'a> {
    pcurve: Pcurve,
    from: From<'a>,
}

enum From<'a> {
    Curve(&'a WireCurve),
    /// An arc about the corner where the wire runs along the first curve and on along the second.
    Corner(&'a WireCurve, &'a WireCurve),
    /// A line of an extended corner, with the area its corner's lines close (see [`Fill`]).
    Extension([Point2; 4]),
}

impl Moved<'_> {
    /// Whether `piece` of the moved curve bounds the result. Its middle is on the side the regions
    /// move to, not inside any extended corner's area by more than `tolerance`, and the distance
    /// from the regions, to `tolerance`: nearest the curve it was moved from between its ends, or
    /// nearest the corner it was moved about. The middle of a piece of an extended corner's line
    /// is at least the distance from the regions.
    fn bounds(
        &self,
        piece: &Pcurve,
        domain: &golf_core::geometry::Domain,
        kites: &[[Point2; 4]],
        distance: f64,
        tolerance: f64,
    ) -> bool {
        let middle = piece.point(Umm(piece.span() / 2.));
        let away = match (domain.placement(middle, tolerance), distance > 0.) {
            (Placement::Outside(d), true) | (Placement::Inside(d), false) => d,
            _ => return false,
        };
        if kites.iter().any(|k| inside_convex(k, middle.0, tolerance)) {
            return false;
        }
        if let From::Extension(_) = self.from {
            return away >= distance.abs() - tolerance;
        }
        if (away - distance.abs()).abs() > tolerance {
            return false;
        }
        // Where along `c`, from the end the wire enters it, the point of it nearest the middle is.
        let along = |c: &WireCurve| {
            let span = c.pcurve.span();
            let u = nearest(&c.pcurve, (0., span), middle.0).u;
            (if c.reversed { span - u } else { u }, span)
        };
        match self.from {
            From::Curve(c) => {
                let (u, span) = along(c);
                u > 0. && u < span
            }
            From::Corner(a, b) => {
                let ((ua, span), (ub, _)) = (along(a), along(b));
                ua >= span - tolerance && ub <= tolerance
            }
            From::Extension(_) => true,
        }
    }
}

/// The pieces with each set of pieces that are the same kept once where they run the same way, and
/// left out where two run opposite ways. Every piece has the result on its left, so pieces that
/// run opposite ways have it on both sides.
fn singles(pieces: Vec<Pcurve>, tolerance: f64) -> Vec<Pcurve> {
    // Each piece's ends and middle, and its tangent at the middle: a closed piece's ends are one
    // point, so only the tangent tells which way it runs.
    type Marks = ([Point2; 3], Vector2);
    let points = pieces
        .iter()
        .map(|c| {
            let us = [0., c.span() / 2., c.span()];
            (us.map(|u| c.point(Umm(u)).0), c.tangent(Umm(us[1])))
        })
        .collect::<Vec<Marks>>();
    let near = |a: Point2, b: Point2| (a - b).length() <= tolerance;
    let along = |([a0, am, a1], ta): Marks, ([b0, bm, b1], tb): Marks| {
        near(am, bm) && near(a0, b0) && near(a1, b1) && ta.dot(tb) > 0.
    };
    let against = |([a0, am, a1], ta): Marks, ([b0, bm, b1], tb): Marks| {
        near(am, bm) && near(a0, b1) && near(a1, b0) && ta.dot(tb) < 0.
    };
    pieces
        .into_iter()
        .enumerate()
        .filter(|&(i, _)| {
            !(0..points.len()).any(|j| {
                (j != i && against(points[i], points[j])) || (j < i && along(points[i], points[j]))
            })
        })
        .map(|(_, c)| c)
        .collect()
}

/// The wire's curves each moved `distance` to the right of the way the wire runs, off its region,
/// and the curves filling the gaps at its corners: by `corners` where the curves move apart, and by
/// an arc where the curve between two corners is cut away.
fn moved(
    wire: &Wire,
    distance: f64,
    corners: Corners,
    tolerance: f64,
) -> Result<Vec<Moved<'_>>, SketchError> {
    let n = wire.curves.len();
    let curves = wire
        .curves
        .iter()
        .map(|c| moved_curve(c, distance, tolerance))
        .collect::<Result<Vec<_>, _>>()?;
    // How much of each moved curve is kept, along its own `u`.
    let mut kept = curves
        .iter()
        .map(|c| (0., c.as_ref().map_or(0., Pcurve::span)))
        .collect::<Vec<_>>();
    let mut cut = vec![false; n];
    let turns = (0..n)
        .map(|i| {
            let (c, next) = (&wire.curves[i], &wire.curves[(i + 1) % n]);
            Corner::new(c.ends()[1], c.heading(true), next.heading(false))
        })
        .collect::<Vec<_>>();
    for (i, corner) in turns.iter().enumerate() {
        let j = (i + 1) % n;
        let Some(corner) = corner else {
            continue;
        };
        if corner.turn * distance >= 0. {
            continue;
        }
        // How far from the end of the first moved curve they meet at most: the distance to the
        // corner, and from it the distance divided by the cosine of half the turn.
        let reach =
            distance.abs() * (1. + 1. / real::cos(corner.turn / 2.).abs().max(f64::EPSILON));
        if let (Some(a), Some(b)) = (&curves[i], &curves[j])
            && let Some((ua, ub)) = meeting(a, b, corner.ends(distance)[0], reach, tolerance)
        {
            kept[i].1 = ua;
            kept[j].0 = ub;
            cut[i] = true;
        }
    }
    // A curve its neighbours' meetings cut away is joined by arcs at both its corners instead.
    let span = |k: usize| curves[k].as_ref().map_or(0., Pcurve::span);
    for i in 0..n {
        if curves[i].is_none() || kept[i].1 - kept[i].0 > tolerance {
            continue;
        }
        let (before, after) = ((i + n - 1) % n, (i + 1) % n);
        if cut[before] {
            cut[before] = false;
            kept[before].1 = span(before);
        }
        if cut[i] {
            cut[i] = false;
            kept[after].0 = 0.;
        }
        kept[i] = (0., span(i));
    }
    let mut out = Vec::new();
    for (i, curve) in curves.iter().enumerate() {
        if let Some(curve) = curve {
            let pcurve = part(curve, kept[i])?;
            out.push(Moved {
                pcurve,
                from: From::Curve(&wire.curves[i]),
            });
        }
        let Some(corner) = turns[i] else {
            continue;
        };
        if cut[i] {
            continue;
        }
        match corner.fill(distance, corners, tolerance)? {
            None => {}
            Some(Fill::Arc(pcurve)) => out.push(Moved {
                pcurve,
                from: From::Corner(&wire.curves[i], &wire.curves[(i + 1) % n]),
            }),
            Some(Fill::Lines(lines, kite)) => out.extend(lines.into_iter().map(|pcurve| Moved {
                pcurve,
                from: From::Extension(kite),
            })),
        }
    }
    Ok(out)
}

/// Where `a` and `b` meet nearest `near` and within `reach` of it, as parameters on each.
fn meeting(a: &Pcurve, b: &Pcurve, near: Point2, reach: f64, tolerance: f64) -> Option<(f64, f64)> {
    intersections(a, (0., a.span()), b, (0., b.span()), tolerance)
        .into_iter()
        .filter_map(|m| match m {
            Meet::Point { a, b, point, .. } => Some((a, b, (point - near).length())),
            Meet::Overlap { .. } => None,
        })
        .filter(|&(.., d)| d <= reach)
        .min_by(|x, y| x.2.total_cmp(&y.2))
        .map(|(a, b, _)| (a, b))
}

/// The curve moved `distance` to the right of the way the wire runs along it; `None` where an arc
/// shrinks to no longer than `tolerance`.
fn moved_curve(
    c: &WireCurve,
    distance: f64,
    tolerance: f64,
) -> Result<Option<Pcurve>, SketchError> {
    let [p, q] = c.ends();
    let heading = c.heading(false);
    let (curve, isometry) = match c.pcurve.curve() {
        Curve::Line(_) => {
            let shift = -heading.perp() * distance;
            let (line, isometry) = Line::between(&(p + shift), &(q + shift))?;
            (Curve::Line(line), isometry)
        }
        Curve::Circle(circle) => {
            let centre = c.pcurve.isometry() * Point2::ZERO;
            let radius = circle.radius();
            // The right of an arc run anticlockwise is away from its centre.
            let turns = match (p - centre).perp_dot(heading) > 0. {
                true => 1.,
                false => -1.,
            };
            let moved = radius + turns * distance;
            if moved.abs() * c.pcurve.span() / radius <= tolerance {
                return Ok(None);
            }
            let start = centre + (p - centre) * (moved / radius);
            let towards = (start - centre).perp() * turns;
            let length = moved.abs() * c.pcurve.span() / radius;
            let (circle, isometry) = Circle::from_centre(&centre, &start, &towards, length)?;
            (Curve::Circle(circle), isometry)
        }
        curve => {
            // The right of the way the wire runs is the left of `u` where it runs against `u`.
            let side = if c.reversed { -distance } else { distance };
            let offset =
                OffsetCurve::new(curve.clone(), *c.pcurve.isometry().raw(), Vector3::Z, side)?;
            let offset = if c.reversed {
                offset.reversed()
            } else {
                offset
            };
            let fit = offset.approximate(tolerance)?;
            (Curve::Nurbs(fit.curve), fit.isometry)
        }
    };
    Ok(Some(Pcurve::new(
        curve,
        golf_spaces::Rigid::new(isometry).map_err(golf_core::geometry::GeometryError::from)?,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f64 = 1e-9;

    /// The whole circle of radius 2 about the origin from `(2, 0)`, anticlockwise or clockwise.
    fn circle(anticlockwise: bool) -> Pcurve {
        let turn = if anticlockwise { 1. } else { -1. };
        let (circle, isometry) = Circle::from_centre(
            &Point2::ZERO,
            &Point2::new(2., 0.),
            &Point2::new(0., 1.),
            turn * 4. * core::f64::consts::PI,
        )
        .expect("the circle is valid");
        Pcurve::new(
            Curve::Circle(circle),
            golf_spaces::Rigid::new(isometry).expect("the placement is rigid"),
        )
    }

    #[test]
    fn closed_pieces_that_are_the_same_are_kept_once_or_left_out_by_the_way_they_run() {
        assert_eq!(
            singles(vec![circle(true), circle(true)], TOLERANCE).len(),
            1
        );
        // Coverage: by their points alone, closed pieces that are the same both run the same way
        // and opposite ways, and either way both are left out.
        assert_eq!(
            singles(vec![circle(true), circle(false)], TOLERANCE).len(),
            0
        );
    }
}
