/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Faces sewn into sheets along edges that lie within a tolerance, and sheets closed into solids.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;
use std::hash::Hash;
use std::sync::Arc;

use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::part::BatchEntity;
use golf_core::part::BatchRef;
use golf_core::part::BodyKey;
use golf_core::part::Colour;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceDomain;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::PartKey;
use golf_core::part::Reason;
use golf_core::part::SheetKey;
use golf_core::part::SourceEntity;
use golf_core::part::VertexKey;
use golf_spaces::IntoTolerance;
use golf_spaces::Point3;

use crate::OpError;
use crate::Opened;
use crate::assemble::Assembler;
use crate::assemble::Run;
use crate::assemble::adjacent_cells;
use crate::assemble::join;
use crate::assemble::root;
use crate::check::Empty;
use crate::check::checked;
use crate::check::tolerance_for;

/// A part of the sheets `faces` sew into, and its record. An edge on one face is first split at
/// each vertex within `tolerance` of a point inside it, unless a face that uses a piece's edge
/// would have loops that cross after sewing. Edges and vertices within `tolerance`
/// of each other become one. Each merged edge or vertex starts at the largest tolerance of the
/// source edges it joins, and takes the largest gap it closed where that is more. Each set of
/// faces that join through edges or vertices is one sheet, its faces turned to face one way, and a
/// closed sheet faces out. The sheets are in the order of their first faces. The default tolerance
/// is golf's base tolerance, or the rounding of the largest coordinate where that is larger.
///
/// # Errors
///
/// [`OpError::Tolerance`] when `tolerance` is not positive and finite. [`OpError::Invalid`] when
/// `faces` is empty, more than two faces meet at an edge after sewing, or the faces cannot all face
/// one way. [`OpError::Context`] around [`OpError::Invalid`], naming the face's part, when a face
/// narrower than `tolerance` has loops that cross after its edges merge. [`OpError::Unsupported`]
/// when the way a closed sheet faces cannot be decided. [`OpError::Operation`] when a face is not
/// a face of its part. Other errors when a record of a part cannot be read or the result is not
/// valid.
pub fn sew(
    faces: &[(&Part, FaceKey)],
    tolerance: impl IntoTolerance,
) -> Result<(Part, OperationRecord), OpError> {
    sew_limited(faces, tolerance, &SewLimits::default())
}

/// The vertices and edges [`sew_limited`] may join, each with the key of its part. `None` lets
/// every vertex, or every edge, join.
#[derive(Clone, Debug, Default)]
pub struct SewLimits {
    /// The vertices that may join, or `None` for every vertex.
    pub vertices: Option<Vec<(PartKey, VertexKey)>>,
    /// The edges that may join, or `None` for every edge.
    pub edges: Option<Vec<(PartKey, EdgeKey)>>,
}

/// [`sew`], where two vertices join only if one of them is in `limits.vertices`, and two edges
/// join only if one of them is in `limits.edges`. A vertex or edge that joins a listed one is
/// listed from then on. Only an edge in `limits.edges` is split at a vertex; the vertex, and the
/// vertex and edges the split makes, are listed from then on.
///
/// # Errors
///
/// The errors of [`sew`].
pub fn sew_limited(
    faces: &[(&Part, FaceKey)],
    tolerance: impl IntoTolerance,
    limits: &SewLimits,
) -> Result<(Part, OperationRecord), OpError> {
    let (operation, _) = sewn(faces, tolerance, limits)?;
    checked(operation, Empty::Refused)
}

/// [`sew`], with each sheet made a solid.
///
/// # Errors
///
/// [`OpError::Opened`] when a sheet is open. It holds the result, with its closed sheets as solids
/// and its open ones as sheets. Otherwise the errors of [`sew`].
pub fn sew_solid(
    faces: &[(&Part, FaceKey)],
    tolerance: impl IntoTolerance,
) -> Result<(Part, OperationRecord), OpError> {
    let (mut operation, sheets) = sewn(faces, tolerance, &SewLimits::default())?;
    as_bodies(&mut operation, &sheets)?;
    checked(operation, Empty::Refused)
}

/// Replaces `sheet` with a solid: its free edges sewn as [`sew`] sews, then the sheet closed and
/// turned to face out. A free edge whose ends lie within `tolerance` of each other and of its
/// middle is left out of its face first, so that its ends join, where the faces then sew and none
/// folds. A sheet with no free edge keeps its faces.
///
/// # Errors
///
/// [`OpError::Opened`] when the sheet does not close. It holds a detached copy of the part as it
/// was, a record of no change and `sheet`. [`OpError::Tolerance`] when `tolerance` is not positive
/// and finite. [`OpError::Invalid`] when the sheet closes into more than one solid, more than two
/// faces meet at an edge after sewing, or the faces cannot all face one way.
/// [`OpError::Context`] around [`OpError::Invalid`], naming the sheet's part, when a face narrower
/// than `tolerance` has loops that cross after its edges merge. [`OpError::Unsupported`] when the
/// way the closed sheet faces cannot be decided. [`OpError::Operation`] when `sheet` is not a sheet
/// of the part. Other errors when a record of the part cannot be read or the result is not valid.
pub fn into_solid(
    part: &mut Part,
    sheet: SheetKey,
    tolerance: impl IntoTolerance,
) -> Result<(BodyKey, OperationRecord), OpError> {
    let tolerance = tolerance_for(tolerance, [&*part])?;
    let mut body = None;
    let record = part.edit_with_report(|operation| {
        body = Some(apply_into_solid(operation, sheet, tolerance)?);
        Ok::<_, OpError>(())
    })?;
    let body = body.ok_or(OpError::EmptyResult)?;
    Ok((body, record))
}

/// [`into_solid`] in the caller's operation, validating its result.
///
/// # Errors
///
/// The errors of [`into_solid`].
pub fn apply_into_solid(
    operation: &mut Operation,
    sheet: SheetKey,
    tolerance: impl IntoTolerance,
) -> Result<BodyKey, OpError> {
    let tolerance = tolerance_for(tolerance, [operation.part()?])?;
    // A detached copy outlives this operation, which the error fails, and keeps its keys.
    let (unchanged, _) = operation.detach_working()?;
    let record = operation.report()?;
    match closed_into_solid(operation, sheet, tolerance) {
        Ok(bodies) => match bodies.as_slice() {
            [body] => Ok(*body),
            _ => Err(OpError::Invalid(
                "a sheet that closes into more than one solid",
            )),
        },
        Err(OpError::Opened(_)) => Err(OpError::Opened(Box::new(Opened {
            part: Arc::new(unchanged),
            record,
            sheets: vec![sheet],
        }))),
        Err(error) => Err(error),
    }
}

