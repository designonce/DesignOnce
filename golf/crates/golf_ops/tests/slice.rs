/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! Bodies sliced by sheets, as CONTRACT.md's "Slicing" section sets out.

mod common;

use core::f64::consts::PI;

use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::part::Part;
use golf_ops::BooleanOp;
use golf_ops::OpError;
use golf_ops::Sides;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;

/// How near a measured volume or area comes to its closed form, as a share of it: the
/// integration's error, which is not rounding.
const MEASURE_SHARE: f64 = 1e-9;

/// How far apart a sketch's curve ends may be and still join.
const JOIN: f64 = 1e-9;

const NOT_THROUGH: OpError = OpError::Unsupported("the tool does not cut through");

/// A box of the given size with its lowest corner at `at`.
fn placed_box(x: f64, y: f64, z: f64, at: [f64; 3]) -> Part {
    let (part, _) = golf_ops::cuboid(x, y, z).expect("a box");
    common::placed(&part, &Isometry3::translation(at[0], at[1], at[2]))
}

/// The upright cylinder of `radius` from `base` up by `height`.
fn cylinder(radius: f64, height: f64, base: [f64; 3]) -> Part {
    let (part, _) = golf_ops::cylinder(radius, height).expect("a cylinder");
    common::placed(&part, &Isometry3::translation(base[0], base[1], base[2]))
}

/// `faces` of `part` as one sheet, keeping their facing.
fn sheet_of(part: &Part, faces: &[golf_core::part::FaceKey]) -> Part {
    common::edit_fork(part, |part| {
        part.edit(|op| golf_ops::apply_sheets_from_faces(op, faces))
    })
    .expect("the faces are a sheet")
    .0
}

/// The side of the upright cylinder of `radius` from `base` up by `height`, as a sheet facing out.
fn cylinder_sheet(radius: f64, height: f64, base: [f64; 3]) -> Part {
    let solid = cylinder(radius, height, base);
    let side = solid
        .faces()
        .filter_map(|(k, f)| {
            matches!(*f.surface_local().as_geometry(), Surface::Cylinder(_)).then_some(k)
        })
        .collect::<Vec<_>>();
    sheet_of(&solid, &side)
}

/// The rectangle sheet from `lo` to `hi` in the plane z = 0, moved by `at`, facing up.
fn rectangle_sheet(lo: [f64; 2], hi: [f64; 2], at: &Isometry3) -> Part {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[
        Point2::new(lo[0], lo[1]),
        Point2::new(hi[0], lo[1]),
        Point2::new(hi[0], hi[1]),
        Point2::new(lo[0], hi[1]),
    ]);
    let wires = golf_sketch::wires(&sketch, JOIN).expect("the curves join");
    let region = golf_sketch::regions(&wires).remove(0);
    golf_ops::face_from_region(&region, at).expect("a sheet").0
}

/// The square sheet from `(lo, lo)` to `(hi, hi)` in the plane z = `z`, facing up.
fn square_sheet(lo: f64, hi: f64, z: f64) -> Part {
    rectangle_sheet([lo, lo], [hi, hi], &Isometry3::translation(0., 0., z))
}

fn fork(part: &Part) -> Part {
    part.fork().expect("the part forks").0
}

fn volume(part: &Part) -> f64 {
    part.mass_properties()
        .expect("every face has a domain")
        .volume
}

fn area(part: &Part) -> f64 {
    part.faces()
        .map(|(k, _)| part.face(k).expect("a face").area().expect("a domain"))
        .sum()
}

fn assert_near(found: f64, expected: f64) {
    assert!(
        (found - expected).abs() <= MEASURE_SHARE * expected,
        "{found}, not {expected}"
    );
}

/// The translation by `(x, y, z)`.
fn rigid(x: f64, y: f64, z: f64) -> golf_spaces::Rigid<Isometry3> {
    golf_spaces::Rigid::new(Isometry3::translation(x, y, z)).expect("a translation is rigid")
}

/// `target` sliced by `tool`, with its bodies by side.
fn sliced(target: &Part, tool: &Part) -> (Part, Sides) {
    let (part, (sides, _)) = common::edit_fork(target, |part| {
        part.edit(|op| golf_ops::apply_slice(op, tool))
    })
    .expect("the tool slices the target");
    assert_eq!(part.validate_solid(), vec![]);
    (part, sides)
}

