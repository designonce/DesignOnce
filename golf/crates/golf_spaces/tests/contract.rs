/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::FRAC_PI_3;

use golf_spaces::Error;
use golf_spaces::Event;
use golf_spaces::EventKind;
use golf_spaces::Local;
use golf_spaces::Part;
use golf_spaces::Rotation3;
use golf_spaces::Toleranced;
use golf_spaces::Vector3;
use golf_spaces::World;
use golf_spaces::typed::Isometry;
use golf_spaces::typed::Point;
use golf_spaces::typed::Vector;

#[test]
fn a_tolerance_must_be_finite_and_above_zero() {
    use golf_spaces::IntoTolerance;
    use golf_spaces::Tolerance;
    use golf_spaces::ToleranceError;
    for refused in [0., -0., -1e-6, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let error = Tolerance::given(refused).expect_err("a tolerance that is not positive");
        assert!(matches!(error, ToleranceError(t) if t.to_bits() == refused.to_bits()));
        assert!(refused.into_tolerance().is_err());
    }
    let given = Tolerance::given(1e-4).expect("a positive tolerance");
    assert_eq!(given.resolve(1e-7, 1e9), 1e-4);
    assert_eq!(Tolerance::try_from(1e-4), Ok(given));
    assert_eq!(1e-4.into_tolerance(), Ok(given));
}

#[test]
fn the_default_tolerance_is_the_base_or_the_rounding_of_the_size() {
    use golf_spaces::Tolerance;
    use golf_spaces::rounding;
    assert_eq!(Tolerance::default(), Tolerance::Default);
    assert_eq!(Tolerance::Default.resolve(1e-7, 100.), 1e-7);
    assert_eq!(Tolerance::Default.resolve(1e-7, 1e6), rounding::of(1e6));
}

/// How far two ways of mapping a point of size about ten may differ by rounding, in millimetres.
const ROUNDING: f64 = 1e-13;

fn part_in_world() -> Isometry<Part, World, 3> {
    Isometry::from_parts(
        Vector3::new(10., 0., 0.),
        Rotation3::from_axis_angle(Vector3::Z, FRAC_PI_2),
    )
    .expect("finite fixture pose")
}

fn curve_in_part() -> Isometry<Local, Part, 3> {
    Isometry::from_parts(
        Vector3::new(1., 2., 3.),
        Rotation3::from_axis_angle(Vector3::new(1., 1., 0.).normalize(), FRAC_PI_3),
    )
    .expect("finite fixture pose")
}

#[test]
fn composing_isometries_is_applying_them_in_turn() {
    let p = Point::<Local, 3>::new(1., -2., 4.);
    let composed = part_in_world()
        .compose(curve_in_part())
        .expect("finite composition")
        * p;
    let in_turn = part_in_world() * (curve_in_part() * p);
    let error = (composed - in_turn).raw().length();
    assert!(error <= ROUNDING, "{error}");
}

#[test]
fn an_inverse_undoes_its_isometry() {
    const EXPECTED: Vector3 = Vector3::new(1., -2., 4.);
    let p = Point::<Local, 3>::new(1., -2., 4.);
    let there = part_in_world() * (curve_in_part() * p);
    let back = curve_in_part().inverse().expect("finite inverse")
        * (part_in_world().inverse().expect("finite inverse") * there);
    let error = (back.raw() - EXPECTED).length();
    assert!(error <= ROUNDING, "{error}");
}

#[test]
fn an_isometry_turns_vectors_without_moving_them() {
    const EXPECTED: Vector3 = Vector3::new(0., 1., 0.);
    let turned = part_in_world() * Vector::<Part, 3>::new(1., 0., 0.);
    let error = (turned.raw() - EXPECTED).length();
    assert!(error <= ROUNDING, "{error}");
}

