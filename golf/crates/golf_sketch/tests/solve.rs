/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The dimensions part of the contract in CONTRACT.md.

use core::f64::consts::PI;

use golf_sketch::Constraint;
use golf_sketch::Entity;
use golf_sketch::EntityId;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::SolveError;
use golf_sketch::SolveReport;
use golf_sketch::solve;
use golf_spaces::Point2;

/// How near the closed-form answer a solved coordinate must be.
const SOLVED: f64 = 1e-9;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn sketch() -> Sketch {
    Sketch::new(SketchSurface::XY)
}

fn line(s: &mut Sketch, start: EntityId, end: EntityId) -> EntityId {
    s.add(Entity::Line { start, end })
}

fn at(s: &Sketch, id: EntityId) -> Point2 {
    s.point_at(id).expect("the entity is a point")
}

fn near(found: Point2, want: Point2) {
    assert!((found - want).length() <= SOLVED, "{found} is not {want}");
}

/// A quadrilateral near the 4 × 3 rectangle from the origin, its corners and its sides, held
/// at its first corner with its sides along the axes and its first two sides 4 and 3 long.
fn rectangle() -> (Sketch, [EntityId; 4]) {
    let mut s = sketch();
    let c = [p(0., 0.), p(3.5, 0.2), p(3.8, 2.5), p(0.3, 3.2)].map(|q| s.point(q));
    let l = [0, 1, 2, 3].map(|i| line(&mut s, c[i], c[(i + 1) % 4]));
    s.constraints = vec![
        Constraint::Fixed(c[0]),
        Constraint::Horizontal(l[0]),
        Constraint::Vertical(l[1]),
        Constraint::Horizontal(l[2]),
        Constraint::Vertical(l[3]),
        Constraint::Distance(c[0], c[1], 4.),
        Constraint::Distance(c[1], c[2], 3.),
    ];
    (s, c)
}

#[test]
fn a_fully_constrained_rectangle_is_solved_with_no_freedom_left() {
    let (mut s, c) = rectangle();
    assert_eq!(
        solve(&mut s),
        Ok(SolveReport {
            freedom: 0,
            redundant: vec![],
        })
    );
    for (corner, want) in c.iter().zip([p(0., 0.), p(4., 0.), p(4., 3.), p(0., 3.)]) {
        near(at(&s, *corner), want);
    }
}

#[test]
fn an_under_constrained_rectangle_keeps_its_height_free() {
    let (mut s, c) = rectangle();
    s.constraints.pop();
    let report = solve(&mut s).expect("the constraints hold together");
    assert_eq!(
        report,
        SolveReport {
            freedom: 1,
            redundant: vec![],
        }
    );
    near(at(&s, c[1]), p(4., 0.));
    let top = at(&s, c[2]);
    near(top, p(4., top.y));
    near(at(&s, c[3]), p(0., top.y));
}

#[test]
fn a_constraint_the_others_imply_is_redundant_and_one_they_contradict_conflicts() {
    let (mut s, c) = rectangle();
    s.constraints.push(Constraint::Distance(c[3], c[2], 4.));
    let report = solve(&mut s).expect("the top is as long as the bottom");
    assert_eq!(
        report,
        SolveReport {
            freedom: 0,
            redundant: vec![7],
        }
    );
    let (mut s, c) = rectangle();
    s.constraints.push(Constraint::Distance(c[3], c[2], 5.));
    let before = s.entities.clone();
    assert_eq!(solve(&mut s), Err(SolveError::Conflict(vec![7])));
    assert_eq!(s.entities, before);
}

