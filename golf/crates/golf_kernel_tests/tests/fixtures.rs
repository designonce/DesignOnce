/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The parts of `comparisons/fixtures.py`, written with the modelling API, against build123d's
//! results on OCCT in `comparisons/reference.json`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use golf_modelling_api::Axis;
use golf_modelling_api::CurveKind;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Filter;
use golf_modelling_api::FrameMode;
use golf_modelling_api::Location;
use golf_modelling_api::ModelError;
use golf_modelling_api::Part;
use golf_modelling_api::Path;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Result;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::SortBy;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::Vector3;

/// How near the kernel's measurements must be to build123d's, as `compare.py` has them: relative
/// for volume and area, in millimetres for the centre; OCCT pads its boxes by about 1e-7 mm.
const RELATIVE: f64 = 1e-9;
const CENTRE: f64 = 1e-8;
const BOX: f64 = 1e-6;

/// The chord tolerance in millimetres and the angle in degrees each fixture is meshed at, as in
/// `compare.py`.
const CHORD: f64 = 0.05;
const ANGLE: f64 = 17.;

/// Fixtures whose swept surfaces or blends' corners OCCT approximates, with how near its
/// measurements are, relative for volume and area and in millimetres for the centre and box, as in
/// `compare.py`; their edges are compared by number alone.
const APPROXIMATE: [(&str, f64, f64); 8] = [
    ("helical_spring", 1e-5, 1e-4),
    ("helical_vane", 1e-5, 1e-4),
    ("spline_blade", 1e-4, 1e-3),
    ("spline_arm", 1e-4, 1e-3),
    ("mirrored_spring", 1e-5, 1e-4),
    ("bladed_disc", 1e-4, 1e-3),
    ("clip_arm", 1e-4, 1e-3),
    ("rounded_split_ring_top", 1e-7, 1e-6),
];

/// Fixtures whose results differ from OCCT's, in order, with why, as in `compare.py`.
const KNOWN: [(&str, &str); 4] = [
    (
        "crossed_cylinders",
        "OCCT splits ellipses where nothing meets them",
    ),
    (
        "three_section_loft",
        "a loft matching OCCT's through three or more sections",
    ),
    (
        "filleted_cylinder_rim",
        "a spindle torus, which this kernel makes as a surface of revolution",
    ),
    (
        "filleted_thin_cylinder_rim",
        "a spindle torus, which this kernel makes as a surface of revolution",
    ),
];

fn drafted_rounded_box() -> Result<Part> {
    let mut part = Sketch::rounded_rectangle(20., 12., 3.)?.extrude(5.)?;
    let sides = part.faces().filter_out(&part, &Filter::Parallel(Axis::Z))?;
    part.draft(&sides, &Plane::XY, 3.)?;
    Ok(part)
}

fn circles(
    part: &Part,
) -> Result<golf_modelling_api::ShapeList<golf_modelling_api::ModellingEdge>> {
    part.edges()
        .filter_by(part, &Filter::Curve(CurveKind::Circle))
}

fn top_face(part: &Part) -> Result<Vec<golf_modelling_api::ModellingFace>> {
    let sorted = part.faces().sort_by(part, &SortBy::Axis(Axis::Z))?;
    Ok(sorted.last().cloned().into_iter().collect())
}

type Fixture = fn() -> Result<Part>;

