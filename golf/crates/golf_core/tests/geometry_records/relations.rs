/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The dihedral angles of edges and the neighbours of faces by edge, among the queries, and the
//! parameter box, radial range and normal extent of faces, among the records: parts of the contract
//! in src/geometry/CONTRACT.md, read from a part.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::FRAC_PI_4;
use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_core::geometry::Cone;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Dihedral;
use golf_core::geometry::EdgeFaces;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::FaceKey;
use golf_core::geometry::NurbsSurface;
use golf_core::geometry::Plane;
use golf_core::geometry::RelationError;
use golf_core::geometry::ShellKind;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Torus;
use golf_core::geometry::Umm;
use golf_core::geometry::VertexKey;
use golf_core::part::Part;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

use crate::common::Build;
use crate::common::cube;

/// The tolerance the tests make dihedrals with: rounding alone.
const SMOOTH: f64 = 1e-9;

/// How far an angle, curvature or normal component found from projected points may be from its
/// closed form by rounding.
const ROUNDING: f64 = 1e-9;

fn near(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= ROUNDING
}

fn near_pair(actual: (f64, f64), expected: (f64, f64)) -> bool {
    near(actual.0, expected.0) && near(actual.1, expected.1)
}

/// The edge from `a` to `b` or from `b` to `a`.
fn edge_between(part: &Part, a: VertexKey, b: VertexKey) -> EdgeKey {
    let at = |v| {
        part.vertex_edges(v)
            .expect("the part has the vertex")
            .iter()
            .copied()
            .collect::<Vec<_>>()
    };
    let others = at(b);
    at(a)
        .into_iter()
        .find(|e| others.contains(e))
        .expect("the vertices share an edge")
}

fn dihedral(part: &Part, edge: EdgeKey, eps: f64) -> Result<Dihedral, RelationError> {
    part.edge(edge)
        .expect("the part has the edge")
        .dihedral_range(eps)
}

fn bend_across(part: &Part, edge: EdgeKey) -> Result<(f64, f64), RelationError> {
    part.edge(edge)
        .expect("the part has the edge")
        .bend_across()
}

/// A block's top and side, joined by a round of radius `r` about an axis along y.
struct Rounded {
    build: Build,
    /// The top, the round and the side.
    faces: [FaceKey; 3],
    /// The edges joining the round to the top and to the side.
    joins: [EdgeKey; 2],
    /// An edge of the top alone.
    open: EdgeKey,
}

/// The top `z = 3` for x from 0 to 2, the round about the line `x = 2, z = 3 - r`, and the side
/// `x = 2 + r` down to `z = 0`, all for y from 0 to 4. Faces face out of the block where `outward`
/// and into it otherwise, which makes the round an inside one.
fn rounded(r: f64, outward: bool) -> Rounded {
    let (a, h, l) = (2., 3., 4.);
    let mut build = Build::new();
    let [t0, t1, a0, a1, b0, b1, s0, s1] = [
        (0., 0., h),
        (0., l, h),
        (a, 0., h),
        (a, l, h),
        (a + r, 0., h - r),
        (a + r, l, h - r),
        (a + r, 0., 0.),
        (a + r, l, 0.),
    ]
    .map(|(x, y, z)| build.add_vertex(Point3::new(x, y, z)));
    let join_top = build.add_edge([a0, a1]);
    let join_side = build.add_edge([b0, b1]);
    let top_front = build.add_edge([t0, a0]);
    let top_back = build.add_edge([a1, t1]);
    let open = build.add_edge([t1, t0]);
    let round_front = build.add_arc(
        Point3::new(a, 0., h - r),
        [a0, b0],
        Vector3::X,
        FRAC_PI_2 * r,
    );
    let round_back = build.add_arc(
        Point3::new(a, l, h - r),
        [a1, b1],
        Vector3::X,
        FRAC_PI_2 * r,
    );
    let side_front = build.add_edge([b0, s0]);
    let side_bottom = build.add_edge([s0, s1]);
    let side_back = build.add_edge([s1, b1]);
    let mut face = |surface, placement, coedges: &[(EdgeKey, bool)]| {
        let coedges = match outward {
            true => coedges.to_vec(),
            false => coedges.iter().rev().map(|&(e, r)| (e, !r)).collect(),
        };
        build.add_face_on(surface, placement, outward, &[&coedges])
    };
    let (plane, at) =
        Plane::about(Point3::new(0., 0., h), Vector3::Z, Vector3::X).expect("a plane");
    let top = face(
        Surface::Plane(plane),
        at,
        &[
            (top_front, false),
            (join_top, false),
            (top_back, false),
            (open, false),
        ],
    );
    let (cylinder, at) =
        Cylinder::about(Point3::new(a, 0., h - r), Vector3::Y, Vector3::X, r).expect("a cylinder");
    let round = face(
        Surface::Cylinder(cylinder),
        at,
        &[
            (join_top, true),
            (round_front, false),
            (join_side, false),
            (round_back, true),
        ],
    );
    let (plane, at) =
        Plane::about(Point3::new(a + r, 0., 0.), Vector3::X, Vector3::Y).expect("a plane");
    let side = face(
        Surface::Plane(plane),
        at,
        &[
            (join_side, true),
            (side_front, false),
            (side_bottom, false),
            (side_back, false),
        ],
    );
    Rounded {
        build,
        faces: [top, round, side],
        joins: [join_top, join_side],
        open,
    }
}

