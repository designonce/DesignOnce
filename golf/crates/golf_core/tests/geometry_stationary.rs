/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The stationary points of objectives along curves and on surfaces, and the queries built on
//! them.

mod along_curves {
    //! Every stationary point of an objective along a curve, and the queries built on them, checked
    //! against closed forms for lines, circles, ellipses and polynomial curves, against the search of
    //! a conic's leaves, and against dense sampling of random NURBS.

    use core::f64::consts::PI;
    use core::f64::consts::TAU;

    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Ellipse;
    use golf_core::geometry::Line;
    use golf_core::geometry::NurbsCurve;
    use golf_core::geometry::Objective;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::Stationary;
    use golf_core::geometry::StationaryKind;
    use golf_core::geometry::Umm;
    use golf_core::geometry::meet::Ranged;
    use golf_core::geometry::meet::Track;
    use golf_core::geometry::meet::at_distance;
    use golf_core::geometry::meet::extent;
    use golf_core::geometry::meet::farthest;
    use golf_core::geometry::meet::farthest_from;
    use golf_core::geometry::meet::feet;
    use golf_core::geometry::meet::nearest;
    use golf_core::geometry::meet::placed;
    use golf_core::geometry::meet::stationary;
    use golf_spaces::Coords;
    use golf_spaces::Isometry2;
    use golf_spaces::Point2;
    use golf_spaces::Vector2;

    /// The tolerance the searches are given.
    const TOLERANCE: f64 = 1e-9;
    /// How far an answer may be from a closed form, by rounding.
    const ROUNDING: f64 = 1e-9;
    /// How far a searched point may be from where dense sampling and bisection put it.
    const SAMPLED: f64 = 1e-7;
    /// Samples along a curve for the brute-force answers.
    const BRUTE: usize = 20_000;

    /// A curve with its closed form hidden, so that the queries search its leaves.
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

    fn whole<V: Coords>(curve: &Curve<V>) -> (f64, f64) {
        (0., curve.span())
    }

    /// The points found inside the range, of the given kinds, in order.
    fn inside<V: Coords>(
        track: &impl Track<V>,
        found: &[Stationary<Umm>],
        kinds: &[StationaryKind],
    ) -> Vec<V> {
        found
            .iter()
            .filter(|s| kinds.contains(&s.kind))
            .map(|s| track.at(s.at.0))
            .collect()
    }

    /// Whether `found` and `expected` hold the same points, each within `within` of one of the other.
    fn same_points<V: Coords>(found: &[V], expected: &[V], within: f64) -> bool {
        let near = |p: &V, list: &[V]| list.iter().any(|q| p.distance(*q) <= within);
        found.len() == expected.len()
            && found.iter().all(|p| near(p, expected))
            && expected.iter().all(|p| near(p, found))
    }

    /// A whole circle of radius `r` about `c`, starting along the first axis.
    fn circle(c: [f64; 2], r: f64) -> (Curve<Vector2>, Isometry2) {
        let centre = Point2::new(c[0], c[1]);
        let (circle, iso) =
            Circle::from_centre(&centre, &(centre + Vector2::X * r), &Vector2::Y, TAU * r)
                .expect("a circle");
        (Curve::Circle(circle), iso)
    }

    /// The Bézier curve with these control points, evaluated by de Casteljau's steps.
    fn de_casteljau(points: &[[f64; 2]], t: f64) -> Vector2 {
        let mut p = points
            .iter()
            .map(|q| Vector2::new(q[0], q[1]))
            .collect::<Vec<_>>();
        while p.len() > 1 {
            p = p.windows(2).map(|w| w[0] * (1. - t) + w[1] * t).collect();
        }
        p[0]
    }

    fn bezier(points: &[[f64; 2]]) -> Curve<Vector2> {
        let points = points.iter().map(|p| Point2::new(p[0], p[1])).collect();
        let n = golf_core::nurbs::Spline::bezier(points).expect("a Bézier curve");
        Curve::Nurbs(NurbsCurve::new(n).expect("a valid curve"))
    }

    /// The objective's slope, up to a positive factor, at `u`.
    fn slope<V: Coords>(track: &impl Track<V>, objective: &Objective<V>, u: f64) -> f64 {
        match *objective {
            Objective::DistanceTo(p) | Objective::DistanceFrom(p, _) => {
                (track.at(u) - p).dot(track.along(u))
            }
            Objective::Along(d) => d.dot(track.along(u)),
        }
    }

    /// Where `f` changes sign over `range`, from [`BRUTE`] samples, each placed by bisection, with
    /// whether it rises there.
    fn brute_roots(f: impl Fn(f64) -> f64, (lo, hi): (f64, f64)) -> Vec<(f64, bool)> {
        let at = |k: usize| lo + (hi - lo) * k as f64 / BRUTE as f64;
        (0..BRUTE)
            .filter_map(|k| {
                let (mut a, mut b) = (at(k), at(k + 1));
                let (fa, fb) = (f(a), f(b));
                if fa * fb >= 0. {
                    return None;
                }
                for _ in 0..200 {
                    let m = (a + b) / 2.;
                    match (f(m) < 0.) == (fa < 0.) {
                        true => a = m,
                        false => b = m,
                    }
                }
                Some(((a + b) / 2., fa < 0.))
            })
            .collect()
    }

    #[test]
    fn a_point_inside_a_circle_is_nearest_and_farthest_on_its_line_through_the_centre() {
        const RADIUS: f64 = 2.;
        let (c, iso) = circle([1., -1.], RADIUS);
        let p = Vector2::new(1.6, -0.2);
        let off = p - Vector2::new(1., -1.);
        let toward = Vector2::new(1., -1.) + off.normalize() * RADIUS;
        let away = Vector2::new(1., -1.) - off.normalize() * RADIUS;
        let check = |found: Vec<Stationary<Umm>>| {
            let track = placed(&c, golf_spaces::Rigid::new(iso).expect("a rigid placement"));
            let minima = inside(&track, &found, &[StationaryKind::Minimum]);
            let maxima = inside(&track, &found, &[StationaryKind::Maximum]);
            assert!(same_points(&minima, &[toward], ROUNDING), "{found:?}");
            assert!(same_points(&maxima, &[away], ROUNDING), "{found:?}");
        };
        let objective = Objective::DistanceTo(p);
        check(stationary(
            &placed(&c, golf_spaces::Rigid::new(iso).expect("a rigid placement")),
            whole(&c),
            objective,
            TOLERANCE,
        ));
        check(stationary(
            &Searched(placed(
                &c,
                golf_spaces::Rigid::new(iso).expect("a rigid placement"),
            )),
            whole(&c),
            objective,
            TOLERANCE,
        ));
        let far = farthest(
            &placed(&c, golf_spaces::Rigid::new(iso).expect("a rigid placement")),
            whole(&c),
            p,
            TOLERANCE,
        );
        assert!(
            (far.value - (RADIUS + off.length())).abs() <= ROUNDING,
            "{far:?}"
        );
    }

    #[test]
    fn an_ellipse_s_centre_has_the_feet_at_its_four_vertices() {
        let ellipse = Curve::<Vector2>::Ellipse(Ellipse::full(3., 1.).expect("radii are positive"));
        let expected_minima = [Vector2::new(0., 1.), Vector2::new(0., -1.)];
        let expected_maxima = [Vector2::new(3., 0.), Vector2::new(-3., 0.)];
        let track = placed(&ellipse, golf_spaces::Rigid::IDENTITY);
        for found in [
            feet(&track, whole(&ellipse), Vector2::ZERO, TOLERANCE),
            feet(&Searched(track), whole(&ellipse), Vector2::ZERO, TOLERANCE),
        ] {
            let minima = inside(&track, &found, &[StationaryKind::Minimum]);
            // The range's two ends are both at (3, 0); the maximum there is found once or twice.
            let mut maxima = inside(&track, &found, &[StationaryKind::Maximum]);
            maxima.dedup_by(|a, b| a.distance(*b) <= ROUNDING);
            if maxima.len() == 3 && maxima[0].distance(maxima[2]) <= ROUNDING {
                maxima.pop();
            }
            assert!(
                same_points(&minima, &expected_minima, ROUNDING),
                "{found:?}"
            );
            assert!(
                same_points(&maxima, &expected_maxima, ROUNDING),
                "{found:?}"
            );
            for s in &found {
                let expected = match s.kind {
                    StationaryKind::Minimum => 1.,
                    _ => 3.,
                };
                assert!((s.value - expected).abs() <= ROUNDING, "{s:?}");
            }
        }
    }

