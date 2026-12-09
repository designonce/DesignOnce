/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The faces on trimmed surfaces in CONTRACT.md's "Faces on surfaces" section: `face_on_surface` and
//! `face_on_domain`.

use core::f64::consts::FRAC_1_SQRT_2;
use core::f64::consts::PI;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::DomainError;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::NurbsSurface;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::Torus;
use golf_core::geometry::Umm;
use golf_core::part::Issue;
use golf_core::part::OperationRecord;
use golf_core::part::Part;
use golf_ops::OpError;
use golf_ops::face_on_domain;
use golf_ops::face_on_surface;
use golf_spaces::Isometry2;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::ToleranceError;
use golf_spaces::Vector2;
use golf_spaces::rounding;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

const TOLERANCE: f64 = golf_core::part::BASE_TOLERANCE;
/// How near a face's integrated area must be to its closed form, relative to it.
const AREA: f64 = 1e-9;

fn plane() -> Placed<Surface> {
    Placed::new(Surface::Plane(Plane), Rigid::IDENTITY)
}

fn cylinder(radius: f64) -> Placed<Surface> {
    Placed::new(
        Surface::Cylinder(Cylinder::new(radius).expect("a positive radius")),
        Rigid::IDENTITY,
    )
}

/// A quarter of the cylinder of `radius` about z, from x round to y and from z = 0 to `height`,
/// as a rational NURBS.
fn quarter_cylinder(radius: f64, height: f64) -> Placed<Surface> {
    let u =
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false).expect("an arc");
    let v = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("a line");
    let points = [(radius, 0.), (radius, radius), (0., radius)]
        .into_iter()
        .flat_map(|(x, y)| [Point3::new(x, y, 0.), Point3::new(x, y, height)])
        .collect();
    let weights = [1., FRAC_1_SQRT_2, 1.]
        .into_iter()
        .flat_map(|w| [w, w])
        .collect();
    let nurbs =
        golf_core::nurbs::NurbsSurface::new(u, v, points, Some(weights)).expect("a valid net");
    let (surface, isometry) = NurbsSurface::standardised(nurbs).expect("the surface has size");
    Placed::new(
        Surface::Nurbs(Box::new(surface)),
        Rigid::new(isometry).expect("a finite placement"),
    )
}

/// The rectangle of parameters `surface` is defined over.
fn rectangle(surface: &Placed<Surface>) -> [f64; 4] {
    let [lo, hi] = surface
        .geometry
        .clamped_rectangle()
        .expect("a NURBS has a rectangle");
    [lo.0.x, lo.0.y, hi.0.x, hi.0.y]
}

fn line(from: (f64, f64), to: (f64, f64)) -> Arc<Pcurve> {
    let (line, placement) = Line::between(&Point2::new(from.0, from.1), &Point2::new(to.0, to.1))
        .expect("distinct ends");
    Arc::new(Pcurve::new(
        Curve::Line(line),
        Rigid::new(placement).expect("a finite placement"),
    ))
}

/// The lines through `corners` in order, back to the first.
fn polygon(corners: &[(f64, f64)]) -> Vec<Arc<Pcurve>> {
    corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&a, &b)| line(a, b))
        .collect()
}

/// The circle of `radius` about `centre`, anticlockwise.
fn circle(centre: (f64, f64), radius: f64) -> Arc<Pcurve> {
    Arc::new(Pcurve::new(
        Curve::Circle(Circle::full(radius).expect("a positive radius")),
        Rigid::new(Isometry2::from_translation(Point2::new(centre.0, centre.1)))
            .expect("a finite placement"),
    ))
}

/// Checks `part` holds one valid sheet of one face, of area `area`.
fn check(part: &Part, area: f64) {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(
        (
            part.bodies().count(),
            part.sheets().count(),
            part.faces().count()
        ),
        (0, 1, 1)
    );
    let (face, _) = part.faces().next().expect("one face");
    let measured = part.face(face).expect("the face").area().expect("a domain");
    assert!(
        (measured - area).abs() <= AREA * area,
        "{measured} is not {area}"
    );
}

#[test]
fn a_whole_patch_of_a_plane_is_a_sheet_of_its_rectangle() -> Result {
    const AREA_OF_PATCH: f64 = 6.;
    for same_sense in [true, false] {
        let (part, _) = face_on_domain(plane(), same_sense, [-1., 2., 2., 4.], TOLERANCE)?;
        check(&part, AREA_OF_PATCH);
        let (face, record) = part.faces().next().expect("one face");
        assert_eq!(record.same_sense, same_sense);
        assert_eq!(part.face(face)?.record().loops()[0].len(), 4);
    }
    Ok(())
}

