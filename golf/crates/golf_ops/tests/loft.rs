/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The lofts and sweeps part of the contract in CONTRACT.md.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;

use golf_core::geometry::Isometry;
use golf_core::geometry::Surface;
use golf_core::mesh::Tolerance;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;
use golf_spaces::rounding;
use golf_surfacing::PathSegment;

/// The mesh of each owner of `part`, where each is whole, joined in the order of the owners; else
/// the first error.
fn whole_mesh(
    part: &Part,
    tolerance: &Tolerance,
) -> Result<golf_core::mesh::PartMesh, golf_core::mesh::MeshError> {
    let owners = part.owners().map(|owner| {
        let meshed =
            golf_core::mesh::mesh(part, owner, tolerance, golf_core::mesh::UvSource::Pcurve)?;
        meshed.whole()?;
        Ok(meshed)
    });
    golf_core::mesh::join_owners(owners, tolerance)
}

/// How near a result's volume, integrated over its faces, must be to the true volume, relative to
/// it.
const VOLUME: f64 = 1e-9;

fn region(sketch: &Sketch) -> Region {
    regions(&wires(sketch, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region")
}

fn circle(radius: f64) -> Region {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.circle(Point2::ZERO, radius);
    region(&sketch)
}

/// A rectangle centred on the origin.
fn rectangle(x: f64, y: f64) -> Region {
    let c = [(-x, -y), (x, -y), (x, y), (-x, y)].map(|(a, b)| Point2::new(a / 2., b / 2.));
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&c);
    region(&sketch)
}

fn at_height(z: f64) -> Isometry<3> {
    Isometry3::translation(0., 0., z)
}

fn check(part: &Part, volume: f64, faces: usize, edges: usize) {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let mass = part.mass_properties().expect("every face has a domain");
    assert!(
        (mass.volume - volume).abs() <= VOLUME * volume,
        "the volume is {}, not {volume}",
        mass.volume
    );
    assert_eq!((part.faces().count(), part.edges().count()), (faces, edges));
    let mesh = whole_mesh(part, &Tolerance::new(0.05, 0.3)).expect("the part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

#[test]
fn a_circle_lofted_to_a_square_is_ruled_between_matched_pieces() {
    let (c, s) = (circle(4.), rectangle(6., 6.));
    let (part, _) = golf_ops::loft(
        &[(&c, at_height(0.)), (&s, at_height(10.))],
        golf_ops::LoftMatching::Length,
    )
    .expect("the sections loft");
    // Ruled with points matched by share of length from aligned starts: the volume is a third of
    // the height times the two areas and their mixed area.
    let quarter = core::f64::consts::FRAC_PI_4;
    let a = 2. * PI;
    let mixed = 2.
        * (96. / a * quarter.sin()
            + 12. * quarter.sin()
            + 192. * PI * (quarter.sin() / (a * a) - quarter.cos() / (8. * a)));
    check(&part, 10. * (16. * PI + 36. + mixed) / 3., 7, 15);
}

#[test]
fn two_squares_loft_into_a_box() {
    let s = rectangle(4., 6.);
    let (part, _) = golf_ops::loft(
        &[(&s, at_height(0.)), (&s, at_height(5.))],
        golf_ops::LoftMatching::Length,
    )
    .expect("the sections loft");
    check(&part, 120., 6, 12);
}

#[test]
fn three_circles_loft_along_the_quadratic_through_their_radii() {
    let (wide, narrow) = (circle(4.), circle(3.));
    let (part, _) = golf_ops::loft(
        &[
            (&wide, at_height(0.)),
            (&narrow, at_height(5.)),
            (&wide, at_height(10.)),
        ],
        golf_ops::LoftMatching::Length,
    )
    .expect("the sections loft");
    // The radius is 4 - 0.4 z + 0.04 z².
    check(&part, 112. * PI, 3, 2);
}

#[test]
fn three_circles_lofted_ruled_are_two_frustums_meeting_at_the_middle_circle() {
    let (wide, narrow) = (circle(4.), circle(3.));
    let (part, _) = golf_ops::loft_with(
        &[
            (&wide, at_height(0.)),
            (&narrow, at_height(5.)),
            (&wide, at_height(10.)),
        ],
        golf_ops::LoftMatching::Length,
        golf_surfacing::LoftPath::Ruled,
    )
    .expect("the sections loft");
    // Two frustums of height 5 between radii 4 and 3: 5 π (16 + 12 + 9) / 3 each.
    check(&part, 2. * 5. * PI * 37. / 3., 4, 3);
}

/// The lines round `corners`, each over its whole length, as a skin's section.
fn lines_round(
    corners: &[Point3],
) -> Vec<(
    golf_core::geometry::SpaceCurve,
    (golf_core::geometry::Umm, golf_core::geometry::Umm),
)> {
    let n = corners.len();
    (0..n)
        .map(|k| {
            let (line, isometry) =
                golf_core::geometry::Line::between(&corners[k], &corners[(k + 1) % n])
                    .expect("a line");
            let length = line.length();
            let curve = golf_core::geometry::SpaceCurve::free(
                golf_core::geometry::Curve::Line(line),
                golf_spaces::Rigid::new(isometry).expect("a rigid motion"),
            );
            (
                curve,
                (
                    golf_core::geometry::Umm(0.),
                    golf_core::geometry::Umm(length),
                ),
            )
        })
        .collect()
}

/// A skin's sections, each a run of curves in space with the ranges of their `u`.
type Section = Vec<(
    golf_core::geometry::SpaceCurve,
    (golf_core::geometry::Umm, golf_core::geometry::Umm),
)>;

/// The NURBS curve through `points` with `knots`, of `degree`, over its whole range.
fn nurbs(degree: usize, points: &[Point3], knots: Vec<f64>) -> Section {
    let curve = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(knots, degree, false).expect("clamped knots"),
        points.to_vec(),
        None,
    )
    .expect("a curve");
    let curve = golf_core::geometry::NurbsCurve::new(curve).expect("a NURBS curve");
    let span = curve.span();
    vec![(
        golf_core::geometry::SpaceCurve::free(
            golf_core::geometry::Curve::Nurbs(curve),
            golf_spaces::Rigid::IDENTITY,
        ),
        (golf_core::geometry::Umm(0.), golf_core::geometry::Umm(span)),
    )]
}

/// `∫∫ z (S_u × S_v)_z` over the bilinear patch through `a`, `b`, `c`, `d` at the corners `(0, 0)`,
/// `(1, 0)`, `(1, 1)`, `(0, 1)`: its share of the volume its solid bounds, by the divergence
/// theorem. The integrand has degree two each way, so Gauss's rule of two points is exact.
fn bilinear_flux([a, b, c, d]: [Point3; 4]) -> f64 {
    let at = |u: f64, v: f64| {
        let p = a * ((1. - u) * (1. - v)) + b * (u * (1. - v)) + c * (u * v) + d * ((1. - u) * v);
        let su = (b - a) * (1. - v) + (c - d) * v;
        let sv = (d - a) * (1. - u) + (c - b) * u;
        p.z * su.cross(sv).z
    };
    let g = 0.5 / 3f64.sqrt();
    [0.5 - g, 0.5 + g]
        .iter()
        .flat_map(|&u| [0.5 - g, 0.5 + g].map(|v| at(u, v)))
        .sum::<f64>()
        / 4.
}

/// The volume of the ruled skin from the quadrilateral `bottom` to `top`, both anticlockwise seen
/// from above: every face is a bilinear patch.
fn ruled_volume(bottom: [Point3; 4], top: [Point3; 4]) -> f64 {
    let sides = (0..4).map(|k| {
        let next = (k + 1) % 4;
        bilinear_flux([bottom[k], bottom[next], top[next], top[k]])
    });
    sides.sum::<f64>()
        + bilinear_flux([bottom[0], bottom[3], bottom[2], bottom[1]])
        + bilinear_flux(top)
}

#[test]
fn a_twisted_section_leaning_far_from_the_one_before_runs_the_same_way_round() {
    // From the unit square at z = 0 to a skew quadrilateral half its size, 3 along x and 2 up, its
    // far corner 2 higher: its turning points against the way from the square to it, though it
    // runs round anticlockwise in plan as the square does. Taken the other way round, its sides
    // would cross.
    let bottom = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(x, y)| Point3::new(x, y, 0.));
    let top = [(0., 0., 0.), (0.5, 0., 0.), (0.5, 0.5, 2.), (0., 0.5, 0.)]
        .map(|(x, y, z)| Point3::new(3. + x, y, 2. + z));
    let (part, _) = golf_ops::skin(
        &[lines_round(&bottom), lines_round(&top)],
        golf_ops::LoftMatching::Curves,
        golf_surfacing::LoftPath::Ruled,
        true,
    )
    .expect("the sections skin");
    check(&part, ruled_volume(bottom, top), 6, 12);
}

#[test]
fn a_leaning_skin_s_twisted_cap_faces_out_of_it() {
    // From the unit square at z = 0 to a skew quadrilateral half its size, 1 along x and 2 up, its
    // far corner 1 higher than the rest. Every face is a bilinear patch, so the volume is exact.
    let bottom = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(x, y)| Point3::new(x, y, 0.));
    let top = [(0., 0., 0.), (0.5, 0., 0.), (0.5, 0.5, 1.), (0., 0.5, 0.)]
        .map(|(x, y, z)| Point3::new(1. + x, y, 2. + z));
    let (part, _) = golf_ops::skin(
        &[lines_round(&bottom), lines_round(&top)],
        golf_ops::LoftMatching::Curves,
        golf_surfacing::LoftPath::Ruled,
        true,
    )
    .expect("the sections skin");
    check(&part, ruled_volume(bottom, top), 6, 12);
}

