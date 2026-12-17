/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The body-meshing part of the contract in src/mesh/CONTRACT.md, on parts read through
//! `MeshScope`.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::sync::Arc;

use golf_core::geometry::AccessError;
use golf_core::geometry::Circle;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Ellipse;
use golf_core::geometry::Entity;
use golf_core::geometry::Line;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Plane;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Torus;
use golf_core::geometry::Umm;
use golf_core::mesh::BodyMesh;
use golf_core::mesh::EdgePlan;
use golf_core::mesh::EdgePlans;
use golf_core::mesh::Mesh;
use golf_core::mesh::MeshError;
use golf_core::mesh::MeshIssue;
use golf_core::mesh::MeshScope;
use golf_core::mesh::PointOrigin;
use golf_core::mesh::Provenance;
use golf_core::mesh::Stitched;
use golf_core::mesh::Tolerance;
use golf_core::mesh::UvSource;
use golf_core::mesh::join_partial;
use golf_core::mesh::mesh_face;
use golf_core::mesh::mesh_scope;
use golf_core::mesh::stitch_partial;
use golf_core::part::BASE_TOLERANCE;
use golf_core::part::Batch;
use golf_core::part::BatchRef;
use golf_core::part::Coedge;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Members;
use golf_core::part::Operation;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_core::part::ShellInput;
use golf_spaces::Error;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Rotation3;
use golf_spaces::Toleranced;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

const TOLERANCE: Tolerance = Tolerance {
    chord: 0.01,
    angle: 0.,
    max_length: 0.,
};

const BODY_TOLERANCE: f64 = 1e-7;

/// How much further from its surface a point of the mesh measured in space can be than the mesher's
/// samples, which are taken at the middles of sides and triangles in parameters.
const IN_SPACE: f64 = 1e-3;

#[test]
fn two_hemispheres_share_their_equator_and_are_within_the_chord() {
    let r = 2.;
    let body = hemispheres(r, None);
    let mesh = meshed(&body.source(), &body.plans(&TOLERANCE));
    check(&body, &mesh, 4. / 3. * PI * r.powi(3), 4. * PI * r * r);
}

#[test]
fn a_capped_cone_meets_at_its_apex_and_is_within_the_chord() {
    let (radius, height) = (2., 3.);
    let body = capped_cone(radius, height);
    let mesh = meshed(&body.source(), &body.plans(&TOLERANCE));
    let slant = radius.hypot(height);
    check(
        &body,
        &mesh,
        PI * radius * radius * height / 3.,
        PI * radius * (radius + slant),
    );
}

#[test]
fn a_cone_in_halves_as_small_as_the_chord_meets_at_its_apex() {
    // As a drill's point: each half is a few triangles from the apex to the base, and each base
    // point is joined to two of the apex's places in the half's parameters.
    let (radius, height) = (0.02, 0.012);
    let body = split_cone(radius, height);
    let mesh = meshed(&body.source(), &body.plans(&TOLERANCE));
    let slant = radius.hypot(height);
    check(
        &body,
        &mesh,
        PI * radius * radius * height / 3.,
        PI * radius * (radius + slant),
    );
}

#[test]
fn a_face_of_no_width_its_retries_sample_more_finely_is_left_without_triangles() {
    // A flat face whose loop runs along one line and back: too few points to start from, so its
    // edges are sampled more finely and it is tried again, with points of its edges in its loop.
    let body = build(Owner::Sheet, |b| {
        let a = b.vertex(Point3::new(0., 0., 0.));
        let c = b.vertex(Point3::new(1., 0., 0.));
        let there = b.line([a, c], Planned::Own)?;
        let back = b.line([c, a], Planned::Own)?;
        b.face(
            Shape::Plane { z: 0. },
            true,
            &[&[(there, false), (back, false)]],
        )?;
        Ok(())
    });
    let source = body.source();
    let plans = body.plans(&TOLERANCE);
    let (meshed, _) = mesh_scope(&source, &plans, BODY_TOLERANCE, &TOLERANCE, false);
    assert_eq!(meshed.whole(), Ok(()));
    assert_eq!((meshed.failed, meshed.not_joined), (Vec::new(), Vec::new()));
    // The sheet's one face has no triangles.
    assert_eq!(meshed.mesh.triangles, Vec::new());
}

/// How far a sum of a few errors may be from its closed form.
const ROUNDING: f64 = 1e-12;

#[test]
fn a_face_s_error_adds_how_far_its_edges_are_from_its_surface() {
    // The top circle and its vertex lie 0.0001 outside the side, and on the top's plane; they are
    // given that tolerance.
    let (r, h, off) = (2., 3., 1e-4);
    let body = build(Owner::Body, |b| {
        let bottom_vertex = b.vertex(Point3::new(r, 0., 0.));
        let top_vertex = b.vertex(Point3::new(r + off, 0., h));
        b.batch
            .set_vertex_tolerance(b.vertices[top_vertex], off, false)?;
        let bottom = b.circle(Point3::ZERO, r, 0., bottom_vertex, Planned::Circle)?;
        let top = b.circle(
            Point3::new(0., 0., h),
            r + off,
            0.,
            top_vertex,
            Planned::Circle,
        )?;
        b.batch.set_edge_tolerance(b.edges[top].0, off, false)?;
        b.face(
            Shape::Cylinder { r },
            true,
            &[&[(bottom, false)], &[(top, true)]],
        )?;
        b.face(Shape::Plane { z: 0. }, false, &[&[(bottom, true)]])?;
        b.face(Shape::Plane { z: h }, true, &[&[(top, false)]])?;
        Ok(())
    });
    let source = body.source();
    let plans = body.plans(&TOLERANCE);
    let face =
        |f| mesh_face(&source, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes");
    // Points a face added on its edges may move by the top circle's tolerance in stitching.
    let merged = |extras: &[(EdgeKey, f64)]| match extras.is_empty() {
        true => 0.,
        false => off,
    };
    // Each face's error is estimated, as its boundary is measured only at its points.
    for (f, off) in [(body.face(0), off), (body.face(2), 0.)] {
        let mesh = face(f);
        let expected = TOLERANCE.chord + off + merged(mesh.extras());
        let error = mesh.error();
        assert!(
            (error.bound() - expected).abs() <= ROUNDING && !error.is_proven(),
            "face {f:?}: {error:?}"
        );
    }
    // The body's mesh gives the largest.
    let largest = body
        .faces
        .iter()
        .map(|&(f, _)| face(f).error())
        .fold(Error::ZERO, Error::max);
    let (meshed, _) = whole_mesh(&source, &plans, &TOLERANCE, false);
    assert_eq!(meshed.deviation, Some(largest));
}

#[test]
fn a_face_far_narrower_than_its_curves_bend_is_meshed_within_the_tolerance() {
    // Both curves are sampled a few millimetres apart, and the face is under a millionth of that
    // wide, so every triangle of it is a sliver in parameters. The facets along it are at a right
    // angle to the cylinder's normal until the long sides are flipped across the face and split.
    let tolerance = Tolerance::new(0.05, 0.3);
    for (turn, height, chords) in [(0.6, 6e-7, 5), (0.3, 1e-7, 9)] {
        let body = sliver(15., turn, height, chords);
        let source = body.source();
        let plans = body.chosen(false, &tolerance);
        let face = mesh_face(&source, body.face(0), &plans, BODY_TOLERANCE, &tolerance)
            .expect("the face meshes");
        assert_eq!(face.over_tolerance(), 0, "{height}");
        assert!(face.error().bound().is_finite(), "{:?}", face.error());
    }
}

#[test]
fn a_face_meshed_alone_lists_the_points_it_added_on_its_edges() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Circle);
    let source = body.source();
    let plans = body.chosen(true, &TOLERANCE);
    let extras = body
        .faces
        .iter()
        .map(|&(f, _)| {
            mesh_face(&source, f, &plans, BODY_TOLERANCE, &TOLERANCE)
                .expect("the face meshes alone")
                .extras()
                .len()
        })
        .collect::<Vec<_>>();
    // The side splits the circles' chords; the flat discs need nothing more on them.
    assert_eq!(extras, [90, 0, 0]);
}

#[test]
fn stitching_gives_the_discs_the_points_the_side_added() {
    let (r, h) = (2., 3.);
    let body = capped(Shape::Cylinder { r }, h, 0., Planned::Circle);
    let mesh = meshed(&body.source(), &body.chosen(true, &TOLERANCE));
    check(&body, &mesh, PI * r * r * h, TAU * r * (r + h));
}

#[test]
fn points_both_hemispheres_added_on_their_equator_are_merged() {
    let r = 2.;
    let body = hemispheres(r, None);
    let mesh = meshed(&body.source(), &body.chosen(true, &TOLERANCE));
    check(&body, &mesh, 4. / 3. * PI * r.powi(3), 4. * PI * r * r);
}

/// The face meshes of a coarse capped cylinder, side, bottom and top.
fn coarse_faces(
    body: &Fixture,
    source: &MeshScope<'_>,
    plans: &EdgePlans<'_>,
) -> Vec<golf_core::mesh::FaceMesh> {
    body.faces
        .iter()
        .map(|&(f, _)| {
            mesh_face(source, f, plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes")
        })
        .collect()
}

#[test]
fn stitching_takes_every_point_and_gives_one_mesh_with_or_without_provenance() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Circle);
    let source = body.source();
    let plans = body.chosen(true, &TOLERANCE);
    let faces = coarse_faces(&body, &source, &plans);
    let stitch = |track| {
        stitch_partial(
            &source,
            &plans,
            owned(faces.clone()),
            BODY_TOLERANCE,
            &TOLERANCE,
            track,
        )
    };
    let tracked = stitch(true);
    assert_eq!(tracked.not_joined, vec![]);
    assert_eq!(
        tracked.provenance.origins.len(),
        tracked.mesh.positions.len()
    );
    assert_eq!(tracked.mesh, stitch(false).mesh);
}

#[test]
fn a_point_whose_split_would_fold_a_triangle_is_taken_by_triangulating_again() {
    // The inner wall adds points on the hole's circles. They lie off the hole's chords, inside the
    // annulus, and splitting a chord at some of them would fold a triangle.
    let (inner, outer, h) = (2., 3., 1.);
    let body = tube(inner, outer, h);
    let (ring, round) = (outer * outer - inner * inner, outer + inner);
    check(
        &body,
        &meshed(&body.source(), &body.chosen(false, &TOLERANCE)),
        PI * ring * h,
        TAU * round * h + TAU * ring,
    );
}

