/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Marks: curves on faces that bound nothing. They are in no loop, so nothing that reads loops sees
//! them; operations that rebuild a face carry them onto the faces it becomes.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use golf_core::geometry::Location;
use golf_core::geometry::Mark;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Umm;
use golf_core::part::Entity;
use golf_core::part::EntityIdentity;
use golf_core::part::FaceKey;
use golf_core::part::MarkContact;
use golf_core::part::MarkInput;
use golf_core::part::MarkKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_spaces::rounding;

use crate::OpError;

/// What [`add_mark`] made, and its record.
#[derive(Clone, Debug)]
pub struct MarkRecord {
    /// The record of the operation that added the mark.
    pub record: OperationRecord,
    /// The face marked, under its key after the edges it splits.
    pub face: FaceKey,
    /// The marks made from the curve, in order along it.
    pub marks: Vec<MarkKey>,
}

/// `part` with the parts of `curve` over `range` that lie inside `face` added to it as marks. The
/// curve is split where it crosses the face's loops, as at a seam, and where it crosses the face's
/// other marks, which are split there too. Parts outside the face, or along its edges or its
/// other marks, are left out. Where a mark ends inside an edge of the face, the edge is split
/// there, so a mark ends on the face's boundary only at a vertex. Refuses a curve further from
/// the face's surface than `tolerance` and one with no part inside the face.
///
/// # Errors
///
/// [`OpError::Invalid`] when `tolerance` is not positive and finite, or no part of the curve is
/// inside the face. The same when the curve is further from the face's surface than `tolerance` and
/// the face's own tolerance. [`OpError::Operation`] when `face` is not a face of the part. Other
/// errors when the curve cannot be fitted on the surface or a record cannot be read.
pub fn add_mark(
    part: &mut Part,
    face: FaceKey,
    curve: &SpaceCurve,
    range: (f64, f64),
    tolerance: f64,
) -> Result<MarkRecord, OpError> {
    let mut made = (face, Vec::new());
    let record = part.edit_with_report(|operation| {
        made = apply_add_mark(operation, face, curve, range, tolerance)?;
        Ok::<_, OpError>(())
    })?;
    Ok(MarkRecord {
        record,
        face: made.0,
        marks: made.1,
    })
}

/// [`add_mark`] in the caller's operation; gives the face's key after the edges it splits, and
/// the new marks.
///
/// # Errors
///
/// [`OpError::Invalid`] when `tolerance` is not positive and finite, or no part of the curve is
/// inside the face. The same when the curve is further from the face's surface than `tolerance` and
/// the face's own tolerance. [`OpError::Operation`] when `face` is not a face of the part. Other
/// errors when the curve cannot be fitted on the surface or a record cannot be read.
pub fn apply_add_mark(
    operation: &mut Operation,
    face: FaceKey,
    curve: &SpaceCurve,
    range: (f64, f64),
    tolerance: f64,
) -> Result<(FaceKey, Vec<MarkKey>), OpError> {
    if !(tolerance.is_finite() && tolerance > 0.) {
        return Err(OpError::Invalid("a tolerance must be positive and finite"));
    }
    let part = operation.part()?;
    let cut = crate::split::face_cut(part, face, curve, range, tolerance)?;
    let mark = Mark::new(
        (*cut.curve).clone(),
        (Umm(cut.range.0), Umm(cut.range.1)),
        tolerance,
    )?;
    let (keys, existing): (Vec<_>, Vec<_>) = part
        .face_marks(face)
        .map(|(key, mark)| (key, mark.clone()))
        .unzip();
    let meets = part.mark_meets(face, &mark, &existing, None)?;
    // Where the new mark crosses each other mark, in that mark's `u`.
    let mut crossings = BTreeMap::<usize, Vec<f64>>::new();
    let mut stops = Vec::new();
    let mut along = Vec::new();
    for meet in &meets {
        if meet.along {
            along.push(meet.on_mark);
        }
        stops.extend([meet.on_mark.0, meet.on_mark.1]);
        if let MarkContact::Mark(i) = meet.with
            && !meet.along
        {
            crossings.entry(i).or_default().push(meet.on_other.0);
        }
    }
    let mut kept = Vec::new();
    for (i, (&key, other)) in keys.iter().zip(&existing).enumerate() {
        match crossings.get(&i) {
            Some(cuts) => kept.extend(keyed(part, key, other, pieces(other, cuts.clone())?)?),
            None => kept.push(MarkInput::Kept(key)),
        }
    }
    let first_new = kept.len();
    for piece in pieces(&mark, stops)? {
        let (from, to) = piece.range();
        let middle = (from.0 + to.0) / 2.;
        let inside = !along
            .iter()
            .any(|&(a, b)| a.min(b) <= middle && middle <= a.max(b))
            && part.locate_on_face(face, &piece, middle)? == Location::Inside;
        if inside {
            kept.push(MarkInput::Made(piece, Vec::new()));
        }
    }
    if kept.len() == first_new {
        return Err(OpError::Invalid("no part of the curve is inside its face"));
    }
    let mut batch = operation.batch()?;
    let reference = batch.face(face)?;
    batch.set_face_marks(reference, kept)?;
    batch.materialize()?;
    let face = split_at_mark_ends(operation, face)?;
    let made = operation.part()?.face_mark_keys(face)[first_new..].to_vec();
    Ok((face, made))
}

