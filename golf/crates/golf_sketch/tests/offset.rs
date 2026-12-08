/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The regions part of the contract in CONTRACT.md: growing and shrinking regions.

use core::f64::consts::PI;

use golf_core::geometry::Curve;
use golf_core::geometry::OffsetCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Umm;
use golf_core::geometry::meet;
use golf_core::geometry::meet::Track;
use golf_sketch::Corners;
use golf_sketch::OffsetOptions;
use golf_sketch::OffsetPath;
use golf_sketch::OffsetPiece;
use golf_sketch::Region;
use golf_sketch::Sides;
use golf_sketch::Sketch;
use golf_sketch::SketchError;
use golf_sketch::SketchSurface;
use golf_sketch::Wire;
use golf_sketch::WireCurve;
use golf_sketch::offset;
use golf_sketch::offset_chains;
use golf_sketch::offset_wires;
use golf_sketch::offset_with;
use golf_sketch::raw_offsets;
use golf_sketch::regions;
use golf_sketch::trim_offsets;
use golf_sketch::wires;
use golf_spaces::Point2;
use golf_spaces::Rigid;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

const TOLERANCE: f64 = 1e-9;
/// How near an area of lines and arcs must be to its closed form, relative to it.
const AREA_ROUNDING: f64 = 1e-12;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn regions_of(build: impl FnOnce(&mut Sketch)) -> Vec<Region> {
    let mut s = Sketch::new(SketchSurface::XY);
    build(&mut s);
    regions(&wires(&s, TOLERANCE).expect("the curves are valid"))
}

fn moved(regions: &[Region], distance: f64) -> Vec<Region> {
    offset(regions, distance, TOLERANCE).expect("the regions move")
}

/// The regions' area, how many there are with how many holes in all, and how many lines and arcs
/// bound them.
fn shape(regions: &[Region]) -> (f64, usize, usize, usize, usize) {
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
        regions.len(),
        regions.iter().map(|r| r.holes.len()).sum(),
        count(true),
        count(false),
    )
}

/// That the regions have `area`, and `counts`: how many regions, holes, lines and arcs.
fn shape_is(regions: &[Region], area: f64, counts: [usize; 4]) {
    let (found, n, holes, lines, arcs) = shape(regions);
    assert!(
        (found - area).abs() <= AREA_ROUNDING * area,
        "the area is {found}, not {area}"
    );
    assert_eq!([n, holes, lines, arcs], counts);
}

fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> impl FnOnce(&mut Sketch) {
    move |s: &mut Sketch| {
        s.polygon(&[p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)]);
    }
}

#[test]
fn a_rectangle_grows_with_round_corners_and_shrinks_with_sharp_ones() {
    let r = regions_of(rectangle(0., 0., 10., 6.));
    shape_is(&moved(&r, 1.), 60. + 2. * 16. + PI, [1, 0, 4, 4]);
    shape_is(&moved(&r, -1.), 32., [1, 0, 4, 0]);
    // Out and back again, the corners' arcs come off.
    shape_is(&moved(&moved(&r, 1.), -1.), 60., [1, 0, 4, 0]);
}

#[test]
fn a_circle_grows_and_shrinks_about_its_centre() {
    let c = regions_of(|s| {
        s.circle(p(2., 1.), 3.);
    });
    shape_is(&moved(&c, 1.), 16. * PI, [1, 0, 0, 1]);
    shape_is(&moved(&c, -1.), 4. * PI, [1, 0, 0, 1]);
}

#[test]
fn a_hole_shrinks_as_its_region_grows_and_grows_as_it_shrinks() {
    let plate = regions_of(|s| {
        rectangle(0., 0., 10., 10.)(s);
        rectangle(3., 3., 7., 7.)(s);
    });
    // Grown, the outline's corners round and the hole's stay sharp; shrunk, the other way round.
    shape_is(&moved(&plate, 1.), 140. + PI - 4., [1, 1, 8, 4]);
    shape_is(&moved(&plate, -1.), 64. - (32. + PI), [1, 1, 8, 4]);
}

#[test]
fn regions_that_grow_into_each_other_become_one() {
    // Squares of side 4, 1 apart, grown by 1: one outline 11 by 6 with round corners, less a notch
    // top and bottom where the arcs at the squares' facing corners cross. Each notch is the unit
    // square under them less the two quarter discs' union, π/2 less half the lens they share.
    let two = regions_of(|s| {
        rectangle(0., 0., 4., 4.)(s);
        rectangle(5., 0., 9., 4.)(s);
    });
    let notch = 1. - (PI / 2. - (PI / 3. - 3f64.sqrt() / 4.));
    shape_is(&moved(&two, 1.), 66. - (4. - PI) - 2. * notch, [1, 0, 6, 8]);
}

#[test]
fn a_region_shrunk_by_half_its_width_or_more_is_nothing() {
    let bar = regions_of(rectangle(0., 0., 10., 1.));
    assert_eq!(
        offset(&bar, -0.6, TOLERANCE).map(|_| ()),
        Err(SketchError::Empty)
    );
    assert!(matches!(
        offset(&bar, f64::NAN, TOLERANCE),
        Err(SketchError::Distance(d)) if d.is_nan()
    ));
}

/// A parabolic arch from `(2, 0)` over `(1, 1)` to `(0, 0)`, closed by a segment along `y = 0`.
fn arch() -> Vec<Region> {
    regions_of(|s| {
        s.segment(p(0., 0.), p(2., 0.));
        s.add(golf_sketch::Entity::Spline(
            golf_core::nurbs::NurbsCurve::bezier(vec![p(2., 0.), p(1., 2.), p(0., 0.)])
                .expect("a quadratic"),
        ));
    })
}

/// That every point of the regions' boundaries, sampled along each curve, is `distance` from the
/// boundaries of `from`, to the tolerance.
fn boundary_is_at(regions: &[Region], from: &[Region], distance: f64) {
    /// Points sampled along each curve.
    const SAMPLES: usize = 64;
    let curves = |rs: &[Region]| {
        rs.iter()
            .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
            .flat_map(|w| w.curves.clone())
            .collect::<Vec<_>>()
    };
    let original = curves(from);
    for c in curves(regions) {
        let span = c.pcurve.span();
        for k in 0..=SAMPLES {
            let at = c.pcurve.point(Umm(span * k as f64 / SAMPLES as f64)).0;
            let nearest = original
                .iter()
                .map(|o| meet::nearest(&o.pcurve, (0., o.pcurve.span()), at).distance)
                .fold(f64::INFINITY, f64::min);
            assert!(
                (nearest - distance).abs() <= TOLERANCE,
                "{at:?} is {nearest} from the region, not {distance}"
            );
        }
    }
}

