/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::sync::Arc;

use golf::geometry::AccessError;
use golf::geometry::CurveKey;
use golf::geometry::Edge;
use golf::geometry::EdgeKey;
use golf::geometry::EdgeQuery;
use golf::geometry::Entity;
use golf::geometry::Face;
use golf::geometry::FaceKey;
use golf::geometry::FaceQuery;
use golf::geometry::Placed;
use golf::geometry::SpaceCurve;
use golf::geometry::StoredCurve;
use golf::geometry::Surface;
use golf::geometry::Vertex;
use golf::geometry::VertexKey;
use golf::part::Part;

#[path = "contract/levels.rs"]
mod levels;

#[path = "contract/relations.rs"]
mod relations;

#[path = "contract/composition.rs"]
mod composition;

#[path = "contract/attach.rs"]
mod attach;

#[path = "contract/face_cache.rs"]
mod face_cache;

#[path = "contract/edge_queries.rs"]
mod edge_queries;

#[path = "contract/face_queries.rs"]
mod face_queries;

/// How far an area integrated over planar faces may be from its closed form.
const AREA_ROUNDING: f64 = 1e-12;
/// The largest cross product of two unit normals counted as parallel.
const PARALLEL: f64 = 1e-9;

fn cube() -> Arc<Part> {
    Arc::new(
        golf::modelling_api::Part::cuboid(1., 1., 1., None)
            .expect("the unit cube builds")
            .into_part(),
    )
}

/// A sheet of plane faces, each bounded by the line loop through its corners and facing the side
/// they turn anticlockwise around; a face without the sense of its plane has its plane facing the
/// other way. Faces share the vertices and edges at equal corners. Returns the faces in order.
fn sheet(faces: &[(&[golf::spaces::Point3], bool)]) -> (Part, Vec<FaceKey>) {
    use golf::geometry::Curve;
    use golf::geometry::Line;
    use golf::geometry::Plane;
    use golf::geometry::Umm;
    use golf::part::BASE_TOLERANCE;
    let mut operation =
        golf::part::Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let mut vertices = Vec::new();
    let mut edges = Vec::new();
    let mut added = Vec::new();
    for &(corners, same_sense) in faces {
        let mut vertex =
            |point: golf::spaces::Point3| match vertices.iter().find(|&&(at, _)| at == point) {
                Some(&(_, vertex)) => vertex,
                None => {
                    let vertex = batch
                        .add_vertex(point, BASE_TOLERANCE)
                        .expect("the tolerance is valid");
                    vertices.push((point, vertex));
                    vertex
                }
            };
        let ends = corners.iter().map(|&p| vertex(p)).collect::<Vec<_>>();
        let coedges = (0..corners.len())
            .map(|i| {
                let j = (i + 1) % corners.len();
                let found = edges.iter().find_map(|&(at, edge)| match at {
                    at if at == [i, j].map(|k| corners[k]) => Some((edge, false)),
                    at if at == [j, i].map(|k| corners[k]) => Some((edge, true)),
                    _ => None,
                });
                let (edge, reversed) = found.unwrap_or_else(|| {
                    let (line, placement) =
                        Line::between(&corners[i], &corners[j]).expect("the corners differ");
                    let length = (corners[j] - corners[i]).length();
                    let curve = batch
                        .add_free_curve(Arc::new(Curve::Line(line)))
                        .expect("a line curve");
                    let edge = batch
                        .add_edge(
                            curve,
                            placement,
                            (Umm(0.), Umm(length)),
                            [ends[i], ends[j]],
                            BASE_TOLERANCE,
                        )
                        .expect("the line bounds an edge");
                    edges.push(([corners[i], corners[j]], edge));
                    (edge, false)
                });
                golf::part::Coedge::new(edge, reversed)
            })
            .collect();
        let [a, b, c] = [corners[0], corners[1], corners[2]];
        let normal = (b - a).cross(c - a);
        let normal = if same_sense { normal } else { -normal };
        let (plane, placement) = Plane::about(a, normal, b - a).expect("the corners make a plane");
        let surface = batch
            .add_surface(Arc::new(Surface::Plane(plane)))
            .expect("a plane surface");
        added.push(
            batch
                .add_face(
                    surface,
                    placement,
                    same_sense,
                    vec![coedges],
                    BASE_TOLERANCE,
                )
                .expect("the loop closes"),
        );
    }
    let shell = batch.add_shell(added.clone()).expect("sheet shell");
    batch.add_sheet(shell, None).expect("sheet");
    let result = batch.materialize().expect("the sheet has valid structure");
    let added = added
        .into_iter()
        .map(|face| result.face(face).expect("the face was installed"))
        .collect();
    (operation.commit().expect("the sheet accepts").0, added)
}

