/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The contract in CONTRACT.md.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::TAU;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::FrameMode;
use golf_core::geometry::Line;
use golf_core::geometry::LoftSection;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Sinusoid;
use golf_core::geometry::Surface;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_spaces::Error;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;
use golf_surfacing::FrameOptions;
use golf_surfacing::FrenetTwist;
use golf_surfacing::PathSegment;
use golf_surfacing::Piece;
use golf_surfacing::SeparationOptions;
use golf_surfacing::SurfacingError;
use golf_surfacing::SweptSection;
use golf_surfacing::frenet_frame;
use golf_surfacing::rotation_minimizing_frame;
use golf_surfacing::validate_sweep_separation;

/// How near, in millimetres, a computed point must be to where it should be.
const NEAR: f64 = 1e-12;

/// How near, in millimetres, a computed point 1e9 from the origin must be to where it should be.
const FAR: f64 = 1e-6;

/// The tolerance blends are made to.
const TOLERANCE: f64 = 1e-7;

fn line(a: [f64; 3], b: [f64; 3]) -> LoftSection {
    let (line, isometry) =
        Line::between(&Point3::from(a), &Point3::from(b)).expect("the ends are apart");
    let span = Curve::<Vector3>::Line(line).span();
    LoftSection {
        curve: Curve::Line(line),
        isometry: golf_spaces::Rigid::new(isometry).expect("finite section placement"),
        range: (0., span),
    }
}

fn circle(radius: f64, z: f64) -> LoftSection {
    let circle = Circle::full(radius).expect("the circle is valid");
    LoftSection {
        curve: Curve::Circle(circle),
        isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
            .expect("finite section placement"),
        range: (0., radius * TAU),
    }
}

/// A square of side 6 about the z axis at height `z`, anticlockwise from its corner at -x, -y.
fn square(z: f64) -> Vec<LoftSection> {
    let c = [[-3., -3.], [3., -3.], [3., 3.], [-3., 3.]];
    (0..4)
        .map(|k| {
            let (a, b) = (c[k], c[(k + 1) % 4]);
            line([a[0], a[1], z], [b[0], b[1], z])
        })
        .collect()
}

fn at(s: &LoftSection, t: f64) -> Point3 {
    s.isometry * s.curve.point(Umm(t))
}

#[test]
fn a_circle_and_a_square_are_cut_where_either_has_a_corner() {
    let pieces = golf_surfacing::compatible(
        &[vec![circle(4., 0.)], square(10.)],
        golf_surfacing::LoftMatching::Length,
        TOLERANCE,
    )
    .expect("the sections are closed");
    // The circle's start, and the square's four corners.
    assert_eq!(pieces.iter().map(Vec::len).collect::<Vec<_>>(), vec![5, 5]);
    // The square starts at its point nearest the circle's start, on its side at +x.
    let start = &pieces[1][0].section;
    assert!((at(start, start.range.0) - Point3::new(3., 0., 10.)).length() <= NEAR);
    // Each corner of the square matches the circle's point in its direction.
    for (k, (c, s)) in pieces[0].iter().zip(&pieces[1]).enumerate().skip(1) {
        let (c, s) = (&c.section, &s.section);
        let angle = FRAC_PI_2 * (k as f64 - 0.5);
        let on_circle = Point3::new(4. * angle.cos(), 4. * angle.sin(), 0.);
        assert!((at(c, c.range.0) - on_circle).length() <= NEAR);
        let corner = at(s, s.range.0);
        assert!(
            (corner.truncate().normalize() - on_circle.truncate().normalize()).length() <= NEAR
        );
    }
}

#[test]
fn a_loft_needs_two_sections_each_with_curves() {
    assert_eq!(
        golf_surfacing::compatible(
            &[square(0.)],
            golf_surfacing::LoftMatching::Length,
            TOLERANCE
        ),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::LoftSections
        ))
    );
    assert_eq!(
        golf_surfacing::compatible(
            &[square(0.), Vec::new()],
            golf_surfacing::LoftMatching::Length,
            TOLERANCE
        ),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::EmptySection
        ))
    );
}

#[test]
fn a_section_of_one_closed_curve_is_moved_round_to_its_start_and_not_cut() {
    let turned = LoftSection {
        isometry: golf_spaces::Rigid::new(Isometry3::from_parts(
            Vector3::new(0., 0., 10.),
            Rotation3::from_axis_angle(Vector3::Z, 0.5),
        ))
        .expect("finite section placement"),
        ..circle(4., 0.)
    };
    let pieces = golf_surfacing::compatible(
        &[vec![circle(4., 0.)], vec![turned]],
        golf_surfacing::LoftMatching::Length,
        TOLERANCE,
    )
    .expect("both are closed");
    assert_eq!(pieces.iter().map(Vec::len).collect::<Vec<_>>(), vec![1, 1]);
    let (a, b) = pieces[1][0].section.range;
    assert!((b - a - 8. * PI).abs() <= NEAR, "{a} to {b}");
    let start = at(&pieces[1][0].section, a);
    assert!(
        (start - Point3::new(4., 0., 10.)).length() <= NEAR,
        "{start:?}"
    );
}

#[test]
fn sections_matched_curve_to_curve_are_their_curves_started_alike() {
    // The second square turned a little more than a quarter turn: its curves are matched with the
    // first's whose starts are nearest, a quarter turn round, and none is cut.
    let pieces = golf_surfacing::compatible(
        &[square(0.), turned_by(square(10.), 1.7)],
        golf_surfacing::LoftMatching::Curves,
        TOLERANCE,
    )
    .expect("both are closed");
    assert_eq!(pieces.iter().map(Vec::len).collect::<Vec<_>>(), vec![4, 4]);
    assert_eq!(
        pieces[1].iter().map(|p| p.source).collect::<Vec<_>>(),
        vec![3, 0, 1, 2]
    );
    // A circle, of one curve, still starts nearest where the one before starts.
    let turned = LoftSection {
        isometry: golf_spaces::Rigid::new(Isometry3::from_parts(
            Vector3::new(0., 0., 10.),
            Rotation3::from_axis_angle(Vector3::Z, 0.5),
        ))
        .expect("finite section placement"),
        ..circle(4., 0.)
    };
    let pieces = golf_surfacing::compatible(
        &[vec![circle(4., 0.)], vec![turned]],
        golf_surfacing::LoftMatching::Curves,
        TOLERANCE,
    )
    .expect("both are closed");
    let start = at(&pieces[1][0].section, pieces[1][0].section.range.0);
    assert!(
        (start - Point3::new(4., 0., 10.)).length() <= NEAR,
        "{start:?}"
    );
    // Sections of different numbers of curves cannot be matched curve to curve.
    assert_eq!(
        golf_surfacing::compatible(
            &[square(0.), vec![circle(4., 10.)]],
            golf_surfacing::LoftMatching::Curves,
            TOLERANCE
        ),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::SectionCurveCounts
        ))
    );
}

/// `section` turned about the z axis by `angle`.
fn turned_by(section: Vec<LoftSection>, angle: f64) -> Vec<LoftSection> {
    section
        .into_iter()
        .map(|s| LoftSection {
            isometry: golf_spaces::Rigid::new(
                Isometry3::rotation(Vector3::Z * angle) * *s.isometry.raw(),
            )
            .expect("finite section placement"),
            ..s
        })
        .collect()
}

#[test]
fn a_start_within_the_tolerance_of_a_curves_end_is_that_end() {
    // Turned so little that the point nearest the section before's start is a few times the
    // tolerance along a side from its corner.
    let squares = [square(0.), turned_by(square(10.), 4e-8)];
    let pieces =
        golf_surfacing::compatible(&squares, golf_surfacing::LoftMatching::Length, TOLERANCE)
            .expect("both are closed");
    assert_eq!(pieces.iter().map(Vec::len).collect::<Vec<_>>(), vec![4, 4]);
    for piece in &pieces[1] {
        let source = &squares[1][piece.source];
        assert_eq!(piece.section.range, source.range);
    }
}

#[test]
fn a_curve_shorter_than_the_tolerance_has_no_piece_of_its_own() {
    // The square with its first side split half the tolerance from its start.
    let short = TOLERANCE / 2.;
    let mut split = square(0.);
    split.splice(
        0..1,
        [
            line([-3., -3., 0.], [-3. + short, -3., 0.]),
            line([-3. + short, -3., 0.], [3., -3., 0.]),
        ],
    );
    let pieces = golf_surfacing::compatible(
        &[split, square(10.)],
        golf_surfacing::LoftMatching::Length,
        TOLERANCE,
    )
    .expect("both are closed");
    assert_eq!(pieces.iter().map(Vec::len).collect::<Vec<_>>(), vec![4, 4]);
}