/// Each body of `part` as a part of its own.
fn body(part: &Part, key: golf_core::part::BodyKey) -> Part {
    golf_ops::fork_body(part, key)
        .expect("a body of the part")
        .0
}

/// The volume and face count of each of `keys`' bodies.
fn measured(part: &Part, keys: &[golf_core::part::BodyKey]) -> Vec<(f64, usize)> {
    keys.iter()
        .map(|&k| {
            let b = body(part, k);
            (volume(&b), b.faces().count())
        })
        .collect()
}

#[test]
fn a_box_sliced_by_a_plane_sheet_gives_two_boxes() {
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    let (part, sides) = sliced(&target, &square_sheet(-1., 3., 0.5));
    assert_eq!(part.bodies().count(), 2);
    assert_eq!(sides.above.len(), 1);
    assert_eq!(sides.below.len(), 1);
    let [(above, above_faces)] = measured(&part, &sides.above)[..] else {
        panic!("one body above");
    };
    let [(below, below_faces)] = measured(&part, &sides.below)[..] else {
        panic!("one body below");
    };
    assert_near(above, 6.);
    assert_near(below, 2.);
    assert_eq!([above_faces, below_faces], [6, 6]);
    assert_near(volume(&part), 8.);
}

#[test]
fn slicing_keeps_both_caps_on_each_other_and_records_them_from_the_sheet() {
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = square_sheet(-1., 3., 1.);
    let mut part = fork(&target);
    let record = golf_ops::slice(&mut part, &tool).expect("the sheet slices the box");
    let caps = record
        .sources
        .iter()
        .filter(|(_, source)| source.part == tool.key())
        .filter_map(|(made, _)| match *made {
            golf_core::part::Entity::Face(f) => Some(f),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(caps.len(), 2);
    let normals = caps
        .iter()
        .map(|&f| {
            let face = part.face(f).expect("a cap");
            let (_, p) = face
                .point_inside()
                .expect("a domain")
                .expect("a point inside");
            assert!((p.raw().z - 1.).abs() <= MEASURE_SHARE, "{p:?}");
            face.surface_normal_at(p).expect("a normal").raw().z
        })
        .collect::<Vec<_>>();
    assert_eq!(normals.iter().map(|z| z.signum()).sum::<f64>(), 0.);
}

#[test]
fn a_box_sliced_by_a_cylinder_sheet_gives_the_plug_and_the_rest() {
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    let (part, sides) = sliced(&target, &cylinder_sheet(0.5, 4., [1., 1., -1.]));
    assert_eq!(part.bodies().count(), 2);
    // The sheet faces out of the cylinder, so the plug is below it.
    let solid = cylinder(0.5, 4., [1., 1., -1.]);
    let mut common = fork(&target);
    golf_ops::boolean(&mut common, &solid, BooleanOp::Common).expect("the plug");
    let mut cut = fork(&target);
    golf_ops::boolean(&mut cut, &solid, BooleanOp::Cut).expect("the rest");
    let [(plug, plug_faces)] = measured(&part, &sides.below)[..] else {
        panic!("one body inside the cylinder");
    };
    let [(rest, rest_faces)] = measured(&part, &sides.above)[..] else {
        panic!("one body outside the cylinder");
    };
    assert_near(plug, PI * 0.25 * 2.);
    assert_near(plug, volume(&common));
    assert_near(rest, volume(&cut));
    assert_eq!(plug_faces, common.faces().count());
    assert_eq!(rest_faces, cut.faces().count());
}

#[test]
fn a_box_sliced_by_an_l_shaped_sheet_gives_its_corner_and_the_rest() {
    // The bottom and the x = 1 side of the box from (-1, -1, 1) to (1, 3, 3), facing out of it:
    // inside the target they bound the corner where x < 1 and z > 1.
    let frame = placed_box(2., 4., 2., [-1., -1., 1.]);
    let l = frame
        .faces()
        .filter_map(|(k, _)| {
            let face = frame.face(k).expect("a face");
            let (_, p) = face.point_inside().ok()??;
            let p = p.raw();
            ((p.z - 1.).abs() <= MEASURE_SHARE || (p.x - 1.).abs() <= MEASURE_SHARE).then_some(k)
        })
        .collect::<Vec<_>>();
    assert_eq!(l.len(), 2);
    let tool = sheet_of(&frame, &l);
    assert_eq!(tool.sheets().count(), 1);
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    let (part, sides) = sliced(&target, &tool);
    assert_eq!(part.bodies().count(), 2);
    let [(corner, corner_faces)] = measured(&part, &sides.below)[..] else {
        panic!("one body inside the L");
    };
    let [(rest, rest_faces)] = measured(&part, &sides.above)[..] else {
        panic!("one body outside the L");
    };
    assert_near(corner, 2.);
    assert_near(rest, 6.);
    assert_eq!(corner_faces, 6);
    // The rest is an L-shaped prism.
    assert_eq!(rest_faces, 8);
}

#[test]
fn a_sheet_that_stops_inside_the_box_is_refused() {
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    for sheet in [
        // Its edge at x = 1 crosses the box's front and back.
        rectangle_sheet([-1., -1.], [1., 3.], &Isometry3::translation(0., 0., 1.)),
        // Wholly inside.
        square_sheet(0.5, 1.5, 1.),
    ] {
        assert_eq!(
            golf_ops::slice(&mut fork(&target), &sheet).map(|_| ()),
            Err(NOT_THROUGH)
        );
    }
}

#[test]
fn a_sheet_that_only_touches_is_refused_and_one_apart_changes_nothing() {
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    assert_eq!(
        golf_ops::slice(&mut fork(&target), &square_sheet(-1., 3., 2.)).map(|_| ()),
        Err(OpError::Unsupported("the tool only touches"))
    );
    let (part, sides) = sliced(&target, &square_sheet(-1., 3., 5.));
    assert_eq!(part.bodies().count(), 1);
    assert_eq!(sides.below.len(), 1);
    assert_eq!(part.faces().count(), 6);
}

#[test]
fn a_solid_or_wire_tool_and_mesh_faces_are_refused() {
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    assert_eq!(
        golf_ops::slice(&mut fork(&target), &placed_box(1., 1., 1., [0.5, 0.5, 0.5])).map(|_| ()),
        Err(OpError::Unsupported(
            "slicing with a solid: cut and intersect divide a part by a solid"
        ))
    );
    let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
    let points = vec![p(0., 0., 0.), p(1., 0., 0.), p(0., 1., 0.), p(0., 0., 1.)];
    let tetrahedron =
        golf_facets::FacetBody::new(points, vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]])
            .expect("the triangles name their points");
    let mesh = golf_core::part::from_facets(&tetrahedron, 0.5).expect("the faces group");
    assert_eq!(
        golf_ops::slice(&mut fork(&mesh), &square_sheet(-1., 3., 0.25)).map(|_| ()),
        Err(OpError::Unsupported("slicing mesh faces"))
    );
}

