/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! Extrusions, revolutions, lofts and sweeps without their caps, as sheets.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::collections::BTreeSet;

use golf_core::geometry::Isometry;
use golf_core::geometry::Surface;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_ops::Axis;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::Wire;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_surfacing::PathSegment;

/// How near the faces' integrated area must be to its closed form, relative to it.
const AREA: f64 = 1e-9;

fn region(sketch: &Sketch) -> Region {
    let mut found = regions(&wires(sketch, 1e-9).expect("the curves join"));
    assert_eq!(found.len(), 1);
    found.remove(0)
}

fn polygon(corners: &[(f64, f64)]) -> Region {
    let corners = corners
        .iter()
        .map(|&(x, y)| Point2::new(x, y))
        .collect::<Vec<_>>();
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&corners);
    region(&sketch)
}

/// A square of side `side` centred on the origin.
fn square(side: f64) -> Region {
    let h = side / 2.;
    polygon(&[(-h, -h), (h, -h), (h, h), (-h, h)])
}

fn circle(radius: f64) -> Region {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.circle(Point2::ZERO, radius);
    region(&sketch)
}

/// The edges of `part` with one face.
fn boundary(part: &Part) -> usize {
    part.edges()
        .filter(|&(e, _)| part.edge_faces(e).expect("the edge's faces").len() == 1)
        .count()
}

/// Asserts that `part` is one sheet and no body, passes its checks, and has `faces` faces, of
/// which `edges` edges have one face.
fn check_sheet(part: &Part, faces: usize, edges: usize) {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(part.validate_solid(), Vec::<Issue>::new());
    assert_eq!((part.bodies().count(), part.sheets().count()), (0, 1));
    assert_eq!((part.faces().count(), boundary(part)), (faces, edges));
}

/// Asserts the faces' area against `area`, within the integration's error and the area a boundary
/// of `perimeter` moved by the rounding of the part's coordinates sweeps.
fn check_area(part: &Part, area: f64, perimeter: f64) {
    let measured = part
        .faces()
        .map(|(f, _)| part.face(f).expect("the face").area().expect("a domain"))
        .sum::<f64>();
    let bounds = part.bounds().expect("a box").expect("the part has a box");
    let size = golf_spaces::rounding::size_of([bounds.min, bounds.max]);
    let error = AREA * area + perimeter * golf_spaces::rounding::of(size);
    assert!(
        (measured - area).abs() <= error,
        "the area is {measured}, not {area} within {error}"
    );
}

/// The faces of `part` on planes whose normal is along `normal`.
fn planes_along(part: &Part, normal: Vector3) -> usize {
    part.faces()
        .filter(|(_, rec)| {
            let surface = rec.surface_local();
            matches!(*surface.as_geometry(), Surface::Plane(_))
                && (surface.isometry.rotation() * Vector3::Z)
                    .cross(normal)
                    .length()
                    <= golf_spaces::rounding::of(1.)
        })
        .count()
}

/// The faces of `part` on the plane through `at` across `normal`, within the rounding of
/// coordinates of a part of size `SIZE`.
fn planes_on(part: &Part, at: Point3, normal: Vector3) -> usize {
    const SIZE: f64 = 16.;
    part.faces()
        .filter(|(_, rec)| {
            let surface = rec.surface_local();
            let n = surface.isometry.rotation() * Vector3::Z;
            matches!(*surface.as_geometry(), Surface::Plane(_))
                && n.cross(normal).length() <= golf_spaces::rounding::of(1.)
                && (surface.isometry * Point3::ZERO - at).dot(normal).abs()
                    <= golf_spaces::rounding::of(SIZE)
        })
        .count()
}

/// A profile on the plane through `at` across `along`.
fn across(at: Point3, along: Vector3) -> Isometry<3> {
    let along = along.try_normalize().expect("the path has a direction");
    Isometry3::from_parts(at, Rotation3::from_rotation_arc(Vector3::Z, along))
}

#[test]
fn an_open_extrusion_of_a_square_is_its_four_sides() {
    let (side, height) = (3., 5.);
    let (part, record) =
        golf_ops::extrude_open((&square(side)).into(), &Isometry3::IDENTITY, height)
            .expect("it extrudes");
    check_sheet(&part, 4, 8);
    assert_eq!(planes_along(&part, Vector3::Z), 0);
    check_area(&part, 4. * side * height, 8. * side + 8. * height);
    assert_eq!(
        record.made.iter().collect::<BTreeSet<_>>(),
        part.entities().collect::<BTreeSet<_>>().iter().collect()
    );
}