#[test]
fn a_section_of_one_closed_curve_with_no_period_is_cut_at_its_start() {
    // The square of side 6 at height 10 as one polyline from its corner at -x, -y, which starts
    // nearest the circle's start halfway along its side at +x.
    let corners = [[-3., -3.], [3., -3.], [3., 3.], [-3., 3.], [-3., -3.]]
        .map(|[x, y]| Point3::new(x, y, 10.))
        .to_vec();
    let polyline = Curve::Polyline(
        golf_core::geometry::Polyline::new(corners).expect("the corners are apart"),
    );
    let square = LoftSection {
        range: (0., polyline.span()),
        curve: polyline,
        isometry: golf_spaces::Rigid::IDENTITY,
    };
    let pieces = golf_surfacing::compatible(
        &[vec![circle(4., 0.)], vec![square]],
        golf_surfacing::LoftMatching::Length,
        TOLERANCE,
    )
    .expect("both are closed");
    let ranges = pieces[1]
        .iter()
        .map(|p| p.section.range)
        .collect::<Vec<_>>();
    assert_eq!(ranges, [(9., 24.), (0., 9.)]);
}

#[test]
fn a_section_of_one_closed_curve_with_no_period_is_not_cut_curve_to_curve() {
    // As above, but matched curve to curve: the polyline is one curve, kept whole from its start.
    let corners = [[-3., -3.], [3., -3.], [3., 3.], [-3., 3.], [-3., -3.]]
        .map(|[x, y]| Point3::new(x, y, 10.))
        .to_vec();
    let polyline = Curve::Polyline(
        golf_core::geometry::Polyline::new(corners).expect("the corners are apart"),
    );
    let square = LoftSection {
        range: (0., polyline.span()),
        curve: polyline,
        isometry: golf_spaces::Rigid::IDENTITY,
    };
    let pieces = golf_surfacing::compatible(
        &[vec![circle(4., 0.)], vec![square]],
        golf_surfacing::LoftMatching::Curves,
        TOLERANCE,
    )
    .expect("both are closed");
    let ranges = pieces[1]
        .iter()
        .map(|p| p.section.range)
        .collect::<Vec<_>>();
    assert_eq!(ranges, [(0., 24.)]);
}

#[test]
fn a_section_turning_the_other_way_is_run_the_way_the_first_turns() {
    let backwards = square(5.)
        .into_iter()
        .rev()
        .map(|s| LoftSection {
            range: (s.range.1, s.range.0),
            ..s
        })
        .collect::<Vec<_>>();
    let pieces = golf_surfacing::compatible(
        &[square(0.), backwards],
        golf_surfacing::LoftMatching::Length,
        TOLERANCE,
    )
    .expect("the sections are closed");
    for (a, b) in pieces[0].iter().zip(&pieces[1]) {
        let (pa, pb) = (
            at(&a.section, a.section.range.0),
            at(&b.section, b.section.range.0),
        );
        assert!((pa.truncate() - pb.truncate()).length() <= NEAR);
    }
}

#[test]
fn a_section_far_from_the_origin_is_run_the_way_the_first_turns() {
    let far = |s: LoftSection| LoftSection {
        isometry: golf_spaces::Rigid::new(
            Isometry3::translation(1.234_567_89e9, 9.876_543_21e8, 0.)
                * Isometry3::rotation(Vector3::Z * 0.3)
                * *s.isometry.raw(),
        )
        .expect("finite section placement"),
        ..s
    };
    let backwards = square(5.)
        .into_iter()
        .rev()
        .map(|s| LoftSection {
            range: (s.range.1, s.range.0),
            ..far(s)
        })
        .collect::<Vec<_>>();
    let first = square(0.).into_iter().map(far).collect::<Vec<_>>();
    let pieces = golf_surfacing::compatible(
        &[first, backwards],
        golf_surfacing::LoftMatching::Length,
        TOLERANCE,
    )
    .expect("the sections are closed");
    for (a, b) in pieces[0].iter().zip(&pieces[1]) {
        let (pa, pb) = (
            at(&a.section, a.section.range.0),
            at(&b.section, b.section.range.0),
        );
        assert!(
            (pa.truncate() - pb.truncate()).length() <= FAR,
            "{pa:?} {pb:?}"
        );
    }
}

#[test]
fn sections_are_spaced_by_the_distances_between_their_centres() {
    let v = golf_surfacing::spacing(&[vec![circle(4., 0.)], square(10.), vec![circle(2., 13.)]]);
    assert!((v[1] - 10.).abs() <= NEAR && (v[2] - 13.).abs() <= NEAR);
}

/// The square of [`square`] with its side at +x as `parts` lines of equal length.
fn split_square(z: f64, parts: usize) -> Vec<LoftSection> {
    let mut sides = square(z);
    let side = (0..parts)
        .map(|k| {
            let y = |k: usize| -3. + 6. * k as f64 / parts as f64;
            line([3., y(k), z], [3., y(k + 1), z])
        })
        .collect::<Vec<_>>();
    sides.splice(1..2, side);
    sides
}

#[test]
fn a_sections_centre_is_the_centre_of_its_curves_by_length() {
    // Splitting a side into more lines does not move the centre.
    let v = golf_surfacing::spacing(&[square(0.), split_square(10., 5)]);
    assert!((v[1] - 10.).abs() <= NEAR, "{v:?}");
    // A half circle of radius 2 closed by its diameter has its centre 2 r / (π + 2) from the
    // diameter's middle.
    let half = Circle::new(2., 2. * PI).expect("the arc is valid");
    let closed = vec![
        LoftSection {
            curve: Curve::Circle(half),
            isometry: golf_spaces::Rigid::IDENTITY,
            range: (0., 2. * PI),
        },
        line([-2., 0., 0.], [2., 0., 0.]),
    ];
    let v = golf_surfacing::spacing(&[closed, vec![circle(2., 10.)]]);
    let off = 4. / (PI + 2.);
    assert!((v[1] - (100. + off * off).sqrt()).abs() <= NEAR, "{v:?}");
}

#[test]
fn a_loft_face_runs_through_each_piece_and_its_pcurves_share_their_edges_u() {
    let sections = [vec![circle(4., 0.)], square(10.)];
    let pieces =
        golf_surfacing::compatible(&sections, golf_surfacing::LoftMatching::Length, TOLERANCE)
            .expect("the sections are closed");
    let v = golf_surfacing::spacing(&sections);
    let face = golf_surfacing::loft_face(&[&pieces[0][2], &pieces[1][2]], &v, false)
        .expect("the pieces make a face");
    for (piece, pcurve) in [&pieces[0][2], &pieces[1][2]].iter().zip(&face.pcurves) {
        let (a, b) = piece.section.range;
        for s in [0., 0.3, 1.] {
            let t = a + (b - a) * s;
            let uv = pcurve.point(Umm(t));
            let on_face = face.surface.point(UVmm(uv.0));
            assert!((on_face - at(&piece.section, t)).length() <= NEAR);
        }
    }
}

/// A piece of a loft section: all of `section`.
fn piece(section: LoftSection) -> Piece {
    Piece { source: 0, section }
}

/// A quarter of the circle of `radius` about the z axis at height `z`, from +x.
fn quarter(radius: f64, z: f64) -> LoftSection {
    let arc = Circle::new(radius, FRAC_PI_2 * radius).expect("the arc is valid");
    LoftSection {
        curve: Curve::Circle(arc),
        isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
            .expect("finite section placement"),
        range: (0., FRAC_PI_2 * radius),
    }
}

#[test]
fn a_loft_face_that_is_a_plane_cylinder_or_cone_has_a_proven_distance() {
    let simpler = |pieces: [Piece; 2]| {
        let face = golf_surfacing::loft_face(&[&pieces[0], &pieces[1]], &[0., 1.], false)
            .expect("the pieces make a face");
        golf_surfacing::simpler(&face.surface, TOLERANCE)
    };
    // The side of a box, and a quarter of a flat ring, which arcs of different radii bound.
    for sides in [
        [square(0.)[1].clone(), square(5.)[1].clone()],
        [quarter(1., 0.), quarter(2., 0.)],
    ] {
        let (surface, _, error) = simpler(sides.map(piece)).expect("the face is flat");
        assert!(matches!(surface, Surface::Plane(_)), "{surface:?}");
        assert!(error.is_proven() && error.bound() <= TOLERANCE, "{error:?}");
    }
    // A quarter of a coaxial tube, proved analytically.
    let (surface, _, error) =
        simpler([quarter(2., 0.), quarter(2., 5.)].map(piece)).expect("the face is a tube");
    assert!(matches!(surface, Surface::Cylinder(_)), "{surface:?}");
    assert!(error.is_proven() && error.bound() <= TOLERANCE, "{error:?}");
    // A quarter of a coaxial cone, proved analytically.
    let (surface, _, error) =
        simpler([quarter(2., 0.), quarter(1., 5.)].map(piece)).expect("the face is a cone");
    assert!(matches!(surface, Surface::Cone(_)), "{surface:?}");
    assert!(error.is_proven() && error.bound() <= TOLERANCE, "{error:?}");
    // The top arc's axis tilted so little that its points move by a fifth of the tolerance.
    let tilted = LoftSection {
        isometry: golf_spaces::Rigid::new(
            Isometry3::translation(0., 0., 5.)
                * Isometry3::rotation(Vector3::X * (TOLERANCE / 5. / 2.)),
        )
        .expect("finite section placement"),
        ..quarter(2., 0.)
    };
    let (surface, _, error) =
        simpler([quarter(2., 0.), tilted].map(piece)).expect("the face is a tube");
    assert!(matches!(surface, Surface::Cylinder(_)), "{surface:?}");
    assert!(error.is_proven() && error.bound() <= TOLERANCE, "{error:?}");
}

