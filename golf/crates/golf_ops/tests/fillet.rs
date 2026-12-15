/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The fillets and chamfers part of the contract in CONTRACT.md.

mod common;

use core::f64::consts::PI;

use common::edit_fork;
use golf_core::mesh::Tolerance;
use golf_core::part::EdgeKey;
use golf_core::part::Entity as PartEntity;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_core::part::Reason;
use golf_ops::OpError;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;

/// How near a result's volume, integrated over its faces, must be to the true volume, relative to
/// it.
const VOLUME: f64 = 1e-9;
/// How far a blend's radius may be from the fillet's, by rounding.
const RADIUS_ROUNDING: f64 = 1e-12;

fn check(part: &Part, volume: f64, faces: usize, edges: usize) {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let mass = part.mass_properties().expect("every face has a domain");
    assert!(
        (mass.volume - volume).abs() <= VOLUME * volume,
        "the volume is {}, not {volume}",
        mass.volume
    );
    assert_eq!((part.faces().count(), part.edges().count()), (faces, edges));
    let mesh = common::whole_mesh(part, &Tolerance::new(0.05, 0.3)).expect("the part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

/// The edges whose two ends `keep` accepts.
fn edges(part: &Part, keep: impl Fn(Point3, Point3) -> bool) -> Vec<EdgeKey> {
    part.edges()
        .filter(|(_, rec)| {
            let [a, b] = rec.ends().map(|v| {
                part.vertex_query(v)
                    .expect("the vertex exists")
                    .point()
                    .expect("placed vertex")
                    .raw()
            });
            keep(a, b)
        })
        .map(|(e, _)| e)
        .collect()
}

fn cube() -> Part {
    golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0
}

#[test]
fn rounding_every_edge_of_a_box_closes_each_corner_with_a_sphere() {
    let part = cube();
    let all = edges(&part, |_, _| true);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &all, 1.)).expect("the edges round");
    // Each edge loses (1 - π/4) along 8, and each corner a cube of 1 less an eighth of a ball.
    check(&round, 896. + 24. * PI + 4. * PI / 3., 26, 48);
}

#[test]
fn rounding_a_boxs_upright_edges_ends_each_blend_on_the_top_and_bottom() {
    let part = golf_ops::cuboid(10., 20., 5.).expect("the box is valid").0;
    let upright = edges(&part, |a, b| a.x == b.x && a.y == b.y);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &upright, 2.)).expect("the edges round");
    check(&round, 1000. - 20. * (4. - PI), 10, 24);
}

#[test]
fn rounding_a_boxs_top_edges_mitres_them_at_the_corners() {
    let part = cube();
    let top = edges(&part, |a, b| a.z == 10. && b.z == 10.);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &top, 1.)).expect("the edges round");
    // Each edge loses (1 - π/4) along 8; each corner keeps the square of what each profile keeps at
    // each height, 1 - s², which is 2/3 of its unit cube.
    check(&round, 1000. - 32. + 8. * PI - 4. / 3., 10, 20);
}

#[test]
fn bevelling_a_boxs_top_edges_mitres_them_at_the_corners() {
    let part = cube();
    let top = edges(&part, |a, b| a.z == 10. && b.z == 10.);
    let (bevel, _) =
        edit_fork(&part, |target| golf_ops::chamfer(target, &top, 1.)).expect("the edges bevel");
    check(&bevel, 1000. - 20. + 4. / 3., 10, 20);
}

#[test]
fn bevelling_every_edge_of_a_box_closes_each_corner_with_a_triangle() {
    let part = cube();
    let all = edges(&part, |_, _| true);
    let (bevel, _) =
        edit_fork(&part, |target| golf_ops::chamfer(target, &all, 1.)).expect("the edges bevel");
    // Each edge loses half of 1 along 8; each corner keeps a + b + c ≥ 2 of its unit cube.
    check(&bevel, 1000. - 48. - 8. * 5. / 6., 26, 48);
}

/// An L of a 10 × 10 square less a 6 × 6 one at a corner, extruded 5, its inner edge upright at
/// (4, 4).
fn l_shape() -> Part {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let c = [
        p(0., 0.),
        p(10., 0.),
        p(10., 4.),
        p(4., 4.),
        p(4., 10.),
        p(0., 10.),
    ];
    extruded(&polygon(&c))
}

#[test]
fn rounding_an_inner_edge_adds_material() {
    let part = l_shape();
    let inner = edges(&part, |a, b| {
        a.x == 4. && a.y == 4. && b.x == 4. && b.y == 4.
    });
    assert_eq!(inner.len(), 1);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &inner, 2.)).expect("the edge rounds");
    check(&round, 320. + 5. * (4. - PI), 9, 21);
}

#[test]
fn a_radius_too_large_for_the_faces_is_refused() {
    let part = cube();
    let all = edges(&part, |_, _| true);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &all, 6.)).map(|_| ()),
        Err(OpError::Invalid(
            "a blend too large for the edges beside it"
        ))
    );
}

/// The sketch of the polygon through `corners`.
fn polygon(corners: &[Point2]) -> Sketch {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(corners);
    sketch
}

/// The part the sketch's curves bound, extruded 5 up from the plane z = 0.
fn extruded(sketch: &Sketch) -> Part {
    let region = regions(&wires(sketch, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 5.)
        .expect("it extrudes")
        .0
}

/// A 10 × 5 rectangle closed by a half circle of radius 5 on its far side, extruded 5.
fn d_shape() -> Part {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let mut d = Sketch::new(SketchSurface::XY);
    d.segment(p(0., 0.), p(10., 0.));
    d.segment(p(10., 0.), p(10., 5.));
    d.arc(p(5., 5.), p(10., 5.), PI).expect("the arc turns");
    d.segment(p(0., 5.), p(0., 0.));
    extruded(&d)
}

#[test]
fn edges_where_the_faces_meet_tangentially_are_left_as_they_are() {
    // The D's upright edges: two corners, and two where its sides run into the half circle.
    let part = d_shape();
    let upright = edges(&part, |a, b| a.x == b.x && a.y == b.y);
    assert_eq!(upright.len(), 4);
    let (round, _) = edit_fork(&part, |target| golf_ops::fillet(target, &upright, 1.))
        .expect("the corners round");
    // The D's 250 + 62.5π, less (1 - π/4) at each corner, 5 high.
    check(&round, 240. + 65. * PI, 8, 18);
    let smooth = edges(&part, |a, b| a.x == b.x && a.y == b.y && a.y == 5.);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &smooth, 1.)).map(|_| ()),
        Err(OpError::Invalid("no edges to blend"))
    );
}

/// The front top edge of the D shape, along y = 0 at z = 5.
fn front(part: &Part) -> Vec<EdgeKey> {
    edges(part, |a, b| {
        a.y == 0. && b.y == 0. && a.z == 5. && b.z == 5.
    })
}

#[test]
fn a_blend_beside_an_arc_keeps_the_arc() {
    let part = d_shape();
    let front = front(&part);
    assert_eq!(front.len(), 1);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &front, 1.)).expect("the edge rounds");
    // The D's 250 + 62.5π, less (1 - π/4) along 10.
    check(&round, 240. + 65. * PI, 7, 15);
    let (bevel, _) =
        edit_fork(&part, |target| golf_ops::chamfer(target, &front, 1.)).expect("the edge bevels");
    check(&bevel, 245. + 62.5 * PI, 7, 15);
    // Two runs give the same part.
    let (again, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &front, 1.)).expect("the edge rounds");
    let volume = |b: &Part| b.mass_properties().expect("every face has a domain").volume;
    assert_eq!(volume(&again), volume(&round));
    assert_eq!(again.validate(), Vec::<Issue>::new());
}

#[test]
fn a_blend_keeps_the_tolerances_of_what_it_does_not_rebuild() {
    let mut part = d_shape();
    // The arc along the top, which the blend does not reach.
    let mut arc = edges(&part, |a, b| {
        a.z == 5. && b.z == 5. && a.y == 5. && b.y == 5.
    });
    assert_eq!(arc.len(), 1);
    {
        let (_, changes) = part
            .edit(|operation| {
                let mut edit = operation.batch()?;
                let edge = edit.edge(arc[0])?;
                edit.raise_edge_tolerance(edge, 1e-5, Reason::Gap)?;
                edit.materialize()?;
                Ok::<_, golf_core::part::OperationError>(())
            })
            .expect("the tolerance edit accepts");
        arc[0] = changes
            .edge(arc[0])
            .expect("the map is valid")
            .expect("the arc remains");
    }
    let front = front(&part);
    golf_ops::fillet(&mut part, &front, 1.).expect("the edge rounds");
    assert_eq!(
        part.edge(arc[0]).expect("the arc is kept").tolerance(),
        1e-5
    );
}

#[test]
fn every_coedge_a_blend_makes_or_rebuilds_has_a_pcurve_where_it_is_exact() {
    let part = cube();
    let top = edges(&part, |a, b| a.z == 10. && b.z == 10.);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &top, 1.)).expect("the edges round");
    // Lines and arcs on planes, and lines, circles and ellipses on cylinders; a cap's edges are
    // built on its plane, which gives their pcurves.
    assert_eq!(missing_pcurves(&round), 0);
}

/// How many coedges have no pcurve and an edge not built on their face's surface.
fn missing_pcurves(part: &Part) -> usize {
    part.faces()
        .flat_map(|(_, f)| f.loops().iter().flatten().map(move |c| (f, c)))
        .filter(|(f, c)| {
            let on_face = match part
                .edge(c.edge_key())
                .expect("the edge exists")
                .curve_local()
            {
                golf_core::geometry::SpaceCurveRef::OnSurface { surface, .. } => {
                    surface.same_geometry(&f.surface_local())
                }
                golf_core::geometry::SpaceCurveRef::Free(_) => false,
            };
            c.pcurve.is_none() && !on_face
        })
        .count()
}

#[test]
fn a_blend_across_a_slot_is_refused() {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let c = [
        p(0., 0.),
        p(10., 0.),
        p(10., 10.),
        p(6., 10.),
        p(6., 3.),
        p(4., 3.),
        p(4., 10.),
        p(0., 10.),
    ];
    let part = extruded(&polygon(&c));
    let front = edges(&part, |a, b| {
        a.y == 0. && b.y == 0. && a.z == 5. && b.z == 5.
    });
    assert_eq!(front.len(), 1);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &front, 4.)).map(|_| ()),
        Err(OpError::Unsupported(
            "a blend reaching another feature of the face"
        ))
    );
}

#[test]
fn rounding_edges_between_faces_at_sixty_and_a_hundred_and_twenty_degrees() {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let (cos, sin) = (0.5, 3f64.sqrt() / 2.);
    let c = [
        p(0., 0.),
        p(10., 0.),
        p(10. + 5. * cos, 5. * sin),
        p(5. * cos, 5. * sin),
    ];
    let part = extruded(&polygon(&c));
    let upright = edges(&part, |a, b| {
        a.x == b.x && a.y == b.y && a.y == 0. && (a.x == 0. || a.x == 10.)
    });
    assert_eq!(upright.len(), 2);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &upright, 1.)).expect("the edges round");
    // A corner of angle α loses cot(α/2) - (π - α)/2 for a radius of 1: √3 - π/3 at 60° and
    // 1/√3 - π/6 at 120°.
    let root3 = 3f64.sqrt();
    check(&round, 5. * (24. * root3 - 1. / root3 + PI / 2.), 8, 18);
}

#[test]
fn rounding_a_concave_corner_of_three_edges_closes_it_with_a_sphere() {
    let mut part = cube();
    let notch = common::placed(
        &golf_ops::cuboid(5., 5., 5.).expect("the box is valid").0,
        &Isometry3::translation(5., 5., 5.),
    );
    golf_ops::boolean(&mut part, &notch, golf_ops::BooleanOp::Cut).expect("the notch cuts");
    let inner = Point3::new(5., 5., 5.);
    let concave = edges(&part, |a, b| a == inner || b == inner);
    assert_eq!(concave.len(), 3);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &concave, 1.)).expect("the edges round");
    // Each edge adds (1 - π/4) along its 4 past the corner's cube, and the corner its cube of 1
    // less an eighth of a ball.
    check(&round, 875. + 12. * (1. - PI / 4.) + (1. - PI / 6.), 13, 30);
}

#[test]
fn bevelling_an_inner_edge_adds_a_triangle_along_it() {
    let part = l_shape();
    let inner = edges(&part, |a, b| {
        a.x == 4. && a.y == 4. && b.x == 4. && b.y == 4.
    });
    let (bevel, _) =
        edit_fork(&part, |target| golf_ops::chamfer(target, &inner, 2.)).expect("the edge bevels");
    check(&bevel, 320. + 5. * 2., 9, 21);
}

#[test]
fn an_inner_upright_round_and_one_top_round_close_through_the_smooth_wall() {
    let part = l_shape();
    let chosen = edges(&part, |a, b| {
        let upright = a.x == 4. && a.y == 4. && b.x == 4. && b.y == 4.;
        let top = a.z == 5. && b.z == 5. && a.y == 4. && b.y == 4.;
        upright || (top && (a.x == 4. || b.x == 4.))
    });
    assert_eq!(chosen.len(), 2);
    let (round, _) = edit_fork(&part, |target| golf_ops::fillet(target, &chosen, 1.))
        .expect("the concave and convex rounds meet the smooth wall");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!(
        round.vertices().count() + round.faces().count(),
        round.edges().count() + 2
    );
    let mesh =
        common::whole_mesh(&round, &Tolerance::new(0.05, 0.3)).expect("the rounded corner meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

#[test]
fn blends_that_are_not_supported_or_invalid_are_refused() {
    let d = d_shape();
    let arc = edges(&d, |a, b| a.z == 5. && b.z == 5. && a.y == 5. && b.y == 5.);
    let right = edges(&d, |a, b| {
        a.x == 10. && b.x == 10. && a.z == 5. && b.z == 5.
    });
    let beside_arc = edges(&d, |a, b| {
        a.x == 10. && b.x == 10. && a.y == 5. && b.y == 5.
    });
    let fillet = |part: &Part, edges: &[EdgeKey], radius: f64| {
        edit_fork(part, |target| golf_ops::fillet(target, edges, radius)).map(|_| ())
    };
    // An arc alone, whose ends no other chosen edge carries on from, ends on flat ends square to
    // it; the side, which runs on into the arc's face smoothly, leaves through that face.
    assert_eq!(fillet(&d, &arc, 1.), Ok(()));
    assert_eq!(fillet(&d, &right, 1.), Ok(()));
    // Where the side runs into the arc there is no corner to blend.
    assert_eq!(
        fillet(&d, &beside_arc, 1.),
        Err(OpError::Invalid("no edges to blend"))
    );
    assert_eq!(
        fillet(&d, &right, 0.),
        Err(OpError::Invalid("a fillet needs a positive radius"))
    );
    assert_eq!(
        edit_fork(&d, |target| golf_ops::chamfer(target, &right, -1.)).map(|_| ()),
        Err(OpError::Invalid("a chamfer needs a positive distance"))
    );
}

/// The region a blend of a whole circle adds or removes, in the half plane through the circle's
/// axis, as its area and its first moment about the axis: by Pappus, the volume it turns through is
/// 2π times the moment.
#[derive(Clone, Copy, Debug)]
struct Corner {
    area: f64,
    moment: f64,
}

impl Corner {
    fn volume(&self) -> f64 {
        2. * PI * self.moment
    }

    fn triangle(a: Point2, b: Point2, c: Point2) -> Self {
        let area = (b - a).perp_dot(c - a).abs() / 2.;
        Self {
            area,
            moment: area * (a.x + b.x + c.x) / 3.,
        }
    }

    /// Between the corner `x` of two sides, the points `t0` and `t1` where a ball of radius `r`
    /// centred at `o` touches them, and the ball's arc between those points.
    fn rounded(x: Point2, t0: Point2, o: Point2, t1: Point2, r: f64) -> Self {
        let kite = [Self::triangle(x, t0, o), Self::triangle(x, o, t1)];
        let half = (t0 - o).angle_to(t1 - o).abs() / 2.;
        let sector_area = half * r * r;
        let towards = (x - o).normalize();
        let sector_x = o.x + towards.x * 2. * r * golf_spaces::real::sin(half) / (3. * half);
        Self {
            area: kite[0].area + kite[1].area - sector_area,
            moment: kite[0].moment + kite[1].moment - sector_area * sector_x,
        }
    }
}

/// A plate 40 × 30 × 10 with a hole of radius 6 through its middle.
fn plate_with_hole() -> Part {
    let mut plate = golf_ops::cuboid(40., 30., 10.)
        .expect("the plate is valid")
        .0;
    let pin = common::placed(
        &golf_ops::cylinder(6., 20.).expect("the pin is valid").0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(20., 15., -5.)),
    );
    golf_ops::boolean(&mut plate, &pin, golf_ops::BooleanOp::Cut).expect("the hole is cut");
    plate
}

/// The edges that are whole loops, whose two ends are one vertex, and whose vertex `keep` accepts.
fn rings(part: &Part, keep: impl Fn(Point3) -> bool) -> Vec<EdgeKey> {
    edges(part, |a, b| a == b && keep(a))
}

/// The names of the kinds of the faces' surfaces, in key order.
fn kinds(part: &Part) -> Vec<&'static str> {
    part.faces().map(|(f, _)| kinds_of(part, f)).collect()
}

fn kinds_of(part: &Part, f: golf_core::part::FaceKey) -> &'static str {
    use golf_core::geometry::Surface;
    match part
        .face(f)
        .expect("the face exists")
        .surface_local()
        .geometry
        .as_ref()
    {
        Surface::Plane(_) => "plane",
        Surface::Cylinder(_) => "cylinder",
        Surface::Cone(_) => "cone",
        Surface::Torus(_) => "torus",
        Surface::Sphere(_) => "sphere",
        Surface::Revolution(_) => "revolution",
        _ => "other",
    }
}

fn sorted(mut names: Vec<&'static str>) -> Vec<&'static str> {
    names.sort();
    names
}

fn sorted_kinds(part: &Part) -> Vec<&'static str> {
    sorted(kinds(part))
}

#[test]
fn rounding_both_rims_of_a_hole_through_a_plate_makes_a_torus_at_each() {
    let plate = plate_with_hole();
    let rims = rings(&plate, |_| true);
    assert_eq!(rims.len(), 2);
    let (round, record) =
        edit_fork(&plate, |target| golf_ops::fillet(target, &rims, 1.5)).expect("the rims round");
    let (big, r) = (6., 1.5);
    // The material outside the hole loses its corner at each rim.
    let corner = Corner::rounded(
        Point2::new(big, 0.),
        Point2::new(big + r, 0.),
        Point2::new(big + r, -r),
        Point2::new(big, -r),
        r,
    );
    check(&round, 12000. - 360. * PI - 2. * corner.volume(), 9, 16);
    assert_eq!(missing_pcurves(&round), 0);
    // Each torus comes from the rim it rounds.
    let mut from = record
        .sources
        .iter()
        .filter(|(e, _)| matches!(e, PartEntity::Face(f) if kinds_of(&round, *f) == "torus"))
        .map(|(_, s)| (s.part, s.key))
        .collect::<Vec<_>>();
    from.sort();
    let mut expected = rims
        .iter()
        .map(|&e| (record.input, PartEntity::Edge(e)))
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(from, expected);
    assert_eq!(
        sorted_kinds(&round),
        [
            "cylinder", "plane", "plane", "plane", "plane", "plane", "plane", "torus", "torus"
        ]
    );
}

#[test]
fn rounding_a_cylinders_rim_makes_a_torus_or_a_turned_arc_where_the_ball_reaches_past_the_axis() {
    // A large radius (2 on 3.6) and one that nearly uses up the end (0.6 on 0.65).
    for (big, r, surface) in [
        (3.6, 1., "torus"),
        (3.6, 2., "revolution"),
        (0.65, 0.6, "revolution"),
    ] {
        let height = 5.;
        let part = golf_ops::cylinder(big, height)
            .expect("the cylinder is valid")
            .0;
        let top = rings(&part, |p| p.z == height);
        let (round, _) =
            edit_fork(&part, |target| golf_ops::fillet(target, &top, r)).expect("the rim rounds");
        let corner = Corner::rounded(
            Point2::new(big, 0.),
            Point2::new(big - r, 0.),
            Point2::new(big - r, -r),
            Point2::new(big, -r),
            r,
        );
        check(&round, PI * big * big * height - corner.volume(), 4, 3);
        assert_eq!(
            sorted_kinds(&round),
            sorted(vec!["cylinder", "plane", "plane", surface])
        );
    }
}

