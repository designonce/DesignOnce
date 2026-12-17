/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Seam edges taken out of faces that go all the way round, as golf's own faces have none.

use std::collections::HashMap;

use golf_core::part::ChangeMap;
use golf_core::part::Coedge;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_core::part::VertexKey;

use crate::OpError;

/// The operation's part with each seam, an edge a face of a periodic surface uses twice, taken
/// out of that face, and the face's loops closed from what is left of them; and the new keys. A
/// face whose loops would not close is left as it is.
pub(crate) fn remove_seams(operation: &mut Operation) -> Result<ChangeMap, OpError> {
    let part = operation.part()?;
    let faces = part.faces().map(|(f, _)| f).collect::<Vec<_>>();
    remove_face_seams(operation, faces)
}

pub(crate) fn remove_face_seams(
    operation: &mut Operation,
    faces: impl IntoIterator<Item = FaceKey>,
) -> Result<ChangeMap, OpError> {
    let part = operation.part()?;
    let unseamed = faces
        .into_iter()
        .map(|f| Ok(unseamed(part, f)?.map(|loops| (f, loops))))
        .collect::<Result<Vec<_>, OpError>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if unseamed.is_empty() {
        return Ok(ChangeMap::identity(part));
    }
    let mut batch = operation.batch()?;
    for (f, loops) in unseamed {
        let face = batch.face(f)?;
        let loops = loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|c| batch.coedge(c))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        batch.set_face_loops(face, loops)?;
    }
    let mut changes = batch.materialize()?.changes().clone();
    changes.then(operation.remove_unused()?.changes())?;
    Ok(changes)
}

/// Edge use counts for face `f` when `f` has a periodic surface and uses at least one edge twice
/// in its loops; `None` otherwise.
fn seam_edge_uses(part: &Part, f: FaceKey) -> Result<Option<HashMap<EdgeKey, usize>>, OpError> {
    let face = part.face(f)?;
    if face
        .surface_local()
        .geometry
        .periods()
        .iter()
        .all(Option::is_none)
    {
        return Ok(None);
    }
    let uses =
        face.loops()
            .iter()
            .flatten()
            .fold(HashMap::<EdgeKey, usize>::new(), |mut uses, c| {
                *uses.entry(c.edge_key()).or_default() += 1;
                uses
            });
    Ok(uses.values().any(|&n| n == 2).then_some(uses))
}

/// Whether face `f` has a periodic surface and uses any edge twice in its loops.
pub(crate) fn has_seams(part: &Part, f: FaceKey) -> Result<bool, OpError> {
    Ok(seam_edge_uses(part, f)?.is_some())
}

/// Face `f`'s loops without its seams, or `None` where it has none or they would not close.
pub(crate) fn unseamed(part: &Part, f: FaceKey) -> Result<Option<Vec<Vec<Coedge>>>, OpError> {
    let Some(uses) = seam_edge_uses(part, f)? else {
        return Ok(None);
    };
    let face = part.face(f)?;
    let seam = |c: &Coedge| uses.get(&c.edge_key()) == Some(&2);
    let ends = |c: &Coedge| -> Result<[VertexKey; 2], OpError> {
        let [a, b] = part.edge_record(c.edge)?.ends();
        Ok(match c.reversed {
            false => [a, b],
            true => [b, a],
        })
    };
    let mut loops = Vec::new();
    let mut runs = Vec::new();
    for l in face.loops() {
        let l = l.iter().map(|c| c.without_handle()).collect::<Vec<_>>();
        let Some(first) = l.iter().position(&seam) else {
            loops.push(l);
            continue;
        };
        // From just after a seam, round to it, cut at every seam.
        let mut run = Vec::new();
        for c in l[first + 1..].iter().chain(&l[..=first]) {
            match seam(c) {
                true => runs.extend((!run.is_empty()).then(|| std::mem::take(&mut run))),
                false => run.push(c.clone()),
            }
        }
    }
    // Each run joined to the one starting where it ends, until a loop closes.
    let mut runs = runs
        .into_iter()
        .map(|run| {
            let start = ends(&run[0])?[0];
            let end = ends(&run[run.len() - 1])?[1];
            Ok((start, end, run))
        })
        .collect::<Result<Vec<_>, OpError>>()?;
    while let Some((start, mut end, mut joined)) = runs.pop() {
        while end != start {
            let Some(next) = runs.iter().position(|r| r.0 == end) else {
                return Ok(None);
            };
            let (_, to, run) = runs.swap_remove(next);
            joined.extend(run);
            end = to;
        }
        loops.push(joined);
    }
    Ok(Some(loops))
}