#[test]
fn the_section_of_a_box_by_a_plane_sheet_is_one_rectangle() {
    let target = placed_box(2., 3., 2., [0., 0., 0.]);
    let tool = square_sheet(-1., 4., 1.);
    let section = golf_ops::section(&target, &tool).expect("the sheet crosses the box");
    assert_eq!(section.bodies().count(), 0);
    assert_eq!(section.sheets().count(), 1);
    assert_eq!(section.faces().count(), 1);
    assert_eq!(section.edges().count(), 4);
    assert_near(area(&section), 6.);
    let (face, _) = section.faces().next().expect("the rectangle");
    let face = section.face(face).expect("the rectangle");
    let (_, p) = face
        .point_inside()
        .expect("a domain")
        .expect("a point inside");
    // It faces as the tool does.
    assert!(face.surface_normal_at(p).expect("a normal").raw().z > 0.);
}

#[test]
fn slicing_by_a_surface_covers_the_part() {
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    let plane = Placed::new(
        Surface::Plane(golf_core::geometry::Plane),
        rigid(0., 0., 0.5),
    );
    let (part, (sides, _)) = common::edit_fork(&target, |part| {
        part.edit(|op| golf_ops::apply_slice_by_surface(op, plane, true))
    })
    .expect("the plane slices the box");
    assert_eq!(part.validate_solid(), vec![]);
    assert_near(measured(&part, &sides.above)[0].0, 6.);
    assert_near(measured(&part, &sides.below)[0].0, 2.);
    // A cylinder about the box's vertical middle cuts out its plug.
    let round = Placed::new(
        Surface::Cylinder(golf_core::geometry::Cylinder::new(0.5).expect("a radius")),
        rigid(1., 1., 0.),
    );
    let (part, (sides, _)) = common::edit_fork(&target, |part| {
        part.edit(|op| golf_ops::apply_slice_by_surface(op, round, true))
    })
    .expect("the cylinder slices the box");
    assert_near(measured(&part, &sides.below)[0].0, PI * 0.25 * 2.);
    let sphere = Placed::new(
        Surface::Sphere(golf_core::geometry::Sphere::new(0.5).expect("a radius")),
        rigid(1., 1., 1.),
    );
    assert_eq!(
        golf_ops::slice_by_surface(&mut fork(&target), sphere, true).map(|_| ()),
        Err(OpError::Unsupported(
            "slicing by a whole sphere or torus: it encloses a solid, so cut and intersect \
             divide by it"
        ))
    );
}

