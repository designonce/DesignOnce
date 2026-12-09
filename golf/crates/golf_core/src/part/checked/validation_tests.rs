/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Point3;
use golf_spaces::Vector3;
use itertools::Itertools;

use super::*;
use crate::geometry::Coedge;
use crate::geometry::Curve;
use crate::geometry::Line;
use crate::geometry::Placed;
use crate::geometry::Plane;
use crate::geometry::SpaceCurve;
use crate::geometry::Surface;
use crate::geometry::Umm;
use crate::part::BASE_TOLERANCE;
use crate::part::Issue;

#[test]
fn cached_edge_validation_compares_with_loops_without_using_the_cached_expected_list() {
    let (mut part, _, _, face) = triangle();
    assert_eq!(
        part.face(face)
            .expect("triangle face")
            .edges()
            .expect("the edge list computes")
            .len(),
        3
    );
    Arc::make_mut(
        Arc::make_mut(&mut part.geometry)
            .faces
            .get_mut(face)
            .expect("test fixture face"),
    )
    .loops
    .clear();
    let cached = part
        .validate_structure()
        .into_iter()
        .filter(|issue| matches!(issue, Issue::FaceCacheReferences { .. }))
        .collect::<Vec<_>>();
    assert_eq!(cached, vec![Issue::FaceCacheReferences { face }]);
}

fn triangle() -> (Part, [VertexKey; 3], Vec<EdgeKey>, FaceKey) {
    let mut operation = Operation::construction().expect("new fixture stream");
    let mut batch = operation.batch().expect("fixture construction");
    let (vertices, edges, face) = add_triangle(&mut batch, [Point3::ZERO, Point3::X, Point3::Y]);
    let shell = batch.add_shell(vec![face]).expect("triangle shell");
    batch.add_body(shell, vec![], None).expect("sheet owner");
    let result = batch.materialize().expect("fixture graph");
    let vertices = vertices.map(|vertex| result.vertex(vertex).expect("vertex key"));
    let edges = edges
        .into_iter()
        .map(|edge| result.edge(edge).expect("edge key"))
        .collect();
    let face = result.face(face).expect("face key");
    let (part, _) = operation.commit().expect("fixture accepts");
    (part, vertices, edges, face)
}

/// A flat triangular face with corners in counterclockwise order, its edges and vertices.
fn add_triangle(
    batch: &mut Batch<'_>,
    corners: [Point3; 3],
) -> ([BatchRef<Vertex>; 3], Vec<BatchRef<Edge>>, BatchRef<Face>) {
    let vertices = corners.map(|point| batch.add_vertex(point, BASE_TOLERANCE).expect("corner"));
    let coedges = (0..3)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 3]);
            let (line, isometry) = Line::between(&a, &b).expect("distinct corners");
            let curve = SpaceCurve::free(
                Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("finite placement"),
            );
            let edge = batch
                .add_placed_edge(
                    &curve,
                    (Umm(0.), Umm((b - a).length())),
                    [vertices[i], vertices[(i + 1) % 3]],
                    BASE_TOLERANCE,
                )
                .expect("triangle side");
            Coedge::new(edge, false)
        })
        .collect::<Vec<_>>();
    let edges = coedges.iter().map(|coedge| coedge.edge).collect::<Vec<_>>();
    let (plane, isometry) =
        Plane::about(corners[0], Vector3::Z, corners[1] - corners[0]).expect("triangle plane");
    let face = batch
        .add_placed_face(
            &Placed::new(
                Surface::Plane(plane),
                golf_spaces::Rigid::new(isometry).expect("finite placement"),
            ),
            true,
            vec![coedges],
            BASE_TOLERANCE,
        )
        .expect("triangle face");
    (vertices, edges, face)
}

fn with_duplicate_face(part: Part, face: FaceKey) -> Part {
    let mut operation = Operation::new(part).expect("start the edit");
    let mut batch = operation.batch().expect("duplicate fixture face batch");
    let first = batch.face(face).expect("source face");
    let shell = batch
        .operation
        .part()
        .expect("part")
        .shells()
        .next()
        .expect("shell")
        .0;
    let face = batch
        .operation
        .part()
        .expect("fixture part")
        .face_handle(face)
        .expect("source fixture face")
        .pointer;
    let draft = batch.face_draft(&face, None);
    let second = batch
        .add_face(
            draft.surface,
            draft.placement,
            draft.same_sense,
            draft.loops,
            draft.tolerance,
        )
        .expect("duplicate fixture face");
    let shell = batch.shell(shell).expect("shell");
    batch
        .set_shell_faces(shell, vec![first, second])
        .expect("shell members");
    batch.materialize().expect("duplicate face graph");
    let (part, _) = operation.commit().expect("duplicate fixture accepts");
    part
}

fn unpaired(edges: &[EdgeKey], uses: usize) -> Vec<Issue> {
    edges
        .iter()
        .map(|&edge| Issue::Unpaired { edge, uses })
        .collect()
}

#[test]
fn validating_compares_the_index_of_faces_by_edge_with_the_loops() {
    let (mut part, _, edges, face) = triangle();
    let unpaired = unpaired(&edges, 1);
    assert_eq!(part.validate_solid(), unpaired);

    Arc::make_mut(&mut part.derived)
        .get_mut()
        .expect("fixture has tables")
        .indexes
        .edge_faces
        .unlink(edges[1], face);
    assert_eq!(
        part.validate_solid(),
        vec![
            unpaired[0].clone(),
            Issue::Index { edge: edges[1] },
            unpaired[1].clone(),
            unpaired[2].clone(),
        ]
    );
}

