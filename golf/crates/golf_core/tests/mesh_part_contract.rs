/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The "Parts" section of the contract in src/mesh/CONTRACT.md.

use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::sync::Arc;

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
use golf_core::mesh::BodyMesh;
use golf_core::mesh::EdgePlan;
use golf_core::mesh::KeptFaceMesh;
use golf_core::mesh::MeshError;
use golf_core::mesh::PointOrigin;
use golf_core::mesh::Provenance;
use golf_core::mesh::Tolerance;
use golf_core::mesh::UvSource;
use golf_core::mesh::mesh;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Coedge;
use golf_core::part::Kept;
use golf_core::part::Level;
use golf_core::part::Owner;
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

/// The part's one body, sheet or wireframe.
fn only(part: &Part) -> Owner {
    let mut owners = part.owners();
    let owner = owners.next().expect("the part has an owner");
    assert_eq!(owners.next(), None, "the part has one owner");
    owner
}

/// The base tolerance of the part's one owner.
fn base(part: &Part) -> Tolerance {
    golf_core::mesh::base_tolerance(part, only(part)).expect("the part can be read")
}

/// The mesh of the part's one owner in the part's frame, with what it lists.
fn owner_mesh(part: &Part, tolerance: &Tolerance, uv: UvSource) -> Result<BodyMesh, MeshError> {
    mesh(part, only(part), tolerance, uv)
}

/// [`owner_mesh`] where its mesh is whole, else the error [`BodyMesh::whole`] gives.
fn whole(part: &Part, tolerance: &Tolerance, uv: UvSource) -> Result<BodyMesh, MeshError> {
    let meshed = owner_mesh(part, tolerance, uv)?;
    meshed.whole().map(|()| meshed)
}