/// The plane `z = 0` for y from -1 to 0 beside the patch `z = x y` for y from 0 to 1, both for x
/// from `from` to `to` and facing up, and the edge along x where they meet, from `x = from`.
fn saddle_beside_plane(from: f64, to: f64) -> (Build, EdgeKey) {
    let mut build = Build::new();
    let [q0, q1, m0, m1, r0, r1] = [
        (from, -1., 0.),
        (to, -1., 0.),
        (from, 0., 0.),
        (to, 0., 0.),
        (from, 1., from),
        (to, 1., to),
    ]
    .map(|(x, y, z)| build.add_vertex(Point3::new(x, y, z)));
    let meet = build.add_edge([m0, m1]);
    let plane_edges = [[q0, q1], [q1, m1], [m0, q0]].map(|ends| build.add_edge(ends));
    let patch_edges = [[m1, r1], [r1, r0], [r0, m0]].map(|ends| build.add_edge(ends));
    let (plane, at) = Plane::about(Point3::ZERO, Vector3::Z, Vector3::X).expect("a plane");
    build.add_face_on(
        Surface::Plane(plane),
        at,
        true,
        &[&[
            (plane_edges[0], false),
            (plane_edges[1], false),
            (meet, true),
            (plane_edges[2], false),
        ]],
    );
    let bilinear = golf_core::nurbs::NurbsSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots"),
        vec![
            Point3::new(from, 0., 0.),
            Point3::new(from, 1., from),
            Point3::new(to, 0., 0.),
            Point3::new(to, 1., to),
        ],
        None,
    )
    .expect("one point per control point");
    let (patch, at) = NurbsSurface::standardised(bilinear).expect("the patch has size");
    build.add_face_on(
        Surface::Nurbs(Box::new(patch)),
        at,
        true,
        &[&[
            (meet, false),
            (patch_edges[0], false),
            (patch_edges[1], false),
            (patch_edges[2], false),
        ]],
    );
    (build, meet)
}

/// A whole circle about the z axis at height `z` through `(radius, 0, z)`, anticlockwise seen from
/// above, and its vertex.
fn circle_at(build: &mut Build, radius: f64, z: f64) -> (EdgeKey, VertexKey) {
    let v = build.add_vertex(Point3::new(radius, 0., z));
    let e = build.add_arc(Point3::new(0., 0., z), [v, v], Vector3::Y, TAU * radius);
    (e, v)
}

/// A face of `surface`, placed by `placement` about the z axis, between whole circles of `radii` at `heights`, facing out
/// of the surface's turn.
fn band(
    (surface, placement): (Surface, Isometry3),
    radii: [f64; 2],
    heights: [f64; 2],
) -> (Build, FaceKey) {
    let mut build = Build::new();
    let (low, _) = circle_at(&mut build, radii[0], heights[0]);
    let (high, _) = circle_at(&mut build, radii[1], heights[1]);
    let face = build.add_face_on(
        surface,
        placement,
        true,
        &[&[(low, false)], &[(high, true)]],
    );
    (build, face)
}

#[test]
fn a_dihedral_is_made_from_its_range_with_angles_near_pi_on_either_side() {
    let eps = 0.01;
    assert_eq!(
        Dihedral::from_range(PI - 0.005, PI + 0.005, eps),
        Dihedral::Smooth
    );
    assert_eq!(
        Dihedral::from_range(PI - 0.005, 4., eps),
        Dihedral::Convex {
            min: PI - 0.005,
            max: 4.
        }
    );
    assert_eq!(
        Dihedral::from_range(2., PI + 0.005, eps),
        Dihedral::Concave {
            min: 2.,
            max: PI + 0.005
        }
    );
    assert_eq!(
        Dihedral::from_range(2., 4., eps),
        Dihedral::Variable { min: 2., max: 4. }
    );
    let constant = Dihedral::from_range(4., 4. + 0.004, eps);
    let Dihedral::Convex { min, max } = constant else {
        panic!("every angle is convex: {constant:?}");
    };
    assert!(near(min, 4.002) && min == max, "{constant:?}");
    assert!(constant.is_constant_angle());
    // An angle concave beyond the tolerance makes the edge concave, though its middle is within
    // the tolerance of π.
    let near_tangent = Dihedral::from_range(PI - 0.013, PI - 0.006, eps);
    let Dihedral::Concave { min, max } = near_tangent else {
        panic!("one angle is concave beyond the tolerance: {near_tangent:?}");
    };
    assert!(near(min, PI - 0.0095) && min == max, "{near_tangent:?}");
    assert!(!Dihedral::from_range(4., 4.5, eps).is_constant_angle());
    assert!(Dihedral::Smooth.is_constant_angle());
    assert_eq!(Dihedral::Smooth.range(), (PI, PI));
}

