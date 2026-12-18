/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The mesh faces part of the contract in src/intersect/CONTRACT.md.

use core::f64::consts::TAU;

use golf_core::geometry::FaceGeometry;
use golf_core::geometry::MeshPatch;
use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_facets::FacetBody;
use golf_spaces::Isometry3;
use golf_spaces::Point3;

/// How near a section's point must be to both faces, where both are flat there.
const ON: f64 = 1e-12;

/// The side of a prism of `n` sides round the z axis, radius 1, from z = 0 to 1.
fn prism_side(n: u32) -> MeshPatch {
    let mut points = Vec::new();
    for z in [0., 1.] {
        for k in 0..n {
            let a = TAU * f64::from(k) / f64::from(n);
            points.push(Point3::new(a.cos(), a.sin(), z));
        }
    }
    let triangles = (0..n)
        .flat_map(|k| {
            let j = (k + 1) % n;
            [[k, j, j + n], [k, j + n, k + n]]
        })
        .collect();
    MeshPatch::new(FacetBody::new(points, triangles).expect("the indices are in range"))
}

/// A box's faces by their place in key order, as golf_ops' contract gives it: y = 0, x = its width,
/// y = its depth, x = 0, the bottom, the top.
const BOX_Y0: usize = 0;
const BOX_BOTTOM: usize = 4;
/// A cylinder's faces: its side, its bottom, then its top.
const CYLINDER_SIDE: usize = 0;
const CYLINDER_TOP: usize = 2;

/// The face at place `i` in `part`'s key order, with its surface and domain.
fn face_of(part: &Part, i: usize) -> (Placed<Surface>, golf_core::geometry::Domain) {
    let f = part.faces().nth(i).expect("the part has the face").0;
    let view = part.face(f).expect("it exists");
    let held = view.domain().expect("it has a domain");
    let domain = held.parametric().expect("a surface");
    (
        view.surface()
            .expect("the placed face has a frame")
            .retained(),
        domain.domain.as_ref().clone(),
    )
}

/// The sections of a meeting with no triangle on the other face.
fn sections(
    meeting: Result<golf_core::intersect::MeshMeeting, golf_core::intersect::IntersectError>,
) -> Vec<golf_core::intersect::MeshSection> {
    let meeting = meeting.expect("the faces meet");
    assert_eq!(meeting.coincident, Vec::<usize>::new());
    meeting.sections
}

/// A mesh patch of the given triangles.
fn patch_of(points: Vec<Point3>, triangles: Vec<[u32; 3]>) -> MeshPatch {
    MeshPatch::new(FacetBody::new(points, triangles).expect("the indices are in range"))
}

/// The sphere of `radius` about the origin, as a face.
fn ball(radius: f64) -> (Placed<Surface>, golf_core::geometry::Domain) {
    let ball = golf_ops::sphere(radius).expect("the sphere is valid").0;
    face_of(&ball, 0)
}

fn moved_box(size: [f64; 3], at: [f64; 3]) -> Part {
    let mut target = golf_ops::cuboid(size[0], size[1], size[2])
        .expect("the box is valid")
        .0;
    target
        .edit(|op| op.move_by(&Isometry3::translation(at[0], at[1], at[2])))
        .expect("the fixture movement is rigid");
    target
}

#[test]
fn a_plane_cuts_a_faceted_cylinder_in_one_closed_polygon_on_both() {
    let patch = prism_side(64);
    let slab = moved_box([10., 10., 1.], [-5., -5., 0.3]);
    let (surface, domain) = face_of(&slab, BOX_BOTTOM);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let sections = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other,
        1e-6,
    ));
    assert_eq!(sections.len(), 1);
    let s = &sections[0];
    assert!(s.closed);
    for p in &s.points {
        assert!((p.z - 0.3).abs() <= ON);
        let near = patch.facets().closest(p).expect("the patch has triangles");
        assert!(near.distance <= ON);
    }
    // The pcurve meets each corner where the polyline is there.
    let line = golf_core::geometry::Polyline::new(s.points.clone()).expect("the points are apart");
    for &t in line.corners() {
        let uv = s.pcurve.point(Umm(t));
        let on_plane = surface.isometry * surface.geometry.point(uv);
        assert!((on_plane - line.point(Umm(t))).length() <= 1e-9);
    }
}