#[test]
fn a_capped_extrusion_is_the_open_one_and_two_caps_with_the_same_keys() {
    let (capped, record) =
        golf_ops::extrude(&square(3.), &Isometry3::IDENTITY, 5.).expect("it extrudes");
    assert_eq!(capped.validate_solid(), Vec::<Issue>::new());
    assert_eq!((capped.bodies().count(), capped.sheets().count()), (1, 0));
    assert_eq!(boundary(&capped), 0);
    assert_eq!(
        record.made.iter().collect::<BTreeSet<_>>(),
        capped.entities().collect::<BTreeSet<_>>().iter().collect()
    );
    let (open, _) = golf_ops::extrude_open((&square(3.)).into(), &Isometry3::IDENTITY, 5.)
        .expect("it extrudes");
    let keys = |part: &Part| {
        (
            part.vertices().map(|(k, _)| k).collect::<Vec<_>>(),
            part.edges().map(|(k, _)| k).collect::<Vec<_>>(),
        )
    };
    assert_eq!(keys(&capped), keys(&open));
    let sides = open.faces().map(|(k, _)| k).collect::<Vec<_>>();
    let faces = capped.faces().map(|(k, _)| k).collect::<Vec<_>>();
    assert_eq!(faces[..4], sides[..]);
    assert_eq!(planes_along(&capped, Vector3::Z), 2);
}

#[test]
fn an_open_extrusion_of_a_square_with_a_hole_is_two_sheets() {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.)].map(|(x, y)| Point2::new(x, y)));
    sketch.circle(Point2::new(2., 2.), 1.);
    let (part, _) = golf_ops::extrude_open((&region(&sketch)).into(), &Isometry3::IDENTITY, 2.)
        .expect("it extrudes");
    assert_eq!(part.validate_solid(), Vec::<Issue>::new());
    assert_eq!((part.bodies().count(), part.sheets().count()), (0, 2));
    assert_eq!((part.faces().count(), boundary(&part)), (5, 10));
    check_area(&part, 2. * (16. + TAU), 2. * (16. + TAU) + 20.);
}

#[test]
fn an_open_revolution_is_the_closed_one_without_its_ends() {
    // A 1 by 3 rectangle from 1 to 2 off the y axis, turned a quarter.
    let profile = polygon(&[(1., 0.), (2., 0.), (2., 3.), (1., 3.)]);
    let axis = Axis {
        origin: Point2::ZERO,
        direction: Vector2::Y,
    };
    let (closed, _) =
        golf_ops::revolve(&profile, &Isometry3::IDENTITY, axis, FRAC_PI_2).expect("it revolves");
    let (open, _) =
        golf_ops::revolve_open((&profile).into(), &Isometry3::IDENTITY, axis, FRAC_PI_2)
            .expect("it revolves");
    assert_eq!(closed.faces().count(), 6);
    check_sheet(&open, 4, 8);
    assert_eq!(planes_along(&open, Vector3::Z), 0);
    assert_eq!(planes_along(&closed, Vector3::Z), 1);
    // Two quarter cylinders and two quarter annuli.
    check_area(&open, 6. * PI, 8. + 3. * PI);
}

#[test]
fn a_whole_open_revolution_is_a_closed_sheet() {
    let profile = polygon(&[(1., 0.), (2., 0.), (2., 3.), (1., 3.)]);
    let axis = Axis {
        origin: Point2::ZERO,
        direction: Vector2::Y,
    };
    let (part, _) = golf_ops::revolve_open((&profile).into(), &Isometry3::IDENTITY, axis, TAU)
        .expect("it revolves");
    check_sheet(&part, 4, 0);
    let (_, sheet) = part.sheets().next().expect("the sheet");
    assert!(
        part.shell_record(sheet.shell)
            .expect("the sheet's shell")
            .closed_by_face_uses()
    );
    check_area(&part, 24. * PI, 6. * TAU);
}

#[test]
fn an_open_loft_is_the_closed_one_without_its_ends() {
    let s = polygon(&[(-2., -3.), (2., -3.), (2., 3.), (-2., 3.)]);
    let sections = [
        (&s, Isometry3::IDENTITY),
        (&s, Isometry3::translation(0., 0., 5.)),
    ];
    let (closed, _) =
        golf_ops::loft(&sections, golf_ops::LoftMatching::Length).expect("the sections loft");
    let (open, _) = golf_ops::loft_open(
        &sections.map(|(r, at)| (r.into(), at)),
        golf_ops::LoftMatching::Length,
    )
    .expect("the sections loft");
    assert_eq!(closed.faces().count(), 6);
    assert_eq!(planes_along(&closed, Vector3::Z), 2);
    check_sheet(&open, 4, 8);
    assert_eq!(planes_along(&open, Vector3::Z), 0);
    check_area(&open, 100., 60.);
}

