/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

#[test]
fn retained_face_queries_keep_geometry_and_domain_without_composition() {
    let owner = Arc::new(cube());
    let weak = Arc::downgrade(&owner);
    let key = owner.faces().next().expect("the cube has faces").0;
    let record = owner.face_handle(key).expect("the face exists").pointer;
    let query = record.uncached();
    let (uv, point) = query
        .try_point_inside_local()
        .expect("the unit face has a domain")
        .expect("the unit face has an interior");
    let surface = record.surface_local();
    let projected_uv = surface
        .geometry
        .project(&surface.isometry.inverse_transform_point(point), None)
        .expect("the plane projects the point uniquely");
    let expected_point = surface
        .isometry
        .transform_point(surface.geometry.point(projected_uv));
    let [du, dv] = surface.geometry.derivatives(uv);
    let normal = surface
        .isometry
        .transform_vector(du.cross(dv))
        .try_normalize()
        .expect("the plane has a normal");
    let expected_normal = if record.same_sense() { normal } else { -normal };
    let z = surface.isometry.transform_vector(golf::spaces::Vector3::Z);
    let expected_frame_z = if record.same_sense() { z } else { -z };
    let mut seen = std::collections::HashSet::new();
    let vertices = query
        .edges()
        .expect("the boundary is available")
        .iter()
        .flat_map(|&edge| owner.edge_record(edge).expect("the edge exists").ends())
        .filter(|key| seen.insert(*key))
        .collect::<Vec<_>>();
    let view = golf::geometry::FaceHandle::new(key, record.clone());
    drop(owner);
    assert!(weak.upgrade().is_none());
    assert_eq!(
        record.surface_local().geometry.kind(),
        golf::geometry::SurfaceKind::Plane
    );
    assert_eq!(record.surface_local().geometry.radius(), None);
    assert_eq!(
        query.nearest_local(point),
        Ok((projected_uv, expected_point))
    );
    assert_eq!(record.normal_local(projected_uv), Some(expected_normal));
    assert_eq!(query.holds(uv), Ok(true));
    assert_eq!(query.strictly_holds_local(point), Ok(true));
    assert_eq!(query.foot_local(point), Ok(Some(expected_point)));
    assert_eq!(query.axis_local(), Ok(None));
    let frame = query
        .plane_frame_local()
        .expect("the bounds resolve")
        .expect("the face is flat");
    assert_eq!(frame.z_dir, expected_frame_z);
    assert_eq!(record.vertex_keys(), vertices);
    assert_eq!(vertices.len(), 4);
    assert_eq!(
        view.uncached().nearest_local(point),
        query.nearest_local(point)
    );
    assert_eq!(
        view.normal_local(projected_uv),
        record.normal_local(projected_uv)
    );
    assert_eq!(
        view.surface_local().point_and_derivatives(uv),
        record.surface_local().point_and_derivatives(uv)
    );
    assert_eq!(view.vertex_keys(), vertices);
}

/// A unit square with line edges, made by the same batches whatever its surface: its plane, or a
/// mesh triangle away from its loop. Returns the part, the face and its first edge.
fn square(on_mesh: bool) -> (Part, FaceKey, EdgeKey) {
    use golf::geometry::Curve;
    use golf::geometry::Line;
    use golf::geometry::Umm;
    use golf::part::BASE_TOLERANCE;
    use golf::spaces::Point3;
    let corners = [Point3::ZERO, Point3::X, Point3::new(1., 1., 0.), Point3::Y];
    let mut operation =
        golf::part::Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let vertices = corners.map(|point| {
        batch
            .add_vertex(point, BASE_TOLERANCE)
            .expect("the tolerance is valid")
    });
    let edges = (0..4)
        .map(|i| {
            let j = (i + 1) % 4;
            let (line, placement) =
                Line::between(&corners[i], &corners[j]).expect("the corners differ");
            let curve = batch
                .add_free_curve(Arc::new(Curve::Line(line)))
                .expect("a line curve");
            batch
                .add_edge(
                    curve,
                    placement,
                    (Umm(0.), Umm(1.)),
                    [vertices[i], vertices[j]],
                    BASE_TOLERANCE,
                )
                .expect("the line bounds an edge")
        })
        .collect::<Vec<_>>();
    let (surface, placement) = match on_mesh {
        false => {
            let (plane, placement) = golf::geometry::Plane::about(
                Point3::ZERO,
                golf::spaces::Vector3::Z,
                golf::spaces::Vector3::X,
            )
            .expect("a plane");
            (Surface::Plane(plane), placement)
        }
        true => {
            let facets = golf::facets::FacetBody::new(
                vec![
                    Point3::new(10., 10., 10.),
                    Point3::new(11., 10., 10.),
                    Point3::new(10., 11., 10.),
                ],
                vec![[0, 1, 2]],
            )
            .expect("the triangle indices are valid");
            (
                Surface::Mesh(Arc::new(golf::geometry::MeshPatch::new(facets))),
                golf::spaces::Isometry3::IDENTITY,
            )
        }
    };
    let surface = batch
        .add_surface(Arc::new(surface))
        .expect("the surface is added");
    let loops = vec![
        edges
            .iter()
            .map(|&edge| golf::part::Coedge::new(edge, false))
            .collect(),
    ];
    let face = batch
        .add_face(surface, placement, true, loops, BASE_TOLERANCE)
        .expect("the loop closes");
    let shell = batch.add_shell(vec![face]).expect("sheet shell");
    batch.add_sheet(shell, None).expect("sheet");
    let result = batch.materialize().expect("the square has valid structure");
    let face = result.face(face).expect("the face was installed");
    let edge = result.edge(edges[0]).expect("the edge was installed");
    (
        operation.commit().expect("the square accepts").0,
        face,
        edge,
    )
}

#[test]
fn retained_query_results_isolate_numerical_errors_and_successes_in_both_orders() {
    for fail_first in [false, true] {
        let (good, key, _) = square(false);
        let (bad, bad_key, edge) = square(true);
        assert_eq!(bad_key, key);
        let success = || {
            let view = good.face(key).expect("the face exists");
            assert!((view.area().expect("the unit face closes") - 1.).abs() <= AREA_ROUNDING);
        };
        let failure = || {
            let query = bad.face(key).expect("the face exists");
            assert!(matches!(
                query.domain(),
                Err(golf::geometry::DomainError::OffMesh(id)) if id == golf::geometry::edge_id(edge)
            ));
        };
        if fail_first {
            failure();
            success();
        } else {
            success();
            failure();
        }
        success();
        failure();
    }
}
