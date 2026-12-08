/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The contract in CONTRACT.md.

use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_facets::FacetBody;
use golf_facets::FacetError;
use golf_facets::FacetIssue;
use golf_spaces::Point3;
use golf_spaces::Vector3;

/// How near a measurement must be to its exact value, relative to it.
const NEAR: f64 = 1e-12;
/// How near a measurement of a body far from the origin, or made by a Boolean, must be to its
/// exact value, relative to it.
const FAR: f64 = 1e-9;

/// The cube from `at` to `at + size`, each triangle anticlockwise from outside.
fn cube(at: [f64; 3], size: f64) -> FacetBody {
    let points = (0..8)
        .map(|i| {
            Point3::new(
                at[0] + size * f64::from(i & 1),
                at[1] + size * f64::from((i >> 1) & 1),
                at[2] + size * f64::from((i >> 2) & 1),
            )
        })
        .collect();
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let triangles = quads
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
        .collect();
    FacetBody::new(points, triangles).expect("the cube's indices are in range")
}

#[test]
fn a_cube_is_closed_and_measured_exactly_over_its_triangles() {
    let body = cube([1., 2., 3.], 2.);
    assert!(body.is_closed());
    assert!((body.volume().expect("the cube is closed") - 8.).abs() <= NEAR * 8.);
    assert!((body.area() - 24.).abs() <= NEAR * 24.);
    assert!(
        (body.centre().expect("the cube is closed") - Point3::new(2., 3., 4.)).length() <= NEAR
    );
    let open = FacetBody::new(body.points().to_vec(), body.triangles()[1..].to_vec())
        .expect("the indices are in range");
    assert_eq!(open.open_edges().len(), 3);
    // An open body bounds no volume, and an empty one has no centre.
    assert_eq!(open.volume(), Err(FacetError::NotClosed(3)));
    assert_eq!(open.centre(), Err(FacetError::NotClosed(3)));
    let empty = FacetBody::new(Vec::new(), Vec::new()).expect("nothing is in range");
    assert_eq!(empty.volume(), Ok(0.));
    assert_eq!(empty.centre(), Err(FacetError::NoVolume));
}

/// A tilted square sheet, split along one diagonal on top and the other below, whose volume sums
/// to a little below zero.
fn tilted_sheet() -> FacetBody {
    let points = [
        [0.3, 0.1, 0.7],
        [1.9, 0.4, 1.3],
        [2.2, 1.7, 0.9],
        [0.6, 1.4, 0.3],
    ];
    FacetBody::new(
        points.map(Point3::from).to_vec(),
        vec![[0, 1, 2], [0, 2, 3], [1, 0, 3], [1, 3, 2]],
    )
    .expect("the triangles name their points")
}

#[test]
fn a_closed_body_of_no_volume_has_no_centre() {
    let sheet = tilted_sheet();
    assert!(sheet.is_closed());
    assert_eq!(sheet.centre(), Err(FacetError::NoVolume));
}

#[test]
fn a_small_cube_far_from_the_origin_is_measured_about_its_own_box() {
    let body = cube([5000.3, 5000.7, 5000.1], 0.1);
    let volume = body.volume().expect("the cube is closed");
    assert!(
        (volume - 1e-3).abs() <= FAR * 1e-3,
        "the volume is {volume}"
    );
    let centre = body.centre().expect("the cube is closed");
    assert!(
        (centre - Point3::new(5000.35, 5000.75, 5000.15)).length() <= FAR,
        "{centre}"
    );
}

/// The cube's triangles as text STL, each turned over where `inside_out`.
fn stl(body: &FacetBody, inside_out: bool) -> String {
    let mut text = String::from("solid c\n");
    for t in body.triangles() {
        let [a, b, c] = t.map(|i| body.points()[i as usize]);
        let corners = match inside_out {
            true => [a, c, b],
            false => [a, b, c],
        };
        text.push_str("facet normal 0 0 0\nouter loop\n");
        for p in corners {
            text.push_str(&format!("vertex {} {} {}\n", p.x, p.y, p.z));
        }
        text.push_str("endloop\nendfacet\n");
    }
    text + "endsolid c\n"
}

#[test]
fn an_inside_out_file_is_turned_over_when_read() {
    let inside_out = stl(&cube([0., 0., 0.], 2.), true);
    let read = golf_facets::read_stl(inside_out.as_bytes()).expect("the file reads");
    assert_eq!(read.volume(), Ok(8.));
    let common = golf_facets::boolean(&read, &cube([1., 1., 1.], 2.), golf_facets::FacetOp::Common)
        .expect("both are closed");
    let volume = common.body.volume().expect("the result is closed");
    assert!((volume - 1.).abs() <= FAR, "the volume is {volume}");
}

#[test]
fn each_shell_is_turned_outward_on_its_own() {
    let (big, small) = (cube([0., 0., 0.], 2.), cube([5., 0., 0.], 1.));
    let apart = joined(&big, &turned(&small))
        .outward()
        .expect("the indices are in range");
    assert_eq!(apart.triangles(), joined(&big, &small).triangles());
    // A hollow cube, its inner shell facing in, is right as it is, and right once turned out
    // where both its shells face the wrong way.
    let (outer, inner) = (cube([0., 0., 0.], 3.), cube([1., 1., 1.], 1.));
    let hollow = joined(&outer, &turned(&inner));
    let again = hollow.clone().outward().expect("the indices are in range");
    assert_eq!(again.triangles(), hollow.triangles());
    let inside_out = joined(&turned(&outer), &inner)
        .outward()
        .expect("the indices are in range");
    assert_eq!(inside_out.triangles(), hollow.triangles());
}