#[test]
fn an_open_sweep_along_a_line_has_no_caps() {
    let path = [PathSegment::Line {
        from: Point3::ZERO,
        to: Point3::new(10., 0., 0.),
    }];
    let (part, _) = golf_ops::sweep_open(
        (&square(2.)).into(),
        &across(Point3::ZERO, Vector3::X),
        &path,
    )
    .expect("the square sweeps");
    check_sheet(&part, 4, 8);
    assert_eq!(planes_along(&part, Vector3::X), 0);
    check_area(&part, 80., 56.);
}

#[test]
fn an_open_sweep_round_an_arc_has_no_caps() {
    let path = [PathSegment::Arc {
        centre: Point3::ZERO,
        axis: Vector3::Z,
        from: Point3::new(20., 0., 0.),
        angle: FRAC_PI_2,
    }];
    let (part, _) = golf_ops::sweep_open(
        (&circle(2.)).into(),
        &across(Point3::new(20., 0., 0.), Vector3::Y),
        &path,
    )
    .expect("the circle sweeps");
    check_sheet(&part, 1, 2);
    // By Pappus: the circle's length times the distance its centre goes.
    check_area(&part, 4. * PI * 10. * PI, 8. * PI + 40. * PI);
}

#[test]
fn an_open_sweep_along_a_closed_path_is_a_closed_sheet() {
    // Two half circles of radius 10 about the z axis.
    let half = |from: Point3| PathSegment::Arc {
        centre: Point3::ZERO,
        axis: Vector3::Z,
        from,
        angle: PI,
    };
    let path = [
        half(Point3::new(10., 0., 0.)),
        half(Point3::new(-10., 0., 0.)),
    ];
    let (part, _) = golf_ops::sweep_open(
        (&square(2.)).into(),
        &across(Point3::new(10., 0., 0.), Vector3::Y),
        &path,
    )
    .expect("the square sweeps");
    check_sheet(&part, 4, 0);
    let (_, sheet) = part.sheets().next().expect("the sheet");
    assert!(
        part.shell_record(sheet.shell)
            .expect("the sheet's shell")
            .closed_by_face_uses()
    );
    // By Pappus: the square's perimeter times the length of the circle its centre goes round.
    check_area(&part, 8. * 20. * PI, 16. + 40. * PI);
}

#[test]
fn an_open_sweep_along_lines_and_an_arc_has_no_caps_inside_or_at_its_ends() {
    let path = [
        PathSegment::Line {
            from: Point3::new(0., 0., 0.),
            to: Point3::new(10., 0., 0.),
        },
        PathSegment::Arc {
            centre: Point3::new(10., 5., 0.),
            axis: Vector3::Z,
            from: Point3::new(10., 0., 0.),
            angle: FRAC_PI_2,
        },
        PathSegment::Line {
            from: Point3::new(15., 5., 0.),
            to: Point3::new(15., 9., 0.),
        },
    ];
    let profile = across(Point3::ZERO, Vector3::X);
    let (part, _) =
        golf_ops::sweep_open((&square(2.)).into(), &profile, &path).expect("the square sweeps");
    let (capped, _) = golf_ops::sweep(&square(2.), &profile, &path).expect("the square sweeps");
    // The capped sweep's ten faces less its two caps.
    assert_eq!(capped.faces().count(), 10);
    check_sheet(&part, 8, 8);
    // The caps are at x = 0 and y = 9; no other face is on those planes.
    let ends = [
        (Point3::ZERO, Vector3::X),
        (Point3::new(15., 9., 0.), Vector3::Y),
    ];
    let caps = |part: &Part| {
        ends.iter()
            .map(|&(at, along)| planes_on(part, at, along))
            .sum::<usize>()
    };
    assert_eq!((caps(&capped), caps(&part)), (2, 0));
    let length = 14. + 2.5 * PI;
    check_area(&part, 8. * length, 16. + 8. * length);
}

/// The open wire through `corners`, in order.
fn chain(corners: &[(f64, f64)]) -> Wire {
    let mut sketch = Sketch::new(SketchSurface::XY);
    for w in corners.windows(2) {
        sketch.segment(Point2::new(w[0].0, w[0].1), Point2::new(w[1].0, w[1].1));
    }
    let mut found = wires(&sketch, 1e-9).expect("the curves join");
    assert_eq!(found.len(), 1);
    let wire = found.remove(0);
    assert!(!wire.closed);
    wire
}

/// An L of legs 3 along x and 2 along y.
fn l_chain() -> Wire {
    chain(&[(0., 0.), (3., 0.), (3., 2.)])
}