fn fixtures() -> Vec<(&'static str, Fixture)> {
    vec![
        ("box", || Part::cuboid(10., 20., 30., None)),
        ("cylinder", || Part::cylinder(5., 12., None)),
        ("sphere", || Part::sphere(7., None)),
        ("cone", || Part::cone(6., 2., 10., None)),
        ("torus", || Part::torus(10., 3., None)),
        ("placed_box", || {
            Part::cuboid(
                4.,
                5.,
                6.,
                Some(
                    &(Location::translation(5., -3., 2.).expect("finite location")
                        * Location::rotation(30., 0., 45.).expect("finite location"))
                    .expect("finite product"),
                ),
            )
        }),
        ("extruded_rectangle", || {
            Sketch::rectangle(8., 5.)?.extrude(3.)
        }),
        ("extruded_circle", || Sketch::circle(4.)?.extrude(10.)),
        ("extruded_hexagon", || {
            Sketch::regular_polygon(5., 6)?.extrude(2.)
        }),
        ("revolved_profile", || {
            Sketch::rectangle(2., 4.)?
                .translated(6., 0.)?
                .placed_on(&Plane::XZ)
                .expect("finite plane placement")
                .revolve(&Axis::Z, 360.)
        }),
        ("revolved_quarter", || {
            Sketch::rectangle(2., 4.)?
                .translated(6., 0.)?
                .placed_on(&Plane::XZ)
                .expect("finite plane placement")
                .revolve(&Axis::Z, 90.)
        }),
        ("box_minus_cylinder", || {
            let mut part = Part::cuboid(10., 20., 30., None)?;
            part.cut(&Part::cylinder(4., 30., None)?)?;
            Ok(part)
        }),
        ("union_of_boxes", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            part.fuse(&Part::cuboid(
                10.,
                10.,
                10.,
                Some(&Location::translation(5., 5., 5.).expect("finite location")),
            )?)?;
            Ok(part)
        }),
        ("sphere_and_box", || {
            let mut part = Part::sphere(6., None)?;
            part.intersect(&Part::cuboid(8., 8., 8., None)?)?;
            Ok(part)
        }),
        ("plate_with_holes", || {
            let pin = Part::cylinder(2., 4., None)?;
            [-12., 0., 12.]
                .into_iter()
                .flat_map(|x| [-8., 8.].map(|y| (x, y)))
                .try_fold(Part::cuboid(40., 30., 4., None)?, |mut plate, (x, y)| {
                    plate.cut(&{
                        let mut part = pin.fork().expect("the patterned copy forks");
                        part.move_by(&Location::translation(x, y, 0.).expect("finite location"))
                            .expect("the fixture operation accepts");
                        part
                    })?;
                    Ok(plate)
                })
        }),
        ("crossed_cylinders", || {
            let mut c = Part::cylinder(3., 20., None)?;
            c.fuse(&{
                let mut part = c.fork().expect("the patterned copy forks");
                part.move_by(&Location::rotation(90., 0., 0.).expect("finite location"))
                    .expect("the fixture operation accepts");
                part
            })?;
            Ok(c)
        }),
        ("touching_boxes", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            part.fuse(&Part::cuboid(
                10.,
                10.,
                10.,
                Some(&Location::translation(10., 0., 0.).expect("finite location")),
            )?)?;
            Ok(part)
        }),
        ("boss_on_box", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            part.fuse(&Part::cuboid(
                4.,
                4.,
                4.,
                Some(&Location::translation(0., 0., 7.).expect("finite location")),
            )?)?;
            Ok(part)
        }),
        ("pocketed_box", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            part.cut(&Part::cuboid(
                4.,
                4.,
                4.,
                Some(&Location::translation(0., 0., 3.).expect("finite location")),
            )?)?;
            Ok(part)
        }),
        ("slotted_box", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            part.cut(&Part::cuboid(
                4.,
                20.,
                4.,
                Some(&Location::translation(0., 0., 3.).expect("finite location")),
            )?)?;
            Ok(part)
        }),
        ("filleted_box", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            part.fillet(&part.edges(), 1.)?;
            Ok(part)
        }),
        ("filleted_vertical_edges", || {
            let mut part = Part::cuboid(10., 20., 5., None)?;
            part.fillet(
                &part.edges().filter_by(&part, &Filter::Parallel(Axis::Z))?,
                2.,
            )?;
            Ok(part)
        }),
        ("chamfered_box", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            part.chamfer(&part.edges().highest(&part, &Axis::Z)?, 1.)?;
            Ok(part)
        }),
        ("offset_box", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            part.offset(1.)?;
            Ok(part)
        }),
        ("shelled_box", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            part.shell(1., &top_face(&part)?)?;
            Ok(part)
        }),
        ("drafted_box", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            let sides = part.faces().filter_out(&part, &Filter::Parallel(Axis::Z))?;
            part.draft(
                &sides,
                &Plane::XY.offset(-5.).expect("finite plane placement"),
                5.,
            )?;
            Ok(part)
        }),
        ("lofted_circle_to_square", || {
            Part::loft(
                &[
                    Sketch::circle(4.)?,
                    Sketch::rectangle(6., 6.)?
                        .moved(&Location::translation(0., 0., 10.).expect("finite location"))
                        .expect("finite placement"),
                ],
                golf_modelling_api::LoftMatching::Length,
            )
        }),
        ("swept_circle", || {
            let path = Path::arc(Point3::ZERO, Vector3::Z, Point3::new(20., 0., 0.), 90.)?;
            Sketch::circle(2.)?
                .placed_on(
                    &Plane::YZ
                        .moved(&Location::translation(20., 0., 0.).expect("finite location"))
                        .expect("finite plane placement"),
                )
                .expect("finite plane placement")
                .sweep(&path)
        }),
        ("box_with_void", || {
            let mut part = Part::cuboid(10., 10., 10., None)?;
            part.cut(&Part::cuboid(4., 4., 4., None)?)?;
            Ok(part)
        }),
        ("three_section_loft", || {
            Part::loft(
                &[
                    Sketch::circle(4.)?,
                    Sketch::circle(2.)?
                        .moved(&Location::translation(0., 0., 5.).expect("finite location"))
                        .expect("finite placement"),
                    Sketch::circle(3.)?
                        .moved(&Location::translation(0., 0., 10.).expect("finite location"))
                        .expect("finite placement"),
                ],
                golf_modelling_api::LoftMatching::Length,
            )
        }),
        ("sweep_off_path_start", || {
            let path = Path::arc(Point3::ZERO, Vector3::Z, Point3::new(20., 0., 0.), 90.)?;
            Sketch::circle(2.)?
                .translated(0., 1.)?
                .placed_on(
                    &Plane::YZ
                        .moved(&Location::translation(20., 0., 0.).expect("finite location"))
                        .expect("finite plane placement"),
                )
                .expect("finite plane placement")
                .sweep(&path)
        }),
        ("stepped_shell", || {
            let mut part = Part::cuboid(20., 10., 10., None)?;
            part.fuse(&Part::cuboid(
                10.,
                10.,
                5.,
                Some(&Location::translation(-5., 0., 7.5).expect("finite location")),
            )?)?;
            part.shell(1., &top_face(&part)?)?;
            Ok(part)
        }),
        ("fillet_beside_arc", || {
            let mut part = Part::cuboid(
                10.,
                6.,
                5.,
                Some(&Location::translation(0., -0.5, 0.).expect("finite location")),
            )?;
            part.fuse(&{
                let mut part = Part::cylinder(5., 5., None)?;
                part.move_by(
                    &(Location::translation(0., 2.5, 0.).expect("finite location")
                        * Location::rotation(0., 0., 90.).expect("finite location"))
                    .expect("finite product"),
                )
                .expect("the fixture operation accepts");
                part
            })?;
            let mut front = Vec::new();
            for e in part
                .edges()
                .filter_by(&part, &Filter::Parallel(Axis::X))?
                .iter()
            {
                let c = e.centre(&part)?;
                if c.y < -3. && c.z > 2. {
                    front.push(*e);
                }
            }
            part.fillet(&front, 1.)?;
            Ok(part)
        }),
        ("filleted_hole_rims", || {
            let mut part = Part::cuboid(40., 30., 10., None)?;
            part.cut(&Part::cylinder(6., 10., None)?)?;
            part.fillet(&circles(&part)?, 1.5)?;
            Ok(part)
        }),
        ("filleted_cylinder_rim", || {
            let mut part = Part::cylinder(3.6, 10., None)?;
            part.fillet(&circles(&part)?.highest(&part, &Axis::Z)?, 2.)?;
            Ok(part)
        }),
        ("filleted_thin_cylinder_rim", || {
            let mut part = Part::cylinder(0.65, 4., None)?;
            part.fillet(&circles(&part)?.highest(&part, &Axis::Z)?, 0.6)?;
            Ok(part)
        }),
        ("chamfered_cylinder_rims", || {
            let mut part = Part::cylinder(3., 5., None)?;
            part.chamfer(&circles(&part)?, 1.)?;
            Ok(part)
        }),
        ("filleted_cone_rim", || {
            let mut part = Part::cone(6., 2., 10., None)?;
            part.fillet(&circles(&part)?.lowest(&part, &Axis::Z)?, 1.)?;
            Ok(part)
        }),
        ("filleted_rounded_box_top", || {
            let mut part = Sketch::rounded_rectangle(20., 12., 3.)?.extrude(5.)?;
            part.fillet(&part.edges().highest(&part, &Axis::Z)?, 1.)?;
            Ok(part)
        }),
        ("chamfered_slot_top", || {
            let mut part = Sketch::slot_overall(12., 4.)?.extrude(5.)?;
            part.chamfer(&part.edges().highest(&part, &Axis::Z)?, 0.5)?;
            Ok(part)
        }),
        ("rounded_ring_ends", || {
            let mut part = Sketch::rectangle(4., 4.)?
                .translated(8., 2.)?
                .placed_on(&Plane::XZ)
                .expect("finite plane placement")
                .revolve(&Axis::Z, 90.)?;
            let upright = part.edges().filter_by(&part, &Filter::Parallel(Axis::Z))?;
            let outside = upright
                .group_by(&part, &SortBy::Distance)?
                .pop()
                .expect("the upright edges have a group furthest out");
            part.fillet_cut(&outside, 1.)?;
            Ok(part)
        }),
        ("rounded_split_ring_top", || {
            let mut ring = Part::cylinder(5., 3., None)?;
            ring.cut(&Part::cylinder(4., 3., None)?)?;
            ring.cut(&Part::cuboid(
                2.5,
                1.,
                5.,
                Some(&Location::translation(4.75, 0., 0.).expect("finite location")),
            )?)?;
            ring.fillet_cut(&ring.edges().highest(&ring, &Axis::Z)?, 0.2)?;
            Ok(ring)
        }),
        ("drafted_rounded_box", drafted_rounded_box),
        ("shelled_rounded_slot", || {
            let mut part = Sketch::slot_overall(20., 8.)?.extrude(5.)?;
            part.fillet(&part.edges().highest(&part, &Axis::Z)?, 1.)?;
            part.shell(0.5, &part.faces().lowest(&part, &Axis::Z)?)?;
            Ok(part)
        }),
        ("shelled_drafted_box_rounded_top", || {
            let mut part = drafted_rounded_box()?;
            part.shell(1., &part.faces().lowest(&part, &Axis::Z)?)?;
            part.fillet(&part.edges().highest(&part, &Axis::Z)?, 0.8)?;
            Ok(part)
        }),
        ("offset_rounded_cylinder", || {
            let mut part = Part::cylinder(3., 5., None)?;
            part.fillet(&part.edges().highest(&part, &Axis::Z)?, 1.)?;
            part.offset(0.5)?;
            Ok(part)
        }),
        ("mirrored_rounded_box", || {
            let mut part = Sketch::rounded_rectangle(20., 12., 3.)?.extrude(5.)?;
            part.fillet(&part.edges().highest(&part, &Axis::Z)?, 1.)?;
            part.move_by(&Location::translation(5., 3., 0.).expect("finite location"))
                .expect("the fixture operation accepts");
            part.mirror_by(&Plane::YZ)?;
            Ok(part)
        }),
        ("mirrored_loft", || {
            let mut part = Part::loft(
                &[
                    Sketch::circle(4.)?,
                    Sketch::rectangle(6., 6.)?
                        .moved(&Location::translation(0., 0., 10.).expect("finite location"))
                        .expect("finite placement"),
                ],
                golf_modelling_api::LoftMatching::Length,
            )?;
            part.move_by(&Location::translation(3., 2., 0.).expect("finite location"))
                .expect("the fixture operation accepts");
            part.mirror_by(&Plane::XZ)?;
            Ok(part)
        }),
        ("mirrored_drafted_box", || {
            let mut part = drafted_rounded_box()?;
            part.move_by(&Location::translation(2., 1., 0.).expect("finite location"))
                .expect("the fixture operation accepts");
            part.mirror_by(&Plane::XY)?;
            Ok(part)
        }),
        ("filleted_boss_foot", || {
            let mut part = Part::cuboid(10., 10., 2., None)?;
            part.fuse(&Part::cylinder(
                2.,
                5.,
                Some(&Location::translation(0., 0., 2.5).expect("finite location")),
            )?)?;
            part.fillet(&circles(&part)?.lowest(&part, &Axis::Z)?, 1.)?;
            Ok(part)
        }),
        ("helical_spring", helical_spring),
        ("bladed_disc", || {
            let path = Path::spline(
                &[
                    Point3::new(4., 0., 1.5),
                    Point3::new(7., -2.5, 1.5),
                    Point3::new(10., -7., 1.5),
                ],
                None,
            )?;
            let blade = Sketch::rectangle(3., 0.5)?
                .translated(1.5, 0.)?
                .placed_on(&across(&path, Vector3::Z)?)
                .expect("finite plane placement")
                .sweep(&path)?;
            (0..3).try_fold(
                Part::cylinder(
                    14.,
                    1.5,
                    Some(&Location::translation(0., 0., 0.75).expect("finite location")),
                )?,
                |mut disc, i| {
                    disc.fuse(&{
                        let mut part = blade.fork()?;
                        part.move_by(
                            &Location::rotation(0., 0., 120. * f64::from(i))
                                .expect("finite location"),
                        )
                        .expect("the fixture operation accepts");
                        part
                    })?;
                    Ok(disc)
                },
            )
        }),
        ("clip_arm", || {
            let mut ring = Part::cylinder(4.2, 6., None)?;
            ring.cut(&Part::cylinder(3.6, 6., None)?)?;
            ring.move_by(&Location::translation(0., 0., 111.).expect("finite location"))
                .expect("the fixture operation accepts");
            let path = Path::spline(
                &[
                    Point3::new(4.05, 0., 113.5),
                    Point3::new(4.65, 0., 106.),
                    Point3::new(5.4, 0., 95.),
                    Point3::new(4.9, 0., 86.),
                    Point3::new(4.85, 0., 81.),
                ],
                Some([-Vector3::Z, -Vector3::Z]),
            )?;
            let arm = Sketch::rectangle(0.6, 2.4)?
                .placed_on(&across(&path, Vector3::X)?)
                .expect("finite plane placement")
                .sweep(&path)?;
            let mut pad = Part::cylinder(0.55, 2.4, None)?;
            pad.move_by(
                &((Location::translation(4.55, 0., 81.).expect("finite location")
                    * Location::rotation(90., 0., 0.).expect("finite location"))
                .expect("finite product")
                    * Location::rotation(0., 0., 45.).expect("finite location"))
                .expect("finite product"),
            )
            .expect("the fixture operation accepts");
            ring.fuse(&arm)?;
            ring.fuse(&pad)?;
            Ok(ring)
        }),
        ("mirrored_spring", || {
            let mut part = helical_spring()?;
            part.move_by(&Location::translation(5., 0., 0.).expect("finite location"))
                .expect("the fixture operation accepts");
            part.mirror_by(&Plane::YZ)?;
            Ok(part)
        }),
        ("helical_vane", || {
            let path = Path::helix(60., 12., 6., Point3::new(0., 0., -6.), Vector3::Z)?;
            let start = start(&path)?;
            Sketch::rectangle(2., 0.6)?
                .placed_on(&across(&path, Vector3::new(start.x, start.y, 0.))?)
                .expect("finite plane placement")
                .sweep_with(&path, FrameMode::Frenet)
        }),
        ("spline_blade", || {
            let path = Path::spline(
                &[
                    Point3::new(8., 0., 1.5),
                    Point3::new(14., -5., 1.5),
                    Point3::new(20., -14., 1.5),
                ],
                None,
            )?;
            Sketch::rectangle(6., 1.)?
                .placed_on(&across(&path, Vector3::Z)?)
                .expect("finite plane placement")
                .sweep(&path)
        }),
        ("spline_arm", || {
            let path = Path::spline(
                &[
                    Point3::new(4., 0., 50.),
                    Point3::new(4.6, 0., 44.),
                    Point3::new(6., 0., 30.),
                    Point3::new(5.5, 0., 20.),
                ],
                Some([-Vector3::Z, -Vector3::Z]),
            )?;
            Sketch::rectangle(0.6, 2.4)?
                .placed_on(&across(&path, Vector3::X)?)
                .expect("finite plane placement")
                .sweep(&path)
        }),
        ("extruded_arc_with_hole", || {
            arc_with_hole([(0., 0.), (10., 0.), (13., 5.), (10., 10.)], (7., 3.), 1.5)?.extrude(2.)
        }),
        ("extruded_full_arc_both_ways", || {
            Sketch::from_curves(&[SketchCurve::Arc {
                centre: Point2::new(1., 2.),
                start: Point2::new(4., 2.),
                angle: 360.,
            }])?
            .extrude_both_ways(5.)
        }),
        ("extruded_downwards", || {
            Sketch::circle(2.)?
                .placed_on(&Plane::XY.offset(2.).expect("finite plane placement"))
                .expect("finite plane placement")
                .extrude(-4.)
        }),
        ("tilted_arc_with_hole_cut_from_box", || {
            let plane = Plane::new(
                Point3::new(3., -2., 5.),
                Vector3::new(1., 1., 0.),
                Vector3::new(-1., 1., 2.),
            )?;
            let cutter = arc_with_hole([(-3., -3.), (3., -3.), (5., 0.), (3., 3.)], (1., 0.), 0.8)?
                .placed_on(&plane)
                .expect("finite plane placement")
                .extrude_both_ways(2.5)?;
            let mut part = Part::cuboid(14., 14., 14., None)?;
            part.cut(&cutter)?;
            Ok(part)
        }),
        ("joined_and_intersected_extrusions", || {
            let mut slab = Sketch::rectangle(10., 6.)?.extrude(4.)?;
            let post = Sketch::circle(2.)?
                .translated(2., 0.)?
                .placed_on(&Plane::XY.offset(-1.).expect("finite plane placement"))
                .expect("finite plane placement")
                .extrude(8.)?;
            slab.fuse(&post)?;
            slab.intersect(&Part::sphere(
                7.,
                Some(&Location::translation(0., 0., 1.).expect("finite location")),
            )?)?;
            Ok(slab)
        }),
    ]
}