#[test]
fn validating_compares_the_index_of_edges_by_vertex_with_the_edges() {
    let (mut part, vertices, edges, _) = triangle();
    let unpaired = unpaired(&edges, 1);
    assert_eq!(part.validate_solid(), unpaired);
    assert_eq!(
        part.vertex_edges(vertices[1]).expect("indexed vertex"),
        &BTreeSet::from([edges[0], edges[1]])
    );
    assert_eq!(part.validate_solid(), unpaired);

    Arc::make_mut(&mut part.derived)
        .get_mut()
        .expect("fixture has tables")
        .indexes
        .vertex_edges
        .unlink(vertices[1], edges[0]);
    let mut expected = unpaired;
    expected.push(Issue::VertexIndex {
        vertex: vertices[1],
    });
    assert_eq!(part.validate_solid(), expected);
}

#[test]
fn validating_finds_missing_records_ranges_off_their_curves_and_unjoined_loops() {
    let (mut part, vertices, edges, face) = triangle();
    Arc::make_mut(&mut part.geometry)
        .vertices
        .remove(vertices[0]);
    let mut expected = vec![
        Issue::NoVertex {
            edge: edges[0],
            vertex: vertices[0],
        },
        Issue::NoVertex {
            edge: edges[2],
            vertex: vertices[0],
        },
    ];
    expected.extend(unpaired(&edges, 1));
    expected.push(Issue::FaceCacheReferences { face });
    assert_eq!(part.validate_solid(), expected);

    let (mut part, vertices, edges, face) = triangle();
    Arc::make_mut(&mut part.geometry).edges.remove(edges[1]);
    let mut expected = vec![Issue::NoEdge {
        face,
        edge: edges[1],
    }];
    expected.extend(unpaired(&[edges[0], edges[2]], 1));
    expected.push(Issue::FaceCacheReferences { face });
    expected.push(Issue::DeadEdgeIndex { edge: edges[1] });
    expected.extend([
        Issue::VertexIndex {
            vertex: vertices[1],
        },
        Issue::VertexIndex {
            vertex: vertices[2],
        },
    ]);
    assert_eq!(part.validate_solid(), expected);

    let (mut part, _, edges, face) = triangle();
    if let Some(edge) = Arc::make_mut(&mut part.geometry)
        .edges
        .get_mut(edges[0])
        .map(Arc::make_mut)
    {
        edge.update(|inputs| inputs.range = (Umm(0.), Umm(2.)));
    }
    let mut expected = vec![
        Issue::Range { edge: edges[0] },
        Issue::StaleFaceHandle { face },
    ];
    expected.extend(unpaired(&edges, 1));
    expected.push(Issue::FaceCacheReferences { face });
    assert_eq!(part.validate_solid(), expected);

    let (mut part, _, edges, face) = triangle();
    if let Some(rec) = Arc::make_mut(&mut part.geometry)
        .faces
        .get_mut(face)
        .map(Arc::make_mut)
    {
        rec.update(|inputs| inputs.loops[0][1].reversed = true);
    }
    let mut expected = vec![Issue::Unjoined {
        face,
        r#loop: 0,
        after: 0,
    }];
    expected.extend(unpaired(&edges, 1));
    expected.push(Issue::StaleShellHandle {
        shell: part.shells().next().expect("triangle shell").0,
    });
    assert_eq!(part.validate_solid(), expected);
}

#[test]
fn validating_compares_plural_shell_membership_with_the_records() {
    let (part, _, _, face) = triangle();
    let mut part = part;
    let shell = part
        .face_shells(face)
        .expect("fixture shell")
        .iter()
        .copied()
        .collect_array::<1>()
        .expect("one shell")[0];
    let before = part.validate_solid();
    Arc::make_mut(&mut part.derived)
        .get_mut()
        .expect("fixture has tables")
        .indexes
        .face_shells
        .unlink(face, shell);
    let mut expected = before.clone();
    expected.push(Issue::ShellIndex { face });
    assert_eq!(part.validate_solid(), expected);
    Arc::make_mut(&mut part.derived)
        .get_mut()
        .expect("fixture has tables")
        .indexes
        .face_shells
        .link(face, shell);
    assert_eq!(part.validate_solid(), before);
}

#[test]
fn a_complete_sheet_lists_each_face_once() {
    let (part, _, _, _) = triangle();
    assert!(part.each_face_in_one_shell());
}

#[test]
fn validating_detects_shell_handles_to_replaced_face_owners() {
    let (part, _, _, face) = triangle();
    let mut part = part;
    let shell = part
        .face_shells(face)
        .expect("fixture shell")
        .iter()
        .copied()
        .collect_array::<1>()
        .expect("one shell")[0];
    let before = part.validate_solid();
    let original = part
        .geometry
        .faces
        .get(face)
        .expect("the face exists")
        .clone();
    *Arc::make_mut(&mut part.geometry)
        .faces
        .get_mut(face)
        .expect("the face exists") = Arc::new(original.as_ref().clone());
    let mut expected = before.clone();
    expected.push(Issue::StaleShellHandle { shell });
    assert_eq!(part.validate_solid(), expected);
    part.release(crate::part::Level::FaceMesh, &[face])
        .expect("cache eviction leaves structural corruption visible");
    assert_eq!(part.validate_solid(), expected);
    *Arc::make_mut(&mut part.geometry)
        .faces
        .get_mut(face)
        .expect("the face remains") = original;
    assert_eq!(part.validate_solid(), before);
}