    #[test]
    fn a_curve_ending_at_the_point_has_one_foot_there() {
        // A parabola as a quadratic Bézier curve, from a point at which the distance is greatest
        // inside the range to its end, which is the point to rounding.
        let corners = [
            [
                0.092_982_766_491_291_86,
                -1.058_612_761_581_553_7,
                -0.653_407_190_900_094,
            ],
            [
                2.649_881_393_544_495,
                4.202_788_601_457_816,
                7.837_367_787_258_74,
            ],
            [
                -45.962_226_042_326_975,
                -81.594_819_999_330_71,
                -3.095_571_892_142_628,
            ],
        ];
        let width = 14.576_807_880_584_734;
        let knots =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0., width, width, width], 2, false)
                .expect("clamped knots");
        let points = corners
            .iter()
            .map(|&c| golf_spaces::Point3::from(c))
            .collect();
        let nurbs = golf_core::nurbs::Spline::new(knots, points, None).expect("a NURBS");
        let curve = Curve::Nurbs(NurbsCurve::new(nurbs).expect("a valid curve"));
        let p = golf_spaces::Point3::from(corners[2]);
        let track = Searched(placed(&curve, golf_spaces::Rigid::IDENTITY));
        let found = feet(&track, whole(&curve), p, TOLERANCE)
            .into_iter()
            .filter(|s| s.kind != StationaryKind::Maximum)
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, StationaryKind::Minimum);
        assert!(found[0].value <= TOLERANCE, "{found:?}");
    }

    #[test]
    fn a_circle_s_extent_along_a_direction_is_its_centre_s_plus_and_minus_its_radius() {
        const RADIUS: f64 = 1.5;
        let (c, iso) = circle([2., 3.], RADIUS);
        let d = Vector2::new(0.6, 0.8);
        let centre = 2. * 0.6 + 3. * 0.8;
        for [least, greatest] in [
            extent(
                &placed(&c, golf_spaces::Rigid::new(iso).expect("a rigid placement")),
                whole(&c),
                d,
                TOLERANCE,
            ),
            extent(
                &Searched(placed(
                    &c,
                    golf_spaces::Rigid::new(iso).expect("a rigid placement"),
                )),
                whole(&c),
                d,
                TOLERANCE,
            ),
        ] {
            assert!(
                (least.value - (centre - RADIUS)).abs() <= ROUNDING,
                "{least:?}"
            );
            assert!(
                (greatest.value - (centre + RADIUS)).abs() <= ROUNDING,
                "{greatest:?}"
            );
        }
    }

    #[test]
    fn a_cubic_s_turning_points_along_a_direction_are_where_its_derivative_is_zero() {
        // y(t) of a Bézier with these ordinates has derivative 3 (a t² + 2 b t + c) with:
        let points = [[0., 0.], [1., 3.], [2., -3.], [3., 1.]];
        let (d0, d1, d2): (f64, f64, f64) = (3., -6., 4.);
        let (a, b, c) = (d0 - 2. * d1 + d2, d1 - d0, d0);
        let disc = (b * b - a * c).sqrt();
        let roots = [(-b - disc) / a, (-b + disc) / a];
        let curve = bezier(&points);
        let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
        let found = stationary(
            &track,
            whole(&curve),
            Objective::Along(Vector2::Y),
            TOLERANCE,
        );
        let expected = roots.map(|t| de_casteljau(&points, t));
        let turning = inside(
            &track,
            &found,
            &[StationaryKind::Minimum, StationaryKind::Maximum],
        );
        assert!(same_points(&turning, &expected, ROUNDING), "{found:?}");
        // The first turning point is a maximum of y, the second a minimum.
        let kinds = found
            .iter()
            .filter(|s| s.kind != StationaryKind::Boundary)
            .map(|s| s.kind)
            .collect::<Vec<_>>();
        assert_eq!(kinds, [StationaryKind::Maximum, StationaryKind::Minimum]);
    }

    #[test]
    fn a_line_and_a_circle_are_at_a_distance_from_a_point_where_their_closed_forms_say() {
        let (line, iso) =
            Line::between(&Point2::new(-3., 1.), &Point2::new(3., 1.)).expect("apart");
        let line = Curve::Line(line);
        let r: f64 = 2.;
        let x = (r * r - 1.).sqrt();
        let expected = [Vector2::new(-x, 1.), Vector2::new(x, 1.)];
        let track = placed(
            &line,
            golf_spaces::Rigid::new(iso).expect("a rigid placement"),
        );
        let found = at_distance(&track, whole(&line), Vector2::ZERO, r, TOLERANCE);
        assert!(same_points(
            &inside(&track, &found, &[StationaryKind::Root]),
            &expected,
            ROUNDING
        ));
        // Tangent to the line: one root, at its foot.
        let found = at_distance(&track, whole(&line), Vector2::ZERO, 1., TOLERANCE);
        assert!(same_points(
            &inside(&track, &found, &[StationaryKind::Root]),
            &[Vector2::new(0., 1.)],
            ROUNDING
        ));
        // A circle of radius 2 about (1, 0), and the points 2 from the origin: x = 1/2.
        let (c, ic) = circle([1., 0.], 2.);
        let y = (4. - 0.25_f64).sqrt();
        let expected = [Vector2::new(0.5, y), Vector2::new(0.5, -y)];
        for found in [
            at_distance(
                &placed(&c, golf_spaces::Rigid::new(ic).expect("a rigid placement")),
                whole(&c),
                Vector2::ZERO,
                2.,
                TOLERANCE,
            ),
            at_distance(
                &Searched(placed(
                    &c,
                    golf_spaces::Rigid::new(ic).expect("a rigid placement"),
                )),
                whole(&c),
                Vector2::ZERO,
                2.,
                TOLERANCE,
            ),
        ] {
            let roots = inside(
                &placed(&c, golf_spaces::Rigid::new(ic).expect("a rigid placement")),
                &found,
                &[StationaryKind::Root],
            );
            assert!(same_points(&roots, &expected, ROUNDING), "{found:?}");
        }
    }

    #[test]
    fn a_stationary_point_near_the_distance_is_a_root_only_where_the_distance_does_not_cross_it() {
        const LOOSE: f64 = 0.01;
        let (line, iso) =
            Line::between(&Point2::new(-3., 1.), &Point2::new(3., 1.)).expect("apart");
        let line = Curve::Line(line);
        let track = placed(
            &line,
            golf_spaces::Rigid::new(iso).expect("a rigid placement"),
        );
        for (r, expected) in [
            // The line dips below 1.005 from the origin between two crossings: two roots.
            (
                1.005_f64,
                vec![
                    -(1.005_f64 * 1.005 - 1.).sqrt(),
                    (1.005_f64 * 1.005 - 1.).sqrt(),
                ],
            ),
            // It comes within the tolerance of 0.995 without reaching it: one root, at its foot.
            (0.995, vec![0.]),
        ] {
            let expected = expected
                .iter()
                .map(|&x| Vector2::new(x, 1.))
                .collect::<Vec<_>>();
            for found in [
                at_distance(&track, whole(&line), Vector2::ZERO, r, LOOSE),
                at_distance(&Searched(track), whole(&line), Vector2::ZERO, r, LOOSE),
            ] {
                let roots = inside(&track, &found, &[StationaryKind::Root]);
                assert!(same_points(&roots, &expected, SAMPLED), "{r}: {found:?}");
            }
        }
    }

    #[test]
    fn a_curve_straight_between_its_knots_turns_along_a_direction_at_its_corners() {
        // Degree one through (0, 0), (1, 2), (2, -1), (3, 1): along y, greatest at the second point
        // and least at the third, both corners.
        let corners = [[0., 0.], [1., 2.], [2., -1.], [3., 1.]];
        let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 2., 3., 3.], 1, false)
            .expect("clamped knots");
        let points = corners.iter().map(|c| Point2::new(c[0], c[1])).collect();
        let nurbs = golf_core::nurbs::Spline::new(knots, points, None).expect("a NURBS");
        let curve = Curve::Nurbs(NurbsCurve::new(nurbs).expect("a valid curve"));
        let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
        let found = stationary(
            &track,
            whole(&curve),
            Objective::Along(Vector2::Y),
            TOLERANCE,
        );
        let maxima = inside(&track, &found, &[StationaryKind::Maximum]);
        let minima = inside(&track, &found, &[StationaryKind::Minimum]);
        assert!(
            same_points(&maxima, &[Vector2::new(1., 2.)], ROUNDING),
            "{found:?}"
        );
        assert!(
            same_points(&minima, &[Vector2::new(2., -1.)], ROUNDING),
            "{found:?}"
        );
        let [least, greatest] = extent(&track, whole(&curve), Vector2::Y, TOLERANCE);
        assert_eq!((least.value, greatest.value), (-1., 2.));
    }

    #[test]
    fn a_curve_through_the_point_at_its_end_has_a_foot_there() {
        let points = [[0., 0.], [1., 3.], [2., -3.], [3., 1.]];
        let curve = bezier(&points);
        let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
        let end = track.at(curve.span());
        // A point off the end by rounding, along the curve's normal.
        let p = end + Vector2::new(-1e-16, 1e-16);
        let found = feet(&track, whole(&curve), p, TOLERANCE);
        let last = found.last().expect("a foot at the end");
        assert_eq!(
            (last.at, last.kind),
            (Umm(curve.span()), StationaryKind::Minimum)
        );
    }

    #[test]
    fn a_point_past_a_curve_s_end_is_on_it_within_the_rounding_of_the_curve_s_coordinates() {
        let points = [[0., 0.], [1., 3.], [2., -3.], [3., 1.]];
        // Whether `p`, `past` beyond the end along the curve, has a foot at the end.
        let foot_at_end = |offset: f64, past: f64| {
            let moved = points.map(|[x, y]| [x + offset, y + offset]);
            let curve = bezier(&moved);
            let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
            let end = curve.span();
            let p = track.at(end) + track.along(end).normalize() * past;
            feet(&track, whole(&curve), p, TOLERANCE)
                .last()
                .is_some_and(|s| s.at == Umm(end) && s.kind == StationaryKind::Minimum)
        };
        // Coordinates of 1e6 have a rounding of 1e-6.
        assert!(foot_at_end(1e6, 1e-7));
        assert!(!foot_at_end(1e6, 1e-4));
        assert!(!foot_at_end(0., 1e-7));
    }

    #[test]
    fn a_closed_curve_through_the_point_has_one_foot_at_each_end_there() {
        // A quartic that starts and ends at the point, where centred on the origin it meets the
        // point only to rounding.
        let corners = [
            [1.2960559935734324, -54.07838206355942, 28.54766456903843],
            [-34.09157197921925, 99.5515045339626, -18.573429937298783],
            [103.6115068355611, 15.212264785783773, 44.05973253466607],
            [34.549480077403445, -91.37968595990844, -24.236855575636667],
            [-17.16929343430232, -31.930177258808982, 3.2855552562072887],
            [67.72027842888708, -7.426239921801894, -30.43271965376681],
            [198.1529713213956, 31.54735294144089, 29.235962949990494],
            [138.35802684753776, 59.28483511695802, -41.94061072138218],
            [225.65030010889535, -6.774146025231602, 92.24859403739566],
            [1.2960559935734324, -54.07838206355942, 28.54766456903843],
        ];
        let (a, b, c, d) = (
            0.05918606699094105,
            0.1208232585578798,
            0.17987338482544116,
            0.24569581789402106,
        );
        let end = 0.4075667057381771;
        let knots = [[0.; 5].as_slice(), &[a, a, b, c, d], &[end; 5]].concat();
        let knots = golf_core::nurbs::KnotVector::new(knots, 4, false).expect("clamped knots");
        let points = corners
            .iter()
            .map(|p| golf_spaces::Point3::new(p[0], p[1], p[2]))
            .collect();
        let nurbs = golf_core::nurbs::Spline::new(knots, points, None).expect("a NURBS");
        let curve = Curve::Nurbs(NurbsCurve::new(nurbs).expect("a valid curve"));
        let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
        let p = golf_spaces::Vector3::from(corners[0]);
        let found = feet(&track, (0., end), p, TOLERANCE);
        let at = |near: f64| {
            found
                .iter()
                .filter(|s| (s.at.0 - near).abs() < end / 4. && s.value <= ROUNDING)
                .count()
        };
        assert_eq!((at(0.), at(end)), (1, 1), "{found:?}");
    }

    /// A random cubic NURBS of seven control points with random weights, in a box of side 8.
    fn random_nurbs(n: &mut Numbers) -> Curve<Vector2> {
        let points = (0..7)
            .map(|_| Point2::new(n.next(-4., 4.), n.next(-4., 4.)))
            .collect::<Vec<_>>();
        let weights = (0..7).map(|_| n.next(0.5, 2.)).collect::<Vec<_>>();
        let knots = golf_core::nurbs::KnotVector::new(
            vec![0., 0., 0., 0., 0.25, 0.5, 0.75, 1., 1., 1., 1.],
            3,
            false,
        )
        .expect("clamped knots");
        let nurbs = golf_core::nurbs::Spline::new(knots, points, Some(weights)).expect("a NURBS");
        Curve::Nurbs(NurbsCurve::new(nurbs).expect("a valid curve"))
    }

    #[test]
    fn for_random_nurbs_every_stationary_point_dense_sampling_finds_is_found() {
        let mut n = Numbers(5);
        let mut counted = 0;
        for case in 0..30 {
            let curve = random_nurbs(&mut n);
            let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
            let p = Vector2::new(n.next(-5., 5.), n.next(-5., 5.));
            let angle = n.next(0., TAU);
            let d = Vector2::new(angle.cos(), angle.sin());
            for objective in [Objective::DistanceTo(p), Objective::Along(d)] {
                let range = whole(&curve);
                let found = stationary(&track, range, objective, TOLERANCE);
                let brute = brute_roots(|u| slope(&track, &objective, u), range);
                let at = |u: f64| track.at(u);
                let minima = brute
                    .iter()
                    .filter(|r| r.1)
                    .map(|r| at(r.0))
                    .collect::<Vec<_>>();
                let maxima = brute
                    .iter()
                    .filter(|r| !r.1)
                    .map(|r| at(r.0))
                    .collect::<Vec<_>>();
                counted += brute.len();
                let found_minima = inside(&track, &found, &[StationaryKind::Minimum]);
                let found_maxima = inside(&track, &found, &[StationaryKind::Maximum]);
                assert!(
                    same_points(&found_minima, &minima, SAMPLED)
                        && same_points(&found_maxima, &maxima, SAMPLED),
                    "case {case} {objective:?}: {found:?} {brute:?}"
                );
            }
            let r = n.next(0.5, 6.);
            let gap = |u: f64| track.at(u).distance(p) - r;
            let expected = brute_roots(gap, whole(&curve))
                .iter()
                .map(|(u, _)| track.at(*u))
                .collect::<Vec<_>>();
            let found = at_distance(&track, whole(&curve), p, r, TOLERANCE);
            counted += expected.len();
            assert!(
                same_points(
                    &inside(&track, &found, &[StationaryKind::Root]),
                    &expected,
                    SAMPLED
                ),
                "case {case}: {found:?} {expected:?}"
            );
        }
        // The cases are not empty: dense sampling finds these many points in them.
        assert_eq!(counted, 244);
    }

    #[test]
    fn for_random_nurbs_the_farthest_point_is_the_farthest_sample() {
        let mut n = Numbers(9);
        for case in 0..40 {
            let curve = random_nurbs(&mut n);
            let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
            let p = Vector2::new(n.next(-5., 5.), n.next(-5., 5.));
            let range = whole(&curve);
            let far = farthest(&track, range, p, TOLERANCE);
            let sampled = (0..=BRUTE)
                .map(|k| track.at(range.1 * k as f64 / BRUTE as f64).distance(p))
                .fold(0., f64::max);
            assert!(
                far.value >= sampled - ROUNDING && far.value <= sampled + SAMPLED,
                "case {case}: {far:?} {sampled}"
            );
        }
    }

    #[test]
    fn a_ranged_curve_s_farthest_point_is_the_greatest_of_its_stationary_points() {
        let mut n = Numbers(17);
        for case in 0..40 {
            let curve = random_nurbs(&mut n);
            let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
            let p = Vector2::new(n.next(-5., 5.), n.next(-5., 5.));
            let range = (n.next(0., 1.), curve.span() - n.next(0., 1.));
            let ranged = Ranged::new(&track, range);
            let all = ranged.stationary(Objective::DistanceTo(p), TOLERANCE);
            let greatest = all
                .iter()
                .map(|s| s.value)
                .fold(f64::NEG_INFINITY, f64::max);
            let far = ranged.farthest(p, TOLERANCE);
            assert!(
                (far.value - greatest).abs() <= ROUNDING,
                "case {case}: {far:?} {all:?}"
            );
            assert_eq!(far, farthest(&track, range, p, TOLERANCE), "case {case}");
        }
    }

    #[test]
    fn a_curve_that_stays_at_one_point_is_farthest_at_its_start_at_that_point_s_distance() {
        let at = Point2::new(1., 2.);
        let knots =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false)
                .expect("clamped knots");
        let nurbs = golf_core::nurbs::Spline::new(knots, vec![at; 4], None).expect("a NURBS");
        let curve = Curve::Nurbs(NurbsCurve::new(nurbs).expect("a valid curve"));
        let track = Searched(placed(&curve, golf_spaces::Rigid::IDENTITY));
        let p = Vector2::new(0., 0.);
        let far = farthest(&track, whole(&curve), p, TOLERANCE);
        assert_eq!(
            far,
            Stationary {
                at: Umm(0.),
                value: at.distance(p),
                kind: StationaryKind::Boundary,
            }
        );
    }

    /// The greatest value of `f` over `range`: the greatest of 2000 samples, refined by ternary search
    /// between its neighbours.
    fn brute_greatest(f: impl Fn(f64) -> f64, (lo, hi): (f64, f64)) -> f64 {
        const SAMPLES: usize = 2000;
        let at = |k: usize| lo + (hi - lo) * k as f64 / SAMPLES as f64;
        let best = (0..=SAMPLES)
            .max_by(|&a, &b| f(at(a)).total_cmp(&f(at(b))))
            .expect("samples");
        let (mut x, mut y) = (at(best.saturating_sub(1)), at((best + 1).min(SAMPLES)));
        for _ in 0..200 {
            let (m1, m2) = (x + (y - x) / 3., y - (y - x) / 3.);
            match f(m1) > f(m2) {
                true => y = m2,
                false => x = m1,
            }
        }
        f((x + y) / 2.).max(f(at(best)))
    }

    #[test]
    fn a_circle_is_as_far_from_one_inside_it_as_its_farthest_point_is_from_the_centre_less_1() {
        // A circle of radius 3 about (0.5, 0) is farthest from the unit circle about the origin at
        // (3.5, 0), 2.5 from it; from a quarter round to half way round, at the quarter, (0.5, 3).
        let (outer, io) = circle([0.5, 0.], 3.);
        let (inner, ii) = circle([0., 0.], 1.);
        let (a, b) = (
            placed(
                &outer,
                golf_spaces::Rigid::new(io).expect("a rigid placement"),
            ),
            placed(
                &inner,
                golf_spaces::Rigid::new(ii).expect("a rigid placement"),
            ),
        );
        let found = farthest_from(&a, whole(&outer), &b, whole(&inner), TOLERANCE);
        assert!(
            (found.distance - 2.5).abs() <= TOLERANCE + ROUNDING,
            "{found:?}"
        );
        let found = farthest_from(&a, (PI * 3. / 2., PI * 3.), &b, whole(&inner), TOLERANCE);
        let expected = 9.25_f64.sqrt() - 1.;
        assert!(
            (found.distance - expected).abs() <= TOLERANCE + ROUNDING,
            "{found:?}"
        );
        // Half a circle of radius 1 about (1, 0), from (2, 0) round to the origin, against the line
        // from (0, -1) to (0, 1): farthest at (2, 0), 2 away.
        let (arc, ia) = circle([1., 0.], 1.);
        let (line, il) = Line::between(&Point2::new(0., -1.), &Point2::new(0., 1.)).expect("apart");
        let line = Curve::Line(line);
        let found = farthest_from(
            &placed(
                &arc,
                golf_spaces::Rigid::new(ia).expect("a rigid placement"),
            ),
            (0., PI),
            &placed(
                &line,
                golf_spaces::Rigid::new(il).expect("a rigid placement"),
            ),
            whole(&line),
            TOLERANCE,
        );
        assert!(
            (found.distance - 2.).abs() <= TOLERANCE + ROUNDING,
            "{found:?}"
        );
    }

    #[test]
    fn for_random_nurbs_the_largest_distance_from_another_is_the_largest_sampled() {
        let mut n = Numbers(13);
        for case in 0..5 {
            let (a, b) = (random_nurbs(&mut n), random_nurbs(&mut n));
            let (ta, tb) = (
                placed(&a, golf_spaces::Rigid::IDENTITY),
                placed(&b, golf_spaces::Rigid::IDENTITY),
            );
            let found = farthest_from(&ta, whole(&a), &tb, whole(&b), TOLERANCE);
            let gap = |s: f64| nearest(&tb, whole(&b), ta.at(s)).distance;
            let sampled = brute_greatest(gap, whole(&a));
            assert!(
                found.distance >= sampled - ROUNDING
                    && found.distance <= sampled + TOLERANCE + ROUNDING,
                "case {case}: {found:?} {sampled}"
            );
        }
    }
    /// A rational quadratic NURBS circle of radius 2 about (1, -3), its closed form hidden.
    fn nurbs_circle() -> Curve<Vector2> {
        let h = core::f64::consts::FRAC_1_SQRT_2;
        let corners = [
            [1., 0.],
            [1., 1.],
            [0., 1.],
            [-1., 1.],
            [-1., 0.],
            [-1., -1.],
            [0., -1.],
            [1., -1.],
            [1., 0.],
        ];
        let points = corners
            .iter()
            .map(|c| Point2::new(1. + 2. * c[0], -3. + 2. * c[1]))
            .collect();
        let weights = vec![1., h, 1., h, 1., h, 1., h, 1.];
        let knots = golf_core::nurbs::KnotVector::new(
            vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
            2,
            false,
        )
        .expect("clamped knots");
        let n = golf_core::nurbs::Spline::new(knots, points, Some(weights)).expect("a NURBS");
        Curve::Nurbs(NurbsCurve::new(n).expect("a valid curve"))
    }

    /// A tolerance much wider than [`TOLERANCE`], so that the searches for values stop halving
    /// far from the stationary points.
    const COARSE: f64 = 1e-4;

    #[test]
    fn a_nurbs_circle_s_and_a_searched_ellipse_s_extremes_are_within_the_tolerance() {
        // The circle: along `d`, (1, -3)·d ± 2; from `p`, |p - (1, -3)| + 2. The ellipse of radii
        // 3 and 1 about (1, -2): along `d`, (1, -2)·d ± |(3 d.x, d.y)|.
        let circle = nurbs_circle();
        let circle_track = placed(&circle, golf_spaces::Rigid::IDENTITY);
        let centre = Vector2::new(1., -3.);
        let ellipse = Curve::<Vector2>::Ellipse(Ellipse::full(3., 1.).expect("radii are positive"));
        let shift = Isometry2::from_parts(
            Vector2::new(1., -2.),
            golf_spaces::Rotation2::from_cos_sin_unchecked(1., 0.),
        );
        let ellipse_track = Searched(placed(
            &ellipse,
            golf_spaces::Rigid::new(shift).expect("a rigid placement"),
        ));
        let mut n = Numbers(23);
        for tolerance in [TOLERANCE, COARSE] {
            for case in 0..64 {
                let angle = n.next(0., TAU);
                let d = Vector2::new(angle.cos(), angle.sin());
                let [least, greatest] = extent(&circle_track, whole(&circle), d, tolerance);
                let middle = centre.dot(d);
                let within =
                    |found: f64, expected: f64| (found - expected).abs() <= tolerance + ROUNDING;
                assert!(
                    within(least.value, middle - 2.) && within(greatest.value, middle + 2.),
                    "circle {tolerance} case {case}: {least:?} {greatest:?}"
                );
                let [least, greatest] = extent(&ellipse_track, whole(&ellipse), d, tolerance);
                let middle = Vector2::new(1., -2.).dot(d);
                let half = Vector2::new(3. * d.x, d.y).length();
                assert!(
                    within(least.value, middle - half) && within(greatest.value, middle + half),
                    "ellipse {tolerance} case {case}: {least:?} {greatest:?}"
                );
                let p = Vector2::new(n.next(-5., 5.), n.next(-5., 5.));
                let far = farthest(&circle_track, whole(&circle), p, tolerance);
                assert!(
                    within(far.value, p.distance(centre) + 2.),
                    "farthest {tolerance} case {case}: {far:?}"
                );
            }
        }
    }

    #[test]
    fn for_random_nurbs_extents_and_farthest_points_are_within_the_tolerance_of_dense_sampling() {
        let mut n = Numbers(29);
        for tolerance in [TOLERANCE, COARSE] {
            for case in 0..30 {
                let curve = random_nurbs(&mut n);
                let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
                let range = whole(&curve);
                let angle = n.next(0., TAU);
                let d = Vector2::new(angle.cos(), angle.sin());
                let p = Vector2::new(n.next(-5., 5.), n.next(-5., 5.));
                let [least, greatest] = extent(&track, range, d, tolerance);
                let far = farthest(&track, range, p, tolerance);
                // Each value found is a point's of the curve, so at most the greatest, which
                // sampling finds to rounding.
                for (found, sampled) in [
                    (-least.value, brute_greatest(|u| -track.at(u).dot(d), range)),
                    (
                        greatest.value,
                        brute_greatest(|u| track.at(u).dot(d), range),
                    ),
                    (
                        far.value,
                        brute_greatest(|u| track.at(u).distance(p), range),
                    ),
                ] {
                    assert!(
                        found >= sampled - tolerance - ROUNDING && found <= sampled + ROUNDING,
                        "{tolerance} case {case}: {found} {sampled}"
                    );
                }
            }
        }
    }
}