#[test]
fn a_region_with_a_spline_grows_and_shrinks_by_its_offset() {
    let arch = arch();
    // A convex region grown by `d` gains its perimeter times `d` and a circle of radius `d`.
    let d = 0.1;
    let parabola = (20_f64.sqrt() + ((4. + 20_f64.sqrt()) / 2.).ln()) / 2.;
    let grown = moved(&arch, d);
    let (area, n, holes, lines, others) = shape(&grown);
    let expected = 4. / 3. + (2. + parabola) * d + PI * d * d;
    // The moved spline is within the tolerance of its offset, which moves the area by at most the
    // tolerance times the perimeter.
    assert!(
        (area - expected).abs() <= TOLERANCE * (2. + parabola + 2. * PI * d),
        "the area is {area}, not {expected}"
    );
    assert_eq!([n, holes, lines, others], [1, 0, 1, 3]);
    boundary_is_at(&grown, &arch, d);
    let shrunk = moved(&arch, -d);
    let (_, n, holes, lines, others) = shape(&shrunk);
    assert_eq!([n, holes, lines, others], [1, 0, 1, 1]);
    boundary_is_at(&shrunk, &arch, d);
}

/// A regular polygon of `n` sides about the origin, its corners `radius` from it.
fn polygon(n: usize, radius: f64) -> impl FnOnce(&mut Sketch) {
    move |s: &mut Sketch| {
        let corners = (0..n)
            .map(|k| {
                let a = 2. * PI * k as f64 / n as f64;
                p(radius * a.cos(), radius * a.sin())
            })
            .collect::<Vec<_>>();
        s.polygon(&corners);
    }
}

#[test]
fn a_polygon_of_shallow_corners_shrinks_with_sharp_ones_and_grows_with_short_arcs() {
    // 360 sides 10 from the centre: shrunk by 1e-4 each corner stays sharp, the polygon's apothem
    // less by the distance, though the moved sides overrun each corner by less than 1e-8.
    let (n, radius) = (360, 10.);
    let turn = PI / n as f64;
    let apothem = radius * turn.cos();
    let many = regions_of(polygon(n, radius));
    let d = 1e-4;
    let shrunk = n as f64 * (apothem - d).powi(2) * turn.tan();
    shape_is(&moved(&many, -d), shrunk, [1, 0, n, 0]);
    // Grown by 2e-8, each corner's arc, 2e-8 times its turn of π/180, is shorter than the
    // tolerance: the sides meet without it. Steiner's formula gives the area all the same, to
    // rounding.
    let d = 2e-8;
    let area = n as f64 * radius * radius * (2. * turn).sin() / 2.;
    let perimeter = 2. * n as f64 * radius * turn.sin();
    shape_is(&moved(&many, d), area + perimeter * d, [1, 0, n, 0]);
}

#[test]
fn a_hole_grown_over_vanishes_and_a_distance_within_the_tolerance_changes_nothing() {
    let plate = regions_of(|s| {
        rectangle(0., 0., 10., 10.)(s);
        s.circle(p(5., 5.), 1.);
    });
    shape_is(&moved(&plate, 2.), 100. + 80. + 4. * PI, [1, 0, 4, 4]);
    for d in [0., TOLERANCE / 2.] {
        shape_is(&moved(&plate, d), 100. - PI, [1, 1, 4, 1]);
    }
}

#[test]
fn moved_curves_that_meet_exactly_join_or_leave_nothing() {
    // A bar 2 wide shrunk by 1 is nothing; squares 2 apart grown by 1 touch along a line and are
    // one, with a notch top and bottom between their corners' arcs.
    let bar = regions_of(rectangle(0., 0., 10., 2.));
    assert_eq!(
        offset(&bar, -1., TOLERANCE).map(|_| ()),
        Err(SketchError::Empty)
    );
    let two = regions_of(|s| {
        rectangle(0., 0., 4., 4.)(s);
        rectangle(6., 0., 10., 4.)(s);
    });
    shape_is(&moved(&two, 1.), 2. * (32. + PI), [1, 0, 6, 8]);
}

#[test]
fn an_ls_inner_corner_stays_sharp_grown_and_rounds_shrunk() {
    // Grown by 0.5: the sides' strips and arcs at the five outer corners, less the square the two
    // strips at the inner corner share. Shrunk: two bars and, at the inner corner, the square
    // between them less the quarter disc about it.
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
    let d: f64 = 0.5;
    shape_is(
        &moved(&l, d),
        20. + 24. * d + d * d * 5. * PI / 4. - d * d,
        [1, 0, 6, 5],
    );
    shape_is(&moved(&l, -d), 9. + d * d - PI * d * d / 4., [1, 0, 6, 1]);
}

#[test]
fn a_side_its_neighbours_cut_away_as_they_shrink_goes() {
    // The quadrilateral's short top goes once the shrink passes 1: the rest is the triangle its
    // other three sides make, of inradius 2.5 and area 100/3, shrunk about its centre.
    let quadrilateral = regions_of(|s| {
        s.polygon(&[p(0., 0.), p(10., 0.), p(5.5, 6.), p(4.5, 6.)]);
    });
    let d = 1.5;
    shape_is(
        &moved(&quadrilateral, -d),
        100. / 3. * ((2.5 - d) / 2.5f64).powi(2),
        [1, 0, 3, 0],
    );
}

#[test]
fn an_arc_shrunk_to_shorter_than_the_tolerance_goes() {
    // A corner of 20° rounded by an arc of radius 1, shrunk by 2e-9 less than that: the arc moved
    // is 2e-9 in radius and 7e-10 long, so its neighbours meet across it.
    let turn = PI / 9.;
    let start = p(turn.sin(), 1. - turn.cos());
    let far = start + p(turn.cos(), turn.sin()) * 10.;
    let rounded = regions_of(|s| {
        s.segment(p(-10., 0.), p(0., 0.));
        s.arc(p(0., 1.), p(0., 0.), turn).expect("the arc is valid");
        s.segment(start, far);
        s.segment(far, p(-10., far.y));
        s.segment(p(-10., far.y), p(-10., 0.));
    });
    let shrunk = moved(&rounded, -(1. - 2e-9));
    let (_, n, holes, lines, arcs) = shape(&shrunk);
    assert_eq!([n, holes, lines, arcs], [1, 0, 4, 0]);
}

