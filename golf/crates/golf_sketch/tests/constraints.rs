/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The constraints part of the contract in CONTRACT.md.

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Ellipse;
use golf_core::geometry::Pcurve;
use golf_sketch::constraints::CircleSolution;
use golf_sketch::constraints::Tangency;
use golf_sketch::constraints::Target;
use golf_sketch::constraints::Touch;
use golf_sketch::constraints::circles_tangent_to_three;
use golf_sketch::constraints::circles_tangent_to_two_centred_on;
use golf_sketch::constraints::circles_tangent_to_two_with_radius;
use golf_sketch::constraints::circles_tangent_with_centre;
use golf_sketch::constraints::circles_tangent_with_radius_centred_on;
use golf_sketch::constraints::lines_tangent_at_angle;
use golf_sketch::constraints::lines_tangent_to_two;
use golf_spaces::Isometry2;
use golf_spaces::Point2;
use golf_spaces::Vector2;

const TOLERANCE: f64 = 1e-9;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn circle(x: f64, y: f64, radius: f64) -> Target<'static> {
    Target::Circle {
        centre: p(x, y),
        radius,
    }
}

fn line(origin: Point2, direction: Vector2) -> Target<'static> {
    Target::Line { origin, direction }
}

/// The solutions' centres and radii, sorted.
fn circles(found: &[CircleSolution]) -> Vec<(f64, f64, f64)> {
    let mut out = found
        .iter()
        .map(|s| (s.centre.x, s.centre.y, s.radius))
        .collect::<Vec<_>>();
    out.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    out
}

fn near(found: &[(f64, f64, f64)], want: &[(f64, f64, f64)]) {
    assert_eq!(found.len(), want.len(), "{found:?}");
    for (f, w) in found.iter().zip(want) {
        assert!(
            (f.0 - w.0).abs() <= TOLERANCE
                && (f.1 - w.1).abs() <= TOLERANCE
                && (f.2 - w.2).abs() <= TOLERANCE,
            "{f:?} is not {w:?}"
        );
    }
}

#[test]
fn three_touching_circles_have_one_circle_outside_them_all_and_one_round_them() {
    let s3 = 3f64.sqrt();
    let targets = [circle(0., 0., 1.), circle(2., 0., 1.), circle(1., s3, 1.)];
    let touch = |t: Tangency| targets.map(|c| Touch::new(c, t));
    let [a, b, c] = touch(Tangency::Outside);
    let inner = circles_tangent_to_three(&a, &b, &c, TOLERANCE).expect("valid");
    near(&circles(&inner), &[(1., 1. / s3, 2. / s3 - 1.)]);
    let [a, b, c] = touch(Tangency::Enclosing);
    let outer = circles_tangent_to_three(&a, &b, &c, TOLERANCE).expect("valid");
    near(&circles(&outer), &[(1., 1. / s3, 2. / s3 + 1.)]);
}

#[test]
fn three_points_have_their_circumcircle() {
    let [a, b, c] = [p(0., 0.), p(4., 0.), p(0., 3.)].map(|q| Touch::any(Target::Point(q)));
    let found = circles_tangent_to_three(&a, &b, &c, TOLERANCE).expect("valid");
    near(&circles(&found), &[(2., 1.5, 2.5)]);
}

#[test]
fn circles_of_a_radius_touching_two_crossing_lines_sit_in_their_four_quarters() {
    let x = Touch::any(line(p(0., 0.), Vector2::X));
    let y = Touch::any(line(p(0., 0.), Vector2::Y));
    let found = circles_tangent_to_two_with_radius(&x, &y, 1., TOLERANCE).expect("valid");
    near(
        &circles(&found),
        &[(-1., -1., 1.), (-1., 1., 1.), (1., -1., 1.), (1., 1., 1.)],
    );
    // Only to the left of the x axis, which is above it.
    let above = Touch::new(line(p(0., 0.), Vector2::X), Tangency::Enclosed);
    let found = circles_tangent_to_two_with_radius(&above, &y, 1., TOLERANCE).expect("valid");
    near(&circles(&found), &[(-1., 1., 1.), (1., 1., 1.)]);
}

#[test]
fn circles_about_a_centre_touch_a_circle_from_outside_and_round_it() {
    let found = circles_tangent_with_centre(&Touch::any(circle(0., 0., 2.)), p(5., 0.), TOLERANCE)
        .expect("valid");
    near(&circles(&found), &[(5., 0., 3.), (5., 0., 7.)]);
}