#[test]
fn a_skin_from_a_closed_spline_to_a_triangle_has_corners_at_the_spline_s_quarters() {
    // A closed quadratic spline rising and falling round the z axis, and a triangle above it,
    // matched by length: the spline's cap is the Coons patch whose corners are where its quarters
    // by parameter start, however the triangle's corners cut it.
    let p = |x, y, z| Point3::new(x, y, z);
    let spline = [
        p(1., 0., 0.),
        p(0.5, 0.5, 0.3),
        p(0., 1., 0.),
        p(-0.5, 0.5, -0.3),
        p(-1., 0., 0.),
        p(-0.5, -0.5, 0.3),
        p(0., -1., 0.),
        p(0.5, -0.5, -0.3),
        p(1., 0., 0.),
    ];
    // Each quarter projects to a straight side of a diamond, so its Coons cap has a constant
    // positive projected normal, including at the four sharp joins.
    let knots = vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.];
    let ring = nurbs(2, &spline, knots.clone());
    let triangle = lines_round(&[p(1., 0., 3.), p(-0.5, 0.8, 3.), p(-0.5, -0.8, 3.)]);
    let (part, _) = golf_ops::skin(
        &[ring, triangle],
        golf_ops::LoftMatching::Length,
        golf_surfacing::LoftPath::Ruled,
        true,
    )
    .expect("the sections skin");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let curve = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(knots, 2, false).expect("clamped knots"),
        spline.to_vec(),
        None,
    )
    .expect("a curve");
    let quarters = [0., 0.25, 0.5, 0.75].map(|t| curve.point(t));
    let (_, cap) = part
        .faces()
        .find(|(_, f)| matches!(*f.surface_local().as_geometry(), Surface::Nurbs(_)))
        .expect("a NURBS cap");
    let Surface::Nurbs(n) = cap.surface_local().geometry.as_ref() else {
        unreachable!("found as a NURBS surface");
    };
    for (u, v) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
        let corner = n.spline().point(Point2::new(u, v));
        let nearest = quarters
            .iter()
            .map(|q| (*q - corner).length())
            .fold(f64::INFINITY, f64::min);
        assert!(nearest <= rounding::of(3.), "{corner:?}");
    }
}