#[test]
fn a_triangulated_side_takes_the_points_of_the_edge_along_it() {
    // A half disc between a straight edge and an arc, both from (-1, 0) to (1, 0), and a wall of
    // two triangles standing on the straight edge.
    let (a, c) = (Point3::new(-1., 0., 0.), Point3::new(1., 0., 0.));
    let up = Vector3::Z;
    let body = build(Owner::Sheet, |b| {
        let corners = [a, c, c + up, a + up].map(|p| b.vertex(p));
        let ground = b.line(
            [corners[0], corners[1]],
            Planned::Chords(4, Error::proven(0.)),
        )?;
        let half = SpaceCurve::free(
            Curve::Circle(Circle::new(1., PI).expect("an arc")),
            Rigid::IDENTITY,
        );
        let arc = b.edge(
            half,
            (0., PI),
            [corners[1], corners[0]],
            Planned::Chords(3, Error::estimated(TOLERANCE.chord)),
        )?;
        b.face(
            Shape::Plane { z: 0. },
            true,
            &[&[(ground, false), (arc, false)]],
        )?;
        let rise = b.line([corners[0], corners[3]], Planned::Own)?;
        let top = b.line([corners[3], corners[2]], Planned::Own)?;
        let fall = b.line([corners[2], corners[1]], Planned::Own)?;
        let wall =
            golf_facets::FacetBody::new(vec![a, c, c + up, a + up], vec![[1, 0, 3], [1, 3, 2]])
                .expect("the indices are in range");
        b.surface_face(
            Arc::new(golf_core::geometry::Placed::new(
                Surface::Mesh(Arc::new(golf_core::geometry::MeshPatch::new(wall))),
                Rigid::IDENTITY,
            )),
            None,
            true,
            &[&[(ground, true), (rise, false), (top, false), (fall, false)]],
        )?;
        Ok(())
    });
    let mesh = meshed(&body.source(), &body.chosen(false, &TOLERANCE));
    let wall = body.face(1);
    let mut on_the_ground = mesh
        .triangles
        .iter()
        .filter(|t| t.face == wall)
        .flat_map(|t| t.vertices)
        .map(|v| mesh.positions[v as usize])
        .filter(|p| p.z == 0. && p.x.abs() < 1.)
        .map(|p| [p.x, p.y])
        .collect::<Vec<_>>();
    on_the_ground.sort_by(|p, q| p[0].total_cmp(&q[0]));
    on_the_ground.dedup();
    // The straight edge's points between its ends, at its parameters' rounding.
    let expected = [-0.5, 0., 0.5];
    assert_eq!(on_the_ground.len(), expected.len(), "{on_the_ground:?}");
    for (p, x) in on_the_ground.iter().zip(expected) {
        assert!(
            (p[0] - x).abs() <= ROUNDING && p[1] == 0.,
            "{on_the_ground:?}"
        );
    }
}

#[test]
fn a_face_whose_normal_turns_along_its_straight_edges_has_no_collapsed_triangles() {
    // The unit square of z = x y, bounded by four lines of it, each planned as one chord: along the
    // edges at x = 1 and y = 1 the normal turns by 45 degrees, more than the angle, though the
    // chords stray nothing from the surface.
    let c = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(x, y)| Point3::new(x, y, x * y));
    let body = build(Owner::Sheet, |b| {
        let corners = c.map(|p| b.vertex(p));
        let sides = (0..4)
            .map(|k| {
                b.line(
                    [corners[k], corners[(k + 1) % 4]],
                    Planned::Chords(1, Error::proven(0.)),
                )
                .map(|e| (e, false))
            })
            .collect::<Result<Vec<_>, _>>()?;
        b.face(Shape::Twisted, true, &[&sides])?;
        Ok(())
    });
    let source = body.source();
    let tolerance = Tolerance::new(0.05, 0.3);
    let plans = body.chosen(false, &tolerance);
    let (
        BodyMesh {
            mesh,
            over_tolerance,
            issues,
            ..
        },
        _,
    ) = whole_mesh(&source, &plans, &tolerance, false);
    assert_eq!(over_tolerance, vec![]);
    assert_eq!(issues, vec![]);
    // Every edge takes points: along each the normal turns past the angle.
    let on_edges = mesh
        .positions
        .iter()
        .filter(|p| [p.x, p.y].iter().any(|&c| c == 0. || c == 1.))
        .count();
    assert!(on_edges > 4, "{on_edges}");
}

#[test]
fn edge_plans_report_the_error_of_their_curves_plans() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Circle);
    let plans = body.plans(&TOLERANCE);
    let largest = body
        .edges
        .iter()
        .map(|&(e, _)| {
            let edge = body.part.edge_record(e).expect("the part has the edge");
            edge.curve_local().plan(edge.range(), &TOLERANCE).error
        })
        .fold(Error::ZERO, Error::max);
    assert_eq!(plans.error(), largest);
}

#[test]
fn planning_an_edge_the_part_does_not_have_is_an_access_error() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Own);
    let missing = EdgeKey::from_parts(99, 1).expect("a version of one is not zero");
    let error = EdgePlans::plan(&body.part, &body.members(), [missing], &TOLERANCE).err();
    assert_eq!(
        error,
        Some(MeshError::Access(AccessError::Missing {
            part: body.part.key(),
            entity: Entity::Edge(missing),
        }))
    );
}

#[test]
fn an_edge_named_twice_is_planned_once() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Own);
    let edge = body.edge(0);
    let planned = EdgePlans::plan(&body.part, &body.members(), [edge, edge], &TOLERANCE)
        .expect("the edge can be planned");
    let made = planned.made.iter().map(|&(e, _)| e).collect::<Vec<_>>();
    assert_eq!(made, vec![edge]);
    assert_eq!(planned.plans.params(edge), planned.made[0].1.params.value);
}

#[test]
fn planning_makes_only_the_plans_the_part_does_not_keep() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Own);
    let made = || {
        EdgePlans::plan_all(&body.part, &body.members(), &TOLERANCE)
            .expect("every edge can be planned")
            .made
            .into_iter()
            .map(|(e, _)| e)
            .collect::<Vec<_>>()
    };
    assert_eq!(made(), vec![body.edge(0), body.edge(1)]);
    // Meshing the bottom keeps the plan of its circle, and nothing is kept for the top's.
    let owner = body.part.owners().next().expect("the cylinder is a body");
    let meshed = golf_core::mesh::mesh_faces(
        &body.part,
        owner,
        &[body.face(1)],
        &TOLERANCE,
        UvSource::Pcurve,
    )
    .expect("the part can be read");
    assert_eq!(meshed.failed, Vec::new(), "the bottom meshes");
    assert_eq!(made(), vec![body.edge(1)]);
}

#[test]
fn edge_plans_given_as_they_are_are_those_planning_makes() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Own);
    let members = body.members();
    let planned =
        EdgePlans::plan_all(&body.part, &members, &TOLERANCE).expect("every edge can be planned");
    let given = EdgePlans::from_plans(&body.part, &members, planned.made.iter().cloned())
        .expect("the part has the edges");
    assert_eq!(given.error(), planned.plans.error());
    for &(edge, _) in &body.edges {
        assert_eq!(given.params(edge), planned.plans.params(edge));
        assert_eq!(given.tolerance(edge), planned.plans.tolerance(edge));
        let middle = planned.plans.params(edge)[1];
        assert_eq!(given.point(edge, middle), planned.plans.point(edge, middle));
    }
}

#[test]
fn a_face_is_proven_where_its_surface_bounds_it() {
    // The side is a line turned about the axis, whose bounds are sampled, not proven.
    let body = capped(Shape::Turned { r: 2., h: 3. }, 3., 0., Planned::Circle);
    let source = body.source();
    let plans = body.plans(&TOLERANCE);
    let proven = |face| {
        mesh_face(&source, face, &plans, BODY_TOLERANCE, &TOLERANCE)
            .expect("the face meshes")
            .is_proven()
    };
    assert!(proven(body.face(2)));
    assert!(!proven(body.face(0)));
}

#[test]
fn corner_normals_are_the_surface_s_turned_where_the_face_runs_against_it() {
    let (r, h) = (2., 3.);
    let body = capped(Shape::Cylinder { r }, h, 0., Planned::Circle);
    let mesh = meshed(&body.source(), &body.plans(&TOLERANCE));
    for t in &mesh.triangles {
        let corners = t.vertices.map(|v| mesh.positions[v as usize]);
        let expected = match body.faces.iter().position(|&(f, _)| f == t.face) {
            Some(0) => corners.map(|p| Vector3::new(p.x / r, p.y / r, 0.)),
            Some(1) => [-Vector3::Z; 3],
            _ => [Vector3::Z; 3],
        };
        for (n, e) in t.normals.iter().zip(expected) {
            assert!((n - e).length() <= UNIT, "face {:?}: {n:?}", t.face);
        }
    }
}

#[test]
fn a_closed_mesh_with_a_triangle_taken_out_has_its_three_sides_used_once() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Circle);
    let mut mesh = meshed(&body.source(), &body.plans(&TOLERANCE));
    assert_eq!(mesh.issues(), vec![]);
    let [a, b, c] = mesh.triangles.remove(0).vertices;
    // Each side is left with its neighbour's use, which runs the other way.
    let mut expected = [(a, b), (b, c), (c, a)]
        .map(|(p, q)| MeshIssue::Side {
            side: [p.min(q), p.max(q)],
            forward: u32::from(q < p),
            backward: u32::from(q > p),
        })
        .to_vec();
    expected.sort_by_key(|issue| match issue {
        MeshIssue::Side { side, .. } => *side,
        _ => [0; 2],
    });
    assert_eq!(mesh.issues(), expected);
}

