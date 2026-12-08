/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The contract in src/nurbs/CONTRACT.md: parameters outside the domain, curve and surface leaves,
//! lengths, interpolation, editing ends, derivative bounds, splitting patches, derivatives from the
//! left of a knot, the greatest value of a basis function and arcs of ellipses.

use golf_core::nurbs::ChordLeaf;
use golf_core::nurbs::EndEdit;
use golf_core::nurbs::EndTangent;
use golf_core::nurbs::IndexedCurve;
use golf_core::nurbs::IndexedSurface;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::LeafLimits;
use golf_core::nurbs::MIN_DOMAIN_SHARE;
use golf_core::nurbs::NURBS_LIMITS;
use golf_core::nurbs::NormalSign;
use golf_core::nurbs::NurbsCurve;
use golf_core::nurbs::NurbsError;
use golf_core::nurbs::NurbsSurface;
use golf_core::nurbs::PivotEquations;
use golf_core::nurbs::StationaryEquations;
use golf_core::nurbs::pivot_boxes;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

#[test]
fn a_patch_control_hull_proves_separation_in_one_direction() {
    for scale in [1., 10.] {
        for offset in [Point3::ZERO, Point3::splat(1e6)] {
            let mut patch = golf_core::nurbs::BezierPatch {
                u: (0., 1.),
                v: (0., 1.),
                degrees: [2, 1],
                net: (0..3)
                    .flat_map(|i| {
                        (0..2).map(move |j| {
                            golf_core::nurbs::Homogeneous::new(
                                offset + Point3::new(i as f64 / 2., j as f64, 0.) * scale,
                                1. + (i * 2 + j) as f64 / 4.,
                            )
                        })
                    })
                    .collect(),
            };
            let point = offset + Point3::Z * scale;
            assert!(patch.beyond(&point, -Point3::Z, scale * 0.5));
            assert!(!patch.beyond(&point, -Point3::Z, scale * 1.5));
            assert!(!patch.beyond(&point, Point3::Z, scale * 0.5));
            patch.net[0].weight = -1.;
            assert!(!patch.beyond(&point, -Point3::Z, scale * 0.5));
        }
    }
}

/// A closed quadratic over the domain 2 to 6, its first two control points repeated at its end.
fn closed_curve() -> NurbsCurve {
    let points = [(1., 0., 0.), (0., 2., 1.), (-1., 1., 0.), (-1., -1., 2.)]
        .map(|(x, y, z)| Point3::new(x, y, z));
    NurbsCurve::new(
        KnotVector::new((0..9).map(f64::from).collect(), 2, true).expect("knots in order"),
        points.iter().chain(&points[..2]).copied().collect(),
        None,
    )
    .expect("six points for the knots")
}

/// An open cubic over the domain 0 to 3.
fn open_curve() -> NurbsCurve {
    NurbsCurve::new(
        KnotVector::new(vec![0., 0., 0., 0., 1., 2., 3., 3., 3., 3.], 3, false)
            .expect("clamped knots"),
        [
            (0., 0., 0.),
            (1., 3., 0.),
            (2., -1., 1.),
            (4., 2., 0.),
            (5., 0., 2.),
            (7., 1., 0.),
        ]
        .map(|(x, y, z)| Point3::new(x, y, z))
        .to_vec(),
        None,
    )
    .expect("six points for the knots")
}

/// A surface swept from [`closed_curve`] along a line, closed along u and open along v.
fn closed_surface() -> NurbsSurface {
    let curve = closed_curve();
    NurbsSurface::new(
        curve.knots().clone(),
        KnotVector::bezier(1).expect("linear knots"),
        curve
            .control_points()
            .flat_map(|p| [p, p + Vector3::new(0.5, 0., 3.)])
            .collect(),
        None,
    )
    .expect("a 6 by 2 net")
}

/// A rational bicubic-by-quadratic surface with two spans each way.
fn open_surface() -> NurbsSurface {
    let net = (0..5)
        .flat_map(|i| {
            (0..4).map(move |j| {
                let (x, y) = (i as f64, j as f64);
                Point3::new(x, y, ((x * 1.3).sin() + (y * 0.7).cos()) * 1.5)
            })
        })
        .collect();
    NurbsSurface::new(
        KnotVector::new(vec![0., 0., 0., 0., 1., 2., 2., 2., 2.], 3, false).expect("clamped"),
        KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false).expect("clamped"),
        net,
        Some((0..20).map(|k| 1. + 0.4 * (k % 3) as f64).collect()),
    )
    .expect("a 5 by 4 net")
}

#[test]
fn parameters_outside_the_domain_wrap_where_closed_and_clamp_otherwise() {
    let closed = closed_curve();
    assert_eq!(closed.domain(), (2., 6.));
    assert_eq!(closed.point(7.5), closed.point(3.5));
    assert_eq!(closed.point(-0.5), closed.point(3.5));
    assert_eq!(closed.derivatives::<2>(7.5), closed.derivatives::<2>(3.5));
    let open = open_curve();
    assert_eq!(open.point(-1.), open.point(0.));
    assert_eq!(open.point(4.), open.point(3.));
    let surface = closed_surface();
    assert_eq!(
        surface.point(Point2::new(7.5, -1.)),
        surface.point(Point2::new(3.5, 0.))
    );
    assert_eq!(
        surface.derivatives::<2>(Point2::new(7.5, 2.)),
        surface.derivatives::<2>(Point2::new(3.5, 1.))
    );
}

/// Points around a box from `lo` to `hi`, on a grid with `count` points each way.
fn around(lo: Point3, hi: Point3, count: usize) -> Vec<Point3> {
    let step = |k: usize| k as f64 / (count - 1) as f64;
    (0..count)
        .flat_map(|i| (0..count).flat_map(move |j| (0..count).map(move |k| (i, j, k))))
        .map(|(i, j, k)| lo + (hi - lo) * Vector3::new(step(i), step(j), step(k)))
        .collect()
}

/// A unit circle of four quarters, whose length is within the tolerance however many spans
/// share it.
#[test]
fn a_length_is_within_its_tolerance_for_the_whole_curve() {
    const TOLERANCE: f64 = 1e-9;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let circle = NurbsCurve::new(
        KnotVector::new(
            vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
            2,
            false,
        )
        .expect("clamped knots"),
        [
            (1., 0.),
            (1., 1.),
            (0., 1.),
            (-1., 1.),
            (-1., 0.),
            (-1., -1.),
            (0., -1.),
            (1., -1.),
            (1., 0.),
        ]
        .map(|(x, y)| Point2::new(x, y))
        .to_vec(),
        Some(vec![1., w, 1., w, 1., w, 1., w, 1.]),
    )
    .expect("nine points for the knots");
    let length = circle.arc_length(TOLERANCE);
    assert!(length.error.bound() <= TOLERANCE, "{length:?}");
    assert!(
        (length.value - std::f64::consts::TAU).abs() <= TOLERANCE,
        "{length:?}"
    );
}

/// A cubic with a cusp halfway along, where the speed has a corner that the rules converge to
/// slowly.
#[test]
fn a_length_that_does_not_converge_says_so() {
    const TOLERANCE: f64 = 1e-12;
    let cusp = NurbsCurve::bezier(vec![
        Point2::new(0., 0.),
        Point2::new(1., 1.),
        Point2::new(0., 1.),
        Point2::new(1., 0.),
    ])
    .expect("four points make a cubic");
    let length = cusp.arc_length(TOLERANCE);
    assert!(length.error.bound() > TOLERANCE, "{length:?}");
    assert!(!length.error.is_proven());
}

/// How closely the contract measures lengths for parameterising by them, as a share of the size
/// of the control points' box.
const LENGTH_SHARE: f64 = 1e-9;

#[test]
fn a_curve_parameterised_by_length_runs_its_length() {
    // A quarter of a circle of radius 2.
    let arc = NurbsCurve::new(
        KnotVector::bezier(2).expect("a quadratic"),
        vec![
            Point2::new(12., 20.),
            Point2::new(12., 22.),
            Point2::new(10., 22.),
        ],
        Some(vec![1., std::f64::consts::FRAC_1_SQRT_2, 1.]),
    )
    .expect("three points for a quadratic");
    let aabb = arc.control_box();
    let size = (aabb.max - aabb.min).length();
    let (by_length, _) = arc.parameterized_by_length().expect("a finite length");
    let (start, end) = by_length.domain();
    assert_eq!(start, 0.);
    assert!(
        (end - std::f64::consts::PI).abs() <= LENGTH_SHARE * size,
        "{end}"
    );
}

#[test]
fn a_surface_of_no_length_one_way_takes_the_least_domain() {
    // Every isocurve along u is a point, and every one along v is 3 long.
    let flat = NurbsSurface::new(
        KnotVector::bezier(1).expect("linear knots"),
        KnotVector::bezier(1).expect("linear knots"),
        vec![
            Point3::new(0., 0., 0.),
            Point3::new(0., 3., 0.),
            Point3::new(0., 0., 0.),
            Point3::new(0., 3., 0.),
        ],
        None,
    )
    .expect("a 2 by 2 net");
    let (by_length, _) = flat.parameterized_by_length().expect("finite lengths");
    assert_eq!(
        by_length.domain(),
        (Point2::ZERO, Point2::new(MIN_DOMAIN_SHARE * 3., 3.))
    );
    let point = NurbsSurface::new(
        KnotVector::bezier(1).expect("linear knots"),
        KnotVector::bezier(1).expect("linear knots"),
        vec![Point3::new(1., 2., 3.); 4],
        None,
    )
    .expect("a 2 by 2 net");
    let (by_length, _) = point.parameterized_by_length().expect("finite lengths");
    assert_eq!(by_length.domain(), (Point2::ZERO, Point2::ONE));
}