#[test]
fn a_cap_across_curves_whose_ends_miss_by_less_than_the_tolerance_is_their_exact_lune() {
    // A line along x and a cubic back over it, out of a plane with it, its end 1e-8 from the
    // line's start; the solid between the cap and its copy 3 higher has 6/5 times 3 as its volume,
    // the area under the cubic in plan times the rise, to the gap.
    let lune = |z: f64, gap: f64| {
        let p = |x, y, dz| Point3::new(x, y, z + dz);
        let mut run = lines_round(&[p(-1., 0., 0.), p(1., 0., 0.)])[..1].to_vec();
        run.extend(nurbs(
            3,
            &[
                p(1., 0., 0.),
                p(1., 1., 0.5),
                p(-1., 1., -0.5),
                p(-1., gap, 0.),
            ],
            vec![0., 0., 0., 0., 1., 1., 1., 1.],
        ));
        run
    };
    let (part, _) = golf_ops::skin(
        &[lune(0., 1e-8), lune(3., 1e-8)],
        golf_ops::LoftMatching::Curves,
        golf_surfacing::LoftPath::Ruled,
        true,
    )
    .expect("the sections skin");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let mass = part.mass_properties().expect("every face has a domain");
    assert!(
        (mass.volume - 3.6).abs() <= mass.volume_error + 3. * 2e-8,
        "{} (error {})",
        mass.volume,
        mass.volume_error
    );
}