/// The face of a line from `a` to `b`, an arc from `b` through `c` to `d` and a line from `d` back
/// to `a`, less the circle about `hole` of radius `r`.
fn arc_with_hole([a, b, c, d]: [(f64, f64); 4], (x, y): (f64, f64), r: f64) -> Result<Sketch> {
    let [a, b, c, d] = [a, b, c, d].map(|(x, y)| Point2::new(x, y));
    Sketch::from_curves(&[
        SketchCurve::Line { start: a, end: b },
        SketchCurve::arc_through(b, c, d)?,
        SketchCurve::Line { start: d, end: a },
    ])?
    .cut(&Sketch::circle(r)?.translated(x, y)?)
}

fn helical_spring() -> Result<Part> {
    let path = Path::helix(2., 6., 3., Point3::ZERO, Vector3::Z)?;
    Sketch::circle(0.4)?
        .placed_on(&across(&path, Vector3::X)?)
        .expect("finite plane placement")
        .sweep_with(&path, FrameMode::Frenet)
}

/// The plane across the path at its start, with its x along `x`, as build123d's
/// `Plane(path @ 0, x_dir=x, z_dir=path % 0)`.
fn across(path: &Path, x: Vector3) -> Result<Plane> {
    let along = path
        .start_direction()
        .ok_or_else(|| refused("a direction at its start"))?;
    Plane::new(start(path)?, x, along)
}