#[test]
fn a_file_with_no_vertices_is_refused_and_minus_zero_joins_zero() {
    let none = Err(FacetError::NoVertices);
    assert_eq!(
        golf_facets::read_stl(b"solid nothing\nendsolid nothing\n").map(|_| ()),
        none
    );
    let stl_text = stl(&cube([0., 0., 0.], 1.), false);
    assert_eq!(golf_facets::read_obj(&stl_text).map(|_| ()), none);
    let signed = stl_text.replace("vertex 0 0 0", "vertex -0 0 -0");
    let read = golf_facets::read_stl(signed.as_bytes()).expect("the file reads");
    assert_eq!((read.points().len(), read.is_closed()), (8, true));
}

#[test]
fn a_text_stl_facet_of_four_vertices_is_refused() {
    // A facet of four vertices then one of two, six vertices in all.
    let text = "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 1 1 0\n\
                vertex 0 1 0\nendloop\nendfacet\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\n\
                vertex 1 1 0\nendloop\nendfacet\nendsolid t\n";
    assert_eq!(
        golf_facets::read_stl(text.as_bytes()).map(|_| ()),
        Err(FacetError::Line(8))
    );
}

#[test]
fn a_binary_stl_file_of_the_wrong_length_says_so() {
    let mut bytes = vec![0xff; 80];
    bytes.extend(2u32.to_le_bytes());
    bytes.extend([0; 2 * 50 + 3]);
    assert_eq!(
        golf_facets::read_stl(&bytes).map(|_| ()),
        Err(FacetError::BinaryLength {
            bytes: 187,
            triangles: 2
        })
    );
}

#[test]
fn an_obj_polygon_that_is_not_convex_is_split_inside_its_outline() {
    // An L of three unit squares, from (0, 0) to (2, 2) less the square at (1, 1), a unit high,
    // each end one six-sided polygon.
    let outline = [(0., 0.), (2., 0.), (2., 1.), (1., 1.), (1., 2.), (0., 2.)];
    let mut text = String::new();
    for z in [0., 1.] {
        for (x, y) in outline {
            text.push_str(&format!("v {x} {y} {z}\n"));
        }
    }
    text.push_str("f 6 5 4 3 2 1\nf 7 8 9 10 11 12\n");
    for i in 1..=6 {
        let j = i % 6 + 1;
        text.push_str(&format!("f {i} {j} {} {}\n", j + 6, i + 6));
    }
    let body = golf_facets::read_obj(&text).expect("the file reads");
    assert!(body.is_closed());
    assert!((body.volume().expect("the L is closed") - 3.).abs() <= NEAR * 3.);
    assert!((body.area() - 14.).abs() <= NEAR * 14.);
    // Above the missing square, nearest the top of the L's upper arm.
    let near = body
        .closest(&Point3::new(1.3, 1.3, 1.5))
        .expect("it has triangles");
    assert!((near.distance - 0.34f64.sqrt()).abs() <= NEAR);
    assert!(body.contains(&Point3::new(0.5, 1.5, 0.5)));
    assert!(!body.contains(&Point3::new(1.5, 1.5, 0.5)));
}

#[test]
fn an_empty_result_is_fused_again() {
    let (a, b) = (cube([0., 0., 0.], 1.), cube([3., 0., 0.], 1.));
    let none = golf_facets::boolean(&a, &b, golf_facets::FacetOp::Common).expect("both are closed");
    assert!(none.body.triangles().is_empty());
    let fused = golf_facets::boolean(&none.body, &a, golf_facets::FacetOp::Fuse)
        .expect("an empty body is closed");
    assert_eq!(fused.body.volume(), Ok(1.));
    assert_eq!(fused.untraced(), 0);
    for op in [golf_facets::FacetOp::Cut, golf_facets::FacetOp::Common] {
        let result = golf_facets::boolean(&none.body, &a, op).expect("an empty body is closed");
        assert!(result.body.triangles().is_empty());
    }
}

#[test]
fn the_closest_point_is_on_the_nearest_triangle_from_outside_or_in() {
    let body = cube([0., 0., 0.], 1.);
    let outside = body
        .closest(&Point3::new(3., 0.5, 0.25))
        .expect("the body has triangles");
    assert!((outside.point - Point3::new(1., 0.5, 0.25)).length() <= NEAR);
    assert!((outside.distance - 2.).abs() <= NEAR);
    let inside = body
        .closest(&Point3::new(0.5, 0.5, 0.9))
        .expect("the body has triangles");
    assert!((inside.point - Point3::new(0.5, 0.5, 1.)).length() <= NEAR);
    assert!(body.contains(&Point3::new(0.5, 0.5, 0.9)));
    assert!(!body.contains(&Point3::new(1.5, 0.5, 0.5)));
}

#[test]
fn two_bodies_are_their_nearest_triangles_apart() {
    let a = cube([0., 0., 0.], 1.);
    assert!((a.distance(&cube([2., 0., 0.], 1.)) - 1.).abs() <= NEAR);
    assert_eq!(a.distance(&cube([0.5, 0.5, 0.5], 1.)), 0.);
    let diagonal = a.distance(&cube([2., 2., 2.], 1.));
    assert!((diagonal - 3f64.sqrt()).abs() <= NEAR);
}

