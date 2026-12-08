/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The contract in src/body_mesh/CONTRACT.md.

use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::body_mesh::BodyMeshError;
use golf_core::body_mesh::BodySource;
use golf_core::body_mesh::UvSource;
use golf_core::body_mesh::mesh;
use golf_core::body_mesh::mesh_partial;
use golf_core::body_mesh::mesh_with_provenance;
use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Line;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::mesh::MeshError;
use golf_core::mesh::MeshSource;
use golf_core::mesh::PointOrigin;
use golf_core::mesh::Tolerance;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Coedge;
use golf_core::part::Level;
use golf_core::part::Part;
use golf_spaces::Coords;
use golf_spaces::Event;
use golf_spaces::EventKind;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Record;
use golf_spaces::Vector3;

const TOLERANCE: Tolerance = Tolerance {
    chord: 0.01,
    angle: 0.,
    max_length: 0.,
};

/// The corners of each face of the unit cube, anticlockwise seen from outside. Corner `i` is at
/// `(i & 1, i >> 1 & 1, i >> 2)`.
const CUBE_FACES: [[usize; 4]; 6] = [
    [0, 2, 3, 1],
    [4, 5, 7, 6],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 4, 6, 2],
    [1, 3, 7, 5],
];

fn corner(i: usize) -> Point3 {
    Point3::new((i & 1) as f64, ((i >> 1) & 1) as f64, (i >> 2) as f64)
}

fn cube() -> Part {
    cube_with_mesh_top(false)
}

/// The unit cube, its top face, where `mesh_top`, a mesh face of two triangles.
fn cube_with_mesh_top(mesh_top: bool) -> Part {
    cube_placed(mesh_top, corner, BASE_TOLERANCE)
}

/// The unit cube's faces, with its vertices at `place` of each corner, each of tolerance
/// `vertex_tolerance`, and its edges straight between them. The planes are the unit cube's; the
/// top, where `mesh_top`, is two triangles on the vertices.
fn cube_placed(mesh_top: bool, place: impl Fn(usize) -> Point3, vertex_tolerance: f64) -> Part {
    cube_of(CUBE_FACES, mesh_top, place, vertex_tolerance)
}

fn own(batch: &mut golf_core::part::Batch<'_>, contents: golf_core::part::ShellInput) {
    let shell = batch.add_shell_contents(contents).expect("fixture shell");
    batch
        .add_body(shell, Vec::new(), None)
        .expect("fixture body");
}

/// The body of `faces`, each four corners round a plane of the unit cube, as [`cube_placed`].
fn cube_of(
    faces: [[usize; 4]; 6],
    mesh_top: bool,
    place: impl Fn(usize) -> Point3,
    vertex_tolerance: f64,
) -> Part {
    let mut operation =
        golf_core::part::Operation::construction().expect("a body stream is available");
    let mut body = operation.batch().expect("the operation is editable");
    let members = add_cube(&mut body, &faces, mesh_top, place, vertex_tolerance);
    own(&mut body, golf_core::part::ShellInput::Faces(members));
    body.materialize().expect("the fixture has valid structure");
    operation.commit().expect("the fixture accepts").0
}

/// The faces of [`cube_of`], added to `body` with no shell.
fn add_cube(
    body: &mut golf_core::part::Batch<'_>,
    faces: &[[usize; 4]],
    mesh_top: bool,
    place: impl Fn(usize) -> Point3,
    vertex_tolerance: f64,
) -> Vec<golf_core::part::BatchRef<golf_core::part::Face>> {
    let vertices = (0..8)
        .map(|i| {
            body.add_vertex(place(i), vertex_tolerance)
                .expect("the tolerance is a length")
        })
        .collect::<Vec<_>>();
    let mut edges = Vec::new();
    let mut members = Vec::new();
    for &corners in faces {
        let mut coedges = Vec::new();
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            let found = edges.iter().find_map(|&(ends, e)| match ends {
                ends if ends == [a, b] => Some((e, false)),
                ends if ends == [b, a] => Some((e, true)),
                _ => None,
            });
            let (edge, reversed) = found.unwrap_or_else(|| {
                let (line, isometry) =
                    Line::between(&place(a), &place(b)).expect("the corners differ");
                let curve = Arc::new(SpaceCurve::free(
                    Curve::Line(line),
                    golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
                ));
                let e = body
                    .add_placed_edge(
                        &curve,
                        (Umm(0.), Umm(1.)),
                        [vertices[a], vertices[b]],
                        BASE_TOLERANCE,
                    )
                    .expect("the corners exist");
                edges.push(([a, b], e));
                (e, false)
            });
            coedges.push(Coedge::new(edge, reversed));
        }
        let [a, b, c, _] = corners.map(corner);
        let surface = match mesh_top && corners == CUBE_FACES[1] {
            true => {
                let points = corners.map(&place).to_vec();
                let patch = golf_facets::FacetBody::new(points, vec![[0, 1, 2], [0, 2, 3]])
                    .expect("the indices are in range");
                Arc::new(Placed::new(
                    Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(patch))),
                    golf_spaces::Rigid::IDENTITY,
                ))
            }
            false => {
                let (plane, isometry) =
                    Plane::about(a, (b - a).cross(c - a), b - a).expect("the corners make a plane");
                Arc::new(Placed::new(
                    Surface::Plane(plane),
                    golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
                ))
            }
        };
        let face = body
            .add_placed_face(&surface, true, vec![coedges], BASE_TOLERANCE)
            .expect("the loop joins up");
        members.push(face);
    }
    members
}

#[test]
fn a_part_meshes_its_sheets_beside_its_bodies() {
    let mut operation =
        golf_core::part::Operation::construction().expect("a body stream is available");
    let mut batch = operation.batch().expect("the operation is editable");
    let solid = add_cube(&mut batch, &CUBE_FACES, false, corner, BASE_TOLERANCE);
    own(&mut batch, golf_core::part::ShellInput::Faces(solid));
    let shifted = |i| corner(i) + Vector3::new(3., 0., 0.);
    let sheet = add_cube(&mut batch, &CUBE_FACES[..5], false, shifted, BASE_TOLERANCE);
    let shell = batch
        .add_shell_contents(golf_core::part::ShellInput::Faces(sheet))
        .expect("fixture shell");
    batch.add_sheet(shell, None).expect("fixture sheet");
    batch
        .materialize()
        .expect("the fixture has valid structure");
    let part = operation.commit().expect("the fixture accepts").0;
    let meshed = golf_core::body_mesh::mesh_partial(&part, &TOLERANCE, UvSource::Pcurve)
        .expect("the part meshes");
    assert_eq!(meshed.failed.len(), 0);
    assert_eq!(meshed.mesh.triangles.len(), 22);
    let (sheet, _) = part.sheets().next().expect("the sheet");
    let alone =
        golf_core::body_mesh::mesh_body_partial_local(&part, sheet, &TOLERANCE, UvSource::Pcurve)
            .expect("the sheet meshes");
    assert_eq!(alone.mesh.triangles.len(), 10);
    assert_eq!(alone.mesh.open_edges().len(), 4);
}

#[test]
fn a_mesh_face_beside_planes_takes_the_points_they_add_along_its_edges() {
    let body = cube_with_mesh_top(true);
    // Sides no longer than 0.3 split each unit edge into four, which the planes and the mesh face
    // must share.
    let fine = Tolerance {
        max_length: 0.3,
        ..TOLERANCE
    };
    let meshed = mesh(&body, &fine, UvSource::Pcurve).expect("the body meshes");
    assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    let volume = meshed.mesh.signed_volume();
    assert!((volume - 1.).abs() <= 1e-12, "the volume is {volume}");
    // Every point is a corner of some triangle.
    let used = meshed
        .mesh
        .triangles
        .iter()
        .flat_map(|t| t.vertices)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(used.len(), meshed.mesh.positions.len());
}

#[test]
fn the_deviation_covers_how_far_a_mesh_face_s_corners_move_to_its_vertices() {
    // The top's triangles are 0.05 above its vertices, which its tolerance of 0.01 lets its domain
    // match.
    const ABOVE: f64 = 0.05;
    let mut body = cube_with_mesh_top(true);
    let top = all_faces(&body)[1];
    let points = CUBE_FACES[1]
        .map(|i| corner(i) + Vector3::Z * ABOVE)
        .to_vec();
    let patch = golf_facets::FacetBody::new(points, vec![[0, 1, 2], [0, 2, 3]])
        .expect("the indices are in range");
    let surface = Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(patch)));
    let mut operation = golf_core::part::Operation::new(body).expect("the body is current");
    let mut edit = operation.batch().expect("the operation is editable");
    set_surface(
        &mut edit,
        top,
        Arc::new(Placed::new(surface, golf_spaces::Rigid::IDENTITY)),
        true,
    )
    .expect("the top is in the body");
    {
        let face = edit.face(top).expect("the face belongs to the body");
        edit.raise_face_tolerance(face, 0.01, golf_core::part::Reason::Gap)
    }
    .expect("the top is in the body");
    edit.materialize()
        .expect("the edit preserves body structure");
    body = operation.commit().expect("the edit accepts").0;
    let meshed = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    let deviation = meshed.deviation.expect("the faces are within the chord");
    assert!(
        (deviation.bound() - ABOVE).abs() <= ROUNDING && !deviation.is_proven(),
        "{deviation:?}"
    );
}