#[test]
fn a_patch_of_a_cylinder_has_four_sides_or_two_circles_where_it_goes_all_the_way_round() -> Result {
    const RADIUS: f64 = 2.;
    const HEIGHT: f64 = 3.;
    let half = PI * RADIUS;
    let (part, _) = face_on_domain(cylinder(RADIUS), true, [0., 0., half, HEIGHT], TOLERANCE)?;
    check(&part, half * HEIGHT);
    assert_eq!(part.edges().count(), 4);
    let whole = 2. * half;
    let (part, _) = face_on_domain(cylinder(RADIUS), true, [0., 0., whole, HEIGHT], TOLERANCE)?;
    check(&part, whole * HEIGHT);
    let (_, face) = part.faces().next().expect("one face");
    let loops = face.loops().iter().map(Vec::len).collect::<Vec<_>>();
    assert_eq!(loops, [1, 1]);
    assert_eq!(part.edges().count(), 2);
    Ok(())
}

#[test]
fn a_whole_patch_of_a_nurbs_surface_has_the_surfaces_area() -> Result {
    const RADIUS: f64 = 2.;
    const HEIGHT: f64 = 3.;
    let surface = quarter_cylinder(RADIUS, HEIGHT);
    let domain = rectangle(&surface);
    let (part, _) = face_on_domain(surface, true, domain, TOLERANCE)?;
    check(&part, PI / 2. * RADIUS * HEIGHT);
    Ok(())
}

#[test]
fn a_sphere_patch_from_pole_to_pole_has_no_edge_at_either_pole() -> Result {
    const RADIUS: f64 = 1.5;
    let pole = PI / 2. * RADIUS;
    let (part, _) = face_on_domain(sphere(RADIUS), true, [0., -pole, pole, pole], TOLERANCE)?;
    // A quarter of the sphere: a lune a quarter turn wide.
    check(&part, PI * RADIUS * RADIUS);
    assert_eq!(part.edges().count(), 2);
    assert_eq!(part.vertices().count(), 2);
    Ok(())
}

#[test]
fn a_face_on_a_plane_can_have_a_hole() -> Result {
    const SIDE: f64 = 4.;
    const RADIUS: f64 = 1.;
    // Against the plane's normal an outer loop runs clockwise in its parameters, and a hole
    // anticlockwise.
    let outer = polygon(&[(0., 0.), (0., SIDE), (SIDE, SIDE), (SIDE, 0.)]);
    let hole = vec![circle((SIDE / 2., SIDE / 2.), RADIUS)];
    let (part, _) = face_on_surface(plane(), false, &[outer, hole], TOLERANCE)?;
    check(&part, SIDE * SIDE - PI * RADIUS * RADIUS);
    assert_eq!(part.edges().count(), 5);
    Ok(())
}

#[test]
fn a_loop_that_does_not_close_is_refused() {
    let open = vec![line((0., 0.), (1., 0.)), line((1., 0.), (1., 1.))];
    assert_eq!(
        face_on_surface(plane(), true, &[open], TOLERANCE).map(|_| ()),
        Err(OpError::Invalid("a loop of trim curves does not close"))
    );
    assert_eq!(
        face_on_surface(plane(), true, &[vec![]], TOLERANCE).map(|_| ()),
        Err(OpError::Invalid("a loop of a face has no trim curves"))
    );
}

#[test]
fn a_gap_in_a_loop_within_the_tolerance_closes_and_one_past_it_does_not() {
    const GAP: f64 = 0.5 * TOLERANCE;
    for o in [0., 1e6] {
        let loop_with = |gap: f64| {
            vec![
                line((o, o), (o + 1., o)),
                line((o + 1., o), (o + 1., o + 1.)),
                line((o + 1., o + 1.), (o, o + 1.)),
                line((o, o + 1.), (o, o + gap)),
            ]
        };
        assert_eq!(
            face_on_surface(plane(), true, &[loop_with(GAP)], TOLERANCE)
                .map(|(part, _)| (part.edges().count(), part.vertices().count())),
            Ok((4, 4))
        );
        assert_eq!(
            face_on_surface(plane(), true, &[loop_with(3. * GAP)], TOLERANCE).map(|_| ()),
            Err(OpError::Invalid("a loop of trim curves does not close"))
        );
    }
}