mod on_surfaces {
    //! The stationary points of objectives on surfaces, in the contract in src/geometry/CONTRACT.md:
    //! against closed forms, and against dense samples of random NURBS patches.

    use std::f64::consts::FRAC_PI_2;
    use std::f64::consts::PI;
    use std::f64::consts::TAU;

    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Cylinder;
    use golf_core::geometry::Greatest;
    use golf_core::geometry::NurbsSurface;
    use golf_core::geometry::Objective;
    use golf_core::geometry::PairObjective;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sphere;
    use golf_core::geometry::Stationary;
    use golf_core::geometry::StationaryKind;
    use golf_core::geometry::Surface;
    use golf_core::geometry::Torus;
    use golf_core::geometry::UVmm;
    use golf_core::geometry::Umm;
    use golf_core::geometry::greatest_distance;
    use golf_core::geometry::stationary_pair;
    use golf_core::nurbs::KnotVector;
    use golf_spaces::Isometry2;
    use golf_spaces::Isometry3;
    use golf_spaces::Point2;
    use golf_spaces::Point3;
    use golf_spaces::Vector3;
    use golf_spaces::rounding;

    /// How far a value found may be from its closed form, as a share of the surface's size.
    const ROUNDING: f64 = 1e-12;
    /// How far the objective's derivatives at a stationary point may be from zero, as a share of the
    /// size of the terms they are made of.
    const DERIVATIVE_ROUNDING: f64 = 1e-8;
    /// The tolerance greatest distances from curves are found to.
    const GREATEST_TOLERANCE: f64 = 1e-9;
    /// Samples along a random curve.
    const CURVE_SAMPLES: usize = 1000;
    /// Samples each way across a random patch.
    const SAMPLES: usize = 160;
    /// How many samples away a sampled extreme's stationary point may be.
    const NEAR_SAMPLES: f64 = 3.;

    /// A random number generator for the test inputs, the same on each run.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }

        fn between(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.next()
        }
    }

    /// A random cubic by quadratic patch over `[0, 1]²` with two spans along `u`, rational where
    /// `rational`.
    fn random_patch(random: &mut Random, rational: bool) -> Surface {
        let u = KnotVector::new(vec![0., 0., 0., 0., 0.5, 1., 1., 1., 1.], 3, false)
            .expect("clamped cubic knots");
        let v = KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("clamped quadratic knots");
        let points = (0..5)
            .flat_map(|i| (0..3).map(move |j| (i, j)))
            .map(|(i, j)| Point3::new(i as f64 * 0.75, j as f64 * 1.5, 0.))
            .map(|p| p + Vector3::new(0., 0., random.between(-1., 1.)))
            .collect::<Vec<_>>();
        let weights = rational.then(|| (0..15).map(|_| random.between(0.5, 2.)).collect());
        let nurbs =
            golf_core::nurbs::SplineSurface::new(u, v, points, weights).expect("a valid net");
        Surface::Nurbs(NurbsSurface::new(nurbs))
    }

    const UNIT: [UVmm; 2] = [
        UVmm(golf_spaces::Point2::ZERO),
        UVmm(golf_spaces::Point2::ONE),
    ];

    fn objective_at(surface: &Surface, objective: Objective<Point3>, uv: UVmm) -> f64 {
        let at = surface.point(uv);
        match objective {
            Objective::DistanceTo(p) => (at - p).length(),
            Objective::Along(d) => at.dot(d),
            Objective::DistanceFrom(p, r) => (at - p).length() - r,
        }
    }

    /// Checks the stationary points of `objective` on `surface` over `[0, 1]²` against samples: no
    /// sample beyond the least and greatest found, each sampled extreme inside near a stationary point
    /// of its kind, and each stationary point inside one where the derivatives are zero.
    fn check_against_samples(surface: &Surface, objective: Objective<Point3>) {
        let found = surface.stationary(objective, UNIT).found;
        let least = found.iter().map(|s| s.value).fold(f64::INFINITY, f64::min);
        let most = found
            .iter()
            .map(|s| s.value)
            .fold(f64::NEG_INFINITY, f64::max);
        let grid = (0..=SAMPLES)
            .map(|i| {
                (0..=SAMPLES)
                    .map(|j| {
                        let uv = UVmm::new(i as f64 / SAMPLES as f64, j as f64 / SAMPLES as f64);
                        objective_at(surface, objective, uv)
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let sampled = grid.iter().flatten();
        let size = 4.;
        assert!(
            sampled
                .clone()
                .all(|&x| x >= least - ROUNDING * size && x <= most + ROUNDING * size),
            "a sample is beyond the least {least} or greatest {most} found for {objective:?}"
        );
        for i in 2..SAMPLES - 1 {
            for j in 2..SAMPLES - 1 {
                let here = grid[i][j];
                let around = (0..9)
                    .filter(|&k| k != 4)
                    .map(|k| grid[i + k / 3 - 1][j + k % 3 - 1])
                    .collect::<Vec<_>>();
                let kind = match (
                    around.iter().all(|&x| x > here),
                    around.iter().all(|&x| x < here),
                ) {
                    (true, _) => StationaryKind::Minimum,
                    (_, true) => StationaryKind::Maximum,
                    _ => continue,
                };
                let uv = UVmm::new(i as f64 / SAMPLES as f64, j as f64 / SAMPLES as f64);
                let near = found.iter().any(|s| {
                    s.kind == kind && (s.at.0 - uv.0).length() <= NEAR_SAMPLES / SAMPLES as f64
                });
                assert!(
                    near,
                    "no {kind:?} found near the sampled one at {uv:?} for {objective:?}"
                );
            }
        }
        for s in found.iter().filter(|s| s.kind != StationaryKind::Boundary) {
            let (at, [su, sv]) = surface.point_and_derivatives(s.at);
            let (toward, scale) = match objective {
                Objective::Along(d) => (d, 1.),
                Objective::DistanceTo(p) | Objective::DistanceFrom(p, _) => {
                    (at - p, (at - p).length())
                }
            };
            for d in [su, sv] {
                assert!(
                    toward.dot(d).abs() <= DERIVATIVE_ROUNDING * (1. + scale) * (1. + d.length()),
                    "{s:?} is not stationary for {objective:?}"
                );
            }
            assert!(
                (s.value - objective_at(surface, objective, s.at)).abs() <= ROUNDING * size,
                "{s:?} has the wrong value"
            );
        }
    }

    #[test]
    fn every_extreme_of_the_distance_on_random_patches_is_found() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for case in 0..12 {
            let surface = random_patch(&mut random, case % 2 == 1);
            let p = Point3::new(
                random.between(-1., 4.),
                random.between(-1., 4.),
                random.between(-2., 2.),
            );
            check_against_samples(&surface, Objective::DistanceTo(p));
        }
    }

    #[test]
    fn every_extreme_along_a_direction_on_random_patches_is_found() {
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        for case in 0..12 {
            let surface = random_patch(&mut random, case % 2 == 1);
            let d = Vector3::new(
                random.between(-0.3, 0.3),
                random.between(-0.3, 0.3),
                random.between(0.5, 1.),
            )
            .normalize();
            check_against_samples(&surface, Objective::Along(d));
        }
    }

    fn values_and_kinds(found: &[Stationary<UVmm>]) -> Vec<(f64, StationaryKind)> {
        found.iter().map(|s| (s.value, s.kind)).collect()
    }

    fn assert_values(found: &[(f64, StationaryKind)], expected: &[(f64, StationaryKind)]) {
        assert_eq!(found.len(), expected.len(), "{found:?} is not {expected:?}");
        for (f, e) in found.iter().zip(expected) {
            assert_eq!(f.1, e.1, "{found:?} is not {expected:?}");
            assert!(
                (f.0 - e.0).abs() <= ROUNDING * (1. + e.0.abs()),
                "{found:?} is not {expected:?}"
            );
        }
    }

    #[test]
    fn a_torus_has_four_normal_points_from_a_point_off_its_axis() {
        let torus = Surface::Torus(Torus::new(3., 1.).expect("a valid torus"));
        let domain = [UVmm::new(0., 0.), UVmm::new(TAU * 3., TAU)];
        let p = Point3::new(5., 0., 0.5);
        let near = 4.25_f64.sqrt();
        let far = 64.25_f64.sqrt();
        assert_values(
            &values_and_kinds(&torus.normal_points(&p, domain).found),
            &[
                (near - 1., StationaryKind::Minimum),
                (near + 1., StationaryKind::Saddle),
                (far - 1., StationaryKind::Saddle),
                (far + 1., StationaryKind::Maximum),
            ],
        );
    }

    #[test]
    fn a_sphere_is_farthest_from_a_point_opposite_it() {
        let sphere = Surface::Sphere(Sphere::new(2.).expect("a valid sphere"));
        let domain = [
            UVmm::new(0., -FRAC_PI_2 * 2.),
            UVmm::new(TAU * 2., FRAC_PI_2 * 2.),
        ];
        let p = Point3::new(3., 1., 2.);
        let far = sphere.farthest(&p, domain).found.expect("a farthest point");
        assert!((far.value - (p.length() + 2.)).abs() <= ROUNDING * 10.);
        assert!((sphere.point(far.at) + p.normalize() * 2.).length() <= ROUNDING * 10.);
        let along = Vector3::new(0., 0.6, 0.8);
        let top = sphere
            .farthest_along(&along, domain)
            .found
            .expect("a farthest point");
        assert!((top.value - 2.).abs() <= ROUNDING * 10.);
    }

    #[test]
    fn a_cylinder_cut_short_is_farthest_along_a_direction_on_its_sides() {
        let cylinder = Surface::Cylinder(Cylinder::new(1.).expect("a valid cylinder"));
        // A quarter turn from the x axis to the y axis, one high.
        let domain = [UVmm::new(0., 0.), UVmm::new(FRAC_PI_2, 1.)];
        let d = Vector3::new(-0.6, -0.8, 0.);
        let found = cylinder.stationary(Objective::Along(d), domain).found;
        let top = found
            .iter()
            .max_by(|a, b| a.value.total_cmp(&b.value))
            .expect("points along the sides");
        // Least negative at the x axis's end of the quarter: -0.6.
        assert_eq!(top.kind, StationaryKind::Boundary);
        assert!((top.value + 0.6).abs() <= ROUNDING);
        // Inside, only the meridian facing away from `d`, where it is least.
        assert!(
            found
                .iter()
                .filter(|s| s.kind != StationaryKind::Boundary)
                .all(|s| (s.value + 1.).abs() <= ROUNDING)
        );
        let half_turn = [UVmm::new(PI / 2., 0.), UVmm::new(3. * PI / 2., 1.)];
        let back = cylinder
            .stationary(Objective::Along(d), half_turn)
            .found
            .into_iter()
            .filter(|s| s.kind != StationaryKind::Boundary)
            .collect::<Vec<_>>();
        // The meridian facing `d`, at every height: some point of it, the greatest.
        assert!(!back.is_empty());
        assert!(back.iter().all(|s| (s.value - 1.).abs() <= ROUNDING));
    }

    /// A closed loft from a circle of radius 3 to an ellipse of radii 2 and 1.5 four above it,
    /// over a whole turn: `u` goes round, so only its sides along `u` are sides, where the
    /// position along x is greatest and least, at the circle.
    #[test]
    fn a_closed_loft_is_farthest_along_a_direction_on_its_sides_along_the_turn() {
        let circle = golf_core::geometry::Circle::full(3.).expect("a circle");
        let ellipse = golf_core::geometry::Ellipse::full(2., 1.5).expect("an ellipse");
        let sections = vec![
            golf_core::geometry::LoftSection {
                curve: golf_core::geometry::Curve::Circle(circle),
                isometry: golf_spaces::Rigid::IDENTITY,
                range: (0., circle.period()),
            },
            golf_core::geometry::LoftSection {
                curve: golf_core::geometry::Curve::Ellipse(ellipse),
                isometry: golf_spaces::Rigid::new(golf_spaces::Isometry3::translation(0., 0., 4.))
                    .expect("a placement"),
                range: (0., ellipse.period()),
            },
        ];
        let loft = golf_core::geometry::Loft::new(sections, vec![0., 4.], TAU, true, None)
            .expect("a loft");
        let loft = Surface::from(loft);
        // Starting half a turn round, so the greatest is inside the range of `u`.
        let domain = [UVmm::new(PI, 0.), UVmm::new(3. * PI, 4.)];
        for (d, at) in [(Vector3::X, 2. * PI), (-Vector3::X, PI)] {
            let far = loft
                .farthest_along(&d, domain)
                .found
                .expect("points along the sides");
            assert_eq!(far.kind, StationaryKind::Boundary);
            assert!(
                (far.value - 3.).abs() <= ROUNDING * 10.,
                "{d:?}: {}",
                far.value
            );
            assert!((far.at.v()).abs() <= ROUNDING * 10., "{d:?}: {:?}", far.at);
            assert!(
                (far.at.u() - at).abs() <= ROUNDING * 10.,
                "{d:?}: {:?}",
                far.at
            );
        }
    }

    /// A torus of radii 3 and 1 over a quarter turn of `u` and all of `v`: `v` goes round, so only
    /// the tube circles at the ends of `u` are sides. Along `d` the torus rises least far from the
    /// tube circle at `u = 0`, where the greatest is `0.48 · 3 + |(0.48, 0.6)|`; against `d`, at
    /// the other, where the greatest is `0.64 · 3 + |(0.64, 0.6)|`.
    #[test]
    fn a_quarter_torus_is_farthest_along_a_direction_on_its_tube_circles() {
        let torus = Surface::Torus(Torus::new(3., 1.).expect("a valid torus"));
        let domain = [UVmm::new(0., 0.), UVmm::new(FRAC_PI_2 * 3., TAU)];
        let d = Vector3::new(0.48, -0.64, 0.6);
        for (along, at_u, value) in [
            (d, 0., 1.44 + 0.48_f64.hypot(0.6)),
            (
                Vector3::new(-0.48, 0.64, 0.6),
                FRAC_PI_2 * 3.,
                1.92 + 0.64_f64.hypot(0.6),
            ),
        ] {
            let far = torus
                .farthest_along(&along, domain)
                .found
                .expect("points along the sides");
            assert_eq!(far.kind, StationaryKind::Boundary, "{along:?}");
            assert!(
                (far.value - value).abs() <= ROUNDING * 10.,
                "{along:?}: {} is not {value}",
                far.value
            );
            assert!(
                (far.at.u() - at_u).abs() <= ROUNDING * 10.,
                "{along:?}: {:?}",
                far.at
            );
        }
    }

    /// A cylinder of radius 1 from height -1 to 1 over a whole turn: `u` goes round, so its sides
    /// are its rims, where it is farthest along a direction oblique to its axis, at
    /// `±(0.6 · 1 + 0.8)`.
    #[test]
    fn a_whole_turn_of_a_cylinder_is_farthest_along_an_oblique_direction_on_its_rims() {
        let cylinder = Surface::Cylinder(Cylinder::new(1.).expect("a valid cylinder"));
        let domain = [UVmm::new(0., -1.), UVmm::new(TAU, 1.)];
        let d = Vector3::new(0., 0.8, 0.6);
        for (along, rim) in [(d, 1.), (-d, -1.)] {
            let far = cylinder
                .farthest_along(&along, domain)
                .found
                .expect("points on the rims");
            assert_eq!(far.kind, StationaryKind::Boundary, "{along:?}");
            assert!(
                (far.value - 1.4).abs() <= ROUNDING * 10.,
                "{along:?}: {}",
                far.value
            );
            assert!(
                (cylinder.point(far.at) - Point3::new(0., rim, rim)).length() <= ROUNDING * 10.,
                "{along:?}: {:?}",
                far.at
            );
        }
    }

    /// The zeros of the distance from the origin less 1.2 on a cylinder of radius 1, from height
    /// -1 to 1 over a whole turn, are the circles at heights `±√0.44`, which go all the way round:
    /// each has a point where it crosses the line where `u` starts. On a torus of radii 3 and 1
    /// over whole turns of both, the zeros of the distance from the origin less 3 are the circles
    /// at `v = ±acos(-1/6)`.
    #[test]
    fn points_at_a_distance_are_found_on_curves_that_go_all_the_way_round() {
        let cylinder = Surface::Cylinder(Cylinder::new(1.).expect("a valid cylinder"));
        let torus = Surface::Torus(Torus::new(3., 1.).expect("a valid torus"));
        let tube = (-1. / 6_f64).acos();
        for (surface, domain, r, along_v) in [
            (
                &cylinder,
                [UVmm::new(0., -1.), UVmm::new(TAU, 1.)],
                1.2,
                0.44_f64.sqrt(),
            ),
            (
                &torus,
                [UVmm::new(0., 0.), UVmm::new(TAU * 3., TAU)],
                3.,
                tube,
            ),
        ] {
            let found = surface.at_distance(&Point3::ZERO, r, domain).found;
            for s in &found {
                assert!(
                    (surface.point(s.at).length() - r).abs() <= ROUNDING * 10.,
                    "{s:?}"
                );
            }
            assert_eq!(found.len(), 2, "{found:?}");
            let mut heights = found
                .iter()
                .map(|s| s.at.v())
                .map(|v| match v > PI {
                    true => v - TAU,
                    false => v,
                })
                .collect::<Vec<_>>();
            heights.sort_by(f64::total_cmp);
            assert!(
                (heights[0] + along_v).abs() <= ROUNDING * 10.,
                "{heights:?}"
            );
            assert!(
                (heights[1] - along_v).abs() <= ROUNDING * 10.,
                "{heights:?}"
            );
        }
    }

    /// A sphere of radius 2, as a sphere and turned from a half circle that ends on the axis, from
    /// points 3 from the axis and 0.5 up at several angles: each pole is a point of the side it
    /// collapses to, at `√(3² + 2.5²)` below, the greatest in the point's half-plane, and at
    /// `√(3² + 1.5²)` above; the greatest of all is opposite the point, at `√(3² + 0.5²) + 2`.
    #[test]
    fn a_sphere_is_farthest_from_a_point_at_its_pole_from_every_angle() {
        let sphere = Surface::Sphere(Sphere::new(2.).expect("a valid sphere"));
        let half = Circle::new(2., TAU).expect("a half circle");
        let down = golf_spaces::Isometry2::from_parts(
            golf_spaces::Vector2::ZERO,
            golf_spaces::Rotation2::new(-FRAC_PI_2),
        );
        let turned =
            golf_core::geometry::Revolution::new(Curve::Circle(half), down).expect("a profile");
        let scale = turned.u_scale();
        let turned = Surface::from(turned);
        for (surface, domain) in [
            (&sphere, [UVmm::new(0., -PI), UVmm::new(TAU * 2., PI)]),
            (&turned, [UVmm::new(0., 0.), UVmm::new(TAU * scale, TAU)]),
        ] {
            for degrees in [0., 90., -90., 180., -45.] {
                let (sin, cos) = (degrees * PI / 180_f64).sin_cos();
                let p = Point3::new(3. * cos, 3. * sin, 0.5);
                let found = surface.stationary(Objective::DistanceTo(p), domain).found;
                for (pole, value) in [(-2., 15.25_f64.sqrt()), (2., 11.25_f64.sqrt())] {
                    let at_pole = found
                        .iter()
                        .find(|s| {
                            (surface.point(s.at) - Point3::new(0., 0., pole)).length()
                                <= ROUNDING * 10.
                        })
                        .unwrap_or_else(|| {
                            panic!("{degrees}: no point at the pole {pole}: {found:?}")
                        });
                    assert_eq!(at_pole.kind, StationaryKind::Boundary, "{degrees}");
                    assert!(
                        (at_pole.value - value).abs() <= ROUNDING * 10.,
                        "{degrees}: {at_pole:?}"
                    );
                }
                let far = found
                    .iter()
                    .map(|s| s.value)
                    .fold(f64::NEG_INFINITY, f64::max);
                assert!(
                    (far - 9.25_f64.sqrt() - 2.).abs() <= ROUNDING * 10.,
                    "{degrees}: {far}"
                );
            }
        }
    }

    /// A torus turned from a whole circle of radius 0.5 two from the axis: the profile closes on
    /// itself, so the line where it starts is not a side and no point is on a side. From
    /// `(1, 0, 0.5)`, the points where the distance is stationary are those of the torus, in the
    /// plane through the axis and the point, `|q - c| ± 0.5` from each centre `c` of the tube.
    #[test]
    fn a_torus_turned_from_a_whole_circle_has_its_four_normal_points_and_no_sides() {
        let circle = Circle::new(0.5, TAU * 0.5).expect("a whole circle");
        let turned = golf_core::geometry::Revolution::new(
            Curve::Circle(circle),
            golf_spaces::Isometry2::translation(2., 0.),
        )
        .expect("a profile");
        let domain = [
            UVmm::new(0., 0.),
            UVmm::new(TAU * turned.u_scale(), TAU * 0.5),
        ];
        let turned = Surface::from(turned);
        let found = turned
            .stationary(Objective::DistanceTo(Point3::new(1., 0., 0.5)), domain)
            .found;
        let (near, far) = (1.25_f64.sqrt(), 9.25_f64.sqrt());
        assert_values(
            &values_and_kinds(&found),
            &[
                (near - 0.5, StationaryKind::Minimum),
                (near + 0.5, StationaryKind::Saddle),
                (far - 0.5, StationaryKind::Saddle),
                (far + 0.5, StationaryKind::Maximum),
            ],
        );
    }

    #[test]
    fn a_plane_meets_a_sphere_about_a_point_where_u_is_least_and_greatest() {
        let plane = Surface::Plane(golf_core::geometry::Plane);
        let domain = [UVmm::new(-10., -10.), UVmm::new(10., 10.)];
        let p = Point3::new(1., 2., 3.);
        let mut roots = plane
            .at_distance(&p, 5., domain)
            .found
            .into_iter()
            .map(|s| s.at.0)
            .collect::<Vec<_>>();
        roots.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!(roots.len(), 2, "{roots:?}");
        assert!((roots[0] - golf_spaces::Point2::new(-3., 2.)).length() <= ROUNDING * 10.);
        assert!((roots[1] - golf_spaces::Point2::new(5., 2.)).length() <= ROUNDING * 10.);
        let foot = plane.normal_points(&p, domain).found;
        assert_values(&values_and_kinds(&foot), &[(3., StationaryKind::Minimum)]);
    }

    #[test]
    fn points_at_a_distance_on_a_random_patch_are_at_that_distance() {
        let mut random = Random(0x6a09_e667_f3bc_c909);
        let surface = random_patch(&mut random, true);
        let p = Point3::new(1.5, 1.5, 0.5);
        let found = surface.at_distance(&p, 1., UNIT).found;
        assert!(!found.is_empty());
        for s in found {
            assert!(
                ((surface.point(s.at) - p).length() - 1.).abs() <= ROUNDING * 4.,
                "{s:?}"
            );
        }
    }

    #[test]
    fn a_crease_of_a_nurbs_is_searched_as_a_side_is() {
        // A tent: z rises from 0 to 1 at u = ½ and falls back, straight both ways.
        let u = KnotVector::new(vec![0., 0., 0.5, 1., 1.], 1, false).expect("knots with a crease");
        let v = KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("clamped knots");
        let points = [(0., 0.), (1., 1.), (2., 0.)]
            .into_iter()
            .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
            .collect();
        let nurbs = golf_core::nurbs::SplineSurface::new(u, v, points, None).expect("a valid net");
        let tent = Surface::Nurbs(NurbsSurface::new(nurbs));
        let top = tent
            .farthest_along(&Vector3::Z, UNIT)
            .found
            .expect("a highest point");
        assert_eq!(top.kind, StationaryKind::Boundary);
        assert!((top.value - 1.).abs() <= ROUNDING);
        assert!((top.at.u() - 0.5).abs() <= ROUNDING);
    }

    #[test]
    fn a_local_solve_finds_the_nearest_points_of_a_plane_and_a_sphere() {
        let plane = Placed::new(
            Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::IDENTITY,
        );
        // Turned so that its poles are along y, away from its lowest point, at u = 3π/2 and v = 0.
        let sphere = Placed::new(
            Surface::Sphere(Sphere::new(1.).expect("a valid sphere")),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::new(1., 2., 5.),
                golf_spaces::real::rotation3(Vector3::X, FRAC_PI_2),
            ))
            .expect("a rigid placement"),
        );
        let domains = [
            [UVmm::new(-10., -10.), UVmm::new(10., 10.)],
            [UVmm::new(0., -FRAC_PI_2), UVmm::new(TAU, FRAC_PI_2)],
        ];
        let guesses = [UVmm::new(0.5, 1.5), UVmm::new(4.5, 0.2)];
        let [on_plane, on_sphere] =
            stationary_pair(&plane, &sphere, PairObjective::Distance, domains, guesses)
                .expect("a pair of nearest points");
        assert!((plane.point(on_plane) - Point3::new(1., 2., 0.)).length() <= ROUNDING * 10.);
        assert!((sphere.point(on_sphere) - Point3::new(1., 2., 4.)).length() <= ROUNDING * 10.);
        let along = stationary_pair(
            &plane,
            &sphere,
            PairObjective::Along(Vector3::Z),
            domains,
            guesses,
        )
        .expect("a pair along z");
        let gap = sphere.point(along[1]) - plane.point(along[0]);
        assert!((gap - Vector3::new(0., 0., 4.)).length() <= ROUNDING * 10.);
    }

    #[test]
    fn a_local_solve_along_a_direction_from_a_plane_to_itself_finds_the_guess() {
        let place = Isometry3::from_parts(
            Vector3::new(0.78, 3.47, -2.92),
            golf_spaces::real::rotation3(Vector3::new(-0.95, -0.32, 0.).normalize(), 1.1),
        );
        let plane = Placed::new(
            Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::new(place).expect("a rigid motion"),
        );
        let domain = [UVmm::new(-0.42, -2.6), UVmm::new(1.44, 0.27)];
        let guess = UVmm::new(0.38, -0.66);
        let along = PairObjective::Along(Vector3::new(-0.62, 0.2, 0.82));
        let found = stationary_pair(&plane, &plane, along, [domain, domain], [guess, guess]);
        assert_eq!(found, Some([guess, guess]));
    }

    #[test]
    fn a_local_solve_refuses_points_that_meet_outside_the_domains() {
        // The planes meet along x = 1.3 on the first, outside its domain but within the reach the
        // steps may take past it.
        let first = Placed::new(
            Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::IDENTITY,
        );
        let second = Placed::new(
            Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(
                Vector3::new(1.3, 0., 0.),
                golf_spaces::real::rotation3(Vector3::Y, FRAC_PI_2),
            ))
            .expect("a rigid motion"),
        );
        let domain = [UVmm::new(-1., -1.), UVmm::new(1., 1.)];
        let found = stationary_pair(
            &first,
            &second,
            PairObjective::Distance,
            [domain, domain],
            [UVmm::new(0., 0.); 2],
        );
        assert_eq!(found, None);
    }

    /// A curve in space of degree `degree` with these knots and control points.
    fn space_nurbs(degree: usize, knots: Vec<f64>, points: Vec<Point3>) -> Curve {
        let knots = KnotVector::new(knots, degree, false).expect("clamped knots");
        let nurbs = golf_core::nurbs::Spline::new(knots, points, None).expect("a valid net");
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(nurbs).expect("a valid curve"))
    }

    /// The distance from `curve`'s point at `t` to its nearest point of `surface` over `domain`.
    fn nearest_distance(curve: &Curve, t: f64, surface: &Surface, domain: [UVmm; 2]) -> f64 {
        let p = curve.point(Umm(t));
        surface
            .stationary(Objective::DistanceTo(p), domain)
            .found
            .into_iter()
            .map(|s| s.value)
            .fold(f64::INFINITY, f64::min)
    }

    /// Checks that `found` is at the distance of its curve point from its foot, and that this is
    /// the curve point's nearest distance from `surface`.
    fn assert_consistent(found: &Greatest, curve: &Curve, surface: &Surface, domain: [UVmm; 2]) {
        let size = 4.;
        let gap = (curve.point(found.at) - surface.point(found.foot)).length();
        assert!(
            (gap - found.distance).abs() <= ROUNDING * size,
            "{found:?} is not the distance to its foot, {gap}"
        );
        let nearest = nearest_distance(curve, found.at.0, surface, domain);
        assert!(
            (nearest - found.distance).abs() <= ROUNDING * size,
            "{found:?} is not the nearest distance {nearest}"
        );
    }

    /// Checks that `found` is within the tolerance below `greatest`.
    fn assert_greatest(found: &Greatest, greatest: f64) {
        assert!(
            found.distance <= greatest + ROUNDING * 4.
                && found.distance >= greatest - GREATEST_TOLERANCE,
            "{found:?} is not within the tolerance of {greatest}"
        );
    }

    fn plane_and_domain() -> (Surface, [UVmm; 2]) {
        let domain = [UVmm::new(-10., -10.), UVmm::new(10., 10.)];
        (Surface::Plane(golf_core::geometry::Plane), domain)
    }

    #[test]
    fn the_greatest_distance_from_an_arch_to_a_plane_is_at_its_top() {
        let arch = space_nurbs(
            2,
            vec![0., 0., 0., 1., 1., 1.],
            vec![
                Point3::new(0., 0., 1.),
                Point3::new(1., 0., 3.),
                Point3::new(2., 0., 1.),
            ],
        );
        let (plane, domain) = plane_and_domain();
        let greatest = greatest_distance(&arch, (0., 1.), &plane, domain, GREATEST_TOLERANCE)
            .expect("a greatest distance");
        assert_greatest(&greatest, 2.);
        // The height is 2 - 4 (t - 1/2)², so a height within the tolerance of 2 is at most half
        // the tolerance's square root from the top.
        assert!((greatest.at.0 - 0.5).abs() <= (GREATEST_TOLERANCE / 4.).sqrt() + ROUNDING);
        assert_consistent(&greatest, &arch, &plane, domain);
    }

    #[test]
    fn the_greatest_distance_from_a_line_to_a_plane_at_an_angle_is_at_its_far_end() {
        let line = space_nurbs(
            1,
            vec![0., 0., 1., 1.],
            vec![Point3::new(-1., 0.5, 1.), Point3::new(3., -0.5, 3.)],
        );
        let (plane, domain) = plane_and_domain();
        let greatest = greatest_distance(&line, (0., 1.), &plane, domain, GREATEST_TOLERANCE)
            .expect("a greatest distance");
        assert!((greatest.distance - 3.).abs() <= ROUNDING * 4.);
        assert!((greatest.at.0 - 1.).abs() <= ROUNDING);
        assert!((greatest.foot.0 - golf_spaces::Point2::new(3., -0.5)).length() <= ROUNDING * 4.);
    }

    #[test]
    fn an_arc_is_at_one_distance_from_a_cylinder_about_its_axis() {
        let arc = Curve::Circle(Circle::new(2., PI).expect("a valid arc"));
        let cylinder = Surface::Cylinder(Cylinder::new(1.).expect("a valid cylinder"));
        let domain = [UVmm::new(0., -1.), UVmm::new(TAU, 1.)];
        let greatest = greatest_distance(&arc, (0., PI), &cylinder, domain, GREATEST_TOLERANCE)
            .expect("a greatest distance");
        assert!((greatest.distance - 1.).abs() <= ROUNDING * 4.);
        assert!((0. ..=PI).contains(&greatest.at.0));
        assert_consistent(&greatest, &arc, &cylinder, domain);
    }

    #[test]
    fn a_narrow_bump_between_samples_is_the_greatest_distance() {
        // `x` is `t`: the control points are at the knots' Greville abscissae. From 0.2 to 0.3 the
        // height is 0.6. The one control point raised to 1 makes a bump from 0.502 to 0.514,
        // 0.75 high at 0.508 and 0.5 high at the knots inside it.
        let knots = vec![
            0., 0., 0., 0.1, 0.2, 0.3, 0.4, 0.502, 0.506, 0.51, 0.514, 0.6, 0.7, 0.8, 0.9, 1., 1.,
            1.,
        ];
        let heights = [
            0., 0.6, 0.6, 0.6, 0.6, 0., 0., 1., 0., 0., 0., 0., 0., 0., 0.,
        ];
        let points = heights
            .iter()
            .enumerate()
            .map(|(i, &z)| Point3::new((knots[i + 1] + knots[i + 2]) / 2., 0., z))
            .collect();
        let curve = space_nurbs(2, knots, points);
        let (plane, domain) = plane_and_domain();
        let greatest = greatest_distance(&curve, (0., 1.), &plane, domain, GREATEST_TOLERANCE)
            .expect("a greatest distance");
        assert_greatest(&greatest, 0.75);
        assert!(
            (0.502..=0.514).contains(&greatest.at.0),
            "{greatest:?} is not on the bump"
        );
        assert_consistent(&greatest, &curve, &plane, domain);
    }

    #[test]
    fn the_greatest_distance_from_random_curves_to_random_patches_is_beyond_every_sample() {
        let mut random = Random(0x4cf5_ad43_2745_937f);
        for case in 0..8 {
            let surface = random_patch(&mut random, case % 2 == 1);
            let points = (0..6)
                .map(|_| {
                    Point3::new(
                        random.between(0., 3.),
                        random.between(0., 3.),
                        random.between(-2., 2.),
                    )
                })
                .collect();
            let knots = vec![0., 0., 0., 0., 0.3, 0.7, 1., 1., 1., 1.];
            let curve = space_nurbs(3, knots, points);
            let greatest = greatest_distance(&curve, (0., 1.), &surface, UNIT, GREATEST_TOLERANCE)
                .expect("a greatest distance");
            let sampled = (0..=CURVE_SAMPLES)
                .map(|k| nearest_distance(&curve, k as f64 / CURVE_SAMPLES as f64, &surface, UNIT))
                .fold(f64::NEG_INFINITY, f64::max);
            assert!(
                greatest.distance >= sampled - GREATEST_TOLERANCE,
                "case {case}: {greatest:?} is below the sampled {sampled}"
            );
            assert_consistent(&greatest, &curve, &surface, UNIT);
        }
    }

    /// The polyline through `points`, one span between each two, with knots 0, 1, 2 and so on.
    fn polyline(points: &[Point3]) -> golf_core::nurbs::Spline {
        let last = (points.len() - 1) as f64;
        let knots = std::iter::once(0.)
            .chain((0..points.len()).map(|k| k as f64))
            .chain(std::iter::once(last))
            .collect();
        golf_core::nurbs::Spline::new(
            KnotVector::new(knots, 1, false).expect("clamped linear knots"),
            points.to_vec(),
            None,
        )
        .expect("one point per knot")
    }

    /// The surface `a(s) - b(t)` of two curves.
    fn difference(a: &golf_core::nurbs::Spline, b: &golf_core::nurbs::Spline) -> Surface {
        let nurbs = golf_core::nurbs::SplineSurface::difference(a, b).expect("two valid curves");
        Surface::Nurbs(NurbsSurface::new(nurbs))
    }

    /// On the difference of the x axis from -2 to 2 and the line through `(0, 0, 1)` along y from -2
    /// to 2, `|a(s) - b(t)|` is `sqrt(s² + t² + 1)`: least, 1, at the common normal `s = t = 0`;
    /// greatest, 3, at the corners; and 2 on the circle `s² + t² = 3`, whose `s` is least and
    /// greatest at `(∓√3, 0)` and which meets the sides `s = ±2` nowhere and `t = ±2` nowhere.
    #[test]
    fn the_difference_of_two_skew_lines_has_their_common_normal_farthest_pair_and_pairs_at_a_distance()
     {
        let a = polyline(&[Point3::new(-2., 0., 0.), Point3::new(2., 0., 0.)]);
        let b = polyline(&[Point3::new(0., -2., 1.), Point3::new(0., 2., 1.)]);
        let d = difference(&a, &b);
        let domain = [UVmm::new(0., 0.), UVmm::new(1., 1.)];
        let found = d
            .stationary(Objective::DistanceTo(Point3::ZERO), domain)
            .found;
        let inside = found
            .iter()
            .filter(|s| s.kind != StationaryKind::Boundary)
            .collect::<Vec<_>>();
        let [normal] = inside[..] else {
            panic!("one common normal, not {inside:?}");
        };
        assert_eq!(normal.kind, StationaryKind::Minimum);
        assert!((normal.value - 1.).abs() <= ROUNDING * 4.);
        assert!((normal.at.0 - golf_spaces::Point2::new(0.5, 0.5)).length() <= ROUNDING * 4.);
        let farthest = d
            .farthest(&Point3::ZERO, domain)
            .found
            .expect("the corners are farthest");
        assert!((farthest.value - 3.).abs() <= ROUNDING * 4.);

        let at_two = d.at_distance(&Point3::ZERO, 2., domain).found;
        let mut s = at_two
            .iter()
            .map(|r| {
                assert!((r.at.v() - 0.5).abs() <= ROUNDING * 4., "{r:?}");
                4. * r.at.u() - 2.
            })
            .collect::<Vec<_>>();
        s.sort_by(f64::total_cmp);
        let [least, greatest] = s[..] else {
            panic!("two points where s is least and greatest, not {at_two:?}");
        };
        assert!((least + 3_f64.sqrt()).abs() <= ROUNDING * 4.);
        assert!((greatest - 3_f64.sqrt()).abs() <= ROUNDING * 4.);
    }

    /// The nearest pair of a polyline with a corner at `(0, 1, 0)` and a segment along x at
    /// `y = 3` is the corner and the segment's middle, 2 apart: the feet of the segment's points
    /// on both lines the polyline is made of are past the corner, so the least distance is on the
    /// crease of the difference along the corner's knot.
    #[test]
    fn the_nearest_pair_at_a_corner_of_a_curve_is_on_the_crease_of_the_difference() {
        let a = polyline(&[
            Point3::new(-1., 0., 0.),
            Point3::new(0., 1., 0.),
            Point3::new(1., 0., 0.),
        ]);
        let b = polyline(&[Point3::new(-0.5, 3., 0.), Point3::new(0.5, 3., 0.)]);
        let d = difference(&a, &b);
        let domain = [UVmm::new(0., 0.), UVmm::new(2., 1.)];
        let least = d
            .stationary(Objective::DistanceTo(Point3::ZERO), domain)
            .found
            .into_iter()
            .min_by(|x, y| x.value.total_cmp(&y.value))
            .expect("a nearest pair");
        assert!((least.value - 2.).abs() <= ROUNDING * 4.);
        assert!((least.at.0 - golf_spaces::Point2::new(1., 0.5)).length() <= ROUNDING * 4.);
    }

    /// The x axis from -1 to 1 and the quarter of the unit circle about `(0, 3, 0)` below its
    /// centre, in one plane, have one common normal, from `(0, 0, 0)` to `(0, 2, 0)`, 2 long. The
    /// curves' tangents there are parallel, so the difference has no normal there, though neither
    /// derivative is zero: the point is a minimum, not a point of a collapsed side.
    #[test]
    fn a_common_normal_of_two_curves_in_one_plane_is_a_minimum_of_their_difference() {
        let a = polyline(&[Point3::new(-1., 0., 0.), Point3::new(1., 0., 0.)]);
        let b = golf_core::nurbs::Spline::arc(
            Point3::new(0., 3., 0.),
            [Vector3::X, Vector3::Y],
            1.25 * PI,
            1.75 * PI,
            false,
        )
        .expect("a quarter turn");
        let d = difference(&a, &b);
        let domain = [UVmm::new(0., 0.), UVmm::new(1., 1.)];
        let inside = d
            .stationary(Objective::DistanceTo(Point3::ZERO), domain)
            .found
            .into_iter()
            .filter(|s| s.kind != StationaryKind::Boundary)
            .collect::<Vec<_>>();
        let [normal] = inside[..] else {
            panic!("one common normal, not {inside:?}");
        };
        assert_eq!(normal.kind, StationaryKind::Minimum);
        assert!((normal.value - 2.).abs() <= ROUNDING * 4.);
        // The arc is symmetric about its middle, so the middle is at the middle of its knots.
        assert!((normal.at.0 - golf_spaces::Point2::new(0.5, 0.5)).length() <= ROUNDING * 4.);
    }

    /// Two copies of a planar cubic loop a thousandth apart, seen along a direction: the greatest
    /// of their difference with its part along the direction taken out is at least that of
    /// samples, with every isolated point found, though the boxes that hold the points run along
    /// the curve where the surface has no normal.
    #[test]
    fn the_farthest_pair_of_two_loops_seen_along_a_direction_is_beyond_every_sample() {
        let loop_from = |start: Vector3| {
            let d1 = Vector3::new(-47.95634900482637, -22.663498745023425, 34.37713751122867);
            let d2 = Vector3::new(-46.49756379951641, 43.70579610385788, 16.361810002164503);
            golf_core::nurbs::Spline::bezier(vec![start, start + d1 / 3., start - d2 / 3., start])
                .expect("four points")
        };
        let a = loop_from(Vector3::new(
            -39.36669888783345,
            8.032562017770417,
            -40.74118254232549,
        ));
        let b = loop_from(Vector3::new(
            -39.36643590269502,
            8.033391302155621,
            -40.742003999022394,
        ));
        let n =
            Vector3::new(0.10966136526450898, 0.905746358057852, -0.40938724923141123).normalize();
        let d = golf_core::nurbs::SplineSurface::difference(&a, &b).expect("two valid curves");
        let net = d
            .homogeneous()
            .iter()
            .map(|h| golf_core::nurbs::Homogeneous {
                weighted: h.weighted - n * h.weighted.dot(n),
                weight: h.weight,
            })
            .collect();
        let seen = golf_core::nurbs::SplineSurface::from_homogeneous(
            d.u_knots().clone(),
            d.v_knots().clone(),
            net,
        )
        .expect("the same knots");
        let surface = Surface::Nurbs(NurbsSurface::new(seen));
        let greatest = surface
            .farthest(&Point3::ZERO, UNIT)
            .found
            .expect("a farthest pair");
        let sampled = (0..=SAMPLES * SAMPLES)
            .map(|k| {
                let uv = UVmm::new(
                    (k / SAMPLES) as f64 / SAMPLES as f64,
                    (k % SAMPLES) as f64 / SAMPLES as f64,
                );
                surface.point(uv).length()
            })
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            greatest.value >= sampled,
            "{greatest:?} is below the sampled {sampled}"
        );
        assert_eq!(greatest.kind, StationaryKind::Maximum);
        // Each point is given once, also near the origin, where several boxes find it: no two
        // within twice the parameters' rounding of a solve, the error of each copy of a point.
        let parameters = rounding::size_of([UNIT[0].0, UNIT[1].0]);
        let merge = 2.
            * rounding::solved(
                parameters,
                rounding::stop(rounding::of(parameters), parameters),
            );
        let found = surface
            .stationary(Objective::DistanceTo(Point3::ZERO), UNIT)
            .found;
        for (k, a) in found.iter().enumerate() {
            for b in &found[k + 1..] {
                assert!(
                    (a.at.0 - b.at.0).length() > merge,
                    "{a:?} and {b:?} are one point"
                );
            }
        }
    }

    /// The zigzag through `(0, -2)`, `(2, -1)`, `(0, 0)`, `(2, 1)` and `(0, 2)` and the line
    /// `x = 3` from `y = -5` to 5 are 1.5 apart, with the gap normal to the line, where each of the
    /// zigzag's four pieces crosses `x = 1.5`: at `s` 0.75, 1.25, 2.75 and 3.25, the line at the
    /// same `y`. The gap is `(-1.5, 0, 0)` at all four, one point of the difference, but four
    /// pairs of points of the curves.
    #[test]
    fn pairs_at_a_distance_with_the_same_gap_are_each_found_on_the_difference() {
        let a = polyline(&[
            Point3::new(0., -2., 0.),
            Point3::new(2., -1., 0.),
            Point3::new(0., 0., 0.),
            Point3::new(2., 1., 0.),
            Point3::new(0., 2., 0.),
        ]);
        let b = polyline(&[Point3::new(3., -5., 0.), Point3::new(3., 5., 0.)]);
        let d = difference(&a, &b);
        let domain = [UVmm::new(0., 0.), UVmm::new(4., 1.)];
        let mut inside = d
            .at_distance(&Point3::ZERO, 1.5, domain)
            .found
            .into_iter()
            .filter(|r| r.at.u() > 0. && r.at.u() < 4. && r.at.v() > 0. && r.at.v() < 1.)
            .map(|r| r.at.0)
            .collect::<Vec<_>>();
        inside.sort_by(|p, q| p.x.total_cmp(&q.x));
        let expected = [(0.75, -1.25), (1.25, -0.75), (2.75, 0.75), (3.25, 1.25)]
            .map(|(s, y)| golf_spaces::Point2::new(s, (y + 5.) / 10.));
        assert_eq!(inside.len(), expected.len(), "{inside:?}");
        for (found, expected) in inside.iter().zip(expected) {
            assert!(
                (*found - expected).length() <= ROUNDING * 4.,
                "{found:?} is not {expected:?}"
            );
        }
    }

    /// The coefficients in powers of `u` of `Σ d_m (a u + b)^m`.
    fn in_powers_of_u(d: &[f64], a: f64, b: f64) -> Vec<f64> {
        let binomial =
            |n: usize, k: usize| (0..k).fold(1., |c, i| c * (n - i) as f64 / (i + 1) as f64);
        (0..d.len())
            .map(|k| {
                (k..d.len())
                    .map(|m| d[m] * binomial(m, k) * a.powi(k as i32) * b.powi((m - k) as i32))
                    .sum()
            })
            .collect()
    }

    /// The Bernstein coefficients of the polynomial whose coefficients in powers of `u` are
    /// `powers`, of its degree.
    fn bernstein(powers: &[f64]) -> Vec<f64> {
        let n = powers.len() - 1;
        let binomial =
            |n: usize, k: usize| (0..k).fold(1., |c, i| c * (n - i) as f64 / (i + 1) as f64);
        (0..=n)
            .map(|i| {
                (0..=i)
                    .map(|k| binomial(i, k) / binomial(n, k) * powers[k])
                    .sum()
            })
            .collect()
    }

    /// The Bézier patch over `[0, 1]²` of the points `(u, v, f(u) + g(v))`, for the polynomials
    /// whose Bernstein coefficients are `f` and `g`.
    fn graph(f: &[f64], g: &[f64]) -> Surface {
        let knots = |n: usize| {
            let knots = [vec![0.; n + 1], vec![1.; n + 1]].concat();
            KnotVector::new(knots, n, false).expect("clamped knots")
        };
        let (n, m) = (f.len() - 1, g.len() - 1);
        let points = (0..=n)
            .flat_map(|i| (0..=m).map(move |j| (i, j)))
            .map(|(i, j)| Point3::new(i as f64 / n as f64, j as f64 / m as f64, f[i] + g[j]))
            .collect();
        let nurbs = golf_core::nurbs::SplineSurface::new(knots(n), knots(m), points, None)
            .expect("a valid net");
        Surface::Nurbs(NurbsSurface::new(nurbs))
    }

    /// The stationary points inside of the height of `graph(f, g)`, which must be `expected`, with
    /// their kinds: each within the rounding of the largest height
    /// coefficient over how much the heights curve along `u` and `v` there, at least ½.
    fn assert_heights_stationary(f: &[f64], g: &[f64], expected: &[(f64, f64, StationaryKind)]) {
        let surface = graph(f, g);
        let largest = f.iter().chain(g).fold(0., |m: f64, c| m.max(c.abs()));
        let within = 2. * rounding::over(16, largest);
        let inside = surface
            .stationary(Objective::Along(Vector3::Z), UNIT)
            .found
            .into_iter()
            .filter(|s| s.kind != StationaryKind::Boundary)
            .collect::<Vec<_>>();
        assert_eq!(inside.len(), expected.len(), "{inside:?}");
        for &(u, v, kind) in expected {
            let at = golf_spaces::Point2::new(u, v);
            let near = inside
                .iter()
                .filter(|s| (s.at.0 - at).abs().max_element() <= within)
                .collect::<Vec<_>>();
            let [found] = near[..] else {
                panic!("not one point at ({u}, {v}) in {inside:?}");
            };
            assert_eq!(found.kind, kind, "{found:?}");
        }
    }

    /// The height `((u - ½)² - δ²)² / (8 δ²) + (v - ½)²`, for `δ` a two-hundredth, is least at
    /// `u = ½ ± δ`, both in any part that holds the saddle at `u = ½` between them.
    #[test]
    fn two_minima_either_side_of_a_saddle_are_each_found() {
        let delta: f64 = 0.005;
        let scale = 1. / (8. * delta * delta);
        let quartic = [delta.powi(4), 0., -2. * delta * delta, 0., 1.].map(|c| c * scale);
        let f = bernstein(&in_powers_of_u(&quartic, 1., -0.5));
        let g = bernstein(&in_powers_of_u(&[0., 0., 1.], 1., -0.5));
        assert_heights_stationary(
            &f,
            &g,
            &[
                (0.5 - delta, 0.5, StationaryKind::Minimum),
                (0.5, 0.5, StationaryKind::Saddle),
                (0.5 + delta, 0.5, StationaryKind::Minimum),
            ],
        );
    }

    /// The height `T(2u - 1) + T(2v - 1)`, for the Chebyshev polynomial `T(t) = cos(9 acos t)`,
    /// is stationary where `2u - 1` and `2v - 1` are each `cos(k π / 9)` for `k` from 1 to 8:
    /// sixty-four points of one Bézier patch, many in each part of it. `T` is `(-1)^k` there, so
    /// they are greatest where both `k` are even, least where both are odd, and saddles otherwise.
    #[test]
    fn sixty_four_stationary_points_of_one_patch_are_each_found() {
        // `T(t) = 256 t⁹ - 576 t⁷ + 432 t⁵ - 120 t³ + 9 t`.
        let chebyshev = [0., 9., 0., -120., 0., 432., 0., -576., 0., 256.];
        let f = bernstein(&in_powers_of_u(&chebyshev, 2., -1.));
        let at = |k: usize| (1. + (k as f64 * PI / 9.).cos()) / 2.;
        let expected = (1..=8)
            .flat_map(|k| (1..=8).map(move |l| (k, l)))
            .map(|(k, l)| {
                let kind = match (k % 2, l % 2) {
                    (0, 0) => StationaryKind::Maximum,
                    (1, 1) => StationaryKind::Minimum,
                    _ => StationaryKind::Saddle,
                };
                (at(k), at(l), kind)
            })
            .collect::<Vec<_>>();
        assert_heights_stationary(&f, &f, &expected);
    }

    /// The height `(u - v)²` over `[0, 1]²` is least all along the diagonal, so the parts that
    /// may hold its stationary points are crowded along it; the bowl `(u - ½)² + (v - ½)²` has
    /// one stationary point, and its parts are not crowded.
    #[test]
    fn a_line_of_stationary_points_is_crowded_and_one_point_is_not() {
        let knots =
            || KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false).expect("clamped knots");
        // The Bernstein coefficients of `t²` and of `t`.
        let (square, linear) = ([0., 0., 1.], [0., 0.5, 1.]);
        let points = (0..3)
            .flat_map(|i| (0..3).map(move |j| (i, j)))
            .map(|(i, j)| {
                let height = square[i] + square[j] - 2. * linear[i] * linear[j];
                Point3::new(i as f64 / 2., j as f64 / 2., height)
            })
            .collect();
        let nurbs = golf_core::nurbs::SplineSurface::new(knots(), knots(), points, None)
            .expect("a valid net");
        let trough = Surface::Nurbs(NurbsSurface::new(nurbs));
        assert!(
            trough
                .stationary(Objective::Along(Vector3::Z), UNIT)
                .crowded
        );

        let bowl = bernstein(&in_powers_of_u(&[0., 0., 1.], 1., -0.5));
        let searched = graph(&bowl, &bowl).stationary(Objective::Along(Vector3::Z), UNIT);
        assert!(!searched.crowded);
        let inside = searched
            .found
            .iter()
            .filter(|s| s.kind != StationaryKind::Boundary)
            .collect::<Vec<_>>();
        assert_eq!(inside.len(), 1, "{inside:?}");
    }

    /// Two unit circles in `z = 0`, centres 1 apart along the direction at 20° to x, seen along
    /// z, cross where the first is at 80° and the second at 140°, and where they are at 320° and
    /// 260°: there the difference is zero and has no angle, so those pairs are roots. Their two
    /// common tangent lines touch both at 110° and at 290°.
    #[test]
    fn crossing_circles_have_roots_where_they_cross_and_their_outer_tangents() {
        let degrees = |d: f64| d.to_radians();
        let centre = Point3::new(degrees(20.).cos(), degrees(20.).sin(), 0.);
        let circle = |c: Point3| {
            golf_core::nurbs::Spline::arc(c, [Vector3::X, Vector3::Y], 0., TAU, false)
                .expect("a circle")
        };
        let (a, b) = (circle(Point3::ZERO), circle(centre));
        let d = difference(&a, &b);
        let domain = [UVmm::new(0., 0.), UVmm::new(4., 4.)];
        let objective = golf_core::geometry::SurfaceObjective::AngleAround {
            axis: Vector3::Z,
            from: Vector3::X,
        };
        let found = d.stationary(objective, domain).found;
        let on = |angle: f64, c: Point3| {
            c + Vector3::new(degrees(angle).cos(), degrees(angle).sin(), 0.)
        };
        let inside = found
            .iter()
            .filter(|s| s.kind != StationaryKind::Boundary)
            .map(|s| (a.point(s.at.u()), b.point(s.at.v()), s.kind))
            .collect::<Vec<_>>();
        let expected = [
            (80., 140., true),
            (320., 260., true),
            (110., 110., false),
            (290., 290., false),
        ];
        assert_eq!(inside.len(), expected.len(), "{found:?}");
        for (s, t, root) in expected {
            let (p, q) = (on(s, Point3::ZERO), on(t, centre));
            assert!(
                inside.iter().any(|(x, y, kind)| {
                    (*kind == StationaryKind::Root) == root
                        && x.distance(p) <= 8. * ROUNDING * 5.
                        && y.distance(q) <= 8. * ROUNDING * 5.
                }),
                "no pair at {s}°, {t}° (root: {root}) in {inside:?}"
            );
        }
    }

    /// Two unit circles in `z = 0`, centres 4 apart along the direction at 20° to x, seen along
    /// z: their four common tangent lines touch the first circle at 110° and 290° (outer) and at
    /// 80° and 320° (inner), and the second at 110°, 290°, 260° and 140°. These are the points of
    /// the difference where the angle of `a(s) - b(t)` about z is stationary.
    #[test]
    fn the_angle_of_the_difference_of_two_circles_is_stationary_at_their_common_tangents() {
        let degrees = |d: f64| d.to_radians();
        let centre = Point3::new(4. * degrees(20.).cos(), 4. * degrees(20.).sin(), 0.);
        let circle = |c: Point3| {
            golf_core::nurbs::Spline::arc(c, [Vector3::X, Vector3::Y], 0., TAU, false)
                .expect("a circle")
        };
        let (a, b) = (circle(Point3::ZERO), circle(centre));
        let d = difference(&a, &b);
        let domain = [UVmm::new(0., 0.), UVmm::new(4., 4.)];
        let objective = golf_core::geometry::SurfaceObjective::AngleAround {
            axis: Vector3::Z,
            from: Vector3::X,
        };
        let found = d.stationary(objective, domain).found;
        let on = |angle: f64, c: Point3| {
            c + Vector3::new(degrees(angle).cos(), degrees(angle).sin(), 0.)
        };
        let expected = [(110., 110.), (290., 290.), (80., 260.), (320., 140.)]
            .map(|(s, t)| (on(s, Point3::ZERO), on(t, centre)));
        let inside = found
            .iter()
            .filter(|s| s.kind != StationaryKind::Boundary)
            .map(|s| (a.point(s.at.u()), b.point(s.at.v()), s.kind))
            .collect::<Vec<_>>();
        assert_eq!(inside.len(), expected.len(), "{found:?}");
        for (p, q) in expected {
            assert!(
                inside.iter().any(|(x, y, kind)| {
                    *kind != StationaryKind::Root
                        && x.distance(p) <= 8. * ROUNDING * 5.
                        && y.distance(q) <= 8. * ROUNDING * 5.
                }),
                "no pair at {p:?}, {q:?} in {inside:?}"
            );
        }
    }

    /// The segment `x = 5` from `y = -2` to `2` and the parabola `x = 1 - y²` from `y = -1` to
    /// `1`: over the pairs at the same `y`, the distance along x, `5 - x`, is least, 4, at `y = 0`,
    /// the middle of each curve, and is 5 where the parabola ends, at `s = 1/4` and `3/4`.
    #[test]
    fn the_distance_along_x_between_pairs_at_the_same_height_is_least_where_the_tangents_are_parallel()
     {
        let a = polyline(&[Point3::new(5., -2., 0.), Point3::new(5., 2., 0.)]);
        let b = golf_core::nurbs::Spline::bezier(vec![
            Point3::new(0., -1., 0.),
            Point3::new(2., 0., 0.),
            Point3::new(0., 1., 0.),
        ])
        .expect("a parabola");
        let d = difference(&a, &b);
        let domain = [UVmm::new(0., 0.), UVmm::new(1., 1.)];
        let objective = golf_core::geometry::SurfaceObjective::Directed {
            along: Vector3::X,
            across: Vector3::Y,
        };
        let found = d.stationary(objective, domain).found;
        let close = |x: f64, y: f64| (x - y).abs() <= ROUNDING * 8.;
        let [least, ends @ ..] = &found[..] else {
            panic!("three points, not {found:?}");
        };
        assert_eq!(least.kind, StationaryKind::Minimum, "{found:?}");
        assert!(close(least.value, 4.), "{found:?}");
        assert!(
            close(least.at.u(), 0.5) && close(least.at.v(), 0.5),
            "{found:?}"
        );
        let mut ends = ends
            .iter()
            .map(|s| {
                assert_eq!(s.kind, StationaryKind::Boundary, "{found:?}");
                assert!(close(s.value, 5.), "{found:?}");
                (s.at.u(), s.at.v())
            })
            .collect::<Vec<_>>();
        ends.sort_by(|x, y| x.0.total_cmp(&y.0));
        let [(s0, t0), (s1, t1)] = ends[..] else {
            panic!("two ends, not {found:?}");
        };
        assert!(
            close(s0, 0.25) && close(t0, 0.) && close(s1, 0.75) && close(t1, 1.),
            "{found:?}"
        );
    }

    /// How far a solution of more than one fold, as a saddle along the curve of a directed
    /// objective, may be from its closed form: the square root of the rounding.
    fn fold() -> f64 {
        rounding::of(1.).sqrt()
    }

    /// The pairs at the same `y` of `a`, from `y = -1` to `1`, and the segment `x = -5` from
    /// `y = -2` to `2`, whose distance along x is `5 + x` for `a`'s point `(x, y)`: the points
    /// inside, with their kind along the pairs, and the pairs at the ends of `a`.
    fn directed_against_a_segment(a: &golf_core::nurbs::Spline) -> Vec<Stationary<UVmm>> {
        let b = polyline(&[Point3::new(-5., -2., 0.), Point3::new(-5., 2., 0.)]);
        let objective = golf_core::geometry::SurfaceObjective::Directed {
            along: Vector3::X,
            across: Vector3::Y,
        };
        difference(a, &b)
            .stationary(objective, [UVmm::new(0., 0.), UVmm::new(1., 1.)])
            .found
    }

    /// Asserts that `found` is one point inside at `(½, ½)` of `kind` and `value`, and the pairs at
    /// `a`'s ends, `(0, ¼)` and `(1, ¾)`, of the values `ends`.
    fn assert_directed(
        found: &[Stationary<UVmm>],
        kind: StationaryKind,
        value: f64,
        ends: [f64; 2],
    ) {
        let close = |x: f64, y: f64| (x - y).abs() <= ROUNDING * 8.;
        let (inside, sides): (Vec<&Stationary<UVmm>>, Vec<_>) = found
            .iter()
            .partition(|s| s.kind != StationaryKind::Boundary);
        let [middle] = inside[..] else {
            panic!("one point inside, not {found:?}");
        };
        assert_eq!(middle.kind, kind, "{found:?}");
        let folded = |x: f64, y: f64| (x - y).abs() <= 8. * fold();
        assert!(folded(middle.value, value), "{found:?}");
        assert!(
            folded(middle.at.u(), 0.5) && folded(middle.at.v(), 0.5),
            "{found:?}"
        );
        let mut sides = sides
            .iter()
            .map(|s| (s.at.u(), s.at.v(), s.value))
            .collect::<Vec<_>>();
        sides.sort_by(|x, y| x.0.total_cmp(&y.0));
        let [(s0, t0, v0), (s1, t1, v1)] = sides[..] else {
            panic!("two ends, not {found:?}");
        };
        assert!(
            close(s0, 0.) && close(t0, 0.25) && close(v0, ends[0]),
            "{found:?}"
        );
        assert!(
            close(s1, 1.) && close(t1, 0.75) && close(v1, ends[1]),
            "{found:?}"
        );
    }

    #[test]
    fn the_distance_along_x_from_a_segment_to_a_parabola_bulging_towards_x_is_greatest_at_its_tip()
    {
        // `x = 1 - y²`: `5 + x = 6 - y²`, greatest, 6, at `y = 0`, and 5 at the ends.
        let a = golf_core::nurbs::Spline::bezier(vec![
            Point3::new(0., -1., 0.),
            Point3::new(2., 0., 0.),
            Point3::new(0., 1., 0.),
        ])
        .expect("a parabola");
        assert_directed(
            &directed_against_a_segment(&a),
            StationaryKind::Maximum,
            6.,
            [5., 5.],
        );
    }

    #[test]
    fn the_distance_along_x_from_a_segment_to_a_cubic_is_stationary_without_an_extreme_at_its_flat_point()
     {
        // `x = y³`, whose control points are those of `y³` and `y` from -1 to 1: `5 + y³` is
        // stationary, 5, at `y = 0` and neither least nor greatest; 4 and 6 at the ends.
        let a = golf_core::nurbs::Spline::bezier(vec![
            Point3::new(-1., -1., 0.),
            Point3::new(1., -1. / 3., 0.),
            Point3::new(-1., 1. / 3., 0.),
            Point3::new(1., 1., 0.),
        ])
        .expect("a cubic");
        assert_directed(
            &directed_against_a_segment(&a),
            StationaryKind::Saddle,
            5.,
            [4., 6.],
        );
    }

    /// `a = (s, s²)` for `s` from -1 to 1 and `b = (2r + 3, r²)` for `r` from -½ to ½: `y` of
    /// `a - b`, `s² - r²`, is zero along the lines `s = ±r`, which cross at `s = r = 0`, where both
    /// its derivatives are zero; `x`, `s - 2r - 3`, is stationary along neither line. The search
    /// gives the crossing, of `x` -3, and where the lines meet the sides `r = ±½`.
    #[test]
    fn where_the_pairs_lined_up_across_cross_themselves_the_directed_distance_is_found() {
        let a = golf_core::nurbs::Spline::bezier(vec![
            Point3::new(-1., 1., 0.),
            Point3::new(0., -1., 0.),
            Point3::new(1., 1., 0.),
        ])
        .expect("a parabola");
        let b = golf_core::nurbs::Spline::bezier(vec![
            Point3::new(2., 0.25, 0.),
            Point3::new(3., -0.25, 0.),
            Point3::new(4., 0.25, 0.),
        ])
        .expect("a parabola");
        let objective = golf_core::geometry::SurfaceObjective::Directed {
            along: Vector3::X,
            across: Vector3::Y,
        };
        let found = difference(&a, &b)
            .stationary(objective, [UVmm::new(0., 0.), UVmm::new(1., 1.)])
            .found;
        let close = |x: f64, y: f64| (x - y).abs() <= ROUNDING * 8.;
        let (inside, sides): (Vec<&Stationary<UVmm>>, Vec<_>) = found
            .iter()
            .partition(|s| s.kind != StationaryKind::Boundary);
        let [crossing] = inside[..] else {
            panic!("one point inside, not {found:?}");
        };
        let folded = |x: f64, y: f64| (x - y).abs() <= 8. * fold();
        assert!(folded(crossing.value, -3.), "{found:?}");
        assert!(
            folded(crossing.at.u(), 0.5) && folded(crossing.at.v(), 0.5),
            "{found:?}"
        );
        // `s` and `r` of ±½ each, at the parameters `(s + 1) / 2` and `r + ½`.
        let mut sides = sides
            .iter()
            .map(|s| (s.at.u(), s.at.v(), s.value))
            .collect::<Vec<_>>();
        sides.sort_by(|x, y| {
            (x.0, x.1)
                .partial_cmp(&(y.0, y.1))
                .expect("finite parameters")
        });
        let expected = [
            (0.25, 0., -2.5),
            (0.25, 1., -4.5),
            (0.75, 0., -1.5),
            (0.75, 1., -3.5),
        ];
        assert_eq!(sides.len(), expected.len(), "{found:?}");
        for ((u, v, value), (eu, ev, evalue)) in sides.iter().zip(expected) {
            assert!(
                close(*u, eu) && close(*v, ev) && close(*value, evalue),
                "{found:?}"
            );
        }
    }

    /// The extrusion along z of the line through the origin at 0.7 rad to x, from 0.3 behind the
    /// origin to 0.7 past it, meets the x axis only at the origin, at `(u, v) = (0.3, 0)`: the angle
    /// about x has no value there, so the point found there is a root.
    #[test]
    fn an_extrusion_through_the_origin_has_a_root_of_the_angle_about_an_axis_there() {
        let (sine, cosine) = 0.7_f64.sin_cos();
        let section = golf_core::nurbs::Spline::bezier(vec![
            Point2::new(-0.3 * cosine, -0.3 * sine),
            Point2::new(0.7 * cosine, 0.7 * sine),
        ])
        .expect("a segment");
        let section =
            Curve::Nurbs(golf_core::geometry::NurbsCurve::new(section).expect("a finite section"));
        let extrusion = Surface::Extrusion(Box::new(
            golf_core::geometry::Extrusion::new(section, Isometry2::IDENTITY).expect("one deep"),
        ));
        let objective = golf_core::geometry::SurfaceObjective::AngleAround {
            axis: Vector3::X,
            from: Vector3::Y,
        };
        let found = extrusion
            .stationary(objective, [UVmm::new(0., -0.6), UVmm::new(1., 0.4)])
            .found;
        let inside = found
            .iter()
            .filter(|s| s.kind != StationaryKind::Boundary)
            .collect::<Vec<_>>();
        let [root] = inside[..] else {
            panic!("one point inside, not {found:?}");
        };
        assert_eq!(root.kind, StationaryKind::Root, "{found:?}");
        let close = |x: f64, y: f64| (x - y).abs() <= ROUNDING * 8.;
        assert!(
            close(root.at.u(), 0.3) && close(root.at.v(), 0.),
            "{found:?}"
        );
    }
}