#[test]
fn a_spline_moved_past_its_radius_of_curvature_is_cut_where_it_crosses_itself() {
    // The top dips to `(2, 1)`, with a radius of curvature of 1 there on the side it grows to.
    let dipped = regions_of(|s| {
        s.segment(p(4., 3.), p(4., 0.));
        s.segment(p(4., 0.), p(0., 0.));
        s.segment(p(0., 0.), p(0., 3.));
        s.add(golf_sketch::Entity::Spline(
            golf_core::nurbs::NurbsCurve::bezier(vec![p(0., 3.), p(2., -1.), p(4., 3.)])
                .expect("a quadratic"),
        ));
    });
    let grown = moved(&dipped, 1.5);
    let (_, n, holes, lines, others) = shape(&grown);
    // An arc at each corner, and the two pieces of the moved spline either side of its loop.
    assert_eq!([n, holes, lines, others], [1, 0, 3, 6]);
    boundary_is_at(&grown, &dipped, 1.5);
}

fn extended(regions: &[Region], distance: f64) -> Vec<Region> {
    offset_with(regions, distance, Corners::Extend, TOLERANCE).expect("the regions move")
}

/// The area of a convex polygon of `area` and `perimeter` grown by `d` with extended corners,
/// where it turns by each of `turns`: each side moves out by `d`, and each corner adds a kite.
fn extended_area(area: f64, perimeter: f64, turns: &[f64], d: f64) -> f64 {
    area + perimeter * d + d * d * turns.iter().map(|t| (t / 2.).tan()).sum::<f64>()
}

#[test]
fn a_rectangle_grows_with_extended_corners_into_a_larger_rectangle() {
    let r = regions_of(rectangle(0., 0., 10., 6.));
    // Each corner gets two lines, one on along each side.
    shape_is(&extended(&r, 1.), 12. * 8., [1, 0, 12, 0]);
    // Shrunk, the sides meet and no corner is filled.
    shape_is(&extended(&r, -1.), 32., [1, 0, 4, 0]);
    let triangle = regions_of(polygon(3, 2.));
    let side = 2. * 3f64.sqrt();
    let turns = [2. * PI / 3.; 3];
    let area = extended_area(3f64.sqrt() / 4. * side * side, 3. * side, &turns, 0.5);
    // An equilateral triangle grown so its inradius goes from 1 to 1.5.
    assert!((area - 3. * 3f64.sqrt() * 1.5 * 1.5).abs() <= AREA_ROUNDING * area);
    shape_is(&extended(&triangle, 0.5), area, [1, 0, 9, 0]);
}

#[test]
fn a_hole_shrinks_with_extended_corners_as_its_region_grows() {
    let plate = regions_of(|s| {
        rectangle(0., 0., 10., 10.)(s);
        rectangle(3., 3., 7., 7.)(s);
    });
    // Grown, the outline's corners extend; shrunk, the hole's.
    shape_is(&extended(&plate, 1.), 144. - 4., [1, 1, 16, 0]);
    shape_is(&extended(&plate, -1.), 64. - 36., [1, 1, 16, 0]);
}

#[test]
fn regions_that_grow_into_each_other_with_extended_corners_become_one() {
    // Squares of side 4, 1 apart, grown by 1: the rectangle 11 by 6. The facing corners' lines
    // along the top and bottom are the same and run the same way, and are kept once.
    let two = regions_of(|s| {
        rectangle(0., 0., 4., 4.)(s);
        rectangle(5., 0., 9., 4.)(s);
    });
    shape_is(&extended(&two, 1.), 66., [1, 0, 16, 0]);
}

#[test]
fn a_moved_side_inside_another_regions_extended_corner_is_left_out() {
    // A square and a right triangle whose long side, moved by 1, runs along x + y = 9.8 and cuts
    // across the square's top right corner, (5, 5) once extended, outside its arc.
    let c = 9.8 + 2f64.sqrt();
    let leg = c - 8.;
    let two = regions_of(|s| {
        rectangle(0., 0., 4., 4.)(s);
        s.polygon(&[p(4., c - 4.), p(c - 4., 4.), p(c - 4., c - 4.)]);
    });
    let square = extended_area(16., 16., &[PI / 2.; 4], 1.);
    let triangle = extended_area(
        leg * leg / 2.,
        leg * (2. + 2f64.sqrt()),
        &[3. * PI / 4., 3. * PI / 4., PI / 2.],
        1.,
    );
    // The two overlap in the corner of the square beyond x + y = 9.8.
    let overlap = 0.2 * 0.2 / 2.;
    shape_is(
        &extended(&two, 1.),
        square + triangle - overlap,
        [1, 0, 22, 0],
    );
}

#[test]
fn a_region_given_twice_moves_as_once() {
    // The moved circles are the same closed piece, running the same way, and are kept once. The
    // rectangle's moved sides, open pieces whose ends tell which way they run, are coverage.
    let disc = regions_of(|s| {
        s.circle(p(2., 1.), 3.);
    });
    let twice = [disc.clone(), disc].concat();
    shape_is(&moved(&twice, 1.), 16. * PI, [1, 0, 0, 1]);
    let r = regions_of(rectangle(0., 0., 10., 6.));
    let twice = [r.clone(), r].concat();
    shape_is(&moved(&twice, 1.), 60. + 2. * 16. + PI, [1, 0, 4, 4]);
}

fn segment(a: Point2, b: Point2) -> Pcurve {
    let (line, isometry) = golf_core::geometry::Line::between(&a, &b).expect("the ends are apart");
    Pcurve::new(
        Curve::Line(line),
        Rigid::new(isometry).expect("the placement is rigid"),
    )
}

/// The segments through `points` in turn.
fn chain(points: &[Point2]) -> Vec<Pcurve> {
    points.windows(2).map(|w| segment(w[0], w[1])).collect()
}

/// `curve`, the original at `source`, moved by `distance` to the right of the way it runs.
fn offset_of(curve: &Pcurve, distance: f64, source: usize) -> OffsetPiece {
    let moved = OffsetCurve::new(
        curve.curve().clone(),
        *curve.isometry().raw(),
        Vector3::Z,
        distance,
    )
    .expect("the offset is valid");
    OffsetPiece {
        path: OffsetPath::Moved(moved),
        source: Some(source),
    }
}

/// Each original moved by each of `distances`.
fn offsets_of(originals: &[Pcurve], distances: &[f64]) -> Vec<OffsetPiece> {
    originals
        .iter()
        .enumerate()
        .flat_map(|(i, c)| distances.iter().map(move |&d| offset_of(c, d, i)))
        .collect()
}