#[test]
fn tangents_angles_parallels_perpendiculars_and_radii_hold_where_they_were_drawn() {
    let mut s = sketch();
    // A circle about the origin, and a line above it.
    let circle = s.circle(p(0., 0.), 1.5);
    let Entity::Circle { centre, .. } = s.entities[circle.0] else {
        panic!("a circle is a circle");
    };
    let (a, b) = (s.point(p(-3., 2.5)), s.point(p(3., 2.7)));
    let l = line(&mut s, a, b);
    // A line from the origin at an angle to it, one perpendicular from its end, and one parallel
    // to the first from that one's end.
    let (o, q, r, t) = (
        s.point(p(0., 0.)),
        s.point(p(3., 1.)),
        s.point(p(1.2, 1.9)),
        s.point(p(3.3, 2.)),
    );
    let (m, n, w) = (line(&mut s, o, q), line(&mut s, q, r), line(&mut s, r, t));
    s.constraints = vec![
        Constraint::Fixed(centre),
        Constraint::Radius(circle, 2.),
        Constraint::Horizontal(l),
        Constraint::Tangent(l, circle),
        Constraint::Distance(a, b, 6.),
        Constraint::Fixed(o),
        Constraint::Angle(l, m, PI / 6.),
        Constraint::Distance(o, q, 2.),
        Constraint::Perpendicular(m, n),
        Constraint::Distance(q, r, 1.),
        Constraint::Parallel(w, l),
        Constraint::Distance(r, t, 2.),
    ];
    let report = solve(&mut s).expect("the constraints hold together");
    // The line above the circle can still slide along it.
    assert_eq!(
        report,
        SolveReport {
            freedom: 1,
            redundant: vec![],
        }
    );
    let Entity::Circle { radius, .. } = s.entities[circle.0] else {
        panic!("a circle is a circle");
    };
    assert!((radius - 2.).abs() <= SOLVED);
    let (a, b) = (at(&s, a), at(&s, b));
    assert!((a.y - 2.).abs() <= SOLVED && (b.y - 2.).abs() <= SOLVED);
    assert!(((b - a).length() - 6.).abs() <= SOLVED);
    let root3 = 3f64.sqrt();
    near(at(&s, q), p(root3, 1.));
    let r_at = p(root3 - 0.5, 1. + root3 / 2.);
    near(at(&s, r), r_at);
    near(at(&s, t), p(r_at.x + 2., r_at.y));
}

#[test]
fn an_arcs_end_stays_on_its_circle_and_circles_touch_from_outside() {
    let mut s = sketch();
    let arc = s.arc(p(0., 0.), p(1., 0.), PI / 2.).expect("the arc turns");
    let Entity::Arc { centre, start, end } = s.entities[arc.0] else {
        panic!("an arc is an arc");
    };
    let other = s.circle(p(2.5, 0.5), 0.7);
    let Entity::Circle {
        centre: other_centre,
        ..
    } = s.entities[other.0]
    else {
        panic!("a circle is a circle");
    };
    s.constraints = vec![
        Constraint::Fixed(centre),
        Constraint::Radius(arc, 1.5),
        Constraint::Radius(other, 1.),
        Constraint::Tangent(arc, other),
    ];
    solve(&mut s).expect("the constraints hold together");
    let c = at(&s, centre);
    assert!(((at(&s, start) - c).length() - 1.5).abs() <= SOLVED);
    assert!(((at(&s, end) - c).length() - 1.5).abs() <= SOLVED);
    assert!(((at(&s, other_centre) - c).length() - 2.5).abs() <= SOLVED);
}

#[test]
fn solving_a_solved_sketch_leaves_it_as_it_is() {
    let (mut s, _) = rectangle();
    s.constraints.pop();
    let first = solve(&mut s);
    let solved = s.entities.clone();
    assert_eq!(solve(&mut s), first);
    assert_eq!(s.entities, solved);
}

#[test]
fn a_solved_sketch_meets_its_constraints_within_the_residual_promised() {
    /// Every length residual of a solved sketch is within this share of its size, beyond 8
    /// roundings of its largest coordinate.
    const RESIDUAL: f64 = 1e-12;
    let (mut s, c) = rectangle();
    // The largest coordinate of the corners as drawn, and the diagonal of the box around them.
    let drawn = c.map(|k| at(&s, k));
    let reach = drawn
        .iter()
        .map(|q| q.x.abs().max(q.y.abs()))
        .fold(0., f64::max);
    let extent = |coordinate: fn(&Point2) -> f64| {
        let values = drawn.map(|q| coordinate(&q));
        let most = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let least = values.iter().copied().fold(f64::INFINITY, f64::min);
        most - least
    };
    let size = extent(|q| q.x).hypot(extent(|q| q.y));
    solve(&mut s).expect("the rectangle is fully constrained");
    let [a, b, d, e] = c.map(|k| at(&s, k));
    let within = RESIDUAL * size + 8. * f64::EPSILON * reach;
    for (residual, what) in [
        ((b - a).length() - 4., "the first side's length"),
        ((d - b).length() - 3., "the second side's length"),
        (b.y - a.y, "the first side's height"),
        (d.x - b.x, "the second side's run"),
        (e.y - d.y, "the third side's height"),
        (a.x - e.x, "the fourth side's run"),
    ] {
        assert!(residual.abs() <= within, "{what} is off by {residual}");
    }
}