#[test]
fn a_parabolas_bound_is_its_constant_second_derivative() {
    // C(t) = (2t, 4t(1 - t)), so C'' = (0, -8) everywhere.
    let parabola = NurbsCurve::bezier(vec![
        Point2::new(0., 0.),
        Point2::new(1., 2.),
        Point2::new(2., 0.),
    ])
    .expect("three points make a quadratic");
    let bounds = parabola.second_bounds();
    assert_eq!(bounds.len(), 1);
    assert_eq!(bounds[0].bound, 8.);
}

/// How far a sampled second derivative may exceed a bound on it by rounding, as a share of it.
const BOUND_ROUNDING: f64 = 1e-12;

/// Asserts that each span's bound holds at points across it, up to just short of its end, as a
/// knot is evaluated in the span after it.
fn assert_bounds_hold<V: golf_spaces::Coords>(curve: &NurbsCurve<V>) {
    for span in curve.second_bounds() {
        let (a, b) = span.domain;
        let most = (0..=2000)
            .map(|i| (a + (b - a) * i as f64 / 2000.).min(b.next_down()))
            .map(|t| curve.derivatives::<3>(t)[2].length())
            .fold(0., f64::max);
        assert!(
            most <= span.bound * (1. + BOUND_ROUNDING),
            "{most} over {} on {a}..{b}",
            span.bound
        );
    }
}

#[test]
fn a_polynomial_bound_holds_at_every_sampled_point() {
    let points = [
        (0., 0., 0.),
        (1., 3., 0.),
        (2., -1., 1.),
        (4., 2., 0.),
        (5., 0., 2.),
        (7., 1., 0.),
    ]
    .map(|(x, y, z)| Point3::new(x, y, z))
    .to_vec();
    let knots = KnotVector::new(vec![0., 0., 0., 0., 1., 3., 4., 4., 4., 4.], 3, false)
        .expect("clamped cubic knots");
    let curve = NurbsCurve::new(knots, points, None).expect("six points for the knots");
    assert_bounds_hold(&curve);
}

/// A rational quadratic of two spans, whose second derivative is largest at the end of the first
/// span and jumps at the knot between them.
#[test]
fn a_rational_bound_holds_up_to_the_end_of_its_span() {
    let curve = NurbsCurve::new(
        KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false).expect("clamped knots"),
        [
            (0.7290891747328319, 2.6783046325051676),
            (0.8371429225293605, 2.54642875419272),
            (3.468532248979542, 3.194538526895641),
            (0.8774102830299908, 1.6168254064259497),
        ]
        .map(|(x, y)| Point2::new(x, y))
        .to_vec(),
        Some(vec![
            2.3434929136552953,
            3.3617361722478947,
            1.2192075971285758,
            3.5279038680041506,
        ]),
    )
    .expect("four points for the knots");
    assert_bounds_hold(&curve);
}

/// A rational cubic whose weights differ by a factor of 150.
#[test]
fn a_rational_bound_holds_where_the_weights_differ_greatly() {
    let curve = NurbsCurve::new(
        KnotVector::bezier(3).expect("a cubic"),
        [
            (0.973608473518444, 2.9011506828432214),
            (3.688870597650949, 3.142479138640567),
            (1.3925575092183577, 2.959444365988189),
            (2.243492147968477, 1.8790495920250203),
        ]
        .map(|(x, y)| Point2::new(x, y))
        .to_vec(),
        Some(vec![
            1.9250127081569914,
            7.213098894247226,
            269.58357587095725,
            296.57278680133004,
        ]),
    )
    .expect("four points for a cubic");
    assert_bounds_hold(&curve);
}

/// `leaves`, in order, cover `curve`'s domain, and at points sampled across each the curve is within
/// the leaf's sag of its chord and its tangent within its spread of its heading.
fn assert_leaves_hold<V: golf_spaces::Coords>(curve: &NurbsCurve<V>, leaves: &[ChordLeaf<V>]) {
    let domain = curve.domain();
    assert_eq!(leaves[0].domain.0, domain.0);
    assert_eq!(leaves[leaves.len() - 1].domain.1, domain.1);
    assert!(
        leaves.windows(2).all(|w| w[0].domain.1 == w[1].domain.0),
        "{leaves:?}"
    );
    for leaf in leaves {
        // These curves' leaves are halved until their tangents lie within a right angle.
        assert!(
            leaf.bounds.spread < core::f64::consts::FRAC_PI_2,
            "{}",
            leaf.bounds.spread
        );
        let (a, b) = leaf.domain;
        let [p, q] = leaf.ends;
        let size = (q - p).length();
        for i in 0..=200 {
            let t = (a + (b - a) * i as f64 / 200.).min(b.next_down());
            let x = curve.point(t);
            let s = ((x - p).dot(q - p) / (size * size)).clamp(0., 1.);
            let off = (p + (q - p) * s - x).length();
            assert!(
                off <= leaf.bounds.sag * (1. + BOUND_ROUNDING) + 1e-15 * size,
                "{off} off the chord over {a}..{b}, beyond {}",
                leaf.bounds.sag
            );
            let along = curve.derivatives::<2>(t)[1].normalize();
            let angle = along.dot(leaf.bounds.heading).clamp(-1., 1.).acos();
            assert!(
                angle <= leaf.bounds.spread + 1e-12,
                "{angle} from the heading over {a}..{b}, beyond {}",
                leaf.bounds.spread
            );
        }
    }
}

/// A rational cubic whose weights differ by a factor of 150.
fn uneven_cubic() -> NurbsCurve<golf_spaces::Vector2> {
    NurbsCurve::new(
        KnotVector::bezier(3).expect("a cubic"),
        [(0., 0.), (3., 1.), (1., 3.), (4., 2.)]
            .map(|(x, y)| Point2::new(x, y))
            .to_vec(),
        Some(vec![2., 7., 270., 300.]),
    )
    .expect("four points for a cubic")
}

#[test]
fn a_curve_s_chord_leaves_bound_it_and_meet_the_limits_they_are_cut_to() {
    let coarse = LeafLimits {
        turn: 0.7,
        sag: 0.3,
    };
    let open = open_curve();
    let (fine, coarser) = (open.chord_leaves(&NURBS_LIMITS), open.chord_leaves(&coarse));
    assert_leaves_hold(&open, &fine);
    assert_leaves_hold(&open, &coarser);
    assert!(coarser.iter().all(|leaf| leaf.meets(&coarse)));
    assert!(fine.iter().all(|leaf| leaf.meets(&NURBS_LIMITS)));
    assert_eq!((fine.len(), coarser.len()), (20, 15));
    kept_leaves_hold(closed_curve());
    kept_leaves_hold(uneven_cubic());
}

#[test]
fn a_leaf_at_one_point_to_rounding_meets_any_limits_and_one_past_its_rounding_does_not() {
    let at = Point3::new(3., -2., 1e6);
    let rounding = rounding::of(rounding::size_of([at]));
    let leaf = |sag: f64| ChordLeaf {
        domain: (0., 1.),
        ends: [at, at],
        bounds: golf_core::nurbs::ChordBounds {
            sag,
            heading: Vector3::ZERO,
            spread: core::f64::consts::PI,
        },
    };
    assert!(leaf(rounding).meets(&NURBS_LIMITS));
    assert!(!leaf(rounding * 2.).meets(&NURBS_LIMITS));
}

/// The curve's leaves cut to its own limits hold and meet them, and the indexed curve keeps them.
fn kept_leaves_hold<V: golf_spaces::Coords>(curve: NurbsCurve<V>) {
    let leaves = curve.chord_leaves(&NURBS_LIMITS);
    assert_leaves_hold(&curve, &leaves);
    assert!(leaves.iter().all(|leaf| leaf.meets(&NURBS_LIMITS)));
    assert_eq!(IndexedCurve::new(curve).hierarchy().leaves(), leaves);
}

#[test]
fn a_span_of_no_length_is_one_leaf() {
    // Lines from (0, 0) to (1, 0), along no length at (1, 0), and on to (1, 1).
    let curve = NurbsCurve::new(
        KnotVector::new(vec![0., 0., 1., 2., 3., 3.], 1, false).expect("clamped linear knots"),
        [(0., 0.), (1., 0.), (1., 0.), (1., 1.)]
            .map(|(x, y)| Point2::new(x, y))
            .to_vec(),
        None,
    )
    .expect("four points for three lines");
    let expected = vec![(0., 1.), (1., 2.), (2., 3.)];
    let chords = curve
        .chord_leaves(&NURBS_LIMITS)
        .iter()
        .map(|l| l.domain)
        .collect::<Vec<_>>();
    assert_eq!(chords, expected);
}

/// A rational patch of degree 2 by 3 with two spans along u.
#[test]
fn a_rational_patch_bound_holds_at_every_sampled_point() {
    let net = (0..4)
        .flat_map(|i| {
            (0..4).map(move |j| {
                let (x, y) = (i as f64, j as f64);
                Point3::new(x + 0.3 * y, y, ((x * 1.7).sin() + (y * 0.9).cos()) * 1.5)
            })
        })
        .collect();
    let weights = (0..16).map(|k| 1. + 0.8 * ((k * 7) % 5) as f64).collect();
    let surface = NurbsSurface::new(
        KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false).expect("clamped knots"),
        KnotVector::bezier(3).expect("a cubic"),
        net,
        Some(weights),
    )
    .expect("a 4 by 4 net for the knots");
    for patch in surface.second_bounds() {
        let most = (0..=100)
            .flat_map(|i| (0..=100).map(move |j| (i, j)))
            .map(|(i, j)| {
                let at = |(lo, hi): (f64, f64), k: i32| {
                    (lo + (hi - lo) * k as f64 / 100.).min(hi.next_down())
                };
                surface.derivatives::<3>(Point2::new(at(patch.u, i), at(patch.v, j)))
            })
            .fold([0f64; 3], |most, d| {
                [
                    most[0].max(d[2][0].length()),
                    most[1].max(d[1][1].length()),
                    most[2].max(d[0][2].length()),
                ]
            });
        let bounds = [patch.uu, patch.uv, patch.vv];
        assert!(
            (0..3).all(|k| most[k] <= bounds[k] * (1. + BOUND_ROUNDING)),
            "{most:?} over {bounds:?} on {:?} by {:?}",
            patch.u,
            patch.v
        );
    }
}