#[test]
fn a_sheet_s_mesh_with_a_triangle_taken_out_lists_the_sides_off_its_free_edges() {
    // Two squares side by side, meeting along one edge.
    let fine = Tolerance {
        max_length: 0.25,
        ..TOLERANCE
    };
    let squares = build(Owner::Sheet, |b| {
        let at = |x: f64, y: f64| Point3::new(x, y, 0.);
        let v = [
            at(0., 0.),
            at(1., 0.),
            at(2., 0.),
            at(2., 1.),
            at(1., 1.),
            at(0., 1.),
        ]
        .map(|p| b.vertex(p));
        let mut line = |a: usize, c: usize| b.line([v[a], v[c]], Planned::Own);
        let shared = line(1, 4)?;
        let left = [line(0, 1)?, line(4, 5)?, line(5, 0)?];
        let right = [line(1, 2)?, line(2, 3)?, line(3, 4)?];
        b.face(
            Shape::Plane { z: 0. },
            true,
            &[&[
                (left[0], false),
                (shared, false),
                (left[1], false),
                (left[2], false),
            ]],
        )?;
        b.face(
            Shape::Plane { z: 0. },
            true,
            &[&[
                (right[0], false),
                (right[1], false),
                (right[2], false),
                (shared, true),
            ]],
        )?;
        Ok(())
    });
    let source = squares.source();
    let plans = squares.plans(&fine);
    let (BodyMesh { mesh, rule, .. }, _) = whole_mesh(&source, &plans, &fine, false);
    let rim = mesh.open_edges();
    let on_rim = |v: u32| rim.iter().any(|side| side.contains(&v));
    // (1) A triangle with no corner on a free edge; (2) one with a side along a free edge, whose
    // third corner is on none.
    let inside = |t: &golf_core::mesh::Triangle| !t.vertices.iter().any(|&v| on_rim(v));
    let along = |t: &golf_core::mesh::Triangle| {
        rim_sides_of(&rim, t) == 1 && t.vertices.iter().filter(|&&v| on_rim(v)).count() == 2
    };
    for pick in [
        &inside as &dyn Fn(&golf_core::mesh::Triangle) -> bool,
        &along,
    ] {
        let (copy, taken) = without(&mesh, pick);
        let sides = sides_left_once(&rim, taken);
        assert_eq!(sides.len(), if inside(&taken) { 3 } else { 2 });
        assert_eq!(rule.issues(&copy), sides);
    }
    // (3) A square of one mesh face whose rim is one closed edge, with one of its two triangles
    // taken out: the diagonal, between two rim points that are not neighbours on it, is used once.
    let facets = golf_facets::FacetBody::new(
        vec![
            Point3::new(0., 0., 0.),
            Point3::new(1., 0., 0.),
            Point3::new(1., 1., 0.),
            Point3::new(0., 1., 0.),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    )
    .expect("the indices are in range");
    let square = golf_core::part::from_facets(&facets, PI).expect("the square converts");
    let source = scope_of(&square);
    let plans = plans_of(&square, &TOLERANCE);
    let (BodyMesh { mesh, rule, .. }, _) = whole_mesh(&source, &plans, &TOLERANCE, false);
    assert_eq!(mesh.triangles.len(), 2);
    let (halved, taken) = without(&mesh, &|_| true);
    let diagonal = sides_left_once(&mesh.open_edges(), taken);
    assert_eq!(diagonal.len(), 1);
    assert_eq!(rule.issues(&halved), diagonal);
    // The same on a disc whose rim is one free circle: a triangle with one side along the rim and
    // two across the disc. Its corner off that side is on the rim too, so the triangles round it
    // are left in two fans.
    let disc = build(Owner::Sheet, |b| {
        let v = b.vertex(Point3::new(1., 0., 0.));
        let rim = b.circle(Point3::ZERO, 1., 0., v, Planned::Own)?;
        b.face(Shape::Plane { z: 0. }, true, &[&[(rim, false)]])?;
        Ok(())
    });
    let source = disc.source();
    let plans = disc.plans(&TOLERANCE);
    let (BodyMesh { mesh, rule, .. }, _) = whole_mesh(&source, &plans, &TOLERANCE, false);
    let rim = mesh.open_edges();
    let on_rim = |v: u32| rim.iter().any(|side| side.contains(&v));
    let across = |t: &golf_core::mesh::Triangle| {
        rim_sides_of(&rim, t) == 1 && t.vertices.iter().all(|&v| on_rim(v))
    };
    let (cut, taken) = without(&mesh, &across);
    let mut expected = sides_left_once(&rim, taken);
    assert_eq!(expected.len(), 2);
    let along = rim
        .iter()
        .find(|side| side.iter().all(|v| taken.vertices.contains(v)))
        .expect("the triangle has a side along the rim");
    let opposite = taken
        .vertices
        .into_iter()
        .find(|v| !along.contains(v))
        .expect("one corner is off the triangle's rim side");
    expected.push(MeshIssue::Fans {
        point: opposite,
        fans: 2,
    });
    assert_eq!(rule.issues(&cut), expected);
}

/// A copy of `mesh` without the first triangle `pick` takes, and that triangle.
fn without(
    mesh: &Mesh,
    pick: &dyn Fn(&golf_core::mesh::Triangle) -> bool,
) -> (Mesh, golf_core::mesh::Triangle) {
    let mut copy = mesh.clone();
    let at = copy
        .triangles
        .iter()
        .position(pick)
        .expect("the mesh has such a triangle");
    let taken = copy.triangles.remove(at);
    (copy, taken)
}

/// How many sides of `t` are among `rim`, as the triangle runs them.
fn rim_sides_of(rim: &[[u32; 2]], t: &golf_core::mesh::Triangle) -> usize {
    let [a, b, c] = t.vertices;
    [[a, b], [b, c], [c, a]]
        .iter()
        .filter(|side| rim.contains(side))
        .count()
}

/// The sides of a closed or open mesh's triangle `taken` that are not among `rim`, the mesh's open
/// sides as the triangles run them, as [`Mesh::issues`] lists them once the triangle is taken out:
/// each is left with its neighbour's use, which runs the other way.
fn sides_left_once(rim: &[[u32; 2]], taken: golf_core::mesh::Triangle) -> Vec<MeshIssue> {
    let [a, b, c] = taken.vertices;
    let mut sides = [[a, b], [b, c], [c, a]]
        .into_iter()
        .filter(|side| !rim.contains(side))
        .map(|[p, q]| MeshIssue::Side {
            side: [p.min(q), p.max(q)],
            forward: u32::from(q < p),
            backward: u32::from(q > p),
        })
        .collect::<Vec<_>>();
    sides.sort_by_key(|issue| match issue {
        MeshIssue::Side { side, .. } => *side,
        _ => [0; 2],
    });
    sides
}

/// The faces as stitching takes them, each its own.
fn owned<T: Clone>(faces: Vec<T>) -> Vec<Cow<'static, T>> {
    faces.into_iter().map(Cow::Owned).collect()
}

/// How far, in millimetres, the loose vertex or edge of
/// [`points_on_an_edge_merge_within_its_own_tolerance_not_a_vertex_s`] lets points merge.
const LOOSE: f64 = 0.5;

#[test]
fn a_sphere_cut_near_its_pole_has_no_side_over_the_tolerance() {
    // The cut passes 0.27 from the pole, where the sphere's parameters stretch: the straight line
    // in them between two points of the cut runs far from their chord.
    let (r, distance): (f64, f64) = (10., 9.8);
    let tilt = 10f64.to_radians();
    let radius = (r * r - distance * distance).sqrt();
    let body = build(Owner::Sheet, |b| {
        // Round the axis turned from z towards x by the tilt, starting on the side towards x.
        let axis = Vector3::new(tilt.sin(), 0., tilt.cos());
        let placement = Isometry3::from_parts(axis * distance, Rotation3::from_rotation_y(tilt));
        let v = b.vertex(placement.transform_point(Point3::new(radius, 0., 0.)));
        let curve = SpaceCurve::free(
            Curve::Circle(Circle::full(radius).expect("the radius is positive")),
            Rigid::new(placement).expect("finite placement"),
        );
        let rim = b.edge(curve, (0., TAU * radius), [v, v], Planned::Own)?;
        b.face(Shape::Sphere { r }, true, &[&[(rim, true)]])?;
        Ok(())
    });
    let source = body.source();
    let plans = body.plans(&TOLERANCE);
    let face = mesh_face(&source, body.face(0), &plans, BODY_TOLERANCE, &TOLERANCE)
        .expect("the face meshes");
    assert_eq!(face.over_tolerance(), 0);
}

#[test]
fn a_hole_touching_its_face_s_outline_far_nearer_than_the_chord_shares_its_point_there() {
    // The top of a capped cylinder is cut by a circle a hair smaller than its rim, inside it and
    // touching it at angle `touch`, between two points of the rim's plan and at a point of the
    // circle's: the gap between them is `2 * gap` at most, far less than their chords stray from
    // them.
    let (r, h, gap, chords, touch): (f64, f64, f64, usize, f64) = (2., 1., 1e-5, 40, 3.5);
    let body = build(Owner::Body, |b| {
        let [bottom, top] = cylinder_circles(b, r, h, 0., Planned::Circle)?;
        let centre = Point3::new(gap * touch.cos(), gap * touch.sin(), h);
        let start = touch - 3. * TAU / chords as f64;
        let radius = r - gap;
        let v = b.vertex(centre + Vector3::new(radius * start.cos(), radius * start.sin(), 0.));
        let sagitta = radius * (1. - (PI / chords as f64).cos());
        let hole = b.circle(
            centre,
            radius,
            start,
            v,
            Planned::Chords(chords, Error::proven(sagitta)),
        )?;
        b.face(
            Shape::Cylinder { r },
            true,
            &[&[(bottom, false)], &[(top, true)]],
        )?;
        b.face(Shape::Plane { z: 0. }, false, &[&[(bottom, true)]])?;
        b.face(
            Shape::Plane { z: h },
            true,
            &[&[(top, false)], &[(hole, true)]],
        )?;
        b.face(Shape::Plane { z: h }, true, &[&[(hole, false)]])?;
        Ok(())
    });
    let source = body.source();
    let plans = body.chosen(false, &TOLERANCE);
    let (meshed, _) = whole_mesh(&source, &plans, &TOLERANCE, false);
    assert_eq!(meshed.over_tolerance, vec![]);
    // The ring's points where the circles touch are within `BODY_TOLERANCE` of each other.
    let expected = TOLERANCE.chord + BODY_TOLERANCE;
    let error = meshed.deviation.expect("the faces are within the chord");
    assert!((error.bound() - expected).abs() <= ROUNDING, "{error:?}");
    let mesh = meshed.mesh;
    check(&body, &mesh, PI * r * r * h, TAU * r * (r + h));
}

#[test]
fn two_holes_touching_at_a_point_of_both_plans_that_is_no_vertex_share_it() {
    // The top of a capped cylinder has two holes of radius a half, about (0, -0.5) and (0, 0.5),
    // which touch at the origin. Each plans eight chords from three quarters of a turn before the
    // origin, so both have a point there, to rounding, and neither has a vertex there. A disc
    // fills each.
    let (r, h): (f64, f64) = (2., 1.);
    let body = build(Owner::Body, |b| {
        let [bottom, top] = cylinder_circles(b, r, h, 0., Planned::Circle)?;
        let holes = [(-0.5, -PI), (0.5, 0.)].map(|(y, start): (f64, f64)| {
            let centre = Point3::new(0., y, h);
            let v = b.vertex(centre + Vector3::new(0.5 * start.cos(), 0.5 * start.sin(), 0.));
            let sagitta = 0.5 * (1. - (PI / 8.).cos());
            b.circle(
                centre,
                0.5,
                start,
                v,
                Planned::Chords(8, Error::proven(sagitta)),
            )
        });
        let [left, right] = holes;
        let (left, right) = (left?, right?);
        b.face(
            Shape::Cylinder { r },
            true,
            &[&[(bottom, false)], &[(top, true)]],
        )?;
        b.face(Shape::Plane { z: 0. }, false, &[&[(bottom, true)]])?;
        b.face(
            Shape::Plane { z: h },
            true,
            &[&[(top, false)], &[(left, true)], &[(right, true)]],
        )?;
        for hole in [left, right] {
            b.face(Shape::Plane { z: h }, true, &[&[(hole, false)]])?;
        }
        Ok(())
    });
    let source = body.source();
    let plans = body.chosen(false, &TOLERANCE);
    let (meshed, _) = whole_mesh(&source, &plans, &TOLERANCE, false);
    assert_eq!(meshed.over_tolerance, vec![]);
    check(&body, &meshed.mesh, PI * r * r * h, TAU * r * (r + h));
}

