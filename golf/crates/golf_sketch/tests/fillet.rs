/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The regions part of the contract in CONTRACT.md: rounding corners.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;

use golf_core::geometry::Curve;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchError;
use golf_sketch::SketchSurface;
use golf_sketch::WireCurve;
use golf_sketch::fillet_corners;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Point2;
use golf_spaces::Vector2;

const TOLERANCE: f64 = 1e-9;
/// How near an area of lines and arcs must be to its closed form, relative to it.
const AREA_ROUNDING: f64 = 1e-12;
/// How far a wire may turn, as a sine, where an arc meets a spline: the arc's contact is a root
/// that Newton's method finds to 1e-10 of the shapes' size of about 10, an angle of that over the
/// arc's radius of at least 0.1.
const TANGENT_TURN: f64 = 1e-7;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn regions_of(build: impl FnOnce(&mut Sketch)) -> Vec<Region> {
    let mut s = Sketch::new(SketchSurface::XY);
    build(&mut s);
    regions(&wires(&s, TOLERANCE).expect("the curves are valid"))
}

fn rounded(regions: &[Region], radius: f64) -> Vec<Region> {
    fillet_corners(regions, radius, TOLERANCE).expect("the corners round")
}

/// The area of the regions and how many lines and arcs bound them.
fn shape(regions: &[Region]) -> (f64, usize, usize) {
    let curves = regions
        .iter()
        .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
        .flat_map(|w| &w.curves)
        .collect::<Vec<_>>();
    let count = |line: bool| {
        curves
            .iter()
            .filter(|c| matches!(c.pcurve.curve(), Curve::Line(_)) == line)
            .count()
    };
    (
        regions.iter().map(Region::area).sum(),
        count(true),
        count(false),
    )
}

fn shape_is(regions: &[Region], area: f64, lines: usize, arcs: usize) {
    let (found, l, a) = shape(regions);
    assert!(
        (found - area).abs() <= AREA_ROUNDING * area,
        "the area is {found}, not {area}"
    );
    assert_eq!((l, a), (lines, arcs));
}

/// What rounding a right-angled corner by `r` takes from inside it, or adds outside it.
fn corner(r: f64) -> f64 {
    r * r * (1. - PI / 4.)
}

#[test]
fn a_rectangles_corners_round_into_quarter_circles() {
    let rectangle = regions_of(|s| {
        s.polygon(&[p(0., 0.), p(10., 0.), p(10., 6.), p(0., 6.)]);
    });
    shape_is(&rounded(&rectangle, 1.), 60. - 4. * corner(1.), 4, 4);
}

#[test]
fn a_corner_that_turns_against_the_wire_rounds_outside_the_region() {
    // An L: five corners turn the way the outline runs, and its inner corner the other way.
    let l = regions_of(|s| {
        s.polygon(&[
            p(0., 0.),
            p(6., 0.),
            p(6., 2.),
            p(2., 2.),
            p(2., 6.),
            p(0., 6.),
        ]);
    });
    shape_is(&rounded(&l, 0.5), 20. - 4. * corner(0.5), 6, 6);
    // A hole's corners turn against its wire, so rounding them adds what rounding the outline's
    // takes away.
    let plate = regions_of(|s| {
        s.polygon(&[p(0., 0.), p(10., 0.), p(10., 10.), p(0., 10.)]);
        s.polygon(&[p(3., 3.), p(7., 3.), p(7., 7.), p(3., 7.)]);
    });
    shape_is(&rounded(&plate, 1.), 84., 8, 8);
}

#[test]
fn a_corner_between_a_line_and_an_arc_rounds_into_an_arc_touching_both() {
    // A half disc of radius 5: each corner's arc of radius 1 has its centre at (±x, 1), 4 from the
    // half disc's centre. Each corner loses the sector of the half disc out to the arc, less the
    // triangle and the arc's sector between them.
    let (big, r) = (5., 1.);
    let half = regions_of(|s| {
        s.arc(p(0., 0.), p(big, 0.), PI).expect("the arc is valid");
        s.segment(p(-big, 0.), p(big, 0.));
    });
    let x = ((big - r) * (big - r) - r * r).sqrt();
    let theta = r.atan2(x);
    let lost = big * big * theta / 2. - x * r / 2. - r * r * (FRAC_PI_2 + theta) / 2.;
    shape_is(&rounded(&half, r), PI * big * big / 2. - 2. * lost, 1, 3);
}

