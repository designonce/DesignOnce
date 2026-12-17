/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! CONTRACT.md, Construction: extrusions, revolutions, sweeps, lofts, paths and patterns.

use core::f64::consts::PI;

use golf_modelling_api::Axis;
use golf_modelling_api::Chain;
use golf_modelling_api::EntityKind;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::FrameMode;
use golf_modelling_api::Keep;
use golf_modelling_api::Location;
use golf_modelling_api::LoftMatching;
use golf_modelling_api::LoftPath;
use golf_modelling_api::Part;
use golf_modelling_api::Path;
use golf_modelling_api::PathLoop;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::Vector3;

/// How near, relative to its closed form, an integrated volume must be.
const INTEGRATED: f64 = 1e-9;
/// How far a placed point or refined box may be from its closed form, in millimetres.
const ROUNDING: f64 = 1e-9;

fn volume_is(part: &Part, expected: f64) {
    let volume = part.volume().expect("a closed part");
    assert!(
        (volume - expected).abs() <= INTEGRATED * expected,
        "{volume} mm³, expected {expected}"
    );
}

fn z_range(part: &Part) -> [f64; 2] {
    let b = part.bounding_box().expect("a box");
    [b.min.z, b.max.z]
}

fn near(found: [f64; 2], expected: [f64; 2]) -> bool {
    (found[0] - expected[0]).abs() <= ROUNDING && (found[1] - expected[1]).abs() <= ROUNDING
}