#[test]
fn a_sheet_through_one_side_of_a_ring_is_refused_as_leaving_it_whole() {
    // A square frame round a hole from (1, 1) to (3, 3), and a sheet in the plane y = 2 from
    // x = -1 to x = 2, which crosses the frame's side at x < 1 and ends in the hole.
    let mut ring = placed_box(4., 4., 1., [0., 0., 0.]);
    golf_ops::boolean(
        &mut ring,
        &placed_box(2., 2., 3., [1., 1., -1.]),
        BooleanOp::Cut,
    )
    .expect("the hole");
    let upright = Isometry3::translation(0., 2., 0.)
        * Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_x(PI / 2.));
    let sheet = rectangle_sheet([-1., -1.], [2., 2.], &upright);
    assert_eq!(
        golf_ops::slice(&mut fork(&ring), &sheet).map(|_| ()),
        Err(OpError::Unsupported(
            "the tool cuts the body but leaves it in one piece"
        ))
    );
}

#[test]
fn a_plane_that_cuts_a_body_and_touches_it_along_an_edge_slices_it() {
    // A unit cube turned 45° about y, with its top edge at z = 1 and x = 1.5, fused with a box
    // that the plane z = 1 cuts.
    let (cube, _) = golf_ops::cuboid(1., 1., 1.).expect("a cube");
    let turned = Isometry3::translation(1.5, 1., 1. - core::f64::consts::FRAC_1_SQRT_2)
        * Isometry3::from_rotation(golf_spaces::Rotation3::from_rotation_y(PI / 4.))
        * Isometry3::translation(-0.5, -0.5, -0.5);
    let cube = common::placed(&cube, &turned);
    let mut target = placed_box(1., 2., 3., [0., 0., -1.]);
    golf_ops::boolean(&mut target, &cube, BooleanOp::Fuse).expect("they overlap");
    assert_eq!(target.bodies().count(), 1);
    let plane = Placed::new(
        Surface::Plane(golf_core::geometry::Plane),
        rigid(0., 0., 1.),
    );
    let (part, (sides, _)) = common::edit_fork(&target, |part| {
        part.edit(|op| golf_ops::apply_slice_by_surface(op, plane, true))
    })
    .expect("the plane slices the body");
    assert_eq!(part.validate_solid(), vec![]);
    let above_box = placed_box(10., 10., 10., [-5., -5., 1.]);
    let mut below = fork(&target);
    golf_ops::boolean(&mut below, &above_box, BooleanOp::Cut).expect("the part below");
    let mut above = fork(&target);
    golf_ops::boolean(&mut above, &above_box, BooleanOp::Common).expect("the part above");
    let [(found_above, faces_above)] = measured(&part, &sides.above)[..] else {
        panic!("one body above");
    };
    let [(found_below, faces_below)] = measured(&part, &sides.below)[..] else {
        panic!("one body below");
    };
    assert_near(found_above, volume(&above));
    assert_near(found_below, volume(&below));
    assert_eq!(faces_above, above.faces().count());
    assert_eq!(faces_below, below.faces().count());
    // The cube alone only touches the plane.
    assert_eq!(
        golf_ops::slice(&mut fork(&cube), &square_sheet(-1., 3., 1.)).map(|_| ()),
        Err(OpError::Unsupported("the tool only touches"))
    );
}