#[test]
fn rounding_the_rim_where_a_boss_meets_a_plate_adds_material() {
    let mut plate = golf_ops::cuboid(10., 10., 2.)
        .expect("the plate is valid")
        .0;
    let boss = common::placed(
        &golf_ops::cylinder(2., 5.).expect("the boss is valid").0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(5., 5., 1.)),
    );
    golf_ops::boolean(&mut plate, &boss, golf_ops::BooleanOp::Fuse).expect("the boss is fused");
    let foot = rings(&plate, |p| p.z == 2.);
    assert_eq!(foot.len(), 1);
    let (round, _) =
        edit_fork(&plate, |target| golf_ops::fillet(target, &foot, 1.)).expect("the foot rounds");
    let corner = Corner::rounded(
        Point2::new(2., 0.),
        Point2::new(3., 0.),
        Point2::new(3., 1.),
        Point2::new(2., 1.),
        1.,
    );
    check(&round, 200. + 4. * PI * 4. + corner.volume(), 9, 15);
}

#[test]
fn rounding_a_cones_rim_meets_the_cone_at_its_slant() {
    // A cone of radius 2 at the bottom and 1 at the top, 3 high: its side leans in by the angle
    // whose tangent is 1/3 from upright.
    let part = golf_ops::cone(2., 1., 3.).expect("the cone is valid").0;
    let bottom = rings(&part, |p| p.z == 0.);
    let r = 0.5;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &bottom, r)).expect("the rim rounds");
    // In the half plane the corner is at (2, 0), between the bottom running in along -x and the
    // side running up along (-1, 3); the ball's centre is on the bisector, r above the bottom.
    let x = Point2::new(2., 0.);
    let up = Point2::new(-1., 3.).normalize();
    let inward = Point2::new(-1., 0.);
    let half = inward.angle_to(up).abs() / 2.;
    let along = r / golf_spaces::real::tan(half);
    let corner = Corner::rounded(
        x,
        x + inward * along,
        x + (inward + up).normalize() * (r / golf_spaces::real::sin(half)),
        x + up * along,
        r,
    );
    let cone = PI * 3. * (4. + 2. + 1.) / 3.;
    check(&round, cone - corner.volume(), 4, 3);
    assert_eq!(sorted_kinds(&round), ["cone", "plane", "plane", "torus"]);
}

#[test]
fn bevelling_a_holes_rims_and_a_cylinders_rim_makes_cones() {
    let plate = plate_with_hole();
    let rims = rings(&plate, |_| true);
    let (bevelled, _) =
        edit_fork(&plate, |target| golf_ops::chamfer(target, &rims, 1.)).expect("the rims bevel");
    let corner = Corner::triangle(
        Point2::new(6., 0.),
        Point2::new(7., 0.),
        Point2::new(6., -1.),
    );
    check(&bevelled, 12000. - 360. * PI - 2. * corner.volume(), 9, 16);
    assert_eq!(kinds(&bevelled).iter().filter(|k| **k == "cone").count(), 2);
    let part = golf_ops::cylinder(3., 5.).expect("the cylinder is valid").0;
    let top = rings(&part, |p| p.z == 5.);
    let (bevelled, _) =
        edit_fork(&part, |target| golf_ops::chamfer(target, &top, 1.)).expect("the rim bevels");
    let corner = Corner::triangle(
        Point2::new(3., 0.),
        Point2::new(2., 0.),
        Point2::new(3., -1.),
    );
    check(&bevelled, 45. * PI - corner.volume(), 4, 3);
}

#[test]
fn rounding_circles_and_lines_together_rounds_the_circles_first() {
    let plate = plate_with_hole();
    let mut chosen = rings(&plate, |_| true);
    chosen.extend(edges(&plate, |a, b| a != b && a.x == b.x && a.y == b.y));
    assert_eq!(chosen.len(), 6);
    let (round, _) = edit_fork(&plate, |target| golf_ops::fillet(target, &chosen, 1.5))
        .expect("the edges round");
    let (big, r) = (6., 1.5);
    let corner = Corner::rounded(
        Point2::new(big, 0.),
        Point2::new(big + r, 0.),
        Point2::new(big + r, -r),
        Point2::new(big, -r),
        r,
    );
    let upright = 4. * 10. * r * r * (1. - PI / 4.);
    check(
        &round,
        12000. - 360. * PI - 2. * corner.volume() - upright,
        13,
        28,
    );
}

#[test]
fn circles_whose_blends_leave_no_room_or_reach_the_axis_are_refused() {
    let plate = plate_with_hole();
    let rims = rings(&plate, |_| true);
    // Two blends of 6 along a wall 10 high.
    assert_eq!(
        edit_fork(&plate, |target| golf_ops::fillet(target, &rims, 6.)).map(|_| ()),
        Err(OpError::Invalid(
            "a blend too large for the faces beside it"
        ))
    );
    let part = golf_ops::cylinder(1., 5.).expect("the cylinder is valid").0;
    let top = rings(&part, |p| p.z == 5.);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &top, 1.5)).map(|_| ()),
        Err(OpError::Unsupported("a blend that reaches its axis"))
    );
    // Past the far rim of the side, which is not blended.
    assert_eq!(
        edit_fork(&part, |target| golf_ops::chamfer(target, &top, 0.9)).map(|_| ()),
        Ok(())
    );
    let tall = golf_ops::cylinder(3., 1.).expect("the cylinder is valid").0;
    let top = rings(&tall, |p| p.z == 1.);
    assert_eq!(
        edit_fork(&tall, |target| golf_ops::fillet(target, &top, 1.5)).map(|_| ()),
        Err(OpError::Invalid(
            "a blend too large for the faces beside it"
        ))
    );
}

#[test]
fn rounding_a_plates_upright_edges_keeps_the_way_its_faces_run_round_a_hole() {
    let plate = plate_with_hole();
    let upright = edges(&plate, |a, b| a != b && a.x == b.x && a.y == b.y);
    let (round, _) = edit_fork(&plate, |target| golf_ops::fillet(target, &upright, 1.5))
        .expect("the edges round");
    check(
        &round,
        12000. - 360. * PI - 4. * 10. * 1.5 * 1.5 * (1. - PI / 4.),
        11,
        26,
    );
}

#[test]
fn rounding_the_rim_where_a_cone_meets_a_plate_adds_material_at_the_cones_slant() {
    let mut plate = golf_ops::cuboid(10., 10., 2.)
        .expect("the plate is valid")
        .0;
    // From z = 1, so its radius where it leaves the plate's top is 2 - 1/3.
    let boss = common::placed(
        &golf_ops::cone(2., 1., 3.).expect("the cone is valid").0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(5., 5., 1.)),
    );
    golf_ops::boolean(&mut plate, &boss, golf_ops::BooleanOp::Fuse).expect("the cone is fused");
    let foot = rings(&plate, |p| p.z == 2.);
    assert_eq!(foot.len(), 1);
    let r = 0.5;
    let (round, _) =
        edit_fork(&plate, |target| golf_ops::fillet(target, &foot, r)).expect("the foot rounds");
    let x = Point2::new(5. / 3., 0.);
    let up = Point2::new(-1., 3.).normalize();
    let outward = Point2::new(1., 0.);
    let half = outward.angle_to(up).abs() / 2.;
    let along = r / golf_spaces::real::tan(half);
    let corner = Corner::rounded(
        x,
        x + outward * along,
        x + (outward + up).normalize() * (r / golf_spaces::real::sin(half)),
        x + up * along,
        r,
    );
    let above = PI * 2. * (25. / 9. + 5. / 3. + 1.) / 3.;
    check(&round, 200. + above + corner.volume(), 9, 15);
    let kinds = sorted_kinds(&round);
    assert_eq!(
        kinds.iter().filter(|k| **k == "torus").count(),
        1,
        "{kinds:?}"
    );
}

#[test]
fn rounding_a_cones_wide_rim_meets_the_cone_down_its_slant() {
    // Radius 1 at the bottom and 2 at the top, 3 high: the top rim is the wide one.
    let part = golf_ops::cone(1., 2., 3.).expect("the cone is valid").0;
    let top = rings(&part, |p| p.z > 2.9);
    assert_eq!(top.len(), 1);
    let r = 0.5;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &top, r)).expect("the rim rounds");
    let x = Point2::new(2., 0.);
    let down = Point2::new(-1., -3.).normalize();
    let inward = Point2::new(-1., 0.);
    let half = inward.angle_to(down).abs() / 2.;
    let along = r / golf_spaces::real::tan(half);
    let corner = Corner::rounded(
        x,
        x + inward * along,
        x + (inward + down).normalize() * (r / golf_spaces::real::sin(half)),
        x + down * along,
        r,
    );
    check(
        &round,
        PI * 3. * (1. + 2. + 4.) / 3. - corner.volume(),
        4,
        3,
    );
    assert_eq!(sorted_kinds(&round), ["cone", "plane", "plane", "torus"]);
}

#[test]
fn bevelling_a_cones_rim_and_a_concave_foot() {
    let part = golf_ops::cone(2., 1., 3.).expect("the cone is valid").0;
    let bottom = rings(&part, |p| p.z == 0.);
    let d = 0.5;
    let (bevelled, _) =
        edit_fork(&part, |target| golf_ops::chamfer(target, &bottom, d)).expect("the rim bevels");
    let x = Point2::new(2., 0.);
    let up = Point2::new(-1., 3.).normalize();
    let corner = Corner::triangle(x, x + Point2::new(-d, 0.), x + up * d);
    check(&bevelled, PI * 3. * 7. / 3. - corner.volume(), 4, 3);
    assert_eq!(sorted_kinds(&bevelled), ["cone", "cone", "plane", "plane"]);
    // A chamfer of a concave edge adds material.
    let mut plate = golf_ops::cuboid(10., 10., 2.)
        .expect("the plate is valid")
        .0;
    let boss = common::placed(
        &golf_ops::cylinder(2., 5.).expect("the boss is valid").0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(5., 5., 1.)),
    );
    golf_ops::boolean(&mut plate, &boss, golf_ops::BooleanOp::Fuse).expect("the boss is fused");
    let foot = rings(&plate, |p| p.z == 2.);
    let (bevelled, _) =
        edit_fork(&plate, |target| golf_ops::chamfer(target, &foot, 1.)).expect("the foot bevels");
    let corner = Corner::triangle(
        Point2::new(2., 0.),
        Point2::new(3., 0.),
        Point2::new(2., 1.),
    );
    check(&bevelled, 200. + 16. * PI + corner.volume(), 9, 15);
}

#[test]
fn a_circles_blend_that_reaches_another_loop_of_its_face_is_refused() {
    // A small hole 8 from the big hole's axis, inside the band a fillet of 3 takes from the top.
    let mut plate = plate_with_hole();
    let small = common::placed(
        &golf_ops::cylinder(0.5, 20.).expect("the pin is valid").0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(28., 15., -5.)),
    );
    golf_ops::boolean(&mut plate, &small, golf_ops::BooleanOp::Cut).expect("the hole is cut");
    let big_top = rings(&plate, |p| p.z == 10. && (p.x - 28.).abs() > 1.);
    assert_eq!(big_top.len(), 1);
    assert_eq!(
        edit_fork(&plate, |target| golf_ops::fillet(target, &big_top, 3.)).map(|_| ()),
        Err(OpError::Unsupported(
            "a blend reaching another feature of the face"
        ))
    );
    // A fillet that stops short of it is fine.
    assert!(edit_fork(&plate, |target| golf_ops::fillet(target, &big_top, 1.)).is_ok());
}

/// A `w` × `d` rectangle about the origin with its corners rounded to radius `r`, extruded 5.
fn rounded_rectangle(w: f64, d: f64, r: f64) -> Part {
    let p = Point2::new;
    let (x, y) = (w / 2., d / 2.);
    let mut s = Sketch::new(SketchSurface::XY);
    s.segment(p(-x + r, -y), p(x - r, -y));
    s.arc(p(x - r, -y + r), p(x - r, -y), PI / 2.)
        .expect("the arc turns");
    s.segment(p(x, -y + r), p(x, y - r));
    s.arc(p(x - r, y - r), p(x, y - r), PI / 2.)
        .expect("the arc turns");
    s.segment(p(x - r, y), p(-x + r, y));
    s.arc(p(-x + r, y - r), p(-x + r, y), PI / 2.)
        .expect("the arc turns");
    s.segment(p(-x, y - r), p(-x, -y + r));
    s.arc(p(-x + r, -y + r), p(-x, -y + r), PI / 2.)
        .expect("the arc turns");
    extruded(&s)
}

/// The edges whose two ends are at height `z`.
fn at_height(part: &Part, z: f64) -> Vec<EdgeKey> {
    edges(part, |a, b| a.z == z && b.z == z)
}

#[test]
fn rounding_the_top_of_a_rounded_rectangle_runs_cylinders_and_tori_round_it() {
    let (w, d, big, r) = (20., 12., 3., 1.);
    let part = rounded_rectangle(w, d, big);
    let top = at_height(&part, 5.);
    assert_eq!(top.len(), 8);
    let (round, record) =
        edit_fork(&part, |target| golf_ops::fillet(target, &top, r)).expect("the top rounds");
    // Along the straight edges each loses r²(1 − π/4); round the corners, the corner region
    // turned a quarter about each corner's axis, four quarters making a whole turn.
    let straight = 2. * (w - 2. * big) + 2. * (d - 2. * big);
    let corner = Corner::rounded(
        Point2::new(big, 0.),
        Point2::new(big - r, 0.),
        Point2::new(big - r, -r),
        Point2::new(big, -r),
        r,
    );
    let prism = 5. * (w * d - (4. - PI) * big * big);
    check(
        &round,
        prism - straight * r * r * (1. - PI / 4.) - corner.volume(),
        18,
        40,
    );
    assert_eq!(missing_pcurves(&round), 0);
    assert_eq!(
        sorted_kinds(&round),
        sorted([vec!["cylinder"; 8], vec!["plane"; 6], vec!["torus"; 4]].concat())
    );
    // Each blend comes from the edge it rounds.
    let made = |f: &golf_core::part::FaceKey| record.made.contains(&PartEntity::Face(*f));
    let mut from = record
        .sources
        .iter()
        .filter(|(e, _)| matches!(e, PartEntity::Face(f) if made(f)))
        .map(|(_, s)| (s.part, s.key))
        .collect::<Vec<_>>();
    from.sort();
    let mut expected = top
        .iter()
        .map(|&e| (record.input, PartEntity::Edge(e)))
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(from, expected);
}

#[test]
fn bevelling_the_top_of_a_rounded_rectangle_runs_planes_and_cones_round_it() {
    let (w, d, big, c) = (20., 12., 3., 1.);
    let part = rounded_rectangle(w, d, big);
    let top = at_height(&part, 5.);
    let (bevelled, _) =
        edit_fork(&part, |target| golf_ops::chamfer(target, &top, c)).expect("the top bevels");
    let straight = 2. * (w - 2. * big) + 2. * (d - 2. * big);
    let corner = Corner::triangle(
        Point2::new(big, 0.),
        Point2::new(big - c, 0.),
        Point2::new(big, -c),
    );
    let prism = 5. * (w * d - (4. - PI) * big * big);
    check(
        &bevelled,
        prism - straight * c * c / 2. - corner.volume(),
        18,
        40,
    );
    assert_eq!(missing_pcurves(&bevelled), 0);
}

#[test]
fn rounding_a_rounded_rectangle_by_its_corners_radius_closes_each_corner_with_a_sphere() {
    let (w, d, big) = (20., 12., 3.);
    let r = big;
    let part = rounded_rectangle(w, d, big);
    let top = at_height(&part, 5.);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &top, r)).expect("the top rounds");
    // As for a smaller radius, but the ball's centre is on each corner's axis: the corner's blend
    // is a part of a sphere, which meets the top at one point, so the top has no arcs.
    let straight = 2. * (w - 2. * big) + 2. * (d - 2. * big);
    let corner = Corner::rounded(
        Point2::new(big, 0.),
        Point2::new(big - r, 0.),
        Point2::new(big - r, -r),
        Point2::new(big, -r),
        r,
    );
    let prism = 5. * (w * d - (4. - PI) * big * big);
    check(
        &round,
        prism - straight * r * r * (1. - PI / 4.) - corner.volume(),
        18,
        36,
    );
    assert_eq!(missing_pcurves(&round), 0);
    assert_eq!(
        sorted_kinds(&round),
        sorted([vec!["cylinder"; 8], vec!["plane"; 6], vec!["sphere"; 4]].concat())
    );
}

#[test]
fn bevelling_a_rounded_rectangle_by_its_corners_radius_closes_each_corner_with_a_cone_to_a_point() {
    let (w, d, big) = (20., 12., 3.);
    let c = big;
    let part = rounded_rectangle(w, d, big);
    let top = at_height(&part, 5.);
    let (bevelled, _) =
        edit_fork(&part, |target| golf_ops::chamfer(target, &top, c)).expect("the top bevels");
    let straight = 2. * (w - 2. * big) + 2. * (d - 2. * big);
    let corner = Corner::triangle(
        Point2::new(big, 0.),
        Point2::new(big - c, 0.),
        Point2::new(big, -c),
    );
    let prism = 5. * (w * d - (4. - PI) * big * big);
    check(
        &bevelled,
        prism - straight * c * c / 2. - corner.volume(),
        18,
        36,
    );
    assert_eq!(missing_pcurves(&bevelled), 0);
}

/// A slot: two sides `length` long joined by half circles of radius `r`, extruded 5.
fn slot(length: f64, r: f64) -> Part {
    let p = Point2::new;
    let mut s = Sketch::new(SketchSurface::XY);
    s.segment(p(0., -r), p(length, -r));
    s.arc(p(length, 0.), p(length, -r), PI)
        .expect("the arc turns");
    s.segment(p(length, r), p(0., r));
    s.arc(p(0., 0.), p(0., r), PI).expect("the arc turns");
    extruded(&s)
}

#[test]
fn rounding_the_top_of_a_slot_runs_round_both_ends() {
    let (length, big, r) = (8., 2., 0.5);
    let part = slot(length, big);
    let top = at_height(&part, 5.);
    assert_eq!(top.len(), 4);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &top, r)).expect("the top rounds");
    let corner = Corner::rounded(
        Point2::new(big, 0.),
        Point2::new(big - r, 0.),
        Point2::new(big - r, -r),
        Point2::new(big, -r),
        r,
    );
    let prism = 5. * (2. * big * length + PI * big * big);
    check(
        &round,
        prism - 2. * length * r * r * (1. - PI / 4.) - corner.volume(),
        10,
        20,
    );
}

#[test]
fn rounding_both_ends_of_a_rounded_rectangle_shortens_each_straight_edge_between_them() {
    let (w, d, big, r) = (20., 12., 3., 1.);
    let part = rounded_rectangle(w, d, big);
    let mut ends = at_height(&part, 5.);
    ends.extend(at_height(&part, 0.));
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &ends, r)).expect("both ends round");
    let straight = 2. * (w - 2. * big) + 2. * (d - 2. * big);
    let corner = Corner::rounded(
        Point2::new(big, 0.),
        Point2::new(big - r, 0.),
        Point2::new(big - r, -r),
        Point2::new(big, -r),
        r,
    );
    let prism = 5. * (w * d - (4. - PI) * big * big);
    let one_end = straight * r * r * (1. - PI / 4.) + corner.volume();
    check(&round, prism - 2. * one_end, 26, 56);
    assert_eq!(missing_pcurves(&round), 0);
}