#[test]
fn a_ring_too_thin_for_the_points_its_neighbour_adds_takes_them_once_meshed_again() {
    // The ring is narrower than the coarse circles' chords stray, and its circles are planned at
    // the same angles. The cylinder splits the inner circle's chords; the ring takes those points
    // only with points at the same angles on its outer circle.
    let (outer, inner, h): (f64, f64, f64) = (2.05, 2., 1.);
    let coarse = Planned::Chords(3, Error::estimated(TOLERANCE.chord));
    let body = build(Owner::Sheet, |b| {
        let outer_vertex = b.vertex(Point3::new(outer, 0., 0.));
        let inner_vertex = b.vertex(Point3::new(inner, 0., 0.));
        let top_vertex = b.vertex(Point3::new(inner, 0., h));
        let rim = b.circle(Point3::ZERO, outer, 0., outer_vertex, coarse)?;
        let foot = b.circle(Point3::ZERO, inner, 0., inner_vertex, coarse)?;
        let top = b.circle(
            Point3::new(0., 0., h),
            inner,
            0.,
            top_vertex,
            Planned::Circle,
        )?;
        b.face(
            Shape::Plane { z: 0. },
            true,
            &[&[(rim, false)], &[(foot, true)]],
        )?;
        b.face(
            Shape::Cylinder { r: inner },
            true,
            &[&[(foot, false)], &[(top, true)]],
        )?;
        b.face(Shape::Plane { z: h }, true, &[&[(top, false)]])?;
        Ok(())
    });
    let (ring, foot) = (body.face(0), body.edge(1));
    let source = body.source();
    let plans = body.chosen(false, &TOLERANCE);
    let faces = body
        .faces
        .iter()
        .map(|&(f, _)| {
            mesh_face(&source, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("it meshes")
        })
        .collect::<Vec<_>>();
    let Stitched { not_joined, .. } = stitch_partial(
        &source,
        &plans,
        owned(faces.clone()),
        BODY_TOLERANCE,
        &TOLERANCE,
        false,
    );
    let left_out = not_joined
        .iter()
        .map(|n| (n.face, n.edge))
        .collect::<Vec<_>>();
    assert_eq!(left_out, vec![(ring, foot); 45]);
    let (
        Stitched {
            mesh,
            not_joined,
            rule,
            ..
        },
        joined,
    ) = join_partial(
        &source,
        &plans,
        owned(faces),
        BODY_TOLERANCE,
        &TOLERANCE,
        false,
    );
    assert_eq!((not_joined.len(), rule.issues(&mesh)), (0, vec![]));
    // The ring's points on its outer circle are its own, as no other face uses it.
    let rim = body.edge(0);
    let outer = joined[0].extras().iter().filter(|&&(edge, _)| edge == rim);
    assert_eq!(outer.count(), 51);
}

fn five_edge_torus(lower_arc: bool) -> Fixture {
    let big = 3.;
    let shape = Shape::Torus { big, small: 1. };
    build(Owner::Sheet, |b| {
        let surface = Arc::new(shape.surface());
        let uv = [
            Point2::new(-3.5, -1.5),
            Point2::new(-3.5, -2.8),
            Point2::new(1.3, -2.8),
            Point2::new(3.5, -1.5),
            Point2::new(-0.9, -1.5),
        ];
        let vertices = uv.map(|p| b.vertex(point_at(surface.borrowed(), p)));
        let mut edges = Vec::new();
        for i in [0, 1, 2, 4] {
            let to = (i + 1) % 5;
            let (line, placement) = Line::between(&uv[i], &uv[to]).expect("different parameters");
            let pcurve = Pcurve::new(
                Curve::Line(line),
                Rigid::new(placement).expect("rigid placement"),
            );
            let curve = SpaceCurve::on_surface(surface.clone(), pcurve.clone())
                .expect("the line lies on the torus");
            let edge = b.edge(
                curve,
                (0., (uv[to] - uv[i]).length()),
                [vertices[i], vertices[to]],
                Planned::Own,
            )?;
            edges.push((edge, pcurve));
        }
        let centre = uv[3] + (uv[4] - uv[3]) / 2.;
        let radius = (uv[3].x - uv[4].x) / 2.;
        let height = 0.98;
        let scale = (radius + height) / 2.;
        let ellipse = Ellipse::new(
            radius,
            height,
            if lower_arc { PI * scale } else { 0. },
            PI * scale,
        )
        .expect("half ellipse");
        let placement = Rigid::new(Isometry2::from_translation(Vector2::new(
            centre.x, centre.y,
        )))
        .expect("finite translation");
        let pcurve = Pcurve::new(Curve::Ellipse(ellipse), placement);
        let curve = SpaceCurve::on_surface(surface.clone(), pcurve.clone())
            .expect("the ellipse lies on the torus");
        let ends = if lower_arc {
            [vertices[4], vertices[3]]
        } else {
            [vertices[3], vertices[4]]
        };
        let curved = b.edge(curve, (0., PI * scale), ends, Planned::Own)?;
        let mut loop_edges = edges[..3]
            .iter()
            .map(|(edge, pcurve)| b.coedge(*edge, false, Some(pcurve.clone())))
            .collect::<Vec<_>>();
        loop_edges.push(b.coedge(curved, lower_arc, Some(pcurve)));
        loop_edges.push(b.coedge(edges[3].0, false, Some(edges[3].1.clone())));
        b.coedge_face(surface, Some(shape), true, vec![loop_edges])?;
        Ok(())
    })
}

#[test]
fn five_edges_of_a_torus_crossing_its_zero_parameter_mesh_when_the_trim_is_simple() {
    let body = five_edge_torus(false);
    let domain = body
        .part
        .face(body.face(0))
        .expect("face exists")
        .domain()
        .expect("domain exists");
    assert!(
        domain.parametric().is_some(),
        "torus face has a parametric domain"
    );
    mesh_face(
        &body.source(),
        body.face(0),
        &body.plans(&TOLERANCE),
        BODY_TOLERANCE,
        &TOLERANCE,
    )
    .expect("the simple torus trim meshes");
}

#[test]
fn a_five_edge_torus_with_a_crossing_trim_is_rejected_before_meshing() {
    let body = five_edge_torus(true);
    let face = body.face(0);
    assert!(matches!(
        mesh_face(
            &body.source(),
            face,
            &body.plans(&TOLERANCE),
            BODY_TOLERANCE,
            &TOLERANCE,
        ),
        Err(MeshError::SelfIntersectingBoundary { face: rejected }) if rejected == face
    ));
}

#[test]
fn a_loop_of_one_edge_reaching_more_than_half_a_period_from_its_start_stays_on_one_copy() {
    let (r, turn, height): (f64, f64, f64) = (2., 2., 1.);
    // An ellipse in the side's parameters, which are lengths on it: at angle `turn` times the
    // cosine of its angle, and height `height` times its sine.
    let body = build(Owner::Sheet, |b| {
        let v = b.vertex(Point3::new(r * turn.cos(), r * turn.sin(), 0.));
        let side = Arc::new(Shape::Cylinder { r }.surface());
        let ring = ellipse_on(&side, Ellipse::full(r * turn, height).expect("an ellipse"));
        let span = ring.1;
        let e = b.edge(ring.0, (0., span), [v, v], Planned::Own)?;
        b.surface_face(side, Some(Shape::Cylinder { r }), true, &[&[(e, false)]])?;
        Ok(())
    });
    let mesh = meshed(&body.source(), &body.plans(&TOLERANCE));
    // The patch is an ellipse of half-axes `r · turn` and `height` in the side's parameters.
    let area = mesh
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.vertices.map(|v| mesh.positions[v as usize]);
            (b - a).cross(c - a).length() / 2.
        })
        .sum::<f64>();
    let expected = PI * r * turn * height;
    assert!(
        (area - expected).abs() <= TOLERANCE.chord * RING_PERIMETER,
        "{area}"
    );
}

/// More than the length of the loop in the test above, in millimetres.
const RING_PERIMETER: f64 = 20.;

/// The number of points of the stitched mesh of `source`'s faces.
fn stitched_points(source: &MeshScope<'_>, plans: &EdgePlans<'_>) -> usize {
    let faces = source
        .members()
        .faces
        .iter()
        .map(|&f| mesh_face(source, f, plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes"))
        .collect::<Vec<_>>();
    let stitched = stitch_partial(
        source,
        plans,
        owned(faces),
        BODY_TOLERANCE,
        &TOLERANCE,
        false,
    );
    assert_eq!(stitched.not_joined, vec![]);
    stitched.mesh.positions.len()
}

#[test]
fn points_on_an_edge_merge_within_its_own_tolerance_not_a_vertex_s() {
    let plain = hemispheres(2., None);
    let points = stitched_points(&plain.source(), &plain.chosen(true, &TOLERANCE));
    let loose_vertex = hemispheres(2., Some(Loose::Vertex));
    assert_eq!(
        stitched_points(
            &loose_vertex.source(),
            &loose_vertex.chosen(true, &TOLERANCE)
        ),
        points
    );
    let loose_edge = hemispheres(2., Some(Loose::Edge));
    // Golden values of the stitched meshes: the loose edge merges 21 more points.
    assert_eq!(
        (
            points,
            stitched_points(&loose_edge.source(), &loose_edge.chosen(true, &TOLERANCE))
        ),
        (1300, 1279)
    );
}

/// How far from 1 the length of a mesh's normal may be.
const UNIT: f64 = 1e-12;

#[test]
fn every_normal_is_a_unit_vector_at_poles_and_apexes_too() {
    for body in [hemispheres(2., None), capped_cone(2., 3.)] {
        let mesh = meshed(&body.source(), &body.plans(&TOLERANCE));
        let worst = mesh
            .triangles
            .iter()
            .flat_map(|t| t.normals)
            .map(|n| (n.length() - 1.).abs())
            .fold(0., f64::max);
        assert!(worst <= UNIT, "a normal is {worst} from unit length");
    }
}

/// The mesh of `source` with its provenance, which is the mesh [`meshed`] gives.
fn meshed_with_provenance(source: &MeshScope<'_>, plans: &EdgePlans<'_>) -> (Mesh, Provenance) {
    let (meshed_here, provenance) = whole_mesh(source, plans, &TOLERANCE, true);
    assert_eq!(meshed_here.over_tolerance, vec![]);
    assert_eq!(meshed_here.mesh, meshed(source, plans));
    (meshed_here.mesh, provenance)
}

/// How far a point of the mesh can be from its face's surface at its corner's parameters, or from
/// its edge's curve at its parameter: the mesher places edge points on the curve and the rest on
/// the surface.
const AT_PARAMETERS: f64 = 1e-6;

/// Checks the provenance contract; returns, for each face, its corners' parameters.
fn check_provenance(
    body: &Fixture,
    source: &MeshScope<'_>,
    mesh: &Mesh,
    provenance: &Provenance,
) -> BTreeMap<FaceKey, Vec<Point2>> {
    assert_eq!(provenance.origins.len(), mesh.positions.len());
    assert_eq!(provenance.corner_uvs.len(), mesh.triangles.len());
    let mut by_face = BTreeMap::<FaceKey, Vec<Point2>>::new();
    for (t, uv) in mesh.triangles.iter().zip(&provenance.corner_uvs) {
        let Some(surface) = surface_of(source.part(), t.face) else {
            assert_eq!(*uv, None, "a mesh face's triangle has no parameters");
            continue;
        };
        let uv = uv.expect("a triangle of a surface face has its corners' parameters");
        for (&v, q) in t.vertices.iter().zip(uv) {
            let p = mesh.positions[v as usize];
            let off = (point_at(surface, q) - p).length();
            assert!(
                off <= AT_PARAMETERS,
                "a corner is {off} from its surface at its parameters"
            );
            by_face.entry(t.face).or_default().push(q);
            match provenance.origins[v as usize] {
                PointOrigin::Vertex(vertex) => assert_eq!(
                    p,
                    body.part
                        .vertex(vertex)
                        .expect("the part has the vertex")
                        .point_local()
                ),
                PointOrigin::Edge { edge, t } => {
                    let curve = body
                        .part
                        .edge_record(edge)
                        .expect("the part has the edge")
                        .curve_local();
                    let off = (curve.point(Umm(t)) - p).length();
                    assert!(
                        off <= AT_PARAMETERS,
                        "an edge point is {off} from its curve at t"
                    );
                }
                PointOrigin::Pole | PointOrigin::Interior { .. } => {}
            }
        }
    }
    by_face
}

/// The points that two or more faces use, each with an edge's origin.
fn shared_edge_points(mesh: &Mesh, provenance: &Provenance) -> Vec<(u32, EdgeKey, f64)> {
    let mut faces = BTreeMap::<u32, BTreeSet<FaceKey>>::new();
    for t in &mesh.triangles {
        for &v in &t.vertices {
            faces.entry(v).or_default().insert(t.face);
        }
    }
    faces
        .into_iter()
        .filter(|(_, f)| f.len() >= 2)
        .filter_map(|(v, _)| match provenance.origins[v as usize] {
            PointOrigin::Edge { edge, t } => Some((v, edge, t)),
            _ => None,
        })
        .collect()
}

/// How far a face's parameters reach along `axis`.
fn reach(uvs: &[Point2], axis: usize) -> f64 {
    let (lo, hi) = uvs.iter().fold((f64::MAX, f64::MIN), |(lo, hi), q| {
        (lo.min(q[axis]), hi.max(q[axis]))
    });
    hi - lo
}

#[test]
fn a_cone_s_dropped_triangles_have_two_corners_at_its_apex_and_a_parameter_area() {
    let (radius, height) = (2., 3.);
    for body in [capped_cone(radius, height), split_cone(radius, height)] {
        let (mesh, provenance) = meshed_with_provenance(&body.source(), &body.plans(&TOLERANCE));
        let apex = Point3::new(0., 0., height);
        assert!(!provenance.dropped.is_empty());
        for d in &provenance.dropped {
            assert!(matches!(body.shape(d.face), Some(Shape::Cone { .. })));
            let [a, b, _] = d.vertices.map(|v| mesh.positions[v as usize]);
            let equal = [
                d.vertices[0] == d.vertices[1],
                d.vertices[1] == d.vertices[2],
                d.vertices[2] == d.vertices[0],
            ];
            assert_eq!(
                equal.iter().filter(|e| **e).count(),
                1,
                "exactly two corners are one point"
            );
            let twice = if equal[0] || equal[2] { a } else { b };
            assert!(
                (twice - apex).length() <= ON_BOUNDARY,
                "the repeated corner {twice:?} is not the apex"
            );
            let [p, q, r] = d.uvs;
            let area = ((q - p).x * (r - p).y - (q - p).y * (r - p).x).abs() / 2.;
            assert!(
                area > 0.,
                "a dropped triangle has an area in the parameters"
            );
        }
    }
}

#[test]
fn a_body_with_no_singular_coedge_drops_no_triangle() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Circle);
    let (_, provenance) = meshed_with_provenance(&body.source(), &body.plans(&TOLERANCE));
    assert_eq!(provenance.dropped, vec![]);
}