#[test]
fn a_corner_beside_an_arc_round_the_other_way_rounds_into_an_arc_outside_it() {
    // A square of side 10 with a half disc of radius 2 cut from its top: the wire runs clockwise
    // round the notch, so each of its corners' arcs of radius 0.5 touches it from outside, its
    // centre at (5 ± x, 10 - 0.5), 2.5 from the notch's centre. Each such corner loses the triangle
    // between them, less the notch's and the arc's sectors. The square's own corners round too.
    let (big, r): (f64, f64) = (2., 0.5);
    let notched = regions_of(|s| {
        let corners = [
            p(3., 10.),
            p(0., 10.),
            p(0., 0.),
            p(10., 0.),
            p(10., 10.),
            p(7., 10.),
        ];
        for w in corners.windows(2) {
            s.segment(w[0], w[1]);
        }
        s.arc(p(5., 10.), p(3., 10.), PI).expect("the arc is valid");
    });
    let x = ((big + r) * (big + r) - r * r).sqrt();
    let theta = r.atan2(x);
    let lost = x * r / 2. - big * big * theta / 2. - r * r * (FRAC_PI_2 - theta) / 2.;
    shape_is(
        &rounded(&notched, r),
        100. - PI * big * big / 2. - 2. * lost - 4. * corner(r),
        5,
        7,
    );
}

#[test]
fn joins_where_the_curves_run_on_smoothly_are_left_as_they_are() {
    let slot = regions_of(|s| {
        s.segment(p(0., -1.), p(4., -1.));
        s.arc(p(4., 0.), p(4., -1.), PI).expect("the arc is valid");
        s.segment(p(4., 1.), p(0., 1.));
        s.arc(p(0., 0.), p(0., 1.), PI).expect("the arc is valid");
    });
    shape_is(&rounded(&slot, 0.5), 8. + PI, 2, 2);
}

#[test]
fn a_radius_too_large_for_the_sides_or_not_positive_is_refused() {
    let square = regions_of(|s| {
        s.polygon(&[p(0., 0.), p(2., 0.), p(2., 2.), p(0., 2.)]);
    });
    assert!(matches!(
        fillet_corners(&square, 1.5, TOLERANCE),
        Err(SketchError::TooLarge(_))
    ));
    // Each corner's arc fits a bar 1 wide, but those at its ends overlap across it.
    let bar = regions_of(|s| {
        s.polygon(&[p(0., 0.), p(10., 0.), p(10., 1.), p(0., 1.)]);
    });
    assert!(matches!(
        fillet_corners(&bar, 0.6, TOLERANCE),
        Err(SketchError::TooLarge(_))
    ));
    assert_eq!(
        fillet_corners(&square, 0., TOLERANCE).map(|_| ()),
        Err(SketchError::Radius(0.))
    );
}

/// The unit directions the wire runs along the curve at its start and end.
fn headings(c: &WireCurve) -> [Vector2; 2] {
    let (from, to) = c.pcurve.domain();
    let [a, b] = [from, to].map(|u| c.pcurve.tangent(u).normalize());
    match c.reversed {
        false => [a, b],
        true => [-b, -a],
    }
}

/// Each wire of the regions turns nowhere: every curve leaves the one before it along the
/// direction that one arrives in.
fn turns_nowhere(regions: &[Region]) {
    for wire in regions
        .iter()
        .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
    {
        let n = wire.curves.len();
        for (i, c) in wire.curves.iter().enumerate() {
            let next = &wire.curves[(i + 1) % n];
            let (arrive, leave) = (headings(c)[1], headings(next)[0]);
            assert!(
                arrive.dot(leave) > 0. && arrive.perp_dot(leave).abs() <= TANGENT_TURN,
                "the wire turns from {arrive:?} to {leave:?} at {:?}",
                c.ends()[1]
            );
        }
    }
}

