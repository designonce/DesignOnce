/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

#[test]
fn cube_edges_have_convex_corners_under_all_relation_policies() {
    let part = cube();
    assert_eq!(part.edges().count(), 12);
    for (key, _) in part.edges() {
        let edge = part.edge(key).expect("the cube edge exists");
        assert_eq!(edge.convex_between_planes(), Ok(true));
        assert_eq!(edge.smooth_at_middle(PARALLEL), Ok(false));
        assert_eq!(edge.sharp_at_middle(PARALLEL), Ok(Some(true)));
        assert_eq!(edge.convex_at_middle(PARALLEL), Ok(true));
    }
}

#[test]
fn parallel_normal_policies_distinguish_equal_and_opposite_directions() {
    use golf::spaces::Point3;
    let left = [Point3::ZERO, Point3::X, Point3::new(1., 1., 0.), Point3::Y];
    let right = [
        Point3::X,
        Point3::new(2., 0., 0.),
        Point3::new(2., 1., 0.),
        Point3::new(1., 1., 0.),
    ];
    let mut flipped = right;
    flipped.reverse();
    for (right, same_sense) in [(right, true), (flipped, false)] {
        let (part, faces) = sheet(&[(&left, true), (&right, same_sense)]);
        let shared = part
            .edges()
            .map(|(key, _)| key)
            .find(|&key| {
                part.edge_faces(key)
                    .expect("the sheet has the edge")
                    .iter()
                    .copied()
                    .collect::<Vec<_>>()
                    == faces
            })
            .expect("the faces share an edge");
        let edge = part.edge(shared).expect("the edge exists");
        assert_eq!(edge.smooth_at_middle(PARALLEL), Ok(same_sense));
        assert_eq!(edge.sharp_at_middle(PARALLEL), Ok(None));
        assert_eq!(edge.convex_at_middle(PARALLEL), Ok(false));
    }
}

#[test]
fn planar_convexity_uses_vertices_while_curved_policy_uses_the_tangent() {
    use golf::geometry::NormalsAt;
    let part = cube();
    let (key, record) = part
        .edges()
        .find(|(_, edge)| {
            let [p, q] = edge.vertex_positions_local();
            p.x != q.x
        })
        .expect("the cube has edges along x");
    let mut changed = record.clone();
    let turn = golf::geometry::isometry_from_axes(
        golf::spaces::Point3::ZERO,
        golf::spaces::Vector3::Z,
        -golf::spaces::Vector3::X,
    )
    .expect("the half-turn axes are perpendicular");
    changed.update(|inputs| {
        inputs.placement_local = golf::spaces::Rigid::new(turn)
            .expect("finite turn")
            .compose(inputs.placement_local)
            .expect("finite composition")
    });
    let changed = golf::geometry::Handle::new(key, Arc::new(changed));
    let [f, g] = part
        .edge(key)
        .expect("the edge exists")
        .two_faces()
        .expect("the cube edge has two faces");
    let faces = [f, g].map(|face| Part::face_record(&part, face).expect("the cube has the face"));
    assert_eq!(
        golf::geometry::convex_between_planes(&changed, faces),
        Ok(true)
    );
    let (from, to) = changed.range;
    let middle = NormalsAt::compute(&changed, faces, golf::geometry::Umm((from.0 + to.0) / 2.))
        .expect("the planes have normals");
    assert!(!middle.smooth(PARALLEL));
    assert!(!middle.parallel(PARALLEL));
    assert!(!middle.convex());
}

#[test]
fn relation_queries_need_two_faces() {
    use golf::geometry::RelationError;
    use golf::spaces::Point3;
    let base = [Point3::ZERO, Point3::X, Point3::new(1., 1., 0.), Point3::Y];
    let up = [Point3::X, Point3::ZERO, Point3::Z, Point3::new(1., 0., 1.)];
    let down = [
        Point3::X,
        Point3::ZERO,
        Point3::new(0., 0., -1.),
        Point3::new(1., 0., -1.),
    ];
    let (part, faces) = sheet(&[(&base, true), (&up, true), (&down, true)]);
    let (open, _) = part
        .edges()
        .find(|&(key, _)| {
            part.edge_faces(key)
                .expect("the sheet has the edge")
                .iter()
                .copied()
                .collect::<Vec<_>>()
                == [faces[2]]
        })
        .expect("the lower fin has a boundary edge");
    let open = part.edge(open).expect("the edge exists");
    assert_eq!(open.two_faces(), Err(RelationError::NotTwoFaces));
    assert_eq!(
        open.convex_between_planes(),
        Err(RelationError::NotTwoFaces)
    );
    let (shared, _) = part
        .edges()
        .find(|&(key, _)| {
            part.edge_faces(key)
                .expect("the sheet has the edge")
                .iter()
                .copied()
                .collect::<Vec<_>>()
                == faces
        })
        .expect("the three faces share an edge");
    let shared = part.edge(shared).expect("the edge exists");
    assert_eq!(shared.two_faces(), Err(RelationError::NotTwoFaces));
    assert_eq!(shared.faces_around(), Err(RelationError::MoreThanTwoFaces));
}

