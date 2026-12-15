/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The translational sweep part of the contract in CONTRACT.md.

use core::f64::consts::FRAC_1_SQRT_2;
use core::f64::consts::FRAC_PI_4;
use core::f64::consts::PI;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Isometry;
use golf_core::geometry::Line;
use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_ops::OpError;
use golf_sketch::Region;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;

/// The refusal of a path that does not rise all along the profile's normal.
const NOT_RISING: &str = "a translational sweep's path must rise along the profile's normal at every point, or fall \
     at every point";

/// How near a result's volume, integrated over its faces, must be to the true volume, relative to
/// it.
const VOLUME: f64 = 1e-9;

fn region(sketch: &Sketch) -> Region {
    regions(&wires(sketch, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region")
}

/// A rectangle centred on the origin.
fn rectangle(x: f64, y: f64) -> Region {
    let c = [(-x, -y), (x, -y), (x, y), (-x, y)].map(|(a, b)| Point2::new(a / 2., b / 2.));
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&c);
    region(&sketch)
}

fn circle(radius: f64) -> Region {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.circle(Point2::ZERO, radius);
    region(&sketch)
}

/// The cubic Bézier curve with control points `points`.
fn bezier(points: [Point3; 4]) -> Placed<Curve<Vector3>> {
    let nurbs =
        golf_core::nurbs::Spline::bezier(points.to_vec()).expect("four points make a cubic");
    let (curve, back) =
        golf_core::geometry::NurbsCurve::standardised(nurbs).expect("the cubic has a length");
    Placed::new(
        Curve::Nurbs(curve),
        golf_spaces::Rigid::new(back).expect("a translation is rigid"),
    )
}

fn line(a: Point3, b: Point3) -> Placed<Curve<Vector3>> {
    let (line, isometry) = Line::between(&a, &b).expect("the ends are apart");
    Placed::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("the line's placement is rigid"),
    )
}

/// The rising path the tests sweep along, in the x and z plane: from the origin to (3, 0, 5).
fn rising() -> Placed<Curve<Vector3>> {
    bezier([
        Point3::new(0., 0., 0.),
        Point3::new(0., 0., 2.),
        Point3::new(1., 0., 4.),
        Point3::new(3., 0., 5.),
    ])
}

fn plane() -> Isometry<3> {
    Isometry3::IDENTITY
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
}

/// The kind of each face's surface, in key order.
fn kinds(part: &Part) -> Vec<&'static str> {
    part.faces()
        .map(|(_, f)| match *f.surface_local().as_geometry() {
            Surface::Plane(_) => "plane",
            Surface::Cylinder(_) => "cylinder",
            Surface::Extrusion(_) => "extrusion",
            Surface::Nurbs(_) => "nurbs",
            _ => "other",
        })
        .collect()
}

#[test]
fn a_rectangle_along_a_curve_keeps_its_area_in_every_slice() {
    let (part, _) = golf_ops::sweep_translated(&rectangle(2., 3.), &plane(), &[rising()])
        .expect("the path rises all along");
    check(&part, 2. * 3. * 5., 6, 12);
    // The path is in the x and z plane: the sides from lines along x are planes, those from lines
    // along y extrusions of the path across y.
    assert_eq!(
        kinds(&part),
        ["plane", "extrusion", "plane", "extrusion", "plane", "plane"]
    );
}

#[test]
fn an_open_sweep_keeps_the_sides_in_the_same_order_as_sheets() {
    let (part, _) = golf_ops::sweep_translated_open(
        golf_sketch::Profile::Region(&rectangle(2., 3.)),
        &plane(),
        &[rising()],
    )
    .expect("the path rises all along");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(
        (part.sheets().count(), part.bodies().count()),
        (1, 0),
        "one sheet of the outer loop's sides"
    );
    assert_eq!(kinds(&part), ["plane", "extrusion", "plane", "extrusion"]);
    // The rectangle's four edges at each end, and the four uprights.
    assert_eq!(part.edges().count(), 12);
}

#[test]
fn a_circle_along_a_curve_sweeps_a_nurbs_side() {
    let (part, _) = golf_ops::sweep_translated(&circle(2.), &plane(), &[rising()])
        .expect("the path rises all along");
    check(&part, PI * 4. * 5., 3, 2);
    assert_eq!(kinds(&part), ["nurbs", "plane", "plane"]);
}

#[test]
fn a_circle_along_a_straight_spline_is_a_cylinder() {
    let path = bezier([0., 1., 2., 3.].map(|z| Point3::new(0., 0., z)));
    let (part, _) = golf_ops::sweep_translated(&circle(2.), &plane(), &[path])
        .expect("the path rises all along");
    check(&part, PI * 4. * 3., 3, 2);
    assert_eq!(kinds(&part), ["cylinder", "plane", "plane"]);
}

#[test]
fn a_circle_along_a_slanted_line_is_an_extrusion_of_an_ellipse() {
    let path = line(Point3::ZERO, Point3::new(1., 0., 2.));
    let (part, _) = golf_ops::sweep_translated(&circle(2.), &plane(), &[path])
        .expect("the path rises all along");
    check(&part, PI * 4. * 2., 3, 2);
    assert_eq!(kinds(&part), ["extrusion", "plane", "plane"]);
}