/// The mesh of the part's one owner in its own frame, with its provenance.
fn owner_mesh_with_provenance(
    part: &Part,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<(BodyMesh, Provenance), MeshError> {
    golf_core::mesh::mesh_local_with_provenance(part, only(part), tolerance, uv)
}

/// [`owner_mesh_with_provenance`] where its mesh is whole, else the error [`BodyMesh::whole`] gives.
fn whole_with_provenance(
    part: &Part,
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<(BodyMesh, Provenance), MeshError> {
    let (meshed, provenance) = owner_mesh_with_provenance(part, tolerance, uv)?;
    meshed.whole().map(|()| (meshed, provenance))
}

/// How many of `faces` of the part's one owner [`golf_core::mesh::mesh_faces`] made, or the
/// error of the first face it lists as failed.
fn faces_made(
    part: &Part,
    faces: &[golf_core::part::FaceKey],
    tolerance: &Tolerance,
    uv: UvSource,
) -> Result<usize, MeshError> {
    let meshed = golf_core::mesh::mesh_faces(part, only(part), faces, tolerance, uv)?;
    match meshed.failed.first() {
        Some((_, error)) => Err(error.clone()),
        None => Ok(meshed.made),
    }
}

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

/// The unit cube as a body, and beside it, 3 along x, the unit cube without its last face as a
/// sheet.
fn cube_beside_open_box() -> Part {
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
    operation.commit().expect("the fixture accepts").0
}

#[test]
fn a_part_meshes_its_sheets_beside_its_bodies() {
    let part = cube_beside_open_box();
    let (body, _) = part.bodies().next().expect("the body");
    let (sheet, _) = part.sheets().next().expect("the sheet");
    let [solid, open] = [Owner::Body(body), Owner::Sheet(sheet)].map(|owner| {
        mesh(&part, owner, &TOLERANCE, UvSource::Pcurve).expect("the part can be read")
    });
    assert_eq!((solid.owner, open.owner), (body.into(), sheet.into()));
    assert_eq!((solid.whole(), open.whole()), (Ok(()), Ok(())));
    assert_eq!(
        (solid.mesh.triangles.len(), open.mesh.triangles.len()),
        (12, 10)
    );
    assert_eq!(open.mesh.open_edges().len(), 4);
    // Joined, the part's mesh is the body's, then the sheet's, and lists no issue.
    let mut expected = solid.mesh.clone();
    expected
        .extend(open.mesh.clone())
        .expect("two cubes are within the point limit");
    let joined = golf_core::mesh::join_owners([Ok(solid), Ok(open)], &TOLERANCE)
        .expect("two cubes are within the point limit");
    assert_eq!((joined.mesh, joined.issues), (expected, vec![]));
}

#[test]
fn meshing_a_part_s_body_leaves_its_sheet_unmeshed() {
    let part = cube_beside_open_box();
    let (body, _) = part.bodies().next().expect("the body");
    let (sheet, _) = part.sheets().next().expect("the sheet");
    let members = part
        .owner_members(sheet.into())
        .expect("the sheet is the part's");
    let cold = |part: &Part| {
        members.faces.iter().all(|&f| {
            let kept = part.face_meshes(f).expect("the face is the sheet's").kept();
            let kept = kept.expect("the part is current");
            kept.base.is_none() && kept.refined.is_none()
        }) && members.edges.iter().all(|&e| {
            let kept = part.edge_plans(e).expect("the edge is the sheet's").kept();
            let kept = kept.expect("the part is current");
            kept.base.is_none() && kept.refined.is_none()
        })
    };
    let solid = mesh(&part, body, &TOLERANCE, UvSource::Pcurve).expect("the part can be read");
    assert_eq!(solid.made, 6);
    assert!(cold(&part), "the sheet holds no face mesh or edge plan");
    let open = mesh(&part, sheet, &TOLERANCE, UvSource::Pcurve).expect("the part can be read");
    assert_eq!(open.made, 5);
    let again = mesh(&part, sheet, &TOLERANCE, UvSource::Pcurve).expect("the part can be read");
    assert_eq!(again.made, 0);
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
    let meshed = whole(&body, &fine, UvSource::Pcurve).expect("the body meshes");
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
    let meshed = whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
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
    let meshed = whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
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
    let meshed = whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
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
        whole(&body, &TOLERANCE, UvSource::Pcurve).map(|_| ()),
        Err(MeshError::Domain {
            face,
            error: golf_core::geometry::DomainError::NoOuterLoop,
        })
    );
}

/// The unit cube with its bottom's sense turned, so that the bottom's loop runs clockwise in its
/// parameters and bounds nothing.
fn cube_with_a_bottom_that_bounds_nothing() -> Part {
    let body = cube();
    let faces = all_faces(&body);
    let rec = body.face(faces[0]).expect("the face is in the body");
    let (surface, same_sense) = (rec.owned_surface_local(), rec.same_sense());
    let mut operation = golf_core::part::Operation::new(body).expect("the body is current");
    let mut edit = operation.batch().expect("the operation is editable");
    set_surface(&mut edit, faces[0], surface, !same_sense).expect("the face is in the body");
    edit.materialize()
        .expect("the edit preserves body structure");
    operation.commit().expect("the edit accepts").0
}

#[test]
fn a_face_that_cannot_be_meshed_fails_the_request_and_nothing_is_kept() {
    let body = cube_with_a_bottom_that_bounds_nothing();
    let faces = all_faces(&body);
    let failed = match whole(&body, &TOLERANCE, UvSource::Pcurve) {
        Err(MeshError::Triangulation { face, .. }) => Some(face),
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
fn a_mesh_leaves_out_a_face_that_cannot_be_meshed_and_keeps_nothing() {
    let body = cube_with_a_bottom_that_bounds_nothing();
    let faces = all_faces(&body);
    let error = whole(&body, &TOLERANCE, UvSource::Pcurve).expect_err("the bottom bounds nothing");
    let meshed = owner_mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the other faces mesh");
    assert_eq!(meshed.failed, vec![(faces[0], error)]);
    assert_eq!(meshed.not_joined, vec![]);
    assert_eq!(meshed.deviation, None);
    // Two triangles on each of the other five sides.
    let mut by_face = meshed
        .mesh
        .triangles
        .iter()
        .map(|t| t.face)
        .collect::<Vec<_>>();
    by_face.sort();
    let expected = faces[1..].iter().flat_map(|&f| [f, f]).collect::<Vec<_>>();
    assert_eq!(by_face, expected);
    assert!(
        faces
            .iter()
            .all(|&f| !body.holds(Level::FaceMesh, f) && !body.holds(Level::EdgePoints, f))
    );
    let (tracked, provenance) = owner_mesh_with_provenance(&body, &TOLERANCE, UvSource::Pcurve)
        .expect("the other faces mesh");
    assert_eq!(provenance.origins.len(), meshed.mesh.positions.len());
    assert_eq!(
        (tracked.mesh, tracked.failed, tracked.not_joined),
        (meshed.mesh, meshed.failed, meshed.not_joined)
    );
}

#[test]
fn a_mesh_leaves_out_a_face_without_a_domain() {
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
    let [cube, faceless] = [0, 1].map(|k| {
        let owner = body.owners().nth(k).expect("the part has two bodies");
        mesh(&body, owner, &TOLERANCE, UvSource::Pcurve).expect("the part can be read")
    });
    let no_domain = MeshError::Domain {
        face,
        error: golf_core::geometry::DomainError::NoOuterLoop,
    };
    assert_eq!(faceless.failed, vec![(face, no_domain.clone())]);
    assert_eq!(faceless.mesh.triangles.len(), 0);
    assert_eq!(faceless.whole(), Err(no_domain));
    assert_eq!((cube.mesh.triangles.len(), cube.whole()), (12, Ok(())));
}

#[test]
fn a_mesh_lists_a_face_left_with_no_triangles_as_omitted() {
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
    let omitted = MeshError::Omitted { face };
    let owner = body.owners().nth(1).expect("the part has two bodies");
    let meshed = mesh(&body, owner, &TOLERANCE, UvSource::Pcurve).expect("the part can be read");
    assert_eq!(meshed.failed, vec![(face, omitted.clone())]);
    assert_eq!(meshed.whole(), Err(omitted));
}

#[test]
fn a_body_that_meshes_lists_nothing_and_meshes_the_same_when_asked_again() {
    let body = capped_cylinder(2., 3.);
    let whole = whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
    let meshed = owner_mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
    assert_eq!(meshed.failed, vec![]);
    assert_eq!(meshed.not_joined, vec![]);
    assert_eq!(
        (
            meshed.mesh,
            meshed.deviation,
            meshed.over_tolerance,
            meshed.record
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
    let meshed = whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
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
    let meshed = whole(&body, &fine, UvSource::Pcurve).expect("the cube meshes");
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
    let meshed = whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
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
        faces_made(&body, &all_faces(&body), &TOLERANCE, UvSource::Pcurve),
        Ok(5)
    );
    assert_eq!(
        faces_made(&body, &all_faces(&body), &TOLERANCE, UvSource::Pcurve),
        Ok(0)
    );
    // The planes' kept meshes are stitched to it, not the whole body meshed again.
    let meshed = whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
    assert_eq!(meshed.mesh.open_edges(), Vec::<[u32; 2]>::new());
    assert_within_chord(meshed.deviation);
}

#[test]
fn some_faces_are_meshed_alone() {
    let body = cube();
    let faces = all_faces(&body);
    assert_eq!(
        faces_made(&body, &faces[..2], &TOLERANCE, UvSource::Pcurve),
        Ok(2)
    );
    assert!(body.holds(Level::FaceMesh, faces[1]) && !body.holds(Level::FaceMesh, faces[2]));
    // Only the bottom's and top's edges are planned, so the side between them lacks two.
    assert!(body.holds(Level::EdgePoints, faces[1]) && !body.holds(Level::EdgePoints, faces[2]));
    assert_eq!(
        faces_made(&body, &faces, &TOLERANCE, UvSource::Pcurve),
        Ok(4)
    );
}

#[test]
fn a_capped_cylinder_is_closed_from_pcurves_or_projected_points() {
    let (r, h) = (2., 3.);
    let body = capped_cylinder(r, h);
    for uv in [UvSource::Pcurve, UvSource::Lower] {
        let meshed = whole(&body, &TOLERANCE, uv).expect("the cylinder meshes");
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
fn a_length_limit_on_a_curved_face_bounds_every_side() {
    let (r, h) = (2., 3.);
    let limited = Tolerance {
        max_length: 0.5,
        ..TOLERANCE
    };
    let meshed =
        whole(&capped_cylinder(r, h), &limited, UvSource::Pcurve).expect("the cylinder meshes");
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
    let meshed = whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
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
        faces_made(&body, &all_faces(&body), &TOLERANCE, UvSource::Pcurve),
        Ok(6)
    );
    raise(&mut body, 0, 2e-7);
    // The three faces at the vertex, and only they, are meshed again.
    assert_eq!(
        faces_made(&body, &all_faces(&body), &TOLERANCE, UvSource::Pcurve),
        Ok(3)
    );
    // So too where the vertex's tolerance is the body's largest.
    raise(&mut body, 7, 1e-5);
    assert_eq!(
        faces_made(&body, &all_faces(&body), &TOLERANCE, UvSource::Pcurve),
        Ok(3)
    );
    let mut fresh = cube();
    raise(&mut fresh, 7, 1e-5);
    raise(&mut fresh, 0, 2e-7);
    let warm = whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    let cold = whole(&fresh, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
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
    whole(body, tolerance, UvSource::Pcurve)
        .expect("the body meshes")
        .made
}

#[test]
fn the_base_and_one_refined_result_are_kept_and_a_new_tolerance_replaces_only_the_refined() {
    let body = capped_cylinder(2., 3.);
    let base = base(&body);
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
    assert_eq!(faces_made(&body, &faces, &TURNED, UvSource::Pcurve), Ok(0));
}

/// The unit cube with its first face facing in, which meshes face by face but whose joined mesh
/// uses that face's sides twice the same way.
fn cube_turned() -> Part {
    let mut faces = CUBE_FACES;
    faces[0].reverse();
    cube_of(faces, false, corner, BASE_TOLERANCE)
}

#[test]
fn a_request_whose_mesh_has_issues_only_keeps_its_edge_points_and_face_meshes() {
    let body = cube_turned();
    let invalid = |t: &Tolerance| {
        matches!(
            whole(&body, t, UvSource::Pcurve),
            Err(MeshError::Invalid(_))
        )
    };
    let base = base(&body);
    let faces = all_faces(&body);
    let made = |t: &Tolerance| faces_made(&body, &faces, t, UvSource::Pcurve);
    assert_eq!(made(&base), Ok(6));
    assert!(invalid(&TOLERANCE));
    assert!(
        body.faces()
            .all(|(f, _)| body.holds(Level::FaceMesh, f) && body.holds(Level::EdgePoints, f))
    );
    assert_eq!((made(&base), made(&TOLERANCE)), (Ok(0), Ok(0)));
    // A finer request replaces the refined result and leaves the base one.
    assert!(invalid(&FINER));
    assert_eq!(
        (made(&base), made(&FINER), made(&TOLERANCE)),
        (Ok(0), Ok(0), Ok(6))
    );
}

#[test]
fn a_mesh_whose_only_fault_is_its_sides_keeps_its_deviation_and_record() {
    let meshed =
        owner_mesh(&cube_turned(), &TOLERANCE, UvSource::Pcurve).expect("the body can be read");
    assert!(matches!(meshed.whole(), Err(MeshError::Invalid(_))));
    assert_eq!((meshed.failed, meshed.not_joined), (vec![], vec![]));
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

/// What each face's and each edge's entries of `body` hold.
fn kept(body: &Part) -> (Vec<Kept<KeptFaceMesh>>, Vec<Kept<EdgePlan>>) {
    let faces = body.faces().map(|(f, _)| {
        body.face_meshes(f)
            .expect("the face is the body's")
            .kept()
            .expect("the body is current")
    });
    let edges = body.edges().map(|(e, _)| {
        body.edge_plans(e)
            .expect("the edge is the body's")
            .kept()
            .expect("the body is current")
    });
    (faces.collect(), edges.collect())
}

/// The entry's one result, where it holds one.
fn one<T>(kept: Kept<T>) -> Option<Arc<T>> {
    assert!(
        kept.base.is_none() || kept.refined.is_none(),
        "the entry holds one result"
    );
    kept.base.or(kept.refined)
}

/// Whether the entries hold the same values, not equal copies.
fn same_values(
    found: &(Vec<Kept<KeptFaceMesh>>, Vec<Kept<EdgePlan>>),
    before: &(Vec<Kept<KeptFaceMesh>>, Vec<Kept<EdgePlan>>),
) -> bool {
    fn same<T>(found: &[Kept<T>], before: &[Kept<T>]) -> bool {
        let one = |a: &Option<Arc<T>>, b: &Option<Arc<T>>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        found.len() == before.len()
            && found
                .iter()
                .zip(before)
                .all(|(a, b)| one(&a.base, &b.base) && one(&a.refined, &b.refined))
    }
    same(&found.0, &before.0) && same(&found.1, &before.1)
}

#[test]
fn a_request_with_a_face_that_cannot_be_meshed_keeps_no_edge_points_and_both_kept_results() {
    let body = cube_with_a_bottom_that_bounds_nothing();
    let faces = all_faces(&body);
    let base = base(&body);
    for t in [&base, &TOLERANCE] {
        assert_eq!(faces_made(&body, &faces[1..], t, UvSource::Pcurve), Ok(5));
    }
    let before = kept(&body);
    assert!(whole(&body, &FINER, UvSource::Pcurve).is_err());
    assert!(same_values(&kept(&body), &before));
    for t in [&base, &TOLERANCE] {
        assert_eq!(faces_made(&body, &faces[1..], t, UvSource::Pcurve), Ok(0));
    }
}

#[test]
fn meshing_faces_one_of_which_cannot_be_meshed_lists_it_and_keeps_nothing() {
    let body = cube_with_a_bottom_that_bounds_nothing();
    let faces = all_faces(&body);
    let meshed = golf_core::mesh::mesh_faces(
        &body,
        only(&body),
        &faces[..2],
        &TOLERANCE,
        UvSource::Pcurve,
    )
    .expect("the body can be read");
    let failed = meshed
        .failed
        .iter()
        .map(|(face, error)| {
            (
                *face,
                matches!(error, MeshError::Triangulation { face, .. } if *face == faces[0]),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!((failed, meshed.made), (vec![(faces[0], true)], 1));
    assert!(
        faces
            .iter()
            .all(|&f| !body.holds(Level::FaceMesh, f) && !body.holds(Level::EdgePoints, f))
    );
}

/// Two bodies: the unit cube with its first face facing in, which meshes face by face but whose
/// mesh lists issues; and beside it, 3 along x, the unit cube whose bottom bounds nothing, which
/// cannot be meshed.
fn turned_cube_beside_a_cube_with_a_bottom_that_bounds_nothing() -> Part {
    let mut operation =
        golf_core::part::Operation::construction().expect("a body stream is available");
    let mut batch = operation.batch().expect("the operation is editable");
    let mut turned = CUBE_FACES;
    turned[0].reverse();
    let first = add_cube(&mut batch, &turned, false, corner, BASE_TOLERANCE);
    own(&mut batch, golf_core::part::ShellInput::Faces(first));
    let shifted = |i| corner(i) + Vector3::new(3., 0., 0.);
    let second = add_cube(&mut batch, &CUBE_FACES, false, shifted, BASE_TOLERANCE);
    let bottom = second[0];
    own(&mut batch, golf_core::part::ShellInput::Faces(second));
    let result = batch
        .materialize()
        .expect("the fixture has valid structure");
    let bottom = result.face(bottom).expect("the bottom was added");
    let part = operation.commit().expect("the fixture accepts").0;
    let rec = part.face(bottom).expect("the bottom is in the part");
    let (surface, same_sense) = (rec.owned_surface_local(), rec.same_sense());
    let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
    let mut edit = operation.batch().expect("the operation is editable");
    set_surface(&mut edit, bottom, surface, !same_sense).expect("the face is in the part");
    edit.materialize()
        .expect("the edit preserves body structure");
    operation.commit().expect("the edit accepts").0
}

#[test]
fn each_owner_lists_its_own_failures_and_issues_and_joined_they_list_every_owner_s() {
    let part = turned_cube_beside_a_cube_with_a_bottom_that_bounds_nothing();
    let owners = part.owners().collect::<Vec<_>>();
    let alone =
        |owner| mesh(&part, owner, &TOLERANCE, UvSource::Pcurve).expect("the owner can be read");
    let (turned, cut) = (alone(owners[0]), alone(owners[1]));
    assert!(matches!(turned.whole(), Err(MeshError::Invalid(_))));
    assert_eq!(turned.failed, vec![]);
    assert!(matches!(
        cut.failed.as_slice(),
        [(_, MeshError::Triangulation { .. })]
    ));
    assert_eq!(cut.whole(), Err(cut.failed[0].1.clone()));
    let joined = golf_core::mesh::join_owners([Ok(turned.clone()), Ok(cut.clone())], &TOLERANCE)
        .expect("two cubes are within the point limit");
    assert_eq!(joined.failed, cut.failed);
    // The first body's points and triangles come first, so its issues are listed as they are.
    assert!(turned.issues.iter().all(|i| joined.issues.contains(i)));
    assert_eq!(joined.issues, joined.rule.issues(&joined.mesh));
}

#[test]
fn a_part_s_issues_are_its_owners_rules_moved_and_joined_in_the_frame_it_is_meshed_in() {
    let mut part = cube_beside_open_box();
    part.edit(|op| {
        op.move_by(&Isometry3::from_parts(
            Vector3::new(1e3, -2e3, 5e2),
            golf_spaces::real::rotation3(Vector3::new(1., 2., 3.).normalize(), 0.7),
        ))
    })
    .expect("the move is rigid");
    let owners = part
        .owners()
        .map(|owner| mesh(&part, owner, &TOLERANCE, UvSource::Pcurve));
    let meshed = golf_core::mesh::join_owners(owners, &TOLERANCE).expect("the part meshes");
    assert_eq!(meshed.issues, meshed.rule.issues(&meshed.mesh));
    assert_eq!(meshed.issues, vec![]);
    // The sheet's rim, after the body's points, is what the joined rule allows.
    let (sheet, _) = part.sheets().next().expect("the sheet");
    let sheet_faces = part
        .owner_members(sheet.into())
        .expect("the sheet is the part's")
        .faces;
    let only = |keep_sheet: bool| {
        let mut copy = meshed.mesh.clone();
        copy.triangles
            .retain(|t| sheet_faces.contains(&t.face) == keep_sheet);
        copy
    };
    let (sheet_only, body_only) = (only(true), only(false));
    assert_eq!(sheet_only.open_edges().len(), 4);
    assert_eq!(meshed.rule.issues(&sheet_only), vec![]);
    assert_eq!(meshed.rule.issues(&body_only), vec![]);
}

#[test]
fn an_owner_s_issues_are_listed_on_its_mesh_in_the_frame_it_is_returned_in() {
    // A thin triangle, whose area is above the rounding of its corners near the origin and below
    // it once they are placed far along x.
    const FAR: f64 = 1e12;
    let corners = vec![
        Point3::new(0., 0., 0.),
        Point3::new(1., 0., 0.),
        Point3::new(0.5, 1e-3, 0.),
    ];
    let facets =
        golf_facets::FacetBody::new(corners, vec![[0, 1, 2]]).expect("the indices are in range");
    let mut part = golf_core::part::from_facets(&facets, PI).expect("the triangle converts");
    let sheet = only(&part);
    part.edit(|op| op.move_owner_by(sheet, &Isometry3::translation(FAR, 0., 0.)))
        .expect("the move is rigid");
    let sheet = only(&part);
    let local = golf_core::mesh::mesh_local(&part, sheet, &TOLERANCE, UvSource::Pcurve)
        .expect("the sheet can be read");
    let placed = mesh(&part, sheet, &TOLERANCE, UvSource::Pcurve).expect("the sheet can be read");
    assert_eq!(local.mesh.triangles.len(), 1);
    assert_eq!(local.issues, vec![]);
    assert_eq!(
        placed.issues,
        vec![golf_core::mesh::MeshIssue::Collapsed { triangle: 0 }]
    );
    for result in [&local, &placed] {
        assert_eq!(result.issues, result.rule.issues(&result.mesh));
    }
}

#[test]
fn an_owner_s_face_meshes_and_edge_points_are_kept_whatever_another_owner_fails() {
    let part = turned_cube_beside_a_cube_with_a_bottom_that_bounds_nothing();
    let owners = part.owners().collect::<Vec<_>>();
    let faces_of = |owner| {
        part.owner_members(owner)
            .expect("the owner is the part's")
            .faces
    };
    let (turned, cut) = (faces_of(owners[0]), faces_of(owners[1]));
    let request =
        |owner| mesh(&part, owner, &TOLERANCE, UvSource::Pcurve).expect("the owner can be read");
    let first = request(owners[0]);
    assert_eq!(first.failed, vec![]);
    assert!(!first.issues.is_empty());
    assert_eq!(first.made, 6);
    assert!(
        turned
            .iter()
            .all(|&f| part.holds(Level::FaceMesh, f) && part.holds(Level::EdgePoints, f))
    );
    let second = request(owners[1]);
    assert!(matches!(
        second.failed.as_slice(),
        [(_, MeshError::Triangulation { .. })]
    ));
    assert_eq!(second.made, 6);
    assert!(cut.iter().all(|&f| !part.holds(Level::FaceMesh, f)));
    // A second request makes none of the first owner's faces again, and every face of the second.
    assert_eq!((request(owners[0]).made, request(owners[1]).made), (0, 6));
}

#[test]
fn a_result_is_the_same_whatever_was_asked_for_before() {
    let fresh = |t: &Tolerance| {
        whole(&capped_cylinder(2., 3.), t, UvSource::Pcurve)
            .expect("the body meshes")
            .mesh
    };
    let body = capped_cylinder(2., 3.);
    let base = base(&body);
    for t in [&base, &FINER, &TURNED, &TOLERANCE, &base] {
        let _ = made(&body, t);
    }
    for t in [&TOLERANCE, &base, &FINER] {
        let asked = whole(&body, t, UvSource::Pcurve).expect("the body meshes");
        assert_eq!(asked.mesh, fresh(t));
    }
}

#[test]
fn requests_at_once_from_several_threads_each_get_their_own_result() {
    let body = capped_cylinder(2., 3.);
    let base = base(&body);
    let asked = [base, TOLERANCE, FINER, base, TURNED];
    let meshes = std::thread::scope(|s| {
        let handles = asked
            .iter()
            .map(|t| s.spawn(|| whole(&body, t, UvSource::Pcurve).map(|m| m.mesh)))
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|h| h.join().expect("no request panics"))
            .collect::<Vec<_>>()
    });
    for (t, found) in asked.iter().zip(meshes) {
        let alone = whole(&capped_cylinder(2., 3.), t, UvSource::Pcurve).map(|m| m.mesh);
        assert_eq!(found, alone);
    }
    // The base is kept whichever refined request was last.
    assert_eq!(made(&body, &base), 0);
    // Requests at the base and at one refined tolerance at once each keep their result.
    let body = capped_cylinder(2., 3.);
    std::thread::scope(|s| {
        for t in [&base, &TOLERANCE, &base, &TOLERANCE] {
            s.spawn(|| whole(&body, t, UvSource::Pcurve).expect("the body meshes"));
        }
    });
    assert_eq!([&base, &TOLERANCE].map(|t| made(&body, t)), [0, 0]);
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
fn triangles_in_space(mesh: &golf_core::mesh::Mesh) -> Vec<[[u64; 3]; 3]> {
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
            .install(|| whole(body, &TOLERANCE, UvSource::Pcurve))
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
    let meshed = whole(&torus(), &by_angle, UvSource::Pcurve).expect("the torus meshes");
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
    let meshed = whole(&cube(), &by_length, UvSource::Pcurve).expect("the cube meshes");
    assert_eq!(meshed.deviation, None);
}

/// A tetrahedron's mesh with the triangle 0 3 2 missing, as one mesh face whose loop runs round
/// the gap, the face of a body or, where `sheet`, of a sheet.
fn open_tetrahedron(sheet: bool) -> Part {
    one_owner(sheet, |b| {
        let points = [Point3::ZERO, Point3::X, Point3::Y, Point3::Z];
        // Point 1 is on no edge, so it is no vertex.
        let v = points.map(|p| (p != Point3::X).then(|| vertex_at(b, p)));
        let rim = [[0, 2], [2, 3], [3, 0]].map(|[i, j]| {
            let ends = [v[i], v[j]].map(|v| v.expect("the rim's points are vertices"));
            straight(b, [points[i], points[j]], ends)
        });
        let patch =
            golf_facets::FacetBody::new(points.to_vec(), vec![[0, 2, 1], [0, 1, 3], [1, 2, 3]])
                .expect("the indices are in range");
        let patch = placed(
            Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(patch))),
            Isometry3::IDENTITY,
        );
        vec![face_of(b, &patch, true, &[&rim.map(|e| (e, false))])]
    })
}

#[test]
fn a_mesh_s_issues_are_by_its_owner_s_kind() {
    // A body is expected closed.
    for body in [cube(), torus()] {
        let meshed = owner_mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
        assert_eq!((meshed.issues, meshed.rule.is_empty()), (vec![], true));
    }
    // As a body, the open tetrahedron's three sides round its gap are issues; as a sheet, they run
    // along its free edges and are none.
    let body = owner_mesh(&open_tetrahedron(false), &TOLERANCE, UvSource::Pcurve)
        .expect("the body can be read");
    assert_eq!(body.mesh.triangles.len(), 3);
    let gap = body
        .mesh
        .open_edges()
        .into_iter()
        .map(|[p, q]| ([p.min(q), p.max(q)], p < q))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|(side, forward)| golf_core::mesh::MeshIssue::Side {
            side,
            forward: u32::from(forward),
            backward: u32::from(!forward),
        })
        .collect::<Vec<_>>();
    assert_eq!(gap.len(), 3);
    assert_eq!(body.issues, gap);
    let sheet = owner_mesh(&open_tetrahedron(true), &TOLERANCE, UvSource::Pcurve)
        .expect("the sheet can be read");
    assert_eq!(sheet.mesh, body.mesh);
    assert_eq!(sheet.issues, vec![]);
    assert!(!sheet.rule.is_empty());
    // A wireframe has no triangles and no issues, and its mesh holds its vertices and its edge's
    // planned points.
    let ends = [Point3::ZERO, Point3::new(2., 0., 0.)];
    let wireframe = {
        let mut operation =
            golf_core::part::Operation::construction().expect("a part stream is available");
        let mut batch = operation.batch().expect("the operation is editable");
        let v = ends.map(|p| vertex_at(&mut batch, p));
        let edge = straight(&mut batch, ends, v);
        let shell = batch
            .add_shell_contents(golf_core::part::ShellInput::Wire(vec![edge]))
            .expect("the edge exists");
        batch
            .add_wireframe(shell, None)
            .expect("the wireframe owns its shell");
        batch
            .materialize()
            .expect("the fixture has valid structure");
        operation.commit().expect("the fixture accepts").0
    };
    let (wire, provenance) = owner_mesh_with_provenance(&wireframe, &TOLERANCE, UvSource::Pcurve)
        .expect("the wireframe can be read");
    assert_eq!(
        (wire.mesh.triangles, wire.issues, wire.rule.is_empty()),
        (vec![], vec![], true)
    );
    assert_eq!(wire.mesh.positions, ends.to_vec());
    let (edge, _) = wireframe
        .edges()
        .next()
        .expect("the wireframe has its edge");
    let [a, b] = wireframe
        .edge_record(edge)
        .expect("the edge is the wireframe's")
        .ends();
    assert_eq!(
        provenance.origins,
        vec![PointOrigin::Vertex(a), PointOrigin::Vertex(b)]
    );
}

#[test]
fn a_torus_meets_the_angle_asked_for_on_every_triangle_and_side() {
    let (major, minor) = TORUS_RADII;
    let body = torus();
    let tolerance = Tolerance::new(TORUS_CHORD, TORUS_ANGLE);
    let meshed = whole(&body, &tolerance, UvSource::Pcurve)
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
    let (local, provenance) = whole_with_provenance(body, &TOLERANCE, uv).expect("the body meshes");
    // The provenance of the owner's mesh in its own frame is that of its mesh in the part's.
    let meshed = whole(body, &TOLERANCE, uv).expect("the body meshes");
    let corners = |mesh: &golf_core::mesh::Mesh| {
        mesh.triangles
            .iter()
            .map(|t| (t.vertices, t.face))
            .collect::<Vec<_>>()
    };
    assert_eq!(corners(&local.mesh), corners(&meshed.mesh));
    assert_eq!(local.mesh.positions.len(), meshed.mesh.positions.len());
    assert_eq!(provenance.origins.len(), meshed.mesh.positions.len());
    assert_eq!(provenance.corner_uvs.len(), meshed.mesh.triangles.len());
    let mut faces_of = std::collections::HashMap::<u32, std::collections::BTreeSet<_>>::new();
    for (t, uvs) in meshed.mesh.triangles.iter().zip(&provenance.corner_uvs) {
        let query = body.face(t.face).expect("owned face");
        if query
            .domain()
            .expect("the face has a domain")
            .parametric()
            .is_none()
        {
            assert_eq!(*uvs, None, "a mesh face's triangle has no parameters");
            continue;
        }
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
        whole_with_provenance(&body, &TOLERANCE, UvSource::Pcurve).expect("the cube meshes");
    assert!(
        provenance
            .origins
            .iter()
            .all(|o| matches!(o, PointOrigin::Vertex(_)))
    );
    assert_eq!(provenance.corner_uvs.len(), meshed.mesh.triangles.len());
    assert_eq!(provenance.dropped, vec![]);
    assert!(check_provenance(&body).is_empty());
    // So too with a mesh face for its top, whose triangles have no parameters.
    assert!(check_provenance(&cube_with_mesh_top(true)).is_empty());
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
            whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the source cube meshes");
        }
        let parameters = body.edge_plans(edge).expect("the edge exists");
        assert_eq!(
            parameters.kept().map(|kept| !kept.is_empty()),
            Ok(warm_before)
        );
        let mut reference = body.fork().expect("independent fork").0;
        let reference_faces = all_faces(&reference);
        reference
            .release(golf_core::part::Level::EdgePoints, &reference_faces)
            .expect("idle cache maintenance succeeds");
        reference
            .release(golf_core::part::Level::FaceMesh, &reference_faces)
            .expect("idle cache maintenance succeeds");
        let original_mesh = whole(&reference, &TOLERANCE, UvSource::Pcurve)
            .expect("the independently cached source cube meshes")
            .mesh;
        let placement = Isometry3::from_parts(
            Vector3::new(2., 3., 4.),
            golf_spaces::real::rotation3(Vector3::X, 0.4),
        );
        let held_plan = one(parameters.kept().expect("valid source context"));

        let (_, movement) = moved
            .edit(|op| op.move_by(&placement))
            .expect("the placement is rigid");
        let edge = movement
            .edge(edge)
            .expect("the map is valid")
            .expect("movement retains the edge");
        let moved_parameters = moved.edge_plans(edge).expect("moved parameters");
        let held = held_plan;
        let transferred = one(moved_parameters.kept().expect("valid moved context"));
        assert_eq!(transferred.is_some(), warm_before);
        if let (Some(held), Some(transferred)) = (held, transferred) {
            assert!(Arc::ptr_eq(&held, &transferred));
        }
        let warm = whole(&moved, &TOLERANCE, UvSource::Pcurve).expect("the moved cube meshes");
        assert_eq!(parameters.kept().map(|kept| !kept.is_empty()), Ok(true));
        assert_eq!(
            whole(&body, &TOLERANCE, UvSource::Pcurve)
                .expect("the original still meshes")
                .mesh,
            original_mesh,
        );
        let mut cold = moved.fork().expect("independent fork").0;
        let faces = all_faces(&cold);
        cold.release(golf_core::part::Level::EdgePoints, &faces)
            .expect("idle cache maintenance succeeds");
        cold.release(golf_core::part::Level::FaceMesh, &faces)
            .expect("idle cache maintenance succeeds");
        assert!(
            !cold
                .edge_plans(edge)
                .expect("cold parameters")
                .kept()
                .map(|kept| !kept.is_empty())
                .expect("valid context")
        );
        assert_eq!(parameters.kept().map(|kept| !kept.is_empty()), Ok(true));
        let fresh = whole(&cold, &TOLERANCE, UvSource::Pcurve).expect("the cold moved cube meshes");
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
        let parameters = before.edge_plans(edge).expect("source parameters");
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
            whole(&before, &TOLERANCE, UvSource::Pcurve).expect("the source meshes");
        }
        assert_eq!(
            parameters.kept().map(|kept| !kept.is_empty()),
            Ok(warm_before)
        );
        let held_plan = one(parameters.kept().expect("valid original context"));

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
        let current_parameters = after.edge_plans(updated_edge).expect("updated parameters");
        assert_eq!(
            current_parameters.kept().map(|kept| !kept.is_empty()),
            Ok(warm_before)
        );
        if warm_before {
            let held = held_plan.expect("warm plan");
            let transferred = one(current_parameters.kept().expect("valid current context"))
                .expect("transferred plan");
            assert!(Arc::ptr_eq(&held, &transferred));
        }
        assert_eq!(
            parameters.kept().map(|kept| !kept.is_empty()),
            Ok(warm_before)
        );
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
        let cached = whole(&after, &TOLERANCE, UvSource::Pcurve).expect("the edited body meshes");
        assert_eq!(
            parameters.kept().map(|kept| !kept.is_empty()),
            Ok(warm_before)
        );
        let mut cold = after.fork().expect("independent fork").0;
        let faces = all_faces(&cold);
        cold.release(golf_core::part::Level::EdgePoints, &faces)
            .expect("idle cache maintenance succeeds");
        cold.release(golf_core::part::Level::FaceMesh, &faces)
            .expect("idle cache maintenance succeeds");
        let rebuilt =
            whole(&cold, &TOLERANCE, UvSource::Pcurve).expect("the uncached edited body meshes");
        assert_eq!(cached.mesh, rebuilt.mesh);
        assert_eq!(before.validate(), Vec::new());
    }
}

#[test]
fn reused_meshes_use_current_face_keys_after_a_colour_edit() {
    let body = cube();
    let mut changed = body;
    let body = changed.snapshot().expect("complete part snapshot");
    let old = whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the original cube meshes");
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
    let current = whole(&changed, &TOLERANCE, UvSource::Pcurve).expect("the published cube meshes");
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
        whole(&body, &TOLERANCE, UvSource::Pcurve).expect("the original cylinder meshes");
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
            whole(&changed, &TOLERANCE, UvSource::Pcurve).expect("the marked cylinder meshes");
        assert_eq!(kept.made, 0);
        for face in all_faces(&changed) {
            let held = changed
                .face_meshes(face)
                .expect("the face is the cylinder's")
                .find(|held| held.tolerance == TOLERANCE)
                .expect("the cylinder is current")
                .expect("the request keeps the face's mesh");
            assert_eq!(held.mesh.face(), face);
        }
        let mut cold = changed.fork().expect("independent fork").0;
        let faces = all_faces(&cold);
        cold.release(golf_core::part::Level::EdgePoints, &faces)
            .expect("idle maintenance");
        cold.release(golf_core::part::Level::FaceMesh, &faces)
            .expect("idle maintenance");
        let fresh = whole(&cold, &TOLERANCE, UvSource::Pcurve).expect("the cold cylinder meshes");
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
        let (meshed, provenance) = whole_with_provenance(body, &TOLERANCE, UvSource::Pcurve)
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
    whole(&before, &TOLERANCE, UvSource::Pcurve).expect("the original cube meshes");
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
    let entry = after.face_meshes(face).expect("the face has a mesh entry");
    let transferred =
        one(entry.kept().expect("the context is valid")).expect("the completed mesh transfers");
    let first = whole_with_provenance(&after, &TOLERANCE, UvSource::Pcurve)
        .expect("the transferred meshes bind to the moved records")
        .0;
    assert_eq!(first.made, 0);
    let rebound =
        one(entry.kept().expect("the context is valid")).expect("the rebound mesh is retained");
    assert!(Arc::ptr_eq(&transferred, &rebound));
    let second = whole_with_provenance(&after, &TOLERANCE, UvSource::Pcurve)
        .expect("the retained rebound meshes are reused")
        .0;
    assert_eq!(second.made, 0);
    assert!(Arc::ptr_eq(
        &rebound,
        &one(entry.kept().expect("the context is valid"))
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
    let old = Tolerance::new(0.01 * golf_core::mesh::size(&part), 0.5);
    assert_eq!(golf_core::mesh::base_tolerance(&part, key)?, old);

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
    let small = golf_core::mesh::base_tolerance(&part, keys[0])?;
    let big = golf_core::mesh::base_tolerance(&part, keys[1])?;
    assert!((big.chord / small.chord - 8.).abs() < BASE_TOLERANCE);
    // Each owner meshed at its own base tolerance.
    let base_meshes = |part: &Part| {
        part.owners()
            .map(|owner| {
                let base = golf_core::mesh::base_tolerance(part, owner)?;
                let meshed = mesh(part, owner, &base, UvSource::Pcurve)?;
                meshed.whole().map(|()| meshed)
            })
            .collect::<Result<Vec<_>, _>>()
    };
    let made_by = |meshes: &[BodyMesh]| meshes.iter().map(|m| m.made).sum::<usize>();
    let triangles = |meshes: &[BodyMesh]| {
        meshes
            .iter()
            .map(|m| m.mesh.triangles.clone())
            .collect::<Vec<_>>()
    };
    let positions = |meshes: &[BodyMesh]| {
        meshes
            .iter()
            .map(|m| m.mesh.positions.clone())
            .collect::<Vec<_>>()
    };
    let both = base_meshes(&part)?;
    assert!(both.iter().all(|m| m.mesh.triangles.len() > 1));
    assert_eq!(made_by(&base_meshes(&part)?), 0);
    let local =
        golf_core::mesh::mesh_local_with_provenance(&part, keys[1], &big, UvSource::Pcurve)?.0;
    local.whole()?;
    let local_mesh = local.mesh;
    let (_, changes) = part.edit(|op| {
        op.move_owner_by(
            golf_core::part::Owner::Body(keys[1]),
            &golf_spaces::Isometry3::translation(128., 0., 0.),
        )
    })?;
    assert_eq!(changes.body(keys[0])?, Some(keys[0]));
    let moved = changes.body(keys[1])?.expect("the translated sphere");
    assert_eq!(golf_core::mesh::base_tolerance(&part, moved)?, big);
    let after =
        golf_core::mesh::mesh_local_with_provenance(&part, moved, &big, UvSource::Pcurve)?.0;
    after.whole()?;
    assert_eq!(after.made, 0);
    assert_eq!(after.mesh, local_mesh);
    let placed = base_meshes(&part)?;
    assert_eq!(made_by(&placed), 0);
    assert_eq!(triangles(&placed), triangles(&both));
    assert_ne!(positions(&placed), positions(&both));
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
        whole_with_provenance(&part, &FINE, UvSource::Pcurve).expect("cylinder meshes");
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

// Parts built record by record, and what meshing them gives and keeps.

/// A part of one body, or of one sheet where `sheet`, of the faces `add` adds.
fn one_owner(
    sheet: bool,
    add: impl FnOnce(
        &mut golf_core::part::Batch<'_>,
    ) -> Vec<golf_core::part::BatchRef<golf_core::part::Face>>,
) -> Part {
    let mut operation =
        golf_core::part::Operation::construction().expect("a body stream is available");
    let mut batch = operation.batch().expect("the operation is editable");
    let faces = add(&mut batch);
    let shell = batch
        .add_shell_contents(golf_core::part::ShellInput::Faces(faces))
        .expect("fixture shell");
    match sheet {
        true => batch.add_sheet(shell, None).map(|_| ()),
        false => batch.add_body(shell, Vec::new(), None).map(|_| ()),
    }
    .expect("the shell makes an owner");
    batch
        .materialize()
        .expect("the fixture has valid structure");
    operation.commit().expect("the fixture accepts").0
}

fn placed(surface: Surface, isometry: Isometry3) -> Arc<Placed<Surface>> {
    Arc::new(Placed::new(
        surface,
        golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
    ))
}

/// The plane at height `z`, with parameters x and y.
fn plane_at(z: f64) -> Arc<Placed<Surface>> {
    let (plane, isometry) =
        Plane::about(Point3::new(0., 0., z), Vector3::Z, Vector3::X).expect("the axes are apart");
    placed(Surface::Plane(plane), isometry)
}

fn vertex_at(
    batch: &mut golf_core::part::Batch<'_>,
    p: Point3,
) -> golf_core::part::BatchRef<golf_core::part::Vertex> {
    batch
        .add_vertex(p, BASE_TOLERANCE)
        .expect("the tolerance is a length")
}

/// The straight edge from `a` to `b`, between the vertices `ends` there.
fn straight(
    batch: &mut golf_core::part::Batch<'_>,
    [a, b]: [Point3; 2],
    ends: [golf_core::part::BatchRef<golf_core::part::Vertex>; 2],
) -> golf_core::part::BatchRef<golf_core::part::Edge> {
    let (line, isometry) = Line::between(&a, &b).expect("the ends differ");
    let curve = Arc::new(SpaceCurve::free(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
    ));
    batch
        .add_placed_edge(
            &curve,
            (Umm(0.), Umm((b - a).length())),
            ends,
            BASE_TOLERANCE,
        )
        .expect("the vertices exist")
}

/// The whole circle of `radius` about the vertical line through `centre`, anticlockwise from
/// above, from angle `start`, where `vertex` is.
fn round(
    batch: &mut golf_core::part::Batch<'_>,
    centre: Point3,
    radius: f64,
    start: f64,
    vertex: golf_core::part::BatchRef<golf_core::part::Vertex>,
) -> golf_core::part::BatchRef<golf_core::part::Edge> {
    let curve = Arc::new(SpaceCurve::free(
        Curve::Circle(Circle::full(radius).expect("the radius is positive")),
        golf_spaces::Rigid::new(Isometry3::from_parts(
            centre - Point3::ZERO,
            golf_spaces::real::rotation3(Vector3::Z, start),
        ))
        .expect("finite fixture placement"),
    ));
    batch
        .add_placed_edge(
            &curve,
            (Umm(0.), Umm(TAU * radius)),
            [vertex; 2],
            BASE_TOLERANCE,
        )
        .expect("the vertex exists")
}

/// A face on `surface` whose loops are of coedges, each an edge and whether the loop runs against
/// it.
fn face_of(
    batch: &mut golf_core::part::Batch<'_>,
    surface: &Arc<Placed<Surface>>,
    same_sense: bool,
    loops: &[&[(golf_core::part::BatchRef<golf_core::part::Edge>, bool)]],
) -> golf_core::part::BatchRef<golf_core::part::Face> {
    let loops = loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|&(e, reversed)| Coedge::new(e, reversed))
                .collect()
        })
        .collect();
    batch
        .add_placed_face(surface, same_sense, loops, BASE_TOLERANCE)
        .expect("the loops join up")
}

/// A cone with its apex at height `height` above a disc of `radius` at z = 0.
fn capped_cone(radius: f64, height: f64) -> Part {
    one_owner(false, |b| add_capped_cone(b, radius, height))
}

/// The faces of [`capped_cone`], added to `batch` with no shell.
fn add_capped_cone(
    batch: &mut golf_core::part::Batch<'_>,
    radius: f64,
    height: f64,
) -> Vec<golf_core::part::BatchRef<golf_core::part::Face>> {
    let v = vertex_at(batch, Point3::new(radius, 0., 0.));
    let base = round(batch, Point3::ZERO, radius, 0., v);
    let cone = placed(
        Surface::Cone(
            golf_core::geometry::Cone::new(radius, -(radius / height).atan())
                .expect("the cone narrows upwards"),
        ),
        Isometry3::IDENTITY,
    );
    vec![
        face_of(batch, &cone, true, &[&[(base, false)]]),
        face_of(batch, &plane_at(0.), false, &[&[(base, true)]]),
    ]
}

/// Two bodies: the [`capped_cone`] of radius 1 and height 1, and the unit cube with its first
/// corner at the cone's apex, which is no vertex of the cone.
fn capped_cone_under_a_cube() -> Part {
    let mut operation =
        golf_core::part::Operation::construction().expect("a body stream is available");
    let mut batch = operation.batch().expect("the operation is editable");
    let cone = add_capped_cone(&mut batch, 1., 1.);
    own(&mut batch, golf_core::part::ShellInput::Faces(cone));
    let above = |i| corner(i) + Vector3::Z;
    let cube = add_cube(&mut batch, &CUBE_FACES, false, above, BASE_TOLERANCE);
    own(&mut batch, golf_core::part::ShellInput::Faces(cube));
    batch
        .materialize()
        .expect("the fixture has valid structure");
    operation.commit().expect("the fixture accepts").0
}

#[test]
fn meshing_some_faces_gives_a_pole_only_its_owner_s_vertices_as_meshing_the_owner_does() {
    let (by_faces, by_owner) = (capped_cone_under_a_cube(), capped_cone_under_a_cube());
    let cone = by_faces
        .owners()
        .next()
        .expect("the cone is the first body");
    let faces = by_faces
        .owner_members(cone)
        .expect("the cone is the part's")
        .faces
        .into_iter()
        .collect::<Vec<_>>();
    let meshed = golf_core::mesh::mesh_faces(&by_faces, cone, &faces, &TOLERANCE, UvSource::Pcurve)
        .expect("the cone can be read");
    assert_eq!((meshed.made, meshed.failed), (2, vec![]));
    let whole = mesh(&by_owner, cone, &TOLERANCE, UvSource::Pcurve).expect("the cone meshes");
    assert_eq!(whole.whole(), Ok(()));
    let kept = |part: &Part| {
        faces
            .iter()
            .map(|&f| {
                let kept = part
                    .face_meshes(f)
                    .expect("the face is the cone's")
                    .kept()
                    .expect("the part is current");
                format!("{:?}", one(kept).expect("the face's mesh is kept"))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(kept(&by_faces), kept(&by_owner));
}

#[test]
fn a_scope_of_faces_refuses_a_face_of_another_owner_or_none_of_the_part() {
    let part = cube_beside_open_box();
    let (body, _) = part.bodies().next().expect("the part has a body");
    let body = Owner::Body(body);
    let sheet = part
        .owners()
        .find(|&owner| owner != body)
        .expect("the part has a sheet");
    let theirs = *part
        .owner_members(sheet)
        .expect("the sheet is the part's")
        .faces
        .first()
        .expect("the sheet has faces");
    let none = golf_core::part::FaceKey::from_parts(100, 1).expect("a nonzero face key");
    for face in [theirs, none] {
        let missing = Err(MeshError::Access(
            golf_core::geometry::AccessError::Missing {
                part: part.key(),
                entity: golf_core::geometry::Entity::Face(face),
            },
        ));
        let scope =
            golf_core::mesh::MeshScope::of_owner_faces(&part, body, &[face], UvSource::Pcurve)
                .map(|_| ());
        assert_eq!(scope, missing);
        let meshed =
            golf_core::mesh::mesh_faces(&part, body, &[face], &TOLERANCE, UvSource::Pcurve)
                .map(|_| ());
        assert_eq!(meshed, missing);
    }
}

#[test]
fn a_scope_of_an_owner_refuses_an_ended_edit_and_an_owner_not_of_the_part() {
    let mut operation = golf_core::part::Operation::new(cube()).expect("the cube is current");
    let pending = operation.snapshot().expect("the edit has a version");
    let owner = only(&pending);
    drop(operation);
    let ended = golf_core::mesh::MeshScope::of_owner(&pending, owner, UvSource::Pcurve).map(|_| ());
    assert_eq!(
        ended,
        Err(MeshError::Access(
            golf_core::geometry::AccessError::Context(golf_core::geometry::ContextError::Aborted)
        ))
    );
    let part = cube();
    let none =
        Owner::Body(golf_core::geometry::BodyKey::from_parts(100, 1).expect("a nonzero body key"));
    let missing = golf_core::mesh::MeshScope::of_owner(&part, none, UvSource::Pcurve).map(|_| ());
    assert_eq!(
        missing,
        Err(MeshError::Access(
            golf_core::geometry::AccessError::Missing {
                part: part.key(),
                entity: none.into(),
            }
        ))
    );
}

/// A sphere of radius `r` as two faces meeting along its equator.
fn hemispheres(r: f64) -> Part {
    one_owner(false, |b| {
        let v = vertex_at(b, Point3::new(r, 0., 0.));
        let equator = round(b, Point3::ZERO, r, 0., v);
        let sphere = placed(
            Surface::Sphere(golf_core::geometry::Sphere::new(r).expect("the radius is positive")),
            Isometry3::IDENTITY,
        );
        vec![
            face_of(b, &sphere, true, &[&[(equator, false)]]),
            face_of(b, &sphere, true, &[&[(equator, true)]]),
        ]
    })
}

/// The unit cube as one body with a seventh face, of no width: a flat face beside it whose loop
/// runs along a line and back.
fn cube_with_a_face_of_no_width() -> Part {
    one_owner(false, |b| {
        let mut faces = add_cube(b, &CUBE_FACES, false, corner, BASE_TOLERANCE);
        let ends = [Point3::new(2., 0., 0.), Point3::new(3., 0., 0.)];
        let [a, c] = ends.map(|p| vertex_at(b, p));
        let there = straight(b, ends, [a, c]);
        let back = straight(b, [ends[1], ends[0]], [c, a]);
        faces.push(face_of(
            b,
            &plane_at(0.),
            true,
            &[&[(there, false), (back, false)]],
        ));
        faces
    })
}

/// What a mesh of a part gives, in counts.
#[derive(Debug, PartialEq)]
struct Summary {
    points: usize,
    triangles: usize,
    /// The triangles of each face, in the order the part lists its faces.
    per_face: Vec<usize>,
    /// How many points come from a vertex, from an edge, from a pole and from inside a face.
    origins: [usize; 4],
    /// Each face left with sides over the tolerance, by its place in the part's list, and how
    /// many.
    over_tolerance: Vec<(usize, usize)>,
    made: usize,
    failed: usize,
}

/// The summary of the meshes of `part`'s owners at `tolerance`, each in its own frame, taken
/// together, after checking that a second request for each owner gives the same mesh.
fn summary(part: &Part, tolerance: &Tolerance, uv: UvSource) -> Summary {
    let owners = part
        .owners()
        .map(|owner| {
            let request = || {
                golf_core::mesh::mesh_local_with_provenance(part, owner, tolerance, uv)
                    .expect("the part can be read")
            };
            let (meshed, provenance) = request();
            assert_eq!(request().0.mesh, meshed.mesh);
            (meshed, provenance)
        })
        .collect::<Vec<_>>();
    let mut joined = golf_core::mesh::Mesh::default();
    for (meshed, _) in &owners {
        joined
            .extend(meshed.mesh.clone())
            .expect("the owners are within the point limit");
    }
    let faces = all_faces(part);
    let place = |face| {
        faces
            .iter()
            .position(|&f| f == face)
            .expect("the face is the part's")
    };
    let per_face = faces
        .iter()
        .map(|&f| joined.triangles.iter().filter(|t| t.face == f).count())
        .collect();
    let origins = owners
        .iter()
        .flat_map(|(_, provenance)| &provenance.origins)
        .fold([0; 4], |mut counts, origin| {
            counts[match origin {
                PointOrigin::Vertex(_) => 0,
                PointOrigin::Edge { .. } => 1,
                PointOrigin::Pole => 2,
                PointOrigin::Interior { .. } => 3,
            }] += 1;
            counts
        });
    Summary {
        points: joined.positions.len(),
        triangles: joined.triangles.len(),
        per_face,
        origins,
        over_tolerance: owners
            .iter()
            .flat_map(|(meshed, _)| &meshed.over_tolerance)
            .map(|&(f, n)| (place(f), n))
            .collect(),
        made: owners.iter().map(|(meshed, _)| meshed.made).sum(),
        failed: owners.iter().map(|(meshed, _)| meshed.failed.len()).sum(),
    }
}

#[test]
fn the_meshes_of_these_parts_have_these_counts() {
    let uv = UvSource::Pcurve;
    let summary_of = |points, triangles, per_face: &[usize], origins, made| Summary {
        points,
        triangles,
        per_face: per_face.to_vec(),
        origins,
        over_tolerance: Vec::new(),
        made,
        failed: 0,
    };
    for (part, uv, expected) in [
        (cube(), uv, summary_of(8, 12, &[2; 6], [8, 0, 0, 0], 6)),
        (
            capped_cylinder(2., 3.),
            uv,
            summary_of(64, 124, &[64, 30, 30], [2, 62, 0, 0], 3),
        ),
        (
            capped_cylinder(2., 3.),
            UvSource::Lower,
            summary_of(64, 124, &[64, 30, 30], [2, 62, 0, 0], 3),
        ),
        (
            torus(),
            uv,
            summary_of(5546, 11092, &[11092], [0, 0, 0, 5546], 1),
        ),
        (
            capped_cone(2., 3.),
            uv,
            summary_of(329, 654, &[624, 30], [1, 31, 1, 296], 2),
        ),
        (
            hemispheres(2.),
            uv,
            summary_of(1148, 2292, &[1146, 1146], [1, 39, 2, 1106], 2),
        ),
        // The mesh face is not meshed, so it is not counted as made.
        (
            cube_with_mesh_top(true),
            uv,
            summary_of(8, 12, &[2; 6], [8, 0, 0, 0], 5),
        ),
        (
            cube_beside_open_box(),
            uv,
            summary_of(16, 22, &[2; 11], [16, 0, 0, 0], 11),
        ),
    ] {
        assert_eq!(summary(&part, &TOLERANCE, uv), expected);
    }
    // One face of the body is meshed and kept first. The request takes it as kept, for all the body
    // has a face of no width, and makes the other six.
    let no_width = cube_with_a_face_of_no_width();
    let first = all_faces(&no_width)[0];
    assert_eq!(faces_made(&no_width, &[first], &TOLERANCE, uv), Ok(1));
    assert_eq!(
        summary(&no_width, &TOLERANCE, uv),
        summary_of(10, 12, &[2, 2, 2, 2, 2, 2, 0], [10, 0, 0, 0], 6)
    );
}

/// The unit square at z = 0 as a body of one face.
fn open_body() -> Part {
    one_owner(false, |b| {
        let corners = [0, 1, 3, 2].map(corner);
        let v = corners.map(|p| vertex_at(b, p));
        let sides = [0, 1, 2, 3].map(|i| {
            let j = (i + 1) % 4;
            straight(b, [corners[i], corners[j]], [v[i], v[j]])
        });
        let coedges = sides.map(|e| (e, false));
        vec![face_of(b, &plane_at(0.), true, &[&coedges])]
    })
}

#[test]
fn an_open_body_s_mesh_lists_its_boundary_and_its_face_mesh_is_kept() {
    let body = open_body();
    let meshed = owner_mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
    assert_eq!(
        meshed.mesh.open_edges(),
        vec![[0, 1], [1, 2], [2, 3], [3, 0]]
    );
    let side = |side: [u32; 2], forward: u32| golf_core::mesh::MeshIssue::Side {
        side,
        forward,
        backward: 1 - forward,
    };
    let boundary = vec![
        side([0, 1], 1),
        side([0, 3], 0),
        side([1, 2], 1),
        side([2, 3], 1),
    ];
    assert_eq!(meshed.issues, boundary);
    assert_eq!(meshed.whole(), Err(MeshError::Invalid(boundary)));
    let face = all_faces(&body)[0];
    assert_eq!(
        body.face_meshes(face)
            .expect("the face is the body's")
            .kept()
            .map(|kept| !kept.is_empty()),
        Ok(true)
    );
    let again = owner_mesh(&body, &TOLERANCE, UvSource::Pcurve).expect("the body meshes");
    assert_eq!(again.made, 0);
}

/// A sheet of two unit squares side by side, meeting along x = 1: a mesh face from x = 0 to 1,
/// whose patch is its square round an inner triangle that the patch lacks, and a plane face from
/// x = 1 to 2.
fn sheet_with_a_hole() -> Part {
    one_owner(true, |b| {
        let at = |x: f64, y: f64| Point3::new(x, y, 0.);
        let points = [
            at(0., 0.),
            at(1., 0.),
            at(1., 1.),
            at(0., 1.),
            at(2., 0.),
            at(2., 1.),
        ];
        let v = points.map(|p| vertex_at(b, p));
        let mut line = |i: usize, j: usize| straight(b, [points[i], points[j]], [v[i], v[j]]);
        let shared = line(1, 2);
        let left = [line(0, 1), line(2, 3), line(3, 0)];
        let right = [line(1, 4), line(4, 5), line(5, 2)];
        let patch = golf_facets::FacetBody::new(
            [
                (0., 0.),
                (1., 0.),
                (1., 1.),
                (0., 1.),
                (0.3, 0.3),
                (0.7, 0.3),
                (0.5, 0.7),
            ]
            .map(|(x, y)| at(x, y))
            .to_vec(),
            vec![
                [0, 1, 5],
                [0, 5, 4],
                [1, 2, 6],
                [1, 6, 5],
                [2, 3, 6],
                [3, 4, 6],
                [3, 0, 4],
            ],
        )
        .expect("the indices are in range");
        let patch = placed(
            Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(patch))),
            Isometry3::IDENTITY,
        );
        vec![
            face_of(
                b,
                &patch,
                true,
                &[&[
                    (left[0], false),
                    (shared, false),
                    (left[1], false),
                    (left[2], false),
                ]],
            ),
            face_of(
                b,
                &plane_at(0.),
                true,
                &[&[
                    (right[0], false),
                    (right[1], false),
                    (right[2], false),
                    (shared, true),
                ]],
            ),
        ]
    })
}

#[test]
fn a_sheet_whose_mesh_face_lacks_a_triangle_inside_it_lists_the_hole() {
    let sheet = sheet_with_a_hole();
    // The mesh has the hole in it, and the request keeps what it made all the same.
    let meshed = owner_mesh(&sheet, &TOLERANCE, UvSource::Pcurve).expect("the sheet meshes");
    assert_eq!(meshed.mesh.triangles.len(), 9);
    assert_eq!((&meshed.failed, &meshed.not_joined), (&vec![], &vec![]));
    assert!(meshed.deviation.is_some());
    let inner = |v: u32| meshed.mesh.positions[v as usize].x.fract() != 0.;
    let hole = meshed
        .mesh
        .open_edges()
        .into_iter()
        .filter(|side| side.iter().all(|&v| inner(v)))
        .map(|[p, q]| ([p.min(q), p.max(q)], p < q))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|(side, forward)| golf_core::mesh::MeshIssue::Side {
            side,
            forward: u32::from(forward),
            backward: u32::from(!forward),
        })
        .collect::<Vec<_>>();
    assert_eq!(hole.len(), 3);
    assert_eq!(meshed.issues, hole);
    assert_eq!(meshed.whole(), Err(MeshError::Invalid(hole.clone())));
    // The plane's mesh and the edges' points are kept; a mesh face's mesh never is.
    let faces = all_faces(&sheet);
    assert_eq!(
        faces
            .iter()
            .map(|&f| sheet
                .face_meshes(f)
                .expect("the face is the sheet's")
                .kept()
                .map(|kept| !kept.is_empty()))
            .collect::<Vec<_>>(),
        vec![Ok(false), Ok(true)]
    );
    assert!(sheet.edges().all(|(e, _)| {
        sheet
            .edge_plans(e)
            .expect("the edge is the sheet's")
            .kept()
            .map(|kept| !kept.is_empty())
            == Ok(true)
    }));
    let again = owner_mesh(&sheet, &TOLERANCE, UvSource::Pcurve).expect("the sheet meshes");
    assert_eq!(again.made, 0);
}

/// An open mesh in one smooth group: a sheet of one mesh face over a 3 by 3 grid of points on the
/// unit square, whose rim has points that are not vertices.
fn open_mesh_sheet() -> Part {
    let points = (0..9)
        .map(|i| Point3::new((i % 3) as f64 / 2., (i / 3) as f64 / 2., 0.))
        .collect();
    let triangles = (0..2)
        .flat_map(|j| (0..2).map(move |i| 3 * j + i))
        .flat_map(|a| [[a, a + 1, a + 4], [a, a + 4, a + 3]])
        .collect();
    let facets = golf_facets::FacetBody::new(points, triangles).expect("the indices are in range");
    golf_core::part::from_facets(&facets, PI).expect("the grid converts")
}

#[test]
fn an_open_mesh_sheet_moved_or_expressed_again_has_its_rim_on_its_edges_and_no_issue() {
    let plain = open_mesh_sheet();
    let mut moved = open_mesh_sheet();
    moved
        .edit(|op| {
            op.move_by(&Isometry3::from_parts(
                Vector3::new(1., 2., 3.),
                golf_spaces::real::rotation3(Vector3::new(1., 1., 1.).normalize(), 0.4),
            ))
        })
        .expect("the move is rigid");
    let mut expressed = moved.fork().expect("independent fork").0;
    expressed
        .edit(|op| op.express_in_frame(golf_core::geometry::BodyPlacement::identity()))
        .expect("the frame is rigid");
    for part in [&plain, &moved, &expressed] {
        let (meshed, provenance) =
            whole_with_provenance(part, &TOLERANCE, UvSource::Pcurve).expect("the sheet meshes");
        let rim = meshed.mesh.open_edges();
        assert_eq!(rim.len(), 8);
        let on_edges = rim.iter().flatten().all(|&v| {
            matches!(
                provenance.origins[v as usize],
                PointOrigin::Vertex(_) | PointOrigin::Edge { .. }
            )
        });
        assert!(on_edges);
        assert_eq!(meshed.issues, vec![]);
    }
}

/// A sheet of one mesh face over the unit square, its triangles a fan from (0, 1). Its bottom edge
/// is a polyline through a corner `along` past the patch's point at (0.5, 0).
fn fan_sheet(along: f64) -> Part {
    one_owner(true, |b| {
        let at = |x: f64, y: f64| Point3::new(x, y, 0.);
        let points = [at(0., 0.), at(0.5, 0.), at(1., 0.), at(1., 1.), at(0., 1.)];
        let v = [0, 2, 3, 4].map(|i| vertex_at(b, points[i]));
        let polyline =
            golf_core::geometry::Polyline::new(vec![points[0], at(0.5 + along, 0.), points[2]])
                .expect("the corners are apart");
        let length = *polyline.corners().last().expect("a polyline has corners");
        let curve = Arc::new(SpaceCurve::free(
            Curve::Polyline(polyline),
            golf_spaces::Rigid::IDENTITY,
        ));
        let bottom = b
            .add_placed_edge(&curve, (Umm(0.), Umm(length)), [v[0], v[1]], BASE_TOLERANCE)
            .expect("the vertices exist");
        let right = straight(b, [points[2], points[3]], [v[1], v[2]]);
        let top = straight(b, [points[3], points[4]], [v[2], v[3]]);
        let left = straight(b, [points[4], points[0]], [v[3], v[0]]);
        let patch =
            golf_facets::FacetBody::new(points.to_vec(), vec![[4, 0, 1], [4, 1, 2], [4, 2, 3]])
                .expect("the indices are in range");
        let patch = placed(
            Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(patch))),
            Isometry3::IDENTITY,
        );
        vec![face_of(
            b,
            &patch,
            true,
            &[&[(bottom, false), (right, false), (top, false), (left, false)]],
        )]
    })
}

#[test]
fn a_mesh_sheet_whose_rim_corner_is_a_rounding_from_its_patch_s_point_is_whole() {
    let one_ulp = 0.5_f64.next_up() - 0.5;
    let sheet = fan_sheet(one_ulp);
    let (meshed, provenance) =
        whole_with_provenance(&sheet, &TOLERANCE, UvSource::Pcurve).expect("the sheet is whole");
    assert_eq!(meshed.mesh.triangles.len(), 3);
    let rim = meshed.mesh.open_edges();
    assert_eq!(rim.len(), 5);
    assert!(rim.iter().flatten().all(|&v| matches!(
        provenance.origins[v as usize],
        PointOrigin::Vertex(_) | PointOrigin::Edge { .. }
    )));
}

/// 2^-21: within the distance at which a mesh face's domain matches a patch point to its rim, and
/// far over a rounding.
const NEAR_RIM: f64 = 1. / (1 << 21) as f64;

/// The flat sheet an STL file of `triangles` converts to, each triangle's corners written from its
/// corner `turn`.
fn stl_sheet(triangles: &[[Point3; 3]], turn: usize) -> Part {
    let facets = triangles
        .iter()
        .map(|corners| {
            let vertices = (0..3)
                .map(|k| {
                    let [x, y, z] = corners[(k + turn) % 3].to_array();
                    format!("vertex {x:?} {y:?} {z:?}\n")
                })
                .collect::<String>();
            format!("facet normal 0 0 1\nouter loop\n{vertices}endloop\nendfacet\n")
        })
        .collect::<String>();
    let text = format!("solid sheet\n{facets}endsolid sheet\n");
    let facets = golf_facets::read_stl(text.as_bytes()).expect("the text is an STL file");
    golf_core::part::from_facets(&facets, 10_f64.to_radians()).expect("the sheet converts")
}

/// The points of `sheet`'s whole mesh, sorted, after checking that it has `triangles` triangles,
/// that none names a point twice and that each turns anticlockwise about +z, the sheet's normal.
fn whole_sheet_points(sheet: &Part, triangles: usize) -> Vec<[u64; 3]> {
    let meshed = whole(sheet, &TOLERANCE, UvSource::Pcurve).expect("the sheet is whole");
    let mesh = &meshed.mesh;
    assert_eq!(mesh.triangles.len(), triangles);
    for triangle in &mesh.triangles {
        let [a, b, c] = triangle.vertices;
        assert!(a != b && b != c && c != a, "{triangle:?}");
        let [a, b, c] = [a, b, c].map(|v| mesh.positions[v as usize]);
        assert!((b - a).cross(c - a).z > 0., "{triangle:?}");
    }
    sorted_bits(&mesh.positions)
}

fn sorted_bits(points: &[Point3]) -> Vec<[u64; 3]> {
    let mut bits = points
        .iter()
        .map(|p| p.to_array().map(f64::to_bits))
        .collect::<Vec<_>>();
    bits.sort_unstable();
    bits
}

#[test]
fn a_mesh_sheet_keeps_a_rim_point_and_a_fan_centre_beside_it_apart_in_either_facet_order() {
    let at = |x: f64, y: f64| Point3::new(x, y, 0.);
    let centre = at(0.5, NEAR_RIM);
    let rim = [at(0., 0.), at(0.5, 0.), at(1., 0.), at(1., 1.), at(0., 1.)];
    let fan = (0..5)
        .map(|k| [centre, rim[k], rim[(k + 1) % 5]])
        .collect::<Vec<_>>();
    let mut points = rim.to_vec();
    points.push(centre);
    // The centre first in each triangle, so the file's first point, then last.
    for turn in [0, 1] {
        assert_eq!(
            whole_sheet_points(&stl_sheet(&fan, turn), 5),
            sorted_bits(&points),
            "turn {turn}"
        );
    }
}

#[test]
fn a_mesh_sheet_keeps_two_rim_corners_within_the_match_distance_apart_in_either_facet_order() {
    let at = |x: f64, y: f64| Point3::new(x, y, 0.);
    let points = [
        at(0., 0.),
        at(0.5, 0.),
        at(0.5 + NEAR_RIM, 0.),
        at(1., 0.),
        at(1., 1.),
        at(0., 1.),
    ];
    let [a, m, n, b, c, d] = points;
    let fan = [[d, a, m], [d, m, n], [d, n, b], [d, b, c]];
    let mut reversed = fan;
    reversed.reverse();
    for (order, triangles) in [("as listed", fan), ("reversed", reversed)] {
        assert_eq!(
            whole_sheet_points(&stl_sheet(&triangles, 0), 4),
            sorted_bits(&points),
            "{order}"
        );
    }
}

#[test]
fn the_deviation_covers_how_far_a_mesh_face_s_points_move_to_its_edges_corners() {
    // Within ten times the face's tolerance, so its domain matches the corner to the patch's point.
    const ALONG: f64 = 5. * BASE_TOLERANCE;
    let sheet = fan_sheet(ALONG);
    let meshed = whole(&sheet, &TOLERANCE, UvSource::Pcurve).expect("the sheet is whole");
    let deviation = meshed.deviation.expect("the face is within the chord");
    assert!(
        (deviation.bound() - ALONG).abs() <= ROUNDING && !deviation.is_proven(),
        "{deviation:?}"
    );
}

#[test]
fn a_scope_s_mesh_has_the_same_deviation_after_its_edit_ends() {
    let mut operation =
        golf_core::part::Operation::new(fan_sheet(0.)).expect("the sheet is current");
    let pending = operation.snapshot().expect("the edit has a version");
    let scope = golf_core::mesh::MeshScope::of_owner(&pending, only(&pending), UvSource::Pcurve)
        .expect("the edit is open");
    let plans = golf_core::mesh::EdgePlans::plan_all(&pending, scope.members(), &TOLERANCE)
        .expect("the edit is open")
        .plans;
    let deviation = || {
        golf_core::mesh::mesh_scope(&scope, &plans, BASE_TOLERANCE, &TOLERANCE, false)
            .0
            .deviation
    };
    let before = deviation();
    // The edges' and vertices' tolerance, which the mesh face's triangles can move by.
    assert_eq!(before, Some(golf_spaces::Error::estimated(BASE_TOLERANCE)));
    drop(operation);
    assert_eq!(deviation(), before);
}

/// The capped cylinder of radius 2 and height 1 without the disc in the hole of its top: a circle
/// a hair smaller than the top's rim, inside it and touching it.
fn sheet_with_a_hole_touching_its_outline() -> Part {
    let (r, h, gap, touch): (f64, f64, f64, f64) = (2., 1., 1e-5, 3.5);
    one_owner(true, |b| {
        let bottom_vertex = vertex_at(b, Point3::new(r, 0., 0.));
        let bottom = round(b, Point3::ZERO, r, 0., bottom_vertex);
        let top_vertex = vertex_at(b, Point3::new(r, 0., h));
        let top = round(b, Point3::new(0., 0., h), r, 0., top_vertex);
        let centre = Point3::new(gap * touch.cos(), gap * touch.sin(), h);
        let (start, radius) = (touch - 3. * TAU / 40., r - gap);
        let hole_vertex = vertex_at(
            b,
            centre + Vector3::new(radius * start.cos(), radius * start.sin(), 0.),
        );
        let hole = round(b, centre, radius, start, hole_vertex);
        let side = placed(
            Surface::Cylinder(Cylinder::new(r).expect("the radius is positive")),
            Isometry3::IDENTITY,
        );
        vec![
            face_of(b, &side, true, &[&[(bottom, false)], &[(top, true)]]),
            face_of(b, &plane_at(0.), false, &[&[(bottom, true)]]),
            face_of(b, &plane_at(h), true, &[&[(top, false)], &[(hole, true)]]),
        ]
    })
}

#[test]
fn a_sheet_face_whose_hole_touches_its_outline_meshes() {
    let sheet = sheet_with_a_hole_touching_its_outline();
    let meshed = whole(&sheet, &TOLERANCE, UvSource::Pcurve).expect("the sheet meshes");
    assert_eq!((meshed.failed, meshed.issues), (vec![], vec![]));
}