#[test]
fn the_nearest_triangles_give_the_nearest_points_or_a_point_where_they_cross() {
    let a = cube([0., 0., 0.], 1.);
    let apart = a
        .nearest(&cube([2., 2., 2.], 1.))
        .expect("both bodies have triangles");
    assert_eq!(
        apart.points,
        [Point3::new(1., 1., 1.), Point3::new(2., 2., 2.)]
    );
    assert!((apart.distance - 3f64.sqrt()).abs() <= NEAR);
    let other = cube([0.5, 0.5, 0.5], 1.);
    let crossing = a.nearest(&other).expect("both bodies have triangles");
    assert_eq!(crossing.distance, 0.);
    assert_eq!(crossing.points[0], crossing.points[1]);
    for body in [&a, &other] {
        let on = body
            .closest(&crossing.points[0])
            .expect("the body has triangles");
        assert!(on.distance <= NEAR);
    }
    let empty = FacetBody::new(Vec::new(), Vec::new()).expect("nothing is in range");
    assert_eq!(a.nearest(&empty), None);
}

#[test]
fn near_lists_each_pair_of_triangles_within_the_distance_in_order() {
    let corners = |z: f64| {
        [
            Point3::new(0., 0., z),
            Point3::new(1., 0., z),
            Point3::new(0., 1., z),
        ]
    };
    let one = FacetBody::new(corners(0.).to_vec(), vec![[0, 1, 2]]).expect("in range");
    let stack = FacetBody::new(
        [3., 1., 2.].into_iter().flat_map(corners).collect(),
        vec![[0, 1, 2], [3, 4, 5], [6, 7, 8]],
    )
    .expect("in range");
    let near = one.near(&stack, 2.);
    assert_eq!(
        near.iter()
            .map(|n| (n.triangles, n.distance))
            .collect::<Vec<_>>(),
        [([0, 1], 1.), ([0, 2], 2.)]
    );
    assert_eq!(
        near[0].points,
        [Point3::new(0., 0., 0.), Point3::new(0., 0., 1.)]
    );
    assert_eq!(one.near(&stack, 0.5), []);
}

#[test]
fn an_stl_file_reads_with_its_points_shared() {
    let body = cube([0., 0., 0.], 2.);
    // A binary file: a header, the count, and per triangle a normal, three corners and two spare
    // bytes, little-endian.
    let mut bytes = vec![0u8; 80];
    bytes.extend((body.triangles().len() as u32).to_le_bytes());
    for t in body.triangles() {
        let [a, b, c] = t.map(|i| body.points()[i as usize]);
        let n = (b - a).cross(c - a).normalize();
        for p in [n, a, b, c] {
            for x in p.to_array() {
                bytes.extend((x as f32).to_le_bytes());
            }
        }
        bytes.extend([0, 0]);
    }
    let read = golf_facets::read_stl(&bytes).expect("the file reads");
    assert_eq!((read.points().len(), read.triangles().len()), (8, 12));
    assert!(read.is_closed());
    assert!((read.volume().expect("the cube is closed") - 8.).abs() <= NEAR * 8.);
    let text = "solid t\nfacet normal 0 0 -1\nouter loop\nvertex 0 0 0\nvertex 0 1 0\nvertex 1 0 0\nendloop\nendfacet\nfacet normal 0 -1 0\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 0 1\nendloop\nendfacet\nfacet normal -1 0 0\nouter loop\nvertex 0 0 0\nvertex 0 0 1\nvertex 0 1 0\nendloop\nendfacet\nfacet normal 1 1 1\nouter loop\nvertex 1 0 0\nvertex 0 1 0\nvertex 0 0 1\nendloop\nendfacet\nendsolid t\n";
    let tetra = golf_facets::read_stl(text.as_bytes()).expect("the text file reads");
    assert!(tetra.is_closed());
    assert!((tetra.volume().expect("the tetrahedron is closed") - 1. / 6.).abs() <= NEAR);
}

#[test]
fn an_obj_file_reads_its_polygons_as_triangles_and_its_groups_as_faces() {
    let text = "o box\nv 0 0 0\nv 1 0 0\nv 0 1 0\nv 1 1 0\nv 0 0 1\nv 1 0 1\nv 0 1 1\nv 1 1 1\n\
                f 1 3 4 2\nf 5 6 8 7\ng sides\nf 1/1 2/2 6/6 5/5\nf 3 7 8 4\nf 1 5 7 3\nf -7 -5 -1 -3\n";
    let body = golf_facets::read_obj(text).expect("the file reads");
    assert_eq!(body.triangles().len(), 12);
    assert!(body.is_closed());
    assert!((body.volume().expect("the box is closed") - 1.).abs() <= NEAR);
    let groups = body.groups().expect("the file has groups");
    assert_eq!((groups[0], groups[11]), (0, 1));
    let shifted = body.closest(&(Point3::new(0.5, 0.5, 0.5) + Vector3::new(0., 0., 2.)));
    assert!((shifted.expect("it has triangles").distance - 1.5).abs() <= NEAR);
}