#[test]
fn a_region_with_a_hole_falling_along_a_line_then_an_arc() {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[(-2., -2.), (2., -2.), (2., 2.), (-2., 2.)].map(|(x, y)| Point2::new(x, y)));
    sketch.circle(Point2::ZERO, 1.);
    let region = region(&sketch);
    assert_eq!(region.holes.len(), 1);
    // Down 2 along z, then an eighth of a turn about y, still falling, to depth 2 + 1 / sqrt(2).
    let down = line(Point3::ZERO, Point3::new(0., 0., -2.));
    let (arc, isometry) = Circle::from_centre(
        &Point3::new(1., 0., -2.),
        &Point3::new(0., 0., -2.),
        &Vector3::new(0., 0., -1.),
        FRAC_PI_4,
    )
    .expect("the arc is valid");
    let arc = Placed::new(
        Curve::Circle(arc),
        golf_spaces::Rigid::new(isometry).expect("the arc's placement is rigid"),
    );
    let (part, _) = golf_ops::sweep_translated(&region, &plane(), &[down, arc])
        .expect("the path falls all along");
    // Each of the 5 curves sweeps a face along each of the 2 pieces, and 2 caps.
    check(
        &part,
        (16. - PI) * (2. + FRAC_1_SQRT_2),
        12,
        4 * 3 + 4 * 2 + 3,
    );
}

#[test]
fn a_path_that_dips_is_refused() {
    // Rises overall, but falls from z = 5 towards z = -2 on the way.
    let path = bezier([
        Point3::new(0., 0., 0.),
        Point3::new(0., 0., 5.),
        Point3::new(1., 0., -2.),
        Point3::new(2., 0., 3.),
    ]);
    let refused = golf_ops::sweep_translated(&rectangle(2., 3.), &plane(), &[path]);
    assert_eq!(refused.map(|_| ()), Err(OpError::Invalid(NOT_RISING)));
}

#[test]
fn a_path_that_ends_level_with_its_start_is_refused() {
    let path = line(Point3::ZERO, Point3::new(4., 0., 0.));
    let refused = golf_ops::sweep_translated(&rectangle(2., 3.), &plane(), &[path]);
    assert_eq!(refused.map(|_| ()), Err(OpError::Invalid(NOT_RISING)));
}

#[test]
fn a_profile_along_a_helix_about_its_normal_keeps_its_area_in_every_slice() {
    // Up 2 over two turns, and down 2 for a helix placed upside down.
    let down = golf_spaces::Rigid::new(Isometry3::from_rotation(
        golf_spaces::Rotation3::from_rotation_x(PI),
    ))
    .expect("a turn is rigid");
    for (end_radius, placement) in [(1., golf_spaces::Rigid::IDENTITY), (2., down)] {
        let helix = Curve::helix_tapered(1., end_radius, 1., 2.).expect("the helix is valid");
        let path = Placed::new(helix, placement);
        for (region, area, corners) in [(rectangle(2., 3.), 6., 4), (circle(0.5), PI / 4., 1)] {
            let (part, _) =
                golf_ops::sweep_translated(&region, &plane(), std::slice::from_ref(&path))
                    .expect("the helix rises all along");
            let edges = 3 * corners - usize::from(corners == 1);
            check(&part, area * 2., corners + 2, edges);
        }
    }
}

#[test]
fn a_path_whose_pieces_do_not_join_or_that_is_empty_is_refused() {
    let sweep = |path: &[Placed<Curve<Vector3>>]| {
        golf_ops::sweep_translated(&rectangle(2., 3.), &plane(), path).map(|_| ())
    };
    let apart = [
        line(Point3::ZERO, Point3::new(0., 0., 1.)),
        line(Point3::new(0., 0., 1.1), Point3::new(0., 0., 2.)),
    ];
    assert_eq!(
        sweep(&apart),
        Err(OpError::Invalid(
            "a translational sweep's path pieces must join end to end"
        ))
    );
    assert_eq!(
        sweep(&[]),
        Err(OpError::Invalid("a translational sweep needs a path"))
    );
}

/// A helix of radius 1, or of radius 1 to 2, rising 1 a turn over two turns about z turned by
/// `lean` about x.
fn leaning_helix(end_radius: f64, lean: f64) -> Placed<Curve<Vector3>> {
    let turn = golf_spaces::Rigid::new(Isometry3::from_rotation(
        golf_spaces::Rotation3::from_rotation_x(lean),
    ))
    .expect("a turn is rigid");
    let helix = Curve::helix_tapered(1., end_radius, 1., 2.).expect("the helix is valid");
    Placed::new(helix, turn)
}