#[test]
fn rounding_the_rim_of_a_rounded_rectangle_hole_takes_from_the_plate_round_it() {
    let (w, d, big, r) = (8., 6., 2., 0.5);
    let mut plate = common::placed(
        &golf_ops::cuboid(30., 30., 5.)
            .expect("the plate is valid")
            .0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(-15., -15., 0.)),
    );
    let pocket = rounded_rectangle(w, d, big);
    golf_ops::boolean(&mut plate, &pocket, golf_ops::BooleanOp::Cut).expect("the hole is cut");
    let rim = edges(&plate, |a, b| {
        a.z == 5. && b.z == 5. && a.x.abs() < 10. && b.x.abs() < 10.
    });
    assert_eq!(rim.len(), 8);
    let (round, _) =
        edit_fork(&plate, |target| golf_ops::fillet(target, &rim, r)).expect("the rim rounds");
    let straight = 2. * (w - 2. * big) + 2. * (d - 2. * big);
    // The material is outside the hole: each corner's region is about the corner's axis at the
    // hole's radius, on the far side from it.
    let corner = Corner::rounded(
        Point2::new(big, 0.),
        Point2::new(big + r, 0.),
        Point2::new(big + r, -r),
        Point2::new(big, -r),
        r,
    );
    let hole = 5. * (w * d - (4. - PI) * big * big);
    check(
        &round,
        30. * 30. * 5. - hole - straight * r * r * (1. - PI / 4.) - corner.volume(),
        6 + 8 + 8,
        12 + 24 + 16,
    );
    assert_eq!(missing_pcurves(&round), 0);
}

#[test]
fn a_chain_with_a_sharp_corner_is_cut() {
    let d = d_shape();
    let top = at_height(&d, 5.);
    let (round, _) =
        edit_fork(&d, |target| golf_ops::fillet_cut(target, &top, 1.)).expect("the chain is cut");
    // Each blend takes a section of area A = 1 - π/4, whose centre is x = (5/6 - π/4) / A in from
    // both faces: A for each unit of the straight edges, 20 long, less A x at each end of the two
    // sharp corners, where the tools meet as if mitred, and A π (5 - x) round the half circle.
    let taken = 50. / 3. + PI / 6. - PI * PI;
    check(&round, 250. + 62.5 * PI - taken, 10, 20);
}

#[test]
fn chain_blends_too_large_for_their_faces_are_refused() {
    let fillet = |part: &Part, edges: &[EdgeKey], r: f64| {
        edit_fork(part, |target| golf_ops::fillet(target, edges, r)).map(|_| ())
    };
    // Blends of 3 at both ends of a prism 5 high would cross on its upright edges.
    let part = rounded_rectangle(20., 12., 4.);
    let mut ends = at_height(&part, 5.);
    ends.extend(at_height(&part, 0.));
    assert_eq!(
        fillet(&part, &ends, 3.),
        Err(OpError::Invalid(
            "a blend too large for the edges beside it"
        ))
    );
    // A blend of 6 down sides 5 high.
    let tall = rounded_rectangle(30., 20., 7.);
    assert_eq!(
        fillet(&tall, &at_height(&tall, 5.), 6.),
        Err(OpError::Unsupported(
            "blends whose sides reach past the straight edge between them"
        ))
    );
    // A blend wider than the corners' radius reaches their axes.
    let tight = rounded_rectangle(20., 12., 1.);
    assert_eq!(
        fillet(&tight, &at_height(&tight, 5.), 1.2),
        Err(OpError::Unsupported("a blend that reaches its axis"))
    );
}

#[test]
fn a_chain_blend_that_would_take_in_a_hole_beside_it_is_refused() {
    // A hole of radius 0.2, 0.5 in from the side at y = -6: a blend of 1 would reach over it.
    let mut part = rounded_rectangle(20., 12., 3.);
    let pin = common::placed(
        &golf_ops::cylinder(0.2, 20.).expect("the pin is valid").0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(0., -5.5, -5.)),
    );
    golf_ops::boolean(&mut part, &pin, golf_ops::BooleanOp::Cut).expect("the hole is cut");
    let top = edges(&part, |a, b| a.z == 5. && b.z == 5. && a != b);
    assert_eq!(top.len(), 8);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &top, 1.)).map(|_| ()),
        Err(OpError::Unsupported(
            "a blend reaching another feature of the face"
        ))
    );
    // One of 0.2 stops short of the hole, whose nearest point is 0.3 in.
    assert!(edit_fork(&part, |target| golf_ops::fillet(target, &top, 0.2)).is_ok());
}

#[test]
fn rounding_the_foot_of_a_rounded_rectangle_boss_adds_material() {
    let (w, d, big, r) = (8., 6., 2., 0.5);
    let mut plate = common::placed(
        &golf_ops::cuboid(20., 20., 2.)
            .expect("the plate is valid")
            .0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(-10., -10., 0.)),
    );
    golf_ops::boolean(
        &mut plate,
        &rounded_rectangle(w, d, big),
        golf_ops::BooleanOp::Fuse,
    )
    .expect("the boss is fused");
    let foot = edges(&plate, |a, b| {
        a.z == 2. && b.z == 2. && a.x.abs() < 5. && b.x.abs() < 5.
    });
    assert_eq!(foot.len(), 8);
    let (round, _) =
        edit_fork(&plate, |target| golf_ops::fillet(target, &foot, r)).expect("the foot rounds");
    let straight = 2. * (w - 2. * big) + 2. * (d - 2. * big);
    let corner = Corner::rounded(
        Point2::new(big, 0.),
        Point2::new(big + r, 0.),
        Point2::new(big + r, r),
        Point2::new(big, r),
        r,
    );
    let boss = 3. * (w * d - (4. - PI) * big * big);
    check(
        &round,
        800. + boss + straight * r * r * (1. - PI / 4.) + corner.volume(),
        6 + 9 + 8,
        12 + 24 + 16,
    );
    assert_eq!(missing_pcurves(&round), 0);
}

#[test]
fn circles_chains_and_lines_round_together() {
    let mut plate = common::placed(
        &golf_ops::cuboid(30., 30., 5.)
            .expect("the plate is valid")
            .0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(-15., -15., 0.)),
    );
    let pocket = common::placed(
        &rounded_rectangle(8., 6., 2.),
        &Isometry3::from_translation(golf_spaces::Vector3::new(-6., 0., 0.)),
    );
    let pin = common::placed(
        &golf_ops::cylinder(2., 5.).expect("the pin is valid").0,
        &Isometry3::from_translation(golf_spaces::Vector3::new(8., 0., 0.)),
    );
    for tool in [pocket, pin] {
        golf_ops::boolean(&mut plate, &tool, golf_ops::BooleanOp::Cut).expect("the hole is cut");
    }
    let mut chosen = edges(&plate, |a, b| {
        a.z == 5. && b.z == 5. && a.x.abs() < 14. && b.x.abs() < 14.
    });
    assert_eq!(chosen.len(), 9);
    chosen.extend(edges(&plate, |a, b| {
        a != b && a.x == b.x && a.y == b.y && a.x.abs() == 15.
    }));
    assert_eq!(chosen.len(), 13);
    let r = 0.5;
    let (round, _) = edit_fork(&plate, |target| golf_ops::fillet(target, &chosen, r))
        .expect("all of them round");
    // The round hole's rim and the rounded hole's corners take the same region round their axes:
    // a whole turn each.
    let rim = Corner::rounded(
        Point2::new(2., 0.),
        Point2::new(2. + r, 0.),
        Point2::new(2. + r, -r),
        Point2::new(2., -r),
        r,
    );
    let straight = 2. * (8. - 4.) + 2. * (6. - 4.);
    let pocket = 5. * (48. - (4. - PI) * 4.);
    let volume = 4500.
        - pocket
        - 20. * PI
        - 2. * rim.volume()
        - straight * r * r * (1. - PI / 4.)
        - 4. * 5. * r * r * (1. - PI / 4.);
    check(&round, volume, 15 + 1 + 8 + 4, 38 + 1 + 16 + 12);
}

/// A quarter of a ring from radius `inner` to `outer`, `height` high, from the x axis round to
/// the y axis.
fn quarter_ring(inner: f64, outer: f64, height: f64) -> Part {
    let p = Point2::new;
    let mut s = Sketch::new(SketchSurface::XY);
    s.polygon(&[
        p(inner, 0.),
        p(outer, 0.),
        p(outer, height),
        p(inner, height),
    ]);
    let region = regions(&wires(&s, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region");
    // Sketch x along the world's x, sketch y up the world's z.
    let upright = golf_core::geometry::isometry_from_axes(
        Point3::ZERO,
        -golf_spaces::Vector3::Y,
        golf_spaces::Vector3::X,
    )
    .expect("the axes are square");
    let up = golf_ops::Axis {
        origin: Point2::ZERO,
        direction: golf_spaces::Vector2::Y,
    };
    golf_ops::revolve(&region, &upright, up, PI / 2.)
        .expect("it revolves")
        .0
}

#[test]
fn rounding_where_a_ring_s_end_meets_its_outside_cuts_a_cylinder_tangent_to_both() {
    let (inner, outer, height, r) = (6., 10., 4., 1.);
    let ring = quarter_ring(inner, outer, height);
    let corners = edges(&ring, |a, b| {
        (a.z - b.z).abs() > height / 2.
            && (golf_spaces::real::hypot(a.x, a.y) - outer).abs() < 1e-9
            && (golf_spaces::real::hypot(b.x, b.y) - outer).abs() < 1e-9
    });
    assert_eq!(corners.len(), 2);
    let (round, record) = edit_fork(&ring, |target| golf_ops::fillet_cut(target, &corners, r))
        .expect("the corners round");
    // In the section across each corner, the ball's centre is `r` from the end and `outer - r`
    // from the axis. What goes is the outer circle's sector up to where the ball touches it, less
    // the triangle from the axis to the ball's centre and where it touches the end, and the ball's
    // sector between where it touches the two.
    let a = ((outer - r).powi(2) - r * r).sqrt();
    let phi = golf_spaces::real::atan2(r, a);
    let web = outer * outer * phi / 2. - a * r / 2. - r * r * (PI / 2. + phi) / 2.;
    let volume = PI / 4. * (outer * outer - inner * inner) * height - 2. * web * height;
    check(&round, volume, 8, 18);
    assert_eq!(missing_pcurves(&round), 0);
    assert_eq!(made_from(&record), sorted_edges(record.input, &corners));
}

fn made_from(
    record: &golf_core::part::OperationRecord,
) -> Vec<(golf_core::part::PartKey, PartEntity)> {
    let mut from = record
        .sources
        .iter()
        .filter(|(entity, _)| matches!(entity, PartEntity::Face(_)) && record.made.contains(entity))
        .map(|(_, s)| (s.part, s.key))
        .collect::<Vec<_>>();
    from.sort();
    from
}

/// The edges as sources in the part the operation edits, in order.
fn sorted_edges(
    input: golf_core::part::PartKey,
    edges: &[EdgeKey],
) -> Vec<(golf_core::part::PartKey, PartEntity)> {
    let mut sources = edges
        .iter()
        .map(|&e| (input, PartEntity::Edge(e)))
        .collect::<Vec<_>>();
    sources.sort();
    sources
}

/// The volume of the split ring with its whole top rounded by 0.2. The top is a height above the
/// base, lowered at each point by the deepest of the blends over it, and this is its integral over
/// the top, found by quadrature with 30 significant digits and rounded to a double.
const SPLIT_RING_ROUNDED_VOLUME: f64 = 81.334_297_427_505_45;

/// A tube 5 across outside and 4 inside, 3 high, with a slot `width` wide through its wall on the
/// -x side.
fn split_ring(width: f64) -> Part {
    let tube = edit_fork(
        &golf_ops::cylinder(5., 3.).expect("the cylinder is valid").0,
        |target| {
            golf_ops::boolean(
                target,
                &golf_ops::cylinder(4., 3.).expect("the bore is valid").0,
                golf_ops::BooleanOp::Cut,
            )
        },
    )
    .expect("the bore is cut")
    .0;
    let slot = common::placed(
        &golf_ops::cuboid(2.5, width, 5.)
            .expect("the box is valid")
            .0,
        &Isometry3::translation(-6., -width / 2., -1.),
    );
    edit_fork(&tube, |target| {
        golf_ops::boolean(target, &slot, golf_ops::BooleanOp::Cut)
    })
    .expect("the slot is cut")
    .0
}

#[test]
fn rounding_a_split_ring_s_top_meets_each_blend_with_the_next_at_its_corners() {
    // Its top's outer and inner arcs meet the slot's sides square.
    let ring = split_ring(1.);
    let top = edges(&ring, |a, b| {
        (a.z - 3.).abs() < 1e-9 && (b.z - 3.).abs() < 1e-9
    });
    assert_eq!(top.len(), 4);
    let r = 0.2;
    // Each edge alone, each two, and all four.
    let top = &top;
    let sets = (0..4)
        .map(|i| vec![top[i]])
        .chain((0..4).flat_map(|i| (i + 1..4).map(move |j| vec![top[i], top[j]])))
        .chain([top.clone()]);
    for chosen in sets {
        let (round, record) = edit_fork(&ring, |target| golf_ops::fillet_cut(target, &chosen, r))
            .expect("the edges round");
        assert_eq!(round.validate(), Vec::<Issue>::new());
        let mesh = common::whole_mesh(&round, &Tolerance::new(0.05, 0.3)).expect("the part meshes");
        assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
        // The ring's six faces and twelve edges. Each blend adds a face and three edges: its two
        // contacts in place of its edge, and its section across each end; where two meet at a
        // corner, their ends are one curve.
        let n = chosen.len();
        let ends = chosen
            .iter()
            .flat_map(|&e| ring.edge(e).expect("a chosen edge").ends())
            .collect::<Vec<_>>();
        let corners = ends.len() - ends.iter().collect::<std::collections::BTreeSet<_>>().len();
        assert_eq!(
            (round.faces().count(), round.edges().count()),
            (6 + n, 12 + 3 * n - corners)
        );
        let blends = round
            .faces()
            .filter(|(_, f)| match f.surface_local().as_geometry() {
                golf_core::geometry::Surface::Torus(t) => {
                    (t.minor_radius() - r).abs() < RADIUS_ROUNDING
                }
                golf_core::geometry::Surface::Cylinder(c) => {
                    (c.radius() - r).abs() < RADIUS_ROUNDING
                }
                _ => false,
            })
            .count();
        assert_eq!(blends, n);
        assert_eq!(missing_pcurves(&round), 0);
        assert_eq!(made_from(&record), sorted_edges(record.input, &chosen));
        if n == 4 {
            let volume = SPLIT_RING_ROUNDED_VOLUME;
            let found = round
                .mass_properties()
                .expect("every face has a domain")
                .volume;
            assert!(
                (found - volume).abs() <= VOLUME * volume,
                "the volume is {found}, not {volume}"
            );
        }
    }
}

#[test]
fn a_blend_whose_tool_would_run_on_into_more_of_the_part_is_refused() {
    // A slot 0.5 high cut 1 into the ring's end splits the corner where the end meets the outside;
    // past the upper part's lower end, the tool would run on through the slot into the lower part.
    let mut ring = quarter_ring(6., 10., 10.);
    let slot = common::placed(
        &golf_ops::cuboid(6., 1.5, 0.5).expect("the box is valid").0,
        &Isometry3::translation(5., -0.5, 7.5),
    );
    golf_ops::boolean(&mut ring, &slot, golf_ops::BooleanOp::Cut).expect("the slot is cut");
    let upper = edges(&ring, |a, b| {
        a.y == 0.
            && b.y == 0.
            && (a.x - 10.).abs() < 1e-9
            && (b.x - 10.).abs() < 1e-9
            && a.z.min(b.z) == 8.
    });
    assert_eq!(upper.len(), 1);
    assert_eq!(
        edit_fork(&ring, |target| golf_ops::fillet_cut(target, &upper, 1.)).map(|_| ()),
        Err(OpError::Unsupported(
            "a blend whose tool cuts the part away from its edge"
        ))
    );
}

#[test]
fn a_blend_whose_tool_would_reach_across_a_gap_into_the_part_is_refused() {
    // Across a slot 0.5 wide, a tool for a blend of 0.6 reaches the slot's other side; one of 0.2
    // does not.
    let ring = split_ring(0.5);
    let side = edges(&ring, |a, b| {
        (a.z - 3.).abs() < 1e-9
            && (b.z - 3.).abs() < 1e-9
            && (a.y - 0.25).abs() < 1e-9
            && (b.y - 0.25).abs() < 1e-9
    });
    assert_eq!(side.len(), 1);
    assert_eq!(
        edit_fork(&ring, |target| golf_ops::fillet_cut(target, &side, 0.6)).map(|_| ()),
        Err(OpError::Unsupported(
            "a blend whose tool cuts the part away from its edge"
        ))
    );
    let (round, _) = edit_fork(&ring, |target| golf_ops::fillet_cut(target, &side, 0.2))
        .expect("the side rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!((round.faces().count(), round.edges().count()), (7, 15));
}

#[test]
fn blends_meeting_at_a_vertex_where_their_edges_share_no_face_are_refused() {
    // A pyramid on a 4 × 4 base, 2 high: at its apex, two opposite edges share no face.
    let mut pyramid = golf_ops::cuboid(4., 4., 4.).expect("the box is valid").0;
    let half_space = common::placed(
        &golf_ops::cuboid(20., 20., 20.).expect("the box is valid").0,
        &Isometry3::translation(-8., -10., 0.),
    );
    let about = golf_spaces::Vector3::new(2., 2., 0.);
    for k in 0..4 {
        // Above the plane z = y, turned a quarter at a time about the base's middle.
        let place = Isometry3::from_translation(about)
            * Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_z(
                f64::from(k) * PI / 2.,
            ))
            * Isometry3::from_translation(-about)
            * Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_x(PI / 4.));
        pyramid = edit_fork(&pyramid, |target| {
            golf_ops::boolean(
                target,
                &common::placed(&half_space, &place),
                golf_ops::BooleanOp::Cut,
            )
        })
        .expect("a side is cut")
        .0;
    }
    let apex = Point3::new(2., 2., 2.);
    let at_apex = |p: Point3| (p - apex).length() < 1e-9;
    let sloping = edges(&pyramid, |a, b| at_apex(a) || at_apex(b));
    assert_eq!(sloping.len(), 4);
    let opposite = sloping
        .iter()
        .copied()
        .filter(|&e| {
            let [a, b] = pyramid
                .edge(e)
                .expect("the edge exists")
                .ends()
                .map(|v| pyramid.vertex(v).expect("the vertex exists").point_local());
            let foot = match at_apex(a) {
                true => b,
                false => a,
            };
            (foot.x - foot.y).abs() < 1e-9
        })
        .collect::<Vec<_>>();
    assert_eq!(opposite.len(), 2);
    assert_eq!(
        edit_fork(&pyramid, |target| golf_ops::fillet_cut(
            target, &opposite, 0.2
        ))
        .map(|_| ()),
        Err(OpError::Unsupported(
            "blends meeting at a vertex where their edges share no face"
        ))
    );
}

#[test]
fn rounding_an_inner_corner_s_top_edges_leaves_the_higher_of_the_two_blends_there() {
    // The L's top edges either side of its inner upright edge at (4, 4).
    let part = l_shape();
    let inner = edges(&part, |a, b| {
        a.z == 5.
            && b.z == 5.
            && ((a.y == 4. && b.y == 4.) || (a.x == 4. && b.x == 4.))
            && a.x.min(b.x) >= 4.
            && a.y.min(b.y) >= 4.
    });
    assert_eq!(inner.len(), 2);
    let r = 1.;
    let (round, record) =
        edit_fork(&part, |target| golf_ops::fillet(target, &inner, r)).expect("the edges round");
    // Each edge, 6 long, loses its web. In the square of side r inside the corner, each blend is
    // f(t) = r - √(2rt - t²) deep at t from its face, and the surface keeps the shallower:
    // ∫∫ f(max(a, b)) = 2 ∫ f(t) t dt = r³ (5/3 - π/2).
    let volume = 320. - 12. * r * r * (1. - PI / 4.) - r.powi(3) * (5. / 3. - PI / 2.);
    // The L's eight faces and eighteen edges; each blend in place of its edge has two contacts and
    // a section across its far end, and the two meet along one curve.
    check(&round, volume, 10, 23);
    assert_eq!(missing_pcurves(&round), 0);
    assert_eq!(made_from(&record), sorted_edges(record.input, &inner));
}

#[test]
fn a_split_rings_whole_top_rounds_where_the_blends_meet_its_faces_edges() {
    // Rounding a split ring's whole top: where each blend leaves a face it is tangent to, the piece
    // where the blends meet that face touches the face's edge just where it crosses another's, so
    // that it is cut only where it crosses.
    let tube = edit_fork(
        &golf_ops::cylinder(5., 3.).expect("a cylinder").0,
        |target| {
            golf_ops::boolean(
                target,
                &golf_ops::cylinder(4., 3.).expect("a bore").0,
                golf_ops::BooleanOp::Cut,
            )
        },
    )
    .expect("the bore is cut")
    .0;
    let slot = common::placed(
        &golf_ops::cuboid(2.5, 1., 5.).expect("a box").0,
        &Isometry3::translation(-6., -0.5, -1.),
    );
    let ring = edit_fork(&tube, |target| {
        golf_ops::boolean(target, &slot, golf_ops::BooleanOp::Cut)
    })
    .expect("the slot is cut")
    .0;
    let top = ring
        .edges()
        .filter(|(_, e)| {
            e.ends().iter().all(|&v| {
                ring.vertex(v)
                    .is_ok_and(|v| (v.point_local().z - 3.).abs() < 1e-9)
            })
        })
        .map(|(k, _)| k)
        .collect::<Vec<_>>();
    assert_eq!(top.len(), 4);
    let (round, _) =
        edit_fork(&ring, |target| golf_ops::fillet_cut(target, &top, 0.2)).expect("the top rounds");
    assert_eq!(round.validate(), Vec::new());
    assert_eq!((round.faces().count(), round.edges().count()), (10, 20));
}

/// Where the block's top edges meet in `ring_with_block`, at a corner the part turns more than half
/// way round.
const BLOCK_CORNER: Point2 = Point2::new(8., 0.);

/// A quarter of a ring from radius 6 to 10, cut off at x = 9, with a block below its end at y = 0
/// whose outline runs from (6, 0) through `block` to `BLOCK_CORNER`; extruded 5.
fn ring_with_block(block: &[Point2]) -> Part {
    let p = Point2::new;
    let side = p(9., 19f64.sqrt());
    let mut s = Sketch::new(SketchSurface::XY);
    let outline = [&[p(6., 0.)], block, &[BLOCK_CORNER, p(9., 0.), side]].concat();
    for w in outline.windows(2) {
        s.segment(w[0], w[1]);
    }
    s.arc(
        Point2::ZERO,
        side,
        PI / 2. - golf_spaces::real::atan2(side.y, side.x),
    )
    .expect("the outer arc turns");
    s.segment(p(0., 10.), p(0., 6.));
    s.arc(Point2::ZERO, p(0., 6.), -PI / 2.)
        .expect("the inner arc turns");
    extruded(&s)
}

/// The top edges of `ring_with_block` from `BLOCK_CORNER` to (9, 0) and to `far`, and its upright
/// edge at (0, 10), where its side x = 0 meets the outer cylinder. That edge is not between planes,
/// so the blends are cut, not built face by face.
fn block_corner_edges(part: &Part, far: Point2) -> Vec<EdgeKey> {
    let at = |p: Point3, q: Point2| (p.x - q.x).abs() < 1e-9 && (p.y - q.y).abs() < 1e-9;
    edges(part, |a, b| {
        let from_corner = |q: Point2| {
            let ends = (at(a, BLOCK_CORNER) && at(b, q)) || (at(b, BLOCK_CORNER) && at(a, q));
            a.z == 5. && b.z == 5. && ends
        };
        let upright = Point2::new(0., 10.);
        from_corner(Point2::new(9., 0.)) || from_corner(far) || (at(a, upright) && at(b, upright))
    })
}

#[test]
fn rounding_by_cutting_at_a_corner_the_part_turns_three_quarters_round_leaves_the_higher_blend() {
    // The block's edge from (8, 0) runs down to `far`, square to the edge to (9, 0); the block's
    // area is 5.5.
    let p = Point2::new;
    let far = p(8., -2.);
    let part = ring_with_block(&[p(5., -1.), p(5., -2.), far]);
    let chosen = block_corner_edges(&part, far);
    assert_eq!(chosen.len(), 3);
    let r = 0.5;
    let (round, record) = edit_fork(&part, |target| golf_ops::fillet_cut(target, &chosen, r))
        .expect("the edges round");
    // The quarter ring less the part past x = 9, and the block.
    let area = 16. * PI - (100. * golf_spaces::real::acos(0.9f64) - 9. * 19f64.sqrt()) / 2. + 5.5;
    // Each top edge, 1 and 2 long, loses its web. In the square of side r inside the corner, the
    // surface keeps the shallower blend: by symmetry twice the half where the first is deeper,
    // ∫ f(t) t dt with f(t) = r - √(2rt - t²), which is r³ (5/6 - π/4).
    let webs = 3. * r * r * (1. - PI / 4.);
    let corner = 2. * r.powi(3) * (5. / 6. - PI / 4.);
    // The upright edge loses, along 5, the web between the side through the axis and the outer
    // cylinder, as where a ring's end meets its outside.
    let a = ((10. - r).powi(2) - r * r).sqrt();
    let phi = golf_spaces::real::atan2(r, a);
    let upright = 100. * phi / 2. - a * r / 2. - r * r * (PI / 2. + phi) / 2.;
    // Each blend in place of its edge has two contacts and a section across each free end; the two
    // at the corner meet along one curve.
    let faces = 9 + 2;
    check(
        &round,
        5. * area - webs - corner - 5. * upright,
        faces + 3,
        3 * faces - 6 + 8,
    );
    assert_eq!(
        sorted_kinds(&round),
        sorted([vec!["plane"; 9], vec!["cylinder"; 5]].concat())
    );
    let mut radii = round
        .faces()
        .filter_map(|(_, f)| match f.surface_local().as_geometry() {
            golf_core::geometry::Surface::Cylinder(c) => Some(c.radius()),
            _ => None,
        })
        .collect::<Vec<_>>();
    radii.sort_by(f64::total_cmp);
    assert!(
        radii[..3].iter().all(|c| (c - r).abs() <= RADIUS_ROUNDING),
        "{radii:?}"
    );
    assert_eq!(radii[3..], [6., 10.]);
    assert_eq!(missing_pcurves(&round), 0);
    assert_eq!(made_from(&record), sorted_edges(record.input, &chosen));
}

#[test]
fn cutting_blends_at_a_corner_the_part_turns_between_half_and_three_quarters_round_is_refused() {
    // The block's edge from (8, 0) runs to (6, -2), three eighths of a turn from the edge to
    // (9, 0).
    let p = Point2::new;
    let far = p(6., -2.);
    let part = ring_with_block(&[p(5., -1.), far]);
    let chosen = block_corner_edges(&part, far);
    assert_eq!(chosen.len(), 3);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet_cut(target, &chosen, 0.5)).map(|_| ()),
        Err(OpError::Unsupported(
            "blends meeting at a corner the part turns more than half way round \
             but less than three quarters"
        ))
    );
}

