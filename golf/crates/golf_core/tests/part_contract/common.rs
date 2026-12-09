/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Parts the tests build.

use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Line;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::ChangeMap;
use golf_core::part::Coedge;
use golf_core::part::FaceKey;
use golf_core::part::Operation;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_spaces::Point3;

/// The corners of each face of the unit cube, anticlockwise seen from outside. Corner `i` is at
/// `(i & 1, i >> 1 & 1, i >> 2)`.
pub const CUBE_FACES: [[usize; 4]; 6] = [
    [0, 2, 3, 1],
    [4, 5, 7, 6],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
];

pub fn corner(i: usize) -> Point3 {
    Point3::new((i & 1) as f64, ((i >> 1) & 1) as f64, (i >> 2) as f64)
}

pub fn line(a: Point3, b: Point3) -> (Arc<SpaceCurve>, (Umm, Umm)) {
    let (line, isometry) = Line::between(&a, &b).expect("the corners differ");
    let length = (b - a).length();
    (
        Arc::new(SpaceCurve::free(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite placement"),
        )),
        (Umm(0.), Umm(length)),
    )
}

pub fn own(batch: &mut golf_core::part::Batch<'_>, contents: golf_core::part::ShellInput) {
    let shell = batch
        .add_shell_contents(contents)
        .expect("the shell members exist");
    batch
        .add_body(shell, Vec::new(), None)
        .expect("the body owns its shell");
}

/// The unit cube: planar faces bounded by line edges, and the faces in [`CUBE_FACES`] order.
pub fn cube() -> (Part, Vec<FaceKey>) {
    cube_with_top_slope(0.)
}

pub fn cube_with_top_slope(slope: f64) -> (Part, Vec<FaceKey>) {
    cubes(&[(Point3::ZERO, slope)], 0.)
}

/// Unit cubes with independent body shells. On both horizontal caps the low-y trim can
/// bow inward, leaving two missing strips with equal areas and opposite normals.
pub fn cubes(placements: &[(Point3, f64)], strip: f64) -> (Part, Vec<FaceKey>) {
    let mut operation = Operation::construction().expect("a part stream is available");
    let mut part = operation.batch().expect("the operation is editable");
    let mut all_faces = Vec::new();
    for &(origin, slope) in placements {
        let corner = |i| origin + corner(i);
        let vertices = (0..8)
            .map(|i| {
                part.add_vertex(corner(i), BASE_TOLERANCE)
                    .expect("the tolerance is a length")
            })
            .collect::<Vec<_>>();
        let mut edges: Vec<(
            [usize; 2],
            golf_core::part::BatchRef<golf_core::geometry::Edge>,
        )> = Vec::new();
        let mut faces = Vec::new();
        for corners in CUBE_FACES {
            let mut coedges = Vec::new();
            for k in 0..4 {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                let found = edges.iter().find_map(|&(ends, e)| match ends {
                    [x, y] if [x, y] == [a, b] => Some((e, false)),
                    [x, y] if [x, y] == [b, a] => Some((e, true)),
                    _ => None,
                });
                let (edge, reversed) = match found {
                    Some(found) => found,
                    None => {
                        let (curve, range) = line(corner(a), corner(b));
                        let e = part
                            .add_placed_edge(
                                &curve,
                                range,
                                [vertices[a], vertices[b]],
                                BASE_TOLERANCE,
                            )
                            .expect("the edge's vertices exist");
                        edges.push(([a, b], e));
                        (e, false)
                    }
                };
                coedges.push(Coedge::new(edge, reversed));
            }
            let [a, b, c, _] = corners.map(corner);
            let mut normal = (b - a).cross(c - a);
            if corners == CUBE_FACES[1] {
                normal.y += slope;
            }
            let (plane, isometry) =
                Plane::about(a, normal, b - a).expect("the corners make a plane");
            if strip > 0. && corners.iter().all(|&i| corner(i).z == a.z) {
                for (k, coedge) in coedges.iter_mut().enumerate() {
                    let (mut start, mut end) = (corner(corners[k]), corner(corners[(k + 1) % 4]));
                    if start.y != origin.y || end.y != origin.y {
                        continue;
                    }
                    if coedge.reversed {
                        std::mem::swap(&mut start, &mut end);
                    }
                    let uv = |p| isometry.inverse_transform_point(p).truncate();
                    let wave = golf_core::geometry::Sinusoid::new(
                        uv(end) - uv(start),
                        golf_spaces::Vector2::ZERO,
                        uv(start + Point3::Y * strip) - uv(start),
                        std::f64::consts::PI,
                        1.,
                    )
                    .expect("unit trim");
                    let at = uv(start);
                    coedge.pcurve = Some(Arc::new(golf_core::geometry::Pcurve::new(
                        Curve::Sinusoid(wave),
                        golf_spaces::Rigid::new(golf_spaces::Isometry2::translation(at.x, at.y))
                            .expect("finite pcurve placement"),
                    )));
                }
            }
            let surface = Arc::new(Placed::new(
                Surface::Plane(plane),
                golf_spaces::Rigid::new(isometry).expect("finite placement"),
            ));
            let face = part
                .add_placed_face(&surface, true, vec![coedges], BASE_TOLERANCE)
                .expect("the loop joins up");
            faces.push(face);
        }
        let shell = part.add_shell(faces.clone()).expect("the faces exist");
        part.add_body(shell, Vec::new(), None)
            .expect("the cube owns its shell");
        all_faces.extend(faces);
    }
    let result = part.materialize().expect("the cube has valid structure");
    let faces = all_faces
        .into_iter()
        .map(|face| result.face(face).expect("the cube face was installed"))
        .collect();
    (operation.commit().expect("the cube accepts").0, faces)
}