#[test]
fn coincident_points_are_moved_to_one_place() {
    let mut s = sketch();
    let (a, b) = (s.point(p(0., 0.)), s.point(p(1., 2.)));
    s.constraints = vec![Constraint::Fixed(a), Constraint::Coincident(a, b)];
    assert_eq!(
        solve(&mut s),
        Ok(SolveReport {
            freedom: 0,
            redundant: vec![],
        })
    );
    near(at(&s, b), p(0., 0.));
}

#[test]
fn a_point_kept_from_a_line_stays_on_the_side_it_was_drawn() {
    for (drawn, want) in [(p(1., 0.5), p(1., 2.)), (p(1., -0.5), p(1., -2.))] {
        let mut s = sketch();
        let (a, b) = (s.point(p(0., 0.)), s.point(p(3., 0.)));
        let l = line(&mut s, a, b);
        let q = s.point(drawn);
        s.constraints = vec![
            Constraint::Fixed(a),
            Constraint::Fixed(b),
            Constraint::Distance(q, l, 2.),
        ];
        let report = solve(&mut s).expect("the point can be 2 from the line");
        assert_eq!(report.freedom, 1);
        let found = at(&s, q);
        near(found, p(found.x, want.y));
    }
}

#[test]
fn circles_drawn_one_inside_the_other_touch_from_inside() {
    let mut s = sketch();
    let (a, b) = (s.circle(p(0., 0.), 3.), s.circle(p(0.5, 0.), 1.));
    let centre = |s: &Sketch, id: EntityId| match s.entities[id.0] {
        Entity::Circle { centre, .. } => centre,
        _ => panic!("a circle is a circle"),
    };
    let (ca, cb) = (centre(&s, a), centre(&s, b));
    s.constraints = vec![
        Constraint::Fixed(ca),
        Constraint::Radius(a, 3.),
        Constraint::Radius(b, 1.),
        Constraint::Tangent(a, b),
    ];
    solve(&mut s).expect("the circles can touch");
    assert!(((at(&s, cb) - at(&s, ca)).length() - 2.).abs() <= SOLVED);
}

#[test]
fn a_constraint_on_entities_it_does_not_apply_to_is_refused() {
    let (mut s, c) = rectangle();
    s.constraints.push(Constraint::Radius(c[0], 1.));
    assert_eq!(solve(&mut s), Err(SolveError::Mismatch(7)));
}

#[test]
fn a_negative_size_is_refused() {
    let mut s = sketch();
    let circle = s.circle(p(0., 0.), 1.);
    let (a, b) = (s.point(p(0., 0.)), s.point(p(1., 0.)));
    let l = line(&mut s, a, b);
    let q = s.point(p(0., 1.));
    for constraint in [
        Constraint::Radius(circle, -1.),
        Constraint::Radius(circle, 0.),
        Constraint::Distance(a, b, -1.),
        Constraint::Distance(q, l, -1.),
        Constraint::Angle(l, l, f64::NAN),
    ] {
        s.constraints = vec![constraint.clone()];
        assert_eq!(solve(&mut s), Err(SolveError::Invalid(0)), "{constraint:?}");
    }
}

#[test]
fn a_line_of_no_length_has_no_direction_to_constrain() {
    let mut s = sketch();
    let (a, b) = (s.point(p(0., 0.)), s.point(p(1., 0.)));
    let l = line(&mut s, a, b);
    let (c, d) = (s.point(p(2., 2.)), s.point(p(2., 2.)));
    let zero = line(&mut s, c, d);
    let circle = s.circle(p(5., 5.), 1.);
    for constraint in [
        Constraint::Parallel(l, zero),
        Constraint::Perpendicular(zero, l),
        Constraint::Angle(l, zero, 1.),
        Constraint::Distance(a, zero, 1.),
        Constraint::Tangent(zero, circle),
    ] {
        s.constraints = vec![constraint.clone()];
        assert_eq!(
            solve(&mut s),
            Err(SolveError::NoLength(zero)),
            "{constraint:?}"
        );
    }
}