#[test]
fn rounding_by_cutting_at_a_corner_the_part_turns_more_than_three_quarters_round_is_refused() {
    // The block's edge from (8, 0) runs to (9.5, -1.5), an eighth of a turn from the edge to
    // (9, 0).
    let p = Point2::new;
    let far = p(9.5, -1.5);
    let part = ring_with_block(&[p(6.5, 0.), p(6.5, -2.5), p(8.5, -2.5), far]);
    let chosen = block_corner_edges(&part, far);
    assert_eq!(chosen.len(), 3);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet_cut(target, &chosen, 0.5)).map(|_| ()),
        Err(OpError::Unsupported(
            "blends meeting at a corner the part turns more than three quarters of the way round"
        ))
    );
}

#[test]
fn a_blend_ending_beside_an_edge_where_faces_meet_tangentially_is_refused() {
    // A straight top edge of a rounded rectangle: at each end its side runs into a corner's
    // cylinder tangentially, so the faces there do not close round the end convexly.
    let part = rounded_rectangle(20., 12., 3.);
    let front = edges(&part, |a, b| {
        a.z == 5. && b.z == 5. && a.y == -6. && b.y == -6.
    });
    assert_eq!(front.len(), 1);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet_cut(target, &front, 1.)).map(|_| ()),
        Err(OpError::Unsupported(
            "a blend ending where the faces do not close round it convexly"
        ))
    );
}

#[test]
fn rounding_the_top_edges_at_an_inner_corner_of_five_eighths_of_a_turn_leaves_the_higher_blend() {
    // The edges from (4, 4) to (10, 4) and to (0, 8) leave the corner three eighths of a turn
    // apart, and each ends square to the face at its far end.
    let p = |x: f64, y: f64| Point2::new(x, y);
    let corners = [
        p(-3., 0.),
        p(10., 0.),
        p(10., 4.),
        p(4., 4.),
        p(0., 8.),
        p(-3., 5.),
    ];
    let part = extruded(&polygon(&corners));
    let inner = edges(&part, |a, b| {
        let at = |q: Point3| q.x == 4. && q.y == 4.;
        a.z == 5. && b.z == 5. && (at(a) || at(b))
    });
    assert_eq!(inner.len(), 2);
    let r = 1.;
    let (round, record) =
        edit_fork(&part, |target| golf_ops::fillet(target, &inner, r)).expect("the edges round");
    // The outline's area by the shoelace formula, 67.5; each edge loses its web; near the corner,
    // between the sections through it, the surface keeps the shallower blend, which takes
    // 2 tan(π/8) r³ (5/6 - π/4) less than both webs.
    let webs = (6. + 4. * 2f64.sqrt()) * r * r * (1. - PI / 4.);
    let corner = 2. * golf_spaces::real::tan(PI / 8.) * r.powi(3) * (5. / 6. - PI / 4.);
    check(&round, 5. * 67.5 - webs - corner, 10, 23);
    assert_eq!(missing_pcurves(&round), 0);
    assert_eq!(made_from(&record), sorted_edges(record.input, &inner));
}

#[test]
fn open_arc_blends_end_on_perpendicular_planes() {
    const POSITION_ROUNDING: f64 = 1e-9;
    let placement = golf_core::geometry::isometry_from_axes(
        Point3::new(3., 4., 5.),
        golf_spaces::Vector3::new(1., 2., 3.),
        golf_spaces::Vector3::new(2., -1., 0.),
    )
    .expect("the axes span a frame");
    let ring = common::placed(&quarter_ring(6., 10., 4.), &placement);
    let rim = edges(&ring, |a, b| {
        let a = placement.inverse_transform_point(a);
        let b = placement.inverse_transform_point(b);
        (a.z - 4.).abs() < POSITION_ROUNDING
            && (b.z - 4.).abs() < POSITION_ROUNDING
            && ((a - Point3::new(0., 0., 4.)).length() - 10.).abs() < POSITION_ROUNDING
            && ((b - Point3::new(0., 0., 4.)).length() - 10.).abs() < POSITION_ROUNDING
    });
    assert_eq!(rim.len(), 1);
    let r = 1.;
    let corner = Corner::rounded(
        Point2::new(10., 4.),
        Point2::new(9., 4.),
        Point2::new(9., 3.),
        Point2::new(10., 3.),
        r,
    );
    let prism = PI * (100. - 36.);
    let (round, record) =
        edit_fork(&ring, |target| golf_ops::fillet(target, &rim, r)).expect("the open arc rounds");
    check(&round, prism - corner.volume() / 4., 7, 15);
    assert_eq!(missing_pcurves(&round), 0);
    assert_eq!(made_from(&record), sorted_edges(record.input, &rim));
    let corner = Corner::triangle(
        Point2::new(10., 4.),
        Point2::new(9., 4.),
        Point2::new(10., 3.),
    );
    let (bevel, _) =
        edit_fork(&ring, |target| golf_ops::chamfer(target, &rim, r)).expect("the open arc bevels");
    check(&bevel, prism - corner.volume() / 4., 7, 15);
    assert_eq!(missing_pcurves(&bevel), 0);
}

#[test]
fn concave_open_arc_blends_add_material_within_the_end_planes() {
    const POSITION_ROUNDING: f64 = 1e-9;
    let p = Point2::new;
    let s = polygon(&[
        p(2., 0.),
        p(10., 0.),
        p(10., 6.),
        p(6., 6.),
        p(6., 2.),
        p(2., 2.),
    ]);
    let region = regions(&wires(&s, 1e-9).expect("the profile closes"))
        .pop()
        .expect("the profile has a region");
    let upright = golf_core::geometry::isometry_from_axes(
        Point3::ZERO,
        -golf_spaces::Vector3::Y,
        golf_spaces::Vector3::X,
    )
    .expect("the axes are square");
    let axis = golf_ops::Axis {
        origin: Point2::ZERO,
        direction: golf_spaces::Vector2::Y,
    };
    let part = golf_ops::revolve(&region, &upright, axis, PI / 2.)
        .expect("the section revolves")
        .0;
    let rim = edges(&part, |a, b| {
        (a.z - 2.).abs() < POSITION_ROUNDING
            && (b.z - 2.).abs() < POSITION_ROUNDING
            && ((a - Point3::new(0., 0., 2.)).length() - 6.).abs() < POSITION_ROUNDING
            && ((b - Point3::new(0., 0., 2.)).length() - 6.).abs() < POSITION_ROUNDING
    });
    assert_eq!(rim.len(), 1);
    let corner = Corner::rounded(p(6., 2.), p(5., 2.), p(5., 3.), p(6., 3.), 1.);
    let prism = PI / 4. * (2. * (100. - 4.) + 4. * (100. - 36.));
    let (round, record) = edit_fork(&part, |target| golf_ops::fillet(target, &rim, 1.))
        .expect("the concave arc rounds");
    check(&round, prism + corner.volume() / 4., 9, 21);
    assert_eq!(missing_pcurves(&round), 0);
    assert_eq!(made_from(&record), sorted_edges(record.input, &rim));
    let corner = Corner::triangle(p(6., 2.), p(5., 2.), p(6., 3.));
    let (bevel, _) = edit_fork(&part, |target| golf_ops::chamfer(target, &rim, 1.))
        .expect("the concave arc bevels");
    check(&bevel, prism + corner.volume() / 4., 9, 21);
}

#[test]
fn an_open_chain_of_lines_and_an_arc_ends_on_the_same_plane() {
    let part = d_shape();
    let chosen = edges(&part, |a, b| {
        a.z == 5. && b.z == 5. && (a.y != 0. || b.y != 0.)
    });
    assert_eq!(chosen.len(), 3);
    let prism = 5. * (50. + 12.5 * PI);
    let corner = Corner::rounded(
        Point2::new(5., 5.),
        Point2::new(4., 5.),
        Point2::new(4., 4.),
        Point2::new(5., 4.),
        1.,
    );
    let (round, record) = edit_fork(&part, |target| golf_ops::fillet(target, &chosen, 1.))
        .expect("the open chain rounds");
    check(
        &round,
        prism - 10. * (1. - PI / 4.) - corner.volume() / 2.,
        9,
        19,
    );
    assert_eq!(missing_pcurves(&round), 0);
    assert_eq!(made_from(&record), sorted_edges(record.input, &chosen));
    let corner = Corner::triangle(
        Point2::new(5., 5.),
        Point2::new(4., 5.),
        Point2::new(5., 4.),
    );
    let (bevel, _) = edit_fork(&part, |target| golf_ops::chamfer(target, &chosen, 1.))
        .expect("the open chain bevels");
    check(&bevel, prism - 5. - corner.volume() / 2., 9, 19);
}

/// `part`'s face whose point inside is at height `z`, with its normal along z.
fn face_at_height(part: &Part, z: f64) -> golf_core::part::FaceKey {
    part.faces()
        .find(|(f, _)| {
            part.face(*f)
                .ok()
                .and_then(|face| face.point_inside_local())
                .is_some_and(|(_, p)| p.z == z)
        })
        .map(|(f, _)| f)
        .expect("the part has a face at that height")
}

#[test]
fn bevelling_by_two_distances_takes_the_first_along_the_reference_face() {
    let (w, h, (top, side)) = (10., 5., (1., 2.));
    let part = golf_ops::cuboid(w, w, h).expect("the box is valid").0;
    let edges = at_height(&part, h);
    let reference = face_at_height(&part, h);
    let (bevelled, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_two_distances(target, &edges, [top, side], Some(reference))
    })
    .expect("the top bevels");
    // The top is (w - 2 top) square, the bevels run down `side`, and what they leave above
    // h - side is a prismatoid: side / 6 × (top area + bottom area + 4 × middle area).
    let kept = side / 6. * ((w - 2. * top).powi(2) + w * w + 4. * (w - top).powi(2));
    check(&bevelled, w * w * (h - side) + kept, 10, 20);
    // The same distances the other way round are a different chamfer.
    let (other, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_two_distances(target, &edges, [side, top], Some(reference))
    })
    .expect("the top bevels");
    let kept = top / 6. * ((w - 2. * side).powi(2) + w * w + 4. * (w - side).powi(2));
    check(&other, w * w * (h - top) + kept, 10, 20);
    // Two distances need a reference face that each edge bounds.
    for reference in [None, Some(face_at_height(&part, 0.))] {
        assert!(matches!(
            edit_fork(&part, |target| golf_ops::chamfer_two_distances(
                target,
                &edges,
                [top, side],
                reference
            )),
            Err(OpError::Invalid(_))
        ));
    }
}

/// A prism 10 high on a cubic from (0, 0) up and over to (10, 0), closed below by three lines
/// through (10, -5) and (0, -5): its curved wall is an extrusion of the cubic, which leaves its
/// end walls x = 0 and x = 10 at 135°.
fn arched_prism() -> Part {
    let cubic = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("cubic knots"),
        vec![
            Point2::new(0., 0.),
            Point2::new(3., 3.),
            Point2::new(7., 3.),
            Point2::new(10., 0.),
        ],
        None,
    )
    .expect("a cubic");
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.add(golf_sketch::Entity::Spline(cubic));
    sketch.segment(Point2::new(10., 0.), Point2::new(10., -5.));
    sketch.segment(Point2::new(10., -5.), Point2::new(0., -5.));
    sketch.segment(Point2::new(0., -5.), Point2::new(0., 0.));
    let region = regions(&wires(&sketch, 1e-9).expect("valid curves"))
        .pop()
        .expect("the curves bound a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 10.)
        .expect("it extrudes")
        .0
}

/// How far the fitted contact on the top may be from its distance from the arch: the base
/// tolerance the fit is made within.
const FIT: f64 = golf_core::geometry::BASE_TOLERANCE;
/// How far a point of the arch moved down its wall may be from the arch's point moved back, by
/// the rounding of the move.
const MOVE_ROUNDING: f64 = 1e-11;

#[test]
fn bevelling_a_spline_by_two_distances_sets_it_back_across_the_top_and_down_the_wall() {
    let (top, side) = (1., 2.);
    let part = arched_prism();
    let arch = edges(&part, |a, b| {
        [a, b]
            .iter()
            .all(|p| (p.z - 10.).abs() <= FIT && p.y.abs() <= FIT)
            && a.x != b.x
    });
    assert_eq!(arch.len(), 1);
    let reference = face_at_height(&part, 10.);
    let (bevelled, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_two_distances(target, &arch, [top, side], Some(reference))
    })
    .expect("the arch bevels");
    assert_eq!(bevelled.validate(), Vec::<Issue>::new());
    assert_eq!(
        (bevelled.faces().count(), bevelled.edges().count()),
        (7, 15)
    );
    let mesh = common::whole_mesh(&bevelled, &Tolerance::new(0.05, 0.3)).expect("the part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
    let original = part.edge_record(arch[0]).expect("the arch exists");
    let curve = |e: EdgeKey| {
        let rec = bevelled.edge_record(e).expect("the edge exists");
        (rec.owned_curve_local(), rec.range())
    };
    // On the wall the bevel meets the arch moved down `side`, at the arch's own parameters.
    let wall = edges(&bevelled, |a, b| {
        (a.z - 10. + side).abs() <= FIT && (b.z - 10. + side).abs() <= FIT
    });
    let &[wall] = wall.as_slice() else {
        panic!("one edge runs along the wall: {wall:?}");
    };
    let (moved, (from, to)) = curve(wall);
    assert_eq!((from, to), original.range());
    for i in 0..=16 {
        let u = golf_core::geometry::Umm(from.0 + (to.0 - from.0) * f64::from(i) / 16.);
        let back = moved.point(u) + golf_spaces::Vector3::Z * side;
        assert!((back - original.curve_local().point(u)).length() <= MOVE_ROUNDING);
    }
    // On the top it meets the curve `top` in from the arch, which runs on past the arch's ends to
    // the end walls, where the obtuse corners leave it inside them at the arch's ends.
    let inside = edges(&bevelled, |a, b| {
        (a.z - 10.).abs() <= FIT
            && (b.z - 10.).abs() <= FIT
            && a.y < -top
            && b.y < -top
            && a.y > -2. * top
            && b.y > -2. * top
    });
    let &[inside] = inside.as_slice() else {
        panic!("one edge runs along the top: {inside:?}");
    };
    let (offset, (from, to)) = curve(inside);
    for i in 1..16 {
        let u = golf_core::geometry::Umm(from.0 + (to.0 - from.0) * f64::from(i) / 16.);
        let p = offset.point(u);
        assert!((p.z - 10.).abs() <= FIT, "{p:?} is off the top");
        let foot = original
            .curve_local()
            .project(&p, None)
            .expect("the point projects onto the arch");
        let (lo, hi) = original.range();
        if lo.0 < foot.0 && foot.0 < hi.0 {
            let apart = (p - original.curve_local().point(foot)).length();
            assert!((apart - top).abs() <= FIT, "{p:?} is {apart} from the arch");
        }
    }
    let [start, end] = [from, to].map(|u| offset.point(u));
    assert!(
        start.x.abs() <= FIT && (end.x - 10.).abs() <= FIT
            || end.x.abs() <= FIT && (start.x - 10.).abs() <= FIT,
        "the top's contact ends on the end walls, not at {start:?} and {end:?}"
    );
}