#[test]
fn an_extrusion_runs_along_the_normal_or_against_it() {
    let rectangle = Sketch::rectangle(8., 5.).expect("a rectangle");
    let up = rectangle.extrude(3.).expect("an extrusion");
    volume_is(&up, 120.);
    assert!(near(z_range(&up), [0., 3.]), "{:?}", z_range(&up));
    let down = rectangle.extrude(-3.).expect("an extrusion");
    assert!(near(z_range(&down), [-3., 0.]), "{:?}", z_range(&down));
    let both = rectangle.extrude_both_ways(3.).expect("an extrusion");
    volume_is(&both, 240.);
    assert!(near(z_range(&both), [-3., 3.]), "{:?}", z_range(&both));
    let along = rectangle
        .extrude_along(Vector3::new(0., 0., -2.), 3.)
        .expect("an extrusion along the normal");
    assert!(near(z_range(&along), [-3., 0.]), "{:?}", z_range(&along));
    // Leaning at 45 degrees, the solid rises 3 / √2 and keeps the rectangle's area at every height.
    let rise = 3. / 2_f64.sqrt();
    let leaning = rectangle
        .extrude_along(Vector3::new(1., 0., 1.), 3.)
        .expect("an extrusion leaning from the normal");
    volume_is(&leaning, 40. * rise);
    assert!(
        near(z_range(&leaning), [0., rise]),
        "{:?}",
        z_range(&leaning)
    );
    let back = rectangle
        .extrude_along(Vector3::new(1., 0., 1.), -3.)
        .expect("an extrusion against a leaning direction");
    assert!(near(z_range(&back), [-rise, 0.]), "{:?}", z_range(&back));
    let disc = Sketch::circle(2.)
        .expect("a circle")
        .extrude_along(Vector3::new(0., 1., 1.), 3.)
        .expect("a circle extruded leaning");
    volume_is(&disc, PI * 4. * rise);
    let error = rectangle
        .extrude_along(Vector3::X, 3.)
        .expect_err("an extrusion in the sketch's plane");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn every_region_of_a_sketch_is_extruded_with_its_holes() {
    let plate = Sketch::rectangle(10., 10.).expect("a plate");
    let hole = Sketch::circle(2.).expect("a hole");
    let apart = Sketch::rectangle(2., 2.)
        .expect("a block")
        .translated(20., 0.)
        .expect("finite sketch motion");
    let sketch = plate
        .cut(&hole)
        .and_then(|s| s.fuse(&apart))
        .expect("a plate with a hole and a block beside it");
    let part = sketch.extrude(2.).expect("an extrusion");
    volume_is(&part, 2. * (100. - 4. * PI + 4.));
    assert!(part.is_valid(), "{:?}", part.validate());
    // Made from nothing, as an extrusion of one region is: every face of either region is made.
    let record = part.debug_record().expect("a record");
    let faces = record
        .made_keys
        .iter()
        .filter(|id| id.kind == EntityKind::Face)
        .copied()
        .collect::<Vec<_>>();
    assert_eq!(faces, part.faces().debug_record_keys());
    assert_eq!(
        (record.changed_keys, record.removed_keys, record.sources),
        (vec![], vec![], vec![])
    );
}

#[test]
fn a_sketch_on_a_plane_extrudes_along_that_planes_normal() {
    // A side profile drawn on the YZ plane, extruded 80 along x.
    let profile = Sketch::polygon(&[
        Point2::new(0., 0.),
        Point2::new(50., 0.),
        Point2::new(50., 5.),
        Point2::new(0., 5.),
    ])
    .expect("a profile")
    .placed_on(&Plane::YZ)
    .expect("finite plane placement");
    let part = profile
        .extrude_along(Vector3::X, 80.)
        .expect("an extrusion");
    volume_is(&part, 50. * 5. * 80.);
    let b = part.bounding_box().expect("a box");
    assert!((b.min - Point3::ZERO).length() <= ROUNDING, "{b:?}");
    assert!(
        (b.max - Point3::new(80., 50., 5.)).length() <= ROUNDING,
        "{b:?}"
    );
}

/// The volume of a frustum `height` high between parallel ends of areas `a` and `b` similar to
/// each other.
fn frustum(height: f64, a: f64, b: f64) -> f64 {
    height / 3. * (a + b + (a * b).sqrt())
}

#[test]
fn a_tapered_extrusion_leans_its_sides_in_for_a_positive_angle() {
    let lean = golf_spaces::real::tan(5f64.to_radians());
    let square = Sketch::rectangle(10., 10.).expect("a square");
    let circle = Sketch::circle(5.).expect("a circle");
    for (what, part, expected, range) in [
        (
            "square in",
            square.extrude_tapered(10., 5.),
            frustum(10., 100., (10. - 20. * lean).powi(2)),
            [0., 10.],
        ),
        (
            "square out",
            square.extrude_tapered(10., -5.),
            frustum(10., 100., (10. + 20. * lean).powi(2)),
            [0., 10.],
        ),
        (
            "square down",
            square.extrude_tapered(-10., 5.),
            frustum(10., 100., (10. - 20. * lean).powi(2)),
            [-10., 0.],
        ),
        (
            "circle in",
            circle.extrude_tapered(10., 5.),
            frustum(10., 25. * PI, (5. - 10. * lean).powi(2) * PI),
            [0., 10.],
        ),
    ] {
        let part = part.unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(part.is_valid(), "{what}: {:?}", part.validate());
        volume_is(&part, expected);
        assert!(near(z_range(&part), range), "{what}: {:?}", z_range(&part));
    }
}

#[test]
fn a_tapered_extrusion_off_the_xy_plane_turns_its_sides_about_the_sketchs_plane() {
    // On XZ moved 7 along its normal, -y: the sides keep the square's size at y = -7.
    let lean = golf_spaces::real::tan(5f64.to_radians());
    let part = Sketch::rectangle(10., 10.)
        .expect("a square")
        .placed_on(&Plane::XZ.offset(7.).expect("finite plane placement"))
        .expect("finite plane placement")
        .extrude_tapered(10., 5.)
        .expect("a tapered extrusion");
    assert!(part.is_valid(), "{:?}", part.validate());
    volume_is(&part, frustum(10., 100., (10. - 20. * lean).powi(2)));
    let bounds = part.bounding_box().expect("a closed part");
    let (lo, hi) = (bounds.min, bounds.max);
    for (got, expected) in [
        ([lo.x, hi.x], [-5., 5.]),
        ([lo.y, hi.y], [-17., -7.]),
        ([lo.z, hi.z], [-5., 5.]),
    ] {
        assert!(near(got, expected), "{lo:?} to {hi:?}");
    }
}

#[test]
fn a_tapered_extrusion_widens_its_holes_as_its_outside_narrows() {
    let lean = golf_spaces::real::tan(5f64.to_radians());
    let plate = Sketch::rectangle(20., 20.)
        .and_then(|s| s.cut(&Sketch::circle(3.).expect("a hole")))
        .expect("a plate with a hole");
    let part = plate.extrude_tapered(5., 5.).expect("a tapered plate");
    assert!(part.is_valid(), "{:?}", part.validate());
    let outside = frustum(5., 400., (20. - 10. * lean).powi(2));
    let hole = frustum(5., 9. * PI, (3. + 5. * lean).powi(2) * PI);
    volume_is(&part, outside - hole);
}

#[test]
fn a_rounded_taper_fills_the_corners_its_sides_open_with_cones() {
    // Leaning out, the square's sections are the square grown by d with round corners: their
    // area is 100 + 40 d + π d², with d = z tan 5°.
    let lean = golf_spaces::real::tan(5f64.to_radians());
    let square = Sketch::rectangle(10., 10.).expect("a square");
    let out = square
        .extrude_tapered_rounded(10., -5.)
        .expect("a rounded taper");
    assert!(out.is_valid(), "{:?}", out.validate());
    volume_is(
        &out,
        100. * 10. + 40. * lean * 50. + PI * lean * lean * 1000. / 3.,
    );
    assert_eq!(
        (out.num_faces(), out.num_edges(), out.num_vertices()),
        (10, 20, 12)
    );
    let cones = out
        .faces()
        .iter()
        .filter(|f| f.kind(&out).ok() == Some(SurfaceKind::Cone))
        .count();
    assert_eq!(cones, 4);
    // Leaning in, no corner opens: the taper is the sharp one.
    let inward = square
        .extrude_tapered_rounded(10., 5.)
        .expect("a sharp taper");
    volume_is(&inward, frustum(10., 100., (10. - 20. * lean).powi(2)));
    assert_eq!(inward.num_faces(), 6);
}

#[test]
fn a_tapered_extrusion_of_a_spline_narrows_or_widens_from_the_sketch() {
    let spline = golf_modelling_api::SketchCurve::spline(
        &[
            Point2::new(0., 0.),
            Point2::new(2., 1.),
            Point2::new(4., 0.),
        ],
        None,
    )
    .expect("a spline");
    let chord = golf_modelling_api::SketchCurve::Line {
        start: Point2::new(4., 0.),
        end: Point2::new(0., 0.),
    };
    let sketch = Sketch::from_curves(&[spline, chord]).expect("a sketch");
    let part = sketch
        .extrude_tapered(2., 5.)
        .expect("a spline's side leans in");
    assert!(part.is_valid(), "{:?}", part.validate());
    assert_eq!(part.num_solids(), 1);
    // Leaning in, the bottom is the widest section: the chord's ends.
    let found = part.bounding_box().expect("a bounding box");
    let rounding = 1e-6;
    assert!(
        (found.min.x - 0.).abs() <= rounding && (found.max.x - 4.).abs() <= rounding,
        "x from {} to {}",
        found.min.x,
        found.max.x
    );
    assert!(
        (found.max.z - 2.).abs() <= rounding,
        "up to {}",
        found.max.z
    );
    // Leaning out, the spline's side is carried on past its ends to meet the chord's, which leans
    // out to y = -2 tan 5° at the top.
    let out = sketch
        .extrude_tapered(2., -5.)
        .expect("a spline's side leans out");
    assert!(out.is_valid(), "{:?}", out.validate());
    assert_eq!(out.num_solids(), 1);
    let found = out.bounding_box().expect("a bounding box");
    let lowest = -2. * golf_spaces::real::tan(5f64.to_radians());
    assert!(
        (found.min.y - lowest).abs() <= rounding && (found.max.z - 2.).abs() <= rounding,
        "y from {}, up to {}",
        found.min.y,
        found.max.z
    );
}

#[test]
fn a_taper_that_takes_the_sides_past_each_other_is_refused() {
    // Leaning in by 10 tan 30° ≈ 5.8 either side, the sides of a square 2 across cross.
    let error = Sketch::rectangle(2., 2.)
        .expect("a square")
        .extrude_tapered(10., 30.)
        .expect_err("the sides cross");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(error.message.contains("past each other"), "{error}");
}

/// A 2 by 1 rectangle from 4 to 6 out along x and from 0 to 1 up z, in the plane XZ.
fn ring_section() -> Sketch {
    Sketch::rectangle(2., 1.)
        .expect("a profile")
        .translated(5., 0.5)
        .expect("finite sketch motion")
        .placed_on(&Plane::XZ)
        .expect("finite plane placement")
}

fn surface_kinds(part: &Part) -> Vec<SurfaceKind> {
    part.faces()
        .iter()
        .map(|f| f.kind(part).expect("a face of the part"))
        .collect()
}

#[test]
fn a_helical_sweep_turns_and_advances_about_an_axis_in_the_sketchs_plane() {
    let section = ring_section();
    // Three turns, each advancing 2. The sweep moves the section square to its plane only by
    // turning, so its volume is its area times the length its centre turns through.
    let turns = 3. * 2. * PI;
    for pitch in [2., -2.] {
        let part = section
            .sweep_helical(&Axis::Z, pitch, 6.)
            .expect("a helical sweep");
        volume_is(&part, 2. * 5. * turns);
        assert!(near(z_range(&part), [0., 7.]), "{:?}", z_range(&part));
        // The sides along the axis sweep cylinders, the others helicoids.
        let kinds = surface_kinds(&part);
        let count = |kind| kinds.iter().filter(|&&k| k == kind).count();
        assert_eq!(
            [
                SurfaceKind::Helicoid,
                SurfaceKind::Cylinder,
                SurfaceKind::Plane
            ]
            .map(count),
            [2, 2, 2],
            "{kinds:?}"
        );
        // Every long edge is an exact helix.
        let helices = part
            .edges()
            .iter()
            .filter(|e| e.kind(&part).ok() == Some(golf_modelling_api::CurveKind::Helix))
            .count();
        assert_eq!(helices, 4, "pitch {pitch}");
    }
    // A parallelogram whose sides lean in by 5° going up, as every point moves in by `tan(5°)`
    // for each unit it advances. Its centre, `5 - tan(5°)/2` out at the start, moves in by
    // `drift` for each radian, which the volume integrates over the turns.
    let slope = 5_f64.to_radians().tan();
    let leaning = Sketch::polygon(&[
        Point2::new(4., 0.),
        Point2::new(6., 0.),
        Point2::new(6. - slope, 1.),
        Point2::new(4. - slope, 1.),
    ])
    .and_then(|s| s.placed_on(&Plane::XZ))
    .expect("a parallelogram");
    let tapered = leaning
        .sweep_helical_tapered(&Axis::Z, 2., 6., 5.)
        .expect("a tapered helical sweep");
    let drift = -(2. / (2. * PI)) * slope;
    volume_is(
        &tapered,
        2. * ((5. - slope / 2.) * turns + drift * turns * turns / 2.),
    );
    let kinds = surface_kinds(&tapered);
    let count = |kind| kinds.iter().filter(|&&k| k == kind).count();
    assert_eq!(
        [SurfaceKind::Helicoid, SurfaceKind::Cone, SurfaceKind::Plane].map(count),
        [2, 2, 2],
        "{kinds:?}"
    );
    let open = section
        .sweep_helical_open(&Axis::Z, 2., 6.)
        .expect("the helical sweep's sides");
    assert_eq!(open.faces().len(), 4);
}

#[test]
fn a_helical_sweep_refuses_turns_that_would_overlap() {
    let section = ring_section();
    for (axis, pitch, height, kind, says) in [
        (
            Axis::Z,
            1.,
            6.,
            ErrorKind::InvalidArgument,
            "the turns would overlap",
        ),
        (Axis::Z, 0., 6., ErrorKind::InvalidArgument, "pitch"),
        (Axis::Z, 2., 0., ErrorKind::InvalidArgument, "height"),
        (Axis::Y, 2., 6., ErrorKind::InvalidArgument, "plane"),
    ] {
        let error = section
            .sweep_helical(&axis, pitch, height)
            .expect_err("a refused helical sweep");
        assert_eq!(error.kind, kind, "{error}");
        assert!(error.message.contains(says), "{error}");
    }
    let touching = Sketch::rectangle(2., 1.)
        .and_then(|s| s.translated(1., 0.5))
        .and_then(|s| s.placed_on(&Plane::XZ))
        .expect("a profile from the axis");
    let error = touching
        .sweep_helical(&Axis::Z, 2., 6.)
        .expect_err("a profile on the axis");
    assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
    let error = section
        .sweep_helical_tapered(&Axis::Z, 2., 6., 40.)
        .expect_err("a taper to the axis");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}

#[test]
fn a_helical_sweep_fuses_with_a_cylinder_about_its_axis() {
    // The cylinder of radius 5 holds the inner half of the ridge, from 4 to 5 out, whole, so the
    // fused part is the cylinder and the outer half: 1 by 1 at 5.5 out.
    let mut part = Part::cylinder(
        5.,
        8.,
        Some(&Location::translation(0., 0., 3.5).expect("finite location")),
    )
    .expect("a cylinder");
    let ridge = ring_section()
        .sweep_helical(&Axis::Z, 2., 6.)
        .expect("a helical sweep");
    part.fuse(&ridge).expect("the ridge fused to the cylinder");
    volume_is(&part, PI * 25. * 8. + 5.5 * 3. * 2. * PI);
    let kinds = surface_kinds(&part);
    assert!(
        kinds.contains(&SurfaceKind::Helicoid),
        "the ridge's sides stay helicoids: {kinds:?}"
    );
    // Cut flat at z = 1 and z = 6. At the height `s = θ/π` turned to, the ridge spans `s` to
    // `s + 1`, so the planes keep `∫ |[s, s + 1] ∩ [1, 6]| ds = 5` of its 6 units of height, over
    // `π` radians for each unit; its section's distances from the axis sum to 5.5.
    for (z, keep) in [(1., Keep::Above), (6., Keep::Below)] {
        part.split(
            &Plane::new(Point3::new(0., 0., z), Vector3::X, Vector3::Z).expect("a plane"),
            keep,
        )
        .expect("the part cut flat");
    }
    volume_is(&part, PI * 25. * 5. + 5.5 * 5. * PI);
}

#[test]
fn a_helical_groove_is_cut_into_a_cylinder() {
    // The groove's outside is on the rod's surface, so that only the groove is taken away: 1 by 1
    // at 5.5 out, three turns.
    let mut rod = Part::cylinder(
        6.,
        10.,
        Some(&Location::translation(0., 0., 5.).expect("finite location")),
    )
    .expect("a rod");
    let groove = Sketch::rectangle(1., 1.)
        .and_then(|s| s.translated(5.5, 1.))
        .and_then(|s| s.placed_on(&Plane::XZ))
        .and_then(|s| s.sweep_helical(&Axis::Z, 2., 6.))
        .expect("a helical groove");
    rod.cut(&groove).expect("the groove cut into the rod");
    volume_is(&rod, PI * 36. * 10. - 5.5 * 3. * 2. * PI);
}

#[test]
fn a_revolution_turns_about_an_axis_in_the_sketchs_plane() {
    let profile = Sketch::rectangle(2., 4.)
        .expect("a profile")
        .translated(6., 0.)
        .expect("finite sketch motion")
        .placed_on(&Plane::XZ)
        .expect("finite plane placement");
    // Pappus: the profile's area times the length its centre runs round.
    volume_is(
        &profile.revolve(&Axis::Z, 360.).expect("a revolution"),
        8. * 2. * PI * 6.,
    );
    volume_is(
        &profile.revolve(&Axis::Z, 90.).expect("a revolution"),
        8. * PI / 2. * 6.,
    );
    let error = profile
        .revolve(&Axis::Y, 360.)
        .expect_err("an axis off the plane");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    for angle in [0., -90., f64::NAN] {
        let error = profile
            .revolve(&Axis::Z, angle)
            .expect_err("an angle that is not positive");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{angle}: {error}");
    }
    // A turn past a whole one is a whole one.
    volume_is(
        &profile.revolve(&Axis::Z, 720.).expect("a revolution"),
        8. * 2. * PI * 6.,
    );
    let straddling = Sketch::rectangle(2., 4.)
        .expect("a profile")
        .placed_on(&Plane::XZ)
        .expect("finite plane placement");
    let error = straddling
        .revolve(&Axis::Z, 360.)
        .expect_err("a profile on both sides of the axis");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}

#[test]
fn a_profile_drawn_out_from_and_along_an_axis_revolves_about_it_anywhere() {
    // From 3 to 5 out from the axis and 4 along it from its origin, as a bore's profile is drawn.
    let profile = Sketch::rectangle(2., 4.)
        .expect("a profile")
        .translated(4., 2.)
        .expect("finite sketch motion");
    let ring = PI * (25. - 9.) * 4.;
    let box_is = |part: &Part, min: Point3, max: Point3| {
        let b = part.bounding_box().expect("a box");
        assert!(
            (b.min - min).length() <= ROUNDING && (b.max - max).length() <= ROUNDING,
            "{b:?}, expected {min:?} to {max:?}"
        );
    };
    let along_x = Axis::new(Point3::new(10., 1., 2.), Vector3::X).expect("an axis");
    let whole = profile
        .revolve_about(&along_x, Vector3::Y, 360.)
        .expect("a revolution");
    volume_is(&whole, ring);
    box_is(&whole, Point3::new(10., -4., -3.), Point3::new(14., 6., 7.));
    // Out towards the start, turning anticlockwise looking against the axis's direction.
    let quarter = profile
        .revolve_about(&Axis::Z, Vector3::new(2., 0., 1.), 90.)
        .expect("a revolution");
    volume_is(&quarter, ring / 4.);
    box_is(&quarter, Point3::ZERO, Point3::new(5., 5., 4.));
    let tilted = Axis::new(Point3::new(1., 2., 3.), Vector3::new(0., 1., 1.)).expect("an axis");
    volume_is(
        &profile
            .revolve_about(&tilted, Vector3::X, 360.)
            .expect("a revolution"),
        ring,
    );
    let error = profile
        .revolve_about(&Axis::Z, Vector3::new(0., 0., -1.), 360.)
        .expect_err("a start along the axis");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}

#[test]
fn a_half_section_with_a_spline_revolves_to_the_volume_pappus_gives() {
    // An impeller hub's half section: its curve from the inlet out to the exducer is a spline.
    let curve = (0..11)
        .map(|i| {
            let t = f64::from(i) * 0.157;
            Point2::new(4.5 + 15.5 * (1. - t.cos()), 13. * t.sin())
        })
        .collect::<Vec<_>>();
    let line = |a: (f64, f64), b: (f64, f64)| SketchCurve::Line {
        start: Point2::new(a.0, a.1),
        end: Point2::new(b.0, b.1),
    };
    let (first, last) = (curve[0], curve[10]);
    let section = Sketch::from_curves(&[
        line((3., -3.), (4.5, -3.)),
        line((4.5, -3.), (first.x, first.y)),
        SketchCurve::spline(&curve, None).expect("a spline through the points"),
        line((last.x, last.y), (20., 16.)),
        line((20., 16.), (3., 16.)),
        line((3., 16.), (3., -3.)),
    ])
    .expect("a closed section");
    let part = section
        .revolve_about(&Axis::Z, Vector3::X, 360.)
        .expect("a section with a spline revolves");
    assert!(part.is_valid());
    // By Pappus, the volume is the section's area times the distance its centroid travels, both
    // measured on a slab of the section.
    let slab = section.extrude(1.).expect("a slab of the section");
    let area = slab.volume().expect("a closed slab");
    let centroid = slab.centre().expect("a closed slab").x;
    volume_is(&part, area * 2. * PI * centroid);
}

#[test]
fn a_sweep_turns_its_profile_across_the_path_first() {
    let path = Path::arc(Point3::ZERO, Vector3::Z, Point3::new(20., 0., 0.), 90.).expect("an arc");
    // The circle is drawn on the XY plane at the path's start: it is turned to face along it.
    let profile = Sketch::circle(2.)
        .expect("a profile")
        .moved(&Location::translation(20., 0., 0.).expect("finite location"))
        .expect("finite sketch placement");
    let part = profile.sweep(&path).expect("a sweep");
    volume_is(&part, 4. * PI * 10. * PI);
}

#[test]
fn a_frenet_frame_along_a_line_then_an_arc_sweeps_as_the_default_frame_does() {
    // Up the z axis for 10, then a quarter turn of radius 5 towards +x, in the XZ plane.
    let (length, radius) = (10., 5.);
    let path = Path::line(Point3::ZERO, Point3::new(0., 0., length))
        .and_then(|line| {
            line.then(
                &Path::arc(
                    Point3::new(radius, 0., length),
                    Vector3::Y,
                    Point3::new(0., 0., length),
                    90.,
                )
                .expect("an arc"),
            )
        })
        .expect("a line then an arc");
    let square = Sketch::rectangle(2., 2.).expect("a profile");
    for mode in [FrameMode::Frenet, FrameMode::RotationMinimizing] {
        let part = square.sweep_with(&path, mode).expect("a sweep");
        assert!(part.is_valid(), "{mode:?}: {:?}", part.validate());
        // By Pappus: the square's centre runs along the path.
        volume_is(&part, 4. * (length + radius * PI / 2.));
        // The sides in the arc's plane are each one plane along the line and round the arc; the
        // sides across it are planes along the line and cylinders round the arc; and two caps.
        let faces = part.faces();
        let count = |kind| {
            faces
                .iter()
                .filter(|f| f.kind(&part).ok() == Some(kind))
                .count()
        };
        assert_eq!(
            (
                faces.iter().count(),
                count(SurfaceKind::Plane),
                count(SurfaceKind::Cylinder)
            ),
            (8, 6, 2),
            "{mode:?}"
        );
    }
}

fn area_is(part: &Part, expected: f64) {
    let area = part.area().expect("every face has a domain");
    assert!(
        (area - expected).abs() <= INTEGRATED * expected,
        "{area} mm², expected {expected}"
    );
}

/// Asserts that `part` is valid, has no solid, and has `sheets` sheets of `faces` faces in all.
fn sheets_are(part: &Part, sheets: usize, faces: usize) {
    assert!(part.is_valid(), "{:?}", part.validate());
    assert_eq!(
        (part.num_solids(), part.num_sheets(), part.num_faces()),
        (0, sheets, faces)
    );
}

#[test]
fn open_extrusions_of_regions_apart_are_gathered_sheets() {
    let sketch = Sketch::rectangle(2., 2.)
        .and_then(|square| {
            square.fuse(&Sketch::circle(1.)?.moved(&Location::translation(5., 0., 0.)?)?)
        })
        .expect("a square and a circle apart");
    let part = sketch.extrude_open(3.).expect("the sides");
    sheets_are(&part, 2, 5);
    area_is(&part, 3. * (8. + 2. * PI));
    let solid = sketch.extrude(3.).expect("a solid");
    assert_eq!((solid.num_solids(), solid.num_sheets()), (2, 0));
}

#[test]
fn an_open_revolution_all_the_way_round_is_a_closed_sheet() {
    let ring = Sketch::rectangle(1., 3.)
        .and_then(|r| r.translated(1.5, 1.5))
        .expect("a 1 by 3 rectangle from 1 to 2 off the y axis");
    let axis = Axis::new(Point3::ZERO, Vector3::Y).expect("the y axis");
    let part = ring.revolve_open(&axis, 360.).expect("the sides");
    sheets_are(&part, 1, 4);
    area_is(&part, 24. * PI);
    let quarter = ring.revolve_open(&axis, 90.).expect("the sides");
    sheets_are(&quarter, 1, 4);
    area_is(&quarter, 6. * PI);
}

#[test]
fn open_sweeps_along_pieces_and_a_helix_have_no_caps() {
    let (length, radius) = (10., 5.);
    let path = Path::line(Point3::ZERO, Point3::new(0., 0., length))
        .and_then(|line| {
            line.then(&Path::arc(
                Point3::new(radius, 0., length),
                Vector3::Y,
                Point3::new(0., 0., length),
                90.,
            )?)
        })
        .expect("a line then an arc");
    let square = Sketch::rectangle(2., 2.).expect("a profile");
    let solid = square.sweep(&path).expect("a sweep");
    let part = square.sweep_open(&path).expect("the sides");
    sheets_are(&part, 1, solid.num_faces() - 2);
    area_is(&part, 8. * (length + radius * PI / 2.));

    let (radius, pitch, height) = (3., 2., 5.);
    let helix = Path::helix(pitch, height, radius, Point3::ZERO, Vector3::Z).expect("a helix");
    let start = helix.start().expect("a start");
    let wire = Sketch::circle(0.4)
        .and_then(|c| c.moved(&Location::translation(start.x, start.y, start.z)?))
        .expect("a wire");
    let tube = wire
        .sweep_open_with(&helix, FrameMode::Frenet)
        .expect("a tube");
    sheets_are(&tube, 1, 1);
    area_is(
        &tube,
        0.8 * PI * helix_length(radius, pitch, height / pitch),
    );
}

/// An L of legs 3 along x and 2 along y on the XY plane.
fn l_chain() -> Chain {
    Chain::polyline(&[
        Point2::new(0., 0.),
        Point2::new(3., 0.),
        Point2::new(3., 2.),
    ])
    .expect("an open L")
}

#[test]
fn an_open_chain_extruded_or_swept_along_a_line_is_two_rectangles() {
    let l = l_chain();
    assert_eq!(l.curves().expect("its curves").len(), 2);
    let part = l.extrude_open(5.).expect("the chain's sides");
    sheets_are(&part, 1, 2);
    area_is(&part, 25.);
    let path = Path::line(Point3::ZERO, Point3::new(0., 0., 5.)).expect("a line");
    let swept = l.sweep_open(&path).expect("the chain's sides");
    sheets_are(&swept, 1, 2);
    area_is(&swept, 25.);
}

#[test]
fn an_open_arc_revolved_is_by_pappus() {
    // The right half of the circle of radius 1 about (3, 0), turned about the y axis.
    let arc = Chain::from_curves(&[SketchCurve::Arc {
        centre: Point2::new(3., 0.),
        start: Point2::new(3., -1.),
        angle: 180.,
    }])
    .expect("a half circle");
    let axis = Axis::new(Point3::ZERO, Vector3::Y).expect("the y axis");
    let part = arc.revolve_open(&axis, 360.).expect("a band of a torus");
    sheets_are(&part, 1, 1);
    // The arc's length times the distance its centroid, 2 / pi out from its centre, goes round.
    area_is(&part, PI * 2. * PI * (3. + 2. / PI));
}

#[test]
fn an_open_loft_through_chains_is_its_sides() {
    let l = l_chain();
    let sections = [
        l.clone(),
        l.moved(&Location::translation(0., 0., 5.).expect("finite location"))
            .expect("finite chain placement"),
    ];
    let part = Part::loft_open_chains(&sections, LoftMatching::Length).expect("the sides");
    sheets_are(&part, 1, 2);
    area_is(&part, 25.);
}

#[test]
fn a_chain_refuses_curves_that_close_or_make_two_chains() {
    let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 0.)].map(|(x, y)| Point2::new(x, y));
    assert_eq!(
        Chain::polyline(&corners).map(|_| ()).map_err(|e| e.kind),
        Err(ErrorKind::InvalidArgument)
    );
    let apart = [
        SketchCurve::Line {
            start: Point2::new(0., 0.),
            end: Point2::new(1., 0.),
        },
        SketchCurve::Line {
            start: Point2::new(0., 2.),
            end: Point2::new(1., 2.),
        },
    ];
    assert_eq!(
        Chain::from_curves(&apart).map(|_| ()).map_err(|e| e.kind),
        Err(ErrorKind::InvalidArgument)
    );
}