#[test]
fn a_section_is_cut_where_it_leaves_the_other_face() {
    let patch = prism_side(64);
    let strip = moved_box([2., 1., 1.], [0., -0.5, 0.3]);
    let (surface, domain) = face_of(&strip, BOX_BOTTOM);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let sections = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other,
        1e-6,
    ));
    assert_eq!(sections.len(), 1);
    let s = &sections[0];
    assert!(!s.closed);
    let [first, last] = [s.points[0], s.points[s.points.len() - 1]];
    assert!((first.y.abs() - 0.5).abs() <= 1e-9 && (last.y.abs() - 0.5).abs() <= 1e-9);
    assert!(first.y * last.y < 0.);
}

#[test]
fn a_sphere_cuts_a_flat_mesh_in_a_circle_refined_to_the_tolerance() {
    // A grid of squares over [-3, 3]², each two triangles.
    let n = 12u32;
    let points = (0..=n)
        .flat_map(|j| {
            (0..=n).map(move |i| {
                Point3::new(
                    -3. + 6. * f64::from(i) / f64::from(n),
                    -3. + 6. * f64::from(j) / f64::from(n),
                    0.,
                )
            })
        })
        .collect();
    let at = |i: u32, j: u32| j * (n + 1) + i;
    let triangles = (0..n)
        .flat_map(|j| {
            (0..n).flat_map(move |i| {
                [
                    [at(i, j), at(i + 1, j), at(i + 1, j + 1)],
                    [at(i, j), at(i + 1, j + 1), at(i, j + 1)],
                ]
            })
        })
        .collect();
    let patch =
        MeshPatch::new(FacetBody::new(points, triangles).expect("the indices are in range"));
    let ball = golf_ops::sphere(2.).expect("the sphere is valid").0;
    let (surface, domain) = face_of(&ball, 0);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let tolerance = 1e-4;
    let sections = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other,
        tolerance,
    ));
    assert_eq!(sections.len(), 1);
    let s = &sections[0];
    assert!(s.closed);
    for w in s.points.windows(2) {
        assert!((w[0].length() - 2.).abs() <= 1e-9);
        let middle = (w[0] + w[1]) / 2.;
        assert!(2. - middle.length() <= tolerance);
    }
}

#[test]
fn a_sphere_meets_one_large_triangle_in_a_circle_inside_it() {
    let patch = patch_of(
        vec![
            Point3::new(-4., -4., 0.),
            Point3::new(4., -4., 0.),
            Point3::new(0., 4., 0.),
        ],
        vec![[0, 1, 2]],
    );
    let (surface, domain) = ball(1.);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let tolerance = 1e-4;
    let found = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other,
        tolerance,
    ));
    assert_eq!(found.len(), 1);
    assert!(found[0].closed);
    for w in found[0].points.windows(2) {
        assert!((w[0].length() - 1.).abs() <= ON && w[0].z.abs() <= ON);
        let middle = (w[0] + w[1]) / 2.;
        assert!(1. - middle.length() <= tolerance);
    }
}

#[test]
fn a_sphere_meets_a_square_of_two_triangles_in_one_circle_crossing_their_edge_twice() {
    let patch = patch_of(
        vec![
            Point3::new(-3., -3., 0.),
            Point3::new(3., -3., 0.),
            Point3::new(3., 3., 0.),
            Point3::new(-3., 3., 0.),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    let (surface, domain) = ball(2.);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let found = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other,
        1e-4,
    ));
    assert_eq!(found.len(), 1);
    let s = &found[0];
    assert!(s.closed);
    // Through the shared edge, the diagonal x = y, at (±√2, ±√2).
    let root2 = 2f64.sqrt();
    for want in [
        Point3::new(root2, root2, 0.),
        Point3::new(-root2, -root2, 0.),
    ] {
        assert!(
            s.points.iter().any(|p| (p - want).length() <= ON),
            "no corner at {want}"
        );
    }
    assert!(s.points.iter().all(|p| (p.length() - 2.).abs() <= ON));
}

