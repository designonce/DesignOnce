/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The contract in CONTRACT.md.

use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::sync::Arc;

use golf_core::geometry::Cylinder;
use golf_core::geometry::GeometryError;
use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_sketch::Entity;
use golf_sketch::EntityId;
use golf_sketch::Sketch;
use golf_sketch::SketchError;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;

const TOLERANCE: f64 = 1e-9;

/// The share of an area its closed form may be missed by in rounding.
const AREA_ROUNDING: f64 = 1e-14;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn sketch() -> Sketch {
    Sketch::new(SketchSurface::XY)
}

/// The rectangle from `(x0, y0)` to `(x1, y1)` as four segments with points of their own, given
/// out of order and some backwards.
fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Sketch {
    let mut s = sketch();
    s.segment(p(x0, y0), p(x1, y0));
    s.segment(p(x0, y1), p(x1, y1));
    s.segment(p(x1, y0), p(x1, y1));
    s.segment(p(x0, y0), p(x0, y1));
    s
}

#[test]
fn segments_given_in_any_order_join_into_one_closed_wire() {
    let found = wires(&rectangle(0., 0., 4., 3.), TOLERANCE).expect("the segments are valid");
    assert_eq!(found.len(), 1);
    assert!(found[0].closed);
    assert_eq!(found[0].curves.len(), 4);
    let regions = regions(&found);
    assert_eq!(regions.len(), 1);
    assert!((regions[0].area() - 12.).abs() <= 1e-12);
}

/// A gap joining leaves between two curves: a power of two, so that its length is exact.
const GAP: f64 = 1. / 1048576.;

/// A square from the origin to `(2, 2)` whose second side starts `GAP` above where the first ends.
fn square_with_a_gap() -> Sketch {
    let mut s = sketch();
    s.segment(p(0., 0.), p(2., 0.));
    s.segment(p(2., GAP), p(2., 2.));
    s.segment(p(2., 2.), p(0., 2.));
    s.segment(p(0., 2.), p(0., 0.));
    s
}

#[test]
fn a_wire_keeps_the_gap_at_each_join() {
    let found = wires(&square_with_a_gap(), 1e-5).expect("the segments are valid");
    assert_eq!(found.len(), 1);
    assert!(found[0].closed);
    assert_eq!(found[0].gaps(), vec![0., GAP, 0., 0.]);
}

#[test]
fn a_circle_inside_a_rectangle_is_a_hole_and_a_circle_inside_that_an_island() {
    let mut entities = rectangle(-5., -5., 5., 5.);
    entities.circle(p(0., 0.), 3.);
    entities.circle(p(0., 0.), 1.);
    let regions = regions(&wires(&entities, TOLERANCE).expect("the curves are valid"));
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].holes.len(), 1);
    assert_eq!(regions[1].holes.len(), 0);
    let expected = [100. - 9. * PI, PI];
    for (region, area) in regions.iter().zip(expected) {
        assert!((region.area() - area).abs() <= AREA_ROUNDING * area);
        assert!(region.outer.signed_area() > 0.);
        assert!(region.holes.iter().all(|h| h.signed_area() < 0.));
    }
}

#[test]
fn an_open_chain_bounds_no_region() {
    let mut entities = sketch();
    entities.segment(p(0., 0.), p(1., 0.));
    entities.segment(p(1., 0.), p(1., 1.));
    let found = wires(&entities, TOLERANCE).expect("the segments are valid");
    assert_eq!(found.len(), 1);
    assert!(!found[0].closed);
    assert!(regions(&found).is_empty());
}

#[test]
fn a_closed_wire_with_no_curves_bounds_no_region() {
    let mut found = wires(&rectangle(0., 0., 1., 1.), TOLERANCE).expect("the segments are valid");
    found.insert(
        0,
        golf_sketch::Wire {
            curves: Vec::new(),
            closed: true,
        },
    );
    let regions = regions(&found);
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].outer.curves.len(), 4);
}

