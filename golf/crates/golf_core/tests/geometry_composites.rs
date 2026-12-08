/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Composite curves: pieces joined end to end, chained from loose pieces within a tolerance, and
//! evaluated along their joined parameter.

use golf_core::geometry::CompositeCurve;
use golf_core::geometry::CompositeError;
use golf_core::geometry::CompositePiece;
use golf_core::geometry::Curve;
use golf_core::geometry::Line;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Track;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

fn line(a: Point3, b: Point3) -> CompositePiece {
    let (line, isometry) = Line::between(&a, &b).expect("the ends are apart");
    CompositePiece::whole(SpaceCurve::free(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("a rigid motion"),
    ))
}

fn reversed(mut piece: CompositePiece) -> CompositePiece {
    piece.reversed = true;
    piece
}

fn p(x: f64, y: f64) -> Point3 {
    Point3::new(x, y, 0.)
}

fn assert_near(a: Point3, b: Point3, size: f64) {
    assert!(
        a.distance(b) <= rounding::of(size),
        "{a:?} is not {b:?} to rounding"
    );
}

/// The corners of the square of side 2 at `origin`, anticlockwise from `origin`.
fn corners(origin: Point3) -> [Point3; 4] {
    [p(0., 0.), p(2., 0.), p(2., 2.), p(0., 2.)].map(|c| origin + c)
}

#[test]
fn a_square_chained_from_shuffled_reversed_pieces_is_one_closed_composite() {
    for origin in [Point3::ZERO, Vector3::splat(1e6)] {
        let [a, b, c, d] = corners(origin);
        // In the order bc, da, ab, cd, with bc and cd given backwards.
        let pieces = vec![line(c, b), line(d, a), line(a, b), reversed(line(d, c))];
        let composites = CompositeCurve::chain(pieces, 1e-9).expect("the ranges are increasing");
        assert_eq!(composites.len(), 1);
        let square = &composites[0];
        assert!(square.is_closed());
        assert_eq!(square.pieces().len(), 4);
        // It starts with the first piece, run as given: from c to b, so on round c, b, a, d.
        let reversals = square
            .pieces()
            .iter()
            .map(|p| p.reversed)
            .collect::<Vec<_>>();
        assert_eq!(reversals, [false, true, true, false]);
        let size = rounding::size_of([a, b, c, d]);
        assert_eq!(square.span(), 8.);
        for (k, corner) in [c, b, a, d].into_iter().enumerate() {
            assert_near(square.point(Umm(2. * k as f64)), corner, size);
        }
        let [start, end] = square.ends();
        assert_near(start, c, size);
        assert_near(end, c, size);
        assert!(square.gaps().iter().all(|g| *g <= rounding::of(size)));
        assert_eq!(square.breaks(0., 8.), [2., 4., 6.]);
        assert!((square.length() - 8.).abs() <= rounding::over(4, 8.));
    }
}

#[test]
fn an_open_chain_runs_its_lowest_piece_as_given_from_one_free_end_to_the_other() {
    let [a, b, c, d] = corners(Point3::ZERO);
    // ab, cd, bc: the lowest piece, ab, runs forwards.
    let pieces = vec![line(a, b), line(d, c), line(c, b)];
    let composites = CompositeCurve::chain(pieces, 1e-9).expect("the ranges are increasing");
    assert_eq!(composites.len(), 1);
    let open = &composites[0];
    assert!(!open.is_closed());
    let [start, end] = open.ends();
    assert_near(start, a, 2.);
    assert_near(end, d, 2.);
    assert_eq!(open.span(), 6.);
    assert_eq!(open.gaps().len(), 2);
    assert_near(open.point(Umm(3.)), p(2., 1.), 2.);
    // Along the reversed piece cd, from c to d, the tangent points to -x.
    assert_near(open.tangent(Umm(5.)), Vector3::new(-1., 0., 0.), 1.);
    assert_eq!(open.piece_at(Umm(2.)), (1, 0.));
    assert_eq!(open.piece_at(Umm(6.)), (2, 2.));
}

