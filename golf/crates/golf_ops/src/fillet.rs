/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Fillets and chamfers along lines and coaxial arcs, built face by face or with Boolean tools.

mod between;
mod chains;
mod circles;
mod cut;
mod general;
#[cfg(test)]
mod general_tests;
mod law;
mod linear;
mod pipe;
mod rim;
#[cfg(test)]
mod rim_general_tests;
mod section;
mod varying;

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::sync::Arc;

pub use between::FilletBetween;
pub use between::Section;
pub use between::SectionArc;
pub use between::Side;
pub use between::fillet_between;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::edge_graph::EdgeGraph;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::BatchEntity;
use golf_core::part::BatchRef;
use golf_core::part::ChangeMap;
use golf_core::part::Coedge;
use golf_core::part::EdgeKey;
use golf_core::part::Entity;
use golf_core::part::FaceDomain;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_surfacing::Through;
use itertools::Itertools;
use law::LawBlend;
pub use law::RadiusLaw;
use linear::FilletCone;
use pipe::PipeBlend;
pub(crate) use pipe::moved_on_canal;
pub(crate) use pipe::pipe_about;

use crate::OpError;
use crate::PARALLEL;
use crate::assemble::Assembler;
use crate::assemble::Run;
use crate::check::Empty;
use crate::check::validate;
use crate::orient;
use crate::planar::Flat;
use crate::planar::flat;
use crate::planar::is_line;
use crate::planar::meet;
use crate::planar::pierce;
use crate::planar::run;
use crate::planar::segment;

/// Rounds `edges` of `target` to `radius`, in millimetres, by blending their faces in place, and
/// returns the record of the change.
///
/// It rounds:
/// - lines between planes;
/// - whole circles;
/// - chains of lines and arcs on a plane;
/// - other chains of edges between any two faces whose surfaces can be offset along their
///   normals.
///
/// Rounds join where their faces run on smoothly, with a corner where two or three rounds meet.
/// Where convex and concave edges meet, the concave edges are rounded first. A round on a sheet
/// ends where the sheet ends. [`fillet_cut`] rounds edges with Boolean tools instead.
///
/// # Errors
///
/// [`OpError::Invalid`] when `radius` is not positive and finite, or `edges` is empty.
/// [`OpError::Unsupported`] when an edge is a wireframe's, or an edge or a meeting of rounds is of
/// a kind not handled yet. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails its
/// other checks. Other errors when a record cannot be read or a blend surface cannot be built.
pub fn fillet(
    target: &mut Part,
    edges: &[EdgeKey],
    radius: f64,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_fillet(operation, edges, radius))
}

/// Rounds the selected edges and validates the result before returning it to the caller's
/// operation.
///
/// # Errors
///
/// [`OpError::Invalid`] when `radius` is not positive and finite, or `edges` is empty.
/// [`OpError::Unsupported`] when an edge is a wireframe's, or an edge or a meeting of rounds is of
/// a kind not handled yet. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails its
/// other checks. Other errors when a record cannot be read or a blend surface cannot be built.
pub fn apply_fillet(
    operation: &mut Operation,
    edges: &[EdgeKey],
    radius: f64,
) -> Result<(), OpError> {
    crate::solids::selected_of(
        operation,
        edges,
        crate::solids::edge_owner,
        true,
        |op, keys| apply_fillet_local(op, keys, radius),
    )
}

fn apply_fillet_local(
    operation: &mut Operation,
    edges: &[EdgeKey],
    radius: f64,
) -> Result<(), OpError> {
    round_edges(operation, edges, radius)?;
    validate(operation, Empty::Refused)
}

pub(crate) fn round_edges(
    operation: &mut Operation,
    edges: &[EdgeKey],
    radius: f64,
) -> Result<(), OpError> {
    round_edges_by(operation, edges, radius, Route::Fitting)
}

fn round_edges_by(
    operation: &mut Operation,
    edges: &[EdgeKey],
    radius: f64,
    route: Route,
) -> Result<(), OpError> {
    operation.step(|operation| {
        if !(radius.is_finite() && radius > 0.) {
            return Err(OpError::Invalid("a fillet needs a positive radius"));
        }
        // A sheet's edges are rounded by the step that takes any two faces, which ends a round
        // where its faces end.
        let part = operation.part()?;
        let on_sheet = edges.iter().try_fold(false, |any, &e| {
            Ok::<_, OpError>(
                any || matches!(
                    crate::solids::edge_owner(part, e)?,
                    golf_core::part::Owner::Sheet(_)
                ),
            )
        })?;
        let route = match on_sheet {
            true => Route::General,
            false => route,
        };
        blend_by(operation, edges, Kind::Round(radius), route).map(|_| ())
    })
}

/// [`fillet`] with every set of edges joined at their ends rounded by the step that takes any two
/// faces, including the sets `fillet` gives to its steps for planes, circles and chains.
#[cfg(test)]
pub(crate) fn fillet_by_general_step(
    target: &mut Part,
    edges: &[EdgeKey],
    radius: f64,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| {
        crate::solids::selected_of(
            operation,
            edges,
            crate::solids::edge_owner,
            true,
            |op, keys| {
                round_edges_by(op, keys, radius, Route::General)?;
                validate(op, Empty::Refused)
            },
        )
    })
}

/// [`chamfer_offsets`] with every set of edges joined at their ends bevelled by the step that takes
/// any two faces, including the sets `chamfer_offsets` gives to its steps for planes, circles,
/// chains and rims.
#[cfg(test)]
pub(crate) fn chamfer_offsets_by_general_step(
    target: &mut Part,
    edges: &[EdgeKey],
    distances: [f64; 2],
    reference: Option<FaceKey>,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| {
        crate::solids::selected_of(
            operation,
            edges,
            crate::solids::edge_owner,
            true,
            |op, keys| {
                op.step(|op| {
                    let distances = Distances::new(distances, &reference)?;
                    blend_by(op, keys, Kind::Offset(distances), Route::General).map(|_| ())
                })?;
                validate(op, Empty::Refused)
            },
        )
    })
}

/// Rounds each edge with a radius that changes linearly along it, from the first radius at the
/// edge's start vertex to the second at its end vertex. Edges whose two radii are equal are
/// rounded as [`fillet`] rounds them, one `fillet` per radius. An edge whose radii differ, at
/// vertices no other of the edges shares, must be a line between two planes ending at vertices of
/// three planes, rounded by a cone, or an arc in a plane beside a cylinder or cone about its axis,
/// ending on planes square to it, each of whose sections square to the arc is the arc of its
/// radius touching both faces.
///
/// # Errors
///
/// [`OpError::Invalid`] when `edges` is empty or a radius is not positive and finite.
/// [`OpError::Unsupported`] when an edge is a sheet's or a wireframe's, varying edges meet at a
/// vertex, an edge whose radii differ is neither such a line nor such an arc, or a round is of a
/// kind not handled yet. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails its
/// other checks. Other errors when a record cannot be read or a blend surface cannot be built.
pub fn fillet_linear(
    target: &mut Part,
    edges: &[(EdgeKey, [f64; 2])],
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_fillet_linear(operation, edges))
}

/// [`fillet_linear`] in the caller's operation, validating its result.
///
/// # Errors
///
/// [`OpError::Invalid`] when `edges` is empty or a radius is not positive and finite.
/// [`OpError::Unsupported`] when an edge is a sheet's or a wireframe's, varying edges meet at a
/// vertex, an edge whose radii differ is neither a line between two planes nor an arc beside a
/// cylinder or cone about its axis, or a round is of a kind not handled yet. [`OpError::Opened`]
/// when the result would leave a body open.
/// [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails its
/// other checks. Other errors when a record cannot be read or a blend surface cannot be built.
pub fn apply_fillet_linear(
    operation: &mut Operation,
    edges: &[(EdgeKey, [f64; 2])],
) -> Result<(), OpError> {
    if edges.is_empty() {
        return Err(OpError::Invalid("no edges to blend"));
    }
    crate::solids::selected(
        operation,
        edges,
        |part, (edge, _)| crate::solids::edge_owner(part, edge),
        apply_fillet_linear_local,
    )
}

