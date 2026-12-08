/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Whole spheres turned so that no pole is where the other operand touches them, before a Boolean.
//!
//! Where a surface crosses a sphere through its pole, the section is cut there into pieces each
//! with a pcurve; where a surface touches the sphere at its pole, as a cylinder of the sphere's
//! radius about an axis through its centre does, the curve they share has no pcurve on it. A face
//! of a sphere can take the same sphere with its poles along another axis, which changes none of
//! its points, and its edges' pcurves are fitted again on it.

use golf_core::geometry::Coedge;
use golf_core::geometry::Placed;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::ChangeMap;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::Part;
use golf_spaces::Point3;
use golf_spaces::Vector3;

use super::tolerances::Own;
use super::tolerances::Tolerances;
use crate::OpError;
use crate::PARALLEL;

/// Each face of `part` on a sphere with a pole where a face's surface of `other` touches it, with
/// the sphere turned so that neither pole is: about the first of its own axes, then of a few fixed
/// directions, that puts both poles off where `other` touches it and off the face's own edges.
pub(super) fn turns(
    part: &Part,
    other: &Part,
    tolerances: Tolerances,
) -> Result<Vec<(FaceKey, Placed<Surface>, bool)>, OpError> {
    let surfaces = other
        .faces()
        .map(|(_, rec)| (rec.surface_local(), tolerances.reach(Own::face(rec))))
        .collect::<Vec<_>>();
    let mut turned = Vec::new();
    for (f, rec) in part.faces() {
        let surface = rec.surface_local();
        let Surface::Sphere(sphere) = surface.as_geometry() else {
            continue;
        };
        let centre = surface.isometry.translation();
        let r = sphere.radius();
        let reach = tolerances.reach(Own::face(rec));
        let on_other = |axis: Vector3| {
            [1., -1.].into_iter().any(|side| {
                let pole = centre + axis * (side * r);
                surfaces.iter().any(|(s, other_reach)| {
                    let local = s.isometry.inverse_transform_point(pole);
                    s.geometry.comes_within(&local, reach.max(*other_reach))
                        && s.geometry.project(&local, None).is_ok_and(|uv| {
                            s.normal(uv).normalize_or_zero().cross(axis).length() <= PARALLEL
                        })
                })
            })
        };
        let own = |v: Vector3| surface.isometry.rotation() * v;
        if !on_other(own(Vector3::Z)) {
            continue;
        }
        let Some(axis) = [
            own(Vector3::X),
            own(Vector3::Y),
            Vector3::new(1., 2., 3.).normalize(),
            Vector3::new(3., -1., 2.).normalize(),
        ]
        .into_iter()
        .find(|&axis| {
            !on_other(axis)
                && !on_edges(part, rec, centre + axis * r, reach)
                && !on_edges(part, rec, centre - axis * r, reach)
        }) else {
            continue;
        };
        let (sphere, isometry) = Sphere::about(centre, axis, axis.any_orthonormal_vector(), r)?;
        turned.push((
            f,
            Placed::new(Surface::Sphere(sphere), golf_spaces::Rigid::new(isometry)?),
            rec.same_sense(),
        ));
    }
    Ok(turned)
}

/// Whether `p` is within `reach` of an edge of the face `rec` of `part`.
fn on_edges(part: &Part, rec: &golf_core::part::Face, p: Point3, reach: f64) -> bool {
    rec.loops().iter().flatten().any(|c| {
        part.edge_record(c.edge_key()).map_or(true, |edge| {
            let (from, to) = edge.range();
            let curve_local = edge.curve_local();
            curve_local
                .project_for_or(&p, None, ProjectionRequest::Foot(reach))
                .map_or(true, |t| {
                    let t = Umm(t.0.clamp(from.0.min(to.0), from.0.max(to.0)));
                    (curve_local.point(t) - p).length() <= reach
                })
        })
    })
}

/// Gives each face of the operation's part in `turns` its turned sphere, with its edges' pcurves
/// left to be fitted again on it.
pub(super) fn turn(
    operation: &mut Operation,
    turns: &[(FaceKey, Placed<Surface>, bool)],
) -> Result<ChangeMap, OpError> {
    let ((), result) = crate::stage(operation, |batch, part| {
        for (f, surface, same_sense) in turns {
            let face = batch.face(*f)?;
            let shape = batch.add_surface(surface.geometry.clone())?;
            batch.set_face_surface(face, shape, surface.isometry, *same_sense)?;
            let loops = part
                .face_record(*f)?
                .loops()
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|c| batch.coedge(&Coedge::new(c.edge_key(), c.reversed)))
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            if !loops.is_empty() {
                batch.set_face_loops(face, loops)?;
            }
        }
        Ok(())
    })?;
    Ok(result.changes().clone())
}

/// A copy of `part` with each face in `turns` given its turned sphere, and its new keys.
pub(super) fn turned_copy(
    part: &Part,
    turns: &[(FaceKey, Placed<Surface>, bool)],
) -> Result<(Part, ChangeMap), OpError> {
    let mut operation = Operation::new(part.fork()?.0)?;
    turn(&mut operation, turns)?;
    Ok(operation.commit()?)
}