/// The solids `sheet` sews and closes into, or [`OpError::Opened`] where it does not close.
fn closed_into_solid(
    operation: &mut Operation,
    sheet: SheetKey,
    tolerance: f64,
) -> Result<Vec<BodyKey>, OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let record = part.sheet(sheet)?;
        let (shell, colour, placement) = (record.shell, record.colour, record.placement);
        let sheets = match part.shell_record(shell)?.closed_by_face_uses() {
            true => vec![sheet],
            false => {
                let faces = part.shell_record(shell)?.face_keys().collect::<Vec<_>>();
                let crossed = faces
                    .iter()
                    .map(|&face| Ok((part.key(), loops_cross(part, face)?)))
                    .collect::<Result<Vec<_>, OpError>>()?;
                let (patches, runs): (Vec<_>, Vec<_>) = faces
                    .iter()
                    .map(|&face| patch(part, face, Source::Own(Entity::Face(face))))
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .unzip();
                let given = faces
                    .iter()
                    .map(|&face| run_joins(part, face, &SewLimits::default()))
                    .collect::<Result<Vec<_>, _>>()?;
                // Splits are tried on a copy of the part, as a failed step fails the operation.
                let trial_sew = |split: &Split| {
                    let mut trial = Operation::new(part.detach()?.0)?;
                    let sewn = sew_runs(
                        &mut trial,
                        &split.patches,
                        &split.runs,
                        None,
                        tolerance,
                        colour,
                        placement,
                        Sewing::Explicit,
                    )?;
                    Ok::<_, OpError>((trial, sewn))
                };
                let splits = |patches: &[Patch], runs: &[Vec<f64>], given: &[Vec<RunJoins>]| {
                    let mut keep = HashSet::new();
                    loop {
                        let split = split_runs(patches, runs, given, tolerance, &keep);
                        if !split.any() {
                            return Ok::<_, OpError>(split);
                        }
                        let (trial, sewn) = trial_sew(&split)?;
                        let folding = folding_splits(trial.part()?, &sewn, &crossed, &split)?;
                        if folding.iter().all(|run| keep.contains(run)) {
                            return Ok(split);
                        }
                        keep.extend(folding);
                    }
                };
                // Short free runs are left out only where the faces then sew and none folds;
                // otherwise they are kept, and sewing them gives the result or the error.
                let dropped = without_free_points(&patches, &runs, &given, tolerance)
                    .map(|(patches, runs, given)| {
                        let split = splits(&patches, &runs, &given)?;
                        let (trial, sewn) = trial_sew(&split)?;
                        refuse_folded(trial.part()?, &sewn.faces, &crossed)?;
                        Ok::<_, OpError>(split)
                    })
                    .and_then(Result::ok);
                let split = match dropped {
                    Some(split) => split,
                    None => splits(&patches, &runs, &given)?,
                };
                let sewn = sew_runs(
                    operation,
                    &split.patches,
                    &split.runs,
                    None,
                    tolerance,
                    colour,
                    placement,
                    Sewing::Explicit,
                )?;
                refuse_folded(operation.part()?, &sewn.faces, &crossed)?;
                let changes = remove_sheet(operation, sheet)?;
                sewn.sheets
                    .into_iter()
                    .map(|sheet| Ok(changes.sheet(sheet)?.unwrap_or(sheet)))
                    .collect::<Result<Vec<_>, OpError>>()?
            }
        };
        let sheets = turn_outward(operation, &sheets)?;
        let bodies = as_bodies(operation, &sheets)?;
        crate::check::validate(operation, Empty::Refused)?;
        Ok(bodies)
    })
}

/// Removes `sheet`, its shell and its faces, and every edge, vertex and geometry no longer used,
/// and gives the changes the removal made to other keys.
pub(super) fn remove_sheet(
    operation: &mut Operation,
    sheet: SheetKey,
) -> Result<golf_core::part::ChangeMap, OpError> {
    let part = operation.part()?;
    let shell = part.sheet(sheet)?.shell;
    let faces = part.shell_record(shell)?.face_keys().collect::<Vec<_>>();
    let mut batch = operation.batch()?;
    let owner = batch.sheet(sheet)?;
    batch.remove_owner(owner.into())?;
    let shell = batch.shell(shell)?;
    batch.remove_shell(shell)?;
    for face in faces {
        let face = batch.face(face)?;
        batch.remove_face(face)?;
    }
    let changes = batch.materialize()?.changes().clone();
    operation.remove_unused()?;
    Ok(changes)
}

/// The operation that makes a part of the sheets `faces` sew into, as [`sew`] does, and the
/// sheets.
fn sewn(
    faces: &[(&Part, FaceKey)],
    tolerance: impl IntoTolerance,
    limits: &SewLimits,
) -> Result<(Operation, Vec<SheetKey>), OpError> {
    let tolerance = tolerance_for(tolerance, faces.iter().map(|&(part, _)| part))?;
    if faces.is_empty() {
        return Err(OpError::Invalid("no faces given"));
    }
    let mut seen = HashSet::new();
    let faces = faces
        .iter()
        .filter(|(part, face)| seen.insert((part.key(), *face)))
        .collect::<Vec<_>>();
    let crossed = faces
        .iter()
        .map(|&&(part, face)| Ok((part.key(), loops_cross(part, face)?)))
        .collect::<Result<Vec<_>, OpError>>()?;
    let (patches, runs): (Vec<_>, Vec<_>) = faces
        .iter()
        .map(|&&(part, face)| patch(part, face, Source::Other(part.source(Entity::Face(face))?)))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .unzip();
    let joins = faces
        .iter()
        .map(|&&(part, face)| run_joins(part, face, limits))
        .collect::<Result<Vec<_>, _>>()?;
    let limited = limits.vertices.is_some() || limits.edges.is_some();
    let mut keep = HashSet::new();
    loop {
        let split = split_runs(&patches, &runs, &joins, tolerance, &keep);
        let mut operation = Operation::construction()?;
        let sewn = sew_runs(
            &mut operation,
            &split.patches,
            &split.runs,
            limited.then_some(split.joins.as_slice()),
            tolerance,
            None,
            golf_core::geometry::BodyPlacement::identity(),
            Sewing::Explicit,
        )?;
        let folding = folding_splits(operation.part()?, &sewn, &crossed, &split)?;
        if folding.iter().all(|run| keep.contains(run)) {
            refuse_folded(operation.part()?, &sewn.faces, &crossed)?;
            let sheets = turn_outward(&mut operation, &sewn.sheets)?;
            // Marks stay on their faces; sewing never joins them.
            let mut parts = Vec::<&Part>::new();
            for &&(part, _) in &faces {
                if !parts.iter().any(|p| p.key() == part.key()) {
                    parts.push(part);
                }
            }
            crate::marks::settle_marks(&mut operation, &parts)?;
            return Ok((operation, sheets));
        }
        keep.extend(folding);
    }
}