#[test]
fn a_slot_of_two_arcs_and_two_segments_has_its_true_area() {
    // A stadium: two half circles of radius 1 joined by segments of length 4.
    let mut entities = sketch();
    entities.segment(p(0., -1.), p(4., -1.));
    entities
        .arc_through(p(4., -1.), p(5., 0.), p(4., 1.))
        .expect("the points are not on a line");
    entities.segment(p(4., 1.), p(0., 1.));
    entities
        .arc(p(0., 0.), p(0., 1.), PI)
        .expect("the arc turns");
    let regions = regions(&wires(&entities, TOLERANCE).expect("the curves are valid"));
    assert_eq!(regions.len(), 1);
    let area = 8. + PI;
    assert!((regions[0].area() - area).abs() <= AREA_ROUNDING * area);
}

#[test]
fn a_sketchs_coordinates_are_its_surfaces_parameters() {
    let on = SketchSurface::plane(Isometry3::translation(1., 2., 3.)).expect("finite sketch plane");
    assert_eq!(on.point(p(4., 5.)), Point3::new(5., 7., 3.));
    // On a cylinder of radius 2, `u` is the length round it and `v` the height along it.
    let cylinder = Cylinder::new(2.).expect("the radius is positive");
    let on = SketchSurface::Surface(Arc::new(Placed::new(
        Surface::Cylinder(cylinder),
        golf_spaces::Rigid::new(Isometry3::translation(0., 0., 1.)).expect("finite placement"),
    )));
    let found = on.point(p(PI, 3.));
    assert!(
        (found - Point3::new(0., 2., 4.)).length() <= 1e-15,
        "{found}"
    );
}

#[test]
fn a_polygons_sides_share_the_points_at_its_corners() {
    let mut s = sketch();
    let sides = s.polygon(&[p(0., 0.), p(3., 0.), p(0., 4.)]);
    assert_eq!(s.entities.len(), 6);
    let ends = |id: EntityId| match s.entities[id.0] {
        Entity::Line { start, end } => (start, end),
        _ => panic!("a side is a line"),
    };
    // Each side ends at the point the next one starts at.
    for (i, &side) in sides.iter().enumerate() {
        assert_eq!(ends(side).1, ends(sides[(i + 1) % 3]).0);
    }
    let found = wires(&s, TOLERANCE).expect("the sides are valid");
    assert_eq!(
        (found.len(), found[0].closed, found[0].gaps()),
        (1, true, vec![0.; 3])
    );
}

#[test]
fn every_arc_is_one_arc_run_anticlockwise_on_its_circle() {
    // A quarter of the unit circle, given clockwise in three ways.
    let mut s = sketch();
    let through = s
        .arc_through(p(0., 1.), p(0.5f64.sqrt(), 0.5f64.sqrt()), p(1., 0.))
        .expect("the points are not on a line");
    let turned = s
        .arc(p(0., 0.), p(0., 1.), -PI / 2.)
        .expect("the arc turns");
    for id in [through, turned] {
        let Entity::Arc { start, end, .. } = s.entities[id.0] else {
            panic!("an arc is an arc");
        };
        let (a, b) = (
            s.point_at(start).expect("a point"),
            s.point_at(end).expect("a point"),
        );
        assert!((a - p(1., 0.)).length() <= 1e-15 && (b - p(0., 1.)).length() <= 1e-15);
        let pcurve = s.pcurve(id).expect("valid").expect("an arc is a curve");
        assert!((pcurve.span() - PI / 2.).abs() <= 1e-15);
    }
}