/// The quadratic Bézier from `a` to `c` pulled towards `b`.
fn bezier(a: Point2, b: Point2, c: Point2) -> golf_sketch::Entity {
    golf_sketch::Entity::Spline(
        golf_core::nurbs::Spline::bezier(vec![a, b, c]).expect("a quadratic"),
    )
}

#[test]
fn corners_beside_a_spline_round_into_arcs_touching_it() {
    // An arch: both corners turn the way its wire runs, which runs the spline its own way, and
    // their arcs are inside it.
    let arch = regions_of(|s| {
        s.segment(p(0., 0.), p(2., 0.));
        s.add(bezier(p(2., 0.), p(1., 2.), p(0., 0.)));
    });
    let round = rounded(&arch, 0.1);
    // The spline counts with the arcs.
    let (area, lines, others) = shape(&round);
    assert_eq!((lines, others), (1, 3));
    assert!(area < 4. / 3., "the corners take from the arch's area");
    turns_nowhere(&round);
    // A square with a bump on top whose side is a spline: the wire runs the spline against its own
    // way, and its corners turn against the wire, so their arcs are outside the region.
    let bumped = regions_of(|s| {
        let corners = [
            p(3., 10.),
            p(0., 10.),
            p(0., 0.),
            p(10., 0.),
            p(10., 10.),
            p(7., 10.),
        ];
        for w in corners.windows(2) {
            s.segment(w[0], w[1]);
        }
        s.add(bezier(p(3., 10.), p(5., 14.), p(7., 10.)));
    });
    let bump = 100. + 2. / 3. * 4. * 2.;
    let round = rounded(&bumped, 0.5);
    let (area, lines, others) = shape(&round);
    assert_eq!((lines, others), (5, 7));
    // The square's own corners take 4 corner(0.5), and the bump's add to it.
    assert!(
        area > bump - 4. * corner(0.5),
        "the bump's corners add to the area"
    );
    turns_nowhere(&round);
}

#[test]
fn arcs_that_meet_take_the_side_between_them_and_one_crossing_another_loop_is_refused() {
    let square = regions_of(|s| {
        s.polygon(&[p(0., 0.), p(2., 0.), p(2., 2.), p(0., 2.)]);
    });
    shape_is(&rounded(&square, 1.), PI, 0, 4);
    // The arc at the corner by the hole passes through it.
    let holed = regions_of(|s| {
        s.polygon(&[p(0., 0.), p(10., 0.), p(10., 10.), p(0., 10.)]);
        s.circle(p(1., 1.), 0.3);
    });
    assert_eq!(
        fillet_corners(&holed, 3., TOLERANCE).map(|_| ()),
        Err(SketchError::Crossing)
    );
}

/// The part of a loop's area its line from `p` to `q` gives, by Green's theorem.
fn line_area(p: Point2, q: Point2) -> f64 {
    p.perp_dot(q) / 2.
}

/// The part of a loop's area its arc about `centre` from `from` to `to` gives, turning
/// anticlockwise where `anticlockwise`, by Green's theorem.
fn arc_area(centre: Point2, from: Point2, to: Point2, anticlockwise: bool) -> f64 {
    let (a, b) = (from - centre, to - centre);
    let turned = b.y.atan2(b.x) - a.y.atan2(a.x);
    let sweep = match anticlockwise {
        true if turned <= 0. => turned + 2. * PI,
        false if turned >= 0. => turned - 2. * PI,
        _ => turned,
    };
    (a.length_squared() * sweep + centre.perp_dot(to - from)) / 2.
}