#[test]
fn a_dihedral_says_which_sides_of_pi_its_angles_are_on() {
    let [convex, concave, smooth, variable] = [
        Dihedral::Convex { min: 4., max: 5. },
        Dihedral::Concave { min: 1., max: 2. },
        Dihedral::Smooth,
        Dihedral::Variable { min: 2., max: 4. },
    ];
    let sides = |d: Dihedral| {
        [
            d.is_convex(),
            d.is_concave(),
            d.any_convex(),
            d.any_concave(),
            d.is_smooth(),
        ]
    };
    assert_eq!(sides(convex), [true, false, true, false, false]);
    assert_eq!(sides(concave), [false, true, false, true, false]);
    assert_eq!(sides(smooth), [false, false, false, false, true]);
    assert_eq!(sides(variable), [false, false, true, true, false]);
}

#[test]
fn every_edge_of_a_cube_is_convex_at_three_right_angles_and_of_its_void_concave_at_one() {
    let mut build = Build::new();
    let (_, outer) = build.add_cube(Point3::ZERO, 1., ShellKind::Outer);
    build.add_cube(Point3::splat(5.), 1., ShellKind::Void);
    let part = build.part();
    for (edge, _) in part.edges() {
        let found = dihedral(part, edge, SMOOTH).expect("each edge has two faces");
        let (min, max) = found.range();
        let first = part
            .edge_faces(edge)
            .expect("the part has the edge")
            .iter()
            .copied()
            .collect::<Vec<_>>()[0];
        let expected = match outer.contains(&first) {
            true => 3. * FRAC_PI_2,
            false => FRAC_PI_2,
        };
        assert!(found.is_constant_angle(), "{found:?}");
        assert_eq!(found.is_convex(), expected > PI, "{found:?}");
        assert_eq!(found.is_concave(), expected < PI, "{found:?}");
        assert!(near(min, expected) && near(max, expected), "{found:?}");
    }
}

#[test]
fn faces_tangent_at_a_round_are_smooth_and_bend_away_from_the_material_outside_and_towards_it_inside()
 {
    let r = 0.5;
    for (outward, bend) in [(true, -1. / r), (false, 1. / r)] {
        let Rounded { build, joins, .. } = rounded(r, outward);
        for edge in joins {
            assert_eq!(dihedral(build.part(), edge, SMOOTH), Ok(Dihedral::Smooth));
            let across = bend_across(build.part(), edge).expect("planes and a cylinder bend");
            assert!(near_pair(across, (bend, bend)), "{across:?}");
        }
    }
}

#[test]
fn opposite_cylinders_join_smoothly_with_level_summed_curvature() {
    // Quarter turns of two cylinders of radius 5 about axes along z, either side of their shared
    // line: each loop runs along the line, round the top, back down and round the bottom.
    let mut build = Build::new();
    let ends = [Point3::ZERO, Point3::Z].map(|p| build.add_vertex(p));
    let edge = build.add_edge(ends);
    let quarter = 5. * FRAC_PI_2;
    for (x, sense) in [(-5., true), (5., false)] {
        let side = match sense {
            true => -Vector3::Y,
            false => Vector3::Y,
        };
        let far = [0., 1.].map(|z| build.add_vertex(Point3::new(x, 5. * side.y, z)));
        let [bottom, top] = [0, 1].map(|k| {
            build.add_arc(
                Point3::new(x, 0., k as f64),
                [ends[k], far[k]],
                side,
                quarter,
            )
        });
        let back = build.add_edge([far[1], far[0]]);
        let (surface, placement) =
            Cylinder::about(Point3::X * x, Vector3::Z, Vector3::X, 5.).expect("positive radius");
        let along = match sense {
            true => [(edge, false), (top, false), (back, false), (bottom, true)],
            false => [(bottom, false), (back, true), (top, true), (edge, true)],
        };
        build.add_face_on(Surface::Cylinder(surface), placement, sense, &[&along]);
    }
    let view = build.part().edge(edge).expect("shared edge");
    assert_eq!(view.dihedral_range(SMOOTH), Ok(Dihedral::Smooth));
    let ((low, high), error) = view.bend_across_with_error().expect("resolved derivatives");
    assert!(low.abs().max(high.abs()) <= error);
    assert!(error < 1e-4, "resolved at the region threshold");
}

#[test]
fn a_cylinder_cut_round_its_axis_is_smooth_and_level_across_the_cut() {
    let mut build = Build::new();
    let circles = [0., 1., 2.].map(|z| circle_at(&mut build, 1., z).0);
    for k in 0..2 {
        let (cylinder, at) =
            Cylinder::about(Point3::ZERO, Vector3::Z, Vector3::X, 1.).expect("a cylinder");
        build.add_face_on(
            Surface::Cylinder(cylinder),
            at,
            true,
            &[&[(circles[k], false)], &[(circles[k + 1], true)]],
        );
    }
    assert_eq!(
        dihedral(build.part(), circles[1], SMOOTH),
        Ok(Dihedral::Smooth)
    );
    let across = bend_across(build.part(), circles[1]).expect("cylinders bend");
    assert!(near_pair(across, (0., 0.)), "{across:?}");
}