#[test]
fn points_differ_by_vectors_of_their_space() {
    let p = Point::<Local, 3>::new(1., 2., 3.);
    let q = Point::<Local, 3>::new(4., 6., 8.);
    let v: Vector<Local, 3> = q - p;
    let moved: Point<Local, 3> = p + v;
    assert_eq!(v, Vector::<Local, 3>::new(3., 4., 5.));
    assert_eq!(moved, q);
}

#[test]
fn errors_add_and_stay_proven_only_if_every_part_is() {
    assert_eq!(
        Error::proven(1e-6) + Error::proven(2e-6),
        Error::proven(3e-6)
    );
    assert_eq!(
        Error::proven(1e-6) + Error::estimated(2e-6),
        Error::estimated(3e-6)
    );
    assert_eq!(Error::ZERO + Error::proven(1e-6), Error::proven(1e-6));
}

#[test]
fn the_worst_of_two_errors_is_proven_only_if_both_are() {
    assert_eq!(
        Error::proven(1e-3).max(Error::proven(1e-6)),
        Error::proven(1e-3)
    );
    assert_eq!(
        Error::proven(1e-3).max(Error::estimated(1e-6)),
        Error::estimated(1e-3)
    );
}

#[test]
fn the_worst_of_two_errors_keeps_a_nan_bound() {
    let worst = Error::proven(f64::NAN).max(Error::proven(1e-6));
    assert!(worst.bound().is_nan(), "{worst:?}");
    assert!(!worst.is_proven());
    let worst = Error::proven(1e-6).max(Error::proven(f64::NAN));
    assert!(worst.bound().is_nan(), "{worst:?}");
    assert!(!worst.is_proven());
}

#[test]
fn a_toleranced_value_keeps_its_error_through_map_and_adds_to_it() {
    let fitted = Toleranced::new(2., Error::proven(1e-6)).map(|x| x * 3.);
    assert_eq!(fitted, Toleranced::new(6., Error::proven(1e-6)));
    assert_eq!(
        fitted.with_added(Error::estimated(1e-6)).error,
        Error::estimated(2e-6)
    );
}

fn fit(bound: f64, requested: f64) -> Event {
    Event {
        kind: EventKind::Approximation,
        what: "fitted".into(),
        requested: Some(requested),
        achieved: Error::estimated(bound),
    }
}

#[test]
fn an_exact_value_has_no_record_and_a_repair_adds_no_error() {
    let exact = Toleranced::exact(1.);
    assert!(exact.record.is_empty());
    let repaired = exact.with_event(Event {
        kind: EventKind::Repair,
        what: "turned over".into(),
        requested: None,
        achieved: Error::ZERO,
    });
    assert_eq!(repaired.error, Error::ZERO);
    assert_eq!(repaired.record.events().count(), 1);
    assert!(repaired.record.met());
}

#[test]
fn a_borrowed_value_keeps_its_error_and_record() {
    let fitted = Toleranced::from_event(2., fit(1e-6, 1e-5));
    let borrowed = fitted.as_ref();
    assert_eq!(borrowed.value, &2.);
    assert_eq!(borrowed.error, fitted.error);
    assert_eq!(borrowed.record, fitted.record);
}

#[test]
fn values_sharing_an_event_list_it_once_and_their_errors_add_once() {
    let fitted = Toleranced::from_event(2., fit(1e-6, 1e-5));
    let doubled = fitted.clone().map(|x| x * 2.);
    let sum = fitted.zip(doubled, |a, b| a + b);
    assert_eq!(sum.value, 6.);
    assert_eq!(sum.error, Error::estimated(2e-6));
    assert_eq!(
        sum.record.events().collect::<Vec<_>>(),
        vec![&fit(1e-6, 1e-5)]
    );
}

#[test]
fn a_fit_short_of_its_request_is_recorded_as_not_met() {
    let missed = Toleranced::from_event(2., fit(1e-4, 1e-5));
    assert!(!missed.record.met());
    let joined = Toleranced::from_event(1., fit(1e-6, 1e-5)).zip(missed, |a, b| a + b);
    assert_eq!(joined.record.events().count(), 2);
    assert!(!joined.record.met());
}