#[test]
fn only_a_mesh_face_s_points_at_its_coedges_starts_are_its_vertices() {
    // The top's triangles fan round a point nearer its first corner than that vertex's tolerance.
    const VERTEX_TOLERANCE: f64 = 0.02;
    let mut body = cube_placed(true, corner, VERTEX_TOLERANCE);
    let top = all_faces(&body)[1];
    let mut points = CUBE_FACES[1].map(corner).to_vec();
    points.push(corner(4) + Vector3::new(0.01, 0.01, 0.));
    let triangles = vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]];
    let patch = golf_facets::FacetBody::new(points, triangles).expect("the indices are in range");
    let surface = Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(patch)));
    let mut operation = golf_core::part::Operation::new(body).expect("the body is current");
    let mut edit = operation.batch().expect("the operation is editable");
    set_surface(
        &mut edit,
        top,
        Arc::new(Placed::new(surface, golf_spaces::Rigid::IDENTITY)),
        true,
    )
    .expect("the top is in the body");
    edit.materialize()
        .expect("the edit preserves body structure");
    body = operation.commit().expect("the edit accepts").0;
    let meshed = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    assert_eq!(meshed.mesh.triangles.len(), 14);
    assert_eq!(meshed.mesh.positions.len(), 9);
    assert!((meshed.mesh.signed_volume() - 1.).abs() <= 1e-12);
}