#[test]
fn a_saddle_beside_a_plane_turns_from_convex_to_concave_along_their_edge() {
    let a = 1.;
    let (build, edge) = saddle_beside_plane(-a, a);
    let view = build.part().edge(edge).expect("the part has the edge");
    for x in [-1., -0.25, 0.5] {
        let angle = view.dihedral(Umm(x + a)).expect("both faces have normals");
        assert!(near(angle, PI - real::atan(x)), "{angle} at {x}");
    }
    let found = view
        .dihedral_range(SMOOTH)
        .expect("both faces have normals");
    let Dihedral::Variable { min, max } = found else {
        panic!("the angle crosses π: {found:?}");
    };
    assert!(
        near(min, PI - FRAC_PI_4) && near(max, PI + FRAC_PI_4),
        "{found:?}"
    );
    assert_eq!(view.dihedral_range(FRAC_PI_4 + 0.01), Ok(Dihedral::Smooth));
}

#[test]
fn a_saddle_convex_only_within_the_tolerance_is_concave_with_its_measured_angles() {
    let (build, edge) = saddle_beside_plane(-0.001, 1.);
    let found = dihedral(build.part(), edge, 0.01).expect("both faces have normals");
    let Dihedral::Concave { min, max } = found else {
        panic!("the convex part is within the tolerance: {found:?}");
    };
    assert!(
        near(min, PI - FRAC_PI_4) && near(max, PI + real::atan(0.001)),
        "{found:?}"
    );
}

#[test]
fn a_cylinder_cut_on_a_slant_is_least_convex_between_samples_halfway_round() {
    // The cylinder of radius 1 about the z axis, below the plane through the origin tilted by
    // `slant` about the y axis, meeting it along an ellipse from `(1, 0, tan slant)`.
    let slant = 0.4_f64;
    let (sin, cos) = real::sin_cos(slant);
    let mut build = Build::new();
    let (bottom, _) = circle_at(&mut build, 1., -2.);
    let start = build.add_vertex(Point3::new(1., 0., sin / cos));
    let (ellipse, placement) = golf_core::geometry::Ellipse::from_centre(
        &Point3::ZERO,
        &Vector3::new(cos, 0., sin),
        &Vector3::Y,
        (1. / cos, 1.),
        0.,
        TAU * (1. / cos + 1.) / 2.,
    )
    .expect("an ellipse");
    let span = ellipse.span();
    let rim = build.add_curve_edge(
        golf_core::geometry::Curve::Ellipse(ellipse),
        placement,
        (Umm(0.), Umm(span)),
        [start, start],
    );
    let (cylinder, at) =
        Cylinder::about(Point3::ZERO, Vector3::Z, Vector3::X, 1.).expect("a cylinder");
    build.add_face_on(
        Surface::Cylinder(cylinder),
        at,
        true,
        &[&[(bottom, false)], &[(rim, true)]],
    );
    let (plane, at) =
        Plane::about(Point3::ZERO, Vector3::new(-sin, 0., cos), Vector3::X).expect("a plane");
    build.add_face_on(Surface::Plane(plane), at, true, &[&[(rim, false)]]);
    // Round the cylinder at angle θ the normals meet at `acos(-sin(slant) cos θ)`: least halfway
    // round, which no sample is at, and most at the ends.
    let found = dihedral(build.part(), rim, SMOOTH).expect("both faces have normals");
    let Dihedral::Convex { min, max } = found else {
        panic!("the rim is convex all round: {found:?}");
    };
    assert!(
        near(min, 3. * FRAC_PI_2 - slant) && near(max, 3. * FRAC_PI_2 + slant),
        "{found:?}"
    );
}

#[test]
fn an_edge_of_one_face_has_no_dihedral() {
    let Rounded { build, open, .. } = rounded(0.5, true);
    assert_eq!(
        dihedral(build.part(), open, SMOOTH),
        Err(RelationError::NotTwoFaces)
    );
    assert_eq!(
        bend_across(build.part(), open),
        Err(RelationError::NotTwoFaces)
    );
}

fn faces_around(part: &Part, edge: EdgeKey) -> Result<EdgeFaces, RelationError> {
    part.edge(edge)
        .expect("the part has the edge")
        .faces_around()
}

#[test]
fn a_box_edge_has_two_faces_around_it() {
    let (build, _, _) = cube();
    let part = build.part();
    let (edge, _) = part.edges().next().expect("the cube has edges");
    let faces = part
        .edge_faces(edge)
        .expect("the part has the edge")
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let [f, g] = faces[..] else {
        panic!("a cube's edge has two faces: {faces:?}");
    };
    assert_eq!(faces_around(part, edge), Ok(EdgeFaces::Two([f, g])));
}

#[test]
fn a_sheet_s_boundary_edge_has_one_face_and_its_inner_edges_two() {
    let Rounded {
        build,
        faces: [top, round, side],
        joins,
        open,
    } = rounded(0.5, true);
    let part = build.part();
    assert_eq!(faces_around(part, open), Ok(EdgeFaces::One(top)));
    assert_eq!(
        joins.map(|edge| faces_around(part, edge)),
        [
            Ok(EdgeFaces::Two([top, round])),
            Ok(EdgeFaces::Two([round, side]))
        ]
    );
    // The relations still need two faces.
    let view = part.edge(open).expect("the part has the edge");
    assert_eq!(view.two_faces(), Err(RelationError::NotTwoFaces));
    assert_eq!(
        view.convex_at_middle(SMOOTH),
        Err(RelationError::NotTwoFaces)
    );
}