#[test]
fn a_loft_face_through_whole_closed_sections_goes_all_the_way_round() {
    let (a, b) = (piece(circle(4., 0.)), piece(circle(2., 10.)));
    let face = golf_surfacing::loft_face(&[&a, &b], &[0., 10.], true).expect("the circles loft");
    let length = 8. * PI;
    assert_eq!(face.surface.periods(), [Some(length), None]);
    for u in [0.3, 2.] {
        let (p, q) = (UVmm::new(u, 4.), UVmm::new(u + length, 4.));
        assert!((face.surface.point(p) - face.surface.point(q)).length() <= NEAR);
    }
    // The points at one `u` are at the same share of each piece's parameter.
    for share in [0.25, 0.6] {
        let u = length * share;
        for (piece, v) in [(&a, 0.), (&b, 10.)] {
            let (lo, hi) = piece.section.range;
            let on = at(&piece.section, lo + (hi - lo) * share);
            assert!((face.surface.point(UVmm::new(u, v)) - on).length() <= NEAR);
        }
    }
}

#[test]
fn a_loft_spline_averages_the_sections_v_for_its_knots_and_two_sections_need_none() {
    assert!(
        golf_surfacing::loft_spline(&[0., 2.])
            .expect("the sections are apart")
            .is_none()
    );
    let spline = golf_surfacing::loft_spline(&[0., 1., 2., 6., 9.])
        .expect("the sections are apart")
        .expect("five sections take a spline");
    assert_eq!(spline.knots.degree(), 3);
    assert_eq!(spline.knots.knots(), [0., 0., 0., 0., 3., 9., 9., 9., 9.]);
    // At each section's `v`, the spline gives that section all the weight.
    for (j, &v) in [0., 1., 2., 6., 9.].iter().enumerate() {
        let basis = spline.knots.basis_values(v);
        for k in 0..5 {
            let weight = (0..5)
                .map(|i| basis[i] * spline.inverse[(i, k)])
                .sum::<f64>();
            let expected = if j == k { 1. } else { 0. };
            assert!((weight - expected).abs() <= NEAR, "{j} {k}: {weight}");
        }
    }
}

#[test]
fn a_loft_spline_through_sections_at_one_v_is_refused() {
    assert_eq!(
        golf_surfacing::loft_spline(&[0., 0., 0.]).err(),
        Some(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::SectionsAtSameV
        ))
    );
}

#[test]
fn a_loft_spline_through_a_section_at_no_number_gives_the_knots_error() {
    // The inner knot, the mean of the three middle sections' `v`, is NaN.
    assert_eq!(
        golf_surfacing::loft_spline(&[0., 1., f64::NAN, 3., 4.]).err(),
        Some(SurfacingError::Geometry(
            golf_core::geometry::GeometryError::KnotNotFinite { index: 4 }
        ))
    );
}

#[test]
fn a_straight_pcurve_runs_from_one_end_to_the_other_at_a_steady_rate() {
    let (a, b) = (Point2::new(0., 2.), Point2::new(3., 2.));
    for range in [(1., 4.), (2., 8.), (8., 2.)] {
        let pcurve = golf_surfacing::linear_pcurve(range, a, b).expect("the range is past zero");
        assert!((pcurve.point(Umm(range.0)).0 - a).length() <= NEAR);
        assert!((pcurve.point(Umm(range.1)).0 - b).length() <= NEAR);
        let middle = pcurve.point(Umm((range.0 + range.1) / 2.)).0;
        assert!((middle - Point2::new(1.5, 2.)).length() <= NEAR);
    }
}

#[test]
fn a_profile_moves_along_a_line_and_turns_round_an_arc() {
    let path = [
        PathSegment::Line {
            from: Point3::new(0., 0., 0.),
            to: Point3::new(10., 0., 0.),
        },
        PathSegment::Arc {
            centre: Point3::new(10., 5., 0.),
            axis: Vector3::Z,
            from: Point3::new(10., 0., 0.),
            angle: FRAC_PI_2,
        },
        PathSegment::Line {
            from: Point3::new(15., 5., 0.),
            to: Point3::new(15., 9., 0.),
        },
    ];
    let stations = golf_surfacing::stations(&path, TOLERANCE).expect("the path is smooth");
    let corner = Point3::new(0., 1., 1.);
    assert!((stations[1] * corner - Point3::new(10., 1., 1.)).length() <= NEAR);
    // A quarter turn about (10, 5): the point 4 from the centre towards -y ends 4 from it towards
    // +x.
    assert!((stations[2] * corner - Point3::new(14., 5., 1.)).length() <= NEAR);
    let turned = [
        path[0],
        PathSegment::Line {
            from: Point3::new(10., 0., 0.),
            to: Point3::new(10., 4., 0.),
        },
    ];
    assert_eq!(
        golf_surfacing::stations(&turned, TOLERANCE),
        Err(SurfacingError::Unsupported(
            golf_surfacing::UnsupportedInput::PathCorner
        ))
    );
    let apart = [
        path[0],
        PathSegment::Line {
            from: Point3::new(11., 0., 0.),
            to: Point3::new(15., 0., 0.),
        },
    ];
    assert_eq!(
        golf_surfacing::stations(&apart, TOLERANCE),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::PathGap
        ))
    );
}

#[test]
fn a_path_meets_and_runs_on_smoothly_within_the_tolerance() {
    let line = |from: [f64; 3], to: [f64; 3]| PathSegment::Line {
        from: Point3::from(from),
        to: Point3::from(to),
    };
    // A gap at the joint and a turn there each a fifth of the tolerance over the pieces' length.
    let gap = TOLERANCE / 5.;
    let turn = TOLERANCE / 5. / 10.;
    let path = [
        line([0., 0., 0.], [10., 0., 0.]),
        line([10. + gap, 0., 0.], [20., 10. * turn, 0.]),
    ];
    let stations = golf_surfacing::stations(&path, TOLERANCE).expect("the path is smooth");
    assert_eq!(stations.len(), 2);
    // Ten times as far apart, or turning ten times as much, is past the tolerance.
    let apart = [path[0], line([10. + 10. * gap, 0., 0.], [20., 0., 0.])];
    assert_eq!(
        golf_surfacing::stations(&apart, TOLERANCE),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::PathGap
        ))
    );
    let turned = [path[0], line([10., 0., 0.], [20., 100. * turn, 0.])];
    assert_eq!(
        golf_surfacing::stations(&turned, TOLERANCE),
        Err(SurfacingError::Unsupported(
            golf_surfacing::UnsupportedInput::PathCorner
        ))
    );
}

#[test]
fn an_arc_whose_angle_is_zero_or_not_finite_is_a_piece_of_no_length() {
    for angle in [0., -0., f64::NAN, f64::INFINITY] {
        let arc = PathSegment::Arc {
            centre: Point3::new(10., 5., 0.),
            axis: Vector3::Z,
            from: Point3::new(10., 0., 0.),
            angle,
        };
        assert_eq!(arc.directions(), None, "{angle}");
        assert_eq!(
            golf_surfacing::stations(&[arc], TOLERANCE),
            Err(SurfacingError::Invalid(
                golf_surfacing::InvalidInput::PathPieceLength
            )),
            "{angle}"
        );
    }
}

#[test]
fn a_box_edge_s_fillet_axis_is_the_radius_in_from_both_faces() {
    let (top, front) = (Vector3::Z, -Vector3::Y);
    // The top runs along its front edge towards +x.
    let along = Vector3::X;
    let p = Point3::new(0., -5., 5.);
    let axis = golf_surfacing::fillet_axis(&p, &along, &top, &front, 1., true, TOLERANCE)
        .expect("the faces meet");
    assert!((axis - Point3::new(0., -4., 4.)).length() <= NEAR);
    let centre =
        golf_surfacing::corner_centre(&p, [&top, &front, &Vector3::X], 1., true, TOLERANCE)
            .expect("they meet");
    assert!((centre - Point3::new(-1., -4., 4.)).length() <= NEAR);
    // Where a floor meets a wall behind it, the edge is concave and the axis is outside the part.
    let wall = Vector3::Y;
    let axis =
        golf_surfacing::fillet_axis(&Point3::ZERO, &along, &top, &wall, 1., false, TOLERANCE)
            .expect("the faces meet");
    assert!((axis - Point3::new(0., 1., 1.)).length() <= NEAR);
}