#[test]
fn a_section_through_a_mesh_corner_is_one_polyline() {
    // Four triangles round the origin, their edges along the diagonals, and the plane y = 0, which
    // crosses the right and left triangles and only touches the others at the origin.
    let patch = patch_of(
        vec![
            Point3::new(0., 0., 0.),
            Point3::new(1., 1., 0.),
            Point3::new(-1., 1., 0.),
            Point3::new(-1., -1., 0.),
            Point3::new(1., -1., 0.),
        ],
        vec![[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 1]],
    );
    let wall = moved_box([4., 4., 4.], [-2., 0., -2.]);
    let (surface, domain) = face_of(&wall, BOX_Y0);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let found = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other,
        1e-6,
    ));
    assert_eq!(found.len(), 1);
    let s = &found[0];
    assert!(!s.closed);
    // From one side through the corner at the origin to the other.
    let ends = [s.points[0], s.points[s.points.len() - 1]];
    assert!(
        ends.iter()
            .all(|p| (p.x.abs() - 1.).abs() <= ON && p.y.abs() <= ON)
    );
    assert!(ends[0].x * ends[1].x < 0.);
    assert!(s.points.iter().any(|p| p.length() <= ON));
}

#[test]
fn a_cylinder_crossing_one_mesh_edge_four_times_gives_two_sections() {
    // A strip of four triangles in the plane z = 0.5, two either side of the edge from (0, -3) to
    // (0, 3), and a cylinder of radius 2 about the x axis, which meets the plane where
    // y = ±√3.75: it crosses that edge twice, each crossing shared by a piece either side.
    let patch = patch_of(
        vec![
            Point3::new(-1., -3., 0.5),
            Point3::new(0., -3., 0.5),
            Point3::new(0., 3., 0.5),
            Point3::new(-1., 3., 0.5),
            Point3::new(1., -3., 0.5),
            Point3::new(1., 3., 0.5),
        ],
        vec![[0, 1, 2], [0, 2, 3], [1, 4, 5], [1, 5, 2]],
    );
    let rod = {
        let mut part = golf_ops::cylinder(2., 4.).expect("the cylinder is valid").0;
        part.edit(|op| {
            op.move_by(&Isometry3::rotation(
                golf_spaces::Vector3::Y * core::f64::consts::FRAC_PI_2,
            ))
        })
        .expect("the fixture movement is rigid");
        part.edit(|op| op.move_by(&Isometry3::translation(-2., 0., 0.)))
            .expect("the fixture movement is rigid");
        part
    };
    let (surface, domain) = face_of(&rod, CYLINDER_SIDE);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let found = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other,
        1e-6,
    ));
    // Two lines along x, at y = ±√3.75, each running across both triangles of the strip.
    assert_eq!(found.len(), 2);
    let y = 3.75f64.sqrt();
    for s in &found {
        assert!(!s.closed);
        let side = s.points[0].y.signum();
        assert!(
            s.points
                .iter()
                .all(|p| (p.y - side * y).abs() <= 1e-9 && (p.z - 0.5).abs() <= ON)
        );
        let xs = s.points.iter().map(|p| p.x).collect::<Vec<_>>();
        let (lo, hi) = xs
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &x| {
                (a.min(x), b.max(x))
            });
        assert!((lo + 1.).abs() <= 1e-9 && (hi - 1.).abs() <= 1e-9);
    }
}

#[test]
fn a_mesh_face_on_the_other_faces_plane_is_coincident() {
    let flat = patch_of(
        vec![
            Point3::new(0., 0., 0.3),
            Point3::new(1., 0., 0.3),
            Point3::new(1., 1., 0.3),
        ],
        vec![[0, 1, 2]],
    );
    let slab = moved_box([10., 10., 1.], [-5., -5., 0.3]);
    let (surface, domain) = face_of(&slab, BOX_BOTTOM);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let meeting =
        golf_core::intersect::mesh_face(&flat, &golf_spaces::Rigid::IDENTITY, other, 1e-6)
            .expect("the faces meet");
    assert_eq!(meeting.coincident, vec![0]);
    assert_eq!(meeting.sections.len(), 0);
}

/// The face of `part` whose surface `kind` accepts, with its surface and domain.
fn face_on(
    part: &Part,
    kind: fn(&Surface) -> bool,
) -> (Placed<Surface>, golf_core::geometry::Domain) {
    let faces = part.faces().map(|(f, _)| f).collect::<Vec<FaceKey>>();
    let f = faces
        .into_iter()
        .find(|&f| kind(part.face(f).expect("it exists").surface_local().geometry))
        .expect("the face is there");
    let view = part.face(f).expect("it exists");
    let held = view.domain().expect("it has a domain");
    let domain = held.parametric().expect("a surface");
    (
        view.surface()
            .expect("the placed face has a frame")
            .retained(),
        domain.domain.as_ref().clone(),
    )
}