#[test]
fn a_trim_curve_off_its_surfaces_parameters_is_refused() {
    let off = Err(OpError::Invalid(
        "a trim curve leaves its surface's parameters",
    ));
    let surface = quarter_cylinder(2., 3.);
    let [u0, v0, u1, v1] = rectangle(&surface);
    assert_eq!(
        face_on_domain(surface.clone(), true, [u0, v0, u1 + 0.1, v1], TOLERANCE).map(|_| ()),
        off
    );
    let past = (u1 - u0) * 1e-3;
    let inside = polygon(&[(u0, v0), (u1, v0), (u1, v1), (u0, v1)]);
    assert_eq!(
        face_on_surface(surface.clone(), true, &[inside], TOLERANCE)
            .map(|(part, _)| part.edges().count()),
        Ok(4)
    );
    let outside = polygon(&[(u0, v0), (u1 + past, v0), (u1 + past, v1), (u0, v1)]);
    assert_eq!(
        face_on_surface(surface, true, &[outside], TOLERANCE).map(|_| ()),
        off
    );
    assert_eq!(
        face_on_domain(sphere(1.), true, [0., -1., 1., 2.], TOLERANCE).map(|_| ()),
        off
    );
}

#[test]
fn loops_that_cross_are_refused() {
    let outer = polygon(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.)]);
    let crossing = polygon(&[(3., 1.), (3., 3.), (5., 3.), (5., 1.)]);
    let result = face_on_surface(plane(), true, &[outer, crossing], TOLERANCE).map(|_| ());
    assert!(
        matches!(
            &result,
            Err(OpError::Context { source, .. }) if matches!(**source, OpError::CrossingLoops(_))
        ),
        "{result:?}"
    );
}

#[test]
fn a_tolerance_that_is_not_positive_and_finite_is_refused() {
    let nurbs = quarter_cylinder(2., 3.);
    let domain = rectangle(&nurbs);
    for tolerance in [0., -TOLERANCE, f64::NAN, f64::INFINITY] {
        for (surface, domain) in [(plane(), [0., 0., 1., 1.]), (nurbs.clone(), domain)] {
            let result = face_on_domain(surface, true, domain, tolerance).map(|_| ());
            assert!(
                matches!(result, Err(OpError::Tolerance(ToleranceError(t))) if t.to_bits() == tolerance.to_bits()),
                "{result:?}"
            );
        }
        let square = polygon(&[(0., 0.), (1., 0.), (1., 1.), (0., 1.)]);
        let result = face_on_surface(plane(), true, &[square], tolerance).map(|_| ());
        assert!(
            matches!(result, Err(OpError::Tolerance(ToleranceError(t))) if t.to_bits() == tolerance.to_bits()),
            "{result:?}"
        );
    }
}

#[test]
fn a_domain_out_of_order_or_wider_than_a_period_is_refused() {
    let out_of_order = [
        [1., 0., 0., 1.],
        [0., 0., 0., 1.],
        [0., 1., 1., 1.],
        [f64::NAN, 0., 1., 1.],
        [0., 0., f64::INFINITY, 1.],
        [0., f64::NEG_INFINITY, 1., 1.],
    ];
    for domain in out_of_order {
        assert_eq!(
            face_on_domain(plane(), true, domain, TOLERANCE).map(|_| ()),
            Err(OpError::Invalid(
                "a domain's ends must be finite, each low end below its high end"
            ))
        );
    }
    assert_eq!(
        face_on_domain(cylinder(1.), true, [0., 0., 7., 1.], TOLERANCE).map(|_| ()),
        Err(OpError::Invalid("a domain wider than its surface's period"))
    );
}

fn faces_with_areas(part: &Part) -> Vec<f64> {
    part.faces()
        .map(|(f, _)| part.face(f).expect("the face").area().expect("a domain"))
        .collect()
}

/// An assembly that places each owner of `part`.
fn assembly(part: Part) -> golf_core::part::Assembly {
    let owners = part.owners().collect::<Vec<_>>();
    let mut assembly = golf_core::part::Assembly::new();
    let key = assembly.store_part(part.into()).expect("a complete part");
    for owner in owners {
        assembly
            .place_body(
                assembly.root_key(),
                golf_core::part::PlacedBody {
                    part: key,
                    owner,
                    name: "face".into(),
                    placement: golf_spaces::typed::Isometry::identity(),
                    colour: None,
                },
            )
            .expect("a placed sheet");
    }
    assembly
}

/// The part of the one sheet `assembly` places.
fn only_part(assembly: &golf_core::part::Assembly) -> Arc<Part> {
    let instance = assembly.body_instances()[0].key;
    let leaf = assembly.placed_body(instance).expect("the placed sheet");
    assert!(matches!(leaf.owner, golf_core::part::Owner::Sheet(_)));
    assembly.part(leaf.part).expect("the stored part").clone()
}