/// A cylinder of radius `r` from z = 0 to `h`, closed by two discs. Its circles are built on the
/// side's surface; the discs are given their pcurves.
fn capped_cylinder(r: f64, h: f64) -> Part {
    let mut operation =
        golf_core::part::Operation::construction().expect("a body stream is available");
    let mut body = operation.batch().expect("the operation is editable");
    let side = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(r).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let round = Line::new(TAU * r).expect("the length is positive");
    let vertices = [0., h].map(|z| {
        body.add_vertex(Point3::new(r, 0., z), BASE_TOLERANCE)
            .expect("the tolerance is a length")
    });
    let edges = [0, 1].map(|i| {
        let pcurve = Pcurve::new(
            Curve::Line(round),
            golf_spaces::Rigid::new(Isometry2::translation(0., [0., h][i]))
                .expect("finite pcurve placement"),
        );
        let curve = SpaceCurve::on_surface(side.clone(), pcurve).expect("the depth is small");
        body.add_placed_edge(
            &Arc::new(curve),
            (Umm(0.), Umm(TAU * r)),
            [vertices[i]; 2],
            BASE_TOLERANCE,
        )
        .expect("the vertex exists")
    });
    let disc = Arc::new(Pcurve::new(
        Curve::Circle(Circle::full(r).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let coedge = |i: usize, reversed, pcurve: Option<Arc<Pcurve>>| {
        Coedge::new(edges[i], reversed).with_pcurve(pcurve)
    };
    let side_face = body
        .add_placed_face(
            &side,
            true,
            vec![vec![coedge(0, false, None)], vec![coedge(1, true, None)]],
            BASE_TOLERANCE,
        )
        .expect("each loop joins up");
    let mut members = vec![side_face];
    for (i, z) in [(0, 0.), (1, h)] {
        let (plane, isometry) = Plane::about(Point3::new(0., 0., z), Vector3::Z, Vector3::X)
            .expect("the axes are apart");
        let surface = Arc::new(Placed::new(
            Surface::Plane(plane),
            golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
        ));
        // The bottom faces down, against its plane, so its loop runs the circle backwards.
        let face = body
            .add_placed_face(
                &surface,
                i == 1,
                vec![vec![coedge(i, i == 0, Some(disc.clone()))]],
                BASE_TOLERANCE,
            )
            .expect("the loop joins up");
        members.push(face);
    }
    own(&mut body, golf_core::part::ShellInput::Faces(members));
    body.materialize().expect("the fixture has valid structure");
    operation.commit().expect("the fixture accepts").0
}

#[test]
fn a_cube_meshes_to_twelve_triangles_on_its_eight_corners() {
    let body = cube();
    let meshed = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    assert_eq!(meshed.mesh.triangles.len(), 12);
    assert_eq!(meshed.mesh.positions.len(), 8);
    assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    assert!((meshed.mesh.signed_volume() - 1.).abs() <= 1e-12);
    assert_within_chord(meshed.deviation);
    let deviation = meshed.deviation.expect("the faces are within the chord");
    let meshed_event = Event {
        kind: EventKind::Approximation,
        what: "body meshed".into(),
        requested: Some(TOLERANCE.chord),
        achieved: deviation,
    };
    assert_eq!(meshed.record, Record::of(meshed_event));
}

#[test]
fn a_face_without_a_domain_is_named() {
    let mut operation =
        golf_core::part::Operation::construction().expect("a body stream is available");
    let mut body = operation.batch().expect("the operation is editable");
    let (plane, isometry) =
        Plane::about(Point3::ZERO, Vector3::Z, Vector3::X).expect("the axes are apart");
    let face = body
        .add_placed_face(
            &Arc::new(Placed::new(
                Surface::Plane(plane),
                golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
            )),
            true,
            Vec::new(),
            BASE_TOLERANCE,
        )
        .expect("a face may have no loops");
    own(&mut body, golf_core::part::ShellInput::Faces(vec![face]));
    let result = body
        .materialize()
        .expect("a face without loops is structurally valid");
    let face = result.face(face).expect("the face was installed");
    let body = operation.commit().expect("the fixture accepts").0;
    assert_eq!(
        mesh(&body, &TOLERANCE, UvSource::Pcurve).map(|_| ()),
        Err(BodyMeshError::Domain {
            face,
            error: golf_core::geometry::DomainError::NoOuterLoop,
        })
    );
}

#[test]
fn a_face_that_cannot_be_meshed_fails_the_request_and_nothing_is_kept() {
    // The bottom's loop runs clockwise in its parameters, so it bounds nothing.
    let mut body = cube();
    let faces = all_faces(&body);
    let rec = body.face(faces[0]).expect("the face is in the body");
    let (surface, same_sense) = (rec.owned_surface_local(), rec.same_sense());
    let mut operation = golf_core::part::Operation::new(body).expect("the body is current");
    let mut edit = operation.batch().expect("the operation is editable");
    set_surface(&mut edit, faces[0], surface, !same_sense).expect("the face is in the body");
    edit.materialize()
        .expect("the edit preserves body structure");
    body = operation.commit().expect("the edit accepts").0;
    let faces = all_faces(&body);
    let failed = match mesh(&body, &TOLERANCE, UvSource::Pcurve) {
        Err(BodyMeshError::Mesh(MeshError::Triangulation { face, .. })) => Some(face),
        _ => None,
    };
    assert_eq!(failed, Some(faces[0]));
    assert!(
        faces
            .iter()
            .all(|&f| !body.holds(Level::FaceMesh, f) && !body.holds(Level::EdgePoints, f))
    );
}

#[test]
fn a_partial_mesh_leaves_out_a_face_that_cannot_be_meshed_and_keeps_nothing() {
    // The bottom's loop runs clockwise in its parameters, so it bounds nothing.
    let mut body = cube();
    let faces = all_faces(&body);
    let rec = body.face(faces[0]).expect("the face is in the body");
    let (surface, same_sense) = (rec.owned_surface_local(), rec.same_sense());
    let mut operation = golf_core::part::Operation::new(body).expect("the body is current");
    let mut edit = operation.batch().expect("the operation is editable");
    set_surface(&mut edit, faces[0], surface, !same_sense).expect("the face is in the body");
    edit.materialize()
        .expect("the edit preserves body structure");
    body = operation.commit().expect("the edit accepts").0;
    let faces = all_faces(&body);
    let error = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect_err("the bottom bounds nothing");
    let partial = mesh_partial(&body, &TOLERANCE, UvSource::Pcurve).expect("the other faces mesh");
    assert_eq!(partial.failed, vec![(faces[0], error)]);
    assert_eq!(partial.not_joined, vec![]);
    assert_eq!(partial.deviation, None);
    // Two triangles on each of the other five sides.
    let mut meshed = partial
        .mesh
        .triangles
        .iter()
        .map(|t| t.face)
        .collect::<Vec<_>>();
    meshed.sort();
    let expected = faces[1..].iter().flat_map(|&f| [f, f]).collect::<Vec<_>>();
    assert_eq!(meshed, expected);
    assert!(
        faces
            .iter()
            .all(|&f| !body.holds(Level::FaceMesh, f) && !body.holds(Level::EdgePoints, f))
    );
    let (tracked, provenance) =
        golf_core::body_mesh::mesh_partial_with_provenance(&body, &TOLERANCE, UvSource::Pcurve)
            .expect("the other faces mesh");
    assert_eq!(provenance.origins.len(), partial.mesh.positions.len());
    assert_eq!(
        (tracked.mesh, tracked.failed, tracked.not_joined),
        (partial.mesh, partial.failed, partial.not_joined)
    );
}

#[test]
fn a_partial_mesh_leaves_out_a_face_without_a_domain() {
    let source = cube();
    let mut operation = golf_core::part::Operation::new(source).expect("the body is current");
    let mut body = operation.batch().expect("the operation is editable");
    let (plane, isometry) =
        Plane::about(Point3::ZERO, Vector3::Z, Vector3::X).expect("the axes are apart");
    let face = body
        .add_placed_face(
            &Arc::new(Placed::new(
                Surface::Plane(plane),
                golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
            )),
            true,
            Vec::new(),
            BASE_TOLERANCE,
        )
        .expect("a face may have no loops");
    own(&mut body, golf_core::part::ShellInput::Faces(vec![face]));
    let result = body
        .materialize()
        .expect("a face without loops is structurally valid");
    let face = result.face(face).expect("the face was installed");
    let body = operation.commit().expect("the fixture accepts").0;
    let partial = mesh_partial(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    let no_domain = BodyMeshError::Domain {
        face,
        error: golf_core::geometry::DomainError::NoOuterLoop,
    };
    assert_eq!(partial.failed, vec![(face, no_domain.clone())]);
    assert_eq!(partial.mesh.triangles.len(), 12);
    assert_eq!(
        mesh(&body, &TOLERANCE, UvSource::Pcurve).map(|_| ()),
        Err(no_domain)
    );
}

#[test]
fn a_partial_mesh_lists_a_face_left_with_no_triangles_as_omitted() {
    let source = cube();
    let mut operation = golf_core::part::Operation::new(source).expect("the body is current");
    let mut body = operation.batch().expect("the operation is editable");
    let empty = golf_facets::FacetBody::new(Vec::new(), Vec::new()).expect("no triangles");
    let face = body
        .add_placed_face(
            &Arc::new(Placed::new(
                Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(empty))),
                golf_spaces::Rigid::IDENTITY,
            )),
            true,
            Vec::new(),
            BASE_TOLERANCE,
        )
        .expect("a mesh face may have no loops");
    own(&mut body, golf_core::part::ShellInput::Faces(vec![face]));
    let result = body
        .materialize()
        .expect("a face without loops is structurally valid");
    let face = result.face(face).expect("the face was installed");
    let body = operation.commit().expect("the fixture accepts").0;
    let omitted = BodyMeshError::Mesh(MeshError::Omitted { face });
    let partial = mesh_partial(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    assert_eq!(partial.failed, vec![(face, omitted.clone())]);
    assert_eq!(
        mesh(&body, &TOLERANCE, UvSource::Pcurve).map(|_| ()),
        Err(omitted)
    );
}

#[test]
fn a_partial_mesh_of_a_body_that_meshes_is_its_mesh() {
    let body = capped_cylinder(2., 3.);
    let whole = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
    let partial = mesh_partial(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
    assert_eq!(partial.failed, vec![]);
    assert_eq!(partial.not_joined, vec![]);
    assert_eq!(
        (
            partial.mesh,
            partial.deviation,
            partial.over_tolerance,
            partial.record
        ),
        (
            whole.mesh,
            whole.deviation,
            whole.over_tolerance,
            whole.record
        )
    );
}

#[test]
fn a_mesh_face_against_its_triangles_is_turned_over() {
    let mut body = cube_with_mesh_top(true);
    let top = all_faces(&body)[1];
    let points = CUBE_FACES[1].map(corner).to_vec();
    let patch = golf_facets::FacetBody::new(points, vec![[0, 2, 1], [0, 3, 2]])
        .expect("the indices are in range");
    let surface = Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(patch)));
    let mut operation = golf_core::part::Operation::new(body).expect("the body is current");
    let mut edit = operation.batch().expect("the operation is editable");
    set_surface(
        &mut edit,
        top,
        Arc::new(Placed::new(surface, golf_spaces::Rigid::IDENTITY)),
        false,
    )
    .expect("the top is in the body");
    edit.materialize()
        .expect("the edit preserves body structure");
    body = operation.commit().expect("the edit accepts").0;
    let meshed = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    assert!((meshed.mesh.signed_volume() - 1.).abs() <= 1e-12);
}

/// How far a deviation of a few errors added may be from its closed form.
const ROUNDING: f64 = 1e-14;

/// Checks that `deviation` is the chord tolerance, estimated, as the faces' boundaries are measured
/// only at their own points.
fn assert_within_chord(deviation: Option<golf_spaces::Error>) {
    let deviation = deviation.expect("the faces are within the chord");
    assert!(
        (deviation.bound() - TOLERANCE.chord).abs() <= ROUNDING && !deviation.is_proven(),
        "{deviation:?}"
    );
}

#[test]
fn the_deviation_covers_a_vertex_off_its_faces_within_its_tolerance() {
    // The far corner lies 0.004 off each of its three planes, within its tolerance of 0.01.
    const OFF: f64 = 0.004;
    let place = |i| match i {
        7 => corner(7) + Vector3::splat(OFF),
        _ => corner(i),
    };
    let body = cube_placed(false, place, 0.01);
    assert_eq!(body.validate(), vec![]);
    let fine = Tolerance {
        chord: 0.001,
        ..TOLERANCE
    };
    let meshed = mesh(&body, &fine, UvSource::Pcurve).expect("the cube meshes");
    assert!(meshed.mesh.positions.contains(&place(7)));
    let deviation = meshed.deviation.expect("the faces are within the chord");
    assert!(
        deviation.bound() >= fine.chord + OFF && !deviation.is_proven(),
        "{deviation:?}"
    );
}

#[test]
fn the_deviation_covers_the_tolerances_at_a_mesh_face() {
    // The mesh face's corners may move by up to its vertices' tolerance in being joined.
    const VERTEX_TOLERANCE: f64 = 0.02;
    let body = cube_placed(true, corner, VERTEX_TOLERANCE);
    let meshed = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    assert_eq!(
        meshed.deviation,
        Some(golf_spaces::Error::estimated(VERTEX_TOLERANCE))
    );
}

#[test]
fn a_body_of_mesh_and_plane_faces_meshes_each_plane_on_its_own_and_reuses_them() {
    let body = cube_with_mesh_top(true);
    // The mesh face needs no meshing of its own.
    assert_eq!(
        golf_core::body_mesh::mesh_faces(&body, &all_faces(&body), &TOLERANCE, UvSource::Pcurve),
        Ok(5)
    );
    assert_eq!(
        golf_core::body_mesh::mesh_faces(&body, &all_faces(&body), &TOLERANCE, UvSource::Pcurve),
        Ok(0)
    );
    // The planes' kept meshes are stitched to it, not the whole body meshed again.
    let meshed = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
    assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    assert_within_chord(meshed.deviation);
}

#[test]
fn some_faces_are_meshed_alone() {
    let body = cube();
    let faces = all_faces(&body);
    assert_eq!(
        golf_core::body_mesh::mesh_faces(&body, &faces[..2], &TOLERANCE, UvSource::Pcurve),
        Ok(2)
    );
    assert!(body.holds(Level::FaceMesh, faces[1]) && !body.holds(Level::FaceMesh, faces[2]));
    // Only the bottom's and top's edges are planned, so the side between them lacks two.
    assert!(body.holds(Level::EdgePoints, faces[1]) && !body.holds(Level::EdgePoints, faces[2]));
    assert_eq!(
        golf_core::body_mesh::mesh_faces(&body, &faces, &TOLERANCE, UvSource::Pcurve),
        Ok(4)
    );
}

#[test]
fn a_capped_cylinder_is_closed_from_pcurves_or_projected_points() {
    let (r, h) = (2., 3.);
    let body = capped_cylinder(r, h);
    for uv in [UvSource::Pcurve, UvSource::Lower] {
        let meshed = mesh(&body, &TOLERANCE, uv).expect("the cylinder meshes");
        assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new(), "{uv:?}");
        let off = (meshed.mesh.signed_volume() - PI * r * r * h).abs();
        assert!(
            off <= TOLERANCE.chord * TAU * r * (r + h),
            "{uv:?}: off by {off}"
        );
        // Every point is on the cylinder or a disc.
        for p in &meshed.mesh.positions {
            let on_side = (p.x.hypot(p.y) - r).abs() <= 1e-9;
            let on_disc = p.z.abs() <= 1e-9 || (p.z - h).abs() <= 1e-9;
            assert!(on_side || on_disc, "{p:?} is off the body");
        }
    }
}

#[test]
fn a_point_of_a_face_s_parameters_is_inside_it_by_its_loops_in_any_period() {
    let (r, h) = (2., 3.);
    let body = capped_cylinder(r, h);
    let (side, _) = body.faces().next().expect("the side is the first face");
    let source = BodySource::new(&body, UvSource::Pcurve);
    let period = TAU * r;
    for (u, v, inside) in [
        (1., 1.5, true),
        (1. + period, 1.5, true),
        (1. - 3. * period, 1.5, true),
        (1., h, true),
        (1., h + 0.5, false),
        (1. + period, -0.5, false),
    ] {
        assert_eq!(source.inside(side, Point2::new(u, v)), inside, "{u}, {v}");
    }
}

/// A cylinder's side alone, whose loops start at `start` along its circumference.
fn cylinder_side(r: f64, h: f64, start: f64) -> Part {
    let mut operation =
        golf_core::part::Operation::construction().expect("a body stream is available");
    let mut body = operation.batch().expect("the operation is editable");
    let side = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(r).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let round = Line::new(TAU * r).expect("the length is positive");
    let angle = start / r;
    let edges = [0., h].map(|z| {
        let vertex = body
            .add_vertex(
                Point3::new(r * angle.cos(), r * angle.sin(), z),
                BASE_TOLERANCE,
            )
            .expect("the tolerance is a length");
        let pcurve = Pcurve::new(
            Curve::Line(round),
            golf_spaces::Rigid::new(Isometry2::translation(start, z))
                .expect("finite pcurve placement"),
        );
        let curve = SpaceCurve::on_surface(side.clone(), pcurve).expect("the depth is small");
        body.add_placed_edge(
            &Arc::new(curve),
            (Umm(0.), Umm(TAU * r)),
            [vertex; 2],
            BASE_TOLERANCE,
        )
        .expect("the vertex exists")
    });
    let coedge = |i: usize, reversed| Coedge::new(edges[i], reversed);
    let face = body
        .add_placed_face(
            &side,
            true,
            vec![vec![coedge(0, false)], vec![coedge(1, true)]],
            BASE_TOLERANCE,
        )
        .expect("each loop joins up");
    own(&mut body, golf_core::part::ShellInput::Faces(vec![face]));
    body.materialize().expect("the fixture has valid structure");
    operation.commit().expect("the fixture accepts").0
}

#[test]
fn a_point_on_the_seam_of_a_face_that_wraps_a_whole_period_is_inside_it() {
    // Loops that start half a turn from the surface's seam, so that the seam is at an edge of the
    // window they are in.
    let (r, h) = (0.4, 60.);
    let body = cylinder_side(r, h, PI * r);
    let (side, _) = body.faces().next().expect("the body has its side");
    let source = BodySource::new(&body, UvSource::Pcurve);
    let period = TAU * r;
    for v in (0..=60).map(f64::from) {
        for u in [0., period, 2. * period] {
            assert!(source.inside(side, Point2::new(u, v)), "{u}, {v}");
        }
    }
    assert!(!source.inside(side, Point2::new(0., h + 0.5)));
}

#[test]
fn a_length_limit_on_a_curved_face_bounds_every_side() {
    let (r, h) = (2., 3.);
    let limited = Tolerance {
        max_length: 0.5,
        ..TOLERANCE
    };
    let meshed =
        mesh(&capped_cylinder(r, h), &limited, UvSource::Pcurve).expect("the cylinder meshes");
    assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    let longest = meshed
        .mesh
        .triangles
        .iter()
        .flat_map(|t| {
            let [a, b, c] = t.vertices.map(|v| meshed.mesh.positions[v as usize]);
            [(b - a).length(), (c - b).length(), (a - c).length()]
        })
        .fold(0., f64::max);
    assert!(longest <= limited.max_length, "{longest}");
    assert_eq!(meshed.mesh.triangles.len(), 1_362);
}

#[test]
fn a_body_of_mesh_faces_meshes_to_its_own_triangles() {
    let points = (0..8).map(corner).collect::<Vec<_>>();
    let triangles = CUBE_FACES
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]].map(|t| t.map(|i| i as u32)))
        .collect();
    let facets = golf_facets::FacetBody::new(points, triangles).expect("the indices are in range");
    let body = golf_core::part::from_facets(&facets, 0.5).expect("the cube converts");
    let meshed = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
    assert_eq!(meshed.mesh.triangles.len(), 12);
    assert_eq!(meshed.mesh.positions.len(), 8);
    assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    assert!((meshed.mesh.signed_volume() - 1.).abs() <= 1e-12);
}