mod meetings {
    //! Local solves from guesses for the point where surfaces meet, in the contract in
    //! src/geometry/CONTRACT.md: against closed forms, and by their residual and each other on random
    //! NURBS patches.

    use std::f64::consts::FRAC_PI_2;
    use std::f64::consts::PI;
    use std::f64::consts::TAU;

    use golf_core::geometry::Cylinder;
    use golf_core::geometry::NurbsSurface;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sphere;
    use golf_core::geometry::Surface;
    use golf_core::geometry::UVmm;
    use golf_core::geometry::meeting_of_three;
    use golf_core::geometry::meeting_on_plane;
    use golf_core::nurbs::KnotVector;
    use golf_spaces::Isometry3;
    use golf_spaces::Point3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;
    use golf_spaces::real::rotation3;

    /// How far apart the points found may be, and how far from their closed form, as a share of
    /// the surfaces' size: the rounding of the residuals the solves settle to.
    const ROUNDING: f64 = 1e-10;

    /// The plane `z = 0` turned by `rotation` about the origin and then moved by `offset`.
    fn plane(rotation: Rotation3, offset: Vector3) -> Placed<Surface> {
        Placed::new(
            Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::new(Isometry3::from_parts(offset, rotation))
                .expect("a rigid placement"),
        )
    }