#[test]
fn validating_finds_edges_used_twice_one_way_and_shells_naming_missing_faces() {
    let (mut part, _, edges, face) = triangle();
    part = with_duplicate_face(part, face);
    let same_way = edges
        .iter()
        .map(|&edge| Issue::SameWay { edge })
        .collect::<Vec<_>>();
    assert_eq!(part.validate_solid(), same_way);

    let (part, _, edges, face) = triangle();
    let mut part = part;
    let shell = part
        .face_shells(face)
        .expect("fixture shell")
        .iter()
        .copied()
        .collect_array::<1>()
        .expect("one shell")[0];
    Arc::make_mut(&mut part.geometry).faces.remove(face);
    let mut expected = edges
        .iter()
        .flat_map(|&edge| [Issue::Index { edge }, Issue::Unpaired { edge, uses: 0 }])
        .collect::<Vec<_>>();
    expected.push(Issue::NoFace { shell, face });
    expected.push(Issue::PreparedRow { face });
    assert_eq!(part.validate_solid(), expected);
}
#[test]
fn validating_reports_dead_geometry_without_resolving_invalid_views() {
    let (mut part, _, edges, face) = triangle();
    let curve = part
        .geometry
        .edges
        .get(edges[0])
        .expect("the triangle has edges")
        .curve
        .key;
    let surface = part
        .geometry
        .faces
        .get(face)
        .expect("the triangle has a face")
        .surface
        .key;
    Arc::make_mut(&mut part.geometry).curves.remove(curve);
    Arc::make_mut(&mut part.geometry).surfaces.remove(surface);
    let mut expected = vec![
        Issue::NoCurve {
            edge: edges[0],
            curve,
        },
        Issue::NoSurface { face, surface },
    ];
    expected.extend(unpaired(&edges, 1));
    assert_eq!(part.validate_solid(), expected);
}
#[test]
fn validating_checks_stored_support_keys_and_owners() {
    let mut operation = Operation::construction().expect("new fixture stream");
    let mut batch = operation.batch().expect("fixture geometry batch");
    let surface = batch
        .add_surface(Arc::new(Surface::Plane(Plane)))
        .expect("plane");
    let curve = batch
        .add_surface_curve(
            surface,
            Arc::new(crate::geometry::Pcurve::new(
                Curve::Line(Line::new(1.).expect("positive span")),
                golf_spaces::Rigid::IDENTITY,
            )),
        )
        .expect("supported curve");
    let result = batch.materialize().expect("fixture graph");
    let surface = result.surface(surface).expect("surface key");
    let curve = result.curve(curve).expect("curve key");
    let (mut part, _) = operation.commit().expect("fixture accepts");
    assert_eq!(part.validate_solid(), vec![]);
    let mut missing = part.snapshot().expect("complete part snapshot");
    Arc::make_mut(&mut missing.geometry)
        .surfaces
        .remove(surface);
    assert_eq!(
        missing.validate(),
        vec![
            Issue::NoSupportingSurface { curve, surface },
            Issue::CurveSupport { curve },
        ]
    );
    *Arc::make_mut(&mut part.geometry)
        .surfaces
        .get_mut(surface)
        .expect("fixture surface") = Arc::new(Surface::Plane(Plane));
    assert_eq!(part.validate_solid(), vec![Issue::CurveSupport { curve }]);
}

#[test]
fn validating_detects_vertex_handles_to_another_record_under_the_same_key() {
    let (mut part, vertices, edges, face) = triangle();
    let replacement = Arc::new(part.vertex(vertices[0]).expect("the vertex exists").clone());
    *Arc::make_mut(&mut part.geometry)
        .vertices
        .get_mut(vertices[0])
        .expect("fixture vertex") = replacement;
    let mut expected = vec![
        Issue::StaleEdgeHandle { edge: edges[0] },
        Issue::StaleEdgeHandle { edge: edges[2] },
    ];
    expected.extend(unpaired(&edges, 1));
    expected.push(Issue::FaceCacheReferences { face });
    assert_eq!(part.validate_solid(), expected);
}
#[test]
fn validating_finds_cached_bindings_to_replaced_draft_records() {
    let (mut part, vertices, edges, face) = triangle();
    part.face(face)
        .expect("the face exists")
        .bound_domain()
        .expect("the triangle closes");
    let replacement = Arc::new(part.vertex(vertices[0]).expect("the vertex exists").clone());
    *Arc::make_mut(&mut part.geometry)
        .vertices
        .get_mut(vertices[0])
        .expect("fixture vertex") = replacement;
    let expected = [
        Issue::StaleEdgeHandle { edge: edges[0] },
        Issue::StaleEdgeHandle { edge: edges[2] },
    ]
    .into_iter()
    .chain(unpaired(&edges, 1))
    .chain([Issue::FaceCacheReferences { face }])
    .collect::<Vec<_>>();
    assert_eq!(part.validate_solid(), expected);
}

#[test]
fn structural_validation_checks_body_shells_against_the_owner_index() {
    let (mut part, _, _, _) = triangle();
    let (body, shell) = part
        .bodies()
        .next()
        .map(|(key, body)| (key, body.bounding))
        .expect("one body");
    Arc::make_mut(&mut part.shell_owners).remove(&shell);
    assert!(part.validate_structure().contains(&Issue::Adjacency {
        child: Entity::Shell(shell),
        parent: Entity::Body(body)
    }));
    let stale = ShellKey::null();
    Arc::make_mut(&mut part.shell_owners).insert(stale, Owner::Body(body));
    assert!(part.validate_structure().contains(&Issue::Adjacency {
        child: Entity::Shell(stale),
        parent: Entity::Body(body)
    }));
    let wire = Shell::from_contents(ShellContents::Wire(Vec::new()));
    *Arc::make_mut(&mut part.geometry)
        .shells
        .get_mut(shell)
        .expect("outer shell") = Arc::new(wire);
    Arc::make_mut(
        Arc::make_mut(&mut part.owners.bodies)
            .get_mut(body)
            .expect("body"),
    )
    .voids = Arc::from([stale]);
    assert!(
        part.validate_structure()
            .contains(&Issue::OpenBody { body, shell })
    );
}