fn apply_fillet_linear_local(
    operation: &mut Operation,
    edges: &[(EdgeKey, [f64; 2])],
) -> Result<(), OpError> {
    operation.step(|operation| {
        if !edges
            .iter()
            .flat_map(|(_, radii)| radii)
            .all(|r| r.is_finite() && *r > 0.)
        {
            return Err(OpError::Invalid("a fillet needs a positive radius"));
        }
        let part = operation.part()?;
        let (constant, varying): (Vec<_>, Vec<_>) = edges
            .iter()
            .copied()
            .partition(|(_, [start, end])| start == end);
        let mut uses = BTreeMap::<VertexKey, usize>::new();
        for &(edge, _) in edges {
            for v in part.edge_record(edge)?.ends() {
                *uses.entry(v).or_default() += 1;
            }
        }
        for &(edge, _) in &varying {
            if part
                .edge_record(edge)?
                .ends()
                .iter()
                .any(|v| uses.get(v) != Some(&1))
            {
                return Err(OpError::Unsupported("varying fillets meeting at a vertex"));
            }
        }
        // Edges of one constant radius are rounded together, as `fillet` rounds them.
        let rounds = constant.iter().fold(
            Vec::<(f64, Vec<EdgeKey>)>::new(),
            |mut rounds, &(edge, [r, _])| {
                match rounds.iter_mut().find(|(radius, _)| *radius == r) {
                    Some((_, keys)) => keys.push(edge),
                    None => rounds.push((r, vec![edge])),
                }
                rounds
            },
        );
        let mut changes = ChangeMap::identity(part);
        for (radius, keys) in rounds {
            let keys = keys
                .into_iter()
                .map(|edge| {
                    changes.edge(edge)?.ok_or(OpError::Unsupported(
                        "an edge consumed by a fillet of another radius",
                    ))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let later = blend(operation, &keys, Kind::Round(radius))?;
            changes.then(&later)?;
        }
        // Each varying edge on its own: it shares no corner, so its blend is apart from others.
        for (edge, radii) in varying {
            let edge = changes
                .edge(edge)?
                .ok_or(golf_core::part::OperationError::Removed)?;
            let later = blend(operation, &[edge], Kind::Linear(radii))?;
            changes.then(&later)?;
        }
        Ok(())
    })?;
    validate(operation, Empty::Refused)
}

/// Rounds each edge with a radius that follows `law` along it, from the edge's start vertex to its
/// end vertex. A law whose control radii are all equal rounds the edges as [`fillet`] does.
///
/// With a varying law, a line between two planes that no other of the edges meets, ending at
/// vertices of three planes, is rounded by the envelope of the balls. Where the law's slope rises
/// at a knot, a band of the ball there joins the two stretches; where it drops, they meet along a
/// plane curve, which is supported between stretches that are linear. Other edges must be in
/// chains of lines and arcs on a plane that meet tangentially, as [`fillet`] rounds them, each
/// beside a plane or a cylinder or cone about the arc's axis, and the open ends of a chain on
/// planes square to it. There each section square to an edge is the arc of the law's radius there
/// touching both faces, and two edges meet on the section they share. Where their radii differ
/// there, a plane face between their two sections joins them. Along an arc the radius is within
/// [`golf_spaces::rounding::stop`] of the edge tolerance of the law's.
///
/// # Errors
///
/// [`OpError::Invalid`] when `edges` is empty, or `law`'s knots or radii are not valid.
/// [`OpError::Unsupported`] when an edge is a sheet's or a wireframe's, edges of a varying law are
/// neither such lines nor such chains, or a blend is of a kind not handled yet.
/// [`OpError::Opened`] when the result would leave a body open. [`OpError::NotPositive`], or
/// [`OpError::Context`] holding the issue, when the result fails its other checks. Other errors
/// when a record cannot be read or a blend surface cannot be built.
pub fn fillet_law(
    target: &mut Part,
    edges: &[EdgeKey],
    law: &RadiusLaw,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_fillet_law(operation, edges, law))
}

/// [`fillet_law`] in the caller's operation, validating its result.
///
/// # Errors
///
/// [`OpError::Invalid`] when `edges` is empty, or `law`'s knots or radii are not valid.
/// [`OpError::Unsupported`] when an edge is a sheet's or a wireframe's, edges of a varying law are
/// neither lines between planes that meet no other nor chains of lines and arcs on a plane, or a
/// blend is of a kind not handled yet. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails its
/// other checks. Other errors when a record cannot be read or a blend surface cannot be built.
pub fn apply_fillet_law(
    operation: &mut Operation,
    edges: &[EdgeKey],
    law: &RadiusLaw,
) -> Result<(), OpError> {
    crate::solids::selected(operation, edges, crate::solids::edge_owner, |op, keys| {
        apply_law_local(op, keys, law, false)
    })
}

/// Bevels each edge with a flat face set back along each face by a distance that follows `law`
/// along it, as [`fillet_law`] runs its radius and takes its edges: the chamfer between the
/// contacts of the balls of the fillet whose contacts are those distances back. Along a chain of
/// lines and arcs each section square to an edge is the line between the points those distances
/// back. A law whose control distances are all equal bevels the edges as [`chamfer`] does. The end
/// faces of a varying chamfer must be square to its edge.
///
/// # Errors
///
/// [`OpError::Invalid`] when `edges` is empty, or `law`'s knots or radii are not valid.
/// [`OpError::Unsupported`] when an edge is a sheet's or a wireframe's, edges of a varying law are
/// neither lines between planes that meet no other nor chains of lines and arcs on a plane, or a
/// blend is of a kind not handled yet. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails its
/// other checks. Other errors when a record cannot be read or a blend surface cannot be built.
pub fn chamfer_law(
    target: &mut Part,
    edges: &[EdgeKey],
    law: &RadiusLaw,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_chamfer_law(operation, edges, law))
}

/// [`chamfer_law`] in the caller's operation, validating its result.
///
/// # Errors
///
/// [`OpError::Invalid`] when `edges` is empty, or `law`'s knots or radii are not valid.
/// [`OpError::Unsupported`] when an edge is a sheet's or a wireframe's, edges of a varying law are
/// neither lines between planes that meet no other nor chains of lines and arcs on a plane, or a
/// blend is of a kind not handled yet. [`OpError::Opened`] when the result would leave a body open.
/// [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails its
/// other checks. Other errors when a record cannot be read or a blend surface cannot be built.
pub fn apply_chamfer_law(
    operation: &mut Operation,
    edges: &[EdgeKey],
    law: &RadiusLaw,
) -> Result<(), OpError> {
    crate::solids::selected(operation, edges, crate::solids::edge_owner, |op, keys| {
        apply_law_local(op, keys, law, true)
    })
}

fn apply_law_local(
    operation: &mut Operation,
    edges: &[EdgeKey],
    law: &RadiusLaw,
    flat: bool,
) -> Result<(), OpError> {
    if edges.is_empty() {
        return Err(OpError::Invalid("no edges to blend"));
    }
    match (law.constant()?, flat) {
        (Some(radius), false) => {
            round_edges(operation, edges, radius)?;
            return validate(operation, Empty::Refused);
        }
        (Some(distance), true) => {
            operation.step(|op| {
                let distances = Distances::new([distance; 2], &None)?;
                blend(op, edges, Kind::Bevel(distances)).map(|_| ())
            })?;
            return validate(operation, Empty::Refused);
        }
        (None, _) => {}
    }
    operation.step(|operation| {
        let part = operation.part()?;
        let kind = Kind::Law { flat };
        let mut changes = ChangeMap::identity(part);
        // A line that meets no other edge is rounded by the balls' envelope; other edges as chains
        // of sections square to them.
        for set in sets(part, edges)? {
            let set = set
                .into_iter()
                .map(|edge| {
                    changes
                        .edge(edge)?
                        .ok_or(golf_core::part::OperationError::Removed)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let later = match set.as_slice() {
                &[edge] if is_line(operation.part()?, edge) => {
                    blend_lines_with(operation, &set, kind, Some(law))?
                }
                _ => chains::blend_with(operation, &set, kind, Some(law))?,
            };
            changes.then(&later)?;
        }
        Ok::<_, OpError>(())
    })?;
    validate(operation, Empty::Refused)
}

/// Rounds edges using Boolean tools as an explicit alternative to face blending.
///
/// # Errors
///
/// [`OpError::Invalid`] when `radius` is not positive and finite, or `edges` is empty.
/// [`OpError::Unsupported`] when an edge is a sheet's or a wireframe's, the edges are not all
/// convex or all concave, or the rounds meet or end in a way not handled yet. [`OpError::Opened`]
/// when the result would leave a body open. [`OpError::NotPositive`], or [`OpError::Context`]
/// holding the issue, when the result fails its other checks. Other errors when a record cannot be
/// read or a blend surface cannot be built.
pub fn fillet_cut(
    target: &mut Part,
    edges: &[EdgeKey],
    radius: f64,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_fillet_cut(operation, edges, radius))
}

/// Rounds the selected edges with Boolean tools in the caller's operation.
///
/// # Errors
///
/// [`OpError::Invalid`] when `radius` is not positive and finite, or `edges` is empty.
/// [`OpError::Unsupported`] when an edge is a sheet's or a wireframe's, the edges are not all
/// convex or all concave, or the rounds meet or end in a way not handled yet. [`OpError::Opened`]
/// when the result would leave a body open. [`OpError::NotPositive`], or [`OpError::Context`]
/// holding the issue, when the result fails its other checks. Other errors when a record cannot be
/// read or a blend surface cannot be built.
pub fn apply_fillet_cut(
    operation: &mut Operation,
    edges: &[EdgeKey],
    radius: f64,
) -> Result<(), OpError> {
    crate::solids::selected(operation, edges, crate::solids::edge_owner, |op, keys| {
        apply_fillet_cut_local(op, keys, radius)
    })
}

fn apply_fillet_cut_local(
    operation: &mut Operation,
    edges: &[EdgeKey],
    radius: f64,
) -> Result<(), OpError> {
    cut::cut(operation, edges, radius)?;
    validate(operation, Empty::Refused)
}

/// Bevels edges, cutting back each face by `distance`.
///
/// # Errors
///
/// [`OpError::Invalid`] when `distance` is not positive and finite, or `edges` is empty.
/// [`OpError::Unsupported`] when an edge is a sheet's or a wireframe's, or an edge or a meeting of
/// chamfers is of a kind not handled yet. [`OpError::Opened`] when the result would leave a body
/// open. [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails
/// its other checks. Other errors when a record cannot be read or a blend surface cannot be built.
pub fn chamfer(
    target: &mut Part,
    edges: &[EdgeKey],
    distance: f64,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| apply_chamfer(operation, edges, distance))
}

/// Bevels the selected edges and validates the result in the caller's operation.
///
/// # Errors
///
/// [`OpError::Invalid`] when `distance` is not positive and finite, or `edges` is empty.
/// [`OpError::Unsupported`] when an edge is a sheet's or a wireframe's, or an edge or a meeting of
/// chamfers is of a kind not handled yet. [`OpError::Opened`] when the result would leave a body
/// open. [`OpError::NotPositive`], or [`OpError::Context`] holding the issue, when the result fails
/// its other checks. Other errors when a record cannot be read or a blend surface cannot be built.
pub fn apply_chamfer(
    operation: &mut Operation,
    edges: &[EdgeKey],
    distance: f64,
) -> Result<(), OpError> {
    apply_chamfer_two_distances(operation, edges, [distance; 2], None)
}

/// `part` with `edges` bevelled `distances[0]` back along `reference` and `distances[1]` along
/// each edge's other face. Two different distances need a reference face that every edge bounds.
/// Besides the edges [`fillet`] takes, it bevels an edge of any curve on a plane beside a face
/// swept from it along the plane's normal, with a ruled face between the contacts.
///
/// # Errors
///
/// [`OpError::Invalid`] when a distance is not positive and finite, `edges` is empty, or two
/// different distances have no `reference` that every edge bounds. [`OpError::Unsupported`] when an
/// edge is a sheet's or a wireframe's, or an edge or a meeting of chamfers is of a kind not handled
/// yet. [`OpError::Opened`] when the result would leave a body open. [`OpError::NotPositive`], or
/// [`OpError::Context`] holding the issue, when the result fails its other checks. Other errors
/// when a record cannot be read or a blend surface cannot be built.
pub fn chamfer_two_distances(
    target: &mut Part,
    edges: &[EdgeKey],
    distances: [f64; 2],
    reference: Option<FaceKey>,
) -> Result<OperationRecord, OpError> {
    target.edit_with_report(|operation| {
        apply_chamfer_two_distances(operation, edges, distances, reference)
    })
}

/// [`chamfer_two_distances`] in the caller's operation, validating its result.
///
/// # Errors
///
/// [`OpError::Invalid`] when a distance is not positive and finite, `edges` is empty, or two
/// different distances have no `reference` that every edge bounds. [`OpError::Unsupported`] when an
/// edge is a sheet's or a wireframe's, or an edge or a meeting of chamfers is of a kind not handled
/// yet. [`OpError::Opened`] when the result would leave a body open. [`OpError::NotPositive`], or
/// [`OpError::Context`] holding the issue, when the result fails its other checks. Other errors
/// when a record cannot be read or a blend surface cannot be built.
pub fn apply_chamfer_two_distances(
    operation: &mut Operation,
    edges: &[EdgeKey],
    distances: [f64; 2],
    reference: Option<FaceKey>,
) -> Result<(), OpError> {
    crate::solids::selected(operation, edges, crate::solids::edge_owner, |op, keys| {
        apply_chamfer_two_distances_local(op, keys, distances, reference)
    })
}