#[test]
fn segments_crossing_at_a_hundred_millionth_of_a_radian_meet_where_they_cross() {
    use golf_spaces::Point2;
    use golf_spaces::segments_nearest;
    let a = [Point2::new(-1., 0.), Point2::new(1., 0.)];
    let b = [Point2::new(-1., -1e-8), Point2::new(1., 1e-8)];
    let (s, t, d) = segments_nearest(&a, &b);
    assert!(d <= 1e-15, "{d}");
    assert!(
        (s - 0.5).abs() <= 1e-7 && (t - 0.5).abs() <= 1e-7,
        "{s} {t}"
    );
}

#[test]
fn a_point_and_two_segments_are_nearest_where_dense_sampling_finds() {
    use golf_spaces::Point3;
    use golf_spaces::along_segment;
    use golf_spaces::segment_distance;
    use golf_spaces::segments_nearest;
    const SAMPLES: usize = 400;
    // Sampling finds the nearest points to within a step of the longest segment.
    const STEP: f64 = 4. / SAMPLES as f64;
    let at = |s: &[Point3; 2], f: f64| s[0] + (s[1] - s[0]) * f;
    let fractions = || (0..=SAMPLES).map(|k| k as f64 / SAMPLES as f64);
    let segments = [
        [Point3::new(0., 0., 0.), Point3::new(2., 1., 0.)],
        [Point3::new(1., -1., 1.), Point3::new(1., 2., -1.)],
        [Point3::new(3., 0., 0.), Point3::new(3., 0., 0.)],
        [Point3::new(-1., 0.5, 0.), Point3::new(3., 2.5, 0.)],
    ];
    for a in &segments {
        let p = Point3::new(0.7, 1.4, -0.3);
        let sampled = fractions()
            .map(|f| at(a, f).distance(p))
            .fold(f64::INFINITY, f64::min);
        let d = segment_distance(a, p);
        assert!(
            d <= sampled && sampled - d <= STEP,
            "{a:?}: {d} against {sampled}"
        );
        assert!((at(a, along_segment(a, p)).distance(p) - d).abs() <= 1e-12);
        for b in &segments {
            let sampled = fractions()
                .flat_map(|f| fractions().map(move |g| (f, g)))
                .map(|(f, g)| at(a, f).distance(at(b, g)))
                .fold(f64::INFINITY, f64::min);
            let (s, t, d) = segments_nearest(a, b);
            assert!(
                d <= sampled + 1e-12 && sampled - d <= STEP,
                "{a:?} {b:?}: {d}, {sampled}"
            );
            assert!((at(a, s).distance(at(b, t)) - d).abs() <= 1e-12);
        }
    }
}

#[test]
fn real_math_gives_the_libm_results_where_the_system_library_differs() {
    use golf_spaces::real;
    assert_eq!(real::sin(0.11635528346459545), 0.1160929141235485);
    assert_eq!(
        real::atan2(0.042950384000018715, 3.499736456437006),
        0.012271846303084838
    );
}

#[test]
fn a_gauss_legendre_rule_integrates_polynomials_up_to_twice_its_degree_less_one() {
    use core::num::NonZeroUsize;

    use golf_spaces::quadrature::GaussLegendre;
    let rule = GaussLegendre::new(NonZeroUsize::new(3).expect("3 is not zero"));
    let integral = rule.integrate(0., 2., |x| x.powi(5));
    assert!((integral - 64. / 6.).abs() <= ROUNDING, "{integral}");
    let big = GaussLegendre::new(NonZeroUsize::new(1024).expect("1024 is not zero"));
    let area = big.integrate(-1., 1., |_| 1.);
    assert!((area - 2.).abs() <= ROUNDING, "{area}");
}

