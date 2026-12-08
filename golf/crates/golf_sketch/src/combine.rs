/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Regions combined: each operand's curves cut where they meet the other's, the pieces kept by
//! which side of the other operand they are on, and joined into new regions.

use golf_core::geometry::Pcurve;
use golf_core::geometry::Placement;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Ranged;
use golf_spaces::Vector2;

use crate::Region;
use crate::SketchError;
use crate::Wire;
use crate::WireCurve;
use crate::regions;
use crate::wire::domain_of;
use crate::wire::joined;

/// How far off a piece both operands share, as a multiple of the tolerance, a point is taken to
/// see which side of it the other operand's area is on.
const OFF_SHARED: f64 = 10.;

/// How [`combine`] joins two sets of regions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combine {
    /// The area inside either.
    Fuse,
    /// The area inside the first and outside the second.
    Cut,
    /// The area inside both.
    Intersect,
}

/// Where a piece of one operand is against the other: a piece of a region's boundary in 2D, or a
/// region of a face in 3D.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Inside the other.
    Inside,
    /// Outside the other.
    Outside,
    /// On the other's boundary, with the other's inside on the same side as this one's.
    OnSame,
    /// On the other's boundary, with the other's inside on the other side.
    OnOpposite,
}

/// Whether `op` keeps a piece of operand `operand` (0 for the first) on `side` of the other, and
/// if so whether it turns the piece over, as a cut does the second operand's.
pub fn keeps(op: Combine, operand: usize, side: Side) -> Option<bool> {
    match (op, operand, side) {
        (Combine::Fuse, _, Side::Outside)
        | (Combine::Fuse | Combine::Intersect, 0, Side::OnSame)
        | (Combine::Intersect, _, Side::Inside)
        | (Combine::Cut, 0, Side::Outside | Side::OnOpposite) => Some(false),
        (Combine::Cut, 1, Side::Inside) => Some(true),
        _ => None,
    }
}

/// The regions `a` and `b` combined by `op`, ends joined within `tolerance`, as [`regions`] gives
/// them. The regions of each operand must not overlap one another. A result whose loops would
/// cross, or whose kept pieces do not close, is [`SketchError::Crossing`], and one with a part no
/// wider than the tolerance [`SketchError::Sliver`].
pub fn combine(
    a: &[Region],
    b: &[Region],
    op: Combine,
    tolerance: f64,
) -> Result<Vec<Region>, SketchError> {
    let curves = [boundary(a), boundary(b)];
    let domains = [a, b].map(|regions| {
        let wires = regions.iter().flat_map(wires_of).collect::<Vec<_>>();
        domain_of(&wires)
    });
    let pcurves = curves
        .each_ref()
        .map(|c| c.iter().map(|c| &c.pcurve).collect::<Vec<_>>());
    let cuts = meetings(&pcurves[0], Some(&pcurves[1]), tolerance);
    let mut kept = Vec::new();
    for k in 0..2 {
        for (curve, at) in curves[k].iter().zip(&cuts[k]) {
            for piece in pieces(curve, at, tolerance)? {
                if keeps(op, k, side(&piece, &domains[1 - k], tolerance)).is_some() {
                    kept.push(piece.pcurve);
                }
            }
        }
    }
    if kept.is_empty() {
        return Ok(Vec::new());
    }
    let wires = joined(&kept, tolerance).map_err(sliver)?;
    // Every piece kept bounds the result, so a piece left over means one was placed wrongly.
    if wires.iter().any(|w| !w.closed) {
        return Err(SketchError::Crossing);
    }
    let out = regions(&wires);
    let crossing = out.iter().any(|r| domain_of(&wires_of(r)).loops_cross());
    match crossing {
        true => Err(SketchError::Crossing),
        false => Ok(out),
    }
}