fn apply_chamfer_two_distances_local(
    operation: &mut Operation,
    edges: &[EdgeKey],
    distances: [f64; 2],
    reference: Option<FaceKey>,
) -> Result<(), OpError> {
    operation.step(|operation| {
        let distances = Distances::new(distances, &reference)?;
        blend(operation, edges, Kind::Bevel(distances)).map(|_| ())
    })?;
    validate(operation, Empty::Refused)
}

/// `part` with `edges` bevelled by a face that is `distances[0]` from `reference` and
/// `distances[1]` from each edge's other face: the bevel runs where the two faces, each moved
/// into the solid by its distance (out of it at a concave edge), meet, and joins the feet of that
/// curve on the two faces. Two different distances need a reference face that every edge bounds.
/// Edges between faces of any kind are bevelled as [`fillet`] rounds them, with a straight section
/// in place of each arc, and a corner of three as the plane through the feet of the corner's
/// ball. A sheet's edges are bevelled as `fillet` rounds them, each chamfer ending where its faces
/// end, along the line between where its contacts reach their free edges.
///
/// # Errors
///
/// [`OpError::Invalid`] when a distance is not positive and finite, `edges` is empty, or two
/// different distances have no `reference` that every edge bounds. [`OpError::Unsupported`] when an
/// edge is a wireframe's, or an edge or a meeting of chamfers is of a kind not handled yet.
/// [`OpError::Opened`] when the result would leave a body open. [`OpError::NotPositive`], or
/// [`OpError::Context`] holding the issue, when the result fails its other checks. Other errors
/// when a record cannot be read or a blend surface cannot be built.
pub fn chamfer_offsets(
    target: &mut Part,
    edges: &[EdgeKey],
    distances: [f64; 2],
    reference: Option<FaceKey>,
) -> Result<OperationRecord, OpError> {
    target
        .edit_with_report(|operation| apply_chamfer_offsets(operation, edges, distances, reference))
}

/// [`chamfer_offsets`] in the caller's operation, validating its result.
///
/// # Errors
///
/// [`OpError::Invalid`] when a distance is not positive and finite, `edges` is empty, or two
/// different distances have no `reference` that every edge bounds. [`OpError::Unsupported`] when an
/// edge is a wireframe's, or an edge or a meeting of chamfers is of a kind not handled yet.
/// [`OpError::Opened`] when the result would leave a body open. [`OpError::NotPositive`], or
/// [`OpError::Context`] holding the issue, when the result fails its other checks. Other errors
/// when a record cannot be read or a blend surface cannot be built.
pub fn apply_chamfer_offsets(
    operation: &mut Operation,
    edges: &[EdgeKey],
    distances: [f64; 2],
    reference: Option<FaceKey>,
) -> Result<(), OpError> {
    crate::solids::selected_of(
        operation,
        edges,
        crate::solids::edge_owner,
        true,
        |op, keys| {
            op.step(|op| {
                let distances = Distances::new(distances, &reference)?;
                let route = on_sheet(op.part()?, keys, Route::Fitting)?;
                blend_by(op, keys, Kind::Offset(distances), route).map(|_| ())
            })?;
            validate(op, Empty::Refused)
        },
    )
}

/// `route`, or the step that takes any two faces where an edge of `edges` is a sheet's: that step
/// ends a blend where its faces end.
fn on_sheet(part: &Part, edges: &[EdgeKey], route: Route) -> Result<Route, OpError> {
    edges.iter().try_fold(route, |route, &e| {
        Ok(match crate::solids::edge_owner(part, e)? {
            golf_core::part::Owner::Sheet(_) => Route::General,
            _ => route,
        })
    })
}

#[derive(Clone, Copy, Debug)]
enum Kind<'a> {
    Round(f64),
    /// A chamfer set back its distances along each face.
    Bevel(Distances<'a>),
    /// A fillet whose radius changes linearly along its edge, from the first radius at the edge's
    /// start vertex to the second at its end vertex.
    Linear([f64; 2]),
    /// A chamfer whose distances are from each face, measured along the face's normal.
    Offset(Distances<'a>),
    /// A fillet whose radius follows a law along its edge, which the blend is given with it, or the
    /// chamfer between its contacts where `flat`.
    Law {
        flat: bool,
    },
}

/// A chamfer's two distances: `first` for a face of `reference`, `second` for the edge's other
/// face; with no reference, `first` for the first of the faces it is given.
#[derive(Clone, Copy, Debug)]
struct Distances<'a> {
    first: f64,
    second: f64,
    /// The reference face, and the faces an earlier pass made that carry its chamfers on. No edge
    /// bounds two of them.
    reference: &'a [FaceKey],
}

impl<'a> Distances<'a> {
    fn new(distances: [f64; 2], reference: &'a Option<FaceKey>) -> Result<Self, OpError> {
        if !distances.iter().all(|d| d.is_finite() && *d > 0.) {
            return Err(OpError::Invalid("a chamfer needs a positive distance"));
        }
        let reference = reference.as_slice();
        if distances[0] != distances[1] && reference.is_empty() {
            return Err(OpError::Invalid(
                "a chamfer of two distances needs the face the first is along",
            ));
        }
        Ok(Self {
            first: distances[0],
            second: distances[1],
            reference,
        })
    }

    /// The distances for an edge between `faces`, in their order.
    fn across(self, faces: [FaceKey; 2]) -> Result<Distances<'static>, OpError> {
        let [first, second] = match faces.map(|f| self.reference.contains(&f)) {
            _ if self.first == self.second => [self.first; 2],
            [true, false] => [self.first, self.second],
            [false, true] => [self.second, self.first],
            _ => {
                return Err(OpError::Invalid(
                    "an edge of a chamfer of two distances that does not bound its reference face",
                ));
            }
        };
        Ok(Distances {
            first,
            second,
            reference: &[],
        })
    }
}

impl<'a> Kind<'a> {
    /// The kind for an edge between `faces`, in their order: a chamfer's distance for each.
    fn across(self, faces: [FaceKey; 2]) -> Result<Kind<'a>, OpError> {
        Ok(match self {
            Kind::Bevel(d) => Kind::Bevel(d.across(faces)?),
            Kind::Offset(d) => Kind::Offset(d.across(faces)?),
            Kind::Round(_) | Kind::Linear(_) | Kind::Law { .. } => self,
        })
    }

    /// The faces `changes` took a chamfer of two distances' reference faces to; none for other
    /// kinds. Refuses a reference face that `changes` removed.
    fn reference_after(self, changes: &ChangeMap) -> Result<Vec<FaceKey>, OpError> {
        match self {
            Kind::Offset(d) | Kind::Bevel(d) if d.first != d.second => d
                .reference
                .iter()
                .map(|&f| {
                    changes.face(f)?.ok_or(OpError::Invalid(
                        "an edge of a chamfer of two distances that does not bound its reference \
                         face",
                    ))
                })
                .collect(),
            _ => Ok(Vec::new()),
        }
    }

    /// The kind with `reference` in place of a chamfer's reference faces.
    fn with_reference(self, reference: &[FaceKey]) -> Kind<'_> {
        match self {
            Kind::Round(r) => Kind::Round(r),
            Kind::Bevel(d) => Kind::Bevel(Distances { reference, ..d }),
            Kind::Linear(radii) => Kind::Linear(radii),
            Kind::Offset(d) => Kind::Offset(Distances { reference, ..d }),
            Kind::Law { flat } => Kind::Law { flat },
        }
    }
}

struct Blend {
    /// The face whose loop runs along the edge's direction, then the other.
    faces: [FaceKey; 2],
    /// The edge's unit direction.
    along: Vector3,
    convex: bool,
    /// For a fillet, the centre of the ball at the edge's start vertex.
    axis: Point3,
    /// On each face, the line the blend meets it along, which runs along `along` unless the
    /// blend's radius changes along the edge.
    lines: [Through; 2],
    /// For a fillet whose radius changes along the edge, its surface.
    cone: Option<FilletCone>,
    /// For a fillet whose radius follows a law, its faces and curves.
    law: Option<Box<LawBlend>>,
    /// For a round where a recorded canal face meets a plane, its pipe.
    pipe: Option<Box<PipeBlend>>,
}

impl Blend {
    fn cone(&self) -> Result<&FilletCone, OpError> {
        self.cone
            .as_ref()
            .ok_or(OpError::Invalid("a varying fillet without its cone"))
    }

    fn law(&self) -> Result<&LawBlend, OpError> {
        self.law
            .as_deref()
            .ok_or(OpError::Invalid("a fillet along a law without its faces"))
    }
}

/// A vertex of a blended edge: its three edges and three faces.
struct Corner {
    edges: [EdgeKey; 3],
    faces: [FaceKey; 3],
    point: Point3,
}

/// A face the blends add: its surface, its sense, and its loops.
struct NewFace {
    surface: Arc<Placed<Surface>>,
    same: bool,
    loops: Vec<Vec<Run>>,
}

/// A face's corner at a vertex: a point, or a run of curve where a blend cuts it.
enum Shape {
    Point(Point3),
    Curve(Run),
}

struct Model<'b> {
    part: &'b Part,
    kind: Kind<'b>,
    law: Option<&'b RadiusLaw>,
    flats: HashMap<FaceKey, Flat>,
    blends: BTreeMap<EdgeKey, Blend>,
    corners: BTreeMap<VertexKey, Corner>,
}

/// Which step a fillet's sets of edges joined at their ends go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// The step for planes, circles or chains where the set fits it, and otherwise the step that
    /// takes any two faces.
    Fitting,
    /// The step that takes any two faces, for every set.
    General,
}

fn blend(operation: &mut Operation, edges: &[EdgeKey], kind: Kind) -> Result<ChangeMap, OpError> {
    blend_by(operation, edges, kind, Route::Fitting)
}