#[test]
fn validating_reports_a_missing_or_orphaned_prepared_row() {
    let (part, _, edges, face) = triangle();
    let (other, _, _, other_face) = triangle();
    let other = with_duplicate_face(other, other_face);
    let orphan = other
        .faces()
        .map(|(key, _)| key)
        .find(|&key| key != other_face)
        .expect("the duplicate face");
    assert!(part.face_record(orphan).is_err());
    let baseline = unpaired(&edges, 1);
    assert_eq!(part.validate_solid(), baseline);

    let mut missing = part.snapshot().expect("complete part snapshot");
    let row = Arc::make_mut(&mut missing.derived)
        .get_mut()
        .expect("fixture has tables")
        .faces
        .remove(face)
        .expect("the face has a row");
    let mut expected = baseline.clone();
    expected.push(Issue::PreparedRow { face });
    assert_eq!(missing.validate_solid(), expected);

    let mut orphaned = part.snapshot().expect("complete part snapshot");
    Arc::make_mut(&mut orphaned.derived)
        .get_mut()
        .expect("fixture has tables")
        .faces
        .insert(orphan, row);
    let mut expected = baseline;
    expected.push(Issue::PreparedRow { face: orphan });
    assert_eq!(orphaned.validate_solid(), expected);
}

#[test]
fn validating_reports_a_domain_binding_left_out_with_the_lazy_cache_empty() {
    let (part, _, edges, face) = triangle();
    let baseline = unpaired(&edges, 1);
    let mut missing = part
        .snapshot()
        .expect("complete part snapshot")
        .with_empty_cache_for_test();
    let row = Arc::make_mut(&mut missing.derived)
        .get_mut()
        .expect("fixture has tables")
        .faces
        .get_mut(face)
        .expect("the face has a row");
    let geometry = row.geometry.as_mut().expect("the triangle has a domain");
    let mut bindings = geometry
        .bindings
        .as_deref()
        .expect("the triangle's domain is bound")
        .clone();
    bindings.edges.pop_first().expect("a bound edge");
    geometry.bindings = Ok(Arc::new(bindings));
    let mut expected = baseline;
    expected.push(Issue::FaceCacheReferences { face });
    assert_eq!(missing.validate_solid(), expected);
}

#[test]
fn a_face_whose_domain_is_bound_to_no_record_is_left_out_of_its_owner_s_mesh() {
    let (part, _, edges, face) = triangle();
    let tolerance = crate::mesh::Tolerance::new(0.01, 0.);
    // The face's bindings with one edge's entry left out, and bindings that could not be made.
    for left_out in [true, false] {
        let mut unbound = part
            .snapshot()
            .expect("complete part snapshot")
            .with_empty_cache_for_test();
        let row = Arc::make_mut(&mut unbound.derived)
            .get_mut()
            .expect("fixture has tables")
            .faces
            .get_mut(face)
            .expect("the face has a row");
        let geometry = row.geometry.as_mut().expect("the triangle has a domain");
        let (bindings, missing) = match left_out {
            true => {
                let mut bindings = geometry
                    .bindings
                    .as_deref()
                    .expect("the triangle's domain is bound")
                    .clone();
                let (_, handle) = bindings.edges.pop_first().expect("a bound edge");
                (Ok(Arc::new(bindings)), handle.key)
            }
            false => (Err(AccessError::Unbound(Entity::Edge(edges[0]))), edges[0]),
        };
        geometry.bindings = bindings;
        // The face is listed as left without triangles, with the edge its domain names that is
        // bound to no record.
        let owner = unbound.owners().next().expect("the triangle is a body");
        let meshed = crate::mesh::mesh(&unbound, owner, &tolerance, crate::mesh::UvSource::Pcurve)
            .expect("the part can be read");
        assert_eq!(
            meshed.failed,
            vec![(
                face,
                crate::mesh::MeshError::Domain {
                    face,
                    error: AccessError::Unbound(Entity::Edge(missing)).into(),
                }
            )],
            "{left_out}"
        );
    }
}

#[test]
fn a_face_read_fails_where_the_derived_tables_cannot_be_rebuilt() {
    let (mut part, _, edges, face) = triangle();
    Arc::make_mut(&mut part.geometry).edges.remove(edges[1]);
    part.derived = Arc::default();
    assert_eq!(part.face(face).err(), Some(ContextError::Failed.into()),);
    let edge = part
        .edge(edges[0])
        .expect("an edge read needs no derived tables");
    assert!(edge.bounds_local().is_ok());
    assert!(part.derived.get().is_none());
}

/// The unit cube as a body: planar faces bounded by line edges, its shell and its faces.
fn cube() -> (Part, ShellKey, Vec<FaceKey>) {
    const FACES: [[usize; 4]; 6] = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let corner = |i: usize| Point3::new((i & 1) as f64, ((i >> 1) & 1) as f64, (i >> 2) as f64);
    let mut operation = Operation::construction().expect("new fixture stream");
    let mut batch = operation.batch().expect("fixture construction");
    let vertices = (0..8)
        .map(|i| batch.add_vertex(corner(i), BASE_TOLERANCE).expect("corner"))
        .collect::<Vec<_>>();
    let mut edges: Vec<([usize; 2], BatchRef<Edge>)> = Vec::new();
    let faces = FACES
        .map(|corners| {
            let coedges = (0..4)
                .map(|k| {
                    let (a, b) = (corners[k], corners[(k + 1) % 4]);
                    if let Some(&(_, edge)) = edges.iter().find(|(ends, _)| *ends == [b, a]) {
                        return Coedge::new(edge, true);
                    }
                    let (line, isometry) =
                        Line::between(&corner(a), &corner(b)).expect("distinct corners");
                    let curve = SpaceCurve::free(
                        Curve::Line(line),
                        golf_spaces::Rigid::new(isometry).expect("finite placement"),
                    );
                    let edge = batch
                        .add_placed_edge(
                            &curve,
                            (Umm(0.), Umm(1.)),
                            [vertices[a], vertices[b]],
                            BASE_TOLERANCE,
                        )
                        .expect("cube edge");
                    edges.push(([a, b], edge));
                    Coedge::new(edge, false)
                })
                .collect::<Vec<_>>();
            let [a, b, c, _] = corners.map(corner);
            let (plane, isometry) =
                Plane::about(a, (b - a).cross(c - a), b - a).expect("cube face plane");
            batch
                .add_placed_face(
                    &Placed::new(
                        Surface::Plane(plane),
                        golf_spaces::Rigid::new(isometry).expect("finite placement"),
                    ),
                    true,
                    vec![coedges],
                    BASE_TOLERANCE,
                )
                .expect("cube face")
        })
        .to_vec();
    let shell = batch.add_shell(faces.clone()).expect("cube shell");
    batch.add_body(shell, vec![], None).expect("cube body");
    let result = batch.materialize().expect("fixture graph");
    let shell = result.shell(shell).expect("shell key");
    let faces = faces
        .into_iter()
        .map(|face| result.face(face).expect("face key"))
        .collect();
    let (part, _) = operation.commit().expect("fixture accepts");
    (part, shell, faces)
}

