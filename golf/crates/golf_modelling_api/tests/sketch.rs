/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! CONTRACT.md, Sketches: shapes, their areas and boxes, joining curves, and combining.

use core::f64::consts::PI;

use golf_modelling_api::Align;
use golf_modelling_api::Axis;
use golf_modelling_api::Chain;
use golf_modelling_api::Corners;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Keep;
use golf_modelling_api::Location;
use golf_modelling_api::LoftMatching;
use golf_modelling_api::OutlineSide;
use golf_modelling_api::Part;
use golf_modelling_api::Path;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Result;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::Vector2;
use golf_modelling_api::trim_offsets;

/// How far an area of lines and arcs may be from its closed form by rounding, in mm².
const AREA_ROUNDING: f64 = 1e-9;
/// How far a placed point may be from its closed form by rounding, in millimetres.
const PLACEMENT_ROUNDING: f64 = 1e-12;

fn area_is(sketch: &Sketch, expected: f64) {
    let area = sketch.area();
    assert!(
        (area - expected).abs() <= AREA_ROUNDING,
        "{area} mm², expected {expected}"
    );
}

#[test]
fn shapes_have_their_closed_form_areas() {
    area_is(&Sketch::rectangle(4., 3.).expect("a rectangle"), 12.);
    area_is(&Sketch::circle(2.).expect("a circle"), 4. * PI);
    area_is(
        &Sketch::rounded_rectangle(10., 6., 1.).expect("a rounded rectangle"),
        60. - (4. - PI),
    );
    area_is(&Sketch::slot(8., 2.).expect("a slot"), 16. + PI);
    area_is(&Sketch::slot_overall(10., 2.).expect("a slot"), 16. + PI);
    area_is(
        &Sketch::regular_polygon(1., 6).expect("a hexagon"),
        1.5 * 3f64.sqrt(),
    );
    area_is(
        &Sketch::trapezoid(6., 2., 45., 90.).expect("a trapezoid"),
        10.,
    );
    let polygon = Sketch::polygon(&[
        Point2::new(0., 0.),
        Point2::new(50., 0.),
        Point2::new(50., 5.),
        Point2::new(0., 5.),
    ])
    .expect("a polygon");
    area_is(&polygon, 250.);
}

#[test]
fn shapes_are_about_the_origin_and_align_by_their_box() {
    let slot = Sketch::slot(8., 2.).expect("a slot");
    assert_eq!(
        slot.bounds().expect("the sketch's curves"),
        ([-5., -1.], [5., 1.])
    );
    let aligned = slot
        .aligned([Some(Align::Min), Some(Align::Max)])
        .expect("an aligned sketch");
    assert_eq!(
        aligned.bounds().expect("the sketch's curves"),
        ([0., -2.], [10., 0.])
    );
    let left = slot
        .aligned([None, Some(Align::Min)])
        .expect("an aligned sketch");
    assert_eq!(
        left.bounds().expect("the sketch's curves"),
        ([-5., 0.], [5., 2.])
    );
    let polygon = Sketch::polygon(&[
        Point2::new(1., 1.),
        Point2::new(3., 1.),
        Point2::new(1., 4.),
    ])
    .expect("a triangle");
    assert_eq!(
        polygon.bounds().expect("the sketch's curves"),
        ([1., 1.], [3., 4.])
    );
}