#[test]
fn a_line_must_run_between_points() {
    let mut s = sketch();
    let circle = s.circle(p(0., 0.), 1.);
    let point = s.point(p(2., 0.));
    let line = s.add(Entity::Line {
        start: circle,
        end: point,
    });
    assert_eq!(s.pcurve(line), Err(SketchError::NotAPoint(circle)));
    let missing = s.add(Entity::Line {
        start: point,
        end: EntityId(99),
    });
    assert_eq!(s.pcurve(missing), Err(SketchError::NoEntity(EntityId(99))));
    // Arcs and circles too.
    let arc = s.add(Entity::Arc {
        centre: point,
        start: line,
        end: point,
    });
    assert_eq!(s.pcurve(arc), Err(SketchError::NotAPoint(line)));
    let round = s.add(Entity::Circle {
        centre: EntityId(99),
        radius: 1.,
    });
    assert_eq!(s.pcurve(round), Err(SketchError::NoEntity(EntityId(99))));
}

#[test]
fn a_curve_hanging_off_a_loop_is_an_open_wire_beside_the_loop() {
    for hanging_first in [false, true] {
        let mut s = sketch();
        if hanging_first {
            s.segment(p(0., 0.), p(-1., -1.));
        }
        s.polygon(&[p(0., 0.), p(1., 0.), p(1., 1.), p(0., 1.)]);
        if !hanging_first {
            s.segment(p(0., 0.), p(-1., -1.));
        }
        let found = wires(&s, TOLERANCE).expect("the curves are valid");
        let shape = found
            .iter()
            .map(|w| (w.curves.len(), w.closed))
            .collect::<Vec<_>>();
        let want = match hanging_first {
            true => vec![(1, false), (4, true)],
            false => vec![(4, true), (1, false)],
        };
        assert_eq!(shape, want);
        let regions = regions(&found);
        assert_eq!(regions.len(), 1);
        assert!((regions[0].area() - 1.).abs() <= 1e-15);
    }
}

#[test]
fn loops_that_share_a_vertex_are_wires_of_their_own() {
    // Two unit squares meeting at the origin, outside each other.
    let mut s = sketch();
    s.polygon(&[p(0., 0.), p(1., 0.), p(1., 1.), p(0., 1.)]);
    s.polygon(&[p(0., 0.), p(-1., 0.), p(-1., -1.), p(0., -1.)]);
    let found = wires(&s, TOLERANCE).expect("the curves are valid");
    assert_eq!(
        found
            .iter()
            .map(|w| (w.curves.len(), w.closed))
            .collect::<Vec<_>>(),
        vec![(4, true), (4, true)]
    );
    let areas = regions(&found)
        .iter()
        .map(|r| (r.area(), r.holes.len()))
        .collect::<Vec<_>>();
    assert_eq!(areas, vec![(1., 0), (1., 0)]);
    // A triangle inside a 4 × 4 square, touching its corner at the origin, is a hole in it.
    let mut s = sketch();
    s.polygon(&[p(0., 0.), p(4., 0.), p(4., 4.), p(0., 4.)]);
    s.polygon(&[p(0., 0.), p(2., 1.), p(1., 2.)]);
    let found = wires(&s, TOLERANCE).expect("the curves are valid");
    assert_eq!(
        found
            .iter()
            .map(|w| (w.curves.len(), w.closed))
            .collect::<Vec<_>>(),
        vec![(4, true), (3, true)]
    );
    let regions = regions(&found);
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].holes.len(), 1);
    assert!((regions[0].area() - 14.5).abs() <= 1e-14);
}

#[test]
fn curves_that_branch_into_no_loops_are_refused() {
    // A rectangle split by a segment across its middle.
    let mut s = sketch();
    s.polygon(&[
        p(0., 0.),
        p(1., 0.),
        p(2., 0.),
        p(2., 1.),
        p(1., 1.),
        p(0., 1.),
    ]);
    s.segment(p(1., 0.), p(1., 1.));
    assert_eq!(
        wires(&s, TOLERANCE).map(|_| ()),
        Err(SketchError::Branch(p(1., 0.)))
    );
}

