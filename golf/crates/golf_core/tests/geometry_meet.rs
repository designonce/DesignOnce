/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! A point's nearest point on a curve, two curves' nearest points, and where two curves meet: in
//! closed form for lines and conics, by searching pieces otherwise, the two checked against each
//! other, against closed forms and against dense sampling.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::borrow::Cow;

use golf_core::geometry::CIRCLE_LIMITS;
use golf_core::geometry::ChordLeaf;
use golf_core::geometry::Circle;
use golf_core::geometry::Coordinates;
use golf_core::geometry::Curve;
use golf_core::geometry::ESTIMATED_LIMITS;
use golf_core::geometry::Ellipse;
use golf_core::geometry::LeafLimits;
use golf_core::geometry::Line;
use golf_core::geometry::Map;
use golf_core::geometry::Mapped;
use golf_core::geometry::NURBS_LIMITS;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Polyline;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::Spiral;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::Ranged;
use golf_core::geometry::meet::Track;
use golf_core::geometry::meet::closest;
use golf_core::geometry::meet::farthest;
use golf_core::geometry::meet::intersections;
use golf_core::geometry::meet::nearest;
use golf_core::geometry::meet::on;
fn placed<V: Coords>(
    curve: &Curve<V>,
    pose: V::Isometry,
) -> golf_core::geometry::meet::PlacedCurve<'_, V> {
    golf_core::geometry::meet::placed(
        curve,
        golf_spaces::Rigid::new(pose).expect("finite curve placement"),
    )
}
use golf_core::geometry::meet::self_intersections;
use golf_spaces::Coords;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::segment_distance;

/// How near two points may be and still be one, for the queries.
const EPSILON: f64 = 1e-9;
/// How far an answer may be from a closed form, by rounding.
const ROUNDING: f64 = 1e-9;
/// How far apart two evaluations of one distance may be, by rounding.
const ONE_EVALUATION: f64 = 1e-12;
/// How far an answer found by a search may be from dense sampling or from an iterated closed form,
/// and the epsilon of queries checked against those.
const SEARCHED: f64 = 1e-7;
/// How far two curves' nearest points may be from where sampling both densely puts them.
const PAIR_SAMPLED: f64 = 1e-6;
/// How far from each curve a meeting of two may be.
const ON_CURVE: f64 = 1e-8;
/// How far from where two curves touch the meeting found may be: the curves stay within the
/// epsilon of each other for about its square root either side.
const TOUCH_ALONG: f64 = 1e-4;
/// Samples along a curve for the brute-force answers.
const BRUTE: usize = 4000;

/// A curve with its closed form hidden, so that the queries search its pieces.
struct Searched<T>(T);

impl<V: Coords, T: Track<V>> Track<V> for Searched<T> {
    fn at(&self, u: f64) -> V {
        self.0.at(u)
    }
    fn along(&self, u: f64) -> V {
        self.0.along(u)
    }
    fn sinusoid(&self) -> Option<(Sinusoid<V>, golf_spaces::Rigid<V::Isometry>)> {
        None
    }
    fn breaks(&self, lo: f64, hi: f64) -> Vec<f64> {
        self.0.breaks(lo, hi)
    }
}

/// The least distance from `p` to the curve over `range`: the nearest of [`BRUTE`] samples,
/// refined by ternary search between its neighbours.
fn brute_nearest<V: Coords>(curve: &impl Track<V>, range: (f64, f64), p: V) -> f64 {
    let (lo, hi) = range;
    let at = |k: usize| lo + (hi - lo) * k as f64 / BRUTE as f64;
    let d = |u: f64| curve.at(u).distance(p);
    let best = (0..=BRUTE)
        .min_by(|&a, &b| d(at(a)).total_cmp(&d(at(b))))
        .expect("samples");
    let (mut x, mut y) = (at(best.saturating_sub(1)), at((best + 1).min(BRUTE)));
    for _ in 0..200 {
        let (m1, m2) = (x + (y - x) / 3., y - (y - x) / 3.);
        match d(m1) < d(m2) {
            true => y = m2,
            false => x = m1,
        }
    }
    d((x + y) / 2.).min(d(at(best)))
}

fn line2(a: [f64; 2], b: [f64; 2]) -> (Curve<Vector2>, Isometry2) {
    let (line, iso) =
        Line::between(&Point2::new(a[0], a[1]), &Point2::new(b[0], b[1])).expect("apart");
    (Curve::Line(line), iso)
}

fn line3(a: [f64; 3], b: [f64; 3]) -> (Curve<Vector3>, Isometry3) {
    let (line, iso) = Line::between(&Point3::from(a), &Point3::from(b)).expect("apart");
    (Curve::Line(line), iso)
}

/// A circle of `r` about `c` in the plane, from angle `start` for `turn` radians.
fn circle2(c: [f64; 2], r: f64, start: f64, turn: f64) -> (Curve<Vector2>, Isometry2) {
    let centre = Point2::new(c[0], c[1]);
    let from = centre + Vector2::new(start.cos(), start.sin()) * r;
    let towards = Vector2::new(-start.sin(), start.cos());
    let (circle, iso) = Circle::from_centre(&centre, &from, &towards, turn * r).expect("a circle");
    (Curve::Circle(circle), iso)
}

/// A circle of `r` about `c` in the plane of `x` and `y`, whole, starting along `x`.
fn circle3(c: [f64; 3], r: f64, x: [f64; 3], y: [f64; 3]) -> (Curve<Vector3>, Isometry3) {
    let centre = Point3::from(c);
    let from = centre + Vector3::from(x).normalize() * r;
    let (circle, iso) =
        Circle::from_centre(&centre, &from, &Vector3::from(y), TAU * r).expect("a circle");
    (Curve::Circle(circle), iso)
}

fn nurbs2(points: &[[f64; 2]]) -> Curve<Vector2> {
    let points = points.iter().map(|p| Point2::new(p[0], p[1])).collect();
    let n = golf_core::nurbs::Spline::bezier(points).expect("a Bézier curve");
    Curve::Nurbs(NurbsCurve::new(n).expect("a valid curve"))
}

/// A curve of the plane and the isometry placing it.
type Placed2<'a> = (&'a Curve<Vector2>, Isometry2);

/// The span of a curve as a range.
fn whole<V: Coords>(curve: &Curve<V>) -> (f64, f64) {
    (0., curve.span())
}

/// The points of `meets`, in order.
fn points<V: Coords>(meets: &[Meet<V>]) -> Vec<V> {
    meets
        .iter()
        .filter_map(|m| match *m {
            Meet::Point { point, .. } => Some(point),
            Meet::Overlap { .. } => None,
        })
        .collect()
}

/// Whether every point of `found` is within [`SEARCHED`] of one of `expected`, and the other way.
fn same_points<V: Coords>(found: &[V], expected: &[V]) -> bool {
    let near = |p: &V, list: &[V]| list.iter().any(|q| p.distance(*q) <= SEARCHED);
    found.len() == expected.len()
        && found.iter().all(|p| near(p, expected))
        && expected.iter().all(|p| near(p, found))
}

// A point's nearest point.

#[test]
fn a_point_is_nearest_a_line_at_its_foot_or_at_the_end_past_it() {
    let (c, iso) = line2([0., 0.], [4., 0.]);
    let line = placed(&c, iso);
    let found = nearest(&line, whole(&c), Vector2::new(1., 3.));
    assert!((found.u - 1.).abs() <= ROUNDING && (found.distance - 3.).abs() <= ROUNDING);
    let found = nearest(&line, whole(&c), Vector2::new(7., 4.));
    assert!((found.u - 4.).abs() <= ROUNDING && (found.distance - 5.).abs() <= ROUNDING);
}

#[test]
fn a_point_off_a_circle_s_plane_is_nearest_it_at_its_angle_or_an_end() {
    let (c, iso) = circle3([1., 2., 3.], 2., [1., 0., 0.], [0., 1., 0.]);
    let circle = placed(&c, iso);
    // At 60° round, 3 out from the axis and 4 above the plane.
    let (angle, out, up) = (PI / 3., 3., 4.);
    let p = Vector3::new(1. + out * angle.cos(), 2. + out * angle.sin(), 3. + up);
    let found = nearest(&circle, whole(&c), p);
    assert!(
        (found.distance - (1f64 + 16.).sqrt()).abs() <= ROUNDING,
        "{found:?}"
    );
    assert!((found.u - 2. * angle).abs() <= ROUNDING, "{found:?}");
    // Over a quarter turn only, a point at 180° is nearest the quarter's end.
    let found = nearest(&circle, (0., FRAC_PI_2 * 2.), Vector3::new(-2., 2., 3.));
    let end = Vector3::new(1., 4., 3.);
    assert!(
        (found.distance - end.distance(Vector3::new(-2., 2., 3.))).abs() <= ROUNDING,
        "{found:?}"
    );
}

#[test]
fn a_point_s_nearest_on_conics_nurbs_polylines_and_helices_matches_dense_sampling() {
    let (e, eiso) = (
        Curve::Ellipse(Ellipse::new(3., 1., 0.4, 5.).expect("an arc")),
        Isometry2::new(Vector2::new(1., -1.), 0.3),
    );
    let n = nurbs2(&[[0., 0.], [1., 3.], [3., -2.], [4., 1.]]);
    let poly = Curve::Polyline(
        Polyline::new(vec![
            Point2::new(0., 0.),
            Point2::new(2., 1.),
            Point2::new(3., -1.),
            Point2::new(5., 0.),
        ])
        .expect("a polyline"),
    );
    let points = [
        Vector2::new(0.5, 0.5),
        Vector2::new(2., 2.),
        Vector2::new(-1., 3.),
        Vector2::new(4., -2.),
        Vector2::new(1.5, 0.2),
    ];
    let spiral = flat_spiral();
    let curves: [(&Curve<Vector2>, Isometry2); 4] = [
        (&e, eiso),
        (&n, Isometry2::IDENTITY),
        (&poly, Isometry2::IDENTITY),
        (&spiral, Isometry2::IDENTITY),
    ];
    for (curve, iso) in curves {
        let track = placed(curve, iso);
        for p in points {
            let found = nearest(&track, whole(curve), p);
            let brute = brute_nearest(&track, whole(curve), p);
            assert!(
                found.distance <= brute + ONE_EVALUATION,
                "{curve:?} {p:?}: {found:?} past {brute}"
            );
            assert!(
                (found.distance - brute).abs() <= SEARCHED,
                "{curve:?} {p:?}: {found:?}"
            );
            assert!((track.at(found.u).distance(p) - found.distance).abs() <= ONE_EVALUATION);
        }
    }
    // A helix of three turns about z, radius 2, rising 1 a turn.
    let helix = Curve::Sinusoid(
        Sinusoid::new(
            Vector3::new(0., 0., 1. / (TAU * 2.)),
            Vector3::new(2., 0., 0.),
            Vector3::new(0., 2., 0.),
            0.5,
            3. * TAU * 2.,
        )
        .expect("a helix"),
    );
    let track = placed(&helix, Isometry3::IDENTITY);
    for p in [
        Vector3::new(3., 1., 0.7),
        Vector3::new(0., 0., 1.5),
        Vector3::new(-1., 4., 2.9),
    ] {
        let found = nearest(&track, whole(&helix), p);
        let brute = brute_nearest(&track, whole(&helix), p);
        assert!(
            (found.distance - brute).abs() <= SEARCHED,
            "{p:?}: {found:?} against {brute}"
        );
    }
    // A conical helix of three turns about z, from radius 2 to 0.5, rising 0.7 a turn; its
    // projection finds the point searching does.
    let conical = Curve::Spiral(Spiral::helix(2., 0.5, 0.7, 3.).expect("the radii differ"));
    let track = placed(&conical, Isometry3::IDENTITY);
    for p in [
        Vector3::new(3., 1., 0.7),
        Vector3::new(0., 0., 1.5),
        Vector3::new(-1., 1., 1.9),
    ] {
        let found = nearest(&track, whole(&conical), p);
        let brute = brute_nearest(&track, whole(&conical), p);
        assert!(
            (found.distance - brute).abs() <= SEARCHED,
            "{p:?}: {found:?} against {brute}"
        );
        let projected = conical.project(&p, None).expect("the curve projects");
        let distance = conical.point(projected).distance(p);
        assert!(
            (distance - brute).abs() <= SEARCHED,
            "{p:?}: {projected:?} at {distance} against {brute}"
        );
    }
}