#[test]
fn a_circle_between_parallel_lines_centred_on_a_third() {
    let low = Touch::any(line(p(0., 0.), Vector2::X));
    let high = Touch::any(line(p(0., 4.), Vector2::X));
    let on = line(p(3., 0.), Vector2::Y);
    let found = circles_tangent_to_two_centred_on(&low, &high, &on, TOLERANCE).expect("valid");
    near(&circles(&found), &[(3., 2., 2.)]);
    let found = circles_tangent_with_radius_centred_on(
        &Touch::any(circle(0., 0., 3.)),
        &line(p(0., 0.), Vector2::X),
        1.,
        TOLERANCE,
    )
    .expect("valid");
    near(
        &circles(&found),
        &[(-4., 0., 1.), (-2., 0., 1.), (2., 0., 1.), (4., 0., 1.)],
    );
}

#[test]
fn two_apart_circles_have_four_common_tangents() {
    let (a, b) = (
        Touch::any(circle(0., 0., 1.)),
        Touch::any(circle(10., 0., 2.)),
    );
    let found = lines_tangent_to_two(&a, &b, TOLERANCE).expect("valid");
    assert_eq!(found.len(), 4);
    for s in &found {
        let n = Vector2::new(-s.direction.y, s.direction.x);
        let off = |c: Point2| n.dot(c - s.origin).abs();
        assert!(
            (off(p(0., 0.)) - 1.).abs() <= TOLERANCE && (off(p(10., 0.)) - 2.).abs() <= TOLERANCE
        );
    }
    let at = lines_tangent_at_angle(&a, Vector2::X, core::f64::consts::FRAC_PI_4, TOLERANCE)
        .expect("valid");
    assert_eq!(at.len(), 2);
}

#[test]
fn a_curve_target_gives_what_its_closed_form_gives() {
    let curve = Pcurve::new(
        Curve::Circle(Circle::full(2.).expect("valid")),
        golf_spaces::Rigid::IDENTITY,
    );
    let span = (0., 4. * core::f64::consts::PI);
    let general = Touch::any(Target::Curve {
        curve: &curve,
        span,
    });
    let closed = Touch::any(circle(0., 0., 2.));
    let top = Touch::any(line(p(0., 3.), Vector2::X));
    let by_curve =
        circles_tangent_to_two_with_radius(&general, &top, 1., TOLERANCE).expect("valid");
    let by_circle =
        circles_tangent_to_two_with_radius(&closed, &top, 1., TOLERANCE).expect("valid");
    near(&circles(&by_curve), &circles(&by_circle));
    // Lines along x touching an ellipse of radii 4 and 2 are its top and bottom.
    let ellipse = Pcurve::new(
        Curve::Ellipse(Ellipse::full(4., 2.).expect("valid")),
        golf_spaces::Rigid::IDENTITY,
    );
    let span = (0., 6. * core::f64::consts::PI);
    let lines = lines_tangent_at_angle(
        &Touch::any(Target::Curve {
            curve: &ellipse,
            span,
        }),
        Vector2::X,
        0.,
        TOLERANCE,
    )
    .expect("valid");
    let mut heights = lines.iter().map(|l| l.origin.y).collect::<Vec<_>>();
    heights.sort_by(f64::total_cmp);
    assert_eq!(heights.len(), 2);
    assert!((heights[0] + 2.).abs() <= TOLERANCE && (heights[1] - 2.).abs() <= TOLERANCE);
}

/// Each line's height where it crosses x = 0, for horizontal lines, sorted.
fn heights(lines: &[golf_sketch::constraints::LineSolution]) -> Vec<f64> {
    let mut out = lines
        .iter()
        .map(|l| {
            assert!(l.direction.y.abs() <= TOLERANCE, "{l:?} is not horizontal");
            l.origin.y
        })
        .collect::<Vec<_>>();
    out.sort_by(f64::total_cmp);
    out
}

#[test]
fn no_line_at_forty_five_degrees_touches_a_straight_curve() {
    let (segment, isometry) =
        golf_core::geometry::Line::between(&p(0., 0.), &p(10., 0.)).expect("the ends are apart");
    let segment = Pcurve::new(
        Curve::Line(segment),
        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
    );
    let straight = Touch::any(Target::Curve {
        curve: &segment,
        span: (0., 10.),
    });
    let found = lines_tangent_at_angle(
        &straight,
        Vector2::X,
        core::f64::consts::FRAC_PI_4,
        TOLERANCE,
    )
    .expect("the input is valid");
    assert_eq!(found, vec![]);
}