fn all_faces(body: &golf_core::part::Part) -> Vec<golf_core::part::FaceKey> {
    body.faces().map(|(f, _)| f).collect()
}

#[test]
fn raising_a_vertex_tolerance_meshes_only_the_faces_at_it_again() {
    let raise = |body: &mut Part, index: usize, to: f64| {
        let vertex = body
            .vertices()
            .nth(index)
            .expect("the cube has eight vertices")
            .0;
        body.edit(|operation| {
            let mut batch = operation.batch()?;
            let vertex = batch.vertex(vertex)?;
            batch.raise_vertex_tolerance(vertex, to, golf_core::part::Reason::Gap)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the tolerance edit accepts");
    };
    let mut body = cube();
    // The body's largest vertex tolerance is set by another vertex, so it does not change.
    raise(&mut body, 7, 1e-6);
    assert_eq!(
        golf_core::body_mesh::mesh_faces(&body, &all_faces(&body), &TOLERANCE, UvSource::Pcurve),
        Ok(6)
    );
    raise(&mut body, 0, 2e-7);
    // The three faces at the vertex, and only they, are meshed again.
    assert_eq!(
        golf_core::body_mesh::mesh_faces(&body, &all_faces(&body), &TOLERANCE, UvSource::Pcurve),
        Ok(3)
    );
    // So too where the vertex's tolerance is the body's largest.
    raise(&mut body, 7, 1e-5);
    assert_eq!(
        golf_core::body_mesh::mesh_faces(&body, &all_faces(&body), &TOLERANCE, UvSource::Pcurve),
        Ok(3)
    );
    let mut fresh = cube();
    raise(&mut fresh, 7, 1e-5);
    raise(&mut fresh, 0, 2e-7);
    let warm = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    let cold = mesh(&fresh, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    assert_eq!(
        triangles_in_space(&warm.mesh),
        triangles_in_space(&cold.mesh)
    );
    assert_eq!(
        warm.mesh
            .triangles
            .iter()
            .map(|triangle| triangle.normals)
            .collect::<Vec<_>>(),
        cold.mesh
            .triangles
            .iter()
            .map(|triangle| triangle.normals)
            .collect::<Vec<_>>()
    );
}

/// A finer tolerance than [`TOLERANCE`], and one with the same chord and an angle.
const FINER: Tolerance = Tolerance {
    chord: 0.005,
    angle: 0.,
    max_length: 0.,
};
const TURNED: Tolerance = Tolerance {
    chord: 0.01,
    angle: 0.3,
    max_length: 0.,
};

/// How many faces a mesh of `body` at `tolerance` meshed rather than took as kept.
fn made(body: &Part, tolerance: &Tolerance) -> usize {
    mesh(body, tolerance, UvSource::Pcurve)
        .expect("the body meshes")
        .made
}

#[test]
fn the_base_and_one_refined_result_are_kept_and_a_new_tolerance_replaces_only_the_refined() {
    let body = capped_cylinder(2., 3.);
    let base = golf_core::body_mesh::base_tolerance(&body);
    assert_eq!(made(&body, &base), 3);
    assert!(
        body.faces()
            .all(|(f, _)| body.holds(Level::FaceMesh, f) && body.holds(Level::EdgePoints, f))
    );
    // Then refined, then the same refined: each face meshed once for each.
    assert_eq!(
        [&TOLERANCE, &TOLERANCE, &base].map(|t| made(&body, t)),
        [3, 0, 0]
    );
    // A finer tolerance, and one turning by an angle, each replace the refined result and leave
    // the base.
    assert_eq!(
        [&FINER, &FINER, &base, &TOLERANCE, &TURNED, &base].map(|t| made(&body, t)),
        [3, 0, 0, 3, 3, 0]
    );
    // Each face keeps one result for each slot.
    let faces = all_faces(&body);
    assert_eq!(
        golf_core::body_mesh::mesh_faces(&body, &faces, &TURNED, UvSource::Pcurve),
        Ok(0)
    );
}

/// The unit cube with its first face facing in, which meshes face by face but whose joined mesh
/// uses that face's sides twice the same way.
fn cube_turned() -> Part {
    let mut faces = CUBE_FACES;
    faces[0].reverse();
    cube_of(faces, false, corner, BASE_TOLERANCE)
}

#[test]
fn a_failed_request_keeps_no_edge_points_and_both_kept_results() {
    let body = cube_turned();
    let invalid = |t: &Tolerance| {
        matches!(
            mesh(&body, t, UvSource::Pcurve),
            Err(BodyMeshError::Mesh(MeshError::Invalid(_)))
        )
    };
    assert!(invalid(&TOLERANCE));
    assert!(body.faces().all(|(f, _)| !body.holds(Level::EdgePoints, f)));
    let base = golf_core::body_mesh::base_tolerance(&body);
    let faces = all_faces(&body);
    for t in [&base, &TOLERANCE] {
        assert_eq!(
            golf_core::body_mesh::mesh_faces(&body, &faces, t, UvSource::Pcurve),
            Ok(6)
        );
    }
    assert!(invalid(&FINER));
    for t in [&base, &TOLERANCE] {
        assert_eq!(
            golf_core::body_mesh::mesh_faces(&body, &faces, t, UvSource::Pcurve),
            Ok(0)
        );
    }
}

#[test]
fn a_result_is_the_same_whatever_was_asked_for_before() {
    let fresh = |t: &Tolerance| {
        mesh(&capped_cylinder(2., 3.), t, UvSource::Pcurve)
            .expect("the body meshes")
            .mesh
    };
    let body = capped_cylinder(2., 3.);
    let base = golf_core::body_mesh::base_tolerance(&body);
    for t in [&base, &FINER, &TURNED, &TOLERANCE, &base] {
        let _ = made(&body, t);
    }
    for t in [&TOLERANCE, &base, &FINER] {
        let asked = mesh(&body, t, UvSource::Pcurve).expect("the body meshes");
        assert_eq!(asked.mesh, fresh(t));
    }
}

#[test]
fn requests_at_once_from_several_threads_each_get_their_own_result() {
    let body = capped_cylinder(2., 3.);
    let base = golf_core::body_mesh::base_tolerance(&body);
    let asked = [base, TOLERANCE, FINER, base, TURNED];
    let meshes = std::thread::scope(|s| {
        let handles = asked
            .iter()
            .map(|t| s.spawn(|| mesh(&body, t, UvSource::Pcurve).map(|m| m.mesh)))
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|h| h.join().expect("no request panics"))
            .collect::<Vec<_>>()
    });
    for (t, found) in asked.iter().zip(meshes) {
        let alone = mesh(&capped_cylinder(2., 3.), t, UvSource::Pcurve).map(|m| m.mesh);
        assert_eq!(found, alone);
    }
    // The base is kept whichever refined request was last.
    assert_eq!(made(&body, &base), 0);
}

#[test]
fn a_colour_edit_keeps_every_mesh() {
    let mut body = capped_cylinder(2., 3.);
    assert_eq!(made(&body, &TOLERANCE), 3);
    let face = all_faces(&body)[0];
    let colour = golf_core::part::Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    {
        let mut operation = golf_core::part::Operation::new(body).expect("the body is current");
        let mut edit = operation.batch().expect("the operation is editable");
        edit.set_colour(Some(colour))
            .expect("the operation is editable");
        {
            let face = edit.face(face).expect("the face belongs to the body");
            edit.set_face_colour(face, Some(colour))
        }
        .expect("the face is in the body");
        edit.materialize()
            .expect("the edit preserves body structure");
        body = operation.commit().expect("the edit accepts").0;
    }
    assert_eq!(made(&body, &TOLERANCE), 0);
}

/// The body's faces added in the opposite order, its vertices and edges as they were.
fn faces_reversed(body: &Part) -> Part {
    let mut operation =
        golf_core::part::Operation::construction().expect("a body stream is available");
    let mut out = operation.batch().expect("the operation is editable");
    let vertices = body
        .vertices()
        .map(|(v, rec)| {
            (
                v,
                out.add_vertex(rec.point_local(), rec.tolerance())
                    .expect("the tolerance is a length"),
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    let edges = body
        .edges()
        .map(|(e, rec)| {
            let ends = rec.ends().map(|v| vertices[&v]);
            let made = out
                .add_placed_edge(&rec.owned_curve_local(), rec.range(), ends, rec.tolerance())
                .expect("the vertices exist");
            (e, made)
        })
        .collect::<std::collections::HashMap<_, _>>();
    let faces = body.faces().collect::<Vec<_>>();
    let mut members = Vec::new();
    for (_, rec) in faces.into_iter().rev() {
        let loops = rec
            .loops()
            .iter()
            .map(|l| {
                l.iter()
                    .map(|c| c.clone().with_edge(edges[&c.edge_key()]))
                    .collect()
            })
            .collect();
        let face = out
            .add_placed_face(
                &rec.owned_surface_local(),
                rec.same_sense(),
                loops,
                rec.tolerance(),
            )
            .expect("the loops join up");
        members.push(face);
    }
    own(&mut out, golf_core::part::ShellInput::Faces(members));
    out.materialize().expect("the fixture has valid structure");
    operation.commit().expect("the fixture accepts").0
}

/// The mesh's triangles by their corners' coordinates, each turned to start at its least corner.
fn triangles_in_space(
    mesh: &golf_core::mesh::Mesh<golf_core::part::FaceKey>,
) -> Vec<[[u64; 3]; 3]> {
    let mut found = mesh
        .triangles
        .iter()
        .map(|t| {
            let corners = t
                .vertices
                .map(|v| mesh.positions[v as usize].to_array().map(f64::to_bits));
            let least = (0..3).min_by_key(|&k| corners[k]).unwrap_or(0);
            [0, 1, 2].map(|k| corners[(least + k) % 3])
        })
        .collect::<Vec<_>>();
    found.sort();
    found
}

#[test]
fn the_mesh_is_the_same_on_one_thread_or_eight_and_with_the_faces_in_another_order() {
    let on = |threads: usize, body: &Part| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("the pool builds")
            .install(|| mesh(body, &TOLERANCE, UvSource::Pcurve))
            .expect("the body meshes")
            .mesh
    };
    let one = on(1, &capped_cylinder(2., 3.));
    assert_eq!(on(8, &capped_cylinder(2., 3.)), one);
    let reversed = on(8, &faces_reversed(&capped_cylinder(2., 3.)));
    assert_eq!(triangles_in_space(&reversed), triangles_in_space(&one));
}

/// The torus of the strict-angle test: its radii, and the chord and angle asked for.
const TORUS_RADII: (f64, f64) = (10., 2.);
const TORUS_CHORD: f64 = 0.05;
const TORUS_ANGLE: f64 = 0.2;
/// How far past the angle asked for a measured angle may be, by rounding.
const ANGLE_ROUNDING: f64 = 1e-12;

/// A whole torus of [`TORUS_RADII`], one face with no edges.
fn torus() -> Part {
    let (major, minor) = TORUS_RADII;
    let mut operation =
        golf_core::part::Operation::construction().expect("a body stream is available");
    let mut body = operation.batch().expect("the operation is editable");
    let face = body
        .add_placed_face(
            &Arc::new(Placed::new(
                Surface::Torus(
                    golf_core::geometry::Torus::new(major, minor).expect("a ring torus"),
                ),
                golf_spaces::Rigid::IDENTITY,
            )),
            true,
            Vec::new(),
            BASE_TOLERANCE,
        )
        .expect("a torus is bounded by its periods");
    own(&mut body, golf_core::part::ShellInput::Faces(vec![face]));
    body.materialize().expect("the fixture has valid structure");
    operation.commit().expect("the fixture accepts").0
}

#[test]
fn a_mesh_with_no_chord_limit_has_no_deviation_bound() {
    let by_angle = Tolerance::new(0., 0.6);
    let meshed = mesh(&torus(), &by_angle, UvSource::Pcurve).expect("the torus meshes");
    assert_eq!(meshed.deviation, None);
    let meshed_event = Event {
        kind: EventKind::Approximation,
        what: "body meshed".into(),
        requested: None,
        achieved: golf_spaces::Error::estimated(f64::INFINITY),
    };
    assert_eq!(meshed.record, Record::of(meshed_event));
    // So too with edges, whose plans have errors of their own.
    let by_length = Tolerance {
        max_length: 0.3,
        ..Tolerance::new(0., 0.)
    };
    let meshed = mesh(&cube(), &by_length, UvSource::Pcurve).expect("the cube meshes");
    assert_eq!(meshed.deviation, None);
}

#[test]
fn a_body_is_closed_where_its_edges_are_used_twice_and_its_faces_without_loops_are_closed() {
    let closed = |body: &Part| BodySource::new(body, UvSource::Pcurve).closed();
    assert!(closed(&cube()) && closed(&torus()));
    assert!(!closed(&Part::new().expect("a body stream is available")));
    let source = cube();
    let mut operation = golf_core::part::Operation::new(source).expect("the body is current");
    let mut unused = operation.batch().expect("the operation is editable");
    let ends = [Point3::new(2., 0., 0.), Point3::new(3., 0., 0.)].map(|point| {
        unused
            .add_vertex(point, BASE_TOLERANCE)
            .expect("the tolerance is positive")
    });
    let curve = Arc::new(SpaceCurve::free(
        Curve::Line(Line::new(1.).expect("the length is positive")),
        golf_spaces::Rigid::new(Isometry3::translation(2., 0., 0.)).expect("finite placement"),
    ));
    let edge = unused
        .add_placed_edge(&curve, (Umm(0.), Umm(1.)), ends, BASE_TOLERANCE)
        .expect("the endpoints exist");
    own(&mut unused, golf_core::part::ShellInput::Wire(vec![edge]));
    unused
        .materialize()
        .expect("an orphan edge is structurally valid");
    let unused = operation.commit().expect("the fixture accepts").0;
    assert!(!closed(&unused));
    // A tetrahedron as one smooth mesh face with no loops, and with one triangle missing, which
    // leaves a face bounded by edges used once.
    let points = vec![Point3::ZERO, Point3::X, Point3::Y, Point3::Z];
    let triangles = vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]];
    let smooth = |triangles: Vec<[u32; 3]>| {
        let facets = golf_facets::FacetBody::new(points.clone(), triangles)
            .expect("the indices are in range");
        golf_core::part::from_facets(&facets, PI).expect("the tetrahedron converts")
    };
    let whole = smooth(triangles.clone());
    assert!(closed(&whole));
    let meshed = mesh(&whole, &TOLERANCE, UvSource::Pcurve).expect("the tetrahedron meshes");
    assert_eq!(meshed.mesh.triangles.len(), 4);
    assert!(!closed(&smooth(triangles[..3].to_vec())));
}

#[test]
fn a_torus_meets_the_angle_asked_for_on_every_triangle_and_side() {
    let (major, minor) = TORUS_RADII;
    let body = torus();
    let tolerance = Tolerance::new(TORUS_CHORD, TORUS_ANGLE);
    let meshed = mesh(&body, &tolerance, UvSource::Pcurve)
        .expect("the torus meshes")
        .mesh;
    assert_eq!(meshed.open_edges(), Vec::<[u32; 2]>::new());
    let normal = |p: Point3| {
        let radius = p.x.hypot(p.y);
        Vector3::new(p.x - major * p.x / radius, p.y - major * p.y / radius, p.z).normalize()
    };
    for t in &meshed.triangles {
        let [a, b, c] = t.vertices.map(|v| meshed.positions[v as usize]);
        let facet = (b - a).cross(c - a).normalize();
        for p in [a, b, c] {
            assert!(facet.angle(normal(p)) <= TORUS_ANGLE + ANGLE_ROUNDING);
        }
        for (p, q) in [(a, b), (b, c), (c, a)] {
            assert!(normal(p).angle(normal(q)) <= TORUS_ANGLE + ANGLE_ROUNDING);
        }
        // A grid of points over the triangle, not only its corners and sides.
        for i in 0..=4 {
            for j in 0..=4 - i {
                let k = 4 - i - j;
                let p = (a * i as f64 + b * j as f64 + c * k as f64) / 4.;
                let off = ((p.x.hypot(p.y) - major).hypot(p.z) - minor).abs();
                assert!(off <= TORUS_CHORD, "a point {off} from the torus");
            }
        }
    }
}

/// How far a point of the mesh can be from its face's surface at its corner's parameters.
const AT_PARAMETERS: f64 = 1e-6;

/// Checks that every triangle of `body`'s mesh has parameters, whose surface points are its corners,
/// and every point an origin; returns the edges that points shared by two faces are on.
fn check_provenance(body: &Part) -> std::collections::BTreeSet<golf_core::part::EdgeKey> {
    let uv = UvSource::Pcurve;
    let (meshed, provenance) = mesh_with_provenance(body, &TOLERANCE, uv).expect("the body meshes");
    assert_eq!(
        meshed.mesh,
        mesh(body, &TOLERANCE, uv).expect("the body meshes").mesh
    );
    assert_eq!(provenance.origins.len(), meshed.mesh.positions.len());
    assert_eq!(provenance.corner_uvs.len(), meshed.mesh.triangles.len());
    let source = BodySource::new(body, uv);
    let mut faces_of = std::collections::HashMap::<u32, std::collections::BTreeSet<_>>::new();
    for (t, uvs) in meshed.mesh.triangles.iter().zip(&provenance.corner_uvs) {
        let golf_core::mesh::FaceSource::Surface { .. } = source.face(t.face) else {
            continue;
        };
        let query = body.face(t.face).expect("owned face");
        let surface = query.surface().expect("placed surface");
        let uvs = uvs.expect("a triangle of a surface face has its corners' parameters");
        for (&v, q) in t.vertices.iter().zip(uvs) {
            let off = (surface.point(golf_core::geometry::UVmm(q))
                - meshed.mesh.positions[v as usize])
                .length();
            assert!(
                off <= AT_PARAMETERS,
                "a corner is {off} from its surface at its parameters"
            );
            faces_of.entry(v).or_default().insert(t.face);
        }
    }
    let mut edges = std::collections::BTreeSet::new();
    for (v, faces) in faces_of {
        match provenance.origins[v as usize] {
            PointOrigin::Vertex(vertex) => {
                let at = body
                    .vertex_query(vertex)
                    .expect("the vertex exists")
                    .point()
                    .expect("placed vertex")
                    .raw();
                assert_eq!(at, meshed.mesh.positions[v as usize]);
            }
            PointOrigin::Edge { edge, t } => {
                let at = body
                    .edge(edge)
                    .expect("the edge exists")
                    .curve()
                    .expect("placed edge")
                    .point(Umm(t));
                assert!((at - meshed.mesh.positions[v as usize]).length() <= AT_PARAMETERS);
                if faces.len() >= 2 {
                    edges.insert(edge);
                }
            }
            PointOrigin::Pole | PointOrigin::Interior { .. } => {}
        }
    }
    edges
}

#[test]
fn a_cube_s_corners_are_vertices_with_parameters_in_their_faces() {
    let body = cube();
    let (meshed, provenance) =
        mesh_with_provenance(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    assert!(
        provenance
            .origins
            .iter()
            .all(|o| matches!(o, PointOrigin::Vertex(_)))
    );
    assert_eq!(provenance.corner_uvs.len(), meshed.mesh.triangles.len());
    assert_eq!(provenance.dropped, vec![]);
    assert!(check_provenance(&body).is_empty());
}

#[test]
fn a_cylinder_s_edge_points_are_one_edge_and_parameter_for_the_side_and_the_disc() {
    let body = capped_cylinder(2., 3.);
    assert_eq!(check_provenance(&body).len(), 2);
}

#[test]
fn rigid_moves_transfer_completed_parameter_plans() {
    for warm_before in [false, true] {
        let body = cube();
        let mut moved = body;
        let body = moved.snapshot().expect("complete part snapshot");
        let edge = body.edges().next().expect("the cube has edges").0;
        if warm_before {
            mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the source cube meshes");
        }
        let parameters = body.edge_parameters(edge).expect("the edge exists");
        assert_eq!(parameters.is_set(), Ok(warm_before));
        let mut reference = body.fork().expect("independent fork").0;
        let reference_faces = all_faces(&reference);
        reference
            .release(golf_core::part::Kept::EdgePoints, &reference_faces)
            .expect("idle cache maintenance succeeds");
        reference
            .release(golf_core::part::Kept::FaceMesh, &reference_faces)
            .expect("idle cache maintenance succeeds");
        let original_mesh = mesh(&reference, &TOLERANCE, UvSource::Pcurve)
            .expect("the independently cached source cube meshes")
            .mesh;
        let placement = Isometry3::from_parts(
            Vector3::new(2., 3., 4.),
            golf_spaces::real::rotation3(Vector3::X, 0.4),
        );
        let held_plan = parameters.value().expect("valid source context");

        let (_, movement) = moved
            .edit(|op| op.move_by(&placement))
            .expect("the placement is rigid");
        let edge = movement
            .edge(edge)
            .expect("the map is valid")
            .expect("movement retains the edge");
        let moved_parameters = moved.edge_parameters(edge).expect("moved parameters");
        let held = held_plan;
        let transferred = moved_parameters.value().expect("valid moved context");
        assert_eq!(transferred.is_some(), warm_before);
        if let (Some(held), Some(transferred)) = (held, transferred) {
            assert!(Arc::ptr_eq(&held, &transferred));
        }
        let warm = mesh(&moved, &TOLERANCE, UvSource::Pcurve).expect("the moved cube meshes");
        assert_eq!(parameters.is_set(), Ok(true));
        assert_eq!(
            mesh(&body, &TOLERANCE, UvSource::Pcurve)
                .expect("the original still meshes")
                .mesh,
            original_mesh,
        );
        let mut cold = moved.fork().expect("independent fork").0;
        let faces = all_faces(&cold);
        cold.release(golf_core::part::Kept::EdgePoints, &faces)
            .expect("idle cache maintenance succeeds");
        cold.release(golf_core::part::Kept::FaceMesh, &faces)
            .expect("idle cache maintenance succeeds");
        assert!(
            !cold
                .edge_parameters(edge)
                .expect("cold parameters")
                .is_set()
                .expect("valid context")
        );
        assert_eq!(parameters.is_set(), Ok(true));
        let fresh = mesh(&cold, &TOLERANCE, UvSource::Pcurve).expect("the cold moved cube meshes");
        if warm_before {
            assert_eq!(warm.made, 0);
        }
        assert_eq!(fresh.made, faces.len());
        assert_eq!(warm.mesh.positions, fresh.mesh.positions);
        for result in [&warm.mesh, &fresh.mesh] {
            const NORMAL_ROUNDING: f64 = 1e-14;
            assert_eq!(result.triangles.len(), 12);
            assert_eq!(result.open_edges(), Vec::<[u32; 2]>::new());
            for &face in &faces {
                assert_eq!(
                    result
                        .triangles
                        .iter()
                        .filter(|triangle| triangle.face == face)
                        .count(),
                    2
                );
            }
            for triangle in &result.triangles {
                let [a, b, c] = triangle
                    .vertices
                    .map(|index| result.positions[index as usize]);
                let outward = (b - a).cross(c - a).normalize();
                let view = moved.face(triangle.face).expect("the triangle face exists");
                let normal = view
                    .surface()
                    .expect("placed surface")
                    .normal(golf_core::geometry::UVmm(Point2::ZERO));
                let expected = if view.same_sense() { normal } else { -normal };
                assert!((outward - expected).length() <= NORMAL_ROUNDING);
                assert!(
                    triangle
                        .normals
                        .iter()
                        .all(|normal| (*normal - expected).length() <= NORMAL_ROUNDING)
                );
            }
        }
        assert!(check_provenance(&moved).is_empty());
        assert!(check_provenance(&cold).is_empty());
    }
}

#[test]
fn pose_edits_transfer_completed_parameter_plans() {
    for warm_before in [false, true] {
        let before = cube();
        let mut after = before;
        let before = after.snapshot().expect("complete part snapshot");
        let (edge, view) = before.edges().next().expect("the cube has edges");
        let placement = view
            .placement_local
            .compose(
                golf_spaces::Rigid::new(Isometry3::from_parts(
                    Vector3::ZERO,
                    golf_spaces::real::rotation3(Vector3::X, 0.4),
                ))
                .expect("finite motion"),
            )
            .expect("finite composition");
        let parameters = before.edge_parameters(edge).expect("source parameters");
        let parents = before
            .edge_faces(edge)
            .expect("the edge belongs to the body")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        let source_domains = parents
            .iter()
            .map(|&face| {
                before
                    .face(face)
                    .expect("the parent exists")
                    .domain()
                    .expect("the source domain closes")
            })
            .collect::<Vec<_>>();
        if warm_before {
            mesh(&before, &TOLERANCE, UvSource::Pcurve).expect("the source meshes");
        }
        assert_eq!(parameters.is_set(), Ok(warm_before));
        let held_plan = parameters.value().expect("valid original context");

        let (_, versions) = after
            .edit(|body| {
                let rec = body.part()?.edge(edge)?;
                let (curve, range) = (rec.curve.key, rec.range());
                let mut edit = body.batch()?;
                let edge = edit.edge(edge)?;
                let curve = edit.curve(curve)?;
                edit.set_edge_curve(edge, curve, placement, range)?;
                edit.materialize()?;
                Ok::<_, golf_core::part::OperationError>(())
            })
            .expect("the pose edit publishes");
        let updated_edge = versions
            .edge(edge)
            .expect("the map is valid")
            .expect("the edge remains");
        assert_ne!(updated_edge, edge);
        let current_parameters = after
            .edge_parameters(updated_edge)
            .expect("updated parameters");
        assert_eq!(current_parameters.is_set(), Ok(warm_before));
        if warm_before {
            let held = held_plan.expect("warm plan");
            let transferred = current_parameters
                .value()
                .expect("valid current context")
                .expect("transferred plan");
            assert!(Arc::ptr_eq(&held, &transferred));
        }
        assert_eq!(parameters.is_set(), Ok(warm_before));
        for (&face, source_domain) in parents.iter().zip(&source_domains) {
            let updated = versions
                .face(face)
                .expect("the map is valid")
                .expect("the face remains");
            after
                .face(updated)
                .expect("the updated parent exists")
                .domain()
                .expect("the edit installs the updated parent's domain");
            let kept = before
                .face(face)
                .expect("the source parent exists")
                .domain()
                .expect("the source domain closes");
            assert!(Arc::ptr_eq(source_domain, &kept));
        }
        assert_eq!(after.validate(), Vec::new());
        let cached = mesh(&after, &TOLERANCE, UvSource::Pcurve).expect("the edited body meshes");
        assert_eq!(parameters.is_set(), Ok(warm_before));
        let mut cold = after.fork().expect("independent fork").0;
        let faces = all_faces(&cold);
        cold.release(golf_core::part::Kept::EdgePoints, &faces)
            .expect("idle cache maintenance succeeds");
        cold.release(golf_core::part::Kept::FaceMesh, &faces)
            .expect("idle cache maintenance succeeds");
        let rebuilt =
            mesh(&cold, &TOLERANCE, UvSource::Pcurve).expect("the uncached edited body meshes");
        assert_eq!(cached.mesh, rebuilt.mesh);
        assert_eq!(before.validate(), Vec::new());
    }
}

#[test]
fn reused_meshes_use_current_face_keys_after_a_colour_edit() {
    let body = cube();
    let mut changed = body;
    let body = changed.snapshot().expect("complete part snapshot");
    let old = mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the original cube meshes");
    assert_eq!(old.made, 6);
    let face = all_faces(&body)[0];
    let colour = golf_core::part::Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };

    let (_, versions) = changed
        .edit(|next| {
            let mut edit = next.batch()?;
            let face = edit.face(face)?;
            edit.set_face_colour(face, Some(colour))?;
            edit.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the colour edit publishes");
    assert_eq!(
        versions
            .face(face)
            .expect("the map is valid")
            .expect("the face remains"),
        face
    );
    let current = mesh(&changed, &TOLERANCE, UvSource::Pcurve).expect("the published cube meshes");
    let expected = changed
        .faces()
        .map(|(key, _)| key)
        .collect::<std::collections::BTreeSet<_>>();
    let actual = current
        .mesh
        .triangles
        .iter()
        .map(|triangle| triangle.face)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(actual, expected);
    assert_eq!(current.made, 0);
}

#[test]
fn tolerance_maximum_edits_match_fresh_meshes() {
    for kind in 0..3 {
        let body = capped_cylinder(2., 3.);
        let mut changed = body;
        let body = changed.snapshot().expect("complete part snapshot");
        mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the original cylinder meshes");
        let face = all_faces(&body)[0];
        let edge = body
            .face(face)
            .expect("the face exists")
            .edges()
            .expect("the face has edges")[0];
        let vertex = body.edge(edge).expect("the edge exists").ends()[0];

        changed
            .edit(|operation| {
                let mut batch = operation.batch()?;
                match kind {
                    0 => {
                        let reference = batch.vertex(vertex)?;
                        batch.set_vertex_tolerance(reference, BASE_TOLERANCE, true)?;
                    }
                    1 => {
                        let reference = batch.edge(edge)?;
                        batch.set_edge_tolerance(reference, BASE_TOLERANCE, true)?;
                    }
                    _ => {
                        let reference = batch.face(face)?;
                        batch.set_face_tolerance(reference, BASE_TOLERANCE, true)?;
                    }
                }
                batch.materialize()?;
                Ok::<_, golf_core::part::OperationError>(())
            })
            .expect("the maximum mark accepts");
        let kept =
            mesh(&changed, &TOLERANCE, UvSource::Pcurve).expect("the marked cylinder meshes");
        assert_eq!(kept.made, 0);
        let mut cold = changed.fork().expect("independent fork").0;
        let faces = all_faces(&cold);
        cold.release(golf_core::part::Kept::EdgePoints, &faces)
            .expect("idle maintenance");
        cold.release(golf_core::part::Kept::FaceMesh, &faces)
            .expect("idle maintenance");
        let fresh = mesh(&cold, &TOLERANCE, UvSource::Pcurve).expect("the cold cylinder meshes");
        assert_eq!(kept.mesh, fresh.mesh);
    }
}

fn set_surface(
    batch: &mut golf_core::part::Batch<'_>,
    key: golf_core::part::FaceKey,
    surface: Arc<Placed<Surface>>,
    sense: bool,
) -> Result<(), golf_core::part::OperationError> {
    let face = batch.face(key)?;
    let support = batch.add_surface(surface.geometry.clone())?;
    batch.set_face_surface(face, support, surface.isometry, sense)
}

#[test]
fn metadata_rekeys_bind_late_meshes_to_each_snapshot() {
    let before = cube();
    let mut after = before;
    let before = after.snapshot().expect("complete part snapshot");
    let vertex = before.vertices().next().expect("the cube has vertices").0;
    assert!(
        all_faces(&before)
            .iter()
            .all(|&face| !before.holds(Level::FaceMesh, face))
    );

    after
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let vertex = batch.vertex(vertex)?;
            batch.set_vertex_tolerance(vertex, BASE_TOLERANCE, true)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
        .expect("the maximum mark accepts");
    let mut meshes = Vec::new();
    for body in [&after, &before] {
        let (meshed, provenance) = mesh_with_provenance(body, &TOLERANCE, UvSource::Pcurve)
            .expect("late meshing binds the current records");
        assert_eq!(meshed.mesh.triangles.len(), 12);
        for origin in provenance.origins {
            match origin {
                PointOrigin::Vertex(vertex) => {
                    body.vertex(vertex)
                        .expect("the origin is this snapshot's vertex");
                }
                PointOrigin::Edge { edge, .. } => {
                    body.edge(edge).expect("the origin is this snapshot's edge");
                }
                PointOrigin::Interior { face } => {
                    body.face(face).expect("the origin is this snapshot's face");
                }
                PointOrigin::Pole => panic!("the cube has no poles"),
            }
        }
        assert!(
            meshed
                .mesh
                .triangles
                .iter()
                .all(|triangle| body.face(triangle.face).is_ok())
        );
        meshes.push(triangles_in_space(&meshed.mesh));
    }
    assert_eq!(meshes[0], meshes[1]);
}

#[test]
fn recolouring_keeps_the_same_completed_mesh() {
    let before = cube();
    let mut after = before;
    let before = after.snapshot().expect("complete part snapshot");
    mesh(&before, &TOLERANCE, UvSource::Pcurve).expect("the original cube meshes");
    let original_face = before.faces().next().expect("the cube has faces").0;

    let (face, _) = after
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(original_face)?;
            batch.set_face_colour(
                face,
                Some(golf_core::part::Colour {
                    red: 1.,
                    green: 0.,
                    blue: 0.,
                    alpha: None,
                }),
            )?;
            batch.materialize()?.face(face)
        })
        .expect("the face colour changes");
    assert_eq!(face, original_face);
    let slot = after.face_mesh(face).expect("the face has a mesh slot");
    let transferred = slot
        .value()
        .expect("the context is valid")
        .expect("the completed mesh transfers");
    let first = mesh_with_provenance(&after, &TOLERANCE, UvSource::Pcurve)
        .expect("the transferred meshes bind to the moved records")
        .0;
    assert_eq!(first.made, 0);
    let rebound = slot
        .value()
        .expect("the context is valid")
        .expect("the rebound mesh is retained");
    assert!(Arc::ptr_eq(&transferred, &rebound));
    let second = mesh_with_provenance(&after, &TOLERANCE, UvSource::Pcurve)
        .expect("the retained rebound meshes are reused")
        .0;
    assert_eq!(second.made, 0);
    assert!(Arc::ptr_eq(
        &rebound,
        &slot
            .value()
            .expect("the context is valid")
            .expect("the same rebound mesh is retained")
    ));
    assert_eq!(
        triangles_in_space(&first.mesh),
        triangles_in_space(&second.mesh)
    );
}

#[test]
fn each_body_uses_its_own_base_chord() -> Result<(), Box<dyn std::error::Error>> {
    let part = cube();
    let key = part.bodies().next().expect("one cube").0;
    let old = Tolerance::new(0.01 * golf_core::body_mesh::size(&part), 0.5);
    assert_eq!(golf_core::body_mesh::body_base_tolerance(&part, key)?, old);
    assert_eq!(
        golf_core::body_mesh::base_mesh(&part, UvSource::Pcurve)?.mesh,
        mesh(&part, &old, UvSource::Pcurve)?.mesh
    );

    let mut operation = golf_core::part::Operation::construction()?;
    let mut batch = operation.batch()?;
    for radius in [1., 8.] {
        let surface = Arc::new(Placed::new(
            Surface::Sphere(golf_core::geometry::Sphere::new(radius)?),
            golf_spaces::Rigid::IDENTITY,
        ));
        let face = batch.add_placed_face(&surface, true, Vec::new(), BASE_TOLERANCE)?;
        own(&mut batch, golf_core::part::ShellInput::Faces(vec![face]));
    }
    batch.materialize()?;
    let mut part = operation.commit()?.0;
    let keys = part.bodies().map(|(key, _)| key).collect::<Vec<_>>();
    let small = golf_core::body_mesh::body_base_tolerance(&part, keys[0])?;
    let big = golf_core::body_mesh::body_base_tolerance(&part, keys[1])?;
    assert!((big.chord / small.chord - 8.).abs() < BASE_TOLERANCE);
    assert_eq!(golf_core::body_mesh::base_tolerance(&part), small);
    let both = golf_core::body_mesh::base_mesh(&part, UvSource::Pcurve)?;
    assert!(both.mesh.triangles.len() > 1);
    assert_eq!(
        golf_core::body_mesh::base_mesh(&part, UvSource::Pcurve)?.made,
        0
    );
    let local_mesh =
        golf_core::body_mesh::body_mesh_with_provenance(&part, keys[1], &big, UvSource::Pcurve)?
            .0
            .mesh;
    let (_, changes) = part.edit(|op| {
        op.move_owner_by(
            golf_core::part::Owner::Body(keys[1]),
            &golf_spaces::Isometry3::translation(128., 0., 0.),
        )
    })?;
    assert_eq!(changes.body(keys[0])?, Some(keys[0]));
    let moved = changes.body(keys[1])?.expect("the translated sphere");
    assert_eq!(
        golf_core::body_mesh::body_base_tolerance(&part, moved)?,
        big
    );
    assert_eq!(golf_core::body_mesh::base_tolerance(&part), small);
    let after =
        golf_core::body_mesh::body_mesh_with_provenance(&part, moved, &big, UvSource::Pcurve)?.0;
    assert_eq!(after.made, 0);
    assert_eq!(after.mesh, local_mesh);
    let placed = golf_core::body_mesh::base_mesh(&part, UvSource::Pcurve)?;
    assert_eq!(placed.made, 0);
    assert_eq!(placed.mesh.triangles, both.mesh.triangles);
    assert_ne!(placed.mesh.positions, both.mesh.positions);
    Ok(())
}

#[test]
fn reversed_cut_piece_on_cylinder_shares_seam_vertices_and_exact_parameters() {
    const RADIUS: f64 = 1.;
    const HEIGHT: f64 = 2.;
    const VOLUME_TOL: f64 = 0.05;
    let mut operation = golf_core::part::Operation::construction().expect("construction stream");
    let mut body = operation.batch().expect("editable batch");
    let side = Arc::new(Placed::new(
        Surface::Cylinder(Cylinder::new(RADIUS).expect("cylinder radius")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let v0 = body
        .add_vertex(Point3::new(RADIUS, 0., 0.), BASE_TOLERANCE)
        .expect("bottom seam vertex");
    let v1 = body
        .add_vertex(Point3::new(RADIUS, 0., HEIGHT), BASE_TOLERANCE)
        .expect("top seam vertex");
    let bottom_c = Arc::new(SpaceCurve::free(
        Curve::Circle(Circle::full(RADIUS).expect("bottom circle")),
        golf_spaces::Rigid::IDENTITY,
    ));
    let top_c = Arc::new(SpaceCurve::free(
        Curve::Circle(Circle::full(RADIUS).expect("top circle")),
        golf_spaces::Rigid::new(Isometry3::translation(0., 0., HEIGHT))
            .expect("top circle placement"),
    ));
    let e_bot = body
        .add_placed_edge(
            &bottom_c,
            (Umm(0.), Umm(TAU * RADIUS)),
            [v0, v0],
            BASE_TOLERANCE,
        )
        .expect("bottom circle edge");
    let e_top = body
        .add_placed_edge(
            &top_c,
            (Umm(0.), Umm(TAU * RADIUS)),
            [v1, v1],
            BASE_TOLERANCE,
        )
        .expect("top circle edge");
    // Top circle is reversed (`reversed: true`) with no known pcurve, forcing periodic cut & piece
    // trimming on the cylinder before meshing.
    let side_face = body
        .add_placed_face(
            &side,
            true,
            vec![
                vec![Coedge::new(e_bot, false)],
                vec![Coedge::new(e_top, true)],
            ],
            BASE_TOLERANCE,
        )
        .expect("cylinder side face");
    let (bot_plane, bot_iso) =
        Plane::about(Point3::ZERO, Vector3::Z, Vector3::X).expect("bottom cap plane");
    let (top_plane, top_iso) =
        Plane::about(Point3::new(0., 0., HEIGHT), Vector3::Z, Vector3::X).expect("top cap plane");
    let bot_face = body
        .add_placed_face(
            &Arc::new(Placed::new(
                Surface::Plane(bot_plane),
                golf_spaces::Rigid::new(bot_iso).expect("bottom cap placement"),
            )),
            false,
            vec![vec![Coedge::new(e_bot, true)]],
            BASE_TOLERANCE,
        )
        .expect("bottom cap face");
    let top_face = body
        .add_placed_face(
            &Arc::new(Placed::new(
                Surface::Plane(top_plane),
                golf_spaces::Rigid::new(top_iso).expect("top cap placement"),
            )),
            true,
            vec![vec![Coedge::new(e_top, false)]],
            BASE_TOLERANCE,
        )
        .expect("top cap face");
    own(
        &mut body,
        golf_core::part::ShellInput::Faces(vec![side_face, bot_face, top_face]),
    );
    body.materialize().expect("materialize cylinder");
    let part = operation.commit().expect("commit cylinder").0;

    // Confirm side domain cut the reversed top circle into exactly two trimmed pieces whose
    // parameter ranges meet at the exact cut parameter.
    let side_key = part
        .faces()
        .find(|(_, f)| matches!(f.surface_local().geometry.as_ref(), Surface::Cylinder(_)))
        .expect("cylinder face")
        .0;
    let side_domain = part
        .face(side_key)
        .expect("cylinder face view")
        .bound_domain()
        .expect("cylinder face domain");
    let param = side_domain.domain.parametric().expect("parametric domain");
    let mut reversed_ranges = param
        .domain
        .loops()
        .iter()
        .flat_map(|l| &l.coedges)
        .filter_map(|c| match c.kind {
            golf_core::geometry::CoedgeKind::Edge {
                reversed: true,
                range: Some((lo, hi)),
                ..
            } => {
                assert_eq!(c.pcurve.domain(), (lo, hi));
                Some((lo.0, hi.0))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    reversed_ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(reversed_ranges.len(), 2);
    assert_eq!(reversed_ranges[0].0, 0.);
    assert_eq!(reversed_ranges[0].1, reversed_ranges[1].0);
    assert_eq!(reversed_ranges[1].1, TAU * RADIUS);
    let cut_param = reversed_ranges[0].1;

    const FINE: Tolerance = Tolerance {
        chord: 1e-3,
        angle: 0.1,
        max_length: 0.,
    };
    let (meshed, provenance) =
        mesh_with_provenance(&part, &FINE, UvSource::Pcurve).expect("cylinder meshes");
    assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    let expected_vol = core::f64::consts::PI * RADIUS * RADIUS * HEIGHT;
    assert!(
        (meshed.mesh.signed_volume() - expected_vol).abs() <= VOLUME_TOL,
        "volume={}",
        meshed.mesh.signed_volume()
    );
    // Provenance confirms both pieces of the reversed top circle share exact edge parameters
    // across the periodic cut without dropped points.
    assert!(provenance.dropped.is_empty());
    let shared_edges = check_provenance(&part);
    let top_key = part
        .edges()
        .find(|(_, e)| e.curve_local().point(Umm(0.)).z > HEIGHT / 2.)
        .expect("top circle edge key")
        .0;
    assert!(shared_edges.contains(&top_key));
    let top_params = provenance
        .origins
        .iter()
        .filter_map(|o| match *o {
            PointOrigin::Edge { edge, t } if edge == top_key => Some(t),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(top_params.iter().any(|&t| t > 0. && t < cut_param));
    assert!(
        top_params
            .iter()
            .any(|&t| t > cut_param && t < TAU * RADIUS)
    );
}