/// `curve`, placed by `at`, over the whole of its `u`.
fn whole(
    curve: golf_core::geometry::Curve,
    at: Point3,
) -> (
    golf_core::geometry::SpaceCurve,
    (golf_core::geometry::Umm, golf_core::geometry::Umm),
) {
    let span = curve.span();
    let place = golf_spaces::Rigid::new(Isometry3::from_translation(at)).expect("a translation");
    (
        golf_core::geometry::SpaceCurve::free(curve, place),
        (golf_core::geometry::Umm(0.), golf_core::geometry::Umm(span)),
    )
}

#[test]
fn curved_caps_take_arcs_of_ellipses_and_polylines_exactly() {
    // Half the ellipse of radii 1 and 1/2 in z = 0, back along a polyline over the x axis that rises
    // to 1 in the middle: the cap and its copy 2 higher bound twice the half ellipse's area, π / 4.
    let section = |z: f64| {
        let half = golf_core::geometry::Ellipse::new(1., 0.5, 0., std::f64::consts::PI * 0.75)
            .expect("an ellipse");
        let back = golf_core::geometry::Polyline::new(vec![
            Vector3::new(-1., 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
        ])
        .expect("a polyline");
        let at = Point3::new(0., 0., z);
        vec![
            whole(golf_core::geometry::Curve::Ellipse(half), at),
            whole(golf_core::geometry::Curve::Polyline(back), at),
        ]
    };
    let (part, _) = golf_ops::skin(
        &[section(0.), section(2.)],
        golf_ops::LoftMatching::Curves,
        golf_surfacing::LoftPath::Ruled,
        true,
    )
    .expect("the sections skin");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let mass = part.mass_properties().expect("every face has a domain");
    let want = std::f64::consts::FRAC_PI_2;
    assert!(
        (mass.volume - want).abs() <= mass.volume_error.max(VOLUME * want),
        "{} (error {})",
        mass.volume,
        mass.volume_error
    );
}

#[test]
fn a_skin_through_annuli_is_a_tube_with_holed_caps() {
    // Two circles about the z axis in each of three planes, the inner ones holes: the solid is the
    // outer frustums less the inner, each frustum h π (R² + R r + r²) / 3.
    let annulus = |outer: f64, inner: f64, z: f64| {
        let at = Point3::new(0., 0., z);
        let circle = |r: f64| {
            golf_core::geometry::Curve::Circle(
                golf_core::geometry::Circle::full(r).expect("a circle"),
            )
        };
        vec![whole(circle(outer), at), whole(circle(inner), at)]
    };
    let (part, _) = golf_ops::skin(
        &[
            annulus(5., 2., 0.),
            annulus(8., 4., 5.),
            annulus(3., 1., 10.),
        ],
        golf_ops::LoftMatching::Curves,
        golf_surfacing::LoftPath::Ruled,
        true,
    )
    .expect("the sections skin");
    let frustum = |a: f64, b: f64| 5. * PI * (a * a + a * b + b * b) / 3.;
    let volume = frustum(5., 8.) + frustum(8., 3.) - frustum(2., 4.) - frustum(4., 1.);
    check(&part, volume, 6, 6);
}

#[test]
fn a_skin_from_an_open_run_to_a_closed_loop_is_a_sheet() {
    // A line and a circle above it: the sheet between them, ruled from each point of the line to
    // the circle's point at the same share of its length, with the circle's one vertex at both of
    // its ends.
    let line = lines_round(&[Point3::ZERO, Point3::new(2., 0., 0.)])[..1].to_vec();
    let circle = vec![whole(
        golf_core::geometry::Curve::Circle(
            golf_core::geometry::Circle::full(2.).expect("a circle"),
        ),
        Point3::new(0., 0., 2.),
    )];
    let sections = [line, circle];
    let (part, _) = golf_ops::skin(
        &sections,
        golf_ops::LoftMatching::Length,
        golf_surfacing::LoftPath::Ruled,
        false,
    )
    .expect("the sections skin");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!((part.sheets().count(), part.faces().count()), (1, 1));
    assert!(matches!(
        golf_ops::skin(
            &sections,
            golf_ops::LoftMatching::Length,
            golf_surfacing::LoftPath::Ruled,
            true,
        ),
        Err(golf_ops::OpError::Invalid(_))
    ));
}

#[test]
fn a_skin_through_skew_quadrilaterals_is_capped_by_their_coons_patches() {
    // The patch z = x y over the unit square and its copy 2 higher bound a volume of 2.
    let quad = |z: f64| {
        lines_round(&[
            Point3::new(0., 0., z),
            Point3::new(1., 0., z),
            Point3::new(1., 1., z + 1.),
            Point3::new(0., 1., z),
        ])
    };
    let (part, _) = golf_ops::skin(
        &[quad(0.), quad(2.)],
        golf_ops::LoftMatching::Curves,
        golf_surfacing::LoftPath::Ruled,
        true,
    )
    .expect("the sections skin");
    check(&part, 2., 6, 12);
    let caps = part
        .faces()
        .filter(|(_, f)| matches!(*f.surface_local().as_geometry(), Surface::Nurbs(_)))
        .count();
    assert_eq!(caps, 2);
    // A quadrilateral with a reflex corner in its own plane is capped by a plane; one out of a
    // plane with a reflex corner in plan has a Coons patch that folds.
    let reflex = |z: f64| {
        lines_round(&[
            Point3::new(0., 0., z),
            Point3::new(4., 0., z),
            Point3::new(1., 1., z + 1.),
            Point3::new(0., 4., z),
        ])
    };
    assert!(matches!(
        golf_ops::skin(
            &[reflex(0.), reflex(2.)],
            golf_ops::LoftMatching::Curves,
            golf_surfacing::LoftPath::Ruled,
            true,
        ),
        Err(golf_ops::OpError::Surfacing(
            golf_surfacing::SurfacingError::Unsupported(_)
        ))
    ));
}

/// A profile on the plane through `at` across `along`.
fn across(at: Point3, along: Vector3) -> Isometry<3> {
    let along = along.try_normalize().expect("the path has a direction");
    let turn = Rotation3::from_rotation_arc(Vector3::Z, along);
    Isometry3::from_parts(at, turn)
}

#[test]
fn a_circle_swept_round_a_quarter_arc_is_a_quarter_torus() {
    let path = [PathSegment::Arc {
        centre: Point3::ZERO,
        axis: Vector3::Z,
        from: Point3::new(20., 0., 0.),
        angle: FRAC_PI_2,
    }];
    let (part, _) = golf_ops::sweep(
        &circle(2.),
        &across(Point3::new(20., 0., 0.), Vector3::Y),
        &path,
    )
    .expect("the circle sweeps");
    check(&part, PI * 4. * 10. * PI, 3, 2);
}

#[test]
fn a_square_swept_along_lines_and_an_arc_is_its_area_times_the_path() {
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
    let (part, _) = golf_ops::sweep(&rectangle(2., 2.), &across(Point3::ZERO, Vector3::X), &path)
        .expect("the square sweeps");
    // The arc's part by Pappus: the square's centre runs round it.
    check(&part, 4. * (14. + 2.5 * PI), 10, 24);
}

#[test]
fn a_path_starting_within_the_tolerance_of_the_profiles_plane_starts_on_it() {
    // Under the base tolerance off the plane, but far over rounding.
    let off = golf_core::part::BASE_TOLERANCE / 2.;
    let path = [PathSegment::Line {
        from: Point3::new(0., 0., off),
        to: Point3::new(0., 0., 10. + off),
    }];
    let (part, _) = golf_ops::sweep(&rectangle(2., 2.), &Isometry3::IDENTITY, &path)
        .expect("the path starts on the plane");
    check(&part, 40., 6, 12);
}

/// How much a loft's volume may change when its second section turns one degree further, relative
/// to the volume: well past rounding, and far below the 14% jump a section matched the wrong way
/// round gives at a quarter turn.
const PER_DEGREE: f64 = 0.02;

#[test]
fn a_rectangle_lofted_to_a_copy_turned_on_a_bend_is_valid_at_every_angle() {
    let volume = |degrees: f64| {
        let a = degrees.to_radians();
        // The copy turned about the line along y through (10, 0, 0).
        let turned = Isometry3::translation(10., 0., 0.)
            * Isometry3::rotation(Vector3::Y * a)
            * Isometry3::translation(-10., 0., 0.);
        let section = rectangle(4., 6.);
        let (part, _) = golf_ops::loft(
            &[(&section, Isometry3::IDENTITY), (&section, turned)],
            golf_ops::LoftMatching::Length,
        )
        .unwrap_or_else(|e| panic!("{degrees}°: {e}"));
        assert_eq!(part.validate(), Vec::<Issue>::new(), "{degrees}°");
        let mesh = whole_mesh(&part, &Tolerance::new(0.05, 0.3))
            .unwrap_or_else(|e| panic!("{degrees}°: {e}"));
        assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new(), "{degrees}°");
        part.mass_properties()
            .expect("every face has a domain")
            .volume
    };
    for degrees in [45., 135., 150.] {
        volume(degrees);
    }
    let near = [89., 90., 91.].map(volume);
    for pair in near.windows(2) {
        assert!(
            (pair[1] - pair[0]).abs() <= PER_DEGREE * pair[0],
            "{near:?}"
        );
    }
}