#[test]
fn a_constraint_is_redundant_only_where_none_of_its_equations_adds_to_the_others() {
    // Coincident sets both coordinates, though Vertical already sets x.
    let mut s = sketch();
    let (a, b) = (s.point(p(0., 0.)), s.point(p(0.1, 1.)));
    let l = line(&mut s, a, b);
    s.constraints = vec![Constraint::Vertical(l), Constraint::Coincident(a, b)];
    assert_eq!(
        solve(&mut s),
        Ok(SolveReport {
            freedom: 2,
            redundant: vec![],
        })
    );
    // The second Fixed sets b.x, though Horizontal already sets b.y.
    let mut s = sketch();
    let (a, b) = (s.point(p(0., 0.)), s.point(p(1., 0.)));
    let l = line(&mut s, a, b);
    s.constraints = vec![
        Constraint::Fixed(a),
        Constraint::Horizontal(l),
        Constraint::Fixed(b),
    ];
    assert_eq!(
        solve(&mut s),
        Ok(SolveReport {
            freedom: 0,
            redundant: vec![],
        })
    );
}

#[test]
fn a_redundant_constraint_beside_a_conflict_is_not_a_conflict() {
    let mut s = sketch();
    let (a, b) = (s.point(p(0., 0.)), s.point(p(1., 0.1)));
    let l = line(&mut s, a, b);
    s.constraints = vec![
        Constraint::Fixed(a),
        Constraint::Horizontal(l),
        Constraint::Horizontal(l),
        Constraint::Distance(a, b, 2.),
        Constraint::Distance(a, b, 3.),
    ];
    assert_eq!(solve(&mut s), Err(SolveError::Conflict(vec![4])));
    // b fixed off the line Horizontal keeps it on: only b.y conflicts.
    s.constraints = vec![
        Constraint::Fixed(a),
        Constraint::Horizontal(l),
        Constraint::Fixed(b),
    ];
    assert_eq!(solve(&mut s), Err(SolveError::Conflict(vec![2])));
}

#[test]
fn a_distance_of_zero_holds_two_points_as_coincident_does() {
    let mut s = sketch();
    let (a, b) = (s.point(p(0., 0.)), s.point(p(1., 0.5)));
    s.constraints = vec![Constraint::Distance(a, b, 0.)];
    assert_eq!(
        solve(&mut s),
        Ok(SolveReport {
            freedom: 2,
            redundant: vec![],
        })
    );
    near(at(&s, a), at(&s, b));
}

#[test]
fn concentric_circles_made_tangent_move_apart() {
    let mut s = sketch();
    let (a, b) = (s.circle(p(0., 0.), 2.), s.circle(p(0., 0.), 1.));
    s.constraints = vec![Constraint::Tangent(a, b)];
    let report = solve(&mut s).expect("the circles can touch");
    assert_eq!(report.freedom, 5);
    let round = |id: EntityId| match s.entities[id.0] {
        Entity::Circle { centre, radius } => (at(&s, centre), radius),
        _ => panic!("a circle is a circle"),
    };
    let ((ca, ra), (cb, rb)) = (round(a), round(b));
    // Touching from inside, as two circles, not one.
    assert!(((ca - cb).length() - (ra - rb)).abs() <= SOLVED);
    assert!((ca - cb).length() > SOLVED, "{ca} and {cb} are one centre");
}

#[test]
fn a_sketch_far_from_the_origin_is_solved_to_the_rounding_of_its_coordinates() {
    /// How far from the origin the sketch is moved.
    const OFFSET: f64 = 1e7;
    /// How near its closed form a corner that far out is solved: a few roundings of its
    /// coordinates.
    const OFFSET_ROUNDING: f64 = 1e-8;
    let (mut s, c) = rectangle();
    for e in &mut s.entities {
        if let Entity::Point(q) = e {
            *q += p(OFFSET, OFFSET);
        }
    }
    solve(&mut s).expect("the rectangle is fully constrained");
    for (corner, want) in c.iter().zip([p(0., 0.), p(4., 0.), p(4., 3.), p(0., 3.)]) {
        let found = at(&s, *corner) - p(OFFSET, OFFSET);
        assert!(
            (found - want).length() <= OFFSET_ROUNDING,
            "{found} is not {want}"
        );
    }
}