#[test]
fn an_open_extrusion_of_an_l_chain_is_two_rectangles() {
    let (part, _) = golf_ops::extrude_open((&l_chain()).into(), &Isometry3::IDENTITY, 5.)
        .expect("the chain extrudes");
    check_sheet(&part, 2, 6);
    check_area(&part, 5. * (3. + 2.), 2. * 5. + 2. * 5.);
}

#[test]
fn an_open_revolution_of_an_arc_is_by_pappus() {
    // The right half of the circle of radius 1 about (3, 0), turned about the y axis.
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch
        .arc(Point2::new(3., 0.), Point2::new(3., -1.), PI)
        .expect("a half circle");
    let mut found = wires(&sketch, 1e-9).expect("the arc is a wire");
    let arc = found.remove(0);
    assert!(!arc.closed);
    let axis = Axis {
        origin: Point2::ZERO,
        direction: Vector2::Y,
    };
    // By Pappus: the arc's length times the distance its centroid, 2 / pi out from the centre,
    // goes round.
    let around = |angle: f64| PI * (3. + 2. / PI) * angle;
    let (whole, _) = golf_ops::revolve_open((&arc).into(), &Isometry3::IDENTITY, axis, TAU)
        .expect("the arc revolves");
    check_sheet(&whole, 1, 2);
    check_area(&whole, around(TAU), 2. * TAU * 3.);
    let (quarter, _) = golf_ops::revolve_open((&arc).into(), &Isometry3::IDENTITY, axis, FRAC_PI_2)
        .expect("the arc revolves");
    check_sheet(&quarter, 1, 4);
    check_area(&quarter, around(FRAC_PI_2), 2. * PI + 3. * PI);
}

#[test]
fn an_open_sweep_of_a_chain_along_a_line_is_its_extrusion() {
    let path = [PathSegment::Line {
        from: Point3::ZERO,
        to: Point3::new(10., 0., 0.),
    }];
    let profile = chain(&[(0., 0.), (1., 0.), (1., 1.)]);
    let (part, _) =
        golf_ops::sweep_open((&profile).into(), &across(Point3::ZERO, Vector3::X), &path)
            .expect("the chain sweeps");
    check_sheet(&part, 2, 6);
    check_area(&part, 20., 4. + 20.);
}

#[test]
fn an_open_sweep_of_a_chain_round_an_arc_is_by_pappus() {
    let path = [PathSegment::Arc {
        centre: Point3::ZERO,
        axis: Vector3::Z,
        from: Point3::new(20., 0., 0.),
        angle: FRAC_PI_2,
    }];
    // The profile's x is out from the axis: its first line's middle is 20.5 from it, and its second
    // line is 21 from it.
    let profile = chain(&[(0., 0.), (1., 0.), (1., 1.)]);
    let (part, _) = golf_ops::sweep_open(
        (&profile).into(),
        &across(Point3::new(20., 0., 0.), Vector3::Y),
        &path,
    )
    .expect("the chain sweeps");
    check_sheet(&part, 2, 6);
    check_area(&part, FRAC_PI_2 * (20.5 + 21.), 4. + 21. * PI);
}

#[test]
fn an_open_sweep_of_a_chain_along_lines_and_an_arc_is_one_sewn_sheet() {
    let path = [
        PathSegment::Line {
            from: Point3::new(0., 0., 0.),
            to: Point3::new(10., 0., 0.),
        },
        PathSegment::Arc {
            centre: Point3::new(10., 5., 0.),
            axis: Vector3::Z,
            from: Point3::new(10., 0., 0.),
            angle: FRAC_PI_2,
        },
        PathSegment::Line {
            from: Point3::new(15., 5., 0.),
            to: Point3::new(15., 9., 0.),
        },
    ];
    // The profile's y is towards the arc's centre, 5 away: the first line goes round 5 from it, the
    // second's middle 4.5.
    let profile = chain(&[(0., 0.), (1., 0.), (1., 1.)]);
    let (part, _) =
        golf_ops::sweep_open((&profile).into(), &across(Point3::ZERO, Vector3::X), &path)
            .expect("the chain sweeps");
    check_sheet(&part, 6, 10);
    check_area(&part, 2. * 14. + FRAC_PI_2 * (5. + 4.5), 4. + 2. * 28.);
}

/// A path out along x for 10, a quarter turn of radius 5 about z, and on along y for 4.
fn line_arc_line() -> [PathSegment; 3] {
    [
        PathSegment::Line {
            from: Point3::new(0., 0., 0.),
            to: Point3::new(10., 0., 0.),
        },
        PathSegment::Arc {
            centre: Point3::new(10., 5., 0.),
            axis: Vector3::Z,
            from: Point3::new(10., 0., 0.),
            angle: FRAC_PI_2,
        },
        PathSegment::Line {
            from: Point3::new(15., 5., 0.),
            to: Point3::new(15., 9., 0.),
        },
    ]
}