#[test]
fn a_failed_face_read_leaves_the_shell_tree_to_be_built_by_the_next_call() {
    let (part, shell, faces) = cube();
    let mut missing = part.snapshot().expect("complete part snapshot");
    let row = Arc::make_mut(&mut missing.derived)
        .get_mut()
        .expect("fixture has tables")
        .faces
        .remove(faces[0])
        .expect("the face has a row");
    {
        let query = missing.shell(shell).expect("the cube has its shell");
        assert_eq!(query.holds_face_tree(), Ok(false));
        assert_eq!(
            query.face_tree_local().err(),
            Some(ContextError::Failed.into())
        );
        assert_eq!(
            query.walls_local(BASE_TOLERANCE).err(),
            Some(ContextError::Failed.into())
        );
        assert_eq!(query.holds_face_tree(), Ok(false));
    }
    Arc::make_mut(&mut missing.derived)
        .get_mut()
        .expect("fixture has tables")
        .faces
        .insert(faces[0], row);
    let query = missing.shell(shell).expect("the cube has its shell");
    let walls = query
        .walls_local(BASE_TOLERANCE)
        .expect("the shell's faces are read");
    assert_eq!(query.holds_face_tree(), Ok(true));
    assert_eq!(walls.encloses(&Point3::splat(0.5)), Some(true));
}

fn many_copy_triangle_part(copies: usize) -> (Part, FaceKey) {
    let (part, _, _, face) = triangle();
    let mut operation = Operation::new(part).expect("start the edit");
    let mut batch = operation.batch().expect("a batch");
    let record = batch
        .operation
        .part()
        .expect("fixture part")
        .face_handle(face)
        .expect("the triangle's face")
        .pointer;
    let (body, data) = batch
        .operation
        .part()
        .expect("fixture part")
        .bodies()
        .next()
        .expect("the triangle's body");
    let old_shell = data.bounding;
    let old_body = batch.body(body).expect("the triangle's body");
    batch.remove_body(old_body).expect("the body is replaced");
    let old_shell = batch.shell(old_shell).expect("the triangle's sheet");
    batch
        .remove_shell(old_shell)
        .expect("the sheet is replaced");
    let original = batch.face(face).expect("the triangle's face");
    let faces = std::iter::once(original)
        .chain((0..copies).map(|_| {
            let draft = batch.face_draft(&record, None);
            batch
                .add_face(
                    draft.surface,
                    draft.placement,
                    draft.same_sense,
                    draft.loops,
                    draft.tolerance,
                )
                .expect("a copy of the face")
        }))
        .collect::<Vec<_>>();
    let shell = batch
        .add_shell(faces)
        .expect("a sheet of the face and its copies");
    batch
        .add_body(shell, Vec::new(), None)
        .expect("a body of the sheet");
    batch.materialize().expect("the copies install");
    let (part, _) = operation.commit().expect("the copies accept");
    (part, face)
}

fn with_occupied_rayon_pool<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, std::sync::mpsc::RecvTimeoutError> {
    let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let (ready, readied) = std::sync::mpsc::channel();
    let held = gate.clone();
    rayon::spawn_broadcast(move |_| {
        ready.send(()).expect("the test is waiting");
        let (open, opened) = &*held;
        let mut open = open.lock().expect("the gate is not poisoned");
        while !*open {
            open = opened.wait(open).expect("the gate is not poisoned");
        }
    });
    for _ in 0..rayon::current_num_threads() {
        readied
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("each worker reaches the gate");
    }
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(work());
    });
    let result = finished.recv_timeout(std::time::Duration::from_secs(20));
    *gate.0.lock().expect("the gate is not poisoned") = true;
    gate.1.notify_all();
    result
}

#[test]
fn a_part_s_first_face_read_after_a_failed_edit_needs_no_thread_pool_worker() {
    let (probe, _, _, probe_face) = triangle();
    let work = crate::part::levels::domain_work(
        &probe.face_handle(probe_face).expect("fixture face").pointer,
    );
    let copies = usize::try_from(crate::part::levels::PARALLEL_WORK.div_ceil(work))
        .expect("copy count fits in usize");
    assert!((copies as u64 + 1) * work >= crate::part::levels::PARALLEL_WORK);
    let (mut part, face) = many_copy_triangle_part(copies);
    assert!(
        part.edit(|_| Err::<(), _>(OperationError::Removed))
            .is_err()
    );
    assert!(part.derived.get().is_none());
    let read = with_occupied_rayon_pool(move || {
        part.face(face).expect("the face exists").domain().is_ok()
    });
    assert_eq!(read, Ok(true));
}