    fn plane_x(at: f64) -> Placed<Surface> {
        plane(rotation3(Vector3::Y, FRAC_PI_2), Vector3::new(at, 0., 0.))
    }

    fn plane_y(at: f64) -> Placed<Surface> {
        plane(rotation3(Vector3::X, -FRAC_PI_2), Vector3::new(0., at, 0.))
    }

    fn plane_z(at: f64) -> Placed<Surface> {
        plane(rotation3(Vector3::X, 0.), Vector3::new(0., 0., at))
    }

    const fn uv(u: f64, v: f64) -> UVmm {
        UVmm(golf_spaces::Point2::new(u, v))
    }

    const WIDE: [UVmm; 2] = [uv(-10., -10.), uv(10., 10.)];

    fn guess(surface: &Placed<Surface>, near: Point3) -> UVmm {
        surface.project(&near, None).expect("a projection")
    }

    #[test]
    fn three_planes_meet_at_their_common_point() {
        let planes = [plane_x(1.), plane_y(2.), plane_z(3.)];
        let found = meeting_of_three(
            [&planes[0], &planes[1], &planes[2]],
            [WIDE; 3],
            [UVmm::new(0., 0.); 3],
        )
        .expect("a common point");
        let expected = Point3::new(1., 2., 3.);
        (0..3).for_each(|k| {
            assert!((planes[k].point(found[k]) - expected).length() <= ROUNDING * 10.);
        });
    }