#[test]
fn bevelling_a_circle_by_two_distances_cuts_a_cone_of_those_legs() {
    let (r, h, (top, side)) = (5., 5., (1., 2.));
    let part = golf_ops::cylinder(r, h).expect("the cylinder is valid").0;
    let rim = at_height(&part, h);
    let reference = face_at_height(&part, h);
    let (bevelled, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_two_distances(target, &rim, [top, side], Some(reference))
    })
    .expect("the rim bevels");
    // A right triangle of legs `top` and `side`, its centroid top / 3 in from the rim, turned
    // about the axis.
    let cut = top * side / 2. * 2. * PI * (r - top / 3.);
    check(&bevelled, PI * r * r * h - cut, 4, 3);
}

/// A cone widening upward at 30° from its axis, its top rim bevelled 0.5 along the top and 1 along
/// the cone: both circles the bevel meets the faces along have radius 2.5, and the bevel is still
/// a cone.
#[test]
fn bevelling_a_rim_to_two_circles_of_one_radius_cuts_a_cone() {
    let height = 3_f64.sqrt();
    let part = golf_ops::cone(2., 3., height).expect("the cone is valid").0;
    let rim = rings(&part, |p| p.z > height / 2.);
    assert_eq!(rim.len(), 1);
    let top = part
        .faces()
        .map(|(f, _)| f)
        .find(|f| {
            kinds_of(&part, *f) == "plane"
                && part
                    .face(*f)
                    .ok()
                    .and_then(|face| face.point_inside_local())
                    .is_some_and(|(_, p)| p.z > height / 2.)
        })
        .expect("the cone has a top");
    let (bevelled, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_two_distances(target, &rim, [0.5, 1.], Some(top))
    })
    .expect("the rim bevels");
    assert_eq!(sorted_kinds(&bevelled), ["cone", "cone", "plane", "plane"]);
    // A right triangle of legs 0.5 and √3 / 2 at the rim, its centroid 8 / 3 from the axis,
    // turned about the axis.
    let cut = 0.5 * height / 2. / 2. * 2. * PI * 8. / 3.;
    check(&bevelled, PI * height * (4. + 6. + 9.) / 3. - cut, 4, 3);
}

/// How far a moved vertex may be from where the placement takes its corner, by rounding.
const RIDGE_ROUNDING: f64 = 1e-9;

/// Each of `count` placements within 1 of the origin, turned about three axes by angles spread
/// over the circle.
fn spread_placements(count: usize) -> Vec<Isometry3> {
    /// The fractional part of its multiples spreads over [0, 1) without repeating.
    const STEP: f64 = 0.618_033_988_749_895;
    (1..=count)
        .map(|i| {
            let [a, b, c, x, y, z] =
                [1., 2., 3., 4., 5., 6.].map(|k: f64| (k * i as f64 * STEP).fract());
            Isometry3::from_parts(
                golf_spaces::Vector3::new(2. * x - 1., 2. * y - 1., 2. * z - 1.),
                golf_spaces::Rotation3::from_rotation_z(2. * PI * c)
                    * golf_spaces::Rotation3::from_rotation_y(2. * PI * b)
                    * golf_spaces::Rotation3::from_rotation_x(2. * PI * a),
            )
        })
        .collect()
}

#[test]
fn a_ridge_whose_faces_are_a_degree_apart_rounds_in_any_placement() {
    let r = 1.;
    for angle in [1_f64, 0.3] {
        // The two top faces rise to the ridge at half the angle between their normals.
        let normals = angle.to_radians();
        let rise = 5. * golf_spaces::real::tan(normals / 2.);
        let body = extruded(&polygon(&[
            Point2::new(0., 0.),
            Point2::new(10., 0.),
            Point2::new(10., 5.),
            Point2::new(5., 5. + rise),
            Point2::new(0., 5.),
        ]));
        // The prism, 5 deep, less the section the blend takes along the ridge.
        let volume = 5. * (50. + 5. * rise)
            - 5. * r * r * (golf_spaces::real::tan(normals / 2.) - normals / 2.);
        for at in spread_placements(100) {
            let placed = common::placed(&body, &at);
            let ends = [0., 5.].map(|z| at * Point3::new(5., 5. + rise, z));
            let ridge = edges(&placed, |a, b| {
                ends.iter()
                    .all(|end| (*end - a).length().min((*end - b).length()) <= RIDGE_ROUNDING)
            });
            assert_eq!(ridge.len(), 1);
            let (round, _) = edit_fork(&placed, |target| golf_ops::fillet_cut(target, &ridge, r))
                .unwrap_or_else(|error| panic!("{angle} degrees, placed by {at:?}: {error:?}"));
            check(&round, volume, 8, 18);
        }
    }
}

/// `μ` of the conic `(x + y - r)² = μ x y` in which a plane across a square corner cuts the cone
/// of a varying fillet along it, whose radius changes by `k` per length of edge, in axes along the
/// corner's sides. The conic touches the sides `r` from the corner, where the cone touches them,
/// and crosses the diagonal where the cone's generator nearest the edge does. That generator is
/// at `ψ - α` from the edge, where the axis is at `ψ` from it and `α` is the cone's half angle.
fn varying_conic(k: f64) -> f64 {
    use golf_spaces::real;
    let k = k.abs();
    let sqrt2 = 2_f64.sqrt();
    let (psi, alpha) = (
        real::atan(sqrt2 * k),
        real::asin(k / (1. + 2. * k * k).sqrt()),
    );
    // `r / d`, with `(d, d)` the conic's point on the diagonal.
    (2. - sqrt2 * k / real::tan(psi - alpha)).powi(2)
}

/// The share of `r²` that the slice of a varying fillet's cone cuts from the triangle between a
/// square corner and the two points `r` along its sides where the cone touches them: a segment of
/// the ellipse [`varying_conic`], whose area has a closed form.
fn varying_segment(k: f64) -> f64 {
    conic_segment(varying_conic(k))
}

/// The area between the chord `x + y = 1` and the ellipse `(x + y - 1)² = μ x y`, which touches
/// the axes at `(1, 0)` and `(0, 1)`, on the side nearer the origin, in axes of unit length at
/// right angles. In axes at another angle or of other lengths it is the same share of the
/// parallelogram they span.
fn conic_segment(mu: f64) -> f64 {
    use golf_spaces::real;
    let sqrt2 = 2_f64.sqrt();
    // Along the diagonal `s = (x + y)/√2` and across it `w`: `(μ/2) w² + a (s - s0)² = r² μ/(2a)`
    // with `s0 = √2 r / a`; the chord is at `s = r/√2`.
    let a = 2. - mu / 2.;
    let (along, across) = ((mu / 2.).sqrt() / a, 1. / a.sqrt());
    let h = (sqrt2 / a - 1. / sqrt2) / along;
    along * across * (real::acos(h) - h * (1. - h * h).sqrt())
}

/// The volume between a square corner of `height` and a varying fillet along it whose radius goes
/// from `radii[0]` to `radii[1]`. The slices are similar about the apex, so the cone takes the
/// share `σ` of each slice's `r²` from the triangle of `r²/2` between the contact lines.
fn varying_corner_volume(height: f64, radii: [f64; 2]) -> f64 {
    let [a, b] = radii;
    (0.5 - varying_segment((b - a) / height)) * height * (a * a + a * b + b * b) / 3.
}

/// The radius at height `z` of a varying fillet along an upright edge of `part`, given by its
/// radii at the edge's start and end vertex.
fn radius_at(part: &Part, edge: EdgeKey, radii: [f64; 2]) -> impl Fn(f64) -> f64 {
    let [start, end] = part
        .edge_record(edge)
        .expect("the edge exists")
        .ends()
        .map(|v| {
            part.vertex_query(v)
                .expect("the vertex exists")
                .point()
                .expect("placed vertex")
                .raw()
                .z
        });
    move |z| radii[0] + (radii[1] - radii[0]) * (z - start) / (end - start)
}

/// Checks that the fillet's cone, in each slice `z`, is the conic `(x + y - r)² = μ x y` in the
/// corner's own axes from `corner` along `axes`, that its two ends are arcs of ellipses on that
/// conic, and that it touches each side face along its contact line with the face's outward
/// normal, `normals[k]` for the face across `axes[k]`.
fn check_varying_cone(
    part: &Part,
    corner: Point2,
    axes: [golf_spaces::Vector3; 2],
    normals: [golf_spaces::Vector3; 2],
    height: f64,
    radius: impl Fn(f64) -> f64,
) {
    let [cone] = part
        .faces()
        .filter(|(f, _)| kinds_of(part, *f) == "cone")
        .map(|(f, _)| f)
        .collect::<Vec<_>>()[..]
    else {
        panic!("the fillet is one cone");
    };
    let surface = part.face(cone).expect("the face exists").surface_local();
    let same = part
        .face_record(cone)
        .expect("the face exists")
        .same_sense();
    let local = |p: Point3| {
        let d = p - Point3::new(corner.x, corner.y, p.z);
        (d.dot(axes[0]), d.dot(axes[1]))
    };
    let world =
        |x: f64, y: f64, z: f64| Point3::new(corner.x, corner.y, z) + axes[0] * x + axes[1] * y;
    let largest = radius(height).max(radius(0.));
    let mu = varying_conic((radius(height) - radius(0.)) / height);
    let on_conic = |p: Point3| {
        let ((x, y), r) = (local(p), radius(p.z));
        ((x + y - r).powi(2) - mu * x * y).abs() <= RADIUS_ROUNDING * largest * largest
    };
    let ends = part
        .edges()
        .filter_map(|(_, rec)| match rec.curve_local().as_free() {
            Some((curve, _))
                if matches!(curve.as_ref(), golf_core::geometry::Curve::Ellipse(_)) =>
            {
                Some(rec)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(ends.len(), 2);
    for rec in ends {
        let (from, to) = rec.range();
        for i in 0..=8 {
            let u = from.0 + (to.0 - from.0) * f64::from(i) / 8.;
            let p = rec.curve_local().point(golf_core::geometry::Umm(u));
            assert!(
                p.z == 0. || p.z == height,
                "the end at {p:?} is not on an end face"
            );
            assert!(on_conic(p), "the end's point {p:?} is not on the cone");
        }
    }
    for i in 0..=8 {
        let z = height * f64::from(i) / 8.;
        let r = radius(z);
        for t in [0.25, 0.5, 0.75] {
            let uv = surface
                .project(&world(r * t, r * (1. - t), z), None)
                .expect("the point projects");
            let p = surface.point(uv);
            assert!(on_conic(p), "the cone's point {p:?} is not on its slice");
        }
        for (k, side) in normals.iter().enumerate() {
            let on = match k {
                0 => world(0., r, z),
                _ => world(r, 0., z),
            };
            let uv = surface.project(&on, None).expect("the point projects");
            let normal = surface
                .outward_normal(uv, same)
                .expect("the cone has a normal there");
            assert!(
                (normal - *side).length() <= RADIUS_ROUNDING,
                "the normal {normal:?} at {on:?} is not the side's"
            );
        }
    }
}

/// Checks that `part` has a vertex at each of `expected`, among points of `size`.
fn assert_has_points(part: &Part, expected: &[Point3], size: f64) {
    let points = part
        .edges()
        .flat_map(|(_, rec)| rec.ends())
        .map(|v| {
            part.vertex_query(v)
                .expect("the vertex exists")
                .point()
                .expect("placed vertex")
                .raw()
        })
        .collect::<Vec<_>>();
    for e in expected {
        assert!(
            points
                .iter()
                .any(|p| (*p - *e).length() <= RADIUS_ROUNDING * size),
            "no vertex at {e:?}"
        );
    }
}

#[test]
fn a_varying_fillet_along_a_boxs_edge_is_a_cone_touching_both_faces_along_slanted_lines() {
    let part = cube();
    let upright = edges(&part, |a, b| {
        a.x == 0. && b.x == 0. && a.y == 0. && b.y == 0.
    });
    assert_eq!(upright.len(), 1);
    let radii = [1., 3.];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_linear(target, &[(upright[0], radii)])
    })
    .expect("the edge rounds");
    check(&round, 1000. - varying_corner_volume(10., radii), 7, 15);
    assert_eq!(
        sorted_kinds(&round),
        ["cone", "plane", "plane", "plane", "plane", "plane", "plane"]
    );
    let radius = radius_at(&part, upright[0], radii);
    let ends = [0., 10.];
    assert_has_points(&round, &ends.map(|z| Point3::new(0., radius(z), z)), 10.);
    assert_has_points(&round, &ends.map(|z| Point3::new(radius(z), 0., z)), 10.);
    let axes = [golf_spaces::Vector3::X, golf_spaces::Vector3::Y];
    let normals = axes.map(|a| -a);
    check_varying_cone(&round, Point2::new(0., 0.), axes, normals, 10., radius);
}

#[test]
fn a_varying_fillet_along_an_inner_edge_adds_material() {
    let part = l_shape();
    let inner = edges(&part, |a, b| {
        a.x == 4. && a.y == 4. && b.x == 4. && b.y == 4.
    });
    assert_eq!(inner.len(), 1);
    let radii = [2., 1.];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_linear(target, &[(inner[0], radii)])
    })
    .expect("the edge rounds");
    check(&round, 320. + varying_corner_volume(5., radii), 9, 21);
    let radius = radius_at(&part, inner[0], radii);
    let ends = [0., 5.];
    assert_has_points(
        &round,
        &ends.map(|z| Point3::new(4. + radius(z), 4., z)),
        10.,
    );
    assert_has_points(
        &round,
        &ends.map(|z| Point3::new(4., 4. + radius(z), z)),
        10.,
    );
    // The sides face into the notch, where the fillet lies.
    let axes = [golf_spaces::Vector3::X, golf_spaces::Vector3::Y];
    check_varying_cone(&round, Point2::new(4., 4.), axes, axes, 5., radius);
}

/// A varying fillet along a straight edge between two planes: its cone and the two faces bound a
/// region shaped as a cone about the apex, the point of the edge where the radius would be zero.
struct VaryingWedge {
    apex: Point3,
    /// From the apex along the edge, the way the radius grows.
    along: golf_spaces::Vector3,
    /// From the apex along the line where the cone touches each face.
    contacts: [golf_spaces::Vector3; 2],
    /// From the apex along the cone's line nearest the edge.
    nearest: golf_spaces::Vector3,
}

impl VaryingWedge {
    /// The fillet with `radii` at the ends of `edge`, between faces that run from it along the
    /// unit vectors `inward`, which are square to it.
    fn new(edge: [Point3; 2], inward: [golf_spaces::Vector3; 2], radii: [f64; 2]) -> Self {
        use golf_spaces::real;
        let span = edge[1] - edge[0];
        let k = (radii[1] - radii[0]) / span.length();
        let along = span.normalize() * k.signum();
        let k = k.abs();
        let half = real::acos(inward[0].dot(inward[1])) / 2.;
        // A ball of radius r has its centre r / sin(half) along the bisector, so the axis leaves
        // the edge at ψ and the cone's half angle α has sine k over the axis's length per edge.
        let slope = k / real::sin(half);
        let (psi, alpha) = (
            real::atan(slope),
            real::asin(k / (1. + slope * slope).sqrt()),
        );
        let bisector = (inward[0] + inward[1]).normalize();
        Self {
            apex: edge[0] - span * (radii[0] / (radii[1] - radii[0])),
            along,
            // A ball touches each face r / tan(half) from the edge.
            contacts: inward.map(|u| along + u * (k / real::tan(half))),
            nearest: along * real::cos(psi - alpha) + bisector * real::sin(psi - alpha),
        }
    }

    /// The volume of the region from the apex to the plane through `point` square to `normal`,
    /// and where the two contact lines cross that plane. The region's section by the plane lies
    /// between the faces' lines from the edge's point and an arc of an ellipse touching them at
    /// the contacts, which [`conic_segment`] measures; the volume is a third of its area times
    /// the apex's height above the plane.
    fn up_to(&self, point: Point3, normal: golf_spaces::Vector3) -> (f64, [Point3; 2]) {
        let hit = |d: golf_spaces::Vector3| {
            self.apex + d * ((point - self.apex).dot(normal) / d.dot(normal))
        };
        let corner = hit(self.along);
        let contacts = self.contacts.map(hit);
        let [a, b] = contacts.map(|t| t - corner);
        let w = hit(self.nearest) - corner;
        // `w = x a + y b`, solved with the dot products.
        let (aa, ab, bb, wa, wb) = (a.dot(a), a.dot(b), b.dot(b), w.dot(a), w.dot(b));
        let det = aa * bb - ab * ab;
        let (x, y) = ((wa * bb - wb * ab) / det, (wb * aa - wa * ab) / det);
        let mu = (x + y - 1.).powi(2) / (x * y);
        let area = a.cross(b).length() * (0.5 - conic_segment(mu));
        let height = (point - self.apex).dot(normal).abs();
        (area * height / 3., contacts)
    }
}