#[test]
fn lofts_that_are_planes_cylinders_or_cones_become_them() {
    let kinds = |part: &Part| {
        let mut k = part
            .faces()
            .map(|(_, f)| match *f.surface_local().as_geometry() {
                Surface::Plane(_) => "Plane",
                Surface::Cylinder(_) => "Cylinder",
                Surface::Cone(_) => "Cone",
                _ => "other",
            })
            .collect::<Vec<_>>();
        k.sort();
        k
    };
    let loft = |a: &Region, b: &Region| {
        golf_ops::loft(
            &[(a, Isometry3::IDENTITY), (b, at_height(5.))],
            golf_ops::LoftMatching::Length,
        )
        .expect("the sections loft")
        .0
    };
    let boxed = loft(&rectangle(4., 4.), &rectangle(4., 4.));
    check(&boxed, 80., 6, 12);
    assert_eq!(kinds(&boxed), vec!["Plane"; 6]);
    let tube = loft(&circle(2.), &circle(2.));
    check(&tube, 20. * PI, 3, 2);
    assert_eq!(kinds(&tube), vec!["Cylinder", "Plane", "Plane"]);
    // A circle lofted to a copy turned about its centre keeps one side face, however little it
    // is turned.
    for turn in [1e-8, 2e-8, 4e-8, 0.5] {
        let turned = golf_ops::loft(
            &[
                (&circle(2.), Isometry3::IDENTITY),
                (
                    &circle(2.),
                    at_height(5.) * Isometry3::rotation(Vector3::Z * turn),
                ),
            ],
            golf_ops::LoftMatching::Length,
        )
        .unwrap_or_else(|e| panic!("turned {turn}: {e}"))
        .0;
        check(&turned, 20. * PI, 3, 2);
        assert_eq!(
            kinds(&turned),
            vec!["Cylinder", "Plane", "Plane"],
            "turned {turn}"
        );
    }
    // A frustum: 5π/3 (r² + r R + R²).
    let frustum = loft(&circle(2.), &circle(1.));
    check(&frustum, 5. * PI / 3. * 7., 3, 2);
    assert_eq!(kinds(&frustum), vec!["Cone", "Plane", "Plane"]);
}