#[test]
fn an_open_loft_is_its_sides() {
    let square = Sketch::rectangle(4., 6.).expect("a section");
    let sections = [
        square.clone(),
        square
            .moved(&Location::translation(0., 0., 5.).expect("finite location"))
            .expect("finite sketch placement"),
    ];
    let part = Part::loft_open(&sections, LoftMatching::Length).expect("the sides");
    sheets_are(&part, 1, 4);
    area_is(&part, 100.);
}

#[test]
fn a_loft_joins_its_sections_in_order() {
    let circle = Sketch::circle(2.).expect("a section");
    let part = Part::loft(
        &[
            circle.clone(),
            circle
                .moved(&Location::translation(0., 0., 10.).expect("finite location"))
                .expect("finite sketch placement"),
        ],
        LoftMatching::Length,
    )
    .expect("a loft");
    volume_is(&part, 40. * PI);
    let holed = Sketch::rectangle(6., 6.)
        .expect("a plate")
        .cut(&circle)
        .expect("a hole");
    let up = |s: &Sketch| {
        s.moved(&Location::translation(0., 0., 5.).expect("finite location"))
            .expect("finite sketch placement")
    };
    // The plate less the hole, which runs straight up.
    let part = Part::loft(&[holed.clone(), up(&holed)], LoftMatching::Length)
        .expect("sections with holes loft hole to hole");
    volume_is(&part, 5. * (36. - 4. * PI));
    let plain = Sketch::rectangle(6., 6.).expect("a plate");
    let error = Part::loft(&[holed, up(&plain)], LoftMatching::Length)
        .expect_err("sections with different numbers of holes");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn a_loft_matched_curve_to_curve_rules_a_slot_to_a_narrower_one_in_planes_and_cones() {
    let slot = |w: f64| {
        Sketch::slot(25., w)
            .expect("a slot")
            .rotated(90.)
            .expect("finite sketch motion")
    };
    let part = Part::loft(
        &[
            slot(34.225),
            slot(22.225)
                .moved(&Location::translation(0., 0., 6.).expect("finite location"))
                .expect("finite sketch placement"),
        ],
        LoftMatching::Curves,
    )
    .expect("a loft");
    let faces = part.faces();
    let count = |kind| {
        faces
            .iter()
            .filter(|f| f.kind(&part).ok() == Some(kind))
            .count()
    };
    assert_eq!(
        (count(SurfaceKind::Plane), count(SurfaceKind::Cone)),
        (4, 2)
    );
}

fn square_at(side: f64, z: f64) -> Sketch {
    Sketch::rectangle(side, side)
        .expect("a square")
        .moved(&Location::translation(0., 0., z).expect("finite location"))
        .expect("finite sketch placement")
}

#[test]
fn a_ruled_loft_is_frustums_between_its_sections() {
    let sections = [square_at(2., 0.), square_at(4., 1.), square_at(2., 2.)];
    let part = Part::loft_with(&sections, LoftMatching::Curves, LoftPath::Ruled).expect("a loft");
    // Two frustums of height 1 between squares of area 4 and 16: h (A + B + sqrt(AB)) / 3 each.
    volume_is(&part, 2. * (4. + 16. + 8.) / 3.);
    assert_eq!(part.num_faces(), 10);
    let smooth =
        Part::loft_with(&sections, LoftMatching::Curves, LoftPath::Smooth).expect("a loft");
    assert_eq!(smooth.num_faces(), 6);
}

/// The arc of `radius` about `(cx, 0, z)` from `-angle` to `angle` radians, as one NURBS curve of
/// `pieces` rational quadratics, each joined to the next by a double knot.
fn nurbs_arc(cx: f64, radius: f64, angle: f64, pieces: usize, z: f64) -> Path {
    let step = 2. * angle / pieces as f64;
    let w = (step / 2.).cos();
    let at = |r: f64, a: f64| Point3::new(cx + r * a.cos(), r * a.sin(), z);
    let mut points = vec![at(radius, -angle)];
    let mut weights = vec![1.];
    let mut knots = vec![0.; 3];
    for k in 0..pieces {
        let from = -angle + step * k as f64;
        points.extend([at(radius / w, from + step / 2.), at(radius, from + step)]);
        weights.extend([w, 1.]);
        let knot = (k + 1) as f64 / pieces as f64;
        knots.extend(std::iter::repeat_n(
            knot,
            if k + 1 == pieces { 3 } else { 2 },
        ));
    }
    Path::nurbs(2, &points, Some(&weights), &knots).expect("an arc")
}

#[test]
fn a_skin_through_nurbs_crescents_is_their_prism() {
    // The crescent between the circle of radius 10 about the origin and the one of radius 6 about
    // (10, 0), whose arcs meet at x = 8.2. Both arcs run from the corner below the x axis; the outer
    // turns more than half way round, in three pieces.
    let y = (100. - 8.2 * 8.2_f64).sqrt();
    let (inner, outer) = (y.atan2(8.2), y.atan2(8.2 - 10.));
    let crescent = |z: f64| {
        PathLoop::new(vec![
            nurbs_arc(0., 10., inner, 1, z),
            nurbs_arc(10., 6., outer, 3, z),
        ])
        .expect("a loop")
    };
    let skin = |z: f64, capped| {
        Part::skin(
            &[crescent(z), crescent(z + 5.)],
            LoftMatching::Curves,
            LoftPath::Ruled,
            capped,
        )
    };
    let part = skin(0., true).expect("a skin");
    // The circle of radius 6 less its lens with the circle of radius 10, 10 apart.
    let (d, r, big) = (10_f64, 6_f64, 10_f64);
    let lens = r * r * ((d * d + r * r - big * big) / (2. * d * r)).acos()
        + big * big * ((d * d + big * big - r * r) / (2. * d * big)).acos()
        - 0.5 * ((-d + r + big) * (d + r - big) * (d - r + big) * (d + r + big)).sqrt();
    let crescent_area = PI * r * r - lens;
    volume_is(&part, crescent_area * 5.);
    assert!(part.is_valid());
    assert_eq!(skin(0., false).expect("the sides").num_faces(), 2);
    // Standing on a cylinder of radius 10, touching it along the inner arc.
    let mut united = Part::cylinder(
        10.,
        10.,
        Some(&Location::translation(0., 0., 5.).expect("finite location")),
    )
    .expect("a cylinder");
    united
        .fuse(&skin(10., true).expect("a skin"))
        .expect("a union");
    volume_is(&united, PI * 1000. + crescent_area * 5.);
    assert_eq!(united.num_faces(), 7);
}

#[test]
fn a_skin_caps_a_loop_of_two_curves_out_of_a_plane_with_the_ruled_surface_between_them() {
    // A line along x and a cubic back over it, not in one plane with it. Each cap is a graph over
    // the plane z = 0, so the solid between it and its copy 3 higher has the area under the cubic,
    // 6/5, times 3 as its volume.
    let lune = |z: f64| {
        let at = |x, y, dz| Point3::new(x, y, z + dz);
        PathLoop::new(vec![
            Path::line(at(-1., 0., 0.), at(1., 0., 0.)).expect("a line"),
            Path::nurbs(
                3,
                &[
                    at(1., 0., 0.),
                    at(1., 1., 0.5),
                    at(-1., 1., -0.5),
                    at(-1., 0., 0.),
                ],
                None,
                &[0., 0., 0., 0., 1., 1., 1., 1.],
            )
            .expect("a cubic"),
        ])
        .expect("a loop")
    };
    let part = Part::skin(
        &[lune(0.), lune(3.)],
        LoftMatching::Curves,
        LoftPath::Ruled,
        true,
    )
    .expect("a skin");
    // The cap's pcurves are exact, so the volume is within the integration's accuracy.
    volume_is(&part, 3.6);
    assert!(part.is_valid());
}

#[test]
fn a_skin_caps_one_closed_curve_out_of_a_plane_with_the_coons_patch_of_its_quarters() {
    // A closed quadratic spline whose plan encloses 10/3, rising and falling as it goes round. Each
    // cap is a graph over the plane z = 0, so the solid between it and its copy 2 higher has 20/3
    // as its volume.
    let closed = |z: f64| {
        let at = |x, y, dz| Point3::new(x, y, z + dz);
        PathLoop::new(vec![
            Path::nurbs(
                2,
                &[
                    at(1., 0., 0.),
                    at(1., 1., 1.),
                    at(-1., 1., -1.),
                    at(-1., -1., 1.),
                    at(1., -1., -1.),
                    at(1., 0., 0.),
                ],
                None,
                &[0., 0., 0., 0.25, 0.5, 0.75, 1., 1., 1.],
            )
            .expect("a closed spline"),
        ])
        .expect("a loop")
    };
    let part = Part::skin(
        &[closed(0.), closed(2.)],
        LoftMatching::Curves,
        LoftPath::Ruled,
        true,
    )
    .expect("a skin");
    let mass = part.part().mass_properties().expect("a closed part");
    assert!(
        (mass.volume - 20. / 3.).abs() <= mass.volume_error,
        "{} mm³ (error {}), expected 20/3",
        mass.volume,
        mass.volume_error
    );
    assert!(part.is_valid());
}

/// The volume of `part` within the error its measurement gives.
fn measured_volume_is(part: &Part, expected: f64) {
    let mass = part.part().mass_properties().expect("a closed part");
    assert!(
        (mass.volume - expected).abs() <= mass.volume_error.max(INTEGRATED * expected),
        "{} mm³ (error {}), expected {expected}",
        mass.volume,
        mass.volume_error
    );
}

#[test]
fn a_skin_caps_a_loop_of_three_curves_out_of_a_plane_with_a_coons_triangle() {
    // Two lines and a cubic back to the start, bulging out of the plane of the lines. Moving the
    // cap 2 up sweeps twice its area in plan, 1297/2000 by Green's theorem, whatever its shape.
    let triangle = |z: f64| {
        let at = |x, y, dz| Point3::new(x, y, z + dz);
        PathLoop::new(vec![
            Path::line(at(0., 0., 0.), at(1., 0., 0.)).expect("a line"),
            Path::line(at(1., 0., 0.), at(0., 1., 0.)).expect("a line"),
            Path::nurbs(
                3,
                &[
                    at(0., 1., 0.),
                    at(-0.3, 0.6, 0.5),
                    at(-0.3, 0.3, -0.5),
                    at(0., 0., 0.),
                ],
                None,
                &[0., 0., 0., 0., 1., 1., 1., 1.],
            )
            .expect("a cubic"),
        ])
        .expect("a loop")
    };
    let part = Part::skin(
        &[triangle(0.), triangle(2.)],
        LoftMatching::Curves,
        LoftPath::Ruled,
        true,
    )
    .expect("a skin");
    measured_volume_is(&part, 2. * 1297. / 2000.);
    assert!(part.is_valid());
}

#[test]
fn a_skin_s_curved_cap_across_an_arc_has_exact_edges_in_its_parameters() {
    // A half circle and a cubic back under it along the x axis, rising and falling out of the
    // circle's plane. The cap and its copy 2 higher bound twice the half disc, π, to the accuracy of
    // integration alone: the cap's pcurves on its arc and cubic are exact, not fitted.
    let lune = |z: f64| {
        let at = |x, y, dz| Point3::new(x, y, z + dz);
        PathLoop::new(vec![
            Path::arc(at(0., 0., 0.), Vector3::Z, at(1., 0., 0.), 180.).expect("an arc"),
            Path::nurbs(
                3,
                &[
                    at(-1., 0., 0.),
                    at(-0.3, 0., 0.6),
                    at(0.3, 0., -0.6),
                    at(1., 0., 0.),
                ],
                None,
                &[0., 0., 0., 0., 1., 1., 1., 1.],
            )
            .expect("a cubic"),
        ])
        .expect("a loop")
    };
    let part = Part::skin(
        &[lune(0.), lune(2.)],
        LoftMatching::Curves,
        LoftPath::Ruled,
        true,
    )
    .expect("a skin");
    volume_is(&part, PI);
    assert!(part.is_valid());
}

#[test]
fn a_skin_caps_a_loop_of_five_lines_with_the_coons_patch_of_its_four_corners() {
    // Five lines round the square of z = x y, one corner in the middle of a straight side: the cap
    // is z = x y, and its copy 2 higher bounds a volume of 2.
    let pentagon = |z: f64| {
        let corners = [
            (0., 0., 0.),
            (1., 0., 0.),
            (1., 1., 1.),
            (0.5, 1., 0.5),
            (0., 1., 0.),
        ]
        .map(|(x, y, dz)| Point3::new(x, y, z + dz));
        PathLoop::new(
            (0..5)
                .map(|k| Path::line(corners[k], corners[(k + 1) % 5]).expect("a line"))
                .collect(),
        )
        .expect("a loop")
    };
    let part = Part::skin(
        &[pentagon(0.), pentagon(2.)],
        LoftMatching::Curves,
        LoftPath::Ruled,
        true,
    )
    .expect("a skin");
    volume_is(&part, 2.);
    assert!(part.is_valid());
}

#[test]
fn a_skin_caps_a_skew_loop_of_four_lines_with_its_coons_patch() {
    // The bilinear patch z = x y over the unit square, and its copy 2 higher: volume 2.
    let lines = |z: f64| {
        let corners = [
            Point3::new(0., 0., z),
            Point3::new(1., 0., z),
            Point3::new(1., 1., z + 1.),
            Point3::new(0., 1., z),
        ];
        (0..4)
            .map(|k| Path::line(corners[k], corners[(k + 1) % 4]).expect("a line"))
            .collect::<Vec<_>>()
    };
    let quad = |z: f64| PathLoop::new(lines(z)).expect("a loop");
    let part = Part::skin(
        &[quad(0.), quad(2.)],
        LoftMatching::Curves,
        LoftPath::Ruled,
        true,
    )
    .expect("a skin");
    volume_is(&part, 2.);
    assert!(part.is_valid());
    let error = Part::skin(
        &[
            quad(0.),
            PathLoop::new(lines(2.)[..3].to_vec()).expect("three lines"),
        ],
        LoftMatching::Curves,
        LoftPath::Ruled,
        true,
    )
    .expect_err("a section that is not closed");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn paths_join_and_an_arc_through_three_points_passes_through_them() {
    let arc = Path::arc_through(
        Point3::new(1., 0., 0.),
        Point3::new(0., 1., 0.),
        Point3::new(-1., 0., 0.),
    )
    .expect("an arc");
    let end = arc.end().expect("an end");
    assert!(
        (end - Point3::new(-1., 0., 0.)).length() <= ROUNDING,
        "{end:?}"
    );
    let polyline =
        Path::polyline(&[Point3::ZERO, Point3::X, Point3::new(1., 1., 0.)]).expect("a polyline");
    assert_eq!(polyline.pieces().len(), 2);
    let joined = polyline.then(&arc).expect("lines and an arc");
    assert_eq!(joined.pieces().len(), 3);
    let error = Path::line(Point3::X, Point3::X).expect_err("a line of no length");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn patterns_are_placed_as_build123ds_are() {
    // build123d: GridLocations(2, 3, 2, 3).
    let grid = Location::grid(2., 3., 2, 3)
        .expect("finite location")
        .iter()
        .map(Location::position)
        .collect::<Vec<_>>();
    assert_eq!(
        grid,
        [
            [-1., -3., 0.],
            [-1., 0., 0.],
            [-1., 3., 0.],
            [1., -3., 0.],
            [1., 0., 0.],
            [1., 3., 0.]
        ]
        .map(Point3::from)
    );
    // build123d: PolarLocations(5, 3, 30, 180): at 30, 90 and 150 degrees, each turned so.
    let polar = Location::polar(5., 3, 30., 180., true).expect("finite location");
    let second = polar[1];
    assert!((second.position() - Point3::new(0., 5., 0.)).length() <= ROUNDING);
    let turned_x = second.vector(Vector3::X);
    assert!((turned_x - Vector3::Y).length() <= ROUNDING, "{turned_x:?}");
    let unturned = Location::polar(5., 2, 0., 360., false).expect("finite location");
    assert!((unturned[1].position() - Point3::new(-5., 0., 0.)).length() <= ROUNDING);
    assert_eq!(unturned[1].vector(Vector3::X), Vector3::X);
    let mut plate = Part::cuboid(20., 20., 2., None).expect("a plate");
    let holes = Part::cylinder(1., 2., None)
        .expect("a pin")
        .placed_at(&Location::grid(10., 10., 2, 2).expect("finite location"))
        .expect("the independent tool placements accept");
    volume_is(
        &{
            plate.cut_all(&holes).expect("holes");
            plate
        },
        800. - 4. * 2. * PI,
    );
}

#[test]
fn a_sweep_along_a_path_with_a_corner_is_unsupported() {
    let path = Path::polyline(&[
        Point3::new(0., 0., 0.),
        Point3::new(0., 0., 10.),
        Point3::new(10., 0., 10.),
    ])
    .expect("a path with a corner");
    let error = Sketch::circle(1.)
        .expect("a circle")
        .sweep(&path)
        .expect_err("a corner in the path");
    assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
}

/// A helix's length: `turns` turns round a circle of `radius`, rising `pitch` each.
fn helix_length(radius: f64, pitch: f64, turns: f64) -> f64 {
    turns * golf_spaces::real::hypot(2. * PI * radius, pitch)
}

#[test]
fn a_profile_centred_on_a_helix_sweeps_its_area_times_the_helixs_length() {
    let (radius, pitch, height) = (3., 2., 5.);
    let helix = Path::helix(pitch, height, radius, Point3::ZERO, Vector3::Z).expect("a helix");
    let start = helix.start().expect("a start");
    let wire = Sketch::circle(0.4)
        .expect("a wire")
        .moved(&Location::translation(start.x, start.y, start.z).expect("finite location"))
        .expect("finite sketch placement");
    let length = helix_length(radius, pitch, height / pitch);
    let spring = wire
        .sweep_with(&helix, FrameMode::Frenet)
        .expect("a spring");
    assert!(spring.is_valid(), "{:?}", spring.validate());
    volume_is(&spring, 0.16 * PI * length);
    volume_is(&wire.sweep(&helix).expect("a spring"), 0.16 * PI * length);
    // A blade standing out from the axis, carried round it by the Frenet frame.
    let blade = Sketch::rectangle(1., 0.5)
        .expect("a blade")
        .placed_on(
            &Plane::new(
                start,
                Vector3::X,
                helix.start_direction().expect("a direction"),
            )
            .expect("a plane"),
        )
        .expect("finite plane placement");
    let vane = blade.sweep_with(&helix, FrameMode::Frenet).expect("a vane");
    assert!(vane.is_valid(), "{:?}", vane.validate());
    volume_is(&vane, 0.5 * length);
    // Turned about the path's start, a plane that misses it still misses it.
    let error = Sketch::circle(0.4)
        .expect("a wire")
        .moved(&Location::translation(start.x, start.y, start.z + 1.).expect("finite location"))
        .expect("finite sketch placement")
        .sweep(&helix)
        .expect_err("a profile off the path's start");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}

#[test]
fn a_sweep_along_a_helix_keeps_the_sketch_at_one_angle_to_its_axis() {
    // One turn of radius 10, so the helix leaves its end in the direction it leaves its start.
    let helix = Path::helix(30., 30., 10., Point3::ZERO, Vector3::Z).expect("a helix");
    let (start, end) = (
        helix.start().expect("a start"),
        helix.end().expect("an end"),
    );
    let leg = Path::line(
        end,
        end + 10. * helix.start_direction().expect("a direction"),
    )
    .expect("a straight leg");
    let bar = Sketch::rectangle(2., 2.)
        .and_then(|s| s.moved(&Location::translation(start.x, start.y, start.z)?))
        .expect("a square at the helix's start");
    let helices = |part: &Part| {
        part.edges()
            .iter()
            .filter(|e| e.kind(part).ok() == Some(golf_modelling_api::CurveKind::Helix))
            .count()
    };
    // Each corner of the square follows a helix about the axis. A frame that turns as little as
    // it can turns the square about the helix's tangent, so its corners follow no helix.
    let part = bar.sweep(&helix).expect("a bar along a helix");
    assert!(part.is_valid(), "{:?}", part.validate());
    assert_eq!(helices(&part), 4);
    let twisted = bar
        .sweep_with(&helix, FrameMode::RotationMinimizing)
        .expect("a bar turned about the helix's tangent");
    assert_eq!(helices(&twisted), 0);
    // Joined to a straight leg, the helix still carries the square in its own frame.
    let path = helix.then(&leg).expect("a helix then a line");
    let spring = bar.sweep(&path).expect("a bar along a helix and its leg");
    assert!(spring.is_valid(), "{:?}", spring.validate());
    assert_eq!(spring.num_solids(), 1);
    assert_eq!(helices(&spring), 4);
    let sides = bar.sweep_open(&helix).expect("the bar's sides");
    assert_eq!(helices(&sides), 4);
}

/// Asserts the path starts at `start` leaving along `direction`, and ends at `end`.
fn runs(path: &Path, start: Point3, direction: Vector3, end: Point3) {
    let found = [
        path.start().expect("a start"),
        path.start_direction().expect("a direction"),
        path.end().expect("an end"),
    ];
    for (found, expected) in found.into_iter().zip([start, direction.normalize(), end]) {
        assert!(
            (found - expected).length() <= ROUNDING,
            "{found:?}, expected {expected:?}"
        );
    }
}

#[test]
fn a_placed_helix_is_its_standard_one_moved() {
    // Two and a half turns of radius 2 rising 3 each: from (2, 0, 0) to (-2, 0, 7.5).
    let placement = (Location::translation(1., 2., 3.).expect("finite location")
        * Location::rotation(90., 30., 0.).expect("finite location"))
    .expect("finite product");
    let helix = Path::helix_placed(2., 3., 7.5, &placement).expect("a helix");
    runs(
        &helix,
        placement.point(Point3::new(2., 0., 0.)),
        placement.vector(Vector3::new(0., 4. * PI, 3.)),
        placement.point(Point3::new(-2., 0., 7.5)),
    );
}

#[test]
fn a_helix_about_an_axis_starts_towards_the_direction_given_across_it() {
    // A quarter turn about the z axis through (1, 1, 0), from (2, 2, 0) round to (0, 2, 1).
    let axis = Axis::new(Point3::new(1., 1., 0.), Vector3::new(0., 0., 2.)).expect("an axis");
    let helix =
        Path::helix_about(&axis, Vector3::new(1., 1., 5.), 2_f64.sqrt(), 4., 1.).expect("a helix");
    runs(
        &helix,
        Point3::new(2., 2., 0.),
        Vector3::new(-2. * PI, 2. * PI, 4.),
        Point3::new(0., 2., 1.),
    );
}

#[test]
fn build123ds_helix_starts_where_build123d_starts_it() {
    // Where build123d's `Helix(2, 6, 1, direction=d)` starts, for each direction `d`.
    let (r2, r13) = (2_f64.sqrt(), 13_f64.sqrt());
    let starts = [
        ([0., 0., 1.], [1., 0., 0.]),
        ([0., 0., -1.], [-1., 0., 0.]),
        ([1., 0., 0.], [0., 0., 1.]),
        ([-1., 0., 0.], [0., 0., -1.]),
        ([0., 1., 0.], [0., 0., 1.]),
        ([0., -1., 0.], [0., 0., -1.]),
        ([1., 1., 1.], [1. / r2, 0., -1. / r2]),
        ([1., 1., 0.], [1. / r2, -1. / r2, 0.]),
        ([-1., -1., 0.], [-1. / r2, 1. / r2, 0.]),
        ([1., 0., 1.], [1. / r2, 0., -1. / r2]),
        ([0., 1., 1.], [0., 1. / r2, -1. / r2]),
        ([1., 2., 3.], [0., 3. / r13, -2. / r13]),
        ([3., 2., 1.], [-2. / r13, 3. / r13, 0.]),
        ([2., 3., 1.], [3. / r13, -2. / r13, 0.]),
        ([-1., -2., 3.], [0., 3. / r13, 2. / r13]),
        ([-3., -2., -1.], [2. / r13, -3. / r13, 0.]),
    ];
    for (direction, start) in starts {
        let helix =
            Path::helix(2., 6., 1., Point3::ZERO, Vector3::from_array(direction)).expect("a helix");
        let found = helix.start().expect("a start");
        assert!(
            (found - Vector3::from_array(start)).length() <= ROUNDING,
            "{direction:?}: {found:?}, expected {start:?}"
        );
    }
    // Moved to its centre, and falling against its direction for a negative height.
    let raised = Path::helix(2., 6., 3., Point3::new(1., 2., 3.), Vector3::Z).expect("a helix");
    runs(
        &raised,
        Point3::new(4., 2., 3.),
        Vector3::new(0., 6. * PI, 2.),
        Point3::new(4., 2., 9.),
    );
    let falling = Path::helix(2., -6., 3., Point3::ZERO, Vector3::Z).expect("a helix");
    runs(
        &falling,
        Point3::new(3., 0., 0.),
        Vector3::new(0., -6. * PI, -2.),
        Point3::new(3., 0., -6.),
    );
    // A negative pitch turns it clockwise about its direction as it rises.
    let left = Path::helix(-2., 6.5, 3., Point3::ZERO, Vector3::Z).expect("a left-handed helix");
    runs(
        &left,
        Point3::new(3., 0., 0.),
        Vector3::new(0., -6. * PI, 2.),
        Point3::new(0., -3., 6.5),
    );
}

#[test]
fn a_helix_of_no_size_is_refused() {
    let z = Axis::new(Point3::ZERO, Vector3::Z).expect("an axis");
    let invalid = [
        Path::helix(2., 6., 0., Point3::ZERO, Vector3::Z),
        Path::helix(0., 6., 3., Point3::ZERO, Vector3::Z),
        Path::helix(2., 0., 3., Point3::ZERO, Vector3::Z),
        Path::helix(2., 6., 3., Point3::ZERO, Vector3::ZERO),
        Path::helix(2., 6., 3., Point3::new(f64::NAN, 0., 0.), Vector3::Z),
        Path::helix_tapered(
            2.,
            6.,
            3.,
            4.,
            Point3::new(0., f64::INFINITY, 0.),
            Vector3::Z,
        ),
        Path::helix_placed(
            f64::NAN,
            2.,
            6.,
            &Location::translation(0., 0., 0.).expect("finite location"),
        ),
        Path::helix_placed(
            3.,
            2.,
            f64::INFINITY,
            &Location::translation(0., 0., 0.).expect("finite location"),
        ),
        Path::helix_about(&z, Vector3::new(0., 0., -2.), 3., 2., 6.),
    ];
    for result in invalid {
        let error = result.expect_err("no helix");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

/// The length of a helix whose radius goes from `r0` to `r1` linearly in the angle over `turns`
/// turns, rising `pitch` each: the integral of `sqrt(r² + q²) dr / k` with `k` the radius's growth
/// per radian and `q² = k² + (pitch / 2π)²`.
fn tapered_helix_length(r0: f64, r1: f64, pitch: f64, turns: f64) -> f64 {
    let k = (r1 - r0) / (2. * PI * turns);
    let q2 = k * k + (pitch / (2. * PI)).powi(2);
    let primitive = |r: f64| {
        let root = (r * r + q2).sqrt();
        (r * root + q2 * golf_spaces::real::ln(r + root)) / 2.
    };
    (primitive(r1) - primitive(r0)) / k
}

#[test]
fn a_tapered_helix_runs_from_one_radius_to_the_other() {
    // Two and a half turns rising 2 each, from radius 3 at (3, 0, 0) to radius 2 at (-2, 0, 5).
    let (r0, r1, pitch, height) = (3., 2., 2., 5.);
    let taper = Path::helix_tapered(pitch, height, r0, r1, Point3::ZERO, Vector3::Z)
        .expect("a tapered helix");
    runs(
        &taper,
        Point3::new(r0, 0., 0.),
        Vector3::new((r1 - r0) / (5. * PI), r0, pitch / (2. * PI)),
        Point3::new(-r1, 0., height),
    );
    let placement = Location::translation(1., 2., 3.).expect("finite location");
    let placed = Path::helix_tapered_placed(r0, r1, pitch, height, &placement).expect("a helix");
    runs(
        &placed,
        placement.point(Point3::new(r0, 0., 0.)),
        Vector3::new((r1 - r0) / (5. * PI), r0, pitch / (2. * PI)),
        placement.point(Point3::new(-r1, 0., height)),
    );
    // Equal radii give the helix.
    assert_eq!(
        Path::helix_tapered(pitch, height, r0, r0, Point3::ZERO, Vector3::Z),
        Path::helix(pitch, height, r0, Point3::ZERO, Vector3::Z)
    );
    let z = Axis::new(Point3::ZERO, Vector3::Z).expect("an axis");
    assert_eq!(
        Path::helix_tapered_about(&z, Vector3::X, r0, r0, pitch, height),
        Path::helix_about(&z, Vector3::X, r0, pitch, height)
    );
    for result in [
        Path::helix_tapered(pitch, height, r0, 0., Point3::ZERO, Vector3::Z),
        Path::helix_tapered(pitch, height, f64::NAN, r1, Point3::ZERO, Vector3::Z),
        Path::helix_tapered_about(&z, Vector3::Z, r0, r1, pitch, height),
    ] {
        let error = result.expect_err("no helix");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

#[test]
fn a_circle_swept_along_a_tapered_helix_has_its_area_times_the_length() {
    let (r0, r1, pitch, height) = (3., 2., 2., 5.);
    let taper = Path::helix_tapered(pitch, height, r0, r1, Point3::ZERO, Vector3::Z)
        .expect("a tapered helix");
    let start = taper.start().expect("a start");
    let wire = Sketch::circle(0.4)
        .expect("a wire")
        .moved(&Location::translation(start.x, start.y, start.z).expect("finite location"))
        .expect("finite sketch placement");
    let length = tapered_helix_length(r0, r1, pitch, height / pitch);
    for spring in [
        wire.sweep(&taper).expect("a spring"),
        wire.sweep_with(&taper, FrameMode::Frenet)
            .expect("a Frenet frame carries a circle about the path"),
    ] {
        assert!(spring.is_valid(), "{:?}", spring.validate());
        volume_is(&spring, 0.16 * PI * length);
    }
    let blade = Sketch::rectangle(1., 0.5)
        .expect("a blade")
        .moved(&Location::translation(start.x, start.y, start.z).expect("finite location"))
        .expect("finite sketch placement")
        .sweep_with(&taper, FrameMode::Frenet)
        .expect("a Frenet frame along a tapered helix carries a rectangle");
    assert!(blade.is_valid(), "{:?}", blade.validate());
}

#[test]
fn a_spline_path_sweeps_a_profile_along_it() {
    // Through points on a line, the spline is that line.
    let straight = Path::spline(
        &[
            Point3::ZERO,
            Point3::new(0., 0., 3.),
            Point3::new(0., 0., 7.),
            Point3::new(0., 0., 10.),
        ],
        None,
    )
    .expect("a spline");
    let rod = Sketch::circle(1.)
        .expect("a rod")
        .sweep(&straight)
        .expect("a rod");
    volume_is(&rod, 10. * PI);
    // An arm bowed in the XZ plane, wide along y, as the pencil's clip is.
    let arm = Path::spline(
        &[
            Point3::ZERO,
            Point3::new(1., 0., -15.),
            Point3::new(3., 0., -36.),
            Point3::new(2., 0., -60.),
        ],
        Some([-Vector3::Z, -Vector3::Z]),
    )
    .expect("a spline");
    let section = Sketch::rectangle(0.6, 2.4)
        .expect("a section")
        .placed_on(&Plane::new(Point3::ZERO, Vector3::X, -Vector3::Z).expect("a plane"))
        .expect("finite plane placement");
    let clip = section.sweep(&arm).expect("an arm");
    assert!(clip.is_valid(), "{:?}", clip.validate());
    assert_eq!(clip.num_solids(), 1);
    // Its wide sides stay at y = ±1.2: planes, as the caps are.
    let planes = clip
        .faces()
        .iter()
        .filter(|f| f.kind(&clip).ok() == Some(golf_modelling_api::SurfaceKind::Plane))
        .count();
    assert_eq!(planes, 4);
    // The arm bends one way and then the other, so its principal normal turns over between.
    let error = section
        .sweep_with(&arm, FrameMode::Frenet)
        .expect_err("a Frenet frame through an inflection");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}

#[test]
fn a_translational_sweep_keeps_the_sketch_as_drawn_along_the_path() {
    // Bowed in the XZ plane, rising 12 along z; the sketch stays on the XY plane.
    let bowed = Path::spline(
        &[
            Point3::ZERO,
            Point3::new(2., 0., 4.),
            Point3::new(5., 0., 8.),
            Point3::new(6., 0., 12.),
        ],
        None,
    )
    .expect("a spline");
    let rectangle = Sketch::rectangle(2., 3.).expect("a rectangle");
    let part = rectangle.sweep_translated(&bowed).expect("a slanted prism");
    assert!(part.is_valid(), "{:?}", part.validate());
    volume_is(&part, 2. * 3. * 12.);
    // The sides from the lines along x are planes, as the caps are.
    let planes = part
        .faces()
        .iter()
        .filter(|f| f.kind(&part).ok() == Some(SurfaceKind::Plane))
        .count();
    assert_eq!(planes, 4);
    let rod = Sketch::circle(1.)
        .expect("a circle")
        .sweep_translated(&bowed)
        .expect("a slanted rod");
    volume_is(&rod, PI * 12.);
    let level = Path::line(Point3::ZERO, Point3::new(5., 0., 0.)).expect("a line");
    let error = rectangle
        .sweep_translated(&level)
        .expect_err("a path in the sketch's plane");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    let helix = Path::helix(2., 6., 3., Point3::ZERO, Vector3::Z).expect("a helix");
    let coil = rectangle
        .sweep_translated(&helix)
        .expect("a helix about the sketch's normal");
    assert!(coil.is_valid(), "{:?}", coil.validate());
    volume_is(&coil, 2. * 3. * 6.);
    // Leaning by θ = atan 0.05 from z, its height along z changes by at most 3 sin θ ≈ 0.15 a
    // radian as it turns, less than its rise of cos θ / π ≈ 0.318 a radian; after three whole
    // turns it ends 6 cos θ above its start.
    let lean = Vector3::new(0.05, 0., 1.);
    let leaning = Path::helix(2., 6., 3., Point3::ZERO, lean).expect("a helix");
    let coil = rectangle
        .sweep_translated(&leaning)
        .expect("a helix leaning a little from the sketch's normal");
    assert!(coil.is_valid(), "{:?}", coil.validate());
    volume_is(&coil, 2. * 3. * 6. / lean.length());
    // Leaning by 45°, it rises 1 / (π √2) ≈ 0.225 a radian, and its turning moves it up and down
    // along z by as much as 3 / √2 ≈ 2.12 a radian.
    let steep = Path::helix(2., 6., 3., Point3::ZERO, Vector3::new(1., 0., 1.)).expect("a helix");
    let error = rectangle
        .sweep_translated(&steep)
        .expect_err("a helix that dips as it turns about a leaning axis");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}

#[test]
fn an_open_translational_sweep_is_the_sides_without_the_ends() {
    let straight = Path::spline(&[0., 4., 8., 12.].map(|z| Point3::new(0., 0., z)), None)
        .expect("a spline on one line");
    let tube = Sketch::circle(1.)
        .expect("a circle")
        .sweep_translated_open(&straight)
        .expect("a tube");
    sheets_are(&tube, 1, 1);
    area_is(&tube, 2. * PI * 12.);
    // Bowed in the XZ plane, rising 12 along z: a line along x sweeps a plane whose area is its
    // length times the rise.
    let bowed = Path::spline(
        &[
            Point3::ZERO,
            Point3::new(2., 0., 4.),
            Point3::new(5., 0., 8.),
            Point3::new(6., 0., 12.),
        ],
        None,
    )
    .expect("a spline");
    let leg = Chain::polyline(&[Point2::new(0., 0.), Point2::new(3., 0.)]).expect("a line");
    let strip = leg.sweep_translated_open(&bowed).expect("a strip");
    sheets_are(&strip, 1, 1);
    area_is(&strip, 3. * 12.);
    sheets_are(
        &l_chain()
            .sweep_translated_open(&bowed)
            .expect("the L's sides"),
        1,
        2,
    );
    let sides = Sketch::rectangle(2., 3.)
        .expect("a rectangle")
        .sweep_translated_open(&bowed)
        .expect("a slanted tube");
    sheets_are(&sides, 1, 4);
    let level = Path::line(Point3::ZERO, Point3::new(5., 0., 0.)).expect("a line");
    let error = leg
        .sweep_translated_open(&level)
        .expect_err("a path in the chain's plane");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
}

#[test]
fn a_sketch_facing_back_along_the_path_is_swept_where_it_was_drawn() {
    // A trapezoid on the XY plane, wide side at y = -1, swept straight down: its centre of area,
    // nearer the wide side, stays where it was drawn.
    let (wide, high) = (4_f64, 2_f64);
    let narrow = wide - 2. * high / golf_spaces::real::tan(60_f64.to_radians());
    let centre_y = -high / 2. + high * (wide + 2. * narrow) / (3. * (wide + narrow));
    let area = high * (wide + narrow) / 2.;
    let trapezoid = Sketch::trapezoid(wide, high, 60., 60.).expect("a trapezoid");
    let down = [
        Point3::ZERO,
        Point3::new(0., 0., -5.),
        Point3::new(0., 0., -10.),
    ];
    for path in [
        Path::spline(&down, None).expect("a straight spline"),
        Path::line(down[0], down[2]).expect("a line"),
    ] {
        let part = trapezoid.sweep(&path).expect("a prism");
        volume_is(&part, area * 10.);
        let centre = part.centre().expect("a centre");
        assert!(
            (centre - Point3::new(0., centre_y, -5.)).length() <= ROUNDING,
            "{centre:?}"
        );
    }
}

#[test]
fn a_frenet_frame_along_a_spline_carries_a_circle_off_the_path() {
    let path = Path::spline(
        &[
            Point3::ZERO,
            Point3::new(1., 0., 5.),
            Point3::new(3., 0., 10.),
        ],
        None,
    )
    .expect("a spline");
    let plane = Plane::new(
        Point3::ZERO,
        Vector3::Y,
        path.start_direction().expect("a direction"),
    )
    .expect("a plane");
    let about = Sketch::circle(0.5)
        .expect("a wire")
        .placed_on(&plane)
        .expect("finite plane placement");
    assert!(about.sweep_with(&path, FrameMode::Frenet).is_ok());
    let off = about
        .translated(0.7, 0.)
        .expect("finite sketch motion")
        .sweep_with(&path, FrameMode::Frenet)
        .expect("a circle off the path");
    assert!(off.is_valid(), "{:?}", off.validate());
}
