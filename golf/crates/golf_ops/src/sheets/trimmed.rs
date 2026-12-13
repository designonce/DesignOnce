/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Sheets of one face on a surface, bounded by loops of curves in the surface's parameters.

use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Domain;
use golf_core::geometry::Line;
use golf_core::geometry::LoopKind;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::meet;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_spaces::Point2;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::rounding;

use crate::OpError;
use crate::assemble::Assembler;
use crate::assemble::Run;
use crate::check::Empty;

/// The low and high value of `u` and of `v` past which a surface has no points, where it has one.
type Limits = [[Option<f64>; 2]; 2];

/// A part of one sheet, the face on `surface` that `loops` of pcurves bound, and its record. The
/// face's normal is the surface's where `same_sense`, and each loop has the face on its left.
///
/// # Errors
///
/// [`OpError::Tolerance`] when `tolerance` is not positive and finite. [`OpError::Invalid`] when a
/// loop has no curves or does not close, or a curve leaves the surface's parameters. It is also
/// [`OpError::Invalid`] when an outer loop does not have the face on its left, or a hole does. On a
/// surface closed in both parameters, the way a loop runs is not checked. Other errors when the
/// face cannot be built or the result is not valid.
pub fn face_on_surface(
    surface: Placed<Surface>,
    same_sense: bool,
    loops: &[Vec<Arc<Pcurve>>],
    tolerance: f64,
) -> Result<(Part, OperationRecord), OpError> {
    let mut operation = Operation::construction()?;
    add_face_on_surface(&mut operation, surface, same_sense, loops, tolerance)?;
    crate::check::checked(operation, Empty::Refused)
}

pub(crate) fn add_face_on_surface(
    operation: &mut Operation,
    surface: Placed<Surface>,
    same_sense: bool,
    loops: &[Vec<Arc<Pcurve>>],
    tolerance: f64,
) -> Result<(), OpError> {
    check_tolerance(tolerance)?;
    if loops.iter().any(Vec::is_empty) {
        return Err(OpError::Invalid("a loop of a face has no trim curves"));
    }
    let limits = limits(&surface.geometry, tolerance);
    if leaves(loops.iter().flatten().map(|p| &**p), &limits) {
        return Err(OpError::Invalid(
            "a trim curve leaves its surface's parameters",
        ));
    }
    let surface = Arc::new(surface);
    let runs = loops
        .iter()
        .map(|l| l.iter().map(|p| raised(&surface, p)).collect())
        .collect::<Result<Vec<Vec<Run>>, OpError>>()?;
    if !runs.iter().all(|l| closes(l, tolerance)) {
        return Err(OpError::Invalid("a loop of trim curves does not close"));
    }
    let face = {
        let mut batch = operation.batch()?;
        let mut assembler = Assembler::with_merge(&mut batch, tolerance, tolerance);
        let coedges = runs
            .iter()
            .map(|l| l.iter().map(|r| assembler.coedge(r)).collect())
            .collect::<Result<Vec<Vec<_>>, OpError>>()?;
        // An end merges into the first vertex within `tolerance`, so ends that `closes` accepts
        // can still land on two vertices.
        let joined = runs.iter().all(|l| {
            l.iter().zip(l.iter().cycle().skip(1)).all(|(a, b)| {
                let end = assembler.made_at(&a.end());
                end.is_some() && end == assembler.made_at(&b.start())
            })
        });
        if !joined {
            return Err(OpError::Invalid("a loop of trim curves does not close"));
        }
        let face = assembler
            .edit
            .add_placed_face(&surface, same_sense, coedges, tolerance)?;
        let shell = assembler.edit.add_shell(vec![face])?;
        assembler.edit.add_sheet(shell, None)?;
        batch.materialize()?.face(face)?
    };
    let changes = crate::seams::remove_face_seams(operation, [face])?;
    let face = changes.face(face)?.ok_or(OpError::EmptyResult)?;
    // On a surface closed in both parameters a loop that runs the other way bounds the face
    // round the rest of the surface instead.
    if !closed(&surface.geometry, tolerance) && !runs_as_stated(operation.part()?, face)? {
        return Err(OpError::Invalid(
            "an outer loop must run with the face on its left, and a hole the other way",
        ));
    }
    Ok(())
}

