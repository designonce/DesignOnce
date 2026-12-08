/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The body-meshing part of the contract in src/mesh/CONTRACT.md, on hand-written sources.

use core::cell::RefCell;
use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::borrow::Cow;
use std::collections::HashSet;

use golf_core::mesh::CurveMap;
use golf_core::mesh::EdgePlans;
use golf_core::mesh::EdgeSource;
use golf_core::mesh::FaceSource;
use golf_core::mesh::Mesh;
use golf_core::mesh::MeshError;
use golf_core::mesh::MeshIssue;
use golf_core::mesh::MeshSource;
use golf_core::mesh::PointOrigin;
use golf_core::mesh::Provenance;
use golf_core::mesh::SourceCoedge;
use golf_core::mesh::SourceKind;
use golf_core::mesh::SurfaceMap;
use golf_core::mesh::Tolerance;
use golf_core::mesh::TriangulationError;
use golf_core::mesh::join_partial;
use golf_core::mesh::mesh;
use golf_core::mesh::mesh_face;
use golf_core::mesh::mesh_partial;
use golf_core::mesh::mesh_with_provenance;
use golf_core::mesh::stitch;
use golf_core::mesh::stitch_partial;
use golf_core::mesh::stitch_with_provenance;
use golf_spaces::Error;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Toleranced;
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
fn a_capped_cylinder_is_closed_and_within_the_chord() {
    let (r, h) = (2., 3.);
    let body = capped_cylinder(r, h);
    let mesh = meshed(&body);
    check(&body, &mesh, PI * r * r * h, TAU * r * (r + h));
}

#[test]
fn a_planned_point_in_a_gap_of_rounding_between_an_edge_s_pieces_is_meshed() {
    // Each circle starts at x = -r, so the side's cut at x = r splits the bottom one at t = π,
    // where its plan has a point. The bottom circle's two pieces leave a gap of 2e-13 about it.
    let (r, h, gap) = (2., 3., 1e-13);
    let circle = |z| Curve::Shifted {
        radius: r,
        centre: (0., 0.),
        z,
        start: PI,
        chords: 64,
    };
    let (half, side) = (PI * r, TAU * r);
    let body = Fake {
        vertices: vec![Point3::new(-r, 0., 0.), Point3::new(-r, 0., h)],
        edges: vec![
            (circle(0.), (0., TAU), [0; 2]),
            (circle(h), (0., TAU), [1; 2]),
        ],
        faces: vec![
            Face::Surface {
                surface: Surface::Cylinder { r },
                same_sense: true,
                loops: vec![vec![
                    along(0, 0., PI - gap, (half, 0.), Some(0)),
                    period((side, 0.)),
                    along(1, PI, 0., (side, h), None),
                    along(1, TAU, PI, (half, h), Some(1)),
                    period((0., h)),
                    along(0, PI + gap, TAU, (0., 0.), None),
                ]],
            },
            Face::Surface {
                surface: Surface::Plane { z: 0. },
                same_sense: false,
                loops: vec![vec![along(0, TAU, 0., (-r, 0.), Some(0))]],
            },
            Face::Surface {
                surface: Surface::Plane { z: h },
                same_sense: true,
                loops: vec![vec![along(1, 0., TAU, (-r, 0.), Some(1))]],
            },
        ],
    };
    let mesh = meshed(&body);
    check(&body, &mesh, PI * r * r * h, TAU * r * (r + h));
}

#[test]
fn two_hemispheres_share_their_equator_and_are_within_the_chord() {
    let r = 2.;
    let body = hemispheres(r);
    let mesh = meshed(&body);
    check(&body, &mesh, 4. / 3. * PI * r.powi(3), 4. * PI * r * r);
}

#[test]
fn a_whole_torus_with_no_edges_is_closed_and_within_the_chord() {
    let (big, small) = (5., 1.);
    let body = Fake {
        vertices: vec![],
        edges: vec![],
        faces: vec![Face::Surface {
            surface: Surface::Torus { big, small },
            same_sense: true,
            loops: vec![],
        }],
    };
    let mesh = meshed(&body);
    check(
        &body,
        &mesh,
        2. * PI * PI * big * small * small,
        4. * PI * PI * big * small,
    );
}

#[test]
fn a_capped_cone_meets_at_its_apex_and_is_within_the_chord() {
    let (radius, height) = (2., 3.);
    let body = capped_cone(radius, height);
    let mesh = meshed(&body);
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
    let mesh = meshed(&body);
    let slant = radius.hypot(height);
    check(
        &body,
        &mesh,
        PI * radius * radius * height / 3.,
        PI * radius * (radius + slant),
    );
}

#[test]
fn a_triangulated_face_is_passed_through_and_shares_the_body_vertices() {
    let body = cube_with_triangulated_top();
    let mesh = meshed(&body);
    check(&body, &mesh, 1., 6.);
    let top = mesh
        .triangles
        .iter()
        .filter(|t| t.face == 5)
        .collect::<Vec<_>>();
    assert_eq!(top.len(), 2);
    assert_eq!(mesh.positions.len(), 8);
}

#[test]
fn a_triangulated_face_with_a_corner_past_its_points_is_an_error() {
    let mut body = cube_with_triangulated_top();
    let Some(Face::Triangulated { triangles, .. }) = body.faces.last_mut() else {
        panic!("the cube's top is triangulated");
    };
    triangles[1][2] = 4;
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    assert_eq!(
        mesh(&body, &plans, BODY_TOLERANCE, &TOLERANCE).map(|_| ()),
        Err(MeshError::Triangulation {
            face: 5,
            reason: TriangulationError::Corner,
        })
    );
}

#[test]
fn a_face_that_fails_is_named_before_a_triangulated_face_with_a_corner_past_its_points() {
    // The bottom, turned against its loop, bounds nothing.
    let bottom_turned = || {
        let mut body = cube_with_triangulated_top();
        let Face::Surface { same_sense, .. } = &mut body.faces[0] else {
            panic!("the cube's bottom is a surface");
        };
        *same_sense = !*same_sense;
        body
    };
    let good = bottom_turned();
    let mut bad = bottom_turned();
    let Some(Face::Triangulated { triangles, .. }) = bad.faces.last_mut() else {
        panic!("the cube's top is triangulated");
    };
    triangles[1][2] = 4;
    let plans = EdgePlans::new(&good, &TOLERANCE).expect("every edge can be planned");
    let failure = mesh(&good, &plans, BODY_TOLERANCE, &TOLERANCE)
        .map(|_| ())
        .expect_err("the bottom bounds nothing");
    assert_eq!(
        mesh(&bad, &plans, BODY_TOLERANCE, &TOLERANCE).map(|_| ()),
        Err(failure)
    );
}

#[test]
fn a_face_left_with_no_triangles_is_listed_as_omitted() {
    let mut body = cube_with_triangulated_top();
    body.faces.push(Face::Triangulated {
        points: Vec::new(),
        triangles: Vec::new(),
    });
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let omitted = MeshError::Omitted { face: 6 };
    let partial =
        mesh_partial(&body, &plans, BODY_TOLERANCE, &TOLERANCE, false).expect("the cube meshes");
    assert_eq!(partial.failed, vec![(6, omitted.clone())]);
    assert_eq!(partial.whole(&body), Err(omitted.clone()));
    assert_eq!(
        mesh(&body, &plans, BODY_TOLERANCE, &TOLERANCE).map(|_| ()),
        Err(omitted)
    );
}

#[test]
fn a_face_of_no_width_its_retries_sample_more_finely_is_left_without_triangles() {
    // A flat face whose loop runs along one line and back: too few points to start from, so its
    // edges are sampled more finely and it is tried again, with points of its edges in its loop.
    let (a, b) = (Point3::new(0., 0., 0.), Point3::new(1., 0., 0.));
    let body = Fake {
        vertices: vec![a, b],
        edges: vec![
            (Curve::Line(a, b), (0., 1.), [0, 1]),
            (Curve::Line(b, a), (0., 1.), [1, 0]),
        ],
        faces: vec![Face::Surface {
            surface: Surface::Plane { z: 0. },
            same_sense: true,
            loops: vec![vec![
                along(0, 0., 1., (0., 0.), Some(0)),
                along(1, 0., 1., (1., 0.), Some(1)),
            ]],
        }],
    };
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let partial = mesh_partial(&body, &plans, BODY_TOLERANCE, &TOLERANCE, false)
        .expect("the face is left out");
    assert_eq!(partial.failed, Vec::new());
    assert_eq!(partial.left_out, HashSet::from([0]));
}

/// The curve y = x^0.1, whose curvature has no bound at its start.
struct Cusp;

impl CurveMap for Cusp {
    fn point(&self, t: f64) -> Point3 {
        Point3::new(t, t.powf(0.1), 0.)
    }
}

#[test]
fn a_sampled_plan_reports_the_most_its_chords_stray_at_the_samples() {
    // Halving the first chord six times leaves it straying far more than this.
    let fine = Tolerance {
        chord: 1e-6,
        ..TOLERANCE
    };
    let strays = |plan: &Toleranced<Vec<f64>>| {
        plan.value
            .windows(2)
            .flat_map(|w| {
                let (a, b) = (Cusp.point(w[0]), Cusp.point(w[1]));
                [0.25, 0.5, 0.75].map(|s| {
                    golf_core::mesh::distance_to_segment(Cusp.point(w[0] + (w[1] - w[0]) * s), a, b)
                })
            })
            .fold(0., f64::max)
    };
    let cusp = golf_core::mesh::sampled_plan(&Cusp, 0., 1., &fine);
    assert_eq!(cusp.error, Error::estimated(strays(&cusp)));
    // A chord of a circle within the tolerance at the samples reports the tolerance.
    let circle = Curve::Circle { radius: 2., z: 0. }.plan(0., TAU, &TOLERANCE);
    assert_eq!(circle.error, Error::estimated(TOLERANCE.chord));
}

#[test]
fn a_sampled_plan_of_an_empty_range_is_its_two_ends_with_no_error() {
    assert_eq!(
        golf_core::mesh::sampled_plan(&Cusp, 0.5, 0.5, &TOLERANCE),
        Toleranced::new(vec![0.5, 0.5], Error::ZERO)
    );
}

/// How far a sum of a few errors may be from its closed form.
const ROUNDING: f64 = 1e-12;