#[test]
fn points_that_are_not_finite_are_refused_and_have_no_winding() {
    for x in [f64::NAN, f64::INFINITY] {
        let points = vec![Point3::ZERO, Point3::X, Point3::new(0., x, 0.)];
        assert_eq!(
            FacetBody::new(points, vec![[0, 1, 2]]).map(|_| ()),
            Err(FacetError::NotFinite { point: 2 })
        );
        let body = cube([0., 0., 0.], 1.);
        let p = Point3::new(0.5, x, 0.5);
        assert!(body.winding(&p).is_nan());
        assert!(!body.contains(&p));
    }
    let text = stl(&cube([0., 0., 0.], 1.), false).replacen("vertex 0 0 0", "vertex nan 0 0", 1);
    assert_eq!(
        golf_facets::read_stl(text.as_bytes()).map(|_| ()),
        Err(FacetError::NotFinite { point: 0 })
    );
}

#[test]
fn an_obj_face_with_a_repeated_corner_or_no_area_reads() {
    let tetrahedron = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nv 2 0 0\n\
                       f 1 3 2\nf 1 2 2 4\nf 1 4 3 1\nf 2 3 4\n";
    let body = golf_facets::read_obj(tetrahedron).expect("the file reads");
    // The third face's first corner repeats its last, so its triangle starts from its second.
    assert_eq!(
        body.triangles(),
        [[0, 2, 1], [0, 1, 3], [3, 2, 0], [1, 2, 3]]
    );
    assert!(body.is_closed());
    // Three corners on one line, as in STL, are a triangle.
    let flat = golf_facets::read_obj(&format!("{tetrahedron}f 1 2 5\n")).expect("the file reads");
    assert_eq!(flat.triangles().len(), 5);
    assert_eq!(flat.triangles()[4], [0, 1, 4]);
    // A face of two distinct corners gives no triangles.
    let line = golf_facets::read_obj(&format!("{tetrahedron}f 1 2 2\n")).expect("the file reads");
    assert_eq!(line.triangles(), body.triangles());
}

#[test]
fn a_small_polygon_far_from_the_origin_is_split_as_at_the_origin() {
    // A tilted L of three squares of side 1e-3.
    let (u, v) = (Vector3::new(1e-3, 0., 1e-3), Vector3::new(0., 1e-3, 0.));
    let outline = [(0., 0.), (2., 0.), (2., 1.), (1., 1.), (1., 2.), (0., 2.)];
    let split = |at: Point3| golf_facets::ear_clip(&outline.map(|(x, y)| at + u * x + v * y));
    let near = split(Point3::ZERO).expect("the L splits");
    assert_eq!(near.len(), 4);
    assert_eq!(split(Point3::new(1e7, -2e7, 3e7)), Some(near));
}

#[test]
fn a_polygon_on_a_line_is_split_as_a_fan() {
    // Corners on one line, whose summed cross products round to about 2e-16, not to zero.
    let (at, along) = (Point3::new(0.1, 0.7, 0.3), Vector3::new(0.1, 0.2, 0.3));
    let corners = [0., 1., 3., 2.].map(|k| at + along * k);
    assert_eq!(
        golf_facets::ear_clip(&corners),
        Some(vec![[0, 1, 2], [0, 2, 3]])
    );
    // A corner a little off the line gives the polygon an area, and its own split.
    let mut off = corners;
    off[2] += Vector3::new(0., 0., 1e-9);
    assert_eq!(
        golf_facets::ear_clip(&off),
        Some(vec![[3, 0, 1], [1, 2, 3]])
    );
}

#[test]
fn obj_faces_of_one_group_name_share_a_face_id() {
    let text = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\n\
                g bottom\nf 1 3 2\ng sides\nf 1 2 4\nf 1 4 3\ng bottom\nf 2 3 4\n";
    let body = golf_facets::read_obj(text).expect("the file reads");
    assert_eq!(body.groups(), Some([0, 1, 1, 0].as_slice()));
}

#[test]
fn a_triangle_naming_a_point_that_is_not_there_is_refused() {
    assert_eq!(
        FacetBody::new(vec![Point3::ZERO; 3], vec![[0, 1, 3]]).map(|_| ()),
        Err(FacetError::Index {
            triangle: 0,
            index: 3,
            points: 3,
        })
    );
}

#[test]
fn two_overlapping_cubes_fuse_share_and_cut_with_every_triangle_traced() {
    let (a, b) = (cube([0., 0., 0.], 2.), cube([1., 1., 1.], 2.));
    for (op, volume) in [
        (golf_facets::FacetOp::Fuse, 15.),
        (golf_facets::FacetOp::Common, 1.),
        (golf_facets::FacetOp::Cut, 7.),
    ] {
        let result = golf_facets::boolean(&a, &b, op).expect("the cubes are closed");
        assert!(result.body.is_closed());
        assert!(
            (result.body.volume().expect("the result is closed") - volume).abs() <= FAR * volume
        );
        assert_eq!(result.untraced(), 0);
        // A cut keeps the second cube's triangles inside the first, turned over.
        let turned = result
            .sources
            .iter()
            .flatten()
            .any(|s| s.operand == 1 && s.turned);
        assert_eq!(turned, op == golf_facets::FacetOp::Cut);
    }
}

#[test]
fn a_boolean_of_an_open_body_is_refused() {
    let body = cube([0., 0., 0.], 1.);
    let open = FacetBody::new(body.points().to_vec(), body.triangles()[1..].to_vec())
        .expect("the indices are in range");
    assert_eq!(
        golf_facets::boolean(&open, &body, golf_facets::FacetOp::Fuse)
            .map(|_| ())
            .err(),
        Some(FacetError::Open(3))
    );
}