#[test]
fn a_curve_no_longer_than_the_tolerance_and_a_loop_of_no_width_are_refused() {
    let mut s = sketch();
    s.segment(p(0., 0.), p(1., 0.));
    let short = s.segment(p(1., 0.), p(1., 1e-10));
    assert_eq!(
        wires(&s, TOLERANCE).map(|_| ()),
        Err(SketchError::Short(short))
    );
    // A segment drawn there and back.
    let mut s = sketch();
    let there = s.segment(p(0., 0.), p(1., 0.));
    s.segment(p(1., 0.), p(0., 0.));
    assert_eq!(
        wires(&s, TOLERANCE).map(|_| ()),
        Err(SketchError::NoWidth(there))
    );
}

#[test]
fn a_hole_between_an_arc_and_its_chord_is_a_hole() {
    // A circle of radius 10, and a small one inside it whose point furthest from its start lies
    // 0.006 inside the large one, halfway along a 64th of a turn.
    let (big, small) = (10., 1e-3);
    let angle = PI / 64.;
    let near = p(angle.cos(), angle.sin()) * (big - 0.006);
    let mut entities = sketch();
    entities.circle(p(0., 0.), big);
    entities.circle(near + p(small, 0.), small);
    let regions = regions(&wires(&entities, TOLERANCE).expect("the curves are valid"));
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].holes.len(), 1);
    let area = PI * (big * big - small * small);
    assert!((regions[0].area() - area).abs() <= AREA_ROUNDING * area);
}

#[test]
fn polylines_and_splines_have_their_true_areas() {
    let mut entities = sketch();
    entities.add(Entity::Polyline(vec![
        p(0., 0.),
        p(1., 0.),
        p(1., 0.3),
        p(0., 0.3),
        p(0., 0.),
    ]));
    let regions_of = |s: &Sketch| regions(&wires(s, TOLERANCE).expect("the curves are valid"));
    let found = regions_of(&entities);
    assert_eq!(found.len(), 1);
    assert!((found[0].area() - 0.3).abs() <= AREA_ROUNDING * 0.3);
    // A quadratic arch from the origin to (2, 0) about (1, 2), closed by the segment under it.
    let mut entities = sketch();
    entities.add(Entity::Spline(
        golf_core::nurbs::Spline::bezier(vec![p(0., 0.), p(1., 2.), p(2., 0.)])
            .expect("the points are valid"),
    ));
    entities.segment(p(2., 0.), p(0., 0.));
    let found = regions_of(&entities);
    assert_eq!(found.len(), 1);
    let area = 4. / 3.;
    assert!((found[0].area() - area).abs() <= AREA_ROUNDING * area);
}

#[test]
fn a_loop_of_one_curve_that_does_not_run_round_once_is_its_two_halves() {
    let mut entities = sketch();
    entities.add(Entity::Spline(
        golf_core::nurbs::Spline::bezier(vec![p(0., 0.), p(3., 3.), p(-3., 3.), p(0., 0.)])
            .expect("the points are valid"),
    ));
    let found = wires(&entities, TOLERANCE).expect("the curve is valid");
    assert_eq!(found.len(), 1);
    assert!(found[0].closed);
    let ends = found[0].curves.iter().map(|c| c.ends()).collect::<Vec<_>>();
    assert_eq!(ends.len(), 2);
    assert_eq!(ends[0][0], p(0., 0.));
    assert_eq!(ends[0][1], ends[1][0]);
    assert_eq!(ends[1][1], p(0., 0.));
    let found = regions(&found);
    assert_eq!(found.len(), 1);
    let area = 27. / 10.;
    assert!((found[0].area() - area).abs() <= AREA_ROUNDING * area);
    // A whole circle runs round once, and stays one curve.
    let mut entities = sketch();
    entities.circle(p(0., 0.), 1.);
    let found = wires(&entities, TOLERANCE).expect("the circle is valid");
    assert_eq!(found[0].curves.len(), 1);
}

