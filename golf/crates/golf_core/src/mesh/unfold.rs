/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Triangles whose facets face against their surface once their corners have their places in
//! space, turned back by flips and moves inside the triangulation.

use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::mesh::TriId;
use crate::mesh::TriMesh;
use crate::mesh::VertexId;
use crate::mesh::sag::facet_against;

/// Where a vertex of the triangulation is in space.
pub(in crate::mesh) type Place<'a, V, E> = &'a dyn Fn(&TriMesh<V, E>, VertexId) -> Point3;

/// The surface's normal at a vertex of the triangulation, where it has one.
pub(in crate::mesh) type Normal<'a, V, E> = &'a dyn Fn(&TriMesh<V, E>, VertexId) -> Option<Vector3>;

/// Whether the facet of triangle `t`, with its corners at `place`, faces against the surface's
/// `normal` at a corner. A triangle too flat in space faces neither way.
pub(in crate::mesh) fn faces_against<V, E>(
    mesh: &TriMesh<V, E>,
    t: TriId,
    place: Place<'_, V, E>,
    normal: Normal<'_, V, E>,
) -> bool {
    let corners = mesh.triangle(t);
    facet_against(
        corners.map(|v| place(mesh, v)),
        corners.iter().filter_map(|&v| normal(mesh, v)),
    )
}

/// Turns back each of `triangles` that faces against the surface. It flips a side where both
/// triangles that makes face with it and the side does not join two corners `shared` names.
/// Else it moves a corner `movable` allows to the middle of its neighbours, where that folds none.
pub(in crate::mesh) fn unfold<V, E>(
    mesh: &mut TriMesh<V, E>,
    triangles: &[TriId],
    place: Place<'_, V, E>,
    normal: Normal<'_, V, E>,
    movable: &dyn Fn(&TriMesh<V, E>, VertexId) -> bool,
    shared: &dyn Fn(&TriMesh<V, E>, VertexId) -> bool,
) {
    // A flip undone gives the two triangles each other's ids, so each is found by its corners.
    let folded = triangles
        .iter()
        .map(|&t| mesh.triangle(t))
        .collect::<Vec<_>>();
    for corners in folded {
        let Some(t) = triangle_on(mesh, corners) else {
            continue;
        };
        if !faces_against(mesh, t, place, normal) {
            continue;
        }
        let flipped = mesh.triangle_edges(t).into_iter().any(|e| {
            if mesh.can_flip(e).is_err() {
                return false;
            }
            mesh.flip_checked(e);
            let (left, right) = mesh.edge_triangles(e);
            let joins_shared = mesh.edge_ends(e).iter().all(|&v| shared(mesh, v));
            let facing = [Some(left), right]
                .into_iter()
                .flatten()
                .all(|t| !faces_against(mesh, t, place, normal));
            if facing && !joins_shared {
                return true;
            }
            // Flipping again restores the side.
            mesh.flip_checked(e);
            false
        });
        if flipped {
            continue;
        }
        for v in corners {
            if !movable(mesh, v) {
                continue;
            }
            let Some(was) = mesh.move_vertex(v, mesh.ring_middle(v)) else {
                continue;
            };
            let facing = mesh
                .triangles_around(v)
                .into_iter()
                .all(|t| !faces_against(mesh, t, place, normal));
            if facing {
                break;
            }
            mesh.move_vertex(v, was);
        }
    }
}

/// The triangle on `corners`, in any order, where there is one.
fn triangle_on<V, E>(mesh: &TriMesh<V, E>, corners: [VertexId; 3]) -> Option<TriId> {
    let mut sorted = corners;
    sorted.sort();
    mesh.triangles_around(corners[0]).into_iter().find(|&t| {
        let mut on = mesh.triangle(t);
        on.sort();
        on == sorted
    })
}