#[test]
fn a_twisted_bilinear_patch_bounds_only_its_cross_derivative() {
    // S(u, v) = (u, v, uv): S_uv = (0, 0, 1), and S_uu = S_vv = 0.
    let net = [(0., 0., 0.), (0., 1., 0.), (1., 0., 0.), (1., 1., 1.)]
        .map(|(x, y, z)| Point3::new(x, y, z))
        .to_vec();
    let linear = || KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots");
    let surface = NurbsSurface::new(linear(), linear(), net, None).expect("a 2 by 2 net");
    let bounds = surface.second_bounds();
    assert_eq!(bounds.len(), 1);
    assert_eq!((bounds[0].uu, bounds[0].uv, bounds[0].vv), (0., 1., 0.));
}

#[test]
fn first_derivatives_alone_and_along_rows_are_those_of_the_general_derivatives() {
    /// How far apart the two may be, relative to the size of the derivatives, by rounding.
    const DERIVATIVE_ROUNDING: f64 = 1e-14;
    // Degrees 5 and 4, beyond the small arrays the lower degrees are worked in.
    let high = NurbsSurface::new(
        KnotVector::quasi_uniform(5, 8).expect("clamped"),
        KnotVector::quasi_uniform(4, 6).expect("clamped"),
        (0..8)
            .flat_map(|i| {
                (0..6).map(move |j| {
                    let (x, y) = (f64::from(i), f64::from(j));
                    Point3::new(x, y, (x * 0.9).cos() * (y * 0.4).sin())
                })
            })
            .collect(),
        Some((0..48).map(|k| 1. + 0.3 * f64::from(k % 4)).collect()),
    )
    .expect("an 8 by 6 net");
    for surface in [closed_surface(), open_surface(), high] {
        let (lo, hi) = surface.domain();
        let period = match surface.u_knots().is_closed() {
            true => hi.x - lo.x,
            false => 0.,
        };
        let mut row = surface.row(lo.y);
        for i in 0..=20 {
            for j in 0..=20 {
                let uv = Point2::new(
                    lo.x + (hi.x - lo.x) * f64::from(i) / 20.,
                    lo.y + (hi.y - lo.y) * f64::from(j) / 20.,
                );
                let ders = surface.derivatives::<2>(uv);
                let size = 1. + ders[1][0].length().max(ders[0][1].length());
                // A row is moved to each v from the one before, past the domain's end where the
                // surface is closed.
                row.move_to(uv.y);
                for (point, [su, sv]) in [
                    surface.point_and_derivatives(uv),
                    row.point_and_derivatives(uv.x),
                    row.point_and_derivatives_with(&surface.row_basis(uv.x)),
                    surface.row(uv.y).point_and_derivatives(uv.x + period),
                ] {
                    for (got, want) in [(point, ders[0][0]), (su, ders[1][0]), (sv, ders[0][1])] {
                        assert!(
                            (got - want).length() <= DERIVATIVE_ROUNDING * size,
                            "{got:?} against {want:?} at {uv:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_quad_leaf_is_no_nearer_than_its_bound_and_seeds_inside_itself() {
    // A saddle patch, held as a leaf with no sag, and the same leaf with a sag of 0.1.
    let corners = [
        Point3::new(0., 0., 0.),
        Point3::new(2., 0., 1.),
        Point3::new(0., 3., 1.),
        Point3::new(2., 3., -0.5),
    ];
    let bilinear = |s: f64, t: f64| {
        corners[0] * ((1. - s) * (1. - t))
            + corners[1] * (s * (1. - t))
            + corners[2] * ((1. - s) * t)
            + corners[3] * (s * t)
    };
    /// How far above the nearest of the points sampled from a leaf its bound may be, by rounding.
    const NEAREST_ROUNDING: f64 = 1e-12;
    let (lo, hi) = (Point2::new(1., 2.), Point2::new(3., 5.));
    for sag in [0., 0.1] {
        let leaf = golf_core::nurbs::QuadLeaf {
            lo,
            hi,
            corners,
            bounds: golf_core::nurbs::QuadBounds {
                sag,
                heading: Vector3::Z,
                spread: std::f64::consts::PI,
            },
        };
        for p in around(Point3::new(-2., -2., -2.), Point3::new(4., 5., 3.), 6) {
            let nearest = (0..=200)
                .flat_map(|i| (0..=200).map(move |j| (i, j)))
                .map(|(i, j)| (bilinear(i as f64 / 200., j as f64 / 200.) - p).length())
                .fold(f64::INFINITY, f64::min);
            assert!(
                leaf.nearest_possible(&p) <= nearest - sag + NEAREST_ROUNDING,
                "{p}"
            );
            let seed = leaf.seed(&p, |_| true).expect("every seed is kept");
            assert!(
                (0..2).all(|k| lo[k] <= seed[k] && seed[k] <= hi[k]),
                "{seed}"
            );
        }
    }
}

#[test]
fn patch_bounds_cover_mixed_rational_derivatives_above_the_degrees() {
    let knots = || KnotVector::bezier(1).expect("linear knots");
    // S = (u/(1+u), v/(1+2v), uv/((1+u)(1+2v))).
    let patch = NurbsSurface::new(
        knots(),
        knots(),
        vec![
            Point3::ZERO,
            Point3::new(0., 1. / 3., 0.),
            Point3::new(0.5, 0., 0.),
            Point3::new(0.5, 1. / 3., 1. / 6.),
        ],
        Some(vec![1., 3., 2., 6.]),
    )
    .expect("positive bilinear weights")
    .bezier_patches()
    .remove(0);
    let bounds = patch.derivative_bounds::<4>().expect("finite mixed bounds");
    // Derivative maxima on [0,1] occur at zero, except for the point itself.
    let expected = [
        [
            Point3::new(0.5, 1. / 3., 1. / 6.).length(),
            1_f64.hypot(0.5),
            4_f64.hypot(2.),
            24_f64.hypot(12.),
        ],
        [1_f64.hypot(1. / 3.), 1., 4., 0.],
        [2_f64.hypot(2. / 3.), 2., 0., 0.],
        [6_f64.hypot(2.), 0., 0., 0.],
    ];
    for (row, lower) in bounds.into_iter().zip(expected) {
        for (bound, maximum) in row.into_iter().zip(lower) {
            assert!(maximum <= bound, "{maximum} exceeds {bound}");
        }
    }
}

#[test]
fn patch_subdivision_preserves_rational_geometry_and_parameter_scales() {
    const SUBDIVISION_ROUNDING: f64 = 2e-12;
    let surface = NurbsSurface::new(
        KnotVector::new(vec![2., 2., 2., 5., 5., 5.], 2, false).expect("quadratic knots"),
        KnotVector::new(vec![-3., -3., 1., 1.], 1, false).expect("linear knots"),
        vec![
            Point3::ZERO,
            Point3::Y,
            Point3::new(1., 0., 2.),
            Point3::new(1., 1., -1.),
            Point3::new(3., 0., 1.),
            Point3::new(3., 1., 2.),
        ],
        Some(vec![1., 0.5, 2., 1., 0.75, 3.]),
    )
    .expect("positive rational patch");
    let patch = surface.bezier_patches().remove(0);
    for (axis, split) in [(0, 3.), (1, -0.5)] {
        let pieces = patch.split(axis, split).expect("interior split");
        assert_eq!([pieces[0].u, pieces[0].v][axis].1, split);
        assert_eq!([pieces[1].u, pieces[1].v][axis].0, split);
        for piece in pieces {
            let bounds = piece.derivative_bounds::<4>().expect("finite bounds");
            let knots = |(a, b), degree| {
                KnotVector::new(
                    std::iter::repeat_n(a, degree + 1)
                        .chain(std::iter::repeat_n(b, degree + 1))
                        .collect(),
                    degree,
                    false,
                )
                .expect("clamped piece knots")
            };
            let part = NurbsSurface::from_homogeneous(
                knots(piece.u, piece.degrees[0]),
                knots(piece.v, piece.degrees[1]),
                piece.net,
            )
            .expect("subdivision preserves positive weights");
            for i in 0..=10 {
                for j in 0..=10 {
                    let uv = Point2::new(
                        piece.u.0 + (piece.u.1 - piece.u.0) * i as f64 / 10.,
                        piece.v.0 + (piece.v.1 - piece.v.0) * j as f64 / 10.,
                    );
                    let actual = part.derivatives::<4>(uv);
                    let expected = surface.derivatives::<4>(uv);
                    for order_u in 0..4 {
                        for order_v in 0..4 - order_u {
                            assert!(
                                (actual[order_u][order_v] - expected[order_u][order_v]).length()
                                    <= SUBDIVISION_ROUNDING
                            );
                            assert!(actual[order_u][order_v].length() <= bounds[order_u][order_v]);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn polynomial_patch_bounds_keep_zero_high_derivatives_and_reject_invalid_patches() {
    let linear = || KnotVector::bezier(1).expect("linear knots");
    let surface = NurbsSurface::new(
        linear(),
        linear(),
        vec![Point3::ZERO, Point3::Y, Point3::X, Point3::new(1., 1., 1.)],
        None,
    )
    .expect("bilinear patch");
    let patch = surface.bezier_patches().remove(0);
    let bounds = patch.derivative_bounds::<4>().expect("polynomial bounds");
    assert_eq!(bounds[1][1], 1.);
    assert_eq!(
        [
            bounds[2][0],
            bounds[0][2],
            bounds[3][0],
            bounds[2][1],
            bounds[1][2],
            bounds[0][3]
        ],
        [0.; 6]
    );
    assert_eq!(patch.split(2, 0.5), None);
    assert_eq!(patch.split(0, 0.), None);
    assert_eq!(patch.split(1, f64::NAN), None);
    for invalid in 0..5 {
        let mut bad = patch.clone();
        match invalid {
            0 => bad.net[0].weight = 0.,
            1 => bad.net[0].weighted.x = f64::NAN,
            2 => bad.degrees[0] = usize::MAX,
            3 => bad.u.1 = bad.u.0,
            _ => {
                bad.net.pop();
            }
        }
        assert_eq!(bad.derivative_bounds::<4>(), None);
        assert_eq!(bad.split(0, 0.5), None);
    }
}

#[test]
fn unequal_patch_degrees_bound_the_mixed_cubic_derivatives() {
    // S(u,v)=(2u,3v,u²v³); the last coordinate has just one nonzero Bézier coefficient.
    let base = NurbsSurface::new(
        KnotVector::bezier(2).expect("quadratic knots"),
        KnotVector::bezier(3).expect("cubic knots"),
        (0..=2)
            .flat_map(|i| {
                (0..=3).map(move |j| Point3::new(i as f64, j as f64, f64::from(i == 2 && j == 3)))
            })
            .collect(),
        None,
    )
    .expect("tensor product graph");
    let patch = base.bezier_patches().remove(0);
    let b = patch.derivative_bounds::<4>().expect("finite bounds");
    assert_eq!(
        [
            b[2][0], b[1][1], b[0][2], b[3][0], b[2][1], b[1][2], b[0][3]
        ],
        [2., 6., 6., 0., 6., 12., 6.]
    );
}

#[test]
fn surface_derivatives_can_select_either_side_without_moving_the_parameter() {
    // S(u,v) = (u,v,u³) up to u=1, then (u,v,1+3t+3t²+2t³), t=u-1.
    const DERIVATIVE_ROUNDING: f64 = 2e-13;
    let surface = NurbsSurface::new(
        KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 2., 2., 2., 2.], 3, false)
            .expect("two cubic spans"),
        KnotVector::bezier(1).expect("linear knots"),
        [
            (0., 0.),
            (1. / 3., 0.),
            (2. / 3., 0.),
            (1., 1.),
            (4. / 3., 2.),
            (5. / 3., 4.),
            (2., 9.),
        ]
        .into_iter()
        .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
        .collect(),
        None,
    )
    .expect("piecewise cubic graph");
    for (left, third) in [(true, 6.), (false, 12.)] {
        let at = surface.derivatives_from_left::<4>(Point2::new(1., 0.5), [left, false]);
        for (actual, expected) in [
            (at[0][0], Point3::new(1., 0.5, 1.)),
            (at[1][0], Point3::new(1., 0., 3.)),
            (at[2][0], Point3::new(0., 0., 6.)),
            (at[3][0], Point3::new(0., 0., third)),
        ] {
            assert!((actual - expected).length() <= DERIVATIVE_ROUNDING);
        }
    }
}

#[test]
fn positive_weight_bezier_bounds_cover_high_rational_derivatives() {
    let curve = NurbsCurve::new(
        KnotVector::bezier(2).expect("quadratic knots"),
        vec![Point2::ZERO, Point2::new(1., 2.), Point2::new(3., 0.)],
        Some(vec![1., 0.25, 2.]),
    )
    .expect("positive weights");
    let segments = curve.bezier_segments();
    assert_eq!(segments.len(), 1);
    let bounds = segments[0]
        .derivative_bounds::<5>()
        .expect("finite rational derivative bounds");
    for i in 0..=100 {
        let derivatives = curve.derivatives::<5>(i as f64 / 100.);
        for (derivative, bound) in derivatives.into_iter().zip(bounds) {
            assert!(derivative.length() <= bound);
        }
    }
}

/// Rounding in a cubic solve and subsequent derivative evaluation.
const INTERPOLATION_ROUNDING: f64 = 1e-10;

#[test]
fn interpolation_reproduces_a_cubic_with_nonuniform_parameters() {
    let polynomial = |t: f64| Point3::new(t, t * t, t * t * t);
    let parameters = [0., 0.2, 0.7, 1.3, 2.];
    let curve = NurbsCurve::interpolate(&parameters, &parameters.map(polynomial), 3, [None, None])
        .expect("distinct cubic interpolation sites determine a curve");
    assert_eq!(curve.domain(), (0., 2.));
    for i in 0..=20 {
        let t = i as f64 / 10.;
        assert!((curve.point(t) - polynomial(t)).length() <= INTERPOLATION_ROUNDING);
    }
}

#[test]
fn endpoint_derivatives_keep_the_supplied_parameter_scale() {
    let polynomial = |t: f64| Point2::new(t * t, t * t * t);
    let derivative = |t: f64| Point2::new(2. * t, 3. * t * t);
    let parameters = [2., 5.];
    let curve = NurbsCurve::interpolate(
        &parameters,
        &parameters.map(polynomial),
        3,
        parameters.map(|t| Some(derivative(t))),
    )
    .expect("two positions and two derivatives determine a cubic");
    assert_eq!(curve.domain(), (2., 5.));
    for i in 0..=12 {
        let t = 2. + i as f64 / 4.;
        let [p, d] = curve.derivatives::<2>(t);
        assert!((p - polynomial(t)).length() <= INTERPOLATION_ROUNDING);
        assert!((d - derivative(t)).length() <= INTERPOLATION_ROUNDING);
    }
}

#[test]
fn interpolation_accepts_either_endpoint_constraint_without_the_other() {
    let polynomial = |t: f64| Point2::new(t, t * t * t);
    let parameters = [0., 0.4, 1.];
    for derivatives in [
        [Some(Point2::new(1., 0.)), None],
        [None, Some(Point2::new(1., 3.))],
    ] {
        let curve =
            NurbsCurve::interpolate(&parameters, &parameters.map(polynomial), 3, derivatives)
                .expect("three positions and one derivative determine a cubic");
        for i in 0..=10 {
            let t = i as f64 / 10.;
            assert!((curve.point(t) - polynomial(t)).length() <= INTERPOLATION_ROUNDING);
        }
    }
}

#[test]
fn interpolation_on_given_knots_keeps_them_and_reproduces_a_cubic() {
    let polynomial = |t: f64| Point2::new(t * t - t, t * t * t);
    let derivative = |t: f64| Point2::new(2. * t - 1., 3. * t * t);
    let parameters = [1., 1.5, 2.5, 4.];
    let knots = KnotVector::new(vec![1., 1., 1., 1., 1.5, 2.5, 4., 4., 4., 4.], 3, false)
        .expect("clamped cubic knots");
    let curve = NurbsCurve::interpolate_on(
        knots.clone(),
        &parameters,
        &parameters.map(polynomial),
        [Some(derivative(1.)), Some(derivative(4.))],
    )
    .expect("four positions and two derivatives on six control points");
    assert_eq!(curve.knots(), &knots);
    for i in 0..=12 {
        let t = 1. + i as f64 / 4.;
        assert!((curve.point(t) - polynomial(t)).length() <= INTERPOLATION_ROUNDING);
    }
}

#[test]
fn interpolation_solves_a_well_conditioned_system_to_rounding() {
    // Knots at chord-length parameters of four points, whose collocation matrix's condition
    // number is about 47.
    let parameters = [
        0.,
        12.818435995188358,
        22.080545508496904,
        29.07032271409866,
    ];
    let polynomial = |t: f64| Point3::new(t * t * t / 100. - t, 0.5 * t * t, 3. - t);
    let derivative = |t: f64| Point3::new(0.03 * t * t - 1., t, -1.);
    let knots = KnotVector::new(
        [0., 0., 0.]
            .into_iter()
            .chain(parameters)
            .chain([parameters[3]; 3])
            .collect(),
        3,
        false,
    )
    .expect("clamped cubic knots");
    let curve = NurbsCurve::interpolate_on(
        knots,
        &parameters,
        &parameters.map(polynomial),
        [Some(derivative(0.)), Some(derivative(parameters[3]))],
    )
    .expect("a well-conditioned system");
    for i in 0..=12 {
        let t = parameters[3] * i as f64 / 12.;
        let off = (curve.point(t) - polynomial(t)).length();
        assert!(off <= INTERPOLATION_ROUNDING, "{off} at {t}");
    }
}

#[test]
fn interpolation_on_given_knots_takes_one_end_derivative_for_a_quadratic() {
    let polynomial = |t: f64| Point2::new(3. * t, 1. - t * t);
    let parameters = [0., 0.3, 0.7, 1.];
    let knots = KnotVector::new(vec![0., 0., 0., 0.3, 0.7, 1., 1., 1.], 2, false)
        .expect("clamped quadratic knots");
    for derivatives in [
        [Some(Point2::new(3., 0.)), None],
        [None, Some(Point2::new(3., -2.))],
    ] {
        let curve = NurbsCurve::interpolate_on(
            knots.clone(),
            &parameters,
            &parameters.map(polynomial),
            derivatives,
        )
        .expect("four positions and one derivative on five control points");
        for i in 0..=10 {
            let t = i as f64 / 10.;
            assert!((curve.point(t) - polynomial(t)).length() <= INTERPOLATION_ROUNDING);
        }
    }
}

#[test]
fn interpolation_on_given_knots_refuses_knots_that_do_not_fit() {
    let points = [Point2::ZERO, Point2::X, Point2::Y];
    let cubic = KnotVector::new(vec![0., 0., 0., 0., 0.5, 1., 1., 1., 1.], 3, false)
        .expect("clamped cubic knots");
    assert_eq!(
        NurbsCurve::interpolate_on(cubic, &[0., 0.5, 1.], &points, [None, None]),
        Err(NurbsError::ControlPointCount {
            expected: 3,
            got: 5
        }),
    );
    let open = KnotVector::unclamped(vec![0., 1., 2., 3., 4., 5.], 2).expect("open knots");
    assert_eq!(
        NurbsCurve::interpolate_on(open, &[2., 2.5, 3.], &points, [None, None]),
        Err(NurbsError::NotClamped {
            end: golf_core::nurbs::CurveEnd::Start
        }),
    );
    let clamped_at_start =
        KnotVector::unclamped(vec![0., 0., 0., 1., 2., 3.], 2).expect("knots clamped at the start");
    assert_eq!(
        NurbsCurve::interpolate_on(clamped_at_start, &[0., 0.5, 1.], &points, [None, None]),
        Err(NurbsError::NotClamped {
            end: golf_core::nurbs::CurveEnd::End
        }),
    );
    let bezier = KnotVector::bezier(2).expect("a quadratic Bézier's knots");
    assert_eq!(
        NurbsCurve::interpolate_on(bezier, &[0., 0.5, 1.5], &points, [None, None]),
        Err(NurbsError::ParameterOutsideDomain { t: 1.5 }),
    );
}

#[test]
fn interpolation_refuses_repeated_parameters_and_rank_deficient_constraints() {
    let points = [Point2::ZERO; 4];
    assert_eq!(
        NurbsCurve::interpolate(&[0., 0.5, 0.5, 1.], &points, 3, [None, None]),
        Err(NurbsError::InterpolationParameter { index: 2 }),
    );
    assert_eq!(
        NurbsCurve::interpolate(&[0., 1e-16, 0.5, 1.], &points, 3, [None, None]),
        Err(NurbsError::InterpolationCondition),
    );
}

#[test]
fn interpolation_accepts_a_solve_within_the_rounding_of_its_control_points() {
    // Three parameters a thousandth apart give a quintic whose control points reach about 1e5, so
    // the points are met only to the rounding of that size, not of the points' own.
    let gap = 1e-3;
    let parameters = [0., gap, 2. * gap, 0.5, 1. - gap, 1.];
    let points = [(0., 0.), (1., 1.), (0., 0.3), (2., -1.), (0., 1.), (1., 0.)]
        .map(|(x, y)| Point2::new(x, y));
    let curve = NurbsCurve::interpolate(&parameters, &points, 5, [None, None])
        .expect("the solve is within the rounding of its control points");
    let allowance = rounding::over(
        points.len(),
        rounding::size_of(curve.control_points().chain(points)),
    );
    for (&t, &p) in parameters.iter().zip(&points) {
        let off = (curve.point(t) - p).length();
        assert!(off <= allowance, "{off} at {t}");
    }
}

#[test]
fn interpolation_on_given_knots_takes_a_parameter_within_rounding_of_an_end_as_the_end() {
    let points = [Point2::ZERO, Point2::X, Point2::Y];
    let bezier = || KnotVector::bezier(2).expect("a quadratic Bézier's knots");
    let past = 1. + 1e-13;
    let curve = NurbsCurve::interpolate_on(bezier(), &[0., 0.5, past], &points, [None, None])
        .expect("a parameter within rounding of the domain's end");
    assert_eq!(curve.point(1.), Point2::Y);
    let outside = 1. + 1e-11;
    assert_eq!(
        NurbsCurve::interpolate_on(bezier(), &[0., 0.5, outside], &points, [None, None]),
        Err(NurbsError::ParameterOutsideDomain { t: outside }),
    );
    assert_eq!(
        NurbsCurve::interpolate_on(bezier(), &[0., 1. - 1e-13, 1.], &points, [None, None]),
        Err(NurbsError::InterpolationParameter { index: 2 }),
    );
}

#[test]
fn a_segments_bounds_refuse_orders_past_the_limit_and_weights_not_positive() {
    let curve = NurbsCurve::new(
        KnotVector::bezier(2).expect("quadratic knots"),
        vec![Point2::ZERO, Point2::new(1., 2.), Point2::new(3., 0.)],
        Some(vec![1., 0.25, 2.]),
    )
    .expect("positive weights");
    let segment = curve.bezier_segments().remove(0);
    assert!(
        segment
            .derivative_bounds::<{ golf_core::nurbs::MAX_DEGREE + 2 }>()
            .is_none()
    );
    let mut flat = segment.clone();
    flat.domain.1 = flat.domain.0;
    assert_eq!(flat.derivative_bounds::<3>(), None);
    let mut unweighted = segment;
    unweighted.points[1].weight = 0.;
    assert_eq!(unweighted.derivative_bounds::<3>(), None);
}

/// How far apart, relative to the size of the points, an extended curve or surface may be from
/// the original over its old domain.
const EXTENDED_ROUNDING: f64 = 1e-12;

#[test]
fn a_bezier_carried_on_past_its_ends_follows_its_polynomial() {
    let p = [(0., 0., 0.), (1., 2., 0.), (3., 2., 1.), (4., 0., 1.)]
        .map(|(x, y, z)| Point3::new(x, y, z));
    let curve = NurbsCurve::bezier(p.to_vec()).expect("a cubic");
    let longer = curve.extended(0.5, 0.25).expect("it carries on");
    assert_eq!(longer.domain(), (-0.5, 1.25));
    // The cubic's Bernstein form, which holds for any t.
    let bernstein = |t: f64| {
        let s = 1. - t;
        p[0] * (s * s * s) + p[1] * (3. * s * s * t) + p[2] * (3. * s * t * t) + p[3] * (t * t * t)
    };
    for t in [-0.5, -0.2, 0., 0.3, 0.7, 1., 1.1, 1.25] {
        assert!(
            (longer.point(t) - bernstein(t)).length() <= EXTENDED_ROUNDING * 10.,
            "at {t}"
        );
    }
}

#[test]
fn a_rational_curve_of_several_spans_carried_on_is_unchanged_over_its_domain() {
    let points = [
        (0., 0., 0.),
        (1., 1., 0.),
        (2., -1., 1.),
        (3., 0., 0.),
        (4., 2., 1.),
        (5., 0., 0.),
    ]
    .map(|(x, y, z)| Point3::new(x, y, z));
    let curve = NurbsCurve::new(
        KnotVector::new(vec![0., 0., 0., 0., 1., 2.5, 4., 4., 4., 4.], 3, false).expect("in order"),
        points.to_vec(),
        Some(vec![1., 1.2, 0.9, 1., 1.1, 1.]),
    )
    .expect("a rational cubic");
    let longer = curve.extended(0.3, 0.4).expect("it carries on");
    assert_eq!(longer.domain(), (-0.3, 4.4));
    for k in 0..=40 {
        let t = 4. * f64::from(k) / 40.;
        assert!(
            (longer.point(t) - curve.point(t)).length() <= EXTENDED_ROUNDING * 10.,
            "at {t}"
        );
    }
}

#[test]
fn a_surface_carried_on_past_its_sides_is_unchanged_over_its_domain() {
    let knots = || KnotVector::new(vec![0., 0., 0., 1., 2., 2., 2.], 2, false).expect("in order");
    let net = (0..4)
        .flat_map(|i| {
            (0..4).map(move |j| {
                let (x, y) = (f64::from(i), f64::from(j));
                Point3::new(x, y, (x * y).sin())
            })
        })
        .collect();
    let surface = NurbsSurface::new(knots(), knots(), net, None).expect("a quadratic patch");
    let longer = surface
        .extended((0.2, 0.1), (0., 0.3))
        .expect("it carries on");
    assert_eq!(
        longer.domain(),
        (Point2::new(-0.2, 0.), Point2::new(2.1, 2.3))
    );
    for i in 0..=10 {
        for j in 0..=10 {
            let uv = Point2::new(0.2 * f64::from(i), 0.2 * f64::from(j));
            assert!(
                (longer.point(uv) - surface.point(uv)).length() <= EXTENDED_ROUNDING * 10.,
                "at {uv:?}"
            );
        }
    }
}

#[test]
fn a_curve_whose_weights_would_fall_below_zero_is_not_carried_on() {
    let points = [(0., 0., 0.), (1., 1., 0.), (2., -1., 1.), (3., 0., 0.)]
        .map(|(x, y, z)| Point3::new(x, y, z));
    let curve = NurbsCurve::new(
        KnotVector::bezier(3).expect("degree 3"),
        points.to_vec(),
        Some(vec![1., 0.5, 2., 0.1]),
    )
    .expect("a rational cubic");
    assert!(matches!(
        curve.extended(0., 1.),
        Err(NurbsError::Weight { .. })
    ));
}

/// The quadratic arc of points (0, 0, 0), (1, 2, 0), (2, 0, 0) with weights 1, 0.2, 1, whose
/// weight `1 - 1.6 t + 1.6 t²` is positive for every `t`, but whose one span over 0 to 2 has the
/// middle weight -0.6.
fn low_middle_weight() -> (NurbsCurve<Point3>, impl Fn(f64) -> Point3) {
    let p = [(0., 0., 0.), (1., 2., 0.), (2., 0., 0.)].map(|(x, y, z)| Point3::new(x, y, z));
    let w = [1., 0.2, 1.];
    let curve = NurbsCurve::new(
        KnotVector::bezier(2).expect("degree 2"),
        p.to_vec(),
        Some(w.to_vec()),
    )
    .expect("a rational quadratic");
    // The rational Bernstein form, which holds for any t.
    let exact = move |t: f64| {
        let b = [(1. - t) * (1. - t), 2. * t * (1. - t), t * t];
        let weight = (0..3).map(|i| b[i] * w[i]).sum::<f64>();
        let sum = (0..3).fold(Point3::ZERO, |sum, i| sum + p[i] * (b[i] * w[i]));
        sum / weight
    };
    (curve, exact)
}

#[test]
fn a_rational_curve_carried_on_in_pieces_keeps_positive_weights_where_one_span_has_not() {
    let (curve, exact) = low_middle_weight();
    assert!(matches!(
        curve.extended(0., 1.),
        Err(NurbsError::Weight { .. })
    ));
    let longer = curve
        .extended_in_pieces(0., 1., 1)
        .expect("two spans have positive weights");
    assert_eq!(longer.domain(), (0., 2.));
    for k in 0..=40 {
        let t = 2. * f64::from(k) / 40.;
        assert!(
            (longer.point(t) - exact(t)).length() <= EXTENDED_ROUNDING * 10.,
            "at {t}"
        );
    }
}

#[test]
fn a_curve_carried_on_in_pieces_keeps_its_knots_and_runs_on_its_end_spans_polynomials() {
    let points = [
        (0., 0., 0.),
        (1., 1., 0.),
        (2., -1., 1.),
        (3., 0., 0.),
        (4., 2., 1.),
        (5., 0., 0.),
    ]
    .map(|(x, y, z)| Point3::new(x, y, z));
    let curve = NurbsCurve::new(
        KnotVector::new(vec![0., 0., 0., 0., 1., 2.5, 4., 4., 4., 4.], 3, false).expect("in order"),
        points.to_vec(),
        Some(vec![1., 1.2, 0.9, 1., 1.1, 1.]),
    )
    .expect("a rational cubic");
    let longer = curve
        .extended_in_pieces(0.3, 0.4, 2)
        .expect("it carries on");
    assert_eq!(longer.domain(), (-0.3, 4.4));
    // The old ends stay knots twice, so the curve runs on with continuous tangents, and the
    // knots inside the domain are kept; each part carried on has one knot half way.
    assert_eq!(
        longer.knots().knots(),
        [
            -0.3, -0.3, -0.3, -0.3, -0.15, 0., 0., 1., 2.5, 4., 4., 4.2, 4.4, 4.4, 4.4, 4.4
        ]
    );
    // Past the ends, the end spans' polynomials, as one span carried on gives them.
    let one_span = curve.extended(0.3, 0.4).expect("one span carries on");
    for k in 0..=47 {
        let t = -0.3 + 4.7 * f64::from(k) / 47.;
        assert!(
            (longer.point(t) - one_span.point(t)).length() <= EXTENDED_ROUNDING * 10.,
            "at {t}"
        );
    }
}

#[test]
fn a_surface_carried_on_with_positive_weights_follows_its_rational_rows() {
    let (curve, exact) = low_middle_weight();
    let net = curve
        .homogeneous()
        .iter()
        .flat_map(|h| [0., 1.].map(|z| Point3::new(h.point().x, h.point().y, z)))
        .collect();
    let weights = curve
        .homogeneous()
        .iter()
        .flat_map(|h| [h.weight; 2])
        .collect();
    let surface = NurbsSurface::new(
        KnotVector::bezier(2).expect("degree 2"),
        KnotVector::bezier(1).expect("degree 1"),
        net,
        Some(weights),
    )
    .expect("a rational strip");
    assert!(matches!(
        surface.extended((0., 1.), (0., 0.)),
        Err(NurbsError::Weight { .. })
    ));
    // Carried on along its straight rows only, each row keeps its weight against the others.
    let taller = surface
        .extended((0., 0.), (0., 0.5))
        .expect("rows carry on");
    for i in 0..=10 {
        for j in 0..=6 {
            let (u, v) = (0.1 * f64::from(i), 0.25 * f64::from(j));
            let at = exact(u);
            let expected = Point3::new(at.x, at.y, v);
            assert!(
                (taller.point(Point2::new(u, v)) - expected).length() <= EXTENDED_ROUNDING * 10.,
                "at {u}, {v}"
            );
        }
    }
    let longer = surface
        .extended_smoothly((0., 1.), (0., 0.5))
        .expect("pieces have positive weights");
    assert_eq!(longer.domain(), (Point2::new(0., 0.), Point2::new(2., 1.5)));
    for i in 0..=20 {
        for j in 0..=6 {
            let (u, v) = (0.1 * f64::from(i), 0.25 * f64::from(j));
            let at = exact(u);
            let expected = Point3::new(at.x, at.y, v);
            assert!(
                (longer.point(Point2::new(u, v)) - expected).length() <= EXTENDED_ROUNDING * 10.,
                "at {u}, {v}"
            );
        }
    }
}

/// A cylinder closed around its axis is carried on only along its axis, though asked to go on
/// around it too: there its points past the seam are its points a turn back.
#[test]
fn a_closed_direction_wraps_and_only_the_open_one_is_carried_on() {
    let (radius, height) = (2., 3.);
    let circle = NurbsCurve::arc(
        Point3::new(0., 0., 0.),
        [Vector3::new(radius, 0., 0.), Vector3::new(0., radius, 0.)],
        0.,
        core::f64::consts::TAU,
        true,
    )
    .expect("the turn is valid");
    let net = [0., height]
        .iter()
        .flat_map(|&z| {
            circle
                .homogeneous()
                .iter()
                .map(move |h| h.point() + Vector3::new(0., 0., z))
        })
        .collect();
    let weights = [0., height]
        .iter()
        .flat_map(|_| circle.homogeneous().iter().map(|h| h.weight))
        .collect();
    let cylinder = NurbsSurface::new(
        KnotVector::bezier(1).expect("degree 1"),
        circle.knots().clone(),
        net,
        Some(weights),
    )
    .expect("a closed cylinder");
    let (v0, v1) = circle.domain();
    for longer in [
        cylinder.extended((0.5, 0.5), (1., 1.)),
        cylinder.extended_smoothly((0.5, 0.5), (1., 1.)),
    ] {
        let longer = longer.expect("only the open direction is carried on");
        assert_eq!(longer.v_knots(), circle.knots());
        assert_eq!(
            longer.domain(),
            (Point2::new(-0.5, v0), Point2::new(1.5, v1))
        );
        for i in 0..=8 {
            for j in 0..=12 {
                let u = -0.5 + 0.25 * f64::from(i);
                let v = v0 - 1. + (v1 - v0 + 2.) * f64::from(j) / 12.;
                let around = circle.point(v);
                let expected = Point3::new(around.x, around.y, height * u);
                assert!(
                    (longer.point(Point2::new(u, v)) - expected).length()
                        <= EXTENDED_ROUNDING * 10.,
                    "at {u}, {v}"
                );
            }
        }
    }
}

#[test]
fn a_surface_whose_weight_falls_to_zero_is_not_carried_on_in_any_pieces() {
    let points = [(0., 0., 0.), (1., 1., 0.), (2., -1., 1.), (3., 0., 0.)]
        .map(|(x, y, z)| Point3::new(x, y, z));
    let net = points
        .iter()
        .flat_map(|p| [*p, *p + Vector3::new(0., 0., 1.)])
        .collect();
    let weights = [1., 0.5, 2., 0.1].iter().flat_map(|&w| [w; 2]).collect();
    let surface = NurbsSurface::new(
        KnotVector::bezier(3).expect("degree 3"),
        KnotVector::bezier(1).expect("degree 1"),
        net,
        Some(weights),
    )
    .expect("a rational strip");
    assert!(matches!(
        surface.extended_smoothly((0., 1.), (0., 0.)),
        Err(NurbsError::Weight { .. })
    ));
}

#[test]
fn an_edit_of_the_ends_moves_them_and_sets_their_derivatives() {
    /// Rounding in evaluating a rational curve at its ends and dividing by its weights.
    const END_ROUNDING: f64 = 1e-12;
    let curve = NurbsCurve::new(
        open_curve().knots().clone(),
        open_curve().control_points().collect(),
        Some(vec![1., 2., 0.5, 1., 3., 1.]),
    )
    .expect("positive weights");
    let (lo, hi) = curve.domain();
    let [_, before_start] = curve.derivatives::<2>(lo);
    let [_, before_end] = curve.derivatives::<2>(hi);
    let start = Point3::new(-1., 0.5, 2.);
    let end = Point3::new(8., 1., -1.);
    let turned = Vector3::new(0., 1., -2.);
    for (start_tangent, end_tangent) in [
        (EndTangent::Along(turned), EndTangent::Kept),
        (EndTangent::Kept, EndTangent::Along(turned)),
    ] {
        let edited = curve
            .with_ends(
                EndEdit {
                    point: Some(start),
                    tangent: start_tangent,
                },
                EndEdit {
                    point: Some(end),
                    tangent: end_tangent,
                },
            )
            .expect("clamped at both ends");
        let [at_start, along_start] = edited.derivatives::<2>(lo);
        let [at_end, along_end] = edited.derivatives::<2>(hi);
        assert!((at_start - start).length() <= END_ROUNDING);
        assert!((at_end - end).length() <= END_ROUNDING);
        for (tangent, got, before) in [
            (start_tangent, along_start, before_start),
            (end_tangent, along_end, before_end),
        ] {
            let expected = match tangent {
                EndTangent::Along(d) => d * (before.length() / d.length()),
                _ => before,
            };
            assert!((got - expected).length() <= END_ROUNDING * expected.length());
        }
        let kept = |c: &NurbsCurve| c.homogeneous()[2..4].to_vec();
        assert_eq!(kept(&edited), kept(&curve));
        assert_eq!(edited.knots(), curve.knots());
    }
}

#[test]
fn an_edit_refuses_an_unclamped_end_and_a_zero_direction() {
    let along = |direction| EndEdit {
        point: None,
        tangent: EndTangent::Along(direction),
    };
    assert!(matches!(
        closed_curve().with_ends(EndEdit::KEPT, EndEdit::KEPT),
        Err(NurbsError::NotClamped { .. })
    ));
    assert!(matches!(
        open_curve().with_ends(along(Vector3::ZERO), EndEdit::KEPT),
        Err(NurbsError::EndDirection { .. })
    ));
}

/// A curve of one dimension on `knots` of `degree`, padded at each end so that each of the
/// knots' basis functions is one of its, whose only coefficient that is not zero is basis
/// function `index`'s: that function, evaluated by the curve.
fn basis_curve(knots: &[f64], degree: usize, index: usize) -> NurbsCurve<golf_spaces::Vector1> {
    let (first, last) = (knots[0], knots[knots.len() - 1]);
    let padded = std::iter::repeat_n(first, degree + 1)
        .chain(knots.iter().copied())
        .chain(std::iter::repeat_n(last, degree + 1))
        .collect::<Vec<_>>();
    let count = padded.len() - degree - 1;
    let points = (0..count)
        .map(|j| golf_spaces::Vector1::new(if j == index + degree + 1 { 1. } else { 0. }))
        .collect();
    NurbsCurve::new(
        KnotVector::new(padded, degree, false).expect("clamped knots"),
        points,
        None,
    )
    .expect("a coefficient for each function")
}

#[test]
fn a_uniform_basis_function_is_greatest_at_its_middle() {
    // The quadratic is 3/4 at its middle, the cubic 2/3.
    let quadratic = KnotVector::unclamped(vec![0., 1., 2., 3., 4., 5.], 2).expect("knots");
    assert_eq!(quadratic.basis_maximum(1), Some((2.5, 0.75)));
    let cubic = KnotVector::unclamped((0..8).map(f64::from).collect(), 3).expect("knots");
    assert_eq!(cubic.basis_maximum(0), Some((2., 2. / 3.)));
    assert_eq!(cubic.basis_maximum(4), None);
}

#[test]
fn a_basis_function_at_a_knot_of_full_multiplicity_is_greatest_there() {
    let knots = KnotVector::unclamped(vec![0., 1., 2., 2., 3., 4., 5.], 2).expect("knots");
    assert_eq!(knots.basis_maximum(1), Some((2., 1.)));
}

#[test]
fn a_basis_function_s_maximum_is_the_greatest_of_dense_samples() {
    const SAMPLES: usize = 20_000;
    // How far below the greatest value the greatest sample may be.
    const SAMPLED: f64 = 1e-7;
    const ROUNDING: f64 = 1e-12;
    let knots = [0., 0.3, 0.35, 1.2, 1.2, 2., 4.5, 5., 7., 7.5];
    for degree in 1..=4 {
        let vector = KnotVector::unclamped(knots.to_vec(), degree).expect("knots");
        for index in 0..knots.len() - degree - 1 {
            let (u, value) = vector.basis_maximum(index).expect("a function");
            let curve = basis_curve(&knots, degree, index);
            let (lo, hi) = (knots[index], knots[index + degree + 1]);
            let sampled = (0..=SAMPLES)
                .map(|k| lo + (hi - lo) * k as f64 / SAMPLES as f64)
                // A knot of multiplicity `degree + 1` breaks the function: from the left, its
                // value is the span's before.
                .chain(knots.iter().flat_map(|&t| [t, t.next_down()]))
                .filter(|t| (lo..=hi).contains(t))
                .map(|t| curve.point(t).0)
                .fold(0., f64::max);
            assert!(
                value >= sampled - ROUNDING && value <= sampled + SAMPLED,
                "degree {degree} index {index}: {value} {sampled}"
            );
            let at = [u, u.next_down()].map(|t| (curve.point(t).0 - value).abs());
            assert!(
                at[0].min(at[1]) <= ROUNDING,
                "degree {degree} index {index}"
            );
        }
    }
}

/// `z = (x - ½)² + (y - ½)²` over `[0, 1]²`, at `(u, v) = (x, y)`.
fn bowl() -> NurbsSurface {
    let knots = || KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false).expect("clamped knots");
    // The Bernstein coefficients of `(t - ½)²` are ¼, -¼ and ¼.
    let height = [0.25, -0.25, 0.25];
    let points = (0..3)
        .flat_map(|i| (0..3).map(move |j| (i, j)))
        .map(|(i, j)| Point3::new(i as f64 / 2., j as f64 / 2., height[i] + height[j]))
        .collect();
    NurbsSurface::new(knots(), knots(), points, None).expect("nine points for the knots")
}

/// Asserts that `boxes` give the bowl's middle as its only solution inside, proven to be the only
/// one in each part given with it.
fn assert_only_the_middle(boxes: &golf_core::nurbs::StationaryBoxes) {
    let middle = Point2::new(0.5, 0.5);
    assert!(!boxes.single.is_empty());
    assert!(boxes.single.iter().all(|&(at, (lo, hi))| {
        (at - middle).abs().max_element() <= rounding::over(4, 1.) && at.clamp(lo, hi) == at
    }));
    assert!(boxes.unresolved.is_empty(), "{:?}", boxes.unresolved);
    assert!(boxes.wide.is_empty(), "{:?}", boxes.wide);
    assert!(!boxes.crowded);
}

/// The bilinear patch through `corners`, at `(u, v)` = (0, 0), (1, 0), (1, 1), (0, 1) in turn.
fn bilinear(corners: [Point3; 4]) -> NurbsSurface {
    let knots = || KnotVector::bezier(1).expect("linear knots");
    let [a, b, c, d] = corners;
    NurbsSurface::new(knots(), knots(), vec![a, d, b, c], None).expect("four points")
}

#[test]
fn a_surface_normal_keeps_its_sign_between_collinear_corner_tangents() {
    let p = |x, y, z| Point3::new(x, y, z);
    let surface = NurbsSurface::new(
        KnotVector::bezier(2).expect("quadratic knots"),
        KnotVector::bezier(2).expect("quadratic knots"),
        vec![
            p(1., 0., 0.),
            p(1., -1., -1.),
            p(0., -1., 0.),
            p(1., 1., 1.),
            p(0., 0., 0.),
            p(-1., -1., 1.),
            p(0., 1., 0.),
            p(-1., 1., -1.),
            p(-1., 0., 0.),
        ],
        None,
    )
    .expect("a quadratic cap");
    // The projected normal has Bernstein coefficients 0 at the corners and positive elsewhere.
    for offset in [Vector3::ZERO, Vector3::splat(1e6)] {
        let moved = surface.translated(&offset).expect("translated cap");
        assert_eq!(moved.normal_sign(Vector3::Z), Some(NormalSign::Along));
        assert_eq!(moved.normal_sign(-Vector3::Z), Some(NormalSign::Against));
    }
    let rational = NurbsSurface::new(
        KnotVector::bezier(1).expect("linear knots"),
        KnotVector::bezier(1).expect("linear knots"),
        vec![p(0., 0., 0.), p(0., 2., 0.), p(2., 0., 0.), p(1., 1., 0.)],
        Some(vec![1., 2., 4., 8.]),
    )
    .expect("a rational cap with one collinear corner");
    assert_eq!(rational.normal_sign(Vector3::Z), Some(NormalSign::Along));
}

#[test]
fn a_surface_s_normal_sign_against_a_direction_is_proven_or_refused() {
    let p = |x, y, z| Point3::new(x, y, z);
    // z = x y: its normal (-y, -x, 1) is up all over, against z.
    let twisted = bilinear([p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 1.), p(0., 1., 0.)]);
    assert_eq!(twisted.normal_sign(Vector3::Z), Some(NormalSign::Along));
    assert_eq!(twisted.normal_sign(-Vector3::Z), Some(NormalSign::Against));
    // In plan a quadrilateral with a corner turned in: near it the patch turns over.
    let folded = bilinear([p(0., 0., 0.), p(4., 0., 0.), p(1., 1., 0.), p(0., 4., 0.)]);
    assert_eq!(folded.normal_sign(Vector3::Z), None);
    // At the last corner the projected normal is slightly negative, within rounding. Its
    // neighbours are positive, so this isolated coefficient cannot certify a cap direction.
    let corner = 1. - golf_spaces::rounding::of(1.);
    let almost_folded = bilinear([
        p(0., 0., 0.),
        p(2., 0., 0.),
        p(corner, 1., 0.),
        p(0., 2., 0.),
    ]);
    assert_eq!(almost_folded.normal_sign(Vector3::Z), None);
    // Along x - y its normal is x - y, of both signs.
    assert_eq!(twisted.normal_sign(Vector3::new(1., -1., 0.)), None);
    // Along x it is -y: zero along the side y = 0 only, and against x elsewhere.
    assert_eq!(twisted.normal_sign(Vector3::X), Some(NormalSign::Against));
    // Moved far off, the sign holds as near the origin.
    let far = twisted.translated(&Vector3::splat(1e6)).expect("moved");
    assert_eq!(far.normal_sign(Vector3::Z), Some(NormalSign::Along));
}

#[test]
fn stationary_boxes_hold_the_only_stationary_point_of_a_bowl() {
    for equations in [
        StationaryEquations::DistanceTo(Point3::new(0.5, 0.5, -1.)),
        StationaryEquations::Along(Vector3::Z),
    ] {
        let boxes = bowl().stationary_boxes(equations, Point2::ZERO, Point2::ONE);
        assert_only_the_middle(&boxes);
        // Along each side, the stationary point is at its middle.
        for side in &boxes.sides {
            assert!(!side.is_empty());
            assert!(
                side.iter()
                    .all(|&(a, b)| a <= 0.5 + 1e-6 && b >= 0.5 - 1e-6)
            );
        }
    }
    let empty = bowl().stationary_boxes(
        StationaryEquations::Along(Vector3::Z),
        Point2::ONE,
        Point2::ZERO,
    );
    assert_eq!(empty, golf_core::nurbs::StationaryBoxes::default());
}

#[test]
fn the_normal_s_component_along_the_bowl_s_axis_is_stationary_only_at_its_middle() {
    let equations = StationaryEquations::NormalAlong(Vector3::Z);
    let boxes = bowl().stationary_boxes(equations, Point2::ZERO, Point2::ONE);
    assert!(boxes.held.is_empty(), "{:?}", boxes.held);
    assert_only_the_middle(&boxes);
    // The same boxes come from the polynomials kept for any direction.
    let indexed = IndexedSurface::new(bowl());
    assert_eq!(
        indexed.stationary_boxes(equations, Point2::ZERO, Point2::ONE),
        boxes
    );
}

/// The bowl moved by `offset`.
fn moved_bowl(offset: Vector3) -> NurbsSurface {
    let bowl = bowl();
    let points = bowl
        .homogeneous()
        .iter()
        .map(|h| h.point() + offset)
        .collect();
    NurbsSurface::new(bowl.u_knots().clone(), bowl.v_knots().clone(), points, None)
        .expect("nine points for the knots")
}

#[test]
fn the_angle_about_the_bowl_s_axis_is_stationary_only_where_the_axis_meets_it() {
    // Centred on z, `(S × S_u)·z = -(y - ½)` and `(S × S_v)·z = x - ½`: both zero only at the
    // middle, on the axis, and neither along a side.
    let centred = moved_bowl(Vector3::new(-0.5, -0.5, 0.));
    let equations = StationaryEquations::AngleAround(Vector3::Z);
    let boxes = centred.stationary_boxes(equations, Point2::ZERO, Point2::ONE);
    assert_only_the_middle(&boxes);
    assert!(boxes.sides.iter().all(Vec::is_empty), "{:?}", boxes.sides);
    // Off the axis, with `x` from 1 to 2, `(S × S_v)·z = x` is never zero: the angle has no
    // stationary point inside or along a side.
    let off = moved_bowl(Vector3::new(1., -0.5, 0.));
    let boxes = off.stationary_boxes(equations, Point2::ZERO, Point2::ONE);
    assert!(boxes.single.is_empty(), "{:?}", boxes.single);
    assert!(
        boxes.unresolved.is_empty() && boxes.wide.is_empty(),
        "{boxes:?}"
    );
    assert!(boxes.sides.iter().all(Vec::is_empty), "{:?}", boxes.sides);
}

#[test]
fn the_height_of_the_centred_bowl_over_y_zero_is_least_at_its_middle() {
    // `y = v - ½` is zero along `v = ½`, where `z = (u - ½)²` is stationary only at `u = ½`; that
    // line meets the sides `u = 0` and `u = 1` at `v = ½` and no other side.
    let centred = moved_bowl(Vector3::new(-0.5, -0.5, 0.));
    let equations = StationaryEquations::Directed {
        along: Vector3::Z,
        across: Vector3::Y,
    };
    let boxes = centred.stationary_boxes(equations, Point2::ZERO, Point2::ONE);
    assert_only_the_middle(&boxes);
    for side in &boxes.sides[..2] {
        assert!(!side.is_empty(), "{:?}", boxes.sides);
        assert!(
            side.iter().all(|&(a, b)| a <= 0.5 + rounding::over(4, 1.) && b >= 0.5 - rounding::over(4, 1.)),
            "{:?}",
            boxes.sides
        );
    }
    assert!(
        boxes.sides[2..].iter().all(Vec::is_empty),
        "{:?}",
        boxes.sides
    );
}

#[test]
fn a_flat_patch_holds_the_normal_s_component_over_all_of_it() {
    let knots = || KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("clamped knots");
    let points = [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
        .map(|(x, y)| Point3::new(x, y, 0.))
        .to_vec();
    let plane = NurbsSurface::new(knots(), knots(), points, None).expect("four points");
    let boxes = plane.stationary_boxes(
        StationaryEquations::NormalAlong(Vector3::X),
        Point2::ZERO,
        Point2::ONE,
    );
    assert!(boxes.single.is_empty(), "{:?}", boxes.single);
    assert_eq!(boxes.held, vec![(Point2::ZERO, Point2::ONE)]);
}

#[test]
fn an_arc_is_the_ellipse_it_names_with_a_knot_at_each_quarter_turn_or_less() {
    use core::f64::consts::TAU;
    let centre = Point3::new(1e3, -2e3, 5e2);
    let axes = [Vector3::new(3., 0., 4.), Vector3::new(0., 2., 0.)];
    let (from, to) = (0.3, 0.3 + 0.8 * TAU);
    let arc = NurbsCurve::arc(centre, axes, from, to, false).expect("the arc is valid");
    let at = |theta: f64| centre + axes[0] * theta.cos() + axes[1] * theta.sin();
    let bound = rounding::of(rounding::size_of([centre + axes[0] + axes[1]]));
    // 0.8 of a turn is four pieces of at most a quarter turn.
    assert_eq!(
        arc.knots().knots(),
        [0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.]
    );
    for k in 0..=4 {
        let theta = from + (to - from) * f64::from(k) / 4.;
        let p = arc.point(f64::from(k));
        assert!((p - at(theta)).length() <= bound, "{p:?} is not at {theta}");
    }
    for i in 0..=64 {
        let p = arc.point(4. * f64::from(i) / 64.);
        // The point's angle on the ellipse, from its coordinates along the two axes.
        let d = p - centre;
        let theta = (d.dot(axes[1]) / axes[1].length_squared())
            .atan2(d.dot(axes[0]) / axes[0].length_squared());
        assert!(
            (p - at(theta)).length() <= bound,
            "{p:?} is off the ellipse"
        );
    }
    let turn = NurbsCurve::arc(centre, axes, 0., TAU, true).expect("the turn is valid");
    assert!(turn.knots().is_closed());
}

/// The difference of a closed polynomial curve and a rational arc in pieces is their difference at
/// every pair of parameters, with their derivatives, and keeps each curve's creases.
#[test]
fn the_difference_of_two_curves_is_their_difference_at_each_pair_of_parameters() {
    let a = closed_curve();
    let b = NurbsCurve::arc(
        Point3::new(0.5, -1., 2.),
        [Vector3::new(2., 0., 1.), Vector3::new(0., 3., 0.)],
        0.2,
        4.,
        false,
    )
    .expect("the arc is valid");
    let d = NurbsSurface::difference(&a, &b).expect("both curves are valid");
    assert_eq!(d.u_knots(), a.knots());
    assert_eq!(d.v_knots(), b.knots());
    assert_eq!(d.v_knots().creases(), [1., 2.]);
    assert!(d.is_rational());
    let size = rounding::size_of(a.control_points().chain(b.control_points()));
    let ((u0, u1), (v0, v1)) = (a.domain(), b.domain());
    for i in 0..=12 {
        for j in 0..=12 {
            let (u, v) = (
                u0 + (u1 - u0) * f64::from(i) / 12.,
                v0 + (v1 - v0) * f64::from(j) / 12.,
            );
            let [pa, da] = a.derivatives::<2>(u);
            let [pb, db] = b.derivatives::<2>(v);
            let (p, [du, dv]) = d.point_and_derivatives(Point2::new(u, v));
            let near = |got: Vector3, expected: Vector3| {
                (got - expected).length() <= rounding::of(size.max(expected.length()))
            };
            assert!(near(p, pa - pb), "{p:?} at {u}, {v}");
            assert!(near(du, da), "{du:?} at {u}, {v}");
            assert!(near(dv, -db), "{dv:?} at {u}, {v}");
        }
    }
}

#[test]
fn pivot_boxes_hold_the_pairs_half_a_turn_apart_and_equally_far_from_the_axis() {
    // The line along x from 1 to 3 and the line x = -2 from y = -1 to 1 are half a turn apart
    // about the z axis only at (2, 0, 0) and (-2, 0, 0), halfway along each. Equally far from the
    // axis, the second's ends at radius √5 meet the first at `(√5 - 1) / 2` along it.
    let radial = NurbsCurve::bezier(vec![Point3::new(1., 0., 0.), Point3::new(3., 0., 0.)])
        .expect("a segment");
    let upright = NurbsCurve::bezier(vec![Point3::new(-2., -1., 0.), Point3::new(-2., 1., 0.)])
        .expect("a segment");
    let axis = (Point3::ZERO, Vector3::Z);
    let (lo, hi) = (Point2::ZERO, Point2::ONE);
    let opposite = pivot_boxes(&radial, &upright, axis, PivotEquations::Opposite, lo, hi);
    assert_eq!(opposite.single.len(), 1, "{opposite:?}");
    let at = opposite.single[0].0;
    assert!(
        (at - Point2::splat(0.5)).abs().max_element() <= rounding::over(8, 1.),
        "{at}"
    );
    assert!(opposite.unresolved.is_empty() && opposite.wide.is_empty() && !opposite.crowded);
    let touch = pivot_boxes(&radial, &upright, axis, PivotEquations::Touch, lo, hi);
    let along = (5f64.sqrt() - 1.) / 2.;
    for side in [2, 3] {
        assert!(
            touch.sides[side]
                .iter()
                .any(|&(a, b)| a <= along && along <= b),
            "{side}: {touch:?}"
        );
    }
    // Along the first's ends, at radii 1 and 3, the second, from √4 to √5, has no pair.
    assert!(
        touch.sides[0].is_empty() && touch.sides[1].is_empty(),
        "{touch:?}"
    );
}

#[test]
fn pivot_boxes_of_a_curve_against_itself_leave_out_the_pairs_of_one_parameter_twice() {
    // The circle of radius 2 about (3, 0, 0) against itself about the z axis: the pairs equally
    // far are the pairs of one point twice and each point with its mirror in the x axis, and the
    // angle between those is stationary only at the tangent points from the origin, `s` and `t`
    // either way round. Divided by `s - t`, the pairs of one point twice are not solutions.
    let circle = NurbsCurve::arc(
        Point3::new(3., 0., 0.),
        [Vector3::X * 2., Vector3::Y * 2.],
        0.,
        std::f64::consts::TAU,
        true,
    )
    .expect("a circle");
    let axis = (Point3::ZERO, Vector3::Z);
    let (lo, hi) = (Point2::ZERO, Point2::splat(4.));
    let found = pivot_boxes(&circle, &circle, axis, PivotEquations::Touch, lo, hi);
    assert!(!found.crowded && found.held.is_empty(), "{found:?}");
    let off = found
        .single
        .iter()
        .map(|&(at, _)| at)
        .filter(|at| (at.x - at.y).abs() > rounding::over(8, 4.))
        .collect::<Vec<_>>();
    assert_eq!(off.len(), 2, "{found:?}");
    // A point and its mirror are at parameters summing to 4.
    assert!(
        off.iter()
            .all(|at| (at.x + at.y - 4.).abs() <= rounding::over(8, 4.)),
        "{off:?}"
    );
}