fn round_trip_parts() -> std::result::Result<Vec<Part>, OpError> {
    let surface = quarter_cylinder(2., 3.);
    let domain = rectangle(&surface);
    Ok(vec![
        face_on_domain(surface, true, domain, TOLERANCE)?.0,
        face_on_domain(cylinder(2.), true, [0., 0., 4. * PI, 3.], TOLERANCE)?.0,
        face_on_surface(
            plane(),
            false,
            &[
                polygon(&[(0., 0.), (0., 4.), (4., 4.), (4., 0.)]),
                vec![circle((2., 2.), 1.)],
            ],
            TOLERANCE,
        )?
        .0,
    ])
}

#[test]
fn a_face_on_a_surface_writes_to_step_and_reads_back_as_the_same_sheet() -> Result {
    for part in round_trip_parts()? {
        let areas = faces_with_areas(&part);
        let text = golf_step_io::write(&assembly(part), &Default::default())?;
        let read = golf_step_io::read(text.as_bytes(), &Default::default())?;
        let part = only_part(&read.assembly);
        assert_eq!(part.validate(), Vec::<Issue>::new());
        assert_eq!((part.bodies().count(), part.sheets().count()), (0, 1));
        let read_areas = faces_with_areas(&part);
        assert_eq!(read_areas.len(), areas.len());
        for (read, made) in read_areas.iter().zip(&areas) {
            assert!((read - made).abs() <= AREA * made, "{read} is not {made}");
        }
    }
    Ok(())
}

#[test]
fn a_face_on_a_surface_round_trips_through_a_transfer_file() -> Result {
    for part in round_trip_parts()? {
        let areas = faces_with_areas(&part);
        let options = golf_transfer::Options::default();
        let bytes = golf_transfer::File::Model {
            model: Box::new(golf_transfer::Model::from_assembly(
                &assembly(part),
                &options,
            )?),
        }
        .to_bytes()?;
        let golf_transfer::File::Model { model } = golf_transfer::File::from_bytes(&bytes)? else {
            panic!("a model")
        };
        let read = model.read_assembly()?;
        let part = only_part(&read.assembly);
        assert_eq!(part.validate(), Vec::<Issue>::new());
        assert_eq!((part.bodies().count(), part.sheets().count()), (0, 1));
        assert_eq!(faces_with_areas(&part), areas);
    }
    Ok(())
}

#[test]
fn the_same_inputs_give_the_same_keys_and_record_on_every_run() -> Result {
    let run = || -> std::result::Result<(Part, OperationRecord), OpError> {
        face_on_surface(
            plane(),
            true,
            &[
                polygon(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.)]),
                polygon(&[(1., 1.), (1., 2.), (2., 2.), (2., 1.)]),
            ],
            TOLERANCE,
        )
    };
    let keys = |(part, record): &(Part, OperationRecord)| {
        (
            part.vertices().map(|(k, _)| k).collect::<Vec<_>>(),
            part.edges().map(|(k, _)| k).collect::<Vec<_>>(),
            part.faces().map(|(k, _)| k).collect::<Vec<_>>(),
            part.sheets().map(|(k, _)| k).collect::<Vec<_>>(),
            record.made.clone(),
        )
    };
    assert_eq!(keys(&run()?), keys(&run()?));
    Ok(())
}

#[test]
fn a_seam_given_both_ways_round_a_cylinder_leaves_two_circles() -> Result {
    const RADIUS: f64 = 2.;
    const HEIGHT: f64 = 3.;
    let whole = 2. * PI * RADIUS;
    let rectangle = polygon(&[(0., 0.), (whole, 0.), (whole, HEIGHT), (0., HEIGHT)]);
    let (part, _) = face_on_surface(cylinder(RADIUS), true, &[rectangle], TOLERANCE)?;
    check(&part, whole * HEIGHT);
    let (_, face) = part.faces().next().expect("one face");
    let loops = face.loops().iter().map(Vec::len).collect::<Vec<_>>();
    assert_eq!(loops, [1, 1]);
    assert!(face.loops().iter().flatten().all(|c| c.pcurve.is_some()));
    assert_eq!((part.edges().count(), part.vertices().count()), (2, 2));
    Ok(())
}

fn sphere(radius: f64) -> Placed<Surface> {
    Placed::new(
        Surface::Sphere(Sphere::new(radius).expect("a positive radius")),
        Rigid::IDENTITY,
    )
}

/// A cone of half angle 30° whose apex is at v = 0.
fn cone() -> Placed<Surface> {
    Placed::new(
        Surface::Cone(Cone::new(0., PI / 6.).expect("a valid cone")),
        Rigid::IDENTITY,
    )
}

