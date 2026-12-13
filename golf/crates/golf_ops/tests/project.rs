/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! Curves projected onto faces and sheets trimmed along them, as CONTRACT.md's "Trimming by a
//! projected curve" section sets out.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::FRAC_PI_3;
use core::f64::consts::PI;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::Line;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Surface;
use golf_core::intersect::Projection;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_core::part::SheetKey;
use golf_core::part::TrackedId;
use golf_ops::FaceCut;
use golf_ops::OpError;
use golf_ops::TrimKeep;
use golf_ops::project_onto_faces;
use golf_ops::trim_sheet;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;

const TOLERANCE: f64 = 1e-6;

/// How far the lines of a projection reach either way.
const REACH: f64 = 100.;

/// How near a face's integrated area comes to its closed form, as a share of the area: the
/// integration's error, which is not rounding.
const AREA_SHARE: f64 = 1e-9;

/// How near the area of a face bounded by a fitted projection comes to its closed form, as a share
/// of the area: the projection's tolerance over the length of the cut, against an area of order 1.
const FITTED_AREA_SHARE: f64 = 1e-5;

fn line(from: Point3, to: Point3) -> Placed<Curve<Vector3>> {
    let (line, placement) = Line::between(&from, &to).expect("the ends differ");
    Placed::new(
        Curve::Line(line),
        Rigid::new(placement).expect("a finite placement"),
    )
}

/// The horizontal circle of `radius` about `centre`.
fn circle(centre: Point3, radius: f64) -> Placed<Curve<Vector3>> {
    let placement = Rigid::new(Isometry3::from_translation(centre)).expect("finite");
    Placed::new(
        Curve::Circle(Circle::full(radius).expect("a positive radius")),
        placement,
    )
}

fn along(direction: Vector3) -> Projection {
    Projection::Along {
        direction,
        reach: REACH,
    }
}

/// A sheet of one face over the rectangle `[u0, v0, u1, v1]` of `surface`'s parameters.
fn sheet_on(surface: Surface, rectangle: [f64; 4]) -> (Part, SheetKey) {
    let surface = Placed::new(surface, Rigid::new(Isometry3::IDENTITY).expect("finite"));
    let (part, _) = golf_ops::face_on_domain(surface, true, rectangle, TOLERANCE).expect("a sheet");
    let sheet = part.sheets().next().expect("one sheet").0;
    (part, sheet)
}

/// The square sheet from (0, 0, 0) to (4, 4, 0).
fn square() -> (Part, SheetKey) {
    sheet_on(Surface::Plane(Plane), [0., 0., 4., 4.])
}

/// A sheet of the cylinder of radius 1 about z, from the angle `from` to `to` and from z = 0 to
/// z = 2.
fn band(from: f64, to: f64) -> (Part, SheetKey) {
    let cylinder = Surface::Cylinder(Cylinder::new(1.).expect("a cylinder"));
    sheet_on(cylinder, [from, 0., to, 2.])
}

fn faces(part: &Part) -> Vec<FaceKey> {
    part.faces().map(|(k, _)| k).collect()
}

fn project(part: &Part, curve: &Placed<Curve<Vector3>>, projection: Projection) -> Vec<FaceCut> {
    let curve = curve.as_ref();
    project_onto_faces(
        part,
        &faces(part),
        curve,
        (0., curve.span()),
        projection,
        TOLERANCE,
    )
    .expect("the curve projects")
}

/// The areas of the part's faces, smallest first.
fn areas(part: &Part) -> Vec<f64> {
    let mut areas = part
        .faces()
        .map(|(k, _)| part.face(k).expect("a face").area().expect("a domain"))
        .collect::<Vec<_>>();
    areas.sort_by(f64::total_cmp);
    areas
}

fn assert_areas(part: &Part, expected: &[f64], share: f64) {
    let found = areas(part);
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for (&f, &e) in found.iter().zip(expected) {
        assert!(
            (f - e).abs() <= share * e,
            "areas {found:?}, not {expected:?}"
        );
    }
}

fn trimmed(part: &Part, sheet: SheetKey, cuts: &[FaceCut], keep: TrimKeep) -> Part {
    let mut part = part.fork().expect("the part forks").0;
    trim_sheet(&mut part, sheet, cuts, keep).expect("the sheet trims");
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.bodies().count(), 0);
    part
}

