/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Curves projected onto faces, and sheets trimmed along cuts.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Placed;
use golf_core::geometry::PlacedRef;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::intersect::ProjectedCurve;
use golf_core::intersect::ProjectedCurveError;
use golf_core::intersect::Projection;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Owner;
use golf_core::part::Part;
use golf_core::part::SheetKey;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::OpError;
use crate::check::Empty;
use crate::split::FaceCut;

/// What [`trim_sheet`] keeps of a sheet once it is split along the cuts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrimKeep {
    /// The faces joined, other than across the cuts, to the face nearest the point.
    Containing(Point3),
    /// Every face but those [`TrimKeep::Containing`] keeps.
    NotContaining(Point3),
    /// Every face, with each face a cut crosses split along it, as
    /// [`split_faces`](crate::split_faces) splits it. The sheet stays one sheet, as the pieces of
    /// each face join along their cut.
    Both,
}

/// The refusal of a trim that would delete part of a body.
const BODY: OpError = OpError::Invalid(
    "trim_sheet trims sheets; turn the body into sheets with into_sheet first, or split its faces \
     with TrimKeep::Both",
);

/// The cuts that `projection` makes of the part of `curve` over `range` of its `u` on `faces` of
/// `part`, all in the part's coordinates: one for each run of the curve over which it lands inside
/// one face. Where it lands inside several, it keeps the one nearest the curve's point, as
/// [`line_surface_nearest`](golf_core::intersect::line_surface_nearest) chooses on each face's
/// surface; a face it lands on nowhere has no cut. With [`Nearest`](Projection::Nearest), a point
/// lands only where the line from the surface's nearest point to it is along the surface's normal,
/// within `tolerance`, so a point past the edge of a bounded surface lands nowhere. Runs are found
/// to steps over which the curve moves about `tolerance`, and each reaches one such step past its
/// face where the surface is still met; with [`Nearest`](Projection::Nearest), not past the edge of
/// the rectangle of parameters a bounded surface's projections stay inside, where the nearest
/// points turn a corner.
/// Refuses mesh faces and a tolerance that is not positive and finite. The default tolerance is
/// golf's base tolerance, or the rounding of the part's largest coordinate where that is larger.
///
/// # Errors
///
/// [`OpError::Tolerance`] when `tolerance` is not positive and finite. [`OpError::Invalid`] when
/// `range` does not increase within the curve's span, or the projection of a run misses its face's
/// surface. [`OpError::Unsupported`] when a face is a mesh, or a projected curve cannot be fitted.
/// [`OpError::Operation`] when a face is not of `part`. [`OpError::Project`] when a point cannot be
/// projected onto a face's surface. Other errors when a record cannot be read.
pub fn project_onto_faces(
    part: &Part,
    faces: &[FaceKey],
    curve: PlacedRef<'_, Curve<Vector3>>,
    range: (f64, f64),
    projection: Projection,
    tolerance: impl golf_spaces::IntoTolerance,
) -> Result<Vec<FaceCut>, OpError> {
    let tolerance = crate::check::tolerance_for(tolerance, [part])?;
    if !(0. <= range.0 && range.0 < range.1 && range.1 <= curve.span()) {
        return Err(OpError::Invalid(
            "a curve's range must increase within its span",
        ));
    }
    let surfaces = faces
        .iter()
        .map(|&face| {
            let surface = part.face(face)?.owned_surface()?;
            match *surface.as_geometry() {
                Surface::Mesh(_) => Err(OpError::Unsupported("projecting onto mesh faces")),
                _ => Ok(surface),
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut failed = None;
    // The distance from `point` to where the projection takes it inside face `i`.
    let distance = |i: usize, point: Point3| -> Result<Option<f64>, OpError> {
        let surface: &Placed<Surface> = &surfaces[i];
        let (uv, landed) = match projection {
            Projection::Nearest => {
                let uv = surface.project(&point, None)?;
                let landed = surface.point(uv);
                // Past a bounded surface's edge the nearest point is on that edge, off the normal.
                let off = point - landed;
                if surface
                    .outward_normal(uv, true)
                    .is_some_and(|n| (off - n * off.dot(n)).length() > tolerance)
                {
                    return Ok(None);
                }
                (uv, landed)
            }
            _ => match projection.meeting(point, surface.into(), tolerance) {
                Some(meeting) => (meeting.uv, meeting.point),
                None => return Ok(None),
            },
        };
        let holds = part.face(faces[i])?.holds(uv)?;
        Ok(holds.then(|| (landed - point).length()))
    };
    let mut nearest = |u: f64| {
        let point = curve.point(Umm(u));
        let found = (0..faces.len())
            .map(|i| Ok((i, distance(i, point)?)))
            .collect::<Result<Vec<_>, OpError>>();
        match found {
            Ok(found) => found
                .into_iter()
                .filter_map(|(i, d)| Some((i, d?)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i),
            Err(error) => {
                failed.get_or_insert(error);
                None
            }
        }
    };
    let step = golf_core::intersect::resolution(|u| curve.point(Umm(u)), range, tolerance);
    let runs = golf_core::intersect::label_runs(range, step, &mut nearest);
    if let Some(error) = failed {
        return Err(error);
    }
    runs.into_iter()
        .filter_map(|(face, run)| Some((face?, run)))
        .filter(|&(_, (lo, hi))| hi - lo > step)
        .map(|(i, (lo, hi))| {
            let wider = ((lo - step).max(range.0), (hi + step).min(range.1));
            let wider = match projection {
                Projection::Nearest => {
                    unclamped(curve, &surfaces[i], (lo, hi), wider, step, tolerance)?
                }
                _ => wider,
            };
            let project =
                |run| ProjectedCurve::over(curve, run, surfaces[i].clone(), projection, tolerance);
            let projected = match project(wider) {
                Err(miss @ ProjectedCurveError::Missed { .. }) => {
                    let middle = lo + (hi - lo) / 2.;
                    let meets = |u| {
                        projection
                            .meeting(curve.point(Umm(u)), (&*surfaces[i]).into(), tolerance)
                            .is_some()
                    };
                    if !meets(middle) {
                        return Err(unprojected(miss));
                    }
                    let inside_end = |mut outside: f64| {
                        if meets(outside) {
                            return outside;
                        }
                        let mut inside = middle;
                        while (outside - inside).abs()
                            > rounding::stop(step, rounding::range_size(lo, hi))
                        {
                            let half = inside + (outside - inside) / 2.;
                            if half == inside || half == outside {
                                break;
                            }
                            if meets(half) {
                                inside = half;
                            } else {
                                outside = half;
                            }
                        }
                        inside
                    };
                    project((inside_end(lo), inside_end(hi)))
                }
                found => found,
            }
            .map_err(unprojected)?;
            Ok(FaceCut {
                face: faces[i],
                curve: Arc::new(projected.pcurve().clone()),
                range: (0., projected.span()),
            })
        })
        .collect()
}

/// `wider`, a range around `run` of `curve`'s `u`, with each end moved back towards `run` to where
/// the nearest point of `surface` stops being clamped to the edge of the rectangle of parameters
/// that its projections stay inside. Past that edge the nearest point stays on it, so the nearest
/// points turn a corner there that a pcurve does not fit. Each end is found by halving until it is
/// within `rounding::stop` of `step`, the step of `u` over which the curve moves about the
/// tolerance. A side of the rectangle that collapses to a point within `tolerance`, as at a pole,
/// is not an edge: a curve goes on through it. `wider` is unchanged on a surface whose projections
/// are not clamped, in its periodic parameters, and where the middle of `run` is itself clamped.
fn unclamped(
    curve: PlacedRef<'_, Curve<Vector3>>,
    surface: &Placed<Surface>,
    run: (f64, f64),
    wider: (f64, f64),
    step: f64,
    tolerance: f64,
) -> Result<(f64, f64), OpError> {
    let Some([lo, hi]) = surface.geometry.clamped_rectangle() else {
        return Ok(wider);
    };
    let periods = surface.geometry.periods();
    let collapsed = surface.geometry.singularities(tolerance);
    let clamped = |u: f64| -> Result<bool, OpError> {
        let uv = surface.project(&curve.point(Umm(u)), None)?;
        Ok((0..2).filter(|&k| periods[k].is_none()).any(|k| {
            let [low_pole, high_pole] = collapsed[k];
            (low_pole.is_none() && uv.0[k] <= lo.0[k])
                || (high_pole.is_none() && uv.0[k] >= hi.0[k])
        }))
    };
    let middle = (run.0 + run.1) / 2.;
    if clamped(middle)? {
        return Ok(wider);
    }
    let stop = rounding::stop(step, rounding::range_size(wider.0, wider.1));
    let end = |outside: f64| -> Result<f64, OpError> {
        if !clamped(outside)? {
            return Ok(outside);
        }
        let (mut inside, mut outside) = (middle, outside);
        while (outside - inside).abs() > stop {
            let half = (inside + outside) / 2.;
            match clamped(half)? {
                true => outside = half,
                false => inside = half,
            }
        }
        Ok(inside)
    };
    Ok((end(wider.0)?, end(wider.1)?))
}

fn unprojected(error: ProjectedCurveError) -> OpError {
    match error {
        ProjectedCurveError::Missed { .. } => {
            OpError::Invalid("the projection of the curve misses the face's surface")
        }
        ProjectedCurveError::Fit(_) => OpError::Unsupported("a projected curve that does not fit"),
        ProjectedCurveError::Geometry(error) => error.into(),
    }
}

/// `sheet` of `part` split along `cuts`, as `split_faces` splits it, keeping what `keep` names.
///
/// - [`Both`](TrimKeep::Both) is [`split_faces`](crate::split_faces): it keeps every face, does
///   not read `sheet`, and splits a body's faces where a cut is on one.
/// - [`Containing`](TrimKeep::Containing) and [`NotContaining`](TrimKeep::NotContaining) need
///   each cut on a face of the sheet; a body's face is refused, naming
///   [`into_sheet`](crate::into_sheet). They refuse a cut whose face it leaves whole, and cuts
///   that leave the sheet in one piece. What is kept is one sheet for each set of its faces that
///   join through edges or vertices: the first keeps the sheet's key, and the others are new
///   sheets with its placement and colour.
///
/// # Errors
///
/// [`OpError::Invalid`] when a cut is on a face of another sheet, or, keeping by a point, on a face
/// of a body. Keeping by a point, also when no cut is inside its face, a cut does not divide its
/// face, or the sheet stays whole. [`OpError::Operation`] when a cut's face is not of the part, or,
/// keeping by a point, `sheet` is not. [`OpError::EmptyResult`] when the result has no faces.
/// [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open. Other errors
/// when [`split_faces`](crate::split_faces) cannot split a face along its cut.
pub fn trim_sheet(
    part: &mut Part,
    sheet: SheetKey,
    cuts: &[FaceCut],
    keep: TrimKeep,
) -> Result<OperationRecord, OpError> {
    part.edit_with_report(|operation| apply_trim_sheet(operation, sheet, cuts, keep).map(|_| ()))
}

/// [`trim_sheet`] in the caller's operation, validating its result, and giving the sheets kept.
/// With [`Both`](TrimKeep::Both), these are the sheets that have a face a cut split, with no
/// sheet given twice.
///
/// # Errors
///
/// [`OpError::Invalid`] when a cut is on a face of another sheet, or, keeping by a point, on a face
/// of a body. Keeping by a point, also when no cut is inside its face, a cut does not divide its
/// face, or the sheet stays whole. [`OpError::Operation`] when a cut's face is not of the part, or,
/// keeping by a point, `sheet` is not. [`OpError::EmptyResult`] when the result has no faces.
/// [`OpError::InvalidResult`], [`OpError::InsideOut`], [`OpError::CrossingLoops`] or
/// [`OpError::NotPositive`] when the result is not valid; the first three come in
/// [`OpError::Context`]. [`OpError::Opened`] when the result would leave a body open. Other errors
/// when [`split_faces`](crate::split_faces) cannot split a face along its cut.
pub fn apply_trim_sheet(
    operation: &mut Operation,
    sheet: SheetKey,
    cuts: &[FaceCut],
    keep: TrimKeep,
) -> Result<Vec<SheetKey>, OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let point = match keep {
            TrimKeep::Both => None,
            TrimKeep::Containing(point) | TrimKeep::NotContaining(point) => Some(point),
        };
        for cut in cuts {
            match (crate::solids::face_owner(part, cut.face)?, point) {
                (Owner::Body(_), None) => {}
                (Owner::Body(_), Some(_)) => return Err(BODY),
                (Owner::Sheet(other), _) if other == sheet => {}
                _ => return Err(OpError::Invalid("a cut is on a face of another sheet")),
            }
        }
        if point.is_some() {
            part.sheet(sheet)?;
        }
        let splits =
            crate::split::apply_split_faces(operation, cuts, golf_core::part::BASE_TOLERANCE)?;
        let part = operation.part()?;
        let Some(point) = point else {
            return Ok(splits
                .faces
                .iter()
                .flat_map(|(_, pieces)| pieces)
                .filter_map(|&f| match crate::solids::face_owner(part, f) {
                    Ok(Owner::Sheet(key)) => Some(key),
                    _ => None,
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect());
        };
        if splits.faces.iter().any(|(_, pieces)| pieces.len() < 2) {
            return Err(OpError::Invalid(
                "a projected curve does not divide its face",
            ));
        }
        let first = splits
            .faces
            .iter()
            .flat_map(|(_, pieces)| pieces)
            .next()
            .ok_or(OpError::Invalid("no cut has a part inside its face"))?;
        let Owner::Sheet(sheet) = crate::solids::face_owner(part, *first)? else {
            return Err(OpError::Invalid("a cut is on a face of another sheet"));
        };
        let shell = part.sheet(sheet)?.shell;
        let faces = part.shell_record(shell)?.face_keys().collect::<Vec<_>>();
        let sides = sides(part, &faces, &splits.edges)?;
        if sides.len() < 2 {
            return Err(OpError::Invalid("the cuts leave the sheet in one piece"));
        }
        let target = golf_spaces::typed::Point::<golf_spaces::Part, 3>::from_raw(point);
        let nearest = faces
            .iter()
            .map(|&f| {
                let (_, on) = part.face(f)?.nearest(target)?;
                Ok::<_, OpError>((f, (on.raw() - point).length()))
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(f, _)| f)
            .ok_or(OpError::Invalid("a sheet with no faces"))?;
        let containing = sides
            .iter()
            .find(|side| side.contains(&nearest))
            .ok_or(OpError::Invalid("a face on no side of the cuts"))?;
        let removed = faces
            .iter()
            .copied()
            .filter(|f| containing.contains(f) != matches!(keep, TrimKeep::Containing(_)))
            .collect::<BTreeSet<_>>();
        let kept = faces
            .iter()
            .copied()
            .filter(|f| !removed.contains(f))
            .collect::<Vec<_>>();
        let sets = part.joined_faces(&kept)?;
        let owner = Owner::Sheet(sheet);
        let placement = part.owner_placement(owner)?;
        let colour = part.owner_colour(owner)?;
        let mut batch = operation.batch()?;
        // The sheet first: setting its shell's faces revises it.
        let mut made = vec![batch.sheet(sheet)?];
        for (i, set) in sets.into_iter().enumerate() {
            match i {
                0 => {
                    let faces = set
                        .into_iter()
                        .map(|f| batch.face(f))
                        .collect::<Result<Vec<_>, _>>()?;
                    let shell = batch.shell(shell)?;
                    batch.set_shell_faces(shell, faces)?;
                }
                _ => made.push(crate::sheets::add_sheet_of(
                    &mut batch,
                    set,
                    placement,
                    colour,
                    crate::sheets::MadeFrom::Piece(Entity::Sheet(sheet)),
                )?),
            }
        }
        for f in removed {
            let face = batch.face(f)?;
            batch.remove_face(face)?;
        }
        let made = crate::sheets::installed_sheets(batch, made)?;
        operation.remove_unused()?;
        crate::check::validate(operation, Empty::Refused)?;
        Ok(made)
    })
}

/// `faces` in sets that join through edges other than `cuts`.
fn sides(
    part: &Part,
    faces: &[FaceKey],
    cuts: &[golf_core::part::EdgeKey],
) -> Result<Vec<BTreeSet<FaceKey>>, OpError> {
    let cuts = cuts.iter().copied().collect::<BTreeSet<_>>();
    let mut by_edge = BTreeMap::<golf_core::part::EdgeKey, Vec<usize>>::new();
    for (i, &face) in faces.iter().enumerate() {
        for coedge in part.face_record(face)?.loops().iter().flatten() {
            let edge = coedge.edge_key();
            if !cuts.contains(&edge) {
                by_edge.entry(edge).or_default().push(i);
            }
        }
    }
    let mut parent = (0..faces.len()).collect::<Vec<_>>();
    for users in by_edge.values() {
        for pair in users.windows(2) {
            crate::assemble::join(&mut parent, pair[0], pair[1]);
        }
    }
    let mut sets = BTreeMap::<usize, BTreeSet<FaceKey>>::new();
    for (i, &face) in faces.iter().enumerate() {
        sets.entry(crate::assemble::root(&mut parent, i))
            .or_default()
            .insert(face);
    }
    Ok(sets.into_values().collect())
}