/// The plane z = 0 as a bilinear NURBS over `[origin, origin + 1]` in each parameter.
fn flat_patch(origin: f64) -> Placed<Surface> {
    let knots = || {
        golf_core::nurbs::KnotVector::new(vec![origin, origin, origin + 1., origin + 1.], 1, false)
            .expect("a line")
    };
    let points = [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
        .map(|(x, y)| Point3::new(x, y, 0.))
        .to_vec();
    let nurbs =
        golf_core::nurbs::NurbsSurface::new(knots(), knots(), points, None).expect("a valid net");
    Placed::new(
        Surface::Nurbs(Box::new(NurbsSurface::new(nurbs))),
        Rigid::IDENTITY,
    )
}

#[test]
fn a_trim_curve_within_rounding_of_a_domain_end_is_kept_and_one_past_it_is_refused() {
    let off = Err(OpError::Invalid(
        "a trim curve leaves its surface's parameters",
    ));
    let edges = |surface: Placed<Surface>, corners: &[(f64, f64)]| {
        face_on_surface(surface, true, &[polygon(corners)], TOLERANCE)
            .map(|(part, _)| part.edges().count())
    };
    // The quarter cylinder's rectangle starts at 0 in both parameters.
    let surface = quarter_cylinder(2., 3.);
    let [u0, v0, u1, v1] = rectangle(&surface);
    let (inside, outside) = {
        let bound = rounding::of(rounding::range_size(u0, u1));
        (0.5 * bound, 2. * bound)
    };
    let low_u = |d: f64| [(u0 - d, v0), (u1, v0), (u1, v1), (u0 - d, v1)];
    let high_u = |d: f64| [(u0, v0), (u1 + d, v0), (u1 + d, v1), (u0, v1)];
    assert_eq!(edges(surface.clone(), &low_u(inside)), Ok(4));
    assert_eq!(edges(surface.clone(), &low_u(outside)), off);
    assert_eq!(edges(surface.clone(), &high_u(inside)), Ok(4));
    assert_eq!(edges(surface.clone(), &high_u(outside)), off);
    let (inside, outside) = {
        let bound = rounding::of(rounding::range_size(v0, v1));
        (0.5 * bound, 2. * bound)
    };
    let low_v = |d: f64| [(u0, v0 - d), (u1, v0 - d), (u1, v1), (u0, v1)];
    assert_eq!(edges(surface.clone(), &low_v(inside)), Ok(4));
    assert_eq!(edges(surface, &low_v(outside)), off);
    for origin in [0., 1e6] {
        let bound = rounding::of(rounding::range_size(origin, origin + 1.));
        let low = |d: f64| {
            [
                (origin - d, origin),
                (origin + 1., origin),
                (origin + 1., origin + 1.),
                (origin - d, origin + 1.),
            ]
        };
        assert_eq!(edges(flat_patch(origin), &low(0.5 * bound)), Ok(4));
        assert_eq!(edges(flat_patch(origin), &low(2. * bound)), off);
    }
}

#[test]
fn a_patch_past_a_pole_or_an_apex_by_rounding_is_kept_and_one_further_is_refused() {
    let off = Err(OpError::Invalid(
        "a trim curve leaves its surface's parameters",
    ));
    const RADIUS: f64 = 1.5;
    let pole = PI / 2. * RADIUS;
    let bound = rounding::of(pole);
    let lune = |d: f64| {
        face_on_domain(sphere(RADIUS), true, [0., -pole - d, pole, pole], TOLERANCE)
            .map(|(part, _)| part.edges().count())
    };
    assert_eq!(lune(0.5 * bound), Ok(2));
    assert_eq!(lune(2. * bound), off);
    // The cone's apex bounds v below only.
    const HEIGHT: f64 = 2.;
    let bound = rounding::of(HEIGHT);
    let patch = |d: f64| {
        face_on_domain(cone(), true, [0., -d, PI, HEIGHT], TOLERANCE)
            .map(|(part, _)| part.edges().count())
    };
    assert_eq!(patch(0.5 * bound), Ok(3));
    assert_eq!(patch(2. * bound), off);
}

#[test]
fn a_trim_curve_with_points_that_are_not_finite_is_refused() {
    // A finite line placed at a finite translation. Its end, at x = 2e308, is past the largest
    // double, so it is infinite.
    const FAR: f64 = 1e308;
    let curve = Arc::new(Pcurve::new(
        Curve::Line(Line::new(FAR).expect("a finite length")),
        Rigid::new(Isometry2::from_translation(Point2::new(FAR, 0.))).expect("a finite placement"),
    ));
    let (Umm(from), Umm(to)) = curve.domain();
    let leaves = curve.chord_leaves((from, to));
    assert_eq!(
        leaves.last().map(|leaf| leaf.ends[1]),
        Some(Point2::new(f64::INFINITY, 0.))
    );
    let triangle = vec![curve, line((1., 0.), (0., 1.)), line((0., 1.), (0., 0.))];
    assert_eq!(
        face_on_surface(plane(), true, &[triangle], TOLERANCE).map(|_| ()),
        Err(OpError::Invalid(
            "a trim curve leaves its surface's parameters"
        ))
    );
}

fn torus(major: f64, minor: f64) -> Placed<Surface> {
    Placed::new(
        Surface::Torus(Torus::new(major, minor).expect("a valid torus")),
        Rigid::IDENTITY,
    )
}

#[test]
fn a_face_with_no_loops_needs_a_surface_closed_in_both_parameters() -> Result {
    for surface in [plane(), cylinder(1.), cone(), quarter_cylinder(2., 3.)] {
        assert_eq!(
            face_on_surface(surface, true, &[], TOLERANCE).map(|_| ()),
            Err(OpError::Domain(DomainError::NoOuterLoop))
        );
    }
    const RADIUS: f64 = 1.5;
    let (part, _) = face_on_surface(sphere(RADIUS), true, &[], TOLERANCE)?;
    check(&part, 4. * PI * RADIUS * RADIUS);
    assert_eq!(part.edges().count(), 0);
    const MAJOR: f64 = 3.;
    const MINOR: f64 = 1.;
    let whole = [0., 0., 2. * PI * MAJOR, 2. * PI * MINOR];
    let (part, _) = face_on_domain(torus(MAJOR, MINOR), true, whole, TOLERANCE)?;
    check(&part, 4. * PI * PI * MAJOR * MINOR);
    assert_eq!(part.edges().count(), 0);
    Ok(())
}

#[test]
fn a_whole_cylinder_or_sphere_against_its_normal_is_a_sheet() -> Result {
    const RADIUS: f64 = 2.;
    const HEIGHT: f64 = 3.;
    let whole = 2. * PI * RADIUS;
    let (part, _) = face_on_domain(cylinder(RADIUS), false, [0., 0., whole, HEIGHT], TOLERANCE)?;
    check(&part, whole * HEIGHT);
    let (_, face) = part.faces().next().expect("one face");
    assert!(!face.same_sense);
    assert_eq!(
        face.loops().iter().map(Vec::len).collect::<Vec<_>>(),
        [1, 1]
    );
    let pole = PI / 2. * RADIUS;
    let (part, _) = face_on_domain(sphere(RADIUS), false, [0., -pole, whole, pole], TOLERANCE)?;
    check(&part, 4. * PI * RADIUS * RADIUS);
    let (_, face) = part.faces().next().expect("one face");
    assert!(!face.same_sense);
    assert_eq!(part.edges().count(), 0);
    let (part, _) = face_on_domain(sphere(RADIUS), false, [0., -pole, pole, pole], TOLERANCE)?;
    check(&part, PI * RADIUS * RADIUS);
    assert_eq!(part.edges().count(), 2);
    Ok(())
}

#[test]
fn ends_of_two_loops_within_the_tolerance_are_one_vertex_and_ends_past_it_are_two() -> Result {
    // Two holes, the second's lower left corner `gap` along u from the first's upper right.
    for o in [0., 1e6] {
        for (gap, vertices) in [(0.5 * TOLERANCE, 11), (5. * TOLERANCE, 12)] {
            let outer = polygon(&[(o, o), (o + 4., o), (o + 4., o + 4.), (o, o + 4.)]);
            let a = polygon(&[
                (o + 1., o + 1.),
                (o + 1., o + 2.),
                (o + 2., o + 2.),
                (o + 2., o + 1.),
            ]);
            let (near, far) = (o + 2. + gap, o + 3.);
            let b = polygon(&[(near, o + 2.), (near, far), (far, far), (far, o + 2.)]);
            let (part, _) = face_on_surface(plane(), true, &[outer, a, b], TOLERANCE)?;
            assert_eq!(part.validate(), Vec::<Issue>::new());
            assert_eq!(
                (part.edges().count(), part.vertices().count()),
                (12, vertices)
            );
        }
    }
    Ok(())
}

#[test]
fn ends_within_the_tolerance_of_each_other_that_merge_into_two_vertices_are_refused() {
    // The hole's last curve ends at `a`, 0.9 of the tolerance from the outer loop's corner (4, 4),
    // and its first starts at `b`, 0.9 further on, so `a` merges into the corner and `b` does not.
    let outer = polygon(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.)]);
    let along = |share: f64| {
        let d = 4. - share * TOLERANCE * FRAC_1_SQRT_2;
        (d, d)
    };
    let (a, b) = (along(0.9), along(1.8));
    let hole = vec![
        line(b, (3.5, 1.)),
        line((3.5, 1.), (1., 1.)),
        line((1., 1.), a),
    ];
    assert_eq!(
        face_on_surface(plane(), true, &[outer, hole], TOLERANCE).map(|_| ()),
        Err(OpError::Invalid("a loop of trim curves does not close"))
    );
}