/// Where each curve of `a` meets each of `b`, as parameters on each, or where each of `a` meets
/// each other one where `b` is `None`.
pub(crate) fn meetings<'c>(
    a: &[&'c Pcurve],
    b: Option<&[&'c Pcurve]>,
    tolerance: f64,
) -> [Vec<Vec<f64>>; 2] {
    fn index<'c>(c: &[&'c Pcurve]) -> Vec<Ranged<'c, golf_spaces::Vector2, Pcurve>> {
        c.iter().map(|c| Ranged::new(*c, (0., c.span()))).collect()
    }
    let ia = index(a);
    let ib = b.map(index);
    let others = ib.as_deref().unwrap_or(&ia);
    let mut cuts = [vec![Vec::new(); a.len()], vec![Vec::new(); others.len()]];
    for (i, x) in ia.iter().enumerate() {
        let Some(near) = x.aabb().map(|b| b.grown(tolerance)) else {
            continue;
        };
        let first = if ib.is_none() { i + 1 } else { 0 };
        for (j, y) in others.iter().enumerate().skip(first) {
            if !y.aabb().is_some_and(|b| b.overlaps(&near)) {
                continue;
            }
            for meeting in x.intersections(y, tolerance) {
                cuts[0][i].extend(meeting.on_a());
                cuts[1][j].extend(meeting.on_b());
            }
        }
    }
    if ib.is_none() {
        let [mut own, theirs] = cuts;
        own.iter_mut().zip(theirs).for_each(|(o, t)| o.extend(t));
        return [own, Vec::new()];
    }
    cuts
}

/// A curve too short, or loops too thin, among pieces joined as a result: a part of it no wider
/// than the tolerance.
pub(crate) fn sliver(e: SketchError) -> SketchError {
    match e {
        SketchError::Short(_) | SketchError::NoWidth(_) => SketchError::Sliver,
        e => e,
    }
}

/// The pcurve over `(lo, hi)` of its `u`, itself where that is all of it.
pub(crate) fn part(pcurve: &Pcurve, (lo, hi): (f64, f64)) -> Result<Pcurve, SketchError> {
    Ok(match (lo, hi) == (0., pcurve.span()) {
        true => pcurve.clone(),
        false => pcurve.trimmed(lo, hi)?,
    })
}

pub(crate) fn wires_of(region: &Region) -> Vec<&Wire> {
    core::iter::once(&region.outer)
        .chain(&region.holes)
        .collect()
}

/// Every curve of the regions' wires, each run with its region's area on its left.
fn boundary(regions: &[Region]) -> Vec<WireCurve> {
    regions
        .iter()
        .flat_map(wires_of)
        .flat_map(|w| w.curves.iter().cloned())
        .collect()
}

/// The curve cut at the parameters `at`, leaving out cuts within `tolerance` of each other or of
/// its ends.
pub(crate) fn pieces(
    curve: &WireCurve,
    at: &[f64],
    tolerance: f64,
) -> Result<Vec<WireCurve>, SketchError> {
    let span = curve.pcurve.span();
    let mut cuts = at
        .iter()
        .copied()
        .filter(|&u| u > tolerance && u < span - tolerance)
        .collect::<Vec<_>>();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|later, earlier| *later - *earlier <= tolerance);
    if cuts.is_empty() {
        return Ok(vec![curve.clone()]);
    }
    let ends = core::iter::once(0.)
        .chain(cuts)
        .chain([span])
        .collect::<Vec<_>>();
    ends.windows(2)
        .map(|w| {
            Ok(WireCurve {
                pcurve: curve.pcurve.trimmed(w[0], w[1])?,
                reversed: curve.reversed,
            })
        })
        .collect()
}

/// Where the piece is against the operand whose loops make `other`.
fn side(piece: &WireCurve, other: &golf_core::geometry::Domain, tolerance: f64) -> Side {
    let pcurve: &Pcurve = &piece.pcurve;
    let middle = Umm(pcurve.span() / 2.);
    let p = pcurve.point(middle);
    match other.placement(p, tolerance) {
        Placement::Inside(_) => Side::Inside,
        Placement::Outside(_) => Side::Outside,
        Placement::On => {
            let along = match piece.reversed {
                false => pcurve.tangent(middle),
                true => -pcurve.tangent(middle),
            };
            let left = Vector2::new(-along.y, along.x).normalize();
            let off = UVmm(p.0 + left * (OFF_SHARED * tolerance));
            match other.placement(off, 0.) {
                Placement::Inside(_) => Side::OnSame,
                Placement::On | Placement::Outside(_) => Side::OnOpposite,
            }
        }
    }
}