#[test]
fn a_point_on_a_curve_within_epsilon_is_on_it_and_one_further_off_is_not() {
    let (c, iso) = circle2([0., 0.], 1., 0., TAU);
    let circle = placed(&c, iso);
    let p = Vector2::new(0.6, 0.8);
    assert!(on(&circle, whole(&c), p * (1. + 1e-10), EPSILON).is_some());
    assert!(on(&circle, whole(&c), p * (1. + 1e-6), EPSILON).is_none());
}

#[test]
fn searching_a_conic_s_pieces_finds_the_nearest_point_its_closed_form_does() {
    let (c, iso) = circle2([1., 1.], 2., 0.3, 4.);
    let e = Curve::Ellipse(Ellipse::new(3., 1., 0.4, 5.).expect("an arc"));
    for (curve, iso) in [(&c, iso), (&e, Isometry2::new(Vector2::new(1., -1.), 0.3))] {
        for p in [
            Vector2::new(0.5, 0.5),
            Vector2::new(5., 2.),
            Vector2::new(-2., -3.),
        ] {
            let exact = nearest(&placed(curve, iso), whole(curve), p);
            let searched = nearest(&Searched(placed(curve, iso)), whole(curve), p);
            assert!(
                (exact.distance - searched.distance).abs() <= ROUNDING,
                "{curve:?} {p:?}"
            );
        }
    }
}

// Two curves' nearest points.

#[test]
fn skew_lines_come_nearest_where_their_common_normal_meets_them() {
    let (a, ia) = line3([-5., 0., 0.], [5., 0., 0.]);
    let (b, ib) = line3([0., -5., 2.], [0., 5., 2.]);
    let found = closest(
        &placed(&a, ia),
        whole(&a),
        &placed(&b, ib),
        whole(&b),
        EPSILON,
    );
    assert!((found.distance - 2.).abs() <= ROUNDING, "{found:?}");
    assert!((found.a - 5.).abs() <= ROUNDING && (found.b - 5.).abs() <= ROUNDING);
}

#[test]
fn a_circle_and_a_line_beside_it_come_as_near_as_the_line_is_to_the_circle() {
    let (c, ic) = circle3([0., 0., 0.], 2., [1., 0., 0.], [0., 1., 0.]);
    let (l, il) = line3([5., -3., -1.], [5., 3., 1.]);
    let found = closest(
        &placed(&c, ic),
        whole(&c),
        &placed(&l, il),
        whole(&l),
        EPSILON,
    );
    assert!((found.distance - 3.).abs() <= ROUNDING, "{found:?}");
}

#[test]
fn a_nurbs_and_a_circle_come_as_near_as_dense_sampling_finds() {
    let n = nurbs2(&[[0., 3.], [2., 5.], [4., 2.], [6., 4.]]);
    let (c, ic) = circle2([3., 0.], 1.5, 0., TAU);
    let (a, b) = (placed(&n, Isometry2::IDENTITY), placed(&c, ic));
    let found = closest(&a, whole(&n), &b, whole(&c), EPSILON);
    // Along the NURBS, its distance to the circle, by the circle's closed form: least of the
    // samples, refined by ternary search between its neighbours.
    let gap = |u: f64| nearest(&b, whole(&c), a.at(u)).distance;
    let at = |k: usize| n.span() * k as f64 / BRUTE as f64;
    let k = (0..=BRUTE)
        .min_by(|&x, &y| gap(at(x)).total_cmp(&gap(at(y))))
        .expect("samples");
    let (mut x, mut y) = (at(k.saturating_sub(1)), at((k + 1).min(BRUTE)));
    for _ in 0..200 {
        let (m1, m2) = (x + (y - x) / 3., y - (y - x) / 3.);
        match gap(m1) < gap(m2) {
            true => y = m2,
            false => x = m1,
        }
    }
    let brute = gap((x + y) / 2.);
    assert!(found.distance <= brute + ROUNDING, "{found:?} past {brute}");
    assert!(
        (found.distance - brute).abs() <= PAIR_SAMPLED,
        "{found:?} against {brute}"
    );
}

// Where two curves meet.

#[test]
fn lines_cross_once_miss_when_parallel_and_overlap_when_along_each_other() {
    let (a, ia) = line2([0., 0.], [4., 4.]);
    let (b, ib) = line2([0., 4.], [4., 0.]);
    let met = intersections(
        &placed(&a, ia),
        whole(&a),
        &placed(&b, ib),
        whole(&b),
        EPSILON,
    );
    assert!(
        same_points(&points(&met), &[Vector2::new(2., 2.)]),
        "{met:?}"
    );
    let (c, ic) = line2([0., 1.], [4., 5.]);
    let met = intersections(
        &placed(&a, ia),
        whole(&a),
        &placed(&c, ic),
        whole(&c),
        EPSILON,
    );
    assert!(met.is_empty(), "{met:?}");
    let (d, id) = line2([2., 2.], [6., 6.]);
    let met = intersections(
        &placed(&a, ia),
        whole(&a),
        &placed(&d, id),
        whole(&d),
        EPSILON,
    );
    match met.as_slice() {
        [Meet::Overlap { a: ra, b: rb }] => {
            let half = 8f64.sqrt();
            assert!((ra.0 - half).abs() <= ROUNDING && (ra.1 - 2. * half).abs() <= ROUNDING);
            assert!(
                rb.0.abs() <= ROUNDING && (rb.1 - half).abs() <= ROUNDING,
                "{met:?}"
            );
        }
        _ => panic!("{met:?}"),
    }
}

#[test]
fn a_line_crosses_a_circle_twice_touches_it_once_or_misses_it() {
    let (c, ic) = circle2([0., 0.], 2., 0., TAU);
    let circle = placed(&c, ic);
    let cases = [
        (
            line2([-3., 1.], [3., 1.]),
            vec![
                Vector2::new(-3f64.sqrt(), 1.),
                Vector2::new(3f64.sqrt(), 1.),
            ],
            false,
        ),
        (line2([-3., 2.], [3., 2.]), vec![Vector2::new(0., 2.)], true),
        (line2([-3., 2.5], [3., 2.5]), vec![], false),
    ];
    for ((l, il), expected, touching) in cases {
        let met = intersections(&circle, whole(&c), &placed(&l, il), whole(&l), EPSILON);
        assert!(same_points(&points(&met), &expected), "{met:?}");
        for m in &met {
            if let Meet::Point { touching: t, .. } = m {
                assert_eq!(*t, touching, "{met:?}");
            }
        }
    }
}

#[test]
fn circles_cross_twice_touch_once_and_overlap_where_they_are_one() {
    let (a, ia) = circle2([0., 0.], 2., 0., TAU);
    let (b, ib) = circle2([3., 0.], 2., 0., TAU);
    let met = intersections(
        &placed(&a, ia),
        whole(&a),
        &placed(&b, ib),
        whole(&b),
        EPSILON,
    );
    let h = (4f64 - 2.25).sqrt();
    let expected = [Vector2::new(1.5, h), Vector2::new(1.5, -h)];
    assert!(same_points(&points(&met), &expected), "{met:?}");
    let (t, it) = circle2([4., 0.], 2., 0., TAU);
    let met = intersections(
        &placed(&a, ia),
        whole(&a),
        &placed(&t, it),
        whole(&t),
        EPSILON,
    );
    assert!(
        same_points(&points(&met), &[Vector2::new(2., 0.)]),
        "{met:?}"
    );
    // An arc of the first circle from 30° to 150°: they are one over that.
    let (arc, iarc) = circle2([0., 0.], 2., PI / 6., 2. * PI / 3.);
    let met = intersections(
        &placed(&a, ia),
        whole(&a),
        &placed(&arc, iarc),
        whole(&arc),
        EPSILON,
    );
    match met.as_slice() {
        [Meet::Overlap { a: ra, .. }] => {
            assert!(
                (ra.0 - 2. * PI / 6.).abs() <= SEARCHED
                    && (ra.1 - 2. * 5. * PI / 6.).abs() <= SEARCHED
            );
        }
        _ => panic!("{met:?}"),
    }
}

/// Asserts that `met` has a point and that each of its points is within [`ROUNDING`] of `touch`.
fn met_at_touch(met: &[Meet<Vector2>], touch: Vector2) {
    let found = points(met);
    assert!(!found.is_empty(), "{met:?}");
    for p in found {
        assert!(p.distance(touch) <= ROUNDING, "{p:?} against {touch:?}");
    }
}

#[test]
fn a_circle_touching_another_inside_and_a_line_touching_it_meet_it_at_the_touch_point() {
    let c = Vector2::new(2.48, 2.);
    let (a, ia) = circle2([c.x, c.y], 9., 0., TAU);
    let o = Vector2::new(-5., 0.);
    let reach = 9. + (c - o).length();
    let (b, ib) = circle2([o.x, o.y], reach, 0.1, PI);
    let met = intersections(
        &placed(&a, ia),
        whole(&a),
        &placed(&b, ib),
        whole(&b),
        EPSILON,
    );
    met_at_touch(&met, o + (c - o).normalize() * reach);
    let angle = 0.7_f64;
    let touch = c + Vector2::new(angle.cos(), angle.sin()) * 9.;
    let along = Vector2::new(-angle.sin(), angle.cos()) * 3.;
    let (l, il) = line2((touch - along).into(), (touch + along).into());
    let met = intersections(
        &placed(&a, ia),
        whole(&a),
        &placed(&l, il),
        whole(&l),
        EPSILON,
    );
    met_at_touch(&met, touch);
}