/// A slot `width` wide along y, the centres of its round ends 25 apart: two lines and two arcs.
fn slot(width: f64) -> Region {
    let r = width / 2.;
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.segment(Point2::new(r, -12.5), Point2::new(r, 12.5));
    sketch
        .arc(Point2::new(0., 12.5), Point2::new(r, 12.5), PI)
        .expect("the arc is valid");
    sketch.segment(Point2::new(-r, 12.5), Point2::new(-r, -12.5));
    sketch
        .arc(Point2::new(0., -12.5), Point2::new(-r, -12.5), PI)
        .expect("the arc is valid");
    region(&sketch)
}

#[test]
fn lofts_matched_curve_to_curve_rule_lines_to_lines_and_arcs_to_arcs() {
    // A slot lofted 6 up to one 12 narrower. Matched curve to curve, its sides are two planes and
    // two half cones; ruled between parallel planes, its volume is the prismatoid's.
    let loft = golf_ops::loft(
        &[
            (&slot(34.225), Isometry3::IDENTITY),
            (&slot(22.225), at_height(6.)),
        ],
        golf_ops::LoftMatching::Curves,
    )
    .expect("the slots loft")
    .0;
    let area = |w: f64| 25. * w + PI * w * w / 4.;
    check(
        &loft,
        area(34.225) + area(22.225) + 4. * area(28.225),
        6,
        12,
    );
    let mut kinds = loft
        .faces()
        .map(|(_, f)| match *f.surface_local().as_geometry() {
            Surface::Plane(_) => "Plane",
            Surface::Cone(_) => "Cone",
            _ => "other",
        })
        .collect::<Vec<_>>();
    kinds.sort();
    assert_eq!(kinds, ["Cone", "Cone", "Plane", "Plane", "Plane", "Plane"]);
    // A slot and a circle have different numbers of curves.
    assert_eq!(
        golf_ops::loft(
            &[
                (&slot(10.), Isometry3::IDENTITY),
                (&circle(5.), at_height(6.))
            ],
            golf_ops::LoftMatching::Curves,
        )
        .map(|_| ()),
        Err(golf_ops::OpError::Surfacing(
            golf_surfacing::SurfacingError::Invalid(
                golf_surfacing::InvalidInput::SectionCurveCounts
            )
        ))
    );
}