/// The inputs that give `pieces` of the mark `key` of `part`, `mark`: the mark kept where it is
/// one piece equal to it, continued where it is one other piece, and made from it otherwise.
pub(crate) fn keyed(
    part: &Part,
    key: MarkKey,
    mark: &Mark,
    pieces: Vec<Mark>,
) -> Result<Vec<MarkInput>, OpError> {
    Ok(match <[Mark; 1]>::try_from(pieces) {
        Ok([piece]) if piece == *mark => vec![MarkInput::Kept(key)],
        Ok([piece]) => vec![MarkInput::Continues(key, piece)],
        Err(pieces) => {
            let source = part.source(Entity::Mark(key))?;
            pieces
                .into_iter()
                .map(|piece| MarkInput::Made(piece, vec![source.clone()]))
                .collect()
        }
    })
}

/// Splits each edge of `face` where one of its marks ends inside the edge, and gives the face's
/// key after the splits. An end within reach of an end of the edge is at that vertex.
fn split_at_mark_ends(operation: &mut Operation, mut face: FaceKey) -> Result<FaceKey, OpError> {
    loop {
        let part = operation.part()?;
        let marks = part
            .face_marks(face)
            .map(|(_, mark)| mark.clone())
            .collect::<Vec<_>>();
        let mut split = None;
        for (i, mark) in marks.iter().enumerate() {
            let record = part.face_record(face)?;
            let curve = mark.curve_on(record.owned_surface_local())?;
            for meet in part.mark_meets(face, mark, &marks, Some(i))? {
                let MarkContact::Edge(e) = meet.with else {
                    continue;
                };
                if meet.along || !part.at_mark_end(face, mark, meet.on_mark.0)? {
                    continue;
                }
                let edge = part.edge_record(e)?;
                let reach = golf_core::part::BASE_TOLERANCE
                    .max(mark.tolerance)
                    .max(edge.tolerance())
                    .max(record.tolerance());
                let point = curve.point(Umm(meet.on_mark.0));
                let at_vertex = edge
                    .end_points_local()
                    .iter()
                    .any(|&q| (q - point).length() <= reach);
                if !at_vertex {
                    split = Some((e, meet.on_other.0));
                    break;
                }
            }
            if split.is_some() {
                break;
            }
        }
        let Some((edge, at)) = split else {
            return Ok(face);
        };
        let result = operation.split_edge(edge, Umm(at))?;
        face = result
            .changes
            .face(face)?
            .ok_or(OpError::Invalid("the face a mark ends on was removed"))?;
    }
}