#[test]
fn bad_sizes_are_refused() {
    for result in [
        Sketch::rectangle(0., 1.),
        Sketch::circle(-1.),
        Sketch::rounded_rectangle(4., 4., 2.),
        Sketch::regular_polygon(1., 2),
        Sketch::slot_overall(1., 2.),
        Sketch::trapezoid(2., 2., 30., 30.),
        Sketch::trapezoid(6., 2., 180., 90.),
        Sketch::trapezoid(6., 2., 90., 0.),
        Sketch::trapezoid(6., 2., f64::NAN, 90.),
        Sketch::polygon(&[Point2::ZERO, Point2::X]),
    ] {
        let error = result.expect_err("a refused size");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

#[test]
fn arc_between_selects_the_directed_sweep() {
    let centre = Point2::new(4., 5.);
    let start = centre + Point2::X;
    for (end, clockwise, angle) in [
        (centre + Point2::Y, false, 90.),
        (centre + Point2::Y, true, -270.),
        (centre - Point2::Y, false, 270.),
        (centre - Point2::Y, true, -90.),
        (centre - Point2::X, true, -180.),
        (centre - Point2::X, false, 180.),
    ] {
        assert_eq!(
            SketchCurve::arc_between(start, end, centre, clockwise).expect("equal radii"),
            SketchCurve::Arc {
                start,
                centre,
                angle
            }
        );
    }
    for end in [start, centre, Point2::NAN] {
        let error =
            SketchCurve::arc_between(start, end, centre, false).expect_err("invalid endpoint");
        assert_eq!(error.kind, ErrorKind::InvalidArgument);
    }
}

#[test]
fn arc_radii_must_agree_to_the_rounding_of_the_coordinates() {
    for (offset, radius) in [(0., 1.), (0., 0.001), (1e6, 10.)] {
        let centre = Point2::new(offset, 0.);
        let start = centre + radius * Point2::X;
        let bound = golf_spaces::rounding::of(start.x);
        let arc = |gap| {
            SketchCurve::arc_between(start, centre + Point2::Y * (radius + gap), centre, false)
        };
        arc(0.99 * bound).expect("radii agree within rounding");
        let error = arc(1.01 * bound).expect_err("radii differ beyond rounding");
        assert_eq!(error.kind, ErrorKind::InvalidArgument);
    }
}

#[test]
fn curves_join_into_loops_in_any_order_and_either_way() {
    let line = |a: [f64; 2], b: [f64; 2]| SketchCurve::Line {
        start: a.into(),
        end: b.into(),
    };
    // A 2 by 1 rectangle with a half circle on its right side, given out of order with one curve
    // backwards.
    let curves = [
        line([2., 1.], [0., 1.]),
        line([0., 0.], [2., 0.]),
        SketchCurve::arc_through(
            Point2::new(2., 0.),
            Point2::new(2.5, 0.5),
            Point2::new(2., 1.),
        )
        .expect("an arc"),
        line([0., 0.], [0., 1.]),
    ];
    area_is(
        &Sketch::from_curves(&curves).expect("a closed loop"),
        2. + PI / 8.,
    );
    let error = Sketch::from_curves(&curves[..3]).expect_err("an open run");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn a_loop_inside_another_is_a_hole_and_one_inside_that_an_island() {
    let circle = |r: f64| SketchCurve::Circle {
        centre: Point2::ZERO,
        radius: r,
    };
    let rings = Sketch::from_curves(&[circle(3.), circle(2.), circle(1.)]).expect("three rings");
    area_is(&rings, PI * (9. - 4. + 1.));
    let error = Sketch::from_curves(&[
        circle(1.),
        SketchCurve::Circle {
            centre: Point2::new(1., 0.),
            radius: 1.,
        },
    ])
    .expect_err("crossing loops");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn sketches_combine_whether_or_not_their_curves_cross() {
    let plate = Sketch::rectangle(10., 10.).expect("a plate");
    let hole = Sketch::circle(2.).expect("a hole");
    let apart = hole.translated(20., 0.).expect("finite sketch motion");
    let holed = plate.cut(&hole).expect("a hole inside the plate");
    area_is(&holed, 100. - 4. * PI);
    area_is(&plate.cut(&apart).expect("a hole beside the plate"), 100.);
    area_is(
        &plate.fuse(&apart).expect("separate shapes"),
        100. + 4. * PI,
    );
    area_is(&plate.fuse(&hole).expect("a shape inside the plate"), 100.);
    area_is(&plate.intersect(&hole).expect("a shape inside"), 4. * PI);
    let island = Sketch::circle(1.).expect("an island");
    area_is(
        &holed.fuse(&island).expect("an island in the hole"),
        100. - 3. * PI,
    );
    // A bar from the plate's middle out past its side, and a circle about one of its corners.
    let bar = Sketch::rectangle(10., 2.)
        .expect("a bar")
        .translated(5., 0.)
        .expect("finite sketch motion");
    area_is(&plate.fuse(&bar).expect("the bar fused"), 110.);
    area_is(&plate.cut(&bar).expect("the bar cut"), 90.);
    area_is(&plate.intersect(&bar).expect("the bar's half"), 10.);
    // A diamond whose top corner touches the middle of the plate's top side: a hole touching the
    // outside at a corner.
    let diamond = Sketch::polygon(&[
        Point2::new(0., 5.),
        Point2::new(-3., 2.),
        Point2::new(0., -1.),
        Point2::new(3., 2.),
    ])
    .expect("a diamond");
    area_is(&plate.cut(&diamond).expect("a touching hole"), 82.);
    let corner = Sketch::circle(2.)
        .expect("a circle")
        .translated(5., 5.)
        .expect("finite sketch motion");
    area_is(
        &plate.fuse(&corner).expect("the circle fused"),
        100. + 3. * PI,
    );
    area_is(&plate.cut(&corner).expect("the corner cut"), 100. - PI);
}

#[test]
fn sketches_on_one_plane_combine_however_their_planes_are_placed() {
    let plate = Sketch::rectangle(10., 10.)
        .expect("a plate")
        .placed_on(&Plane::XZ)
        .expect("finite plane placement");
    // The same plane facing the other way, with its origin moved along it.
    let back = Plane::new(Point3::new(3., 0., 0.), Point3::X, Point3::Y).expect("a plane");
    let hole = Sketch::circle(1.)
        .expect("a hole")
        .placed_on(&back)
        .expect("finite plane placement");
    area_is(&plate.cut(&hole).expect("a hole in the plate"), 100. - PI);
    let other_plane = Sketch::circle(1.)
        .expect("a hole")
        .moved(&Location::translation(0., 0., 1.).expect("finite location"))
        .expect("finite sketch placement")
        .placed_on(&Plane::XZ)
        .expect("finite plane placement");
    let error = plate.cut(&other_plane).expect_err("another plane");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn a_sketch_placed_on_a_plane_keeps_its_place_on_the_xy_plane() {
    let sketch = Sketch::circle(1.)
        .expect("a circle")
        .moved(&Location::translation(6., 0., 0.).expect("finite location"))
        .expect("finite sketch placement")
        .placed_on(&Plane::XZ)
        .expect("finite plane placement");
    let plane = sketch.plane();
    assert!(
        (plane.origin() - Point3::new(6., 0., 0.)).length() <= PLACEMENT_ROUNDING,
        "{:?}",
        plane.origin()
    );
    assert!(
        (plane.z_dir() - Point3::new(0., -1., 0.)).length() <= PLACEMENT_ROUNDING,
        "{:?}",
        plane.z_dir()
    );
}

#[test]
fn a_sketch_fuses_and_cuts_several_in_turn() {
    let plate = Sketch::rectangle(20., 10.).expect("a plate");
    let holes = [-5., 5.].map(|x| {
        Sketch::circle(1.)
            .expect("a hole")
            .translated(x, 0.)
            .expect("finite sketch motion")
    });
    area_is(&plate.cut_all(&holes).expect("two holes"), 200. - 2. * PI);
    let tabs = [-15., 15.].map(|x| {
        Sketch::rectangle(2., 2.)
            .expect("a tab")
            .translated(x, 0.)
            .expect("finite sketch motion")
    });
    area_is(&plate.fuse_all(&tabs).expect("two tabs apart"), 208.);
    area_is(&plate.cut_all(&[]).expect("nothing to cut"), 200.);
}

#[test]
fn a_sketch_placed_at_locations_is_fused_copies() {
    let holes = Sketch::circle(1.)
        .expect("a hole")
        .placed_at(&[
            Location::translation(-3., 0., 0.).expect("finite location"),
            Location::translation(3., 0., 0.).expect("finite location"),
        ])
        .expect("separate holes");
    area_is(&holes, 2. * PI);
    assert_eq!(holes.plane(), &Plane::XY);
    let (lo, hi) = holes.bounds().expect("the sketch's curves");
    let off = (0..2)
        .map(|i| {
            (lo[i] - [-4., -1.][i])
                .abs()
                .max((hi[i] - [4., 1.][i]).abs())
        })
        .fold(0., f64::max);
    assert!(off <= PLACEMENT_ROUNDING, "{lo:?} {hi:?}");
    let plate = Sketch::rectangle(10., 4.)
        .expect("a plate")
        .cut(&holes)
        .expect("holes in the plate");
    area_is(&plate, 40. - 2. * PI);
}

#[test]
fn curves_of_no_length_and_loops_that_cross_themselves_are_refused() {
    let bow_tie = Sketch::polygon(&[
        Point2::new(0., 0.),
        Point2::new(2., 2.),
        Point2::new(2., 0.),
        Point2::new(0., 2.),
    ]);
    let line = |a: [f64; 2], b: [f64; 2]| SketchCurve::Line {
        start: a.into(),
        end: b.into(),
    };
    let point_line = Sketch::from_curves(&[
        line([0., 0.], [1., 0.]),
        line([1., 0.], [1., 0.]),
        line([1., 0.], [0., 1.]),
        line([0., 1.], [0., 0.]),
    ]);
    // Three points on one line: the loop runs out along the line and straight back.
    let folded = Sketch::polygon(&[
        Point2::new(0., 0.),
        Point2::new(2., 0.),
        Point2::new(1., 0.),
    ]);
    for result in [bow_tie, point_line, folded] {
        let error = result.expect_err("a bad loop");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

#[test]
fn a_polygon_leaves_out_corners_that_repeat_the_one_before() {
    let triangle = [
        Point2::new(0., 0.),
        Point2::new(2., 0.),
        Point2::new(0., 1.),
    ];
    let expected = Sketch::polygon(&triangle).expect("a triangle");
    // A mirrored profile repeats its middle corner; a closed list repeats its first at its end.
    let repeated = Sketch::polygon(&[
        triangle[0],
        triangle[1],
        triangle[1] + Point2::new(0., 1e-7),
        triangle[2],
        triangle[0],
    ])
    .expect("a triangle with repeated corners");
    assert_eq!(
        repeated.curves().expect("the sketch's curves"),
        expected.curves().expect("the sketch's curves")
    );
    let two = Sketch::polygon(&[triangle[0], triangle[1], triangle[1], triangle[0]])
        .expect_err("two distinct corners");
    assert_eq!(two.kind, ErrorKind::InvalidArgument, "{two}");
}

#[test]
fn a_sketch_turns_about_its_planes_origin() {
    let turned = Sketch::rectangle(4., 2.)
        .expect("a rectangle")
        .translated(3., 0.)
        .expect("finite sketch motion")
        .rotated(90.)
        .expect("finite sketch motion");
    let (lo, hi) = turned.bounds().expect("the sketch's curves");
    let expected = ([-1., 1.], [1., 5.]);
    let off = (0..2)
        .map(|i| {
            (lo[i] - expected.0[i])
                .abs()
                .max((hi[i] - expected.1[i]).abs())
        })
        .fold(0., f64::max);
    assert!(off <= PLACEMENT_ROUNDING, "{lo:?} {hi:?}");
}

#[test]
fn a_sketch_on_any_plane_is_placed_at_locations_in_its_own_coordinates() {
    let holes = Sketch::circle(1.)
        .expect("a hole")
        .placed_on(&Plane::XZ)
        .expect("finite plane placement")
        .placed_at(&Location::polar(5., 3, 0., 360., true).expect("finite location"))
        .expect("holes on one plane");
    area_is(&holes, 3. * PI);
    let normal = holes.plane().z_dir();
    assert!(
        (normal - Plane::XZ.z_dir()).length() <= PLACEMENT_ROUNDING,
        "{normal:?}"
    );
}

#[test]
fn a_sketch_with_no_curves_bounds_no_area() {
    let plate = Sketch::rectangle(10., 10.).expect("a plate");
    let apart = Sketch::circle(1.)
        .expect("a circle")
        .translated(20., 0.)
        .expect("finite sketch motion");
    let empty = plate.intersect(&apart).expect("nothing in common");
    area_is(&empty, 0.);
    assert_eq!(
        empty
            .aligned([Some(Align::Min), Some(Align::Min)])
            .expect("an aligned sketch"),
        empty
    );
    let error = empty.extrude(1.).expect_err("no area");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn curves_not_finite_arcs_past_a_whole_turn_and_curves_crossing_the_next_are_refused() {
    let p = Point2::new;
    let circle = |radius: f64| SketchCurve::Circle {
        centre: p(0., 0.),
        radius,
    };
    let line = |start: Point2, end: Point2| SketchCurve::Line { start, end };
    // A three-quarter arc from (-1, 0) round to (0, 1), and lines back by way of (2, -1): the first
    // line, beside the arc, crosses it at (1, 0).
    let crossing = [
        SketchCurve::Arc {
            centre: p(0., 0.),
            start: p(-1., 0.),
            angle: 270.,
        },
        line(p(0., 1.), p(2., -1.)),
        line(p(2., -1.), p(-1., 0.)),
    ];
    let turn = 400f64.to_radians();
    let past_a_turn = [
        SketchCurve::Arc {
            centre: p(0., 0.),
            start: p(1., 0.),
            angle: 400.,
        },
        line(
            p(golf_spaces::real::cos(turn), golf_spaces::real::sin(turn)),
            p(1., 0.),
        ),
    ];
    for curves in [
        vec![circle(f64::NAN)],
        vec![circle(f64::INFINITY)],
        vec![
            line(p(0., 0.), p(f64::NAN, 1.)),
            line(p(f64::NAN, 1.), p(0., 0.)),
        ],
        crossing.to_vec(),
        past_a_turn.to_vec(),
    ] {
        let error = Sketch::from_curves(&curves).expect_err("a bad loop");
        assert_eq!(
            error.kind,
            ErrorKind::InvalidArgument,
            "{curves:?}: {error}"
        );
    }
    // A whole turn is a circle, and lines and arcs that meet tangentially meet only at their ends.
    let whole = Sketch::from_curves(&[SketchCurve::Arc {
        centre: p(0., 0.),
        start: p(1., 0.),
        angle: 360.,
    }])
    .expect("one whole turn");
    area_is(&whole, PI);
    let slot = Sketch::from_curves(&[
        line(p(0., -1.), p(2., -1.)),
        SketchCurve::Arc {
            centre: p(2., 0.),
            start: p(2., -1.),
            angle: 180.,
        },
        line(p(2., 1.), p(0., 1.)),
        SketchCurve::Arc {
            centre: p(0., 0.),
            start: p(0., 1.),
            angle: 180.,
        },
    ])
    .expect("a slot");
    area_is(&slot, 4. + PI);
}

#[test]
fn a_spline_closed_by_its_chord_has_its_closed_form_area_box_and_combinations() {
    let p = Point2::new;
    let line = |a: Point2, b: Point2| SketchCurve::Line { start: a, end: b };
    // Through three points at equal chords the spline is the parabola y = x (3 - x).
    let arch =
        SketchCurve::spline(&[p(0., 0.), p(1.5, 2.25), p(3., 0.)], None).expect("a parabola");
    let sketch = Sketch::from_curves(&[arch, line(p(3., 0.), p(0., 0.))]).expect("a closed loop");
    area_is(&sketch, 4.5);
    let (lo, hi) = sketch.bounds().expect("the sketch's curves");
    let off = [lo[0], lo[1], hi[0] - 3., hi[1] - 2.25]
        .iter()
        .fold(0., |m: f64, d| m.max(d.abs()));
    assert!(off <= PLACEMENT_ROUNDING, "{lo:?} {hi:?}");
    let curves = sketch.curves().expect("the sketch's curves");
    assert!(
        matches!(
            curves.as_slice(),
            [SketchCurve::Spline(_), SketchCurve::Line { .. }]
        ),
        "{curves:?}"
    );
    // A post from x = 1 to 2 and y = -1 to 1: its top half is inside the arch.
    let post = Sketch::rectangle(1., 2.)
        .expect("a post")
        .translated(1.5, 0.)
        .expect("finite sketch motion");
    area_is(&sketch.fuse(&post).expect("a fuse"), 5.5);
    area_is(&sketch.cut(&post).expect("a cut"), 3.5);
    area_is(&sketch.intersect(&post).expect("an intersection"), 1.);
    let turned = sketch
        .rotated(30.)
        .expect("finite sketch motion")
        .translated(2., -1.)
        .expect("finite sketch motion");
    area_is(&turned, 4.5);
    // A spline that crosses the line closing it.
    let crossing =
        SketchCurve::spline(&[p(0., 0.), p(1., 1.), p(2., -1.), p(3., 0.)], None).expect("a cubic");
    let error = Sketch::from_curves(&[crossing, line(p(3., 0.), p(0., 0.))])
        .expect_err("the loop crosses itself");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    // A closed spline of straight spans whose first and third spans cross.
    let points = [[0., 0.], [3., 3.], [0., 3.], [2., 0.], [0., 0.]].map(|[x, y]| p(x, y));
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 2., 3., 4., 4.], 1, false)
        .expect("degree one knots");
    let crossing =
        golf_core::nurbs::Spline::new(knots, points.to_vec(), None).expect("a closed spline");
    let error = Sketch::from_curves(&[SketchCurve::Spline(crossing)])
        .expect_err("the spline crosses itself");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn curves_that_meet_tangentially_at_their_shared_end_join() {
    // The angle between the curves at their shared end, in radians.
    const TILT: f64 = 3e-6;
    let p = Point2::new;
    let line = |start: Point2, end: Point2| SketchCurve::Line { start, end };
    let arc = |centre: Point2, start: Point2, angle: f64| SketchCurve::Arc {
        centre,
        start,
        angle,
    };
    // A line along y = 0 to (2, 0), then a clockwise quarter arc that leaves (2, 0) back along the
    // line, 3e-6 radians above it and curving up to (1, 1): the arc stays within a millionth of a
    // millimetre of the line for a third of a millimetre.
    let sketch = Sketch::from_curves(&[
        line(p(0., 0.), p(2., 0.)),
        arc(p(2. + TILT, 1.), p(2., 0.), -90.),
        line(p(1. + TILT, 1. + TILT), p(0., 0.)),
    ])
    .expect("a line and an arc tangent at their shared end");
    assert!(sketch.area() > 0.);
    // Two arcs that meet at (0, 0) with tangents 3e-6 radians apart, the larger leaving back along
    // the smaller.
    let (sin, cos) = (0.5, 3f64.sqrt() / 2.);
    let end = p(
        3. * TILT * (1. - cos) - 3. * sin,
        3. + 3. * TILT * sin - 3. * cos,
    );
    let sketch = Sketch::from_curves(&[
        arc(p(0., 1.), p(-1., 1.), 90.),
        arc(p(3. * TILT, 3.), p(0., 0.), -30.),
        line(end, p(-1., 1.)),
    ])
    .expect("two arcs tangent at their shared end");
    assert!(sketch.area() > 0.);
}

#[test]
fn a_loop_that_touches_itself_away_from_the_ends_is_refused() {
    let p = Point2::new;
    let line = |a: [f64; 2], b: [f64; 2]| SketchCurve::Line {
        start: p(a[0], a[1]),
        end: p(b[0], b[1]),
    };
    // The vertex at (2, 0) lies on the first edge.
    let error = Sketch::from_curves(&[
        line([0., 0.], [4., 0.]),
        line([4., 0.], [4., 4.]),
        line([4., 4.], [2., 0.]),
        line([2., 0.], [0., 4.]),
        line([0., 4.], [0., 0.]),
    ])
    .expect_err("the loop touches itself");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

fn lines_and_arcs(sketch: &Sketch) -> (usize, usize) {
    let curves = sketch.curves().expect("lines and arcs");
    let lines = curves
        .iter()
        .filter(|c| matches!(c, SketchCurve::Line { .. }))
        .count();
    (lines, curves.len() - lines)
}

#[test]
fn a_rectangles_corners_filleted_make_the_rounded_rectangle() {
    let filleted = Sketch::rectangle(10., 6.)
        .expect("a rectangle")
        .fillet_corners(1.)
        .expect("the corners round");
    let rounded = Sketch::rounded_rectangle(10., 6., 1.).expect("a rounded rectangle");
    area_is(&filleted, rounded.area());
    assert_eq!(lines_and_arcs(&filleted), (4, 4));
    assert_eq!(filleted.bounds().ok(), rounded.bounds().ok());
}

#[test]
fn an_offset_grows_with_round_corners_and_shrinks_with_sharp_ones() {
    let rectangle = Sketch::rectangle(10., 6.).expect("a rectangle");
    let grown = rectangle.offset(1.).expect("it grows");
    area_is(&grown, 60. + 32. + PI);
    assert_eq!(lines_and_arcs(&grown), (4, 4));
    let shrunk = rectangle.offset(-1.).expect("it shrinks");
    area_is(&shrunk, 32.);
    assert_eq!(lines_and_arcs(&shrunk), (4, 0));
}

#[test]
fn an_offset_with_extended_corners_keeps_a_rectangle_a_rectangle() {
    let rectangle = Sketch::rectangle(10., 6.).expect("a rectangle");
    let grown = rectangle
        .offset_with(1., Corners::Extend)
        .expect("it grows");
    area_is(&grown, 12. * 8.);
    // Each side, and two lines at each corner.
    assert_eq!(lines_and_arcs(&grown), (12, 0));
    let round = rectangle.offset_with(1., Corners::Round).expect("it grows");
    assert_eq!(round, rectangle.offset(1.).expect("it grows"));
}

#[test]
fn an_outline_is_the_band_inside_outside_or_either_side_of_the_sketch() {
    let rectangle = Sketch::rectangle(10., 6.).expect("a rectangle");
    let band = |side, corners| {
        rectangle
            .outline(1., side, corners)
            .expect("a band along the outline")
    };
    let inside = band(OutlineSide::Inside, Corners::Round);
    area_is(&inside, 60. - 32.);
    // The rectangle, and the hole it shrinks to.
    assert_eq!(lines_and_arcs(&inside), (8, 0));
    area_is(&band(OutlineSide::Outside, Corners::Round), 32. + PI);
    area_is(&band(OutlineSide::Outside, Corners::Extend), 96. - 60.);
    area_is(&band(OutlineSide::Both, Corners::Extend), 96. - 32.);
    // A bar narrower than twice the width is all band inside.
    let bar = Sketch::rectangle(10., 1.).expect("a bar");
    let all = bar
        .outline(1., OutlineSide::Inside, Corners::Round)
        .expect("the whole bar");
    area_is(&all, 10.);
    let error = bar
        .outline(0., OutlineSide::Both, Corners::Round)
        .expect_err("no width");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}

#[test]
fn a_split_keeps_the_side_of_the_line_asked_for() {
    let circle = Sketch::circle(2.).expect("a circle");
    for (keep, ys) in [(Keep::Above, [0., 2.]), (Keep::Below, [-2., 0.])] {
        let half = circle
            .split(Point2::ZERO, Vector2::X, keep)
            .expect("a half disc");
        area_is(&half, 2. * PI);
        let (lo, hi) = half.bounds().expect("bounds");
        assert!(
            (lo[1] - ys[0]).abs() <= PLACEMENT_ROUNDING
                && (hi[1] - ys[1]).abs() <= PLACEMENT_ROUNDING,
            "{keep:?}: {lo:?} to {hi:?}"
        );
    }
    for (through, keep) in [
        (Point2::ZERO, Keep::Both),
        (Point2::new(0., 5.), Keep::Above),
    ] {
        let error = circle
            .split(through, Vector2::X, keep)
            .expect_err("nothing to keep");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

#[test]
fn a_ring_split_and_filleted_rounds_each_corner_against_its_arc() {
    // Half a ring from radius 6 to 10, its four corners rounded by 1. At the outer arc each corner
    // loses as at a half disc's; at the inner, as at a notch's, the arc touching the ring from
    // outside its hole.
    let r: f64 = 1.;
    let ring = Sketch::circle(10.)
        .expect("a disc")
        .cut(&Sketch::circle(6.).expect("a hole"))
        .expect("a ring");
    let kidney = ring
        .split(Point2::ZERO, Vector2::X, Keep::Above)
        .expect("half a ring")
        .fillet_corners(r)
        .expect("the corners round");
    let outer = |big: f64| {
        let x = ((big - r) * (big - r) - r * r).sqrt();
        let theta = r.atan2(x);
        big * big * theta / 2. - x * r / 2. - r * r * (PI / 2. + theta) / 2.
    };
    let inner = |big: f64| {
        let x = ((big + r) * (big + r) - r * r).sqrt();
        let theta = r.atan2(x);
        x * r / 2. - big * big * theta / 2. - r * r * (PI / 2. - theta) / 2.
    };
    area_is(&kidney, 32. * PI - 2. * outer(10.) - 2. * inner(6.));
    assert_eq!(lines_and_arcs(&kidney), (2, 6));
}

#[test]
fn a_fillet_too_large_and_an_offset_leaving_nothing_are_refused() {
    let too_large = Sketch::rectangle(2., 2.)
        .expect("a square")
        .fillet_corners(1.5)
        .expect_err("the arcs pass each other");
    assert_eq!(too_large.kind, ErrorKind::InvalidArgument, "{too_large}");
    let nothing = Sketch::rectangle(10., 1.)
        .expect("a bar")
        .offset(-0.6)
        .expect_err("nothing is left");
    assert_eq!(nothing.kind, ErrorKind::InvalidArgument, "{nothing}");
}

#[test]
fn corners_beside_a_spline_round() {
    let arch = Sketch::from_curves(&[
        SketchCurve::spline(
            &[
                Point2::new(0., 0.),
                Point2::new(2., 1.),
                Point2::new(4., 0.),
            ],
            None,
        )
        .expect("a spline"),
        SketchCurve::Line {
            start: Point2::new(4., 0.),
            end: Point2::new(0., 0.),
        },
    ])
    .expect("an arch");
    let rounded = arch.fillet_corners(0.1).expect("a spline's corners round");
    let curves = rounded.curves().expect("the rounded arch's curves");
    let arcs = curves
        .iter()
        .filter(|c| matches!(c, SketchCurve::Arc { .. }))
        .count();
    assert_eq!(
        (curves.len(), arcs),
        (4, 2),
        "a line, a spline and two arcs"
    );
}

#[test]
fn shallow_corners_exact_touches_and_arcs_across_a_hole_at_the_join_distance() {
    // A polygon of 360 sides shrunk: its moved sides overrun each corner by less than the join
    // distance, and the corners stay sharp.
    let (sides, radius) = (360, 10.);
    let turn = PI / sides as f64;
    let polygon = Sketch::regular_polygon(radius, sides).expect("a polygon");
    for d in [0.05, 0.1] {
        let shrunk = polygon.offset(-d).expect("it shrinks");
        area_is(
            &shrunk,
            sides as f64 * (radius * turn.cos() - d).powi(2) * turn.tan(),
        );
    }
    // Shrunk by half its width, a bar is nothing.
    let nothing = Sketch::rectangle(10., 2.)
        .expect("a bar")
        .offset(-1.)
        .expect_err("nothing is left");
    assert_eq!(nothing.kind, ErrorKind::InvalidArgument, "{nothing}");
    // The arc at the corner by the hole crosses it.
    let holed = Sketch::rectangle(10., 10.)
        .expect("a plate")
        .translated(5., 5.)
        .expect("finite sketch motion")
        .cut(
            &Sketch::circle(0.3)
                .expect("a hole")
                .translated(1., 1.)
                .expect("finite sketch motion"),
        )
        .expect("a holed plate");
    let crossing = holed
        .fillet_corners(3.)
        .expect_err("an arc crosses the hole");
    assert_eq!(crossing.kind, ErrorKind::InvalidArgument, "{crossing}");
}

/// How near a part's integrated area must be to its closed form, relative to it.
const INTEGRATED_AREA: f64 = 1e-9;
/// How far a unit normal of a placed plane may be from its closed form by rounding.
const NORMAL_ROUNDING: f64 = 1e-12;

#[test]
fn a_sketch_s_face_is_a_sheet_for_each_region_gathered_not_fused() {
    let circle = |r: f64| SketchCurve::Circle {
        centre: Point2::ZERO,
        radius: r,
    };
    let rings = Sketch::from_curves(&[circle(3.), circle(2.), circle(1.)]).expect("three rings");
    let faces = rings.face().expect("a ring and an island");
    assert!(faces.is_valid());
    assert_eq!(
        (faces.num_solids(), faces.num_sheets(), faces.num_faces()),
        (0, 2, 2)
    );
    let edges = faces
        .faces()
        .iter()
        .map(|face| face.edges(&faces).expect("the face's edges").len())
        .collect::<Vec<_>>();
    assert_eq!(edges, [2, 1]);
    let area = faces.area().expect("the faces have domains");
    let expected = PI * (9. - 4. + 1.);
    assert!(
        (area - expected).abs() <= INTEGRATED_AREA * expected,
        "{area} mm², expected {expected}"
    );

    let upright = Sketch::rectangle(4., 3.)
        .and_then(|s| s.placed_on(&Plane::XZ))
        .expect("a rectangle on the XZ plane");
    let face = upright.face().expect("a rectangle");
    let [only] = &face.faces()[..] else {
        panic!("one face")
    };
    let normal = only.normal(&face).expect("a flat face");
    assert!(
        (normal - Plane::XZ.z_dir()).length() <= NORMAL_ROUNDING,
        "{normal}"
    );
}

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

/// Each curve of each chain as its kind and its ends: 'l' for a line, 'a' for an arc.
fn shapes(chains: &[Chain]) -> Vec<Vec<(char, Point2, Point2)>> {
    chains
        .iter()
        .map(|c| {
            c.curves()
                .expect("the chain has curves")
                .iter()
                .map(|curve| match curve {
                    SketchCurve::Line { start, end } => ('l', *start, *end),
                    SketchCurve::Arc {
                        centre,
                        start,
                        angle,
                    } => {
                        let turn = angle.to_radians();
                        let (s, c) = (turn.sin(), turn.cos());
                        let r = *start - *centre;
                        let end = *centre + Vector2::new(r.x * c - r.y * s, r.x * s + r.y * c);
                        ('a', *start, end)
                    }
                    other => panic!("an offset of lines is lines and arcs, not {other:?}"),
                })
                .collect()
        })
        .collect()
}

fn shapes_are(chains: &[Chain], expected: &[&[(char, Point2, Point2)]]) {
    let found = shapes(chains);
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for (f, e) in found.iter().zip(expected) {
        assert_eq!(f.len(), e.len(), "{found:?}");
        for ((fk, fa, fb), (ek, ea, eb)) in f.iter().zip(e.iter()) {
            assert_eq!(fk, ek);
            let near = |a: Point2, b: Point2| (a - b).length() <= PLACEMENT_ROUNDING;
            assert!(near(*fa, *ea) && near(*fb, *eb), "{found:?}");
        }
    }
}

/// An L from (0, 0) to (2, 0), turning left there to (2, 1).
fn l_chain() -> Chain {
    Chain::polyline(&[p(0., 0.), p(2., 0.), p(2., 1.)]).expect("an L")
}

#[test]
fn a_chain_offsets_to_its_left_by_a_positive_distance() {
    let line = Chain::polyline(&[p(0., 0.), p(1., 0.)]).expect("a line");
    shapes_are(
        &line.offset(1., Corners::Round).expect("it moves").chains,
        &[&[('l', p(0., 1.), p(1., 1.))]],
    );
    shapes_are(
        &line.offset(-1., Corners::Round).expect("it moves").chains,
        &[&[('l', p(0., -1.), p(1., -1.))]],
    );
    // An arc run anticlockwise has its centre on its left: it moves in to a radius of 1.5.
    let arc = SketchCurve::Arc {
        centre: p(0., 0.),
        start: p(2., 0.),
        angle: 90.,
    };
    let arc = Chain::from_curves(&[arc]).expect("an arc");
    shapes_are(
        &arc.offset(0.5, Corners::Round).expect("it moves").chains,
        &[&[('a', p(1.5, 0.), p(0., 1.5))]],
    );
}

#[test]
fn an_l_offsets_inside_its_turn_trimmed_and_around_it_with_corners_filled() {
    let l = l_chain();
    shapes_are(
        &l.offset(0.5, Corners::Round).expect("it moves").chains,
        &[&[
            ('l', p(0., 0.5), p(1.5, 0.5)),
            ('l', p(1.5, 0.5), p(1.5, 1.)),
        ]],
    );
    shapes_are(
        &l.offset(-0.5, Corners::Round).expect("it moves").chains,
        &[&[
            ('l', p(0., -0.5), p(2., -0.5)),
            ('a', p(2., -0.5), p(2.5, 0.)),
            ('l', p(2.5, 0.), p(2.5, 1.)),
        ]],
    );
    shapes_are(
        &l.offset(-0.5, Corners::Extend).expect("it moves").chains,
        &[&[
            ('l', p(0., -0.5), p(2., -0.5)),
            ('l', p(2., -0.5), p(2.5, -0.5)),
            ('l', p(2.5, -0.5), p(2.5, 0.)),
            ('l', p(2.5, 0.), p(2.5, 1.)),
        ]],
    );
    // Both sides, the right first: it holds the first piece moved from the first curve.
    let both = l.offset_both(0.5, Corners::Round).expect("it moves");
    assert!(both.loops.is_empty());
    let counts = shapes(&both.chains)
        .iter()
        .map(Vec::len)
        .collect::<Vec<_>>();
    assert_eq!(counts, [3, 2]);
}

#[test]
fn a_keyholes_pocket_offsets_inside_to_a_loop_its_narrow_neck_cuts_off() {
    // A neck 1 wide from y = 4 down to a pocket 4 wide and 2 deep, the inside on the chain's left.
    let keyhole = Chain::polyline(&[
        p(-0.5, 4.),
        p(-0.5, 2.),
        p(-2., 2.),
        p(-2., 0.),
        p(2., 0.),
        p(2., 2.),
        p(0.5, 2.),
        p(0.5, 4.),
    ])
    .expect("a keyhole");
    // Moved 0.6 inside, the neck's sides are nearer each other than 0.6 and go. The pocket gives a
    // loop: the 2.8 by 0.8 rectangle, its top cut by arcs of 0.6 about the neck's corners (∓0.5,
    // 2), which meet at x = 0. Above y = 1.4 each arc bounds 0.3 less a circle's segment from its
    // centre's foot out 0.5.
    let (r, a) = (0.6f64, 0.5f64);
    let quadrant = (a * (r * r - a * a).sqrt() + r * r * (a / r).asin()) / 2.;
    let area = 2.8 * 0.8 + 2. * (r * a - quadrant);
    let inside = keyhole.offset(r, Corners::Round).expect("it moves");
    assert!(inside.chains.is_empty());
    assert_eq!(inside.loops.len(), 1);
    let found = inside.loops[0].area();
    assert!(
        (found - area).abs() <= AREA_ROUNDING,
        "{found} is not {area}"
    );
    // Both ways, the outside is an open chain beside the loop.
    let both = keyhole.offset_both(r, Corners::Round).expect("it moves");
    assert_eq!((both.chains.len(), both.loops.len()), (1, 1));
    assert!((both.loops[0].area() - area).abs() <= AREA_ROUNDING);
}

#[test]
fn an_offset_with_nothing_left_is_empty_and_bad_distances_are_refused() {
    // A U 0.6 wide moved 0.5 inside: every part is nearer the other side.
    let u = Chain::polyline(&[p(0., 2.), p(0., 0.), p(0.6, 0.), p(0.6, 2.)]).expect("a U");
    let nothing = u.offset(0.5, Corners::Round).expect("it moves");
    assert!(nothing.chains.is_empty() && nothing.loops.is_empty());
    let l = l_chain();
    for distance in [0., -1.] {
        let e = l
            .offset_both(distance, Corners::Round)
            .expect_err("not positive");
        assert_eq!(e.kind, ErrorKind::InvalidArgument);
    }
    let e = l.offset(f64::NAN, Corners::Round).expect_err("not finite");
    assert_eq!(e.kind, ErrorKind::InvalidArgument);
}

#[test]
fn curves_trim_to_their_parts_the_distance_from_chains() {
    // The L's lines moved 0.5 inside cross at (1.5, 0.5); past it they are nearer the L.
    let line = |start, end| SketchCurve::Line { start, end };
    let curves = [line(p(0., 0.5), p(2., 0.5)), line(p(1.5, 0.), p(1.5, 1.))];
    let parts = trim_offsets(&curves, &[l_chain()], 0.5).expect("they trim");
    let chain = Chain::from_curves(&parts).expect("the parts join");
    shapes_are(
        &[chain],
        &[&[
            ('l', p(0., 0.5), p(1.5, 0.5)),
            ('l', p(1.5, 0.5), p(1.5, 1.)),
        ]],
    );
    let other = l_chain().placed_on(&Plane::XZ).expect("placed");
    let e = trim_offsets(&curves, &[l_chain(), other], 0.5).expect_err("two planes");
    assert_eq!(e.kind, ErrorKind::InvalidArgument);
}

#[test]
fn an_offset_that_touches_itself_across_a_neck_twice_the_distance_wide_splits_there() {
    // A keyhole whose neck, 1 wide, leads left into a pocket 10 wide and 4 tall, the inside on the
    // chain's right. The pocket's floor and roof have corners pointing in at (0, 1) and (0, 3):
    // moved 1 inside, their arcs touch at (0, 2), and the pocket's loop splits there in two.
    let keyhole = Chain::polyline(&[
        p(-7., 2.5),
        p(-5., 2.5),
        p(-5., 4.),
        p(-1., 4.),
        p(0., 3.),
        p(1., 4.),
        p(5., 4.),
        p(5., 0.),
        p(1., 0.),
        p(0., 1.),
        p(-1., 0.),
        p(-5., 0.),
        p(-5., 1.5),
        p(-7., 1.5),
    ])
    .expect("a keyhole");
    let inside = keyhole.offset(-1., Corners::Round).expect("it moves");
    assert!(inside.chains.is_empty());
    // Each half is its 4 by 2 rectangle less, beside each corner pointing in at (0, 3) or (0, 1),
    // the sector of the arc about it, an eighth of a turn, and the triangle from the corner to the
    // arc's end and on to the moved side's end, √2 along the rectangle's edge: π / 8 + 1 / 2. The
    // left half also gains, either side of y = 2, the strip between x = -4 and an arc of 1 about the
    // neck's corner (-5, 2 ± 0.5), 0.5 high.
    let right = 8. - 2. * (0.5 + PI / 8.);
    let a = 0.5f64;
    let strip = a - (a * (1. - a * a).sqrt() + a.asin()) / 2.;
    let left = right + 2. * strip;
    let areas = inside.loops.iter().map(Sketch::area).collect::<Vec<_>>();
    assert_eq!(areas.len(), 2, "{areas:?}");
    for (found, area) in areas.iter().zip([left, right]) {
        assert!(
            (found - area).abs() <= AREA_ROUNDING,
            "{found} is not {area}"
        );
    }
    // Without the neck the pocket is open on its left: the chain's offset touches itself at
    // (5, 2) and gives a loop of the right half, and an open chain of the rest.
    let open = Chain::polyline(&[
        p(0., 1.),
        p(0., 0.),
        p(4., 0.),
        p(5., 1.),
        p(6., 0.),
        p(10., 0.),
        p(10., 4.),
        p(6., 4.),
        p(5., 3.),
        p(4., 4.),
        p(0., 4.),
        p(0., 1.5),
    ])
    .expect("an open pocket");
    let inside = open.offset(1., Corners::Round).expect("it moves");
    assert_eq!((inside.chains.len(), inside.loops.len()), (1, 1));
    let found = inside.loops[0].area();
    assert!(
        (found - right).abs() <= AREA_ROUNDING,
        "{found} is not {right}"
    );
    let ends = shapes(&inside.chains)[0]
        .iter()
        .map(|&(_, start, end)| [start, end])
        .collect::<Vec<_>>();
    let near = |a: Point2, b: Point2| (a - b).length() <= PLACEMENT_ROUNDING;
    assert!(near(ends[0][0], p(1., 1.)), "{ends:?}");
    assert!(near(ends[ends.len() - 1][1], p(1., 1.5)), "{ends:?}");
}

#[test]
fn an_offset_whose_corner_meets_another_side_without_crossing_splits_there() {
    // A pocket 10 wide and 4 tall, open at the top of its right side, the inside on the chain's
    // right. Its roof has a right-angled V pointing down to (0, 1 + √2): moved 1 inside with
    // extended corners, the V's sides meet at (0, 1), on the floor moved up 1, and leave it again.
    let root = 2f64.sqrt();
    let side = 3. - root;
    let points = [
        p(5., 3.5),
        p(5., 0.),
        p(-5., 0.),
        p(-5., 4.),
        p(-side, 4.),
        p(0., 1. + root),
        p(side, 4.),
        p(5., 4.),
    ];
    let pocket = Chain::polyline(&points).expect("a pocket");
    // Each half is the square from x = ±4 to ±2 between y = 1 and 3, and the triangle under the
    // V's moved side y = 1 + |x| from there to x = 0: 4 + 2.
    let inside = pocket.offset(-1., Corners::Extend).expect("it moves");
    assert!(inside.chains.is_empty());
    let areas = inside.loops.iter().map(Sketch::area).collect::<Vec<_>>();
    assert_eq!(areas.len(), 2, "{areas:?}");
    for found in areas {
        assert!((found - 6.).abs() <= AREA_ROUNDING, "{found} is not 6");
    }
    // Far from the origin the touch is found the same way.
    let far = points.map(|q| q + Vector2::new(1e6, 1e6));
    let far = Chain::polyline(&far).expect("a pocket far away");
    let inside = far.offset(-1., Corners::Extend).expect("it moves");
    assert_eq!((inside.chains.len(), inside.loops.len()), (0, 2));
}

#[test]
fn two_pockets_joined_by_a_slot_twice_the_distance_wide_offset_to_a_loop_each() {
    // The keyhole above with a slot 2 wide, from x = -1 to 1 between y = 1 and 3, in
    // place of the corners pointing in. Moved 1 inside, the slot's sides both move to y = 2, on
    // top of one another and bounding nothing: they are left out, and each pocket is a loop.
    let keyhole = Chain::polyline(&[
        p(-7., 2.5),
        p(-5., 2.5),
        p(-5., 4.),
        p(-1., 4.),
        p(-1., 3.),
        p(1., 3.),
        p(1., 4.),
        p(5., 4.),
        p(5., 0.),
        p(1., 0.),
        p(1., 1.),
        p(-1., 1.),
        p(-1., 0.),
        p(-5., 0.),
        p(-5., 1.5),
        p(-7., 1.5),
    ])
    .expect("two pockets");
    let inside = keyhole.offset(-1., Corners::Round).expect("it moves");
    assert!(inside.chains.is_empty(), "{:?}", shapes(&inside.chains));
    // Each pocket is its 2 by 2 square and, towards the slot, the 1 by 2 rectangle beside it less
    // the quarter circles of 1 about the slot's corners, which meet at y = 2. The left pocket
    // gains the neck's strips as above.
    let right = 4. + 2. - PI / 2.;
    let a = 0.5f64;
    let strip = a - (a * (1. - a * a).sqrt() + a.asin()) / 2.;
    let areas = inside.loops.iter().map(Sketch::area).collect::<Vec<_>>();
    assert_eq!(areas.len(), 2, "{areas:?}");
    for (found, area) in areas.iter().zip([right + 2. * strip, right]) {
        assert!(
            (found - area).abs() <= AREA_ROUNDING,
            "{found} is not {area}"
        );
    }
}

/// The area between the line y = 0 and a circle of `radius` touching it from above at x = 0, out
/// to x = `half`: `r² (2 sin θ - sin θ cos θ - θ) / 2`, with `sin θ = half / r`.
fn under_circle(radius: f64, half: f64) -> f64 {
    let sin = half / radius;
    let (cos, angle) = ((1. - sin * sin).sqrt(), sin.asin());
    radius * radius * (2. * sin - sin * cos - angle) / 2.
}

#[test]
fn moved_sides_that_touch_along_a_large_radius_split_the_offset_at_the_touch() {
    // A pocket 10 wide, open at the top of its right side, the inside on the chain's right. Its
    // roof is an arc of 1000 about (0, 1002 + floor), 2 above the floor's middle. Moved 1 inside,
    // the roof's arc of 1001 touches the floor moved up 1 at x = 0 and stays within the join
    // distance of it for about ±0.03: the offset is split there into a loop each side.
    let (big, half) = (1000f64, 5f64);
    let rise = big - (big * big - half * half).sqrt();
    let turn = 2. * (half / big).asin().to_degrees();
    let line = |start, end| SketchCurve::Line { start, end };
    let pocket = |floor: SketchCurve, middle: f64| {
        let top = middle + 2. + rise;
        let roof = SketchCurve::Arc {
            centre: p(0., middle + 2. + big),
            start: p(-half, top),
            angle: turn,
        };
        Chain::from_curves(&[
            line(p(half, top - 0.5), p(half, 0.)),
            floor,
            line(p(-half, 0.), p(-half, top)),
            roof,
        ])
        .expect("a pocket")
    };
    let loops_are = |chain: Chain, area: f64| {
        let inside = chain.offset(-1., Corners::Round).expect("it moves");
        assert!(inside.chains.is_empty(), "{:?}", shapes(&inside.chains));
        let areas = inside.loops.iter().map(Sketch::area).collect::<Vec<_>>();
        assert_eq!(areas.len(), 2, "{areas:?}");
        for found in areas {
            assert!(
                (found - area).abs() <= AREA_ROUNDING,
                "{found} is not {area}"
            );
        }
    };
    // A straight floor: each loop is under the moved roof from x = 0 to the moved side at ±4.
    let under = under_circle(big + 1., half - 1.);
    loops_are(pocket(line(p(half, 0.), p(-half, 0.)), 0.), under);
    // A floor that is an arc of 1000 too, rising `rise` to its middle: moved, it is an arc of
    // 1001 touching the roof's, and each loop is twice as large.
    let floor = SketchCurve::Arc {
        centre: p(0., rise - big),
        start: p(half, 0.),
        angle: turn,
    };
    loops_are(pocket(floor, rise), 2. * under);
}

/// How far, as a fraction, what a spline through 48 points of a circle bounds may differ from
/// what the circle bounds.
const SPLINE_FIT: f64 = 1e-3;

type Sweep<'a> = dyn Fn(&Sketch) -> Result<Part> + 'a;

/// The spline through `n` points on the circle of `radius` about `centre`, back to the first,
/// leaving and reaching it along the circle's tangent there: one closed curve.
fn closed_spline_circle(centre: Point2, radius: f64, n: usize) -> SketchCurve {
    let mut points = (0..n)
        .map(|i| {
            let t = 2. * PI * i as f64 / n as f64;
            centre + Vector2::new(t.cos(), t.sin()) * radius
        })
        .collect::<Vec<_>>();
    points.push(points[0]);
    let tangent = Vector2::new(0., 1.);
    SketchCurve::spline(&points, Some([tangent, tangent])).expect("a closed spline")
}

#[test]
fn a_sketch_bounded_by_one_closed_spline_sweeps_as_its_circle_does() {
    let (centre, radius) = (Point2::new(2.05, 0.), 1.6);
    let spline =
        Sketch::from_curves(&[closed_spline_circle(centre, radius, 48)]).expect("a sketch");
    let circle = Sketch::circle(radius)
        .and_then(|c| c.translated(centre.x, centre.y))
        .expect("a circle");
    let area = PI * radius * radius;
    assert!(
        (spline.area() - area).abs() <= SPLINE_FIT * area,
        "area {} against {area}",
        spline.area()
    );
    let up = Path::line(Point3::ZERO, Point3::new(0., 0., 5.)).expect("a line");
    let lifted = Location::translation(0., 0., 5.).expect("a translation");
    let sweeps: [(&str, &Sweep<'_>); 6] = [
        ("extrude", &|s| s.extrude(5.)),
        ("revolve", &|s| s.revolve(&Axis::Y, 360.)),
        ("sweep_helical", &|s| s.sweep_helical(&Axis::Y, 8., 5.)),
        ("sweep", &|s| s.sweep(&up)),
        ("sweep_translated", &|s| s.sweep_translated(&up)),
        ("loft", &|s| {
            Part::loft(&[s.clone(), s.moved(&lifted)?], LoftMatching::Length)
        }),
    ];
    let wrong = sweeps
        .iter()
        .filter_map(|(name, sweep)| {
            let of_circle = sweep(&circle)
                .unwrap_or_else(|e| panic!("{name} sweeps the circle: {e}"))
                .volume()
                .expect("a volume");
            let solid = match sweep(&spline) {
                Ok(solid) => solid,
                Err(e) => return Some(format!("{name}: {e}")),
            };
            let volume = solid.volume().expect("a volume");
            let right = solid.is_valid() && (volume - of_circle).abs() <= SPLINE_FIT * of_circle;
            (!right).then(|| format!("{name}: the spline sweeps {volume}, the circle {of_circle}"))
        })
        .collect::<Vec<_>>();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
