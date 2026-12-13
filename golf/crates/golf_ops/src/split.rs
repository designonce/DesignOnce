/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Faces split along curves that lie on them.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use golf_core::geometry::Pcurve;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Umm;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_spaces::IntoTolerance;

use crate::OpError;
use crate::curves::Uncertainty;
use crate::curves::pcurve_over;

/// A curve on a face, along which the face is split.
#[derive(Clone, Debug)]
pub struct FaceCut {
    /// The face to split.
    pub face: FaceKey,
    /// In the face's surface's parameters.
    pub curve: Arc<Pcurve>,
    /// The part of the curve to cut along, in its `u`, increasing.
    pub range: (f64, f64),
}

/// What [`apply_split_faces`] made.
#[derive(Clone, Debug, Default)]
pub struct Splits {
    /// The edges along the curves.
    pub edges: Vec<EdgeKey>,
    /// Each face cut, and the faces it is now.
    pub faces: Vec<(FaceKey, Vec<FaceKey>)>,
    /// The marks made of parts of the curves that bound no piece, with their faces.
    pub marks: Vec<(FaceKey, golf_core::part::MarkKey)>,
}

/// What [`split_faces`] made, and its record.
#[derive(Clone, Debug)]
pub struct SplitRecord {
    /// The record of the operation that split the faces.
    pub record: OperationRecord,
    /// The edges along the curves.
    pub edges: Vec<EdgeKey>,
    /// Each face cut, and the faces it is now.
    pub faces: Vec<(FaceKey, Vec<FaceKey>)>,
    /// The marks made of parts of the curves that bound no piece, with their faces.
    pub marks: Vec<(FaceKey, golf_core::part::MarkKey)>,
}

/// `part` with each face of `cuts` split along the parts of its curves inside it, keeping every
/// piece; parts outside the face or along its edges are left out, and curves on one face are split
/// where they cross. A part of a curve that bounds no piece, such as one that ends inside its face,
/// is not refused: it becomes a mark on the face, given in [`SplitRecord::marks`]. A sheet stays
/// one sheet and a body stays closed. The default tolerance is
/// golf's base tolerance, or the rounding of the part's largest coordinate where that is larger.
///
/// # Errors
///
/// [`OpError::Tolerance`] when `tolerance` is not positive and finite. [`OpError::Unsupported`]
/// when a face of `cuts` is a mesh face. [`OpError::Invalid`] when a curve crosses itself, a cut's
/// range does not increase, or no cut has a part inside its face. [`OpError::Operation`] when a
/// face of `cuts` is not a face of the part. Other errors when a record of the part cannot be read
/// or the result is not valid.
pub fn split_faces(
    part: &mut Part,
    cuts: &[FaceCut],
    tolerance: impl IntoTolerance,
) -> Result<SplitRecord, OpError> {
    let tolerance = crate::check::tolerance_for(tolerance, [&*part])?;
    let mut splits = Splits::default();
    let record = part.edit_with_report(|operation| {
        splits = apply_split_faces(operation, cuts, tolerance)?;
        Ok::<_, OpError>(())
    })?;
    // Committing keeps the operation's keys.
    Ok(SplitRecord {
        record,
        edges: splits.edges,
        faces: splits.faces,
        marks: splits.marks,
    })
}

/// [`split_faces`] in the caller's operation, validating its result.
///
/// # Errors
///
/// The errors of [`split_faces`].
pub fn apply_split_faces(
    operation: &mut Operation,
    cuts: &[FaceCut],
    tolerance: impl IntoTolerance,
) -> Result<Splits, OpError> {
    let tolerance = crate::check::tolerance_for(tolerance, [operation.part()?])?;
    if cuts.is_empty() {
        return Ok(Splits::default());
    }
    let before = crate::read_snapshot(operation)?;
    let (edges, input) = crate::boolean::split_faces(operation, cuts, tolerance)?;
    crate::marks::settle_marks(operation, &[&before])?;
    let marks = crate::marks::new_marks(&before, operation.part()?);
    let mut pieces = face_pieces(operation, input)?;
    let faces = cuts
        .iter()
        .map(|c| c.face)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|face| (face, pieces.remove(&face).unwrap_or_else(|| vec![face])))
        .collect();
    Ok(Splits {
        edges,
        faces,
        marks,
    })
}