#[test]
fn a_square_sheet_trimmed_by_a_line_projected_along_z_keeps_the_rectangle_with_the_point() {
    let (part, sheet) = square();
    // The line runs past the square's sides at y = 0 and y = 4.
    let curve = line(Point3::new(1., -1., 5.), Point3::new(1., 5., 5.));
    let cuts = project(&part, &curve, along(-Vector3::Z));
    assert_eq!(cuts.len(), 1);
    let point = Point3::new(0.5, 2., 0.);
    let kept = trimmed(&part, sheet, &cuts, TrimKeep::Containing(point));
    assert_eq!(kept.sheets().count(), 1);
    assert_areas(&kept, &[4.], AREA_SHARE);
    let rest = trimmed(&part, sheet, &cuts, TrimKeep::NotContaining(point));
    assert_eq!(rest.sheets().count(), 1);
    assert_areas(&rest, &[12.], AREA_SHARE);
    let both = trimmed(&part, sheet, &cuts, TrimKeep::Both);
    assert_eq!(both.sheets().count(), 1);
    assert_areas(&both, &[4., 12.], AREA_SHARE);
}

#[test]
fn trimming_away_the_middle_of_a_sheet_keeps_each_side_as_a_sheet_the_first_its_own() {
    let (part, sheet) = square();
    // Lines across the square at x = 1 and x = 3; the middle strip has the point.
    let cuts = [1., 3.]
        .into_iter()
        .flat_map(|x| {
            let curve = line(Point3::new(x, -1., 5.), Point3::new(x, 5., 5.));
            project(&part, &curve, along(-Vector3::Z))
        })
        .collect::<Vec<_>>();
    assert_eq!(cuts.len(), 2);
    let mut kept = part.fork().expect("the part forks").0;
    let before = TrackedId {
        issuer: kept.key(),
        id: kept.stable_id(sheet).expect("the sheet is tracked"),
    };
    let (made, changes) = kept
        .edit(|op| {
            golf_ops::apply_trim_sheet(
                op,
                sheet,
                &cuts,
                TrimKeep::NotContaining(Point3::new(2., 2., 0.)),
            )
        })
        .expect("the sheet trims");
    assert_eq!(kept.validate(), vec![]);
    assert_eq!(made.len(), 2);
    assert_eq!(
        changes.sheet(sheet).expect("the sheet is of the part"),
        Some(made[0]),
        "the first is the sheet revised"
    );
    assert_eq!(kept.sheets().count(), 2);
    assert!(made.iter().all(|&s| kept.sheet(s).is_ok()));
    assert_areas(&kept, &[4., 4.], AREA_SHARE);
    assert_eq!(
        kept.resolve(before).expect("the sheet leads to its pieces"),
        made,
        "both pieces continue the sheet"
    );
}

#[test]
fn a_circle_projected_inside_a_face_trims_it_to_a_disc_or_a_face_with_a_hole() {
    let (part, sheet) = square();
    let centre = Point3::new(2., 2., 3.);
    let cuts = project(&part, &circle(centre, 1.), along(-Vector3::Z));
    let inside = Point3::new(2., 2., 0.);
    let disc = trimmed(&part, sheet, &cuts, TrimKeep::Containing(inside));
    assert_areas(&disc, &[PI], FITTED_AREA_SHARE);
    let holed = trimmed(&part, sheet, &cuts, TrimKeep::NotContaining(inside));
    assert_areas(&holed, &[16. - PI], FITTED_AREA_SHARE);
    let [face] = faces(&holed)[..] else {
        panic!("one face");
    };
    assert_eq!(holed.face(face).expect("the face").loops().len(), 2);
}

#[test]
fn a_cylinder_sheet_trimmed_by_a_line_keeps_the_side_with_the_point() {
    // Half a cylinder of radius 1, x >= 0. The line projects along -x to y = (z - 1) / 4 on it,
    // at the angle asin((z - 1) / 4), which is odd about z = 1: each side has area π.
    let (part, sheet) = band(-FRAC_PI_2, FRAC_PI_2);
    let curve = line(Point3::new(5., -0.5, -1.), Point3::new(5., 0.5, 3.));
    let cuts = project(&part, &curve, along(-Vector3::X));
    let point = Point3::new(1.2f64.cos(), -(1.2f64.sin()), 1.);
    let kept = trimmed(&part, sheet, &cuts, TrimKeep::Containing(point));
    assert_areas(&kept, &[PI], FITTED_AREA_SHARE);
    let both = trimmed(&part, sheet, &cuts, TrimKeep::Both);
    assert_areas(&both, &[PI, PI], FITTED_AREA_SHARE);
}