#[test]
fn outward_normals_preserve_face_sense_projection_errors_and_undefined_normals() {
    use golf::geometry::RelationError;
    use golf::spaces::Point3;
    use golf::spaces::Vector3;
    let part = cube();
    let (key, original) = part.faces().next().expect("the cube has faces");
    let mut record = original.clone();
    record.update(|inputs| {
        inputs.placement_local = golf::spaces::Rigid::IDENTITY;
        inputs.same_sense = true;
    });
    let point = Point3::new(1., 2., 3.);
    assert_eq!(record.surface_normal_at_local(point), Ok(Vector3::Z));
    record.update(|inputs| inputs.same_sense = false);
    assert_eq!(record.surface_normal_at_local(point), Ok(-Vector3::Z));
    let retained = golf::geometry::Handle::new(key, Arc::new(record.clone()));
    let edge = original.loops[0][0].edge.key;
    let other = part
        .edge_faces(edge)
        .expect("the cube has the edge")
        .iter()
        .copied()
        .collect::<Vec<_>>()
        .into_iter()
        .find(|&face| face != key)
        .expect("the cube's edge has another face");
    let other = Part::face_record(&part, other)
        .expect("the cube has the face")
        .clone();
    let edge = part.edge_handle(edge).expect("the cube has the edge");
    drop(part);
    assert_eq!(retained.surface_normal_at_local(point), Ok(-Vector3::Z));
    let ends = edge.end_points_local();
    let middle = ends[0].lerp(ends[1], 0.5);
    // A cylinder whose axis runs along the edge: every point of the edge is on the axis, where
    // the nearest parameter is not unique.
    let along_edge = golf::spaces::Rigid::new(golf::spaces::Isometry3::from_parts(
        ends[0],
        golf::spaces::Rotation3::from_rotation_arc(Vector3::Z, (ends[1] - ends[0]).normalize()),
    ))
    .expect("finite cylinder placement");
    let cylinder = golf::geometry::Surface::Cylinder(
        golf::geometry::Cylinder::new(1.).expect("the radius is positive"),
    );
    // A bilinear patch whose points all lie on one line, `(u + v, 0, 0)`: its two derivatives are
    // parallel everywhere, so it has no normal anywhere.
    let knots = || golf::nurbs::KnotVector::bezier(1).expect("a linear knot vector");
    let flat = golf::nurbs::NurbsSurface::new(
        knots(),
        knots(),
        vec![Point3::ZERO, Point3::X, Point3::X, Point3::X * 2.],
        None,
    )
    .expect("a valid net");
    let degenerate =
        golf::geometry::Surface::Nurbs(Box::new(golf::geometry::NurbsSurface::new(flat)));
    for (surface, placement, expected) in [
        (
            cylinder,
            along_edge,
            Some(golf::geometry::ProjectError::Ambiguous),
        ),
        (degenerate, golf::spaces::Rigid::IDENTITY, None),
    ] {
        record.update(|inputs| {
            inputs.placement_local = placement;
            inputs.surface = golf::geometry::Handle::new(inputs.surface.key, Arc::new(surface))
        });
        assert_eq!(
            record.surface_normal_at_local(middle),
            Err(match expected {
                None => golf::geometry::FaceError::NoNormal,
                Some(error) => golf::geometry::FaceError::Project(error),
            })
        );
        assert_eq!(
            golf::geometry::Dihedral::compute(&edge, [&record, &other], PARALLEL),
            Err(match expected {
                None => RelationError::NoNormal,
                Some(error) => RelationError::Project(error),
            })
        );
    }
    assert_eq!(
        golf::geometry::convex_between_planes(&edge, [&record, &other]),
        Err(RelationError::NotPlane)
    );
}