#[test]
fn a_face_s_error_adds_how_far_its_edges_are_from_its_surface() {
    // The top circle and its vertex lie 0.0001 outside the side, and on the top's plane.
    let (r, h, off) = (2., 3., 1e-4);
    let mut body = capped_cylinder(r, h);
    body.vertices[1] = Point3::new(r + off, 0., h);
    body.edges[1] = circle(r + off, h, 1);
    body.faces[2] = Face::Surface {
        surface: Surface::Plane { z: h },
        same_sense: true,
        loops: vec![vec![along(1, 0., TAU, (r + off, 0.), Some(1))]],
    };
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let face = |f| mesh_face(&body, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("it meshes");
    let merged = |extras: &[(usize, f64)]| match extras.is_empty() {
        true => 0.,
        false => BODY_TOLERANCE,
    };
    // Each face's error is estimated, as its boundary is measured only at its points.
    for (f, off) in [(0, off), (2, 0.)] {
        let mesh = face(f);
        let expected = TOLERANCE.chord + off + merged(mesh.extras());
        let error = mesh.error();
        assert!(
            (error.bound() - expected).abs() <= ROUNDING && !error.is_proven(),
            "face {f}: {error:?}"
        );
    }
    // The body's mesh gives the largest.
    let largest = (0..3)
        .map(|f| face(f).error())
        .fold(Error::ZERO, Error::max);
    let (.., error) = mesh(&body, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the body meshes");
    assert_eq!(error, largest);
}

#[test]
fn a_face_meshed_with_no_chord_limit_has_no_bound() {
    let body = capped_cylinder(2., 3.);
    let by_angle = Tolerance::new(0., 0.3);
    let plans = EdgePlans::new(&body, &by_angle).expect("every edge can be planned");
    let side = mesh_face(&body, 0, &plans, BODY_TOLERANCE, &by_angle).expect("the side meshes");
    assert_eq!(side.error(), Error::estimated(f64::INFINITY));
}

#[test]
fn sides_whose_chords_cannot_be_split_are_left_over_the_tolerance() {
    let body = coarse(capped_cylinder(2., 3.));
    // The side places only the ends of the circles' three chords, not their middles.
    let source = Placed {
        body: &body,
        face: 0,
        place: |uv, t| {
            let thirds = t / (TAU / 3.);
            ((thirds - thirds.round()).abs() <= ROUNDING).then_some(uv)
        },
    };
    let plans = EdgePlans::new(&source, &TOLERANCE).expect("every edge can be planned");
    let side = mesh_face(&source, 0, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the side meshes");
    // The circles' six chords stray half the radius from the side, and splits of the sides beside
    // them are refused, as they would fold a triangle or put a point on a corner: a count of every
    // side of the mesh over the tolerance, the six chords among them, gives 109.
    assert_eq!(
        (side.over_tolerance(), side.error()),
        (109, Error::estimated(f64::INFINITY))
    );
}

/// A cylinder face between an arc of a circle at z = 0, planned as `chords` equal chords, and a
/// curve over it on the cylinder, no higher than `height`, which meets the circle at the arc's
/// ends.
fn sliver(r: f64, turn: f64, height: f64, chords: usize) -> Fake {
    let end = |angle: f64| Point3::new(r * angle.cos(), r * angle.sin(), 0.);
    Fake {
        vertices: vec![end(-turn), end(turn)],
        edges: vec![
            (
                Curve::Shifted {
                    radius: r,
                    centre: (0., 0.),
                    z: 0.,
                    start: 0.,
                    chords,
                },
                (-turn, turn),
                [0, 1],
            ),
            (
                Curve::Ring {
                    radius: r,
                    turn,
                    height,
                },
                (0., PI),
                [1, 0],
            ),
        ],
        faces: vec![Face::Surface {
            surface: Surface::Cylinder { r },
            same_sense: true,
            loops: vec![vec![
                along(0, -turn, turn, (-turn * r, 0.), Some(0)),
                along(1, 0., PI, (turn * r, 0.), Some(1)),
            ]],
        }],
    }
}

#[test]
fn a_face_far_narrower_than_its_curves_bend_is_meshed_within_the_tolerance() {
    // Both curves are sampled a few millimetres apart, and the face is under a millionth of that
    // wide, so every triangle of it is a sliver in parameters. The facets along it are at a right
    // angle to the cylinder's normal until the long sides are flipped across the face and split.
    let tolerance = Tolerance::new(0.05, 0.3);
    for (turn, height, chords) in [(0.6, 6e-7, 5), (0.3, 1e-7, 9)] {
        let body = sliver(15., turn, height, chords);
        let plans = EdgePlans::new(&body, &tolerance).expect("every edge can be planned");
        let face =
            mesh_face(&body, 0, &plans, BODY_TOLERANCE, &tolerance).expect("the face meshes");
        assert_eq!(face.over_tolerance(), 0, "{height}");
        assert!(face.error().bound().is_finite(), "{:?}", face.error());
    }
}

#[test]
fn planning_an_edge_the_source_cannot_give_is_an_error() {
    let body = capped_cylinder(2., 3.);
    let all = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let top = EdgePlans::for_edges(&body, [1], &TOLERANCE).expect("edge 1 can be planned");
    assert_eq!((top.params(0), top.params(1)), (&[][..], all.params(1)));
    assert_eq!(
        EdgePlans::for_edges(&body, [1, 2], &TOLERANCE).map(|_| ()),
        Err(MeshError::Edge { edge: 2 })
    );
}

#[test]
fn a_face_meshed_alone_lists_the_points_it_added_on_its_edges() {
    let body = coarse(capped_cylinder(2., 3.));
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let extras = (0..3)
        .map(|f| {
            mesh_face(&body, f, &plans, BODY_TOLERANCE, &TOLERANCE)
                .expect("the face meshes alone")
                .extras()
                .len()
        })
        .collect::<Vec<_>>();
    // The side splits the circles' chords; the flat discs need nothing more on them.
    assert_eq!(extras, [90, 0, 0]);
}

#[test]
fn a_new_face_key_shares_the_completed_mesh_and_keeps_the_original_key() {
    let body = coarse(capped_cylinder(2., 3.));
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let original =
        mesh_face(&body, 0, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the side meshes");
    let changed = original.with_face(8);
    assert_eq!((original.face(), changed.face()), (0, 8));
    assert_eq!(original.extras().len(), 90);
    assert!(std::ptr::eq(original.extras(), changed.extras()));
}

#[test]
fn stitching_gives_the_discs_the_points_the_side_added() {
    let (r, h) = (2., 3.);
    let body = coarse(capped_cylinder(r, h));
    let mesh = meshed(&body);
    check(&body, &mesh, PI * r * r * h, TAU * r * (r + h));
}

#[test]
fn points_both_hemispheres_added_on_their_equator_are_merged() {
    let r = 2.;
    let body = coarse(hemispheres(r));
    let mesh = meshed(&body);
    check(&body, &mesh, 4. / 3. * PI * r.powi(3), 4. * PI * r * r);
}

#[test]
fn a_point_a_face_cannot_take_from_its_neighbour_is_an_error_naming_them() {
    let body = coarse(capped_cylinder(2., 3.));
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let faces = (0..3)
        .map(|f| mesh_face(&body, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes"))
        .collect::<Vec<_>>();
    let lost = Lost {
        body: &body,
        lost: 1,
    };
    assert_eq!(
        stitch(&lost, &plans, owned(faces), BODY_TOLERANCE, &TOLERANCE).map(|_| ()),
        Err(MeshError::Stitch {
            face: 1,
            edge: 0,
            reason: "the point has no place in the face's parameters",
        })
    );
}

#[test]
fn stitching_partially_leaves_out_each_point_a_face_cannot_take_and_lists_it() {
    let body = coarse(capped_cylinder(2., 3.));
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let faces = (0..3)
        .map(|f| mesh_face(&body, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes"))
        .collect::<Vec<_>>();
    // Face 1 adds no points of its own, so it lacks every point face 0 added on their edge 0.
    assert_eq!(faces[1].extras(), &[]);
    let mut added = faces[0]
        .extras()
        .iter()
        .filter(|&&(edge, _)| edge == 0)
        .map(|&(_, t)| t)
        .collect::<Vec<_>>();
    added.sort_by(f64::total_cmp);
    let lost = Lost {
        body: &body,
        lost: 1,
    };
    let (mesh, _, not_joined) = stitch_partial(
        &lost,
        &plans,
        owned(faces.clone()),
        BODY_TOLERANCE,
        &TOLERANCE,
        false,
    )
    .expect("the faces are joined as far as they can be");
    let mut left = not_joined
        .iter()
        .map(|n| (n.face, n.edge, n.reason))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    left.sort();
    assert_eq!(
        left,
        vec![(1, 0, "the point has no place in the face's parameters")]
    );
    let mut ts = not_joined.iter().map(|n| n.t).collect::<Vec<_>>();
    ts.sort_by(f64::total_cmp);
    assert_eq!(ts, added);
    // The strict stitch fails on the first of them.
    assert_eq!(
        stitch(&lost, &plans, owned(faces), BODY_TOLERANCE, &TOLERANCE).map(|_| ()),
        Err(not_joined[0].error())
    );
    let faces_meshed = mesh
        .triangles
        .iter()
        .map(|t| t.face)
        .collect::<HashSet<_>>();
    assert_eq!(faces_meshed, HashSet::from([0, 1, 2]));
}

#[test]
fn joining_keeps_the_first_stitching_and_faces_where_a_face_cannot_be_meshed_again() {
    // Face 1 cannot place its edges' points, so it cannot be meshed again with them.
    let body = coarse(capped_cylinder(2., 3.));
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let faces = (0..3)
        .map(|f| mesh_face(&body, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes"))
        .collect::<Vec<_>>();
    let lost = Lost {
        body: &body,
        lost: 1,
    };
    let stitched = stitch_partial(
        &lost,
        &plans,
        owned(faces.clone()),
        BODY_TOLERANCE,
        &TOLERANCE,
        true,
    )
    .expect("the faces are joined as far as they can be");
    let (joined, kept) = join_partial(
        &lost,
        &plans,
        owned(faces.clone()),
        BODY_TOLERANCE,
        &TOLERANCE,
        true,
    )
    .expect("the faces are joined as far as they can be");
    let extras = |faces: Vec<&golf_core::mesh::FaceMesh<usize, usize, usize>>| {
        faces
            .iter()
            .map(|f| f.extras().to_vec())
            .collect::<Vec<_>>()
    };
    assert_eq!(joined, stitched);
    assert_eq!(
        extras(kept.iter().map(|f| &**f).collect()),
        extras(faces.iter().collect())
    );
}

#[test]
fn stitching_partially_gives_the_stitched_mesh_where_every_point_is_taken() {
    let body = coarse(capped_cylinder(2., 3.));
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let faces = (0..3)
        .map(|f| mesh_face(&body, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes"))
        .collect::<Vec<_>>();
    let (mesh, provenance, not_joined) = stitch_partial(
        &body,
        &plans,
        owned(faces.clone()),
        BODY_TOLERANCE,
        &TOLERANCE,
        true,
    )
    .expect("the faces are joined");
    assert_eq!(not_joined, vec![]);
    assert_eq!(
        (mesh, provenance),
        stitch_with_provenance(&body, &plans, owned(faces), BODY_TOLERANCE, &TOLERANCE)
            .expect("the faces are joined")
    );
}

#[test]
fn meshing_partially_leaves_a_face_that_fails_without_triangles_and_lists_it() {
    let body = coarse(capped_cylinder(2., 3.));
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let lost = Lost {
        body: &body,
        lost: 1,
    };
    let error = mesh(&lost, &plans, BODY_TOLERANCE, &TOLERANCE)
        .map(|_| ())
        .expect_err("face 1 has no parameters for its edges' points");
    let partial = mesh_partial(&lost, &plans, BODY_TOLERANCE, &TOLERANCE, false)
        .expect("the other faces mesh");
    assert_eq!(partial.failed, vec![(1, error.clone())]);
    assert_eq!(partial.not_joined, vec![]);
    let faces_meshed = partial
        .mesh
        .triangles
        .iter()
        .map(|t| t.face)
        .collect::<HashSet<_>>();
    assert_eq!(faces_meshed, HashSet::from([0, 2]));
    assert_eq!(partial.whole(&lost), Err(error));
}

#[test]
fn meshing_partially_gives_the_whole_mesh_where_every_face_meshes() {
    let body = coarse(hemispheres(2.));
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let partial =
        mesh_partial(&body, &plans, BODY_TOLERANCE, &TOLERANCE, true).expect("the body meshes");
    assert_eq!(partial.failed, vec![]);
    assert_eq!(partial.not_joined, vec![]);
    let (mesh, provenance, over, error) =
        mesh_with_provenance(&body, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the body meshes");
    assert_eq!(
        (
            partial.mesh,
            partial.provenance,
            partial.over_tolerance,
            partial.error
        ),
        (mesh, provenance, over, error)
    );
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
        &meshed(&body),
        PI * ring * h,
        TAU * round * h + TAU * ring,
    );
}

#[test]
fn a_point_that_cannot_be_joined_to_its_chord_s_ends_inside_the_face_is_an_error() {
    let body = tube(2., 3., 1.);
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let faces = (0..4)
        .map(|f| mesh_face(&body, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes"))
        .collect::<Vec<_>>();
    // Stitched with its coedges placing points twice as far out, the bottom puts the points the
    // inner wall added on the hole's circle at radius 4, outside its outer circle.
    let strayed = Placed {
        body: &body,
        face: 2,
        place: |uv, _| Some(uv * 2.),
    };
    assert_eq!(
        stitch(&strayed, &plans, owned(faces), BODY_TOLERANCE, &TOLERANCE).map(|_| ()),
        Err(MeshError::Stitch {
            face: 2,
            edge: 2,
            reason: "the point cannot be joined to the chord's ends inside the face",
        })
    );
}

#[test]
fn two_runs_give_the_same_mesh() {
    let body = coarse(hemispheres(2.));
    let first = meshed(&body);
    let second = meshed(&body);
    assert_eq!(first, second);
}

#[test]
fn a_triangulated_side_takes_the_points_of_the_edge_along_it() {
    // A half disc between a straight edge and an arc, both from (-1, 0) to (1, 0), and a wall of
    // two triangles standing on the straight edge.
    let (a, b) = (Point3::new(-1., 0., 0.), Point3::new(1., 0., 0.));
    let up = Vector3::Z;
    let body = Fake {
        vertices: vec![a, b],
        edges: vec![
            (Curve::Divided(a, b, 4), (0., 1.), [0, 1]),
            (Curve::Coarse { radius: 1., z: 0. }, (0., PI), [1, 0]),
        ],
        faces: vec![
            Face::Surface {
                surface: Surface::Plane { z: 0. },
                same_sense: true,
                loops: vec![vec![
                    along(0, 0., 1., (-1., 0.), Some(0)),
                    along(1, 0., PI, (1., 0.), Some(1)),
                ]],
            },
            Face::Triangulated {
                points: vec![(a, Some(0)), (b, Some(1)), (b + up, None), (a + up, None)],
                triangles: vec![[1, 0, 3], [1, 3, 2]],
            },
        ],
    };
    let mesh = meshed(&body);
    let mut on_the_ground = mesh
        .triangles
        .iter()
        .filter(|t| t.face == 1)
        .flat_map(|t| t.vertices)
        .map(|v| mesh.positions[v as usize])
        .filter(|p| p.z == 0. && p.x.abs() < 1.)
        .map(|p| [p.x, p.y])
        .collect::<Vec<_>>();
    on_the_ground.sort_by(|p, q| p[0].total_cmp(&q[0]));
    on_the_ground.dedup();
    assert_eq!(on_the_ground, [[-0.5, 0.], [0., 0.], [0.5, 0.]]);
}

#[test]
fn a_face_whose_normal_turns_along_its_straight_edges_has_no_collapsed_triangles() {
    // The unit square of z = x y, bounded by four lines of it, each planned as one chord: along the
    // edges at x = 1 and y = 1 the normal turns by 45 degrees, more than the angle, though the
    // chords stray nothing from the surface.
    let c = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(x, y)| Point3::new(x, y, x * y));
    let body = Fake {
        vertices: c.to_vec(),
        edges: (0..4)
            .map(|k| {
                (
                    Curve::Divided(c[k], c[(k + 1) % 4], 1),
                    (0., 1.),
                    [k, (k + 1) % 4],
                )
            })
            .collect(),
        faces: vec![Face::Surface {
            surface: Surface::Twisted,
            same_sense: true,
            loops: vec![
                (0..4)
                    .map(|k| along(k, 0., 1., (c[k].x, c[k].y), Some(k)))
                    .collect(),
            ],
        }],
    };
    let tolerance = Tolerance::new(0.05, 0.3);
    let plans = EdgePlans::new(&body, &tolerance).expect("every edge can be planned");
    let (mesh, over, _) = mesh(&body, &plans, BODY_TOLERANCE, &tolerance).expect("the face meshes");
    assert_eq!(over, vec![]);
    assert_eq!(mesh.issues(false), vec![]);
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
    let body = capped_cylinder(2., 3.);
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    // The circles plan themselves from samples, within the tolerance at them.
    assert_eq!(plans.error(), Error::estimated(TOLERANCE.chord));
}

#[test]
fn a_face_is_proven_where_its_surface_bounds_it() {
    let mut body = capped_cylinder(2., 3.);
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let proven = |body: &Fake| {
        mesh_face(body, 2, &plans, BODY_TOLERANCE, &TOLERANCE)
            .expect("the top meshes")
            .is_proven()
    };
    assert!(proven(&body));
    let Face::Surface { surface, .. } = &mut body.faces[2] else {
        panic!("the top is on a surface");
    };
    *surface = Surface::Unbounded { z: 3. };
    assert!(!proven(&body));
}

#[test]
fn costly_bounds_are_asked_for_once_per_cell_of_a_power_of_two_grid() {
    let body = capped_cylinder(2., 3.);
    let costly = Costly {
        body: &body,
        asked: RefCell::new(Vec::new()),
    };
    let plans = EdgePlans::new(&costly, &TOLERANCE).expect("every edge can be planned");
    mesh_face(&costly, 0, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the side meshes");
    let asked = costly.asked.into_inner();
    let on_grid = |&(lo, hi): &(Point2, Point2)| {
        let size = hi - lo;
        let whole = |x: f64| x == x.round();
        (0..2).all(|i| size[i] == size[i].log2().round().exp2() && whole(lo[i] / size[i]))
    };
    let mut cells = asked
        .iter()
        .map(|(lo, hi)| [lo.x, lo.y, hi.x, hi.y].map(f64::to_bits))
        .collect::<Vec<_>>();
    cells.sort();
    cells.dedup();
    assert_eq!(
        (asked.is_empty(), asked.iter().all(on_grid), cells.len()),
        (false, true, asked.len())
    );
}

#[test]
fn corner_normals_are_the_surface_s_turned_where_the_face_runs_against_it() {
    let (r, h) = (2., 3.);
    let body = capped_cylinder(r, h);
    let mesh = meshed(&body);
    for t in &mesh.triangles {
        let corners = t.vertices.map(|v| mesh.positions[v as usize]);
        let expected = match t.face {
            0 => corners.map(|p| Vector3::new(p.x / r, p.y / r, 0.)),
            1 => [-Vector3::Z; 3],
            _ => [Vector3::Z; 3],
        };
        for (n, e) in t.normals.iter().zip(expected) {
            assert!((n - e).length() <= UNIT, "face {}: {n:?}", t.face);
        }
    }
}

#[test]
fn a_mesh_missing_a_face_is_not_accepted() {
    let body = capped_cylinder(2., 3.);
    let mut mesh = meshed(&body);
    mesh.triangles.retain(|t| t.face != 2);
    assert_eq!(
        golf_core::mesh::accept(&body, &mesh, &HashSet::new()),
        Err(MeshError::Omitted { face: 2 })
    );
}

#[test]
fn a_closed_mesh_with_a_triangle_taken_out_has_its_three_sides_used_once() {
    let body = capped_cylinder(2., 3.);
    let mut mesh = meshed(&body);
    assert_eq!(mesh.issues(true), vec![]);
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
    assert_eq!(mesh.issues(true), expected);
}

/// The faces as stitching takes them, each its own.
fn owned<T: Clone>(faces: Vec<T>) -> Vec<Cow<'static, T>> {
    faces.into_iter().map(Cow::Owned).collect()
}

#[test]
fn a_seam_used_twice_on_a_surface_with_no_period_is_split_on_its_own_side() {
    let (r, h) = (2., 3.);
    // The side places no point inside the coarse circles' chords, which leaves triangles beside
    // the seam that stray from the side, whose longest sides are along the seam, so it is split,
    // each time on both of its sides.
    let body = coarse(seamed_cylinder(r, h));
    let source = Placed {
        body: &body,
        face: 0,
        place: |uv, t| {
            let thirds = t / (TAU / 3.);
            let on_seam = t <= 1.;
            (on_seam || (thirds - thirds.round()).abs() <= ROUNDING).then_some(uv)
        },
    };
    let plans = EdgePlans::new(&source, &TOLERANCE).expect("every edge can be planned");
    let side = mesh_face(&source, 0, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the side meshes");
    let on_seam = side.extras().iter().filter(|&&(e, _)| e == 2).count();
    assert_eq!(on_seam, 3);
    check(
        &body,
        &meshed(&body),
        PI * r * r * h,
        TAU * r * h + 2. * PI * r * r,
    );
}

/// How far, in millimetres, the loose vertex or edge of [`Loose`] lets points merge.
const LOOSE: f64 = 0.5;

#[test]
fn a_sphere_cut_near_its_pole_has_no_side_over_the_tolerance() {
    // The cut passes 0.27 from the pole, where the sphere's parameters stretch: the straight line
    // in them between two points of the cut runs far from their chord.
    let (r, distance): (f64, f64) = (10., 9.8);
    let rim = Curve::Tilted {
        radius: (r * r - distance * distance).sqrt(),
        distance,
        tilt: 10f64.to_radians(),
    };
    let start = rim.point(0.);
    let (round, top, rim_v) = (TAU * r, PI * r / 2., r * (start.z / r).asin());
    let body = Fake {
        vertices: vec![start],
        edges: vec![(rim, (0., TAU), [0, 0])],
        faces: vec![Face::Surface {
            surface: Surface::Sphere { r },
            same_sense: true,
            loops: vec![vec![
                pole((0., -top)),
                period((round, -top)),
                along(0, TAU, 0., (round, rim_v), Some(0)),
                period((0., rim_v)),
            ]],
        }],
    };
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let face = mesh_face(&body, 0, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes");
    assert_eq!(face.over_tolerance(), 0);
}

#[test]
fn a_hole_touching_its_face_s_outline_far_nearer_than_the_chord_shares_its_point_there() {
    // The top of a capped cylinder is cut by a circle a hair smaller than its rim, inside it and
    // touching it at angle `touch`, between two points of the rim's plan and at a point of the
    // circle's: the gap between them is `2 * gap` at most, far less than their chords stray from
    // them.
    let (r, h, gap, chords, touch): (f64, f64, f64, usize, f64) = (2., 1., 1e-5, 40, 3.5);
    let hole = Curve::Shifted {
        radius: r - gap,
        centre: (gap * touch.cos(), gap * touch.sin()),
        z: h,
        start: touch - 3. * TAU / chords as f64,
        chords,
    };
    let start = hole.point(0.);
    let mut body = capped_cylinder(r, h);
    body.vertices.push(start);
    body.edges.push((hole, (0., TAU), [2, 2]));
    let at = (start.x, start.y);
    body.faces[2] = Face::Surface {
        surface: Surface::Plane { z: h },
        same_sense: true,
        loops: vec![
            vec![along(1, 0., TAU, (r, 0.), Some(1))],
            vec![along(2, TAU, 0., at, Some(2))],
        ],
    };
    body.faces.push(Face::Surface {
        surface: Surface::Plane { z: h },
        same_sense: true,
        loops: vec![vec![along(2, 0., TAU, at, Some(2))]],
    });
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let (mesh, over, error) =
        golf_core::mesh::mesh(&body, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the body meshes");
    assert_eq!(over, vec![]);
    // The ring's points where the circles touch are within `BODY_TOLERANCE` of each other.
    let expected = TOLERANCE.chord + BODY_TOLERANCE;
    assert!((error.bound() - expected).abs() <= ROUNDING, "{error:?}");
    check(&body, &mesh, PI * r * r * h, TAU * r * (r + h));
}

#[test]
fn two_holes_touching_at_a_point_of_both_plans_that_is_no_vertex_share_it() {
    // The top of a capped cylinder has two holes of radius a half, about (-0.5, 0) and (0.5, 0),
    // which touch at the origin. Each plans eight chords from a quarter turn before the origin,
    // so both have a point there, to rounding, and neither has a vertex there. A disc fills each.
    let (r, h): (f64, f64) = (2., 1.);
    let hole = |x: f64, start: f64| Curve::Shifted {
        radius: 0.5,
        centre: (x, 0.),
        z: h,
        start,
        chords: 8,
    };
    let holes = [hole(-0.5, -FRAC_PI_2), hole(0.5, FRAC_PI_2)];
    let mut body = capped_cylinder(r, h);
    let mut loops = vec![vec![along(1, 0., TAU, (r, 0.), Some(1))]];
    for hole in holes {
        let start = hole.point(0.);
        let (vertex, edge) = (body.vertices.len(), body.edges.len());
        body.vertices.push(start);
        body.edges.push((hole, (0., TAU), [vertex, vertex]));
        let at = (start.x, start.y);
        loops.push(vec![along(edge, TAU, 0., at, Some(vertex))]);
        body.faces.push(Face::Surface {
            surface: Surface::Plane { z: h },
            same_sense: true,
            loops: vec![vec![along(edge, 0., TAU, at, Some(vertex))]],
        });
    }
    body.faces[2] = Face::Surface {
        surface: Surface::Plane { z: h },
        same_sense: true,
        loops,
    };
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let (mesh, over, _) =
        golf_core::mesh::mesh(&body, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the body meshes");
    assert_eq!(over, vec![]);
    check(&body, &mesh, PI * r * r * h, TAU * r * (r + h));
}

#[test]
fn a_ring_too_thin_for_the_points_its_neighbour_adds_takes_them_once_meshed_again() {
    // The ring is narrower than the coarse circles' chords stray, and its circles are planned at
    // the same angles. The cylinder splits the inner circle's chords; the ring takes those points
    // only with points at the same angles on its outer circle.
    let (outer, inner, h): (f64, f64, f64) = (2.05, 2., 1.);
    let side = TAU * inner;
    let body = Fake {
        vertices: vec![
            Point3::new(outer, 0., 0.),
            Point3::new(inner, 0., 0.),
            Point3::new(inner, 0., h),
        ],
        edges: vec![
            (
                Curve::Coarse {
                    radius: outer,
                    z: 0.,
                },
                (0., TAU),
                [0, 0],
            ),
            (
                Curve::Coarse {
                    radius: inner,
                    z: 0.,
                },
                (0., TAU),
                [1, 1],
            ),
            circle(inner, h, 2),
        ],
        faces: vec![
            Face::Surface {
                surface: Surface::Plane { z: 0. },
                same_sense: true,
                loops: vec![
                    vec![along(0, 0., TAU, (outer, 0.), Some(0))],
                    vec![along(1, TAU, 0., (inner, 0.), Some(1))],
                ],
            },
            Face::Surface {
                surface: Surface::Cylinder { r: inner },
                same_sense: true,
                loops: vec![vec![
                    along(1, 0., TAU, (0., 0.), Some(1)),
                    period((side, 0.)),
                    along(2, TAU, 0., (side, h), Some(2)),
                    period((0., h)),
                ]],
            },
            Face::Surface {
                surface: Surface::Plane { z: h },
                same_sense: true,
                loops: vec![vec![along(2, 0., TAU, (inner, 0.), Some(2))]],
            },
        ],
    };
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let faces = (0..3)
        .map(|f| mesh_face(&body, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("it meshes"))
        .collect::<Vec<_>>();
    let (.., not_joined) = stitch_partial(
        &body,
        &plans,
        owned(faces.clone()),
        BODY_TOLERANCE,
        &TOLERANCE,
        false,
    )
    .expect("the faces stitch");
    let left_out = not_joined
        .iter()
        .map(|n| (n.face, n.edge))
        .collect::<Vec<_>>();
    assert_eq!(left_out, vec![(0, 1); 45]);
    let ((mesh, _, not_joined), joined) = join_partial(
        &body,
        &plans,
        owned(faces),
        BODY_TOLERANCE,
        &TOLERANCE,
        false,
    )
    .expect("the faces join");
    assert_eq!((not_joined.len(), mesh.issues(false)), (0, vec![]));
    // The ring's points on its outer circle are its own, as no other face uses it.
    let outer = joined[0].extras().iter().filter(|&&(edge, _)| edge == 0);
    assert_eq!(outer.count(), 51);
}

#[test]
fn a_loop_of_one_edge_reaching_more_than_half_a_period_from_its_start_stays_on_one_copy() {
    let (r, turn, height): (f64, f64, f64) = (2., 2., 1.);
    let start = Point3::new(r * turn.cos(), r * turn.sin(), 0.);
    let body = Fake {
        vertices: vec![start],
        edges: vec![(
            Curve::Ring {
                radius: r,
                turn,
                height,
            },
            (0., TAU),
            [0, 0],
        )],
        faces: vec![Face::Surface {
            surface: Surface::Cylinder { r },
            same_sense: true,
            loops: vec![vec![along(0, 0., TAU, (r * turn, 0.), Some(0))]],
        }],
    };
    let mesh = meshed(&body);
    // The patch is an ellipse of half-axes `r · turn` and `height` in the side's parameters,
    // which are lengths on it.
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

/// More than the length of [`Curve::Ring`]'s loop in the test above, in millimetres.
const RING_PERIMETER: f64 = 20.;

/// The number of points of the stitched mesh of `source`'s faces.
fn stitched_points(source: &Loose<'_>) -> usize {
    let plans = EdgePlans::new(source, &TOLERANCE).expect("every edge can be planned");
    let faces = source
        .faces()
        .into_iter()
        .map(|f| mesh_face(source, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes"))
        .collect::<Vec<_>>();
    stitch(source, &plans, owned(faces), BODY_TOLERANCE, &TOLERANCE)
        .expect("the faces stitch")
        .positions
        .len()
}

#[test]
fn points_on_an_edge_merge_within_its_own_tolerance_not_a_vertex_s() {
    let body = coarse(hemispheres(2.));
    let plain = Loose {
        body: &body,
        vertex: None,
        edge: None,
    };
    let points = stitched_points(&plain);
    let loose_vertex = Loose {
        vertex: Some((0, LOOSE)),
        ..plain
    };
    assert_eq!(stitched_points(&loose_vertex), points);
    let loose_edge = Loose {
        edge: Some((0, LOOSE)),
        ..plain
    };
    // Golden values of the stitched meshes: the loose edge merges 21 more points.
    assert_eq!((points, stitched_points(&loose_edge)), (1142, 1121));
}

/// How far from 1 the length of a mesh's normal may be.
const UNIT: f64 = 1e-12;

#[test]
fn every_normal_is_a_unit_vector_at_poles_and_apexes_too() {
    for body in [hemispheres(2.), capped_cone(2., 3.)] {
        let mesh = meshed(&body);
        let worst = mesh
            .triangles
            .iter()
            .flat_map(|t| t.normals)
            .map(|n| (n.length() - 1.).abs())
            .fold(0., f64::max);
        assert!(worst <= UNIT, "a normal is {worst} from unit length");
    }
}

type Origins = Provenance<usize, usize, usize>;

/// The body's mesh with its provenance, which is the mesh [`meshed`] gives.
fn meshed_with_provenance(body: &Fake) -> (Mesh<usize>, Origins) {
    let plans = EdgePlans::new(body, &TOLERANCE).expect("every edge can be planned");
    let (mesh, provenance, over, _) =
        mesh_with_provenance(body, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the body meshes");
    assert_eq!(over, vec![]);
    assert_eq!(mesh, meshed(body));
    (mesh, provenance)
}

/// How far a point of the mesh can be from its face's surface at its corner's parameters, or from
/// its edge's curve at its parameter: the mesher places edge points on the curve and the rest on
/// the surface.
const AT_PARAMETERS: f64 = 1e-6;

/// Checks the provenance contract; returns, for each face, its corners' parameters.
fn check_provenance(body: &Fake, mesh: &Mesh<usize>, provenance: &Origins) -> Vec<Vec<Point2>> {
    assert_eq!(provenance.origins.len(), mesh.positions.len());
    assert_eq!(provenance.corner_uvs.len(), mesh.triangles.len());
    let mut by_face = vec![Vec::new(); body.faces.len()];
    // Each point's parameters in each face that uses it, as bits.
    let mut seen: std::collections::HashMap<(u32, usize), Vec<[u64; 2]>> = Default::default();
    for (t, uv) in mesh.triangles.iter().zip(&provenance.corner_uvs) {
        let Face::Surface { surface, .. } = &body.faces[t.face] else {
            assert_eq!(
                *uv, None,
                "a triangulated face's triangle has no parameters"
            );
            continue;
        };
        let uv = uv.expect("a triangle of a surface face has its corners' parameters");
        for (&v, q) in t.vertices.iter().zip(uv) {
            let p = mesh.positions[v as usize];
            let off = (surface.point(q) - p).length();
            assert!(
                off <= AT_PARAMETERS,
                "a corner is {off} from its surface at its parameters"
            );
            by_face[t.face].push(q);
            seen.entry((v, t.face))
                .or_default()
                .push([q.x.to_bits(), q.y.to_bits()]);
            match provenance.origins[v as usize] {
                PointOrigin::Vertex(vertex) => assert_eq!(p, body.vertices[vertex]),
                PointOrigin::Edge { edge, t } => {
                    let off = (body.edges[edge].0.point(t) - p).length();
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
fn shared_edge_points(mesh: &Mesh<usize>, provenance: &Origins) -> Vec<(u32, usize, f64)> {
    let mut faces: std::collections::HashMap<u32, std::collections::BTreeSet<usize>> =
        Default::default();
    for t in &mesh.triangles {
        for &v in &t.vertices {
            faces.entry(v).or_default().insert(t.face);
        }
    }
    let mut shared = faces
        .into_iter()
        .filter(|(_, f)| f.len() >= 2)
        .filter_map(|(v, _)| match provenance.origins[v as usize] {
            PointOrigin::Edge { edge, t } => Some((v, edge, t)),
            _ => None,
        })
        .collect::<Vec<_>>();
    shared.sort_by_key(|a| a.0);
    shared
}

/// How far a face's parameters reach along `axis`.
fn reach(uvs: &[Point2], axis: usize) -> f64 {
    let (lo, hi) = uvs.iter().fold((f64::MAX, f64::MIN), |(lo, hi), q| {
        (lo.min(q[axis]), hi.max(q[axis]))
    });
    hi - lo
}

#[test]
fn stitching_with_provenance_gives_the_mesh_stitching_gives() {
    let body = capped_cylinder(2., 3.);
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let faces = |body: &Fake| {
        (0..body.faces.len())
            .map(|f| match &body.faces[f] {
                Face::Surface { .. } => {
                    mesh_face(body, f, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the face meshes")
                }
                Face::Triangulated { .. } => unreachable!("the cylinder has no triangulated face"),
            })
            .map(Cow::Owned)
            .collect::<Vec<_>>()
    };
    let plain =
        stitch(&body, &plans, faces(&body), BODY_TOLERANCE, &TOLERANCE).expect("the faces stitch");
    let (with, provenance) =
        stitch_with_provenance(&body, &plans, faces(&body), BODY_TOLERANCE, &TOLERANCE)
            .expect("the faces stitch");
    assert_eq!(plain, with);
    assert_eq!(provenance.origins.len(), with.positions.len());
}

#[test]
fn a_cone_s_dropped_triangles_have_two_corners_at_its_apex_and_a_parameter_area() {
    let (radius, height) = (2., 3.);
    for body in [capped_cone(radius, height), split_cone(radius, height)] {
        let (mesh, provenance) = meshed_with_provenance(&body);
        let apex = Point3::new(0., 0., height);
        assert!(!provenance.dropped.is_empty());
        for d in &provenance.dropped {
            assert!(matches!(body.faces[d.face], Face::Surface { .. }));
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
            assert_eq!(twice, apex);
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
    let (_, provenance) = meshed_with_provenance(&capped_cylinder(2., 3.));
    assert_eq!(provenance.dropped, vec![]);
}

#[test]
fn a_cylinder_s_corners_have_parameters_in_one_period_window_and_its_seam_points_edge_parameters() {
    let (r, h) = (2., 3.);
    let body = capped_cylinder(r, h);
    let (mesh, provenance) = meshed_with_provenance(&body);
    let by_face = check_provenance(&body, &mesh, &provenance);
    let side = TAU * r;
    assert!(
        reach(&by_face[0], 0) <= side * (1. + ON_BOUNDARY),
        "the side leaves its period window"
    );
    let xs = by_face[0].iter().map(|q| q.x).collect::<Vec<_>>();
    let (lo, hi) = (
        xs.iter().copied().fold(f64::MAX, f64::min),
        xs.iter().copied().fold(f64::MIN, f64::max),
    );
    assert!(
        lo >= -ON_BOUNDARY && hi <= side + ON_BOUNDARY,
        "the side reaches {lo} to {hi} of {side}"
    );
    // The seam's points are on the side's two cut edges' circles at both ends of the window: the
    // vertices at the circles' starts, or planned points of the circles at parameter 0 or TAU.
    let at_start = |q: &Point2| q.x.abs() <= ON_BOUNDARY;
    let at_end = |q: &Point2| (q.x - side).abs() <= ON_BOUNDARY;
    let mut seam_points = 0;
    for (t, uv) in mesh.triangles.iter().zip(&provenance.corner_uvs) {
        if t.face != 0 {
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
            if t.face == 0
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
    assert!(shared.iter().any(|&(_, e, _)| e == 0) && shared.iter().any(|&(_, e, _)| e == 1));
}

/// Steps in a period of a periodic axis.
const STEPS: f64 = 1_099_511_627_776.;

/// How far from a whole number of steps a corner parameter can be, in steps: the rounding of its
/// f64 product and of its window shift.
const STEP_RESIDUAL: f64 = 1. / 256.;

/// Checks that every corner parameter on a periodic axis is a whole number of steps, and returns
/// the number of points of a face with copies that differ by exactly one period.
fn check_steps(body: &Fake, mesh: &Mesh<usize>, provenance: &Origins) -> usize {
    let mut places: std::collections::HashMap<(u32, usize, usize), Vec<i64>> = Default::default();
    for (t, uv) in mesh.triangles.iter().zip(&provenance.corner_uvs) {
        let Face::Surface { surface, .. } = &body.faces[t.face] else {
            continue;
        };
        let uv = uv.expect("a triangle of a surface face has its corners' parameters");
        for (axis, period) in surface.periods().into_iter().enumerate() {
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
    let body = capped_cylinder(2., 3.);
    let (mesh, provenance) = meshed_with_provenance(&body);
    assert!(check_steps(&body, &mesh, &provenance) > 0);
}

#[test]
fn a_cone_s_corners_are_whole_steps_and_a_seam_point_is_one_period_apart() {
    let body = capped_cone(2., 3.);
    let (mesh, provenance) = meshed_with_provenance(&body);
    assert!(check_steps(&body, &mesh, &provenance) > 0);
}

#[test]
fn a_torus_s_corners_are_whole_steps_on_both_axes() {
    let body = Fake {
        vertices: vec![],
        edges: vec![],
        faces: vec![Face::Surface {
            surface: Surface::Torus { big: 5., small: 1. },
            same_sense: true,
            loops: vec![],
        }],
    };
    let (mesh, provenance) = meshed_with_provenance(&body);
    check_steps(&body, &mesh, &provenance);
}

/// The most that a corner of `face` on an edge is, in the face's parameters, past its distance
/// bound from its coedge's pcurve at the point's `t`. The bound is the larger distance between
/// the pcurve's ends and the coedge's covertices.
fn pcurve_excess(body: &Fake, face: usize, mesh: &Mesh<usize>, provenance: &Origins) -> f64 {
    let Face::Surface { loops, .. } = &body.faces[face] else {
        panic!("the face is a surface face");
    };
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
            let (l, i) = loops
                .iter()
                .enumerate()
                .find_map(|(l, c)| {
                    c.iter()
                        .position(
                            |c| matches!(c.kind, SourceKind::Edge { edge: e, .. } if e == edge),
                        )
                        .map(|i| (l, i))
                })
                .expect("the face's loop uses the edge");
            let SourceKind::Edge { from, to, .. } = loops[l][i].kind else {
                unreachable!("found as an edge coedge");
            };
            let ring = &loops[l];
            let (start, end) = (ring[i].start, ring[(i + 1) % ring.len()].start);
            let pcurve = |t: f64, near: Point2| {
                body.coedge_uv(face, l, i, t, near)
                    .expect("the edge has a pcurve")
            };
            let bound = (pcurve(from, start) - start)
                .length()
                .max((pcurve(to, end) - end).length());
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
    let body = capped_cylinder(2., 3.);
    let (mesh, provenance) = meshed_with_provenance(&body);
    let excess = pcurve_excess(&body, 0, &mesh, &provenance);
    assert!(
        excess <= PCURVE_ROUNDING,
        "a corner is {excess} past the bound"
    );
}

#[test]
fn a_cone_s_boundary_corners_are_within_the_covertex_gap_of_the_pcurve() {
    let body = capped_cone(2., 3.);
    let (mesh, provenance) = meshed_with_provenance(&body);
    let excess = pcurve_excess(&body, 0, &mesh, &provenance);
    assert!(
        excess <= PCURVE_ROUNDING,
        "a corner is {excess} past the bound"
    );
}

#[test]
fn a_cone_s_corners_have_parameters_and_its_apex_is_a_pole_or_a_vertex() {
    let (radius, height) = (2., 3.);
    let body = capped_cone(radius, height);
    let (mesh, provenance) = meshed_with_provenance(&body);
    check_provenance(&body, &mesh, &provenance);
    check_windows(&body, &mesh, &provenance);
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
    let (mesh, provenance) = meshed_with_provenance(&body);
    let by_face = check_provenance(&body, &mesh, &provenance);
    // The annulus at z = 0 is face 2: its parameters reach the outer circle and not beyond it.
    assert!(reach(&by_face[2], 0) <= 2. * outer * (1. + ON_BOUNDARY));
    assert!(
        by_face[2]
            .iter()
            .any(|q| (q.x.hypot(q.y) - inner).abs() <= ON_BOUNDARY)
    );
    assert!(
        by_face[2]
            .iter()
            .any(|q| (q.x.hypot(q.y) - outer).abs() <= ON_BOUNDARY)
    );
    // The hole's circles are shared by the annulus and the inner wall, whose circle planned three
    // chords, so the edge's points shared by two faces keep one edge and parameter.
    let shared = shared_edge_points(&mesh, &provenance);
    for edge in [2, 3] {
        assert!(
            shared.iter().any(|&(_, e, _)| e == edge),
            "no point shared on edge {edge}"
        );
    }
}

#[test]
fn a_sphere_s_poles_are_poles_and_the_equator_is_shared_by_both_hemispheres() {
    let body = hemispheres(2.);
    let (mesh, provenance) = meshed_with_provenance(&body);
    check_provenance(&body, &mesh, &provenance);
    let poles = provenance
        .origins
        .iter()
        .filter(|o| **o == PointOrigin::Pole)
        .count();
    assert_eq!(poles, 2);
    // Every point of the equator's circle, edge 0, is in both hemispheres, and no other edge's
    // point is.
    let equator = provenance
        .origins
        .iter()
        .enumerate()
        .filter(|(_, o)| matches!(o, PointOrigin::Edge { edge: 0, .. }))
        .map(|(v, _)| v as u32)
        .collect::<Vec<_>>();
    let shared = shared_edge_points(&mesh, &provenance)
        .into_iter()
        .map(|(v, e, _)| (v, e))
        .collect::<Vec<_>>();
    assert!(!equator.is_empty(), "the equator has no points");
    assert_eq!(shared, equator.iter().map(|&v| (v, 0)).collect::<Vec<_>>());
}

/// How far a parameter can be from a period's end, or a point from the apex, and still be there:
/// rounding in the surface's parameters.
const ON_BOUNDARY: f64 = 1e-9;

/// Checks that each triangle of a surface face has its corners' middle in the window of one period
/// that starts at the least coedge start of the face's loops, or at zero where it has none, on each
/// periodic axis.
fn check_windows(body: &Fake, mesh: &Mesh<usize>, provenance: &Origins) {
    for (t, uv) in mesh.triangles.iter().zip(&provenance.corner_uvs) {
        let Face::Surface { surface, loops, .. } = &body.faces[t.face] else {
            continue;
        };
        let uv = uv.expect("a triangle of a surface face has its corners' parameters");
        let middle = (uv[0] + uv[1] + uv[2]) / 3.;
        for (axis, period) in surface.periods().into_iter().enumerate() {
            let Some(period) = period else {
                continue;
            };
            let start = loops
                .iter()
                .flatten()
                .map(|c| c.start[axis])
                .reduce(f64::min)
                .unwrap_or(0.);
            assert!(
                middle[axis] >= start - ON_BOUNDARY && middle[axis] < start + period + ON_BOUNDARY,
                "a triangle's middle {} is outside [{start}, {})",
                middle[axis],
                start + period
            );
        }
    }
}

/// [`capped_cylinder`] with its side's loop starting `turns` periods along: the coedge starts are
/// not zero, and the side's parameters are those of the first, shifted.
fn shifted_cylinder(r: f64, h: f64, turns: f64) -> Fake {
    let mut body = capped_cylinder(r, h);
    let shift = turns * TAU * r;
    let Face::Surface { loops, .. } = &mut body.faces[0] else {
        unreachable!("the side is a surface face");
    };
    for coedge in loops.iter_mut().flatten() {
        coedge.start.x += shift;
    }
    body
}

#[test]
fn every_triangle_of_a_cylinder_and_a_cone_has_its_middle_in_the_window_of_one_period() {
    for body in [
        capped_cylinder(2., 3.),
        shifted_cylinder(2., 3., 1.),
        shifted_cylinder(2., 3., -2.),
        capped_cone(2., 3.),
    ] {
        let (mesh, provenance) = meshed_with_provenance(&body);
        check_windows(&body, &mesh, &provenance);
    }
}

#[test]
fn a_shifted_cylinder_s_windows_start_at_its_least_coedge_start() {
    let (r, h) = (2., 3.);
    let side = TAU * r;
    for turns in [1., -2.] {
        let body = shifted_cylinder(r, h, turns);
        let (mesh, provenance) = meshed_with_provenance(&body);
        let by_face = check_provenance(&body, &mesh, &provenance);
        let xs = by_face[0].iter().map(|q| q.x).collect::<Vec<_>>();
        let start = turns * side;
        assert!(
            xs.iter()
                .all(|&x| x >= start - ON_BOUNDARY && x <= start + side + ON_BOUNDARY)
        );
        assert!(xs.iter().any(|&x| (x - start).abs() <= ON_BOUNDARY));
        assert!(xs.iter().any(|&x| (x - start - side).abs() <= ON_BOUNDARY));
    }
}

#[test]
fn a_whole_torus_with_no_loops_has_windows_from_zero_on_both_axes() {
    let (big, small) = (5., 1.);
    let body = Fake {
        vertices: vec![],
        edges: vec![],
        faces: vec![Face::Surface {
            surface: Surface::Torus { big, small },
            same_sense: true,
            loops: vec![],
        }],
    };
    let (mesh, provenance) = meshed_with_provenance(&body);
    check_provenance(&body, &mesh, &provenance);
    check_windows(&body, &mesh, &provenance);
    let by_face = check_provenance(&body, &mesh, &provenance);
    assert!(
        by_face[0]
            .iter()
            .all(|q| q.x >= -TAU * big && q.y >= -TAU * small)
    );
}
#[test]
fn points_a_face_added_on_an_edge_are_one_edge_point_for_both_faces() {
    // The circle plans three chords, so each hemisphere adds extra points on it, and the points
    // both add are merged into one.
    let body = coarse(hemispheres(2.));
    let (mesh, provenance) = meshed_with_provenance(&body);
    check_provenance(&body, &mesh, &provenance);
    let shared = shared_edge_points(&mesh, &provenance);
    let plans = EdgePlans::new(&body, &TOLERANCE).expect("every edge can be planned");
    let planned = plans.params(0);
    assert!(
        shared.iter().any(|&(_, _, t)| !planned.contains(&t)),
        "no extra point is shared"
    );
}

#[test]
fn a_triangulated_face_s_triangles_have_no_parameters_and_its_vertices_are_vertices() {
    let body = cube_with_triangulated_top();
    let (mesh, provenance) = meshed_with_provenance(&body);
    check_provenance(&body, &mesh, &provenance);
    assert!(
        provenance
            .origins
            .iter()
            .all(|o| matches!(o, PointOrigin::Vertex(_)))
    );
    assert_eq!(
        provenance.corner_uvs.iter().filter(|u| u.is_none()).count(),
        mesh.triangles.iter().filter(|t| t.face != 0).count()
    );
}

/// How many steps along each side of a triangle the grid of points checked inside it takes.
const GRID: usize = 8;

/// The body's mesh, with no face left over the tolerance.
fn meshed(body: &Fake) -> Mesh<usize> {
    let plans = EdgePlans::new(body, &TOLERANCE).expect("every edge can be planned");
    let (mesh, over, _) = mesh(body, &plans, BODY_TOLERANCE, &TOLERANCE).expect("the body meshes");
    assert_eq!(over, vec![]);
    mesh
}

/// Checks the contract: the mesh is closed and faces outwards; every corner is on its face's
/// surface; a grid of points over every triangle is within the chord tolerance of it, to
/// [`IN_SPACE`]; and the volume is within the chord tolerance times the area of the body's.
fn check(body: &Fake, mesh: &Mesh<usize>, volume: f64, area: f64) {
    assert_eq!(mesh.open_edges(), Vec::<[u32; 2]>::new());
    assert_eq!(mesh.issues(true), vec![]);
    let mut furthest = 0f64;
    for t in &mesh.triangles {
        let Face::Surface { surface, .. } = &body.faces[t.face] else {
            continue;
        };
        let [a, b, c] = t.vertices.map(|v| mesh.positions[v as usize]);
        for p in [a, b, c] {
            assert!(
                surface.distance(p) <= 1e-9,
                "a corner is off its surface by {}",
                surface.distance(p)
            );
        }
        for i in 0..=GRID {
            for j in 0..=GRID - i {
                let (x, y) = (i as f64 / GRID as f64, j as f64 / GRID as f64);
                let p = a + (b - a) * x + (c - a) * y;
                furthest = furthest.max(surface.distance(p));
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

// The fakes: analytic curves and surfaces with exact inverses, and bodies made of them.

#[derive(Clone, Copy, Debug)]
enum Curve {
    Line(Point3, Point3),
    /// A line that plans `n` equal chords.
    Divided(Point3, Point3, usize),
    /// Round the z axis at height `z`, by angle.
    Circle {
        radius: f64,
        z: f64,
    },
    /// A circle that plans only three chords, far coarser than the tolerance.
    Coarse {
        radius: f64,
        z: f64,
    },
    /// Round the vertical line through `centre` at height `z`, by angle from `start`; it plans
    /// `chords` equal chords.
    Shifted {
        radius: f64,
        centre: (f64, f64),
        z: f64,
        start: f64,
        chords: usize,
    },
    /// On the cylinder of `radius` about the z axis: at angle `turn` times the cosine of `t`, and
    /// height `height` times its sine.
    Ring {
        radius: f64,
        turn: f64,
        height: f64,
    },
    /// A circle of `radius` round the axis turned from z towards x by `tilt`, `distance` from the
    /// origin, starting on the side towards x.
    Tilted {
        radius: f64,
        distance: f64,
        tilt: f64,
    },
}

impl CurveMap for Curve {
    fn point(&self, t: f64) -> Point3 {
        match *self {
            Curve::Line(a, b) | Curve::Divided(a, b, _) => a + (b - a) * t,
            Curve::Circle { radius, z } | Curve::Coarse { radius, z } => {
                Point3::new(radius * t.cos(), radius * t.sin(), z)
            }
            Curve::Shifted {
                radius,
                centre,
                z,
                start,
                ..
            } => Point3::new(
                centre.0 + radius * (start + t).cos(),
                centre.1 + radius * (start + t).sin(),
                z,
            ),
            Curve::Ring {
                radius,
                turn,
                height,
            } => {
                let angle = turn * t.cos();
                Point3::new(radius * angle.cos(), radius * angle.sin(), height * t.sin())
            }
            Curve::Tilted {
                radius,
                distance,
                tilt,
            } => {
                let (sin, cos) = tilt.sin_cos();
                let (across, up) = (radius * t.cos(), radius * t.sin());
                Point3::new(
                    distance * sin + across * cos,
                    up,
                    distance * cos - across * sin,
                )
            }
        }
    }

    fn plan(&self, from: f64, to: f64, tolerance: &Tolerance) -> Toleranced<Vec<f64>> {
        match self {
            Curve::Coarse { .. } => Toleranced::new(
                (0..=3)
                    .map(|k| from + (to - from) * k as f64 / 3.)
                    .collect(),
                Error::estimated(tolerance.chord),
            ),
            &Curve::Divided(.., n) => Toleranced::new(
                (0..=n)
                    .map(|k| from + (to - from) * k as f64 / n as f64)
                    .collect(),
                Error::proven(0.),
            ),
            &Curve::Shifted { radius, chords, .. } => Toleranced::new(
                (0..=chords)
                    .map(|k| from + (to - from) * k as f64 / chords as f64)
                    .collect(),
                Error::proven(radius * (1. - ((to - from) / chords as f64 / 2.).cos())),
            ),
            curve => golf_core::mesh::sampled_plan(curve, from, to, tolerance),
        }
    }
}

/// The body with its circles planning only three chords.
fn coarse(mut body: Fake) -> Fake {
    for (curve, ..) in &mut body.edges {
        if let Curve::Circle { radius, z } = *curve {
            *curve = Curve::Coarse { radius, z };
        }
    }
    body
}

/// Surfaces with parameters in millimetres along each direction.
#[derive(Clone, Copy, Debug)]
enum Surface {
    /// The plane at height `z`, with parameters x and y.
    Plane {
        z: f64,
    },
    Cylinder {
        r: f64,
    },
    /// Longitude and latitude.
    Sphere {
        r: f64,
    },
    /// Apex at height `height` above the origin, base of `radius` at z = 0; v is the distance from
    /// the apex.
    Cone {
        radius: f64,
        height: f64,
    },
    Torus {
        big: f64,
        small: f64,
    },
    /// A cylinder that closes round on itself but gives no period, as a clamped B-spline does.
    Closed {
        r: f64,
    },
    /// The plane at height `z`, giving no bounds on its second derivatives.
    Unbounded {
        z: f64,
    },
    /// The hyperbolic paraboloid `z = x y`, with parameters x and y: its normal turns along the
    /// lines of constant x and of constant y on it.
    Twisted,
}

impl Surface {
    /// The parameters of `p`, a point on the surface, nearest `near` by whole periods.
    fn uv(&self, p: Point3, near: Point2) -> Point2 {
        let turn = |angle: f64, scale: f64, near: f64| {
            let period = TAU * scale;
            let u = angle * scale;
            u + period * ((near - u) / period).round()
        };
        let angle = p.y.atan2(p.x);
        match *self {
            Surface::Plane { .. } | Surface::Unbounded { .. } | Surface::Twisted => {
                Point2::new(p.x, p.y)
            }
            Surface::Cylinder { r } | Surface::Closed { r } => {
                Point2::new(turn(angle, r, near.x), p.z)
            }
            Surface::Sphere { r } => {
                Point2::new(turn(angle, r, near.x), r * (p.z / r).clamp(-1., 1.).asin())
            }
            Surface::Cone { radius, height } => {
                let slant = radius.hypot(height);
                Point2::new(turn(angle, radius, near.x), (height - p.z) / height * slant)
            }
            Surface::Torus { big, small } => {
                let phi = p.z.atan2(p.x.hypot(p.y) - big);
                Point2::new(turn(angle, big, near.x), turn(phi, small, near.y))
            }
        }
    }

    /// The distance from `p` to the surface, unbounded.
    fn distance(&self, p: Point3) -> f64 {
        let across = p.x.hypot(p.y);
        match *self {
            Surface::Plane { z } | Surface::Unbounded { z } => (p.z - z).abs(),
            Surface::Twisted => (p.z - p.x * p.y).abs() / (1. + p.x * p.x + p.y * p.y).sqrt(),
            Surface::Cylinder { r } | Surface::Closed { r } => (across - r).abs(),
            Surface::Sphere { r } => (p.length() - r).abs(),
            Surface::Cone { radius, height } => {
                (height * across + radius * (p.z - height)).abs() / radius.hypot(height)
            }
            Surface::Torus { big, small } => ((across - big).hypot(p.z) - small).abs(),
        }
    }
}

impl SurfaceMap for Surface {
    fn point(&self, uv: Point2) -> Point3 {
        match *self {
            Surface::Plane { z } | Surface::Unbounded { z } => Point3::new(uv.x, uv.y, z),
            Surface::Twisted => Point3::new(uv.x, uv.y, uv.x * uv.y),
            Surface::Cylinder { r } | Surface::Closed { r } => {
                let theta = uv.x / r;
                Point3::new(r * theta.cos(), r * theta.sin(), uv.y)
            }
            Surface::Sphere { r } => {
                let (theta, phi) = (uv.x / r, uv.y / r);
                Vector3::new(phi.cos() * theta.cos(), phi.cos() * theta.sin(), phi.sin()) * r
            }
            Surface::Cone { radius, height } => {
                let (theta, s) = (uv.x / radius, uv.y / radius.hypot(height));
                Point3::new(
                    s * radius * theta.cos(),
                    s * radius * theta.sin(),
                    height * (1. - s),
                )
            }
            Surface::Torus { big, small } => {
                let (theta, phi) = (uv.x / big, uv.y / small);
                let ring = big + small * phi.cos();
                Point3::new(ring * theta.cos(), ring * theta.sin(), small * phi.sin())
            }
        }
    }

    fn normal(&self, uv: Point2) -> Option<Vector3> {
        match *self {
            Surface::Plane { .. } | Surface::Unbounded { .. } => Some(Vector3::Z),
            Surface::Twisted => Some(Vector3::new(-uv.y, -uv.x, 1.).normalize()),
            Surface::Cylinder { r } | Surface::Closed { r } => {
                let theta = uv.x / r;
                Some(Vector3::new(theta.cos(), theta.sin(), 0.))
            }
            Surface::Sphere { r } => Some(self.point(uv) / r),
            Surface::Cone { radius, height } => {
                let theta = uv.x / radius;
                (uv.y > 0.).then(|| {
                    Vector3::new(height * theta.cos(), height * theta.sin(), radius)
                        / radius.hypot(height)
                })
            }
            Surface::Torus { big, small } => {
                let (theta, phi) = (uv.x / big, uv.y / small);
                Some(Vector3::new(
                    phi.cos() * theta.cos(),
                    phi.cos() * theta.sin(),
                    phi.sin(),
                ))
            }
        }
    }

    fn periods(&self) -> [Option<f64>; 2] {
        match *self {
            Surface::Plane { .. }
            | Surface::Unbounded { .. }
            | Surface::Closed { .. }
            | Surface::Twisted => [None, None],
            Surface::Cylinder { r } | Surface::Sphere { r } => [Some(TAU * r), None],
            Surface::Cone { radius, .. } => [Some(TAU * radius), None],
            Surface::Torus { big, small } => [Some(TAU * big), Some(TAU * small)],
        }
    }

    fn second_bounds(&self, _lo: Point2, hi: Point2) -> Option<Toleranced<[f64; 3]>> {
        let bounds = match *self {
            Surface::Unbounded { .. } => return None,
            Surface::Plane { .. } => [0.; 3],
            Surface::Twisted => [0., 1., 0.],
            Surface::Cylinder { r } | Surface::Closed { r } => [1. / r, 0., 0.],
            Surface::Sphere { r } => [1. / r; 3],
            Surface::Cone { radius, height } => {
                let slant = radius.hypot(height);
                [hi.y.max(0.) / (slant * radius), 1. / slant, 0.]
            }
            Surface::Torus { big, small } => [(big + small) / (big * big), 1. / big, 1. / small],
        };
        Some(Toleranced::new(bounds, Error::proven(0.)))
    }
}

enum Face {
    Surface {
        surface: Surface,
        same_sense: bool,
        loops: Vec<Vec<SourceCoedge<usize, usize>>>,
    },
    Triangulated {
        points: Vec<(Point3, Option<usize>)>,
        triangles: Vec<[u32; 3]>,
    },
}

struct Fake {
    vertices: Vec<Point3>,
    /// Each edge's curve, range, and vertices at the start and end of the range.
    edges: Vec<(Curve, (f64, f64), [usize; 2])>,
    faces: Vec<Face>,
}

impl MeshSource for Fake {
    type Vertex = usize;
    type Edge = usize;
    type Face = usize;
    type Curve<'a> = Curve;
    type Surface<'a> = Surface;

    fn vertices(&self) -> Vec<(usize, Point3)> {
        self.vertices.iter().copied().enumerate().collect()
    }

    fn edges(&self) -> Vec<usize> {
        (0..self.edges.len()).collect()
    }

    fn edge(&self, edge: usize) -> Option<EdgeSource<Curve, usize>> {
        let &(curve, range, ends) = self.edges.get(edge)?;
        Some(EdgeSource { curve, range, ends })
    }

    fn faces(&self) -> Vec<usize> {
        (0..self.faces.len()).collect()
    }

    fn face(&self, face: usize) -> FaceSource<Surface, usize, usize> {
        match &self.faces[face] {
            Face::Surface {
                surface,
                same_sense,
                loops,
            } => FaceSource::Surface {
                surface: *surface,
                same_sense: *same_sense,
                loops: loops.clone(),
            },
            Face::Triangulated { points, triangles } => FaceSource::Triangulated {
                points: points.clone(),
                triangles: triangles.clone(),
            },
        }
    }

    fn coedge_uv(&self, face: usize, l: usize, i: usize, t: f64, near: Point2) -> Option<Point2> {
        let Face::Surface { surface, loops, .. } = &self.faces[face] else {
            return None;
        };
        let SourceKind::Edge { edge, .. } = loops[l][i].kind else {
            return None;
        };
        Some(surface.uv(self.edges[edge].0.point(t), near))
    }
}

/// `body` with one vertex's and one edge's own tolerances given.
#[derive(Clone, Copy)]
struct Loose<'a> {
    body: &'a Fake,
    vertex: Option<(usize, f64)>,
    edge: Option<(usize, f64)>,
}

impl MeshSource for Loose<'_> {
    type Vertex = usize;
    type Edge = usize;
    type Face = usize;
    type Curve<'a>
        = Curve
    where
        Self: 'a;
    type Surface<'a>
        = Surface
    where
        Self: 'a;

    fn vertices(&self) -> Vec<(usize, Point3)> {
        self.body.vertices()
    }

    fn edges(&self) -> Vec<usize> {
        self.body.edges()
    }

    fn vertex_tolerance(&self, vertex: usize) -> f64 {
        self.vertex
            .filter(|&(v, _)| v == vertex)
            .map_or(0., |(_, t)| t)
    }

    fn edge_tolerance(&self, edge: usize) -> f64 {
        self.edge.filter(|&(e, _)| e == edge).map_or(0., |(_, t)| t)
    }

    fn edge(&self, edge: usize) -> Option<EdgeSource<Curve, usize>> {
        self.body.edge(edge)
    }

    fn faces(&self) -> Vec<usize> {
        self.body.faces()
    }

    fn face(&self, face: usize) -> FaceSource<Surface, usize, usize> {
        self.body.face(face)
    }

    fn coedge_uv(&self, face: usize, l: usize, i: usize, t: f64, near: Point2) -> Option<Point2> {
        self.body.coedge_uv(face, l, i, t, near)
    }
}

/// `body` with the points of face `face` above `v = fence` outside it.
struct Fenced<'a> {
    body: &'a Fake,
    face: usize,
    fence: f64,
}

impl MeshSource for Fenced<'_> {
    type Vertex = usize;
    type Edge = usize;
    type Face = usize;
    type Curve<'a>
        = Curve
    where
        Self: 'a;
    type Surface<'a>
        = Surface
    where
        Self: 'a;

    fn vertices(&self) -> Vec<(usize, Point3)> {
        self.body.vertices()
    }

    fn edges(&self) -> Vec<usize> {
        self.body.edges()
    }

    fn edge(&self, edge: usize) -> Option<EdgeSource<Curve, usize>> {
        self.body.edge(edge)
    }

    fn faces(&self) -> Vec<usize> {
        self.body.faces()
    }

    fn face(&self, face: usize) -> FaceSource<Surface, usize, usize> {
        self.body.face(face)
    }

    fn inside(&self, face: usize, uv: Point2) -> bool {
        face != self.face || uv.y <= self.fence
    }

    fn coedge_uv(&self, face: usize, l: usize, i: usize, t: f64, near: Point2) -> Option<Point2> {
        self.body.coedge_uv(face, l, i, t, near)
    }
}

/// The heights of the points refinement adds inside face 0 of `source`'s mesh with sides no longer
/// than 0.5, lowest first.
fn heights_added<S: MeshSource<Vertex = usize, Edge = usize, Face = usize>>(
    source: &S,
) -> Vec<f64> {
    let limited = Tolerance {
        max_length: 0.5,
        ..TOLERANCE
    };
    let plans = EdgePlans::new(source, &limited).expect("every edge can be planned");
    let (mesh, provenance, ..) =
        mesh_with_provenance(source, &plans, BODY_TOLERANCE, &limited).expect("the body meshes");
    let mut heights = mesh
        .positions
        .iter()
        .zip(&provenance.origins)
        .filter(|(_, o)| **o == PointOrigin::Interior { face: 0 })
        .map(|(p, _)| p.z)
        .collect::<Vec<_>>();
    heights.sort_by(f64::total_cmp);
    heights
}

#[test]
fn refinement_adds_no_point_a_face_does_not_hold() {
    let h = 3.;
    let body = capped_cylinder(1., h);
    let fenced = Fenced {
        body: &body,
        face: 0,
        fence: h / 2.,
    };
    let (all, held) = (heights_added(&body), heights_added(&fenced));
    let above = |heights: &[f64]| heights.iter().filter(|&&z| z > h / 2.).count();
    // Without the fence, refinement adds points above it.
    assert_eq!(above(&all), 146);
    assert_eq!(above(&held), 0);
}

/// `body` with surfaces whose bounds are costly, recording each box they are asked about.
struct Costly<'a> {
    body: &'a Fake,
    asked: RefCell<Vec<(Point2, Point2)>>,
}

/// One of [`Costly`]'s surfaces.
struct CostlySurface<'a> {
    surface: Surface,
    asked: &'a RefCell<Vec<(Point2, Point2)>>,
}

impl SurfaceMap for CostlySurface<'_> {
    fn point(&self, uv: Point2) -> Point3 {
        self.surface.point(uv)
    }

    fn normal(&self, uv: Point2) -> Option<Vector3> {
        self.surface.normal(uv)
    }

    fn periods(&self) -> [Option<f64>; 2] {
        self.surface.periods()
    }

    fn second_bounds(&self, lo: Point2, hi: Point2) -> Option<Toleranced<[f64; 3]>> {
        self.asked.borrow_mut().push((lo, hi));
        self.surface.second_bounds(lo, hi)
    }

    fn costly_bounds(&self) -> bool {
        true
    }
}

impl MeshSource for Costly<'_> {
    type Vertex = usize;
    type Edge = usize;
    type Face = usize;
    type Curve<'a>
        = Curve
    where
        Self: 'a;
    type Surface<'a>
        = CostlySurface<'a>
    where
        Self: 'a;

    fn vertices(&self) -> Vec<(usize, Point3)> {
        self.body.vertices()
    }

    fn edges(&self) -> Vec<usize> {
        self.body.edges()
    }

    fn edge(&self, edge: usize) -> Option<EdgeSource<Curve, usize>> {
        self.body.edge(edge)
    }

    fn faces(&self) -> Vec<usize> {
        self.body.faces()
    }

    fn face(&self, face: usize) -> FaceSource<CostlySurface<'_>, usize, usize> {
        match self.body.face(face) {
            FaceSource::Surface {
                surface,
                same_sense,
                loops,
            } => FaceSource::Surface {
                surface: CostlySurface {
                    surface,
                    asked: &self.asked,
                },
                same_sense,
                loops,
            },
            FaceSource::Triangulated { points, triangles } => {
                FaceSource::Triangulated { points, triangles }
            }
        }
    }

    fn coedge_uv(&self, face: usize, l: usize, i: usize, t: f64, near: Point2) -> Option<Point2> {
        self.body.coedge_uv(face, l, i, t, near)
    }
}

/// `body` with face `lost`'s coedges giving no parameters, as a face would whose pcurves cannot
/// place a point its neighbour added.
struct Lost<'a> {
    body: &'a Fake,
    lost: usize,
}

impl MeshSource for Lost<'_> {
    type Vertex = usize;
    type Edge = usize;
    type Face = usize;
    type Curve<'a>
        = Curve
    where
        Self: 'a;
    type Surface<'a>
        = Surface
    where
        Self: 'a;

    fn vertices(&self) -> Vec<(usize, Point3)> {
        self.body.vertices()
    }

    fn edges(&self) -> Vec<usize> {
        self.body.edges()
    }

    fn edge(&self, edge: usize) -> Option<EdgeSource<Curve, usize>> {
        self.body.edge(edge)
    }

    fn faces(&self) -> Vec<usize> {
        self.body.faces()
    }

    fn face(&self, face: usize) -> FaceSource<Surface, usize, usize> {
        self.body.face(face)
    }

    fn coedge_uv(&self, face: usize, l: usize, i: usize, t: f64, near: Point2) -> Option<Point2> {
        match face == self.lost {
            true => None,
            false => self.body.coedge_uv(face, l, i, t, near),
        }
    }
}

/// `body` with face `face`'s coedges placing the point at `t` where `place` puts the body's
/// parameters there, as a face would whose pcurves stray from its edges.
struct Placed<'a> {
    body: &'a Fake,
    face: usize,
    place: fn(Point2, f64) -> Option<Point2>,
}

impl MeshSource for Placed<'_> {
    type Vertex = usize;
    type Edge = usize;
    type Face = usize;
    type Curve<'a>
        = Curve
    where
        Self: 'a;
    type Surface<'a>
        = Surface
    where
        Self: 'a;

    fn vertices(&self) -> Vec<(usize, Point3)> {
        self.body.vertices()
    }

    fn edges(&self) -> Vec<usize> {
        self.body.edges()
    }

    fn edge(&self, edge: usize) -> Option<EdgeSource<Curve, usize>> {
        self.body.edge(edge)
    }

    fn faces(&self) -> Vec<usize> {
        self.body.faces()
    }

    fn face(&self, face: usize) -> FaceSource<Surface, usize, usize> {
        self.body.face(face)
    }

    fn coedge_uv(&self, face: usize, l: usize, i: usize, t: f64, near: Point2) -> Option<Point2> {
        let uv = self.body.coedge_uv(face, l, i, t, near)?;
        match face == self.face {
            true => (self.place)(uv, t),
            false => Some(uv),
        }
    }
}

fn along(
    edge: usize,
    from: f64,
    to: f64,
    start: (f64, f64),
    vertex: Option<usize>,
) -> SourceCoedge<usize, usize> {
    SourceCoedge {
        kind: SourceKind::Edge { edge, from, to },
        start: Point2::new(start.0, start.1),
        start_vertex: vertex,
    }
}

fn period(start: (f64, f64)) -> SourceCoedge<usize, usize> {
    SourceCoedge {
        kind: SourceKind::Period { axis: 0 },
        start: Point2::new(start.0, start.1),
        start_vertex: None,
    }
}

fn pole(start: (f64, f64)) -> SourceCoedge<usize, usize> {
    SourceCoedge {
        kind: SourceKind::Pole { axis: 1 },
        start: Point2::new(start.0, start.1),
        start_vertex: None,
    }
}

/// A full circle of `radius` at height `z`, starting and ending at `vertex`.
fn circle(radius: f64, z: f64, vertex: usize) -> (Curve, (f64, f64), [usize; 2]) {
    (Curve::Circle { radius, z }, (0., TAU), [vertex; 2])
}

/// [`capped_cylinder`] on a [`Surface::Closed`], its side cut along a seam edge from the bottom
/// circle's start to the top's, which the side uses twice.
fn seamed_cylinder(r: f64, h: f64) -> Fake {
    let side = TAU * r;
    let mut body = capped_cylinder(r, h);
    body.edges.push((
        Curve::Line(Point3::new(r, 0., 0.), Point3::new(r, 0., h)),
        (0., 1.),
        [0, 1],
    ));
    body.faces[0] = Face::Surface {
        surface: Surface::Closed { r },
        same_sense: true,
        loops: vec![vec![
            along(0, 0., TAU, (0., 0.), Some(0)),
            along(2, 0., 1., (side, 0.), Some(0)),
            along(1, TAU, 0., (side, h), Some(1)),
            along(2, 1., 0., (0., h), Some(1)),
        ]],
    };
    body
}

/// A cylinder round the z axis from z = 0 to `h`, with a disc at each end. Each circle starts at
/// x = r, where the side's parameters are cut.
fn capped_cylinder(r: f64, h: f64) -> Fake {
    let side = TAU * r;
    Fake {
        vertices: vec![Point3::new(r, 0., 0.), Point3::new(r, 0., h)],
        edges: vec![circle(r, 0., 0), circle(r, h, 1)],
        faces: vec![
            Face::Surface {
                surface: Surface::Cylinder { r },
                same_sense: true,
                loops: vec![vec![
                    along(0, 0., TAU, (0., 0.), Some(0)),
                    period((side, 0.)),
                    along(1, TAU, 0., (side, h), Some(1)),
                    period((0., h)),
                ]],
            },
            // The bottom faces down, against the plane's normal, so its loop runs clockwise.
            Face::Surface {
                surface: Surface::Plane { z: 0. },
                same_sense: false,
                loops: vec![vec![along(0, TAU, 0., (r, 0.), Some(0))]],
            },
            Face::Surface {
                surface: Surface::Plane { z: h },
                same_sense: true,
                loops: vec![vec![along(1, 0., TAU, (r, 0.), Some(1))]],
            },
        ],
    }
}

/// A tube round the z axis from z = 0 to `h`, between radii `inner` and `outer`, with an annulus at
/// each end. Each circle starts at its x axis crossing, where the walls' parameters are cut; the
/// inner circles plan only three chords.
fn tube(inner: f64, outer: f64, h: f64) -> Fake {
    let (round_out, round_in) = (TAU * outer, TAU * inner);
    let hole = |z, vertex| (Curve::Coarse { radius: inner, z }, (0., TAU), [vertex; 2]);
    Fake {
        vertices: vec![
            Point3::new(outer, 0., 0.),
            Point3::new(outer, 0., h),
            Point3::new(inner, 0., 0.),
            Point3::new(inner, 0., h),
        ],
        edges: vec![
            circle(outer, 0., 0),
            circle(outer, h, 1),
            hole(0., 2),
            hole(h, 3),
        ],
        faces: vec![
            Face::Surface {
                surface: Surface::Cylinder { r: outer },
                same_sense: true,
                loops: vec![vec![
                    along(0, 0., TAU, (0., 0.), Some(0)),
                    period((round_out, 0.)),
                    along(1, TAU, 0., (round_out, h), Some(1)),
                    period((0., h)),
                ]],
            },
            // The inner wall faces the axis, against the cylinder's normal, so its loop runs
            // clockwise.
            Face::Surface {
                surface: Surface::Cylinder { r: inner },
                same_sense: false,
                loops: vec![vec![
                    period((0., 0.)),
                    along(3, 0., TAU, (0., h), Some(3)),
                    period((round_in, h)),
                    along(2, TAU, 0., (round_in, 0.), Some(2)),
                ]],
            },
            Face::Surface {
                surface: Surface::Plane { z: 0. },
                same_sense: false,
                loops: vec![
                    vec![along(0, TAU, 0., (outer, 0.), Some(0))],
                    vec![along(2, 0., TAU, (inner, 0.), Some(2))],
                ],
            },
            Face::Surface {
                surface: Surface::Plane { z: h },
                same_sense: true,
                loops: vec![
                    vec![along(1, 0., TAU, (outer, 0.), Some(1))],
                    vec![along(3, TAU, 0., (inner, 0.), Some(3))],
                ],
            },
        ],
    }
}

/// A sphere of radius `r`, as two faces meeting along its equator, each with a pole.
fn hemispheres(r: f64) -> Fake {
    let (round, top) = (TAU * r, PI * r / 2.);
    Fake {
        vertices: vec![Point3::new(r, 0., 0.)],
        edges: vec![circle(r, 0., 0)],
        faces: vec![
            Face::Surface {
                surface: Surface::Sphere { r },
                same_sense: true,
                loops: vec![vec![
                    along(0, 0., TAU, (0., 0.), Some(0)),
                    period((round, 0.)),
                    pole((round, top)),
                    period((0., top)),
                ]],
            },
            Face::Surface {
                surface: Surface::Sphere { r },
                same_sense: true,
                loops: vec![vec![
                    pole((0., -top)),
                    period((round, -top)),
                    along(0, TAU, 0., (round, 0.), Some(0)),
                    period((0., 0.)),
                ]],
            },
        ],
    }
}

/// A cone with its apex at height `height` above a disc of `radius` at z = 0.
fn capped_cone(radius: f64, height: f64) -> Fake {
    let (round, slant) = (TAU * radius, radius.hypot(height));
    Fake {
        vertices: vec![Point3::new(radius, 0., 0.)],
        edges: vec![circle(radius, 0., 0)],
        faces: vec![
            // Its parameters' normal points in, so its loop runs clockwise: up the cut, round the
            // base, down the cut, back round the apex.
            Face::Surface {
                surface: Surface::Cone { radius, height },
                same_sense: false,
                loops: vec![vec![
                    period((0., 0.)),
                    along(0, 0., TAU, (0., slant), Some(0)),
                    period((round, slant)),
                    pole((round, 0.)),
                ]],
            },
            Face::Surface {
                surface: Surface::Plane { z: 0. },
                same_sense: false,
                loops: vec![vec![along(0, TAU, 0., (radius, 0.), Some(0))]],
            },
        ],
    }
}

/// A cone cut in two halves by straight edges from its base to its apex, and its base.
fn split_cone(radius: f64, height: f64) -> Fake {
    let slant = radius.hypot(height);
    let half = PI * radius;
    let apex = Point3::new(0., 0., height);
    let (b0, b1) = (Point3::new(radius, 0., 0.), Point3::new(-radius, 0., 0.));
    Fake {
        vertices: vec![apex, b0, b1],
        edges: vec![
            (Curve::Circle { radius, z: 0. }, (0., PI), [1, 2]),
            (Curve::Circle { radius, z: 0. }, (PI, TAU), [2, 1]),
            (Curve::Line(b0, apex), (0., 1.), [1, 0]),
            (Curve::Line(b1, apex), (0., 1.), [2, 0]),
        ],
        faces: vec![
            Face::Surface {
                surface: Surface::Cone { radius, height },
                same_sense: false,
                loops: vec![vec![
                    along(2, 1., 0., (0., 0.), Some(0)),
                    along(0, 0., PI, (0., slant), Some(1)),
                    along(3, 0., 1., (half, slant), Some(2)),
                    pole((half, 0.)),
                ]],
            },
            Face::Surface {
                surface: Surface::Cone { radius, height },
                same_sense: false,
                loops: vec![vec![
                    along(3, 1., 0., (half, 0.), Some(0)),
                    along(1, PI, TAU, (half, slant), Some(2)),
                    along(2, 0., 1., (2. * half, slant), Some(1)),
                    pole((2. * half, 0.)),
                ]],
            },
            Face::Surface {
                surface: Surface::Plane { z: 0. },
                same_sense: false,
                loops: vec![vec![
                    along(1, TAU, PI, (radius, 0.), Some(1)),
                    along(0, PI, 0., (-radius, 0.), Some(2)),
                ]],
            },
        ],
    }
}

/// The unit cube, with its top given as two triangles.
fn cube_with_triangulated_top() -> Fake {
    let corner = |i: usize| Point3::new((i & 1) as f64, ((i >> 1) & 1) as f64, (i >> 2) as f64);
    let vertices = (0..8).map(corner).collect::<Vec<_>>();
    // Edges of the bottom (z = 0) and top (z = 1) squares, counter-clockwise from above, and the
    // four uprights.
    let square = [0, 1, 3, 2];
    let mut edges = Vec::new();
    for level in [0, 4] {
        for k in 0..4 {
            let (a, b) = (square[k] + level, square[(k + 1) % 4] + level);
            edges.push((Curve::Line(vertices[a], vertices[b]), (0., 1.), [a, b]));
        }
    }
    for &a in &square {
        edges.push((
            Curve::Line(vertices[a], vertices[a + 4]),
            (0., 1.),
            [a, a + 4],
        ));
    }
    let xy = |v: usize| (vertices[v].x, vertices[v].y);
    // The bottom faces down: clockwise from above, each edge reversed.
    let bottom = (0..4)
        .rev()
        .map(|k| {
            along(
                k,
                1.,
                0.,
                xy(square[(k + 1) % 4]),
                Some(square[(k + 1) % 4]),
            )
        })
        .collect();
    // The fake planes only lie at constant z, so the sides are given as triangles too.
    let mut faces = vec![Face::Surface {
        surface: Surface::Plane { z: 0. },
        same_sense: false,
        loops: vec![bottom],
    }];
    faces.extend((0..4).map(|k| side_face(&vertices, square, k)));
    let points = (4..8).map(|v| (vertices[v], Some(v))).collect();
    faces.push(Face::Triangulated {
        points,
        triangles: vec![[0, 1, 3], [0, 3, 2]],
    });
    Fake {
        vertices,
        edges,
        faces,
    }
}

/// The side of the unit cube above bottom edge `k`, as two triangles.
fn side_face(vertices: &[Point3], square: [usize; 4], k: usize) -> Face {
    let (a, b) = (square[k], square[(k + 1) % 4]);
    let points = [a, b, b + 4, a + 4]
        .map(|v| (vertices[v], Some(v)))
        .to_vec();
    Face::Triangulated {
        points,
        triangles: vec![[0, 1, 2], [0, 2, 3]],
    }
}

/// How far [`a_triangle_its_edge_points_turn_over_is_turned_back_in_stitching`] moves the bottom
/// edge's points out of the square in its parameters.
const OUT: f64 = 0.05;

#[test]
fn a_triangle_its_edge_points_turn_over_is_turned_back_in_stitching() {
    // The square's bottom edge has its points outside the square in the face's parameters but on
    // the edge in space, so an inside point near the edge is past it in space.
    let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(x, y)| Point3::new(x, y, 0.));
    let body = Fake {
        vertices: corners.to_vec(),
        edges: vec![
            (Curve::Divided(corners[0], corners[1], 16), (0., 1.), [0, 1]),
            (Curve::Line(corners[1], corners[2]), (0., 1.), [1, 2]),
            (Curve::Line(corners[2], corners[3]), (0., 1.), [2, 3]),
            (Curve::Line(corners[3], corners[0]), (0., 1.), [3, 0]),
        ],
        faces: vec![Face::Surface {
            surface: Surface::Plane { z: 0. },
            same_sense: true,
            loops: vec![vec![
                along(0, 0., 1., (0., 0.), Some(0)),
                along(1, 0., 1., (1., 0.), Some(1)),
                along(2, 0., 1., (1., 1.), Some(2)),
                along(3, 0., 1., (0., 1.), Some(3)),
            ]],
        }],
    };
    let source = Placed {
        body: &body,
        face: 0,
        place: |uv, t| {
            let inside = uv.y != 0. || t == 0. || t == 1.;
            Some(match inside {
                true => uv,
                false => Point2::new(uv.x, -OUT * (PI * t).sin()),
            })
        },
    };
    let tolerance = Tolerance {
        chord: 0.01,
        angle: 0.,
        max_length: 0.1,
    };
    let plans = EdgePlans::new(&source, &tolerance).expect("every edge can be planned");
    let face = mesh_face(&source, 0, &plans, BODY_TOLERANCE, &tolerance).expect("the face meshes");
    let mesh = stitch(
        &source,
        &plans,
        owned(vec![face]),
        BODY_TOLERANCE,
        &tolerance,
    )
    .expect("the face stitches");
    let folded = mesh
        .triangles
        .iter()
        .filter(|t| {
            let [a, b, c] = t.vertices.map(|v| mesh.positions[v as usize]);
            let facet = (b - a).cross(c - a);
            t.normals.iter().any(|n| facet.dot(*n) < 0.)
        })
        .count();
    assert_eq!((mesh.triangles.len(), folded), (526, 0));
}