fn trimmed(pieces: &[OffsetPiece], originals: &[Pcurve], distance: f64) -> Vec<Pcurve> {
    trim_offsets(pieces, originals, distance, TOLERANCE)
        .expect("the pieces trim")
        .iter()
        .map(|p| p.path.pcurve(TOLERANCE).expect("the piece fits"))
        .collect()
}

/// That the pieces are `count` lines, `length` long in all.
fn lines_are(pieces: &[Pcurve], count: usize, length: f64) {
    assert_eq!(pieces.len(), count);
    assert!(pieces.iter().all(|c| matches!(c.curve(), Curve::Line(_))));
    let found = pieces.iter().map(Pcurve::span).sum::<f64>();
    assert!(
        (found - length).abs() <= rounding::of(length),
        "the pieces are {found} long, not {length}"
    );
}

#[test]
fn a_squares_moved_sides_trim_to_the_square_inside_and_stay_whole_outside() {
    // Anticlockwise, the inside is on the left: a negative distance.
    let square = chain(&[p(0., 0.), p(4., 0.), p(4., 4.), p(0., 4.), p(0., 0.)]);
    let inside = trimmed(&offsets_of(&square, &[-1.]), &square, 1.);
    lines_are(&inside, 4, 8.);
    for (c, start) in inside
        .iter()
        .zip([p(1., 1.), p(3., 1.), p(3., 3.), p(1., 3.)])
    {
        let found = c.point(Umm(0.)).0;
        assert!(
            (found - start).length() <= TOLERANCE,
            "{found:?} is not {start:?}"
        );
    }
    lines_are(&trimmed(&offsets_of(&square, &[1.]), &square, 1.), 4, 16.);
    // Both sides at once give both, and the sign of the distance does not matter.
    lines_are(
        &trimmed(&offsets_of(&square, &[1., -1.]), &square, -1.),
        8,
        24.,
    );
}

#[test]
fn an_open_chain_moved_both_ways_trims_where_its_inner_side_crosses() {
    // An L: the inner side's two pieces cross at (3, 1) and lose their ends past it.
    let l = chain(&[p(0., 0.), p(4., 0.), p(4., 4.)]);
    lines_are(
        &trimmed(&offsets_of(&l, &[1., -1.]), &l, 1.),
        4,
        4. + 4. + 3. + 3.,
    );
}

/// `c` with its parameters starting at `origin`.
fn shifted(c: &Pcurve, origin: f64) -> Pcurve {
    Pcurve::at_origin(c.curve().clone(), c.isometry(), origin).expect("the origin is finite")
}

#[test]
fn a_piece_is_cut_where_it_meets_an_original_whose_parameters_start_away_from_zero_moved() {
    // A moved up 1 runs along y = 1, which is 1 from the line through B at x = 6 - √17; B's
    // parameters start at 3 or -5.
    let a = segment(p(0., 0.), p(4., 0.));
    let b = segment(p(0., 2.5), p(4., 1.5));
    for origin in [0., 3., -5.] {
        let originals = [a.clone(), shifted(&b, origin)];
        let pieces = [offset_of(&a, -1., 0)];
        lines_are(&trimmed(&pieces, &originals, 1.), 1, 6. - 17f64.sqrt());
    }
}

#[test]
fn a_piece_is_cut_where_it_passes_the_distance_from_a_free_end() {
    // The side of A moved up runs under B's free end at (2, 1.5): within 1 of it for
    // |x - 2| < √0.75, where no other piece crosses it.
    let a = segment(p(0., 0.), p(4., 0.));
    let b = segment(p(2., 3.), p(2., 1.5));
    let originals = [a, b];
    let pieces = offsets_of(&originals, &[1., -1.]);
    let gap = 2. * 0.75f64.sqrt();
    lines_are(
        &trimmed(&pieces, &originals, 1.),
        5,
        (4. - gap) + 4. + 1.5 + 1.5,
    );
}

#[test]
fn of_pieces_that_overlap_one_is_kept_whichever_way_they_run() {
    // Segments 2 apart moved 1 towards each other run along y = 1.
    let a = segment(p(0., 0.), p(4., 0.));
    for b in [segment(p(0., 2.), p(4., 2.)), segment(p(4., 2.), p(0., 2.))] {
        let towards = if b.tangent(Umm(0.)).x > 0. { 1. } else { -1. };
        let originals = [a.clone(), b];
        let pieces = [
            offset_of(&originals[0], -1., 0),
            offset_of(&originals[1], towards, 1),
        ];
        lines_are(&trimmed(&pieces, &originals, 1.), 1, 4.);
    }
    // Overlapping along half their length: the shared half is kept once, with the first piece.
    let originals = [a, segment(p(2., 2.), p(6., 2.))];
    let pieces = [
        offset_of(&originals[0], -1., 0),
        offset_of(&originals[1], 1., 1),
    ];
    lines_are(&trimmed(&pieces, &originals, 1.), 2, 6.);
}

#[test]
fn a_piece_running_against_its_source_is_left_out() {
    let a = segment(p(0., 0.), p(4., 0.));
    let OffsetPath::Moved(moved) = offset_of(&a, 1., 0).path else {
        panic!("the piece is moved");
    };
    let against = OffsetPath::Moved(moved.reversed());
    let originals = [a];
    let piece = |source| OffsetPiece {
        path: against.clone(),
        source,
    };
    assert!(trimmed(&[piece(Some(0))], &originals, 1.).is_empty());
    lines_are(&trimmed(&[piece(None)], &originals, 1.), 1, 4.);
    assert_eq!(
        trim_offsets(&[piece(Some(1))], &originals, 1., TOLERANCE),
        Err(SketchError::Source(1))
    );
}