/// Checks that `fillet_linear` with both radii `r` on `edges` makes the part `fillet` makes:
/// the same kinds of face in the same order and the same vertices.
fn assert_equal_radii_round_as_fillet(part: &Part, edges: &[EdgeKey], r: f64) {
    let pairs = edges.iter().map(|&e| (e, [r, r])).collect::<Vec<_>>();
    let (varying, _) = edit_fork(part, |target| golf_ops::fillet_linear(target, &pairs))
        .expect("the edges round with equal radii");
    let (round, _) =
        edit_fork(part, |target| golf_ops::fillet(target, edges, r)).expect("the edges round");
    let points = |part: &Part| {
        part.edges()
            .flat_map(|(_, rec)| rec.ends())
            .map(|v| {
                part.vertex_query(v)
                    .expect("the vertex exists")
                    .point()
                    .expect("placed vertex")
                    .raw()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&varying), kinds(&round));
    assert_eq!(points(&varying), points(&round));
    assert_eq!(varying.validate(), Vec::<Issue>::new());
}

#[test]
fn a_varying_fillet_of_equal_radii_is_the_fillet_of_that_radius() {
    let part = golf_ops::cuboid(10., 20., 5.).expect("the box is valid").0;
    let upright = edges(&part, |a, b| a.x == b.x && a.y == b.y);
    assert_equal_radii_round_as_fillet(&part, &upright, 2.);
    // Edges that meet at a corner, and a ring that is not a line, round as `fillet` rounds them.
    let cube = cube();
    let corner = Point3::new(10., 10., 10.);
    let at_corner = edges(&cube, |a, b| a == corner || b == corner);
    assert_eq!(at_corner.len(), 3);
    assert_equal_radii_round_as_fillet(&cube, &at_corner, 2.);
    let cylinder = golf_ops::cylinder(3.6, 5.)
        .expect("the cylinder is valid")
        .0;
    assert_equal_radii_round_as_fillet(&cylinder, &rings(&cylinder, |p| p.z == 5.), 1.);
}

#[test]
fn a_varying_fillet_between_faces_at_another_angle_meets_slanted_ends_in_any_placement() {
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Placed;
    use golf_spaces::Vector3;
    // A parallelogram with a 60 degree corner at the origin, moved up a slanted line, so that its
    // upright edges meet the end faces aslant and its side faces meet at other angles.
    let (cos, sin) = (0.5, 3f64.sqrt() / 2.);
    let corners = [
        (0., 0.),
        (10., 0.),
        (10. + 5. * cos, 5. * sin),
        (5. * cos, 5. * sin),
    ];
    let region = regions(
        &wires(&polygon(&corners.map(|(x, y)| Point2::new(x, y))), 1e-9)
            .expect("the curves are valid"),
    )
    .pop()
    .expect("the curves bound a region");
    let top = Point3::new(1., 0.5, 6.);
    let (line, isometry) = Line::between(&Point3::ZERO, &top).expect("the ends are apart");
    let path = Placed::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("the line's placement is rigid"),
    );
    let (prism, _) = golf_ops::sweep_translated(&region, &Isometry3::IDENTITY, &[path])
        .expect("the parallelogram sweeps up the line");
    let edge = [Point3::ZERO, top];
    let inward = [Vector3::X, Vector3::new(cos, sin, 0.)].map(|d| {
        let along = top - Point3::ZERO;
        (d - along * (d.dot(along) / along.length_squared())).normalize()
    });
    let radii = [0.5, 1.5];
    let wedge = VaryingWedge::new(edge, inward, radii);
    let (below, bottom) = wedge.up_to(Point3::ZERO, Vector3::Z);
    let (above, top_contacts) = wedge.up_to(top, Vector3::Z);
    let prism_volume = 5. * sin * 10. * top.z;
    // Between faces at right angles and ends square to the edge, the region is the one
    // `varying_corner_volume` gives.
    let square_edge = [Point3::ZERO, Point3::new(0., 0., 10.)];
    let square = VaryingWedge::new(square_edge, [Vector3::X, Vector3::Y], [1., 3.]);
    let square_volume =
        square.up_to(square_edge[1], Vector3::Z).0 - square.up_to(square_edge[0], Vector3::Z).0;
    let expected = varying_corner_volume(10., [1., 3.]);
    assert!(
        (square_volume - expected).abs() <= RADIUS_ROUNDING * expected,
        "the wedge's volume {square_volume} is not the square corner's {expected}"
    );
    let far = 1e6;
    let near = |a: Point3, b: Point3| (a - b).length() <= RADIUS_ROUNDING * far;
    for at in spread_placements(4)
        .into_iter()
        .map(|at| Isometry3::from_parts(at.translation * far, at.rotation))
    {
        let placed = common::placed(&prism, &at);
        let ends = edge.map(|p| at * p);
        let upright = edges(&placed, |a, b| {
            (near(a, ends[0]) && near(b, ends[1])) || (near(a, ends[1]) && near(b, ends[0]))
        });
        assert_eq!(upright.len(), 1, "placed by {at:?}");
        // The radii are at golf's start and end vertex.
        let [start, _] = placed
            .edge_record(upright[0])
            .expect("the edge exists")
            .ends()
            .map(|v| {
                placed
                    .vertex_query(v)
                    .expect("the vertex exists")
                    .point()
                    .expect("placed vertex")
                    .raw()
            });
        let given = match near(start, ends[0]) {
            true => radii,
            false => [radii[1], radii[0]],
        };
        let (round, _) = edit_fork(&placed, |target| {
            golf_ops::fillet_linear(target, &[(upright[0], given)])
        })
        .unwrap_or_else(|error| panic!("placed by {at:?}: {error:?}"));
        check(&round, prism_volume - (above - below), 7, 15);
        assert_eq!(
            sorted_kinds(&round),
            ["cone", "plane", "plane", "plane", "plane", "plane", "plane"]
        );
        let contacts = bottom
            .iter()
            .chain(&top_contacts)
            .map(|p| at * *p)
            .collect::<Vec<_>>();
        assert_has_points(&round, &contacts, far);
    }
}

/// A half disc of radius 10 above the x axis, extruded 5.
fn half_disc() -> Part {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let mut d = Sketch::new(SketchSurface::XY);
    d.segment(p(-10., 0.), p(10., 0.));
    d.arc(p(0., 0.), p(10., 0.), PI).expect("the arc turns");
    extruded(&d)
}

/// The region a fillet of radius one takes from a square corner: its area, and how far its
/// centroid is from each face.
const CORNER_AREA: f64 = 1. - PI / 4.;
const CORNER_CENTROID: f64 = (10. - 3. * PI) / (3. * (4. - PI));

#[test]
fn a_varying_fillet_along_an_arc_takes_each_section_square_to_it_at_its_radius() {
    let part = half_disc();
    // The arc over the top, whose middle is off the x axis.
    let arc = part
        .edges()
        .filter(|(_, rec)| {
            let (from, to) = rec.range();
            let middle = rec
                .curve_local()
                .point(golf_core::geometry::Umm((from.0 + to.0) / 2.));
            middle.z > 4. && middle.y > 1.
        })
        .map(|(e, rec)| (e, rec.ends()[0]))
        .collect::<Vec<_>>();
    let &[(arc, start)] = arc.as_slice() else {
        panic!("one arc over the top, not {}", arc.len());
    };
    let start = part
        .vertex_query(start)
        .expect("the vertex exists")
        .point()
        .expect("placed vertex")
        .raw();
    let arc = [arc];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_linear(target, &[(arc[0], [1., 2.])])
    })
    .expect("the arc rounds");
    // Each section square to the arc loses the corner region of its radius, turned about the axis
    // at the distance of its centroid: the integral of r²(10 − c r) over half a turn, r from 1 to 2.
    let (squares, cubes) = (7. * PI / 3., 15. * PI / 4.);
    let taken = CORNER_AREA * (10. * squares - CORNER_CENTROID * cubes);
    check(&round, 250. * PI - taken, 5, 9);
    // The fillet ends on the flat face, its radius in from the edge at each end.
    let radius = |x: f64| match x * start.x > 0. {
        true => 1.,
        false => 2.,
    };
    let contacts = [10., -10.].map(|x: f64| {
        [
            Point3::new(x - x.signum() * radius(x), 0., 5.),
            Point3::new(x, 0., 5. - radius(x)),
        ]
    });
    assert_has_points(&round, contacts.as_flattened(), 10.);
}

#[test]
fn a_law_fillet_round_a_rounded_rectangle_meets_on_the_sections_between_its_edges() {
    let (w, d, big) = (20., 12., 3.);
    let part = rounded_rectangle(w, d, big);
    let top = at_height(&part, 5.);
    assert_eq!(top.len(), 8);
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(target, &top, &law(&[0., 0., 0., 1., 1., 1.], &[1., 2., 1.]))
    })
    .expect("the top rounds");
    // The radius along each edge is 1 + 2u − 2u² in the share u of its length: the integrals of
    // its square and cube over the edge are 9/5 and 86/35 of its length.
    let (squares, cubes) = (9. / 5., 86. / 35.);
    let straight = 2. * (w - 2. * big) + 2. * (d - 2. * big);
    let corners = 2. * PI * (big * squares - CORNER_CENTROID * cubes);
    let prism = 5. * (w * d - (4. - PI) * big * big);
    check(
        &round,
        prism - CORNER_AREA * (straight * squares + corners),
        18,
        40,
    );
}

#[test]
fn law_blends_round_a_rounded_rectangle_whose_sizes_differ_where_they_meet_step_on_a_plane() {
    let (w, d, big) = (20., 12., 3.);
    let part = rounded_rectangle(w, d, big);
    let top = at_height(&part, 5.);
    // Each edge's size rises from 1 to 2, so at each of the 8 vertices 2 meets 1. The integrals of
    // the size's square and cube over an edge are 7/3 and 15/4 of its length.
    let (squares, cubes) = (7. / 3., 15. / 4.);
    let straight = 2. * (w - 2. * big) + 2. * (d - 2. * big);
    let prism = 5. * (w * d - (4. - PI) * big * big);
    let rising = law(&[0., 0., 1., 1.], &[1., 2.]);
    let (round, _) = edit_fork(&part, |target| golf_ops::fillet_law(target, &top, &rising))
        .expect("the top rounds");
    // The step at each vertex is a plane face more, its segments on the top and the third edge
    // and the second section 3 edges more.
    let corners = 2. * PI * (big * squares - CORNER_CENTROID * cubes);
    check(
        &round,
        prism - CORNER_AREA * (straight * squares + corners),
        26,
        64,
    );
    assert_eq!(kinds(&round).iter().filter(|k| **k == "plane").count(), 14);
    // A chamfer's corner region is a right triangle, its centroid a third of the size from each
    // face.
    let (bevel, _) = edit_fork(&part, |target| golf_ops::chamfer_law(target, &top, &rising))
        .expect("the top bevels");
    let corners = 2. * PI * (big * squares - cubes / 3.);
    check(&bevel, prism - (straight * squares + corners) / 2., 26, 64);
}

#[test]
fn varying_fillets_that_are_not_supported_or_invalid_are_refused() {
    let varying = |part: &Part, edges: &[EdgeKey], radii: [f64; 2]| {
        let pairs = edges.iter().map(|&e| (e, radii)).collect::<Vec<_>>();
        edit_fork(part, |target| golf_ops::fillet_linear(target, &pairs)).map(|_| ())
    };
    let part = cube();
    let top = edges(&part, |a, b| a.z == 10. && b.z == 10.);
    assert_eq!(
        varying(&part, &top, [1., 2.]),
        Err(OpError::Unsupported("varying fillets meeting at a vertex"))
    );
    // A varying edge that meets an edge of equal radii.
    let corner = Point3::new(10., 10., 10.);
    let at_corner = edges(&part, |a, b| a == corner || b == corner);
    assert_eq!(
        edit_fork(&part, |target| {
            golf_ops::fillet_linear(
                target,
                &[(at_corner[0], [1., 2.]), (at_corner[1], [1., 1.])],
            )
        })
        .map(|_| ()),
        Err(OpError::Unsupported("varying fillets meeting at a vertex"))
    );
    assert_eq!(
        varying(&part, &top[..1], [1., 0.]),
        Err(OpError::Invalid("a fillet needs a positive radius"))
    );
    assert_eq!(
        varying(&part, &top[..1], [1., 11.]),
        Err(OpError::Invalid(
            "a blend too large for the edges beside it"
        ))
    );
    // The D's arc ends where its face runs on smoothly into the sides.
    let d = d_shape();
    let arc = edges(&d, |a, b| a.z == 5. && b.z == 5. && a.y == 5. && b.y == 5.);
    assert_eq!(
        varying(&d, &arc, [1., 2.]),
        Err(OpError::Unsupported(
            "an open chain not ending on a perpendicular plane"
        ))
    );
    let right = edges(&d, |a, b| {
        a.x == 10. && b.x == 10. && a.z == 5. && b.z == 5.
    });
    assert_eq!(
        varying(&d, &right, [1., 2.]),
        Err(OpError::Unsupported(
            "blending next to a face that is not a plane"
        ))
    );
}

#[test]
fn an_empty_linear_fillet_is_refused() {
    assert!(matches!(
        golf_ops::fillet_linear(&mut cube(), &[]),
        Err(golf_ops::OpError::Invalid("no edges to blend"))
    ));
}

#[test]
fn adjacent_unequal_radii_report_the_consumed_edge() {
    let part = cube();
    let corner = Point3::new(10., 10., 10.);
    let at = edges(&part, |a, b| a == corner || b == corner);
    for pair in [[at[0], at[1]], [at[1], at[0]]] {
        let mut target = part.fork().expect("independent box for this selection").0;
        let before = target.edges().map(|(e, _)| e).collect::<Vec<_>>();
        assert!(matches!(
            golf_ops::fillet_linear(&mut target, &[(pair[0], [1., 1.]), (pair[1], [2., 2.])]),
            Err(golf_ops::OpError::Unsupported(
                "an edge consumed by a fillet of another radius"
            ))
        ));
        assert_eq!(target.edges().map(|(e, _)| e).collect::<Vec<_>>(), before);
    }
}

/// A 20 mm cube's upright edge along x = y = 0, and where it starts and the way it runs.
fn law_edge() -> (Part, EdgeKey, Point3, golf_spaces::Vector3) {
    let part = golf_ops::cuboid(20., 20., 20.).expect("the box is valid").0;
    let upright = edges(&part, |a, b| {
        a.x == 0. && b.x == 0. && a.y == 0. && b.y == 0.
    });
    assert_eq!(upright.len(), 1);
    let [start, end] = part
        .edge_record(upright[0])
        .expect("the edge exists")
        .ends()
        .map(|v| {
            part.vertex_query(v)
                .expect("the vertex exists")
                .point()
                .expect("placed vertex")
                .raw()
        });
    (part, upright[0], start, (end - start).normalize())
}

/// The piecewise linear radius through `radii` at equal shares of a 20 mm edge.
fn linear_pieces(radii: &[f64]) -> impl Fn(f64) -> f64 + '_ {
    move |s| {
        let step = 20. / (radii.len() - 1) as f64;
        let k = ((s / step).floor() as usize).min(radii.len() - 2);
        let t = (s - step * k as f64) / step;
        radii[k] + (radii[k + 1] - radii[k]) * t
    }
}

/// The least over the balls along the edge, and along it past its ends where the fillet's surface
/// runs on to meet the end faces, of the distance from `x` to each ball's surface grown by `grow`,
/// where the ball at `s` from `start` along `along` has radius `radius(s)` and touches the faces
/// x = 0 and y = 0 from inside the cube.
fn from_grown_balls(
    x: Point3,
    start: Point3,
    along: golf_spaces::Vector3,
    radius: &impl Fn(f64) -> f64,
    grow: f64,
) -> f64 {
    let d = |s: f64| {
        let r = radius(s);
        let c = start + along * s + golf_spaces::Vector3::new(r, r, 0.);
        (x - c).length() - r - grow
    };
    let samples = 6000;
    let best = (0..=samples)
        .map(|i| -5. + 30. * f64::from(i) / f64::from(samples))
        .min_by(|a, b| d(*a).total_cmp(&d(*b)))
        .expect("samples");
    let step = 30. / f64::from(samples);
    let (mut lo, mut hi) = (best - step, best + step);
    for _ in 0..200 {
        let (a, b) = (lo + (hi - lo) / 3., hi - (hi - lo) / 3.);
        match d(a) <= d(b) {
            true => hi = b,
            false => lo = a,
        }
    }
    d((lo + hi) / 2.)
}

/// Checks that a point inside each curved face, and the middle of each edge of one, is on the
/// surface of the balls of `radius` along the edge, and inside none of them.
fn assert_on_balls(
    part: &Part,
    start: Point3,
    along: golf_spaces::Vector3,
    radius: impl Fn(f64) -> f64,
) {
    assert_on_grown_balls(part, start, along, &radius, 0.);
}

/// [`assert_on_balls`], each ball grown by `grow` about its centre.
fn assert_on_grown_balls(
    part: &Part,
    start: Point3,
    along: golf_spaces::Vector3,
    radius: &impl Fn(f64) -> f64,
    grow: f64,
) {
    let bound = golf_spaces::rounding::over(1 << 10, 40.);
    let curved = |f: golf_core::part::FaceKey| kinds_of(part, f) != "plane";
    for (f, _) in part.faces().filter(|(f, _)| curved(*f)) {
        let (_, x) = part
            .face(f)
            .expect("the face exists")
            .point_inside_local()
            .expect("the face has a point inside");
        let gap = from_grown_balls(x, start, along, radius, grow);
        assert!(
            gap.abs() <= bound,
            "a point of a {} is {gap} from the balls",
            kinds_of(part, f)
        );
    }
    for (e, rec) in part.edges() {
        let faces = part.edge_faces(e).expect("the edge has faces");
        if !faces.iter().any(|f| curved(*f)) {
            continue;
        }
        let (from, to) = rec.range();
        let x = rec
            .curve_local()
            .point(golf_core::geometry::Umm((from.0 + to.0) / 2.));
        let gap = from_grown_balls(x, start, along, radius, grow);
        // A fitted end of a canal is within its share of the edge's tolerance.
        assert!(
            gap.abs() <= rec.tolerance(),
            "an edge's middle is {gap} from the balls"
        );
    }
}

fn law(knots: &[f64], radii: &[f64]) -> golf_ops::RadiusLaw {
    golf_ops::RadiusLaw {
        knots: knots.to_vec(),
        radii: radii.to_vec(),
    }
}

#[test]
fn a_varying_law_with_no_edges_is_refused() {
    let (part, _, _, _) = law_edge();
    let varying = law(&[0., 0., 1., 1.], &[1., 3.]);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet_law(target, &[], &varying)).map(|_| ()),
        Err(OpError::Invalid("no edges to blend"))
    );
    assert_eq!(
        edit_fork(&part, |target| golf_ops::chamfer_law(target, &[], &varying)).map(|_| ()),
        Err(OpError::Invalid("no edges to blend"))
    );
}

#[test]
fn a_law_of_one_linear_span_is_the_varying_fillet() {
    let (part, edge, _, _) = law_edge();
    let (linear, _) = edit_fork(&part, |target| {
        golf_ops::fillet_linear(target, &[(edge, [1., 3.])])
    })
    .expect("the edge rounds");
    let (lawful, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(target, &[edge], &law(&[0., 0., 1., 1.], &[1., 3.]))
    })
    .expect("the edge rounds");
    check(&lawful, 8000. - varying_corner_volume(20., [1., 3.]), 7, 15);
    assert_eq!(sorted_kinds(&lawful), sorted_kinds(&linear));
}

#[test]
fn a_law_whose_slope_rises_at_a_knot_puts_a_band_of_its_ball_between_two_cones() {
    let (part, edge, start, along) = law_edge();
    let radii = [4., 2., 4.];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(target, &[edge], &law(&[0., 0., 0.5, 1., 1.], &radii))
    })
    .expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!((round.faces().count(), round.edges().count()), (9, 19));
    assert_eq!(
        sorted_kinds(&round),
        [
            "cone", "cone", "plane", "plane", "plane", "plane", "plane", "plane", "sphere"
        ]
    );
    assert_on_balls(&round, start, along, linear_pieces(&radii));
}

#[test]
fn a_quadratic_law_with_a_knot_where_it_stays_linear_gives_the_same_cones_and_band() {
    let (part, edge, start, along) = law_edge();
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(
            target,
            &[edge],
            &law(&[0., 0., 0., 0.5, 0.5, 1., 1., 1.], &[4., 3., 2., 3., 4.]),
        )
    })
    .expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!(
        sorted_kinds(&round),
        [
            "cone", "cone", "plane", "plane", "plane", "plane", "plane", "plane", "sphere"
        ]
    );
    assert_on_balls(&round, start, along, linear_pieces(&[4., 2., 4.]));
}

#[test]
fn a_law_whose_slope_drops_at_a_knot_has_its_cones_meet_in_a_plane_curve() {
    let (part, edge, start, along) = law_edge();
    let radii = [3., 2., 4., 2., 3.];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(
            target,
            &[edge],
            &law(&[0., 0., 0.25, 0.5, 0.75, 1., 1.], &radii),
        )
    })
    .expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    // Bands at the two knots where the slope rises, a crease where it drops.
    assert_eq!((round.faces().count(), round.edges().count()), (12, 26));
    assert_eq!(
        sorted(
            kinds(&round)
                .into_iter()
                .filter(|k| *k != "plane")
                .collect()
        ),
        ["cone", "cone", "cone", "cone", "sphere", "sphere"]
    );
    assert_on_balls(&round, start, along, linear_pieces(&radii));
}

#[test]
fn a_quadratic_law_rounds_the_edge_with_one_canal_face_on_its_balls() {
    let (part, edge, start, along) = law_edge();
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(
            target,
            &[edge],
            &law(&[0., 0., 0., 1., 1., 1.], &[4., 2., 4.]),
        )
    })
    .expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!((round.faces().count(), round.edges().count()), (7, 15));
    let mesh = common::whole_mesh(&round, &Tolerance::new(0.05, 0.3)).expect("the part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
    // The Bézier law 4, 2, 4 over the edge's 20 mm.
    let radius = |s: f64| {
        let t = s / 20.;
        4. * (1. - t).powi(2) + 4. * t * (1. - t) + 4. * t * t
    };
    assert_on_balls(&round, start, along, radius);
}

#[test]
fn a_cubic_law_rounds_the_edge_with_one_canal_face_on_its_balls() {
    let (part, edge, start, along) = law_edge();
    let radii = [2., 3., 5., 3.];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(
            target,
            &[edge],
            &law(&[0., 0., 0., 0., 1., 1., 1., 1.], &radii),
        )
    })
    .expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!((round.faces().count(), round.edges().count()), (7, 15));
    let radius = |s: f64| {
        let t = s / 20.;
        let u = 1. - t;
        radii[0] * u.powi(3)
            + 3. * radii[1] * u * u * t
            + 3. * radii[2] * u * t * t
            + radii[3] * t.powi(3)
    };
    assert_on_balls(&round, start, along, radius);
}