/// The mark in pieces between `cuts`, parameters in its `u`; cuts within rounding of an end or of
/// each other are one.
pub(crate) fn pieces(mark: &Mark, mut cuts: Vec<f64>) -> Result<Vec<Mark>, OpError> {
    let (Umm(from), Umm(to)) = mark.range();
    let near = rounding::of(rounding::range_size(from, to));
    cuts.sort_by(f64::total_cmp);
    let mut stops = vec![from];
    for t in cuts {
        let last = stops[stops.len() - 1];
        if t - last > near && to - t > near {
            stops.push(t);
        }
    }
    stops.push(to);
    if stops.len() == 2 {
        return Ok(vec![mark.clone()]);
    }
    stops
        .windows(2)
        .map(|w| Ok(mark.piece((Umm(w[0]), Umm(w[1])))?))
        .collect()
}

/// The parts of `marks` inside face `face` of `part`, each cut where it meets the face's edges:
/// parts outside the face or along its edges are left out.
pub(crate) fn clip(part: &Part, face: FaceKey, marks: &[Mark]) -> Result<Vec<Mark>, OpError> {
    let mut kept = Vec::new();
    for mark in marks {
        let meets = part.mark_meets(face, mark, &[], None)?;
        let along = meets
            .iter()
            .filter(|m| m.along)
            .map(|m| m.on_mark)
            .collect::<Vec<_>>();
        let stops = meets
            .iter()
            .flat_map(|m| [m.on_mark.0, m.on_mark.1])
            .collect();
        for piece in pieces(mark, stops)? {
            let (from, to) = piece.range();
            let middle = (from.0 + to.0) / 2.;
            if !along
                .iter()
                .any(|&(a, b)| a.min(b) <= middle && middle <= a.max(b))
                && part.locate_on_face(face, &piece, middle)? == Location::Inside
            {
                kept.push(piece);
            }
        }
    }
    Ok(kept)
}