#[test]
fn moved_circles_and_arcs_fit_as_circles() {
    let (circle, isometry) =
        golf_core::geometry::Circle::from_centre(&p(1., 2.), &p(3., 2.), &p(0., 1.), 4. * PI)
            .expect("the circle is valid");
    let circle = Pcurve::new(
        Curve::Circle(circle),
        Rigid::new(isometry).expect("the placement is rigid"),
    );
    // Anticlockwise, the outside is on the right.
    let grown = trimmed(
        &[offset_of(&circle, 1., 0)],
        core::slice::from_ref(&circle),
        1.,
    );
    let [whole] = grown.as_slice() else {
        panic!("one piece, not {}", grown.len());
    };
    let Curve::Circle(c) = whole.curve() else {
        panic!("a circle");
    };
    assert!((c.radius() - 3.).abs() <= rounding::of(3.));
    assert!((whole.span() - 6. * PI).abs() <= rounding::of(6. * PI));
    // A half circle and its diameter, moved inside by 0.5: the arc and the diameter cross at
    // (1 ± √(1.5² - 0.5²), 2.5) and keep the parts between.
    let half =
        golf_core::geometry::Circle::from_centre(&p(1., 2.), &p(3., 2.), &p(0., 1.), 2. * PI)
            .expect("the arc is valid");
    let half = Pcurve::new(
        Curve::Circle(half.0),
        Rigid::new(half.1).expect("the placement is rigid"),
    );
    let originals = [half, segment(p(-1., 2.), p(3., 2.))];
    let kept = trimmed(&offsets_of(&originals, &[-0.5]), &originals, 0.5);
    let reach = (1.5f64.powi(2) - 0.25).sqrt();
    let turn = 2. * (0.5f64 / 1.5).asin();
    let lengths = kept.iter().map(Pcurve::span).collect::<Vec<_>>();
    let expected = [1.5 * (PI - turn), 2. * reach];
    assert_eq!(kept.len(), 2);
    assert!(matches!(kept[0].curve(), Curve::Circle(_)));
    for (found, length) in lengths.iter().zip(expected) {
        assert!(
            (found - length).abs() <= rounding::of(length),
            "{found} is not {length}"
        );
    }
}

#[test]
fn a_part_nearer_an_original_than_the_distance_by_less_than_the_tolerance_is_left_out() {
    // A's side moved up runs 0.9995 from B: nearer than the distance, though by less than the
    // tolerance.
    let originals = [
        segment(p(0., 0.), p(4., 0.)),
        segment(p(0., 1.9995), p(4., 1.9995)),
    ];
    let pieces = [offset_of(&originals[0], -1., 0)];
    assert_eq!(trim_offsets(&pieces, &originals, 1., 1e-3), Ok(vec![]));
}

#[test]
fn a_part_far_from_a_gap_between_originals_is_not_kept_by_that_gap() {
    // As above, A's side moved up runs 0.9995 from B. C and D meet at a corner far away with a
    // gap of 9e-4, wider than the 5e-4 by which A's side is too near B: the arc about C's end
    // filling the corner outside comes within 1 - 9e-4 of D's start and is kept, and A's side is
    // still left out.
    let gap = 9e-4;
    let step = gap / 2f64.sqrt();
    let originals = [
        segment(p(0., 0.), p(4., 0.)),
        segment(p(0., 1.9995), p(4., 1.9995)),
        segment(p(20., 0.), p(24., 0.)),
        segment(p(24. + step, -step), p(24. + step, 4.)),
    ];
    let (arc, isometry) =
        golf_core::geometry::Circle::from_centre(&p(24., 0.), &p(24., -1.), &p(25., 0.), PI / 2.)
            .expect("the arc is valid");
    let arc = Pcurve::new(
        Curve::Circle(arc),
        Rigid::new(isometry).expect("the placement is rigid"),
    );
    let pieces = [
        offset_of(&originals[0], -1., 0),
        OffsetPiece {
            path: OffsetPath::Curve(arc),
            source: None,
        },
    ];
    let kept = trim_offsets(&pieces, &originals, 1., 1e-3).expect("the pieces trim");
    let [fill] = kept.as_slice() else {
        panic!("the corner fill alone, not {} pieces", kept.len());
    };
    assert_eq!(fill.source, None);
    let (lo, hi) = fill.path.range();
    assert!(
        (hi - lo - PI / 2.).abs() <= rounding::of(PI),
        "the corner fill is {} long, not π / 2",
        hi - lo
    );
}

/// The polyline through `points` as one NURBS of degree 1, run at unit speed.
fn polyline(points: &[Point2]) -> Pcurve {
    let mut knots = vec![0., 0.];
    for w in points.windows(2) {
        knots.push(knots[knots.len() - 1] + (w[1] - w[0]).length());
    }
    knots.push(knots[knots.len() - 1]);
    let knots = golf_core::nurbs::KnotVector::new(knots, 1, false).expect("valid knots");
    let polyline =
        golf_core::nurbs::NurbsCurve::new(knots, points.to_vec(), None).expect("a polyline");
    Pcurve::new(
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(polyline).expect("a curve")),
        Rigid::IDENTITY,
    )
}

/// That the pieces are `count` straight parts of curves run at unit speed, `length` long in all.
fn straight_parts_are(kept: &[OffsetPiece], count: usize, length: f64) {
    assert_eq!(kept.len(), count);
    for k in kept {
        let (lo, hi) = k.path.range();
        let (start, end) = (k.path.at(lo), k.path.at(hi));
        for share in [0.25, 0.5, 0.75] {
            let q = k.path.at(lo + (hi - lo) * share);
            let off = (end - start).normalize().perp_dot(q - start).abs();
            assert!(off <= TOLERANCE, "a part runs {off} off straight");
        }
    }
    let found = kept
        .iter()
        .map(|k| {
            let (lo, hi) = k.path.range();
            hi - lo
        })
        .sum::<f64>();
    assert!(
        (found - length).abs() <= rounding::of(length),
        "the pieces are {found} long, not {length}"
    );
}

#[test]
fn a_moved_curve_with_a_corner_is_cut_there_and_where_its_stretches_either_side_cross() {
    // Two sides 4 long as one polyline NURBS, turning by `turn` between them. Moved, it jumps at
    // the corner; on the inner side the stretches either side of the jump cross `tan(turn / 2)`
    // before it, and on the outer side they leave a gap. Each side is two straight parts.
    for turn in [PI / 2., 0.2, 0.05] {
        let corner = p(4., 0.);
        let end = corner + Vector2::new(turn.cos(), turn.sin()) * 4.;
        let originals = [polyline(&[p(0., 0.), corner, end])];
        let kept = trim_offsets(
            &offsets_of(&originals, &[1., -1.]),
            &originals,
            1.,
            TOLERANCE,
        )
        .expect("the pieces trim");
        straight_parts_are(&kept, 4, 16. - 2. * (turn / 2.).tan());
    }
}