#[test]
fn a_cylinder_s_corners_have_parameters_in_one_period_window_and_its_seam_points_edge_parameters() {
    let (r, h) = (2., 3.);
    let body = capped(Shape::Cylinder { r }, h, 0., Planned::Circle);
    let source = body.source();
    let (mesh, provenance) = meshed_with_provenance(&source, &body.plans(&TOLERANCE));
    let by_face = check_provenance(&body, &source, &mesh, &provenance);
    let side_key = body.face(0);
    let side = TAU * r;
    assert!(
        reach(&by_face[&side_key], 0) <= side * (1. + ON_BOUNDARY),
        "the side leaves its period window"
    );
    let start = window_start(&source, side_key, 0);
    let xs = by_face[&side_key].iter().map(|q| q.x).collect::<Vec<_>>();
    let (lo, hi) = (
        xs.iter().copied().fold(f64::MAX, f64::min),
        xs.iter().copied().fold(f64::MIN, f64::max),
    );
    assert!(
        lo >= start - ON_BOUNDARY && hi <= start + side + ON_BOUNDARY,
        "the side reaches {lo} to {hi} of {start} to {}",
        start + side
    );
    // The seam's points are on the side's two circles at both ends of the window: the points of
    // the circles where the side's parameters are cut.
    let at_start = |q: &Point2| (q.x - start).abs() <= ON_BOUNDARY;
    let at_end = |q: &Point2| (q.x - start - side).abs() <= ON_BOUNDARY;
    let mut seam_points = 0;
    for (t, uv) in mesh.triangles.iter().zip(&provenance.corner_uvs) {
        if t.face != side_key {
            continue;
        }
        for (&v, q) in t.vertices.iter().zip(uv.expect("the side has parameters")) {
            if at_start(&q) || at_end(&q) {
                seam_points += 1;
                assert!(
                    matches!(
                        provenance.origins[v as usize],
                        PointOrigin::Vertex(_) | PointOrigin::Edge { .. }
                    ),
                    "a point on the seam is a vertex or an edge point, not {:?}",
                    provenance.origins[v as usize]
                );
            }
        }
    }
    assert!(seam_points > 0);
    // A point on the seam has parameters at both ends of the window in different triangles.
    let twice = (0..mesh.positions.len() as u32).filter(|&v| {
        let mut uvs = Vec::new();
        for (t, uv) in mesh.triangles.iter().zip(&provenance.corner_uvs) {
            if t.face == side_key
                && let Some(i) = t.vertices.iter().position(|&c| c == v)
            {
                uvs.extend(uv.map(|u| u[i]));
            }
        }
        uvs.iter().any(at_start) && uvs.iter().any(at_end)
    });
    assert!(
        twice.count() > 0,
        "no point on the seam has two places in the side's parameters"
    );
    // The circles' points are shared with the discs, with one edge and parameter for both faces.
    let shared = shared_edge_points(&mesh, &provenance);
    for edge in [body.edge(0), body.edge(1)] {
        assert!(shared.iter().any(|&(_, e, _)| e == edge));
    }
}

/// Steps in a period of a periodic axis.
const STEPS: f64 = 1_099_511_627_776.;

/// How far from a whole number of steps a corner parameter can be, in steps: the rounding of its
/// f64 product and of its window shift.
const STEP_RESIDUAL: f64 = 1. / 256.;

/// Checks that every corner parameter on a periodic axis is a whole number of steps, and returns
/// the number of points of a face with copies that differ by exactly one period.
fn check_steps(source: &MeshScope<'_>, mesh: &Mesh, provenance: &Provenance) -> usize {
    let mut places = HashMap::<(u32, FaceKey, usize), Vec<i64>>::new();
    for (t, uv) in mesh.triangles.iter().zip(&provenance.corner_uvs) {
        let Some(surface) = surface_of(source.part(), t.face) else {
            continue;
        };
        let uv = uv.expect("a triangle of a surface face has its corners' parameters");
        for (axis, period) in surface.geometry.periods().into_iter().enumerate() {
            let Some(period) = period else {
                continue;
            };
            for (&v, q) in t.vertices.iter().zip(uv) {
                let steps = q[axis] * STEPS / period;
                assert!(
                    (steps - steps.round()).abs() <= STEP_RESIDUAL,
                    "a corner parameter {} is {} steps",
                    q[axis],
                    steps
                );
                places
                    .entry((v, t.face, axis))
                    .or_default()
                    .push(steps.round() as i64);
            }
        }
    }
    let whole = STEPS as i64;
    let mut seam_pairs = 0;
    for steps in places.values() {
        let (lo, hi) = (steps.iter().min(), steps.iter().max());
        let (Some(&lo), Some(&hi)) = (lo, hi) else {
            continue;
        };
        assert_eq!(
            (hi - lo) % whole,
            0,
            "copies of a point differ by other than whole periods"
        );
        if hi - lo == whole {
            seam_pairs += 1;
        }
    }
    seam_pairs
}

#[test]
fn a_capped_cylinder_s_corners_are_whole_steps_and_a_seam_point_is_one_period_apart() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Circle);
    let source = body.source();
    let (mesh, provenance) = meshed_with_provenance(&source, &body.plans(&TOLERANCE));
    assert!(check_steps(&source, &mesh, &provenance) > 0);
}

#[test]
fn a_cone_s_corners_are_whole_steps_and_a_seam_point_is_one_period_apart() {
    let body = capped_cone(2., 3.);
    let source = body.source();
    let (mesh, provenance) = meshed_with_provenance(&source, &body.plans(&TOLERANCE));
    assert!(check_steps(&source, &mesh, &provenance) > 0);
}

#[test]
fn a_torus_s_corners_are_whole_steps_on_both_axes() {
    let body = whole_torus(5., 1.);
    let source = body.source();
    let (mesh, provenance) = meshed_with_provenance(&source, &body.plans(&TOLERANCE));
    check_steps(&source, &mesh, &provenance);
}

/// The most that a corner of `face` on an edge is, in the face's parameters, past its distance
/// bound from its coedge's pcurve at the point's `t`. The bound is the larger distance between
/// the pcurve's ends and the coedge's covertices.
fn pcurve_excess(
    source: &MeshScope<'_>,
    face: FaceKey,
    mesh: &Mesh,
    provenance: &Provenance,
) -> f64 {
    let query = source.part().face(face).expect("the part has the face");
    let bound = query.bound_domain().expect("the face's domain is bound");
    let loops = bound
        .domain
        .parametric()
        .expect("the face is a surface face")
        .domain
        .loops();
    let periods = query.surface_local().geometry.periods();
    let mut worst = f64::MIN;
    let mut checked = 0;
    for (t, uv) in mesh.triangles.iter().zip(&provenance.corner_uvs) {
        if t.face != face {
            continue;
        }
        let uv = uv.expect("a triangle of a surface face has its corners' parameters");
        for (&v, q) in t.vertices.iter().zip(uv) {
            let PointOrigin::Edge { edge, t } = provenance.origins[v as usize] else {
                continue;
            };
            // The coedge of the edge whose range holds `t`.
            let (ring, i) = loops
                .iter()
                .find_map(|l| {
                    l.coedges
                        .iter()
                        .position(|c| {
                            let (from, to) = c.ends();
                            let on = c
                                .edge()
                                .and_then(|id| bound.bindings.edges.get(&id))
                                .map(|e| e.key)
                                == Some(edge);
                            on && from.0.min(to.0) <= t && t <= from.0.max(to.0)
                        })
                        .map(|i| (&l.coedges, i))
                })
                .expect("the face's loop uses the edge");
            let coedge = &ring[i];
            let (from, to) = coedge.ends();
            let (start, end) = (coedge.start.uv, ring[(i + 1) % ring.len()].start.uv);
            let pcurve = |t: f64, near: Point2| {
                coedge
                    .pcurve
                    .point(Umm(t))
                    .nearest_period(golf_core::geometry::UVmm(near), periods)
                    .0
            };
            let bound = (pcurve(from.0, start) - start)
                .length()
                .max((pcurve(to.0, end) - end).length());
            let moved = (q - pcurve(t, q)).length();
            worst = worst.max(moved - bound);
            checked += 1;
        }
    }
    assert!(checked > 0, "the face has edge points");
    worst
}