#[test]
fn faces_so_near_parallel_that_rounding_moves_the_ball_past_the_tolerance_are_refused() {
    let (top, along, p) = (Vector3::Z, Vector3::X, Point3::ZERO);
    assert_eq!(
        golf_surfacing::fillet_axis(&p, &along, &top, &-top, 1., true, TOLERANCE),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::ParallelFaces
        ))
    );
    // A thin wedge, its faces 1e-9 rad from parallel.
    let under = -Vector3::new(0., (1e-9_f64).sin(), (1e-9_f64).cos());
    assert_eq!(
        golf_surfacing::fillet_axis(&p, &along, &top, &under, 1., true, TOLERANCE),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::ParallelFaces
        ))
    );
    // Three planes, two of them 1e-9 rad from each other.
    let front = -Vector3::Y;
    let tilted = Vector3::new((1e-9_f64).sin(), 0., (1e-9_f64).cos());
    assert_eq!(
        golf_surfacing::corner_centre(&p, [&top, &front, &tilted], 1., true, TOLERANCE),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::CornerNotAPoint
        ))
    );
}

#[test]
fn an_arc_from_its_centre_or_a_cut_by_a_plane_of_no_normal_is_refused() {
    let (centre, to, near) = (
        Point3::ZERO,
        Point3::new(0., 1., 0.),
        Point3::new(1., 1., 0.),
    );
    assert_eq!(
        golf_surfacing::circle_arc(&centre, &Vector3::Z, &centre, &to, &near),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::ArcRadius
        ))
    );
    let from = Point3::new(1., 0., 0.);
    assert_eq!(
        golf_surfacing::circle_arc(&centre, &Vector3::ZERO, &from, &to, &near),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::ArcNormal
        ))
    );
    let axis = golf_surfacing::Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let plane = golf_surfacing::Through {
        point: Point3::ZERO,
        direction: Vector3::ZERO,
    };
    assert_eq!(
        golf_surfacing::cylinder_plane_arc(&axis, 1., &plane, [&from, &to], &near, TOLERANCE),
        Err(SurfacingError::Invalid(
            golf_surfacing::InvalidInput::PlaneNormal
        ))
    );
}

#[test]
fn a_plane_square_to_a_cylinders_slanted_axis_cuts_it_in_a_circle_of_no_error() {
    // Along (1, 1, 1), the unit axis's dot product with itself rounds to just over 1.
    let slant = Vector3::new(1., 1., 1.);
    let axis = golf_surfacing::Through {
        point: Point3::ZERO,
        direction: slant,
    };
    let plane = golf_surfacing::Through {
        point: Point3::ZERO,
        direction: slant,
    };
    let from = Point3::from(Vector3::new(1., -1., 0.).normalize());
    let to = Point3::from(Vector3::new(1., 1., -2.).normalize());
    let near = from + (to - Point3::ZERO);
    let (curve, _, error) =
        golf_surfacing::cylinder_plane_arc(&axis, 1., &plane, [&from, &to], &near, TOLERANCE)
            .expect("an arc of the circle");
    assert!(
        matches!(curve, golf_core::geometry::Curve::Circle(_)),
        "{curve:?}"
    );
    assert_eq!(error.bound(), 0.);
}

#[test]
fn an_arc_goes_the_way_round_nearer_the_point_given() {
    let (centre, from, to) = (
        Point3::ZERO,
        Point3::new(1., 0., 0.),
        Point3::new(0., 1., 0.),
    );
    for (near, length) in [
        (Point3::new(1., 1., 0.), FRAC_PI_2),
        (Point3::new(-1., -1., 0.), 3. * FRAC_PI_2),
    ] {
        let (arc, isometry) =
            golf_surfacing::circle_arc(&centre, &Vector3::Z, &from, &to, &near).expect("an arc");
        assert!((arc.span() - length).abs() <= NEAR);
        assert!((isometry * arc.point(Umm(arc.span())) - to).length() <= NEAR);
    }
}

#[test]
fn an_ellipse_arc_goes_the_way_round_nearer_the_point_given() {
    let (major, minor) = (Vector3::X, Vector3::Y);
    let (from, to) = (Point3::new(2., 0., 0.), Point3::new(0., 1., 0.));
    // `u` runs at the mean of the radii per radian.
    for (near, length) in [
        (Point3::new(1., 1., 0.), 1.5 * FRAC_PI_2),
        (Point3::new(-1., -1., 0.), 4.5 * FRAC_PI_2),
    ] {
        let (arc, isometry) = golf_surfacing::ellipse_arc(
            &Point3::ZERO,
            (&major, &minor),
            (2., 1.),
            &from,
            &to,
            &near,
        )
        .expect("an arc");
        assert!(matches!(arc, Curve::Ellipse(_)), "{arc:?}");
        assert!((arc.span() - length).abs() <= NEAR, "{arc:?}");
        assert!((isometry * arc.point(Umm(0.)) - from).length() <= NEAR);
        assert!((isometry * arc.point(Umm(arc.span())) - to).length() <= NEAR);
    }
}

#[test]
fn a_plane_cuts_a_cylinder_in_a_circle_where_the_ellipses_radii_differ_by_a_tenth_of_the_tolerance()
{
    let axis = golf_surfacing::Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let (from, to) = (Point3::new(0., -1., 0.), Point3::new(0., 1., 0.));
    let near = Point3::new(1., 0., 0.);
    // Tilted by 4e-5 the radii differ by 8e-10, and by 1e-3 by 5e-7, either side of 1e-8.
    for (tilt, circle) in [(4e-5, true), (1e-3, false)] {
        let plane = golf_surfacing::Through {
            point: Point3::ZERO,
            direction: Vector3::new(f64::sin(tilt), 0., f64::cos(tilt)),
        };
        let (arc, _, error) =
            golf_surfacing::cylinder_plane_arc(&axis, 1., &plane, [&from, &to], &near, TOLERANCE)
                .expect("an arc");
        assert_eq!(matches!(arc, Curve::Circle(_)), circle);
        // A circle is as far from the cut as the ellipse's radii differ.
        let apart = if circle { 1. / tilt.cos() - 1. } else { 0. };
        assert_eq!(error, Error::proven(apart));
    }
}

#[test]
fn a_slanted_plane_cuts_a_cylinder_in_an_ellipse_through_both_points() {
    let axis = golf_surfacing::Through {
        point: Point3::ZERO,
        direction: Vector3::Z,
    };
    let plane = golf_surfacing::Through {
        point: Point3::ZERO,
        direction: Vector3::new(1., 0., 1.),
    };
    let (from, to) = (Point3::new(0., -1., 0.), Point3::new(0., 1., 0.));
    let near = Point3::new(1., 0., -1.);
    let (arc, isometry, error) =
        golf_surfacing::cylinder_plane_arc(&axis, 1., &plane, [&from, &to], &near, TOLERANCE)
            .expect("an arc");
    assert!(matches!(arc, Curve::Ellipse(_)));
    assert_eq!(error, Error::ZERO);
    let middle = isometry * arc.point(Umm(arc.span() / 2.));
    assert!((middle - near).length() <= NEAR);
    assert!((isometry * arc.point(Umm(0.)) - from).length() <= NEAR);
}

#[test]
fn transported_helix_frames_match_the_analytic_frame_within_the_tolerance() {
    let options = FrameOptions {
        profile_radius: 0.4,
        tolerance: 1e-6,
        ..Default::default()
    };
    for turns in [-12., 12.] {
        let path = Placed::new(
            Sinusoid::helix(3., 2., turns)
                .expect("regular helix")
                .into(),
            golf_spaces::Rigid::IDENTITY,
        );
        let exact = SweepFrame::analytic(path.clone(), -Vector3::X, FrameMode::RotationMinimizing)
            .expect("analytic helix frame");
        let frame = rotation_minimizing_frame(path, -Vector3::X, &options)
            .expect("the regular helix meets the spatial tolerance");
        for i in 0..=500 {
            let u = Umm(frame.path().geometry.span() * i as f64 / 500.);
            let actual = frame.derivatives::<1>(u).expect("bounded evaluation");
            let expected = exact.derivatives::<1>(u).expect("analytic evaluation");
            let error = options.profile_radius * (actual.axes[0][0] - expected.axes[0][0]).length();
            assert!(error <= options.tolerance, "{u:?}: {error}");
        }
    }
}

