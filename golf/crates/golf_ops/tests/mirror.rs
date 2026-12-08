/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The mirrored results part of the contract in CONTRACT.md.

mod common;

use core::f64::consts::PI;

use golf_core::body_mesh::UvSource;
use golf_core::geometry::Mirror;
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
use golf_spaces::Vector3;

/// How near a mirrored part's integrated volume must be to the part's, relative to it.
const MEASURED: f64 = 1e-9;
/// How near a mirrored part's integrated centre must be to the part's reflected, relative to the
/// cube root of its volume: a moment divided by the volume, each integrated, so less exact.
const CENTRE_MEASURED: f64 = 1e-8;
/// How far a vertex mirrored twice may be from where it was, in millimetres.
const VERTEX_ROUNDING: f64 = 1e-12;

fn region(build: impl FnOnce(&mut Sketch)) -> Region {
    let mut s = Sketch::new(SketchSurface::XY);
    build(&mut s);
    regions(&wires(&s, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region")
}

fn extruded(r: &Region, h: f64) -> Part {
    golf_ops::extrude(r, &Isometry3::IDENTITY, h)
        .expect("it extrudes")
        .0
}

/// The edges whose ends are both at height `z`.
fn at_height(part: &Part, z: f64) -> Vec<golf_core::part::EdgeKey> {
    part.edges()
        .filter(|(_, e)| {
            e.ends()
                .iter()
                .all(|&v| part.vertex(v).expect("the vertex exists").point_local().z == z)
        })
        .map(|(e, _)| e)
        .collect()
}

fn parts() -> Vec<(&'static str, Part)> {
    let p = Point2::new;
    let l = extruded(
        &region(|s| {
            s.polygon(&[
                p(0., 0.),
                p(10., 0.),
                p(10., 4.),
                p(4., 4.),
                p(4., 10.),
                p(0., 10.),
            ]);
        }),
        5.,
    );
    let mut rim = golf_ops::cylinder(3., 5.).expect("a cylinder").0;
    let top = at_height(&rim, 5.);
    golf_ops::fillet(&mut rim, &top, 1.).expect("the rim rounds");
    let mut rounded = extruded(
        &region(|s| {
            s.segment(p(-7., -6.), p(7., -6.));
            s.arc(p(7., -3.), p(7., -6.), PI / 2.).expect("an arc");
            s.segment(p(10., -3.), p(10., 3.));
            s.arc(p(7., 3.), p(10., 3.), PI / 2.).expect("an arc");
            s.segment(p(7., 6.), p(-7., 6.));
            s.arc(p(-7., 3.), p(-7., 6.), PI / 2.).expect("an arc");
            s.segment(p(-10., 3.), p(-10., -3.));
            s.arc(p(-7., -3.), p(-10., -3.), PI / 2.).expect("an arc");
        }),
        5.,
    );
    let top = at_height(&rounded, 5.);
    golf_ops::fillet(&mut rounded, &top, 1.).expect("the top rounds");
    // A rim rounding whose ball reaches past the axis: the arc turned, not a torus.
    let mut spindle = golf_ops::cylinder(3.6, 5.).expect("a cylinder").0;
    let top = at_height(&spindle, 5.);
    golf_ops::fillet(&mut spindle, &top, 2.).expect("the rim rounds");
    // A side of a cubic spline, extruded.
    let bulge = extruded(
        &region(|s| {
            s.segment(p(0., 0.), p(10., 0.));
            let spline = golf_core::nurbs::NurbsCurve::new(
                golf_core::nurbs::KnotVector::bezier(3).expect("degree 3"),
                vec![p(10., 0.), p(10., 6.), p(0., 6.), p(0., 0.)],
                None,
            )
            .expect("a cubic");
            s.add(golf_sketch::Entity::Spline(spline));
        }),
        5.,
    );
    let circle = region(|s| {
        s.circle(Point2::ZERO, 3.);
    });
    let square = region(|s| {
        s.polygon(&[p(-2., -2.), p(2., -2.), p(2., 2.), p(-2., 2.)]);
    });
    let loft = golf_ops::loft(
        &[
            (&circle, Isometry3::IDENTITY),
            (&square, Isometry3::translation(0., 0., 6.)),
        ],
        golf_ops::LoftMatching::Length,
    )
    .expect("a loft")
    .0;
    // Two cylinders crossing square: their meeting is not a line or circle, so its pcurves are
    // fitted.
    let mut crossed = golf_ops::cylinder(3., 10.).expect("a cylinder").0;
    let mut across = golf_ops::cylinder(2., 10.).expect("a cylinder").0;
    across = common::placed(
        &across,
        &Isometry3::from_parts(
            Vector3::new(0., -5., 5.),
            golf_spaces::Rotation3::from_rotation_x(-PI / 2.),
        ),
    );
    golf_ops::boolean(&mut crossed, &across, golf_ops::BooleanOp::Fuse).expect("they fuse");
    vec![
        ("an L prism", l),
        ("two cylinders crossing", crossed),
        (
            "a cylinder",
            golf_ops::cylinder(2., 5.).expect("a cylinder").0,
        ),
        ("a cone", golf_ops::cone(3., 1., 4.).expect("a cone").0),
        ("a sphere", golf_ops::sphere(2.).expect("a sphere").0),
        ("a torus", golf_ops::torus(4., 1.).expect("a torus").0),
        ("a cylinder rounded at its rim", rim),
        ("a rounded rectangle rounded along its top", rounded),
        ("a loft from a circle to a square", loft),
        ("a cylinder rounded past its axis", spindle),
        ("a spline extruded", bulge),
        ("a spring", spring()),
        ("a bar along a spline", bar()),
    ]
}

fn swept(profile: Region, frame: golf_core::geometry::SweepFrame) -> Part {
    let span = frame.path().geometry.span();
    golf_ops::sweep_framed(
        &profile,
        std::sync::Arc::new(frame),
        [golf_core::geometry::Umm(0.), golf_core::geometry::Umm(span)],
        &Default::default(),
    )
    .expect("it sweeps")
    .0
}

/// Round wire along two and a half turns of a helix, by its Frenet frame.
fn spring() -> Part {
    let path = golf_core::geometry::Sinusoid::helix(3., 2., 2.5).expect("a helix");
    let frame = golf_core::geometry::SweepFrame::analytic(
        golf_core::geometry::Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
        -Vector3::X,
        golf_core::geometry::FrameMode::Frenet,
    )
    .expect("a frame");
    swept(
        region(|s| {
            s.circle(Point2::ZERO, 0.4);
        }),
        frame,
    )
}

/// A rectangle along a spline in the XY plane, its x along z, so that two of its sides are planes.
fn bar() -> Part {
    let path = golf_core::geometry::NurbsCurve::new(
        golf_core::nurbs::NurbsCurve::new(
            golf_core::nurbs::KnotVector::bezier(3).expect("degree 3"),
            vec![
                Point3::ZERO,
                Point3::new(4., 1.5, 0.),
                Point3::new(8., -1.5, 0.),
                Point3::new(12., 0., 0.),
            ],
            None,
        )
        .expect("a cubic"),
    )
    .expect("a path");
    let frame = golf_surfacing::rotation_minimizing_frame(
        golf_core::geometry::Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
        Vector3::Z,
        &Default::default(),
    )
    .expect("a frame");
    let p = Point2::new;
    swept(
        region(|s| {
            s.polygon(&[p(-0.5, -1.), p(0.5, -1.), p(0.5, 1.), p(-0.5, 1.)]);
        }),
        frame,
    )
}

#[test]
fn a_mirrored_part_is_valid_and_its_volume_and_centre_are_the_parts_reflected() {
    let mirror = Mirror::new(Point3::new(1., 2., 3.), Vector3::new(1., 1., 0.5)).expect("a plane");
    for (name, part) in parts() {
        let mut mirrored = part;
        let part = mirrored.snapshot().expect("complete part snapshot");
        mirrored
            .edit(|op| op.mirror_by(&mirror))
            .expect("it mirrors");
        assert_eq!(mirrored.validate(), Vec::<Issue>::new(), "{name}");
        let (before, after) = (
            part.mass_properties().expect("a closed part"),
            mirrored.mass_properties().expect("a closed part"),
        );
        assert!(
            (after.volume - before.volume).abs() <= MEASURED * before.volume,
            "{name}: {} against {}",
            after.volume,
            before.volume
        );
        let (Some(c), Some(d)) = (before.centre, after.centre) else {
            panic!("{name}: a closed part has a centre");
        };
        let size = golf_spaces::real::cbrt(before.volume);
        assert!(
            (mirror.point(c) - d).length() <= CENTRE_MEASURED * size,
            "{name}: {d:?} against {:?}",
            mirror.point(c)
        );
        assert_eq!(
            (mirrored.faces().count(), mirrored.edges().count()),
            (part.faces().count(), part.edges().count()),
            "{name}"
        );
        let mesh =
            golf_core::body_mesh::mesh(&mirrored, &Tolerance::new(0.05, 0.3), UvSource::Pcurve)
                .expect("the part meshes");
        assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new(), "{name}");
    }
}

#[test]
fn a_part_mirrored_twice_is_where_it_was() {
    let mirror = Mirror::new(Point3::ZERO, Vector3::new(0., 1., 0.)).expect("a plane");
    for (name, part) in parts() {
        let mut once = part;
        let part = once.snapshot().expect("complete part snapshot");
        let (_, mut first) = once
            .edit(|op| op.mirror_by(&mirror))
            .expect("the first reflection accepts");

        let mut twice = once;
        let (_, second) = twice
            .edit(|op| op.mirror_by(&mirror))
            .expect("the second reflection accepts");
        first
            .then(&second)
            .expect("the reflections are consecutive");
        let changes = first;
        for ((_, a), (_, b)) in part.vertices().zip(twice.vertices()) {
            assert!(
                (a.point_local() - b.point_local()).length() <= VERTEX_ROUNDING,
                "{name}"
            );
        }
        let faces = |b: &Part, changes: &golf_core::part::ChangeMap| {
            b.faces()
                .map(|(k, f)| {
                    let loops = f
                        .loops()
                        .iter()
                        .map(|l| {
                            l.iter()
                                .map(|c| {
                                    (
                                        changes
                                            .edge(c.edge_key())
                                            .expect("the map is valid")
                                            .expect("reflection retains edges"),
                                        c.reversed,
                                    )
                                })
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>();
                    (
                        changes
                            .face(k)
                            .expect("the map is valid")
                            .expect("reflection retains faces"),
                        f.same_sense(),
                        loops,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            faces(&twice, &golf_core::part::ChangeMap::identity(&twice)),
            faces(&part, &changes),
            "{name}"
        );
        assert_eq!(twice.validate(), Vec::<Issue>::new(), "{name}");
    }
}