#[test]
fn a_free_edge_has_no_faces_around_it() {
    let mut build = Build::new();
    let ends = [Point3::ZERO, Point3::new(1., 0., 0.)].map(|p| build.add_vertex(p));
    let edge = build.add_edge(ends);
    assert_eq!(faces_around(build.part(), edge), Ok(EdgeFaces::None));
    assert_eq!(
        build
            .part()
            .edge(edge)
            .expect("the part has the edge")
            .two_faces(),
        Err(RelationError::NotTwoFaces)
    );
}

#[test]
fn a_cylinder_s_seam_has_one_face_around_it() {
    let mut build = Build::new();
    let (bottom, v0) = circle_at(&mut build, 1., 0.);
    let (top, v1) = circle_at(&mut build, 1., 1.);
    let seam = build.add_edge([v0, v1]);
    let (cylinder, at) =
        Cylinder::about(Point3::ZERO, Vector3::Z, Vector3::X, 1.).expect("a cylinder");
    let wall = build.add_face_on(
        Surface::Cylinder(cylinder),
        at,
        true,
        &[&[(bottom, false), (seam, false), (top, true), (seam, true)]],
    );
    assert_eq!(faces_around(build.part(), seam), Ok(EdgeFaces::One(wall)));
    assert_eq!(
        build
            .part()
            .edge(seam)
            .expect("the part has the edge")
            .uses(),
        Ok(2)
    );
}

#[test]
fn a_sheet_s_faces_have_no_neighbour_across_its_boundary_however_it_is_placed() {
    let Rounded {
        build,
        faces: [top, round, side],
        joins,
        open,
    } = rounded(0.5, true);
    let part = build.part();
    let [t0, t1] = part
        .edge_record(open)
        .expect("the part has the edge")
        .ends();
    let placed = golf_core::part::PlacedPart::new(part, Isometry3::translation(1., 2., 3.))
        .expect("the sheet's records have complete bindings");
    let moved = placed.view();
    let top_view = moved.face(top).expect("the moved part has the top");
    assert_eq!(top_view.neighbors(), Ok(vec![round]));
    assert_eq!(top_view.neighbors_by_edge(), Ok(vec![(joins[0], round)]));
    assert_eq!(
        moved
            .face(round)
            .expect("the moved part has the round")
            .neighbors(),
        Ok(vec![top, side])
    );
    for corner in [t0, t1] {
        assert_eq!(
            moved
                .vertex_query(corner)
                .expect("the moved part has the corner")
                .incident_faces(),
            Ok(vec![top])
        );
    }
    assert_eq!(
        moved
            .edge(open)
            .expect("the moved part has the edge")
            .faces_around(),
        Ok(EdgeFaces::One(top))
    );
}

#[test]
fn an_edge_of_three_faces_has_more_than_two_faces_around_it() {
    let (mut build, _, _) = cube();
    let (front, _) = add_fin(&mut build);
    assert_eq!(
        faces_around(build.part(), front),
        Err(RelationError::MoreThanTwoFaces)
    );
}

#[test]
fn a_mesh_face_has_no_bend_across_its_edges() {
    let mut build = Build::new();
    let [p0, p1, q0, q1, r0, r1] = [
        (0., -1., 0.),
        (1., -1., 0.),
        (0., 0., 0.),
        (1., 0., 0.),
        (0., 1., 1.),
        (1., 1., 1.),
    ]
    .map(|(x, y, z)| Point3::new(x, y, z));
    let [v0, v1, w0, w1, u0, u1] = [p0, p1, q0, q1, r0, r1].map(|p| build.add_vertex(p));
    let meet = build.add_edge([w0, w1]);
    let plane_edges = [[v0, v1], [v1, w1], [w0, v0]].map(|ends| build.add_edge(ends));
    let mesh_edges = [[w1, u1], [u1, u0], [u0, w0]].map(|ends| build.add_edge(ends));
    let (plane, at) = Plane::about(Point3::ZERO, Vector3::Z, Vector3::X).expect("a plane");
    build.add_face_on(
        Surface::Plane(plane),
        at,
        true,
        &[&[
            (plane_edges[0], false),
            (plane_edges[1], false),
            (meet, true),
            (plane_edges[2], false),
        ]],
    );
    let facets = golf_facets::FacetBody::new(vec![q0, q1, r1, r0], vec![[0, 1, 2], [0, 2, 3]])
        .expect("two triangles");
    build.add_face_on(
        Surface::Mesh(std::sync::Arc::new(golf_core::geometry::MeshPatch::new(
            facets,
        ))),
        Isometry3::IDENTITY,
        true,
        &[&[
            (meet, false),
            (mesh_edges[0], false),
            (mesh_edges[1], false),
            (mesh_edges[2], false),
        ]],
    );
    assert_eq!(
        bend_across(build.part(), meet),
        Err(RelationError::NoCurvature)
    );
    let mesh = build
        .part()
        .faces()
        .last()
        .expect("the mesh face")
        .1
        .uncached();
    assert_eq!(mesh.parameter_box(), Ok(None));
    assert_eq!(mesh.radial_range(), Ok(None));
    assert_eq!(mesh.normal_extent_along_local(Vector3::Z), Ok(None));
}