/// The body with each triangle turned over.
fn turned(body: &FacetBody) -> FacetBody {
    FacetBody::new(
        body.points().to_vec(),
        body.triangles()
            .iter()
            .map(|&[p, q, r]| [p, r, q])
            .collect(),
    )
    .expect("the triangles name their points")
}

#[test]
fn a_boolean_of_a_body_inside_out_is_refused() {
    let (a, b) = (cube([0., 0., 0.], 1.), cube([0.5, 0.5, 0.5], 1.));
    let inside_out = turned(&a);
    for op in [
        golf_facets::FacetOp::Fuse,
        golf_facets::FacetOp::Common,
        golf_facets::FacetOp::Cut,
    ] {
        for (first, second) in [(&inside_out, &b), (&b, &inside_out)] {
            let result = golf_facets::boolean(first, second, op).map(|r| r.body.volume());
            assert_eq!(result, Err(FacetError::InsideOut(-1.)), "{op:?}");
        }
    }
}

#[test]
fn a_body_whose_volume_is_below_zero_by_rounding_is_not_inside_out() {
    let sheet = tilted_sheet();
    assert!(sheet.volume().expect("the sheet is closed") < 0.);
    let apart = cube([5., 0., 0.], 1.);
    let fuse = golf_facets::boolean(&sheet, &apart, golf_facets::FacetOp::Fuse)
        .expect("the sheet encloses nothing");
    assert!((fuse.body.volume().expect("the fuse is closed") - 1.).abs() <= NEAR);
    let common = golf_facets::boolean(&sheet, &apart, golf_facets::FacetOp::Common)
        .expect("the sheet encloses nothing");
    assert!(common.body.triangles().is_empty());
}

#[test]
fn a_body_with_a_shell_inside_out_is_refused_though_its_volume_is_positive() {
    // A cube with a shell turned inside out apart from it, so that its volume is positive.
    let a = joined(&cube([0., 0., 0.], 2.), &turned(&cube([10., 0., 0.], 1.)));
    assert!(a.volume().expect("both shells are closed") > 0.);
    // Around the turned shell only, so that the common would be that shell.
    let b = cube([9.3, -0.7, -0.6], 3.);
    let turned_shell = FacetIssue::Turned {
        triangle: 12,
        held: 0,
    };
    assert_eq!(
        golf_facets::boolean(&a, &b, golf_facets::FacetOp::Common).map(|_| ()),
        Err(FacetError::Operand {
            operand: 0,
            issue: turned_shell
        })
    );
    assert_eq!(
        golf_facets::boolean(&b, &a, golf_facets::FacetOp::Common).map(|_| ()),
        Err(FacetError::Operand {
            operand: 1,
            issue: turned_shell
        })
    );
}

#[test]
fn a_shell_nested_facing_the_same_way_as_the_one_holding_it_is_refused() {
    let (outer, inner) = (cube([0., 0., 0.], 3.), cube([1., 1., 1.], 1.));
    let tool = cube([1.5, 1.5, 1.5], 3.);
    assert_eq!(
        golf_facets::boolean(&joined(&outer, &inner), &tool, golf_facets::FacetOp::Common)
            .map(|_| ()),
        Err(FacetError::Operand {
            operand: 0,
            issue: FacetIssue::Turned {
                triangle: 12,
                held: 1
            }
        })
    );
    // Facing in, the inner shell is a hole: the common is the outer cube's corner from 1.5 to 3,
    // less the hole's from 1.5 to 2.
    let common = golf_facets::boolean(
        &joined(&outer, &turned(&inner)),
        &tool,
        golf_facets::FacetOp::Common,
    )
    .expect("the shells face the right way");
    let volume = common.body.volume().expect("the common is closed");
    assert!((volume - 3.25).abs() <= FAR, "{volume}");
}

#[test]
fn a_shell_enclosing_nothing_faces_neither_way() {
    // A sheet of two sides whose volume is below zero by rounding.
    let sheet = tilted_sheet();
    assert!(sheet.volume().expect("the sheet is closed") < 0.);
    assert_eq!(sheet.issues(), []);
    let fuse =
        golf_facets::checked_boolean(&sheet, &cube([5., 0., 0.], 1.), golf_facets::FacetOp::Fuse)
            .expect("the sheet encloses nothing");
    let volume = fuse.body.volume().expect("the fuse is closed");
    assert!((volume - 1.).abs() <= NEAR, "{volume}");
}

#[test]
fn a_checked_boolean_also_refuses_triangles_that_cross() {
    // Overlapping cubes as one body, neither's first corner inside the other, so that each shell
    // faces out for the shell test.
    let body = joined(&cube([0., 0., 0.], 1.), &cube([0.5, -0.5, 0.5], 1.));
    let tool = cube([0., 0., 0.], 2.);
    let first = *body.issues().first().expect("the cubes' triangles cross");
    assert!(matches!(first, FacetIssue::Crossing { .. }), "{first:?}");
    assert_eq!(
        golf_facets::checked_boolean(&tool, &body, golf_facets::FacetOp::Common).map(|_| ()),
        Err(FacetError::Operand {
            operand: 1,
            issue: first
        })
    );
    // On good operands it is the same as the Boolean.
    let a = cube([0., 0., 0.], 1.);
    let b = cube([0.5, 0.5, 0.5], 1.);
    for op in [
        golf_facets::FacetOp::Fuse,
        golf_facets::FacetOp::Common,
        golf_facets::FacetOp::Cut,
    ] {
        let plain = golf_facets::boolean(&a, &b, op).expect("the cubes are good operands");
        let checked =
            golf_facets::checked_boolean(&a, &b, op).expect("the cubes are good operands");
        assert_eq!(checked.body.points(), plain.body.points(), "{op:?}");
        assert_eq!(checked.body.triangles(), plain.body.triangles(), "{op:?}");
    }
}