/// The given runs, by face and place in loop order, whose split made an edge that a face of
/// `sewn` folded by sewing uses: one whose loops cross where, by `given` (its part, and whether
/// its loops crossed), those of the face it was made from did not.
fn folding_splits(
    part: &Part,
    sewn: &Sewn,
    given: &[(PartKey, bool)],
    split: &Split,
) -> Result<Vec<(usize, usize)>, OpError> {
    let mut folded = HashSet::new();
    for ((&face, &(_, crossed)), edges) in sewn.faces.iter().zip(given).zip(&sewn.edges) {
        if !crossed && loops_cross(part, face)? {
            folded.extend(edges.iter().copied());
        }
    }
    Ok(sewn
        .edges
        .iter()
        .zip(&split.origins)
        .enumerate()
        .flat_map(|(i, (edges, origins))| {
            edges
                .iter()
                .zip(origins)
                .filter(|&(edge, &(_, piece))| piece && folded.contains(edge))
                .map(move |(_, &(origin, _))| (i, origin))
        })
        .collect())
}

/// Refuses, as `Invalid` in the context of its given face's part, a face of `made` whose loops
/// cross after sewing where those of the face it was made from, by `given` (its part, and whether
/// its loops crossed), did not: its edges merged across it.
fn refuse_folded(part: &Part, made: &[FaceKey], given: &[(PartKey, bool)]) -> Result<(), OpError> {
    for (&face, &(from, crossed)) in made.iter().zip(given) {
        if !crossed && loops_cross(part, face)? {
            return Err(OpError::Context {
                part: from,
                source: Box::new(OpError::Invalid(
                    "a face narrower than the sewing tolerance",
                )),
            });
        }
    }
    Ok(())
}

/// Whether the loops of `face` cross, as its domain finds. A face whose domain is not found is
/// left to the result's validation.
fn loops_cross(part: &Part, face: FaceKey) -> Result<bool, OpError> {
    Ok(matches!(
        part.face(face)?.domain().ok().as_deref(),
        Some(FaceDomain::Parametric(d)) if d.domain.loops_cross()
    ))
}

/// The vertices and the edge a run of a given face is on, and whether each may join others.
#[derive(Clone, Copy)]
struct RunJoins {
    /// At the run's start and end; `None` at an end a split made.
    vertices: [Option<(PartKey, VertexKey)>; 2],
    ends: [bool; 2],
    edge: (PartKey, EdgeKey),
    free: bool,
}

/// What may join of each run of `face`, in loop order, under `limits`.
fn run_joins(part: &Part, face: FaceKey, limits: &SewLimits) -> Result<Vec<RunJoins>, OpError> {
    let at = part.key();
    let vertex = |v: VertexKey| {
        limits
            .vertices
            .as_ref()
            .is_none_or(|l| l.contains(&(at, v)))
    };
    let edge = |e: EdgeKey| limits.edges.as_ref().is_none_or(|l| l.contains(&(at, e)));
    part.face_record(face)?
        .loops()
        .iter()
        .flatten()
        .map(|c| {
            let [a, b] = part.edge_record(c.edge.key)?.ends();
            let [a, b] = if c.reversed { [b, a] } else { [a, b] };
            Ok(RunJoins {
                vertices: [Some((at, a)), Some((at, b))],
                ends: [vertex(a), vertex(b)],
                edge: (at, c.edge.key),
                free: edge(c.edge.key),
            })
        })
        .collect()
}

/// Patches with their runs' tolerances and joins.
type Kept = (Vec<Patch>, Vec<Vec<f64>>, Vec<Vec<RunJoins>>);

/// `patches`, with `runs` (each run's edge tolerance) and `given` in step, without each run on a
/// given edge no other run is on whose ends lie within `tolerance` of each other and of its
/// middle, as it would shrink to a point, so that its ends may join. A loop keeps at least two
/// runs. `None` where no run is left out.
fn without_free_points(
    patches: &[Patch],
    runs: &[Vec<f64>],
    given: &[Vec<RunJoins>],
    tolerance: f64,
) -> Option<Kept> {
    let uses = given.iter().flatten().fold(HashMap::new(), |mut uses, r| {
        *uses.entry(r.edge).or_insert(0usize) += 1;
        uses
    });
    let point = |run: &Run| {
        let (start, end, middle) = (run.start(), run.end(), run.middle());
        [middle - start, middle - end, end - start]
            .iter()
            .all(|d| d.length() <= tolerance)
    };
    let mut kept = (Vec::new(), Vec::new(), Vec::new());
    let mut any = false;
    for ((patch, tolerances), joins) in patches.iter().zip(runs).zip(given) {
        let (mut tolerances, mut joins) = (tolerances.iter().copied(), joins.iter().copied());
        let (mut own, mut own_joins) = (Vec::new(), Vec::new());
        let loops = patch
            .loops
            .iter()
            .map(|runs| {
                let row = runs
                    .iter()
                    .zip(tolerances.by_ref())
                    .zip(joins.by_ref())
                    .collect::<Vec<_>>();
                let drop =
                    |&((run, _), j): &((&Run, f64), RunJoins)| uses[&j.edge] == 1 && point(run);
                let left = row.iter().filter(|r| !drop(r)).count();
                let dropping = left >= 2 && left < row.len();
                any |= dropping;
                row.into_iter()
                    .filter(|r| !dropping || !drop(r))
                    .map(|((run, t), j)| {
                        own.push(t);
                        own_joins.push(j);
                        run.clone()
                    })
                    .collect()
            })
            .collect();
        kept.0.push(Patch {
            loops,
            ..patch.clone()
        });
        kept.1.push(own);
        kept.2.push(own_joins);
    }
    any.then_some(kept)
}