/// A square of side 6 about the origin with a round hole of `radius` at its centre.
fn holed_square(radius: f64) -> Region {
    let mut holed = Sketch::new(SketchSurface::XY);
    holed.polygon(&[(-3., -3.), (3., -3.), (3., 3.), (-3., 3.)].map(|(x, y)| Point2::new(x, y)));
    holed.circle(Point2::ZERO, radius);
    regions(&wires(&holed, 1e-9).expect("the curves are valid"))
        .into_iter()
        .find(|r| !r.holes.is_empty())
        .expect("the square holds the circle")
}

#[test]
fn regions_with_holes_loft_hole_to_hole() {
    // The square's sides are ruled to the same square, and the hole widens from radius 1 to 2: the
    // box less the frustum h π (R² + R r + r²) / 3.
    let (low, high) = (holed_square(1.), holed_square(2.));
    let (part, _) = golf_ops::loft(
        &[(&low, at_height(0.)), (&high, at_height(5.))],
        golf_ops::LoftMatching::Length,
    )
    .expect("the sections loft");
    // Four planes, the cone and two caps; the square's twelve edges and the hole's two circles.
    check(&part, 36. * 5. - 5. * PI * (1. + 2. + 4.) / 3., 7, 14);
    let planes = part
        .faces()
        .filter(|(_, f)| matches!(*f.surface_local().as_geometry(), Surface::Plane(_)))
        .count();
    assert_eq!(planes, 6, "the four sides and two caps are planes");
    let plain = rectangle(6., 6.);
    assert!(matches!(
        golf_ops::loft(
            &[(&low, at_height(0.)), (&plain, at_height(5.))],
            golf_ops::LoftMatching::Length
        ),
        Err(golf_ops::OpError::Invalid(_))
    ));
}