#[test]
fn a_rejected_edit_on_a_cold_part_needs_no_thread_pool_worker() {
    let (probe, _, _, probe_face) = triangle();
    let work = crate::part::levels::domain_work(
        &probe.face_handle(probe_face).expect("fixture face").pointer,
    );
    let copies = usize::try_from(crate::part::levels::PARALLEL_WORK.div_ceil(work))
        .expect("copy count fits in usize");
    let (mut part, _) = many_copy_triangle_part(copies);
    assert!(
        part.edit(|_| Err::<(), _>(OperationError::Removed))
            .is_err()
    );
    assert!(part.derived.get().is_none());
    let result = with_occupied_rayon_pool(move || {
        let rejected = part.edit(|_| Err::<(), _>(OperationError::Removed));
        (rejected.err(), part.derived.get().is_none())
    });
    assert_eq!(result, Ok((Some(OperationError::Removed), true)));
}

#[test]
fn parallel_cold_rebuild_matches_serial_and_races_cleanly_with_face_reads() {
    let (probe, _, _, probe_face) = triangle();
    let work = crate::part::levels::domain_work(
        &probe.face_handle(probe_face).expect("fixture face").pointer,
    );
    let copies = usize::try_from(crate::part::levels::PARALLEL_WORK.div_ceil(work))
        .expect("copy count fits in usize")
        .max(crate::part::measure::PARALLEL_FACES);
    let (mut part, face) = many_copy_triangle_part(copies);

    // Clone a heterogeneous variant with a distinct triangle (area 3) and a loopless failing face.
    let (mut mixed, _) = part.fork().expect("fork mixed part");
    let (distinct_face, failing_face) = mixed
        .edit(|op| {
            let mut batch = op.batch()?;
            let corners = [
                Point3::new(0., 0., 1.),
                Point3::new(2., 0., 1.),
                Point3::new(0., 3., 1.),
            ];
            let vertices = corners.map(|p| batch.add_vertex(p, BASE_TOLERANCE).expect("corner"));
            let coedges = (0..3)
                .map(|i| {
                    let (a, b) = (corners[i], corners[(i + 1) % 3]);
                    let (line, isometry) = Line::between(&a, &b).expect("distinct corners");
                    let curve = SpaceCurve::free(
                        Curve::Line(line),
                        golf_spaces::Rigid::new(isometry).expect("valid test placement"),
                    );
                    let edge = batch
                        .add_placed_edge(
                            &curve,
                            (Umm(0.), Umm((b - a).length())),
                            [vertices[i], vertices[(i + 1) % 3]],
                            BASE_TOLERANCE,
                        )
                        .expect("distinct side");
                    Coedge::new(edge, false)
                })
                .collect::<Vec<_>>();
            let (plane, isometry) =
                Plane::about(corners[0], Vector3::Z, corners[1] - corners[0]).expect("plane");
            let distinct = batch.add_placed_face(
                &Placed::new(
                    Surface::Plane(plane),
                    golf_spaces::Rigid::new(isometry).expect("valid test placement"),
                ),
                true,
                vec![coedges],
                BASE_TOLERANCE,
            )?;
            let failing = batch.add_placed_face(
                &Placed::new(Surface::Plane(Plane), golf_spaces::Rigid::IDENTITY),
                true,
                Vec::new(),
                BASE_TOLERANCE,
            )?;
            let shell = batch.add_shell(vec![distinct, failing])?;
            batch.add_body(shell, Vec::new(), None)?;
            let installed = batch.materialize()?;
            Ok::<_, OperationError>((installed.face(distinct)?, installed.face(failing)?))
        })
        .expect("install heterogeneous faces")
        .0;

    let serial = Derived::from_geometry(&mixed.geometry).expect("serial rebuild");
    let parallel = Derived::from_geometry_parallel(&mixed.geometry).expect("parallel rebuild");
    assert_eq!(serial.faces.len(), parallel.faces.len());
    let mut saw_distinct = false;
    let mut saw_failure = false;
    for (key, s_row) in serial.faces.iter() {
        let p_row = parallel.faces.get(key).expect("matching parallel row");
        assert_eq!(s_row.precision, p_row.precision);
        match (&s_row.geometry, &p_row.geometry) {
            (Ok(s_geom), Ok(p_geom)) => {
                super::tests::assert_same_domain([&s_geom.domain, &p_geom.domain]);
                let s_bind = s_geom.bindings.as_ref().expect("serial bindings");
                let p_bind = p_geom.bindings.as_ref().expect("parallel bindings");
                assert_eq!(s_bind.edges.len(), p_bind.edges.len());
                for (id, s_edge) in &s_bind.edges {
                    let p_edge = p_bind.edges.get(id).expect("matching bound edge");
                    assert!(Arc::ptr_eq(&s_edge.pointer, &p_edge.pointer));
                }
                assert_eq!(s_bind.vertices.len(), p_bind.vertices.len());
                for (id, s_vertex) in &s_bind.vertices {
                    let p_vertex = p_bind.vertices.get(id).expect("matching bound vertex");
                    assert!(Arc::ptr_eq(&s_vertex.pointer, &p_vertex.pointer));
                }
                if key == distinct_face {
                    saw_distinct = true;
                }
            }
            (Err(s_err), Err(p_err)) => {
                assert_eq!(s_err, p_err);
                if key == failing_face {
                    assert_eq!(*s_err, crate::geometry::DomainError::NoOuterLoop);
                    saw_failure = true;
                }
            }
            _ => panic!("serial and parallel domain outcomes diverged for {key:?}"),
        }
    }
    assert!(saw_distinct);
    assert!(saw_failure);

    assert!(
        part.edit(|_| Err::<(), _>(OperationError::Removed))
            .is_err()
    );
    assert!(part.derived.get().is_none());
    let shared = part.snapshot().expect("snapshot shares cold derived cell");
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let (tx, rx) = std::sync::mpsc::channel();
    let b_mass = barrier.clone();
    let tx_mass = tx.clone();
    let mass_part = part.snapshot().expect("snapshot for mass thread");
    std::thread::spawn(move || {
        b_mass.wait();
        let _ = tx_mass.send((
            0usize,
            mass_part.mass_properties().map(|m| (m.area, m.volume)),
        ));
    });
    std::thread::spawn(move || {
        barrier.wait();
        let read = shared
            .face(face)
            .expect("face exists")
            .domain()
            .map(|_| (0., 0.));
        let _ = tx.send((1usize, read));
    });
    let mut mass_result = None;
    let mut face_ok = false;
    for _ in 0..2 {
        let (who, outcome) = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("concurrent cold reads finish without deadlock");
        if who == 0 {
            mass_result = Some(outcome.expect("mass properties succeed"));
        } else {
            assert!(outcome.is_ok());
            face_ok = true;
        }
    }
    let (area, volume) = mass_result.expect("mass thread reported");
    let expected_area = (copies + 1) as f64 * 0.5;
    assert!((area - expected_area).abs() <= golf_spaces::rounding::over(copies + 1, 0.5));
    assert_eq!(volume, 0.);
    assert!(face_ok);
    assert!(part.derived.get().is_some());
}