#[test]
fn a_line_starting_where_it_touches_a_circle_meets_it_there_near_and_far_from_the_origin() {
    for shift in [0., 1e6] {
        let c = Vector2::new(2.48 + shift, 2. - shift);
        let (a, ia) = circle2([c.x, c.y], 9., 0., TAU);
        for angle in [0.3_f64, 0.7, 1.1, 2.] {
            let touch = c + Vector2::new(angle.cos(), angle.sin()) * 9.;
            let along = Vector2::new(-angle.sin(), angle.cos()) * 6.;
            for (from, to) in [(touch, touch + along), (touch - along, touch)] {
                let (l, il) = line2(from.into(), to.into());
                let met = intersections(
                    &placed(&a, ia),
                    whole(&a),
                    &placed(&l, il),
                    whole(&l),
                    EPSILON,
                );
                met_at_touch(&met, touch);
            }
            // A circle inside touching it there, near and far from the origin.
            let inner = touch - (touch - c).normalize() * 4.;
            let (b, ib) = circle2([inner.x, inner.y], 4., 0., TAU);
            let met = intersections(
                &placed(&a, ia),
                whole(&a),
                &placed(&b, ib),
                whole(&b),
                EPSILON,
            );
            met_at_touch(&met, touch);
        }
    }
}

#[test]
fn an_ellipse_and_its_turn_by_a_right_angle_cross_four_times() {
    let (ra, rb) = (3., 1.);
    let e = Curve::Ellipse(Ellipse::full(ra, rb).expect("an ellipse"));
    let f = Curve::Ellipse(Ellipse::full(rb, ra).expect("an ellipse"));
    let (a, b) = (
        placed(&e, Isometry2::IDENTITY),
        placed(&f, Isometry2::IDENTITY),
    );
    let met = intersections(&a, whole(&e), &b, whole(&f), EPSILON);
    let k = ra * rb / (ra * ra + rb * rb).sqrt();
    let expected = [[k, k], [-k, k], [-k, -k], [k, -k]].map(|p| Vector2::new(p[0], p[1]));
    assert!(same_points(&points(&met), &expected), "{met:?}");
}

#[test]
fn in_space_a_line_through_a_circle_and_two_circles_at_right_angles_meet_where_expected() {
    let (c, ic) = circle3([0., 0., 0.], 1., [1., 0., 0.], [0., 1., 0.]);
    let circle = placed(&c, ic);
    let (l, il) = line3([1., 0., -1.], [1., 0., 1.]);
    let met = intersections(&circle, whole(&c), &placed(&l, il), whole(&l), EPSILON);
    assert!(
        same_points(&points(&met), &[Vector3::new(1., 0., 0.)]),
        "{met:?}"
    );
    let (d, id) = circle3([0., 0., 0.], 1., [1., 0., 0.], [0., 0., 1.]);
    let met = intersections(&circle, whole(&c), &placed(&d, id), whole(&d), EPSILON);
    let expected = [Vector3::new(1., 0., 0.), Vector3::new(-1., 0., 0.)];
    assert!(same_points(&points(&met), &expected), "{met:?}");
    // Coplanar circles on a tilted plane.
    let (x, y) = ([1., 0., 1.], [0., 1., 0.]);
    let (p, ip) = circle3([0., 0., 0.], 2., x, y);
    let shift = Vector3::new(3., 0., 3.).normalize() * 3.;
    let (q, iq) = circle3([shift.x, shift.y, shift.z], 2., x, y);
    let met = intersections(
        &placed(&p, ip),
        whole(&p),
        &placed(&q, iq),
        whole(&q),
        EPSILON,
    );
    assert_eq!(points(&met).len(), 2, "{met:?}");
    for m in points(&met) {
        assert!(
            (m.length() - 2.).abs() <= ROUNDING && ((m - shift).length() - 2.).abs() <= ROUNDING
        );
    }
}

#[test]
fn a_circle_passing_near_where_another_touches_its_plane_meets_it_where_it_crosses_the_others_plane()
 {
    // A circle of radius 5 in the plane y = 0 touches the plane z = 0 at (18, 0, 0), and a circle
    // of radius r = 18 - gap about the origin in z = 0 crosses y = 0 at (r, 0, 0), gap from where
    // the first touches: there it is √(gap² + 25) - 5, about gap² / 10, from the first, within
    // epsilon, at a right angle. The first meets z = 0 only where it touches it, gap away.
    let gap = 7e-4;
    // Each starts away from where they meet, which the ends would find.
    let (a, ia) = circle3([0., 0., 0.], 18. - gap, [0., 1., 0.], [-1., 0., 0.]);
    let (b, ib) = circle3([18., 0., -5.], 5., [0., 0., -1.], [1., 0., 0.]);
    let near = (gap * gap + 25.).sqrt() - 5.;
    let epsilon = 1e-6;
    assert!(near < epsilon);
    let met = intersections(
        &placed(&a, ia),
        whole(&a),
        &placed(&b, ib),
        whole(&b),
        epsilon,
    );
    let [
        Meet::Point {
            point,
            distance,
            touching,
            ..
        },
    ] = met[..]
    else {
        panic!("{met:?}");
    };
    assert!(
        (point - Vector3::new(18. - gap, 0., 0.)).length() <= ROUNDING,
        "{met:?}"
    );
    assert!((distance - near).abs() <= ROUNDING, "{met:?}");
    assert!(!touching);
}

#[test]
fn a_meeting_outside_either_range_is_not_one() {
    let (c, ic) = circle2([0., 0.], 2., 0., PI);
    let (l, il) = line2([-3., -1.], [3., -1.]);
    let met = intersections(
        &placed(&c, ic),
        whole(&c),
        &placed(&l, il),
        whole(&l),
        EPSILON,
    );
    assert!(met.is_empty(), "{met:?}");
}

#[test]
fn searching_pieces_finds_where_lines_and_conics_meet_as_their_closed_forms_do() {
    let (c, ic) = circle2([0., 0.], 2., 0., TAU);
    let (d, id) = circle2([3., 0.], 2., 0., TAU);
    let (l, il) = line2([-3., 1.], [3., 1.]);
    let (t, it) = line2([-3., 2.], [3., 2.]);
    let e = Curve::Ellipse(Ellipse::full(3., 1.).expect("an ellipse"));
    let f = Curve::Ellipse(Ellipse::full(1., 3.).expect("an ellipse"));
    let id2 = Isometry2::IDENTITY;
    let pairs: [(Placed2<'_>, Placed2<'_>); 4] = [
        ((&c, ic), (&d, id)),
        ((&c, ic), (&l, il)),
        ((&c, ic), (&t, it)),
        ((&e, id2), (&f, id2)),
    ];
    for ((a, ia), (b, ib)) in pairs {
        let exact = intersections(&placed(a, ia), whole(a), &placed(b, ib), whole(b), EPSILON);
        let searched = intersections(
            &Searched(placed(a, ia)),
            whole(a),
            &Searched(placed(b, ib)),
            whole(b),
            EPSILON,
        );
        assert!(
            same_points(&points(&searched), &points(&exact)),
            "{exact:?}\n{searched:?}"
        );
    }
}

#[test]
fn a_parabola_as_a_nurbs_crosses_a_line_and_another_parabola_and_touches_its_tangent() {
    // y = x² and y = ½ - x² from x = -1 to 1.
    let p = nurbs2(&[[-1., 1.], [0., -1.], [1., 1.]]);
    let q = nurbs2(&[[-1., -0.5], [0., 1.5], [1., -0.5]]);
    let (pa, qa) = (
        placed(&p, Isometry2::IDENTITY),
        placed(&q, Isometry2::IDENTITY),
    );
    let (l, il) = line2([-2., 0.25], [2., 0.25]);
    let met = intersections(&pa, whole(&p), &placed(&l, il), whole(&l), EPSILON);
    let expected = [Vector2::new(-0.5, 0.25), Vector2::new(0.5, 0.25)];
    assert!(same_points(&points(&met), &expected), "{met:?}");
    let met = intersections(&pa, whole(&p), &qa, whole(&q), EPSILON);
    assert!(same_points(&points(&met), &expected), "{met:?}");
    let (t, it) = line2([-2., 0.], [2., 0.]);
    let met = intersections(&pa, whole(&p), &placed(&t, it), whole(&t), EPSILON);
    match met.as_slice() {
        [
            Meet::Point {
                point, touching, ..
            },
        ] => {
            assert!(point.length() <= TOUCH_ALONG && *touching, "{met:?}");
        }
        _ => panic!("{met:?}"),
    }
}

#[test]
fn a_straight_nurbs_along_a_line_overlaps_it() {
    let n = nurbs2(&[[1., 1.], [2., 2.], [3., 3.]]);
    let (l, il) = line2([0., 0.], [4., 4.]);
    let met = intersections(
        &placed(&n, Isometry2::IDENTITY),
        whole(&n),
        &placed(&l, il),
        whole(&l),
        EPSILON,
    );
    match met.as_slice() {
        [Meet::Overlap { a, b }] => {
            assert!(
                a.0.abs() <= ROUNDING && (a.1 - n.span()).abs() <= ROUNDING,
                "{met:?}"
            );
            let s = 2f64.sqrt();
            assert!(
                (b.0 - s).abs() <= SEARCHED && (b.1 - 3. * s).abs() <= SEARCHED,
                "{met:?}"
            );
        }
        _ => panic!("{met:?}"),
    }
}

#[test]
fn a_helix_meets_a_line_along_its_side_once_a_turn() {
    let helix = Curve::Sinusoid(
        Sinusoid::new(
            Vector3::new(0., 0., 1. / TAU),
            Vector3::new(1., 0., 0.),
            Vector3::new(0., 1., 0.),
            1.,
            3. * TAU,
        )
        .expect("a helix"),
    );
    let (l, il) = line3([1., 0., -0.5], [1., 0., 3.5]);
    let met = intersections(
        &placed(&helix, Isometry3::IDENTITY),
        whole(&helix),
        &placed(&l, il),
        whole(&l),
        EPSILON,
    );
    let expected = [0., 1., 2., 3.].map(|z| Vector3::new(1., 0., z));
    assert!(same_points(&points(&met), &expected), "{met:?}");
}

/// A conical helix meets the ruling of its cone through its start at the end of each turn, where
/// its radius has grown by a share of the whole growth equal to the share of the turns.
#[test]
fn a_conical_helix_meets_a_ruling_of_its_cone_once_a_turn() {
    const TURNS: f64 = 3.;
    let (start, end, pitch) = (1., 2.5, 1.);
    let spiral = Curve::Spiral(Spiral::helix(start, end, pitch, TURNS).expect("the radii differ"));
    let height = pitch * TURNS;
    let (l, il) = line3([start, 0., 0.], [end, 0., height]);
    let met = intersections(
        &placed(&spiral, Isometry3::IDENTITY),
        whole(&spiral),
        &placed(&l, il),
        whole(&l),
        EPSILON,
    );
    let expected = [0., 1., 2., 3.]
        .map(|turn| Vector3::new(start + (end - start) * turn / TURNS, 0., pitch * turn));
    assert!(same_points(&points(&met), &expected), "{met:?}");
}

/// Numbers from a fixed sequence, for cases that are many but the same on every run.
struct Numbers(u64);