#[test]
fn ends_join_within_the_tolerance_and_not_past_it() {
    let tolerance = 0.25;
    for origin in [Point3::ZERO, Vector3::splat(1e6)] {
        let gap = |g: f64| {
            let pieces = vec![
                line(origin, origin + p(1., 0.)),
                line(origin + p(1. + g, 0.), origin + p(1. + g, 1.)),
            ];
            CompositeCurve::chain(pieces, tolerance)
                .expect("the ranges are increasing")
                .len()
        };
        // The ends are evaluated through the lines' placements, so each side of the tolerance is
        // tested by the rounding of the coordinates.
        let rounding = rounding::of(rounding::size_of([origin + p(2., 1.)]));
        assert_eq!(gap(tolerance - rounding), 1);
        assert_eq!(gap(tolerance + rounding), 2);
    }
}

#[test]
fn three_pieces_meeting_at_one_point_are_three_chains() {
    let o = p(0., 0.);
    let pieces = vec![line(o, p(1., 0.)), line(p(0., 1.), o), line(o, p(-1., -1.))];
    let composites = CompositeCurve::chain(pieces, 1e-9).expect("the ranges are increasing");
    assert_eq!(composites.len(), 3);
    for composite in &composites {
        assert!(!composite.is_closed());
        assert_eq!(composite.pieces().len(), 1);
        assert!(!composite.pieces()[0].reversed);
    }
}

#[test]
fn a_piece_whose_ends_meet_is_a_closed_composite_of_one() {
    let circle = golf_core::geometry::Circle::full(1.).expect("the radius is positive");
    let piece = CompositePiece::whole(SpaceCurve::free(
        Curve::Circle(circle),
        golf_spaces::Rigid::IDENTITY,
    ));
    let composites = CompositeCurve::chain(vec![piece], 1e-9).expect("the range is increasing");
    assert_eq!(composites.len(), 1);
    assert!(composites[0].is_closed());
}

#[test]
fn new_refuses_no_pieces_a_gap_past_the_tolerance_and_a_bad_range() {
    let [a, b, c, _] = corners(Point3::ZERO);
    assert_eq!(
        CompositeCurve::new(Vec::new(), false, 1e-9).err(),
        Some(CompositeError::Empty)
    );
    let open =
        CompositeCurve::new(vec![line(a, b), line(b, c)], false, 1e-9).expect("the pieces meet");
    assert!(!open.is_closed());
    assert_eq!(
        CompositeCurve::new(vec![line(a, b), line(b, c)], true, 1e-9).err(),
        Some(CompositeError::Gap {
            piece: 1,
            gap: c.distance(a)
        })
    );
    assert_eq!(
        CompositeCurve::new(vec![line(a, b), line(c, a)], false, 1e-9).err(),
        Some(CompositeError::Gap {
            piece: 0,
            gap: b.distance(c)
        })
    );
    let mut empty = line(a, b);
    empty.range = (Umm(1.), Umm(1.));
    assert_eq!(
        CompositeCurve::new(vec![empty.clone()], false, 1e-9).err(),
        Some(CompositeError::Range(0))
    );
    assert_eq!(
        CompositeCurve::chain(vec![line(a, b), empty], 1e-9).err(),
        Some(CompositeError::Range(1))
    );
}

#[test]
fn a_part_of_a_piece_is_evaluated_over_its_range() {
    let mut piece = line(p(0., 0.), p(4., 0.));
    piece.range = (Umm(1.), Umm(3.));
    piece.reversed = true;
    let composite = CompositeCurve::new(vec![piece], false, 1e-9).expect("one piece");
    assert_eq!(composite.span(), 2.);
    let [start, end] = composite.ends();
    assert_near(start, p(3., 0.), 4.);
    assert_near(end, p(1., 0.), 4.);
    assert_near(composite.at(0.5), p(2.5, 0.), 4.);
    assert_near(composite.along(0.5), Vector3::new(-1., 0., 0.), 1.);
}