#[test]
fn a_law_whose_slope_drops_between_curved_stretches_is_refused() {
    let (part, edge, _, _) = law_edge();
    assert_eq!(
        edit_fork(&part, |target| {
            golf_ops::fillet_law(
                target,
                &[edge],
                &law(&[0., 0., 0., 0.5, 0.5, 1., 1., 1.], &[2., 4., 5., 4., 2.]),
            )
        })
        .map(|_| ()),
        Err(OpError::Unsupported(
            "a varying fillet whose slope drops where a curved stretch meets another"
        ))
    );
}

#[test]
fn a_quadratic_law_along_an_inner_edge_adds_material() {
    let part = l_shape();
    let inner = edges(&part, |a, b| {
        a.x == 4. && a.y == 4. && b.x == 4. && b.y == 4.
    });
    assert_eq!(inner.len(), 1);
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(
            target,
            &inner,
            &law(&[0., 0., 0., 1., 1., 1.], &[1., 0.5, 1.]),
        )
    })
    .expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!((round.faces().count(), round.edges().count()), (9, 21));
}

/// The Bézier law `radii` over the 20 mm edge `law_edge` gives.
fn bezier_radius(radii: &[f64]) -> impl Fn(f64) -> f64 + '_ {
    move |s| {
        let t = s / 20.;
        let n = radii.len() - 1;
        let binomial = |k: usize| (0..k).fold(1., |c, i| c * (n - i) as f64 / (i + 1) as f64);
        radii
            .iter()
            .enumerate()
            .map(|(k, r)| r * binomial(k) * t.powi(k as i32) * (1. - t).powi((n - k) as i32))
            .sum()
    }
}

#[test]
fn a_law_whose_radius_nears_zero_at_an_end_keeps_its_surface_where_the_radius_is_positive() {
    let (part, edge, start, along) = law_edge();
    // The law continued past the start reaches zero at about 0.53 mm before it.
    let radii = [0.3, 6., 6.];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(target, &[edge], &law(&[0., 0., 0., 1., 1., 1.], &radii))
    })
    .expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    let radius = bezier_radius(&radii);
    let canals = round
        .faces()
        .filter_map(|(f, _)| {
            match round
                .face(f)
                .expect("the face exists")
                .surface_local()
                .geometry
                .as_ref()
            {
                golf_core::geometry::Surface::Nurbs(n) => Some(n.spline().domain()),
                _ => None,
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(canals.len(), 1);
    // The surface's u is the distance along the edge from its start.
    for (lo, hi) in canals {
        assert!(radius(lo[0]) > 0. && radius(hi[0]) > 0., "{lo:?} {hi:?}");
    }
    assert_on_balls(&round, start, along, radius);
}

/// How far `x` is from the surface of the nearest of the balls `record` holds, by a scan over its
/// pieces and a ternary search.
fn off_canal(record: &golf_core::geometry::CanalRecord, x: Point3) -> f64 {
    let radius = |s: f64| {
        let piece = record
            .pieces
            .iter()
            .find(|p| p.from <= s && s <= p.to)
            .unwrap_or(match s < record.pieces[0].from {
                true => &record.pieces[0],
                false => &record.pieces[record.pieces.len() - 1],
            });
        let t = s - piece.start;
        piece
            .coefficients
            .iter()
            .rev()
            .fold(0., |sum, c| sum * t + c)
    };
    let d = |s: f64| {
        let r = radius(s);
        (x - (record.origin + record.along * s + record.centre * r)).length() - r
    };
    let (lo, hi) = (
        record.pieces[0].from,
        record.pieces[record.pieces.len() - 1].to,
    );
    let samples = 6000;
    let step = (hi - lo) / f64::from(samples);
    let best = (0..=samples)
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
}

#[test]
fn a_law_whose_end_cut_reaches_past_a_knot_meets_the_balls_of_the_next_piece() {
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Placed;
    // A square prism swept up a slanted line, so that its upright edge meets the end faces aslant.
    // The law's first piece, over 0.3 mm, bends more than its second: at the start, the balls the
    // end's cut is measured to reach past the knot into the second piece.
    let square = [(0., 0.), (20., 0.), (20., 20.), (0., 20.)];
    let region = regions(
        &wires(&polygon(&square.map(|(x, y)| Point2::new(x, y))), 1e-9)
            .expect("the curves are valid"),
    )
    .pop()
    .expect("the curves bound a region");
    let top = Point3::new(1., 0.5, 20.);
    let (line, isometry) = Line::between(&Point3::ZERO, &top).expect("the ends are apart");
    let path = Placed::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("the line's placement is rigid"),
    );
    let (prism, _) = golf_ops::sweep_translated(&region, &Isometry3::IDENTITY, &[path])
        .expect("the square sweeps up the line");
    let near = |a: Point3, b: Point3| (a - b).length() <= RADIUS_ROUNDING * 20.;
    let upright = edges(&prism, |a, b| {
        (near(a, Point3::ZERO) && near(b, top)) || (near(a, top) && near(b, Point3::ZERO))
    });
    assert_eq!(upright.len(), 1);
    let (round, _) = edit_fork(&prism, |target| {
        golf_ops::fillet_law(
            target,
            &upright,
            &law(&[0., 0., 0., 0.015, 1., 1., 1.], &[4., 3.94, 0.09, 4.06]),
        )
    })
    .expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    let (canal, record) = round
        .faces()
        .find_map(|(f, _)| {
            match round
                .face(f)
                .expect("the face exists")
                .surface_local()
                .geometry
                .as_ref()
            {
                golf_core::geometry::Surface::Nurbs(n) => n.canal().cloned().map(|r| (f, r)),
                _ => None,
            }
        })
        .expect("the fillet is a canal");
    assert_eq!(record.pieces.len(), 2);
    let edges_of = round.face_record(canal).expect("the face exists").loops()[0]
        .iter()
        .map(|c| c.edge_key())
        .collect::<Vec<_>>();
    for e in edges_of {
        let rec = round.edge_record(e).expect("the edge exists");
        let (from, to) = rec.range();
        for k in 0..=20 {
            let u = from.0 + (to.0 - from.0) * f64::from(k) / 20.;
            let x = rec.curve_local().point(golf_core::geometry::Umm(u));
            let gap = off_canal(&record, x);
            assert!(
                gap.abs() <= rec.tolerance(),
                "a point of the canal's edge is {gap} off its balls"
            );
        }
    }
}

/// The canal record of the part's face that holds one.
fn canal_record(part: &Part) -> Option<golf_core::geometry::CanalRecord> {
    part.faces().find_map(|(f, _)| {
        match part
            .face(f)
            .expect("the face exists")
            .surface_local()
            .geometry
            .as_ref()
        {
            golf_core::geometry::Surface::Nurbs(n) => n.canal().cloned(),
            _ => None,
        }
    })
}

/// A box of the given sizes with its corner at `corner`, its upright edge through the corner
/// rounded by the quadratic Bézier law `radii`.
fn law_box(sizes: [f64; 3], corner: Point3, radii: &[f64]) -> Part {
    let [x, y, z] = sizes;
    let block = golf_ops::cuboid(x, y, z).expect("the box is valid").0;
    let block = common::placed(
        &block,
        &Isometry3::translation(corner.x, corner.y, corner.z),
    );
    let upright = edges(&block, |a, b| {
        a.x == corner.x && b.x == corner.x && a.y == corner.y && b.y == corner.y
    });
    assert_eq!(upright.len(), 1);
    edit_fork(&block, |target| {
        golf_ops::fillet_law(target, &upright, &law(&[0., 0., 0., 1., 1., 1.], radii))
    })
    .expect("the edge rounds")
    .0
}

fn volume(part: &Part) -> f64 {
    part.mass_properties()
        .expect("every face has a domain")
        .volume
}

/// The 20 mm box rounded by the law 4, 2, 4, less 1 mm all round, is the box 1 mm in with the same
/// balls 1 mm smaller: `r(z) - 1`, which over the 18 mm edge from `z = 1` is the law 2.81, 1.19,
/// 2.81.
const SMALLER_RADII: [f64; 3] = [2.81, 1.19, 2.81];

#[test]
fn a_law_filleted_box_moves_its_canal_face_onto_the_canal_of_the_moved_radius() {
    let (part, edge, start, along) = law_edge();
    let radii = [4., 2., 4.];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(target, &[edge], &law(&[0., 0., 0., 1., 1., 1.], &radii))
    })
    .expect("the edge rounds");
    assert!(canal_record(&round).is_some());
    let (inset, _) =
        edit_fork(&round, |target| golf_ops::offset(target, -1.)).expect("the part offsets in");
    let smaller = law_box([18.; 3], Point3::new(1., 1., 1.), &SMALLER_RADII);
    check(&inset, volume(&smaller), 7, 15);
    assert!(canal_record(&inset).is_some());
    assert_on_grown_balls(&inset, start, along, &bezier_radius(&radii), -1.);
}

/// The plane face of `part` with a point inside it that `at` accepts.
fn plane_face(part: &Part, at: impl Fn(Point3) -> bool) -> golf_core::part::FaceKey {
    part.faces()
        .map(|(f, _)| f)
        .find(|f| {
            let face = part.face(*f).expect("the face exists");
            let (_, p) = face.point_inside_local().expect("a point inside");
            kinds_of(part, *f) == "plane" && at(p)
        })
        .expect("the part has the face")
}

#[test]
fn a_law_filleted_box_shells_with_its_canal_moved_in() {
    let (part, edge, start, along) = law_edge();
    let radii = [4., 2., 4.];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(target, &[edge], &law(&[0., 0., 0., 1., 1., 1.], &radii))
    })
    .expect("the edge rounds");
    // Open at x = 20, the cavity is the box from 1 to 21 along x and 1 to 19 across, rounded by
    // the same balls 1 mm smaller; the part loses what of it is up to x = 20, all of it but a
    // plain 1 by 18 by 18 block. Open at the top, the canal's end moves out as it shrinks, and the
    // part loses the box from 1 to 19 up to z = 20 rounded by the balls 1 mm smaller: `r(z) - 1`
    // over its 19 mm edge from `z = 1` is the law 2.81, 1.1, 3.
    let open_side = law_box([20., 18., 18.], Point3::new(1., 1., 1.), &SMALLER_RADII);
    let open_top = law_box([18., 18., 19.], Point3::new(1., 1., 1.), &[2.81, 1.1, 3.]);
    for (opening, lost, counts) in [
        (
            plane_face(&round, |p| p.x == 20.),
            volume(&open_side) - 18. * 18.,
            (13, 30),
        ),
        (
            plane_face(&round, |p| p.z == 20.),
            volume(&open_top),
            (13, 30),
        ),
    ] {
        let (shelled, _) = edit_fork(&round, |target| golf_ops::shell(target, 1., &[opening]))
            .expect("the part shells");
        check(&shelled, volume(&round) - lost, counts.0, counts.1);
        // The inner canal is on the balls 1 mm smaller, the outer on the balls themselves.
        let canals = shelled
            .faces()
            .map(|(f, _)| f)
            .filter(|f| kinds_of(&shelled, *f) == "other")
            .collect::<Vec<_>>();
        assert_eq!(canals.len(), 2);
        let bound = golf_spaces::rounding::over(1 << 10, 40.);
        let radius = bezier_radius(&radii);
        let mut grows = canals
            .iter()
            .map(|&f| {
                let face = shelled.face(f).expect("the face exists");
                assert!(matches!(
                    face.surface_local().geometry.as_ref(),
                    golf_core::geometry::Surface::Nurbs(n) if n.canal().is_some()
                ));
                let (_, x) = face.point_inside_local().expect("a point inside");
                [0., -1.]
                    .into_iter()
                    .find(|grow| from_grown_balls(x, start, along, &radius, *grow).abs() <= bound)
                    .expect("each canal is on the balls or the balls 1 mm smaller")
            })
            .collect::<Vec<_>>();
        grows.sort_by(f64::total_cmp);
        assert_eq!(grows, [-1., 0.]);
    }
}

/// Checks that a point inside each face of `moved`, and the middle of each of its edges, is
/// `distance` from `part`: from the nearest point of its nearest face.
fn assert_at_distance(moved: &Part, part: &Part, distance: f64) {
    let from_part = |x: Point3| {
        part.faces()
            .map(|(f, _)| {
                let (_, q) = part
                    .face(f)
                    .expect("the face exists")
                    .nearest_local(x)
                    .expect("the point projects");
                (q - x).length()
            })
            .fold(f64::INFINITY, f64::min)
    };
    let bound = golf_spaces::rounding::over(1 << 10, 40.);
    for (f, _) in moved.faces() {
        let (_, x) = moved
            .face(f)
            .expect("the face exists")
            .point_inside_local()
            .expect("the face has a point inside");
        let gap = from_part(x) - distance;
        assert!(
            gap.abs() <= bound,
            "a point of a {} is {gap} off",
            kinds_of(moved, f)
        );
    }
    for (_, rec) in moved.edges() {
        let (from, to) = rec.range();
        let x = rec
            .curve_local()
            .point(golf_core::geometry::Umm((from.0 + to.0) / 2.));
        let gap = from_part(x) - distance;
        assert!(
            gap.abs() <= rec.tolerance() + bound,
            "an edge's middle is {gap} off"
        );
    }
}

/// Checks the volume and area of `moved`, a convex `part` grown by `distance`, against Steiner's
/// formula: `V + A d + M d² + 4π d³ / 3` and its derivative `A + 2 M d + 4π d²` give the same `M`.
fn assert_steiner(moved: &Part, part: &Part, distance: f64) {
    let (before, after) = (
        part.mass_properties().expect("every face has a domain"),
        moved.mass_properties().expect("every face has a domain"),
    );
    let d = distance;
    let from_volume =
        (after.volume - before.volume - before.area * d - 4. * PI * d.powi(3) / 3.) / (d * d);
    let from_area = (after.area - before.area - 4. * PI * d * d) / (2. * d);
    let bound = VOLUME * (after.volume + before.volume) / (d * d)
        + VOLUME * (after.area + before.area) / (2. * d);
    assert!(
        (from_volume - from_area).abs() <= bound,
        "M is {from_volume} from the volume but {from_area} from the area"
    );
}

#[test]
fn a_law_filleted_box_offset_out_rounds_its_canals_ends_with_pipes() {
    let (part, edge, _, _) = law_edge();
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(
            target,
            &[edge],
            &law(&[0., 0., 0., 1., 1., 1.], &[4., 2., 4.]),
        )
    })
    .expect("the edge rounds");
    let (out, _) = edit_fork(&round, |target| golf_ops::offset(target, 1.)).expect("it offsets");
    assert_eq!(out.validate(), Vec::<Issue>::new());
    // The canal grown, 6 planes, a cylinder on each of the 11 box edges, a sphere at each of the
    // 6 box corners and a pipe at each of the canal's 2 ends.
    assert_eq!(
        (
            kinds(&out).iter().filter(|k| **k == "other").count(),
            out.faces().count()
        ),
        (3, 26)
    );
    assert_at_distance(&out, &round, 1.);
    assert_steiner(&out, &round, 1.);
    let (shelled, _) = edit_fork(&round, |target| golf_ops::shell_outward(target, 1., &[]))
        .expect("it shells outward");
    assert_eq!(shelled.validate(), Vec::<Issue>::new());
    assert!(
        (volume(&shelled) - (volume(&out) - volume(&round))).abs() <= VOLUME * volume(&out),
        "the wall's volume is {}",
        volume(&shelled)
    );
}

/// The law-filleted box `round` less its face at x = 20, sewn into one sheet facing out.
fn open_law_box(round: &Part) -> (Part, golf_core::part::SheetKey) {
    let kept = round
        .faces()
        .map(|(f, _)| f)
        .filter(|&f| {
            let (_, p) = round
                .face(f)
                .expect("the face exists")
                .point_inside_local()
                .expect("a point inside");
            !(kinds_of(round, f) == "plane" && p.x == 20.)
        })
        .map(|f| (round, f))
        .collect::<Vec<_>>();
    let (part, _) = golf_ops::sew(&kept, golf_core::part::BASE_TOLERANCE).expect("the faces join");
    let sheets = part.sheets().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(sheets.len(), 1);
    (part, sheets[0])
}

#[test]
fn a_law_filleted_open_box_thickens_both_ways_with_its_canal_moved() {
    let (part, edge, _, _) = law_edge();
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(
            target,
            &[edge],
            &law(&[0., 0., 0., 1., 1., 1.], &[4., 2., 4.]),
        )
    })
    .expect("the edge rounds");
    // Inward, the wall is what is between the part and the box 1 mm in, open at x = 20, whose
    // fillet is the same balls 1 mm smaller.
    let (mut inward, sheet) = open_law_box(&round);
    golf_ops::thicken(&mut inward, &[sheet], -1.).expect("it thickens inward");
    assert_eq!(inward.validate(), Vec::<Issue>::new());
    let inner = law_box([19., 18., 18.], Point3::new(1., 1., 1.), &SMALLER_RADII);
    let expected = volume(&round) - volume(&inner);
    assert!(
        (volume(&inward) - expected).abs() <= VOLUME * volume(&round),
        "the inward wall's volume is {}, not {expected}",
        volume(&inward)
    );
    // Outward, the wall is the part grown by 1 mm less the part, less what the growth adds at the
    // open face: its slab, a quarter cylinder along each of its 4 edges and an eighth of a ball
    // at each of its 4 corners.
    let (mut outward, sheet) = open_law_box(&round);
    golf_ops::thicken(&mut outward, &[sheet], 1.).expect("it thickens outward");
    assert_eq!(outward.validate(), Vec::<Issue>::new());
    let (grown, _) = edit_fork(&round, |target| golf_ops::offset(target, 1.)).expect("it offsets");
    let expected = volume(&grown) - volume(&round) - 400. - PI / 4. * 80. - 4. * PI / 6.;
    assert!(
        (volume(&outward) - expected).abs() <= VOLUME * volume(&grown),
        "the outward wall's volume is {}, not {expected}",
        volume(&outward)
    );
}

#[test]
fn a_law_chamfered_box_offsets_in_and_shells_with_its_ruled_face_moved() {
    let (part, edge, _, _) = law_edge();
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_law(
            target,
            &[edge],
            &law(&[0., 0., 0., 1., 1., 1.], &[4., 2., 4.]),
        )
    })
    .expect("the edge bevels");
    let ruled = bevel.faces().find_map(|(f, _)| {
        match bevel
            .face(f)
            .expect("the face exists")
            .surface_local()
            .geometry
            .as_ref()
        {
            golf_core::geometry::Surface::Nurbs(n) => Some(n.chords()),
            _ => None,
        }
    });
    assert_eq!(ruled, Some(true));
    let (inset, _) =
        edit_fork(&bevel, |target| golf_ops::offset(target, -1.)).expect("the part offsets in");
    assert_eq!(inset.validate(), Vec::<Issue>::new());
    assert_eq!(inset.faces().count(), 7);
    assert_at_distance(&inset, &bevel, 1.);
    // Open at x = 20, the cavity is the part 1 mm in and the 1 by 18 by 18 block beyond it.
    let opening = plane_face(&bevel, |p| p.x == 20.);
    let (shelled, _) = edit_fork(&bevel, |target| golf_ops::shell(target, 1., &[opening]))
        .expect("the part shells");
    assert_eq!(shelled.validate(), Vec::<Issue>::new());
    let expected = volume(&bevel) - volume(&inset) - 18. * 18.;
    assert!(
        (volume(&shelled) - expected).abs() <= VOLUME * volume(&bevel),
        "the shell's volume is {}, not {expected}",
        volume(&shelled)
    );
}