/// A fin on the top's front edge of the unit cube, from corner 4 to corner 5: that edge and the
/// fin's face.
fn add_fin(build: &mut Build) -> (EdgeKey, FaceKey) {
    let corners = build
        .part()
        .vertices()
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    let [f5, f4] =
        [(1., -1., 2.), (0., -1., 2.)].map(|(x, y, z)| build.add_vertex(Point3::new(x, y, z)));
    let front = edge_between(build.part(), corners[4], corners[5]);
    let fin_edges = [[corners[5], f5], [f5, f4], [f4, corners[4]]].map(|ends| build.add_edge(ends));
    let [p4, p5, p6] = [corners[4], corners[5], f5].map(|v| {
        build
            .part()
            .vertex(v)
            .expect("the part has the vertex")
            .point_local
    });
    let (plane, at) = Plane::through(p4, p5, p6).expect("a plane");
    let fin = build.add_face_on(
        Surface::Plane(plane),
        at,
        true,
        &[&[
            (front, false),
            (fin_edges[0], false),
            (fin_edges[1], false),
            (fin_edges[2], false),
        ]],
    );
    (front, fin)
}

#[test]
fn a_face_s_neighbours_by_edge_come_in_its_edge_order_two_for_an_edge_of_three_faces() {
    let (mut build, _, faces) = cube();
    let (front, fin) = add_fin(&mut build);
    let part = build.part();
    let corners = part.vertices().map(|(key, _)| key).collect::<Vec<_>>();
    let edge = |a: usize, b: usize| edge_between(part, corners[a], corners[b]);
    let top = part.face(faces[1]).expect("the part has the face");
    assert_eq!(
        top.neighbors_by_edge(),
        Ok(vec![
            (front, faces[2]),
            (front, fin),
            (edge(5, 7), faces[5]),
            (edge(7, 6), faces[3]),
            (edge(6, 4), faces[4]),
        ])
    );
}

#[test]
fn a_seam_gives_no_neighbour() {
    let mut build = Build::new();
    let (bottom, v0) = circle_at(&mut build, 1., 0.);
    let (top, v1) = circle_at(&mut build, 1., 1.);
    let seam = build.add_edge([v0, v1]);
    let (cylinder, at) =
        Cylinder::about(Point3::ZERO, Vector3::Z, Vector3::X, 1.).expect("a cylinder");
    let wall = build.add_face_on(
        Surface::Cylinder(cylinder),
        at,
        true,
        &[&[(bottom, false), (seam, false), (top, true), (seam, true)]],
    );
    let (plane, at) = Plane::about(Point3::ZERO, -Vector3::Z, Vector3::X).expect("a plane");
    let floor = build.add_face_on(Surface::Plane(plane), at, true, &[&[(bottom, true)]]);
    assert_eq!(
        build
            .part()
            .face(wall)
            .expect("the part has the face")
            .neighbors_by_edge(),
        Ok(vec![(bottom, floor)])
    );
}

#[test]
fn a_face_s_parameter_box_holds_its_loops() {
    let Rounded { build, faces, .. } = rounded(0.5, true);
    let found = build
        .part()
        .face_record(faces[0])
        .expect("the part has the face")
        .uncached()
        .parameter_box()
        .expect("the top has a domain")
        .expect("the top has loops");
    let (lo, hi) = found;
    assert!(
        near_pair((lo.x, lo.y), (0., 0.)) && near_pair((hi.x, hi.y), (2., 4.)),
        "{found:?}"
    );
}

#[test]
fn the_radial_range_of_a_cylinder_cone_and_torus_face_is_its_closed_form_and_a_plane_has_none() {
    let r = 0.5;
    let Rounded { build, faces, .. } = rounded(r, true);
    let range = |build: &Build, face| {
        build
            .part()
            .face_record(face)
            .expect("the part has the face")
            .uncached()
            .radial_range()
            .expect("the face has a domain")
    };
    assert_eq!(range(&build, faces[0]), None);
    let found = range(&build, faces[1]).expect("a cylinder has an axis");
    assert!(near_pair(found, (r, r)), "{found:?}");

    let (start, angle, height) = (1., 0.3_f64, 2.);
    let (cone, at) =
        Cone::about(Point3::ZERO, Vector3::Z, Vector3::X, start, angle).expect("a cone");
    let end = start + height * real::tan(angle);
    let (build, face) = band((Surface::Cone(cone), at), [start, end], [0., height]);
    let found = range(&build, face).expect("a cone has an axis");
    assert!(near_pair(found, (start, end)), "{found:?}");

    let (big, small) = (3., 1.);
    let (torus, at) =
        Torus::about(Point3::ZERO, Vector3::Z, Vector3::X, big, small).expect("a torus");
    let (build, face) = band((Surface::Torus(torus), at), [big + small, big], [0., small]);
    let found = range(&build, face).expect("a torus has an axis");
    assert!(near_pair(found, (big, big + small)), "{found:?}");

    // The inner half of the tube, from its top round to its bottom, passes nearest the axis.
    let (torus, at) =
        Torus::about(Point3::ZERO, Vector3::Z, Vector3::X, big, small).expect("a torus");
    let (build, face) = band((Surface::Torus(torus), at), [big, big], [small, -small]);
    let found = range(&build, face).expect("a torus has an axis");
    assert!(near_pair(found, (big - small, big)), "{found:?}");
}