#[test]
fn a_doubling_rule_is_the_rule_of_eight_times_a_power_of_two_nodes() {
    use core::num::NonZeroUsize;

    use golf_spaces::quadrature::GaussLegendre;
    use golf_spaces::quadrature::doubling_rule;
    for k in 0..8 {
        let degree = NonZeroUsize::new(8 << k).expect("8 << k is not zero");
        assert_eq!(doubling_rule(k), Some(&GaussLegendre::new(degree)), "{k}");
        assert!(core::ptr::eq(
            doubling_rule(k).expect("built"),
            doubling_rule(k).expect("built")
        ));
    }
    assert_eq!(doubling_rule(8), None);
}

#[test]
fn rigid_placements_require_finite_translation_and_a_unit_rotation() {
    use golf_spaces::Isometry3;
    use golf_spaces::is_rigid;

    assert!(is_rigid(Isometry3::from_parts(
        Vector3::new(2., 3., 4.),
        Rotation3::from_axis_angle(Vector3::Z, FRAC_PI_3)
    )));
    for placement in [
        Isometry3::translation(f64::NAN, 0., 0.),
        Isometry3::translation(0., f64::INFINITY, 0.),
        Isometry3::from_rotation(Rotation3::from_array([0., 0., 0., 2.])),
        Isometry3::from_rotation(Rotation3::from_array([f64::NAN, 0., 0., 1.])),
    ] {
        assert!(!is_rigid(placement));
    }
}

#[test]
fn checked_placements_reject_overflow_and_preserve_the_inputs()
-> Result<(), golf_spaces::PlacementError> {
    use golf_spaces::Isometry3;
    use golf_spaces::PlacementError;
    use golf_spaces::Rigid;
    let shift = Isometry3::translation(f64::MAX, 0., 0.);
    let placement = Rigid::new(shift)?;
    assert_eq!(placement.compose(placement), Err(PlacementError::Overflow));
    assert_eq!(placement.raw(), &shift);

    let diagonal = Isometry3::from_parts(
        Vector3::new(f64::MAX, f64::MAX, 0.),
        Rotation3::from_rotation_z(std::f64::consts::FRAC_PI_4),
    );
    let placement = Rigid::new(diagonal)?;
    assert_eq!(placement.inverse(), Err(PlacementError::Overflow));
    assert_eq!(placement.raw(), &diagonal);
    Ok(())
}

#[test]
fn checked_rotations_reject_invalid_operands_and_normalize_accepted_ones()
-> Result<(), golf_spaces::PlacementError> {
    use golf_spaces::Isometry2;
    use golf_spaces::Isometry3;
    use golf_spaces::PlacementError;
    use golf_spaces::Rigid;
    use golf_spaces::Rotation2;
    use golf_spaces::Vector2;
    let (s, c) = golf_spaces::real::sin_cos(4_f64.to_radians());
    let (s, c) = (f64::from(s as f32), f64::from(c as f32));
    let profile = Rigid::new(Isometry2::from_rotation(Rotation2::from_cos_sin_unchecked(
        c, s,
    )))?;
    assert!((profile.transform_vector(Vector2::X).length() - 1.).abs() <= f64::EPSILON);
    let turn = Rigid::new(Isometry3::from_rotation(Rotation3::from_array([
        0., 0., s, c,
    ])))?;
    assert!((turn.transform_point(Vector3::Z * 100.).z - 100.).abs() <= ROUNDING);
    for scale in [2., 0.5] {
        let pose = Isometry3::from_rotation(Rotation3::from_array([0., 0., 0., scale]));
        assert_eq!(Rigid::new(pose), Err(PlacementError::Invalid));
        assert!(matches!(
            golf_spaces::typed::Isometry::<golf_spaces::Part, golf_spaces::Part, 3>::from_raw(pose),
            Err(PlacementError::Invalid)
        ));
    }
    Ok(())
}