#[test]
fn loaded_dependencies_work_through_a_handle_without_the_part() {
    let part = cube();
    let (key, _) = part.edges().next().expect("the cube has edges");
    let snapshot = part.edge_handle(key).expect("the edge exists");
    assert_eq!(
        snapshot.end_points_local(),
        part.edge(key).expect("the edge exists").end_points_local()
    );
    let (face, _) = part.faces().next().expect("the cube has faces");
    let snapshot = part.face_handle(face).expect("the face exists");
    assert_eq!(
        snapshot.uncached().area(),
        part.face(face).expect("the face exists").area()
    );
    let bound = snapshot
        .uncached()
        .bound_domain()
        .expect("loaded bindings need no backing store");
    for (&edge, handle) in &bound.bindings.edges {
        assert!(
            bound
                .edge(edge)
                .is_ok_and(|found| std::ptr::eq(found, handle.pointer.as_ref()))
        );
    }
    for (&vertex, handle) in &bound.bindings.vertices {
        assert!(
            bound
                .vertex(vertex)
                .is_ok_and(|found| std::ptr::eq(found, handle.pointer.as_ref()))
        );
    }
}

#[test]
fn a_trimmed_loft_face_reports_no_curvature_through_the_public_facade() {
    use golf::geometry::Curve;
    use golf::geometry::Line;
    use golf::geometry::Loft;
    use golf::geometry::LoftSection;
    use golf::geometry::Umm;
    use golf::spaces::Isometry3;
    use golf::spaces::Point3;
    // A loft has no second derivatives, so a regular loft face has no curvature to report.
    let section = |y: f64| LoftSection {
        curve: Curve::Line(Line::new(1.).expect("the length is positive")),
        isometry: golf::spaces::Rigid::new(Isometry3::translation(0., y, 0.))
            .expect("finite section placement"),
        range: (0., 1.),
    };
    let loft = Loft::new(
        vec![section(0.), section(1.)],
        vec![0., 1.],
        1.,
        false,
        None,
    )
    .expect("two straight sections loft");
    let points = [Point3::ZERO, Point3::X, Point3::new(1., 1., 0.), Point3::Y];
    let mut operation =
        golf::part::Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let vertices = points.map(|point| {
        batch
            .add_vertex(point, golf::part::BASE_TOLERANCE)
            .expect("the tolerance is valid")
    });
    let coedges = (0..4)
        .map(|i| {
            let j = (i + 1) % 4;
            let (line, placement) =
                Line::between(&points[i], &points[j]).expect("the corners differ");
            let curve = Arc::new(SpaceCurve::free(
                Curve::Line(line),
                golf::spaces::Rigid::new(placement).expect("finite edge placement"),
            ));
            let edge = batch
                .add_placed_edge(
                    &curve,
                    (Umm(0.), Umm(1.)),
                    [vertices[i], vertices[j]],
                    golf::part::BASE_TOLERANCE,
                )
                .expect("the line bounds an edge");
            golf::part::Coedge::new(edge, false)
        })
        .collect();
    let surface = Arc::new(Placed::new(
        Surface::Loft(Box::new(loft)),
        golf::spaces::Rigid::IDENTITY,
    ));
    let face = batch
        .add_placed_face(&surface, true, vec![coedges], golf::part::BASE_TOLERANCE)
        .expect("the loft bounds a face");
    let shell = batch.add_shell(vec![face]).expect("sheet shell");
    batch.add_sheet(shell, None).expect("sheet");
    let result = batch
        .materialize()
        .expect("the loft face has valid structure");
    let face = result.face(face).expect("the face was installed");
    let (part, _) = operation.commit().expect("the loft face accepts");
    let view = part.face(face).expect("the part has the loft face");
    let held = view.domain().expect("the loft domain closes");
    assert!(held.parametric().is_some());
    assert_eq!(view.curvature(), Ok(None));
}