impl Numbers {
    /// The next number, from `lo` up to `hi`.
    fn next(&mut self, lo: f64, hi: f64) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        lo + (hi - lo) * (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A line, an arc of a circle or an arc of an ellipse in the plane, from `n`.
fn any_curve2(n: &mut Numbers) -> (Curve<Vector2>, Isometry2) {
    let iso = Isometry2::new(
        Vector2::new(n.next(-2., 2.), n.next(-2., 2.)),
        n.next(0., TAU),
    );
    match (n.next(0., 3.)) as usize {
        0 => line2(
            [n.next(-4., 4.), n.next(-4., 4.)],
            [n.next(-4., 4.), n.next(-4., 4.)],
        ),
        1 => circle2(
            [n.next(-2., 2.), n.next(-2., 2.)],
            n.next(0.5, 3.),
            n.next(0., TAU),
            n.next(1., TAU),
        ),
        _ => {
            let (x, y) = (n.next(0.5, 3.), n.next(0.5, 3.));
            let arc = n.next(1., TAU) * (x + y) / 2.;
            let e = Ellipse::new(x, y, n.next(0., TAU), arc).expect("an arc");
            (Curve::Ellipse(e), iso)
        }
    }
}

#[test]
fn for_many_lines_and_conics_the_search_finds_the_meetings_the_closed_forms_do() {
    let mut n = Numbers(7);
    let mut met = 0;
    for case in 0..300 {
        let ((a, ia), (b, ib)) = (any_curve2(&mut n), any_curve2(&mut n));
        let exact = intersections(
            &placed(&a, ia),
            whole(&a),
            &placed(&b, ib),
            whole(&b),
            EPSILON,
        );
        let searched = intersections(
            &Searched(placed(&a, ia)),
            whole(&a),
            &Searched(placed(&b, ib)),
            whole(&b),
            EPSILON,
        );
        met += points(&exact).len();
        assert!(
            same_points(&points(&searched), &points(&exact)),
            "case {case}: {a:?} {ia:?} {b:?} {ib:?}\n{exact:?}\n{searched:?}"
        );
        for p in points(&exact) {
            assert!(
                on(&placed(&a, ia), whole(&a), p, ON_CURVE).is_some(),
                "case {case}"
            );
            assert!(
                on(&placed(&b, ib), whole(&b), p, ON_CURVE).is_some(),
                "case {case}"
            );
        }
    }
    // The cases are not all misses: these 300 meet 124 times.
    assert_eq!(met, 124);
}

#[test]
fn for_many_points_and_conics_the_nearest_point_is_the_one_dense_sampling_finds() {
    let mut n = Numbers(11);
    for case in 0..100 {
        let (c, ic) = any_curve2(&mut n);
        let p = Vector2::new(n.next(-5., 5.), n.next(-5., 5.));
        let track = placed(&c, ic);
        let exact = nearest(&track, whole(&c), p);
        let searched = nearest(&Searched(track), whole(&c), p);
        let brute = brute_nearest(&track, whole(&c), p);
        assert!(
            exact.distance <= brute + ONE_EVALUATION,
            "case {case}: {exact:?} past {brute}"
        );
        assert!(
            (exact.distance - brute).abs() <= SEARCHED,
            "case {case}: {exact:?} {brute}"
        );
        assert!(
            (searched.distance - exact.distance).abs() <= ROUNDING,
            "case {case}: {searched:?} {exact:?}"
        );
    }
}

#[test]
fn for_many_circles_in_space_through_a_point_of_another_both_ways_find_it() {
    let mut n = Numbers(13);
    let v = |n: &mut Numbers| Vector3::new(n.next(-1., 1.), n.next(-1., 1.), n.next(-1., 1.));
    for case in 0..200 {
        let (centre, r) = (v(&mut n), n.next(0.5, 2.));
        let (x, y) = (v(&mut n), v(&mut n));
        let (a, ia) = circle3(centre.into(), r, x.into(), y.into());
        // A point of the first, and a second circle in a plane through it, starting there.
        let p = placed(&a, ia).at(n.next(0., a.span()));
        let normal = v(&mut n).normalize();
        let across = normal.cross(v(&mut n)).normalize();
        let s = n.next(0.5, 2.);
        let (b, ib) = circle3(
            (p - across * s).into(),
            s,
            across.into(),
            normal.cross(across).into(),
        );
        let exact = intersections(
            &placed(&a, ia),
            whole(&a),
            &placed(&b, ib),
            whole(&b),
            SEARCHED,
        );
        let searched = intersections(
            &Searched(placed(&a, ia)),
            whole(&a),
            &Searched(placed(&b, ib)),
            whole(&b),
            SEARCHED,
        );
        assert!(
            points(&exact).iter().any(|q| q.distance(p) <= SEARCHED),
            "case {case}: {p:?} not in {exact:?}"
        );
        assert!(
            same_points(&points(&searched), &points(&exact)),
            "case {case}:\n{exact:?}\n{searched:?}"
        );
    }
}

#[test]
fn curves_that_share_an_end_meet_there_once() {
    let (a, ia) = line2([0., 0.], [2., 1.]);
    let (b, ib) = line2([2., 1.], [3., -2.]);
    let met = intersections(
        &placed(&a, ia),
        whole(&a),
        &placed(&b, ib),
        whole(&b),
        EPSILON,
    );
    assert!(
        same_points(&points(&met), &[Vector2::new(2., 1.)]),
        "{met:?}"
    );
    // Two halves of one circle meet at both their ends and are not one curve anywhere else.
    let (p, ip) = circle2([0., 0.], 1., 0., PI);
    let (q, iq) = circle2([0., 0.], 1., PI, PI);
    let met = intersections(
        &placed(&p, ip),
        whole(&p),
        &placed(&q, iq),
        whole(&q),
        EPSILON,
    );
    let expected = [Vector2::new(1., 0.), Vector2::new(-1., 0.)];
    assert!(same_points(&points(&met), &expected), "{met:?}");
    assert!(
        met.iter().all(|m| matches!(m, Meet::Point { .. })),
        "{met:?}"
    );
}

#[test]
fn a_point_far_above_a_curve_flat_in_the_middle_is_nearest_where_dense_sampling_finds() {
    // Flat enough to be one leaf, though the distance from far above it falls and rises more
    // than once along it.
    let curve = nurbs2(&[[0., 0.], [0.25, 0.], [0.5, 0.05], [0.75, 0.], [1., 0.]]);
    let track = placed(&curve, Isometry2::IDENTITY);
    for p in [[-0.1, 100.], [0.3, 40.], [1.2, -60.]].map(|[x, y]| Point2::new(x, y)) {
        let found = nearest(&track, whole(&curve), p);
        let brute = brute_nearest(&track, whole(&curve), p);
        assert!(
            (found.distance - brute).abs() <= ROUNDING,
            "{p}: {found:?}, not {brute}"
        );
    }
}

#[test]
fn lines_crossing_at_a_shallow_angle_meet_once() {
    // Less than the lines are apart over most of their length at the shallowest.
    const NARROW: f64 = 1e-12;
    let (a, ia) = line2([-1., 0.], [1., 0.]);
    for rise in [5e-7, 1e-9, 1e-11] {
        let (b, ib) = line2([-1., -rise], [1., rise]);
        let met = intersections(
            &placed(&a, ia),
            whole(&a),
            &placed(&b, ib),
            whole(&b),
            NARROW,
        );
        assert!(
            matches!(met.as_slice(), [Meet::Point { point, .. }] if point.length() <= ROUNDING),
            "{rise}: {met:?}"
        );
    }
}

#[test]
fn straight_polylines_crossing_at_a_shallow_angle_meet_once() {
    const NARROW: f64 = 1e-12;
    // Straight, with a corner each away from where they cross, so that their segments are searched.
    let polyline = |points: [[f64; 2]; 3]| {
        Curve::Polyline(
            Polyline::new(points.map(|[x, y]| Point2::new(x, y)).to_vec()).expect("a polyline"),
        )
    };
    let a = polyline([[-1., 0.], [0.3, 0.], [1., 0.]]);
    for rise in [1e-8, 1e-11] {
        let b = polyline([[-1., -rise], [-0.2, -0.2 * rise], [1., rise]]);
        let met = intersections(
            &placed(&a, Isometry2::IDENTITY),
            whole(&a),
            &placed(&b, Isometry2::IDENTITY),
            whole(&b),
            NARROW,
        );
        assert!(
            matches!(met.as_slice(), [Meet::Point { point, .. }] if point.length() <= ROUNDING),
            "{rise}: {met:?}"
        );
    }
}

#[test]
fn only_a_closed_curve_s_first_and_last_meetings_are_one() {
    let polyline = |points: &[[f64; 2]]| {
        Curve::Polyline(
            Polyline::new(points.iter().map(|&[x, y]| Point2::new(x, y)).collect())
                .expect("a polyline"),
        )
    };
    let met = |a: &Curve<Vector2>, b: &Curve<Vector2>| {
        intersections(
            &placed(a, Isometry2::IDENTITY),
            whole(a),
            &placed(b, Isometry2::IDENTITY),
            whole(b),
            EPSILON,
        )
    };
    // A square from its corner at the origin and back, crossed corner to corner.
    let square = polyline(&[[0., 0.], [1., 0.], [1., 1.], [0., 1.], [0., 0.]]);
    let diagonal = polyline(&[[-1., -1.], [2., 2.]]);
    let found = met(&square, &diagonal);
    let expected = [Vector2::new(0., 0.), Vector2::new(1., 1.)];
    assert!(same_points(&points(&found), &expected), "{found:?}");
    // An open curve that crosses itself where a line crosses it, and crosses the line once between.
    let crossing = polyline(&[[0., 0.], [2., 2.], [2., 0.], [0., 2.]]);
    let across = polyline(&[[-1., 1.], [3., 1.]]);
    let found = met(&crossing, &across);
    let on_a = found
        .iter()
        .map(|m| match *m {
            Meet::Point { a, .. } => Ok(a),
            Meet::Overlap { .. } => Err(m),
        })
        .collect::<Result<Vec<_>, _>>()
        .expect("the curves cross and do not overlap");
    let root2 = 2_f64.sqrt();
    let expected = [root2, 2. * root2 + 1., 3. * root2 + 2.];
    assert_eq!(on_a.len(), expected.len(), "{found:?}");
    assert!(
        on_a.iter()
            .zip(expected)
            .all(|(u, e)| (u - e).abs() <= SEARCHED),
        "{on_a:?}"
    );
}

#[test]
fn a_curve_meets_itself_where_it_crosses_and_not_where_it_runs_on_or_closes() {
    let polyline = |points: &[[f64; 2]]| {
        Curve::Polyline(
            Polyline::new(points.iter().map(|&[x, y]| Point2::new(x, y)).collect())
                .expect("a polyline"),
        )
    };
    let met = |curve: &Curve<Vector2>, iso: Isometry2| {
        let range = whole(curve);
        self_intersections(&placed(curve, iso), range, EPSILON)
    };
    // A closed square, and a whole circle, meet themselves only where they close.
    let square = polyline(&[[0., 0.], [1., 0.], [1., 1.], [0., 1.], [0., 0.]]);
    assert_eq!(met(&square, Isometry2::IDENTITY), Vec::new());
    let (circle, iso) = circle2([1., 2.], 3., 0.5, TAU);
    assert_eq!(met(&circle, iso), Vec::new());
    // A closed loop whose first and third sides cross, on the line y = x.
    let crossing = polyline(&[[0., 0.], [3., 3.], [0., 3.], [2., 0.], [0., 0.]]);
    let found = met(&crossing, Isometry2::IDENTITY);
    assert!(
        same_points(&points(&found), &[Vector2::new(1.2, 1.2)]),
        "{found:?}"
    );
    // A cubic Bézier crossing itself in one span: x(t) = 16t³ - 24t² + 9t is the same at t and
    // 1 - t where t (1 - t) = 1/16, at x = 8 t (1 - t) and y = 6 t (1 - t).
    let looped = nurbs2(&[[0., 0.], [3., 2.], [-2., 2.], [1., 0.]]);
    let found = met(&looped, Isometry2::IDENTITY);
    assert!(
        same_points(&points(&found), &[Vector2::new(0.5, 0.375)]),
        "{found:?}"
    );
}

#[test]
fn whole_closed_curves_that_start_at_different_points_overlap_the_same_way_between_the_same_points()
{
    // A square from its corner `from`, round and back to it.
    let square = |from: usize| {
        let corners = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        let points = (0..=4)
            .map(|k| {
                let [x, y] = corners[(from + k) % 4];
                Point2::new(x, y)
            })
            .collect();
        (
            Curve::Polyline(Polyline::new(points).expect("a polyline")),
            Isometry2::IDENTITY,
        )
    };
    let cases = [
        (
            circle2([0., 0.], 1., 0., TAU),
            circle2([0., 0.], 1., PI, TAU),
        ),
        (
            circle2([2., -1.], 3., 0.5, TAU),
            circle2([2., -1.], 3., 2., TAU),
        ),
        (square(0), square(2)),
    ];
    for ((a, ia), (b, ib)) in &cases {
        let (ta, tb) = (placed(a, *ia), placed(b, *ib));
        let met = intersections(&ta, whole(a), &tb, whole(b), EPSILON);
        let mut covered = 0.;
        for m in &met {
            let Meet::Overlap {
                a: (a0, a1),
                b: (b0, b1),
            } = *m
            else {
                panic!("only overlaps: {met:?}");
            };
            assert!((a1 - a0 - (b1 - b0)).abs() <= ROUNDING, "{met:?}");
            assert!(
                ta.at(a0).distance(tb.at(b0)) <= EPSILON
                    && ta.at(a1).distance(tb.at(b1)) <= EPSILON,
                "{met:?}"
            );
            covered += a1 - a0;
        }
        assert!((covered - a.span()).abs() <= ROUNDING, "{met:?}");
    }
}

#[test]
fn a_full_circle_against_itself_is_one_overlap() {
    for (c, iso) in [
        circle2([0., 0.], 1., 0., TAU),
        circle2([2., -1.], 3., 1., TAU),
    ] {
        let track = placed(&c, iso);
        let met = intersections(&track, whole(&c), &track, whole(&c), EPSILON);
        assert!(
            matches!(
                met.as_slice(),
                [Meet::Overlap { a: (0., ha), b: (0., hb) }] if *ha == c.span() && *hb == c.span()
            ),
            "{met:?}"
        );
    }
}

#[test]
fn a_pcurve_raised_onto_an_analytic_surface_is_in_closed_form_where_it_is_a_line_or_circle() {
    use golf_core::geometry::Cone;
    use golf_core::geometry::Cylinder;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Plane;
    use golf_core::geometry::Sphere;
    use golf_core::geometry::Surface;
    use golf_core::geometry::Torus;
    use golf_core::geometry::meet::Raised;
    let placed_at = Isometry3::from_parts(
        Vector3::new(1., -2., 3.),
        golf_spaces::Rotation3::from_axis_angle(Vector3::new(0.6, 0., 0.8), 0.9),
    );
    let placed_at = golf_spaces::Rigid::new(placed_at).expect("finite placement");
    let plane = Placed::new(Surface::Plane(Plane), placed_at);
    let cylinder = Placed::new(
        Surface::Cylinder(Cylinder::new(2.).expect("the radius is positive")),
        placed_at,
    );
    let cone = Placed::new(
        Surface::Cone(Cone::new(2., 0.3).expect("a cone")),
        placed_at,
    );
    let sphere = Placed::new(
        Surface::Sphere(Sphere::new(2.).expect("the radius is positive")),
        placed_at,
    );
    let torus = Placed::new(
        Surface::Torus(Torus::new(3., 1.5).expect("a ring torus")),
        placed_at,
    );
    let pcurve = |(curve, isometry): (Curve<Vector2>, Isometry2)| {
        Pcurve::new(
            curve,
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        )
    };
    let cases = [
        (&plane, pcurve(line2([0.5, 1.], [3., -2.])), true),
        (&plane, pcurve(circle2([1., 1.], 2., 0.3, 4.)), true),
        // Along the cylinder's axis, round it either way, and across both, which is a helix.
        (&cylinder, pcurve(line2([1., -1.], [1., 4.])), true),
        (&cylinder, pcurve(line2([0.5, 2.], [6., 2.])), true),
        (&cylinder, pcurve(line2([6., 2.], [0.5, 2.])), true),
        (&cylinder, pcurve(line2([0., 0.], [3., 3.])), false),
        // Round the axis and along a line of the cone; round the axis and round the sphere's
        // centre; round the axis and round the torus's tube; and across each, which is neither.
        (&cone, pcurve(line2([0.5, 1.], [5., 1.])), true),
        (&cone, pcurve(line2([1., -1.], [1., 3.])), true),
        (&cone, pcurve(line2([0., 0.], [2., 2.])), false),
        (&sphere, pcurve(line2([4., -1.], [0.5, -1.])), true),
        (&sphere, pcurve(line2([1., 2.5], [1., -2.])), true),
        (&sphere, pcurve(line2([0., 0.], [2., 2.])), false),
        (&torus, pcurve(line2([0.5, 1.], [7., 1.])), true),
        (&torus, pcurve(line2([1., -1.], [1., 5.])), true),
        (&torus, pcurve(line2([0., 0.], [2., 2.])), false),
    ];
    let h = 1e-6;
    for (surface, pcurve, closed_form) in &cases {
        let raised = Raised { surface, pcurve };
        let span = pcurve.span();
        for k in 0..=8 {
            let u = span * k as f64 / 8.;
            let differenced = (raised.at(u + h) - raised.at(u - h)) / (2. * h);
            assert!(
                (raised.along(u) - differenced).length() <= 1e-7,
                "{pcurve:?} at {u}"
            );
            match raised.sinusoid() {
                Some((s, isometry)) => {
                    let at = isometry * s.point(golf_core::geometry::Umm(u));
                    assert!(at.distance(raised.at(u)) <= ROUNDING, "{pcurve:?} at {u}");
                }
                None => assert!(!closed_form, "{pcurve:?}"),
            }
        }
        assert_eq!(raised.sinusoid().is_some(), *closed_form, "{pcurve:?}");
    }
}

#[test]
fn a_kept_range_of_a_helix_answers_as_dense_sampling_does() {
    let helix = Curve::Sinusoid(Sinusoid::helix(2., 1., 3.).expect("a helix"));
    let track = placed(&helix, Isometry3::IDENTITY);
    let range = (0.5, helix.span() - 0.5);
    let kept = Ranged::new(&track, range);
    let axis = Curve::Line(Line::new(1.).expect("a line"));
    let across = Isometry3::from_parts(
        Vector3::new(0., -4., 0.25),
        golf_spaces::Rotation3::from_rotation_z(FRAC_PI_2),
    );
    let line = placed(&axis, across);
    let line_range = (0., 8.);
    for p in [
        Point3::new(3., 0., 0.4),
        Point3::new(-1., 2., 1.7),
        Point3::new(0., 0., 5.),
    ] {
        let sampled = brute_nearest(&track, range, p);
        let found = kept.nearest(p);
        assert!(
            (found.distance - sampled).abs() <= SEARCHED,
            "{p}: {found:?} against {sampled}"
        );
        assert!(
            found.point.distance(track.at(found.u)) <= ROUNDING,
            "{found:?}"
        );
        // The curve comes within any distance its nearest point does.
        for distance in [sampled + SEARCHED, sampled + 1.] {
            assert!(kept.comes_within(p, distance), "{p}: {distance}");
        }
    }
    // The line along y at x = 0 and z = 0.25 meets the helix where it has turned a quarter turn.
    let found = kept.intersections(&Ranged::new(&line, line_range), EPSILON);
    assert!(
        same_points(&points(&found), &[Vector3::new(0., 2., 0.25)]),
        "{found:?}"
    );
}

#[test]
fn a_circle_is_near_a_point_by_its_nearest_point_not_its_leaves_boxes() {
    // A quarter of the unit circle; the point is outside it, nearest it at its own angle.
    let arc = Curve::Circle(Circle::new(1., FRAC_PI_2).expect("an arc"));
    let track = placed(&arc, Isometry2::IDENTITY);
    let p = Point2::new(2., 0.5);
    /// How far short of the curve's distance from a point a distance is that the curve does not
    /// come within, though the boxes of its leaves do.
    const SHORT: f64 = 1e-6;
    let distance = p.length() - 1.;
    let near = |d: f64| golf_core::geometry::meet::near(&track, (0., FRAC_PI_2), p, d);
    assert!(near(distance + ROUNDING));
    assert!(!near(distance - SHORT));
    // Past the end of the range the nearest point is the end.
    let past = Point2::new(-0.5, 2.);
    let to_end = past.distance(Point2::new(0., 1.));
    assert!(!golf_core::geometry::meet::near(
        &track,
        (0., FRAC_PI_2),
        past,
        to_end - SHORT
    ));
}

/// A closed quadratic in the plane over 0 to 4, its first two control points repeated at its end.
fn closed_nurbs2() -> Curve<Vector2> {
    let points = [(1., 0.), (0., 2.), (-1., 1.), (-1., -1.)].map(|(x, y)| Point2::new(x, y));
    let n = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new((0..9).map(f64::from).collect(), 2, true)
            .expect("knots in order"),
        points.iter().chain(&points[..2]).copied().collect(),
        None,
    )
    .expect("six points for the knots");
    Curve::Nurbs(NurbsCurve::new(n).expect("a valid curve"))
}

#[test]
fn a_range_past_a_closed_nurbs_s_turn_answers_as_its_pieces_in_the_span_do() {
    let curve = closed_nurbs2();
    let period = curve.period().expect("the curve is closed");
    let track = placed(&curve, Isometry2::new(Vector2::new(2., -1.), 0.6));
    // Each range, and the pieces of the span it covers, in order along it.
    let cases = [
        (
            (0.5 * period, 1.5 * period),
            [(0.5 * period, period), (0., 0.5 * period)],
        ),
        (
            (-0.2 * period, 0.3 * period),
            [(0.8 * period, period), (0., 0.3 * period)],
        ),
    ];
    let near_points =
        [(0., 0.), (3., 1.), (-2., 4.), (1.5, -0.5), (2.5, -1.)].map(|(x, y)| Vector2::new(x, y));
    for (range, pieces) in cases {
        let kept = Ranged::new(&track, range);
        let parts = pieces.map(|piece| Ranged::new(&track, piece));
        let leaves = kept.leaves();
        assert_eq!(
            (leaves[0].domain.0, leaves[leaves.len() - 1].domain.1),
            range
        );
        assert!(
            leaves.windows(2).all(|w| w[0].domain.1 == w[1].domain.0),
            "{leaves:?}"
        );
        for leaf in leaves {
            for (end, u) in leaf.ends.into_iter().zip([leaf.domain.0, leaf.domain.1]) {
                assert!(end.distance(track.at(u)) <= ROUNDING, "{leaf:?} at {u}");
            }
        }
        assert_eq!(
            leaves.len(),
            parts.iter().map(|part| part.leaves().len()).sum::<usize>()
        );
        for p in near_points {
            let found = kept.nearest(p);
            let in_pieces = parts
                .iter()
                .map(|part| part.nearest(p).distance)
                .fold(f64::INFINITY, f64::min);
            assert!(
                (found.distance - in_pieces).abs() <= ONE_EVALUATION,
                "{p}: {found:?} against {in_pieces}"
            );
            let sampled = brute_nearest(&track, range, p);
            assert!(
                (found.distance - sampled).abs() <= SEARCHED,
                "{p}: {found:?} against {sampled}"
            );
            assert!(
                found.point.distance(track.at(found.u)) <= ROUNDING,
                "{found:?}"
            );
            for distance in [0.1, 0.5, 1., found.distance + SEARCHED] {
                assert_eq!(
                    kept.comes_within(p, distance),
                    parts.iter().any(|part| part.comes_within(p, distance)),
                    "{p}: {distance}"
                );
            }
        }
        // A line through two points of the curve inside the range, which crosses it there.
        let (lo, hi) = range;
        let [x, y] = [0.2, 0.8].map(|share| track.at(lo + (hi - lo) * share));
        let past = (y - x) * 0.5;
        let (line_curve, line_iso) = line2((x - past).into(), (y + past).into());
        let line = placed(&line_curve, line_iso);
        let across = Ranged::new(&line, whole(&line_curve));
        let met = points(&kept.intersections(&across, EPSILON));
        let in_pieces = parts
            .iter()
            .flat_map(|part| points(&part.intersections(&across, EPSILON)))
            .collect::<Vec<_>>();
        assert!(
            [x, y]
                .iter()
                .all(|p| met.iter().any(|m| m.distance(*p) <= SEARCHED)),
            "{met:?}"
        );
        assert!(
            same_points(&met, &in_pieces),
            "{met:?} against {in_pieces:?}"
        );
        for m in &met {
            assert!(
                brute_nearest(&track, range, *m) <= ON_CURVE,
                "{m} is off the curve"
            );
        }
    }
}

#[test]
fn leaves_a_range_cuts_end_at_the_curve_s_points_and_hold_it() {
    let placement = Isometry2::new(Vector2::new(3., -1.), 0.4);
    for curve in [
        nurbs2(&[[0., 0.], [1., 3.], [3., -2.], [4., 1.]]),
        rational_quarter_circle(),
        parabola(),
        polyline2(&[[0., 0.], [2., 1.], [3., -1.], [3., 2.]]),
        flat_spiral(),
    ] {
        let track = placed(&curve, placement);
        let span = curve.span();
        for range in [(0.13 * span, 0.71 * span), (0.4 * span, 0.41 * span)] {
            let leaves = Ranged::new(&track, range).leaves().to_vec();
            let first = leaves.first().expect("a range has a leaf");
            let last = leaves.last().expect("a range has a leaf");
            assert_eq!((first.domain.0, last.domain.1), range, "{curve:?}");
            // The ends are the curve's own points, not points of the chords the range cuts.
            assert_eq!(first.ends[0], track.at(range.0), "{curve:?}");
            assert_eq!(last.ends[1], track.at(range.1), "{curve:?}");
            for leaf in &leaves {
                let (lo, hi) = leaf.domain;
                for k in 0..=ALONG {
                    let u = lo + (hi - lo) * k as f64 / ALONG as f64;
                    let off = segment_distance(&leaf.ends, track.at(u));
                    assert!(
                        off <= leaf.bounds.sag * (1. + SAG_SHARE) + BOUND_ROUNDING,
                        "{leaf:?} at {u}: {off}"
                    );
                }
            }
        }
    }
}

/// `x = u`, and `y` a triangle of height one between `u = 0.03` and `0.09`, both linear maps.
fn coordinates_with_a_short_feature() -> Curve<Vector2> {
    let x = Map::nurbs(
        golf_core::nurbs::Spline::bezier(vec![
            golf_spaces::Vector1::new(0.),
            golf_spaces::Vector1::new(1.),
        ])
        .expect("linear x"),
    )
    .expect("x map");
    let y = Map::nurbs(
        golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0.03, 0.06, 0.09, 1., 1.], 1, false)
                .expect("linear pieces"),
            [0., 0., 1., 0., 0.].map(golf_spaces::Vector1::new).to_vec(),
            None,
        )
        .expect("triangular feature"),
    )
    .expect("y map");
    Curve::Coordinates(Coordinates::new(vec![x, y]).expect("same span"))
}