#[test]
fn a_point_goes_onto_a_circle_and_an_arc() {
    let mut s = sketch();
    let centre = s.point(p(1., 2.));
    let circle = s.add(Entity::Circle { centre, radius: 5. });
    let [start, end, a, b] = [p(4., 2.), p(1., 5.), p(1., 8.), p(-3., 2.)].map(|q| s.point(q));
    let arc = s.add(Entity::Arc { centre, start, end });
    s.constraints = vec![
        Constraint::Fixed(centre),
        Constraint::Radius(circle, 5.),
        Constraint::Radius(arc, 3.),
        Constraint::OnCircle { point: a, circle },
        Constraint::OnCircle {
            point: b,
            circle: arc,
        },
    ];
    let report = solve(&mut s).expect("each point can reach its circle");
    // Both ends of the arc and both points turn about the centre.
    assert_eq!(report.freedom, 4);
    for (point, radius) in [(a, 5.), (b, 3.)] {
        let found = (at(&s, point) - at(&s, centre)).length();
        assert!((found - radius).abs() <= SOLVED, "{found} is not {radius}");
    }
}

#[test]
fn equal_lines_have_one_length_and_equal_circles_one_radius() {
    let (mut s, c) = rectangle();
    // The second dimension gives way to the sides being equal.
    s.constraints.pop();
    let [bottom, right] = [[c[0], c[1]], [c[1], c[2]]].map(|[a, b]| line(&mut s, a, b));
    let circle = s.add(Entity::Circle {
        centre: c[0],
        radius: 1.,
    });
    let arc = s.add(Entity::Arc {
        centre: c[0],
        start: c[1],
        end: c[1],
    });
    s.constraints.extend([
        Constraint::Equal(bottom, right),
        Constraint::Equal(circle, arc),
    ]);
    let report = solve(&mut s).expect("the height and radius are free");
    assert_eq!(report.freedom, 0);
    near(at(&s, c[2]), p(4., 4.));
    assert!(
        matches!(s.entities[circle.0], Entity::Circle { radius, .. } if (radius - 4.).abs() <= SOLVED)
    );
}

#[test]
fn a_line_and_a_circle_cannot_be_equal() {
    let (mut s, c) = rectangle();
    let side = line(&mut s, c[0], c[1]);
    let circle = s.add(Entity::Circle {
        centre: c[0],
        radius: 1.,
    });
    s.constraints = vec![Constraint::Equal(side, circle)];
    assert_eq!(solve(&mut s), Err(SolveError::Mismatch(0)));
}

#[test]
fn a_midpoint_is_halfway_along_its_line() {
    let mut s = sketch();
    let [a, b, middle] = [p(1., 1.), p(7., 3.), p(2., 5.)].map(|q| s.point(q));
    let l = line(&mut s, a, b);
    s.constraints = vec![
        Constraint::Fixed(a),
        Constraint::Fixed(b),
        Constraint::Midpoint {
            point: middle,
            line: l,
        },
    ];
    assert_eq!(solve(&mut s).expect("the point is free").freedom, 0);
    near(at(&s, middle), p(4., 2.));
}

#[test]
fn symmetric_points_are_reflections_even_where_they_start_together() {
    for start in [p(0., 3.), p(5., 1.)] {
        let mut s = sketch();
        let [o, along, a, b] = [p(0., 0.), p(4., 4.), p(5., 1.), start].map(|q| s.point(q));
        let l = line(&mut s, o, along);
        s.constraints = vec![
            Constraint::Fixed(o),
            Constraint::Fixed(along),
            Constraint::Fixed(a),
            Constraint::Symmetric {
                points: [a, b],
                line: l,
            },
        ];
        assert_eq!(solve(&mut s).expect("one point is free").freedom, 0);
        near(at(&s, b), p(1., 5.));
    }
}