#[test]
fn the_normal_extent_of_a_face_is_its_closed_form() {
    let r = 0.5;
    let extent = |build: &Build, face, direction| {
        let found = build
            .part()
            .face_record(face)
            .expect("the part has the face")
            .uncached()
            .normal_extent_along_local(direction)
            .expect("the face has a domain")
            .expect("the face has loops");
        (found.0, found.1)
    };
    let diagonal = (Vector3::X + Vector3::Z) / 2_f64.sqrt();
    for (outward, sense) in [(true, 1.), (false, -1.)] {
        let Rounded { build, faces, .. } = rounded(r, outward);
        let [top, round, _] = faces;
        assert_eq!(extent(&build, top, Vector3::Z), (sense, sense));
        assert_eq!(extent(&build, top, Vector3::X), (0., 0.));
        let ordered = |a: f64, b: f64| (a.min(b), a.max(b));
        let found = extent(&build, round, Vector3::Z);
        assert!(near_pair(found, ordered(0., sense)), "{found:?}");
        let found = extent(&build, round, diagonal);
        let expected = ordered(sense * real::cos(FRAC_PI_4), sense);
        assert!(near_pair(found, expected), "{found:?}");
    }

    let (start, angle, height) = (1., 0.3_f64, 2.);
    let (cone, at) =
        Cone::about(Point3::ZERO, Vector3::Z, Vector3::X, start, angle).expect("a cone");
    let (build, face) = band(
        (Surface::Cone(cone), at),
        [start, start + height * real::tan(angle)],
        [0., height],
    );
    let (sin, cos) = real::sin_cos(angle);
    let found = extent(&build, face, Vector3::Z);
    assert!(near_pair(found, (-sin, -sin)), "{found:?}");
    let found = extent(&build, face, Vector3::X);
    assert!(near_pair(found, (-cos, cos)), "{found:?}");

    let radius = 2.;
    let (sphere, at) = Sphere::at(Point3::ZERO, radius).expect("a sphere");
    let [(low_sin, low_cos), (high_sin, high_cos)] = [-PI / 6., FRAC_PI_4].map(real::sin_cos);
    let (build, face) = band(
        (Surface::Sphere(sphere), at),
        [radius * low_cos, radius * high_cos],
        [radius * low_sin, radius * high_sin],
    );
    let found = extent(&build, face, Vector3::Z);
    assert!(near_pair(found, (low_sin, high_sin)), "{found:?}");

    let (big, small) = (3., 1.);
    let (torus, at) =
        Torus::about(Point3::ZERO, Vector3::Z, Vector3::X, big, small).expect("a torus");
    let (build, face) = band((Surface::Torus(torus), at), [big + small, big], [0., small]);
    let found = extent(&build, face, Vector3::Z);
    assert!(near_pair(found, (0., 1.)), "{found:?}");
}

/// The normal extent of a face along `direction`, of a face with a domain and loops.
fn normal_extent(build: &Build, face: FaceKey, direction: Vector3) -> (f64, f64) {
    build
        .part()
        .face_record(face)
        .expect("the part has the face")
        .uncached()
        .normal_extent_along_local(direction)
        .expect("the face has a domain")
        .expect("the face has loops")
}

#[test]
fn the_normal_extent_of_a_torus_band_reaches_its_extremes_inside() {
    // The outer part of the tube, from `v = -π/3` to `π/3`, a whole turn round: the normal is
    // `(cos v cos u, cos v sin u, sin v)`, along x from -1 at `u = π, v = 0` to 1 at `u = 0`.
    let (big, small) = (3., 1.);
    let (sin, cos) = real::sin_cos(PI / 3.);
    let (torus, at) =
        Torus::about(Point3::ZERO, Vector3::Z, Vector3::X, big, small).expect("a torus");
    let radius = big + small * cos;
    let (build, face) = band(
        (Surface::Torus(torus), at),
        [radius, radius],
        [-small * sin, small * sin],
    );
    let found = normal_extent(&build, face, Vector3::X);
    assert!(near_pair(found, (-1., 1.)), "{found:?}");
    let found = normal_extent(&build, face, Vector3::Z);
    assert!(near_pair(found, (-sin, sin)), "{found:?}");
}

#[test]
fn the_normal_extent_of_a_surface_of_revolution_reaches_its_extremes_inside() {
    // The profile bulges out to `(2.5, 0)` from `(2, -1)` and `(2, 1)`, where it is upright, so
    // the normal there is horizontal: along x it reaches 1 at `u = 0` and -1 at `u = π`.
    let nurbs = golf_core::nurbs::NurbsCurve::new(
        golf_core::nurbs::KnotVector::bezier(2).expect("degree 2 is valid"),
        vec![
            golf_spaces::Point2::new(2., -1.),
            golf_spaces::Point2::new(3., 0.),
            golf_spaces::Point2::new(2., 1.),
        ],
        None,
    )
    .expect("three points make a quadratic");
    let (profile, placed) =
        golf_core::geometry::NurbsCurve::standardised(nurbs).expect("the profile has length");
    let revolution =
        golf_core::geometry::Revolution::new(golf_core::geometry::Curve::Nurbs(profile), placed)
            .expect("off the axis");
    let surface = Surface::Revolution(Box::new(revolution));
    let (build, face) = band((surface, Isometry3::IDENTITY), [2., 2.], [-1., 1.]);
    let found = normal_extent(&build, face, Vector3::X);
    assert!(near_pair(found, (-1., 1.)), "{found:?}");
}