#[test]
fn a_short_coordinate_feature_remains_searchable_after_trimming() {
    let curve = coordinates_with_a_short_feature();
    let track = placed(&curve, Isometry2::IDENTITY);
    let top = track.at(0.06);
    for range in [(0.04, 0.08), whole(&curve)] {
        let found = nearest(&track, range, top);
        assert!(found.distance <= ON_CURVE, "{range:?}: {found:?}");
        let on_it = on(&track, range, top, EPSILON).expect("the top is on the curve");
        assert!((on_it - 0.06).abs() <= SEARCHED, "{range:?}: {on_it}");
    }
    // A line across the triangle at half its height meets it once on each side.
    let (line, iso) = line2([0., 0.5], [0.1, 0.5]);
    let across = placed(&line, iso);
    let met = intersections(&track, (0.04, 0.08), &across, whole(&line), EPSILON);
    assert!(
        same_points(
            &points(&met),
            &[Vector2::new(0.045, 0.5), Vector2::new(0.075, 0.5)]
        ),
        "{met:?}"
    );
}

#[test]
fn a_polyline_s_leaves_near_a_point_or_boxes_are_its_straight_pieces() {
    // Three pieces along x, from 0 to 3, each one long.
    let polyline = Curve::Polyline(
        Polyline::new((0..4).map(|x| Point3::new(f64::from(x), 0., 0.)).collect())
            .expect("a polyline"),
    );
    let track = placed(&polyline, Isometry3::IDENTITY);
    let range = (0., 3.);
    let near =
        |p: Point3, distance: f64| golf_core::geometry::meet::near(&track, range, p, distance);
    assert!(near(Point3::new(1.5, 0.2, 0.), 0.3));
    assert!(!near(Point3::new(1.5, 0.2, 0.), 0.1));
    let stretches = |boxes: &golf_bvh::Bvh<Point3>, by: f64| {
        golf_core::geometry::meet::stretches_near(
            &track,
            range,
            boxes,
            &golf_spaces::Rigid::IDENTITY,
            by,
            |_, _, _| true,
        )
    };
    let boxes = |x: [f64; 2]| {
        golf_bvh::Bvh::new(&[golf_bvh::Aabb {
            min: Point3::new(x[0], -1., -1.),
            max: Point3::new(x[1], 1., 1.),
        }])
    };
    assert_eq!(stretches(&boxes([1.2, 1.8]), 0.), vec![(1., 2.)]);
    assert_eq!(stretches(&boxes([0.5, 1.5]), 0.), vec![(0., 2.)]);
    assert_eq!(stretches(&boxes([5., 6.]), 0.), vec![]);
    // A box past the end is reached by growing the leaves' boxes.
    assert_eq!(stretches(&boxes([3.5, 4.]), 0.6), vec![(2., 3.)]);
}