#[test]
fn a_line_whose_projection_misses_the_surface_past_the_sheet_trims_it_where_it_lands() {
    // The sheet spans y = ±sin(π/3) of a cylinder of radius 1; along -x, the line meets the
    // cylinder only where |y| < 1. It projects to the circle at z = 1, which halves the sheet.
    let (part, sheet) = band(-FRAC_PI_3, FRAC_PI_3);
    let curve = line(Point3::new(5., -3., 1.), Point3::new(5., 3., 1.));
    let cuts = project(&part, &curve, along(-Vector3::X));
    assert_eq!(cuts.len(), 1);
    let kept = trimmed(
        &part,
        sheet,
        &cuts,
        TrimKeep::Containing(Point3::new(1., 0., 0.5)),
    );
    let half = 2. * FRAC_PI_3;
    assert_areas(&kept, &[half], FITTED_AREA_SHARE);
}

#[test]
fn a_projection_onto_a_box_cuts_only_the_faces_it_meets_first_and_the_box_stays_valid() {
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    // Along -z the lines meet the top first, then the bottom.
    let curve = line(Point3::new(1., -1., 5.), Point3::new(1., 3., 5.));
    let cuts = project(&part, &curve, along(-Vector3::Z));
    assert_eq!(cuts.len(), 1);
    golf_ops::split_faces(&mut part, &cuts, TOLERANCE).expect("the top splits");
    assert_eq!(part.validate(), vec![]);
    assert_eq!(part.bodies().count(), 1);
    assert_areas(&part, &[2., 2., 4., 4., 4., 4., 4.], AREA_SHARE);
}