/// How far `p` is from `surface`, by projecting onto it.
fn off(surface: &Placed<Surface>, p: &Point3) -> f64 {
    let local = surface.isometry.inverse_transform_point(*p);
    let uv = surface
        .geometry
        .project(&local, None)
        .expect("the point projects");
    (surface.geometry.point(uv) - local).length()
}

/// Checks a marched section: its points and its chords' middles are within `tolerance` of the
/// cone, and its points within it of the mesh.
fn on_the_cone(
    s: &golf_core::intersect::MeshSection,
    cone: &Placed<Surface>,
    patch: &MeshPatch,
    tolerance: f64,
) {
    let n = s.points.len();
    for k in 0..n - usize::from(!s.closed) {
        let (p, q) = (s.points[k], s.points[(k + 1) % n]);
        assert!(off(cone, &p) <= tolerance, "{p} is off the cone");
        let middle = (p + q) / 2.;
        assert!(
            off(cone, &middle) <= tolerance,
            "the chord's middle {middle} is {} off the cone",
            off(cone, &middle)
        );
        let near = patch.facets().closest(&p).expect("the patch has triangles");
        assert!(near.distance <= tolerance, "{p} is off the mesh");
    }
}

#[test]
fn a_cone_poking_through_a_faceted_cylinder_meets_it_in_one_closed_section() {
    // A cone along x, from radius 0.15 inside the cylinder to 0.3 outside it, through its side at
    // half its height: marched against each triangle's plane.
    let cone = {
        let mut part = golf_ops::cone(0.15, 0.3, 2.).expect("the cone is valid").0;
        part.edit(|op| {
            op.move_by(&Isometry3::rotation(
                golf_spaces::Vector3::Y * core::f64::consts::FRAC_PI_2,
            ))
        })
        .expect("the fixture movement is rigid");
        part.edit(|op| op.move_by(&Isometry3::translation(0.3, 0., 0.5)))
            .expect("the fixture movement is rigid");
        part
    };
    let (surface, domain) = face_on(&cone, |s| matches!(s, Surface::Cone(_)));
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let tolerance = 1e-6;
    for sides in [16, 64] {
        let patch = prism_side(sides);
        let found = sections(golf_core::intersect::mesh_face(
            &patch,
            &golf_spaces::Rigid::IDENTITY,
            other.clone(),
            tolerance,
        ));
        assert_eq!(found.len(), 1, "{sides} sides");
        assert!(found[0].closed, "{sides} sides");
        on_the_cone(&found[0], &surface, &patch, tolerance);
    }
}

#[test]
fn a_tilted_cone_meets_a_square_of_two_triangles_in_one_closed_section() {
    // Tilted, the cone meets the plane z = 0 in a loop crossing the triangles' shared diagonal
    // twice, so that one triangle's piece runs past where its marched loop starts.
    let patch = patch_of(
        vec![
            Point3::new(-3., -3., 0.),
            Point3::new(3., -3., 0.),
            Point3::new(3., 3., 0.),
            Point3::new(-3., 3., 0.),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    let cone = {
        let mut part = golf_ops::cone(0.5, 1.5, 2.).expect("the cone is valid").0;
        part.edit(|op| op.move_by(&Isometry3::translation(0., 0., -1.)))
            .expect("the fixture movement is rigid");
        part.edit(|op| op.move_by(&Isometry3::rotation(golf_spaces::Vector3::X * 0.3)))
            .expect("the fixture movement is rigid");
        part
    };
    let (surface, domain) = face_on(&cone, |s| matches!(s, Surface::Cone(_)));
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let tolerance = 1e-6;
    let found = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other,
        tolerance,
    ));
    assert_eq!(found.len(), 1);
    assert!(found[0].closed);
    on_the_cone(&found[0], &surface, &patch, tolerance);
}