/// Square sheets over the box from (-1, -1) to (3, 3), one at each height, facing up where its
/// flag is set and down where not: faces of thin boxes apart, so each is a sheet of its own.
fn level_sheets(levels: &[(f64, bool)]) -> Part {
    /// The thickness of each box.
    const THICKNESS: f64 = 0.25;
    let mut boxes = levels.iter().map(|&(z, up)| {
        let base = if up { z - THICKNESS } else { z };
        placed_box(4., 4., THICKNESS, [-1., -1., base])
    });
    let mut all = boxes.next().expect("a level");
    for b in boxes {
        golf_ops::boolean(&mut all, &b, BooleanOp::Fuse).expect("the boxes are apart");
    }
    let faces = all
        .faces()
        .filter_map(|(k, _)| {
            let (_, p) = all.face(k).ok()?.point_inside().ok()??;
            levels
                .iter()
                .any(|&(z, _)| (p.raw().z - z).abs() <= MEASURE_SHARE)
                .then_some(k)
        })
        .collect::<Vec<_>>();
    assert_eq!(faces.len(), levels.len());
    let tool = sheet_of(&all, &faces);
    assert_eq!(tool.sheets().count(), levels.len());
    tool
}

/// The height of the point inside each face of `part`, with the z of its normal there, by height.
fn levels_of(part: &Part) -> Vec<(f64, f64)> {
    let mut levels = part
        .faces()
        .map(|(k, _)| {
            let f = part.face(k).expect("a face");
            let (_, p) = f.point_inside().expect("a domain").expect("a point inside");
            let normal = f.surface_normal_at(p).expect("a normal").raw();
            (p.raw().z, normal.z)
        })
        .collect::<Vec<_>>();
    levels.sort_by(|a, b| a.0.total_cmp(&b.0));
    levels
}

#[test]
fn two_sheets_facing_the_same_way_slice_a_box_into_three() {
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = level_sheets(&[(0.5, true), (1.5, true)]);
    let mut part = fork(&target);
    golf_ops::slice(&mut part, &tool).expect("the sheets slice the box");
    assert_eq!(part.validate_solid(), vec![]);
    let keys = part.bodies().map(|(k, _)| k).collect::<Vec<_>>();
    let mut volumes = measured(&part, &keys);
    volumes.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(volumes.len(), 3);
    for ((found, faces), expected) in volumes.into_iter().zip([2., 2., 4.]) {
        assert_near(found, expected);
        assert_eq!(faces, 6);
    }
    // The middle body is above the lower sheet and below the upper one.
    assert_eq!(
        common::edit_fork(&target, |part| part
            .edit(|op| golf_ops::apply_slice(op, &tool)))
        .map(|_| ()),
        Err(OpError::Unsupported(
            "a body between sheets that face the same way, which is on both sides of the tool"
        ))
    );
    let unsided = common::edit_fork(&target, |part| {
        part.edit(|op| golf_ops::apply_slice_unsided(op, &tool))
    })
    .expect("the sheets slice the box without sides")
    .0;
    assert_eq!(unsided.bodies().count(), 3);
    let section = golf_ops::section(&target, &tool).expect("the sheets cross the box");
    assert_eq!(section.sheets().count(), 2);
    assert_near(area(&section), 8.);
    let levels = levels_of(&section);
    assert_eq!(levels.len(), 2);
    for ((z, normal), expected) in levels.into_iter().zip([0.5, 1.5]) {
        assert_near(z, expected);
        assert!(normal > 0., "the section at {z} faces as the tool does");
    }
}

#[test]
fn two_sheets_facing_apart_put_the_middle_above_and_the_ends_below() {
    let target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = level_sheets(&[(0.5, true), (1.5, false)]);
    let (part, sides) = sliced(&target, &tool);
    let [(middle, middle_faces)] = measured(&part, &sides.above)[..] else {
        panic!("one body above");
    };
    assert_near(middle, 4.);
    assert_eq!(middle_faces, 6);
    let below = measured(&part, &sides.below);
    assert_eq!(below.len(), 2);
    for (volume, faces) in below {
        assert_near(volume, 2.);
        assert_eq!(faces, 6);
    }
    let section = golf_ops::section(&target, &tool).expect("the sheets cross the box");
    let levels = levels_of(&section);
    assert_eq!(levels.len(), 2);
    assert_near(levels[0].0, 0.5);
    assert!(
        levels[0].1 > 0.,
        "the lower section faces up, as its sheet does"
    );
    assert_near(levels[1].0, 1.5);
    assert!(
        levels[1].1 < 0.,
        "the upper section faces down, as its sheet does"
    );
}