fn start(path: &Path) -> Result<Point3> {
    path.start().ok_or_else(|| refused("a start"))
}

fn refused(what: &str) -> ModelError {
    ModelError::new(
        ErrorKind::InvalidArgument,
        "plane across a path",
        format!("the path has no {what}"),
    )
}

fn surface_name(kind: SurfaceKind) -> &'static str {
    match kind {
        SurfaceKind::Plane => "PLANE",
        SurfaceKind::Cylinder => "CYLINDER",
        SurfaceKind::Cone => "CONE",
        SurfaceKind::Sphere => "SPHERE",
        SurfaceKind::Torus => "TORUS",
        SurfaceKind::Revolution => "REVOLUTION",
        SurfaceKind::Extrusion => "EXTRUSION",
        SurfaceKind::Loft | SurfaceKind::Sweep | SurfaceKind::Helicoid | SurfaceKind::Nurbs => {
            "BSPLINE"
        }
        SurfaceKind::Offset => "OFFSET",
        SurfaceKind::Mesh => "OTHER",
    }
}

fn curve_name(kind: CurveKind) -> &'static str {
    match kind {
        CurveKind::Line => "LINE",
        CurveKind::Circle => "CIRCLE",
        CurveKind::Ellipse => "ELLIPSE",
        CurveKind::Nurbs => "BSPLINE",
        CurveKind::Helix => "HELIX",
        CurveKind::Polyline | CurveKind::Other => "OTHER",
    }
}