#[test]
fn curve_range_endpoints_and_topological_vertex_positions_are_distinct() {
    use golf::geometry::Curve;
    use golf::geometry::Line;
    use golf::geometry::Umm;
    use golf::spaces::Point3;
    const OFFSET: f64 = 1e-5;
    let mut operation =
        golf::part::Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let vertices = [Point3::new(0., OFFSET, 0.), Point3::new(1., OFFSET, 0.)];
    let ends = vertices.map(|point| {
        batch
            .add_vertex(point, OFFSET)
            .expect("the tolerance is valid")
    });
    let curve = Arc::new(SpaceCurve::free(
        Curve::Line(Line::new(1.).expect("the length is positive")),
        golf::spaces::Rigid::IDENTITY,
    ));
    let edge = batch
        .add_placed_edge(&curve, (Umm(0.), Umm(1.)), ends, OFFSET)
        .expect("the edge is valid");
    let wire = batch
        .add_shell_contents(golf::part::ShellContents::Wire(vec![edge]))
        .expect("wire shell");
    batch.add_wireframe(wire, None).expect("wireframe");
    let result = batch.materialize().expect("the edge has valid structure");
    let edge = result.edge(edge).expect("the edge was installed");
    let (part, _) = operation.commit().expect("the edge accepts");
    let view = part.edge(edge).expect("the edge exists");
    assert_eq!(view.end_points_local(), [Point3::ZERO, Point3::X]);
    assert_eq!(view.vertex_positions_local(), vertices);
}

#[test]
fn changed_records_keep_retained_results_independent() {
    use golf::spaces::Vector3;
    let original = cube();
    let (key, _) = original.faces().next().expect("the cube has faces");
    let old = original.face(key).expect("the original face exists");
    let old_domain = old.domain().expect("the original domain closes");
    // Moving the body changes only its placement; expressing the part in its first frame then
    // moves the records.
    let mut shifted = original.fork().expect("an editable copy").0;
    let (_, changes) = shifted
        .edit(|operation| {
            operation.move_by(&golf::spaces::Isometry3::translation(1., 0., 0.))?;
            operation.express_in_frame(golf::geometry::BodyPlacement::identity())?;
            Ok::<_, golf::part::OperationError>(())
        })
        .expect("the move accepts");
    let moved = changes
        .face(key)
        .expect("the map is of the cube")
        .expect("the face remains");
    assert!(!Arc::ptr_eq(
        &original.face_handle(key).expect("the face exists").pointer,
        &shifted
            .face_handle(moved)
            .expect("the moved face exists")
            .pointer
    ));
    let new = shifted.face(moved).expect("the moved face exists");
    let new_domain = new
        .domain()
        .expect("the moved face computes its own domain");
    let parameters = |domain: &golf::geometry::FaceDomain| {
        domain
            .parametric()
            .expect("the face is parametric")
            .domain
            .parameter_box()
    };
    assert_eq!(parameters(&old_domain), parameters(&new_domain));
    let old_point = old
        .try_point_inside_local()
        .expect("the original face has an interior")
        .expect("the cube has an interior")
        .1;
    let new_point = new
        .try_point_inside_local()
        .expect("the moved face has an interior")
        .expect("the cube has an interior")
        .1;
    // Expressing the part in the identity frame moves the records by the body's placement, so
    // the moved face's point is the original's point in the part, moved.
    /// How far a point placed by two rigid motions may be from one placed by their composition.
    const PLACED_ROUNDING: f64 = 4. * f64::EPSILON;
    let placed = original
        .body_placement(Entity::Face(key))
        .expect("the cube's body places the face")
        .rigid()
        * old_point
        + Vector3::X;
    assert!(
        (new_point - placed).length() <= PLACED_ROUNDING,
        "{new_point:?} {placed:?}"
    );
    assert_eq!(
        parameters(&new.domain().expect("the moved face still closes")),
        parameters(&new_domain)
    );
    assert_eq!(
        parameters(&old.domain().expect("the original face still closes")),
        parameters(&old_domain)
    );
    assert_eq!(old.area(), new.area());
}

#[test]
fn a_bound_domain_gives_the_part_s_vertex_records() {
    let part = cube();
    let (face, record) = part.faces().next().expect("the cube has faces");
    let vertex = record.loops[0][0].edge.pointer.ends[0].key;
    let view = part.face(face).expect("the part has the face");
    let bound = view
        .bound_domain()
        .expect("the loaded dependency graph remains complete");
    let id = *bound
        .bindings
        .vertices
        .iter()
        .find(|(_, handle)| handle.key == vertex)
        .expect("the current vertex has a numerical domain binding")
        .0;
    assert!(std::ptr::eq(
        bound.vertex(id).expect("the vertex is bound"),
        Part::vertex(&part, vertex).expect("the part has the vertex")
    ));
}

#[path = "contract/transport.rs"]
mod transport;
