/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The records part of the contract in src/part/CONTRACT.md.

use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Line;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::part::Assembly;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Coedge;
use golf_core::part::Entity;
use golf_core::part::Issue;
use golf_core::part::Level;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_core::part::PartError;
use golf_spaces::Point3;
use golf_spaces::Vector2;

pub mod common;
use common::corner;
use common::cube;
use common::line;
use common::own;
use golf_core::part::ShellInput;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;

#[test]
fn an_uncached_face_query_answers_nothing_only_a_part_has() {
    use golf_core::geometry::AccessError;
    let (part, faces) = cube();
    let record = part.face_record(faces[0]).expect("the cube has the face");
    let query = record.uncached();
    let detached = Some(AccessError::Detached);
    assert_eq!(query.key().err(), detached);
    assert_eq!(query.handle().err(), detached);
    assert_eq!(query.identity().err(), detached);
    assert_eq!(query.shells().err(), detached);
    assert_eq!(query.neighbors().err(), detached);
    assert_eq!(query.neighbors_by_edge().err(), detached);
    assert_eq!(query.colour_or_part().err(), detached);
    assert_eq!(query.body_placement().err(), detached);
}

#[test]
fn rigid_movement_shares_unplaced_table_values_and_keeps_keys_and_prepared_domains() {
    // Rounding in two rigid motions of values near 1.
    const MOVE_ROUNDING: f64 = 128. * f64::EPSILON;
    let (mut part, mut faces) = cube();
    // With pcurves on its coedges, a face's domain does not depend on where the part is.
    common::add_line_pcurves(&mut part, &mut faces);
    let mut once = part;
    let part = once.snapshot().expect("complete part snapshot");
    let face = part.face(faces[0]).expect("the face exists");

    let domain = face.domain().expect("the cube domain closes");
    let leaves = face.leaves().expect("the original leaves cover the face");
    let bounds = face.bounds_local().expect("the original bounds exist");
    let bindings = face.bound_domain().expect("the original handles bind");
    let meshes = part
        .face_meshes(faces[0])
        .expect("the face has a mesh entry");
    common::warm(&part, &faces[..1]);
    let mesh = meshes
        .kept()
        .expect("valid cache context")
        .base
        .expect("the face's mesh is kept");
    let (edge, view) = part.edges().next().expect("the cube has edges");
    let curve = view.curve.key;
    let surface = face.surface.key;
    let old_point = view.curve_local().point(view.range().0);
    let first = Isometry3::from_parts(
        golf_spaces::Vector3::new(3., 4., 5.),
        golf_spaces::real::rotation3(golf_spaces::Vector3::X, std::f64::consts::FRAC_PI_2),
    );
    let second = Isometry3::from_parts(
        golf_spaces::Vector3::new(-2., 1., 3.),
        golf_spaces::real::rotation3(golf_spaces::Vector3::Z, std::f64::consts::FRAC_PI_2),
    );

    let (_, mut movement) = once
        .edit(|op| op.move_by(&first))
        .expect("the first movement is rigid");
    let mut moved = once;
    let (_, next) = moved
        .edit(|op| op.move_by(&second))
        .expect("the second movement is rigid");
    movement.then(&next).expect("the movements are consecutive");
    assert_ne!(moved.key(), part.key());
    assert_eq!(
        moved.edges().map(|(key, _)| key).collect::<Vec<_>>(),
        part.edges()
            .map(|(key, _)| movement
                .edge(key)
                .expect("the map is valid")
                .expect("movement retains edges"))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        moved.faces().map(|(key, _)| key).collect::<Vec<_>>(),
        part.faces()
            .map(|(key, _)| movement
                .face(key)
                .expect("the map is valid")
                .expect("movement retains faces"))
            .collect::<Vec<_>>()
    );
    assert!(std::ptr::eq(
        moved.curve(curve).expect("the curve remains"),
        part.curve(curve).expect("the source curve exists"),
    ));
    assert!(std::ptr::eq(
        moved.surface(surface).expect("the surface remains"),
        part.surface(surface).expect("the source surface exists"),
    ));
    let moved_key = movement
        .face(faces[0])
        .expect("the map is valid")
        .expect("the face remains");
    let current = moved
        .face(moved_key)
        .expect("the moved face retains its key");
    assert!(Arc::ptr_eq(
        &domain,
        &current.domain().expect("the moved domain closes")
    ));
    assert_eq!(
        moved
            .face_meshes(moved_key)
            .expect("current mesh slot")
            .kept()
            .map(|kept| !kept.is_empty()),
        Ok(true)
    );
    // The leaves are in the surface's frame, which the move keeps; the moved face's box holds them
    // placed where the face now is.
    let moved_leaves = current.leaves().expect("the moved face keeps its leaves");
    assert!(Arc::ptr_eq(&leaves, &moved_leaves));
    let placed = current.surface_local();
    let parts = golf_core::geometry::FaceLeafParts::new(placed.geometry.as_ref(), &moved_leaves)
        .expect("a plane has leaves");
    let moved_bounds = current.bounds_local().expect("the moved bounds exist");
    for part in parts.parts() {
        for corner in part.corners {
            let at = placed.isometry * corner;
            assert!(
                moved_bounds.grown(MOVE_ROUNDING).gap(&at) <= 0.,
                "{at:?} outside {moved_bounds:?}"
            );
        }
    }
    let bound = current.bound_domain().expect("the moved descendants bind");
    assert!(Arc::ptr_eq(&bindings.bindings, &bound.bindings));
    for handle in bound.bindings.edges.values() {
        let canonical = moved
            .edge_record(handle.key)
            .expect("the moved edge exists");
        assert!(std::ptr::eq(Arc::as_ptr(&handle.pointer), canonical));
    }
    let after = moved
        .edge(
            movement
                .edge(edge)
                .expect("the map is valid")
                .expect("the edge remains"),
        )
        .expect("the edge remains");
    assert!(
        (after.curve().expect("placed curve").point(after.range().0)
            - second * (first * old_point))
            .length()
            <= MOVE_ROUNDING
    );
    assert_eq!(view.curve_local().point(view.range().0), old_point);
    assert_eq!(moved.validate(), vec![]);
    let rebuilt = moved
        .face_record(moved_key)
        .expect("moved cube face")
        .uncached();
    assert!(!Arc::ptr_eq(
        &domain,
        &rebuilt.domain().expect("fresh cube domain")
    ));
    assert_eq!(
        moved_leaves,
        rebuilt.leaves().expect("the cold leaves rebuild")
    );
    assert_eq!(current.bounds_local(), rebuilt.bounds_local());
    assert_eq!(current.tight_bounds_local(), rebuilt.tight_bounds_local());
    assert_eq!(
        current.try_point_inside_local(),
        rebuilt.try_point_inside_local()
    );
    assert_eq!(face.bounds_local(), Ok(bounds));
    assert_eq!(
        leaves,
        face.leaves().expect("the old geometry stays available")
    );
    assert!(Arc::ptr_eq(
        &mesh,
        &meshes
            .kept()
            .expect("original context")
            .base
            .expect("original mesh")
    ));
}