#[test]
fn a_moved_polyline_is_cut_where_it_crosses_itself_just_after_a_corner() {
    // Three sides turning left by about 29.5° and then right by about 12.9°: on the right, the
    // moved sides leave a gap at the first corner and cross `d tan(turn / 2)` from the second.
    let points = [
        p(1.40517942865818, -2.6203932545520825),
        p(1.1915659354865333, -1.9078045363714566),
        p(0.36742320633615044, -1.1185270171720265),
        p(-0.04003358171566096, -0.49730061691776123),
    ];
    let sides = points.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>();
    let length = sides.iter().map(|s| s.length()).sum::<f64>();
    let originals = [polyline(&points)];
    let d = 0.5878447431771819;
    let kept =
        trim_offsets(&offsets_of(&originals, &[d]), &originals, d, 1e-2).expect("the pieces trim");
    let turn = sides[1].angle_to(sides[2]).abs();
    straight_parts_are(&kept, 3, length - 2. * d * (turn / 2.).tan());
}

#[test]
fn kept_parts_either_side_of_a_point_where_a_piece_runs_on_smoothly_are_one() {
    // A straight polyline of two sides: moved, it runs on smoothly past its knot.
    let originals = [polyline(&[p(0., 0.), p(4., 0.), p(8., 0.)])];
    let kept = trim_offsets(
        &offsets_of(&originals, &[1., -1.]),
        &originals,
        1.,
        TOLERANCE,
    )
    .expect("the pieces trim");
    straight_parts_are(&kept, 2, 16.);
}

/// The length of the chords of `path` at 256 equal steps between each of its breaks, leaving out
/// where it jumps at a break.
fn chord_length(path: &OffsetPath) -> f64 {
    let (lo, hi) = path.range();
    let ends = core::iter::once(lo)
        .chain(path.breaks(lo, hi))
        .chain([hi])
        .collect::<Vec<_>>();
    ends.windows(2)
        .map(|w| {
            let (a, b) = (w[0], if w[1] < hi { w[1].next_down() } else { w[1] });
            let at = |k: usize| path.at(a + (b - a) * k as f64 / 256.);
            (0..256).map(|k| (at(k + 1) - at(k)).length()).sum::<f64>()
        })
        .sum()
}

/// The length of the parts of `pieces` at least `distance` from every one of `originals`, by brute
/// force: each original taken as the chords of its leaves over 2048 equal steps along it, and each
/// piece's chords at 2048 equal steps between each of its breaks summed where both ends are that
/// far, with each step where the piece crosses that distance cut there by bisection. A point counts
/// as that far when it is at least the distance less `slack` from every chord: a piece is the
/// distance from its own original all along, and a chord runs up to its leaf's sag nearer it than
/// the curve, and the points' rounding further.
fn far_length(pieces: &[OffsetPiece], originals: &[Pcurve], distance: f64) -> f64 {
    const STEPS: usize = 2048;
    let leaves = originals
        .iter()
        .flat_map(|c| {
            let (lo, hi) = c.domain();
            let at = move |k: usize| lo.0 + (hi.0 - lo.0) * k as f64 / STEPS as f64;
            (0..STEPS).flat_map(move |k| c.chord_leaves((at(k), at(k + 1))))
        })
        .collect::<Vec<_>>();
    let chords = leaves
        .iter()
        .map(|l| (l.ends[0], l.ends[1]))
        .collect::<Vec<_>>();
    let sag = leaves.iter().map(|l| l.bounds.sag).fold(0., f64::max);
    let size = rounding::size_of(leaves.iter().flat_map(|l| l.ends));
    let slack = sag + rounding::of(size + distance);
    let far = |q: Point2| {
        chords.iter().all(|&(a, b)| {
            let ab = b - a;
            let t = ((q - a).dot(ab) / ab.length_squared()).clamp(0., 1.);
            (q - (a + ab * t)).length() >= distance - slack
        })
    };
    let mut length = 0.;
    for piece in pieces {
        let path = &piece.path;
        let (lo, hi) = path.range();
        let ends = core::iter::once(lo)
            .chain(path.breaks(lo, hi))
            .chain([hi])
            .collect::<Vec<_>>();
        for w in ends.windows(2) {
            let (a, b) = (w[0], if w[1] < hi { w[1].next_down() } else { w[1] });
            let u = |k: usize| a + (b - a) * k as f64 / STEPS as f64;
            for k in 0..STEPS {
                let (mut u0, mut u1) = (u(k), u(k + 1));
                match (far(path.at(u0)), far(path.at(u1))) {
                    (false, false) => continue,
                    (true, true) => {}
                    (start_far, _) => {
                        // Bisect to where the step crosses the distance, and keep the far side.
                        let (mut near_u, mut far_u) = if start_far { (u1, u0) } else { (u0, u1) };
                        for _ in 0..40 {
                            let mid = (near_u + far_u) / 2.;
                            if far(path.at(mid)) {
                                far_u = mid;
                            } else {
                                near_u = mid;
                            }
                        }
                        if start_far {
                            u1 = far_u;
                        } else {
                            u0 = far_u;
                        }
                    }
                }
                length += (path.at(u1) - path.at(u0)).length();
            }
        }
    }
    length
}

#[test]
fn the_part_after_a_cusps_reversed_tail_shorter_than_the_tolerance_is_kept() {
    // A segment, a cubic and a segment, moved by more than the cubic's radius of curvature near
    // its start: the cubic's piece starts with a tail running back to a cusp, within the
    // tolerance of its start, and runs on past it and through the distance from the corner. The
    // part from there on is kept.
    let points = [
        p(-2.318978477599007, 2.5398004976103525),
        p(-1.913565775514062, 2.7465791850696117),
        p(-1.6833231622551432, 3.347430375203402),
        p(-1.0667831726965586, 3.5242062291462566),
        p(-1.0383546931228553, 3.5962251676877908),
    ];
    let (a, b) = (0.5345492003786951, 2.165037892566094);
    let knots = vec![a, a, a, a, 1.8626145428399725, b, b, b, b];
    let knots = golf_core::nurbs::KnotVector::new(knots, 3, false).expect("valid knots");
    let cubic = golf_core::nurbs::NurbsCurve::new(knots, points.to_vec(), None).expect("a cubic");
    let (cubic, isometry) = golf_core::geometry::NurbsCurve::standardised(cubic).expect("a curve");
    let end = points[4] + Vector2::new(2.0175224048994114, -0.9491503683625062).normalize();
    let originals = [
        segment(p(-0.8170314989060006, 1.2293612928452944), points[0]),
        Pcurve::new(
            Curve::Nurbs(cubic),
            Rigid::new(isometry).expect("the placement is rigid"),
        ),
        segment(points[4], end),
    ];
    let (d, tolerance) = (0.9234539565662627, 1e-3);
    let kept = trim_offsets(&offsets_of(&originals, &[-d]), &originals, d, tolerance)
        .expect("the pieces trim");
    let far = far_length(&offsets_of(&originals, &[-d]), &originals, d);
    let found = kept.iter().map(|k| chord_length(&k.path)).sum::<f64>();
    assert!(
        (found - far).abs() <= tolerance,
        "the pieces are {found} long, not {far}"
    );
}