#[test]
fn a_section_leaving_the_other_face_past_a_corner_just_outside_it_ends_on_its_edge() {
    // An upright strip in the plane x = 1, its middle column of corners 1e-9 past the other face's
    // edge at y = 0.5: within the tolerance of the face, but outside it.
    let edge = 0.5 + 1e-9;
    let patch = patch_of(
        vec![
            Point3::new(1., -3., 0.),
            Point3::new(1., edge, 0.),
            Point3::new(1., 3., 0.),
            Point3::new(1., -3., 1.),
            Point3::new(1., edge, 1.),
            Point3::new(1., 3., 1.),
        ],
        vec![[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]],
    );
    let strip = moved_box([2., 1., 1.], [0., -0.5, 0.3]);
    let (surface, domain) = face_of(&strip, BOX_BOTTOM);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let tolerance = 1e-6;
    let found = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other,
        tolerance,
    ));
    assert_eq!(found.len(), 1);
    let s = &found[0];
    assert!(!s.closed);
    // From the face's edge at y = -0.5 to its edge at y = 0.5, short of the corner just past it.
    let mut ys = [s.points[0].y, s.points[s.points.len() - 1].y];
    ys.sort_by(f64::total_cmp);
    assert!((ys[0] + 0.5).abs() <= ON, "{ys:?}");
    assert!((ys[1] - 0.5).abs() <= ON, "{ys:?}");
}

#[test]
fn only_triangles_on_the_other_face_are_coincident() {
    // The top of a cylinder of radius 2 at z = 1, a disc; triangles on its plane outside the disc
    // and inside it, and one standing across the plane inside the disc.
    let rod = golf_ops::cylinder(2., 1.).expect("the cylinder is valid").0;
    let (surface, domain) = face_of(&rod, CYLINDER_TOP);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let patch = patch_of(
        vec![
            Point3::new(1.7, 1.7, 1.),
            Point3::new(1.95, 1.7, 1.),
            Point3::new(1.7, 1.95, 1.),
            Point3::new(0., 0., 0.5),
            Point3::new(1., 0., 0.5),
            Point3::new(0., 0., 1.5),
            Point3::new(-1., -1., 1.),
            Point3::new(-0.5, -1., 1.),
            Point3::new(-1., -0.5, 1.),
        ],
        vec![[0, 1, 2], [3, 4, 5], [6, 7, 8]],
    );
    let meeting =
        golf_core::intersect::mesh_face(&patch, &golf_spaces::Rigid::IDENTITY, other, 1e-6)
            .expect("the faces meet");
    assert_eq!(meeting.coincident, vec![2]);
    assert_eq!(meeting.sections.len(), 1);
}

#[test]
fn a_section_needing_too_many_points_for_the_tolerance_is_unresolved() {
    // A circle of radius 1 inside one triangle, sampled to 1e-15: tens of millions of chords.
    let patch = patch_of(
        vec![
            Point3::new(-4., -4., 0.),
            Point3::new(4., -4., 0.),
            Point3::new(0., 4., 0.),
        ],
        vec![[0, 1, 2]],
    );
    let (surface, domain) = ball(1.);
    let other = FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    let found =
        golf_core::intersect::mesh_face(&patch, &golf_spaces::Rigid::IDENTITY, other, 1e-15);
    assert!(
        matches!(
            found,
            Err(golf_core::intersect::IntersectError::Unresolved(_))
        ),
        "{found:?}"
    );
}

#[test]
fn a_tolerance_that_is_not_finite_and_above_zero_is_refused_and_the_default_is_the_base() {
    let patch = prism_side(64);
    let slab = moved_box([10., 10., 1.], [-5., -5., 0.3]);
    let (surface, domain) = face_of(&slab, BOX_BOTTOM);
    let other = || FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: (&domain).into(),
        bounds: None,
        leaves: None,
        parts: None,
    };
    for refused in [0., -1e-6, f64::NAN, f64::INFINITY] {
        let found = golf_core::intersect::mesh_face(
            &patch,
            &golf_spaces::Rigid::IDENTITY,
            other(),
            refused,
        );
        assert!(
            matches!(
                found,
                Err(golf_core::intersect::IntersectError::Tolerance(_))
            ),
            "{refused}: {found:?}"
        );
    }
    // The slab's coordinates are small, so the default is golf's base tolerance.
    let by_default = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other(),
        golf_spaces::Tolerance::Default,
    ));
    let by_base = sections(golf_core::intersect::mesh_face(
        &patch,
        &golf_spaces::Rigid::IDENTITY,
        other(),
        golf_core::geometry::BASE_TOLERANCE,
    ));
    assert_eq!(by_default.len(), 1);
    assert_eq!(by_default[0].points, by_base[0].points);
}