/// How far a corner can be from its pcurve's point beyond the bound, for the rounding of the
/// corner to a step and of the pcurve's own point, for the sizes of the test bodies.
const PCURVE_ROUNDING: f64 = 1e-9;

#[test]
fn a_cylinder_s_boundary_corners_are_within_the_covertex_gap_of_the_pcurve() {
    let body = capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Circle);
    let source = body.source();
    let (mesh, provenance) = meshed_with_provenance(&source, &body.plans(&TOLERANCE));
    let excess = pcurve_excess(&source, body.face(0), &mesh, &provenance);
    assert!(
        excess <= PCURVE_ROUNDING,
        "a corner is {excess} past the bound"
    );
}

#[test]
fn a_cone_s_boundary_corners_are_within_the_covertex_gap_of_the_pcurve() {
    let body = capped_cone(2., 3.);
    let source = body.source();
    let (mesh, provenance) = meshed_with_provenance(&source, &body.plans(&TOLERANCE));
    let excess = pcurve_excess(&source, body.face(0), &mesh, &provenance);
    assert!(
        excess <= PCURVE_ROUNDING,
        "a corner is {excess} past the bound"
    );
}

#[test]
fn a_cone_s_corners_have_parameters_and_its_apex_is_a_pole_or_a_vertex() {
    let (radius, height) = (2., 3.);
    let body = capped_cone(radius, height);
    let source = body.source();
    let (mesh, provenance) = meshed_with_provenance(&source, &body.plans(&TOLERANCE));
    check_provenance(&body, &source, &mesh, &provenance);
    check_windows(&source, &mesh, &provenance);
    let apex = Point3::new(0., 0., height);
    let apexes = mesh
        .positions
        .iter()
        .zip(&provenance.origins)
        .filter(|(p, _)| (**p - apex).length() <= ON_BOUNDARY)
        .collect::<Vec<_>>();
    assert_eq!(apexes.len(), 1, "the apex is one point of the mesh");
    assert_eq!(apexes[0].1, &PointOrigin::Pole);
    assert!(!shared_edge_points(&mesh, &provenance).is_empty());
}

#[test]
fn a_face_with_a_hole_has_parameters_for_both_its_loops() {
    let (inner, outer, h) = (1., 2., 3.);
    let body = tube(inner, outer, h);
    let source = body.source();
    let (mesh, provenance) = meshed_with_provenance(&source, &body.chosen(false, &TOLERANCE));
    let by_face = check_provenance(&body, &source, &mesh, &provenance);
    // The annulus at z = 0: its parameters reach the outer circle and not beyond it.
    let annulus = &by_face[&body.face(2)];
    assert!(reach(annulus, 0) <= 2. * outer * (1. + ON_BOUNDARY));
    assert!(
        annulus
            .iter()
            .any(|q| (q.x.hypot(q.y) - inner).abs() <= ON_BOUNDARY)
    );
    assert!(
        annulus
            .iter()
            .any(|q| (q.x.hypot(q.y) - outer).abs() <= ON_BOUNDARY)
    );
    // The hole's circles are shared by the annulus and the inner wall, whose circle planned three
    // chords, so the edge's points shared by two faces keep one edge and parameter.
    let shared = shared_edge_points(&mesh, &provenance);
    for edge in [body.edge(2), body.edge(3)] {
        assert!(
            shared.iter().any(|&(_, e, _)| e == edge),
            "no point shared on edge {edge:?}"
        );
    }
}

#[test]
fn a_sphere_s_poles_are_poles_and_the_equator_is_shared_by_both_hemispheres() {
    let body = hemispheres(2., None);
    let source = body.source();
    let (mesh, provenance) = meshed_with_provenance(&source, &body.plans(&TOLERANCE));
    check_provenance(&body, &source, &mesh, &provenance);
    let poles = provenance
        .origins
        .iter()
        .filter(|o| **o == PointOrigin::Pole)
        .count();
    assert_eq!(poles, 2);
    // Every point of the equator's circle is in both hemispheres, and no other edge's point is.
    let equator_edge = body.edge(0);
    let equator = provenance
        .origins
        .iter()
        .enumerate()
        .filter(|(_, o)| matches!(o, PointOrigin::Edge { edge, .. } if *edge == equator_edge))
        .map(|(v, _)| v as u32)
        .collect::<Vec<_>>();
    let shared = shared_edge_points(&mesh, &provenance)
        .into_iter()
        .map(|(v, e, _)| (v, e))
        .collect::<Vec<_>>();
    assert!(!equator.is_empty(), "the equator has no points");
    assert_eq!(
        shared,
        equator
            .iter()
            .map(|&v| (v, equator_edge))
            .collect::<Vec<_>>()
    );
}

/// How far a parameter can be from a period's end, or a point from the apex, and still be there:
/// rounding in the surface's parameters.
const ON_BOUNDARY: f64 = 1e-9;

/// The least coedge start of `face`'s loops on `axis`, or zero where it has none.
fn window_start(source: &MeshScope<'_>, face: FaceKey, axis: usize) -> f64 {
    loops_of(source.part(), face)
        .iter()
        .flat_map(|l| &l.coedges)
        .map(|c| c.start.uv[axis])
        .reduce(f64::min)
        .unwrap_or(0.)
}

/// Checks that each triangle of a surface face has its corners' middle in the window of one period
/// that starts at the least coedge start of the face's loops, or at zero where it has none, on each
/// periodic axis.
fn check_windows(source: &MeshScope<'_>, mesh: &Mesh, provenance: &Provenance) {
    for (t, uv) in mesh.triangles.iter().zip(&provenance.corner_uvs) {
        let Some(surface) = surface_of(source.part(), t.face) else {
            continue;
        };
        let uv = uv.expect("a triangle of a surface face has its corners' parameters");
        let middle = (uv[0] + uv[1] + uv[2]) / 3.;
        for (axis, period) in surface.geometry.periods().into_iter().enumerate() {
            let Some(period) = period else {
                continue;
            };
            let start = window_start(source, t.face, axis);
            assert!(
                middle[axis] >= start - ON_BOUNDARY && middle[axis] < start + period + ON_BOUNDARY,
                "a triangle's middle {} is outside [{start}, {})",
                middle[axis],
                start + period
            );
        }
    }
}

#[test]
fn every_triangle_of_a_cylinder_and_a_cone_has_its_middle_in_the_window_of_one_period() {
    for body in [
        capped(Shape::Cylinder { r: 2. }, 3., 0., Planned::Circle),
        capped(Shape::Cylinder { r: 2. }, 3., 1., Planned::Circle),
        capped_cone(2., 3.),
    ] {
        let source = body.source();
        let (mesh, provenance) = meshed_with_provenance(&source, &body.plans(&TOLERANCE));
        check_windows(&source, &mesh, &provenance);
    }
}

#[test]
fn a_whole_torus_with_no_loops_has_windows_from_zero_on_both_axes() {
    let (big, small) = (5., 1.);
    let body = whole_torus(big, small);
    let source = body.source();
    let (mesh, provenance) = meshed_with_provenance(&source, &body.plans(&TOLERANCE));
    check_windows(&source, &mesh, &provenance);
    let by_face = check_provenance(&body, &source, &mesh, &provenance);
    assert!(
        by_face[&body.face(0)]
            .iter()
            .all(|q| q.x >= -TAU * big && q.y >= -TAU * small)
    );
}

#[test]
fn points_a_face_added_on_an_edge_are_one_edge_point_for_both_faces() {
    // The circle plans three chords, so each hemisphere adds extra points on it, and the points
    // both add are merged into one.
    let body = hemispheres(2., None);
    let source = body.source();
    let plans = body.chosen(true, &TOLERANCE);
    let (mesh, provenance) = meshed_with_provenance(&source, &plans);
    check_provenance(&body, &source, &mesh, &provenance);
    let shared = shared_edge_points(&mesh, &provenance);
    let planned = plans.params(body.edge(0));
    assert!(
        shared.iter().any(|&(_, _, t)| !planned.contains(&t)),
        "no extra point is shared"
    );
}

/// How many steps along each side of a triangle the grid of points checked inside it takes.
const GRID: usize = 8;

/// The mesh of `source`, with no face left over the tolerance.
fn meshed(source: &MeshScope<'_>, plans: &EdgePlans<'_>) -> Mesh {
    let (meshed, _) = whole_mesh(source, plans, &TOLERANCE, false);
    assert_eq!(meshed.over_tolerance, vec![]);
    meshed.mesh
}

/// The mesh of every face of `source`, which is whole, with its provenance where `track` is true.
fn whole_mesh(
    source: &MeshScope<'_>,
    plans: &EdgePlans<'_>,
    tolerance: &Tolerance,
    track: bool,
) -> (BodyMesh, Provenance) {
    let (meshed, provenance) = mesh_scope(source, plans, BODY_TOLERANCE, tolerance, track);
    assert_eq!(meshed.whole(), Ok(()));
    (meshed, provenance)
}

/// Checks the contract: the mesh is closed and faces outwards; every corner is on its face's
/// surface; a grid of points over every triangle is within the chord tolerance of it, to
/// [`IN_SPACE`]; and the volume is within the chord tolerance times the area of the body's.
fn check(body: &Fixture, mesh: &Mesh, volume: f64, area: f64) {
    assert_eq!(mesh.open_edges(), Vec::<[u32; 2]>::new());
    assert_eq!(mesh.issues(), vec![]);
    let mut furthest = 0f64;
    for t in &mesh.triangles {
        let Some(shape) = body.shape(t.face) else {
            continue;
        };
        let [a, b, c] = t.vertices.map(|v| mesh.positions[v as usize]);
        for p in [a, b, c] {
            assert!(
                shape.distance(p) <= 1e-9,
                "a corner is off its surface by {}",
                shape.distance(p)
            );
        }
        for i in 0..=GRID {
            for j in 0..=GRID - i {
                let (x, y) = (i as f64 / GRID as f64, j as f64 / GRID as f64);
                let p = a + (b - a) * x + (c - a) * y;
                furthest = furthest.max(shape.distance(p));
            }
        }
    }
    assert!(
        furthest <= TOLERANCE.chord * (1. + IN_SPACE),
        "the mesh strays {furthest} from its surfaces"
    );
    let off = (mesh.signed_volume() - volume).abs();
    assert!(off <= TOLERANCE.chord * area, "the volume is off by {off}");
}

// The fixtures: parts of one owner built through `Batch`, with closed forms of their surfaces.