/// What differs between the part and build123d's measurements of it, as text.
fn differences(part: &Part, name: &str, theirs: &serde_json::Value) -> Result<Vec<String>> {
    let approximate = APPROXIMATE.iter().find(|(n, ..)| *n == name);
    let (relative, centre, bx) = match approximate {
        Some(&(_, relative, apart)) => (relative, apart, apart),
        None => (RELATIVE, CENTRE, BOX),
    };
    let number = |v: &serde_json::Value| v.as_f64().unwrap_or(f64::NAN);
    let point = |v: &serde_json::Value| Point3::new(number(&v[0]), number(&v[1]), number(&v[2]));
    let mut found = Vec::new();
    for (key, ours) in [("volume", part.volume()?), ("area", part.area()?)] {
        let b = number(&theirs[key]);
        // Asked this way round, a NaN on either side is a difference.
        let close = (ours - b).abs() <= relative * b.abs().max(1.);
        if !close {
            found.push(format!("{key} {ours:.17} against {b:.17}"));
        }
    }
    let bounds = part.bounding_box()?;
    for (key, allowed, ours, b) in [
        ("centre", centre, part.centre()?, point(&theirs["centre"])),
        ("box min", bx, bounds.min, point(&theirs["box"][0])),
        ("box max", bx, bounds.max, point(&theirs["box"][1])),
    ] {
        let d = (ours - b).abs();
        if ![d.x, d.y, d.z].iter().all(|e| *e <= allowed) {
            found.push(format!("{key} {ours:?} against {b:?}"));
        }
    }
    let counted = |names: Vec<&'static str>| {
        names.into_iter().fold(BTreeMap::new(), |mut m, n| {
            *m.entry(n.to_owned()).or_insert(0u64) += 1;
            m
        })
    };
    let expected = |key: &str| {
        theirs[key]
            .as_object()
            .map(|o| {
                o.iter()
                    .map(|(k, v)| (k.clone(), v.as_u64().unwrap_or(0)))
                    .collect::<BTreeMap<_, _>>()
            })
            .unwrap_or_default()
    };
    let faces = counted(
        part.faces()
            .iter()
            .map(|f| f.kind(part).map(surface_name))
            .collect::<Result<_>>()?,
    );
    let edges = counted(
        part.edges()
            .iter()
            .map(|e| e.kind(part).map(curve_name))
            .collect::<Result<_>>()?,
    );
    for (key, ours) in [("faces", faces), ("edges", edges)] {
        let differ = match (key, approximate) {
            ("edges", Some(_)) => ours.values().sum::<u64>() != expected(key).values().sum::<u64>(),
            _ => ours != expected(key),
        };
        if differ {
            found.push(format!("{key} {ours:?} against {:?}", expected(key)));
        }
    }
    let issues = part.validate();
    if !issues.is_empty() {
        found.push(format!("issues {issues:?}"));
    }
    let mesh = part.mesh(CHORD, ANGLE)?;
    if !mesh.open_edges.is_empty() {
        found.push(format!(
            "{} mesh edges not used once each way",
            mesh.open_edges.len()
        ));
    }
    if mesh.deviation.is_none() {
        found.push("the mesh has no bound on its deviation from the part".to_owned());
    }
    Ok(found)
}