/// One body holding both bodies' triangles, the second's after the first's.
fn joined(a: &FacetBody, b: &FacetBody) -> FacetBody {
    let n = a.points().len() as u32;
    FacetBody::new(
        a.points().iter().chain(b.points()).copied().collect(),
        a.triangles()
            .iter()
            .copied()
            .chain(b.triangles().iter().map(|t| t.map(|i| i + n)))
            .collect(),
    )
    .expect("the triangles name their points")
}

/// The tetrahedron with corners `p`, the last on the side of the first three that they turn
/// anticlockwise about.
fn tetrahedron(p: [[f64; 3]; 4]) -> FacetBody {
    FacetBody::new(
        p.map(Point3::from).to_vec(),
        vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
    )
    .expect("the triangles name their points")
}

#[test]
fn triangles_that_cross_are_issues() {
    let big = tetrahedron([[0., 0., 0.], [4., 0., 0.], [0., 4., 0.], [0., 0., 4.]]);
    // Inside the big one but for its last corner, which pokes out through the big one's first
    // triangle, at z = 0, so that the three triangles about that corner cross it.
    let poking = tetrahedron([
        [0.5, 0.5, 1.],
        [0.5, 1.5, 1.],
        [1.5, 0.5, 1.],
        [1., 1., -1.],
    ]);
    assert!(poking.volume().expect("the tetrahedron is closed") > 0.);
    let body = joined(&big, &poking);
    assert!(body.is_closed());
    assert_eq!(
        body.issues(),
        [[0, 5], [0, 6], [0, 7]].map(|triangles| FacetIssue::Crossing { triangles })
    );
    assert_eq!(big.issues(), []);
    // Two triangles across each other in one plane, as a star, each a closed sheet of two sides.
    let sheet = |p: [[f64; 3]; 3]| {
        FacetBody::new(p.map(Point3::from).to_vec(), vec![[0, 1, 2], [0, 2, 1]])
            .expect("the triangles name their points")
    };
    let up = sheet([[0., 0., 0.], [4., 0., 0.], [2., 3., 0.]]);
    let down = sheet([[0., 2., 0.], [2., -1., 0.], [4., 2., 0.]]);
    assert_eq!(
        joined(&up, &down).issues(),
        [[0, 2], [0, 3], [1, 2], [1, 3]].map(|triangles| FacetIssue::Crossing { triangles })
    );
}

#[test]
fn shells_facing_the_wrong_way_for_their_nesting_are_issues() {
    let (outer, inner) = (cube([0., 0., 0.], 3.), cube([1., 1., 1.], 1.));
    assert_eq!(joined(&outer, &turned(&inner)).issues(), []);
    assert_eq!(
        joined(&outer, &inner).issues(),
        [FacetIssue::Turned {
            triangle: 12,
            held: 1
        }]
    );
    assert_eq!(
        turned(&outer).issues(),
        [FacetIssue::Turned {
            triangle: 0,
            held: 0
        }]
    );
    // Apart, both face out.
    assert_eq!(joined(&outer, &cube([5., 0., 0.], 1.)).issues(), []);
}

/// A cube from -1 to 1, and a tetrahedron inside it with a corner at `(x, 0, 0)`, whose volume,
/// 1.7e-13, is below the rounding of the cube's volume but far above that of its own.
fn cube_and_small_tetrahedron(x: f64) -> (FacetBody, FacetBody) {
    let small = tetrahedron([
        [x, 0., 0.],
        [x + 1e-4, 0., 0.],
        [x, 1e-4, 0.],
        [x, 0., 1e-4],
    ]);
    assert!(small.volume().expect("the tetrahedron is closed") > 0.);
    (cube([-1., -1., -1.], 2.), small)
}

#[test]
fn a_small_shell_faces_the_way_its_own_volume_says() {
    for x in [0., 0.9] {
        let (outer, small) = cube_and_small_tetrahedron(x);
        assert_eq!(
            joined(&outer, &small).issues(),
            [FacetIssue::Turned {
                triangle: 12,
                held: 1
            }]
        );
        assert_eq!(joined(&outer, &turned(&small)).issues(), []);
    }
}

#[test]
fn a_small_void_belongs_to_the_solid_around_it() {
    for x in [0., 0.9] {
        let (outer, small) = cube_and_small_tetrahedron(x);
        let solids = joined(&outer, &turned(&small))
            .solids()
            .expect("the body is closed");
        assert_eq!(solids, [(0..16).collect::<Vec<_>>()]);
    }
}

#[test]
fn face_ids_must_be_one_per_triangle() {
    assert_eq!(
        cube([0., 0., 0.], 1.).with_groups(vec![0; 11]).map(|_| ()),
        Err(FacetError::Groups {
            groups: 11,
            triangles: 12
        })
    );
}