#[test]
fn parallel_mass_properties_reports_structural_corruption_without_caching_derived() {
    let (mut part, _) = many_copy_triangle_part(crate::part::measure::PARALLEL_FACES);
    let edge = part.edges().next().expect("at least one triangle edge").0;
    Arc::make_mut(&mut part.geometry).edges.remove(edge);
    part.derived = Arc::default();
    assert_eq!(
        part.mass_properties(),
        Err(crate::geometry::DomainError::Access(
            crate::geometry::AccessError::Context(ContextError::Failed),
        )),
    );
    assert!(part.derived.get().is_none());
}

/// The triangle's face and a copy of it for each entry of `copies` in one sheet. A copy runs
/// round its loop the other way where its entry is true, so it closes the sheet against the
/// triangle, and the same way otherwise. With `apart`, the sheet also holds a second triangle that
/// shares nothing with the first.
fn triangle_sheet(copies: &[bool], apart: bool) -> (Part, SheetKey, Vec<EdgeKey>) {
    let (part, _, edges, face) = triangle();
    let (body, shell) = part
        .bodies()
        .next()
        .map(|(key, body)| (key, body.bounding))
        .expect("the triangle's body");
    let mut operation = Operation::new(part).expect("start the edit");
    let mut batch = operation.batch().expect("a batch");
    let record = batch
        .operation
        .part()
        .expect("fixture part")
        .face_handle(face)
        .expect("the triangle's face")
        .pointer;
    let old_body = batch.body(body).expect("the triangle's body");
    batch.remove_body(old_body).expect("the body is replaced");
    let old_shell = batch.shell(shell).expect("the triangle's shell");
    batch
        .remove_shell(old_shell)
        .expect("the shell is replaced");
    let mut faces = vec![batch.face(face).expect("the triangle's face")];
    for &reversed in copies {
        let mut draft = batch.face_draft(&record, None);
        if reversed {
            draft.same_sense = !draft.same_sense;
            for row in &mut draft.loops {
                row.reverse();
                row.iter_mut()
                    .for_each(|coedge| coedge.reversed = !coedge.reversed);
            }
        }
        faces.push(
            batch
                .add_face(
                    draft.surface,
                    draft.placement,
                    draft.same_sense,
                    draft.loops,
                    draft.tolerance,
                )
                .expect("a copy of the face"),
        );
    }
    if apart {
        let corners = [
            Point3::new(5., 0., 0.),
            Point3::new(6., 0., 0.),
            Point3::new(5., 1., 0.),
        ];
        faces.push(add_triangle(&mut batch, corners).2);
    }
    let shell = batch.add_shell(faces).expect("the sheet's shell");
    let sheet = batch.add_sheet(shell, None).expect("the sheet");
    let sheet = batch
        .materialize()
        .expect("the sheet installs")
        .sheet(sheet)
        .expect("the sheet's key");
    let (part, _) = operation.commit().expect("the sheet accepts");
    (part, sheet, edges)
}

/// The edges that one face of the part uses once each, by the vertices at their ends.
fn free_edge_ends(part: &Part) -> BTreeMap<VertexKey, usize> {
    part.edges()
        .filter(|(key, _)| part.edge_faces(*key).expect("an edge of the part").len() == 1)
        .flat_map(|(_, edge)| edge.ends())
        .fold(BTreeMap::new(), |mut ends, vertex| {
            *ends.entry(vertex).or_default() += 1;
            ends
        })
}

#[test]
fn an_open_sheet_is_valid_and_its_free_edges_form_loops() {
    let (part, sheet, edges) = triangle_sheet(&[], false);
    assert_eq!(
        part.sheets().map(|(key, _)| key).collect::<Vec<_>>(),
        [sheet]
    );
    assert_eq!(part.validate(), []);
    assert_eq!(part.validate_solid(), []);
    let ends = free_edge_ends(&part);
    assert_eq!(ends.len(), 3);
    assert!(ends.values().all(|&n| n == 2), "{ends:?}");
    assert!(
        edges
            .iter()
            .all(|&edge| part.edge_faces(edge).expect("an edge").len() == 1)
    );
}

#[test]
fn a_sheet_whose_loop_does_not_join_is_refused() {
    let (mut part, _, _) = triangle_sheet(&[], false);
    let face = part.faces().next().expect("the sheet's face").0;
    if let Some(record) = Arc::make_mut(&mut part.geometry)
        .faces
        .get_mut(face)
        .map(Arc::make_mut)
    {
        record.update(|inputs| inputs.loops[0][1].reversed = true);
    }
    assert!(part.validate().contains(&Issue::Unjoined {
        face,
        r#loop: 0,
        after: 0,
    }));
}

