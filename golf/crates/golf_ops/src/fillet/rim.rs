/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Chamfers by offsets of closed edges that the circles' path does not take, each a loop by
//! itself on both its faces, as where a plane cuts a cylinder aslant.
//!
//! The chamfer's spine is where the two faces, each moved by its distance, meet; the chamfer is
//! the ruled surface between the spine's feet on the two faces, and each face takes, in place of
//! the edge, the closed curve of its feet.

use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Pcurve;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Umm;
use golf_core::nurbs::KnotVector;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::ChangeMap;
use golf_core::part::EdgeKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_spaces::Point2;
use golf_spaces::Rigid;
use itertools::Itertools;

use super::Kind;
use super::between;
use super::between::Face;
use super::circles::ClosedBlend;
use super::circles::add_closed_blend;
use crate::OpError;
use crate::PARALLEL;
use crate::orient;

const UNSUPPORTED: OpError = OpError::Unsupported(
    "a chamfer by offsets of an edge that is not a line, an arc of a supported chain, or a closed \
     edge alone in its loops",
);

/// Chamfers `edges` of the part by offsets `kind`, each a closed edge alone in its loop on each
/// of its two faces.
pub(super) fn blend(
    operation: &mut Operation,
    edges: &[EdgeKey],
    kind: Kind,
) -> Result<ChangeMap, OpError> {
    operation.step(|operation| {
        let part = operation.part()?;
        let blends = edges
            .iter()
            .map(|&e| closed_blend(part, e, kind))
            .collect::<Result<Vec<_>, _>>()?;
        let mut changes = ChangeMap::identity(part);
        for blend in &blends {
            let later = add_closed_blend(operation, blend, &changes)?;
            changes.then(&later)?;
        }
        let touched = blends
            .iter()
            .flat_map(|b| b.faces)
            .map(|f| {
                changes
                    .face(f)?
                    .ok_or(golf_core::part::OperationError::Removed)
            })
            .collect::<Result<Vec<_>, _>>()?;
        super::refuse_crossing_loops(operation.part()?, touched)?;
        changes.then(operation.remove_unused()?.changes())?;
        changes.then(&crate::assemble::shells(operation)?)?;
        Ok(changes)
    })
}

/// Whether this module takes edge `e`: a closed edge alone at its vertex and alone in its loop on
/// each of its two faces.
pub(super) fn fits(part: &Part, e: EdgeKey) -> Result<bool, OpError> {
    let [v, w] = part.edge_record(e)?.ends();
    if v != w || part.vertex_edges(v)?.iter().copied().collect_array() != Some([e]) {
        return Ok(false);
    }
    let Some(faces) = part.edge_faces(e)?.iter().copied().collect_array::<2>() else {
        return Ok(false);
    };
    faces.iter().try_fold(faces[0] != faces[1], |all, &f| {
        Ok(all
            && part
                .face_record(f)?
                .loops()
                .iter()
                .any(|l| matches!(l.as_slice(), [c] if c.edge_key() == e)))
    })
}