#[test]
fn a_ray_through_an_edge_is_tried_again_along_another() {
    let body = cube([0., 0., 0.], 1.);
    // Points from which the first ray direction meets the middle of the top face, on the
    // diagonal its two triangles share.
    let first = Vector3::new(0.577, 0.613, 0.539).normalize();
    let target = Point3::new(0.5, 0.5, 1.);
    // Counted by a ray, the winding is a whole number, which the solid angles are only near.
    assert_eq!(body.winding(&(target - first * 0.5)), 1.);
    assert_eq!(body.winding(&(target - first * 3.)), 0.);
}

#[test]
fn an_open_body_winds_by_the_solid_angle_it_covers() {
    let closed = cube([0., 0., 0.], 1.);
    // Without the bottom face, which covers a sixth of all directions from the middle.
    let open = FacetBody::new(closed.points().to_vec(), closed.triangles()[2..].to_vec())
        .expect("the indices are in range");
    assert!(!open.is_closed());
    let winding = open.winding(&Point3::new(0.5, 0.5, 0.5));
    assert!((winding - 5. / 6.).abs() <= NEAR, "{winding}");
}

#[test]
fn an_inside_out_obj_file_is_turned_over_when_read() {
    let text = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 3\nf 1 4 2\nf 1 3 4\nf 2 4 3\n";
    let body = golf_facets::read_obj(text).expect("the file reads");
    assert_eq!(
        body.triangles(),
        [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]
    );
    assert!((body.volume().expect("the tetrahedron is closed") - 1. / 6.).abs() <= NEAR);
}

#[test]
fn a_boolean_of_flat_triangles_lies_on_its_sources_and_repeats() {
    let (a, b) = (cube([0., 0., 0.], 2.), cube([1., 1., 1.], 2.));
    let first = golf_facets::boolean(&a, &b, golf_facets::FacetOp::Fuse).expect("both are closed");
    assert!(first.sources.iter().all(|s| s.is_some_and(|s| s.exact)));
    let again = golf_facets::boolean(&a, &b, golf_facets::FacetOp::Fuse).expect("both are closed");
    assert_eq!(
        (first.body.points(), first.body.triangles(), &first.sources),
        (again.body.points(), again.body.triangles(), &again.sources)
    );
}

/// A sphere of radius 1 about `centre`, of `around` sides and `up` bands, each triangle
/// anticlockwise from outside.
fn sphere(centre: [f64; 3], around: u32, up: u32) -> FacetBody {
    let ring = |band: u32| {
        let polar = PI * f64::from(band) / f64::from(up);
        (0..around).map(move |j| {
            let turn = TAU * f64::from(j) / f64::from(around);
            Point3::new(
                centre[0] + polar.sin() * turn.cos(),
                centre[1] + polar.sin() * turn.sin(),
                centre[2] - polar.cos(),
            )
        })
    };
    let poles = [-1., 1.].map(|z| Point3::new(centre[0], centre[1], centre[2] + z));
    let points = poles.into_iter().chain((1..up).flat_map(ring)).collect();
    // The point `j` round band `band`, from 1 to `up - 1`.
    let at = |band: u32, j: u32| 2 + (band - 1) * around + j % around;
    let bands = (1..up - 1).flat_map(|b| {
        (0..around).flat_map(move |j| {
            let (l0, l1, u0, u1) = (at(b, j), at(b, j + 1), at(b + 1, j), at(b + 1, j + 1));
            [[l0, l1, u1], [l0, u1, u0]]
        })
    });
    let triangles = (0..around)
        .flat_map(|j| {
            [
                [0, at(1, j + 1), at(1, j)],
                [1, at(up - 1, j), at(up - 1, j + 1)],
            ]
        })
        .chain(bands)
        .collect();
    FacetBody::new(points, triangles).expect("the sphere's indices are in range")
}

#[test]
fn repeated_booleans_of_two_spheres_give_the_same_result() {
    let a = sphere([0., 0., 0.], 32, 16);
    let b = sphere([0.4, 0.3, 0.2], 24, 12);
    assert!(a.volume().expect("the sphere is closed") > 0.);
    for op in [
        golf_facets::FacetOp::Fuse,
        golf_facets::FacetOp::Common,
        golf_facets::FacetOp::Cut,
    ] {
        let first = golf_facets::boolean(&a, &b, op).expect("the spheres are closed");
        let again = golf_facets::boolean(&a, &b, op).expect("the spheres are closed");
        assert_eq!(
            (first.body.points(), first.body.triangles(), &first.sources),
            (again.body.points(), again.body.triangles(), &again.sources),
            "{op:?}"
        );
    }
}

#[test]
fn an_empty_fuse_of_bodies_that_are_not_empty_is_refused() {
    // Two closed sheets of two sides each, which enclose nothing.
    let sheet = |z: f64| {
        let p = [[0., 0., z], [1., 0., z], [0., 1., z]];
        FacetBody::new(p.map(Point3::from).to_vec(), vec![[0, 1, 2], [0, 2, 1]])
            .expect("the triangles name their points")
    };
    assert_eq!(
        golf_facets::boolean(&sheet(0.), &sheet(1.), golf_facets::FacetOp::Fuse).map(|_| ()),
        Err(FacetError::EmptyResult)
    );
}