fn reference() -> serde_json::Value {
    let path = std::env::var_os("GOLF_REFERENCE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(option_env!("CARGO_MANIFEST_DIR").unwrap_or("."))
                .join("../../comparisons/reference.json")
        });
    let text = std::fs::read_to_string(&path).expect("comparisons/reference.json is readable");
    serde_json::from_str(&text).expect("comparisons/reference.json is JSON")
}

#[test]
fn the_fixtures_match_build123d_on_occt_apart_from_the_known_ones() {
    let reference = reference();
    let fixtures = fixtures();
    let names = fixtures.iter().map(|(n, _)| *n).collect::<Vec<_>>();
    let mut expected = reference["fixtures"]
        .as_object()
        .expect("reference.json has fixtures")
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let mut ours = names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    expected.sort();
    ours.sort();
    assert_eq!(ours, expected, "every fixture of reference.json is here");
    let mut report = Vec::new();
    let mut differing = Vec::new();
    for (name, build) in fixtures {
        let found = build()
            .and_then(|part| differences(&part, name, &reference["fixtures"][name]))
            .unwrap_or_else(|e| vec![format!("error: {e}")]);
        if !found.is_empty() {
            differing.push(name);
            report.push(format!("{name}:\n    {}", found.join("\n    ")));
        }
    }
    let known = KNOWN.map(|(name, _)| name);
    assert_eq!(differing, known, "\n{}", report.join("\n"));
}