/// The loop on [`flat_patch`]`(origin)` up its side u = origin + 1 by a quadratic Bézier from
/// v = origin + 0.45 to origin + 0.55, reaching `bulge` past u = origin + 1 halfway, and back by
/// lines through u = origin.
fn bulge_up_the_side(origin: f64, bulge: f64) -> Vec<Arc<Pcurve>> {
    let side = origin + 1.;
    let (low, high) = (origin + 0.45, origin + 0.55);
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0.1, 0.1, 0.1], 2, false)
        .expect("quadratic knots");
    let points = vec![
        Vector2::new(side, low),
        Vector2::new(side + 2. * bulge, origin + 0.5),
        Vector2::new(side, high),
    ];
    let nurbs = golf_core::nurbs::NurbsCurve::new(knots, points, None).expect("a valid net");
    let bezier = Arc::new(Pcurve::new(
        Curve::Nurbs(NurbsCurve::new(nurbs).expect("knots from zero")),
        Rigid::IDENTITY,
    ));
    let mut lines = polygon(&[(side, high), (origin, high), (origin, low), (side, low)]);
    lines.pop();
    std::iter::once(bezier).chain(lines).collect()
}

#[test]
fn a_trim_curve_bulging_within_rounding_of_a_domain_end_between_its_leaf_ends_is_kept_and_one_past_it_is_refused()
 {
    for origin in [0., 1e6] {
        let bound = rounding::of(rounding::range_size(origin, origin + 1.));
        let edges = |bulge: f64| {
            let side = bulge_up_the_side(origin, bulge);
            let (Umm(from), Umm(to)) = side[0].domain();
            // Both of the Bézier's leaf ends are on the domain's end, so only the search for its
            // extreme can find it past the end.
            assert_eq!(side[0].chord_leaves((from, to)).len(), 1);
            face_on_surface(flat_patch(origin), true, &[side], TOLERANCE)
                .map(|(part, _)| part.edges().count())
        };
        assert_eq!(edges(0.5 * bound), Ok(4));
        assert_eq!(
            edges(2. * bound),
            Err(OpError::Invalid(
                "a trim curve leaves its surface's parameters"
            ))
        );
    }
}