#[test]
fn an_open_sweep_of_a_chain_with_collinear_lines_along_lines_and_an_arc_is_one_sheet() {
    // The first two lines are on one line, so every piece sweeps one face from them.
    let profile = chain(&[(0., 0.), (1., 0.), (2., 0.), (2., 1.)]);
    let (part, _) = golf_ops::sweep_open(
        (&profile).into(),
        &across(Point3::ZERO, Vector3::X),
        &line_arc_line(),
    )
    .expect("the chain sweeps");
    check_sheet(&part, 6, 10);
    // The line of length 2 goes round 5 from the arc's centre, the other's middle 4.5.
    check_area(&part, 3. * 14. + FRAC_PI_2 * (2. * 5. + 4.5), 6. + 2. * 28.);
}

#[test]
fn an_open_sweep_of_a_chain_along_a_closed_path_is_a_closed_ring() {
    let half = |from: Point3| PathSegment::Arc {
        centre: Point3::ZERO,
        axis: Vector3::Z,
        from,
        angle: PI,
    };
    let path = [
        half(Point3::new(10., 0., 0.)),
        half(Point3::new(-10., 0., 0.)),
    ];
    let profile = chain(&[(0., 0.), (1., 0.), (1., 1.)]);
    let (part, _) = golf_ops::sweep_open(
        (&profile).into(),
        &across(Point3::new(10., 0., 0.), Vector3::Y),
        &path,
    )
    .expect("the chain sweeps");
    // Each line sweeps a face on each half; the chain's ends sweep the ring's two boundaries.
    check_sheet(&part, 4, 4);
    check_area(&part, TAU * (10.5 + 11.), 4. * TAU * 11.);
}

#[test]
fn an_open_loft_through_two_lines_is_a_trapezoid() {
    // The second line is drawn the other way round, and is turned to match the first.
    let bottom = chain(&[(-2., 0.), (2., 0.)]);
    let top = chain(&[(1., 0.), (-1., 0.)]);
    let sections = [
        ((&bottom).into(), Isometry3::IDENTITY),
        ((&top).into(), Isometry3::translation(0., 0., 5.)),
    ];
    let (part, _) =
        golf_ops::loft_open(&sections, golf_ops::LoftMatching::Length).expect("the lines loft");
    check_sheet(&part, 1, 4);
    let side = (1f64 + 25.).sqrt();
    check_area(&part, (4. + 2.) / 2. * 5., 6. + 2. * side);
}

#[test]
fn an_open_loft_through_two_l_chains_is_two_rectangles() {
    let l = l_chain();
    let sections = [
        ((&l).into(), Isometry3::IDENTITY),
        ((&l).into(), Isometry3::translation(0., 0., 5.)),
    ];
    for matching in [
        golf_ops::LoftMatching::Length,
        golf_ops::LoftMatching::Curves,
    ] {
        let (part, _) = golf_ops::loft_open(&sections, matching).expect("the chains loft");
        check_sheet(&part, 2, 6);
        check_area(&part, 25., 20.);
    }
}

#[test]
fn the_capped_builders_refuse_an_open_chain() {
    let l = l_chain();
    let region = Region {
        outer: l.clone(),
        holes: Vec::new(),
    };
    let plane = Isometry3::IDENTITY;
    let axis = Axis {
        origin: Point2::new(-1., 0.),
        direction: Vector2::Y,
    };
    let line = [PathSegment::Line {
        from: Point3::ZERO,
        to: Point3::new(0., 0., 4.),
    }];
    let frame = std::sync::Arc::new(
        golf_core::geometry::SweepFrame::analytic(
            golf_core::geometry::Placed::new(
                golf_core::geometry::Circle::new(10., FRAC_PI_2)
                    .expect("a quarter circle")
                    .into(),
                golf_spaces::Rigid::IDENTITY,
            ),
            Vector3::Z,
            golf_core::geometry::FrameMode::Frenet,
        )
        .expect("a frame along the arc"),
    );
    let range = [
        golf_core::geometry::Umm(0.),
        golf_core::geometry::Umm(5. * PI),
    ];
    let results = [
        golf_ops::extrude(&region, &plane, 1.).map(|_| ()),
        golf_ops::extrude_as_drawn(&region, &plane, 1.).map(|_| ()),
        golf_ops::revolve(&region, &plane, axis, FRAC_PI_2).map(|_| ()),
        golf_ops::sweep(&region, &plane, &line).map(|_| ()),
        golf_ops::loft(
            &[
                (&region, plane),
                (&region, Isometry3::translation(0., 0., 1.)),
            ],
            golf_ops::LoftMatching::Length,
        )
        .map(|_| ()),
        golf_ops::sweep_framed(&region, frame, range, &Default::default()).map(|_| ()),
    ];
    for result in results {
        assert!(
            matches!(result, Err(golf_ops::OpError::Invalid(_))),
            "{result:?}"
        );
    }
    // A closed wire given as a chain is refused by the open builders.
    let closed = square(2.).outer;
    assert!(matches!(
        golf_ops::extrude_open((&closed).into(), &plane, 1.),
        Err(golf_ops::OpError::Invalid(_))
    ));
}