#[test]
fn a_piece_is_cut_where_it_passes_the_distance_from_an_original_whose_own_piece_is_elsewhere() {
    // A, moved up and left, runs into the band within 10 of B and crosses B; B is moved up only.
    // A's piece is kept up to where it meets B moved down, at y = -10.
    let a = segment(p(0., -30.), p(10., 0.));
    let b = segment(p(-20., 0.), p(20., 0.));
    let originals = [a, b];
    let pieces = [
        offset_of(&originals[0], -10., 0),
        offset_of(&originals[1], -10., 1),
    ];
    // A's piece starts at y = -30 + 10 cos(A's angle), and rises 30 for each √1000 along it.
    let side = 1000f64.sqrt();
    let rise = -10. - (-30. + 100. / side);
    lines_are(
        &trimmed(&pieces, &originals, 10.),
        2,
        40. + rise * side / 30.,
    );
}

#[test]
fn a_corner_fill_beside_originals_that_meet_with_a_gap_is_kept() {
    // A runs along x and B up from its end, but starts 1e-6 from it towards the moved corner: the
    // arc about A's end filling the corner outside comes within 1 - 1e-6 of B's start.
    let gap = 1e-6;
    let step = gap / 2f64.sqrt();
    let originals = [
        segment(p(0., 0.), p(4., 0.)),
        segment(p(4. + step, -step), p(4. + step, 4.)),
    ];
    let (arc, isometry) =
        golf_core::geometry::Circle::from_centre(&p(4., 0.), &p(4., -1.), &p(1., 0.), PI / 2.)
            .expect("the arc is valid");
    let arc = Pcurve::new(
        Curve::Circle(arc),
        Rigid::new(isometry).expect("the placement is rigid"),
    );
    let pieces = [
        offset_of(&originals[0], 1., 0),
        OffsetPiece {
            path: OffsetPath::Curve(arc),
            source: None,
        },
        offset_of(&originals[1], 1., 1),
    ];
    let kept = trim_offsets(&pieces, &originals, 1., 1e-3).expect("the pieces trim");
    let fills = kept
        .iter()
        .filter(|k| k.source.is_none())
        .collect::<Vec<_>>();
    let [fill] = fills.as_slice() else {
        panic!("one corner fill, not {}", fills.len());
    };
    let (lo, hi) = fill.path.range();
    assert!(
        (hi - lo - PI / 2.).abs() <= rounding::of(PI),
        "the corner fill is {} long, not π / 2",
        hi - lo
    );
}

/// The wire through `points`, closed where `closed`; the curves at `reversed` are held run from
/// their end to their start.
fn wire_through(points: &[Point2], closed: bool, reversed: &[usize]) -> Wire {
    let curves = points
        .windows(2)
        .enumerate()
        .map(|(i, w)| match reversed.contains(&i) {
            false => WireCurve {
                pcurve: segment(w[0], w[1]),
                reversed: false,
            },
            true => WireCurve {
                pcurve: segment(w[1], w[0]),
                reversed: true,
            },
        })
        .collect();
    Wire { curves, closed }
}

fn options(distance: f64, corners: Corners) -> OffsetOptions {
    OffsetOptions {
        distance,
        corners,
        tolerance: TOLERANCE,
    }
}

/// The trimmed offset of the wires, as pcurves run as the pieces run, and the pieces' sources.
fn offset_of_wires(
    wires: &[(&Wire, Sides)],
    distance: f64,
    corners: Corners,
) -> (Vec<Pcurve>, Vec<Option<usize>>) {
    let out = offset_wires(wires, &options(distance, corners)).expect("the wires move");
    (
        out.pieces
            .iter()
            .map(|p| p.path.pcurve(TOLERANCE).expect("the piece fits"))
            .collect(),
        out.pieces.iter().map(|p| p.source).collect(),
    )
}

fn length(pieces: &[Pcurve]) -> f64 {
    pieces.iter().map(Pcurve::span).sum()
}

fn near(a: Point2, b: Point2) {
    assert!((a - b).length() <= TOLERANCE, "{a:?} is not {b:?}");
}

fn ends(c: &Pcurve) -> [Point2; 2] {
    let (lo, hi) = c.domain();
    [c.point(lo).0, c.point(hi).0]
}

/// An L from (0, 0) to (2, 0), turning left there to (2, 1).
const L: [Point2; 3] = [
    Point2::new(0., 0.),
    Point2::new(2., 0.),
    Point2::new(2., 1.),
];

#[test]
fn an_open_chain_moves_left_inside_its_turn_and_right_around_it_with_no_caps() {
    let l = wire_through(&L, false, &[]);
    let raw = raw_offsets(&[(&l, Sides::Left)], &options(0.5, Corners::Round)).expect("it moves");
    assert_eq!((raw.pieces.len(), raw.originals.len()), (2, 2));
    // To the left, inside the turn: the moved lines, cut where they cross at (1.5, 0.5).
    let (left, _) = offset_of_wires(&[(&l, Sides::Left)], 0.5, Corners::Round);
    lines_are(&left, 2, 1.5 + 0.5);
    near(ends(&left[0])[0], p(0., 0.5));
    near(ends(&left[1])[1], p(1.5, 1.));
    // To the right, around the turn: a quarter circle of 0.5 about (2, 0) fills the corner, or
    // two lines of 0.5 meeting at (2.5, -0.5). The free ends get nothing.
    let (round, _) = offset_of_wires(&[(&l, Sides::Right)], 0.5, Corners::Round);
    assert_eq!(round.len(), 3);
    let quarter = PI / 4.;
    assert!((length(&round) - (3. + quarter)).abs() <= AREA_ROUNDING * 4.);
    let (extended, _) = offset_of_wires(&[(&l, Sides::Right)], 0.5, Corners::Extend);
    lines_are(&extended, 4, 4.);
    // A negative distance to the right is the distance to the left.
    let (negative, _) = offset_of_wires(&[(&l, Sides::Right)], -0.5, Corners::Round);
    lines_are(&negative, 2, 2.);
    let (both, _) = offset_of_wires(&[(&l, Sides::Both)], 0.5, Corners::Round);
    assert!((length(&both) - (5. + quarter)).abs() <= AREA_ROUNDING * 6.);
}