/// Whether the surface of `face` of `part` and that of `other` of `other_part` are one placed
/// surface with the same parameters along `mark`: the same shape, and the same point at the mark's
/// ends and middle within the faces' tolerances.
fn same_parameters(
    part: &Part,
    face: FaceKey,
    other_part: &Part,
    other: FaceKey,
    mark: &Mark,
) -> Result<bool, OpError> {
    let (a, b) = (part.face_record(face)?, other_part.face_record(other)?);
    if !Arc::ptr_eq(&a.surface.pointer, &b.surface.pointer) {
        return Ok(false);
    }
    let reach = golf_core::part::BASE_TOLERANCE
        .max(a.tolerance())
        .max(b.tolerance())
        .max(mark.tolerance);
    let (from, to) = mark.range();
    let (sa, sb) = (a.surface_local(), b.surface_local());
    let pa = |p: &golf_core::part::Part, f: FaceKey, uv| -> Result<golf_spaces::Point3, OpError> {
        let placement = p.body_placement(Entity::Face(f))?.rigid();
        Ok(placement * uv)
    };
    for u in [from.0, (from.0 + to.0) / 2., to.0] {
        let uv = mark.pcurve().point(Umm(u));
        let here = pa(part, face, sa.point(uv))?;
        let there = pa(other_part, other, sb.point(uv))?;
        if (here - there).length() > reach {
            return Ok(false);
        }
    }
    Ok(true)
}
/// Brings the marks of the operation's part into line with its faces after an operation that may
/// have rebuilt them, with `sources[0]` the part the operation edits and the rest its other
/// operands. Each face that changed keeps the parts of its marks inside it; a face without marks
/// takes those of each face of a source it came from that lies on the same surface with the same
/// parameters. Records, for each face of a source, how many of its marks the result does not keep
/// whole as marks: those removed with their face or moved off it, cut short, or now part of a
/// boundary. An operation that runs other steps first calls it with the part it started from.
///
/// # Errors
///
/// [`OpError::Operation`] when a record of the operation's part cannot be read or its marks cannot
/// be set. Other errors when a mark cannot be clipped to its face.
pub(crate) fn settle_marks(operation: &mut Operation, sources: &[&Part]) -> Result<(), OpError> {
    if operation.part()?.marks().next().is_none()
        && sources.iter().all(|s| s.marks().next().is_none())
    {
        return Ok(());
    }
    let report = operation.report()?;
    let part = operation.part()?;
    // Each face of the result and the source faces it came from.
    let mut from = BTreeMap::<FaceKey, Vec<(usize, FaceKey)>>::new();
    for (made, source) in &report.sources {
        if let (Entity::Face(f), Entity::Face(s)) = (*made, source.key)
            && let Some(i) = sources.iter().position(|p| p.key() == source.part)
        {
            from.entry(f).or_default().push((i, s));
        }
    }
    let before = sources.first().copied().filter(|b| b.key() == report.input);
    if let Some(before) = before {
        for (s, _) in before.marks() {
            if let Some(f) = report.revisions.face(s)? {
                from.entry(f).or_default().push((0, s));
            }
        }
    }
    for origins in from.values_mut() {
        origins.sort();
        origins.dedup();
    }
    // Each face's marks once settled.
    let mut settled = BTreeMap::<FaceKey, Vec<Mark>>::new();
    let mut changes = Vec::new();
    for (f, _) in part.faces() {
        let current = part.face_mark_keys(f);
        // Keys change with every revision, so a key of the part the operation edits names the
        // same record; keys of a part it did not start from name other records.
        if before.is_some_and(|b| b.face_record(f).is_ok()) {
            settled.insert(f, part.face_marks(f).map(|(_, m)| m.clone()).collect());
            continue;
        }
        let mut inputs = Vec::new();
        let mut marks = Vec::new();
        if current.is_empty() {
            for &(i, s) in from.get(&f).map_or(&[][..], Vec::as_slice) {
                let source = sources[i];
                for (key, mark) in source.face_marks(s) {
                    if !same_parameters(part, f, source, s, mark)? {
                        continue;
                    }
                    let origin = source.source(Entity::Mark(key))?;
                    for piece in clip(part, f, std::slice::from_ref(mark))? {
                        marks.push(piece.clone());
                        inputs.push(MarkInput::Made(piece, vec![origin.clone()]));
                    }
                }
            }
        } else {
            for (key, mark) in part.face_marks(f) {
                let pieces = clip(part, f, std::slice::from_ref(mark))?;
                marks.extend(pieces.iter().cloned());
                inputs.extend(keyed(part, key, mark, pieces)?);
            }
        }
        let unchanged = inputs.len() == current.len()
            && inputs
                .iter()
                .zip(current)
                .all(|(input, key)| matches!(input, MarkInput::Kept(k) if k == key));
        if !unchanged {
            changes.push((f, inputs));
        }
        settled.insert(f, marks);
    }
    let kept = settled.values().flatten().collect::<Vec<_>>();
    let mut dropped = Vec::new();
    for source in sources {
        for (s, _) in source.marks() {
            let count = source
                .face_marks(s)
                .filter(|(_, m)| !covered(m, &kept))
                .count();
            let face = EntityIdentity {
                part: source.key(),
                key: Entity::Face(s),
            };
            dropped.push((face, count));
        }
    }
    if !changes.is_empty() {
        let mut batch = operation.batch()?;
        for (f, marks) in changes {
            let reference = batch.face(f)?;
            batch.set_face_marks(reference, marks)?;
        }
        batch.materialize()?;
    }
    for (face, count) in dropped {
        operation.record_dropped_marks(face, count);
    }
    Ok(())
}

/// Whether the pieces of `kept` on `mark`'s pcurve cover its whole range, to rounding: each piece
/// of a mark keeps its pcurve.
fn covered(mark: &Mark, kept: &[&Mark]) -> bool {
    let (Umm(from), Umm(to)) = mark.range();
    let near = rounding::of(rounding::range_size(from, to));
    let mut pieces = kept
        .iter()
        .filter(|k| k.pcurve() == mark.pcurve())
        .map(|k| (k.range().0.0.max(from), k.range().1.0.min(to)))
        .filter(|(a, b)| b > a)
        .collect::<Vec<_>>();
    pieces.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut reached = from;
    for (a, b) in pieces {
        if a > reached + near {
            return false;
        }
        reached = reached.max(b);
    }
    reached + near >= to
}