/// How far a distance computed in a few operations on unit values may be from its closed form.
pub const ROUNDING: f64 = 1e-15;

/// How far a plane face's area, integrated over a domain bounded by lines, may be from its closed
/// form by rounding.
pub const AREA_ROUNDING: f64 = 1e-14;

/// Meshes `faces` at their owners' base tolerances, which keeps each face's mesh and its edges'
/// points.
pub fn warm(part: &Part, faces: &[FaceKey]) {
    for owner in part.owners() {
        let members = part.owner_members(owner).expect("the owner is the part's");
        let own = faces
            .iter()
            .copied()
            .filter(|face| members.faces.contains(face))
            .collect::<Vec<_>>();
        if own.is_empty() {
            continue;
        }
        let meshed = golf_core::mesh::mesh_faces(
            part,
            owner,
            &own,
            &golf_core::mesh::base_tolerance(part, owner).expect("the owner has a size"),
            golf_core::mesh::UvSource::Pcurve,
        )
        .expect("the part can be read");
        assert_eq!(meshed.failed, Vec::new(), "the faces mesh");
    }
}

/// The cube's `i`th vertex in key order.
pub fn vertex(part: &Part, i: usize) -> VertexKey {
    part.vertices()
        .nth(i)
        .map(|(v, _)| v)
        .expect("the cube has 8 vertices")
}

/// Splits the cube's top face along its diagonal from corner 5 to corner 6, returning the new
/// face.
pub fn split_top(part: &mut Part, top: FaceKey) -> golf_core::part::FaceSplit {
    let [a, b] = [vertex(part, 5), vertex(part, 6)];
    let (curve, range) = line(corner(5), corner(6));
    let (mut split, changes) = part
        .edit(|operation| {
            let mut batch = operation.batch().expect("the operation is editable");
            let ends = [
                batch.vertex(a).expect("the first corner exists"),
                batch.vertex(b).expect("the second corner exists"),
            ];
            let diagonal = batch
                .add_placed_edge(&curve, range, ends, BASE_TOLERANCE)
                .expect("the diagonal joins the corners");
            let result = batch
                .materialize()
                .expect("the orphan diagonal has valid structure");
            let diagonal = result.edge(diagonal).expect("the diagonal was installed");
            let split = operation
                .split_face(top, 0, [0, 2], vec![Coedge::new(diagonal, false)])
                .expect("the diagonal crosses the top");
            Ok::<_, OperationError>(split)
        })
        .expect("the split accepts");
    split.changes = changes;
    split
}

/// Gives each coedge of `faces` the line between its edge's ends in its face's parameters as its
/// pcurve.
pub fn add_line_pcurves(part: &mut Part, faces: &mut [FaceKey]) {
    let source = part.snapshot().expect("complete part snapshot");
    part.edit(|operation| {
        let mut batch = operation.batch().expect("the operation is editable");
        for &face in faces.iter() {
            let view = source.face(face).expect("the plane face exists");
            let mut loops = view.key_loops();
            for coedge in loops.iter_mut().flatten() {
                let points = source
                    .edge(coedge.edge)
                    .expect("the boundary exists")
                    .end_points_local();
                let uv = points.map(|point| {
                    view.surface_local()
                        .project(&point, None)
                        .expect("a boundary point projects")
                        .0
                });
                let (line, isometry) = Line::between(&uv[0], &uv[1]).expect("the endpoints differ");
                coedge.pcurve = Some(Arc::new(golf_core::geometry::Pcurve::new(
                    Curve::Line(line),
                    golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
                )));
            }
            let loops = loops
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|coedge| {
                            coedge.for_edge(
                                batch.edge(coedge.edge).expect("the boundary edge exists"),
                            )
                        })
                        .collect()
                })
                .collect();
            let face = batch.face(face).expect("the plane face exists");
            batch
                .set_face_loops(face, loops)
                .expect("the fitted boundary closes");
        }
        let result = batch
            .materialize()
            .expect("the fitted boundaries have valid structure");
        faces.iter_mut().for_each(|face| {
            *face = result
                .changes()
                .face(*face)
                .expect("the map is valid")
                .expect("the face remains")
        });
        Ok::<_, OperationError>(())
    })
    .expect("the pcurve edit accepts");
}