#[test]
fn each_solid_is_an_outer_shell_with_the_voids_it_holds_nearest() {
    // A cube holding a void holding an island, and a cube apart.
    let body = joined(
        &joined(
            &joined(&cube([0., 0., 0.], 10.), &turned(&cube([2., 2., 2.], 6.))),
            &cube([4., 4., 4.], 2.),
        ),
        &cube([20., 0., 0.], 1.),
    );
    let solids = body.solids().expect("the body is closed");
    let volumes = solids
        .iter()
        .map(|triangles| {
            let solid = body
                .keep_triangles(triangles)
                .expect("the triangles are the body's");
            assert!(solid.is_closed());
            solid.volume().expect("a solid is closed")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        solids.iter().map(Vec::len).collect::<Vec<_>>(),
        [24, 12, 12]
    );
    for (found, expected) in volumes.into_iter().zip([1000. - 216., 8., 1.]) {
        assert!(
            (found - expected).abs() <= NEAR * expected,
            "{found} for {expected}"
        );
    }
}

#[test]
fn an_open_body_has_no_solids() {
    let cube = cube([0., 0., 0.], 1.);
    let open = cube
        .keep_triangles(&(1..cube.triangles().len()).collect::<Vec<_>>())
        .expect("the triangles are the cube's");
    assert_eq!(open.solids(), Err(FacetError::NotClosed(3)));
}

/// Whether no point lies above any triangle of `hull`'s plane, by more than `slack`.
fn holds_all(hull: &FacetBody, points: &[Point3], slack: f64) -> bool {
    (0..hull.triangles().len()).all(|t| {
        let [a, b, c] = hull.triangle(t);
        let normal = (b - a).cross(c - a).normalize();
        points.iter().all(|p| normal.dot(*p - a) <= slack)
    })
}

#[test]
fn the_hull_of_a_cube_s_corners_and_points_inside_and_on_it_is_the_cube() {
    let mut points = cube([1., 2., 3.], 2.).points().to_vec();
    // The middle, the middle of each side and each edge, and repeats.
    points.extend((0..27).map(|i| {
        Point3::new(
            1. + f64::from(i % 3),
            2. + f64::from((i / 3) % 3),
            3. + f64::from(i / 9),
        )
    }));
    points.extend(points.clone());
    let hull = golf_facets::convex_hull(&points).expect("the points are not flat");
    assert_eq!(hull.points().len(), 8);
    assert_eq!(hull.triangles().len(), 12);
    assert!(hull.is_closed());
    assert!((hull.volume().expect("the hull is closed") - 8.).abs() <= NEAR * 8.);
    assert!(holds_all(&hull, &points, 0.));
}

#[test]
fn every_point_on_a_sphere_is_a_corner_of_their_hull() {
    // Points spread over the unit sphere, and as many inside it.
    let count = 500;
    let golden = PI * (3. - 5_f64.sqrt());
    let on = (0..count)
        .map(|i| {
            let z = 1. - 2. * (f64::from(i) + 0.5) / f64::from(count);
            let r = (1. - z * z).sqrt();
            let t = golden * f64::from(i);
            Point3::new(r * t.cos(), r * t.sin(), z)
        })
        .collect::<Vec<_>>();
    let mut points = on.clone();
    points.extend(on.iter().map(|p| *p * 0.5));
    let hull = golf_facets::convex_hull(&points).expect("the points are not flat");
    assert_eq!(hull.points().len(), on.len());
    // A closed surface of triangles with every corner shared by three or more has twice as many
    // triangles as corners, less four.
    assert_eq!(hull.triangles().len(), 2 * on.len() - 4);
    assert!(hull.is_closed());
    assert!(holds_all(&hull, &points, NEAR));
}

#[test]
fn a_long_thin_plate_with_many_points_on_its_sides_is_its_box() {
    // Many points in each side's plane give thin triangles; each point is still on the hull.
    let (long, wide, thick) = (1000., 10., 1.);
    let points = (0..=200)
        .flat_map(|i| {
            (0..=4).flat_map(move |j| {
                (0..=1).map(move |k| {
                    Point3::new(
                        long * f64::from(i) / 200.,
                        wide * f64::from(j) / 4.,
                        thick * f64::from(k),
                    )
                })
            })
        })
        .collect::<Vec<_>>();
    let hull = golf_facets::convex_hull(&points).expect("the points are not flat");
    assert!(hull.is_closed());
    let volume = long * wide * thick;
    assert!((hull.volume().expect("the hull is closed") - volume).abs() <= FAR * volume);
    assert!(holds_all(&hull, &points, FAR * long));
    assert!(
        points
            .iter()
            .all(|p| hull.closest(p).is_some_and(|c| c.distance <= FAR * long))
    );
}

#[test]
fn points_in_one_plane_have_no_hull_and_points_not_finite_are_refused() {
    let flat = (0..10)
        .map(|i| Point3::new(f64::from(i), f64::from(i * i), 2. * f64::from(i)))
        .collect::<Vec<_>>();
    assert_eq!(
        golf_facets::convex_hull(&flat).err(),
        Some(FacetError::Flat)
    );
    let few = cube([0.; 3], 1.).points()[..3].to_vec();
    assert_eq!(golf_facets::convex_hull(&few).err(), Some(FacetError::Flat));
    assert_eq!(golf_facets::convex_hull(&[]).err(), Some(FacetError::Flat));
    let mut bad = cube([0.; 3], 1.).points().to_vec();
    bad[5].y = f64::NAN;
    assert_eq!(
        golf_facets::convex_hull(&bad).err(),
        Some(FacetError::NotFinite { point: 5 })
    );
}