#[test]
fn a_loop_the_wrong_way_round_on_a_surface_not_closed_is_refused() {
    let wrong = Err(OpError::Invalid(
        "an outer loop must run with the face on its left, and a hole the other way",
    ));
    let square = |corners: [(f64, f64); 4], reversed: bool| {
        let mut corners = corners.to_vec();
        if reversed {
            corners.reverse();
        }
        polygon(&corners)
    };
    let outer = [(0., 0.), (4., 0.), (4., 4.), (0., 4.)];
    let hole = [(1., 1.), (1., 2.), (2., 2.), (2., 1.)];
    let face = |surface: Placed<Surface>, same_sense: bool, loops: &[Vec<Arc<Pcurve>>]| {
        face_on_surface(surface, same_sense, loops, TOLERANCE).map(|(part, _)| part.faces().count())
    };
    for same_sense in [true, false] {
        let flip = !same_sense;
        // As the contract states, then each loop the wrong way and both.
        let loops = |outer_flipped: bool, hole_flipped: bool| {
            vec![
                square(outer, flip ^ outer_flipped),
                square(hole, flip ^ hole_flipped),
            ]
        };
        assert_eq!(face(plane(), same_sense, &loops(false, false)), Ok(1));
        for flipped in [(true, false), (false, true), (true, true)] {
            assert_eq!(
                face(plane(), same_sense, &loops(flipped.0, flipped.1)),
                wrong
            );
        }
        assert_eq!(face(plane(), same_sense, &[square(outer, !flip)]), wrong);
        assert_eq!(
            face(cylinder(2.), same_sense, &[square(outer, !flip)]),
            wrong
        );
        assert_eq!(
            face(
                flat_patch(0.),
                same_sense,
                &[square([(0., 0.), (1., 0.), (1., 1.), (0., 1.)], !flip)]
            ),
            wrong
        );
    }
}