#[test]
fn a_closed_sheet_is_valid_and_stays_a_sheet() {
    let (part, sheet, _) = triangle_sheet(&[true], false);
    let shell = part.sheet(sheet).expect("the sheet").shell;
    assert!(
        part.shell_record(shell)
            .expect("the shell")
            .closed_by_face_uses()
    );
    assert_eq!(part.validate(), []);
    assert_eq!(part.validate_solid(), []);
    assert_eq!(free_edge_ends(&part), BTreeMap::new());
    assert_eq!(part.bodies().count(), 0);
}

#[test]
fn a_sheet_with_an_edge_used_three_times_is_refused() {
    let (part, _, edges) = triangle_sheet(&[true, false], false);
    assert_eq!(part.validate(), unpaired(&edges, 3));
    assert_eq!(part.validate_solid(), unpaired(&edges, 3));
}

#[test]
fn a_sheet_whose_faces_run_the_same_way_along_an_edge_is_refused() {
    let (part, _, edges) = triangle_sheet(&[false], false);
    let same_way = edges
        .iter()
        .map(|&edge| Issue::SameWay { edge })
        .collect::<Vec<_>>();
    assert_eq!(part.validate(), same_way);
}

#[test]
fn a_sheet_whose_faces_meet_only_at_a_vertex_is_one_valid_sheet() {
    let mut operation = Operation::construction().expect("a stream");
    let mut batch = operation.batch().expect("a batch");
    let corners = [
        [Point3::ZERO, Point3::X, Point3::Y],
        [Point3::ZERO, -Point3::X, -Point3::Y],
    ];
    let shared = batch
        .add_vertex(Point3::ZERO, BASE_TOLERANCE)
        .expect("the shared corner");
    let faces = corners
        .map(|corners| {
            let vertices = [
                shared,
                batch
                    .add_vertex(corners[1], BASE_TOLERANCE)
                    .expect("corner"),
                batch
                    .add_vertex(corners[2], BASE_TOLERANCE)
                    .expect("corner"),
            ];
            let coedges = (0..3)
                .map(|i| {
                    let (a, b) = (corners[i], corners[(i + 1) % 3]);
                    let (line, isometry) = Line::between(&a, &b).expect("distinct corners");
                    let curve = SpaceCurve::free(
                        Curve::Line(line),
                        golf_spaces::Rigid::new(isometry).expect("finite placement"),
                    );
                    let edge = batch
                        .add_placed_edge(
                            &curve,
                            (Umm(0.), Umm((b - a).length())),
                            [vertices[i], vertices[(i + 1) % 3]],
                            BASE_TOLERANCE,
                        )
                        .expect("triangle side");
                    Coedge::new(edge, false)
                })
                .collect::<Vec<_>>();
            let (plane, isometry) = Plane::about(corners[0], Vector3::Z, corners[1] - corners[0])
                .expect("triangle plane");
            batch
                .add_placed_face(
                    &Placed::new(
                        Surface::Plane(plane),
                        golf_spaces::Rigid::new(isometry).expect("finite placement"),
                    ),
                    true,
                    vec![coedges],
                    BASE_TOLERANCE,
                )
                .expect("triangle face")
        })
        .to_vec();
    let shell = batch.add_shell(faces.clone()).expect("both triangles");
    batch.add_sheet(shell, None).expect("one sheet");
    let installed = batch.materialize().expect("the fixture installs");
    let faces = faces
        .into_iter()
        .map(|face| installed.face(face).expect("an installed face"))
        .collect::<Vec<_>>();
    let (part, _) = operation.commit().expect("the fixture accepts");
    assert_eq!(part.validate(), []);
    assert_eq!(part.joined_faces(&faces).expect("the faces exist"), [faces]);
}

#[test]
fn a_sheet_whose_faces_do_not_join_is_refused() {
    let (part, sheet, _) = triangle_sheet(&[], true);
    let shell = part.sheet(sheet).expect("the sheet").shell;
    assert_eq!(part.validate(), [Issue::DisconnectedSheet { sheet, shell }]);
}

#[test]
fn an_open_body_is_refused_where_the_same_sheet_is_valid() {
    let (part, _, edges, _) = triangle();
    assert_eq!(part.validate(), unpaired(&edges, 1));
    assert_eq!(part.validate_solid(), unpaired(&edges, 1));
    let (part, _, _) = triangle_sheet(&[], false);
    assert_eq!(part.validate_solid(), []);
}

#[test]
fn a_sheet_holds_a_face_shell_and_a_wireframe_a_wire_or_point_shell() {
    let (mut part, sheet, _) = triangle_sheet(&[], false);
    let shell = part.sheet(sheet).expect("the sheet").shell;
    let (wireframe, _) = part
        .edit(|op| {
            let mut batch = op.batch()?;
            let old = batch.sheet(sheet)?;
            batch.remove_owner(old.into())?;
            let shell = batch.shell(shell)?;
            let wireframe = batch.add_wireframe(shell, None)?;
            batch.materialize()?.wireframe(wireframe)
        })
        .expect("a wireframe can hold the face shell until validation");
    assert_eq!(
        part.validate(),
        [Issue::WireframeShell { wireframe, shell }]
    );

    let mut operation = Operation::construction().expect("new fixture stream");
    let mut batch = operation.batch().expect("fixture construction");
    let point = batch
        .add_vertex(Point3::ZERO, BASE_TOLERANCE)
        .expect("a point");
    let shell = batch
        .add_shell_contents(crate::part::ShellContents::Point(point))
        .expect("a point shell");
    let sheet = batch.add_sheet(shell, None).expect("a sheet of the point");
    let result = batch.materialize().expect("the point installs");
    let (sheet, shell) = (
        result.sheet(sheet).expect("the sheet's key"),
        result.shell(shell).expect("the shell's key"),
    );
    let (part, _) = operation.commit().expect("the point accepts");
    assert_eq!(part.validate(), [Issue::SheetShell { sheet, shell }]);
}