#[test]
fn spline_transport_passes_an_inflection_and_straight_regions() {
    let spline = NurbsCurve::new(
        golf_core::nurbs::Spline::bezier(vec![
            Point3::new(0., -0.5, 0.),
            Point3::new(4. / 3., 0.5, 0.),
            Point3::new(8. / 3., -0.5, 0.),
            Point3::new(4., 0.5, 0.),
        ])
        .expect("regular planar cubic"),
    )
    .expect("curve starts at zero");
    for curve in [
        Curve::from(spline),
        Curve::from(Line::new(4.).expect("positive line length")),
    ] {
        let frame = rotation_minimizing_frame(
            Placed::new(curve, golf_spaces::Rigid::IDENTITY),
            Vector3::Z,
            &FrameOptions::default(),
        )
        .expect("rotation minimizing transport admits zero curvature");
        for i in 0..=100 {
            let u = Umm(frame.path().geometry.span() * i as f64 / 100.);
            let at = frame
                .derivatives::<3>(u)
                .expect("second derivatives exist at the inflection");
            assert!((at.axes[0][0] - Vector3::Z).length() <= NEAR);
            assert!(at.axes[0][1].length() <= NEAR);
            assert!(at.axes[0][2].length() <= NEAR);
        }
    }
}

#[test]
fn spatial_spline_frames_agree_with_independent_runge_kutta_transport() {
    const REFERENCE_STEPS: usize = 4000;
    let parameters = [0., 1., 2., 3., 4., 5., 6.];
    let points = parameters.map(|t: f64| Point3::new(t, t.sin(), (t * 0.7).cos()));
    let curve: Curve = NurbsCurve::new(
        golf_core::nurbs::Spline::interpolate(&parameters, &points, 3, [None, None])
            .expect("regular spatial spline interpolation"),
    )
    .expect("curve domain")
    .into();
    let options = FrameOptions {
        tolerance: 1e-6,
        profile_radius: 2.,
        ..Default::default()
    };
    let rational: Curve = NurbsCurve::new(
        golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::bezier(3).expect("cubic rational knots"),
            vec![
                Point3::ZERO,
                Point3::new(1., 1., 1.),
                Point3::new(2., -1., 1.),
                Point3::new(3., 0., 0.),
            ],
            Some(vec![1., 0.4, 2., 1.]),
        )
        .expect("positive rational weights"),
    )
    .expect("rational curve domain")
    .into();
    for curve in [curve, rational] {
        let frame = rotation_minimizing_frame(
            Placed::new(curve.clone(), golf_spaces::Rigid::IDENTITY),
            Vector3::Y,
            &options,
        )
        .expect("spatial cubic transport settles");
        let breaks = frame.derivative_breaks();
        for (knot, _) in curve.derivative_breaks() {
            assert!(breaks.contains(&knot));
        }
        let tangent = |u| {
            let [_, d, dd] = curve.derivatives::<3>(Umm(u)).expect("spline derivatives");
            let t = d.normalize();
            (t, (dd - t * t.dot(dd)) / d.length())
        };
        let derivative = |u, x: Vector3| {
            let (t, dt) = tangent(u);
            -t * dt.dot(x)
        };
        let (t, _) = tangent(0.);
        let mut x = (Vector3::Y - t * t.y).normalize();
        let h = curve.span() / REFERENCE_STEPS as f64;
        for i in 0..REFERENCE_STEPS {
            let u = i as f64 * h;
            let a = derivative(u, x);
            let b = derivative(u + h / 2., x + a * (h / 2.));
            let c = derivative(u + h / 2., x + b * (h / 2.));
            let d = derivative(u + h, x + c * h);
            x += (a + b * 2. + c * 2. + d) * (h / 6.);
            let at = ((i + 1) as f64 * h).min(curve.span());
            let (t, _) = tangent(at);
            x = (x - t * t.dot(x)).normalize();
            let actual = frame
                .derivatives::<1>(Umm(at))
                .expect("frame covers the path");
            let error = options.profile_radius * (actual.axes[0][0] - x).length();
            assert!(error <= options.tolerance, "at {at}: {error}");
        }
    }
}

#[test]
fn frame_transport_rejects_inadequate_resources_and_discontinuous_paths() {
    let path = Placed::new(
        Sinusoid::helix(3., 2., 10.).expect("regular helix").into(),
        golf_spaces::Rigid::IDENTITY,
    );
    let options = FrameOptions {
        max_intervals: 1,
        ..Default::default()
    };
    assert!(matches!(
        rotation_minimizing_frame(path, Vector3::X, &options),
        Err(SurfacingError::FrameUnsettled)
    ));
    let knots =
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 1., 2., 2., 2., 2.], 3, false)
            .expect("C1 cubic knot");
    let curve = NurbsCurve::new(
        golf_core::nurbs::Spline::new(
            knots,
            (0..6)
                .map(|i| Point3::new(i as f64, (i as f64).sin(), 0.))
                .collect(),
            None,
        )
        .expect("finite cubic control points"),
    )
    .expect("valid curve");
    assert!(matches!(
        rotation_minimizing_frame(
            Placed::new(curve.into(), golf_spaces::Rigid::IDENTITY),
            Vector3::Z,
            &FrameOptions::default()
        ),
        Err(SurfacingError::Geometry(
            golf_core::geometry::GeometryError::FrameSamples
        ))
    ));
}

#[test]
fn frame_transport_refuses_closed_nonperiodic_splines() {
    let curve = NurbsCurve::new(
        golf_core::nurbs::Spline::bezier(vec![
            Point3::ZERO,
            Point3::new(1., 2., 0.),
            Point3::new(-1., 2., 0.),
            Point3::ZERO,
        ])
        .expect("regular cubic loop"),
    )
    .expect("valid curve domain");
    assert!(matches!(
        rotation_minimizing_frame(
            Placed::new(curve.into(), golf_spaces::Rigid::IDENTITY),
            Vector3::Z,
            &FrameOptions::default()
        ),
        Err(SurfacingError::Unsupported(
            golf_surfacing::UnsupportedInput::ClosedPath
        ))
    ));
}

#[test]
fn translating_the_path_does_not_change_the_frames_axes() {
    let curve: Curve = Sinusoid::helix(3., 2., 3.).expect("regular helix").into();
    let options = FrameOptions::default();
    let original = rotation_minimizing_frame(
        Placed::new(curve.clone(), golf_spaces::Rigid::IDENTITY),
        Vector3::X,
        &options,
    )
    .expect("regular frame");
    let moved = rotation_minimizing_frame(
        Placed::new(
            curve,
            golf_spaces::Rigid::new(Isometry3::translation(1e12, -1e12, 1e12))
                .expect("finite placement"),
        ),
        Vector3::X,
        &options,
    )
    .expect("large translation preserves local transport arithmetic");
    assert_eq!(original.derivative_breaks(), moved.derivative_breaks());
    for fraction in [0., 0.13, 0.48, 0.83, 1.] {
        let u = Umm(original.path().geometry.span() * fraction);
        assert_eq!(
            original
                .derivatives::<3>(u)
                .expect("original frame derivatives")
                .axes,
            moved
                .derivatives::<3>(u)
                .expect("translated frame derivatives")
                .axes
        );
    }
}

#[test]
fn discs_round_a_helix_are_apart_only_where_they_clear_the_next_turn() {
    // A helix of pitch 2: discs of radius 0.5 across it keep clear of the next turn, and discs of
    // radius 1.5 reach into it.
    let path = Placed::new(
        Curve::from(Sinusoid::helix(3., 2., 3.).expect("a regular helix")),
        golf_spaces::Rigid::IDENTITY,
    );
    let span = Umm(path.geometry.span());
    let frame = SweepFrame::analytic(path, Vector3::X, FrameMode::RotationMinimizing)
        .expect("a helix has a frame");
    let options = SeparationOptions::default();
    assert_eq!(
        validate_sweep_separation(&frame, [Umm(0.), span], &SweptSection::disc(0.5), &options),
        Ok(())
    );
    assert_eq!(
        validate_sweep_separation(&frame, [Umm(0.), span], &SweptSection::disc(1.5), &options),
        Err(SurfacingError::SeparationUnsettled)
    );
    assert!(matches!(
        validate_sweep_separation(&frame, [Umm(0.), span], &SweptSection::disc(0.), &options),
        Err(SurfacingError::Invalid(_))
    ));
}