#[test]
fn moved_domain_bindings_resolve_moved_vertices_and_keep_numerical_data() {
    const MOVEMENT_ROUNDING: f64 = 1e-12;
    let points = (0..8).map(corner).collect();
    let triangles = common::CUBE_FACES
        .iter()
        .flat_map(|q| {
            let q = q.map(|i| u32::try_from(i).expect("a corner index fits"));
            [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]
        })
        .collect();
    let facets =
        golf_facets::FacetBody::new(points, triangles).expect("the cube mesh has valid indices");
    let faceted =
        golf_core::part::from_facets(&facets, 0.5).expect("the cube converts to mesh faces");
    let translation = golf_spaces::Vector3::new(3., 4., 5.);
    let movements = [
        Isometry3::from_translation(translation),
        Isometry3::from_parts(
            translation,
            golf_spaces::real::rotation3(golf_spaces::Vector3::Z, std::f64::consts::FRAC_PI_2),
        ),
    ];
    for part in [cube().0, faceted] {
        let (key, _) = part.faces().next().expect("the cube has faces");
        let original = part
            .face(key)
            .expect("the face exists")
            .bound_domain()
            .expect("the domain binds");
        assert_eq!(original.bindings.vertices.len(), 4);
        let original_points = original
            .bindings
            .vertices
            .keys()
            .map(|&id| {
                (
                    id,
                    original
                        .vertex(id)
                        .expect("the original vertex is bound")
                        .point_local(),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        let original_edges = original
            .bindings
            .edges
            .keys()
            .map(|&id| {
                (
                    id,
                    original
                        .edge(id)
                        .expect("the original edge is bound")
                        .end_points_local(),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        for movement in movements {
            let mut moved = part.fork().expect("each movement forks explicitly").0;
            let (_, changes) = moved
                .edit(|op| op.move_by(&movement))
                .expect("the movement is rigid");
            let moved_key = changes
                .face(key)
                .expect("the map is valid")
                .expect("the face remains");
            let current = moved
                .face(moved_key)
                .expect("the moved face exists")
                .bound_domain()
                .expect("the moved domain binds");
            assert!(Arc::ptr_eq(&original.domain, &current.domain));
            assert_eq!(
                original
                    .bindings
                    .edges
                    .iter()
                    .map(|(&id, handle)| (
                        id,
                        changes
                            .edge(handle.key)
                            .expect("the map is valid")
                            .expect("the edge remains")
                    ))
                    .collect::<std::collections::BTreeMap<_, _>>(),
                current
                    .bindings
                    .edges
                    .iter()
                    .map(|(&id, handle)| (id, handle.key))
                    .collect::<std::collections::BTreeMap<_, _>>()
            );
            for (&id, points) in &original_edges {
                let moved_points = moved
                    .edge(current.bindings.edges[&id].key)
                    .expect("the moved edge binds")
                    .end_points()
                    .expect("placed edge")
                    .map(|p| p.raw());
                for (actual, expected) in moved_points.into_iter().zip(points) {
                    assert!((actual - movement * *expected).length() <= MOVEMENT_ROUNDING);
                }
                assert_eq!(
                    original
                        .edge(id)
                        .expect("the original edge is retained")
                        .end_points_local(),
                    *points
                );
            }
            for &vertex in original.bindings.vertices.keys() {
                let point = original_points[&vertex];
                let actual = moved
                    .vertex_query(current.bindings.vertices[&vertex].key)
                    .expect("the moved vertex is bound")
                    .point()
                    .expect("placed point")
                    .raw();
                assert!((actual - movement * point).length() <= MOVEMENT_ROUNDING);
                assert_eq!(
                    original
                        .vertex(vertex)
                        .expect("the retained original is unchanged")
                        .point_local(),
                    point
                );
            }
        }
    }
}

#[test]
fn explicit_boundary_edits_check_a_completed_mesh() {
    let (mut part, faces) = cube();
    let mut face = faces[0];
    common::warm(&part, &[face]);
    let mesh = part
        .face_meshes(face)
        .expect("cube face")
        .kept()
        .expect("live entry")
        .base
        .expect("the face's mesh is kept");
    for rotation in [0, 1] {
        let mut next = part;
        let source_part = next.snapshot().expect("complete part snapshot");
        let (key, _) = next
            .edit(|operation| {
                let source = source_part.face_record(face)?;
                let mut batch = operation.batch()?;
                let target = batch.face(face)?;
                let mut boundary = source.loops()[0]
                    .iter()
                    .map(|coedge| batch.coedge(coedge))
                    .collect::<Result<Vec<_>, _>>()?;
                boundary.rotate_left(rotation);
                batch.set_face_loops(target, vec![boundary])?;
                batch.materialize()?.face(target)
            })
            .expect("valid boundary edit");
        let held = next
            .face_meshes(key)
            .expect("new face")
            .kept()
            .expect("live entry")
            .base;
        assert_eq!(held.is_some(), rotation == 0);
        if let Some(held) = held {
            assert!(Arc::ptr_eq(&mesh, &held));
        }
        part = next;
        face = key;
    }
}

#[test]
fn forks_release_and_rewarm_mesh_levels_independently_and_share_domains() {
    let (mut cold, faces) = cube();
    cold.release(Level::FaceMesh, &faces)
        .expect("idle cache maintenance succeeds");
    cold.release(Level::EdgePoints, &faces)
        .expect("idle cache maintenance succeeds");
    let face = faces[0];
    common::warm(&cold, &[face]);
    let mut first = cold
        .fork()
        .expect("the first cache owner forks explicitly")
        .0;
    common::warm(&first, &[face]);
    for level in [Level::FaceMesh, Level::EdgePoints] {
        assert!(cold.holds(level, face));
        assert!(first.holds(level, face));
    }
    let mut second = first
        .fork()
        .expect("the second cache owner forks explicitly")
        .0;
    let edge = first
        .face(face)
        .expect("the face exists")
        .edges()
        .expect("current face edges")[0];
    let lent_mesh = first
        .face_meshes(face)
        .expect("the face exists")
        .kept()
        .expect("valid cache context")
        .base
        .expect("the mesh is warm");
    let lent_points = first
        .edge_plans(edge)
        .expect("the edge exists")
        .kept()
        .expect("valid cache context")
        .base
        .expect("the points are warm");
    let standalone = first
        .face(face)
        .expect("the face exists")
        .bound_domain()
        .expect("the result is retained");
    assert!(first.holds(Level::FaceMesh, face));
    assert!(first.holds(Level::EdgePoints, face));
    first
        .release(Level::FaceMesh, &[face])
        .expect("idle cache maintenance succeeds");
    assert!(!first.holds(Level::FaceMesh, face));
    assert!(first.holds(Level::EdgePoints, face));
    first
        .release(Level::EdgePoints, &[face])
        .expect("idle cache maintenance succeeds");
    for level in [Level::FaceMesh, Level::EdgePoints] {
        assert!(!first.holds(level, face));
        assert!(second.holds(level, face));
    }
    assert!(standalone.domain.parametric().is_some());
    assert_eq!(standalone.bindings.edges.len(), 4);
    for part in [&cold, &first, &second] {
        assert!(Arc::ptr_eq(
            &standalone.domain,
            &part
                .face(face)
                .expect("the face exists")
                .domain()
                .expect("forks share the domain")
        ));
    }
    assert!(second.holds(Level::FaceMesh, face));
    assert!(second.holds(Level::EdgePoints, face));
    let held = |part: &Part| {
        let mesh = part
            .face_meshes(face)
            .expect("the face exists")
            .kept()
            .expect("valid cache context")
            .base
            .expect("the mesh is warm");
        let points = part
            .edge_plans(edge)
            .expect("the edge exists")
            .kept()
            .expect("valid cache context")
            .base
            .expect("the points are warm");
        (mesh, points)
    };
    let (mesh, points) = held(&second);
    assert!(Arc::ptr_eq(&lent_mesh, &mesh) && Arc::ptr_eq(&lent_points, &points));
    common::warm(&first, &[face]);
    let (mesh, points) = held(&first);
    assert!(!Arc::ptr_eq(&lent_mesh, &mesh) && !Arc::ptr_eq(&lent_points, &points));
    assert!(cold.holds(Level::FaceMesh, face));
    second
        .release(Level::FaceMesh, &[face])
        .expect("idle cache maintenance succeeds");
    second
        .release(Level::EdgePoints, &[face])
        .expect("idle cache maintenance succeeds");
    assert!(first.holds(Level::FaceMesh, face));
    assert!(first.holds(Level::EdgePoints, face));
}

#[test]
fn an_unbound_numerical_id_is_distinct_from_a_missing_store_record() {
    use golf_core::geometry::AccessError;
    use golf_core::geometry::Entity;
    let (part, faces) = cube();
    let bound = part
        .face(faces[0])
        .expect("the face exists")
        .bound_domain()
        .expect("the domain binds");
    let key = golf_core::part::EdgeKey::null();
    let unbound = bound.edge(golf_core::geometry::edge_id(key)).err();
    assert_eq!(unbound, Some(AccessError::Unbound(Entity::Edge(key))));
    let missing = part.edge_record(key).err();
    assert_eq!(
        missing,
        Some(AccessError::Missing {
            part: part.key(),
            entity: Entity::Edge(key),
        })
    );
}

#[test]
fn a_vertex_with_no_edges_has_none_and_an_unknown_vertex_is_missing() {
    let mut operation = golf_core::part::Operation::construction().expect("a new part stream");
    let mut batch = operation.batch().expect("the operation is editable");
    let point = batch
        .add_vertex(Point3::ZERO, BASE_TOLERANCE)
        .expect("the tolerance is valid");
    own(&mut batch, golf_core::part::ShellContents::Point(point));
    let result = batch.materialize().expect("the point has valid structure");
    let point = result.vertex(point).expect("the vertex was installed");
    let (part, _) = operation.commit().expect("the point accepts");
    assert_eq!(
        part.vertex_edges(point)
            .expect("the part has the vertex")
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        Vec::new()
    );
    let unknown = golf_core::part::VertexKey::null();
    assert_eq!(
        part.vertex_edges(unknown).err(),
        Some(golf_core::geometry::AccessError::Missing {
            part: part.key(),
            entity: Entity::Vertex(unknown),
        })
    );
}

#[test]
fn a_built_cube_has_no_issues_and_two_faces_on_each_edge() {
    let (part, _) = cube();
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.vertices().count(), 8);
    assert_eq!(part.edges().count(), 12);
    assert!(part.edges().all(|(e, _)| {
        part.edge_faces(e)
            .expect("the edge belongs to the part")
            .len()
            == 2
    }));
}

#[test]
fn a_face_s_domain_is_made_when_its_batch_installs_it() {
    let (part, faces) = cube();
    let cold = part
        .snapshot()
        .expect("complete part snapshot")
        .with_empty_cache_for_test();
    let domain = part
        .face(faces[1])
        .expect("the face exists")
        .domain()
        .expect("the top's domain closes");
    assert!(Arc::ptr_eq(
        &domain,
        &cold
            .face(faces[1])
            .expect("the face exists")
            .domain()
            .expect("a copy with no cache reads the installed domain")
    ));
    let top = part.face(faces[1]).expect("the face exists");
    top.area().expect("the top's domain closes");
    assert!(Arc::ptr_eq(
        &domain,
        &top.domain().expect("a numerical read keeps the domain")
    ));
}

#[test]
fn domains_made_on_install_equal_those_computed_from_the_records() {
    let (part, faces) = cube();
    assert_eq!(part.domain_failures(&faces), vec![]);
    for &f in &faces {
        let face = part.face(f).expect("the face exists");
        let fresh = part.face_record(f).expect("the face exists").uncached();
        assert_eq!(face.area(), fresh.area());
        assert_eq!(face.bounds_local(), fresh.bounds_local());
    }
}

#[test]
fn computing_domains_ahead_gives_the_faces_that_failed() {
    let (mut part, mut faces) = cube();
    // A face on a plane bounded by a circle built on a cylinder: no pcurve on the plane can be
    // known or fitted from it.
    let cylinder = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(1.).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let round = Pcurve::new(
        Curve::Line(Line::new(TAU).expect("the length is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    let curve = SpaceCurve::on_surface(cylinder, round).expect("shallow");
    let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
    let mut batch = operation.batch().expect("the operation is editable");
    let v = batch
        .add_vertex(Point3::new(1., 0., 0.), BASE_TOLERANCE)
        .expect("the tolerance is a length");
    let e = batch
        .add_placed_edge(&curve, (Umm(0.), Umm(TAU)), [v, v], BASE_TOLERANCE)
        .expect("the vertex exists");
    let plane = Arc::new(Placed::new(
        Surface::Plane(Plane),
        golf_spaces::Rigid::IDENTITY,
    ));
    let lost = batch
        .add_placed_face(
            &plane,
            true,
            vec![vec![Coedge::new(e, false)]],
            BASE_TOLERANCE,
        )
        .expect("the loop closes");
    own(&mut batch, ShellInput::Faces(vec![lost]));
    let result = batch
        .materialize()
        .expect("the closed loop has valid structure");
    let lost = result.face(lost).expect("the face was installed");
    part = operation.commit().expect("the structural edit accepts").0;
    faces.push(lost);
    let found = part.domain_failures(&faces);
    assert_eq!(
        found.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
        vec![lost]
    );
}

#[test]
fn an_edge_on_the_face_s_own_surface_gives_its_pcurve_without_fitting() {
    let (r, h) = (2., 3.);
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut part = operation.batch().expect("the operation is editable");
    let surface = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(r).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let round = Line::new(TAU * r).expect("the length is positive");
    let circle = |v: f64| {
        let pcurve = Pcurve::new(
            Curve::Line(round),
            golf_spaces::Rigid::new(Isometry2::translation(0., v))
                .expect("finite pcurve placement"),
        );
        Arc::new(SpaceCurve::on_surface(surface.clone(), pcurve).expect("the depth is small"))
    };
    let ends = [0., h].map(|z| {
        part.add_vertex(Point3::new(r, 0., z), BASE_TOLERANCE)
            .expect("the tolerance is a length")
    });
    let range = (Umm(0.), Umm(TAU * r));
    let surface_key = part
        .add_surface(surface.geometry.clone())
        .expect("the cylinder registers");
    let edges = [0, 1].map(|i| {
        let (curve, placement) = part
            .add_placed_curve_with_surface(&circle([0., h][i]), surface_key)
            .expect("the curve uses the registered cylinder");
        part.add_edge(curve, placement, range, [ends[i]; 2], BASE_TOLERANCE)
            .expect("the vertices exist")
    });
    let coedge = |i: usize, reversed| Coedge::new(edges[i], reversed);
    let first_face = part
        .add_face(
            surface_key,
            surface.isometry,
            true,
            vec![vec![coedge(0, false)], vec![coedge(1, true)]],
            BASE_TOLERANCE,
        )
        .expect("each loop joins up");
    // The cylinder turned about its axis holds the same circles, but their pcurves are on the
    // cylinder placed as the edges place it, so the domain does not take them, and the circles
    // have no free curve to fit to.
    let turned = Isometry3::from_parts(
        golf_spaces::Vector3::ZERO,
        golf_spaces::Rotation3::from_rotation_z(0.5),
    );
    let face = part
        .add_face(
            surface_key,
            turned,
            true,
            vec![vec![coedge(0, false)], vec![coedge(1, true)]],
            BASE_TOLERANCE,
        )
        .expect("each loop joins up");
    own(&mut part, ShellInput::Faces(vec![first_face, face]));
    let installed = part.materialize().expect("the bands have valid structure");
    let first_face = installed
        .face(first_face)
        .expect("the first band was installed");
    let face = installed.face(face).expect("the turned band was installed");
    let edges = edges.map(|edge| installed.edge(edge).expect("the circle was installed"));
    let part = operation.commit().expect("the bands accept").0;
    let view = part.face(first_face).expect("the face exists");
    let domain = view.domain().expect("the band closes");
    let domain = domain.parametric().expect("the band is on a cylinder");
    assert_eq!(domain.report.fitted, 0);
    let area = view.area().expect("the band closes");
    assert!(
        (area - TAU * r * h).abs() <= INTEGRATED * TAU * r * h,
        "{area}"
    );
    assert_eq!(
        part.face(face).expect("the face exists").domain().err(),
        Some(golf_core::geometry::DomainError::NoPcurve(
            golf_core::geometry::edge_id(edges[0])
        ))
    );
    // Raising the offending edge's tolerance replaces it and the face: the error is made again, and
    // names the edge's new key.
    let mut part = part;
    let ((face, edge), _) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let target = batch.face(face)?;
            let edge = batch.edge(edges[0])?;
            batch.set_edge_tolerance(edge, 2. * BASE_TOLERANCE, false)?;
            let installed = batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>((
                installed.face(target)?,
                installed.edge(edge)?,
            ))
        })
        .expect("the tolerance edit installs");
    assert_ne!(edge, edges[0]);
    assert_eq!(
        part.face(face).expect("the face exists").domain().err(),
        Some(golf_core::geometry::DomainError::NoPcurve(
            golf_core::geometry::edge_id(edge)
        ))
    );
    // Its pcurve on the turned cylinder for the circle at height `v`, which starts half a radian
    // back round the turned cylinder, `r / 2` along its parameter.
    let on_turned = |v: f64| {
        Pcurve::new(
            Curve::Line(round),
            golf_spaces::Rigid::new(Isometry2::translation(-0.5 * r, v))
                .expect("valid test placement"),
        )
    };
    // With a pcurve on the second loop only, the domain still fails on the first loop, while the
    // second loop's coedge is measured.
    let source = part.snapshot().expect("complete part snapshot");
    let (face, _) = part
        .edit(|operation| {
            let record = source.face_record(face)?;
            let mut batch = operation.batch()?;
            let target = batch.face(face)?;
            let loops = record
                .loops()
                .iter()
                .enumerate()
                .map(|(k, row)| {
                    row.iter()
                        .map(|coedge| {
                            let coedge = batch.coedge(coedge)?;
                            Ok(match k {
                                0 => coedge,
                                _ => coedge.with_pcurve(Some(Arc::new(on_turned(h)))),
                            })
                        })
                        .collect::<Result<Vec<_>, golf_core::part::OperationError>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            batch.set_face_loops(target, loops)?;
            batch.materialize()?.face(target)
        })
        .expect("the partly repaired face installs");
    let partial = part.face(face).expect("the face exists");
    assert!(matches!(
        partial.domain(),
        Err(golf_core::geometry::DomainError::NoPcurve(_))
    ));
    let precision = partial.precision().expect("measured");
    assert_eq!(precision.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1]);
    // The circle lies on the cylinder, found through the cylinder's turn, which rounds.
    const TURNED_ROUNDING: f64 = 1e-12;
    let second = precision[1][0];
    assert!(
        second
            .curve_to_surface
            .is_some_and(|d| d <= TURNED_ROUNDING),
        "{second:?}"
    );
    assert!(
        second.pcurve_to_curve.is_some_and(|d| d <= TURNED_ROUNDING),
        "{second:?}"
    );
    drop(partial);
    // Giving each coedge its pcurve on the turned cylinder repairs the face.
    let source = part.snapshot().expect("complete part snapshot");
    let (face, _) = part
        .edit(|operation| {
            let record = source.face_record(face)?;
            let mut batch = operation.batch()?;
            let target = batch.face(face)?;
            let loops = record
                .loops()
                .iter()
                .zip([0., h])
                .map(|(row, v)| {
                    row.iter()
                        .map(|coedge| {
                            Ok(batch
                                .coedge(coedge)?
                                .with_pcurve(Some(Arc::new(on_turned(v)))))
                        })
                        .collect::<Result<Vec<_>, golf_core::part::OperationError>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            batch.set_face_loops(target, loops)?;
            batch.materialize()?.face(target)
        })
        .expect("the repaired face installs");
    let repaired = part.face(face).expect("the face exists");
    let area = repaired.area().expect("the repaired band closes");
    assert!(
        (area - TAU * r * h).abs() <= INTEGRATED * TAU * r * h,
        "{area}"
    );
}

/// How far an area integrated over a curved face may be from its closed form, relative to it.
const INTEGRATED: f64 = 1e-12;

#[test]
fn building_refuses_a_range_off_its_curve_or_past_its_period_and_a_loop_that_does_not_join() {
    use golf_core::part::OperationError;
    let (line, _) = line(corner(0), corner(1));
    let circle = Arc::new(SpaceCurve::free(
        Curve::Circle(golf_core::geometry::Circle::full(1.).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    ));
    for (curve, to, span) in [
        (line, 2., 1.),
        (circle.clone(), 3. * TAU, TAU),
        (circle.clone(), f64::INFINITY, TAU),
    ] {
        let mut operation =
            golf_core::part::Operation::construction().expect("a part stream is available");
        let mut batch = operation.batch().expect("the operation is editable");
        let vertex = batch
            .add_vertex(curve.point(Umm(0.)), BASE_TOLERANCE)
            .expect("the point is finite");
        assert_eq!(
            batch
                .add_placed_edge(&curve, (Umm(0.), Umm(to)), [vertex; 2], BASE_TOLERANCE)
                .map(|_| ()),
            Err(OperationError::Record(PartError::Geometry(
                GeometryError::ParameterRange { from: 0., to, span }
            )))
        );
        drop(batch);
        assert_eq!(
            operation.commit().err(),
            Some(OperationError::Record(PartError::Geometry(
                GeometryError::ParameterRange { from: 0., to, span }
            )))
        );
    }
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut batch = operation.batch().expect("the operation is editable");
    let vertex = batch
        .add_vertex(Point3::X, BASE_TOLERANCE)
        .expect("the tolerance is a length");
    let edge = batch
        .add_placed_edge(
            &circle,
            (Umm(-1.), Umm(TAU - 1.)),
            [vertex; 2],
            BASE_TOLERANCE,
        )
        .expect("a periodic range may start below zero");
    own(&mut batch, ShellInput::Wire(vec![edge]));
    batch
        .materialize()
        .expect("the periodic edge has valid structure");
    operation.commit().expect("the periodic edge accepts");

    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut batch = operation.batch().expect("the operation is editable");
    let [a, b, c] = [0, 1, 3].map(|index| {
        batch
            .add_vertex(corner(index), BASE_TOLERANCE)
            .expect("a finite corner")
    });
    let ab = common::line(corner(0), corner(1));
    let bc = common::line(corner(1), corner(3));
    let ab = batch
        .add_placed_edge(&ab.0, ab.1, [a, b], BASE_TOLERANCE)
        .expect("the edge joins its corners");
    let bc = batch
        .add_placed_edge(&bc.0, bc.1, [b, c], BASE_TOLERANCE)
        .expect("the edge joins its corners");
    let surface = Arc::new(Placed::new(
        Surface::Plane(Plane),
        golf_spaces::Rigid::IDENTITY,
    ));
    let loops = vec![
        vec![ab, bc]
            .into_iter()
            .map(|edge| Coedge::new(edge, false))
            .collect(),
    ];
    assert_eq!(
        batch
            .add_placed_face(&surface, true, loops, BASE_TOLERANCE)
            .map(|_| ()),
        Err(OperationError::Record(PartError::Unjoined {
            r#loop: 0,
            after: 1
        }))
    );
    drop(batch);
    assert_eq!(
        operation.commit().err(),
        Some(OperationError::Record(PartError::Unjoined {
            r#loop: 0,
            after: 1
        }))
    );
}

#[test]
fn building_refuses_tolerances_that_are_not_lengths_and_loops_of_no_coedges() {
    for tolerance in [f64::NAN, f64::INFINITY, -1.] {
        for kind in 0..3 {
            let mut operation =
                golf_core::part::Operation::construction().expect("a part stream is available");
            let mut batch = operation.batch().expect("the operation is editable");
            let result = match kind {
                0 => batch.add_vertex(Point3::ZERO, tolerance).map(|_| ()),
                1 => {
                    let a = batch
                        .add_vertex(Point3::ZERO, BASE_TOLERANCE)
                        .expect("finite corner");
                    let b = batch
                        .add_vertex(Point3::X, BASE_TOLERANCE)
                        .expect("finite corner");
                    let (curve, range) = line(Point3::ZERO, Point3::X);
                    batch
                        .add_placed_edge(&curve, range, [a, b], tolerance)
                        .map(|_| ())
                }
                _ => {
                    let surface = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
                    batch
                        .add_placed_face(&surface, true, Vec::new(), tolerance)
                        .map(|_| ())
                }
            };
            assert!(matches!(
                result,
                Err(golf_core::part::OperationError::Record(
                    PartError::Tolerance(_)
                ))
            ));
            drop(batch);
            let error = operation
                .commit()
                .expect_err("the invalid tolerance prevents acceptance");
            let OperationError::Record(PartError::Tolerance(actual)) = error else {
                panic!("expected the submitted tolerance error, got {error:?}");
            };
            assert_eq!(actual.to_bits(), tolerance.to_bits());
        }
    }
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut batch = operation.batch().expect("the operation is editable");
    let surface = Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY);
    assert_eq!(
        batch
            .add_placed_face(&surface, true, vec![Vec::new()], BASE_TOLERANCE)
            .map(|_| ()),
        Err(golf_core::part::OperationError::Record(
            PartError::EmptyLoop { r#loop: 0 }
        ))
    );
    drop(batch);
    assert_eq!(
        operation.commit().err(),
        Some(OperationError::Record(PartError::EmptyLoop { r#loop: 0 }))
    );
}

#[test]
fn a_part_of_no_volume_has_no_centre() {
    let mass = Part::new()
        .expect("a part stream is available")
        .mass_properties()
        .expect("a part with no faces measures");
    assert_eq!((mass.volume, mass.area, mass.centre), (0., 0., None));
}

#[test]
fn validating_finds_a_vertex_off_its_edge() {
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut part = operation.batch().expect("the operation is editable");
    let a = part
        .add_vertex(corner(0), BASE_TOLERANCE)
        .expect("the tolerance is a length");
    let b = part
        .add_vertex(Point3::new(1., 1e-3, 0.), BASE_TOLERANCE)
        .expect("the tolerance is a length");
    let (curve, range) = line(corner(0), corner(1));
    let e = part
        .add_placed_edge(&curve, range, [a, b], BASE_TOLERANCE)
        .expect("the vertices exist");
    own(&mut part, ShellInput::Wire(vec![e]));
    let result = part.materialize().expect("the edge has valid structure");
    let e = result.edge(e).expect("the edge was installed");
    let part = operation
        .commit()
        .expect("the structural fixture accepts")
        .0;
    let off = part
        .validate()
        .into_iter()
        .filter(|i| matches!(i, Issue::VertexOff { .. }))
        .collect::<Vec<_>>();
    assert_eq!(
        off,
        vec![Issue::VertexOff {
            edge: e,
            end: 1,
            distance: 1e-3,
            allowed: 2. * BASE_TOLERANCE,
        }]
    );
}

#[test]
fn a_copy_of_a_part_keeps_its_id_and_keys() {
    let (part, faces) = cube();
    let copy = part.snapshot().expect("complete part snapshot");
    assert_eq!(copy.key(), part.key());
    assert!(faces.iter().all(|&f| copy.face(f).is_ok()));
    assert_ne!(
        Part::new().expect("a part stream is available").key(),
        part.key()
    );
}

#[test]
fn removing_a_leaf_retires_its_key_permanently() -> Result<(), golf_core::part::AssemblyError> {
    let (part, _) = cube();
    let body = part.bodies().next().expect("cube body").0;
    let mut assembly = Assembly::new();
    let leaf = golf_core::part::PlacedBody {
        part: assembly.store_part(part.into())?,
        owner: golf_core::part::Owner::Body(body),
        name: "cube".into(),
        colour: None,
        placement: golf_spaces::typed::Isometry::identity(),
    };
    let root = assembly.root_key();
    let sibling = assembly.place_body(root, leaf.clone())?;
    let old = assembly.place_body(root, leaf.clone())?;
    let before = assembly.clone();
    assembly.remove_leaf(old)?;
    assert_eq!(
        assembly.remove_leaf(old),
        Err(golf_core::part::AssemblyError::Leaf(old))
    );
    assert_eq!(assembly.split_replacements(old), Some([].as_slice()));
    assert_eq!(
        assembly.assembly_node(root)?.children(),
        [golf_core::part::Child::Leaf(sibling)]
    );
    let new = assembly.place_body(root, leaf)?;
    assert!(new.index() > old.index());
    assert!(before.placed_body(old).is_ok());
    assert_eq!(
        assembly.leaf_steps_since(&before),
        Some(
            [
                golf_core::part::LeafStep {
                    created: vec![],
                    retired: Some((old, vec![]))
                },
                golf_core::part::LeafStep {
                    created: vec![new],
                    retired: None
                },
            ]
            .as_slice()
        )
    );
    Ok(())
}

#[test]
fn instances_of_one_part_share_it_until_one_is_made_unique() {
    let (part, _) = cube();
    let mut assembly = Assembly::new();
    let body = part.bodies().next().expect("box body").0;
    let original = assembly.store_part(part.into()).expect("complete box");
    let group = assembly
        .add_node(
            assembly.root_key(),
            "group".into(),
            golf_spaces::typed::Isometry::translation_by(0., 0., 5.)
                .expect("finite fixture placement"),
            None,
        )
        .expect("group");
    let leaves = [0., 2.].map(|x| {
        assembly
            .place_body(
                group,
                golf_core::part::PlacedBody {
                    part: original,
                    owner: golf_core::part::Owner::Body(body),
                    name: "cube".into(),
                    colour: None,
                    placement: golf_spaces::typed::Isometry::translation_by(x, 0., 0.)
                        .expect("finite fixture placement"),
                },
            )
            .expect("placed cube")
    });
    let instances = assembly.body_instances();
    assert_eq!(instances.len(), 2);
    assert_eq!(
        instances[1].placement.translation().raw(),
        golf_spaces::Vector3::new(2., 0., 5.)
    );
    let unique = assembly.make_unique(leaves[1]).expect("independent stream");
    assert_eq!(
        leaves.map(|id| assembly.placed_body(id).expect("leaf").part),
        [original, unique]
    );
    assert_ne!(original.stream(), unique.stream());
}

#[test]
fn records_name_the_face_of_each_pcurve_fitted_before_any_numerical_read() {
    let (part, faces) = common::cube();
    let records = part.records();
    assert_eq!(
        records.iter().map(|(e, _)| *e).collect::<Vec<_>>(),
        faces
            .iter()
            .map(|&f| golf_core::part::Entity::Face(f))
            .collect::<Vec<_>>()
    );
    // One event for each pcurve the face's domain fitted.
    for (entity, record) in &records {
        let golf_core::part::Entity::Face(f) = *entity else {
            panic!("only faces have records: {entity:?}");
        };
        let view = part.face(f).expect("the face exists");
        let domain = view.domain().expect("the face's domain closes");
        let fitted = domain.parametric().map(|d| d.report.fitted);
        assert_eq!(Some(record.events().count()), fitted);
    }
    // Read again, the kept domain gives the same record.
    assert_eq!(part.records(), records);
}

/// How near a measure of a plane bounded by lines must be to its closed form: rounding only.
const ROUNDING: f64 = 1e-14;

#[test]
fn a_point_inside_each_face_of_a_cube_is_on_its_side_and_inside_its_edges() {
    let (part, faces) = cube();
    for f in faces {
        let view = part.face(f).expect("the face exists");
        let (uv, p) = view
            .point_inside_local()
            .expect("the face has a point inside");
        let surface = view.surface_local();
        assert!((surface.isometry * surface.geometry.point(uv) - p).length() <= ROUNDING);
        // On one side of the unit cube, and inside it along the other two axes.
        let on = (0..3)
            .filter(|&k| p[k].abs() <= ROUNDING || (p[k] - 1.).abs() <= ROUNDING)
            .collect::<Vec<_>>();
        assert_eq!(on.len(), 1, "{p:?}");
        assert!(
            (0..3).all(|k| on.contains(&k) || (p[k] > 0. && p[k] < 1.)),
            "{p:?}"
        );
    }
}

#[test]
fn a_cube_s_faces_are_flat_turn_about_no_axis_and_span_their_sides() {
    let (part, faces) = cube();
    let mut heights = faces
        .iter()
        .map(|&f| {
            let view = part.face(f).expect("the face exists");
            assert_eq!(
                view.curvature(),
                Ok(Some(golf_core::geometry::Curvature::Flat))
            );
            assert_eq!(view.angular_range(), Ok(None));
            view.extent_along_local(golf_spaces::Vector3::Z)
                .expect("the face has a domain")
                .expect("the face has loops")
        })
        .collect::<Vec<_>>();
    heights.sort_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
    // The bottom, the four sides from bottom to top, and the top.
    let expected = [(0., 0.), (0., 1.), (0., 1.), (0., 1.), (0., 1.), (1., 1.)];
    assert!(
        heights
            .iter()
            .zip(expected)
            .all(|(&(lo, hi), (a, b))| (lo - a).abs() <= ROUNDING && (hi - b).abs() <= ROUNDING),
        "{heights:?}"
    );
}

#[test]
fn a_cube_s_faces_measure_to_their_closed_form_and_keep_it() {
    let (part, faces) = cube();
    let centres = faces
        .iter()
        .map(|&f| {
            let view = part.face(f).expect("the face exists");
            let measure = view.measure_local().expect("the face has a domain");
            assert!(measure.converged);
            assert!((measure.area - 1.).abs() <= ROUNDING);
            assert_eq!(
                view.measure_local().as_ref(),
                Ok(&measure),
                "a second read gives the kept value"
            );
            measure.centre().expect("a side has area")
        })
        .collect::<Vec<_>>();
    // One face on each side of the unit cube, each centred on its side.
    let mut expected = (0..3)
        .flat_map(|axis| {
            [0., 1.].map(|side| {
                let mut c = Point3::new(0.5, 0.5, 0.5);
                c[axis] = side;
                c
            })
        })
        .collect::<Vec<_>>();
    for c in centres {
        let found = expected
            .iter()
            .position(|e| (e - c).length() <= ROUNDING)
            .expect("each centre is a side's");
        expected.remove(found);
    }
    let mass = part.mass_properties().expect("every face has a domain");
    assert!((mass.volume - 1.).abs() <= ROUNDING);
    assert!((mass.area - 6.).abs() <= ROUNDING);
    let centre = mass.centre.expect("the volume is not zero");
    assert!((centre - Point3::new(0.5, 0.5, 0.5)).length() <= ROUNDING);
}

/// How many times [`steep`] waves along itself: more than the most halvings of the boundary's
/// pieces can follow.
const STEEP_WAVES: f64 = 8192.;

/// A pcurve from `(1, 0)` to `(1, 1)` along the line `x = 1`, at a rate that waves between a half
/// and one and a half [`STEEP_WAVES`] times.
fn steep() -> Pcurve {
    let omega = TAU * STEEP_WAVES;
    let wave = golf_core::geometry::Sinusoid::new(
        Vector2::Y,
        Vector2::ZERO,
        Vector2::new(0., 0.5 / omega),
        omega,
        1.,
    )
    .expect("a wave along a line");
    Pcurve::new(
        Curve::Sinusoid(wave),
        golf_spaces::Rigid::new(Isometry2::translation(1., 0.)).expect("a finite placement"),
    )
}

#[test]
fn mass_properties_say_whether_every_face_s_integrals_agreed() {
    let (mut part, faces) = cube();
    let measured = |part: &Part| part.mass_properties().expect("every face has a domain");
    assert!(measured(&part).converged);
    // The top's side from corner 5 to corner 7 runs from (1, 0) to (1, 1) in its plane's
    // parameters; along `steep` its rate waves too fast for halving to bring the errors within
    // the agreement.
    let steep = steep();
    assert_eq!(steep.point(Umm(0.)).0, golf_spaces::Point2::new(1., 0.));
    // The side ends where the top's next side starts, up to rounding of the wave's phase.
    let end = steep.point(Umm(1.)).0;
    assert!(
        (end - golf_spaces::Point2::new(1., 1.)).length() <= f64::EPSILON,
        "{end:?}"
    );
    let top = faces[1];
    let mut loops = part.face(top).expect("the top exists").key_loops();
    loops[0][1].pcurve = Some(Arc::new(steep));
    part = {
        let mut target = part;
        target
            .edit(|operation| {
                let mut batch = operation.batch()?;
                let loops = common::bind_loops(&mut batch, loops)?;
                let face = batch.face(top)?;
                batch.set_face_loops(face, loops)?;
                batch.materialize()?;
                Ok::<_, golf_core::part::OperationError>(())
            })
            .expect("the pcurve edit accepts");
        target
    };
    let mass = measured(&part);
    assert!(!mass.converged, "{mass:?}");
    // Not converged because the errors stayed large, not because a value overflowed.
    let finite = [mass.volume, mass.volume_error, mass.area]
        .into_iter()
        .chain(mass.centre.into_iter().flat_map(|c| c.to_array()))
        .all(f64::is_finite);
    assert!(finite, "{mass:?}");
}

#[test]
fn a_face_keeps_its_tightest_measure_and_measures_again_for_a_tighter_one() {
    const LOOSE: f64 = 1e-3;
    let (part, faces) = cube();
    let view = part.face(faces[0]).expect("the face exists");
    let agreement = |m: Result<golf_core::geometry::FaceMeasure, _>| {
        m.expect("the face has a domain").agreement
    };
    assert_eq!(agreement(view.measure_to_local(LOOSE)), LOOSE);
    assert_eq!(
        agreement(view.measure_local()),
        golf_core::geometry::MEASURE_AGREEMENT
    );
    assert_eq!(
        agreement(view.measure_to_local(LOOSE)),
        golf_core::geometry::MEASURE_AGREEMENT,
        "the tighter measure is kept and given for a looser agreement"
    );
}

/// The hierarchy of each edge's curve, in key order.
fn hierarchies(
    part: &Part,
) -> Vec<*const golf_core::geometry::CurveHierarchy<golf_spaces::Vector3>> {
    part.edges()
        .map(|(_, rec)| match rec.curve_local() {
            golf_core::geometry::SpaceCurveRef::Free(placed) => match placed.as_geometry() {
                Curve::Nurbs(c) => std::ptr::from_ref(c.hierarchy()),
                Curve::Polyline(c) => std::ptr::from_ref(c.hierarchy()),
                other => panic!("the test builds no {other:?}"),
            },
            golf_core::geometry::SpaceCurveRef::OnSurface { .. } => {
                panic!("the test builds no curve on a surface")
            }
        })
        .collect()
}

#[test]
fn an_edge_on_a_surface_with_no_closed_form_has_an_estimated_box_that_holds_it() {
    /// How far outside its box a point of the edge may be, by rounding.
    const BOX_ROUNDING: f64 = 1e-12;
    let sphere = Arc::new(Placed::new(
        Surface::Sphere(golf_core::geometry::Sphere::new(2.).expect("the radius is positive")),
        golf_spaces::Rigid::new(Isometry3::translation(1., -2., 0.5)).expect("finite placement"),
    ));
    let cylinder = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(1.).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let pcurve = |from: [f64; 2], to: [f64; 2]| {
        let (line, isometry) = Line::between(
            &golf_spaces::Point2::new(from[0], from[1]),
            &golf_spaces::Point2::new(to[0], to[1]),
        )
        .expect("the ends are apart");
        Pcurve::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        )
    };
    // Across a sphere's parameters, which has no closed form, and round a cylinder's axis, which is
    // a circle.
    let cases = [
        (sphere, pcurve([0.1, 0.2], [1., 0.9]), false),
        (cylinder, pcurve([0., 0.5], [2., 0.5]), true),
    ];
    for (surface, pcurve, proven) in cases {
        let mut operation =
            golf_core::part::Operation::construction().expect("a part stream is available");
        let mut batch = operation.batch().expect("the operation is editable");
        let curve = Arc::new(SpaceCurve::on_surface(surface, pcurve).expect("shallow"));
        let span = curve.span();
        let mut vertex = |u: f64| {
            batch
                .add_vertex(curve.point(Umm(u)), BASE_TOLERANCE)
                .expect("a vertex")
        };
        let ends = [vertex(0.), vertex(span)];
        let e = batch
            .add_placed_edge(&curve, (Umm(0.), Umm(span)), ends, BASE_TOLERANCE)
            .expect("the range is on the curve");
        own(&mut batch, ShellInput::Wire(vec![e]));
        let result = batch.materialize().expect("the edge has valid structure");
        let e = result.edge(e).expect("the edge was installed");
        let part = operation.commit().expect("the edge accepts").0;
        let bounds = part
            .edge(e)
            .expect("the edge exists")
            .bounds_local()
            .expect("the context is valid")
            .expect("the edge has a box");
        assert_eq!(bounds.proven, proven, "{curve:?}");
        for k in 0..=64 {
            let p = curve.point(Umm(span * f64::from(k) / 64.));
            assert!(
                bounds.aabb.distance_squared(&p).sqrt() <= BOX_ROUNDING,
                "{p:?} is outside {:?}",
                bounds.aabb
            );
        }
    }
}

#[test]
fn a_part_moved_a_hundred_times_shares_each_curve_s_hierarchy_and_boxes_its_edges() {
    /// How far outside its box a point of an edge may be, by rounding in a hundred moves.
    const MOVED_ROUNDING: f64 = 1e-12;
    let points = (0..=8)
        .map(|k| {
            let t = f64::from(k) / 8.;
            (t, Point3::new(t, t * t, golf_spaces::real::sin(3. * t)))
        })
        .collect::<Vec<_>>();
    let (nurbs, place) =
        golf_core::geometry::NurbsCurve::fit_and_standardised(&[0., 0.5, 1.], &points)
            .expect("the points fix both spans");
    let nurbs = Arc::new(SpaceCurve::free(
        nurbs.into(),
        golf_spaces::Rigid::new(place).expect("finite placement"),
    ));
    let corners = vec![
        Point3::new(0., 0., 0.),
        Point3::new(2., 0., 1.),
        Point3::new(2., 3., 1.),
    ];
    let length = corners.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    let polyline =
        Curve::Polyline(golf_core::geometry::Polyline::new(corners.clone()).expect("corners"));
    let polyline = Arc::new(SpaceCurve::free(polyline, golf_spaces::Rigid::IDENTITY));
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut part = operation.batch().expect("the operation is editable");
    let mut vertex = |p: Point3| part.add_vertex(p, BASE_TOLERANCE).expect("a vertex");
    let ends = [vertex(nurbs.point(Umm(0.))), vertex(nurbs.point(Umm(1.)))];
    let corner_ends = [vertex(corners[0]), vertex(corners[2])];
    let e = part
        .add_placed_edge(&nurbs, (Umm(0.), Umm(1.)), ends, BASE_TOLERANCE)
        .expect("the range is on the curve");
    let other = part
        .add_placed_edge(
            &polyline,
            (Umm(0.), Umm(length)),
            corner_ends,
            BASE_TOLERANCE,
        )
        .expect("the range is on the polyline");
    own(&mut part, ShellInput::Wire(vec![e]));
    own(&mut part, ShellInput::Wire(vec![other]));
    let result = part.materialize().expect("the curves have valid structure");
    let e = result.edge(e).expect("the spline edge was installed");
    let part = operation.part().expect("the candidate can be queried");
    // The box made before the split is the whole edge's.
    let whole = part
        .edge(e)
        .expect("the edge exists")
        .bounds_local()
        .expect("the context is valid")
        .expect("the edge has a box");
    let split = operation
        .split_edge(e, Umm(0.25))
        .expect("the split lies inside the edge");
    let e = split.before;
    let part = operation.commit().expect("the split accepts").0;
    // After it, each edge's box is made again for its own range.
    for (key, rec) in part.edges() {
        let (from, to) = rec.range();
        let fresh =
            golf_core::geometry::meet::Ranged::new(&rec.curve_local(), (from.0, to.0)).aabb();
        let bounds = part
            .edge(key)
            .expect("the edge binds")
            .bounds_local()
            .expect("the context is valid")
            .expect("the edge has a box");
        assert_eq!(Some(bounds.aabb), fresh);
        assert!(bounds.proven);
    }
    let shortened = part
        .edge(e)
        .expect("the edge exists")
        .bounds_local()
        .expect("the context is valid");
    assert_ne!(shortened, Some(whole));
    let built = hierarchies(&part);
    assert_eq!(built.len(), 3);
    assert_eq!(built[0], built[2], "the split edges share their curve");

    let step = Isometry3::from_parts(
        golf_spaces::Vector3::new(0.3, -0.2, 0.1),
        golf_spaces::Rotation3::from_rotation_x(0.4),
    );
    let moved = (0..100).fold(part, |mut moved, _| {
        moved
            .edit(|op| op.move_by(&step))
            .expect("the fixture movement is rigid");
        assert!(moved.edges().all(|(key, _)| {
            moved
                .edge(key)
                .expect("the edge binds")
                .bounds_local()
                .expect("the context is valid")
                .is_some()
        }));
        assert_eq!(hierarchies(&moved), built);
        moved
    });
    // The boxes are the moved curves': each holds its curve's points over its range.
    for (key, rec) in moved.edges() {
        let (from, to) = rec.range();
        let aabb = moved
            .edge(key)
            .expect("the edge binds")
            .bounds_local()
            .expect("the context is valid")
            .expect("the edge has a box")
            .aabb;
        for k in 0..=16 {
            let p = rec
                .curve_local()
                .point(Umm(from.0 + (to.0 - from.0) * f64::from(k) / 16.));
            assert!(
                aabb.distance_squared(&p).sqrt() <= MOVED_ROUNDING,
                "{p:?} is outside {aabb:?}"
            );
        }
    }
}

#[test]
fn opposite_trim_strips_leave_the_volume_and_contribute_to_its_error() {
    let strip = BASE_TOLERANCE / 2.;
    let (cube, _) = common::cubes(&[(Point3::ZERO, 0.)], strip);
    let m = cube.mass_properties().expect("six trimmed faces");
    // Each cap's pcurves lie strip * sin(pi*x) inside its edges; the cap is measured out to the
    // edges, as the sides that share them are, so the cube is whole.
    assert!(
        (m.volume - 1.).abs() <= golf_spaces::rounding::of(1.),
        "{m:?}"
    );
    // The strips' share of the volume, which the cube would lack without them, is in its error,
    // to within four times.
    let strips = 2. * strip / (3. * std::f64::consts::PI);
    assert!(
        strips <= m.volume_error && m.volume_error <= 4. * strips,
        "{m:?}"
    );
}

#[test]
fn separated_solid_volumes_add_about_their_own_centres() {
    let placements = [(Point3::ZERO, BASE_TOLERANCE / 2.), (Point3::Y * 1e6, 0.)];
    let (both, _) = common::cubes(&placements, 0.);
    let [a, b] = placements.map(|p| common::cubes(&[p], 0.).0.mass_properties().expect("cube"));
    let combined = both.mass_properties().expect("two solids");
    let sum = a.volume + b.volume;
    assert!((combined.volume - sum).abs() <= golf_spaces::rounding::of(sum));
    let centre = (a.centre.expect("cube") * a.volume + b.centre.expect("cube") * b.volume) / sum;
    assert!(
        combined.centre.expect("both cubes").distance(centre)
            <= golf_spaces::rounding::of(centre.length())
    );
}

#[test]
fn placement_preserves_volume_when_the_top_trim_misses_its_edges() {
    let (mut part, _) = common::cube_with_top_slope(BASE_TOLERANCE / 2.);
    let before = part
        .mass_properties()
        .expect("the cube has six face domains");
    let shift = Isometry3::translation(0., 1024., 0.);
    part.edit(|op| op.move_by(&shift))
        .expect("rigid translation");
    let after = part
        .mass_properties()
        .expect("the moved cube has six domains");
    assert!(
        (after.volume - before.volume).abs() <= before.volume_error + after.volume_error,
        "{before:?} {after:?}"
    );
    assert!((after.volume - before.volume).abs() <= golf_spaces::rounding::over(6, 1024.));
    for m in [before, after] {
        assert!(m.volume_error.is_finite() && (m.volume - 1.).abs() <= m.volume_error);
    }
    let centre = before.centre.expect("positive volume");
    assert!(
        (after.centre.expect("positive volume") - shift * centre).length()
            <= golf_spaces::rounding::of((shift * centre).abs().max_element())
    );
}

#[test]
fn a_moved_part_maps_its_keys_keeps_domains_and_measures_where_it_is_moved_to() {
    let (part, faces) = cube();
    let live_part = part;
    let part = live_part.snapshot().expect("complete part snapshot");
    let before = part.mass_properties().expect("every face has a domain");
    let mut moved = live_part;
    let (_, changes) = moved
        .edit(|op| op.move_by(&Isometry3::translation(4., -2., 3.)))
        .expect("the movement is rigid");
    assert_ne!(moved.key(), part.key());
    let domain = |b: &Part, f| {
        b.face(f)
            .expect("the face exists")
            .domain()
            .expect("the face has a domain")
    };
    assert!(faces.iter().all(|&f| {
        Arc::ptr_eq(
            &domain(&part, f),
            &domain(
                &moved,
                changes
                    .face(f)
                    .expect("the map is valid")
                    .expect("the face remains"),
            ),
        )
    }));
    assert_eq!(moved.validate(), vec![]);
    let after = moved.mass_properties().expect("every face has a domain");
    assert!((after.volume - before.volume).abs() <= ROUNDING);
    assert!((after.area - before.area).abs() <= ROUNDING);
    assert!(
        (after.centre.expect("the volume is not zero") - Point3::new(4.5, -1.5, 3.5)).length()
            <= ROUNDING
    );
    assert_eq!(part.mass_properties().map(|m| m.centre), Ok(before.centre));
    let f = faces[0];
    let shift = golf_spaces::Vector3::new(4., -2., 3.);
    let centre = |b: &Part, f| {
        b.face(f)
            .expect("the face exists")
            .centre()
            .expect("the face measures")
            .raw()
    };
    let (a, b) = (
        centre(&part, f),
        centre(
            &moved,
            changes
                .face(f)
                .expect("the map is valid")
                .expect("the face remains"),
        ),
    );
    assert!((b - (a + shift)).length() <= ROUNDING);
}

#[test]
fn a_restored_snapshot_keeps_its_original_measures_after_other_versions_change() {
    for vertex in [false, true] {
        let (mut part, faces) = cube();
        let before = faces
            .iter()
            .map(|&f| part.face(f).expect("the face exists").measure_local())
            .collect::<Vec<_>>();
        let entity = match vertex {
            true => golf_core::part::Entity::Vertex(part.vertices().next().expect("a vertex").0),
            false => golf_core::part::Entity::Edge(part.edges().next().expect("an edge").0),
        };
        let affected = match entity {
            golf_core::part::Entity::Vertex(v) => part
                .vertex_edges(v)
                .expect("the vertex belongs to the part")
                .iter()
                .flat_map(|&e| {
                    part.edge_faces(e)
                        .expect("the edge belongs to the part")
                        .iter()
                        .copied()
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            golf_core::part::Entity::Edge(e) => part
                .edge_faces(e)
                .expect("the edge belongs to the part")
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };

        let mark = part.snapshot().expect("complete part snapshot");
        let kept = affected
            .iter()
            .map(|&f| {
                mark.face(f)
                    .expect("the face exists")
                    .domain()
                    .expect("the face has a domain")
            })
            .collect::<Vec<_>>();
        let mut next = part;
        let (_, changes) = next
            .edit(|operation| {
                let mut batch = operation.batch()?;
                match entity {
                    golf_core::part::Entity::Vertex(key) => {
                        let vertex = batch.vertex(key)?;
                        batch.raise_vertex_tolerance(vertex, 1e-3, golf_core::part::Reason::Fit)?;
                    }
                    golf_core::part::Entity::Edge(key) => {
                        let edge = batch.edge(key)?;
                        batch.raise_edge_tolerance(edge, 1e-3, golf_core::part::Reason::Fit)?;
                    }
                    _ => unreachable!("the fixture selected a vertex or edge"),
                }
                batch.materialize()?;
                Ok::<_, golf_core::part::OperationError>(())
            })
            .expect("the tolerance edit accepts");
        part = next;
        for &f in &affected {
            let view = part
                .face(
                    changes
                        .face(f)
                        .expect("the map is valid")
                        .expect("the face remains"),
                )
                .expect("the face exists");
            view.measure_local().expect("the face has a domain");
        }
        part = mark.snapshot().expect("complete part snapshot");
        assert!(affected.iter().zip(&kept).all(|(&f, kept)| {
            Arc::ptr_eq(
                kept,
                &part
                    .face(f)
                    .expect("the face exists")
                    .domain()
                    .expect("the restored face keeps its domain"),
            )
        }));
        let after = faces
            .iter()
            .map(|&f| part.face(f).expect("the face exists").measure_local())
            .collect::<Vec<_>>();
        assert_eq!(after, before);
    }
}

#[test]
fn a_face_s_kept_box_follows_moves_and_edits_to_its_loops() {
    let (mut part, faces) = cube();
    let mut top = faces[1];
    let bounds = |b: &Part, top| {
        let view = b.face(top).expect("the top exists");
        let bounds = view.bounds_local();
        if let Ok(golf_core::part::FaceDomain::Parametric(domain)) = view.domain().as_deref() {
            let surface = view.surface_local();
            assert_eq!(
                bounds,
                Ok(golf_core::geometry::face_bounds(
                    surface.geometry,
                    surface.isometry,
                    &domain.domain,
                ))
            );
        }
        view.bounds().map(|b| b.raw())
    };
    let tight = |b: &Part, top| {
        b.face(top)
            .expect("the top exists")
            .tight_bounds()
            .map(|b| b.raw())
    };
    let before = bounds(&part, top).expect("the top has a domain");
    let tight_before = tight(&part, top).expect("the top has a domain");
    assert_eq!(
        bounds(&part, top),
        Ok(before),
        "a second read gives the kept box"
    );
    let shift = golf_spaces::Vector3::new(4., -2., 3.);
    let mut moved = part.fork().expect("the movement edits an explicit fork").0;
    let (_, changes) = moved
        .edit(|op| op.move_by(&Isometry3::translation(shift.x, shift.y, shift.z)))
        .expect("the movement is rigid");
    let after = bounds(
        &moved,
        changes
            .face(top)
            .expect("the map is valid")
            .expect("the face remains"),
    )
    .expect("the moved top has a domain");
    assert!((after.min - (before.min + shift)).length() <= ROUNDING);
    assert!((after.max - (before.max + shift)).length() <= ROUNDING);
    let tight_after = tight(
        &moved,
        changes
            .face(top)
            .expect("the map is valid")
            .expect("the face remains"),
    )
    .expect("the moved top has a domain");
    assert!((tight_after.min - (tight_before.min + shift)).length() <= ROUNDING);
    let edges = part
        .face(top)
        .expect("the top exists")
        .edges()
        .expect("current face edges")
        .to_vec();
    assert_eq!(edges.len(), 4);
    let loops = part.face(top).expect("the top exists").key_loops();
    let mut accepted = part;
    let (_, changes) = accepted
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(top)?;
            batch.set_face_loops(face, Vec::new())?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("a face without loops remains structurally valid");
    top = changes
        .face(top)
        .expect("the map is valid")
        .expect("the face remains");
    part = accepted;
    assert_eq!(
        bounds(&part, top),
        Err(golf_core::geometry::DomainError::NoOuterLoop)
    );
    assert_eq!(
        part.face(top)
            .expect("the top exists")
            .edges()
            .expect("current face edges")
            .as_slice(),
        &[] as &[golf_core::part::EdgeKey]
    );
    let mut accepted = part;
    let (_, changes) = accepted
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let loops = common::bind_loops(&mut batch, loops)?;
            let face = batch.face(top)?;
            batch.set_face_loops(face, loops)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the loops close again");
    top = changes
        .face(top)
        .expect("the map is valid")
        .expect("the face remains");
    part = accepted;
    assert_eq!(bounds(&part, top), Ok(before));
    assert_eq!(tight(&part, top), Ok(tight_before));
    assert_eq!(
        part.face(top)
            .expect("the top exists")
            .edges()
            .expect("current face edges")
            .as_slice(),
        &edges[..]
    );
}

#[test]
fn releasing_edge_points_drops_those_of_the_faces_edges() {
    let (mut part, faces) = cube();
    common::warm(&part, &faces);
    assert!(faces.iter().all(|&f| part.holds(Level::EdgePoints, f)));
    let edge = part
        .face(faces[0])
        .expect("the bottom exists")
        .edges()
        .expect("current face edges")[0];
    let cached = part.edge(edge).expect("the edge binds");
    let expected = cached.bounds_local().expect("the context is valid");
    part.release_bounds();
    assert_eq!(
        part.edge(edge).expect("the retained edge").holds_bounds(),
        Ok(true)
    );
    part.release(golf_core::part::Level::EdgePoints, &faces[..1])
        .expect("idle cache maintenance succeeds");
    let cached = part.edge(edge).expect("the current edge binds");
    assert_eq!(cached.holds_bounds(), Ok(true));
    assert_eq!(cached.bounds_local(), Ok(expected));
    let bottom = part
        .face(faces[0])
        .expect("the bottom exists")
        .edges()
        .expect("current face edges")
        .to_vec();
    for (e, _) in part.edges() {
        assert_eq!(
            part.edge_plans(e)
                .expect("the edge exists")
                .kept()
                .map(|kept| !kept.is_empty())
                .expect("valid context"),
            !bottom.contains(&e)
        );
    }
    assert!(!part.holds(Level::EdgePoints, faces[0]));
    // The top shares no edge with the bottom.
    assert!(part.holds(Level::EdgePoints, faces[1]));
}

#[test]
fn replacing_a_part_changes_every_instance_of_it() {
    let (part, faces) = cube();

    let mut assembly = Assembly::new();
    let colour = |red| golf_core::part::Colour {
        red,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let mut part = part;
    let body = part.bodies().next().expect("box body").0;
    let key = assembly
        .store_part(part.snapshot().expect("complete box").into())
        .expect("store");
    for _ in 0..2 {
        assembly
            .place_body(
                assembly.root_key(),
                golf_core::part::PlacedBody {
                    part: key,
                    owner: golf_core::part::Owner::Body(body),
                    name: "cube".into(),
                    colour: None,
                    placement: golf_spaces::typed::Isometry::identity(),
                },
            )
            .expect("placed cube");
    }
    let (_, changes) = part
        .edit(|op| {
            let mut b = op.batch()?;
            b.set_colour(Some(colour(1.)))?;
            b.materialize()
        })
        .expect("set colour");
    assembly
        .replace_part(key, part.into(), &changes)
        .expect("replace both instances");
    for instance in assembly.body_instances() {
        assert_eq!(
            assembly
                .instance_face_colour(&instance, faces[0])
                .expect("face colour"),
            Some(colour(1.))
        );
    }
}

#[test]
fn edge_lengths_and_outward_face_normals_are_in_the_part_frame() {
    const ROUNDING: f64 = 1e-12;
    let (part, faces) = cube();
    for (_, edge) in part.edges() {
        assert!((edge.length() - 1.).abs() <= ROUNDING, "{}", edge.length());
    }
    let centre = Point3::splat(0.5);
    for face in faces {
        let rec = part.face(face).expect("the face exists");
        let uv = UVmm::new(0.25, 0.5);
        let normal = rec.normal_local(uv).expect("a plane has a normal");
        let surface = rec.surface_local();
        let point = surface.isometry * surface.geometry.point(uv);
        assert!(
            ((point - centre).dot(normal) - 0.5).abs() <= ROUNDING,
            "{normal:?}"
        );
    }
}

#[test]
fn assemblies_hold_accepted_edits_without_mutating_the_input_snapshot() {
    let (part, faces) = cube();
    let before = part;
    let colour = golf_core::part::Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let mut draft = before;
    let before = draft.snapshot().expect("complete part snapshot");
    draft
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(faces[0])?;
            batch.set_face_colour(face, Some(colour))?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the colour edit accepts");
    let mut assembly = Assembly::new();
    let key = assembly.store_part(draft.into()).expect("complete draft");
    let published = assembly.part(key).expect("stored draft");
    assert_eq!(published.own_face_colour(faces[0]), Some(colour));
    assert_eq!(before.own_face_colour(faces[0]), None);
    assert!(std::ptr::eq(
        before.face_record(faces[1]).expect("the other face exists"),
        published
            .face_record(faces[1])
            .expect("the other face is unchanged")
    ));
    assert_eq!(published.validate(), vec![]);
}

#[test]
fn repeated_rigid_moves_keep_a_face_s_domain_and_bind_it_to_the_moved_records() {
    let (part, faces) = cube();
    let face = faces[0];
    let domain = part
        .face(face)
        .expect("the source face exists")
        .domain()
        .expect("the domain closes");
    let mut moved = part;
    let mut key = face;
    for _ in 0..2 {
        let (_, movement) = moved
            .edit(|op| op.move_by(&Isometry3::translation(2., 3., 4.)))
            .expect("the movement is rigid");
        key = movement
            .face(key)
            .expect("the map is valid")
            .expect("the face remains");
        let bound = moved
            .face(key)
            .expect("the moved face exists")
            .bound_domain()
            .expect("the kept domain binds");
        assert!(Arc::ptr_eq(&domain, &bound.domain));
        for handle in bound.bindings.edges.values() {
            let current = moved
                .edge_record(handle.key)
                .expect("the bound edge is in the moved part");
            assert!(std::ptr::eq(Arc::as_ptr(&handle.pointer), current));
        }
        for handle in bound.bindings.vertices.values() {
            let current = moved
                .vertex(handle.key)
                .expect("the bound vertex is in the moved part");
            assert!(std::ptr::eq(Arc::as_ptr(&handle.pointer), current));
        }
    }
}

#[test]
fn an_unrelated_edit_keeps_a_face_s_domain_and_a_changed_boundary_makes_a_new_one() {
    let (mut part, faces) = cube();
    let domain = |b: &Part, f| {
        b.face(f)
            .expect("the face exists")
            .domain()
            .expect("the face has a domain")
    };
    let before = faces.iter().map(|&f| domain(&part, f)).collect::<Vec<_>>();
    let (_, changes) = part
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(faces[0])?;
            batch.set_face_colour(
                face,
                Some(golf_core::part::Colour {
                    red: 1.,
                    green: 0.,
                    blue: 0.,
                    alpha: None,
                }),
            )?;
            batch.materialize()?;
            Ok::<_, OperationError>(())
        })
        .expect("the colour edit accepts");
    let faces = faces
        .iter()
        .map(|&f| {
            changes
                .face(f)
                .expect("the map is valid")
                .expect("the face remains")
        })
        .collect::<Vec<_>>();
    for (&f, kept) in faces.iter().zip(&before) {
        assert!(Arc::ptr_eq(kept, &domain(&part, f)));
    }

    let edge = part
        .face(faces[0])
        .expect("the face exists")
        .edges()
        .expect("current face edges")[0];
    let users = part
        .edge_faces(edge)
        .expect("the edge belongs to the part")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    assert_eq!(users.len(), 2);
    let range = part.edge(edge).expect("the edge exists").range();
    let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
    let changes = operation
        .split_edge(edge, Umm(0.5 * (range.0.0 + range.1.0)))
        .expect("the edge splits")
        .changes;
    let (part, _) = operation.commit().expect("the split accepts");
    for (&f, kept) in faces.iter().zip(&before) {
        let current = changes
            .face(f)
            .expect("the map is valid")
            .expect("the face remains");
        assert_eq!(
            Arc::ptr_eq(kept, &domain(&part, current)),
            !users.contains(&f),
            "{f:?}"
        );
    }
}

#[test]
fn an_edge_added_on_a_curve_the_part_holds_shares_its_curve() {
    let (mut part, _) = cube();
    let (e, rec) = part.edges().next().expect("the cube has edges");
    let (curve, range, ends) = (rec.owned_curve_local(), rec.range(), rec.end_points_local());
    let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
    let mut batch = operation.batch().expect("the operation is editable");
    let ends = ends.map(|point| {
        batch
            .add_vertex(point, BASE_TOLERANCE)
            .expect("finite endpoint")
    });
    let shared = batch
        .add_placed_edge(&curve, range, ends, BASE_TOLERANCE)
        .expect("the vertices exist");
    own(&mut batch, ShellInput::Wire(vec![shared]));
    let result = batch
        .materialize()
        .expect("the shared edge has valid structure");
    let shared = result.edge(shared).expect("the shared edge was installed");
    part = operation.commit().expect("the addition accepts").0;
    assert_eq!(
        part.edge(shared).expect("the edge exists").curve_key(),
        part.edge(e).expect("the edge exists").curve_key()
    );
}

#[test]
fn an_edge_added_on_a_curve_of_a_mirrored_part_shares_its_curve() {
    let (mut part, _) = cube();
    let mirror =
        golf_core::geometry::Mirror::new(Point3::new(0.5, 0., 0.), golf_spaces::Vector3::X)
            .expect("the normal is a unit vector");

    part.edit(|op| op.mirror_by(&mirror))
        .expect("planes and lines reflect");
    let (e, rec) = part.edges().next().expect("the cube has edges");
    let (curve, range, ends) = (rec.owned_curve_local(), rec.range(), rec.end_points_local());
    let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
    let mut batch = operation.batch().expect("the operation is editable");
    let ends = ends.map(|point| {
        batch
            .add_vertex(point, BASE_TOLERANCE)
            .expect("finite endpoint")
    });
    let shared = batch
        .add_placed_edge(&curve, range, ends, BASE_TOLERANCE)
        .expect("the vertices exist");
    own(&mut batch, ShellInput::Wire(vec![shared]));
    let result = batch
        .materialize()
        .expect("the shared edge has valid structure");
    let shared = result.edge(shared).expect("the shared edge was installed");
    part = operation.commit().expect("the addition accepts").0;
    assert_eq!(
        part.edge(shared).expect("the edge exists").curve_key(),
        part.edge(e).expect("the edge exists").curve_key()
    );
}

#[test]
fn one_pcurve_on_two_surfaces_or_two_depths_keeps_a_key_for_each() {
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut batch = operation.batch().expect("the operation is editable");
    let plane = || Arc::new(Surface::Plane(Plane));
    let k1 = batch
        .add_surface(plane())
        .expect("the first surface registers");
    let k2 = batch
        .add_surface(plane())
        .expect("the second surface registers");
    let pcurve = Arc::new(Pcurve::new(
        Curve::Line(Line::new(1.).expect("the length is positive")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let keys = [(k1, 1), (k2, 1), (k1, 2)].map(|(surface, depth)| {
        batch
            .add_surface_curve_at_depth(surface, pcurve.clone(), depth)
            .expect("the support depth is valid")
    });
    assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);
    let again = [(k1, 2), (k2, 1), (k1, 1)].map(|(surface, depth)| {
        batch
            .add_surface_curve_at_depth(surface, pcurve.clone(), depth)
            .expect("the same supported curve registers")
    });
    assert_eq!(again, [keys[2], keys[1], keys[0]]);
    let result = batch
        .materialize()
        .expect("the supported curves have valid structure");
    let keys = keys.map(|key| result.curve(key).expect("the curve was installed"));
    let part = operation.commit().expect("the registration accepts").0;
    assert_eq!(part.curves().count(), 3);
    assert!(keys.iter().all(|&key| part.curve(key).is_ok()));
}

/// How far each edge is from each face that uses it, by face and edge.
fn curve_to_surface(
    part: &Part,
) -> Vec<(
    golf_core::part::FaceKey,
    golf_core::part::EdgeKey,
    Option<f64>,
)> {
    part.faces()
        .flat_map(|(f, face)| {
            let precision = part
                .face(f)
                .expect("the face exists")
                .precision()
                .expect("the face has precision values");
            face.loops
                .iter()
                .zip(precision.iter())
                .flat_map(|(coedges, values)| {
                    assert_eq!(coedges.len(), values.len());
                    coedges
                        .iter()
                        .zip(values)
                        .map(|(c, value)| (f, c.edge.key, value.curve_to_surface))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn a_part_measures_its_edges_from_their_faces_and_their_vertices() {
    let (part, _) = cube();
    for (_, _, value) in curve_to_surface(&part) {
        let value = value.expect("every coedge of a plane is measured");
        assert!(value <= common::ROUNDING, "{value}");
    }
    for (_, edge) in part.edges() {
        for gap in edge.precision().curve_to_vertex {
            assert!(gap <= common::ROUNDING, "{gap}");
        }
    }
}

/// How far the cube's bottom face is moved off its edges.
const SHIFT: f64 = 1e-4;

/// The cube with its bottom face moved [`SHIFT`] up, off its edges, and that face.
fn cube_with_its_bottom_moved_up() -> (Part, golf_core::part::FaceKey) {
    let (part, faces) = cube();
    let bottom = faces[0];
    let mut moved = part;
    moved
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            let face = operation.part()?.face_record(bottom)?.clone();
            let placement = face
                .placement_local
                .translated(golf_spaces::Vector3::Z * SHIFT)
                .expect("finite translation");
            let mut batch = operation.batch()?;
            let shape = batch.add_surface(face.surface.pointer.clone())?;
            let reference = batch.face(bottom)?;
            batch.set_face_surface(reference, shape, placement, face.same_sense)?;
            batch.materialize().map(|_| ())
        })
        .expect("the face moves");
    let bottom = moved
        .faces()
        .find(|(_, face)| face.placement_local.translation().z == SHIFT)
        .map(|(f, _)| f)
        .expect("the moved face is there");
    (moved, bottom)
}

#[test]
fn a_face_moved_off_its_edges_measures_the_distance_on_its_own_coedges_only() {
    let (moved, bottom) = cube_with_its_bottom_moved_up();
    for (face, edge, value) in curve_to_surface(&moved) {
        let value = value.expect("every coedge is measured");
        let expected = if face == bottom { SHIFT } else { 0. };
        assert!(
            (value - expected).abs() <= common::ROUNDING,
            "face {face:?} edge {edge:?}: {value}"
        );
    }
}

#[test]
fn a_coedge_given_another_faces_values_keeps_those_its_own_face_measured() {
    // The bottom's first coedge is replaced by the same use copied from the side face beside it,
    // which measured the edge on its own surface.
    let (moved, bottom) = cube_with_its_bottom_moved_up();
    let mut edited = moved;
    edited
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            let part = operation.part()?;
            let face = part.face_record(bottom)?.clone();
            let first = face.loops[0][0].without_handle();
            let side = part
                .faces()
                .filter(|&(f, _)| f != bottom)
                .flat_map(|(_, rec)| {
                    rec.loops
                        .iter()
                        .flatten()
                        .map(|c| c.without_handle())
                        .collect::<Vec<_>>()
                })
                .find(|c| c.edge == first.edge)
                .expect("a side face uses the edge");
            let measured = curve_to_surface(part)
                .into_iter()
                .find(|&(f, edge, _)| f != bottom && edge == first.edge)
                .and_then(|(_, _, value)| value)
                .expect("the side face measured the edge");
            assert!(measured <= common::ROUNDING);
            let mut batch = operation.batch()?;
            let mut loops = face
                .loops
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|c| batch.coedge(c))
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            loops[0][0] = batch.coedge(&side)?.flipped();
            let reference = batch.face(bottom)?;
            batch.set_face_loops(reference, loops)?;
            batch.materialize().map(|_| ())
        })
        .expect("the loops are the same uses");
    let bottom = edited
        .faces()
        .find(|(_, face)| face.placement_local.translation().z == SHIFT)
        .map(|(f, _)| f)
        .expect("the moved face is there");
    for (face, edge, value) in curve_to_surface(&edited) {
        let value = value.expect("every coedge is measured");
        let expected = if face == bottom { SHIFT } else { 0. };
        assert!(
            (value - expected).abs() <= common::ROUNDING,
            "face {face:?} edge {edge:?}: {value}"
        );
    }
}

#[test]
fn a_rigid_motion_carries_what_was_measured() {
    let (part, _) = cube();
    let mut moved = part;
    let part = moved.snapshot().expect("complete part snapshot");
    moved
        .edit(|op| op.move_by(&Isometry3::translation(1e3, -2e3, 5e2)))
        .expect("the movement is rigid");
    let values = |part: &Part| {
        curve_to_surface(part)
            .into_iter()
            .map(|(_, _, value)| value)
            .collect::<Vec<_>>()
    };
    assert_eq!(values(&moved), values(&part));
}

/// How near a moved face's kept precision values and bounds are to those made afresh from its
/// moved record: the two measure the same geometry through isometries that differ by rounding.
const MOVED_ROUNDING: f64 = 1e-12;

/// Whether each face's kept values match those made afresh from its record: the same precision
/// values within rounding, the same bounds within rounding, and bindings to the part's own records.
fn assert_kept_values_are_fresh(part: &Part) {
    let near = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() <= MOVED_ROUNDING,
        (a, b) => a == b,
    };
    for (key, record) in part.faces() {
        let kept = part.face(key).expect("the face exists");
        let uncached = record.uncached();
        let fresh = uncached.prepared().expect("fresh values");
        let rows = kept.precision().expect("kept values");
        assert_eq!(rows.len(), fresh.precision.len());
        for (row, fresh_row) in rows.iter().zip(fresh.precision.iter()) {
            assert_eq!(row.len(), fresh_row.len());
            for (a, b) in row.iter().zip(fresh_row) {
                assert!(near(a.curve_to_surface, b.curve_to_surface), "{a:?} {b:?}");
                assert!(near(a.pcurve_to_curve, b.pcurve_to_curve), "{a:?} {b:?}");
            }
        }
        let bounds = kept.bounds_local().expect("kept bounds");
        let fresh_bounds = uncached.bounds_local().expect("fresh bounds");
        assert!((bounds.min - fresh_bounds.min).length() <= MOVED_ROUNDING);
        assert!((bounds.max - fresh_bounds.max).length() <= MOVED_ROUNDING);
        let bound = kept.bound_domain().expect("kept bindings");
        for handle in bound.bindings.edges.values() {
            let live = part.edge_record(handle.key).expect("a live edge");
            assert!(std::ptr::eq(live, Arc::as_ptr(&handle.pointer)));
        }
    }
}

#[test]
fn values_carried_through_a_rotation_or_a_colour_edit_match_fresh_ones() {
    let (part, _) = cube_with_its_bottom_moved_up();
    let mut rotated = part
        .snapshot()
        .expect("complete part snapshot")
        .fork()
        .expect("a fork")
        .0;
    rotated
        .edit(|op| {
            op.move_by(&Isometry3::from_parts(
                golf_spaces::Vector3::new(1., 2., 3.),
                golf_spaces::Rotation3::from_axis_angle(
                    golf_spaces::Vector3::new(1., 1., 0.).normalize(),
                    0.7,
                ),
            ))
        })
        .expect("the movement is rigid");
    assert_kept_values_are_fresh(&rotated);
    let mut coloured = part;
    let face = coloured.faces().next().expect("a face").0;
    coloured
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            let mut batch = operation.batch()?;
            let target = batch.face(face)?;
            batch.set_face_colour(
                target,
                Some(golf_core::geometry::Colour {
                    red: 1.,
                    green: 0.,
                    blue: 0.,
                    alpha: None,
                }),
            )?;
            batch.materialize().map(|_| ())
        })
        .expect("the colour edit installs");
    assert_kept_values_are_fresh(&coloured);
}

#[test]
fn a_vertex_moved_off_its_edges_measures_the_gap_at_their_ends() {
    const SHIFT: f64 = 1e-5;
    let (part, _) = cube();
    let moved_vertex = common::vertex(&part, 0);
    let mut moved = part;
    moved
        .edit(|operation| -> Result<_, golf_core::part::OperationError> {
            let mut batch = operation.batch()?;
            let reference = batch.vertex(moved_vertex)?;
            batch.set_vertex_point(
                reference,
                corner(0) + golf_spaces::Vector3::new(0., 0., SHIFT),
            )?;
            batch.materialize().map(|_| ())
        })
        .expect("the vertex moves within its edges' reach");
    let moved_vertex = common::vertex(&moved, 0);
    for (_, edge) in moved.edges() {
        let ends = edge.ends.each_ref().map(|v| v.key);
        for (k, gap) in edge.precision().curve_to_vertex.into_iter().enumerate() {
            let expected = if ends[k] == moved_vertex { SHIFT } else { 0. };
            assert!((gap - expected).abs() <= common::ROUNDING, "{gap}");
        }
    }
}

/// The records a fixture adds for one owner, as batch references.
#[derive(Default)]
struct Added {
    faces: Vec<golf_core::part::BatchRef<golf_core::part::Face>>,
    edges: Vec<golf_core::part::BatchRef<golf_core::part::Edge>>,
    vertices: Vec<golf_core::part::BatchRef<golf_core::part::Vertex>>,
}

impl Added {
    fn vertex(&mut self, batch: &mut golf_core::part::Batch<'_>, p: Point3) -> usize {
        let v = batch
            .add_vertex(p, BASE_TOLERANCE)
            .expect("the tolerance is a length");
        self.vertices.push(v);
        self.vertices.len() - 1
    }

    fn edge(
        &mut self,
        batch: &mut golf_core::part::Batch<'_>,
        curve: &Arc<SpaceCurve>,
        range: (Umm, Umm),
        ends: [usize; 2],
    ) -> golf_core::part::BatchRef<golf_core::part::Edge> {
        let e = batch
            .add_placed_edge(curve, range, ends.map(|v| self.vertices[v]), BASE_TOLERANCE)
            .expect("the vertices exist");
        self.edges.push(e);
        e
    }

    /// The faces of the cube of side `size` whose least corner is `origin`, facing out of it
    /// where `outward`, else into it.
    fn cube(
        &mut self,
        batch: &mut golf_core::part::Batch<'_>,
        origin: Point3,
        size: f64,
        outward: bool,
    ) -> Vec<golf_core::part::BatchRef<golf_core::part::Face>> {
        let at = |i: usize| origin + (corner(i) - Point3::ZERO) * size;
        let first = self.vertices.len();
        for i in 0..8 {
            self.vertex(batch, at(i));
        }
        let mut lines = Vec::<([usize; 2], _)>::new();
        let mut faces = Vec::new();
        for mut corners in common::CUBE_FACES {
            if !outward {
                corners.reverse();
            }
            let coedges = (0..4)
                .map(|k| {
                    let (a, b) = (corners[k], corners[(k + 1) % 4]);
                    if let Some(&(_, e)) = lines.iter().find(|(ends, _)| *ends == [b, a]) {
                        return Coedge::new(e, true);
                    }
                    let (curve, range) = line(at(a), at(b));
                    let e = self.edge(batch, &curve, range, [first + a, first + b]);
                    lines.push(([a, b], e));
                    Coedge::new(e, false)
                })
                .collect();
            let [a, b, c, _] = corners.map(at);
            let (plane, isometry) =
                Plane::about(a, (b - a).cross(c - a), b - a).expect("the corners make a plane");
            let surface = Arc::new(Placed::new(
                Surface::Plane(plane),
                golf_spaces::Rigid::new(isometry).expect("finite placement"),
            ));
            let face = batch
                .add_placed_face(&surface, true, vec![coedges], BASE_TOLERANCE)
                .expect("the loop joins up");
            faces.push(face);
        }
        self.faces.extend(faces.iter().copied());
        faces
    }

    /// The side of a cylinder of radius `r` and height `h` standing on `centre`: a face whose loop
    /// runs round its bottom circle, up its seam, back round its top circle and down its seam. Its
    /// edges are added in that order: the bottom circle, the top circle, the seam.
    fn tube(
        &mut self,
        batch: &mut golf_core::part::Batch<'_>,
        centre: Point3,
        r: f64,
        h: f64,
    ) -> golf_core::part::BatchRef<golf_core::part::Face> {
        let ends = [
            centre + golf_spaces::Vector3::X * r,
            centre + golf_spaces::Vector3::new(r, 0., h),
        ];
        let [bottom, top] = ends.map(|p| self.vertex(batch, p));
        let circle = |z: f64| {
            Arc::new(SpaceCurve::free(
                Curve::Circle(
                    golf_core::geometry::Circle::full(r).expect("the radius is positive"),
                ),
                golf_spaces::Rigid::new(Isometry3::translation(centre.x, centre.y, centre.z + z))
                    .expect("finite placement"),
            ))
        };
        let around = (Umm(0.), Umm(TAU * r));
        let low = self.edge(batch, &circle(0.), around, [bottom; 2]);
        let high = self.edge(batch, &circle(h), around, [top; 2]);
        let (curve, range) = line(ends[0], ends[1]);
        let seam = self.edge(batch, &curve, range, [bottom, top]);
        let side = Arc::new(Placed::new(
            Surface::Cylinder(Cylinder::new(r).expect("the radius is positive")),
            golf_spaces::Rigid::new(Isometry3::translation(centre.x, centre.y, centre.z))
                .expect("finite placement"),
        ));
        let coedges = vec![
            Coedge::new(low, false),
            Coedge::new(seam, false),
            Coedge::new(high, true),
            Coedge::new(seam, true),
        ];
        let face = batch
            .add_placed_face(&side, true, vec![coedges], BASE_TOLERANCE)
            .expect("the loop joins up");
        self.faces.push(face);
        face
    }
}

#[test]
fn an_owner_s_members_are_its_shells_records_each_once() {
    let mut operation = golf_core::part::Operation::construction().expect("a part stream");
    let mut batch = operation.batch().expect("the operation is editable");
    // A cube of side 3 with a void, a unit cube in its middle.
    let mut solid = Added::default();
    let outer = solid.cube(&mut batch, Point3::ZERO, 3., true);
    let inner = solid.cube(&mut batch, Point3::new(1., 1., 1.), 1., false);
    let outer = batch.add_shell(outer).expect("the faces exist");
    let inner = batch.add_shell(inner).expect("the faces exist");
    let body = batch
        .add_body(outer, vec![inner], None)
        .expect("the body owns its shells");
    // The side of a cylinder of radius 1 and height 2 at x = 10, as a sheet.
    let mut tube = Added::default();
    let face = tube.tube(&mut batch, Point3::new(10., 0., 0.), 1., 2.);
    let shell = batch.add_shell(vec![face]).expect("the face exists");
    let sheet = batch
        .add_sheet(shell, None)
        .expect("the sheet owns its shell");
    // A wireframe of one straight edge, and a wireframe of one point.
    let mut wire = Added::default();
    let ends = [Point3::new(20., 0., 0.), Point3::new(21., 0., 0.)];
    let [a, b] = ends.map(|p| wire.vertex(&mut batch, p));
    let (curve, range) = line(ends[0], ends[1]);
    let edge = wire.edge(&mut batch, &curve, range, [a, b]);
    let shell = batch
        .add_shell_contents(ShellInput::Wire(vec![edge]))
        .expect("the edge exists");
    let wireframe = batch
        .add_wireframe(shell, None)
        .expect("the wireframe owns its shell");
    let mut point = Added::default();
    let at = point.vertex(&mut batch, Point3::new(30., 0., 0.));
    let shell = batch
        .add_shell_contents(ShellInput::Point(point.vertices[at]))
        .expect("the vertex exists");
    let lone = batch
        .add_wireframe(shell, None)
        .expect("the wireframe owns its shell");
    let result = batch
        .materialize()
        .expect("the fixture has valid structure");
    let expected = |added: &Added, shells: usize| {
        (
            shells,
            added
                .faces
                .iter()
                .map(|&f| result.face(f).expect("the face was installed"))
                .collect::<std::collections::BTreeSet<_>>(),
            added
                .edges
                .iter()
                .map(|&e| result.edge(e).expect("the edge was installed"))
                .collect::<std::collections::BTreeSet<_>>(),
            added
                .vertices
                .iter()
                .map(|&v| result.vertex(v).expect("the vertex was installed"))
                .collect::<std::collections::BTreeSet<_>>(),
        )
    };
    let owners = [
        (
            golf_core::part::Owner::from(result.body(body).expect("the body was installed")),
            expected(&solid, 2),
        ),
        (
            result.sheet(sheet).expect("the sheet was installed").into(),
            expected(&tube, 1),
        ),
        (
            result
                .wireframe(wireframe)
                .expect("the wireframe was installed")
                .into(),
            expected(&wire, 1),
        ),
        (
            result
                .wireframe(lone)
                .expect("the wireframe was installed")
                .into(),
            expected(&point, 1),
        ),
    ];
    let part = operation.commit().expect("the fixture accepts").0;
    for (owner, (shells, faces, edges, vertices)) in owners {
        let members = part.owner_members(owner).expect("the owner is the part's");
        let owned = part.owner_shells(owner).expect("the owner is the part's");
        assert_eq!(members.shells.len(), shells, "{owner:?}");
        assert_eq!(
            members,
            golf_core::part::Members {
                shells: owned.into_iter().collect(),
                faces,
                edges,
                vertices,
            },
            "{owner:?}"
        );
    }
}

#[test]
fn coedge_uses_count_each_edge_once_for_each_coedge_of_the_faces_given() {
    use std::collections::HashMap;

    use golf_core::geometry::coedge_uses;
    let mut operation = golf_core::part::Operation::construction().expect("a part stream");
    let mut batch = operation.batch().expect("the operation is editable");
    let mut solid = Added::default();
    let faces = solid.cube(&mut batch, Point3::ZERO, 1., true);
    let shell = batch.add_shell(faces).expect("the faces exist");
    batch
        .add_body(shell, vec![], None)
        .expect("the body owns its shell");
    let mut tube = Added::default();
    let side = tube.tube(&mut batch, Point3::new(10., 0., 0.), 1., 2.);
    let shell = batch.add_shell(vec![side]).expect("the face exists");
    batch
        .add_sheet(shell, None)
        .expect("the sheet owns its shell");
    let result = batch
        .materialize()
        .expect("the fixture has valid structure");
    let faces = solid
        .faces
        .iter()
        .map(|&f| result.face(f).expect("the face was installed"))
        .collect::<Vec<_>>();
    let cube_edges = solid
        .edges
        .iter()
        .map(|&e| result.edge(e).expect("the edge was installed"))
        .collect::<Vec<_>>();
    let [low, high, seam] =
        [0, 1, 2].map(|k| result.edge(tube.edges[k]).expect("the edge was installed"));
    let side = result.face(side).expect("the face was installed");
    let part = operation.commit().expect("the fixture accepts").0;
    let records = |keys: &[golf_core::part::FaceKey]| {
        keys.iter()
            .map(|&key| part.face_record(key).expect("the face is the part's"))
            .collect::<Vec<_>>()
    };
    // One face of the cube, and the other five: each edge of the one is used once by each.
    let (one, rest) = faces.split_at(1);
    let in_one = coedge_uses(records(one));
    assert_eq!(in_one.len(), 4);
    assert!(in_one.values().all(|&n| n == 1), "{in_one:?}");
    let by_count = |count: &dyn Fn(golf_core::part::EdgeKey) -> usize| {
        cube_edges
            .iter()
            .map(|&edge| (edge, count(edge)))
            .collect::<HashMap<_, _>>()
    };
    assert_eq!(
        coedge_uses(records(rest)),
        by_count(&|edge| if in_one.contains_key(&edge) { 1 } else { 2 })
    );
    assert_eq!(coedge_uses(records(&faces)), by_count(&|_| 2));
    // The cylinder's side uses its seam twice.
    assert_eq!(
        coedge_uses(records(&[side])),
        HashMap::from([(low, 1), (high, 1), (seam, 2)])
    );
}