// A curve's hierarchy.

/// How far past its sag a point of a leaf may be by rounding, as a share of the sag and as a
/// distance, and past its spread a tangent, as an angle.
const SAG_SHARE: f64 = 1e-9;
const BOUND_ROUNDING: f64 = 1e-12;
/// Points along each leaf, and along each half and quarter of one, where its bounds are checked.
const ALONG: usize = 64;
/// A bound this share of its own, where it is exact, leaves some sampled point outside it.
const TIGHTER: f64 = 0.9;

/// The most of its sag and of its spread the curve uses at [`ALONG`] points of `leaf`, as shares,
/// having checked that it is within both: within the sag of the chord, and, inside the leaf, its
/// tangent within the spread of the heading.
fn leaf_holds<V: Coords>(curve: &Curve<V>, leaf: &ChordLeaf<V>) -> (f64, f64) {
    let (lo, hi) = leaf.domain;
    let (sag, spread) = (leaf.bounds.sag, leaf.bounds.spread);
    (0..=ALONG).fold((0f64, 0f64), |(sag_used, spread_used), k| {
        let u = lo + (hi - lo) * k as f64 / ALONG as f64;
        let off = segment_distance(&leaf.ends, curve.point(Umm(u)));
        assert!(
            off <= sag * (1. + SAG_SHARE) + BOUND_ROUNDING,
            "{leaf:?} at {u}: {off}"
        );
        // At a break the tangent is the next piece's, so only those inside are checked.
        let angle = match spread < PI && k > 0 && k < ALONG {
            true => curve.tangent(Umm(u)).angle(leaf.bounds.heading),
            false => 0.,
        };
        assert!(angle <= spread + BOUND_ROUNDING, "{leaf:?} at {u}: {angle}");
        let share = |used: f64, bound: f64| match bound > 0. {
            true => used / bound,
            false => 0.,
        };
        (
            sag_used.max(share(off, sag)),
            spread_used.max(share(angle, spread)),
        )
    })
}

/// Checks that the curve's leaves run in order from its start to its end, their chords' ends on
/// the curve, and that the curve keeps within the bounds of each leaf, of each half of one and of
/// each quarter. Returns how many leaves there are, and the most of their sags and spreads used.
fn hierarchy_holds<V: Coords>(curve: &Curve<V>, proven: bool) -> (usize, f64, f64) {
    let hierarchy = curve.hierarchy();
    assert_eq!(hierarchy.proven(), proven, "{curve:?}");
    let leaves = hierarchy.leaves();
    let count = leaves.len();
    assert_eq!(leaves[0].domain.0, 0., "{curve:?}");
    assert_eq!(leaves[count - 1].domain.1, curve.span(), "{curve:?}");
    assert!(
        leaves.windows(2).all(|w| w[0].domain.1 == w[1].domain.0),
        "{leaves:?}"
    );
    let mut used = (0f64, 0f64);
    let mut holds = |leaf: &ChordLeaf<V>| {
        let (sag, spread) = leaf_holds(curve, leaf);
        used = (used.0.max(sag), used.1.max(spread));
    };
    for leaf in leaves {
        for (end, u) in leaf.ends.into_iter().zip([leaf.domain.0, leaf.domain.1]) {
            assert!(
                end.distance(curve.point(Umm(u))) <= ROUNDING,
                "{leaf:?} at {u}"
            );
        }
        holds(leaf);
        let (lo, hi) = leaf.domain;
        let middle = (lo + hi) / 2.;
        let identity = golf_spaces::Rigid::IDENTITY;
        for half in [(lo, middle), (middle, hi)].map(|range| curve.part(&identity, leaf, range)) {
            holds(&half);
            let (lo, hi) = half.domain;
            let middle = (lo + hi) / 2.;
            for range in [(lo, middle), (middle, hi)] {
                holds(&curve.part(&identity, &half, range));
            }
        }
    }
    (count, used.0, used.1)
}