#[test]
fn sections_narrower_along_a_helixs_axis_than_its_pitch_are_apart() {
    // A helix of radius 3 rising 2 a turn, its Frenet x out from the axis and its y nearly along
    // it: a turn is 2 cos(atan(1 / 3π)), about 1.99, above the next along y. Sections 1.8 across
    // along y are apart, and the discs about them, of radius over 1, reach into the next turn.
    let path = Placed::new(
        Curve::from(Sinusoid::helix(3., 2., 3.).expect("a regular helix")),
        golf_spaces::Rigid::IDENTITY,
    );
    let span = Umm(path.geometry.span());
    let frame =
        SweepFrame::analytic(path, Vector3::X, FrameMode::Frenet).expect("a helix has a frame");
    let options = SeparationOptions::default();
    let section = |y: f64| SweptSection {
        radius: 0.5_f64.hypot(y),
        bounds: [[-0.5, 0.5], [-y, y]],
    };
    assert_eq!(
        validate_sweep_separation(&frame, [Umm(0.), span], &section(0.9), &options),
        Ok(())
    );
    assert_eq!(
        validate_sweep_separation(&frame, [Umm(0.), span], &section(1.1), &options),
        Err(SurfacingError::SeparationUnsettled)
    );
    assert_eq!(
        validate_sweep_separation(
            &frame,
            [Umm(0.), span],
            &SweptSection::disc(0.5_f64.hypot(0.9)),
            &options
        ),
        Err(SurfacingError::SeparationUnsettled)
    );
    assert!(matches!(
        validate_sweep_separation(
            &frame,
            [Umm(0.), span],
            &SweptSection {
                radius: 1.,
                bounds: [[0.5, -0.5], [-1., 1.]],
            },
            &options
        ),
        Err(SurfacingError::Invalid(_))
    ));
}

#[test]
fn discs_nearly_as_wide_as_an_arcs_radius_are_apart() {
    // Across an arc each disc's plane holds the arc's axis, which discs of radius 9 about a
    // radius of 10 do not reach, and discs of radius 10.5 cross.
    let arc = Circle::new(10., 15. * PI).expect("three quarters of a circle");
    let path = Placed::new(Curve::from(arc), golf_spaces::Rigid::IDENTITY);
    let span = Umm(path.geometry.span());
    let frame = SweepFrame::analytic(path, Vector3::Z, FrameMode::RotationMinimizing)
        .expect("an arc has a frame");
    let options = SeparationOptions::default();
    assert_eq!(
        validate_sweep_separation(&frame, [Umm(0.), span], &SweptSection::disc(9.), &options),
        Ok(())
    );
    assert_eq!(
        validate_sweep_separation(&frame, [Umm(0.), span], &SweptSection::disc(10.5), &options),
        Err(SurfacingError::SeparationUnsettled)
    );
}

#[test]
fn discs_are_apart_up_to_a_splines_least_radius_of_curvature_and_meet_past_it() {
    /// The share of the least radius of curvature that discs reach and are proven apart.
    const BELOW: f64 = 0.98;
    /// The share of the sampled least radius of curvature, at least the least radius itself, that
    /// discs reach and meet across nearby normal planes.
    const PAST: f64 = 1.01;
    /// Samples of the curvature: the least radius among them is within far less than `BELOW`'s
    /// margin of the true least radius, which changes smoothly along the path.
    const SAMPLES: u32 = 4096;
    // A plane cubic that turns 74 degrees, its speed from 12 to 22, so that its acceleration has a
    // large part along its tangent.
    let cubic = NurbsCurve::new(
        golf_core::nurbs::Spline::bezier(vec![
            Point3::new(0., 0., 0.),
            Point3::new(4., 0., 0.),
            Point3::new(10., 1., 0.),
            Point3::new(12., 8., 0.),
        ])
        .expect("a regular cubic"),
    )
    .expect("zero start parameter");
    let frame = rotation_minimizing_frame(
        Placed::new(cubic.into(), golf_spaces::Rigid::IDENTITY),
        Vector3::Z,
        &FrameOptions::default(),
    )
    .expect("a plane cubic has a frame");
    let span = frame.path().geometry.span();
    let least_radius = (0..=SAMPLES)
        .map(|i| {
            let at = frame
                .derivatives::<3>(Umm(span * f64::from(i) / f64::from(SAMPLES)))
                .expect("inside the path");
            let [velocity, acceleration] = [at.origin[1], at.origin[2]];
            velocity.length().powi(3) / velocity.cross(acceleration).length()
        })
        .fold(f64::INFINITY, f64::min);
    let options = SeparationOptions::default();
    assert_eq!(
        validate_sweep_separation(
            &frame,
            [Umm(0.), Umm(span)],
            &SweptSection::disc(BELOW * least_radius),
            &options
        ),
        Ok(())
    );
    assert_eq!(
        validate_sweep_separation(
            &frame,
            [Umm(0.), Umm(span)],
            &SweptSection::disc(PAST * least_radius),
            &options
        ),
        Err(SurfacingError::SeparationUnsettled)
    );
}

#[test]
fn a_frenet_frame_follows_a_helixs_principal_normal_and_refuses_an_inflection() {
    let path = Placed::new(
        Curve::from(Sinusoid::helix(3., 2., 1.).expect("a regular helix")),
        golf_spaces::Rigid::IDENTITY,
    );
    let span = path.geometry.span();
    let exact = SweepFrame::analytic(path.clone(), Vector3::X, FrameMode::Frenet)
        .expect("a helix has a Frenet frame");
    let options = FrameOptions::default();
    let fitted = frenet_frame(path, Vector3::X, &options).expect("a helix curves everywhere");
    assert_eq!(fitted.mode(), FrameMode::Frenet);
    for i in 0..=64 {
        let u = Umm(span * f64::from(i) / 64.);
        let [a, b] = [&exact, &fitted].map(|f| f.derivatives::<1>(u).expect("a frame").axes[0][0]);
        assert!((a - b).length() * options.profile_radius <= options.tolerance);
    }
    // Symmetric about its middle, the cubic is straight there.
    let inflected = NurbsCurve::new(
        golf_core::nurbs::Spline::bezier(vec![
            Point3::new(0., -0.5, 0.),
            Point3::new(4. / 3., 0.5, 0.),
            Point3::new(8. / 3., -0.5, 0.),
            Point3::new(4., 0.5, 0.),
        ])
        .expect("a regular cubic"),
    )
    .expect("zero start parameter");
    assert_eq!(
        frenet_frame(
            Placed::new(inflected.into(), golf_spaces::Rigid::IDENTITY),
            Vector3::Z,
            &options,
        )
        .err(),
        Some(SurfacingError::FrenetTwist(FrenetTwist {
            from: 0.,
            to: 1.,
            at: Vector3::new(2., 0., 0.),
            straightens: true,
        }))
    );
}

#[test]
fn discs_of_more_than_a_third_of_the_radius_the_path_turns_at_are_shown_apart() {
    // A helix turning at a radius of 5.2, a turn rising 2π: discs of radius 2 clear the next
    // turn, and points of two discs are further from the path between them than either disc's
    // radius by at most half the path's length between the discs.
    let path = Placed::new(
        Curve::from(Sinusoid::helix(5., core::f64::consts::TAU, 3.).expect("a regular helix")),
        golf_spaces::Rigid::IDENTITY,
    );
    let span = Umm(path.geometry.span());
    let frame = SweepFrame::analytic(path, Vector3::X, FrameMode::RotationMinimizing)
        .expect("a helix has a frame");
    assert_eq!(
        validate_sweep_separation(
            &frame,
            [Umm(0.), span],
            &SweptSection::disc(2.),
            &SeparationOptions::default()
        ),
        Ok(())
    );
}

/// The offset by 0.1 of the graph `z = max(x - 1, 0)³` over `0 ≤ x ≤ 2`, `0 ≤ y ≤ 1`, a cubic whose
/// one interior knot, at `x = 1`, leaves its second derivatives continuous.
fn offset_across_a_knot() -> (Surface, [UVmm; 2], f64) {
    let base = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false)
            .expect("a C2 cubic join"),
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        [(0., 0.), (1. / 3., 0.), (1., 0.), (5. / 3., 0.), (2., 1.)]
            .into_iter()
            .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
            .collect(),
        None,
    )
    .expect("a piecewise cubic graph");
    let (base, _) = golf_core::geometry::NurbsSurface::standardised(base).expect("a regular graph");
    let (lo, hi) = base.spline().domain();
    let knot = base.spline().u_knots().knots()[4];
    let range = [UVmm(lo), UVmm(hi)];
    let offset = golf_core::geometry::Offset::new(
        std::sync::Arc::new(Surface::from(base)),
        0.1,
        range,
        &golf_core::geometry::OffsetOptions::default(),
    )
    .expect("a C2 base has a regular offset");
    (Surface::from(offset), range, knot)
}

#[test]
fn a_fitted_offset_has_a_knot_where_its_source_breaks_and_its_corners_exactly() {
    /// How far the fit's corners may be from the source's, by rounding in the patch's net.
    const CORNER_ROUNDING: f64 = 1e-12;
    let (source, range, knot) = offset_across_a_knot();
    let options = golf_surfacing::SurfaceFitOptions::default();
    let (fitted, error) =
        golf_surfacing::fit_surface(&source, range, &options).expect("the offset fits");
    assert!(error <= options.tolerance);
    assert!(fitted.u_knots().knots().contains(&knot));
    for corner in 0..4 {
        let uv = UVmm::new(range[corner & 1].u(), range[corner >> 1].v());
        let expected = source.point(uv);
        assert!((fitted.point(uv.0) - expected).length() <= CORNER_ROUNDING);
    }
}