/// [`face_on_surface`] over the whole rectangle of parameters `[u0, v0, u1, v1]`. A side along a
/// pole or an apex has no edge. Where the rectangle spans a whole period, the two sides across it
/// have no edge, and each other side is a loop of its own.
///
/// # Errors
///
/// [`OpError::Invalid`] when a value of `rectangle` is not finite, a low end is not below its high
/// end, or the rectangle is wider than the surface's period. Otherwise the errors of
/// [`face_on_surface`].
pub fn face_on_domain(
    surface: Placed<Surface>,
    same_sense: bool,
    rectangle: [f64; 4],
    tolerance: f64,
) -> Result<(Part, OperationRecord), OpError> {
    let mut operation = Operation::construction()?;
    add_face_on_domain(&mut operation, surface, same_sense, rectangle, tolerance)?;
    crate::check::checked(operation, Empty::Refused)
}

pub(crate) fn add_face_on_domain(
    operation: &mut Operation,
    surface: Placed<Surface>,
    same_sense: bool,
    [u0, v0, u1, v1]: [f64; 4],
    tolerance: f64,
) -> Result<(), OpError> {
    check_tolerance(tolerance)?;
    if !([u0, v0, u1, v1].iter().all(|x| x.is_finite()) && u0 < u1 && v0 < v1) {
        return Err(OpError::Invalid(
            "a domain's ends must be finite, each low end below its high end",
        ));
    }
    let periods = surface.geometry.periods();
    let ranges = [[u0, u1], [v0, v1]];
    let mut whole = [false; 2];
    for (axis, [lo, hi]) in ranges.into_iter().enumerate() {
        if let Some(period) = periods[axis] {
            if hi - lo > period + rounding::period_margin(lo, hi, period) {
                return Err(OpError::Invalid("a domain wider than its surface's period"));
            }
            whole[axis] = rounding::is_whole_period(lo, hi, period);
        }
    }
    let singular = surface.geometry.singularities(tolerance);
    // Whether the side at `side` (0 low, 1 high) of parameter `axis` has no edge.
    let collapsed = |axis: usize, side: usize| {
        let [lo, hi] = ranges[axis];
        whole[axis]
            || singular[axis][side].is_some_and(|s| {
                rounding::params_equal(ranges[axis][side], s, rounding::range_size(lo, hi))
            })
    };
    let corners = [
        Point2::new(u0, v0),
        Point2::new(u1, v0),
        Point2::new(u1, v1),
        Point2::new(u0, v1),
    ];
    // Side `i` runs from corner `i` to the next, anticlockwise: along `v = v0`, `u = u1`,
    // `v = v1` and `u = u0`.
    let kept = [(1, 0), (0, 1), (1, 1), (0, 0)]
        .into_iter()
        .enumerate()
        .filter(|&(_, (axis, side))| !collapsed(axis, side))
        .map(|(i, _)| {
            let (from, to) = match same_sense {
                true => (corners[i], corners[(i + 1) % 4]),
                false => (corners[(i + 1) % 4], corners[i]),
            };
            let (line, placement) = Line::between(&from, &to)?;
            Ok(Arc::new(Pcurve::new(
                Curve::Line(line),
                Rigid::new(placement)?,
            )))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    let mut loops: Vec<Vec<_>> = match whole.contains(&true) {
        true => kept.into_iter().map(|side| vec![side]).collect(),
        false => vec![kept].into_iter().filter(|l| !l.is_empty()).collect(),
    };
    if !same_sense {
        loops.iter_mut().for_each(|l| l.reverse());
    }
    add_face_on_surface(operation, surface, same_sense, &loops, tolerance)
}

fn check_tolerance(tolerance: f64) -> Result<(), OpError> {
    golf_spaces::Tolerance::given(tolerance)?;
    Ok(())
}

fn limits(surface: &Surface, tolerance: f64) -> Limits {
    let periods = surface.periods();
    let rectangle = surface.clamped_rectangle();
    let singular = surface.singularities(tolerance);
    std::array::from_fn(|axis| match periods[axis] {
        Some(_) => [None, None],
        None => [0, 1].map(|side| rectangle.map(|r| r[side].0[axis]).or(singular[axis][side])),
    })
}

/// Whether a point of `pcurves` is not finite at an end of a chord leaf, or is past `limits` by
/// more than the rounding of that parameter's limits and leaf ends.
fn leaves<'p>(pcurves: impl Iterator<Item = &'p Pcurve>, limits: &Limits) -> bool {
    let leaves = pcurves
        .flat_map(|p| {
            let (Umm(from), Umm(to)) = p.domain();
            p.chord_leaves((from, to))
                .into_iter()
                .map(move |leaf| (p, leaf))
        })
        .collect::<Vec<_>>();
    let ends = || leaves.iter().flat_map(|(_, leaf)| leaf.ends);
    ends().any(|uv| !uv.is_finite())
        || (0..2).any(|axis| {
            let [low, high] = limits[axis];
            // A parameter limited on one side has no range of its own, so the points give the size.
            let size = low
                .into_iter()
                .chain(high)
                .chain(ends().map(|uv| uv[axis]))
                .fold(0., |size: f64, x| size.max(x.abs()));
            let bound = rounding::of(size);
            let stop = rounding::stop(bound, size);
            let direction = [Vector2::X, Vector2::Y][axis];
            leaves.iter().any(|(p, leaf)| {
                let [least, most] =
                    [f64::min, f64::max].map(|pick| pick(leaf.ends[0][axis], leaf.ends[1][axis]));
                let sag = leaf.bounds.sag;
                // Where the leaf's bounds reach past a limit, its extreme along the axis decides.
                let extreme =
                    |side: usize| meet::extent(*p, leaf.domain, direction, stop)[side].value;
                low.is_some_and(|lo| lo - (least - sag) > bound && lo - extreme(0) > bound)
                    || high.is_some_and(|hi| (most + sag) - hi > bound && extreme(1) - hi > bound)
            })
        })
}

fn closed(surface: &Surface, tolerance: f64) -> bool {
    let periods = surface.periods();
    let singular = surface.singularities(tolerance);
    (0..2).all(|axis| periods[axis].is_some() || singular[axis].iter().all(Option::is_some))
}

/// Whether each loop of the one face of `part` that is inside an even number of its other loops
/// is outer, and each inside an odd number inner.
fn runs_as_stated(part: &Part, face: golf_core::part::FaceKey) -> Result<bool, OpError> {
    let domain = part.face(face)?.domain()?;
    let domain = domain.parametric().ok_or(OpError::Unsupported(
        "a sheet whose face has a facet domain",
    ))?;
    let loops = domain.domain.loops();
    let alone = loops
        .iter()
        .map(|l| Domain::new(vec![l.clone()]))
        .collect::<Vec<_>>();
    Ok(loops.iter().enumerate().all(|(i, l)| {
        let Some(coedge) = l.coedges.first() else {
            return true;
        };
        let (from, to) = coedge.ends();
        let on = coedge.pcurve.point(Umm((from.0 + to.0) / 2.));
        let around = alone
            .iter()
            .enumerate()
            .filter(|&(j, other)| j != i && other.winding(on) != 0)
            .count();
        (l.kind == LoopKind::Outer) == (around % 2 == 0)
    }))
}

fn raised(surface: &Arc<Placed<Surface>>, pcurve: &Pcurve) -> Result<Run, OpError> {
    let pcurve = pcurve.clone().rebased();
    let curve = SpaceCurve::on_surface(surface.clone(), pcurve.clone())?;
    Ok(Run {
        curve: Arc::new(curve),
        from: 0.,
        to: pcurve.span(),
        pcurve: Some(Arc::new(pcurve)),
        source: None,
    })
}

fn closes(runs: &[Run], tolerance: f64) -> bool {
    runs.iter()
        .zip(runs.iter().cycle().skip(1))
        .all(|(a, b)| (a.end() - b.start()).length() <= tolerance)
}