/// How many times [`split_runs`] looks for ends on runs at most.
const SPLIT_PASSES: usize = 10;

/// A run of a given face as [`split_runs`] splits it.
struct Piece {
    run: Run,
    /// Which loop of its face it is in.
    in_loop: usize,
    /// The tolerance of its edge.
    tolerance: f64,
    joins: RunJoins,
    /// Whether no other run is on its given edge.
    lamina: bool,
    /// The given run it is on, by its place in its face's loop order.
    origin: usize,
    split: bool,
}

/// Patches with their runs split as [`split_runs`] splits them, with each run's edge tolerance
/// and joins in loop order.
struct Split {
    patches: Vec<Patch>,
    runs: Vec<Vec<f64>>,
    joins: Vec<Vec<RunJoins>>,
    /// For each run, the given run it is on, by its place in its face's loop order, and whether
    /// it is a piece of a split.
    origins: Vec<Vec<(usize, bool)>>,
}

impl Split {
    fn any(&self) -> bool {
        self.origins.iter().flatten().any(|&(_, split)| split)
    }
}

/// The runs of `patches` split at the ends of other runs that lie on them, keeping `runs` (each
/// run's edge tolerance) and `joins` in step, in loop order. A run on a given edge no other run is
/// on, and free to join, is split at its nearest point to each end of such a run within
/// `tolerance` of it, where that point is more than `tolerance` from the run's ends and from the
/// other points it is split at. A given run in `keep`, by its face and its place in loop order, is
/// not split. Each piece keeps the run's pcurve, which shares its curve's parameter. Repeats while
/// a pass splits, at most [`SPLIT_PASSES`] times, as the ends a split makes may lie on other runs.
/// Each end that splits a run, and each end a split makes, is free to join.
fn split_runs(
    patches: &[Patch],
    runs: &[Vec<f64>],
    joins: &[Vec<RunJoins>],
    tolerance: f64,
    keep: &HashSet<(usize, usize)>,
) -> Split {
    let uses = joins.iter().flatten().fold(HashMap::new(), |mut uses, r| {
        *uses.entry(r.edge).or_insert(0usize) += 1;
        uses
    });
    let mut pieces = patches
        .iter()
        .zip(runs)
        .zip(joins)
        .map(|((patch, tolerances), joins)| {
            let runs = patch
                .loops
                .iter()
                .enumerate()
                .flat_map(|(l, runs)| runs.iter().map(move |run| (l, run)));
            runs.zip(tolerances)
                .zip(joins)
                .enumerate()
                .map(|(origin, (((in_loop, run), &tolerance), &joins))| Piece {
                    run: run.clone(),
                    in_loop,
                    tolerance,
                    joins,
                    lamina: uses[&joins.edge] == 1,
                    origin,
                    split: false,
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    for _ in 0..SPLIT_PASSES {
        if !split_pass(&mut pieces, tolerance, keep) {
            break;
        }
    }
    let mut split = Split {
        patches: Vec::with_capacity(patches.len()),
        runs: Vec::with_capacity(patches.len()),
        joins: Vec::with_capacity(patches.len()),
        origins: Vec::with_capacity(patches.len()),
    };
    for (patch, pieces) in patches.iter().zip(pieces) {
        let mut loops = vec![Vec::new(); patch.loops.len()];
        let (mut tolerances, mut joins, mut origins) = (Vec::new(), Vec::new(), Vec::new());
        for piece in pieces {
            loops[piece.in_loop].push(piece.run);
            tolerances.push(piece.tolerance);
            joins.push(piece.joins);
            origins.push((piece.origin, piece.split));
        }
        split.patches.push(Patch {
            loops,
            ..patch.clone()
        });
        split.runs.push(tolerances);
        split.joins.push(joins);
        split.origins.push(origins);
    }
    split
}

/// One pass of [`split_runs`] over `pieces`, by patch in loop order. Returns whether it split a
/// run.
fn split_pass(pieces: &mut [Vec<Piece>], tolerance: f64, keep: &HashSet<(usize, usize)>) -> bool {
    let range = |run: &Run| (run.from.min(run.to), run.from.max(run.to));
    let splittable = pieces
        .iter()
        .enumerate()
        .flat_map(|(i, row)| {
            row.iter()
                .enumerate()
                .filter(move |(_, p)| p.lamina && p.joins.free && !keep.contains(&(i, p.origin)))
                .map(move |(k, _)| (i, k))
        })
        .collect::<Vec<_>>();
    let ranged = splittable
        .iter()
        .map(|&(i, k)| {
            let run = &pieces[i][k].run;
            golf_core::geometry::meet::Ranged::new(&*run.curve, range(run))
        })
        .collect::<Vec<_>>();
    let ends = splittable
        .iter()
        .map(|&(i, k)| [pieces[i][k].run.start(), pieces[i][k].run.end()])
        .collect::<Vec<_>>();
    let boxes = ranged
        .iter()
        .zip(&ends)
        .map(|(curve, ends)| {
            curve
                .aabb()
                .unwrap_or_else(|| golf_bvh::Aabb::around(ends.iter().copied()))
        })
        .collect::<Vec<_>>();
    let bvh = golf_bvh::Bvh::new(&boxes);
    // For each splittable run, each end near it: the parameter of its nearest point, and the
    // end's patch, run and side.
    let mut near = vec![Vec::new(); splittable.len()];
    let mut queried = HashMap::<[u64; 3], Vec<(usize, f64)>>::new();
    for (i, row) in pieces.iter().enumerate() {
        for (k, piece) in row.iter().enumerate().filter(|(_, p)| p.lamina) {
            for (side, p) in [piece.run.start(), piece.run.end()].into_iter().enumerate() {
                let found = queried
                    .entry(p.to_array().map(f64::to_bits))
                    .or_insert_with(|| {
                        let mut found = Vec::new();
                        bvh.visit_within(&p, tolerance, |s| {
                            if ends[s].contains(&p) {
                                return;
                            }
                            let nearest = ranged[s].nearest(p);
                            if nearest.distance <= tolerance {
                                found.push((s, nearest.u));
                            }
                        });
                        found
                    });
                for &(s, u) in found.iter() {
                    near[s].push((u, (i, k, side)));
                }
            }
        }
    }
    drop(ranged);
    // The parameters each run is split at, in order along it.
    let mut cuts = HashMap::<(usize, usize), Vec<f64>>::new();
    for (&(i, k), mut found) in splittable.iter().zip(near) {
        let run = &pieces[i][k].run;
        let (lo, hi) = range(run);
        let gap = golf_spaces::rounding::of(golf_spaces::rounding::range_size(lo, hi));
        let forward = run.to >= run.from;
        found.sort_by(|a, b| match forward {
            true => a.0.total_cmp(&b.0),
            false => b.0.total_cmp(&a.0),
        });
        let (start, end) = (run.start(), run.end());
        let at = |u: f64| run.curve.point(golf_core::geometry::Umm(u));
        let mut kept = Vec::new();
        let mut causes = Vec::new();
        for (u, cause) in found {
            let point = at(u);
            let previous = kept.last().map_or(run.from, |&v| v);
            let apart = |q: Point3| (point - q).length() > tolerance;
            if apart(start)
                && apart(end)
                && apart(at(previous))
                && (u - previous).abs() > gap
                && (u - run.to).abs() > gap
            {
                kept.push(u);
                causes.push(cause);
            }
        }
        if !kept.is_empty() {
            cuts.insert((i, k), kept);
        }
        for (ci, ck, side) in causes {
            pieces[ci][ck].joins.ends[side] = true;
        }
    }
    if cuts.is_empty() {
        return false;
    }
    for (i, row) in pieces.iter_mut().enumerate() {
        let old = std::mem::take(row);
        for (k, piece) in old.into_iter().enumerate() {
            let Some(at) = cuts.get(&(i, k)) else {
                row.push(piece);
                continue;
            };
            let bounds = std::iter::once(piece.run.from)
                .chain(at.iter().copied())
                .chain(std::iter::once(piece.run.to))
                .collect::<Vec<_>>();
            let last = bounds.len() - 2;
            row.extend(bounds.windows(2).enumerate().map(|(n, w)| {
                let mut joins = piece.joins;
                if n > 0 {
                    joins.vertices[0] = None;
                    joins.ends[0] = true;
                }
                if n < last {
                    joins.vertices[1] = None;
                    joins.ends[1] = true;
                }
                Piece {
                    run: Run {
                        from: w[0],
                        to: w[1],
                        ..piece.run.clone()
                    },
                    in_loop: piece.in_loop,
                    tolerance: piece.tolerance,
                    joins,
                    lamina: true,
                    origin: piece.origin,
                    split: true,
                }
            }));
        }
    }
    true
}

/// Where a face to sew comes from: a face of another part, or of the operation's own part.
#[derive(Clone)]
pub(super) enum Source {
    Other(SourceEntity),
    Own(Entity),
}

/// A face to sew, in its part's frame.
#[derive(Clone)]
pub(super) struct Patch {
    pub surface: Arc<Placed<Surface>>,
    pub same_sense: bool,
    /// The runs round each loop, as the face's coedges run.
    pub loops: Vec<Vec<Run>>,
    pub face_tolerance: f64,
    /// The largest tolerance of the face's edges.
    pub edge_tolerance: f64,
    pub source: Source,
}

/// The face to sew, and the tolerance of the edge of each of its runs, in loop order.
fn patch(part: &Part, face: FaceKey, source: Source) -> Result<(Patch, Vec<f64>), OpError> {
    let view = part.face(face)?;
    let record = part.face_record(face)?;
    let (placement, surface) = match source {
        Source::Own(_) => (golf_spaces::Rigid::IDENTITY, record.owned_surface_local()),
        Source::Other(_) => (view.body_placement()?.rigid(), view.owned_surface()?),
    };
    let mut tolerances = Vec::new();
    let loops = record
        .loops()
        .iter()
        .map(|l| {
            l.iter()
                .map(|c| {
                    let edge = part.edge_record(c.edge.key)?;
                    tolerances.push(edge.tolerance());
                    let curve = edge
                        .curve_data()
                        .placed(placement.compose(edge.placement_local)?);
                    let (from, to) = (edge.range().0.0, edge.range().1.0);
                    Ok(Run {
                        curve: Arc::new(curve),
                        from: if c.reversed { to } else { from },
                        to: if c.reversed { from } else { to },
                        pcurve: c.pcurve.clone(),
                        source: None,
                    })
                })
                .collect::<Result<Vec<_>, OpError>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let patch = Patch {
        surface,
        same_sense: record.same_sense(),
        loops,
        face_tolerance: record.tolerance(),
        edge_tolerance: tolerances.iter().copied().fold(0., f64::max),
        source,
    };
    Ok((patch, tolerances))
}

/// The largest value given for each key, in the order keys were first given.
struct Largest<K> {
    order: Vec<(K, f64)>,
    index: HashMap<K, usize>,
}

impl<K: Copy + Eq + Hash> Largest<K> {
    fn new() -> Self {
        Self {
            order: Vec::new(),
            index: HashMap::new(),
        }
    }

    /// The largest value given for `key`, or 0 where none was.
    fn get(&self, key: K) -> f64 {
        self.index.get(&key).map_or(0., |&i| self.order[i].1)
    }

    fn add(&mut self, key: K, value: f64) {
        match self.index.get(&key) {
            Some(&i) => self.order[i].1 = self.order[i].1.max(value),
            None => {
                self.index.insert(key, self.order.len());
                self.order.push((key, value));
            }
        }
    }
}

/// Adds the faces of `patches` to the operation's part, sewn within `tolerance`, as one sheet of
/// colour `colour` for each set that joins, each set's faces turned to run as its first face does.
/// Each patch's edges have its `edge_tolerance`.
pub(super) fn sew_patches(
    operation: &mut Operation,
    patches: &[Patch],
    tolerance: f64,
    colour: Option<Colour>,
) -> Result<Vec<SheetKey>, OpError> {
    let runs = patches
        .iter()
        .map(|p| vec![p.edge_tolerance; p.loops.iter().map(Vec::len).sum()])
        .collect::<Vec<_>>();
    Ok(sew_runs(
        operation,
        patches,
        &runs,
        None,
        tolerance,
        colour,
        golf_core::geometry::BodyPlacement::identity(),
        Sewing::Construction,
    )?
    .sheets)
}

enum Sewing {
    Explicit,
    Construction,
}

/// [`sew_patches`], where `runs` gives the tolerance of the edge of each run of each patch, in
/// loop order, and the face made of each patch. Each edge and vertex made starts at the largest
/// tolerance of the runs it joins. Where `joins` is given, it limits what joins as
/// [`sew_limited`] does, for each run of each patch in loop order.
#[allow(clippy::too_many_arguments)]
fn sew_runs(
    operation: &mut Operation,
    patches: &[Patch],
    runs: &[Vec<f64>],
    joins: Option<&[Vec<RunJoins>]>,
    tolerance: f64,
    colour: Option<Colour>,
    placement: golf_core::geometry::BodyPlacement,
    policy: Sewing,
) -> Result<Sewn, OpError> {
    let mut batch = operation.batch()?;
    let mut assembler = match policy {
        Sewing::Explicit => Assembler::sewing(&mut batch, tolerance),
        Sewing::Construction => Assembler::with_merge(&mut batch, tolerance, tolerance),
    };
    let corners = corners(patches, runs, joins, tolerance);
    let vertices = corners
        .points
        .iter()
        .zip(&corners.tolerances)
        .map(|(&p, &t)| assembler.new_vertex(p, t))
        .collect::<Result<Vec<_>, _>>()?;
    // The edges that runs which may join have made: any run may join them. A run joins an edge
    // made along the same given edge whatever the limits.
    let mut joining = HashSet::new();
    let mut given = HashMap::new();
    let mut coedges = Vec::with_capacity(patches.len());
    for (i, ((p, ends), tolerances)) in patches.iter().zip(&corners.runs).zip(runs).enumerate() {
        let mut ends = ends.iter().zip(tolerances).enumerate();
        let mut loops = Vec::with_capacity(p.loops.len());
        for l in &p.loops {
            let mut made = Vec::with_capacity(l.len());
            for (r, (k, (&[a, b], &t))) in l.iter().zip(ends.by_ref()) {
                let run = joins.map(|j| j[i][k]);
                let free = run.is_none_or(|r| r.free);
                let coedge =
                    assembler.coedge_joining(r, [vertices[a], vertices[b]], t, |edge| {
                        free || joining.contains(&edge)
                            || run.is_some_and(|r| given.get(&edge) == Some(&r.edge))
                    })?;
                if free {
                    joining.insert(coedge.0.edge);
                }
                if let Some(r) = run {
                    given.entry(coedge.0.edge).or_insert(r.edge);
                }
                made.push(coedge);
            }
            loops.push(made);
        }
        coedges.push(loops);
    }

    let mut edge_gaps = Largest::new();
    let mut vertex_gaps = Largest::new();
    let mut uses = Largest::<BatchRef<golf_core::part::Edge>>::new();
    let mut faces_at = HashMap::<_, Vec<(usize, bool)>>::new();
    let mut parent = (0..patches.len()).collect::<Vec<_>>();
    let mut first_at_corner = HashMap::new();
    for (i, ((patch, loops), (ends, tolerances))) in patches
        .iter()
        .zip(&coedges)
        .zip(corners.runs.iter().zip(runs))
        .enumerate()
    {
        let runs = patch.loops.iter().flatten().zip(loops.iter().flatten());
        for (((run, (coedge, gap)), &[a, b]), &own) in runs.zip(ends).zip(tolerances) {
            edge_gaps.add(coedge.edge, gap.max(own));
            uses.add(coedge.edge, 0.);
            faces_at
                .entry(coedge.edge)
                .or_default()
                .push((i, coedge.reversed));
            for (p, corner) in [(run.start(), a), (run.end(), b)] {
                vertex_gaps.add(vertices[corner], (corners.points[corner] - p).length());
                let first = *first_at_corner.entry(corner).or_insert(i);
                join(&mut parent, first, i);
            }
        }
    }
    // Which faces each face meets along an edge, and whether the two run the same way along it.
    let mut neighbours = vec![Vec::new(); patches.len()];
    for (edge, _) in &uses.order {
        match faces_at[edge].as_slice() {
            [_] => {}
            &[(i, a), (j, b)] => {
                neighbours[i].push((j, a == b));
                neighbours[j].push((i, a == b));
                join(&mut parent, i, j);
            }
            _ => {
                return Err(OpError::Invalid(
                    "more than two faces meet at an edge after sewing",
                ));
            }
        }
    }
    let flips = flips(&neighbours)?;
    let run_edges = coedges
        .iter()
        .map(|loops| {
            loops
                .iter()
                .flatten()
                .map(|(c, _)| c.edge)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let coedges = coedges
        .into_iter()
        .map(|loops| {
            loops
                .into_iter()
                .map(|l| l.into_iter().map(|(c, _)| c).collect())
                .collect()
        })
        .collect::<Vec<Vec<Vec<_>>>>();

    let mut face_loops = Vec::with_capacity(patches.len());
    for ((patch, loops), flip) in patches.iter().zip(coedges).zip(flips.iter().copied()) {
        let loops = match flip {
            true => loops.into_iter().map(crate::orient::reversed).collect(),
            false => loops,
        };
        let loops = assembler.exact_pcurves(&*patch.surface, loops)?;
        let (loops, fits) = assembler.fitted_pcurves(&*patch.surface, loops, |edge| {
            crate::curves::Uncertainty {
                curve: edge_gaps.get(edge),
                surface: patch.face_tolerance,
            }
        })?;
        for (edge, error) in fits {
            edge_gaps.add(edge, error);
        }
        face_loops.push(loops);
    }

    for &(edge, gap) in &edge_gaps.order {
        assembler
            .edit
            .raise_edge_tolerance(edge, gap, Reason::Merge)?;
    }
    for &(vertex, gap) in &vertex_gaps.order {
        assembler
            .edit
            .raise_vertex_tolerance(vertex, gap, Reason::Merge)?;
    }
    let mut faces = Vec::new();
    for ((patch, loops), flip) in patches.iter().zip(face_loops).zip(flips) {
        let face = assembler.edit.add_placed_face(
            &patch.surface,
            patch.same_sense != flip,
            loops,
            patch.face_tolerance,
        )?;
        match &patch.source {
            Source::Other(source) => assembler
                .edit
                .add_source(BatchEntity::Face(face), source.clone())?,
            Source::Own(entity) => assembler
                .edit
                .add_local_continuation(BatchEntity::Face(face), *entity)?,
        }
        faces.push(face);
    }
    let mut sets = BTreeMap::<usize, Vec<_>>::new();
    for (i, &face) in faces.iter().enumerate() {
        sets.entry(root(&mut parent, i)).or_default().push(face);
    }
    let made = sets
        .into_values()
        .map(|set| {
            let shell = batch.add_shell(set)?;
            let sheet = batch.add_sheet(shell, colour)?;
            batch.set_owner_placement(sheet.into(), placement)?;
            Ok(sheet)
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    let installed = batch.materialize()?;
    let sheets = made
        .into_iter()
        .map(|sheet| installed.sheet(sheet).map_err(OpError::from))
        .collect::<Result<_, _>>()?;
    let faces = faces
        .into_iter()
        .map(|face| installed.face(face).map_err(OpError::from))
        .collect::<Result<_, _>>()?;
    let edges = run_edges
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|edge| installed.edge(edge).map_err(OpError::from))
                .collect()
        })
        .collect::<Result<_, _>>()?;
    Ok(Sewn {
        sheets,
        faces,
        edges,
    })
}

/// What [`sew_runs`] made.
struct Sewn {
    sheets: Vec<SheetKey>,
    /// The face made of each patch.
    faces: Vec<FaceKey>,
    /// For each patch, the edge of each of its runs, in loop order.
    edges: Vec<Vec<EdgeKey>>,
}

/// The vertices the ends of the runs of a set of patches join into.
struct Corners {
    /// Each vertex's point: the first run end that joins it.
    points: Vec<Point3>,
    /// Each vertex's tolerance: the largest tolerance of the edges of the runs that end at it.
    tolerances: Vec<f64>,
    /// For each patch, the vertices at the start and end of each of its runs, in loop order.
    runs: Vec<Vec<[usize; 2]>>,
}

/// Joins the ends of the runs of `patches`, whose edges have the tolerances `runs` gives: ends of
/// one patch within its `edge_tolerance` of each other, then any two ends within `tolerance`,
/// nearest first. Two sets of ends do not join where an end of either would be further from the
/// joined vertex than `tolerance`, or its patch's `edge_tolerance` where that is larger, or where a
/// run goes from one to the other with its middle within `tolerance` of both its ends, as that run
/// would shrink to a point. Where `joins` is given, two sets join only where one has an end that
/// may join.
fn corners(
    patches: &[Patch],
    runs: &[Vec<f64>],
    joins: Option<&[Vec<RunJoins>]>,
    tolerance: f64,
) -> Corners {
    // Whether each end may join, in the order of `ends`.
    let free = patches
        .iter()
        .enumerate()
        .flat_map(|(i, p)| {
            (0..p.loops.iter().map(Vec::len).sum::<usize>())
                .flat_map(move |k| joins.map_or([true; 2], |j| j[i][k].ends))
        })
        .collect::<Vec<_>>();
    let mut ends = Vec::new();
    let mut short = Vec::new();
    let pairs_of_ends = patches
        .iter()
        .zip(runs)
        .enumerate()
        .map(|(i, (patch, tolerances))| {
            patch
                .loops
                .iter()
                .flatten()
                .zip(tolerances)
                .map(|(run, &own)| {
                    let k = ends.len();
                    let (start, end, middle) = (run.start(), run.end(), run.middle());
                    ends.push((i, start, own));
                    ends.push((i, end, own));
                    let near = |p: Point3| (middle - p).length() <= tolerance;
                    if near(start) && near(end) {
                        short.push([k, k + 1]);
                    }
                    [k, k + 1]
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    // How far each end may be from the vertex it joins.
    let limit = |k: usize| tolerance.max(patches[ends[k].0].edge_tolerance);

    let reach = patches
        .iter()
        .map(|p| p.edge_tolerance)
        .fold(tolerance, f64::max);
    let cell = |p: &Point3| [0, 1, 2].map(|k| (p[k] / reach).floor() as i64);
    let mut cells = HashMap::<[i64; 3], Vec<usize>>::new();
    for (k, (_, p, _)) in ends.iter().enumerate() {
        cells.entry(cell(p)).or_default().push(k);
    }
    let mut pairs = Vec::new();
    for (a, (_, p, _)) in ends.iter().enumerate() {
        let [x, y, z] = cell(p);
        for c in adjacent_cells(x).flat_map(|i| {
            adjacent_cells(y).flat_map(move |j| adjacent_cells(z).map(move |k| [i, j, k]))
        }) {
            for &b in cells.get(&c).into_iter().flatten().filter(|&&b| b > a) {
                let d = (ends[b].1 - p).length();
                if d <= reach {
                    pairs.push((d, a, b));
                }
            }
        }
    }
    pairs.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))));

    let mut parent = (0..ends.len()).collect::<Vec<_>>();
    // The ends in each set, under its root.
    let mut members = (0..ends.len()).map(|k| vec![k]).collect::<Vec<_>>();
    let unite = |parent: &mut [usize], members: &mut [Vec<usize>], ra: usize, rb: usize| {
        let (low, high) = (ra.min(rb), ra.max(rb));
        join(parent, low, high);
        let moved = std::mem::take(&mut members[high]);
        members[low].extend(moved);
    };
    let may_join = |members: &[Vec<usize>], r: usize| members[r].iter().any(|&k| free[k]);
    // Ends at one given vertex are one vertex whatever the limits.
    if let Some(joins) = joins {
        let mut first = HashMap::new();
        let given = joins.iter().flatten().flat_map(|r| r.vertices).enumerate();
        for (k, vertex) in given.filter_map(|(k, v)| Some((k, v?))) {
            let f = *first.entry(vertex).or_insert(k);
            let (ra, rb) = (root(&mut parent, f), root(&mut parent, k));
            if ra != rb {
                unite(&mut parent, &mut members, ra, rb);
            }
        }
    }
    for &(d, a, b) in &pairs {
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        if ra != rb && ends[a].0 == ends[b].0 && d <= patches[ends[a].0].edge_tolerance {
            unite(&mut parent, &mut members, ra, rb);
        }
    }
    for &(d, a, b) in &pairs {
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        if ra == rb || d > tolerance || !(may_join(&members, ra) || may_join(&members, rb)) {
            continue;
        }
        // `join` keeps the lower root, so the joined vertex is at its end.
        let at = ends[ra.min(rb)].1;
        let spreads = members[ra]
            .iter()
            .chain(&members[rb])
            .any(|&k| (ends[k].1 - at).length() > limit(k));
        let shrinks = short.iter().any(|&[s, e]| {
            let (rs, re) = (root(&mut parent, s), root(&mut parent, e));
            (rs, re) == (ra, rb) || (rs, re) == (rb, ra)
        });
        if !spreads && !shrinks {
            unite(&mut parent, &mut members, ra, rb);
        }
    }

    // `join` keeps the lower index as the root, so each set's root is its first end.
    let mut index = HashMap::new();
    let mut points = Vec::new();
    let mut tolerances = Vec::<f64>::new();
    let runs = pairs_of_ends
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|pair| {
                    pair.map(|k| {
                        let r = root(&mut parent, k);
                        let vertex = *index.entry(r).or_insert_with(|| {
                            points.push(ends[r].1);
                            tolerances.push(0.);
                            points.len() - 1
                        });
                        tolerances[vertex] = tolerances[vertex].max(ends[k].2);
                        vertex
                    })
                })
                .collect()
        })
        .collect();
    Corners {
        points,
        tolerances,
        runs,
    }
}

/// Whether each face is to be turned over so that every two faces that meet along an edge run
/// opposite ways along it, keeping the first face of each set that joins as it is. `neighbours`
/// gives, for each face, each face it meets and whether the two run the same way.
fn flips(neighbours: &[Vec<(usize, bool)>]) -> Result<Vec<bool>, OpError> {
    let mut flips = vec![None; neighbours.len()];
    for start in 0..neighbours.len() {
        if flips[start].is_some() {
            continue;
        }
        flips[start] = Some(false);
        let mut stack = vec![(start, false)];
        while let Some((i, flip)) = stack.pop() {
            for &(j, same_way) in &neighbours[i] {
                let wanted = flip != same_way;
                match flips[j] {
                    None => {
                        flips[j] = Some(wanted);
                        stack.push((j, wanted));
                    }
                    Some(found) if found != wanted => {
                        return Err(OpError::Invalid("the faces cannot all face one way"));
                    }
                    Some(_) => {}
                }
            }
        }
    }
    Ok(flips.into_iter().map(|f| f.unwrap_or(false)).collect())
}

/// Turns over every face of each closed shell of `sheets` that faces into itself, and gives the
/// sheets' keys after.
pub(super) fn turn_outward(
    operation: &mut Operation,
    sheets: &[SheetKey],
) -> Result<Vec<SheetKey>, OpError> {
    let part = operation.part()?;
    let mut inward = Vec::new();
    for &sheet in sheets {
        let shell = part.sheet(sheet)?.shell;
        let record = part.shell_record(shell)?;
        if !record.closed_by_face_uses() {
            continue;
        }
        match part.shell_faces_out(shell)? {
            Some(true) => {}
            Some(false) => inward.extend(record.face_keys()),
            None => {
                return Err(OpError::Unsupported(
                    "a sewn closed shell whose facing cannot be decided",
                ));
            }
        }
    }
    if inward.is_empty() {
        return Ok(sheets.to_vec());
    }
    let plan = inward
        .into_iter()
        .map(|face| {
            let record = part.face_record(face)?;
            Ok((
                face,
                record.surface_key(),
                record.placement_local,
                record.same_sense(),
                record.key_loops(),
            ))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    let mut batch = operation.batch()?;
    for (face, surface, placement, same_sense, loops) in plan {
        let reference = batch.face(face)?;
        let surface = batch.surface(surface)?;
        batch.set_face_surface(reference, surface, placement, !same_sense)?;
        let loops = loops
            .into_iter()
            .map(|l| {
                l.iter()
                    .rev()
                    .map(|c| Ok(batch.coedge(c)?.flipped()))
                    .collect::<Result<Vec<_>, OpError>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        batch.set_face_loops(reference, loops)?;
    }
    let installed = batch.materialize()?;
    let changes = installed.changes();
    sheets
        .iter()
        .map(|&sheet| Ok(changes.sheet(sheet)?.unwrap_or(sheet)))
        .collect()
}

/// Replaces each of `sheets` with a solid of its shell, with the sheet's placement and colour.
pub(super) fn as_bodies(
    operation: &mut Operation,
    sheets: &[SheetKey],
) -> Result<Vec<BodyKey>, OpError> {
    let part = operation.part()?;
    let plan = sheets
        .iter()
        .map(|&key| {
            let sheet = part.sheet(key)?;
            Ok((key, sheet.shell, sheet.placement, sheet.colour))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    let mut batch = operation.batch()?;
    let mut made = Vec::new();
    for (key, shell, placement, colour) in plan {
        let sheet = batch.sheet(key)?;
        batch.remove_owner(sheet.into())?;
        let shell = batch.shell(shell)?;
        let body = batch.add_body(shell, Vec::new(), colour)?;
        batch.set_owner_placement(body.into(), placement)?;
        batch.add_local_source(BatchEntity::Body(body), Entity::Sheet(key))?;
        made.push(body);
    }
    let installed = batch.materialize()?;
    made.into_iter()
        .map(|body| installed.body(body).map_err(OpError::from))
        .collect()
}