#[test]
fn an_open_sweep_keeps_a_side_lying_in_its_start_plane() {
    // Out along x, back round a half turn, and round a quarter turn to come down along -y with the
    // square's side on x = 0, the plane the sweep starts in, but away from the start.
    let path = [
        PathSegment::Line {
            from: Point3::ZERO,
            to: Point3::new(4., 0., 0.),
        },
        PathSegment::Arc {
            centre: Point3::new(4., 4., 0.),
            axis: Vector3::Z,
            from: Point3::new(4., 0., 0.),
            angle: PI,
        },
        PathSegment::Line {
            from: Point3::new(4., 8., 0.),
            to: Point3::new(3., 8., 0.),
        },
        PathSegment::Arc {
            centre: Point3::new(3., 6., 0.),
            axis: Vector3::Z,
            from: Point3::new(3., 8., 0.),
            angle: FRAC_PI_2,
        },
        PathSegment::Line {
            from: Point3::new(1., 6., 0.),
            to: Point3::new(1., 3., 0.),
        },
    ];
    let profile = across(Point3::ZERO, Vector3::X);
    let (capped, _) = golf_ops::sweep(&square(2.), &profile, &path).expect("the square sweeps");
    let (part, _) =
        golf_ops::sweep_open((&square(2.)).into(), &profile, &path).expect("the square sweeps");
    let start = |part: &Part| planes_on(part, Point3::ZERO, Vector3::X);
    // The capped sweep's start cap and its side on x = 0; the open one keeps only the side.
    assert_eq!((start(&capped), start(&part)), (2, 1));
    check_sheet(&part, capped.faces().count() - 2, 8);
    // The square's middle follows the path, so the sides' area is its perimeter times the path's
    // length.
    let length = 4. + 4. * PI + 1. + PI + 3.;
    check_area(&part, 8. * length, 16. + 8. * length);
}

/// A frame along the whole circle of radius `radius` about the z axis, from (`radius`, 0, 0).
fn round(
    radius: f64,
) -> (
    std::sync::Arc<golf_core::geometry::SweepFrame>,
    [golf_core::geometry::Umm; 2],
) {
    let circle = golf_core::geometry::Circle::full(radius).expect("a circle");
    let span = circle.span();
    let frame = golf_core::geometry::SweepFrame::analytic(
        golf_core::geometry::Placed::new(circle.into(), golf_spaces::Rigid::IDENTITY),
        Vector3::Z,
        golf_core::geometry::FrameMode::Frenet,
    )
    .expect("a frame round the circle");
    (
        std::sync::Arc::new(frame),
        [golf_core::geometry::Umm(0.), golf_core::geometry::Umm(span)],
    )
}

#[test]
fn an_open_framed_sweep_round_a_closed_path_is_a_closed_sheet() {
    let (frame, range) = round(10.);
    let (part, _) =
        golf_ops::sweep_framed_open((&circle(1.)).into(), frame, range, &Default::default())
            .expect("the circle sweeps round");
    // The tube is cut across where the path starts and halfway round.
    check_sheet(&part, 2, 0);
    let (_, sheet) = part.sheets().next().expect("the sheet");
    assert!(
        part.shell_record(sheet.shell)
            .expect("the sheet's shell")
            .closed_by_face_uses()
    );
    // By Pappus: the circle's length times the length of the path.
    check_area(&part, TAU * TAU * 10., 0.);
}

#[test]
fn an_open_framed_sweep_of_a_chain_round_a_closed_path_is_a_ring() {
    let (frame, range) = round(10.);
    let profile = chain(&[(-1., 0.), (1., 0.)]);
    let (part, _) =
        golf_ops::sweep_framed_open((&profile).into(), frame, range, &Default::default())
            .expect("the line sweeps round");
    // Each end of the line sweeps a circle, cut where the path starts and halfway round.
    check_sheet(&part, 2, 4);
    // The frame's x is along the z axis: the line sweeps a band of radius 10 and height 2.
    check_area(&part, TAU * 10. * 2., 2. * TAU * 10.);
}