#[test]
fn trimming_a_bodys_face_is_refused_naming_into_sheet() {
    let (part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let curve = line(Point3::new(1., -1., 5.), Point3::new(1., 3., 5.));
    let cuts = project(&part, &curve, along(-Vector3::Z));
    // The box has no sheet; the cuts are checked before the sheet is.
    let (_, sheet) = square();
    let refused = trim_sheet(
        &mut part.fork().expect("the part forks").0,
        sheet,
        &cuts,
        TrimKeep::Containing(Point3::new(0.5, 1., 2.)),
    );
    match refused {
        Err(OpError::Invalid(message)) => assert!(message.contains("into_sheet"), "{message}"),
        other => panic!("refused naming into_sheet, not {other:?}"),
    }
}

#[test]
fn cuts_that_leave_a_sheet_in_one_piece_are_refused() {
    // The box as a sheet: a line across its top cuts only the top, and the walls still join the
    // two halves.
    let (mut part, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let body = part.bodies().next().expect("the box").0;
    let (sheets, _) = golf_ops::into_sheet(&mut part, body).expect("the box opens");
    let curve = line(Point3::new(1., -1., 5.), Point3::new(1., 3., 5.));
    let cuts = project(&part, &curve, along(-Vector3::Z));
    let refused = trim_sheet(
        &mut part.fork().expect("the part forks").0,
        sheets[0],
        &cuts,
        TrimKeep::Containing(Point3::new(0.5, 1., 2.)),
    );
    assert_eq!(
        refused.map(|_| ()),
        Err(OpError::Invalid("the cuts leave the sheet in one piece"))
    );
}

/// How far a cut's end past its face's edge is from where the curve crosses the edge: the run's
/// end is found within a step over which the curve moves about the tolerance, the cut reaches one
/// step further, and its pcurve is fitted within the tolerance.
const PAST_EDGE: f64 = 3. * TOLERANCE;

/// A sheet of the bilinear patch from (0, 0, 0) to (10, 10, 0), a surface whose edges are the
/// face's: the nearest point of a point past an edge is on that edge.
fn patch() -> (Part, SheetKey) {
    let knots =
        || golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("knots");
    // u-major: (0, 0), (0, 1), (1, 0), (1, 1).
    let corners = [(0., 0.), (0., 10.), (10., 0.), (10., 10.)];
    let net = golf_core::nurbs::SplineSurface::new(
        knots(),
        knots(),
        corners.map(|(x, y)| Point3::new(x, y, 0.)).to_vec(),
        None,
    )
    .expect("a patch");
    let surface = Surface::Nurbs(golf_core::geometry::NurbsSurface::new(net));
    sheet_on(surface, [0., 0., 1., 1.])
}

/// The ends in space of each cut, in order.
fn cut_ends(part: &Part, cuts: &[FaceCut]) -> Vec<[Point3; 2]> {
    cuts.iter()
        .map(|cut| {
            let surface = part
                .face(cut.face)
                .expect("a face of the part")
                .owned_surface()
                .expect("a surface");
            [cut.range.0, cut.range.1]
                .map(|u| surface.point(cut.curve.point(golf_core::geometry::Umm(u))))
        })
        .collect()
}

fn assert_near_point(found: Point3, expected: Point3, bound: f64) {
    assert!(
        (found - expected).length() <= bound,
        "{found:?}, not {expected:?}"
    );
}

#[test]
fn a_curve_passing_past_a_patch_s_edge_and_back_gives_a_cut_for_each_pass_to_its_nearest_points() {
    let (part, _) = patch();
    // The circle of radius 3 about (8, 5) at height 0.5, from (5, 5) round: it is past the edge
    // x = 10 where cos θ > 2/3, crossing it at y = 5 ∓ √5.
    let placement = Rigid::new(
        Isometry3::translation(8., 5., 0.5)
            * Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_z(PI)),
    )
    .expect("finite");
    let curve = Placed::new(
        Curve::Circle(Circle::full(3.).expect("a positive radius")),
        placement,
    );
    let cuts = project(&part, &curve, Projection::Nearest);
    let ends = cut_ends(&part, &cuts);
    let [first, second] = ends[..] else {
        panic!("two cuts, not {ends:?}");
    };
    let start = Point3::new(5., 5., 0.);
    let low = Point3::new(10., 5. - 5_f64.sqrt(), 0.);
    let high = Point3::new(10., 5. + 5_f64.sqrt(), 0.);
    // The circle turns anticlockwise from (5, 5), so it crosses the edge low first.
    assert_near_point(first[0], start, TOLERANCE);
    assert_near_point(first[1], low, PAST_EDGE);
    assert_near_point(second[0], high, PAST_EDGE);
    assert_near_point(second[1], start, TOLERANCE);
}

#[test]
fn a_line_across_a_patch_projected_to_its_nearest_points_ends_where_it_crosses_the_edges() {
    let (part, _) = patch();
    // From (-5, 2) to (15, 8) at height 0.5: over the patch from (0, 3.5) to (10, 6.5).
    let curve = line(Point3::new(-5., 2., 0.5), Point3::new(15., 8., 0.5));
    let cuts = project(&part, &curve, Projection::Nearest);
    let [[from, to]] = cut_ends(&part, &cuts)[..] else {
        panic!("one cut, not {cuts:?}");
    };
    assert_near_point(from, Point3::new(0., 3.5, 0.), PAST_EDGE);
    assert_near_point(to, Point3::new(10., 6.5, 0.), PAST_EDGE);
}

/// The rise of the twisted patch's corner (10, 10).
const TWIST: f64 = 3.;

/// A sheet of the twisted bilinear patch over the square from (0, 0) to (10, 10), whose height is
/// `TWIST * x * y / 100`.
fn twisted_patch() -> Part {
    let knots =
        || golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("knots");
    // u-major: (0, 0), (0, 1), (1, 0), (1, 1).
    let corners = [
        (0., 0., 0.),
        (0., 10., 0.),
        (10., 0., 0.),
        (10., 10., TWIST),
    ];
    let net = golf_core::nurbs::SplineSurface::new(
        knots(),
        knots(),
        corners.map(|(x, y, z)| Point3::new(x, y, z)).to_vec(),
        None,
    )
    .expect("a patch");
    let surface = Surface::Nurbs(golf_core::geometry::NurbsSurface::new(net));
    sheet_on(surface, [0., 0., 1., 1.]).0
}

#[test]
fn a_curve_on_a_twisted_patch_crossing_its_edges_projects_to_itself_ending_on_the_edges() {
    let part = twisted_patch();
    // Over the line from (-3, 1) to (12, 9) at the patch's height, a cubic in its `t`: it lies on
    // the surface past the patch too, so its nearest points are its own over the patch, which it
    // crosses from x = 0 at y = 2.6 to x = 10 at y = 23.8 / 3.
    let (start, step) = (Vector3::new(-3., 1., 0.), Vector3::new(15., 8., 0.));
    let point = |t: f64| {
        let flat = start + step * t;
        Vector3::new(flat.x, flat.y, TWIST * flat.x * flat.y / 100.)
    };
    let slope = |t: f64| {
        let flat = start + step * t;
        Vector3::new(
            step.x,
            step.y,
            TWIST * (step.x * flat.y + step.y * flat.x) / 100.,
        )
    };
    let controls = vec![
        point(0.),
        point(0.) + slope(0.) / 3.,
        point(1.) - slope(1.) / 3.,
        point(1.),
    ];
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false)
        .expect("knots");
    let nurbs = golf_core::nurbs::Spline::new(knots, controls, None).expect("a cubic");
    let curve = Placed::new(
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(nurbs).expect("a curve")),
        Rigid::new(Isometry3::IDENTITY).expect("finite"),
    );
    // A range that starts past the edge, where the nearest points turn along it, has no fit at the
    // default tolerance. `project_onto_faces` moves the range's ends back to where the nearest
    // points leave the edge, and this checks that the curve then projects at that tolerance.
    let tolerance = golf_core::part::BASE_TOLERANCE;
    let cuts = project_onto_faces(
        &part,
        &faces(&part),
        curve.as_ref(),
        (0., curve.as_ref().span()),
        Projection::Nearest,
        tolerance,
    )
    .expect("the curve projects");
    let [[from, to]] = cut_ends(&part, &cuts)[..] else {
        panic!("one cut, not {cuts:?}");
    };
    let at = |x: f64, y: f64| Point3::new(x, y, TWIST * x * y / 100.);
    assert_near_point(from, at(0., 2.6), tolerance);
    assert_near_point(to, at(10., 23.8 / 3.), tolerance);
    // Between its ends, the cut is on the line under the curve.
    let surface = part
        .face(cuts[0].face)
        .expect("a face of the part")
        .owned_surface()
        .expect("a surface");
    let across = Vector3::new(-step.y, step.x, 0.).normalize();
    for k in 1..8 {
        let u = cuts[0].range.1 * f64::from(k) / 8.;
        let on = surface.point(cuts[0].curve.point(golf_core::geometry::Umm(u)));
        let off = (on - start).dot(across);
        assert!(off.abs() <= tolerance, "{on:?} is {off} off the line");
    }
}