#[test]
fn a_loop_clockwise_on_a_sphere_bounds_the_rest_of_the_sphere() -> Result {
    const RADIUS: f64 = 1.5;
    // A quarter turn of longitude from the equator to 30° north, clockwise.
    let (u, v) = (PI / 2. * RADIUS, PI / 6. * RADIUS);
    let clockwise = polygon(&[(0., 0.), (0., v), (u, v), (u, 0.)]);
    let (part, _) = face_on_surface(sphere(RADIUS), true, &[clockwise], TOLERANCE)?;
    let patch = RADIUS * RADIUS * PI / 2. * (PI / 6.).sin();
    check(&part, 4. * PI * RADIUS * RADIUS - patch);
    Ok(())
}

#[test]
fn the_sides_of_a_whole_torus_along_its_seams_share_edges_and_leave_none() -> Result {
    const MAJOR: f64 = 3.;
    const MINOR: f64 = 1.;
    let (u, v) = (2. * PI * MAJOR, 2. * PI * MINOR);
    let rectangle = polygon(&[(0., 0.), (u, 0.), (u, v), (0., v)]);
    let (part, _) = face_on_surface(torus(MAJOR, MINOR), true, &[rectangle], TOLERANCE)?;
    check(&part, 4. * PI * PI * MAJOR * MINOR);
    assert_eq!((part.edges().count(), part.vertices().count()), (0, 0));
    Ok(())
}

/// The edge of `part` whose middle is at `middle`.
fn edge_at(part: &Part, middle: Point3) -> golf_core::part::EdgeKey {
    part.edges()
        .find(|(_, edge)| (edge.point_at_share_local(0.5) - middle).length() <= TOLERANCE)
        .expect("an edge has its middle there")
        .0
}

/// The square sheet from (0, 0) to (2, 2) cut into two faces along x = 1, its bottom and top edges
/// split where the cut meets them.
fn square_cut_in_two() -> std::result::Result<Part, Box<dyn std::error::Error>> {
    let (mut part, _) = face_on_domain(plane(), true, [0., 0., 2., 2.], TOLERANCE)?;
    let (face, _) = part.faces().next().expect("one face");
    let ends = [Point3::new(1., 0., 0.), Point3::new(1., 2., 0.)];
    let split = ends.map(|middle| edge_at(&part, middle));
    part.edit(|op| {
        let mut face = face;
        let mut vertices = Vec::new();
        for key in split {
            let (from, to) = op.part()?.edge_record(key)?.range();
            let made = op.split_edge(key, Umm((from.0 + to.0) / 2.))?;
            face = made
                .changes
                .face(face)?
                .ok_or(OpError::Invalid("the split keeps the face"))?;
            vertices.push(made.vertex);
        }
        let (line, placement) = Line::between(&ends[0], &ends[1]).expect("the ends are apart");
        let curve = golf_core::geometry::SpaceCurve::free(
            Curve::Line(line),
            Rigid::new(placement).expect("a finite placement"),
        );
        let mut batch = op.batch()?;
        let cut_ends = [batch.vertex(vertices[0])?, batch.vertex(vertices[1])?];
        let cut = batch.add_placed_edge(&curve, (Umm(0.), Umm(2.)), cut_ends, TOLERANCE)?;
        let cut = batch.materialize()?.edge(cut)?;
        let part = op.part()?;
        // The place in the loop of the coedge that ends at `vertex`.
        let ending_at = |vertex| -> std::result::Result<usize, OpError> {
            let coedges = part.face_record(face)?.loops()[0].clone();
            for (i, c) in coedges.iter().enumerate() {
                let [start, end] = part.edge_record(c.edge_key())?.ends();
                if vertex == if c.reversed { start } else { end } {
                    return Ok(i);
                }
            }
            Err(OpError::Invalid("the loop passes the split"))
        };
        let after = [ending_at(vertices[0])?, ending_at(vertices[1])?];
        op.split_face(
            face,
            0,
            after,
            vec![golf_core::part::Coedge::new(cut, false)],
        )?;
        Ok::<_, OpError>(())
    })?;
    Ok(part)
}

#[test]
fn healing_a_sheet_merges_faces_across_an_edge_and_joins_its_boundary_edges_that_run_on() -> Result
{
    let mut part = square_cut_in_two()?;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(
        (
            part.sheets().count(),
            part.faces().count(),
            part.edges().count()
        ),
        (1, 2, 7)
    );
    golf_ops::heal(&mut part)?;
    check(&part, 4.);
    let (face, _) = part.faces().next().expect("one face");
    assert_eq!(part.face(face)?.record().loops()[0].len(), 4);
    assert_eq!(part.edges().count(), 4);
    Ok(())
}