/// What a fixture's face lies on, as a closed form the checks measure the mesh against.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// The plane at height `z`, with parameters x and y.
    Plane {
        z: f64,
    },
    Cylinder {
        r: f64,
    },
    /// A cylinder of radius `r` from z = 0 to `h`, as a vertical line turned about the z axis.
    Turned {
        r: f64,
        h: f64,
    },
    /// Longitude and latitude.
    Sphere {
        r: f64,
    },
    /// Apex at height `height` above the origin, base of `radius` at z = 0.
    Cone {
        radius: f64,
        height: f64,
    },
    Torus {
        big: f64,
        small: f64,
    },
    /// The hyperbolic paraboloid `z = x y` over the unit square, as a bilinear NURBS patch: its
    /// normal turns along the lines of constant x and of constant y on it.
    Twisted,
}

impl Shape {
    fn surface(self) -> golf_core::geometry::Placed<Surface> {
        let placed = |surface, isometry| {
            golf_core::geometry::Placed::new(
                surface,
                Rigid::new(isometry).expect("the fixture's placement is rigid"),
            )
        };
        let nurbs = |nurbs| Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs));
        let knots = |knots: Vec<f64>, degree| {
            golf_core::nurbs::KnotVector::new(knots, degree, false).expect("the knots are clamped")
        };
        match self {
            Shape::Plane { z } => {
                let (plane, isometry) =
                    Plane::about(Point3::new(0., 0., z), Vector3::Z, Vector3::X)
                        .expect("the axes are apart");
                placed(Surface::Plane(plane), isometry)
            }
            Shape::Cylinder { r } => placed(
                Surface::Cylinder(Cylinder::new(r).expect("the radius is positive")),
                Isometry3::IDENTITY,
            ),
            Shape::Turned { r, h } => {
                let (line, isometry) = Line::between(&Point2::new(r, 0.), &Point2::new(r, h))
                    .expect("the ends are apart");
                let revolution = golf_core::geometry::Revolution::new(Curve::Line(line), isometry)
                    .expect("the line is off the axis");
                placed(
                    Surface::Revolution(Box::new(revolution)),
                    Isometry3::IDENTITY,
                )
            }
            Shape::Sphere { r } => placed(
                Surface::Sphere(Sphere::new(r).expect("the radius is positive")),
                Isometry3::IDENTITY,
            ),
            Shape::Cone { radius, height } => placed(
                Surface::Cone(
                    Cone::new(radius, -(radius / height).atan()).expect("the cone narrows upwards"),
                ),
                Isometry3::IDENTITY,
            ),
            Shape::Torus { big, small } => placed(
                Surface::Torus(Torus::new(big, small).expect("a ring torus")),
                Isometry3::IDENTITY,
            ),
            Shape::Twisted => {
                let points = [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
                    .map(|(x, y)| Point3::new(x, y, x * y))
                    .to_vec();
                let unit = || knots(vec![0., 0., 1., 1.], 1);
                let surface = golf_core::nurbs::SplineSurface::new(unit(), unit(), points, None)
                    .expect("the net matches the knots");
                placed(nurbs(surface), Isometry3::IDENTITY)
            }
        }
    }

    /// The distance from `p` to the surface, unbounded.
    fn distance(self, p: Point3) -> f64 {
        let across = p.x.hypot(p.y);
        match self {
            Shape::Plane { z } => (p.z - z).abs(),
            Shape::Twisted => (p.z - p.x * p.y).abs() / (1. + p.x * p.x + p.y * p.y).sqrt(),
            Shape::Cylinder { r } | Shape::Turned { r, .. } => (across - r).abs(),
            Shape::Sphere { r } => (p.length() - r).abs(),
            Shape::Cone { radius, height } => {
                (height * across + radius * (p.z - height)).abs() / radius.hypot(height)
            }
            Shape::Torus { big, small } => ((across - big).hypot(p.z) - small).abs(),
        }
    }
}

/// How a fixture's edge is planned.
#[derive(Clone, Copy, Debug)]
enum Planned {
    /// By its own curve.
    Own,
    /// By its own curve, but in three chords where the fixture is planned coarsely.
    Circle,
    /// In this many equal chords, with this error.
    Chords(usize, Error),
}

/// A part of one owner, with its edges and faces in the order the fixture added them.
struct Fixture {
    part: Part,
    edges: Vec<(EdgeKey, Planned)>,
    /// Each face, with the closed form of its surface; `None` for a mesh face.
    faces: Vec<(FaceKey, Option<Shape>)>,
}

impl Fixture {
    fn source(&self) -> MeshScope<'_> {
        scope_of(&self.part)
    }

    fn members(&self) -> Members {
        members_of(&self.part)
    }

    /// Every edge planned by its own curve.
    fn plans(&self, tolerance: &Tolerance) -> EdgePlans<'_> {
        plans_of(&self.part, tolerance)
    }

    /// The edges' chosen plans, and, where `coarse`, its circles in three chords; the other edges
    /// planned by their own curves.
    fn chosen(&self, coarse: bool, tolerance: &Tolerance) -> EdgePlans<'_> {
        let plans = self.edges.iter().map(|&(e, planned)| {
            let edge = self.part.edge_record(e).expect("the part has the edge");
            let (from, to) = edge.range();
            let params = match planned {
                Planned::Circle if coarse => {
                    equal_chords(from.0, to.0, 3, Error::estimated(TOLERANCE.chord))
                }
                Planned::Chords(n, error) => equal_chords(from.0, to.0, n, error),
                Planned::Own | Planned::Circle => edge.curve_local().plan((from, to), tolerance),
            };
            let plan = EdgePlan {
                tolerance: *tolerance,
                range: (from.0, to.0),
                params,
            };
            (e, Arc::new(plan))
        });
        EdgePlans::from_plans(&self.part, &self.members(), plans).expect("the part has its edges")
    }

    fn face(&self, i: usize) -> FaceKey {
        self.faces[i].0
    }

    fn edge(&self, i: usize) -> EdgeKey {
        self.edges[i].0
    }

    fn shape(&self, face: FaceKey) -> Option<Shape> {
        self.faces
            .iter()
            .find(|&&(f, _)| f == face)
            .and_then(|&(_, shape)| shape)
    }
}

/// The part's one owner, read with its pcurves.
fn scope_of(part: &Part) -> MeshScope<'_> {
    let owner = part.owners().next().expect("the part has an owner");
    MeshScope::of_owner(part, owner, UvSource::Pcurve).expect("the owner can be read")
}

/// The face's surface, placed in its owner's frame; `None` for a mesh face.
fn surface_of(
    part: &Part,
    face: FaceKey,
) -> Option<golf_core::geometry::PlacedOwnerRef<'_, Surface>> {
    let query = part.face(face).expect("the part has the face");
    let domain = query.domain().expect("the face has a domain");
    domain.parametric().map(|_| query.surface_local())
}

/// The point of `surface` at `uv`, in its owner's frame.
fn point_at(surface: golf_core::geometry::PlacedOwnerRef<'_, Surface>, uv: Point2) -> Point3 {
    surface.isometry * surface.geometry.point(golf_core::geometry::UVmm(uv))
}

/// The loops of the face's parametric domain.
fn loops_of(part: &Part, face: FaceKey) -> Vec<golf_core::geometry::DomainLoop> {
    let domain = part
        .face(face)
        .expect("the part has the face")
        .domain()
        .expect("the face has a domain");
    domain
        .parametric()
        .expect("the face is a surface face")
        .domain
        .loops()
        .to_vec()
}

/// The members of the part's one owner.
fn members_of(part: &Part) -> Members {
    let owner = part.owners().next().expect("the part has an owner");
    part.owner_members(owner)
        .expect("the owner's members can be read")
}

/// Every edge of the part's one owner planned by its own curve.
fn plans_of<'a>(part: &'a Part, tolerance: &Tolerance) -> EdgePlans<'a> {
    EdgePlans::plan_all(part, &members_of(part), tolerance)
        .expect("every edge can be planned")
        .plans
}

/// `chords` equal chords from `from` to `to`, with `error`.
fn equal_chords(from: f64, to: f64, chords: usize, error: Error) -> Toleranced<Vec<f64>> {
    let params = (0..=chords)
        .map(|k| from + (to - from) * k as f64 / chords as f64)
        .collect();
    Toleranced::new(params, error)
}

/// The records a fixture adds, by their places in its lists.
struct Build<'o> {
    batch: Batch<'o>,
    points: Vec<Point3>,
    vertices: Vec<BatchRef<golf_core::part::Vertex>>,
    edges: Vec<(BatchRef<golf_core::part::Edge>, Planned)>,
    faces: Vec<(BatchRef<golf_core::part::Face>, Option<Shape>)>,
}

impl Build<'_> {
    fn vertex(&mut self, p: Point3) -> usize {
        let v = self
            .batch
            .add_vertex(p, BASE_TOLERANCE)
            .expect("the tolerance is a length");
        self.points.push(p);
        self.vertices.push(v);
        self.vertices.len() - 1
    }

    fn edge(
        &mut self,
        curve: SpaceCurve,
        range: (f64, f64),
        ends: [usize; 2],
        planned: Planned,
    ) -> Result<usize, OperationError> {
        let e = self.batch.add_placed_edge(
            &curve,
            (Umm(range.0), Umm(range.1)),
            ends.map(|v| self.vertices[v]),
            BASE_TOLERANCE,
        )?;
        self.edges.push((e, planned));
        Ok(self.edges.len() - 1)
    }

    /// The straight edge between two vertices.
    fn line(&mut self, ends: [usize; 2], planned: Planned) -> Result<usize, OperationError> {
        let (a, b) = (self.points[ends[0]], self.points[ends[1]]);
        let (line, isometry) = Line::between(&a, &b).expect("the ends differ");
        let curve = SpaceCurve::free(
            Curve::Line(line),
            Rigid::new(isometry).expect("finite placement"),
        );
        self.edge(curve, (0., (b - a).length()), ends, planned)
    }

    /// The whole circle of `radius` about the vertical line through `centre`, anticlockwise from
    /// above, starting at angle `start` at `vertex`.
    fn circle(
        &mut self,
        centre: Point3,
        radius: f64,
        start: f64,
        vertex: usize,
        planned: Planned,
    ) -> Result<usize, OperationError> {
        let placement = Isometry3::from_parts(centre, Rotation3::from_rotation_z(start));
        let curve = SpaceCurve::free(
            Curve::Circle(Circle::full(radius).expect("the radius is positive")),
            Rigid::new(placement).expect("finite placement"),
        );
        self.edge(curve, (0., TAU * radius), [vertex; 2], planned)
    }

    /// A face on `shape`; each coedge is an edge's place and whether the loop runs against it.
    fn face(
        &mut self,
        shape: Shape,
        same_sense: bool,
        loops: &[&[(usize, bool)]],
    ) -> Result<usize, OperationError> {
        self.surface_face(Arc::new(shape.surface()), Some(shape), same_sense, loops)
    }

    fn surface_face(
        &mut self,
        surface: Arc<golf_core::geometry::Placed<Surface>>,
        shape: Option<Shape>,
        same_sense: bool,
        loops: &[&[(usize, bool)]],
    ) -> Result<usize, OperationError> {
        let loops = loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|&(e, reversed)| self.coedge(e, reversed, None))
                    .collect()
            })
            .collect();
        self.coedge_face(surface, shape, same_sense, loops)
    }

    /// A coedge along an edge, by its place, with the pcurve given where it has one.
    fn coedge(
        &self,
        edge: usize,
        reversed: bool,
        pcurve: Option<Pcurve>,
    ) -> Coedge<BatchRef<golf_core::part::Edge>> {
        Coedge::new(self.edges[edge].0, reversed).with_pcurve(pcurve.map(Arc::new))
    }

    fn coedge_face(
        &mut self,
        surface: Arc<golf_core::geometry::Placed<Surface>>,
        shape: Option<Shape>,
        same_sense: bool,
        loops: Vec<Vec<Coedge<BatchRef<golf_core::part::Edge>>>>,
    ) -> Result<usize, OperationError> {
        let f = self
            .batch
            .add_placed_face(&surface, same_sense, loops, BASE_TOLERANCE)?;
        self.faces.push((f, shape));
        Ok(self.faces.len() - 1)
    }
}