/// Blends the whole circles among `edges` first, then the chains of lines and arcs that hold an
/// arc, then the other lines, then for a fillet of one radius or a chamfer by offsets, the sets of
/// edges joined at their ends that fit none of those, and returns where the part's records went. Which sets fit is
/// decided from the geometry before any is blended.
fn blend_by(
    operation: &mut Operation,
    edges: &[EdgeKey],
    kind: Kind,
    route: Route,
) -> Result<ChangeMap, OpError> {
    let part = operation.part()?;
    let kept = cornered(part, edges)?;
    if let Kind::Round(_) | Kind::Offset(_) = kind
        && let Some(changes) = blend_mixed(operation, &kept, kind, route)?
    {
        return Ok(changes);
    }
    let part = operation.part()?;
    let fits = |set: &[EdgeKey]| -> Result<bool, OpError> {
        match kind {
            Kind::Offset(_) => fits_offset_steps(part, set),
            _ => fits_steps(part, set),
        }
    };
    let (general, kept) = match kind {
        Kind::Round(_) | Kind::Offset(_) => sets(part, &kept)?.into_iter().try_fold(
            (Vec::new(), Vec::new()),
            |(mut general, mut fitting), set| {
                match route == Route::General
                    || !fits(&set)?
                    || lines_reach_apart(part, &set, kind)?
                {
                    true => general.extend(set),
                    false => fitting.extend(set),
                }
                Ok::<_, OpError>((general, fitting))
            },
        )?,
        _ => (Vec::new(), kept),
    };
    let edges = kept.as_slice();
    let closed = |e: EdgeKey| -> Result<bool, OpError> {
        let [a, b] = part.edge_record(e)?.ends();
        Ok(a == b && !is_line(part, e))
    };
    let (rings, rest) =
        edges
            .iter()
            .try_fold((Vec::new(), Vec::new()), |(mut rings, mut rest), &e| {
                match closed(e)? {
                    true => rings.push(e),
                    false => rest.push(e),
                }
                Ok::<_, OpError>((rings, rest))
            })?;
    let (chained, lines) = chained(part, &rest)?;
    if matches!(kind, Kind::Linear(_)) && !rings.is_empty() {
        return Err(OpError::Unsupported("a varying fillet on a whole circle"));
    }
    // A chamfer by offsets takes closed edges the circles' path refuses through `rim`.
    let (rings, rims) = match kind {
        Kind::Offset(_) => {
            rings
                .into_iter()
                .try_fold((Vec::new(), Vec::new()), |(mut rings, mut rims), e| {
                    match circles::is_ring(part, e)? {
                        true => rings.push(e),
                        false => rims.push(e),
                    }
                    Ok::<_, OpError>((rings, rims))
                })?
        }
        _ => (rings, Vec::new()),
    };
    let steps: [(&[EdgeKey], Step); 5] = [
        (&rims, rim::blend),
        (&rings, circles::blend),
        (&chained, chains::blend),
        (&lines, blend_lines),
        (&general, general::blend),
    ];
    if steps.iter().all(|(chosen, _)| chosen.is_empty()) {
        return Err(OpError::Invalid("no edges to blend"));
    }
    let mut changes = ChangeMap::identity(part);
    for (chosen, step) in steps {
        if chosen.is_empty() {
            continue;
        }
        let chosen = chosen
            .iter()
            .map(|&edge| {
                changes
                    .edge(edge)?
                    .ok_or(golf_core::part::OperationError::Removed)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let reference = kind.reference_after(&changes)?;
        let later = step(operation, &chosen, kind.with_reference(&reference))?;
        changes.then(&later)?;
    }
    Ok(changes)
}

/// Rounds the sets among `edges` in which a convex and a concave edge meet at a vertex: first the
/// edges of the way that is fewer at each vertex where both meet, or the concave edges where that
/// is not so at every such vertex; then the other edges of those sets with the edges where the
/// first rounds meet a face of one of them and carry it on tangentially, the same way, which carry
/// its round on round the first ones; then the other edges. A chamfer's concave blend meets the
/// faces it joins at an angle: it carries the convex chamfers on along its edges with the faces of
/// the convex edges it does not join. `None`, with nothing done, where no set has such a vertex. A
/// set with an edge whose faces' normals are parallel is left to the other steps.
fn blend_mixed(
    operation: &mut Operation,
    edges: &[EdgeKey],
    kind: Kind,
    route: Route,
) -> Result<Option<ChangeMap>, OpError> {
    let part = operation.part()?;
    let mut mixed = Vec::new();
    let mut rest = Vec::new();
    for set in sets(part, edges)? {
        let ways = set
            .iter()
            .map(|&e| Ok((e, part.edge(e)?.sharp_at_middle(PARALLEL)?)))
            .collect::<Result<Vec<_>, OpError>>()?;
        let Some(ways) = ways
            .into_iter()
            .map(|(e, way)| way.map(|way| (e, way)))
            .collect::<Option<Vec<_>>>()
        else {
            rest.extend(set);
            continue;
        };
        let meets = ways.iter().try_fold(false, |any, &(e, way)| {
            part.edge_record(e)?.ends().iter().try_fold(any, |any, &v| {
                Ok::<_, OpError>(
                    any || ways.iter().any(|&(o, other)| {
                        other != way && part.edge_record(o).is_ok_and(|r| r.ends().contains(&v))
                    }),
                )
            })
        })?;
        if !meets {
            rest.extend(set);
            continue;
        }
        // Whether at every vertex where both ways meet there are fewer convex edges.
        let convex_first = ways.iter().try_fold(true, |all, &(e, _)| {
            part.edge_record(e)?.ends().iter().try_fold(all, |all, &v| {
                let [convex, concave] = [true, false].map(|way| {
                    ways.iter()
                        .filter(|&&(o, other)| {
                            other == way && part.edge_record(o).is_ok_and(|r| r.ends().contains(&v))
                        })
                        .count()
                });
                Ok::<_, OpError>(all && (convex == 0 || concave == 0 || convex < concave))
            })
        })?;
        // Each edge, whether it is convex, and whether it is rounded in the second pass.
        mixed.push(
            ways.into_iter()
                .map(|(e, way)| (e, way, way != convex_first))
                .collect::<Vec<_>>(),
        );
    }
    if mixed.is_empty() {
        return Ok(None);
    }
    // Each edge left for the second pass with the faces it lies between, and its curve.
    let beside = |e: EdgeKey| -> Result<Left, OpError> {
        let rec = part.edge_record(e)?;
        Ok(Left {
            edge: e,
            faces: part.edge(e)?.two_faces()?,
            run: Run {
                curve: rec.owned_curve_local(),
                from: rec.range().0.0,
                to: rec.range().1.0,
                pcurve: None,
                source: None,
            },
            tolerance: rec.tolerance().max(BASE_TOLERANCE),
        })
    };
    let later = mixed
        .iter()
        .flatten()
        .filter(|&&(_, _, second)| second)
        .map(|&(e, way, _)| Ok((beside(e)?, way)))
        .collect::<Result<Vec<_>, OpError>>()?;
    let rest = rest
        .into_iter()
        .map(beside)
        .collect::<Result<Vec<_>, _>>()?;
    let first = mixed
        .iter()
        .flatten()
        .filter_map(|&(e, _, second)| (!second).then_some(e))
        .collect::<Vec<_>>();
    // The faces the first pass's edges join.
    let joined = first.iter().try_fold(BTreeSet::new(), |mut faces, &e| {
        faces.extend(part.edge_faces(e)?.iter().copied());
        Ok::<_, OpError>(faces)
    })?;
    operation.step(|operation| {
        let before = operation
            .part()?
            .faces()
            .map(|(f, _)| f)
            .collect::<Vec<_>>();
        let mut changes = blend_by(operation, &first, kind, route)?;
        let part = operation.part()?;
        let old = before
            .iter()
            .filter_map(|&f| changes.face(f).ok().flatten())
            .collect::<BTreeSet<_>>();
        let later = later
            .iter()
            .map(|(left, way)| Ok((left.after(part, &changes)?, *way)))
            .collect::<Result<Vec<_>, OpError>>()?;
        let joined = joined
            .iter()
            .filter_map(|&f| changes.face(f).ok().flatten())
            .collect::<BTreeSet<_>>();
        // A chamfer of two distances takes its reference faces through the first pass, with each
        // face that carries on a second pass edge's chamfer in place of its reference face.
        let mut reference = kind.reference_after(&changes)?;
        let mut joining = Vec::new();
        for &(e, way) in &later {
            let rec = part.edge_record(e)?;
            let faces = part.edge_faces(e)?;
            for v in rec.ends() {
                let ahead = edge_direction_at(part, e, v)?;
                for &o in part.vertex_edges(v)?.iter() {
                    if o == e || later.iter().any(|&(l, _)| l == o) || joining.contains(&o) {
                        continue;
                    }
                    let around = part.edge_faces(o)?;
                    let rounded = around.iter().any(|f| !old.contains(f));
                    let on_face = around.iter().any(|f| faces.contains(f));
                    // A round's edge carries the edge on where it leaves the vertex the way the
                    // edge comes into it; a chamfer's, where it is not on a face the first pass's
                    // edges join.
                    let onward = edge_direction_at(part, o, v)?;
                    let carries = match kind {
                        Kind::Offset(_) => !around.iter().any(|f| joined.contains(f)),
                        _ => ahead.cross(onward).length() <= PARALLEL && ahead.dot(onward) < 0.,
                    };
                    if rounded
                        && on_face
                        && carries
                        && part.edge(o)?.sharp_at_middle(PARALLEL)? == Some(way)
                    {
                        joining.push(o);
                        let carried = faces.iter().find(|f| !around.contains(f));
                        let carrying = around.iter().find(|f| !faces.contains(f));
                        if let (Some(carried), Some(&carrying)) = (carried, carrying)
                            && reference.contains(carried)
                            && !reference.contains(&carrying)
                        {
                            reference.push(carrying);
                        }
                    }
                }
            }
        }
        let rest = rest
            .iter()
            .map(|left| left.after(part, &changes))
            .collect::<Result<Vec<_>, _>>()?;
        let later = later.into_iter().map(|(e, _)| e).collect::<Vec<_>>();
        let second = [later, joining, rest].concat();
        let after = blend_by(operation, &second, kind.with_reference(&reference), route)?;
        changes.then(&after)?;
        Ok(Some(changes))
    })
}

/// An edge left for the second pass of a fillet: its key, faces, curve over its range and
/// tolerance before the first pass.
struct Left {
    edge: EdgeKey,
    faces: [FaceKey; 2],
    run: Run,
    tolerance: f64,
}

impl Left {
    /// The edge of `part` the edge became through `changes`: the same edge, or the edge between
    /// the faces those became whose middle is on the edge's curve within its range and
    /// tolerance. Refuses faces that meet along several such edges.
    fn after(&self, part: &Part, changes: &ChangeMap) -> Result<EdgeKey, OpError> {
        let lost = OpError::Invalid("an edge the first pass of a fillet left no part of");
        if let Some(kept) = changes.edge(self.edge)? {
            return Ok(kept);
        }
        let [Some(a), Some(b)] = [changes.face(self.faces[0])?, changes.face(self.faces[1])?]
        else {
            return Err(lost);
        };
        let (low, high) = (
            self.run.from.min(self.run.to),
            self.run.from.max(self.run.to),
        );
        let on_curve = |o: EdgeKey| -> Result<bool, OpError> {
            let rec = part.edge_record(o)?;
            let (from, to) = rec.range();
            let middle = rec
                .curve_local()
                .point(golf_core::geometry::Umm((from.0 + to.0) / 2.));
            let Ok(u) = self.run.curve.project(&middle, None) else {
                return Ok(false);
            };
            let reach = self.tolerance.max(rec.tolerance());
            Ok((low..=high).contains(&u.0) && (self.run.curve.point(u) - middle).length() <= reach)
        };
        let between = part
            .face_record(a)?
            .loops()
            .iter()
            .flatten()
            .map(|c| c.edge_key())
            .filter(|&o| part.edge_faces(o).is_ok_and(|f| f.contains(&b)))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .try_fold(Vec::new(), |mut found, o| {
                if on_curve(o)? {
                    found.push(o);
                }
                Ok::<_, OpError>(found)
            })?;
        match between.as_slice() {
            [one] => Ok(*one),
            [] => Err(lost),
            _ => Err(OpError::Unsupported(
                "a convex blend meeting a concave one between faces that meet along several edges",
            )),
        }
    }
}

/// The unit tangent of edge `e` at its end `v`, pointing along the edge away from `v`.
fn edge_direction_at(part: &Part, e: EdgeKey, v: VertexKey) -> Result<Vector3, OpError> {
    let rec = part.edge_record(e)?;
    let (from, to) = rec.range();
    let [first, _] = rec.ends();
    let (at, way) = match first == v {
        true => (from, 1.),
        false => (to, -1.),
    };
    let tangent = rec.curve_local().tangent(at) * way;
    tangent
        .try_normalize()
        .ok_or(OpError::Invalid("an edge with no direction at its end"))
}

/// `edges` in sets joined at their ends, each in the order given.
fn sets(part: &Part, edges: &[EdgeKey]) -> Result<Vec<Vec<EdgeKey>>, OpError> {
    let ends = edges
        .iter()
        .enumerate()
        .map(|(i, &e)| part.edge_record(e).map(|r| (i, r.ends())))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(EdgeGraph::new(ends)
        .connected()
        .iter()
        .map(|members| {
            let mut members = members.clone();
            members.sort_unstable();
            members.into_iter().map(|i| edges[i]).collect()
        })
        .collect())
}

/// Whether the set of edges joined at their ends fits the steps for planes, circles and chains,
/// by the kinds of its edges and of the faces and edges at its vertices: a whole circle the
/// circles' step takes; a set with an edge where a law fillet meets a plane; a set holding an arc
/// whose every edge is a line between planes or an arc between a plane and a cylinder or cone
/// about its axis, no two meeting at a vertex of theirs alone, each two at a vertex meeting
/// tangentially, whose open ends are on planes square to it that hold its blend; or lines ending
/// at vertices of three edges, whose faces, and the faces and edges at whose vertices, are planes
/// and lines.
fn fits_steps(part: &Part, set: &[EdgeKey]) -> Result<bool, OpError> {
    if let &[e] = set {
        let [a, b] = part.edge_record(e)?.ends();
        if a == b && !is_line(part, e) {
            return circles::is_ring(part, e);
        }
    }
    if set.iter().any(|&e| pipe::is_canal_end(part, e)) {
        return Ok(true);
    }
    if set.iter().any(|&e| !is_line(part, e)) {
        // The chains' step joins two edges only at a vertex where a third edge meets them.
        let joined_alone = set.iter().try_fold(false, |any, &e| {
            part.edge_record(e)?.ends().iter().try_fold(any, |any, &v| {
                let around = part.vertex_edges(v)?;
                Ok::<_, OpError>(
                    any || (around.len() == 2 && around.iter().all(|o| set.contains(o))),
                )
            })
        })?;
        return Ok(!joined_alone
            && set.iter().try_fold(true, |all, &e| {
                Ok::<_, OpError>(all && chains::fits(part, e)?)
            })?
            && chains::ends_fit(part, set)?);
    }
    let planes = |e: EdgeKey| -> Result<bool, OpError> {
        Ok(is_line(part, e) && part.edge_faces(e)?.iter().all(|&f| flat(part, f).is_some()))
    };
    set.iter().try_fold(true, |all, &e| {
        if !(all && planes(e)?) {
            return Ok(false);
        }
        part.edge_record(e)?
            .ends()
            .iter()
            .try_fold(true, |all, &v| {
                let around = part.vertex_edges(v)?;
                around.iter().try_fold(all && around.len() == 3, |all, &o| {
                    Ok::<_, OpError>(all && planes(o)?)
                })
            })
    })
}

/// Whether the set of lines that [`fits_steps`] gives to the step for planes has two blends by
/// `kind` that meet at a vertex and reach its third edge at different points, which that step does
/// not blend.
fn lines_reach_apart(part: &Part, set: &[EdgeKey], kind: Kind) -> Result<bool, OpError> {
    if !set.iter().all(|&e| is_line(part, e)) {
        return Ok(false);
    }
    let model = Model::planned(part, set, kind, None)?;
    model.corners.iter().try_fold(false, |any, (&v, c)| {
        Ok(any || (model.pipe_at(v).is_none() && model.reach_apart(v, c)?))
    })
}

/// Why a fillet is refused at a seam along which its face meets itself at a crease.
const SHARP_SEAM: &str = "a blend of a seam along which its face meets itself at a crease";

/// Whether the set of edges joined at their ends fits the steps a chamfer by offsets takes for
/// planes, circles and chains: a closed edge the circles' step or the rims' step takes, or a set
/// [`fits_steps`] accepts.
fn fits_offset_steps(part: &Part, set: &[EdgeKey]) -> Result<bool, OpError> {
    if let &[e] = set {
        let [a, b] = part.edge_record(e)?.ends();
        if a == b && !is_line(part, e) {
            return Ok(circles::is_ring(part, e)? || rim::fits(part, e)?);
        }
    }
    fits_steps(part, set)
}

/// The edges whose faces meet at a corner, not tangentially. A seam, where one face meets
/// itself smoothly, is not a corner; a seam where it meets itself at a crease is refused.
fn cornered(part: &Part, edges: &[EdgeKey]) -> Result<Vec<EdgeKey>, OpError> {
    edges.iter().try_fold(Vec::new(), |mut corners, &edge| {
        match is_seam(part, edge)? {
            true if sharp_seam(part, edge)? => return Err(OpError::Unsupported(SHARP_SEAM)),
            true => {}
            false if !part.edge(edge)?.smooth_at_middle(PARALLEL)? => corners.push(edge),
            false => {}
        }
        Ok(corners)
    })
}

/// Whether the face of the seam `edge` meets itself at a crease there: its outward normals at
/// the edge's middle, one from each side, fail [`golf_core::geometry::NormalsAt::smooth`]'s test.
/// Each side is where a coedge's pcurve is there, or without both pcurves, a side of the surface's
/// clamped rectangle through that point. A surface with no clamped rectangle, whose parameters
/// run on past its seams, meets itself smoothly. Refuses a seam whose sides cannot be found.
fn sharp_seam(part: &Part, edge: EdgeKey) -> Result<bool, OpError> {
    let unsided = || OpError::Unsupported(SHARP_SEAM);
    let rec = part.edge_record(edge)?;
    let Some([face]) = part.edge_faces(edge)?.iter().copied().collect_array() else {
        return Ok(false);
    };
    let face_rec = part.face_record(face)?;
    let surface = face_rec.surface_local();
    let (from, to) = rec.range();
    let half = golf_core::geometry::Umm((from.0 + to.0) / 2.);
    let p = rec.curve_local().point(half);
    let pcurves = face_rec
        .loops()
        .iter()
        .flatten()
        .filter(|c| c.edge_key() == edge)
        .filter_map(|c| c.pcurve.clone())
        .collect::<Vec<_>>();
    let sides = match pcurves.as_slice() {
        [a, b] => [a.point(half), b.point(half)],
        _ => {
            let uv = surface.project(&p, None)?;
            let Some([low, high]) = surface.geometry.clamped_rectangle() else {
                // A surface with no clamped rectangle has parameters that run on past its seams.
                return Ok(false);
            };
            let reach = rec.tolerance().max(BASE_TOLERANCE);
            let found = (0..2)
                .map(|k| {
                    [low, high].map(|side| match k {
                        0 => golf_core::geometry::UVmm::new(side.u(), uv.v()),
                        _ => golf_core::geometry::UVmm::new(uv.u(), side.v()),
                    })
                })
                .find(|ends| {
                    ends.iter()
                        .all(|&at| (surface.point(at) - p).length() <= reach)
                });
            found.ok_or_else(unsided)?
        }
    };
    let same = face_rec.same_sense();
    let [a, b] = sides.map(|uv| surface.outward_normal(uv, same));
    let (Some(a), Some(b)) = (a, b) else {
        return Err(unsided());
    };
    Ok(!(a.dot(b) > 0. && a.cross(b).length() <= PARALLEL))
}

/// Whether `edge` bounds one face on both sides, as the seam of a closed surface does.
fn is_seam(part: &Part, edge: EdgeKey) -> Result<bool, OpError> {
    let Some([face]) = part.edge_faces(edge)?.iter().copied().collect_array() else {
        return Ok(false);
    };
    let uses = part
        .face_record(face)?
        .loops()
        .iter()
        .flatten()
        .filter(|c| c.edge_key() == edge)
        .count();
    Ok(uses == 2)
}

/// How far apart two points the blends find may be and still be one point.
const SAME_POINT: f64 = 10. * BASE_TOLERANCE;

type Step = fn(&mut Operation, &[EdgeKey], Kind<'_>) -> Result<ChangeMap, OpError>;

/// The edges in sets joined at their ends that hold an edge other than a line, and the rest.
fn chained(part: &Part, edges: &[EdgeKey]) -> Result<(Vec<EdgeKey>, Vec<EdgeKey>), OpError> {
    let ends = edges
        .iter()
        .enumerate()
        .map(|(i, &e)| part.edge_record(e).map(|r| (i, r.ends())))
        .collect::<Result<Vec<_>, _>>()?;
    let mut set = vec![0; edges.len()];
    for (n, members) in EdgeGraph::new(ends).connected().iter().enumerate() {
        for &i in members {
            set[i] = n;
        }
    }
    // An edge where a law fillet meets a plane is rounded with the lines, by a pipe.
    let curved = (0..edges.len())
        .filter(|&i| !is_line(part, edges[i]) && !pipe::is_canal_end(part, edges[i]))
        .map(|i| set[i])
        .collect::<BTreeSet<_>>();
    let (chained, lines): (Vec<_>, Vec<_>) = edges
        .iter()
        .enumerate()
        .partition(|(i, _)| curved.contains(&set[*i]));
    Ok((
        chained.into_iter().map(|(_, &e)| e).collect(),
        lines.into_iter().map(|(_, &e)| e).collect(),
    ))
}

fn blend_lines(
    operation: &mut Operation,
    edges: &[EdgeKey],
    kind: Kind,
) -> Result<ChangeMap, OpError> {
    blend_lines_with(operation, edges, kind, None)
}

/// [`blend_lines`], with the law a [`Kind::Law`] follows.
fn blend_lines_with(
    operation: &mut Operation,
    edges: &[EdgeKey],
    kind: Kind,
    law: Option<&RadiusLaw>,
) -> Result<ChangeMap, OpError> {
    operation.step(|operation| {
        let (touched, result) = crate::stage(operation, |edit, part| {
            let model = Model::new(part, edges, kind, law)?;
            let touched = part
                .faces()
                .map(|(f, _)| model.touches(f).map(|t| t.then_some(f)))
                .filter_map(Result::transpose)
                .collect::<Result<Vec<_>, _>>()?;
            let mut a = Assembler::new(edit, BASE_TOLERANCE);
            a.adopt_part(part, |_| true)?;
            for &f in &touched {
                let face = part.face_record(f)?;
                let loops = model.face_loops(f)?;
                let loops = coedges(&mut a, &loops)?;
                let loops = a.keep_pcurves(loops, face.loops())?;
                let loops = a.exact_pcurves(face.surface_local(), loops)?;
                let reference = a.edit.face(f)?;
                a.edit.set_face_loops(reference, loops)?;
                a.edit.add_continuation(
                    BatchEntity::Face(reference),
                    part.source(Entity::Face(f))?,
                )?;
            }
            for (&e, b) in &model.blends {
                for face in model.blend_faces(e, b)? {
                    let loops = coedges(&mut a, &face.loops)?;
                    let loops = a.exact_pcurves(&face.surface, loops)?;
                    let made =
                        a.edit
                            .add_placed_face(&face.surface, face.same, loops, BASE_TOLERANCE)?;
                    a.edit
                        .add_source(BatchEntity::Face(made), part.source(Entity::Edge(e))?)?;
                }
            }
            for (&v, c) in &model.corners {
                let selected = c
                    .edges
                    .iter()
                    .filter(|e| model.blends.contains_key(e))
                    .count();
                if selected < 3 {
                    continue;
                }
                let face = model.patch(v, c)?;
                let loops = coedges(&mut a, &face.loops)?;
                let loops = a.exact_pcurves(&face.surface, loops)?;
                let made =
                    a.edit
                        .add_placed_face(&face.surface, face.same, loops, BASE_TOLERANCE)?;
                a.edit
                    .add_source(BatchEntity::Face(made), part.source(Entity::Vertex(v))?)?;
            }
            Ok(touched)
        })?;
        let touched = touched
            .into_iter()
            .map(|f| {
                result
                    .changes()
                    .face(f)?
                    .ok_or(golf_core::part::OperationError::Removed)
            })
            .collect::<Result<Vec<_>, _>>()?;
        refuse_crossing_loops(operation.part()?, touched)?;
        let mut changes = result.changes().clone();
        changes.then(operation.remove_unused()?.changes())?;
        changes.then(&crate::assemble::shells(operation)?)?;
        Ok(changes)
    })
}

/// Coedge `c` of `edge` along its own curve from `start` to `end`, each projected onto it.
fn trimmed(
    edge: &golf_core::part::Edge,
    c: &Coedge<golf_core::geometry::EdgeHandle>,
    start: Point3,
    end: Point3,
) -> Result<Run, OpError> {
    let run = Run::along(edge, c);
    let along = |p: Point3, hint: f64| -> Result<f64, OpError> {
        let u = run
            .curve
            .project(&p, Some(golf_core::geometry::Umm(hint)))?;
        match (run.curve.point(u) - p).length() <= SAME_POINT {
            true => Ok(u.0),
            false => Err(OpError::Unsupported(
                "a blend whose corner is off the edge beside it",
            )),
        }
    };
    Ok(Run {
        from: along(start, run.from)?,
        to: along(end, run.to)?,
        pcurve: None,
        ..run
    })
}

/// Refuses a blend that ran into another feature of a face it touched, so that the face's loops
/// cross, or one of them is left outside the face.
pub(crate) fn refuse_crossing_loops(
    part: &Part,
    faces: impl IntoIterator<Item = FaceKey>,
) -> Result<(), OpError> {
    let reaching = OpError::Unsupported("a blend reaching another feature of the face");
    for f in faces {
        let domain = match part.face(f)?.domain() {
            Err(golf_core::geometry::DomainError::LooseInner(_)) => return Err(reaching),
            domain => domain?,
        };
        if let FaceDomain::Parametric(d) = domain.as_ref()
            && d.domain.loops_cross()
        {
            return Err(reaching);
        }
    }
    Ok(())
}

fn coedges(
    a: &mut Assembler<'_, '_>,
    loops: &[Vec<Run>],
) -> Result<Vec<Vec<Coedge<BatchRef<golf_core::part::Edge>>>>, OpError> {
    loops
        .iter()
        .map(|l| l.iter().map(|r| a.coedge(r)).collect())
        .collect()
}

impl<'b> Model<'b> {
    fn new(
        part: &'b Part,
        edges: &[EdgeKey],
        kind: Kind<'b>,
        law: Option<&'b RadiusLaw>,
    ) -> Result<Self, OpError> {
        let model = Model::planned(part, edges, kind, law)?;
        model.check_corners()?;
        Ok(model)
    }

    /// The model of `edges`, its corners not checked.
    fn planned(
        part: &'b Part,
        edges: &[EdgeKey],
        kind: Kind<'b>,
        law: Option<&'b RadiusLaw>,
    ) -> Result<Self, OpError> {
        let mut model = Model {
            part,
            kind,
            law,
            flats: HashMap::new(),
            blends: BTreeMap::new(),
            corners: BTreeMap::new(),
        };
        for (f, _) in part.faces() {
            if let Some(p) = flat(part, f) {
                model.flats.insert(f, p);
            }
        }
        for &e in edges {
            let blend = model.blend_of(e)?;
            model.blends.insert(e, blend);
        }
        for &e in edges {
            for v in part.edge_record(e)?.ends() {
                if !model.corners.contains_key(&v) {
                    let corner = model.corner_of(v)?;
                    model.corners.insert(v, corner);
                }
            }
        }
        Ok(model)
    }

    fn point(&self, v: VertexKey) -> Result<Point3, OpError> {
        Ok(self.part.vertex(v)?.point_local())
    }

    fn flat(&self, f: FaceKey) -> Result<Flat, OpError> {
        self.flats.get(&f).copied().ok_or(OpError::Unsupported(
            "blending next to a face that is not a plane",
        ))
    }

    fn blend_of(&self, e: EdgeKey) -> Result<Blend, OpError> {
        let rec = self.part.edge_record(e)?;
        if pipe::is_canal_end(self.part, e) {
            return self.pipe_of(e);
        }
        if !is_line(self.part, e) {
            return Err(OpError::Unsupported("blending an edge that is not a line"));
        }
        let [v0, v1] = rec.ends();
        let (p, q) = (self.point(v0)?, self.point(v1)?);
        let along = (q - p).normalize();
        let [f, g] = self.part.edge(e)?.two_faces()?;
        // The face running along the edge's direction comes first.
        let forward = self
            .part
            .face_record(f)?
            .loops()
            .iter()
            .flatten()
            .find(|c| c.edge_key() == e)
            .is_some_and(|c| !c.reversed);
        let faces = if forward { [f, g] } else { [g, f] };
        let [a, b] = [self.flat(faces[0])?, self.flat(faces[1])?];
        let convex = golf_core::geometry::convex(&along, &a.normal, &b.normal);
        let centre = |at: &Point3, r: f64| {
            golf_surfacing::fillet_axis(at, &along, &a.normal, &b.normal, r, convex, BASE_TOLERANCE)
        };
        // The point of the face with outward normal `n` nearest `c`.
        let foot = |c: Point3, n: Vector3| c - n * (c - p).dot(n);
        let parallel = |point: Point3| Through {
            point,
            direction: along,
        };
        let (axis, lines, cone) = match self.kind {
            Kind::Round(r) => {
                let axis = centre(&p, r)?;
                let lines = [a.normal, b.normal].map(|n| parallel(foot(axis, n)));
                (axis, lines, None)
            }
            Kind::Linear(radii) => {
                let centres = [centre(&p, radii[0])?, centre(&q, radii[1])?];
                // The feet of the centres on each face: the line where the cone touches it.
                let line = |n: Vector3| -> Result<Through, OpError> {
                    let [from, to] = centres.map(|c| foot(c, n));
                    let direction = (to - from)
                        .try_normalize_over(golf_spaces::rounding::of(
                            golf_spaces::rounding::size_of([from, to]),
                        ))
                        .ok_or(OpError::Invalid(
                            "a varying fillet along an edge of no length",
                        ))?;
                    Ok(Through {
                        point: from,
                        direction,
                    })
                };
                let lines = [line(a.normal)?, line(b.normal)?];
                (centres[0], lines, Some(FilletCone::new(centres, radii)?))
            }
            Kind::Law { flat } => {
                let law = self
                    .law
                    .ok_or(OpError::Invalid("a fillet along a law without its law"))?;
                let canal = golf_surfacing::Canal::new(
                    p,
                    along,
                    [a.normal, b.normal],
                    convex,
                    BASE_TOLERANCE,
                )?;
                let mut pieces = law.pieces((q - p).length())?;
                if flat {
                    // The law is the setback along each face: the ball's radius times this.
                    let setback = (canal.contact(0, 0., 1.) - canal.contact(0, 0., 0.)).length();
                    for (_, _, r) in &mut pieces {
                        r.coefficients.iter_mut().for_each(|c| *c /= setback);
                    }
                }
                let ends = [self.end_face(v0, faces)?, self.end_face(v1, faces)?];
                let blend = LawBlend::new(canal, pieces, ends, [p, q], flat)?;
                let lines = blend.lines[0];
                return Ok(Blend {
                    faces,
                    along,
                    convex,
                    axis: centre(&p, 1.)?,
                    lines,
                    cone: None,
                    law: Some(Box::new(blend)),
                    pipe: None,
                });
            }
            Kind::Bevel(distances) => {
                let bevel = distances.across(faces)?;
                // Into each face, away from the edge, as its loop runs.
                let into_a = a.normal.cross(along);
                let into_b = b.normal.cross(-along);
                let lines = [
                    parallel(p + into_a * bevel.first),
                    parallel(p + into_b * bevel.second),
                ];
                (p, lines, None)
            }
            Kind::Offset(_) => {
                let into_a = a.normal.cross(along);
                let into_b = b.normal.cross(-along);
                // The plane across the edge at `p`, with axes `into_a` and `a.normal`.
                let flat = |v: Vector3| golf_spaces::Vector2::new(v.dot(into_a), v.dot(a.normal));
                let across = section::Across {
                    point: golf_spaces::Vector2::ZERO,
                    into: [flat(into_a), flat(into_b)],
                    normals: [flat(a.normal), flat(b.normal)],
                };
                let meets = across.blend(self.kind.across(faces)?)?.meets;
                let lines = meets.map(|m| parallel(p + into_a * m.x + a.normal * m.y));
                (p, lines, None)
            }
        };
        Ok(Blend {
            faces,
            along,
            convex,
            axis,
            lines,
            cone,
            law: None,
            pipe: None,
        })
    }

    /// The pipe that rounds edge `e` between a recorded canal face and a plane.
    fn pipe_of(&self, e: EdgeKey) -> Result<Blend, OpError> {
        let Kind::Round(r) = self.kind else {
            return Err(OpError::Unsupported(
                "a chamfer or varying fillet of the edge where a law fillet meets a face",
            ));
        };
        let pipe = PipeBlend::new(self.part, e, r)?;
        let [v0, v1] = self.part.edge_record(e)?.ends();
        let along = (self.point(v1)? - self.point(v0)?).normalize_or_zero();
        let line = Through {
            point: self.point(v0)?,
            direction: along,
        };
        Ok(Blend {
            faces: pipe.faces,
            along,
            convex: true,
            axis: line.point,
            lines: [line; 2],
            cone: None,
            law: None,
            pipe: Some(Box::new(pipe)),
        })
    }

    /// The pipe of a blend at vertex `v`.
    fn pipe_at(&self, v: VertexKey) -> Option<&PipeBlend> {
        let corner = self.corners.get(&v)?;
        corner
            .edges
            .iter()
            .find_map(|e| self.blends.get(e).and_then(|b| b.pipe.as_deref()))
    }

    /// The plane of the third face at vertex `v` of an edge between `faces`.
    fn end_face(&self, v: VertexKey, faces: [FaceKey; 2]) -> Result<Flat, OpError> {
        let incident = self
            .part
            .vertex_query(v)
            .and_then(|vertex| vertex.incident_faces())?;
        let others = incident
            .into_iter()
            .filter(|f| !faces.contains(f))
            .collect::<Vec<_>>();
        match others.as_slice() {
            [f] => self.flat(*f),
            _ => Err(OpError::Unsupported(
                "blending at a vertex not of three faces",
            )),
        }
    }

    fn corner_of(&self, v: VertexKey) -> Result<Corner, OpError> {
        let Some(edges) = self
            .part
            .vertex_edges(v)?
            .iter()
            .copied()
            .collect_array::<3>()
        else {
            return Err(OpError::Unsupported(
                "blending at a vertex not of three edges",
            ));
        };
        let faces = self
            .part
            .vertex_query(v)
            .and_then(|vertex| vertex.incident_faces())?;
        let Ok(faces) = <[FaceKey; 3]>::try_from(faces) else {
            return Err(OpError::Unsupported(
                "blending at a vertex not of three faces",
            ));
        };
        let pipes = edges
            .iter()
            .filter(|e| self.blends.get(e).is_some_and(|b| b.pipe.is_some()))
            .count();
        if pipes > 0 {
            // A pipe's end: its plane and the plane the canal touches meet along a line that is
            // blended, and the canal meets that plane along an edge that is not.
            let chosen = edges.iter().filter(|e| self.blends.contains_key(e)).count();
            let lines = edges.iter().filter(|&&e| is_line(self.part, e)).count();
            let planes = faces
                .iter()
                .filter(|&&f| self.flats.contains_key(&f))
                .count();
            if pipes != 1 || chosen != 2 || lines < 1 || planes != 2 {
                return Err(OpError::Unsupported(
                    "rounding a law fillet's end at a vertex other than where it meets two planes \
                     whose edge is rounded with it",
                ));
            }
            return Ok(Corner {
                edges,
                faces,
                point: self.point(v)?,
            });
        }
        for f in faces {
            self.flat(f)?;
        }
        if edges.iter().any(|&e| !is_line(self.part, e)) {
            return Err(OpError::Unsupported(
                "blending next to an edge that is not a line",
            ));
        }
        Ok(Corner {
            edges,
            faces,
            point: self.point(v)?,
        })
    }

    /// Blends meeting at a vertex must curve the same way; two must reach the third edge at one
    /// point.
    fn check_corners(&self) -> Result<(), OpError> {
        for (&v, c) in &self.corners {
            let chosen = c
                .edges
                .iter()
                .filter_map(|e| self.blends.get(e).map(|b| (*e, b)))
                .collect::<Vec<_>>();
            if let Some(pipe) = self.pipe_at(v) {
                // The line blend's lines run through the pipe's section where they meet.
                let (e, line) = chosen
                    .iter()
                    .find(|(_, b)| b.pipe.is_none())
                    .ok_or(OpError::Invalid("a pipe's end with no line blend"))?;
                if !line.convex {
                    return Err(OpError::Unsupported(
                        "blends meeting at a vertex that curve both ways",
                    ));
                }
                for (k, &f) in line.faces.iter().enumerate() {
                    let on_canal = f != pipe.faces[1];
                    let corner = pipe
                        .corner(v, on_canal)
                        .ok_or(OpError::Invalid("a pipe's end at a vertex not its own"))?;
                    let (point, direction) = self.line(line.faces[k], *e, v)?;
                    let off = corner - point;
                    if (off - direction * off.dot(direction)).length() > SAME_POINT {
                        return Err(OpError::Unsupported(
                            "a round of a law fillet's end that does not meet the round beside it",
                        ));
                    }
                }
                continue;
            }
            if chosen.len() >= 2 && chosen.iter().any(|(_, b)| b.convex != chosen[0].1.convex) {
                return Err(OpError::Unsupported(
                    "blends meeting at a vertex that curve both ways",
                ));
            }
            if self.reach_apart(v, c)? {
                return Err(OpError::Unsupported(
                    "two blends reaching an unblended edge at different points",
                ));
            }
        }
        Ok(())
    }

    /// Whether two blends meet at corner `c`, at vertex `v`, and reach its third edge, which is
    /// not blended, at different points.
    fn reach_apart(&self, v: VertexKey, c: &Corner) -> Result<bool, OpError> {
        let chosen = c
            .edges
            .iter()
            .filter_map(|e| self.blends.get(e))
            .collect::<Vec<_>>();
        let &[first, second] = chosen.as_slice() else {
            return Ok(false);
        };
        // The faces of the two blends that they do not share.
        let shared = first.faces.iter().find(|f| second.faces.contains(f));
        let ends = c
            .faces
            .iter()
            .filter(|f| Some(*f) != shared)
            .map(|&f| self.corner_point(f, v))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((ends[0] - ends[1]).length() > SAME_POINT)
    }

    /// The line face `f` has along edge `e` near its vertex `v`: where the blend meets it, or the
    /// edge's own.
    fn line(&self, f: FaceKey, e: EdgeKey, v: VertexKey) -> Result<(Point3, Vector3), OpError> {
        match self.blends.get(&e) {
            Some(b) => {
                let i = usize::from(b.faces[1] == f);
                let line = match &b.law {
                    Some(law) => {
                        let [v0, _] = self.part.edge_record(e)?.ends();
                        law.lines[usize::from(v != v0)][i]
                    }
                    None => b.lines[i],
                };
                Ok((line.point, line.direction))
            }
            None => {
                let [a, b] = self.part.edge_record(e)?.ends().map(|v| self.point(v));
                let (a, b) = (a?, b?);
                Ok((a, (b - a).normalize()))
            }
        }
    }

    fn other_face(&self, e: EdgeKey, f: FaceKey) -> Result<FaceKey, OpError> {
        self.part
            .edge_faces(e)?
            .iter()
            .copied()
            .find(|&g| g != f)
            .ok_or(OpError::Invalid("an edge with one face"))
    }

    /// The edges face `f`'s loop arrives at and leaves `v` along.
    fn at(&self, f: FaceKey, v: VertexKey) -> Result<(EdgeKey, EdgeKey), OpError> {
        for l in self.part.face_record(f)?.loops() {
            let n = l.len();
            for i in 0..n {
                if self.ends(&l[i])?[1] == v {
                    return Ok((l[i].edge_key(), l[(i + 1) % n].edge_key()));
                }
            }
        }
        Err(OpError::Invalid("a vertex not on its face"))
    }

    fn ends(
        &self,
        c: &Coedge<impl golf_core::geometry::EdgeIdentity>,
    ) -> Result<[VertexKey; 2], OpError> {
        let [a, b] = self.part.edge_record(c.edge_key())?.ends();
        Ok(if c.reversed { [b, a] } else { [a, b] })
    }

    fn corner_point(&self, f: FaceKey, v: VertexKey) -> Result<Point3, OpError> {
        let (e_in, e_out) = self.at(f, v)?;
        match self.shape(f, v, e_in, e_out)? {
            Shape::Point(p) => Ok(p),
            Shape::Curve(_) => Err(OpError::Invalid("a blend's face with a curved corner")),
        }
    }

    fn shape(
        &self,
        f: FaceKey,
        v: VertexKey,
        e_in: EdgeKey,
        e_out: EdgeKey,
    ) -> Result<Shape, OpError> {
        let Some(corner) = self.corners.get(&v) else {
            return Ok(Shape::Point(self.point(v)?));
        };
        if let Some(pipe) = self.pipe_at(v) {
            return pipe
                .corner(v, f != pipe.faces[1])
                .map(Shape::Point)
                .ok_or(OpError::Invalid("a pipe's end at a vertex not its own"));
        }
        let third = corner
            .edges
            .iter()
            .copied()
            .find(|&e| e != e_in && e != e_out)
            .ok_or(OpError::Invalid("a vertex's edges"))?;
        let chosen = |e: EdgeKey| self.blends.contains_key(&e);
        if !chosen(e_in) && !chosen(e_out) && chosen(third) {
            let b = &self.blends[&third];
            let plane = self.flat(f)?;
            let from = pierce(self.line(self.other_face(e_in, f)?, third, v)?, &plane)?;
            let to = pierce(self.line(self.other_face(e_out, f)?, third, v)?, &plane)?;
            return Ok(Shape::Curve(self.cut(b, &plane, from, to, corner.point)?));
        }
        Ok(Shape::Point(meet(
            self.line(f, e_in, v)?,
            self.line(f, e_out, v)?,
        )?))
    }

    /// The run along blend `b` where it meets `plane`, from `from` to `to`, passing near `near`.
    fn cut(
        &self,
        b: &Blend,
        plane: &Flat,
        from: Point3,
        to: Point3,
        near: Point3,
    ) -> Result<Run, OpError> {
        match self.kind {
            Kind::Round(r) => {
                let axis = Through {
                    point: b.axis,
                    direction: b.along,
                };
                // A circle in place of the ellipse is within a tenth of the tolerance, which the
                // edge's tolerance covers.
                let (curve, isometry, _) = golf_surfacing::cylinder_plane_arc(
                    &axis,
                    r,
                    &plane.through(),
                    [&from, &to],
                    &near,
                    BASE_TOLERANCE,
                )?;
                run(curve, isometry)
            }
            Kind::Linear(_) => b.cone()?.plane_arc(plane, from, to, near),
            Kind::Law { .. } => {
                // The law's end on this plane, run from where `from` is.
                let law = b.law()?;
                let gap = |r: &Run| {
                    ((r.start() - from).length() + (r.end() - to).length())
                        .min((r.end() - from).length() + (r.start() - to).length())
                };
                let end = match gap(law.end(0)) <= gap(law.end(1)) {
                    true => law.end(0),
                    false => law.end(1),
                };
                Ok(
                    match (end.start() - from).length() <= (end.end() - from).length() {
                        true => end.clone(),
                        false => end.reversed(),
                    },
                )
            }
            Kind::Bevel(_) | Kind::Offset(_) => segment(from, to),
        }
    }

    /// The face's loops, its lines moved to the blends and its corners cut where blends cut them.
    /// Whether a blend touches the face: one of its edges is blended, or ends at a corner of one.
    fn touches(&self, f: FaceKey) -> Result<bool, OpError> {
        for c in self.part.face_record(f)?.loops().iter().flatten() {
            let ends = self.ends(c)?;
            if self.blends.contains_key(&c.edge_key())
                || ends.iter().any(|v| self.corners.contains_key(v))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn face_loops(&self, f: FaceKey) -> Result<Vec<Vec<Run>>, OpError> {
        let rec = self.part.face_record(f)?;
        let mut loops = Vec::new();
        for l in rec.loops() {
            let n = l.len();
            let touched =
                |c: &golf_core::geometry::Coedge<golf_core::geometry::EdgeHandle>| -> Result<bool, OpError> {
                    let ends = self.ends(c)?;
                    Ok(self.blends.contains_key(&c.edge_key())
                        || ends.iter().any(|v| self.corners.contains_key(v)))
                };
            // The coedge as it is, on its own edge's curve.
            let kept =
                |c: &golf_core::geometry::Coedge<golf_core::geometry::EdgeHandle>| -> Result<Run, OpError> {
                    Ok(Run::along(self.part.edge_record(c.edge_key())?, c))
                };
            let touches = l.iter().map(touched).collect::<Result<Vec<_>, _>>()?;
            if !touches.iter().any(|&t| t) {
                loops.push(l.iter().map(kept).collect::<Result<_, _>>()?);
                continue;
            }
            let mut runs = Vec::new();
            let shapes = (0..n)
                .map(|i| {
                    let v = self.ends(&l[i])?[1];
                    self.shape(f, v, l[i].edge_key(), l[(i + 1) % n].edge_key())
                })
                .collect::<Result<Vec<_>, OpError>>()?;
            for i in 0..n {
                // A coedge no blend reaches keeps its curve, whatever it is.
                if !touches[i] {
                    runs.push(kept(&l[i])?);
                    continue;
                }
                let start = match &shapes[(i + n - 1) % n] {
                    Shape::Point(p) => *p,
                    Shape::Curve(r) => r.end(),
                };
                let end = match &shapes[i] {
                    Shape::Point(p) => *p,
                    Shape::Curve(r) => r.start(),
                };
                let [a, b] = self.ends(&l[i])?.map(|v| self.point(v));
                if (end - start).dot(b? - a?) <= 0. {
                    return Err(OpError::Invalid(
                        "a blend too large for the edges beside it",
                    ));
                }
                match self.blends.get(&l[i].edge_key()) {
                    Some(b) if b.pipe.is_some() => {
                        let pipe = b.pipe.as_deref().ok_or(OpError::Invalid("a pipe"))?;
                        runs.push(pipe.contact(f, start));
                    }
                    None if !is_line(self.part, l[i].edge_key()) => {
                        runs.push(trimmed(
                            self.part.edge_record(l[i].edge_key())?,
                            &l[i],
                            start,
                            end,
                        )?);
                    }
                    Some(b) if b.law.is_some() => {
                        let side = usize::from(b.faces[1] == f);
                        let contacts = b.law()?.contacts(side)?;
                        match side {
                            0 => runs.extend(contacts),
                            _ => runs.extend(contacts.iter().rev().map(Run::reversed)),
                        }
                    }
                    // A line no blend runs along is shortened, and goes on as the same edge.
                    None => runs.push(Run {
                        source: Some(l[i].edge_key()),
                        ..segment(start, end)?
                    }),
                    _ => runs.push(segment(start, end)?),
                }
                if let Shape::Curve(r) = &shapes[i] {
                    runs.push(r.clone());
                }
            }
            loops.push(runs);
        }
        Ok(loops)
    }

    /// The end of blend `b` of edge `e` at vertex `v`, from its corner on its first face to its
    /// corner on its second.
    fn end(
        &self,
        e: EdgeKey,
        b: &Blend,
        v: VertexKey,
        from: Point3,
        to: Point3,
    ) -> Result<Run, OpError> {
        if let Some(pipe) = self.pipe_at(v) {
            return pipe.section(v, from);
        }
        let corner = &self.corners[&v];
        let chosen = corner
            .edges
            .iter()
            .filter(|e| self.blends.contains_key(e))
            .collect::<Vec<_>>();
        match (chosen.len(), self.kind) {
            (1, _) => {
                let third = corner
                    .faces
                    .iter()
                    .copied()
                    .find(|f| !b.faces.contains(f))
                    .ok_or(OpError::Invalid("a vertex's faces"))?;
                self.cut(b, &self.flat(third)?, from, to, corner.point)
            }
            (_, Kind::Bevel(_) | Kind::Offset(_)) => segment(from, to),
            (_, Kind::Linear(_) | Kind::Law { .. }) => Err(OpError::Unsupported(
                "a varying fillet meeting another blend at a vertex",
            )),
            (2, Kind::Round(_)) => {
                // The mitre: in the plane through where the two axes meet and the two corners.
                let other = chosen
                    .iter()
                    .find(|&&&k| k != e)
                    .map(|k| &self.blends[k])
                    .ok_or(OpError::Invalid("a vertex's blends"))?;
                let o = meet((b.axis, b.along), (other.axis, other.along))?;
                let normal = (from - o).cross(to - o);
                let plane = Flat { point: o, normal };
                self.cut(b, &plane, from, to, corner.point)
            }
            (_, Kind::Round(r)) => {
                let normals = corner.faces.map(|f| self.flats[&f].normal);
                let centre = golf_surfacing::corner_centre(
                    &corner.point,
                    [&normals[0], &normals[1], &normals[2]],
                    r,
                    b.convex,
                    BASE_TOLERANCE,
                )?;
                let (curve, isometry) =
                    golf_surfacing::circle_arc(&centre, &b.along, &from, &to, &corner.point)?;
                run(curve, isometry)
            }
        }
    }

    /// The blend's face: its surface, its sense, and its loop along its first face's line, round
    /// its end, back along its second face's line and round its other end.
    fn blend_faces(&self, e: EdgeKey, b: &Blend) -> Result<Vec<NewFace>, OpError> {
        if let Some(pipe) = &b.pipe {
            return Ok(vec![pipe.face()]);
        }
        if let Some(law) = &b.law {
            let [na, nb] = [self.flat(b.faces[0])?.normal, self.flat(b.faces[1])?.normal];
            return law.faces((na + nb).normalize());
        }
        let [v0, v1] = self.part.edge_record(e)?.ends();
        let [fa, fb] = b.faces;
        let (a0, a1) = (self.corner_point(fa, v0)?, self.corner_point(fa, v1)?);
        let (b0, b1) = (self.corner_point(fb, v0)?, self.corner_point(fb, v1)?);
        let l = vec![
            segment(a1, a0)?,
            self.end(e, b, v0, a0, b0)?,
            segment(b0, b1)?,
            self.end(e, b, v1, b1, a1)?,
        ];
        let [na, nb] = [self.flat(fa)?.normal, self.flat(fb)?.normal];
        let out = (na + nb).normalize();
        let edge = self.point(v0)?;
        let surface = match self.kind {
            Kind::Round(r) => {
                // `u` from the side away from the edge, so the face is inside one period.
                let (cylinder, isometry) = Cylinder::about(b.axis, b.along, b.axis - edge, r)?;
                Placed::new(
                    Surface::Cylinder(cylinder),
                    golf_spaces::Rigid::new(isometry)?,
                )
            }
            Kind::Linear(_) => b.cone()?.surface(b.axis - edge)?,
            Kind::Law { .. } => {
                return Err(OpError::Invalid("a fillet along a law without its faces"));
            }
            Kind::Bevel(_) | Kind::Offset(_) => {
                let (plane, isometry) = Plane::about(a0, (b0 - a0).cross(b.along), b.along)?;
                Placed::new(Surface::Plane(plane), golf_spaces::Rigid::new(isometry)?)
            }
        };
        let middle = |p: Point3, q: Point3| (p + q) / 2.;
        let at = l[1]
            .curve
            .point(golf_core::geometry::Umm((l[1].from + l[1].to) / 2.));
        let at = middle(
            at,
            l[3].curve
                .point(golf_core::geometry::Umm((l[3].from + l[3].to) / 2.)),
        );
        let same = orient::same_sense(&surface, at, out)?;
        Ok(vec![NewFace {
            surface: Arc::new(surface),
            same,
            loops: vec![l],
        }])
    }

    /// The face closing a vertex of three blends: a sphere for fillets, a plane through the corners
    /// for chamfers, bounded by the blends' ends there, each run the other way.
    fn patch(&self, v: VertexKey, corner: &Corner) -> Result<NewFace, OpError> {
        let mut arcs = Vec::new();
        for e in corner.edges {
            let b = &self.blends[&e];
            let [v0, _] = self.part.edge_record(e)?.ends();
            let [fa, fb] = b.faces;
            let (a, c) = (self.corner_point(fa, v)?, self.corner_point(fb, v)?);
            // As the blend's loop runs it at this end, then the other way.
            let end = match v == v0 {
                true => self.end(e, b, v, a, c)?,
                false => self.end(e, b, v, c, a)?,
            };
            arcs.push(end.reversed());
        }
        // Chained end to end.
        let mut l = vec![arcs.remove(0)];
        while !arcs.is_empty() {
            let last = l[l.len() - 1].end();
            let k = arcs
                .iter()
                .position(|r| (r.start() - last).length() <= SAME_POINT)
                .ok_or(OpError::Invalid("a corner whose blends do not close"))?;
            l.push(arcs.remove(k));
        }
        let normals = corner.faces.map(|f| self.flats[&f].normal);
        let out = (normals[0] + normals[1] + normals[2]).normalize();
        let convex = self.blends[&corner.edges[0]].convex;
        let surface = match self.kind {
            Kind::Round(r) => {
                let centre = golf_surfacing::corner_centre(
                    &corner.point,
                    [&normals[0], &normals[1], &normals[2]],
                    r,
                    convex,
                    BASE_TOLERANCE,
                )?;
                // Poles across the patch, and `u` measured from the side away from it.
                let pole = out.cross(normals[0]);
                let (sphere, isometry) = Sphere::about(centre, pole, -out, r)?;
                Placed::new(Surface::Sphere(sphere), golf_spaces::Rigid::new(isometry)?)
            }
            Kind::Bevel(_) | Kind::Offset(_) => {
                let [p, q, s] = [0, 1, 2].map(|k| l[k].start());
                let (plane, isometry) = Plane::through(p, q, s)?;
                Placed::new(Surface::Plane(plane), golf_spaces::Rigid::new(isometry)?)
            }
            Kind::Linear(_) | Kind::Law { .. } => {
                return Err(OpError::Unsupported(
                    "a varying fillet meeting another blend at a vertex",
                ));
            }
        };
        let at = l.iter().map(|r| r.start()).sum::<Vector3>() / l.len() as f64;
        let same = orient::same_sense(&surface, at, out)?;
        Ok(NewFace {
            surface: Arc::new(surface),
            same,
            loops: vec![l],
        })
    }
}