#[test]
fn a_fit_refuses_other_surfaces_and_stops_when_its_patches_run_out() {
    let (source, range, _) = offset_across_a_knot();
    assert!(matches!(
        golf_surfacing::fit_surface(
            &Surface::Plane(golf_core::geometry::Plane),
            range,
            &Default::default()
        ),
        Err(SurfacingError::Unsupported(_))
    ));
    assert!(matches!(
        golf_surfacing::fit_surface(
            &source,
            range,
            &golf_surfacing::SurfaceFitOptions {
                tolerance: 1e-15,
                max_patches: 2,
            }
        ),
        Err(SurfacingError::SurfaceFitUnsettled)
    ));
    let options = |tolerance: f64, max_patches: usize| golf_surfacing::SurfaceFitOptions {
        tolerance,
        max_patches,
    };
    for bad in [options(f64::NAN, 64), options(0., 64), options(1e-6, 0)] {
        assert!(
            matches!(
                golf_surfacing::fit_surface(&source, range, &bad),
                Err(SurfacingError::Invalid(_))
            ),
            "{bad:?}"
        );
    }
    let [lo, hi] = range;
    for bad in [
        [lo, UVmm::new(f64::NAN, hi.v())],
        [hi, lo],
        [lo, UVmm::new(hi.u(), lo.v())],
    ] {
        assert!(
            matches!(
                golf_surfacing::fit_surface(&source, bad, &Default::default()),
                Err(SurfacingError::Invalid(_))
            ),
            "{bad:?}"
        );
    }
}

#[test]
fn discs_along_a_straight_path_are_apart_and_running_out_of_pairs_is_unsettled() {
    let line = Placed::new(
        Curve::Line(Line::new(4.).expect("a length")),
        golf_spaces::Rigid::IDENTITY,
    );
    let frame = SweepFrame::interpolated(
        golf_core::geometry::HermiteFrame::new(
            line,
            &[(Umm(0.), Vector3::Y), (Umm(4.), Vector3::Y)],
        )
        .expect("a steady frame along a line"),
    );
    assert_eq!(
        validate_sweep_separation(
            &frame,
            [Umm(0.), Umm(4.)],
            &SweptSection::disc(3.),
            &SeparationOptions::default()
        ),
        Ok(())
    );
    let helix = Placed::new(
        Curve::from(Sinusoid::helix(3., 2., 3.).expect("a regular helix")),
        golf_spaces::Rigid::IDENTITY,
    );
    let span = Umm(helix.geometry.span());
    let frame = SweepFrame::analytic(helix, Vector3::X, FrameMode::RotationMinimizing)
        .expect("a helix has a frame");
    // Discs that are apart, with too few pairs to show it.
    assert_eq!(
        validate_sweep_separation(
            &frame,
            [Umm(0.), span],
            &SweptSection::disc(0.5),
            &SeparationOptions {
                max_pairs: 1,
                ..Default::default()
            }
        ),
        Err(SurfacingError::SeparationUnsettled)
    );
}

#[test]
fn loft_spacing_uses_checked_section_centres() -> Result<(), golf_core::geometry::GeometryError> {
    let (sin, cos) = golf_spaces::real::sin_cos(4_f64.to_radians());
    let raw = Isometry3::from_rotation(Rotation3::from_array([
        0.,
        0.,
        f64::from(sin as f32),
        f64::from(cos as f32),
    ]));
    let turn = golf_spaces::Rigid::new(raw)?;
    let square = golf_core::geometry::Polyline::new(vec![
        Point3::new(95., -5., 0.),
        Point3::new(105., -5., 0.),
        Point3::new(105., 5., 0.),
        Point3::new(95., 5., 0.),
        Point3::new(95., -5., 0.),
    ])?;
    let section = |isometry| {
        vec![LoftSection {
            range: (0., square.span()),
            curve: Curve::Polyline(square.clone()),
            isometry,
        }]
    };
    let shift = golf_spaces::Rigid::new(Isometry3::from_translation(
        turn.transform_vector(Vector3::X) * 10. + Vector3::Z * 10.,
    ))?;
    let spacing = golf_surfacing::spacing(&[section(turn), section(shift.compose(turn)?)]);
    assert!(
        (spacing[1] - 10. * std::f64::consts::SQRT_2).abs() <= golf_core::geometry::BASE_TOLERANCE
    );
    Ok(())
}

fn bezier(points: &[Point3]) -> golf_core::nurbs::Spline<Vector3> {
    golf_core::nurbs::Spline::bezier(points.to_vec()).expect("a Bézier curve")
}

fn lines_round(corners: &[Point3]) -> Vec<golf_core::nurbs::Spline<Vector3>> {
    let n = corners.len();
    (0..n)
        .map(|k| bezier(&[corners[k], corners[(k + 1) % n]]))
        .collect()
}

/// The quarter of the unit circle in the coordinate plane of axes `a` and `b`, from `a` to `b`.
fn quarter_circle(a: Vector3, b: Vector3) -> golf_core::nurbs::Spline<Vector3> {
    golf_core::nurbs::Spline::arc(Vector3::ZERO, [a, b], 0., FRAC_PI_2, false).expect("an arc")
}

#[test]
fn fill_of_four_lines_is_their_bilinear_patch() -> Result<(), SurfacingError> {
    let sides = lines_round(&[
        Point3::new(0., 0., 0.),
        Point3::new(1., 0., 0.),
        Point3::new(1., 1., 1.),
        Point3::new(0., 1., 0.),
    ]);
    let fill = golf_surfacing::fill(&sides, &[0, 1, 2, 3], Vector3::Z)?;
    assert_eq!(fill.sign, golf_core::nurbs::NormalSign::Along);
    // Each line runs along its side at a steady rate, round the square of parameters.
    let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(u, v)| Point2::new(u, v));
    for (k, side) in fill.sides.iter().enumerate() {
        assert_eq!([side.from, side.to], [corners[k], corners[(k + 1) % 4]]);
        for t in [0., 0.3, 1.] {
            assert!((side.map.point(t).0 - t).abs() <= NEAR, "{k} {t}");
        }
    }
    let surface = fill.surface;
    for (u, v) in [(0., 0.), (0.25, 0.5), (0.5, 0.5), (1., 0.75), (0.1, 0.9)] {
        let p = surface.point(Point2::new(u, v));
        let want = Point3::new(u, v, u * v);
        assert!((p - want).length() <= NEAR, "{p:?} at ({u}, {v})");
    }
    Ok(())
}

#[test]
fn fill_of_two_curves_is_the_ruled_surface_between_them() -> Result<(), SurfacingError> {
    let line = bezier(&[Point3::new(-1., 0., 0.), Point3::new(1., 0., 0.)]);
    let cubic = bezier(&[
        Point3::new(1., 0., 0.),
        Point3::new(1., 1., 0.5),
        Point3::new(-1., 1., -0.5),
        Point3::new(-1., 0., 0.),
    ]);
    let surface =
        golf_surfacing::fill(&[line.clone(), cubic.clone()], &[0, 1], Vector3::Z)?.surface;
    for t in [0., 0.2, 0.5, 0.9] {
        let (low, high) = (line.point(t), cubic.point(1. - t));
        for s in [0., 0.3, 1.] {
            let p = surface.point(Point2::new(t, s));
            let want = low + (high - low) * s;
            assert!((p - want).length() <= NEAR, "{p:?} at ({t}, {s})");
        }
    }
    Ok(())
}

#[test]
fn fill_of_three_quarter_circles_is_bounded_by_them_exactly() -> Result<(), SurfacingError> {
    let sides = [
        quarter_circle(Vector3::X, Vector3::Y),
        quarter_circle(Vector3::Y, Vector3::Z),
        quarter_circle(Vector3::Z, Vector3::X),
    ];
    let surface = golf_surfacing::fill(&sides, &[0, 1, 2], Vector3::ONE)?.surface;
    // Three sides lie on the unit circles in the coordinate planes, and the fourth is the corner
    // (1, 0, 0) where the third arc ends.
    let (low, high) = surface.domain();
    let steps = 16;
    for k in 0..=steps {
        let s = k as f64 / steps as f64;
        let (u, v) = (low.x + (high.x - low.x) * s, low.y + (high.y - low.y) * s);
        let on = [
            (surface.point(Point2::new(u, low.y)), 2),
            (surface.point(Point2::new(high.x, v)), 0),
            (surface.point(Point2::new(low.x, v)), 1),
        ];
        for (p, zero) in on {
            assert!((p.length() - 1.).abs() <= NEAR, "{p:?}");
            assert!(p[zero].abs() <= NEAR, "{p:?}");
        }
        let corner = surface.point(Point2::new(u, high.y));
        assert!((corner - Vector3::Z).length() <= NEAR, "{corner:?}");
    }
    Ok(())
}