/// Whether a fixture's owner is a body, whose faces close, or a sheet.
#[derive(Clone, Copy)]
enum Owner {
    Body,
    Sheet,
}

/// The part of one owner whose records `add` adds.
fn build(owner: Owner, add: impl FnOnce(&mut Build<'_>) -> Result<(), OperationError>) -> Fixture {
    let mut operation = Operation::construction().expect("a part stream is available");
    let (edges, faces) = {
        let mut build = Build {
            batch: operation.batch().expect("the operation is editable"),
            points: Vec::new(),
            vertices: Vec::new(),
            edges: Vec::new(),
            faces: Vec::new(),
        };
        add(&mut build).expect("the fixture's records are valid");
        let contents = ShellInput::Faces(build.faces.iter().map(|&(f, _)| f).collect());
        let shell = build
            .batch
            .add_shell_contents(contents)
            .expect("the records make a shell");
        match owner {
            Owner::Body => build.batch.add_body(shell, Vec::new(), None).map(|_| ()),
            Owner::Sheet => build.batch.add_sheet(shell, None).map(|_| ()),
        }
        .expect("the shell makes an owner");
        let result = build
            .batch
            .materialize()
            .expect("the fixture has valid structure");
        let edges = build
            .edges
            .into_iter()
            .map(|(e, planned)| (result.edge(e).expect("the edge was added"), planned))
            .collect();
        let faces = build
            .faces
            .into_iter()
            .map(|(f, shape)| (result.face(f).expect("the face was added"), shape))
            .collect();
        (edges, faces)
    };
    let part = operation.commit().expect("the fixture accepts").0;
    Fixture { part, edges, faces }
}

/// The two circles round the z axis of radius `r` at z = 0 and `h`, starting at angle `start`,
/// each at a vertex of its own.
fn cylinder_circles(
    b: &mut Build<'_>,
    r: f64,
    h: f64,
    start: f64,
    planned: Planned,
) -> Result<[usize; 2], OperationError> {
    let mut circle = |z| {
        let v = b.vertex(Point3::new(r * start.cos(), r * start.sin(), z));
        b.circle(Point3::new(0., 0., z), r, start, v, planned)
    };
    Ok([circle(0.)?, circle(h)?])
}

/// A cylinder round the z axis of radius `r` from z = 0 to `h` on `side`, with a disc at each end.
/// Each circle starts at angle `start`. Its faces are the side, the bottom and the top; its edges
/// the bottom and top circles.
fn capped(side: Shape, h: f64, start: f64, planned: Planned) -> Fixture {
    let (Shape::Cylinder { r } | Shape::Turned { r, .. }) = side else {
        panic!("the side is a cylinder");
    };
    build(Owner::Body, |b| {
        let [bottom, top] = cylinder_circles(b, r, h, start, planned)?;
        b.face(side, true, &[&[(bottom, false)], &[(top, true)]])?;
        // The bottom faces down, against the plane's normal, so its loop runs clockwise.
        b.face(Shape::Plane { z: 0. }, false, &[&[(bottom, true)]])?;
        b.face(Shape::Plane { z: h }, true, &[&[(top, false)]])?;
        Ok(())
    })
}

/// A tube round the z axis from z = 0 to `h`, between radii `inner` and `outer`, with an annulus at
/// each end. Its faces are the outer wall, the inner wall, the bottom and the top; its edges the
/// outer circles, bottom and top, then the inner ones, which plan only three chords.
fn tube(inner: f64, outer: f64, h: f64) -> Fixture {
    build(Owner::Body, |b| {
        let [outer_bottom, outer_top] = cylinder_circles(b, outer, h, 0., Planned::Circle)?;
        let coarse = Planned::Chords(3, Error::estimated(TOLERANCE.chord));
        let [inner_bottom, inner_top] = cylinder_circles(b, inner, h, 0., coarse)?;
        b.face(
            Shape::Cylinder { r: outer },
            true,
            &[&[(outer_bottom, false)], &[(outer_top, true)]],
        )?;
        // The inner wall faces the axis, against the cylinder's normal.
        b.face(
            Shape::Cylinder { r: inner },
            false,
            &[&[(inner_bottom, true)], &[(inner_top, false)]],
        )?;
        b.face(
            Shape::Plane { z: 0. },
            false,
            &[&[(outer_bottom, true)], &[(inner_bottom, false)]],
        )?;
        b.face(
            Shape::Plane { z: h },
            true,
            &[&[(outer_top, false)], &[(inner_top, true)]],
        )?;
        Ok(())
    })
}

/// Which record of [`hemispheres`] is given a tolerance of [`LOOSE`].
#[derive(Clone, Copy)]
enum Loose {
    Vertex,
    Edge,
}

/// A sphere of radius `r`, as two faces meeting along its equator, each with a pole.
fn hemispheres(r: f64, loose: Option<Loose>) -> Fixture {
    build(Owner::Body, |b| {
        let v = b.vertex(Point3::new(r, 0., 0.));
        let equator = b.circle(Point3::ZERO, r, 0., v, Planned::Circle)?;
        match loose {
            Some(Loose::Vertex) => b.batch.set_vertex_tolerance(b.vertices[v], LOOSE, false)?,
            Some(Loose::Edge) => b
                .batch
                .set_edge_tolerance(b.edges[equator].0, LOOSE, false)?,
            None => {}
        }
        b.face(Shape::Sphere { r }, true, &[&[(equator, false)]])?;
        b.face(Shape::Sphere { r }, true, &[&[(equator, true)]])?;
        Ok(())
    })
}

/// A cone with its apex at height `height` above a disc of `radius` at z = 0.
fn capped_cone(radius: f64, height: f64) -> Fixture {
    build(Owner::Body, |b| {
        let v = b.vertex(Point3::new(radius, 0., 0.));
        let base = b.circle(Point3::ZERO, radius, 0., v, Planned::Circle)?;
        b.face(Shape::Cone { radius, height }, true, &[&[(base, false)]])?;
        b.face(Shape::Plane { z: 0. }, false, &[&[(base, true)]])?;
        Ok(())
    })
}

/// A cone cut in two halves by straight edges from its base to its apex, and its base.
fn split_cone(radius: f64, height: f64) -> Fixture {
    build(Owner::Body, |b| {
        let apex = b.vertex(Point3::new(0., 0., height));
        let ends = [0., PI].map(|angle: f64| {
            b.vertex(Point3::new(radius * angle.cos(), radius * angle.sin(), 0.))
        });
        let mut half = |start: f64, from: usize, to: usize| {
            let curve = SpaceCurve::free(
                Curve::Circle(Circle::new(radius, PI * radius).expect("a half circle")),
                Rigid::new(Isometry3::from_rotation(Rotation3::from_rotation_z(start)))
                    .expect("finite placement"),
            );
            b.edge(curve, (0., PI * radius), [from, to], Planned::Circle)
        };
        let near = half(0., ends[0], ends[1])?;
        let far = half(PI, ends[1], ends[0])?;
        let up = [
            b.line([ends[0], apex], Planned::Own)?,
            b.line([ends[1], apex], Planned::Own)?,
        ];
        let cone = Shape::Cone { radius, height };
        b.face(
            cone,
            true,
            &[&[(up[0], true), (near, false), (up[1], false)]],
        )?;
        b.face(
            cone,
            true,
            &[&[(up[1], true), (far, false), (up[0], false)]],
        )?;
        b.face(
            Shape::Plane { z: 0. },
            false,
            &[&[(far, true), (near, true)]],
        )?;
        Ok(())
    })
}

/// A whole torus, one face with no edges.
fn whole_torus(big: f64, small: f64) -> Fixture {
    build(Owner::Body, |b| {
        b.face(Shape::Torus { big, small }, true, &[])?;
        Ok(())
    })
}

/// The curve on `surface` whose pcurve is `ellipse`, and its span.
fn ellipse_on(
    surface: &Arc<golf_core::geometry::Placed<Surface>>,
    ellipse: Ellipse,
) -> (SpaceCurve, f64) {
    let span = ellipse.span();
    let curve = SpaceCurve::on_surface(
        surface.clone(),
        Pcurve::new(Curve::Ellipse(ellipse), Rigid::IDENTITY),
    )
    .expect("the depth is small");
    (curve, span)
}

/// A cylinder face between an arc of a circle at z = 0, planned as `chords` equal chords, and a
/// curve over it on the cylinder, no higher than `height`, which meets the circle at the arc's
/// ends: half an ellipse in the cylinder's parameters.
fn sliver(r: f64, turn: f64, height: f64, chords: usize) -> Fixture {
    build(Owner::Sheet, |b| {
        let end = |angle: f64| Point3::new(r * angle.cos(), r * angle.sin(), 0.);
        let ends = [b.vertex(end(-turn)), b.vertex(end(turn))];
        let arc = SpaceCurve::free(
            Curve::Circle(Circle::new(r, 2. * turn * r).expect("an arc")),
            Rigid::new(Isometry3::from_rotation(Rotation3::from_rotation_z(-turn)))
                .expect("finite placement"),
        );
        let sagitta = r * (1. - (turn / chords as f64).cos());
        let foot = b.edge(
            arc,
            (0., 2. * turn * r),
            ends,
            Planned::Chords(chords, Error::proven(sagitta)),
        )?;
        let side = Arc::new(Shape::Cylinder { r }.surface());
        let scale = (r * turn + height) / 2.;
        let (ring, span) = ellipse_on(
            &side,
            Ellipse::new(r * turn, height, 0., PI * scale).expect("half an ellipse"),
        );
        // As many equal chords of the half ellipse, each straying about this far from it.
        let stray = r * turn * (1. - (FRAC_PI_2 / chords as f64).cos());
        let over = b.edge(
            ring,
            (0., span),
            [ends[1], ends[0]],
            Planned::Chords(chords, Error::estimated(stray)),
        )?;
        b.surface_face(
            side,
            Some(Shape::Cylinder { r }),
            true,
            &[&[(foot, false), (over, false)]],
        )?;
        Ok(())
    })
}