    #[test]
    fn three_planes_that_meet_outside_the_domains_are_refused() {
        let planes = [plane_x(1.), plane_y(2.), plane_z(3.)];
        let small = [UVmm::new(-0.5, -0.5), UVmm::new(0.5, 0.5)];
        let found = meeting_of_three(
            [&planes[0], &planes[1], &planes[2]],
            [small; 3],
            [UVmm::new(0., 0.); 3],
        );
        assert_eq!(found, None);
    }

    /// A unit cylinder about `z` and a sphere of radius 2 about the origin, which meet on the
    /// circles of radius 1 at `z = ±√3`.
    fn cylinder_and_sphere() -> [Placed<Surface>; 2] {
        [
            Placed::new(
                Surface::Cylinder(Cylinder::new(1.).expect("a valid cylinder")),
                golf_spaces::Rigid::IDENTITY,
            ),
            Placed::new(
                Surface::Sphere(Sphere::new(2.).expect("a valid sphere")),
                golf_spaces::Rigid::IDENTITY,
            ),
        ]
    }

    const CYLINDER: [UVmm; 2] = [uv(-PI, -5.), uv(PI, 5.)];
    /// The sphere's domain: its parameters are lengths along it.
    const SPHERE: [UVmm; 2] = [uv(-TAU, -PI), uv(TAU, PI)];

    #[test]
    fn a_cylinder_and_a_sphere_meet_on_a_plane_at_the_point_nearest_the_guesses() {
        let [cylinder, sphere] = cylinder_and_sphere();
        let plane = plane_x(0.6);
        let root3 = 3_f64.sqrt();
        // The plane `x = 0.6` crosses the circles at `y = ±0.8`.
        for (y, z) in [(0.8, root3), (0.8, -root3), (-0.8, root3), (-0.8, -root3)] {
            let expected = Point3::new(0.6, y, z);
            let near = expected + Vector3::new(0.05, -0.1, 0.1);
            let guesses = [guess(&cylinder, near), guess(&sphere, near)];
            let [a, b] = meeting_on_plane(
                &cylinder,
                &sphere,
                Point3::new(0.6, 5., -2.),
                Vector3::new(3., 0., 0.),
                [CYLINDER, SPHERE],
                guesses,
            )
            .expect("a point on the plane");
            assert!((cylinder.point(a) - expected).length() <= ROUNDING * 10.);
            assert!((sphere.point(b) - expected).length() <= ROUNDING * 10.);
            let three = meeting_of_three(
                [&cylinder, &sphere, &plane],
                [CYLINDER, SPHERE, WIDE],
                [guesses[0], guesses[1], guess(&plane, near)],
            )
            .expect("a point of the three");
            [
                cylinder.point(three[0]),
                sphere.point(three[1]),
                plane.point(three[2]),
            ]
            .iter()
            .for_each(|p| assert!((*p - expected).length() <= ROUNDING * 10.));
        }
    }

    #[test]
    fn a_meeting_on_a_plane_with_no_normal_is_refused() {
        let [cylinder, sphere] = cylinder_and_sphere();
        let found = meeting_on_plane(
            &cylinder,
            &sphere,
            Point3::new(0.6, 0., 0.),
            Vector3::ZERO,
            [CYLINDER, SPHERE],
            [UVmm::new(0.9, 1.7), UVmm::new(0.9, 1.)],
        );
        assert_eq!(found, None);
    }

    #[test]
    fn a_cylinder_and_a_sphere_do_not_meet_on_a_plane_past_the_cylinder() {
        let [cylinder, sphere] = cylinder_and_sphere();
        let found = meeting_on_plane(
            &cylinder,
            &sphere,
            Point3::new(1.5, 0., 0.),
            Vector3::X,
            [CYLINDER, SPHERE],
            [UVmm::new(0.2, 1.7), UVmm::new(0.2, 1.)],
        );
        assert_eq!(found, None);
    }

    /// A random number generator for the test inputs, the same on each run.
    struct Random(u64);

    impl Random {
        fn between(&mut self, lo: f64, hi: f64) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            lo + (hi - lo) * ((self.0 >> 11) as f64 / (1u64 << 53) as f64)
        }
    }

    /// A random rational bicubic patch over `[0, 1]²`, heights within 0.5 over the square
    /// `[0, 3]²` of `x` and `y`, placed by `place`.
    fn random_patch(random: &mut Random, place: Isometry3) -> Placed<Surface> {
        let knots = || {
            KnotVector::new(vec![0., 0., 0., 0., 0.5, 1., 1., 1., 1.], 3, false)
                .expect("clamped cubic knots")
        };
        let points = (0..5)
            .flat_map(|i| (0..5).map(move |j| (i, j)))
            .map(|(i, j)| Point3::new(i as f64 * 0.75, j as f64 * 0.75, 0.))
            .map(|p| p + Vector3::new(0., 0., random.between(-0.5, 0.5)))
            .collect::<Vec<_>>();
        let weights = Some((0..25).map(|_| random.between(0.5, 2.)).collect());
        let nurbs = golf_core::nurbs::SplineSurface::new(knots(), knots(), points, weights)
            .expect("a valid net");
        let place = golf_spaces::Rigid::new(place).expect("a rigid placement");
        Placed::new(Surface::Nurbs(NurbsSurface::new(nurbs)), place)
    }

    const UNIT: [UVmm; 2] = [uv(0., 0.), uv(1., 1.)];

    /// Three random patches across each other near `(1.5, 1.5, 0)`: one with heights along `z`,
    /// one along `x` and one along `y`.
    fn random_three(random: &mut Random) -> [Placed<Surface>; 3] {
        let along_x =
            Isometry3::from_parts(Vector3::new(1.5, 0., 1.5), rotation3(Vector3::Y, FRAC_PI_2));
        let along_y = Isometry3::from_parts(
            Vector3::new(0., 1.5, 1.5),
            rotation3(Vector3::X, -FRAC_PI_2),
        );
        [
            random_patch(random, Isometry3::IDENTITY),
            random_patch(random, along_x),
            random_patch(random, along_y),
        ]
    }

    const NEAR: Point3 = Point3::new(1.5, 1.5, 0.);

    #[test]
    fn random_patches_meet_where_their_points_are_the_same() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        (0..20).for_each(|case| {
            let s = random_three(&mut random);
            let guesses = [0, 1, 2].map(|k| guess(&s[k], NEAR));
            let found = meeting_of_three([&s[0], &s[1], &s[2]], [UNIT; 3], guesses)
                .unwrap_or_else(|| panic!("case {case}: no point"));
            let points = [0, 1, 2].map(|k| s[k].point(found[k]));
            assert!(
                (points[0] - points[1]).length() <= ROUNDING * 3.,
                "case {case}"
            );
            assert!(
                (points[0] - points[2]).length() <= ROUNDING * 3.,
                "case {case}"
            );
        });
    }

    #[test]
    fn random_patches_meet_on_a_plane_where_they_meet_it_as_a_surface() {
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        let plane = plane_y(1.5);
        (0..20).for_each(|case| {
            let [a, b, _] = random_three(&mut random);
            let guesses = [guess(&a, NEAR), guess(&b, NEAR)];
            let on_plane = meeting_on_plane(
                &a,
                &b,
                Point3::new(-4., 1.5, 7.),
                Vector3::new(0., -2., 0.),
                [UNIT; 2],
                guesses,
            )
            .unwrap_or_else(|| panic!("case {case}: no point"));
            let three = meeting_of_three(
                [&a, &b, &plane],
                [UNIT, UNIT, WIDE],
                [guesses[0], guesses[1], guess(&plane, NEAR)],
            )
            .unwrap_or_else(|| panic!("case {case}: no point of the three"));
            let p = a.point(on_plane[0]);
            assert!(
                (p - b.point(on_plane[1])).length() <= ROUNDING * 3.,
                "case {case}"
            );
            assert!((p.y - 1.5).abs() <= ROUNDING * 3., "case {case}");
            assert!(
                (p - a.point(three[0])).length() <= ROUNDING * 3.,
                "case {case}"
            );
        });
    }
}

mod tangents_through {
    //! The points of a curve whose tangent, seen along a direction, passes through a point: against
    //! closed forms for a circle and a parabola through the point, and against dense sampling of
    //! Bézier curves seen along tilted directions.

    use core::f64::consts::PI;
    use core::f64::consts::TAU;

    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::NurbsCurve;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::Stationary;
    use golf_core::geometry::StationaryKind;
    use golf_core::geometry::Umm;
    use golf_core::geometry::meet::Track;
    use golf_core::geometry::meet::placed;
    use golf_core::geometry::meet::tangents_through;
    use golf_spaces::Coords;
    use golf_spaces::Point3;
    use golf_spaces::Vector3;

    /// The tolerance the searches are given.
    const TOLERANCE: f64 = 1e-9;
    /// How far a parameter in closed form may be from its value, by rounding.
    const ROUNDING: f64 = 1e-12;
    /// How far a searched parameter may be from a closed form or from where sampling and bisection
    /// put it.
    const SEARCHED: f64 = 1e-7;
    /// Samples along a curve for the brute-force answers.
    const BRUTE: usize = 20_000;

    /// A curve with its closed form hidden, so that the query searches its leaves.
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

    fn bezier(points: Vec<Point3>) -> Curve<Vector3> {
        let bezier = golf_core::nurbs::Spline::bezier(points).expect("a Bézier curve");
        Curve::Nurbs(NurbsCurve::new(bezier).expect("a valid curve"))
    }

    fn assert_matches(found: &[Stationary<Umm>], expected: &[(f64, StationaryKind)], within: f64) {
        assert_eq!(found.len(), expected.len(), "{found:?}");
        for (s, (u, kind)) in found.iter().zip(expected) {
            assert!(
                (s.at.0 - u).abs() <= within,
                "{found:?} against {expected:?}"
            );
            assert_eq!(s.kind, *kind, "{found:?}");
        }
    }

    #[test]
    fn the_tangents_from_a_point_outside_a_circle_touch_it_sixty_degrees_round() {
        // From (2, 0) the tangents touch the unit circle where `cos θ = 1/2`; the angle of the
        // line from the point is least at 60° and greatest at 300°.
        let (circle, iso) =
            Circle::from_centre(&Point3::ZERO, &Point3::X, &Vector3::Y, TAU).expect("a circle");
        let curve = Curve::Circle(circle);
        let rigid = golf_spaces::Rigid::new(iso).expect("a rigid placement");
        let p = Vector3::new(2., 0., 0.);
        let expected = [
            (PI / 3., StationaryKind::Minimum),
            (5. * PI / 3., StationaryKind::Maximum),
        ];
        let closed = tangents_through(&placed(&curve, rigid), (0., TAU), p, Vector3::Z, TOLERANCE);
        assert_matches(&closed, &expected, ROUNDING);
        assert!(closed.iter().all(|s| s.value <= ROUNDING), "{closed:?}");
        let searched = tangents_through(
            &Searched(placed(&curve, rigid)),
            (0., TAU),
            p,
            Vector3::Z,
            TOLERANCE,
        );
        assert_matches(&searched, &expected, SEARCHED);
    }