#[test]
fn fill_maps_each_curve_onto_its_side_exactly() -> Result<(), SurfacingError> {
    // A loop of a rational arc in two pieces, a cubic, a spline with a knot at 0.3 across from the
    // arc, and a line, not in a plane: each of the arc and the spline is split where the other's
    // pieces start. At each share of every curve's parameters, the patch at the point its map
    // gives is the curve's point.
    let p = |x, y, z| Point3::new(x, y, z);
    let arc = golf_core::nurbs::Spline::arc(
        Vector3::ZERO,
        [Vector3::X, Vector3::Y],
        -FRAC_PI_2 / 2.,
        FRAC_PI_2 * 0.6,
        false,
    )?;
    let start = arc.point(arc.domain().0);
    let end = arc.point(arc.domain().1);
    let cubic = bezier(&[
        end,
        p(0.1, 0.8, 0.4),
        p(-0.5, 0.75, -0.3),
        p(-0.8, 0.7, 0.2),
    ]);
    let curves = [
        arc.clone(),
        cubic.clone(),
        golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 0.3, 1., 1., 1., 1.], 3, false)?,
            vec![
                p(-0.8, 0.7, 0.2),
                p(-0.85, 0.4, 0.3),
                p(-0.8, 0., -0.2),
                p(-0.75, -0.4, 0.1),
                p(-0.7, -0.7, 0.),
            ],
            None,
        )?,
        bezier(&[p(-0.7, -0.7, 0.), start]),
    ];
    let fill = golf_surfacing::fill(&curves, &[0, 1, 2, 3], Vector3::Z)?;
    for (curve, side) in curves.iter().zip(&fill.sides) {
        let (lo, hi) = curve.domain();
        for k in 0..=8 {
            let share = k as f64 / 8.;
            let along = side.map.point(share).0;
            let uv = side.from + (side.to - side.from) * along;
            let on = fill.surface.point(uv);
            let want = curve.point(lo + (hi - lo) * share);
            assert!(
                (on - want).length() <= golf_spaces::rounding::of(10.),
                "{on:?} {want:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn fill_of_more_curves_takes_the_four_sharpest_joints_as_its_corners() -> Result<(), SurfacingError>
{
    // Five lines round the square of z = x y, the fourth starting at the middle of its top side,
    // where the loop runs straight on: the patch is z = x y again.
    let sides = lines_round(&[
        Point3::new(0., 0., 0.),
        Point3::new(1., 0., 0.),
        Point3::new(1., 1., 1.),
        Point3::new(0.5, 1., 0.5),
        Point3::new(0., 1., 0.),
    ]);
    let fill = golf_surfacing::fill(&sides, &[0, 1, 2, 3, 4], Vector3::Z)?;
    for (u, v) in [(0.25, 0.5), (0.5, 0.5), (0.9, 0.1)] {
        let p = fill.surface.point(Point2::new(u, v));
        assert!((p - Point3::new(u, v, u * v)).length() <= NEAR, "{p:?}");
    }
    // The two lines of the top side each take half of it, from the far corner.
    let ends = |k: usize| [fill.sides[k].from, fill.sides[k].to];
    let p = Point2::new;
    assert_eq!(ends(2), [p(1., 1.), p(0.5, 1.)]);
    assert_eq!(ends(3), [p(0.5, 1.), p(0., 1.)]);
    assert!(matches!(
        golf_surfacing::fill(&sides, &[0], Vector3::Z),
        Err(SurfacingError::Invalid(_))
    ));
    Ok(())
}

#[test]
fn fill_refuses_a_patch_that_folds() {
    // A quadrilateral with a reflex corner: its bilinear patch turns over near that corner.
    let folded = [
        Point3::new(0., 0., 0.),
        Point3::new(4., 0., 0.),
        Point3::new(1., 1., 0.),
        Point3::new(0., 4., 0.),
    ];
    assert!(matches!(
        golf_surfacing::fill(&lines_round(&folded), &[0, 1, 2, 3], Vector3::Z),
        Err(SurfacingError::Unsupported(_))
    ));
    let convex = [folded[0], folded[1], Point3::new(3., 3., 0.), folded[3]];
    assert!(golf_surfacing::fill(&lines_round(&convex), &[0, 1, 2, 3], Vector3::Z).is_ok());
}

#[test]
fn a_canal_between_planes_at_any_angle_is_on_its_balls_and_touches_both_planes() {
    use golf_surfacing::Canal;
    use golf_surfacing::Radius;
    // Planes through a line along z whose outward normals are 120° apart: they meet at 60°.
    let normals = [
        Vector3::new(0., -1., 0.),
        Vector3::new(0.75f64.sqrt(), 0.5, 0.),
    ];
    let origin = Point3::new(1., 2., 3.);
    for convex in [true, false] {
        let canal = Canal::new(
            origin,
            Vector3::Z,
            normals,
            convex,
            golf_core::geometry::BASE_TOLERANCE,
        )
        .expect("the planes meet");
        let radius = Radius {
            start: 0.,
            coefficients: vec![1., 0.1, -0.004],
        };
        let surface = canal
            .surface(&[(0., 4., &radius), (4., 10., &radius)])
            .expect("a gentle law");
        let bound = golf_spaces::rounding::over(1 << 8, 20.);
        for i in 0..=20 {
            let s = 10. * f64::from(i) / 20.;
            let r = radius.at(s);
            let centre = canal.centre(s, r);
            for j in 0..=8 {
                let x = surface.point(Point2::new(s, f64::from(j) / 8.));
                assert!(
                    ((x - centre).length() - r).abs() <= bound,
                    "{x:?} is off its ball"
                );
            }
            for (k, t) in [0., 1.].into_iter().enumerate() {
                let x = surface.point(Point2::new(s, t));
                assert!(
                    (x - origin).dot(normals[k]).abs() <= bound,
                    "{x:?} is off plane {k}"
                );
                assert!(((centre - x).dot(normals[k]).abs() - r).abs() <= bound);
            }
        }
    }
}

#[test]
fn a_plane_cut_of_a_canal_is_within_its_proven_error_of_the_plane_and_the_balls() {
    use golf_surfacing::Canal;
    use golf_surfacing::Radius;
    let normals = [
        Vector3::new(0., -1., 0.),
        Vector3::new(0.75f64.sqrt(), 0.5, 0.),
    ];
    let origin = Point3::new(1., 2., 3.);
    let canal = Canal::new(
        origin,
        Vector3::Z,
        normals,
        true,
        golf_core::geometry::BASE_TOLERANCE,
    )
    .expect("the planes meet");
    let radius = Radius {
        start: 0.,
        coefficients: vec![1., 0.1, -0.004],
    };
    let slope = radius.derivative();
    // The plane through the line's start, leaning back from square to it.
    let normal = Vector3::new(0.2, 0.1, -1.).normalize();
    let crossings = [0, 1].map(|i| {
        let start = canal.contact(i, 0., 0.);
        let (along, out) = (
            canal.contact(i, 1., 0.) - start,
            canal.contact(i, 0., 1.) - start,
        );
        let mut s = 0.;
        for _ in 0..60 {
            let p = canal.contact(i, s, radius.at(s));
            s -= (p - origin).dot(normal) / (along + out * slope.at(s)).dot(normal);
        }
        s
    });
    let need = golf_spaces::rounding::stop(golf_core::geometry::BASE_TOLERANCE, 10.);
    let cut = canal
        .plane_cut(&[(0., 10., &radius)], origin, normal, crossings, need)
        .expect("the cut fits");
    assert!(cut.error <= need);
    let off_balls = |x: Point3| {
        let d = |s: f64| (x - canal.centre(s, radius.at(s))).length() - radius.at(s);
        let (lo, hi) = (cut.low - 1., cut.high + 1.);
        let step = (hi - lo) / 2000.;
        let best = (0..=2000)
            .map(|i| lo + step * f64::from(i))
            .min_by(|a, b| d(*a).total_cmp(&d(*b)))
            .expect("samples");
        let (mut a, mut b) = (best - step, best + step);
        for _ in 0..200 {
            let (p, q) = (a + (b - a) / 3., b - (b - a) / 3.);
            match d(p) <= d(q) {
                true => b = q,
                false => a = p,
            }
        }
        d((a + b) / 2.)
    };
    let rounding = golf_spaces::rounding::over(1 << 6, 20.);
    let (lo, hi) = cut.curve.domain();
    for k in 0..=100 {
        let x = cut.curve.point(lo + (hi - lo) * f64::from(k) / 100.);
        assert!(
            (x - origin).dot(normal).abs() <= cut.error,
            "{x:?} is off the plane"
        );
        assert!(
            off_balls(x).abs() <= cut.error + rounding,
            "{x:?} is off the balls"
        );
    }
    for (i, s) in crossings.into_iter().enumerate() {
        let end = cut.curve.point(if i == 0 { lo } else { hi });
        assert!((end - canal.contact(i, s, radius.at(s))).length() <= rounding);
    }
}