#[test]
fn arcs_that_touch_their_curves_far_back_from_the_corner_turn_the_way_it_turns() {
    // Rounding a half disc of radius 5 by 2.5 leaves the disc of radius 2.5 on its flat side.
    let half = regions_of(|s| {
        s.arc(p(0., 0.), p(5., 0.), PI).expect("the arc is valid");
        s.segment(p(-5., 0.), p(5., 0.));
    });
    shape_is(&rounded(&half, 2.5), 6.25 * PI, 0, 2);
    // A unit disc less the part beyond its chord from 0° to 60°, rounded by 0.93: each arc's
    // centre is 0.07 from the disc's, and touches the circle 126° back from its corner.
    let r: f64 = 0.93;
    let (a, b) = (p(1., 0.), p(0.5, 3f64.sqrt() / 2.));
    let flat = regions_of(|s| {
        s.arc(p(0., 0.), b, 5. * PI / 3.).expect("the arc is valid");
        s.segment(a, b);
    });
    let out = (a + b).normalize();
    let along = (b - a).normalize();
    let across = (out.dot(a) - r).abs();
    let t = ((1. - r) * (1. - r) - across * across).sqrt();
    let centres = [-1., 1.].map(|k| out * (out.dot(a) - r) + along * (k * t));
    let on_circle = centres.map(|c| c.normalize());
    let on_chord = centres.map(|c| c + out * r);
    let area = arc_area(p(0., 0.), on_circle[1], on_circle[0], true)
        + arc_area(centres[0], on_circle[0], on_chord[0], true)
        + line_area(on_chord[0], on_chord[1])
        + arc_area(centres[1], on_chord[1], on_circle[1], true);
    shape_is(&rounded(&flat, r), area, 1, 3);
}

#[test]
fn a_corner_that_turns_against_the_wire_beside_an_arc_rounds_outside_the_arcs_circle() {
    // A disc of radius 3 with a stem 2 wide up to y = 6: where the stem meets the disc the outline
    // turns against itself, and each arc of radius 0.5 touches the circle from outside, its centre
    // at (±1.5, √10). The stem's top corners round as a rectangle's do.
    let r = 0.5;
    let joins = [1., -1.].map(|x: f64| p(x, 8f64.sqrt()));
    let keyhole = regions_of(|s| {
        s.segment(joins[0], p(1., 6.));
        s.segment(p(1., 6.), p(-1., 6.));
        s.segment(p(-1., 6.), joins[1]);
        let gap = joins[1].y.atan2(joins[1].x) - joins[0].y.atan2(joins[0].x);
        s.arc(p(0., 0.), joins[1], 2. * PI - gap)
            .expect("the arc is valid");
    });
    let centres = [1., -1.].map(|x| p(x * (1. + r), 10f64.sqrt()));
    let on_circle = centres.map(|c| c * (3. / (3. + r)));
    let on_stem = centres.map(|c| p(c.x.signum(), c.y));
    let area = arc_area(centres[0], on_circle[0], on_stem[0], false)
        + line_area(on_stem[0], p(1., 6. - r))
        + arc_area(p(1. - r, 6. - r), p(1., 6. - r), p(1. - r, 6.), true)
        + line_area(p(1. - r, 6.), p(r - 1., 6.))
        + arc_area(p(r - 1., 6. - r), p(r - 1., 6.), p(-1., 6. - r), true)
        + line_area(p(-1., 6. - r), on_stem[1])
        + arc_area(centres[1], on_stem[1], on_circle[1], false)
        + arc_area(p(0., 0.), on_circle[1], on_circle[0], true);
    shape_is(&rounded(&keyhole, r), area, 3, 5);
}

#[test]
fn a_corner_whose_arc_would_be_shorter_than_the_tolerance_is_left_sharp() {
    // The bottom bends by 5e-9 at its middle: an arc of 0.1 there would be 5e-10 long.
    let bent = regions_of(|s| {
        s.polygon(&[
            p(0., 0.),
            p(5., -1.25e-8),
            p(10., 0.),
            p(10., 6.),
            p(0., 6.),
        ]);
    });
    let out = rounded(&bent, 0.1);
    let (_, lines, arcs) = shape(&out);
    assert_eq!((out.len(), lines, arcs), (1, 5, 4));
}

#[test]
fn an_arc_that_leaves_a_hole_outside_its_region_is_refused() {
    // The arc at the corner by the hole passes inside it, leaving the hole outside the outline.
    let holed = regions_of(|s| {
        s.polygon(&[p(0., 0.), p(10., 0.), p(10., 10.), p(0., 10.)]);
        s.circle(p(0.3, 0.3), 0.1);
    });
    assert_eq!(
        fillet_corners(&holed, 3., TOLERANCE).map(|_| ()),
        Err(SketchError::Crossing)
    );
}