/// Sets the marks of the faces of the operation's part that faces of `model`, the part before a
/// split rebuilt them, became, with `from` naming the face of `model` each face made or kept for a
/// region comes from. A face from one of `reset`, whose marks the split took as candidate cuts,
/// holds only those `placed` on it; another holds its own and those placed on it. Each mark of
/// `placed`, on a face of `model` and with the mark of `model` it is a piece of where it is one,
/// goes to the face from that face whose domain holds its middle; one in no such face is left out.
pub(crate) fn place_marks(
    operation: &mut Operation,
    model: &Part,
    from: &std::collections::HashMap<FaceKey, FaceKey>,
    reset: &BTreeSet<FaceKey>,
    placed: Vec<(FaceKey, Mark, Option<MarkKey>)>,
) -> Result<(), OpError> {
    if reset.is_empty() && placed.is_empty() {
        return Ok(());
    }
    let part = operation.part()?;
    // A face kept on the surface of the face it comes from: its marks' parameters still hold.
    let on_source = |f: FaceKey| -> Result<Option<FaceKey>, OpError> {
        let Some(&s) = from.get(&f) else {
            return Ok(None);
        };
        let (a, b) = (part.face_record(f)?, model.face_record(s)?);
        let same = Arc::ptr_eq(&a.surface.pointer, &b.surface.pointer)
            && a.placement_local == b.placement_local;
        Ok(same.then_some(s))
    };
    let mut marks = BTreeMap::<FaceKey, Vec<MarkInput>>::new();
    let mut sources = BTreeMap::new();
    for (f, _) in part.faces() {
        if let Some(s) = on_source(f)? {
            sources.insert(f, s);
            let held = match reset.contains(&s) {
                true => Vec::new(),
                false => part
                    .face_mark_keys(f)
                    .iter()
                    .map(|&key| MarkInput::Kept(key))
                    .collect(),
            };
            marks.insert(f, held);
        }
    }
    for (s, mark, origin) in placed {
        let (start, end) = mark.range();
        let middle = (start.0 + end.0) / 2.;
        let mut target = None;
        for (&f, &source) in &sources {
            if source == s && part.locate_on_face(f, &mark, middle)? == Location::Inside {
                target = Some(f);
                break;
            }
        }
        if let Some(f) = target {
            let origins = origin
                .map(|key| model.source(Entity::Mark(key)))
                .into_iter()
                .collect::<Result<Vec<_>, _>>()?;
            marks
                .entry(f)
                .or_default()
                .push(MarkInput::Made(mark, origins));
        }
    }
    let changes = marks
        .into_iter()
        .filter(|(f, held)| {
            let current = part.face_mark_keys(*f);
            held.len() != current.len()
                || held
                    .iter()
                    .zip(current)
                    .any(|(input, key)| !matches!(input, MarkInput::Kept(k) if k == key))
        })
        .collect::<Vec<_>>();
    if changes.is_empty() {
        return Ok(());
    }
    let mut batch = operation.batch()?;
    for (f, held) in changes {
        let reference = batch.face(f)?;
        batch.set_face_marks(reference, held)?;
    }
    batch.materialize()?;
    Ok(())
}

/// The marks of `after` made since `before`, by face: those whose pcurve no mark of `before` has.
/// A piece of a mark keeps its pcurve, so marks carried or cut are not new.
pub fn new_marks(before: &Part, after: &Part) -> Vec<(FaceKey, MarkKey)> {
    let old = before
        .marks()
        .flat_map(|(face, _)| before.face_marks(face).map(|(_, m)| m.pcurve().clone()))
        .collect::<Vec<_>>();
    after
        .marks()
        .flat_map(|(face, _)| {
            let old = &old;
            after
                .face_marks(face)
                .filter(move |(_, m)| !old.iter().any(|p| p == m.pcurve()))
                .map(move |(key, _)| (face, key))
        })
        .collect()
}
