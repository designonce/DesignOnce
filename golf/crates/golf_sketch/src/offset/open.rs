/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Loose offsets of wires, open or closed, to either side of the way they run.

use golf_core::geometry::OffsetCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Track;
use golf_spaces::Point2;
use golf_spaces::Vector3;

use super::corner::Corner;
use super::corner::Corners;
use super::corner::Fill;
use super::trim::OffsetPath;
use super::trim::OffsetPiece;
use super::trim::trim_offsets;
use crate::SketchError;
use crate::Wire;
use crate::WireCurve;

/// Which sides of the way a wire runs its offset moves to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sides {
    /// To the left only: the distance's opposite.
    Left,
    /// To the right only: the distance as given.
    Right,
    /// To both sides, the right first.
    Both,
}

/// How far an offset moves its wires and how it fills their corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetOptions {
    /// How far to the right of the way a wire runs [`Sides::Right`] moves it; a negative distance
    /// moves it left. [`Sides::Left`] moves it the other way.
    pub distance: f64,
    /// How the corners between moved curves are filled.
    pub corners: Corners,
    /// The distance, in the sketch's units, within which points count as one. A moved curve whose
    /// points all stay this near its start is left out.
    pub tolerance: f64,
}

/// The pieces of an offset of wires, and the wires' curves they were moved from.
#[derive(Clone, Debug, PartialEq)]
pub struct Offsets {
    /// Each runs the way its wire does. A piece's `source` indexes `originals`.
    pub pieces: Vec<OffsetPiece>,
    /// Each curve of each wire, in order, as the wire holds it.
    pub originals: Vec<Pcurve>,
}

/// Each curve of each wire moved by the distance to the sides asked for, with the curves filling
/// the gaps at the corners the moved curves part at, filled by `options.corners`.
///
/// A corner is where a wire runs on from one curve to the next at an angle, from its last curve to
/// its first where it is closed, and where a curve turns at a point between its ends (a knot, for
/// a NURBS); an open wire's free ends get nothing. A moved curve is exact (an
/// [`OffsetPath::Moved`]) and names the curve it was moved from; a corner's curves name none. A
/// moved curve along which the points stay within the tolerance of its start is left out. Each
/// wire gives its moved curves, each to the right before the left, then its corners between curves
/// in order, then those inside its curves. A distance that is not finite is
/// [`Distance`](crate::SketchError::Distance).
pub fn raw_offsets(
    wires: &[(&Wire, Sides)],
    options: &OffsetOptions,
) -> Result<Offsets, SketchError> {
    let OffsetOptions {
        distance,
        corners,
        tolerance,
    } = *options;
    if !distance.is_finite() {
        return Err(SketchError::Distance(distance));
    }
    let mut pieces = Vec::new();
    let mut originals = Vec::new();
    for &(wire, sides) in wires {
        let rights = match sides {
            Sides::Right => vec![distance],
            Sides::Left => vec![-distance],
            Sides::Both => vec![distance, -distance],
        };
        let first = originals.len();
        for (i, c) in wire.curves.iter().enumerate() {
            for &right in &rights {
                let path = moved(c, right)?;
                if !stays_near_start(&path, tolerance) {
                    pieces.push(OffsetPiece {
                        path,
                        source: Some(first + i),
                    });
                }
            }
            originals.push(c.pcurve.clone());
        }
        let n = wire.curves.len();
        let starts = if wire.closed { 0 } else { 1 };
        let joins = (starts..n).filter_map(|j| {
            let (before, after) = (&wire.curves[(j + n - 1) % n], &wire.curves[j]);
            Corner::new(before.ends()[1], before.heading(true), after.heading(false))
        });
        let kinks = wire.curves.iter().flat_map(kinks);
        for corner in joins.chain(kinks).collect::<Vec<_>>() {
            for &right in rights.iter().filter(|&&r| corner.opens(r)) {
                let fill = match corner.fill(right, corners, tolerance)? {
                    None => continue,
                    Some(Fill::Arc(arc)) => vec![arc],
                    Some(Fill::Lines(lines, _)) => lines,
                };
                pieces.extend(fill.into_iter().map(|c| OffsetPiece {
                    path: OffsetPath::Curve(c),
                    source: None,
                }));
            }
        }
    }
    Ok(Offsets { pieces, originals })
}

/// [`raw_offsets`] trimmed by [`trim_offsets`]: the parts of the pieces at least the distance
/// from every curve of every wire, in the order and with the sources [`trim_offsets`] gives. A
/// wire's pieces may trim another's. Nothing left is an empty list of pieces.
pub fn offset_wires(
    wires: &[(&Wire, Sides)],
    options: &OffsetOptions,
) -> Result<Offsets, SketchError> {
    let raw = raw_offsets(wires, options)?;
    // A moved curve is trimmed running the way its original's `u` does, so that it runs the way
    // its source does, then turned back to run the way its wire does.
    let reversed = wires
        .iter()
        .flat_map(|(w, _)| w.curves.iter().map(|c| c.reversed))
        .collect::<Vec<_>>();
    let turned = |pieces: Vec<OffsetPiece>| {
        pieces
            .into_iter()
            .map(|p| match (&p.path, p.source) {
                (OffsetPath::Moved(c), Some(s)) if reversed[s] => OffsetPiece {
                    path: OffsetPath::Moved(c.reversed()),
                    source: p.source,
                },
                _ => p,
            })
            .collect::<Vec<_>>()
    };
    let kept = trim_offsets(
        &turned(raw.pieces),
        &raw.originals,
        options.distance,
        options.tolerance,
    )?;
    Ok(Offsets {
        pieces: turned(kept),
        originals: raw.originals,
    })
}