#[test]
fn an_arc_of_a_whole_turn_is_the_whole_circle_and_one_of_more_is_refused() {
    let mut s = sketch();
    for angle in [TAU, -TAU] {
        let whole = s.arc(p(0., 0.), p(2., 0.), angle).expect("a whole turn");
        let pcurve = s.pcurve(whole).expect("valid").expect("an arc is a curve");
        assert_eq!(pcurve.span(), 2. * TAU);
    }
    for angle in [3. * PI, -3. * PI, 0., f64::INFINITY] {
        assert_eq!(
            s.arc(p(0., 0.), p(2., 0.), angle).map(|_| ()),
            Err(SketchError::Geometry(GeometryError::Arc(angle))),
            "{angle}"
        );
    }
}

#[test]
fn a_wire_knows_which_way_it_runs_round_a_point_inside_it() {
    let found = wires(&rectangle(0., 0., 4., 3.), TOLERANCE).expect("the segments are valid");
    let (point, anticlockwise) = found[0].inside(TOLERANCE).expect("a point inside");
    assert!(found[0].contains(point), "{point:?}");
    let (_, reversed) = found[0]
        .reversed()
        .inside(TOLERANCE)
        .expect("a point inside");
    assert_ne!(anticlockwise, reversed);
    assert_eq!(anticlockwise, found[0].signed_area() > 0.);
}

#[test]
fn a_hole_belongs_to_the_innermost_wire_around_it() {
    let mut entities = rectangle(-10., -10., 10., 10.);
    for r in [8., 6., 4.] {
        entities.circle(p(0., 0.), r);
    }
    let regions = regions(&wires(&entities, TOLERANCE).expect("the curves are valid"));
    let expected = [400. - 64. * PI, 36. * PI - 16. * PI];
    assert_eq!(regions.len(), 2);
    for (region, area) in regions.iter().zip(expected) {
        assert_eq!(region.holes.len(), 1);
        assert!((region.area() - area).abs() <= AREA_ROUNDING * area);
    }
}

#[test]
fn a_rounded_sketch_plane_places_sketch_and_surface_points_together() {
    let (s, c) = golf_spaces::real::sin_cos(4_f64.to_radians());
    let rotation =
        golf_spaces::Rotation3::from_array([0., 0., f64::from(s as f32), f64::from(c as f32)]);
    let sketch = Sketch::new(
        SketchSurface::plane(golf_spaces::Isometry3::from_rotation(rotation))
            .expect("accepted rounded rotation"),
    );
    let uv = golf_spaces::Point2::new(100., 0.);
    let point = sketch.on.point(uv);
    assert_eq!(
        point,
        sketch.on.surface().point(golf_core::geometry::UVmm(uv))
    );
    assert!((point.length() - 100.).abs() < golf_core::geometry::BASE_TOLERANCE);
}

#[test]
fn rounded_polyline_rotation_preserves_square_area() {
    use golf_spaces::Isometry2;
    use golf_spaces::Point2;
    use golf_spaces::Rigid;
    use golf_spaces::Rotation2;
    let (sin, cos) = golf_spaces::real::sin_cos(4_f64.to_radians());
    let rotation = Rotation2::from_cos_sin_unchecked(f64::from(cos as f32), f64::from(sin as f32));
    let square = vec![
        Point2::ZERO,
        Point2::new(100., 0.),
        Point2::splat(100.),
        Point2::new(0., 100.),
        Point2::ZERO,
    ];
    let pcurve = golf_core::geometry::Pcurve::new(
        golf_core::geometry::Curve::Polyline(
            golf_core::geometry::Polyline::new(square).expect("closed square"),
        ),
        Rigid::new(Isometry2::from_rotation(rotation)).expect("rounded unit rotation"),
    );
    let wire = golf_sketch::Wire {
        curves: vec![golf_sketch::WireCurve {
            pcurve,
            reversed: false,
        }],
        closed: true,
    };
    assert!((wire.signed_area() - 10000.).abs() < 1e-9);
}
