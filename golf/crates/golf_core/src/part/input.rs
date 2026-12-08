/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::geometry::Coedge;
use crate::geometry::EdgeIdentity;
use crate::part::OperationError;
use crate::part::Part;
use crate::part::PartError;

/// Checks a vertex's input: `point` is finite and `tolerance`, in millimetres, is finite and not
/// negative.
///
/// # Errors
///
/// [`PartError::Tolerance`] (as [`OperationError::Record`]) where the tolerance is not one, and
/// [`OperationError::InvalidPoint`] where `point` is not finite.
pub fn check_vertex(point: golf_spaces::Point3, tolerance: f64) -> Result<(), OperationError> {
    check_tolerance(tolerance)?;
    match point.is_finite() {
        true => Ok(()),
        false => Err(OperationError::InvalidPoint),
    }
}

/// Checks that `tolerance`, in millimetres, is finite and not negative.
///
/// # Errors
///
/// [`PartError::Tolerance`] where it is not.
pub fn check_tolerance(tolerance: f64) -> Result<(), PartError> {
    match tolerance.is_finite() && tolerance >= 0. {
        true => Ok(()),
        false => Err(PartError::Tolerance(tolerance)),
    }
}

/// Checks a tolerance and a placement the kernel receives: the tolerance is finite and not
/// negative, and the placement is rigid by [`golf_spaces::canonical_rigid`].
pub fn check_input_frame(
    tolerance: f64,
    placement: impl TryInto<golf_spaces::Rigid<crate::geometry::Isometry<3>>>,
) -> Result<(), OperationError> {
    canonical_input_frame(tolerance, placement).map(|_| ())
}

pub(in crate::part) fn canonical_input_frame(
    tolerance: f64,
    placement: impl TryInto<golf_spaces::Rigid<crate::geometry::Isometry<3>>>,
) -> Result<golf_spaces::Rigid<crate::geometry::Isometry<3>>, OperationError> {
    check_tolerance(tolerance)?;
    placement
        .try_into()
        .map_err(|_| OperationError::InvalidPlacement)
}

/// Checks that a face loop's coedges join end to end and close: each `[start, end]` pair is the
/// vertices one coedge runs between, in loop order. `row` is the loop's index among the face's
/// loops, which the error names.
///
/// # Errors
///
/// [`PartError::EmptyLoop`] where `ends` is empty, and [`PartError::Unjoined`] where a coedge does
/// not start where the one before it ends, or the last does not end where the first starts.
pub fn check_loop<K: PartialEq>(row: usize, ends: &[[K; 2]]) -> Result<(), PartError> {
    check_loop_ends(row, ends.iter().map(|[start, end]| Ok([start, end])))
}

pub(in crate::part) fn check_loop_ends<K: PartialEq, E: From<PartError>>(
    row: usize,
    mut ends: impl Iterator<Item = Result<[K; 2], E>>,
) -> Result<(), E> {
    let [first, mut previous] = ends.next().ok_or(PartError::EmptyLoop { r#loop: row })??;
    let mut gap = None;
    let mut last = 0;
    for pair in ends {
        let [start, end] = pair?;
        if previous != start {
            gap.get_or_insert(last);
        }
        previous = end;
        last += 1;
    }
    if previous != first {
        gap.get_or_insert(last);
    }
    match gap {
        Some(after) => Err(PartError::Unjoined { r#loop: row, after }.into()),
        None => Ok(()),
    }
}

pub(in crate::part) fn check_loops<L: EdgeIdentity>(
    part: &Part,
    loops: &[Vec<Coedge<L>>],
) -> Result<(), OperationError> {
    loops.iter().enumerate().try_for_each(|(row, coedges)| {
        check_loop_ends(
            row,
            coedges.iter().map(|coedge| {
                let ends = part.edge_record(coedge.edge.edge_key())?.ends();
                Ok([
                    ends[usize::from(coedge.reversed)],
                    ends[usize::from(!coedge.reversed)],
                ])
            }),
        )
    })
}

pub(in crate::part) fn chain(
    part: &Part,
    coedges: Vec<Coedge>,
) -> Result<Vec<Vec<Coedge>>, OperationError> {
    let ends = coedges
        .iter()
        .map(|coedge| {
            let [start, end] = part.edge_record(coedge.edge)?.ends();
            Ok(match coedge.reversed {
                false => (start, end),
                true => (end, start),
            })
        })
        .collect::<Result<Vec<_>, OperationError>>()?;
    let mut used = vec![false; coedges.len()];
    let mut loops = Vec::new();
    while let Some(first) = used.iter().position(|used| !used) {
        let mut row = vec![first];
        used[first] = true;
        while ends[row[row.len() - 1]].1 != ends[first].0 {
            let at = ends[row[row.len() - 1]].1;
            let next = (0..coedges.len())
                .find(|&index| !used[index] && ends[index].0 == at)
                .ok_or(PartError::Unjoined {
                    r#loop: loops.len(),
                    after: row.len() - 1,
                })?;
            used[next] = true;
            row.push(next);
        }
        loops.push(
            row.into_iter()
                .map(|index| coedges[index].clone())
                .collect(),
        );
    }
    Ok(loops)
}