/// The records and metadata used to check that a failed edit leaves the part unchanged.
/// Geometry is compared by allocation identity.
#[derive(Debug, PartialEq)]
pub struct Snapshot {
    vertices: Vec<String>,
    edges: Vec<String>,
    faces: Vec<String>,
    shells: Vec<String>,
    index: Vec<String>,
}

pub fn snapshot(part: &Part) -> Snapshot {
    Snapshot {
        vertices: part
            .vertices()
            .map(|(k, v)| format!("{k:?} {v:?}"))
            .collect(),
        edges: part
            .edges()
            .map(|(k, e)| {
                format!(
                    "{k:?} {:p} {:?} {:?} {:?} {} {}",
                    Arc::as_ptr(&e.curve.pointer),
                    e.placement_local,
                    e.range(),
                    e.ends(),
                    e.tolerance(),
                    e.maximum,
                )
            })
            .collect(),
        faces: part
            .faces()
            .map(|(k, f)| {
                let loops = f
                    .loops()
                    .iter()
                    .map(|l| {
                        l.iter()
                            .map(|c| (c.edge.key, c.reversed, c.pcurve.as_ref().map(Arc::as_ptr)))
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>();
                format!(
                    "{k:?} {:p} {:?} {} {loops:?} {} {} {:?}",
                    Arc::as_ptr(&f.surface.pointer),
                    f.placement_local,
                    f.same_sense(),
                    f.tolerance(),
                    f.maximum,
                    part.own_face_colour(k)
                )
            })
            .collect(),
        shells: part
            .shells()
            .map(|(k, s)| {
                format!(
                    "{k:?} {:?} {:?}",
                    s.face_keys().collect::<Vec<_>>(),
                    part.shell_kind(k).expect("shell exists")
                )
            })
            .collect(),
        index: part
            .edges()
            .map(|(k, _)| format!("{k:?} {:?}", part.edge_faces(k)))
            .collect(),
    }
}

/// Checks that every handle a record holds is the record the part's table has for its key.
pub fn assert_handles_match_tables(part: &Part) {
    for (_, edge) in part.edges() {
        assert!(std::ptr::eq(
            Arc::as_ptr(&edge.curve.pointer),
            part.curve(edge.curve.key).expect("the curve is registered")
        ));
        for vertex in &edge.ends {
            let current = part
                .vertex_handle(vertex.key)
                .expect("the vertex a handle names is registered");
            assert!(Arc::ptr_eq(&vertex.pointer, &current.pointer));
        }
    }
    for (_, face) in part.faces() {
        assert!(std::ptr::eq(
            Arc::as_ptr(&face.surface.pointer),
            part.surface(face.surface.key)
                .expect("the surface is registered")
        ));
        for coedge in face.loops().iter().flatten() {
            let current = part
                .edge_handle(coedge.edge.key)
                .expect("the edge a handle names is registered");
            assert!(Arc::ptr_eq(&coedge.edge.pointer, &current.pointer));
        }
    }
}

pub fn bind_loops(
    batch: &mut golf_core::part::Batch<'_>,
    loops: Vec<Vec<Coedge>>,
) -> Result<Vec<Vec<Coedge<golf_core::part::BatchRef<golf_core::geometry::Edge>>>>, OperationError>
{
    loops
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|coedge| Ok(coedge.for_edge(batch.edge(coedge.edge)?)))
                .collect()
        })
        .collect()
}