/// The chamfer of edge `e`, or why it is not one this module makes.
fn closed_blend(part: &Part, e: EdgeKey, kind: Kind) -> Result<ClosedBlend, OpError> {
    let rec = part.edge_record(e)?;
    let [v, w] = rec.ends();
    if v != w || part.vertex_edges(v)?.iter().copied().collect_array() != Some([e]) {
        return Err(UNSUPPORTED);
    }
    let view = part.edge(e)?;
    let faces = view.two_faces()?;
    // Whether each face's loop, which must be the edge alone, runs it against its direction.
    let loop_way = |f| -> Result<bool, OpError> {
        let record = part.face_record(f)?;
        match record
            .loops()
            .iter()
            .find(|l| l.iter().any(|c| c.edge_key() == e))
            .map(Vec::as_slice)
        {
            Some([c]) => Ok(c.reversed),
            _ => Err(UNSUPPORTED),
        }
    };
    let reversed = [loop_way(faces[0])?, loop_way(faces[1])?];
    let convex = view
        .sharp_at_middle(PARALLEL)?
        .ok_or(OpError::Invalid("blending faces that meet tangentially"))?;
    let Kind::Offset(distances) = kind.across(faces)? else {
        return Err(UNSUPPORTED);
    };
    let distances = match convex {
        true => [-distances.first, -distances.second],
        false => [distances.first, distances.second],
    };
    let tolerance = faces
        .iter()
        .map(|&f| part.face_record(f).map(|r| r.tolerance()))
        .try_fold(rec.tolerance().max(BASE_TOLERANCE), |most, t| {
            Ok::<_, OpError>(most.max(t?))
        })?;
    let sides = [Face::of(part, faces[0])?, Face::of(part, faces[1])?];
    let worded = |e: OpError| match e {
        OpError::Invalid(m) if m == between::CURVATURE => {
            OpError::Invalid("a chamfer too large for a face's curvature")
        }
        OpError::Invalid(m) if m == between::UNREACHED => {
            OpError::Invalid("a chamfer too large for the faces beside it")
        }
        e => e,
    };
    let spines = between::spine(&sides, distances, tolerance).map_err(worded)?;
    let [spine] = spines.as_slice() else {
        return Err(OpError::Unsupported("a chamfer whose spine does not close"));
    };
    if !(spine.segment.closed && spine.segment.complete) {
        return Err(OpError::Unsupported("a chamfer whose spine does not close"));
    }
    let span = spine.span();
    let strip = super::general::strip(spine, [0., span], tolerance)?;
    let [u0, v0, u1, v1] = strip.rectangle;
    // The spine is in the part's frame and the part's records in the edge's body's.
    let to_body = part.edge(e)?.body_placement()?.rigid().inverse()?;
    let edge_curve = rec.curve_local();
    // Each contact's range runs from the spine's start to its end.
    let side = |k: usize| -> Result<(Arc<SpaceCurve>, bool, Arc<Pcurve>), OpError> {
        let contact = &strip.contacts[k];
        let curve = Arc::new(SpaceCurve::free(
            contact.curve.as_geometry().clone(),
            to_body.compose(contact.curve.isometry)?,
        ));
        // The loop runs the new curve the way it ran the edge, compared where the spine starts.
        let start = Umm(contact.range.0);
        let at = curve.point(start);
        let t = edge_curve.project(&at, None)?;
        let edge_way = match reversed[k] {
            true => -edge_curve.tangent(t),
            false => edge_curve.tangent(t),
        };
        let way = edge_way.dot(curve.tangent(start)) < 0.;
        // On the strip, contact `k` is its side at `v0` or `v1`, the strip's `u` running from `u0`
        // to `u1` as the spine's does.
        let v = [v0, v1][k];
        let pcurve = straight(Point2::new(u0, v), Point2::new(u1, v), curve.span())?;
        Ok((curve, way, Arc::new(pcurve)))
    };
    let [(first, way0, pcurve0), (second, way1, pcurve1)] = [side(0)?, side(1)?];
    let (middle, out) = {
        let (a, na) = spine.contact(0, span / 2.)?;
        let (b, nb) = spine.contact(1, span / 2.)?;
        ((a + b) / 2., na + nb)
    };
    let same = orient::same_sense(&strip.surface, middle, out)?;
    Ok(ClosedBlend {
        edge: e,
        faces,
        curves: [first, second],
        reversed: [way0, way1],
        pcurves: [Some(pcurve0), Some(pcurve1)],
        surface: strip.surface.moved(to_body)?,
        same,
        tolerance: strip
            .contacts
            .iter()
            .map(|c| c.error)
            .fold(tolerance, f64::max),
    })
}

/// The straight pcurve from `from` to `to` whose `u` runs from zero to `length`.
fn straight(from: Point2, to: Point2, length: f64) -> Result<Pcurve, OpError> {
    let knots =
        KnotVector::new(vec![0., 0., length, length], 1, false).map_err(GeometryError::from)?;
    let line = golf_core::nurbs::NurbsCurve::new(knots, vec![from, to], None)
        .map_err(GeometryError::from)?;
    Ok(Pcurve::new(
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(line)?),
        Rigid::IDENTITY,
    ))
}