#[test]
fn a_box_inside_a_cylinder_is_below_its_surface() {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let body = target.bodies().next().expect("box body").1;
    let shell = body.shells().next().expect("box shell");
    let face = target
        .shell_record(shell)
        .expect("valid shell key")
        .face_keys()
        .next()
        .expect("box face");
    let p = target
        .face(face)
        .expect("valid face key")
        .point_inside()
        .expect("face domain")
        .expect("interior sample on the box face")
        .1
        .raw();
    let round = Placed::new(
        Surface::Cylinder(
            golf_core::geometry::Cylinder::new(10.).expect("positive cylinder radius"),
        ),
        rigid(p.x, p.y, 0.),
    );
    let (result, _) = target
        .edit(|op| golf_ops::apply_slice_by_surface(op, round, true))
        .expect("box inside enclosing cylinder");
    assert_eq!(result.below.len(), 1);
}

/// The volume of each solid piece, and the area of each sheet piece.
fn piece_measures(pieces: &golf_ops::Pieces) -> (Vec<f64>, Vec<f64>) {
    let solids = pieces
        .pieces
        .iter()
        .map(|piece| {
            let (alone, _) = pieces
                .part
                .fork_bodies(&[piece.body])
                .expect("the piece is a body of the part");
            volume(&alone)
        })
        .collect();
    let sheets = pieces
        .sheets
        .iter()
        .map(|&key| {
            let shell = pieces.part.sheet(key).expect("a sheet of the part").shell;
            pieces
                .part
                .shell_record(shell)
                .expect("the sheet's shell")
                .face_keys()
                .map(|face| {
                    let face = pieces.part.face(face).expect("a face");
                    face.area().expect("a domain")
                })
                .sum()
        })
        .collect();
    (solids, sheets)
}

#[test]
fn pieces_by_a_sheet_through_a_box_are_its_halves_and_the_sheet_round_it() -> Result<(), OpError> {
    // A cube of side 10 at (3, 4, 5), and a square of side 20 round it at its middle height.
    let solid = placed_box(10., 10., 10., [3., 4., 5.]);
    let sheet = rectangle_sheet([-2., -1.], [18., 19.], &Isometry3::translation(0., 0., 10.));
    let pieces = golf_ops::pieces(&solid, &sheet)?;
    assert_eq!(pieces.part.validate(), Vec::<golf_core::part::Issue>::new());
    let flags = pieces
        .pieces
        .iter()
        .map(|piece| (piece.in_target, piece.in_tool))
        .collect::<Vec<_>>();
    assert_eq!(flags, [(true, false); 2]);
    let (solids, sheets) = piece_measures(&pieces);
    for found in solids {
        assert_near(found, 500.);
    }
    // The square less the cube's section, as one face with a hole.
    let [ring] = sheets[..] else {
        panic!("one sheet outside the cube, not {}", sheets.len());
    };
    assert_near(ring, 400. - 100.);
    // Each half's six faces, and the ring.
    assert_eq!(pieces.part.faces().count(), 13);
    let [pair] = pieces.shared[..] else {
        panic!("the two caps lie on each other");
    };
    let (_, inside) = pieces
        .part
        .face(pair.a)
        .expect("a shared face")
        .point_inside()
        .expect("a domain")
        .expect("a point inside");
    assert!((inside.raw().z - 10.).abs() <= golf_core::part::BASE_TOLERANCE);
    Ok(())
}

#[test]
fn pieces_by_a_sheet_that_misses_a_box_are_the_box_and_the_sheet() -> Result<(), OpError> {
    let solid = placed_box(2., 2., 2., [0., 0., 0.]);
    let sheet = square_sheet(-1., 3., 5.);
    let pieces = golf_ops::pieces(&solid, &sheet)?;
    assert_eq!(pieces.part.validate(), Vec::<golf_core::part::Issue>::new());
    let (solids, sheets) = piece_measures(&pieces);
    let [whole] = solids[..] else {
        panic!("the box stays one piece");
    };
    assert_near(whole, 8.);
    let [square] = sheets[..] else {
        panic!("the sheet stays one piece");
    };
    assert_near(square, 16.);
    assert_eq!(pieces.shared, []);
    Ok(())
}

#[test]
fn pieces_refuse_a_sheet_that_ends_inside_the_box() {
    let solid = placed_box(2., 2., 2., [0., 0., 0.]);
    let sheet = square_sheet(-1., 1., 1.);
    assert!(matches!(
        golf_ops::pieces(&solid, &sheet),
        Err(OpError::Unsupported(_))
    ));
}