    #[test]
    fn a_parabola_through_the_point_seen_along_the_view_has_a_root_there_only() {
        // `y = x²` through the origin, seen along `z` from above it: no other tangent of the
        // parabola passes through the origin.
        let curve = bezier(vec![
            Point3::new(-1., 1., 0.),
            Point3::new(0., -1., 0.),
            Point3::new(1., 1., 0.),
        ]);
        let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
        let p = Vector3::new(0., 0., 5.);
        let found = tangents_through(&track, (0., 1.), p, Vector3::Z, TOLERANCE);
        assert_matches(&found, &[(0.5, StationaryKind::Root)], SEARCHED);
    }

    #[test]
    fn a_parabola_through_the_point_off_its_middle_has_a_root_there_only() {
        // `(u - 0.3, (u - 0.3)²)`: through the origin at `u = 0.3`, where the product
        // `(x × x')·z = (u - 0.3)²` touches zero without changing sign.
        let curve = bezier(vec![
            Point3::new(-0.3, 0.09, 0.),
            Point3::new(0.2, -0.21, 0.),
            Point3::new(0.7, 0.49, 0.),
        ]);
        let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
        let p = Vector3::new(0., 0., 5.);
        let found = tangents_through(&track, (0., 1.), p, Vector3::Z, TOLERANCE);
        assert_matches(&found, &[(0.3, StationaryKind::Root)], SEARCHED);
    }

    #[test]
    fn a_point_on_a_cubic_is_one_root_however_many_leaves_find_it() {
        // A cubic B-spline in space through `p` at a knot and inside a piece, seen along a tilted
        // direction: the point is found once, and nothing else near it.
        let knots =
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 0.5, 1., 1., 1., 1.], 3, false)
                .expect("clamped knots");
        let points = [
            (0., 0., 0.),
            (1., 2., -1.),
            (2., -1., 1.),
            (3., 1., 2.),
            (4., 0., -1.),
        ]
        .map(|(x, y, z)| Point3::new(x, y, z))
        .to_vec();
        let nurbs = golf_core::nurbs::Spline::new(knots, points, None).expect("a cubic");
        let curve = Curve::Nurbs(NurbsCurve::new(nurbs).expect("a valid curve"));
        let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
        let n = Vector3::new(1., 2., 3.).normalize();
        for at in [0.5, 0.37] {
            let found = tangents_through(&track, (0., 1.), track.at(at), n, TOLERANCE);
            let near = found
                .iter()
                .filter(|s| (s.at.0 - at).abs() <= SEARCHED.sqrt())
                .collect::<Vec<_>>();
            assert_eq!(near.len(), 1, "{at}: {found:?}");
            assert_eq!(near[0].kind, StationaryKind::Root, "{found:?}");
            assert!((near[0].at.0 - at).abs() <= SEARCHED, "{found:?}");
        }
    }

    #[test]
    fn bezier_curves_seen_along_tilted_directions_match_dense_sampling() {
        let mut seed = 0x5eed_u64;
        let mut next = |lo: f64, hi: f64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            lo + (hi - lo) * (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        (0..40).for_each(|case| {
            let mut point = || Point3::new(next(-3., 3.), next(-3., 3.), next(-3., 3.));
            let curve = bezier((0..5).map(|_| point()).collect());
            let p = point();
            let n = point().normalize();
            let track = placed(&curve, golf_spaces::Rigid::IDENTITY);
            let f = |u: f64| n.dot((track.at(u) - p).cross(track.along(u)));
            // Each change of sign between samples, found by bisection.
            let expected = (0..BRUTE)
                .filter_map(|k| {
                    let (mut a, mut b) = (k as f64 / BRUTE as f64, (k + 1) as f64 / BRUTE as f64);
                    let fa = f(a);
                    if fa * f(b) > 0. || f(b) == 0. {
                        return None;
                    }
                    (0..60).for_each(|_| {
                        let m = (a + b) / 2.;
                        match (f(m) < 0.) == (fa < 0.) {
                            true => a = m,
                            false => b = m,
                        }
                    });
                    Some((a + b) / 2.)
                })
                .collect::<Vec<_>>();
            let found = tangents_through(&track, (0., 1.), p, n, TOLERANCE);
            assert_eq!(
                found.len(),
                expected.len(),
                "case {case}: {found:?} against {expected:?}"
            );
            found.iter().zip(&expected).for_each(|(s, e)| {
                assert!(
                    (s.at.0 - e).abs() <= SEARCHED,
                    "case {case}: {found:?} against {expected:?}"
                );
            });
        });
    }
}

mod pivot_touches {
    //! The pairs where one curve, turned about an axis, touches another, checked against closed
    //! forms for lines and circles.

    use core::f64::consts::PI;
    use core::f64::consts::TAU;

    use golf_core::geometry::Stationary;
    use golf_core::geometry::StationaryKind;
    use golf_core::geometry::UVmm;
    use golf_core::geometry::meet::pivot_touches;
    use golf_core::nurbs::Spline;
    use golf_spaces::Vector3;

    /// How far a pair found is from its closed form, in parameters and radians: solved to the
    /// rounding of parameters of about 1, through angles of sizes about 1.
    const SOLVED: f64 = 1e-9;

    /// The tolerance within which curves seen are taken to run together: far below the curves'
    /// gaps here.
    const TOLERANCE: f64 = 1e-9;

    /// The axis through the origin along `z`.
    const AXIS: (Vector3, Vector3) = (Vector3::ZERO, Vector3::Z);

    fn segment(from: Vector3, to: Vector3) -> Spline<Vector3> {
        Spline::bezier(vec![from, to]).expect("a segment")
    }

    /// The circle of radius 2 about (3, 0, 0), from (5, 0, 0) round to it, its parameter a
    /// quarter turn per unit.
    fn circle() -> Spline<Vector3> {
        Spline::arc(
            Vector3::new(3., 0., 0.),
            [Vector3::X * 2., Vector3::Y * 2.],
            0.,
            TAU,
            true,
        )
        .expect("a circle")
    }

    /// The touches of `kind`, in order of angle.
    fn of_kind(found: &[Stationary<UVmm>], kind: StationaryKind) -> Vec<Stationary<UVmm>> {
        let mut found = found
            .iter()
            .filter(|s| s.kind == kind)
            .copied()
            .collect::<Vec<_>>();
        found.sort_by(|a, b| a.value.total_cmp(&b.value));
        found
    }

    #[test]
    fn a_line_from_the_axis_turned_touches_a_circle_where_lines_from_the_axis_do() {
        // The line along x from 1.5 to 4 first touches the circle when turned by the angle of the
        // tangents from the origin, `±asin(2 / 3)`, at radius `√5` on both.
        let line = segment(Vector3::new(1.5, 0., 0.), Vector3::new(4., 0., 0.));
        let found = pivot_touches(&line, (0., 1.), &circle(), (0., 4.), AXIS, TOLERANCE);
        assert!(!found.crowded);
        let angle = (2f64 / 3.).asin();
        let s = (5f64.sqrt() - 1.5) / 2.5;
        let touches = found.found.touches;
        let minimum = of_kind(&touches, StationaryKind::Minimum);
        let maximum = of_kind(&touches, StationaryKind::Maximum);
        assert_eq!((minimum.len(), maximum.len()), (1, 1), "{touches:?}");
        assert!((minimum[0].value + angle).abs() <= SOLVED, "{minimum:?}");
        assert!((maximum[0].value - angle).abs() <= SOLVED, "{maximum:?}");
        for t in [minimum[0], maximum[0]] {
            assert!((t.at.u() - s).abs() <= SOLVED, "{t:?}");
        }
        // The line's ends at radii 1.5 and 4 meet the circle's points at those radii, each twice,
        // and the circle's creases, where its quarters meet, at (3, ±2, 0), meet the line.
        let ends = of_kind(&touches, StationaryKind::Boundary);
        assert_eq!(ends.len(), 6, "{touches:?}");
        for end in &ends {
            let r = 1.5 + 2.5 * end.at.u();
            // A point of the circle at radius `r` is at `x = (r² + 5) / 6`.
            let x = (r * r + 5.) / 6.;
            assert!(
                (end.value.abs() - (r * r - x * x).sqrt().atan2(x)).abs() <= SOLVED,
                "{end:?}"
            );
        }
        assert_eq!(touches.len(), 8, "{touches:?}");
        assert!(found.found.half_turns.is_empty() && found.found.undecided.is_empty());
    }

    #[test]
    fn a_line_turned_about_an_oblique_axis_touches_a_circle_where_lines_from_the_axis_do() {
        // The line and circle of the test about `z`, in the plane square to the axis along
        // (1, 1, 0), which is not of unit length: `x` along (1, -1, 0) and `y` along `-z`, so that
        // `x × y` is along the axis. The touches are those about `z`, each found to rounding, and
        // `TOUCHES` holds their exact values.
        const TOUCHES: [(f64, f64, f64); 8] = [
            (0.0, 1.6978408168233852, 0.6341838408240408),
            (0.0, 2.3021591831766153, -0.6341838408240412),
            (0.29442719099992615, 1.46639119614404, 0.7297276562269663),
            (0.29442719099992615, 2.53360880385596, -0.7297276562269666),
            (0.8422205101855957, 1.0, 0.5880026035475676),
            (0.8422205101855957, 3.0, -0.5880026035475676),
            (1.0, 0.8293495885310959, 0.5053605102841573),
            (1.0, 3.170650411468905, -0.5053605102841571),
        ];
        let x = Vector3::new(1., -1., 0.).normalize();
        let y = -Vector3::Z;
        let line = segment(x * 1.5, x * 4.);
        let circle = Spline::arc(x * 3., [x * 2., y * 2.], 0., TAU, true).expect("a circle");
        let axis = (Vector3::ZERO, Vector3::new(1., 1., 0.));
        let found = pivot_touches(&line, (0., 1.), &circle, (0., 4.), axis, TOLERANCE);
        assert!(!found.crowded);
        let touches = &found.found.touches;
        let angle = (2f64 / 3.).asin();
        let minimum = of_kind(touches, StationaryKind::Minimum);
        let maximum = of_kind(touches, StationaryKind::Maximum);
        assert_eq!((minimum.len(), maximum.len()), (1, 1), "{touches:?}");
        assert!((minimum[0].value + angle).abs() <= SOLVED, "{minimum:?}");
        assert!((maximum[0].value - angle).abs() <= SOLVED, "{maximum:?}");
        assert_eq!(of_kind(touches, StationaryKind::Boundary).len(), 6);
        let found_touches = touches
            .iter()
            .map(|s| (s.at.u(), s.at.v(), s.value))
            .collect::<Vec<_>>();
        assert_eq!(found_touches, TOUCHES);
        assert!(found.found.half_turns.is_empty() && found.found.undecided.is_empty());
    }

    #[test]
    fn curves_running_together_as_seen_are_a_coincident_stretch_not_crowded_parts() {
        // The second line is the first raised along the axis and moved 1e-12 across it: seen
        // along the axis they are one, every pair of one point seen twice at angle 0.
        let line = segment(Vector3::new(1.5, 0., 0.), Vector3::new(4., 1., 0.));
        let raised = segment(
            Vector3::new(1.5, 1e-12, 2.),
            Vector3::new(4., 1. + 1e-12, 2.),
        );
        let found = pivot_touches(&line, (0., 1.), &raised, (0., 1.), AXIS, 1e-2);
        let coincident = &found.found.coincident;
        assert!(!coincident.is_empty(), "{found:?}");
        assert!(
            found.found.unsearched.is_empty() && !found.crowded,
            "{found:?}"
        );
    }

    #[test]
    fn a_curve_within_the_tolerance_of_another_at_each_parameter_is_taken_as_it() {
        // The circle moved 1e-12 along y: its pairs with the circle are those of the circle with
        // itself, the tangent pairs at `±2 asin(2 / 3)`, without the pairs of one point twice.
        let moved = Spline::arc(
            Vector3::new(3., 1e-12, 0.),
            [Vector3::X * 2., Vector3::Y * 2.],
            0.,
            TAU,
            true,
        )
        .expect("a circle");
        let found = pivot_touches(&circle(), (0., 4.), &moved, (0., 4.), AXIS, TOLERANCE);
        let itself = pivot_touches(&circle(), (0., 4.), &circle(), (0., 4.), AXIS, TOLERANCE);
        assert_eq!(found, itself);
    }

    #[test]
    fn the_ends_of_a_whole_closed_curve_are_not_sides() {
        // The line along x from 1.5 to 5.5 reaches radius 5, where the circle starts and ends at
        // (5, 0, 0) and goes on smoothly: no pair is on a side there. The line's end at 1.5 meets
        // the circle twice, and the circle's creases at (3, ±2, 0) meet the line.
        let line = segment(Vector3::new(1.5, 0., 0.), Vector3::new(5.5, 0., 0.));
        let found = pivot_touches(&line, (0., 1.), &circle(), (0., 4.), AXIS, TOLERANCE);
        let ends = of_kind(&found.found.touches, StationaryKind::Boundary);
        assert_eq!(ends.len(), 4, "{ends:?}");
        assert!(
            ends.iter()
                .all(|e| e.at.v() > SOLVED && e.at.v() < 4. - SOLVED),
            "{ends:?}"
        );
    }

    #[test]
    fn a_curve_half_a_turn_round_from_a_line_crosses_where_the_angle_goes_past_pi() {
        // The line x = -2 from y = -1 to 1 is the radial line along x from 1.5 to 4 turned half a
        // turn at (2, 0, 0) and (-2, 0, 0); the angle along the pairs equally far goes round past
        // π, and only the line's ends give touches, at `±(π - atan(1 / 2))`.
        let radial = segment(Vector3::new(1.5, 0., 0.), Vector3::new(4., 0., 0.));
        let upright = segment(Vector3::new(-2., -1., 0.), Vector3::new(-2., 1., 0.));
        let found = pivot_touches(&radial, (0., 1.), &upright, (0., 1.), AXIS, TOLERANCE);
        assert!(!found.crowded);
        let half_turns = &found.found.half_turns;
        assert_eq!(half_turns.len(), 1, "{found:?}");
        assert!(
            (half_turns[0].u() - 0.2).abs() <= SOLVED && (half_turns[0].v() - 0.5).abs() <= SOLVED
        );
        let touches = of_kind(&found.found.touches, StationaryKind::Boundary);
        assert_eq!(touches.len(), found.found.touches.len());
        let angle = PI - 0.5f64.atan();
        assert_eq!(touches.len(), 2, "{touches:?}");
        assert!(
            (touches[0].value + angle).abs() <= SOLVED
                && (touches[1].value - angle).abs() <= SOLVED
        );
    }

    #[test]
    fn a_circle_turned_onto_itself_touches_where_its_tangents_from_the_axis_meet_it() {
        // A point of the circle and its mirror in the x axis are equally far from the origin; the
        // angle between them is stationary at the tangent points, `±2 asin(2 / 3)`. The pairs of
        // one point twice are not touches.
        let circle = circle();
        let found = pivot_touches(&circle, (0., 4.), &circle, (0., 4.), AXIS, TOLERANCE);
        assert!(!found.crowded);
        let angle = 2. * (2f64 / 3.).asin();
        let touches = &found.found.touches;
        assert!(
            touches.iter().all(|s| (s.at.u() - s.at.v()).abs() > SOLVED),
            "{touches:?}"
        );
        assert!(found.found.unsearched.is_empty(), "{found:?}");
        // The mirror pairs on the creases at (3, ±2, 0), t = 1 and 3, are a quarter turn round:
        // s = 3 and 1, at `±2 atan(2 / 3)`.
        let inside = of_kind(touches, StationaryKind::Minimum)
            .into_iter()
            .chain(of_kind(touches, StationaryKind::Maximum))
            .collect::<Vec<_>>();
        assert_eq!(inside.len(), 2, "{touches:?}");
        let ends = of_kind(touches, StationaryKind::Boundary);
        assert_eq!(ends.len(), 2, "{touches:?}");
        let crease = 2. * (2f64 / 3.).atan();
        assert!(
            (ends[0].value + crease).abs() <= SOLVED && (ends[1].value - crease).abs() <= SOLVED
        );
        let mut values = inside.iter().map(|s| s.value).collect::<Vec<_>>();
        values.sort_by(f64::total_cmp);
        assert!(
            (values[0] + angle).abs() <= SOLVED && (values[1] - angle).abs() <= SOLVED,
            "{inside:?}"
        );
    }
}