/// The corners inside the curve: the points between its ends where it may not be smooth (knots,
/// for a NURBS) and is not, in the order and with the headings the wire runs them.
fn kinks(c: &WireCurve) -> Vec<Corner> {
    let (lo, hi) = c.pcurve.domain();
    let mut found = c
        .pcurve
        .breaks(lo.0, hi.0)
        .into_iter()
        .filter(|&u| u > lo.0 && u < hi.0)
        .filter_map(|u| {
            // The curve is evaluated at a break as the stretch after it.
            let [before, after] =
                [u.next_down(), u].map(|u| c.pcurve.tangent(Umm(u)).normalize_or_zero());
            let at = c.pcurve.point(Umm(u)).0;
            match c.reversed {
                false => Corner::new(at, before, after),
                true => Corner::new(at, -after, -before),
            }
        })
        .collect::<Vec<_>>();
    if c.reversed {
        found.reverse();
    }
    found
}

/// The curve moved `right` to the right of the way the wire runs along it, running the way the
/// wire does.
/// Its parameters are the curve's own, from zero, whatever the pcurve's origin.
fn moved(c: &WireCurve, right: f64) -> Result<OffsetPath, SketchError> {
    // The right of the way the wire runs is the left of `u` where it runs against `u`.
    let side = if c.reversed { -right } else { right };
    let path = OffsetCurve::new(
        c.pcurve.curve().clone(),
        *c.pcurve.isometry().raw(),
        Vector3::Z,
        side,
    )?;
    Ok(OffsetPath::Moved(match c.reversed {
        true => path.reversed(),
        false => path,
    }))
}

fn stays_near_start(path: &OffsetPath, tolerance: f64) -> bool {
    path.stays_within(path.range(), tolerance)
}

/// The pieces joined end to start into wires, each run the way its pieces run. A piece is followed
/// by the piece that starts within `tolerance` of its end, where that piece is the only one to
/// start there and it is the only one to end there. A wire whose last piece is followed by its
/// first is closed. The wires come in the order of their first pieces.
pub fn offset_chains(pieces: &[Pcurve], tolerance: f64) -> Vec<Wire> {
    let ends = pieces
        .iter()
        .map(|c| {
            let (lo, hi) = c.domain();
            [c.point(lo).0, c.point(hi).0]
        })
        .collect::<Vec<[Point2; 2]>>();
    let near = |a: Point2, b: Point2| (a - b).length() <= tolerance;
    let only = |found: &mut dyn Iterator<Item = usize>| match (found.next(), found.next()) {
        (Some(k), None) => Some(k),
        _ => None,
    };
    let next = (0..pieces.len())
        .map(|i| {
            let j = only(&mut (0..pieces.len()).filter(|&j| near(ends[i][1], ends[j][0])))?;
            let back = only(&mut (0..pieces.len()).filter(|&k| near(ends[k][1], ends[j][0])))?;
            (back == i).then_some(j)
        })
        .collect::<Vec<_>>();
    let mut has_before = vec![false; pieces.len()];
    next.iter().flatten().for_each(|&j| has_before[j] = true);
    let mut used = vec![false; pieces.len()];
    let mut wires = Vec::new();
    // Open runs from the pieces nothing comes before, then the loops left.
    let firsts = (0..pieces.len())
        .filter(|&i| !has_before[i])
        .chain(0..pieces.len())
        .collect::<Vec<_>>();
    for first in firsts {
        if used[first] {
            continue;
        }
        let mut curves = Vec::new();
        let mut at = Some(first);
        let mut closed = false;
        while let Some(i) = at {
            if used[i] {
                closed = i == first;
                break;
            }
            used[i] = true;
            curves.push(WireCurve {
                pcurve: pieces[i].clone(),
                reversed: false,
            });
            at = next[i];
        }
        wires.push((first, Wire { curves, closed }));
    }
    wires.sort_by_key(|(first, _)| *first);
    wires.into_iter().map(|(_, w)| w).collect()
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Curve;
    use golf_core::geometry::NurbsCurve;
    use golf_spaces::Isometry2;
    use golf_spaces::Vector2;

    use super::*;

    #[test]
    fn a_path_with_a_lobe_between_its_quarters_is_kept() {
        let y = [0., 3. / 160., -13. / 320., 13. / 320., -3. / 160., 0.];
        let points = y
            .into_iter()
            .enumerate()
            .map(|(i, y)| Vector2::new(i as f64 * 0.001 / 5., 100. * y))
            .collect();
        let net = golf_core::nurbs::NurbsCurve::bezier(points).expect("a quintic");
        let curve = Curve::Nurbs(NurbsCurve::new(net).expect("finite curve"));
        let path = OffsetPath::Moved(
            OffsetCurve::new(curve, Isometry2::IDENTITY, Vector3::Z, 0.).expect("zero offset"),
        );
        assert!(!stays_near_start(&path, 0.01));
    }
}