#[test]
fn a_circle_given_as_a_curve_gives_the_lines_it_gives_as_a_circle_however_qualified() {
    let round = Pcurve::new(
        Curve::Circle(Circle::full(2.).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    let curve = Target::Curve {
        curve: &round,
        span: (0., 4. * core::f64::consts::PI),
    };
    // Running along +x, a line encloses what is on its left, below it, and is outside what is on
    // its right, above it; it is never inside a circle.
    for (tangency, want) in [
        (Tangency::Unqualified, vec![-2., 2.]),
        (Tangency::Enclosing, vec![-2.]),
        (Tangency::Outside, vec![2.]),
        (Tangency::Enclosed, vec![]),
    ] {
        for target in [circle(0., 0., 2.), curve] {
            let found =
                lines_tangent_at_angle(&Touch::new(target, tangency), Vector2::X, 0., TOLERANCE)
                    .expect("the input is valid");
            let found = heights(&found);
            assert_eq!(found.len(), want.len(), "{tangency:?}: {found:?}");
            for (f, w) in found.iter().zip(&want) {
                assert!((f - w).abs() <= TOLERANCE, "{tangency:?}: {f} is not {w}");
            }
        }
    }
}

#[test]
fn circles_of_a_radius_between_parallel_lines_that_far_apart_are_infinitely_many() {
    let found = circles_tangent_to_two_with_radius(
        &Touch::any(line(p(0., 0.), Vector2::X)),
        &Touch::any(line(p(0., 4.), Vector2::X)),
        2.,
        TOLERANCE,
    );
    assert_eq!(
        found,
        Err(golf_sketch::constraints::ConstraintError::Infinite)
    );
    // Lines touching one circle twice are infinitely many too.
    let found = lines_tangent_to_two(
        &Touch::any(circle(1., 1., 2.)),
        &Touch::any(circle(1., 1., 2.)),
        TOLERANCE,
    );
    assert_eq!(
        found.map(|l| l.len()),
        Err(golf_sketch::constraints::ConstraintError::Infinite)
    );
}

#[test]
fn circles_touching_two_crossing_lines_centred_on_their_bisector_are_infinitely_many() {
    // Every circle about (t, t) of radius |t| touches both axes; the family reaches radius 0 where
    // they cross.
    let found = circles_tangent_to_two_centred_on(
        &Touch::any(line(p(0., 0.), Vector2::X)),
        &Touch::any(line(p(0., 0.), Vector2::Y)),
        &line(p(0., 0.), Vector2::new(1., 1.)),
        TOLERANCE,
    );
    assert_eq!(
        found,
        Err(golf_sketch::constraints::ConstraintError::Infinite)
    );
}

#[test]
fn invalid_input_is_refused_by_what_is_wrong() {
    use golf_sketch::constraints::ConstraintError;
    let a = Touch::any(circle(0., 0., 1.));
    let b = Touch::any(circle(10., 0., 2.));
    for tolerance in [f64::NAN, -1., 0.] {
        assert_eq!(
            lines_tangent_to_two(&a, &b, tolerance),
            Err(ConstraintError::Tolerance)
        );
        assert_eq!(
            lines_tangent_at_angle(&a, Vector2::X, 0., tolerance),
            Err(ConstraintError::Tolerance)
        );
        assert_eq!(
            circles_tangent_to_three(&a, &b, &a, tolerance),
            Err(ConstraintError::Tolerance)
        );
    }
    let nowhere = Touch::any(line(p(0., 0.), Vector2::ZERO));
    assert_eq!(
        circles_tangent_to_two_with_radius(&nowhere, &a, 1., TOLERANCE),
        Err(ConstraintError::Direction)
    );
    assert_eq!(
        lines_tangent_at_angle(&a, Vector2::ZERO, 0., TOLERANCE),
        Err(ConstraintError::Direction)
    );
    assert_eq!(
        circles_tangent_with_centre(&Touch::any(circle(0., 0., -1.)), p(1., 0.), TOLERANCE),
        Err(ConstraintError::Radius)
    );
    assert_eq!(
        circles_tangent_to_two_with_radius(&a, &b, 0., TOLERANCE),
        Err(ConstraintError::Radius)
    );
    let x = Touch::any(line(p(0., 0.), Vector2::X));
    assert_eq!(
        lines_tangent_to_two(&x, &a, TOLERANCE),
        Err(ConstraintError::LineAgainstLine)
    );
}

#[test]
fn a_family_the_qualifiers_rule_out_has_no_solutions() {
    // A circle of radius 2 cannot enclose one of radius 3, wherever its centre is.
    let outer = Touch::new(circle(0., 0., 3.), Tangency::Enclosing);
    let inner = Touch::new(circle(0., 0., 1.), Tangency::Enclosed);
    assert_eq!(
        circles_tangent_to_two_with_radius(&outer, &inner, 2., TOLERANCE),
        Ok(vec![])
    );
}

#[test]
fn three_circles_given_as_curves_give_the_circles_their_closed_form_gives() {
    let round = |x: f64, y: f64, r: f64| {
        Pcurve::new(
            Curve::Circle(Circle::full(r).expect("the radius is positive")),
            golf_spaces::Rigid::new(Isometry2::from_translation(p(x, y)))
                .expect("finite pcurve placement"),
        )
    };
    let given = [(0., 0., 1.), (4., 0., 1.5), (1., 3., 0.7)];
    let rounds = given.map(|(x, y, r)| round(x, y, r));
    use Tangency::*;
    for (tangencies, count) in [
        ([Outside; 3], 1),
        ([Unqualified; 3], 8),
        ([Enclosing, Outside, Unqualified], 2),
    ] {
        let [a, b, c] = [0, 1, 2].map(|i| {
            let curve = &rounds[i];
            Touch::new(
                Target::Curve {
                    curve,
                    span: (0., curve.span()),
                },
                tangencies[i],
            )
        });
        let by_curve = circles_tangent_to_three(&a, &b, &c, TOLERANCE).expect("valid");
        let [a, b, c] = [0, 1, 2].map(|i| {
            let (x, y, r) = given[i];
            Touch::new(circle(x, y, r), tangencies[i])
        });
        let by_circle = circles_tangent_to_three(&a, &b, &c, TOLERANCE).expect("valid");
        assert_eq!(by_circle.len(), count, "{tangencies:?}");
        near(&circles(&by_curve), &circles(&by_circle));
    }
}

#[test]
fn each_solution_says_where_it_touches_each_target() {
    use golf_sketch::constraints::Contact;
    let found = circles_tangent_with_centre(&Touch::any(circle(0., 0., 2.)), p(5., 0.), TOLERANCE)
        .expect("valid");
    let mut contacts = found
        .iter()
        .map(|s| (s.radius, s.contacts.clone()))
        .collect::<Vec<_>>();
    contacts.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The near side of the circle, at its start, and the far side, half way round.
    let want = [
        (3., p(2., 0.), 0.),
        (7., p(-2., 0.), 2. * core::f64::consts::PI),
    ];
    assert_eq!(contacts.len(), 2);
    for ((radius, found), (r, point, on_target)) in contacts.iter().zip(want) {
        assert!((radius - r).abs() <= TOLERANCE);
        let [
            Some(Contact {
                point: at,
                on_target: u,
            }),
        ] = found[..]
        else {
            panic!("one contact with the circle: {found:?}");
        };
        assert!(
            (at - point).length() <= TOLERANCE && (u - on_target).abs() <= TOLERANCE,
            "{at} at {u} is not {point} at {on_target}"
        );
    }
}

#[test]
fn a_curve_target_is_searched_only_over_its_span() {
    // The upper half of a circle of radius 2: a line along x touches it only at its top.
    let round = Pcurve::new(
        Curve::Circle(Circle::full(2.).expect("the radius is positive")),
        golf_spaces::Rigid::IDENTITY,
    );
    let upper = Touch::any(Target::Curve {
        curve: &round,
        span: (0., 2. * core::f64::consts::PI),
    });
    let found = lines_tangent_at_angle(&upper, Vector2::X, 0., TOLERANCE).expect("valid");
    let heights = heights(&found);
    assert_eq!(heights.len(), 1);
    assert!((heights[0] - 2.).abs() <= TOLERANCE);
    let Some(contact) = found[0].contacts[0] else {
        panic!("the line touches the curve");
    };
    // At the top, a quarter turn round the circle of radius 2.
    assert!(
        (contact.on_target - core::f64::consts::PI).abs() <= TOLERANCE
            && (contact.point - p(0., 2.)).length() <= TOLERANCE,
        "{contact:?}"
    );
}

#[test]
fn the_inside_of_an_open_curve_is_its_left() {
    let (segment, isometry) =
        golf_core::geometry::Line::between(&p(-10., 0.), &p(10., 0.)).expect("the ends are apart");
    let along_x = Pcurve::new(
        Curve::Line(segment),
        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
    );
    let target = |tangency| {
        Touch::new(
            Target::Curve {
                curve: &along_x,
                span: (0., 20.),
            },
            tangency,
        )
    };
    let y = Touch::any(line(p(0., 0.), Vector2::Y));
    for (tangency, want) in [
        (Tangency::Enclosed, vec![(-1., 1., 1.), (1., 1., 1.)]),
        (Tangency::Outside, vec![(-1., -1., 1.), (1., -1., 1.)]),
    ] {
        let found = circles_tangent_to_two_with_radius(&target(tangency), &y, 1., TOLERANCE)
            .expect("valid");
        near(&circles(&found), &want);
    }
}