#[test]
fn an_open_extrusion_backwards_is_below_its_plane_and_faces_out() {
    let (part, _) = golf_ops::extrude_open((&square(2.)).into(), &Isometry3::IDENTITY, -3.)
        .expect("the square extrudes");
    check_sheet(&part, 4, 8);
    check_area(&part, 24., 28.);
    let bounds = part.bounds().expect("a box").expect("the part has a box");
    assert_eq!((bounds.min.z, bounds.max.z), (-3., 0.));
    // Each side's normal points away from the square's middle, on the z axis.
    for (_, rec) in part.faces() {
        let surface = rec.surface_local();
        let sign = if rec.same_sense() { 1. } else { -1. };
        let normal = surface.isometry.rotation() * Vector3::Z * sign;
        assert!(
            (surface.isometry * Point3::ZERO - Point3::ZERO).dot(normal) > 0.,
            "a side faces in"
        );
    }
}

#[test]
fn an_open_loft_matching_curves_turns_a_reversed_chain() {
    let l = l_chain();
    let reversed = chain(&[(3., 2.), (3., 0.), (0., 0.)]);
    let sections = [
        ((&l).into(), Isometry3::IDENTITY),
        ((&reversed).into(), Isometry3::translation(0., 0., 5.)),
    ];
    let (part, _) =
        golf_ops::loft_open(&sections, golf_ops::LoftMatching::Curves).expect("the chains loft");
    // The leg of 3 is ruled to the leg of 3: two rectangles, not two twisted faces.
    check_sheet(&part, 2, 6);
    check_area(&part, 25., 20.);
    assert_eq!(planes_along(&part, Vector3::Y), 1);
    assert_eq!(planes_along(&part, Vector3::X), 1);
}

/// The y axis, through the origin.
const Y_AXIS: Axis = Axis {
    origin: Point2::ZERO,
    direction: Vector2::Y,
};

#[test]
fn a_partial_open_revolution_of_a_region_on_the_axis_along_two_curves_has_no_face_there() {
    // A 1 by 2 rectangle against the y axis, its side on the axis drawn as two lines.
    let profile = polygon(&[(0., 0.), (1., 0.), (1., 2.), (0., 2.), (0., 1.)]);
    let (part, _) =
        golf_ops::revolve_open((&profile).into(), &Isometry3::IDENTITY, Y_AXIS, FRAC_PI_2)
            .expect("the rectangle revolves");
    // Two quarter discs and a quarter cylinder; the profile's three curves off the axis bound them
    // where the turn starts and ends.
    check_sheet(&part, 3, 6);
    check_area(&part, PI / 2. + PI, 6. + 3. * FRAC_PI_2);
}

#[test]
fn a_whole_open_revolution_of_a_chain_with_its_ends_on_the_axis_is_closed() {
    let profile = chain(&[(0., 0.), (1., 0.), (1., 2.), (0., 2.)]);
    let (part, _) = golf_ops::revolve_open((&profile).into(), &Isometry3::IDENTITY, Y_AXIS, TAU)
        .expect("the chain revolves");
    check_sheet(&part, 3, 0);
    let (_, sheet) = part.sheets().next().expect("the sheet");
    assert!(
        part.shell_record(sheet.shell)
            .expect("the sheet's shell")
            .closed_by_face_uses()
    );
    // Two discs and a cylinder.
    check_area(&part, 2. * PI + 4. * PI, 2. * TAU);
}

#[test]
fn an_open_revolution_of_a_chain_with_a_curve_on_the_axis_sweeps_nothing_from_it() {
    // Down the axis, then out along x.
    let profile = chain(&[(0., 2.), (0., 0.), (1., 0.)]);
    let (whole, _) = golf_ops::revolve_open((&profile).into(), &Isometry3::IDENTITY, Y_AXIS, TAU)
        .expect("the chain revolves");
    check_sheet(&whole, 1, 1);
    check_area(&whole, PI, TAU);
    let (quarter, _) =
        golf_ops::revolve_open((&profile).into(), &Isometry3::IDENTITY, Y_AXIS, FRAC_PI_2)
            .expect("the chain revolves");
    check_sheet(&quarter, 1, 3);
    check_area(&quarter, PI / 4., 2. + FRAC_PI_2);
}