#[test]
fn a_profile_along_a_helix_about_a_leaning_axis_keeps_its_area_in_every_slice() {
    // Leaning 0.05 about x, the helix's height along z changes by at most radius · sin 0.05 ≤ 0.1
    // a radian as it turns, less than its rise of cos 0.05 / 2π ≈ 0.159 a radian; it ends
    // 2 cos 0.05 above its start.
    for end_radius in [1., 2.] {
        let path = leaning_helix(end_radius, 0.05);
        for (region, area, corners) in [(rectangle(2., 3.), 6., 4), (circle(0.5), PI / 4., 1)] {
            let (part, _) =
                golf_ops::sweep_translated(&region, &plane(), std::slice::from_ref(&path))
                    .expect("the helix rises all along");
            let edges = 3 * corners - usize::from(corners == 1);
            check(&part, area * 2. * 0.05_f64.cos(), corners + 2, edges);
        }
    }
}

#[test]
fn a_helix_whose_lean_makes_it_dip_is_refused() {
    // Leaning 0.3 about x, the height along z changes by up to sin 0.3 ≈ 0.296 a radian as the
    // helix turns, more than its rise of cos 0.3 / 2π ≈ 0.152 a radian.
    for end_radius in [1., 2.] {
        let refused = golf_ops::sweep_translated(
            &rectangle(2., 3.),
            &plane(),
            &[leaning_helix(end_radius, 0.3)],
        );
        assert_eq!(refused.map(|_| ()), Err(OpError::Invalid(NOT_RISING)));
    }
}

#[test]
fn a_helix_after_a_line_starts_where_the_line_ends() {
    // Up 1 along a line to the helix's start at (1, 0, 0), then 2 up the helix about z.
    let path = [
        line(Point3::new(1., 0., -1.), Point3::new(1., 0., 0.)),
        Placed::new(
            Curve::helix_tapered(1., 1., 1., 2.).expect("the helix is valid"),
            golf_spaces::Rigid::IDENTITY,
        ),
    ];
    let (part, _) = golf_ops::sweep_translated(&rectangle(2., 3.), &plane(), &path)
        .expect("the path rises all along");
    // Each of the 4 sides sweeps a face along each of the 2 pieces, and 2 caps; 4 edges round each
    // of the 3 ends of the pieces, and 4 up each piece.
    check(&part, 6. * 3., 10, 20);
}

/// The vertices of `part`, each once, in key order.
fn vertices(part: &Part) -> Vec<Point3> {
    part.vertices()
        .map(|(v, _)| {
            part.vertex_query(v)
                .expect("the vertex exists")
                .point()
                .expect("placed vertex")
                .raw()
        })
        .collect()
}

#[test]
fn a_profile_on_a_tilted_plane_far_away_follows_a_path_that_starts_elsewhere() {
    // A plane turned about two axes and moved far from the origin; the path starts off it.
    let turn =
        golf_spaces::Rotation3::from_rotation_z(0.4) * golf_spaces::Rotation3::from_rotation_x(0.7);
    let plane = Isometry3::from_parts(Vector3::new(3e5, -2e5, 1e5), turn);
    let start = Point3::new(3e5 + 40., -2e5 - 30., 1e5 + 20.);
    // The path in the plane's own axes: up 5 along its normal, and across it on the way.
    let path = bezier(
        [
            Vector3::new(0., 0., 0.),
            Vector3::new(0., 0., 2.),
            Vector3::new(1., 0.5, 4.),
            Vector3::new(3., 1., 5.),
        ]
        .map(|local| start + turn * local),
    );
    let travel = turn * Vector3::new(3., 1., 5.);
    let size = 4e5;
    for (region, area, corners) in [(rectangle(2., 3.), 6., 4), (circle(2.), PI * 4., 1)] {
        let (part, _) = golf_ops::sweep_translated(&region, &plane, std::slice::from_ref(&path))
            .expect("the path rises all along");
        let faces = corners + 2;
        let edges = 3 * corners - usize::from(corners == 1);
        check(&part, area * 5., faces, edges);
        // The start cap is the region where the plane puts it; the end cap is that moved by the
        // path from its start to its end.
        let at_start = region
            .outer
            .curves
            .iter()
            .map(|c| {
                let p = c.ends()[0];
                plane * Point3::new(p.x, p.y, 0.)
            })
            .collect::<Vec<_>>();
        let expected = at_start
            .iter()
            .copied()
            .chain(at_start.iter().map(|p| *p + travel))
            .collect::<Vec<_>>();
        let found = vertices(&part);
        assert_eq!(found.len(), expected.len());
        for e in &expected {
            assert!(
                found
                    .iter()
                    .any(|p| (*p - *e).length() <= golf_spaces::rounding::of(size)),
                "no vertex at {e:?} among {found:?}"
            );
        }
    }
}

#[test]
fn a_path_whose_control_points_dip_but_which_rises_is_swept() {
    // The control points fall from z = 2 to z = 1.9, but the curve rises all along: its height's
    // derivative, 3 (2 (1 - t)^2 - 0.2 t (1 - t) + 1.8 t^2), is positive.
    let path = bezier([
        Point3::new(0., 0., 0.),
        Point3::new(1., 0., 2.),
        Point3::new(2., 0., 1.9),
        Point3::new(3., 0., 3.7),
    ]);
    let (part, _) = golf_ops::sweep_translated(&rectangle(2., 3.), &plane(), &[path])
        .expect("the curve rises all along");
    check(&part, 2. * 3. * 3.7, 6, 12);
}