#[test]
fn a_tolerance_that_is_not_positive_and_finite_is_refused() {
    let (part, _) = square();
    let curve = line(Point3::new(1., -1., 5.), Point3::new(1., 5., 5.));
    let curve = curve.as_ref();
    for tolerance in [0., -TOLERANCE, f64::NAN, f64::INFINITY] {
        let result = project_onto_faces(
            &part,
            &faces(&part),
            curve,
            (0., curve.span()),
            along(-Vector3::Z),
            tolerance,
        );
        assert!(
            matches!(&result, Err(OpError::Tolerance(golf_spaces::ToleranceError(t))) if t.to_bits() == tolerance.to_bits()),
            "{result:?}"
        );
    }
}

#[test]
fn the_default_tolerance_projects_a_line_onto_the_square_as_the_base_tolerance_does() {
    let (part, _) = square();
    let curve = line(Point3::new(1., -1., 5.), Point3::new(1., 5., 5.));
    let curve = curve.as_ref();
    let projected = |tolerance: golf_spaces::Tolerance| {
        project_onto_faces(
            &part,
            &faces(&part),
            curve,
            (0., curve.span()),
            along(-Vector3::Z),
            tolerance,
        )
        .expect("the curve projects")
    };
    // The square's coordinates are small, so the default is golf's base tolerance.
    let base = golf_spaces::Tolerance::given(golf_core::part::BASE_TOLERANCE).expect("positive");
    let by_default = cut_ends(&part, &projected(golf_spaces::Tolerance::Default));
    assert_eq!(by_default, cut_ends(&part, &projected(base)));
    // The cut runs across the square at x = 1, from y = 0 to y = 4, reaching a step of about the
    // tolerance past each side.
    let [[from, to]] = by_default[..] else {
        panic!("one cut, not {by_default:?}");
    };
    let reach = 100. * golf_core::part::BASE_TOLERANCE;
    assert_near_point(from, Point3::new(1., 0., 0.), reach);
    assert_near_point(to, Point3::new(1., 4., 0.), reach);
}