#[test]
fn a_law_chamfer_cut_aslant_offsets_in_with_its_slanted_end_cut_across_its_rulings() {
    let (part, edge, _, _) = law_edge();
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_law(
            target,
            &[edge],
            &law(&[0., 0., 0., 1., 1., 1.], &[4., 2., 4.]),
        )
    })
    .expect("the edge bevels");
    // A block whose underside, at z = 15 over the edge, leans 0.2 rad: about y, so that the new end
    // face meets the moved chamfer in a curve across its rulings; and about the line along the
    // rulings, x = -y, so that it holds a whole ruling though it is not square to the edge.
    let diagonal = golf_spaces::Vector3::new(1., -1., 0.).normalize();
    for turn in [
        golf_spaces::Rotation3::from_rotation_y(-0.2),
        golf_spaces::Rotation3::from_axis_angle(diagonal, 0.2),
    ] {
        let m = turn * golf_spaces::Vector3::Z;
        let block = common::placed(
            &golf_ops::cuboid(60., 60., 20.)
                .expect("the block is valid")
                .0,
            &Isometry3::from_parts(
                golf_spaces::Vector3::new(-20., -20., 15. + 20. * (m.x + m.y) / m.z),
                turn,
            ),
        );
        let (cut, _) = edit_fork(&bevel, |target| {
            golf_ops::boolean(target, &block, golf_ops::BooleanOp::Cut)
        })
        .expect("the block cuts the part");
        assert_eq!(cut.validate(), Vec::<Issue>::new());
        let (inset, _) =
            edit_fork(&cut, |target| golf_ops::offset(target, -1.)).expect("the part offsets in");
        assert_eq!(inset.validate(), Vec::<Issue>::new());
        assert_eq!(inset.faces().count(), cut.faces().count());
        assert_at_distance(&inset, &cut, 1.);
    }
}

#[test]
fn a_law_filleted_box_moved_keeps_its_canal_record_and_offsets() {
    let (part, edge, _, _) = law_edge();
    let radii = [4., 2., 4.];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(target, &[edge], &law(&[0., 0., 0., 1., 1., 1.], &radii))
    })
    .expect("the edge rounds");
    let at =
        Isometry3::translation(3., -2., 5.) * Isometry3::rotation(golf_spaces::Vector3::Z * 0.3);
    let moved = common::placed(&round, &at);
    assert_eq!(canal_record(&moved), canal_record(&round));
    let (inset, _) =
        edit_fork(&moved, |target| golf_ops::offset(target, -1.)).expect("the part offsets in");
    let smaller = law_box([18.; 3], Point3::new(1., 1., 1.), &SMALLER_RADII);
    check(&inset, volume(&smaller), 7, 15);
}

#[test]
fn a_law_filleted_box_cut_away_from_its_canal_keeps_its_canal_record_and_offsets() {
    let (part, edge, _, _) = law_edge();
    let radii = [4., 2., 4.];
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(target, &[edge], &law(&[0., 0., 0., 1., 1., 1.], &radii))
    })
    .expect("the edge rounds");
    let notch = golf_ops::cuboid(3., 3., 22.).expect("the box is valid").0;
    let notch = common::placed(&notch, &Isometry3::translation(18., 18., -1.));
    let (notched, _) = edit_fork(&round, |target| {
        golf_ops::boolean(target, &notch, golf_ops::BooleanOp::Cut)
    })
    .expect("the notch cuts");
    assert_eq!(canal_record(&notched), canal_record(&round));
    let (inset, _) =
        edit_fork(&notched, |target| golf_ops::offset(target, -1.)).expect("the part offsets in");
    // The notch grown by 1 mm, its inner edge rounded, takes 3 + π/4 of each 18 mm tall slice
    // of the box 1 mm in.
    let smaller = law_box([18.; 3], Point3::new(1., 1., 1.), &SMALLER_RADII);
    check(&inset, volume(&smaller) - 18. * (3. + PI / 4.), 10, 24);
    assert!(canal_record(&inset).is_some());
}

#[test]
fn an_offset_past_a_law_fillets_smallest_ball_is_refused() {
    let (part, edge, _, _) = law_edge();
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_law(
            target,
            &[edge],
            &law(&[0., 0., 0., 1., 1., 1.], &[4., 2., 4.]),
        )
    })
    .expect("the edge rounds");
    // The radius is 3 at the middle of the edge.
    assert_eq!(
        edit_fork(&round, |target| golf_ops::offset(target, -3.5)).map(|_| ()),
        Err(OpError::Invalid(
            "an offset that would leave a law fillet's radius not positive"
        ))
    );
}

#[test]
fn a_law_whose_crease_at_a_drop_would_run_past_a_short_stretch_is_refused() {
    let (part, edge, _, _) = law_edge();
    // The radius rises from 2 to 5, drops to 4.6 over 0.4 mm, then rises to 6: the cones either
    // side of the drop meet in a curve that runs past the short stretch into the band after it.
    assert_eq!(
        edit_fork(&part, |target| {
            golf_ops::fillet_law(
                target,
                &[edge],
                &law(&[0., 0., 0.48, 0.5, 1., 1.], &[2., 5., 4.6, 6.]),
            )
        })
        .map(|_| ()),
        Err(OpError::Unsupported(
            "a varying fillet whose crease, where the slope drops, runs past a stretch beside it"
        ))
    );
}

#[test]
fn a_chamfer_law_bevels_the_edge_with_the_ruled_face_between_its_setbacks() {
    let (part, edge, _, _) = law_edge();
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_law(
            target,
            &[edge],
            &law(&[0., 0., 0., 1., 1., 1.], &[4., 2., 4.]),
        )
    })
    .expect("the edge bevels");
    // Each slice loses the triangle of the setback d = 4 - 4t + 4t² along both faces, t = s/20:
    // 10 ∫ d² dt = 160 · 0.7.
    check(&bevel, 8000. - 112., 7, 15);
    let (equal, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_law(target, &[edge], &law(&[0., 0., 1., 1.], &[2., 2.]))
    })
    .expect("the edge bevels");
    check(&equal, 8000. - 40., 7, 15);
    assert_eq!(sorted_kinds(&equal), ["plane"; 7]);
}

#[test]
fn a_chamfer_law_whose_slope_jumps_at_a_knot_bevels_with_a_ruled_face_either_side() {
    let (part, edge, _, _) = law_edge();
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_law(
            target,
            &[edge],
            &law(&[0., 0., 0., 0.5, 0.5, 1., 1., 1.], &[4., 2., 3., 2., 4.]),
        )
    })
    .expect("the edge bevels");
    // The setback is 4 - 4u + 3u² over each half, u running from each end to the middle: each
    // slice loses d²/2, 10 ∫ d² dt = 10 · 137/15 over the edge.
    check(&bevel, 8000. - 274. / 3., 8, 18);
}

/// How far a point picked from a part may be from where it is chosen, by rounding.
const PICK: f64 = 1e-9;

/// Whether `a` is `b` within [`PICK`].
fn at(a: f64, b: f64) -> bool {
    (a - b).abs() <= PICK
}

/// The box from `low` to `high`.
fn block(low: [f64; 3], high: [f64; 3]) -> Part {
    let [x, y, z] = [0, 1, 2].map(|k| high[k] - low[k]);
    common::placed(
        &golf_ops::cuboid(x, y, z).expect("the box is valid").0,
        &Isometry3::translation(low[0], low[1], low[2]),
    )
}

/// A plate on z = -50 with a foot under each end, |x| from 50 to 200 and y from 50 to 150. The
/// plate's inside corners at |x| = y = 50 were rounded by 25 through the whole height before the
/// underside beside the feet was cut away, so the underside meets those rounds.
fn footed_plate() -> Part {
    let mut part = block([-200., 0., -100.], [200., 150., 0.]);
    let cut = |part: &mut Part, low, high| {
        golf_ops::boolean(part, &block(low, high), golf_ops::BooleanOp::Cut).expect("the box cuts");
    };
    cut(&mut part, [-50., 50., -101.], [50., 151., 1.]);
    let corners = edges(&part, |a, b| {
        at(a.x, b.x) && at(a.x.abs(), 50.) && at(a.y, 50.) && at(b.y, 50.)
    });
    assert_eq!(corners.len(), 2);
    golf_ops::fillet(&mut part, &corners, 25.).expect("the inside corners round");
    cut(&mut part, [-201., -1., -101.], [201., 50., -50.]);
    cut(&mut part, [-50., -1., -101.], [50., 151., -50.]);
    part
}

/// The feet's root edges along their sides, y = 50, or across their ends, |x| = 50.
fn foot_root(part: &Part, side: bool) -> Vec<EdgeKey> {
    edges(part, |a, b| {
        let root = at(a.z, -50.) && at(b.z, -50.);
        match side {
            true => root && at(a.y, 50.) && at(b.y, 50.) && a.x.abs().min(b.x.abs()) > 25.,
            false => root && at(a.x.abs(), 50.) && at(b.x.abs(), 50.) && a.y.min(b.y) > 25.,
        }
    })
}

/// The volume of the footed plate with its feet's root edges rounded by 10: the plate's
/// 4,000,000, each corner round's section, 625 (1 - π/4), along the 50 above the underside, and
/// what each foot's rounds add. Each adds its section a = 100 (1 - π/4) along its edge; the side's 150 long,
/// ending on the foot's end. Past the foot's corner, which turns out, each carries on to the plane
/// between the two faces, adding the first moment of its section about the foot's face,
/// r³ (5/6 - π/4). The end's runs from y = 50 to the plate's round, each point of its section at
/// s from the foot's face to y = 75 - √(625 - (25 - s)²); that integral is by Simpson's rule,
/// over the angle about the section's arc, where the integrand is smooth.
fn footed_plate_with_roots() -> f64 {
    let r = 10.;
    let section = r * r * (1. - PI / 4.);
    let corner = 2. * r * r * r * (5. / 6. - PI / 4.);
    // The section's height at s from the foot's face is r (1 - sin t), at s = r (1 - cos t).
    let end = |t: f64| {
        let (sin, cos) = golf_spaces::real::sin_cos(t);
        let s = r * (1. - cos);
        let reach = 75. - (625. - (25. - s) * (25. - s)).sqrt() - 50.;
        r * (1. - sin) * reach * r * sin
    };
    let steps = 2000;
    let h = PI / 2. / f64::from(steps);
    let end = (0..=steps).fold(0., |sum, i| {
        let weight = match i {
            0 => 1.,
            i if i == steps => 1.,
            i if i % 2 == 1 => 4.,
            _ => 2.,
        };
        sum + weight * end(f64::from(i) * h)
    }) * h
        / 3.;
    4_000_000. + 2. * (625. * (1. - PI / 4.) * 50. + 150. * section + corner + end)
}

#[test]
fn rounding_a_foots_root_edges_where_the_underside_meets_a_rounded_corner() {
    let part = footed_plate();
    let roots = [foot_root(&part, true), foot_root(&part, false)].concat();
    assert_eq!(roots.len(), 4);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &roots, 10.)).expect("the roots round");
    check(&round, footed_plate_with_roots(), 20, 52);
}

#[test]
fn rounding_a_foots_end_root_after_its_side_root_meets_that_round_and_the_corner_round() {
    let part = footed_plate();
    let side = foot_root(&part, true);
    assert_eq!(side.len(), 2);
    let (mut round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &side, 10.)).expect("the side rounds");
    let end = foot_root(&round, false);
    assert_eq!(end.len(), 2);
    golf_ops::fillet(&mut round, &end, 10.).expect("the end rounds");
    // As both at once: the end's round takes the arc the side's round ended on at the foot's end.
    check(&round, footed_plate_with_roots(), 20, 52);
}

/// A plate 2 thick with the D shape fused on its top, from z = 2 to 7.
fn d_boss() -> Part {
    let mut plate = common::placed(
        &golf_ops::cuboid(30., 30., 2.)
            .expect("the plate is valid")
            .0,
        &Isometry3::translation(-10., -10., 0.),
    );
    let boss = common::placed(&d_shape(), &Isometry3::translation(0., 0., 2.));
    golf_ops::boolean(&mut plate, &boss, golf_ops::BooleanOp::Fuse).expect("the boss is fused");
    plate
}

/// The edges where the D boss meets the plate, with or without the one across its square back.
fn d_boss_foot(part: &Part, back: bool) -> Vec<EdgeKey> {
    edges(part, |a, b| {
        let on_boss = |p: Point3| (0. ..=10.).contains(&p.x) && (0. ..=10.).contains(&p.y);
        a.z == 2. && b.z == 2. && on_boss(a) && on_boss(b) && (back || a.y != 0. || b.y != 0.)
    })
}

/// What a round of radius 1 along the D boss's foot adds: its section, 1 - π/4, along each
/// straight side, 5 long, and turned through a half about the arc's axis, its centroid 5 plus the
/// section's first moment, 5/6 - π/4, over its area from the axis.
fn d_boss_foot_round() -> f64 {
    let section = 1. - PI / 4.;
    let moment = 5. / 6. - PI / 4.;
    2. * 5. * section + PI * (5. * section + moment)
}

#[test]
fn an_open_chain_round_a_bosss_foot_carries_its_round_on_past_the_end_faces() {
    let part = d_boss();
    let foot = d_boss_foot(&part, false);
    assert_eq!(foot.len(), 3);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &foot, 1.)).expect("the foot rounds");
    // The round runs on past the sides' ends, out beside the square back, which it ends on.
    check(
        &round,
        1800. + 250. + 62.5 * PI + d_boss_foot_round(),
        14,
        31,
    );
}

#[test]
fn a_round_of_a_d_bosss_whole_foot_meets_across_its_square_corners() {
    let part = d_boss();
    let foot = d_boss_foot(&part, true);
    assert_eq!(foot.len(), 4);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &foot, 1.)).expect("the foot rounds");
    // The back's round adds its section along the back, 10 long, and at each corner, which turns
    // out, the rounds meet where the two faces' planes cross, each adding its section's first
    // moment about its face.
    let corners = 2. * 2. * (5. / 6. - PI / 4.);
    check(
        &round,
        1800. + 250. + 62.5 * PI + d_boss_foot_round() + 10. * (1. - PI / 4.) + corners,
        15,
        32,
    );
}

#[test]
fn rounding_an_l_pockets_uprights_and_floor_at_once_rounds_the_convex_upright_first() {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let mut part = common::placed(
        &golf_ops::cuboid(40., 40., 10.)
            .expect("the block is valid")
            .0,
        &Isometry3::translation(-20., -20., 0.),
    );
    let outline = polygon(&[
        p(-10., -10.),
        p(10., -10.),
        p(10., 0.),
        p(0., 0.),
        p(0., 10.),
        p(-10., 10.),
    ]);
    let pocket = common::placed(&extruded(&outline), &Isometry3::translation(0., 0., 6.));
    golf_ops::boolean(&mut part, &pocket, golf_ops::BooleanOp::Cut).expect("the pocket is cut");
    let inside = |a: Point3| a.x.abs() <= 10. && a.y.abs() <= 10.;
    let chosen = edges(&part, |a, b| {
        let upright = at(a.x, b.x) && at(a.y, b.y) && inside(a);
        let floor = at(a.z, 6.) && at(b.z, 6.);
        upright || floor
    });
    assert_eq!(chosen.len(), 12);
    let (round, _) = edit_fork(&part, |target| golf_ops::fillet(target, &chosen, 1.))
        .expect("the pocket rounds");
    // As the uprights first and then the floor: each upright adds or, at the pocket's one convex
    // corner, takes off the section 1 - π/4 along its 4. The floor's round adds the section along
    // its 68 of straight edge, and turns it through a quarter about each upright's axis: from it
    // 1 less the section's centroid at the five concave corners, and 1 more at the convex one, the
    // section's first moment about its wall being 5/6 - π/4.
    let section = 1. - PI / 4.;
    let moment = 5. / 6. - PI / 4.;
    let uprights = 4. * 4. * section;
    let floor = 68. * section + PI / 2. * (5. * (section - moment) + section + moment);
    check(&round, 14800. + uprights + floor, 31, 67);
}

/// A plate on z = 0 to 2 with a lug 10 wide under it, |x| up to 5 and y from 0 to 20. The lug's
/// bottom rises at a slope of 3/4 to meet the plate along y = 20; its end at y = 0 is square or,
/// where `round_end`, a half circle about (0, 5).
fn wedge_lug(round_end: bool) -> Part {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let mut outline = Sketch::new(SketchSurface::XY);
    match round_end {
        true => {
            outline.segment(p(5., 20.), p(-5., 20.));
            outline.segment(p(-5., 20.), p(-5., 5.));
            outline
                .arc(p(0., 5.), p(-5., 5.), PI)
                .expect("the arc turns");
            outline.segment(p(5., 5.), p(5., 20.));
        }
        false => {
            outline.polygon(&[p(-5., 0.), p(5., 0.), p(5., 20.), p(-5., 20.)]);
        }
    }
    let region = regions(&wires(&outline, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region");
    let mut lug = common::placed(
        &golf_ops::extrude(&region, &Isometry3::IDENTITY, 20.)
            .expect("it extrudes")
            .0,
        &Isometry3::translation(0., 0., -20.),
    );
    // A box whose top is the plane through y = 20 on the plate that falls 3 for every 4 toward
    // y = 0.
    let below = common::placed(
        &golf_ops::cuboid(60., 80., 30.).expect("the box is valid").0,
        &(Isometry3::translation(0., 20., 0.)
            * Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_x(
                golf_spaces::real::atan(0.75),
            ))
            * Isometry3::translation(-30., -60., -30.)),
    );
    golf_ops::boolean(&mut lug, &below, golf_ops::BooleanOp::Cut).expect("the slope is cut");
    let mut plate = block([-20., -20., 0.], [20., 40., 2.]);
    golf_ops::boolean(&mut plate, &lug, golf_ops::BooleanOp::Fuse).expect("the lug is fused");
    plate
}

/// The edges where the wedge lug meets the plate.
fn wedge_lug_foot(part: &Part) -> Vec<EdgeKey> {
    edges(part, |a, b| {
        let on_lug = |p: Point3| {
            at(p.z, 0.) && p.x.abs() <= 5. + PICK && (-PICK..=20. + PICK).contains(&p.y)
        };
        on_lug(a) && on_lug(b)
    })
}

/// What a round of radius 1 of the wedge lug's foot adds, besides at its near end: along each side
/// from `start` to y = 20, and across the far end, where the slope meets the plate.
fn wedge_lug_foot_round(start: f64) -> f64 {
    let section = 1. - PI / 4.;
    // The slope turns α from the plate, with sin α = 3/5 and tan α/2 = 1/3.
    let turn = golf_spaces::real::atan2(3., 4.);
    // A side's round has its whole section until its contact on the side leaves it, 4/3 before
    // y = 20; over that 4/3 the slope rises through the section, the part above it adding 2/9.
    let side = section * (20. - start - 4. / 3.) + 2. / 9.;
    // The far end's round has the section tan α/2 - α/2 along its 10. At each corner it runs on
    // past the side, under the slope carried on, to where it meets the side's round: its whole
    // section over the 2/5 past the side where that round stays above its contact on the slope,
    // 1/5 under the plate, then the part of it above that round, which integrates to
    // (11 - 17α)/15.
    let back = 1. / 3. - turn / 2.;
    let corner = 0.4 * back + (11. - 17. * turn) / 15.;
    2. * side + 10. * back + 2. * corner
}

#[test]
fn rounding_a_square_wedge_lugs_foot_runs_the_side_rounds_on_past_its_far_end() {
    let part = wedge_lug(false);
    let foot = wedge_lug_foot(&part);
    assert_eq!(foot.len(), 4);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &foot, 1.)).expect("the foot rounds");
    // The plate's 4800 and the wedge's 1500; the near end's round adds its section along its 10 and
    // at each corner, where the near end's and the side's rounds meet, each round's section's first
    // moment about its face, 5/6 - π/4.
    let near = 10. * (1. - PI / 4.) + 4. * (5. / 6. - PI / 4.);
    check(&round, 6300. + near + wedge_lug_foot_round(0.), 14, 31);
}

#[test]
fn rounding_a_round_ended_wedge_lugs_foot_runs_the_side_rounds_on_past_its_far_end() {
    let part = wedge_lug(true);
    let foot = wedge_lug_foot(&part);
    assert_eq!(foot.len(), 4);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &foot, 1.)).expect("the foot rounds");
    // The plate's 4800, and the lug's 3/4 (20 - y) deep over 10 × 15 and the half circle, whose
    // centroid is 20/3π nearer y = 0 than its centre: 906.25 + 140.625π. The half circle's round
    // turns its section through a half about the lug's axis, its centroid 5 plus the section's
    // first moment over its area from the axis.
    let near = PI * (5. * (1. - PI / 4.) + 5. / 6. - PI / 4.);
    check(
        &round,
        4800. + 906.25 + 140.625 * PI + near + wedge_lug_foot_round(5.),
        14,
        31,
    );
}