#[test]
fn a_curve_the_wire_runs_backwards_moves_to_the_wires_side_and_runs_its_way() {
    // The same L with its second line held from (2, 1) to (2, 0) gives the same pieces.
    let forwards = wire_through(&L, false, &[]);
    let backwards = wire_through(&L, false, &[1]);
    for sides in [Sides::Left, Sides::Right] {
        let a = offset_of_wires(&[(&forwards, sides)], 0.5, Corners::Extend);
        let b = offset_of_wires(&[(&backwards, sides)], 0.5, Corners::Extend);
        assert_eq!(a.1, b.1);
        assert_eq!(a.0.len(), b.0.len());
        for (x, y) in a.0.iter().zip(&b.0) {
            let ([x0, x1], [y0, y1]) = (ends(x), ends(y));
            near(x0, y0);
            near(x1, y1);
        }
    }
}

#[test]
fn a_wire_whose_parameters_start_away_from_zero_moves_as_one_starting_at_zero() {
    // The same L with its lines' parameters starting at 3 and -5 gives the same pieces.
    let plain = wire_through(&L, false, &[1]);
    let curves = plain
        .curves
        .iter()
        .zip([3., -5.])
        .map(|(c, origin)| WireCurve {
            pcurve: shifted(&c.pcurve, origin),
            reversed: c.reversed,
        })
        .collect();
    let moved = Wire {
        curves,
        closed: false,
    };
    for sides in [Sides::Left, Sides::Right, Sides::Both] {
        let a = offset_of_wires(&[(&plain, sides)], 0.5, Corners::Round);
        let b = offset_of_wires(&[(&moved, sides)], 0.5, Corners::Round);
        assert_eq!(a.1, b.1);
        assert_eq!(a.0.len(), b.0.len());
        for (x, y) in a.0.iter().zip(&b.0) {
            let ([x0, x1], [y0, y1]) = (ends(x), ends(y));
            near(x0, y0);
            near(x1, y1);
        }
    }
}

#[test]
fn a_closed_wire_gets_a_corner_between_its_last_curve_and_its_first() {
    let square = [p(0., 0.), p(4., 0.), p(4., 4.), p(0., 4.), p(0., 0.)];
    // Anticlockwise, the right is outside: four corners closed, three open.
    let count = |closed: bool| {
        let w = wire_through(&square, closed, &[]);
        raw_offsets(&[(&w, Sides::Right)], &options(1., Corners::Round))
            .expect("it moves")
            .pieces
            .len()
    };
    assert_eq!((count(true), count(false)), (8, 7));
}

#[test]
fn moved_pieces_join_end_to_start_into_chains() {
    let l = wire_through(&L, false, &[]);
    let chains = |w: &Wire, sides, distance, corners| {
        let (pieces, _) = offset_of_wires(&[(w, sides)], distance, corners);
        offset_chains(&pieces, TOLERANCE)
            .iter()
            .map(|w| (w.curves.len(), w.closed))
            .collect::<Vec<_>>()
    };
    assert_eq!(chains(&l, Sides::Left, 0.5, Corners::Round), [(2, false)]);
    assert_eq!(chains(&l, Sides::Right, 0.5, Corners::Extend), [(4, false)]);
    assert_eq!(
        chains(&l, Sides::Both, 0.5, Corners::Round),
        [(3, false), (2, false)]
    );
    // A closed square's outside joins into one closed loop.
    let square = [p(0., 0.), p(4., 0.), p(4., 4.), p(0., 4.), p(0., 0.)];
    let square = wire_through(&square, true, &[]);
    assert_eq!(
        chains(&square, Sides::Right, 1., Corners::Round),
        [(8, true)]
    );
}

#[test]
fn an_offset_with_nothing_left_is_empty_and_a_distance_that_is_not_finite_is_refused() {
    // Segments 0.4 apart, each moved 0.5 towards the other, end 0.1 from the other.
    let a = wire_through(&[p(0., 0.), p(1., 0.)], false, &[]);
    let b = wire_through(&[p(0., 0.4), p(1., 0.4)], false, &[]);
    let (pieces, _) = offset_of_wires(
        &[(&a, Sides::Left), (&b, Sides::Right)],
        0.5,
        Corners::Round,
    );
    assert!(pieces.is_empty());
    assert!(matches!(
        offset_wires(&[(&a, Sides::Left)], &options(f64::NAN, Corners::Round)),
        Err(SketchError::Distance(d)) if d.is_nan()
    ));
}

#[test]
fn a_curve_that_turns_at_a_knot_gets_the_corner_a_wire_turning_there_gets() {
    // The L as one NURBS of degree 1, run forwards or backwards: around its turn, a quarter
    // circle of 0.5 about (2, 0) fills the corner, and the moved curve's two stretches join it.
    for reversed in [false, true] {
        let points = match reversed {
            false => L.to_vec(),
            true => L.iter().rev().copied().collect(),
        };
        let wire = Wire {
            curves: vec![WireCurve {
                pcurve: polyline(&points),
                reversed,
            }],
            closed: false,
        };
        let raw =
            raw_offsets(&[(&wire, Sides::Right)], &options(0.5, Corners::Round)).expect("it moves");
        assert_eq!(raw.pieces.len(), 2);
        let (pieces, sources) = offset_of_wires(&[(&wire, Sides::Right)], 0.5, Corners::Round);
        assert_eq!(sources.iter().filter(|s| s.is_none()).count(), 1);
        // The moved curve's parts come in the order of its own parameter.
        let found = pieces.iter().map(ends).collect::<Vec<_>>();
        let expected = [
            [p(0., -0.5), p(2., -0.5)],
            [p(2.5, 0.), p(2.5, 1.)],
            [p(2., -0.5), p(2.5, 0.)],
        ];
        assert_eq!(found.len(), expected.len());
        let close = |a: Point2, b: Point2| (a - b).length() <= TOLERANCE;
        for [x, y] in expected {
            assert!(
                found.iter().any(|[a, b]| close(*a, x) && close(*b, y)),
                "no piece runs from {x:?} to {y:?} in {found:?}"
            );
        }
        // Inside the turn there is no gap to fill.
        let raw =
            raw_offsets(&[(&wire, Sides::Left)], &options(0.5, Corners::Round)).expect("it moves");
        assert_eq!(raw.pieces.len(), 1);
    }
}