/// A frame along an arc of radius `radius` about the z axis from (`radius`, 0, 0), turning
/// `angle`.
fn arc_frame(
    radius: f64,
    angle: f64,
) -> (
    std::sync::Arc<golf_core::geometry::SweepFrame>,
    [golf_core::geometry::Umm; 2],
) {
    let circle = golf_core::geometry::Circle::new(radius, radius * angle).expect("an arc");
    let span = circle.span();
    let frame = golf_core::geometry::SweepFrame::analytic(
        golf_core::geometry::Placed::new(circle.into(), golf_spaces::Rigid::IDENTITY),
        Vector3::Z,
        golf_core::geometry::FrameMode::Frenet,
    )
    .expect("a frame along the arc");
    (
        std::sync::Arc::new(frame),
        [golf_core::geometry::Umm(0.), golf_core::geometry::Umm(span)],
    )
}

#[test]
fn an_open_framed_sweep_along_an_open_path_has_no_caps() {
    let (frame, range) = arc_frame(10., FRAC_PI_2);
    let (part, _) =
        golf_ops::sweep_framed_open((&circle(1.)).into(), frame, range, &Default::default())
            .expect("the circle sweeps");
    check_sheet(&part, 1, 2);
    // By Pappus: the circle's length times the length of the path.
    check_area(&part, TAU * 5. * PI, 2. * TAU);
}

/// Out along x for 4 from the origin, round a half turn of radius `radius` about z, and back along
/// x to x = 0: the path ends on the plane where it starts.
fn u_path(radius: f64) -> [PathSegment; 3] {
    let d = 2. * radius;
    [
        PathSegment::Line {
            from: Point3::ZERO,
            to: Point3::new(4., 0., 0.),
        },
        PathSegment::Arc {
            centre: Point3::new(4., radius, 0.),
            axis: Vector3::Z,
            from: Point3::new(4., 0., 0.),
            angle: PI,
        },
        PathSegment::Line {
            from: Point3::new(4., d, 0.),
            to: Point3::new(0., d, 0.),
        },
    ]
}

#[test]
fn an_open_sweep_along_a_u_removes_both_caps_on_one_plane() {
    let profile = across(Point3::ZERO, Vector3::X);
    let (capped, _) =
        golf_ops::sweep(&square(2.), &profile, &u_path(2.)).expect("the square sweeps");
    let (part, _) =
        golf_ops::sweep_open((&square(2.)).into(), &profile, &u_path(2.)).expect("it sweeps");
    let start = |part: &Part| planes_on(part, Point3::ZERO, Vector3::X);
    assert_eq!((start(&capped), start(&part)), (2, 0));
    check_sheet(&part, capped.faces().count() - 2, 8);
    let length = 8. + 2. * PI;
    check_area(&part, 8. * length, 16. + 8. * length);
}

#[test]
fn an_open_sweep_along_a_u_removes_both_caps_where_they_share_an_edge() {
    // The legs are 2 apart, the square's side: they lie against each other along y = 1, and the
    // square's inner side goes round on the arc's axis.
    let profile = across(Point3::ZERO, Vector3::X);
    let (capped, _) =
        golf_ops::sweep(&square(2.), &profile, &u_path(1.)).expect("the square sweeps");
    let (part, _) =
        golf_ops::sweep_open((&square(2.)).into(), &profile, &u_path(1.)).expect("it sweeps");
    let start = |part: &Part| planes_on(part, Point3::ZERO, Vector3::X);
    assert_eq!(start(&part), 0);
    check_sheet(&part, capped.faces().count() - start(&capped), 4);
    // Each leg's outer side, top and bottom, 2 by 4, and round the arc a half cylinder of radius 2
    // and height 2 and two half discs of radius 2.
    check_area(&part, 6. * 8. + 4. * PI + 2. * TAU, 2. * 12. + 4. * TAU);
}

#[test]
fn an_open_sweep_of_a_region_with_a_hole_along_several_pieces_is_two_sheets() {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[
        Point2::new(-1., -1.),
        Point2::new(1., -1.),
        Point2::new(1., 1.),
        Point2::new(-1., 1.),
    ]);
    sketch.circle(Point2::ZERO, 0.5);
    let holed = region(&sketch);
    assert_eq!(holed.holes.len(), 1);
    let (part, _) = golf_ops::sweep_open(
        (&holed).into(),
        &across(Point3::ZERO, Vector3::X),
        &line_arc_line(),
    )
    .expect("the region sweeps");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(part.validate_solid(), Vec::<Issue>::new());
    assert_eq!((part.bodies().count(), part.sheets().count()), (0, 2));
    // The square's eight faces as without the hole, and the hole's cylinder, torus and cylinder;
    // the square's four sides and the circle bound them at each end.
    assert_eq!((part.faces().count(), boundary(&part)), (11, 10));
    let length = 14. + 2.5 * PI;
    check_area(
        &part,
        (8. + PI) * length,
        2. * (8. + PI) + (8. + PI) * length,
    );
}