/// `target` with its faces cut along where `tool`'s faces cross them, and along `tool`'s edges
/// that lie on them, keeping every piece. The target keeps its volume, area, bodies, sheets and
/// facing; `tool` does not change. Either may hold sheets.
///
/// # Errors
///
/// [`OpError::Unsupported`] when either part holds wires or has mesh faces.
/// [`OpError::Operation`] when `tool` is not committed. Other errors when a record of either part
/// cannot be read or the result is not valid.
pub fn imprint(target: &mut Part, tool: &Part) -> Result<SplitRecord, OpError> {
    tool.check_committed_source()?;
    let mut splits = Splits::default();
    let record = target.edit_with_report(|operation| {
        splits = apply_imprint(operation, tool)?;
        Ok::<_, OpError>(())
    })?;
    // Committing keeps the operation's keys.
    Ok(SplitRecord {
        record,
        edges: splits.edges,
        faces: splits.faces,
        marks: splits.marks,
    })
}

/// [`imprint`] in the caller's operation, validating its result; the record's faces are those cut
/// in two or more.
///
/// # Errors
///
/// The errors of [`imprint`].
pub fn apply_imprint(operation: &mut Operation, tool: &Part) -> Result<Splits, OpError> {
    let before = crate::read_snapshot(operation)?;
    let (edges, input) = crate::boolean::imprint(operation, tool)?;
    crate::marks::settle_marks(operation, &[&before])?;
    let marks = crate::marks::new_marks(&before, operation.part()?);
    if edges.is_empty() {
        return Ok(Splits {
            marks,
            ..Splits::default()
        });
    }
    let faces = face_pieces(operation, input)?
        .into_iter()
        .filter(|(_, pieces)| pieces.len() > 1)
        .collect();
    Ok(Splits {
        edges,
        faces,
        marks,
    })
}

/// The faces of the operation's part, in key order, whose source is each face of the part
/// `input`.
fn face_pieces(
    operation: &Operation,
    input: golf_core::part::PartKey,
) -> Result<BTreeMap<FaceKey, Vec<FaceKey>>, OpError> {
    let report = operation.report()?;
    let part = operation.part()?;
    let pieces = report
        .sources
        .iter()
        .filter(|(_, source)| source.part == input)
        .filter_map(|(made, source)| match (*made, source.key) {
            (Entity::Face(f), Entity::Face(from)) if part.face_record(f).is_ok() => Some((from, f)),
            _ => None,
        })
        .fold(
            BTreeMap::<FaceKey, BTreeSet<FaceKey>>::new(),
            |mut map, (from, f)| {
                map.entry(from).or_default().insert(f);
                map
            },
        );
    Ok(pieces
        .into_iter()
        .map(|(from, faces)| (from, faces.into_iter().collect()))
        .collect())
}

/// A cut of `face` of `part` along `curve`, in the part's coordinates, over `range` of its `u`,
/// with the curve's pcurve fitted on the face's surface. The default tolerance is golf's base
/// tolerance, or the rounding of the part's largest coordinate where that is larger.
///
/// # Errors
///
/// [`OpError::Invalid`] when the curve is further from the surface than `tolerance`, or than the
/// face's own tolerance where that is larger. [`OpError::Tolerance`] when `tolerance` is not
/// positive and finite. [`OpError::Operation`] when `face` is not a face of `part`. Other errors
/// when the pcurve cannot be fitted.
pub fn face_cut(
    part: &Part,
    face: FaceKey,
    curve: &SpaceCurve,
    range: (f64, f64),
    tolerance: impl IntoTolerance,
) -> Result<FaceCut, OpError> {
    let tolerance = crate::check::tolerance_for(tolerance, [part])?;
    let record = part.face(face)?;
    let uncertainty = Uncertainty {
        curve: 0.,
        surface: record.tolerance(),
    };
    // A pcurve is the same on the placed surface as on the face's own.
    let surface = record.surface()?;
    let (pcurve, error) = pcurve_over(
        surface,
        curve,
        (Umm(range.0), Umm(range.1)),
        tolerance,
        uncertainty,
    )?;
    if error > tolerance.max(record.tolerance()) {
        return Err(OpError::Invalid(
            "a curve is further from its face than the tolerance",
        ));
    }
    Ok(FaceCut {
        face,
        curve: Arc::new(pcurve),
        range,
    })
}