/// A square of side 12 about the origin with round holes, each `(x, y, radius)`, drawn in order.
fn square_with_holes(holes: &[(f64, f64, f64)]) -> Region {
    let mut holed = Sketch::new(SketchSurface::XY);
    holed.polygon(&[(-6., -6.), (6., -6.), (6., 6.), (-6., 6.)].map(|(x, y)| Point2::new(x, y)));
    for &(x, y, r) in holes {
        holed.circle(Point2::new(x, y), r);
    }
    regions(&wires(&holed, 1e-9).expect("the curves are valid"))
        .into_iter()
        .find(|r| !r.holes.is_empty())
        .expect("the square holds the circles")
}

#[test]
fn holes_loft_to_the_holes_where_they_lie_in_any_order() {
    let low = square_with_holes(&[(-3., 0., 1.), (3., 0., 2.)]);
    let high = square_with_holes(&[(3., 0., 2.), (-3., 0., 1.)]);
    let radius = |r: &Region| match r.holes[0].curves[0].pcurve.curve() {
        golf_core::geometry::Curve::Circle(c) => c.radius(),
        _ => panic!("the holes are circles"),
    };
    assert_ne!(
        radius(&low),
        radius(&high),
        "the holes are listed in other orders"
    );
    let (part, _) = golf_ops::loft(
        &[(&low, at_height(0.)), (&high, at_height(5.))],
        golf_ops::LoftMatching::Length,
    )
    .expect("the sections loft");
    // Four planes, two cylinders and two caps; the square's twelve edges and the holes' four
    // circles.
    check(&part, (144. - PI * (1. + 4.)) * 5., 8, 16);
}

#[test]
fn holes_as_near_two_holes_of_the_next_section_are_invalid() {
    let low = square_with_holes(&[(-3., 0., 1.), (3., 0., 1.)]);
    let high = square_with_holes(&[(0., -3., 1.), (0., 3., 1.)]);
    assert!(matches!(
        golf_ops::loft(
            &[(&low, at_height(0.)), (&high, at_height(5.))],
            golf_ops::LoftMatching::Length
        ),
        Err(golf_ops::OpError::Invalid(_))
    ));
}

#[test]
fn sweeps_off_their_path_or_round_a_corner_are_unsupported() {
    let square = rectangle(2., 2.);
    // A path along the profile's own plane.
    let along = [PathSegment::Line {
        from: Point3::ZERO,
        to: Point3::new(10., 0., 0.),
    }];
    assert_eq!(
        golf_ops::sweep(&square, &Isometry3::IDENTITY, &along).map(|_| ()),
        Err(golf_ops::OpError::Unsupported(
            "a profile not across its path"
        ))
    );
    // Up, then along x.
    let corner = [
        PathSegment::Line {
            from: Point3::ZERO,
            to: Point3::new(0., 0., 10.),
        },
        PathSegment::Line {
            from: Point3::new(0., 0., 10.),
            to: Point3::new(10., 0., 10.),
        },
    ];
    assert_eq!(
        golf_ops::sweep(&square, &Isometry3::IDENTITY, &corner).map(|_| ()),
        Err(golf_ops::OpError::Surfacing(
            golf_surfacing::SurfacingError::Unsupported(
                golf_surfacing::UnsupportedInput::PathCorner
            )
        ))
    );
}