/// `x = u` and `y = u²` over 0 to 2, each a cubic map, which fits them exactly.
fn parabola() -> Curve<Vector2> {
    let breaks = [0., 2.];
    let samples = |f: fn(f64) -> f64| {
        (0..=8)
            .map(|i| f64::from(i) / 4.)
            .map(|u| (u, f(u)))
            .collect::<Vec<_>>()
    };
    let maps = [samples(|u| u), samples(|u| u * u)]
        .map(|points| Map::fit(&breaks, &points).expect("enough points"));
    Curve::Coordinates(Coordinates::new(maps.to_vec()).expect("the maps span the same"))
}

/// An arc of a circle whose angle runs unevenly along it.
fn mapped_arc() -> Curve<Vector2> {
    let map = golf_core::nurbs::Spline::bezier(vec![
        golf_spaces::Vector1::new(0.),
        golf_spaces::Vector1::new(0.5),
        golf_spaces::Vector1::new(3.),
    ])
    .expect("a quadratic map");
    let arc = Curve::Circle(Circle::new(1., 3.).expect("an arc"));
    Curve::Mapped(Mapped::new(arc, map).expect("the map is shallow"))
}

fn rational_quarter_circle() -> Curve<Vector2> {
    let n = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(2).expect("a knot vector"),
        vec![
            Point2::new(1., 0.),
            Point2::new(1., 1.),
            Point2::new(0., 1.),
        ],
        Some(vec![1., core::f64::consts::FRAC_1_SQRT_2, 1.]),
    )
    .expect("a quarter circle");
    Curve::Nurbs(NurbsCurve::new(n).expect("a valid curve"))
}

/// A cubic of two spans in space.
fn two_span_cubic() -> Curve<Vector3> {
    let n = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false)
            .expect("clamped cubic knots"),
        [
            (0., 0., 0.),
            (1., 3., 1.),
            (3., -2., 0.),
            (4., 1., -1.),
            (6., 0., 2.),
        ]
        .map(Point3::from)
        .to_vec(),
        None,
    )
    .expect("five points for the knots");
    Curve::Nurbs(NurbsCurve::new(n).expect("a valid curve"))
}

fn polyline2(points: &[[f64; 2]]) -> Curve<Vector2> {
    let points = points.iter().map(|p| Point2::new(p[0], p[1])).collect();
    Curve::Polyline(Polyline::new(points).expect("a polyline"))
}

/// Whether a curve's bounds are proven, and whether its sag and its spread are so near exact that
/// a bound [`TIGHTER`] of its own leaves some sampled point outside it.
struct Exact {
    proven: bool,
    sag: bool,
    spread: bool,
}

#[test]
fn every_kind_keeps_within_the_bounds_of_its_leaves_and_of_their_halves_and_quarters() {
    let exact = Exact {
        proven: true,
        sag: true,
        spread: true,
    };
    // A NURBS's sag is its control points' furthest from the chord, which the curve need not reach.
    let control_sag = Exact {
        sag: false,
        ..exact
    };
    let straight = Exact {
        sag: false,
        spread: false,
        ..exact
    };
    let estimated = Exact {
        proven: false,
        ..straight
    };
    let planar = [
        (Curve::Line(Line::new(3.).expect("a line")), &straight),
        (Curve::Circle(Circle::new(2., 5.).expect("an arc")), &exact),
        (Curve::Circle(Circle::new(2., -5.).expect("an arc")), &exact),
        (Curve::Circle(Circle::full(1.5).expect("a circle")), &exact),
        (
            Curve::Ellipse(Ellipse::new(3., 1., 0.4, 7.).expect("an arc")),
            &exact,
        ),
        (
            Curve::Ellipse(Ellipse::new(3., 1., 0.4, -7.).expect("an arc")),
            &exact,
        ),
        (
            Curve::Ellipse(Ellipse::full(5., 0.2).expect("a thin ellipse")),
            &exact,
        ),
        (
            Curve::Sinusoid(
                Sinusoid::new(
                    Vector2::new(0.3, 0.),
                    Vector2::new(1., 0.),
                    Vector2::new(0., 0.5),
                    2.,
                    7.,
                )
                .expect("a wave"),
            ),
            &exact,
        ),
        (rational_quarter_circle(), &exact),
        (
            nurbs2(&[[0., 0.], [1., 3.], [3., -2.], [4., 1.]]),
            &control_sag,
        ),
        (
            polyline2(&[[0., 0.], [2., 1.], [3., -1.], [3., 2.]]),
            &straight,
        ),
        (mapped_arc(), &estimated),
        (parabola(), &estimated),
        // Its bounds on the second derivative add the lengths of its terms, so are not tight.
        (flat_spiral(), &straight),
    ];
    let tight =
        |curve: &dyn core::fmt::Debug, (_, sag, spread): (usize, f64, f64), exact: &Exact| {
            assert!(!exact.sag || sag > TIGHTER, "{curve:?}: {sag}");
            assert!(!exact.spread || spread > TIGHTER, "{curve:?}: {spread}");
        };
    for (curve, exact) in &planar {
        tight(curve, hierarchy_holds(curve, exact.proven), exact);
    }
    let helix = Curve::Sinusoid(Sinusoid::helix(2., 0.5, 3.).expect("a helix"));
    tight(&helix, hierarchy_holds(&helix, true), &exact);
    let cubic = two_span_cubic();
    tight(&cubic, hierarchy_holds(&cubic, true), &control_sag);
    let conical = Curve::Spiral(Spiral::helix(2., 0.5, 0.7, 3.).expect("the radii differ"));
    tight(&conical, hierarchy_holds(&conical, true), &straight);
}

/// A flat spiral in the plane whose amplitudes grow at different rates, drifting along x.
fn flat_spiral() -> Curve<Vector2> {
    Curve::Spiral(
        Spiral::new(
            Vector2::new(0.1, 0.),
            Vector2::new(1., 0.),
            Vector2::new(0., 0.5),
            Vector2::new(0.2, 0.),
            Vector2::new(0., 0.3),
            1.5,
            9.,
        )
        .expect("a spiral"),
    )
}

/// Where the arc of `Ellipse::new(3., 1., 0.4, 7.)` is cut.
const ELLIPSE_CUTS: [f64; 18] = [
    0.,
    0.35,
    0.7,
    1.4,
    2.0999999999999996,
    2.8,
    3.5,
    4.2,
    4.550000000000001,
    4.9,
    5.25,
    5.425,
    5.6,
    5.7749999999999995,
    5.949999999999999,
    6.3,
    6.65,
    7.,
];
/// Where [`two_span_cubic`] is cut.
const CUBIC_CUTS: [f64; 14] = [
    0., 0.125, 0.25, 0.3125, 0.375, 0.5, 1., 1.125, 1.25, 1.375, 1.5, 1.625, 1.75, 2.,
];
/// Where [`rational_quarter_circle`] is cut.
const RATIONAL_CUTS: [f64; 7] = [0., 0.25, 0.375, 0.5, 0.625, 0.75, 1.];

#[test]
fn each_kind_is_cut_into_the_leaves_its_limits_give() {
    /// How far apart two evaluations of one point may be by rounding, a NURBS's ends being split
    /// from its control points.
    const SPLIT_ROUNDING: f64 = 1e-14;
    // The parameters where the leaves are cut, between the first and the last; equal parts of a
    // whole circle, a quarter circle and a turn of a helix.
    let even = |span: f64, count: usize| {
        (0..=count)
            .map(|k| span * k as f64 / count as f64)
            .collect::<Vec<_>>()
    };
    let full = Curve::<Vector2>::Circle(Circle::full(2.).expect("a circle"));
    let quarter = Curve::<Vector2>::Circle(Circle::new(2., 2. * FRAC_PI_2).expect("an arc"));
    let ellipse = Curve::<Vector2>::Ellipse(Ellipse::new(3., 1., 0.4, 7.).expect("an arc"));
    let helix = Curve::Sinusoid(Sinusoid::helix(2., 1., 1.).expect("a turn of a helix"));
    fn cuts_and_ends<V: Coords>(curve: &Curve<V>, rounding: f64) -> Vec<f64> {
        let hierarchy = curve.hierarchy();
        for leaf in hierarchy.leaves() {
            for (end, u) in leaf.ends.into_iter().zip([leaf.domain.0, leaf.domain.1]) {
                assert!(
                    end.distance(curve.point(Umm(u))) <= rounding,
                    "{leaf:?} at {u}"
                );
            }
        }
        core::iter::once(0.)
            .chain(hierarchy.leaves().iter().map(|leaf| leaf.domain.1))
            .collect()
    }
    let near = |found: Vec<f64>, expected: Vec<f64>| {
        found.len() == expected.len()
            && found
                .iter()
                .zip(&expected)
                .all(|(a, b)| (a - b).abs() <= ROUNDING)
    };
    assert!(
        near(cuts_and_ends(&full, 0.), even(full.span(), 32)),
        "a whole circle in 32 equal leaves"
    );
    assert!(
        near(cuts_and_ends(&quarter, 0.), even(quarter.span(), 8)),
        "a quarter circle in 8 equal leaves"
    );
    assert!(
        near(cuts_and_ends(&helix, 0.), even(helix.span(), 32)),
        "a turn of a helix in 32 equal leaves"
    );
    assert_eq!(
        cuts_and_ends(&ellipse, 0.),
        ELLIPSE_CUTS,
        "the ellipse at ELLIPSE_CUTS"
    );
    assert_eq!(
        cuts_and_ends(&two_span_cubic(), SPLIT_ROUNDING),
        CUBIC_CUTS,
        "the cubic at CUBIC_CUTS"
    );
    assert_eq!(
        cuts_and_ends(&rational_quarter_circle(), SPLIT_ROUNDING),
        RATIONAL_CUTS,
        "the rational quarter circle at RATIONAL_CUTS"
    );
}

#[test]
fn a_range_past_a_kept_curve_s_span_has_no_leaves() {
    let cubic = two_span_cubic();
    for range in [(-1., -0.5), (2.5, 3.)] {
        assert_eq!(
            cubic.chord_leaves(range, &NURBS_LIMITS),
            vec![],
            "{range:?}"
        );
    }
    // A range inside the span's first leaf is that leaf's part.
    let leaves = cubic.chord_leaves((0.05, 0.1), &NURBS_LIMITS);
    assert_eq!(
        leaves.iter().map(|leaf| leaf.domain).collect::<Vec<_>>(),
        vec![(0.05, 0.1)]
    );
}

#[test]
fn the_rule_cuts_a_curve_to_the_limits_it_is_given() {
    let circle = Curve::<Vector2>::Circle(Circle::full(2.).expect("a circle"));
    let whole = (0., circle.span());
    let coarse = LeafLimits {
        turn: 0.4,
        sag: 0.1,
    };
    // Eighths of a turn, each turning through a sixteenth either side of its chord.
    let leaves = circle.chord_leaves(whole, &coarse);
    assert_eq!(leaves.len(), 8);
    assert_eq!(circle.chord_leaves(whole, &CIRCLE_LIMITS).len(), 32);
    for curve in [rational_quarter_circle(), parabola()] {
        let leaves = curve.chord_leaves((0., curve.span()), &coarse);
        assert!(leaves.iter().all(|leaf| leaf.meets(&coarse)), "{leaves:?}");
    }
}