pub fn raise(
    operation: &mut Operation,
    entity: golf_core::part::Entity,
    to: f64,
    reason: golf_core::part::Reason,
) -> Result<ChangeMap, OperationError> {
    let mut batch = operation.batch()?;
    match entity {
        golf_core::part::Entity::Vertex(key) => {
            let reference = batch.vertex(key)?;
            batch.raise_vertex_tolerance(reference, to, reason)?;
        }
        golf_core::part::Entity::Edge(key) => {
            let reference = batch.edge(key)?;
            batch.raise_edge_tolerance(reference, to, reason)?;
        }
        golf_core::part::Entity::Face(key) => {
            let reference = batch.face(key)?;
            batch.raise_face_tolerance(reference, to, reason)?;
        }
        _ => panic!("the fixture selects only vertices, edges and faces"),
    }
    Ok(batch.materialize()?.changes().clone())
}

pub fn mark_maximum(
    operation: &mut Operation,
    entity: golf_core::part::Entity,
) -> Result<ChangeMap, OperationError> {
    let part = operation.part()?;
    let tolerance = match entity {
        golf_core::part::Entity::Vertex(key) => part.vertex(key)?.tolerance(),
        golf_core::part::Entity::Edge(key) => part.edge(key)?.tolerance(),
        golf_core::part::Entity::Face(key) => part.face(key)?.tolerance(),
        _ => panic!("the fixture selects only vertices, edges and faces"),
    };
    let mut batch = operation.batch()?;
    match entity {
        golf_core::part::Entity::Vertex(key) => {
            let reference = batch.vertex(key)?;
            batch.set_vertex_tolerance(reference, tolerance, true)?;
        }
        golf_core::part::Entity::Edge(key) => {
            let reference = batch.edge(key)?;
            batch.set_edge_tolerance(reference, tolerance, true)?;
        }
        golf_core::part::Entity::Face(key) => {
            let reference = batch.face(key)?;
            batch.set_face_tolerance(reference, tolerance, true)?;
        }
        _ => panic!("the fixture selects only vertices, edges and faces"),
    }
    Ok(batch.materialize()?.changes().clone())
}

pub fn remove_face(operation: &mut Operation, face: FaceKey) -> Result<ChangeMap, OperationError> {
    let parents = operation
        .part()?
        .shells()
        .filter_map(|(key, shell)| {
            let faces = shell.face_keys().collect::<Vec<_>>();
            faces.contains(&face).then_some((
                key,
                faces
                    .into_iter()
                    .filter(|&key| key != face)
                    .collect::<Vec<_>>(),
            ))
        })
        .collect::<Vec<_>>();
    let mut batch = operation.batch()?;
    for (shell, faces) in parents {
        let faces = faces
            .into_iter()
            .map(|face| batch.face(face))
            .collect::<Result<Vec<_>, _>>()?;
        let shell = batch.shell(shell)?;
        batch.set_shell_faces(shell, faces)?;
    }
    let face = batch.face(face)?;
    batch.remove_face(face)?;
    Ok(batch.materialize()?.changes().clone())
}

pub fn shell_face_tree(shell: &golf_core::part::Shell) -> Arc<golf_bvh::Bvh<golf_spaces::Vector3>> {
    let empty = golf_bvh::Aabb::around(core::iter::empty());
    Arc::new(golf_bvh::Bvh::new(
        &shell
            .face_records()
            .map(|face| face.uncached().bounds_local().ok().unwrap_or(empty))
            .collect::<Vec<_>>(),
    ))
}

pub fn shell_walls(
    shell: &golf_core::part::Shell,
    tolerance: f64,
) -> golf_core::geometry::FaceWalls<'_> {
    golf_core::geometry::FaceWalls::from_prepared(
        shell
            .face_handles()
            .iter()
            .map(|handle| (handle.key, handle.uncached().ray_geometry_local())),
        tolerance,
    )
}

pub fn shell_bounds(
    shell: &golf_core::part::Shell,
) -> Result<Option<golf_bvh::Aabb<golf_spaces::Vector3>>, golf_core::geometry::DomainError> {
    match shell.contents() {
        golf_core::part::ShellContents::Point(vertex) => Ok(Some(golf_bvh::Aabb::around(
            core::iter::once(vertex.point_local()),
        ))),
        golf_core::part::ShellContents::Wire(edges) => Ok(edges
            .iter()
            .filter_map(|edge| edge.bounds_uncached_local().map(|bounds| bounds.aabb))
            .reduce(|a, b| a.union(&b))),
        golf_core::part::ShellContents::Faces(_) => shell.face_handles().iter().try_fold(
            None,
            |bounds: Option<golf_bvh::Aabb<_>>, handle| {
                let next = handle.uncached().bounds_local()?;
                Ok(Some(bounds.map_or(next, |bounds| bounds.union(&next))))
            },
        ),
    }
}