#[test]
fn the_normal_extent_of_a_nurbs_quarter_cylinder_is_the_cylinders() {
    // A quarter turn of radius 2 and height 1 from x to y, rational: the normal is radial, so
    // along the direction at 30° it runs from cos 60° at y up to 1 at 30°.
    let (r, h) = (2., 1.);
    let half = real::cos(FRAC_PI_4);
    let nurbs = golf_core::nurbs::NurbsSurface::new(
        golf_core::nurbs::KnotVector::bezier(2).expect("degree 2 is valid"),
        golf_core::nurbs::KnotVector::bezier(1).expect("degree 1 is valid"),
        [
            Point3::new(r, 0., 0.),
            Point3::new(r, r, 0.),
            Point3::new(0., r, 0.),
        ]
        .into_iter()
        .flat_map(|p| [p, p + Vector3::new(0., 0., h)])
        .collect(),
        Some(vec![1., 1., half, half, 1., 1.]),
    )
    .expect("a valid net");
    let (patch, at) = NurbsSurface::standardised(nurbs).expect("the patch has size");
    let mut build = Build::new();
    let [a, b, c, e] = [
        Point3::new(r, 0., 0.),
        Point3::new(0., r, 0.),
        Point3::new(0., r, h),
        Point3::new(r, 0., h),
    ]
    .map(|p| build.add_vertex(p));
    let quarter = r * FRAC_PI_2;
    let bottom = build.add_arc(Point3::ZERO, [a, b], Vector3::Y, quarter);
    let up = build.add_edge([b, c]);
    let top = build.add_arc(Point3::new(0., 0., h), [e, c], Vector3::Y, quarter);
    let down = build.add_edge([e, a]);
    let face = build.add_face_on(
        Surface::Nurbs(Box::new(patch)),
        at,
        true,
        &[&[(bottom, false), (up, false), (top, true), (down, false)]],
    );
    let (sin, cos) = real::sin_cos(PI / 6.);
    let found = normal_extent(&build, face, Vector3::new(cos, sin, 0.));
    assert!(near_pair(found, (sin, 1.)), "{found:?}");
}

#[test]
fn the_normal_extent_of_a_nurbs_patch_finds_a_ridge_narrower_than_a_sixteenth() {
    // A flat unit square, `x = u` and `y = v`, with one control point of a cubic B-spline raised
    // by `h` over knots `s` apart round the middle: `z = h B(u) B(v)`. The steepest the bump falls
    // along `u` is `|B'| = 2 / (3 s)` where `B = 2 / 3` along `v`, so with `h = s` the normal's
    // component along x is at most `(4/9) / sqrt(1 + 16/81) = 4 / sqrt(97)`.
    let h = 0.01;
    let knots = [0., 0., 0., 0., 0.48, 0.49, 0.5, 0.51, 0.52, 1., 1., 1., 1.];
    let greville = (0..9)
        .map(|i| (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.)
        .collect::<Vec<f64>>();
    let points = (0..9)
        .flat_map(|i| (0..9).map(move |j| (i, j)))
        .map(|(i, j)| {
            let z = match (i, j) {
                (4, 4) => h,
                _ => 0.,
            };
            Point3::new(greville[i], greville[j], z)
        })
        .collect();
    let cubic =
        || golf_core::nurbs::KnotVector::new(knots.to_vec(), 3, false).expect("cubic knots");
    let nurbs =
        golf_core::nurbs::NurbsSurface::new(cubic(), cubic(), points, None).expect("a valid net");
    let (patch, at) = NurbsSurface::standardised(nurbs).expect("the patch has size");
    let mut build = Build::new();
    let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)]
        .map(|(x, y)| build.add_vertex(Point3::new(x, y, 0.)));
    let sides = (0..4)
        .map(|k| (build.add_edge([corners[k], corners[(k + 1) % 4]]), false))
        .collect::<Vec<_>>();
    let face = build.add_face_on(Surface::Nurbs(Box::new(patch)), at, true, &[&sides]);
    let most = 4. / 97_f64.sqrt();
    let found = normal_extent(&build, face, Vector3::X);
    assert!(near_pair(found, (-most, most)), "{found:?}");
}

#[test]
fn dihedral_computation_uses_retained_records_without_the_part() {
    let (expected, edge, faces) = {
        let (build, _, _) = cube();
        let part = build.part();
        let (key, _) = part.edges().next().expect("the cube has edges");
        let view = part.edge(key).expect("the edge exists");
        let expected = view
            .dihedral_range(SMOOTH)
            .expect("the cube edge has normals");
        let [f, g] = view.two_faces().expect("the cube edge has two faces");
        (
            expected,
            part.edge_handle(key).expect("the edge exists"),
            [f, g].map(|face| part.face_handle(face).expect("the face exists").pointer),
        )
    };
    assert_eq!(
        Dihedral::compute(&edge, faces.each_ref().map(std::sync::Arc::as_ref), SMOOTH)
            .expect("the retained records have normals"),
        expected,
    );
}