#[test]
fn a_circle_arc_s_sag_and_spread_are_their_closed_forms() {
    /// How far a bound may be from its closed form by rounding.
    const CLOSED_FORM: f64 = 1e-15;
    const RADIUS: f64 = 2.;
    let quarter =
        Curve::<Vector2>::Circle(Circle::new(RADIUS, RADIUS * FRAC_PI_2).expect("an arc"));
    let hierarchy = quarter.hierarchy();
    // Eight leaves of a thirty-second of a turn each.
    assert_eq!(hierarchy.leaves().len(), 8);
    let leaf = hierarchy.leaves()[1];
    let turn = FRAC_PI_2 / 8.;
    let half = quarter.part(
        &golf_spaces::Rigid::IDENTITY,
        &leaf,
        (leaf.domain.0, leaf.domain.0 + RADIUS * turn / 2.),
    );
    for (part, turn) in [(leaf, turn), (half, turn / 2.)] {
        let sag = RADIUS * (1. - (turn / 2.).cos());
        assert!((part.bounds.sag - sag).abs() <= CLOSED_FORM, "{part:?}");
        assert!(
            (part.bounds.spread - turn / 2.).abs() <= CLOSED_FORM,
            "{part:?}"
        );
        let middle = quarter.point(Umm((part.domain.0 + part.domain.1) / 2.));
        let chord = (part.ends[1] - part.ends[0]).normalize();
        assert!(
            part.bounds.heading.distance(chord) <= CLOSED_FORM,
            "{part:?}"
        );
        assert!(
            (segment_distance(&part.ends, middle) - sag).abs() <= CLOSED_FORM,
            "{part:?}"
        );
    }
}

#[test]
fn clones_share_a_kept_hierarchy_built_before_or_after_cloning() {
    for curve in [
        rational_quarter_circle(),
        polyline2(&[[0., 0.], [2., 1.], [3., -1.]]),
        mapped_arc(),
        parabola(),
    ] {
        let before = curve.clone();
        let built = curve.hierarchy();
        let after = curve.clone();
        assert!(matches!(built, Cow::Borrowed(_)), "{curve:?}");
        for other in [&before, &after] {
            assert!(core::ptr::eq(&*built, &*other.hierarchy()), "{curve:?}");
        }
    }
}

#[test]
fn an_extent_along_a_direction_square_to_a_meridians_plane_halves_widest_first() {
    // A meridian arc of a sphere, its pcurve 4.6e-8 radians off the meridian, so that no closed
    // form applies, and a direction square to the meridian's plane: the position along it changes
    // by only 3.5e-8 over the arc, so that every leaf might hold a stationary point. From IM01.
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sphere;
    use golf_core::geometry::Surface;
    let sphere = Placed::new(
        Surface::Sphere(Sphere::new(0.5).expect("the radius is positive")),
        golf_spaces::Rigid::new(Isometry3::from_parts(
            Vector3::new(34.3405540720801, -3.5419176295787302, -18.6021139462532),
            golf_spaces::Rotation3::from_xyzw(
                -0.004632369593079817,
                0.9891355495675165,
                -0.03194889694283058,
                -0.14341782914915627,
            ),
        ))
        .expect("a rigid placement"),
    );
    let span = 0.7593132552889086;
    let segment = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., span, span], 1, false)
            .expect("a clamped degree 1 knot vector"),
        vec![
            Vector2::new(-1.5707963267948437, core::f64::consts::FRAC_PI_4),
            Vector2::new(-1.570796326794895, 0.0260847839537541),
        ],
        None,
    )
    .expect("a segment");
    let pcurve = Pcurve::new(
        Curve::Nurbs(NurbsCurve::new(segment).expect("a valid curve")),
        golf_spaces::Rigid::new(Isometry2::from_parts(
            Vector2::new(6.283185270860223, -7.263876689034277e-8),
            golf_spaces::Rotation2::from_cos_sin_unchecked(
                0.9999999999999989,
                -4.624327014976197e-8,
            ),
        ))
        .expect("a rigid placement"),
    );
    let raised = golf_core::geometry::meet::Raised {
        surface: &sphere,
        pcurve: &pcurve,
    };
    let direction = Vector3::new(
        -0.018328165773003335,
        0.9979156182721791,
        -0.06187485068953341,
    );
    let tolerance = 1.0984487242359462e-9;
    let [least, greatest] =
        golf_core::geometry::meet::extent(&raised, (0., span), direction, tolerance);
    let samples = (0..=20_000)
        .map(|k| raised.at(span * k as f64 / 20_000.).dot(direction))
        .collect::<Vec<_>>();
    let lowest = samples.iter().copied().fold(f64::INFINITY, f64::min);
    let highest = samples.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert!(
        (least.value - lowest).abs() <= tolerance,
        "{least:?} against {lowest}"
    );
    assert!(
        (greatest.value - highest).abs() <= tolerance,
        "{greatest:?} against {highest}"
    );
}

/// The circle of latitude `lat` of a sphere of radius `r` about `centre`, along its parameter at
/// the equator, as a sphere's face gives it: at a pole it does not move but by rounding.
struct Latitude {
    centre: Vector3,
    r: f64,
    lat: f64,
}

impl Track<Vector3> for Latitude {
    fn at(&self, u: f64) -> Vector3 {
        let (s, c) = (u / self.r).sin_cos();
        self.centre
            + self.r * self.lat.cos() * Vector3::new(c, s, 0.)
            + self.lat.sin() * self.r * Vector3::Z
    }
    fn along(&self, u: f64) -> Vector3 {
        let (s, c) = (u / self.r).sin_cos();
        self.lat.cos() * Vector3::new(-s, c, 0.)
    }
    fn sinusoid(
        &self,
    ) -> Option<(
        Sinusoid<Vector3>,
        golf_spaces::Rigid<golf_spaces::Isometry3>,
    )> {
        None
    }
    fn breaks(&self, _: f64, _: f64) -> Vec<f64> {
        Vec::new()
    }
}

#[test]
fn a_curve_that_stays_at_one_point_but_by_rounding_is_one_leaf() {
    let centre = Vector3::new(9., -5., 4.);
    let r = 4.7;
    let range = (0., 1.2);
    let pole = Latitude {
        centre,
        r,
        lat: FRAC_PI_2,
    };
    assert_eq!(Ranged::new(&pole, range).leaves().len(), 1);
    // Just off the pole, the circle is cut to the limits as any other curve.
    let near_pole = Latitude {
        centre,
        r,
        lat: FRAC_PI_2 - NEAR_POLE,
    };
    let leaves = Ranged::new(&near_pole, range).leaves().to_vec();
    assert!(
        leaves
            .iter()
            .all(|leaf| ESTIMATED_LIMITS.met_by(&leaf.bounds, leaf.ends)),
        "{leaves:?}"
    );
}

/// The angle from a sphere's pole of a circle of latitude well clear of rounding.
const NEAR_POLE: f64 = 1e-3;

/// `start + (u³ - u²) direction`: from `start` along `-direction` and back to it at `u = 1`.
struct OutAndBack {
    start: Vector3,
    direction: Vector3,
}

impl Track<Vector3> for OutAndBack {
    fn at(&self, u: f64) -> Vector3 {
        self.start + (u * u * u - u * u) * self.direction
    }
    fn along(&self, u: f64) -> Vector3 {
        (3. * u * u - 2. * u) * self.direction
    }
    fn sinusoid(
        &self,
    ) -> Option<(
        Sinusoid<Vector3>,
        golf_spaces::Rigid<golf_spaces::Isometry3>,
    )> {
        None
    }
    fn breaks(&self, _: f64, _: f64) -> Vec<f64> {
        Vec::new()
    }
}

#[test]
fn the_farthest_point_of_a_curve_whose_ends_are_one_point_but_that_runs_out_and_back_is_found() {
    let track = OutAndBack {
        start: Vector3::new(-1.7, 1.1, 2.6),
        direction: Vector3::new(1.5, 0.9, 0.9),
    };
    // `u³ - u²` is least at `u = 2/3`, where it is `-4/27`.
    let far = farthest(&track, (0., 1.), track.start, SEARCHED);
    let expected = 4. / 27. * track.direction.length();
    assert!(
        (far.value - expected).abs() <= SEARCHED,
        "{far:?} against {expected}"
    );
}

/// The epsilon of the queries a line and a circle `LINE_OFF` apart are asked: as far as they are.
const LOOSE: f64 = 1e-5;
/// How far inside the unit circle the lines run: `LOOSE`, to rounding.
const LINE_OFF: f64 = 1. - 0.99999;

/// The unit circle about the origin in the plane z = 0, as a circle and as an ellipse.
fn unit_circles() -> [(Curve<Vector3>, Isometry3); 2] {
    let (ellipse, iso) =
        Ellipse::from_centre(&Vector3::ZERO, &Vector3::X, &Vector3::Y, (1., 1.), 0., TAU)
            .expect("an ellipse");
    [
        circle3([0., 0., 0.], 1., [1., 0., 0.], [0., 1., 0.]),
        (Curve::Ellipse(ellipse), iso),
    ]
}

/// Where the unit circle and the line from `from` to `to` meet within [`LOOSE`].
fn unit_circle_meets_line(
    (circle, iso): &(Curve<Vector3>, Isometry3),
    from: [f64; 3],
    to: [f64; 3],
) -> Vec<Meet<Vector3>> {
    let (line, line_iso) = line3(from, to);
    intersections(
        &placed(circle, *iso),
        whole(circle),
        &placed(&line, line_iso),
        whole(&line),
        LOOSE,
    )
}

#[test]
fn a_line_within_the_epsilon_of_a_circle_between_its_crossings_meets_it_once() {
    // The line x = -(1 - LINE_OFF) crosses the circle at y = ±sqrt(1 - x²), and between them comes
    // within LINE_OFF of it, which is the epsilon to rounding: the curves touch within it.
    let x = -(1. - LINE_OFF);
    for circle in unit_circles() {
        let found = unit_circle_meets_line(&circle, [x, -1., 0.], [x, 1., 0.]);
        assert_eq!(found.len(), 1, "{found:?}");
    }
}

#[test]
fn a_line_crossing_a_circle_and_ending_within_the_epsilon_of_it_meets_it_once() {
    // Each line crosses the circle, or comes within LINE_OFF of it, once, and ends within LINE_OFF
    // of it: the point found at its end, the crossing and any point found twice are one contact.
    let x = -(1. - LINE_OFF);
    let crossing_y = -(1. - x * x).sqrt();
    let cases = [
        // To where it comes nearest the circle, crossing it at `crossing_y`.
        (
            [x, -1., 0.],
            [x, 0., 0.],
            Some(Vector3::new(x, crossing_y, 0.)),
        ),
        // Out from inside, crossing it at (-1, 0, 0).
        (
            [x, 0., 0.],
            [x - 1., 0., 0.],
            Some(Vector3::new(-1., 0., 0.)),
        ),
        // Across its plane, to where it comes nearest the circle.
        ([x, 0., -1.], [x, 0., 0.], None),
    ];
    for circle in unit_circles() {
        for (from, to, crossing) in cases {
            let found = unit_circle_meets_line(&circle, from, to);
            let [Meet::Point { point, .. }] = found.as_slice() else {
                panic!("{from:?} to {to:?}: {found:?}");
            };
            if let Some(crossing) = crossing {
                assert!(
                    point.distance(crossing) <= ROUNDING,
                    "{point:?} against {crossing:?}"
                );
            }
        }
    }
}
