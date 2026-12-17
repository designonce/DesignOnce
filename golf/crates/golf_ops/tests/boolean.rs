/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The Boolean part of the contract in CONTRACT.md.

mod common;

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use std::collections::BTreeSet;

use common::edit_fork;
use golf_core::mesh::Tolerance;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_core::part::ShellKind;
use golf_ops::BooleanOp;
use golf_ops::EdgeAlong;
use golf_ops::Mapping;
use golf_ops::OpError;
use golf_ops::VertexMatch;
use golf_ops::boolean;
use golf_spaces::Isometry3;

/// How near a result's volume, integrated over its faces, must be to the true volume, relative to
/// it.
const VOLUME: f64 = 1e-9;
/// How near the volumes of a cut and the common part of the same parts must add up to the target's,
/// relative to it: both are measured over pieces of the same faces, out to the same edges, so they
/// differ by the rounding of the many pieces' sums.
const CLOSED_PARTS: f64 = 1e-12;

fn moved(b: Part, x: f64, y: f64, z: f64) -> Part {
    common::placed(&b, &Isometry3::translation(x, y, z))
}

/// A box of the given size with its lowest corner at `at`.
fn placed_box(x: f64, y: f64, z: f64, at: [f64; 3]) -> Part {
    moved(
        golf_ops::cuboid(x, y, z).expect("the box is valid").0,
        at[0],
        at[1],
        at[2],
    )
}

/// A box of the given size centred on the origin.
fn centred_box(x: f64, y: f64, z: f64) -> Part {
    moved(
        golf_ops::cuboid(x, y, z).expect("the box is valid").0,
        -x / 2.,
        -y / 2.,
        -z / 2.,
    )
}

/// A cylinder about the z axis, centred on the origin.
fn centred_cylinder(r: f64, h: f64) -> Part {
    moved(
        golf_ops::cylinder(r, h).expect("the cylinder is valid").0,
        0.,
        0.,
        -h / 2.,
    )
}

/// Checks the result: valid, closed when meshed, with the given volume and numbers of faces and
/// edges.
fn check(result: &Part, volume: f64, faces: usize, edges: usize) {
    check_within(result, volume, 0., faces, edges);
}

/// [`check`], where the result's faces may lie `tolerance` off where the operands' faces were, as
/// where the operation merges points that far apart: its volume may differ by that much times its
/// area.
fn check_within(result: &Part, volume: f64, tolerance: f64, faces: usize, edges: usize) {
    assert_eq!(result.validate(), Vec::<Issue>::new());
    let mass = result.mass_properties().expect("every face has a domain");
    assert!(
        (mass.volume - volume).abs() <= VOLUME * volume + tolerance * mass.area,
        "the volume is {}, not {volume}",
        mass.volume
    );
    assert_eq!(
        (result.faces().count(), result.edges().count()),
        (faces, edges)
    );
    if faces == 0 {
        return;
    }
    let mesh = common::whole_mesh(result, &Tolerance::new(0.05, 0.3)).expect("the result meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

#[test]
#[ignore = "near-coincident quarter-cylinders fuse with an open sheet (not an untraced section)"]
fn quarter_cylinders_with_near_coincident_boundaries_fuse_closed() {
    // The second cylinder crosses the first's end plane by 1e-5, where both curved sides meet.
    let left = -1e-5;
    let first = common::placed(
        &centred_cylinder(5., 10. - left),
        &Isometry3::from_parts(
            golf_spaces::Vector3::new((10. + left) / 2., 0., 0.),
            golf_spaces::Rotation3::from_rotation_y(FRAC_PI_2),
        ),
    );
    let (first, _) = edit_fork(&first, |target| {
        boolean(
            target,
            &placed_box(10. - left, 5., 5., [left, -5., -5.]),
            BooleanOp::Common,
        )
    })
    .expect("the first quarter-cylinder is closed");
    let second = common::placed(
        &centred_cylinder(1., 4.),
        &Isometry3::from_parts(
            golf_spaces::Vector3::new(-1., -2., -4.2),
            golf_spaces::Rotation3::from_rotation_x(FRAC_PI_2),
        ),
    );
    let (second, _) = edit_fork(&second, |target| {
        boolean(
            target,
            &placed_box(1., 4., 1., [-1., -4., -4.2]),
            BooleanOp::Common,
        )
    })
    .expect("the second quarter-cylinder is closed");
    assert_eq!(first.validate(), Vec::<Issue>::new());
    assert_eq!(second.validate(), Vec::<Issue>::new());
    let (fused, _) = edit_fork(&first, |target| boolean(target, &second, BooleanOp::Fuse))
        .expect("the overlapping quarter-cylinders fuse into a closed solid");
    assert_eq!(fused.validate(), Vec::<Issue>::new());
    let mesh = common::whole_mesh(&fused, &Tolerance::new(0.05, 0.3))
        .expect("the fused quarter-cylinders mesh");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

#[test]
fn overlapping_boxes_fuse_cut_and_share_their_corner() {
    let a = centred_box(10., 10., 10.);
    let b = moved(centred_box(10., 10., 10.), 5., 5., 5.);
    let (fused, _) =
        edit_fork(&a, |target| boolean(target, &b, BooleanOp::Fuse)).expect("the boxes fuse");
    check(&fused, 1875., 12, 30);
    let (cut, _) =
        edit_fork(&a, |target| boolean(target, &b, BooleanOp::Cut)).expect("the boxes cut");
    check(&cut, 875., 9, 21);
    let (common, _) = edit_fork(&a, |target| boolean(target, &b, BooleanOp::Common))
        .expect("the boxes share a corner");
    check(&common, 125., 6, 12);
}

/// `part` with every vertex's tolerance raised to `tolerance`, as a STEP file's uncertainty gives.
fn loosened(part: Part, tolerance: f64) -> Part {
    let vertices = part.vertices().map(|(v, _)| v).collect::<Vec<_>>();
    let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
    let mut edit = operation.batch().expect("the operation is editable");
    for v in vertices {
        raise(
            &mut edit,
            golf_core::part::Entity::Vertex(v),
            tolerance,
            golf_core::part::Reason::Gap,
        )
        .expect("the vertex is in the part");
    }
    edit.materialize()
        .expect("the batch preserves part structure");
    operation.commit().expect("the edit accepts").0
}

#[test]
fn boxes_with_loose_vertices_fuse_and_cut() {
    for tolerance in [1e-6, 1e-5, 1e-3] {
        let a = loosened(centred_box(10., 10., 10.), tolerance);
        let b = loosened(moved(centred_box(10., 10., 10.), 5., 5., 5.), tolerance);
        let (fused, _) =
            edit_fork(&a, |target| boolean(target, &b, BooleanOp::Fuse)).expect("the boxes fuse");
        check(&fused, 1875., 12, 30);
        let (cut, _) =
            edit_fork(&a, |target| boolean(target, &b, BooleanOp::Cut)).expect("the boxes cut");
        check(&cut, 875., 9, 21);
    }
}

/// `part` with every vertex, edge and face's tolerance raised to `tolerance`, as a STEP file's
/// uncertainty gives.
fn all_loosened(part: Part, tolerance: f64) -> Part {
    let entities = part
        .vertices()
        .map(|(v, _)| golf_core::part::Entity::Vertex(v))
        .chain(part.edges().map(|(e, _)| golf_core::part::Entity::Edge(e)))
        .chain(part.faces().map(|(f, _)| golf_core::part::Entity::Face(f)))
        .collect::<Vec<_>>();
    let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
    let mut edit = operation.batch().expect("the operation is editable");
    for entity in entities {
        raise(&mut edit, entity, tolerance, golf_core::part::Reason::Gap)
            .expect("the entity is in the part");
    }
    edit.materialize()
        .expect("the batch preserves part structure");
    operation.commit().expect("the edit accepts").0
}

/// How far above its edges the top of [`box_with_a_raised_top`] is.
const RAISE: f64 = 0.004;

/// A 10 box whose top face lies [`RAISE`] above its edges, every entity loose enough to cover it.
fn box_with_a_raised_top() -> Part {
    box_with_offset_top(RAISE)
}

fn box_with_offset_top(offset: f64) -> Part {
    let part = all_loosened(placed_box(10., 10., 10., [0., 0., 0.]), 0.005);
    let (top, surface, same_sense) = part
        .faces()
        .find_map(|(f, rec)| {
            let (_, p) = part.face(f).ok()?.point_inside_local()?;
            let surface = rec.surface_local();
            let raised = golf_core::geometry::Placed::new(
                surface.as_geometry().clone(),
                surface
                    .isometry
                    .translated(golf_spaces::Vector3::Z * offset)
                    .expect("finite placement"),
            );
            (p.z == 10.).then(|| (f, raised, rec.same_sense()))
        })
        .expect("the box has a top");
    let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
    let mut edit = operation.batch().expect("the operation is editable");
    (|| -> Result<(), golf_core::part::OperationError> {
        {
            let face = edit.face(top)?;
            let surface = std::sync::Arc::new(surface);
            let support = edit.add_surface(surface.geometry.clone())?;
            edit.set_face_surface(face, support, surface.isometry, same_sense)
        }
    })()
    .expect("the top is in the box");
    edit.materialize()
        .expect("the batch preserves part structure");
    operation.commit().expect("the edit accepts").0
}

#[test]
fn planes_with_identical_trims_keep_the_ordinary_bound() {
    // The planes are 8 microns apart, above the ordinary 5 and below the sum of 10.
    let high = box_with_a_raised_top();
    let low = box_with_offset_top(-RAISE);
    for (a, b) in [(&high, &low), (&low, &high)] {
        let mut mapping = Mapping::new();
        mapping.fill(a, b).expect("the faces can be compared");
        let top = a
            .faces()
            .find_map(|(key, _)| {
                let (_, p) = a.face(key).ok()?.point_inside_local()?;
                (p.z > 9.).then_some(key)
            })
            .expect("the top");
        assert!(mapping.face(0, top).expect("classified").is_empty());
    }
}

#[test]
fn raised_box_top_reports_the_volume_error_at_its_edges() {
    let m = box_with_a_raised_top()
        .mass_properties()
        .expect("six faces");
    // The top is measured down to its edges, as the sides are measured up to them, so the box
    // holds the slab between the top and its edges.
    assert!(
        (m.volume - (1000. + 100. * RAISE)).abs() <= golf_spaces::rounding::of(m.volume),
        "{m:?}"
    );
    // The strips' share of the volume, about the box's centre, is in its error, to within five
    // times.
    let strips = 100. * RAISE / 3.;
    assert!(
        strips <= m.volume_error && m.volume_error <= 5. * strips,
        "{m:?}"
    );
}

#[test]
fn sections_ending_apart_on_a_loose_edge_meet_there() {
    // Across the top edge at x = 10: its sections on the top and on the side end RAISE apart on
    // that edge, at one place along it.
    let tool = placed_box(10., 2., 10., [5., 4., 5.]);
    let (cut, _) = edit_fork(&box_with_a_raised_top(), |target| {
        boolean(target, &tool, BooleanOp::Cut)
    })
    .expect("the tool cuts a slot across the edge");
    // Each face is measured out to its edges' curves, so the cut holds the slab between the
    // raised top, 90 in area, and its edges.
    check(&cut, 950. + 90. * RAISE, 10, 24);
}

#[test]
fn boxes_with_every_entity_loose_fuse_however_they_meet() {
    // The second box's size and lowest corner, whether it is loosened too, and the fuse's volume.
    let cases = [
        ("overlapping", [10., 10., 10., 5., 5., 5.], true, 1875.),
        ("side by side", [10., 10., 10., 10., 0., 0.], true, 2000.),
        (
            "touching at a corner",
            [10., 10., 10., 10., 10., 10.],
            true,
            2000.,
        ),
        (
            "overhanging the top",
            [10., 6., 10., 5., 2., 10.],
            false,
            1600.,
        ),
        (
            "flush with one face",
            [10., 6., 6., 10., 0., 2.],
            false,
            1360.,
        ),
        (
            "a face inside a face",
            [10., 6., 6., 10., 2., 2.],
            false,
            1360.,
        ),
        ("a boss on top", [4., 4., 4., 3., 3., 10.], true, 1064.),
    ];
    let mut failed = Vec::new();
    for tolerance in [1e-7, 1e-6, 1e-5, 1e-3] {
        let a = all_loosened(placed_box(10., 10., 10., [0., 0., 0.]), tolerance);
        for (name, [x, y, z, at @ ..], both, volume) in cases {
            let b = placed_box(x, y, z, at);
            let b = match both {
                true => all_loosened(b, tolerance),
                false => b,
            };
            let fused = edit_fork(&a, |target| boolean(target, &b, BooleanOp::Fuse));
            let found = fused.map(|(part, _)| {
                let issues = part.validate().len();
                (issues, part.mass_properties().map(|m| m.volume))
            });
            let good = matches!(found, Ok((0, Ok(v))) if (v - volume).abs() <= VOLUME * volume);
            if !good {
                failed.push(format!("{name} at {tolerance:e}: {found:?}"));
            }
        }
    }
    assert_eq!(failed, Vec::<String>::new());
}

#[test]
fn a_loose_box_flush_with_a_face_across_a_gap_within_its_tolerance_fuses() {
    // The gap is under the loose box's tolerance but over ten times the operation's.
    let (gap, tolerance) = (5e-6, 1e-5);
    let a = placed_box(10., 10., 10., [0., 0., 0.]);
    let b = all_loosened(placed_box(10., 6., 6., [10. + gap, 2., 2.]), tolerance);
    let (fused, _) = edit_fork(&a, |target| boolean(target, &b, BooleanOp::Fuse))
        .expect("the boxes fuse across the gap");
    assert_eq!(fused.validate(), Vec::<Issue>::new());
    // One part: the first box's face with the second's outline as a hole, and the second's other
    // five faces.
    assert_eq!((fused.faces().count(), fused.edges().count()), (11, 24));
    let volume = fused
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    // The faces that meet are taken as one, so the gap's slab, of the smaller face's area, may be
    // in the result or not.
    assert!(
        (volume - 1360.).abs() <= 36. * gap,
        "the volume is {volume}"
    );
}

#[test]
fn a_cylinder_through_a_box_leaves_a_hole_whether_or_not_its_ends_are_on_the_faces() {
    let a = centred_box(10., 20., 30.);
    let volume = 6000. - PI * 16. * 30.;
    for height in [30., 40.] {
        let (holed, _) = edit_fork(&a, |target| {
            boolean(target, &centred_cylinder(4., height), BooleanOp::Cut)
        })
        .expect("the cylinder cuts the box");
        check(&holed, volume, 7, 14);
    }
}

#[test]
fn a_cylinder_ending_inside_a_box_leaves_a_blind_hole() {
    let a = centred_box(10., 20., 30.);
    let rod = moved(
        golf_ops::cylinder(4., 10.)
            .expect("the cylinder is valid")
            .0,
        0.,
        0.,
        10.,
    );
    let (holed, _) = edit_fork(&a, |target| boolean(target, &rod, BooleanOp::Cut))
        .expect("the cylinder cuts the box");
    check(&holed, 6000. - PI * 16. * 5., 8, 14);
}

#[test]
fn a_sphere_inscribed_in_a_box_cut_from_it_leaves_a_void_touching_each_face() {
    let ball = moved(
        golf_ops::sphere(5.).expect("the sphere is valid").0,
        5.,
        5.,
        5.,
    );
    let (hollow, _) = edit_fork(
        &golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0,
        |target| boolean(target, &ball, BooleanOp::Cut),
    )
    .expect("a Boolean returns a result whose shells touch");
    let (body, record) = hollow.bodies().next().expect("the box's body");
    let [void] = record.voids[..] else {
        panic!("one void, not {:?}", record.voids);
    };
    assert_eq!(
        hollow.validate(),
        vec![Issue::ShellContainment {
            body,
            first: record.bounding,
            second: void,
        }]
    );
    let mass = hollow.mass_properties().expect("every face has a domain");
    let volume = 1000. - 4. / 3. * PI * 125.;
    assert!(
        (mass.volume - volume).abs() <= VOLUME * volume,
        "the volume is {}, not {volume}",
        mass.volume
    );
    assert_eq!((hollow.faces().count(), hollow.edges().count()), (7, 12));
}

#[test]
fn a_sphere_and_a_smaller_box_share_a_box_with_rounded_corners() {
    let ball = golf_ops::sphere(6.).expect("the sphere is valid").0;
    let (common, _) = edit_fork(&ball, |target| {
        boolean(target, &centred_box(8., 8., 8.), BooleanOp::Common)
    })
    .expect("the sphere and box meet");
    // build123d's 505.6461796815823, from OCCT.
    check(&common, 505.646_179_681_582_3, 14, 36);
}

#[test]
fn a_box_with_a_face_through_a_spheres_poles_at_any_turn_halves_it() {
    let ball = golf_ops::sphere(3.).expect("the sphere is valid").0;
    for turn in [0., 0.35, FRAC_PI_2, 2.] {
        let half = common::placed(
            &placed_box(10., 10., 10., [0., -5., -5.]),
            &Isometry3::rotation(golf_spaces::Vector3::Z * turn),
        );
        let (common, _) = edit_fork(&ball, |target| boolean(target, &half, BooleanOp::Common))
            .expect("the box halves the sphere");
        // The circle the box cuts is two halves, from pole to pole.
        check(&common, 2. / 3. * PI * 27., 2, 2);
    }
}

#[test]
fn six_cylinders_cut_in_turn_leave_six_holes_in_a_plate() {
    let tools = [-12., 0., 12.]
        .into_iter()
        .flat_map(|x| [-8., 8.].map(|y| moved(centred_cylinder(2., 4.), x, y, 0.)))
        .collect::<Vec<_>>();
    let tools = tools.iter().collect::<Vec<_>>();
    let (plate, _) = edit_fork(&centred_box(40., 30., 4.), |target| {
        golf_ops::boolean_all(target, &tools, BooleanOp::Cut)
    })
    .expect("the cylinders cut the plate");
    check(&plate, 4800. - 96. * PI, 12, 24);
}

#[test]
fn a_crank_pin_flush_with_a_rods_top_fuses_with_it() {
    // A rod of radius 1.2 up the z axis to z = 241.5, and a pin of radius 0.5 along y through
    // (0, z = 241) whose top line lies in the rod's top face: where the pin meets the rod's side
    // is a closed curve that touches the rod's top edge at (0, 1.2, 241.5).
    // The rod's volume, and the pin's outside it, ∫ 2√(0.25 − x²)(2.2 − √(1.44 − x²)) dx over
    // [−0.5, 0.5], by quadrature.
    const EXPECTED: f64 = 156.88064423004502;
    let rod = moved(
        golf_ops::cylinder(1.2, 34.5).expect("the rod is valid").0,
        0.,
        0.,
        207.,
    );
    let pin = moved(
        common::placed(
            &centred_cylinder(0.5, 2.7),
            &Isometry3::rotation(golf_spaces::Vector3::X * -core::f64::consts::FRAC_PI_2),
        ),
        0.,
        0.85,
        241.,
    );
    let (fused, _) = edit_fork(&rod, |target| boolean(target, &pin, BooleanOp::Fuse))
        .expect("the rod and pin fuse");
    check(&fused, EXPECTED, 5, 4);
}

#[test]
fn two_crossed_cylinders_fuse() {
    let along_y = common::placed(
        &centred_cylinder(3., 20.),
        &Isometry3::rotation(golf_spaces::Vector3::X * core::f64::consts::FRAC_PI_2),
    );
    let (fused, _) = edit_fork(&centred_cylinder(3., 20.), |target| {
        boolean(target, &along_y, BooleanOp::Fuse)
    })
    .expect("the cylinders fuse");
    // Two cylinders' volumes, less the 16 r³ / 3 they share. Each of the two ellipses where they
    // meet is two edges, between the points where the ellipses cross.
    check(&fused, 2. * PI * 9. * 20. - 16. * 27. / 3., 8, 8);
}

#[test]
fn boxes_side_by_side_fuse_into_one_box_with_no_edges_between_them() {
    let a = placed_box(10., 10., 10., [0., 0., 0.]);
    let b = placed_box(10., 10., 10., [10., 0., 0.]);
    let (fused, _) =
        edit_fork(&a, |target| boolean(target, &b, BooleanOp::Fuse)).expect("the boxes fuse");
    check(&fused, 2000., 6, 12);
    // Offset sideways: the faces on the planes the boxes share are merged, the faces at x = 10
    // are partly kept.
    let shifted = placed_box(10., 10., 10., [10., 5., 0.]);
    let (fused, _) =
        edit_fork(&a, |target| boolean(target, &shifted, BooleanOp::Fuse)).expect("the boxes fuse");
    check(&fused, 2000., 10, 24);
}

/// A box on a side of another whose top is half the merging distance below the other's top: its top
/// edge on that side is along the other's, which is split at its corners' points, half the merging
/// distance off that edge. The vertices there hold the edge's ends.
#[test]
fn a_box_on_a_side_of_another_with_its_top_slightly_below_the_others_fuses() {
    // Half of ten times the base tolerance.
    let gap = 5. * golf_core::part::BASE_TOLERANCE;
    let a = placed_box(10., 10., 10., [0., 0., 0.]);
    let b = placed_box(10., 6., 8. - gap, [10., 2., 2.]);
    let (fused, _) =
        edit_fork(&a, |target| boolean(target, &b, BooleanOp::Fuse)).expect("the boxes fuse");
    // The points where its top meets the other's edge are half the merging distance off its top,
    // which its top face may then be.
    check_within(&fused, 1000. + 60. * (8. - gap), gap, 11, 25);
}

#[test]
fn a_box_on_a_face_or_sunk_into_it_makes_a_boss_or_a_pocket() {
    let a = placed_box(10., 10., 10., [0., 0., 0.]);
    let (boss, _) = edit_fork(&a, |target| {
        boolean(
            target,
            &placed_box(4., 4., 4., [3., 3., 10.]),
            BooleanOp::Fuse,
        )
    })
    .expect("the boxes fuse");
    check(&boss, 1064., 11, 24);
    let (pocket, _) = edit_fork(&a, |target| {
        boolean(
            target,
            &placed_box(4., 4., 4., [3., 3., 6.]),
            BooleanOp::Cut,
        )
    })
    .expect("the box cuts");
    check(&pocket, 936., 11, 24);
    let (slot, _) = edit_fork(&a, |target| {
        boolean(
            target,
            &placed_box(4., 20., 4., [3., -5., 6.]),
            BooleanOp::Cut,
        )
    })
    .expect("the box cuts");
    check(&slot, 840., 10, 24);
    let (half, _) = edit_fork(&a, |target| {
        boolean(
            target,
            &placed_box(5., 10., 10., [5., 0., 0.]),
            BooleanOp::Cut,
        )
    })
    .expect("the box cuts");
    check(&half, 500., 6, 12);
}

#[test]
fn a_part_with_a_copy_of_itself_fuses_and_shares_into_itself_and_cuts_to_nothing() {
    for op in [BooleanOp::Fuse, BooleanOp::Common, BooleanOp::Cut] {
        let mut part = placed_box(10., 10., 10., [0., 0., 0.]);
        let tool = part.snapshot().expect("complete part snapshot");
        let report = boolean(&mut part, &tool, op).expect("the box combines with its snapshot");
        assert_eq!(report.input, tool.key());
        assert_eq!(report.output, part.key());
        if op == BooleanOp::Cut {
            check(&part, 0., 0, 0);
        } else {
            check(&part, 1000., 6, 12);
        }
    }
}

#[test]
fn empty_parts_fuse_into_an_empty_part() {
    let mut part = centred_box(1., 1., 1.);
    let tool = part.snapshot().expect("complete part snapshot");
    boolean(&mut part, &tool, BooleanOp::Cut).expect("the box cuts itself");
    check(&part, 0., 0, 0);
    let empty = part.snapshot().expect("complete part snapshot");
    boolean(&mut part, &empty, BooleanOp::Fuse).expect("the empty parts fuse");
    check(&part, 0., 0, 0);
    golf_ops::boolean_all(&mut part, &[], BooleanOp::Fuse)
        .expect("an empty part fuses with no tools");
    check(&part, 0., 0, 0);
}

/// The kinds of the part's shells, in key order.
fn kinds(part: &Part) -> Vec<ShellKind> {
    part.shells()
        .map(|(key, _)| part.shell_kind(key).expect("shell").expect("owned shell"))
        .collect()
}

#[test]
fn a_box_inside_another_cuts_a_void_and_one_inside_the_void_fuses_as_a_solid_of_its_own() {
    let a = placed_box(10., 10., 10., [0., 0., 0.]);
    let (hollow, _) = edit_fork(&a, |target| {
        boolean(
            target,
            &placed_box(4., 4., 4., [3., 3., 3.]),
            BooleanOp::Cut,
        )
    })
    .expect("the box cuts");
    check(&hollow, 936., 12, 24);
    assert_eq!(kinds(&hollow), [ShellKind::Outer, ShellKind::Void]);
    let (island, _) = edit_fork(&hollow, |target| {
        boolean(
            target,
            &placed_box(2., 2., 2., [4., 4., 4.]),
            BooleanOp::Fuse,
        )
    })
    .expect("the box in the void fuses");
    check(&island, 944., 18, 36);
    assert_eq!(
        kinds(&island),
        [ShellKind::Outer, ShellKind::Void, ShellKind::Outer]
    );
}

#[test]
fn each_solid_is_an_outer_shell_with_the_voids_it_holds_and_keeps_its_faces_keys() {
    let a = placed_box(10., 10., 10., [0., 0., 0.]);
    let (island, _) = edit_fork(&a, |target| {
        boolean(
            target,
            &placed_box(4., 4., 4., [3., 3., 3.]),
            BooleanOp::Cut,
        )
    })
    .expect("the outer void cuts");
    let (island, _) = edit_fork(&island, |target| {
        boolean(
            target,
            &placed_box(2., 2., 2., [4., 4., 4.]),
            BooleanOp::Fuse,
        )
    })
    .expect("the island fuses");
    let (island, _) = edit_fork(&island, |target| {
        boolean(
            target,
            &placed_box(1., 1., 1., [4.5, 4.5, 4.5]),
            BooleanOp::Cut,
        )
    })
    .expect("the island void cuts");
    assert_eq!(
        kinds(&island),
        [
            ShellKind::Outer,
            ShellKind::Void,
            ShellKind::Outer,
            ShellKind::Void
        ]
    );
    let shells = island.shells().map(|(s, _)| s).collect::<Vec<_>>();
    let solids = golf_ops::solids(&island).expect("the solids");
    // The inner void is inside both outer shells, and goes with the inner one.
    assert_eq!(
        solids,
        [vec![shells[0], shells[1]], vec![shells[2], shells[3]]]
    );
    for (kept, faces, edges) in [(&solids[0], 12, 24), (&solids[1], 12, 24)] {
        let (solid, _) = edit_fork(&island, |target| golf_ops::keep_shells(target, kept))
            .expect("the solid is kept");
        assert_eq!(
            (solid.faces().count(), solid.edges().count()),
            (faces, edges)
        );
        let held = kept
            .iter()
            .flat_map(|&s| {
                island
                    .shell(s)
                    .expect("a shell")
                    .face_keys()
                    .collect::<Vec<_>>()
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(solid.faces().map(|(f, _)| f).collect::<BTreeSet<_>>(), held);
    }
}

#[test]
fn curved_shells_of_one_face_are_told_apart_as_voids_and_separate_solids() {
    let ball = |radius: f64, at: [f64; 3]| {
        common::placed(
            &golf_ops::sphere(radius).expect("the sphere is valid").0,
            &Isometry3::translation(at[0], at[1], at[2]),
        )
    };
    let rod = golf_ops::cylinder(2., 10.).expect("the rod is valid").0;
    let ring = common::placed(
        &golf_ops::torus(3., 1.).expect("the torus is valid").0,
        &Isometry3::translation(20., 0., 5.),
    );
    let cases = [
        // A ball cut from a concentric one, a ball cut from inside a rod, and a rod fused with a
        // ring apart from it.
        (
            ball(3., [0.; 3]),
            ball(1., [0.; 3]),
            BooleanOp::Cut,
            ShellKind::Void,
        ),
        (
            rod.fork().expect("independent variant").0,
            ball(1., [0., 0., 5.]),
            BooleanOp::Cut,
            ShellKind::Void,
        ),
        (rod, ring, BooleanOp::Fuse, ShellKind::Outer),
    ];
    for (target, tool, op, second) in cases {
        let (result, _) =
            edit_fork(&target, |target| boolean(target, &tool, op)).expect("the parts combine");
        assert_eq!(kinds(&result), [ShellKind::Outer, second]);
        assert_eq!(measured(&result), Vec::<f64>::new());
    }
}

#[test]
fn several_tools_cut_and_fuse_whether_or_not_they_meet_and_share_in_turn() {
    let a = placed_box(10., 10., 10., [0., 0., 0.]);
    // Two slots crossing each other: one pass each.
    let slots = [
        placed_box(2., 12., 5., [4., -1., 6.]),
        placed_box(12., 2., 5., [-1., 4., 6.]),
    ];
    let (cross, _) = edit_fork(&a, |target| {
        golf_ops::boolean_all(target, &[&slots[0], &slots[1]], BooleanOp::Cut)
    })
    .expect("the slots cut");
    check(&cross, 1000. - 2. * 80. + 16., 18, 48);
    // Two bosses apart from each other: one pass.
    let bosses = [
        placed_box(2., 2., 2., [2., 2., 10.]),
        placed_box(2., 2., 2., [6., 6., 10.]),
    ];
    let (fused, _) = edit_fork(&a, |target| {
        golf_ops::boolean_all(target, &[&bosses[0], &bosses[1]], BooleanOp::Fuse)
    })
    .expect("the bosses fuse");
    check(&fused, 1016., 16, 36);
    // A box, a sphere and a smaller box share what the sphere and the smaller box share.
    let ball = golf_ops::sphere(6.).expect("the sphere is valid").0;
    let (b10, b8) = (centred_box(10., 10., 10.), centred_box(8., 8., 8.));
    let (common, _) = edit_fork(&b10, |target| {
        golf_ops::boolean_all(target, &[&ball, &b8], BooleanOp::Common)
    })
    .expect("the three share");
    check(&common, 505.646_179_681_582_3, 14, 36);
}

/// A 10 × 20 × 30 box with a radius-4 hole along its 30 mm side.
fn holed_box() -> Part {
    edit_fork(&centred_box(10., 20., 30.), |target| {
        boolean(target, &centred_cylinder(4., 30.), BooleanOp::Cut)
    })
    .expect("the cylinder cuts the box")
    .0
}

/// A 20 × 20 × 5 plate centred on the origin with a radius-3 hole through its centre.
fn holed_plate() -> Part {
    edit_fork(&centred_box(20., 20., 5.), |target| {
        boolean(target, &centred_cylinder(3., 10.), BooleanOp::Cut)
    })
    .expect("the cylinder cuts the plate")
    .0
}

#[test]
fn cutting_a_hole_again_leaves_it_and_filling_it_gives_back_the_box() {
    let holed = holed_box();
    for tool in [centred_cylinder(4., 30.), centred_cylinder(4., 40.)] {
        let (again, _) = edit_fork(&holed, |target| boolean(target, &tool, BooleanOp::Cut))
            .expect("the hole is cut again");
        check(&again, 6000. - 480. * PI, 7, 14);
    }
    let (filled, _) = edit_fork(&holed, |target| {
        boolean(target, &centred_cylinder(4., 30.), BooleanOp::Fuse)
    })
    .expect("the pin fills the hole");
    check(&filled, 6000., 6, 12);
}

#[test]
fn a_pin_with_a_small_clearance_in_a_hole_is_kept() {
    let pin = moved(
        golf_ops::cylinder(2.98, 5.).expect("the pin is valid").0,
        0.,
        0.,
        -2.5,
    );
    let (fused, _) = edit_fork(&holed_plate(), |target| {
        boolean(target, &pin, BooleanOp::Fuse)
    })
    .expect("the pin fuses");
    // The pin stands apart from the plate, a shell of its own.
    check(&fused, 2000. - 45. * PI + 5. * 2.98 * 2.98 * PI, 10, 16);
}

#[test]
fn a_dovetail_whose_sides_touch_a_hole_at_the_top_face_is_cut_round_it() {
    // From y = 5 to -15, widening down from 5 wide at z = 4 to 7 at z = 1: its sides cross the
    // plate's top face at x = ±3, where they touch the hole at its edge's start and halfway round.
    let across = Isometry3::from_parts(
        golf_spaces::Vector3::new(0., 5., 0.),
        golf_spaces::Rotation3::from_rotation_x(PI / 2.),
    );
    let dovetail = prism(&[[-3.5, 1.], [3.5, 1.], [2.5, 4.], [-2.5, 4.]], across, 20.);
    let (cut, _) = edit_fork(&holed_plate(), |target| {
        boolean(target, &dovetail, BooleanOp::Cut)
    })
    .expect("the dovetail cuts the plate");
    // Less the dovetail's 1.5 deep, 6.5 wide on average and 15 long in the plate, and the hole's
    // part of that.
    check(&cut, 2000. - 45. * PI - (146.25 - 13.5 * PI), 11, 26);
}

#[test]
fn a_plate_cut_through_its_hole_anywhere_keeps_the_part_of_the_hole_left() {
    let plate = holed_plate();
    for c in [0., 1., -0.5] {
        let (cut, _) = edit_fork(&plate, |target| {
            boolean(
                target,
                &placed_box(20., 30., 10., [c, -15., -5.]),
                BooleanOp::Cut,
            )
        })
        .expect("the box cuts the plate");
        let hole = 4.5 * PI + c * (9f64 - c * c).sqrt() + 9. * (c / 3.).asin();
        check(&cut, 5. * (20. * (10. + c) - hole), 8, 18);
    }
}

#[test]
fn a_short_coplanar_overlap_fuses() {
    // The long box's top edge at y = 10 lies over the small box's top face only for x from 50.1 to
    // 50.6, between all of the edge's samples.
    let (fused, _) = edit_fork(&placed_box(100., 10., 10., [0., 0., 0.]), |target| {
        boolean(
            target,
            &placed_box(0.5, 10., 5., [50.1, 5., 5.]),
            BooleanOp::Fuse,
        )
    })
    .expect("the boxes fuse");
    check(&fused, 10012.5, 10, 24);
}

#[test]
fn a_boolean_with_a_mesh_face_is_unsupported() {
    let p = |x: f64, y: f64, z: f64| golf_spaces::Point3::new(x, y, z);
    let points = vec![p(0., 0., 0.), p(1., 0., 0.), p(0., 1., 0.), p(0., 0., 1.)];
    let tetrahedron =
        golf_facets::FacetBody::new(points, vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]])
            .expect("the triangles name their points");
    let mesh = golf_core::part::from_facets(&tetrahedron, 0.5).expect("the faces group");
    assert_eq!(
        edit_fork(&mesh, |target| boolean(
            target,
            &centred_box(1., 1., 1.),
            BooleanOp::Fuse
        ))
        .map(|_| ()),
        Err(OpError::Unsupported("Booleans with mesh faces"))
    );
}

#[test]
fn a_boolean_meshes_no_face_of_either_part() {
    // A flush cut: the tool's side faces are bounded only by edges, so they are classified by a ray.
    let a = centred_box(10., 10., 10.);
    let b = placed_box(4., 4., 20., [-2., -2., -10.]);
    let (cut, _) = edit_fork(&a, |target| boolean(target, &b, BooleanOp::Cut))
        .expect("the box cuts a square hole");
    for part in [&a, &b] {
        assert!(
            part.faces()
                .all(|(key, _)| !part.holds(golf_core::part::Level::FaceMesh, key))
        );
    }
    check(&cut, 1000. - 160., 10, 24);
}

/// A cylinder of radius `r` and height `h` about the vertical line through `(x, y)`, from `z`.
fn standing_cylinder(r: f64, h: f64, [x, y, z]: [f64; 3]) -> Part {
    moved(
        golf_ops::cylinder(r, h).expect("the cylinder is valid").0,
        x,
        y,
        z,
    )
}

// Parts that share an axis, touch, or hold one another.

#[test]
fn two_cuts_on_one_axis_make_a_counterbore() {
    let plate = placed_box(40., 30., 3., [-20., -15., -1.5]);
    let (holed, _) = edit_fork(&plate, |target| {
        boolean(
            target,
            &standing_cylinder(3., 3., [0., 0., -1.5]),
            BooleanOp::Cut,
        )
    })
    .expect("the hole is cut");
    let (bored, _) = edit_fork(&holed, |target| {
        boolean(
            target,
            &standing_cylinder(6., 1., [0., 0., 0.5]),
            BooleanOp::Cut,
        )
    })
    .expect("the counterbore is cut");
    check(&bored, 3600. - 54. * PI, 9, 16);
}

#[test]
fn a_cylinder_cut_by_a_slightly_smaller_one_leaves_a_thin_tube() {
    let part = golf_ops::cylinder(10., 10.)
        .expect("the cylinder is valid")
        .0;
    // Coaxial, and off the axis so that the tube's wall is thinner on one side.
    for (r, x) in [(9.99, 0.), (9.999, 0.), (9.99, 0.005)] {
        let tool = standing_cylinder(r, 10., [x, 0., 0.]);
        let (tube, _) = edit_fork(&part, |target| boolean(target, &tool, BooleanOp::Cut))
            .expect("the tube is cut");
        check(&tube, PI * (100. - r * r) * 10., 4, 4);
    }
}

#[test]
fn a_cylinder_cut_through_by_a_slightly_smaller_one_leaves_a_thin_tube() {
    let part = golf_ops::cylinder(10., 10.)
        .expect("the cylinder is valid")
        .0;
    // Taller, so that each cap meets the tool's side in a circle just inside the cap's edge.
    for r in [9.99, 9.999] {
        let tool = standing_cylinder(r, 12., [0., 0., -1.]);
        let (tube, _) = edit_fork(&part, |target| boolean(target, &tool, BooleanOp::Cut))
            .expect("the tube is cut");
        check(&tube, PI * (100. - r * r) * 10., 4, 4);
    }
}

/// The volume of the part of a pointed cone of rim radius `r`, widening by `slope` a unit from
/// its apex, beyond a plane along its axis `c` from it.
fn cone_beyond(r: f64, slope: f64, c: f64) -> f64 {
    let root = (r * r - c * c).sqrt();
    (r.powi(3) / 3. * (c / r).acos() - 2. * c / 3. * r * root
        + c.powi(3) / 3. * ((r + root) / c).ln())
        / slope
}

#[test]
fn a_pointed_cone_cut_by_its_copy_moved_a_little_across_its_axis_leaves_a_sliver() {
    // A drill's point: the cones meet in a hyperbola in the plane halving their apexes, which
    // turns within 0.01 of each apex, and are within a thousandth of a radian of tangent at the
    // rim.
    let (r, height) = (10., 6.);
    let part = golf_ops::cone(0., r, height).expect("the cone is valid").0;
    let whole = PI * r * r * height / 3.;
    for d in [0.01, 0.001] {
        let tool = common::placed(&part, &Isometry3::translation(d, 0., 0.));
        let common = 2. * cone_beyond(r, r / height, d / 2.);
        let (cut, _) = edit_fork(&part, |target| boolean(target, &tool, BooleanOp::Cut))
            .expect("the sliver is cut");
        check(&cut, whole - common, 3, 3);
        let (shared, _) = edit_fork(&part, |target| boolean(target, &tool, BooleanOp::Common))
            .expect("the cones share");
        check(&shared, common, 3, 3);
    }
}

#[test]
fn a_cylinder_cut_by_its_copy_moved_a_little_across_its_seam_leaves_a_crescent() {
    // The cylinders cross along two lines in the plane halving their axes, one of them d / 2 from
    // the seam, where the surfaces are d / r radians from tangent. Each seam's vertex is d² / 2r,
    // just within reach, off the other cylinder, and is taken to be on it: the faces' boundaries
    // move that far.
    let (r, height) = (25., 1.);
    let part = golf_ops::cylinder(r, height)
        .expect("the cylinder is valid")
        .0;
    for d in [0.01, -0.01] {
        let tool = common::placed(&part, &Isometry3::translation(0., d, 0.));
        let crescent =
            2. * r * r * (d.abs() / (2. * r)).asin() + d.abs() / 2. * (4. * r * r - d * d).sqrt();
        let (cut, _) = edit_fork(&part, |target| boolean(target, &tool, BooleanOp::Cut))
            .expect("the crescent is cut");
        let moved = d * d / (2. * r);
        check_within(&cut, crescent * height, moved, 4, 8);
        let (shared, _) = edit_fork(&part, |target| boolean(target, &tool, BooleanOp::Common))
            .expect("the cylinders share");
        check_within(&shared, (PI * r * r - crescent) * height, moved, 4, 6);
    }
}

#[test]
fn overlapping_cylinders_on_one_axis_fuse_and_share_into_one() {
    let (a, b) = (
        standing_cylinder(1., 2., [0., 0., 0.]),
        standing_cylinder(1., 2., [0., 0., 1.]),
    );
    let (fused, _) =
        edit_fork(&a, |target| boolean(target, &b, BooleanOp::Fuse)).expect("the cylinders fuse");
    check(&fused, 3. * PI, 3, 2);
    let (common, _) =
        edit_fork(&a, |target| boolean(target, &b, BooleanOp::Common)).expect("the cylinders meet");
    check(&common, PI, 3, 2);
}

/// A turn small enough that every face of the parts turned by it stays within their tolerance of
/// where it was.
const TILT: f64 = 1e-9;

/// `b` turned by [`TILT`] about an axis through `about` along none of x, y or z, so that none of
/// its faces keeps its direction.
fn tilted(b: Part, [x, y, z]: [f64; 3]) -> Part {
    let about = golf_spaces::Vector3::new(x, y, z);
    let turn = golf_spaces::Rotation3::from_axis_angle(
        golf_spaces::Vector3::new(1., 2., 3.).normalize(),
        TILT,
    );
    common::placed(&b, &Isometry3::from_parts(about - turn * about, turn))
}

#[test]
fn faces_turned_within_the_tolerance_of_one_plane_are_one_in_a_cut_and_a_fuse() {
    let base = placed_box(10., 10., 10., [0., 0., 0.]);
    let result = |tool: &Part, op| {
        edit_fork(&base, |target| boolean(target, tool, op))
            .expect("the boxes meet")
            .0
    };
    let pocket = tilted(placed_box(4., 4., 4., [3., 3., 6.]), [5., 5., 8.]);
    check(&result(&pocket, BooleanOp::Cut), 936., 11, 24);
    let half = tilted(placed_box(5., 10., 10., [5., 0., 0.]), [7.5, 5., 5.]);
    check(&result(&half, BooleanOp::Cut), 500., 6, 12);
    let beside = tilted(placed_box(10., 10., 10., [10., 0., 0.]), [15., 5., 5.]);
    check(&result(&beside, BooleanOp::Fuse), 2000., 6, 12);
}

#[test]
fn cylinders_turned_within_the_tolerance_of_one_axis_fuse_and_share_into_one() {
    let a = standing_cylinder(1., 2., [0., 0., 0.]);
    let b = tilted(standing_cylinder(1., 2., [0., 0., 1.]), [0., 0., 2.]);
    let (fused, _) =
        edit_fork(&a, |target| boolean(target, &b, BooleanOp::Fuse)).expect("the cylinders fuse");
    check(&fused, 3. * PI, 3, 2);
    let (common, _) =
        edit_fork(&a, |target| boolean(target, &b, BooleanOp::Common)).expect("the cylinders meet");
    check(&common, PI, 3, 2);
}

#[test]
fn parts_touching_along_a_line_keep_their_faces_whole_there() {
    // From inside: the cylinder touches the side y = 0 along a line, and comes out of the top.
    let base = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = standing_cylinder(0.5, 2., [1., 0.5, 0.5]);
    let result = |op| {
        edit_fork(&base, |target| boolean(target, &tool, op))
            .expect("the parts meet")
            .0
    };
    // The line ends on the box's top edge where the cylinder's circle there touches it, so that
    // edge is split at the point the two share.
    check(&result(BooleanOp::Fuse), 8. + PI / 8., 8, 15);
    check(&result(BooleanOp::Cut), 8. - 3. * PI / 8., 8, 15);
    // The circle the box's top cuts is one closed edge, joined where the cylinder's started.
    check(&result(BooleanOp::Common), 3. * PI / 8., 3, 2);
    // From outside: the cylinder touches the side x = 0.35 along a line, and the two stay apart.
    let base = placed_box(0.5, 0.5, 1.1, [-0.15, -0.05, -0.55]);
    let tool = standing_cylinder(0.45, 0.6, [0.8, 0.3, -0.2]);
    let (fused, _) =
        edit_fork(&base, |target| boolean(target, &tool, BooleanOp::Fuse)).expect("the parts fuse");
    check(&fused, 0.275 + PI * 0.45 * 0.45 * 0.6, 9, 14);
    assert_eq!(fused.shells().count(), 2);
}

#[test]
fn cylinders_touching_along_a_line_outside_each_other_keep_both() {
    // The second touches the first along a line at each of these places round it.
    for at in [[2., 0.], [-2., 0.], [0., 2.], [0., -2.]] {
        let a = standing_cylinder(1., 1., [0., 0., 0.]);
        let b = standing_cylinder(1., 1., [at[0], at[1], 0.]);
        let result = |x: &Part, y: &Part, op| {
            edit_fork(x, |target| boolean(target, y, op))
                .unwrap_or_else(|e| {
                    panic!("the {op:?} of the cylinders, one at {at:?}, fails: {e}")
                })
                .0
        };
        let fused = result(&a, &b, BooleanOp::Fuse);
        check(&fused, 2. * PI, 6, 4);
        assert_eq!(fused.shells().count(), 2);
        check(&result(&a, &b, BooleanOp::Cut), PI, 3, 2);
        check(&result(&b, &a, BooleanOp::Cut), PI, 3, 2);
        check(&result(&a, &b, BooleanOp::Common), 0., 0, 0);
    }
}

#[test]
fn a_cylinder_touching_a_box_side_along_a_line_outside_it_keeps_both() {
    let cylinder = standing_cylinder(1., 1., [0., 0., 0.]);
    let base = placed_box(2., 2., 1., [1., -1., 0.]);
    let result = |x: &Part, y: &Part, op| {
        edit_fork(x, |target| boolean(target, y, op))
            .expect("the parts meet")
            .0
    };
    let fused = result(&cylinder, &base, BooleanOp::Fuse);
    check(&fused, 4. + PI, 9, 14);
    assert_eq!(fused.shells().count(), 2);
    check(&result(&cylinder, &base, BooleanOp::Cut), PI, 3, 2);
    check(&result(&base, &cylinder, BooleanOp::Cut), 4., 6, 12);
    check(&result(&cylinder, &base, BooleanOp::Common), 0., 0, 0);
}

#[test]
fn parts_touching_along_an_edge_of_both_fuse_into_a_shell_each_cut_and_share() {
    let base = placed_box(10., 10., 10., [0., 0., 0.]);
    // Standing on the top edge at x = 10, along all of its own bottom edge at x = 10.
    let tool = placed_box(4., 4., 4., [10., 3., 10.]);
    let (fused, _) =
        edit_fork(&base, |target| boolean(target, &tool, BooleanOp::Fuse)).expect("they fuse");
    check(&fused, 1064., 12, 24);
    assert_eq!(kinds(&fused), [ShellKind::Outer; 2]);
    let (cut, _) =
        edit_fork(&base, |target| boolean(target, &tool, BooleanOp::Cut)).expect("the box is cut");
    check(&cut, 1000., 6, 12);
    let (common, _) = edit_fork(&base, |target| boolean(target, &tool, BooleanOp::Common))
        .expect("the boxes share nothing");
    check(&common, 0., 0, 0);
}

#[test]
fn a_region_narrower_than_twice_the_reach_of_its_sides_is_found_a_point_inside_by_its_section() {
    // The tool's side crosses the base's top (z = 2, where the two share a plane) 3e-6 from its
    // edge: the strip between is narrower than twice the reach of its sides, but is a region with
    // a point inside it, and the tool's side says which side of the tool it is on.
    let base = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = placed_box(2., 2., 2., [3e-6, 0., 0.]);
    let (fused, _) =
        edit_fork(&base, |target| boolean(target, &tool, BooleanOp::Fuse)).expect("the boxes fuse");
    let volume = 4. * (2. + 3e-6);
    assert!((fused.mass_properties().expect("it has domains").volume - volume).abs() < 1e-9);
    let (cut, _) =
        edit_fork(&base, |target| boolean(target, &tool, BooleanOp::Cut)).expect("the box is cut");
    assert!((cut.mass_properties().expect("it has domains").volume - 4. * 3e-6).abs() < 1e-9);
}

#[test]
fn a_step_that_fails_after_a_touch_is_skipped_gives_its_own_error() {
    let base = placed_box(2., 2., 2., [0., 0., 0.]);
    // A box whose side crosses the base's top 2e-6 inside its edge, which fails on its own; and,
    // apart from it, a cylinder that touches the base's side y = 0 from outside along a line.
    let strip = placed_box(2., 4., 2., [-2e-6, -1., 1.]);
    let touching = standing_cylinder(0.5, 0.5, [1., -0.5, 0.]);
    let (tool, _) = edit_fork(&strip, |target| boolean(target, &touching, BooleanOp::Fuse))
        .expect("parts apart fuse");
    let (cut, _) = edit_fork(&base, |target| boolean(target, &touching, BooleanOp::Cut))
        .expect("a part touching along a line cuts nothing");
    check(&cut, 8., 6, 12);
    let alone = edit_fork(&base, |target| boolean(target, &strip, BooleanOp::Cut)).map(|_| ());
    assert!(alone.is_err(), "the strip is cut: pick a case that fails");
    assert_eq!(
        edit_fork(&base, |target| boolean(target, &tool, BooleanOp::Cut)).map(|_| ()),
        alone
    );
}

#[test]
fn a_disc_thinner_than_its_loose_edge_merges_within_takes_a_pocket() {
    // The top edge's tolerance makes the side's merging distance 0.6, more than the side's height.
    let mut disc = golf_ops::cylinder(5., 0.5)
        .expect("the cylinder is valid")
        .0;
    let top = disc
        .edges()
        .find(|(_, e)| {
            e.ends()
                .iter()
                .all(|&v| disc.vertex(v).expect("exists").point_local().z == 0.5)
        })
        .expect("the disc has a top edge")
        .0;
    {
        let mut operation = golf_core::part::Operation::new(disc).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        raise(
            &mut edit,
            golf_core::part::Entity::Edge(top),
            6e-3,
            golf_core::part::Reason::Gap,
        )
        .expect("the edge exists");
        edit.materialize()
            .expect("the batch preserves part structure");
        disc = operation.commit().expect("the edit accepts").0;
    }
    let pocket = placed_box(2., 2., 1., [-1., -1., 0.25]);
    let (cut, _) = edit_fork(&disc, |target| boolean(target, &pocket, BooleanOp::Cut))
        .expect("the pocket is cut");
    check(&cut, 25. * PI * 0.5 - 1., 8, 14);
}

#[test]
fn a_loose_plate_round_a_hole_near_its_sides_loses_a_corner() {
    // The faces round the hole are 0.12 wide at the middle of each side, under twice their merging
    // distance of 0.1, and 2.2 wide at the corners.
    let base = placed_box(10., 10., 2., [-5., -5., 0.]);
    let hole = moved(centred_cylinder(4.88, 4.), 0., 0., 1.);
    let (plate, _) =
        edit_fork(&base, |target| boolean(target, &hole, BooleanOp::Cut)).expect("the hole is cut");
    let plate = all_loosened(plate, 1e-3);
    // Cuts only the sides at the corner, not the top or bottom.
    let corner = placed_box(2., 2., 1., [4., 4., 0.5]);
    let (cut, _) = edit_fork(&plate, |target| boolean(target, &corner, BooleanOp::Cut))
        .expect("the corner is cut");
    check(&cut, 200. - PI * 4.88 * 4.88 * 2. - 1., 11, 26);
}

#[test]
fn a_rod_a_little_wider_than_a_loose_plates_hole_shares_a_thin_ring_with_it() {
    // The ring the rod's side cuts round the hole is 0.125 wide, so its middle is 6 times the
    // hole's reach from the hole: short of the 10 a point inside is first looked for at.
    let base = placed_box(10., 10., 2., [-5., -5., 0.]);
    let hole = moved(centred_cylinder(2.5, 4.), 0., 0., 1.);
    let (plate, _) =
        edit_fork(&base, |target| boolean(target, &hole, BooleanOp::Cut)).expect("the hole is cut");
    let plate = all_loosened(plate, 1e-3);
    let rod = moved(centred_cylinder(2.625, 4.), 0., 0., 1.);
    let (common, _) = edit_fork(&plate, |target| boolean(target, &rod, BooleanOp::Common))
        .expect("the plate and the rod share a ring");
    check(&common, PI * (2.625 * 2.625 - 2.5 * 2.5) * 2., 4, 4);
}

#[test]
fn a_loose_cylinder_cut_to_a_disc_thinner_than_its_merging_distance_keeps_the_disc() {
    // The band of the side left is 0.15 high: its middle is 7 times the bottom edge's reach from
    // it, short of the 10 a point inside is first looked for at.
    let cylinder = all_loosened(
        golf_ops::cylinder(5., 10.)
            .expect("the cylinder is valid")
            .0,
        1e-3,
    );
    let above = placed_box(20., 20., 20., [-10., -10., 0.15]);
    let (cut, _) = edit_fork(&cylinder, |target| boolean(target, &above, BooleanOp::Cut))
        .expect("the cylinder is cut to a disc");
    check(&cut, 25. * PI * 0.15, 3, 2);
}

#[test]
fn a_loose_sliver_narrower_than_its_merging_distance_fuses_with_a_box_clear_of_it() {
    // The sliver's ends are 0.12 by 0.01: their edges are shorter than the 0.1 the ends of curves
    // on them are joined within.
    let sliver = all_loosened(placed_box(0.12, 0.01, 1., [0., 0., 0.]), 1e-3);
    let clear = placed_box(1., 1., 1., [2., 0., 0.]);
    let (fused, _) = edit_fork(&sliver, |target| boolean(target, &clear, BooleanOp::Fuse))
        .expect("the parts fuse");
    check(&fused, 0.12 * 0.01 + 1., 12, 24);
}

/// A prism 10 high on the square from (0, 0) to (10, 10), its side at x = 0 cut [`SHORT`] from
/// (0, 0) as a file's short edge: the short edges, their vertices and faces at a tenth of that as
/// maxima, as the STEP reader gives them, and every other record at 1e-3.
fn prism_with_a_short_side() -> Part {
    let p = |x: f64, y: f64| golf_spaces::Point2::new(x, y);
    let mut outline = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    outline.polygon(&[p(0., 0.), p(10., 0.), p(10., 10.), p(0., 10.), p(0., SHORT)]);
    let region = golf_sketch::regions(&golf_sketch::wires(&outline, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    let (mut prism, _) = golf_ops::extrude_as_drawn(&region, &Isometry3::IDENTITY, 10.)
        .expect("the outline extrudes");
    let mut short = Vec::new();
    for (e, rec) in prism.edges() {
        let [a, b] = rec
            .ends()
            .map(|v| prism.vertex(v).expect("exists").point_local());
        if (a - b).length() < 1e-3 {
            short.push(golf_core::part::Entity::Edge(e));
            short.extend(rec.ends().map(golf_core::part::Entity::Vertex));
            short.extend(
                prism
                    .edge_faces(e)
                    .expect("the edge belongs to the prism")
                    .iter()
                    .map(|&f| golf_core::part::Entity::Face(f)),
            );
        }
    }
    let all = prism
        .vertices()
        .map(|(v, _)| golf_core::part::Entity::Vertex(v))
        .chain(prism.edges().map(|(e, _)| golf_core::part::Entity::Edge(e)))
        .chain(prism.faces().map(|(f, _)| golf_core::part::Entity::Face(f)))
        .collect::<Vec<_>>();
    let mut operation = golf_core::part::Operation::new(prism).expect("the part is current");
    let mut edit = operation.batch().expect("the operation is editable");
    for entity in all {
        let lowered = short.contains(&entity);
        let to = if lowered { 0.1 * SHORT } else { 1e-3 };
        raise(&mut edit, entity, to, golf_core::part::Reason::Gap)
            .expect("the entity is in the prism");
        if lowered {
            mark_maximum(&mut edit, entity, to).expect("the entity is in the prism");
        }
    }
    edit.materialize()
        .expect("the batch preserves part structure");
    prism = operation.commit().expect("the edit accepts").0;
    prism
}

/// The length of the prism's short side, a power of two so that it is exact.
const SHORT: f64 = 1. / 16384.;

/// A prism `height` high on the sketch plane `plane`, its outline `outline`.
fn prism(outline: &[[f64; 2]], plane: Isometry3, height: f64) -> Part {
    let mut sketch = golf_sketch::Sketch::new(
        golf_sketch::SketchSurface::plane(plane).expect("finite sketch plane"),
    );
    let points = outline
        .iter()
        .map(|&[x, y]| golf_spaces::Point2::new(x, y))
        .collect::<Vec<_>>();
    sketch.polygon(&points);
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude_as_drawn(&region, &plane, height)
        .expect("the outline extrudes")
        .0
}

#[test]
fn a_common_of_two_pieces_touching_along_an_edge_is_a_shell_for_each() {
    // A 2 square with a notch from its bottom side up to (1, 1), and below y = 1: two triangles
    // that touch at the notch's tip, an edge of the block lying on the box's face.
    let notched = prism(
        &[[0., 0.], [1., 1.], [2., 0.], [2., 2.], [0., 2.]],
        Isometry3::IDENTITY,
        1.,
    );
    let below = placed_box(4., 2., 3., [-1., -1., -1.]);
    let (common, _) = edit_fork(&notched, |target| {
        boolean(target, &below, BooleanOp::Common)
    })
    .expect("they share two triangles");
    check(&common, 1., 10, 18);
    assert_eq!(kinds(&common), [ShellKind::Outer; 2]);
}

#[test]
fn boxes_touching_along_an_edge_of_each_fuse_into_a_shell_for_each() {
    let (fused, _) = edit_fork(&placed_box(1., 1., 1., [0., 0., 0.]), |target| {
        boolean(
            target,
            &placed_box(1., 1., 1., [1., 1., 0.]),
            BooleanOp::Fuse,
        )
    })
    .expect("they fuse");
    check(&fused, 2., 12, 24);
    assert_eq!(kinds(&fused), [ShellKind::Outer; 2]);
}

#[test]
fn boxes_touching_at_a_corner_fuse_into_a_shell_for_each() {
    let (fused, _) = edit_fork(&placed_box(1., 1., 1., [0., 0., 0.]), |target| {
        boolean(
            target,
            &placed_box(1., 1., 1., [1., 1., 1.]),
            BooleanOp::Fuse,
        )
    })
    .expect("they fuse");
    check(&fused, 2., 12, 24);
    assert_eq!(kinds(&fused), [ShellKind::Outer; 2]);
    assert_eq!(fused.vertices().count(), 16);
}

#[test]
fn a_box_touching_a_cylinder_along_its_seam_on_either_side_fuses_into_a_shell_for_each() {
    // The cylinder's seam runs along x = 1, y = 0, and each box has a side on x = 1 that leaves
    // the seam the way the cylinder does on one side of it. The cylinder's side, which the box's
    // edge only touches, keeps no edge there, whichever part is the target.
    for y in [-1., 0.] {
        let (cylinder, block) = (
            standing_cylinder(1., 2., [0., 0., 0.]),
            placed_box(1., 1., 2., [1., y, 0.]),
        );
        for (target, tool) in [(&cylinder, &block), (&block, &cylinder)] {
            let (fused, _) = edit_fork(target, |target| boolean(target, tool, BooleanOp::Fuse))
                .expect("they fuse");
            check(&fused, 2. * PI + 2., 9, 14);
            assert_eq!(kinds(&fused), [ShellKind::Outer; 2]);
        }
    }
}

/// The half of a cylinder of radius `r` and height 2 about the vertical line through `(x, 0)`
/// that its arc turning `turn` from `(x + r, 0)` bounds.
fn half_cylinder(x: f64, r: f64, turn: f64) -> Part {
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    let (centre, start) = (
        golf_spaces::Point2::new(x, 0.),
        golf_spaces::Point2::new(x + r, 0.),
    );
    sketch.arc(centre, start, turn).expect("a half turn");
    sketch.segment(golf_spaces::Point2::new(x - r, 0.), start);
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 2.)
        .expect("the outline extrudes")
        .0
}

#[test]
fn half_cylinders_touching_along_an_edge_of_each_fuse_into_a_shell_for_each() {
    // Both halves have an edge along x = 1, y = 0, where their curved faces leave it the same way.
    for (r, turn) in [(1., PI), (2., PI), (1., -PI), (2., -PI)] {
        let (fused, _) = edit_fork(&half_cylinder(0., 1., turn), |target| {
            boolean(target, &half_cylinder(1. + r, r, turn), BooleanOp::Fuse)
        })
        .expect("they fuse");
        check(&fused, PI * (1. + r * r), 8, 12);
        assert_eq!(kinds(&fused), [ShellKind::Outer; 2]);
    }
}

#[test]
fn a_box_on_a_side_of_another_within_the_tolerance_of_it_fuses() {
    // A side half a merge distance off the other box's, either side of it, or a merge distance
    // outside it, with the box as wide as the other or half as wide. The second box's corners
    // and edges are moved onto the first's, so the boxes fuse as boxes side by side do. The
    // result's faces come from the two boxes as given, not from the moved copy of the second.
    for gap in [5e-7, -5e-7, 1e-6] {
        for (width, volume, faces, edges) in [(1., 4., 6, 12), (0.5, 3., 8, 18)] {
            let mut fused = placed_box(1., 1., 2., [0., 0., 0.]);
            let before = fused.key();
            let tool = placed_box(1. - gap, width, 2., [1. + gap, 0., 0.]);
            let report = boolean(&mut fused, &tool, BooleanOp::Fuse).expect("they fuse");
            check_within(&fused, volume, gap.abs(), faces, edges);
            assert_eq!(kinds(&fused), [ShellKind::Outer]);
            let parts = report
                .sources
                .iter()
                .filter(|(entity, _)| matches!(entity, golf_core::part::Entity::Face(_)))
                .map(|(_, source)| source.part)
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(
                parts,
                std::collections::BTreeSet::from([before, tool.key()])
            );
        }
    }
}

#[test]
fn cubes_cut_at_opposite_top_corners_share_one_solid_whose_corners_touch_along_an_edge() {
    let cut_at = |corner: [f64; 3]| {
        edit_fork(&placed_box(2., 2., 2., [0., 0., 0.]), |target| {
            boolean(target, &placed_box(1., 1., 1., corner), BooleanOp::Cut)
        })
        .expect("the corner cuts the cube")
        .0
    };
    let (a, b) = (cut_at([0., 0., 1.]), cut_at([1., 1., 1.]));
    // The lower half, and the two top corners left, which touch along x = y = 1.
    let (common, _) =
        edit_fork(&a, |target| boolean(target, &b, BooleanOp::Common)).expect("they share a solid");
    check(&common, 6., 13, 30);
    assert_eq!(kinds(&common), [ShellKind::Outer]);
}

#[test]
fn a_part_touching_a_face_along_a_side_of_several_edges_cuts_nothing_from_it() {
    // A 10 box whose top side along y = 0 is three edges, x = 0 to 3, 3 to 7 and 7 to 10.
    let block = prism(
        &[
            [0., 0.],
            [3., 0.],
            [7., 0.],
            [10., 0.],
            [10., 10.],
            [0., 10.],
        ],
        Isometry3::IDENTITY,
        10.,
    );
    // A wedge along x from 0 to 10 whose edge at y = 0, z = 10 runs along that side, its faces
    // leaning out over y < 0: it touches the box only along the side.
    let along_x = Isometry3::from_parts(
        golf_spaces::Vector3::ZERO,
        golf_spaces::Rotation3::from_axis_angle(
            golf_spaces::Vector3::ONE.normalize(),
            2. * PI / 3.,
        ),
    );
    let wedge = prism(&[[0., 10.], [-5., 12.], [-1., 15.]], along_x, 10.);
    let (common, _) = edit_fork(&block, |target| boolean(target, &wedge, BooleanOp::Common))
        .expect("they share nothing");
    assert_eq!(common.faces().count(), 0);
    let (cut, _) = edit_fork(&block, |target| boolean(target, &wedge, BooleanOp::Cut))
        .expect("the wedge cuts nothing");
    check(&cut, 1000., 8, 18);
}

#[test]
fn a_box_across_a_short_side_whose_tolerance_is_a_maximum_keeps_its_edges() {
    let prism = prism_with_a_short_side();
    // Through the side at x = 0, the strip SHORT wide along it and the face beside it.
    let tool = placed_box(2., 20., 2., [-1., -5., 4.]);
    let short_edges = |part: &Part| {
        part.edges()
            .filter(|(_, e)| {
                let [a, b] = e
                    .ends()
                    .map(|v| part.vertex(v).expect("exists").point_local());
                (a - b).length() < 1e-3
            })
            .count()
    };
    let (fused, _) =
        edit_fork(&prism, |target| boolean(target, &tool, BooleanOp::Fuse)).expect("they fuse");
    check(&fused, 1060., 16, 42);
    assert_eq!(short_edges(&fused), 4);
    let (cut, _) =
        edit_fork(&prism, |target| boolean(target, &tool, BooleanOp::Cut)).expect("the box cuts");
    check(&cut, 980., 12, 30);
    assert_eq!(short_edges(&cut), 4);
}

#[test]
fn a_loose_sliver_narrower_than_its_merging_distance_is_cut_in_two() {
    // The sliver's sides 0.01 wide, with no maximum, are 10 times its tolerance: less than the
    // reach of its points and the distance the ends of curves on them are joined within.
    let sliver = all_loosened(placed_box(0.12, 0.01, 1., [0., 0., 0.]), 1e-3);
    let across = placed_box(1., 1., 0.2, [-0.5, -0.5, 0.4]);
    let (cut, _) = edit_fork(&sliver, |target| boolean(target, &across, BooleanOp::Cut))
        .expect("the box cuts the sliver in two");
    check(&cut, 0.12 * 0.01 * 0.8, 12, 24);
}

#[test]
fn a_loose_cylinder_crossing_a_cylinders_side_just_past_its_edge_does_not_cut_the_side() {
    // The loose cylinder runs along x, its side GAP below the other's bottom edge at (0, 5, 0)
    // and at 45 degrees to it there: it crosses the other's side surface beyond the side by more
    // than the side's tolerance, though within the loose cylinder's, and rises away from it.
    const GAP: f64 = 5e-4;
    let upright = golf_ops::cylinder(5., 10.)
        .expect("the cylinder is valid")
        .0;
    let along_x = common::placed(
        &centred_cylinder(2., 20.),
        &Isometry3::rotation(-golf_spaces::Vector3::Y * core::f64::consts::FRAC_PI_2),
    );
    let lean = core::f64::consts::SQRT_2;
    let loose = all_loosened(moved(along_x, 0., 5. + lean, -GAP - lean), 1e-3);
    let (fused, _) = edit_fork(&upright, |target| boolean(target, &loose, BooleanOp::Fuse))
        .expect("the cylinders fuse");
    check(&fused, PI * 25. * 10. + PI * 4. * 20., 6, 4);
    let (common, _) = edit_fork(&upright, |target| {
        boolean(target, &loose, BooleanOp::Common)
    })
    .expect("the cylinders share nothing");
    check(&common, 0., 0, 0);
}

#[test]
fn a_ball_fused_into_the_box_round_it_leaves_the_box() {
    let ball = golf_ops::sphere(1.).expect("the sphere is valid").0;
    let around = centred_box(2., 2., 2.);
    let (fused, _) = edit_fork(&ball, |target| boolean(target, &around, BooleanOp::Fuse))
        .expect("the parts fuse");
    check(&fused, 8., 6, 12);
    let (common, _) = edit_fork(&ball, |target| boolean(target, &around, BooleanOp::Common))
        .expect("the parts meet");
    check(&common, 4. / 3. * PI, 1, 0);
}

#[test]
fn a_d_shape_fuses_whether_or_not_a_touching_line_is_on_the_cylinder_s_period_cut() {
    // A 10 × 6 box and a radius-5 cylinder touching its sides x = ±5 along its top edges.
    let block = moved(centred_box(10., 6., 5.), 0., -0.5, 0.);
    let turn = Isometry3::rotation(golf_spaces::Vector3::Z * core::f64::consts::FRAC_PI_2);
    let turned = moved(
        common::placed(&centred_cylinder(5., 5.), &turn),
        0.,
        2.5,
        0.,
    );
    // Unturned, the cylinder's period cut is along the line at x = 5.
    let unturned = moved(centred_cylinder(5., 5.), 0., 2.5, 0.);
    for cylinder in [turned, unturned] {
        let (fused, _) = edit_fork(&block, |target| boolean(target, &cylinder, BooleanOp::Fuse))
            .expect("the D fuses");
        // Each half circle is one edge, wherever the cylinder's circles started.
        check(&fused, 300. + 62.5 * PI, 6, 12);
    }
}

#[test]
fn a_cylinder_halved_through_its_axis_along_its_period_cut_keeps_either_half() {
    // The cylinder's period cut is along x = 5, in the plane y = 0 that halves it.
    let cylinder = centred_cylinder(5., 4.);
    let half = moved(centred_box(12., 6., 6.), 0., 3., 0.);
    for op in [BooleanOp::Common, BooleanOp::Cut] {
        let (kept, _) = edit_fork(&cylinder, |target| boolean(target, &half, op))
            .expect("the cylinder is halved");
        // The half side, two half discs and the cut; two half circles, two lines along the side
        // and two across the ends.
        check(&kept, 50. * PI, 4, 6);
    }
}

#[test]
fn a_loose_edge_does_not_loosen_the_whole_boolean() {
    // A 10 × 10 prism with one corner cut back by a 0.005 step, a 0.0071 edge.
    let p = |x: f64, y: f64| golf_spaces::Point2::new(x, y);
    let c = [
        p(0., 0.),
        p(10., 0.),
        p(10., 10.),
        p(0.005, 10.),
        p(0., 9.995),
    ];
    let mut outline = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    outline.polygon(&c);
    let region = golf_sketch::regions(&golf_sketch::wires(&outline, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    let (mut prism, _) =
        golf_ops::extrude(&region, &Isometry3::IDENTITY, 10.).expect("it extrudes");
    // One edge far from the step, with a tolerance a hundred times the step's ends' distance.
    let far = prism
        .edges()
        .find(|(_, e)| {
            let [a, b] = e
                .ends()
                .map(|v| prism.vertex(v).expect("exists").point_local());
            a.x == 10. && b.x == 10. && a.y == 0. && b.y == 0.
        })
        .expect("the prism has an edge at (10, 0)")
        .0;
    {
        let mut operation = golf_core::part::Operation::new(prism).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        raise(
            &mut edit,
            golf_core::part::Entity::Edge(far),
            1e-3,
            golf_core::part::Reason::Gap,
        )
        .expect("the edge exists");
        edit.materialize()
            .expect("the batch preserves part structure");
        prism = operation.commit().expect("the edit accepts").0;
    }
    let hole = moved(centred_cylinder(1., 20.), 7., 3., 5.);
    let (cut, _) = edit_fork(&prism, |target| boolean(target, &hole, BooleanOp::Cut))
        .expect("the hole is cut");
    check(&cut, 10. * (100. - 0.005 * 0.005 / 2.) - 10. * PI, 8, 17);
}

#[test]
fn a_face_made_on_the_other_operands_surface_takes_the_looser_of_the_two_tolerances() {
    const LOOSE: f64 = 1e-3;
    // A box whose top is loose, fused with a green box out past its side with its top in the same
    // plane: the green top is made on the first box's top surface, and is not merged with it.
    let mut a = placed_box(10., 10., 10., [0., 0., 0.]);
    // A box's top is the last of its faces in key order.
    let top = a.faces().last().expect("the box has a top").0;
    {
        let mut operation = golf_core::part::Operation::new(a).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        raise(
            &mut edit,
            golf_core::part::Entity::Face(top),
            LOOSE,
            golf_core::part::Reason::Gap,
        )
        .expect("the top is a face of the box");
        edit.materialize()
            .expect("the batch preserves part structure");
        a = operation.commit().expect("the edit accepts").0;
    }
    let top = a.faces().last().expect("the revised top exists").0;
    let green = colour(0., 1., 0.);
    let tool = coloured(placed_box(10., 4., 10., [5., 3., 0.]), green);
    let (fused, _) =
        edit_fork(&a, |target| boolean(target, &tool, BooleanOp::Fuse)).expect("the boxes fuse");
    assert_eq!(fused.validate(), Vec::<Issue>::new());
    let made = fused
        .faces()
        .find(|&(f, r)| {
            fused.face_colour(f) == Some(green)
                && r.surface_local()
                    .same_geometry(&a.face(top).expect("the top").surface_local())
        })
        .expect("the green top is on the first box's top surface")
        .1;
    assert_eq!(made.tolerance(), LOOSE);
}

fn colour(red: f32, green: f32, blue: f32) -> golf_core::part::Colour {
    golf_core::part::Colour {
        red,
        green,
        blue,
        alpha: None,
    }
}

fn coloured(mut part: Part, c: golf_core::part::Colour) -> Part {
    part = edit_fork(&part, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            batch.set_colour(Some(c))?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the colour edit accepts")
    .0;
    part
}

/// The result's faces' colours, each as often as it shows, in the order of the colours given.
fn colours(part: &Part, of: &[golf_core::part::Colour]) -> Vec<usize> {
    of.iter()
        .map(|&c| {
            part.faces()
                .filter(|&(f, _)| part.face_colour(f) == Some(c))
                .count()
        })
        .collect()
}

#[test]
fn faces_made_from_the_tool_show_its_colour_and_faces_of_two_colours_are_not_merged() {
    let (red, green, blue) = (colour(1., 0., 0.), colour(0., 1., 0.), colour(0., 0., 1.));
    // A red box with a blue top, and a green box cut into its top: the pocket's five faces are
    // green, the top stays blue, and the rest red.
    let mut a = coloured(placed_box(10., 10., 10., [0., 0., 0.]), red);
    // A box's top is the last of its faces in key order.
    let top = a.faces().last().expect("the box has a top").0;
    a = edit_fork(&a, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(top)?;
            batch.set_face_colour(face, Some(blue))?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the face colour edit accepts")
    .0;
    let top = a.faces().last().expect("the recoloured top exists").0;
    let tool = coloured(placed_box(4., 4., 4., [3., 3., 6.]), green);
    let (pocket, report) =
        edit_fork(&a, |target| boolean(target, &tool, BooleanOp::Cut)).expect("the box cuts");
    check(&pocket, 936., 11, 24);
    assert_eq!(colours(&pocket, &[red, green, blue]), vec![5, 5, 1]);
    assert_eq!(
        pocket.own_face_colour(
            report
                .revisions
                .face(top)
                .expect("the map is valid")
                .expect("the pocket retains its top")
        ),
        Some(blue)
    );
    // Boxes side by side of one colour fuse into one box; of two, each keeps its faces.
    let b = placed_box(10., 10., 10., [10., 0., 0.]);
    let a = coloured(placed_box(10., 10., 10., [0., 0., 0.]), red);
    let (fused, _) = edit_fork(&a, |target| {
        boolean(
            target,
            &coloured(b.fork().expect("independent variant").0, red),
            BooleanOp::Fuse,
        )
    })
    .expect("the boxes fuse");
    check(&fused, 2000., 6, 12);
    assert_eq!(colours(&fused, &[red, green]), vec![6, 0]);
    let (fused, _) = edit_fork(&a, |target| {
        boolean(target, &coloured(b, green), BooleanOp::Fuse)
    })
    .expect("the boxes fuse");
    check(&fused, 2000., 10, 20);
    assert_eq!(colours(&fused, &[red, green]), vec![5, 5]);
}

#[test]
fn a_result_is_checked_without_measuring_its_faces_even_a_shell_1e_4_thick() {
    // A torus's shell 1e-4 thick, whose volume is near its faces' estimated errors.
    let mut shell = golf_ops::torus(10., 3.).expect("the torus is valid").0;
    let inside = golf_ops::torus(10., 3. - 1e-4)
        .expect("the torus is valid")
        .0;
    boolean(&mut shell, &inside, BooleanOp::Cut).expect("the thinner torus cuts a shell");
    assert_eq!(measured(&shell), Vec::<f64>::new());
}

/// The agreements of the measures `part`'s faces keep, where any face keeps one: asked for one
/// looser than any the check could make, a face that keeps one gives that.
fn measured(part: &Part) -> Vec<f64> {
    const LOOSE: f64 = 1e-2;
    part.faces()
        .map(|(f, _)| {
            let view = part.face(f).expect("the face exists");
            view.measure_to_local(LOOSE)
                .expect("the face has a domain")
                .agreement
        })
        .filter(|&a| a != LOOSE)
        .collect()
}

#[test]
fn a_box_cut_by_a_swept_tube_and_their_common_part_make_up_the_box() {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    use golf_spaces::Vector3;
    // A tube of radius 0.2 round a quarter turn of a helix of radius 3, entering the box through
    // its side y = 1 and leaving through its side x = 2.
    let path = Sinusoid::helix(3., 2., 0.25).expect("a regular helix");
    let span = path.span();
    let frame = std::sync::Arc::new(
        SweepFrame::analytic(
            Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
            -Vector3::X,
            FrameMode::RotationMinimizing,
        )
        .expect("a helix has a frame"),
    );
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.circle(golf_spaces::Point2::ZERO, 0.2);
    let region = golf_sketch::regions(
        &golf_sketch::wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("a circle"),
    )
    .pop()
    .expect("one profile");
    let (tube, _) =
        golf_ops::sweep_framed(&region, frame, [Umm(0.), Umm(span)], &Default::default())
            .expect("a thin tube");
    let target = placed_box(3., 3., 3., [2., 1., -1.]);
    let (cut, _) = edit_fork(&target, |target| boolean(target, &tube, BooleanOp::Cut))
        .expect("the tube cuts through the box");
    let (common, _) = edit_fork(&target, |target| boolean(target, &tube, BooleanOp::Common))
        .expect("the tube and the box share a part");
    for (part, faces, edges) in [(&cut, 7, 14), (&common, 3, 2)] {
        assert_eq!(part.validate(), Vec::<Issue>::new());
        assert_eq!((part.faces().count(), part.edges().count()), (faces, edges));
        let mesh = common::whole_mesh(part, &Tolerance::new(0.01, 0.3)).expect("the result meshes");
        assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
    }
    let volume = |b: &Part| b.mass_properties().expect("every face has a domain").volume;
    assert!((volume(&cut) + volume(&common) - 27.).abs() <= VOLUME * 27.);
}

/// A profile with `corners`, in a frame's x and y, swept along the spline through `points`,
/// leaving and reaching them along `ends` where given, by a frame that turns as little as it can,
/// its x along `x` at the start.
fn swept_along_spline(
    points: &[golf_spaces::Point3],
    ends: [Option<golf_spaces::Vector3>; 2],
    x: golf_spaces::Vector3,
    corners: &[golf_spaces::Point2],
) -> Part {
    let parameters = core::iter::once(0.)
        .chain(points.windows(2).scan(0., |at, w| {
            *at += (w[1] - w[0]).length();
            Some(*at)
        }))
        .collect::<Vec<_>>();
    let conditions = points.len() + ends.iter().flatten().count();
    let spline =
        golf_core::nurbs::Spline::interpolate(&parameters, points, (conditions - 1).min(3), ends)
            .expect("a spline through the points");
    let path = golf_core::geometry::NurbsCurve::new(spline).expect("a path");
    let span = path.span();
    let frame = golf_surfacing::rotation_minimizing_frame(
        golf_core::geometry::Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
        x,
        &Default::default(),
    )
    .expect("a frame");
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.polygon(corners);
    let profile = golf_sketch::regions(
        &golf_sketch::wires(&sketch, golf_core::part::BASE_TOLERANCE).expect("a polygon"),
    )
    .pop()
    .expect("one profile");
    golf_ops::sweep_framed(
        &profile,
        std::sync::Arc::new(frame),
        [golf_core::geometry::Umm(0.), golf_core::geometry::Umm(span)],
        &Default::default(),
    )
    .expect("a sweep")
    .0
}

fn volume_of(part: &Part) -> f64 {
    part.mass_properties()
        .expect("every face has a domain")
        .volume
}

#[test]
fn blades_swept_along_a_spline_standing_on_a_disc_fuse_with_it() {
    use golf_spaces::Point2;
    use golf_spaces::Point3;
    use golf_spaces::Vector3;
    // As an impeller's: a strip 3 high and 0.5 thick, its foot in the disc's top, a plane, and
    // inside its rim.
    let disc = golf_ops::cylinder(14., 1.5).expect("a disc").0;
    let p = Point2::new;
    let blade = swept_along_spline(
        &[
            Point3::new(4., 0., 1.5),
            Point3::new(7., -2.5, 1.5),
            Point3::new(10., -7., 1.5),
        ],
        [None, None],
        Vector3::Z,
        &[p(0., -0.25), p(3., -0.25), p(3., 0.25), p(0., 0.25)],
    );
    let turned = common::placed(
        &blade,
        &Isometry3::from_parts(
            Vector3::ZERO,
            golf_spaces::Rotation3::from_rotation_z(2. * PI / 3.),
        ),
    );
    let mut wheel = disc.fork().expect("independent variant").0;
    boolean(&mut wheel, &blade, BooleanOp::Fuse).expect("the blade fuses");
    boolean(&mut wheel, &turned, BooleanOp::Fuse).expect("the second blade fuses");
    // The disc's three faces, and each blade's but its foot; its foot's edges stay, round it.
    check(&wheel, volume_of(&disc) + 2. * volume_of(&blade), 13, 26);
    assert_eq!(kinds(&wheel), vec![ShellKind::Outer]);
}

#[test]
fn an_arm_swept_along_a_spline_fuses_through_a_ring_and_with_a_pad_flush_with_its_sides() {
    use golf_spaces::Point2;
    use golf_spaces::Point3;
    use golf_spaces::Vector3;
    // As a pocket clip's: a strip 0.6 by 2.4 bowed in the XZ plane, starting inside a ring's
    // wall and ending on a pin across it whose ends are flush with its sides.
    let mut ring = moved(golf_ops::cylinder(4.2, 6.).expect("a ring").0, 0., 0., 108.);
    let bore = moved(golf_ops::cylinder(3.6, 6.).expect("a bore").0, 0., 0., 108.);
    boolean(&mut ring, &bore, BooleanOp::Cut).expect("the bore cuts");
    let p = Point2::new;
    let arm = swept_along_spline(
        &[
            Point3::new(4.05, 0., 113.5),
            Point3::new(4.65, 0., 106.),
            Point3::new(5.4, 0., 95.),
            Point3::new(4.9, 0., 86.),
            Point3::new(4.85, 0., 81.),
        ],
        [Some(-Vector3::Z), Some(-Vector3::Z)],
        Vector3::X,
        &[p(-0.3, -1.2), p(0.3, -1.2), p(0.3, 1.2), p(-0.3, 1.2)],
    );
    let pad = common::placed(
        &golf_ops::cylinder(0.55, 2.4).expect("a pad").0,
        &Isometry3::from_parts(
            Vector3::new(4.55, 1.2, 81.),
            golf_spaces::Rotation3::from_rotation_x(PI / 2.),
        ),
    );
    for (a, b) in [(&ring, &arm), (&arm, &pad)] {
        let (fused, _) =
            edit_fork(a, |target| boolean(target, b, BooleanOp::Fuse)).expect("they fuse");
        let (common, _) = edit_fork(a, |target| boolean(target, b, BooleanOp::Common))
            .expect("they share a part");
        for part in [&fused, &common] {
            assert_eq!(part.validate(), Vec::<Issue>::new());
            let mesh =
                common::whole_mesh(part, &Tolerance::new(0.01, 0.3)).expect("the result meshes");
            assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
        }
        let (whole, parts) = (
            volume_of(&fused) + volume_of(&common),
            volume_of(a) + volume_of(b),
        );
        assert!(
            (whole - parts).abs() <= VOLUME * parts,
            "{whole} against {parts}"
        );
        assert_eq!(kinds(&fused), vec![ShellKind::Outer]);
    }
}

#[test]
fn a_blind_hole_chamfered_at_its_mouth_is_halved_through_its_axis() {
    // Chamfering the mouth rebuilds the hole's side with its period window starting half way round,
    // so the halving plane y = 0 meets it along a side of that window, where its circles cross it.
    let (r, depth, bevel) = (5.25, 8., 0.5);
    let plate = moved(centred_box(30., 30., 10.), 0., 0., 5.);
    let hole = moved(
        golf_ops::cylinder(r, depth + 1.)
            .expect("the cylinder is valid")
            .0,
        0.,
        0.,
        -1.,
    );
    let (holed, _) = edit_fork(&plate, |target| boolean(target, &hole, BooleanOp::Cut))
        .expect("the hole is cut");
    let mouth = holed
        .edges()
        .filter(|(_, e)| {
            let [a, b] = e.ends();
            a == b && holed.vertex(a).is_ok_and(|v| v.point_local().z == 0.)
        })
        .map(|(k, _)| k)
        .collect::<Vec<_>>();
    assert_eq!(mouth.len(), 1);
    let (bevelled, _) = edit_fork(&holed, |target| golf_ops::chamfer(target, &mouth, bevel))
        .expect("the mouth bevels");
    // The bevel's section, a right triangle, round its centroid (Pappus).
    let ring = 2. * PI * (r + bevel / 3.) * bevel * bevel / 2.;
    let volume = (9000. - PI * r * r * depth - ring) / 2.;
    let half = moved(centred_box(40., 20., 40.), 0., 10., 10.);
    for op in [BooleanOp::Common, BooleanOp::Cut] {
        let (kept, _) =
            edit_fork(&bevelled, |target| boolean(target, &half, op)).expect("the plate is halved");
        // Top, bottom, three sides and the cut; the hole's side, floor and bevel.
        check(&kept, volume, 9, 21);
    }
}

#[test]
fn a_torus_halved_through_its_axis_along_its_period_cut_keeps_either_half() {
    // The plane y = 0 meets the ring in two circles round its tube; the one at x = 3 is along the
    // torus's cut in `u`, and crosses its cut in `v`.
    let ring = golf_ops::torus(3., 1.).expect("the torus is valid").0;
    let half = moved(centred_box(12., 6., 6.), 0., 3., 0.);
    for op in [BooleanOp::Common, BooleanOp::Cut] {
        let (kept, _) =
            edit_fork(&ring, |target| boolean(target, &half, op)).expect("the ring is halved");
        // The half ring and the two discs across its tube, bounded by the two circles.
        check(&kept, 3. * PI * PI, 3, 2);
    }
}

#[test]
fn a_box_cut_from_a_rim_where_its_arc_runs_past_a_period_meets_the_arc() {
    // A tube 5 across outside and 4 inside, 3 high, with a slot 1 wide through its wall, which
    // leaves the top's outer arc running from one side of the slot round to the other, past a
    // whole period of its circle's parameter. A box beside the slot cuts the rim's corner.
    let tube = edit_fork(
        &golf_ops::cylinder(5., 3.).expect("the cylinder is valid").0,
        |target| {
            boolean(
                target,
                &golf_ops::cylinder(4., 3.).expect("the bore is valid").0,
                BooleanOp::Cut,
            )
        },
    )
    .expect("the bore is cut")
    .0;
    let slot = placed_box(2.5, 1., 5., [-6., -0.5, -1.]);
    let ring = edit_fork(&tube, |target| boolean(target, &slot, BooleanOp::Cut))
        .expect("the slot is cut")
        .0;
    let corner = placed_box(1., 0.3, 1., [-5.5, 0.6, 2.9]);
    let (cut, _) = edit_fork(&ring, |target| boolean(target, &corner, BooleanOp::Cut))
        .expect("the corner is cut");
    // What goes is, for y from 0.6 to 0.9, x from the outer circle to -4.5, 0.1 high.
    let outer = |y: f64| y / 2. * (25. - y * y).sqrt() + 12.5 * (y / 5.).asin();
    let gone = 0.1 * (outer(0.9) - outer(0.6) - 4.5 * 0.3);
    let volume = |b: &Part| b.mass_properties().expect("every face has a domain").volume;
    assert_eq!(cut.validate(), Vec::<Issue>::new());
    assert!(
        (volume(&ring) - volume(&cut) - gone).abs() <= VOLUME * volume(&ring),
        "{}",
        volume(&ring) - volume(&cut) - gone
    );
}

#[test]
fn a_box_cut_through_a_duct_s_hole_into_a_rod_it_runs_part_way_along_the_hole_s_edges() {
    // A rod of radius 24 along z about (19, 80), and a hollow duct fused on it whose back sticks
    // out of the rod above x = 19 + √176. The duct's hole is cut again, on into the rod: the hole's
    // sides at z = ±37 meet the rod along edges until the back leaves it, then cross the rod.
    let r: f64 = 24.;
    let passage = placed_box(11., 14., 74., [22.5, 52., -37.]);
    let duct = edit_fork(&placed_box(16., 7.5, 80., [20., 52.5, -40.]), |target| {
        boolean(target, &passage, BooleanOp::Cut)
    })
    .expect("the duct is cut")
    .0;
    let rod = moved(centred_cylinder(r, 176.), 19., 80., 0.);
    let fused = edit_fork(&rod, |target| boolean(target, &duct, BooleanOp::Fuse))
        .expect("the duct fuses")
        .0;
    let (cut, _) = edit_fork(&fused, |target| boolean(target, &passage, BooleanOp::Cut))
        .expect("the hole is cut on into the rod");
    // The area under the circle's upper half from t0 to t1 across, from its centre.
    let under = |t0: f64, t1: f64| {
        let f = |t: f64| t / 2. * (r * r - t * t).sqrt() + r * r / 2. * (t / r).asin();
        f(t1) - f(t0)
    };
    // The rod's part from the wall up to y = top, for x from x0 to x1, measured from the axis.
    let up_to = |top: f64, x0: f64, x1: f64| (top - 80.) * (x1 - x0) + under(x0 - 19., x1 - 19.);
    let back_leaves = 19. + 176f64.sqrt();
    let in_passage = up_to(66., 22.5, 33.5) * 74.;
    let in_duct = up_to(60., 20., back_leaves) * 80. - up_to(60., 22.5, back_leaves) * 74.;
    let duct_volume = 16. * 7.5 * 80. - 11. * 7.5 * 74.;
    let volume = PI * r * r * 176. + duct_volume - in_duct - in_passage;
    assert_eq!(cut.validate(), Vec::<Issue>::new());
    // The rod's three faces; the duct's four sides, its front and its back; the hole's four walls,
    // each one face with the pocket's in the rod but the wall at x = 33.5, which the gap between
    // the duct's back and the rod leaves in two; and the pocket's floor.
    assert_eq!((cut.faces().count(), cut.edges().count()), (15, 38));
    let found = cut
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    assert!(
        (found - volume).abs() <= VOLUME * volume,
        "the volume is {found}, not {volume}"
    );
}

/// A box from the origin to (2, 2, 2), and one from (1, 0, 0) to (3, 2, 2): they share the planes
/// y = 0, y = 2, z = 0 and z = 2.
fn offset_boxes() -> (Part, Part) {
    (
        placed_box(2., 2., 2., [0., 0., 0.]),
        placed_box(2., 2., 2., [1., 0., 0.]),
    )
}

#[test]
fn the_mapping_finds_what_two_offset_boxes_share() {
    let (a, b) = offset_boxes();
    let mut mapping = Mapping::new();
    mapping.fill(&a, &b).expect("the mapping fills");
    for (operand, part) in [(0, &a), (1, &b)] {
        let mut shared = part
            .faces()
            .map(|(f, _)| mapping.face(operand, f).expect("every face is looked at"))
            .map(|s| (s.len(), s.iter().all(|s| s.same_direction)))
            .collect::<Vec<_>>();
        shared.sort();
        assert_eq!(
            shared,
            [
                (0, true),
                (0, true),
                (1, true),
                (1, true),
                (1, true),
                (1, true)
            ]
        );
    }
    // The tool's four edges along x run along the target's for the length between x = 1 and 2;
    // its four edges at x = 1 lie on one nearby face's plane, those at x = 3 on none, and those
    // along x on two.
    let mut edges = b
        .edges()
        .map(|(e, _)| mapping.edge(1, e).expect("every edge is looked at"))
        .map(|m| {
            let along = m
                .along
                .iter()
                .map(|a| match *a {
                    EdgeAlong::Part { own, other, .. } => (own.1 - own.0, other.1 - other.0),
                    EdgeAlong::Whole { .. } => {
                        panic!("no edge of one box is a whole edge of the other")
                    }
                })
                .collect::<Vec<_>>();
            (along, m.on_faces.len())
        })
        .collect::<Vec<_>>();
    edges.sort_by(|x, y| x.1.cmp(&y.1).then(x.0.len().cmp(&y.0.len())));
    let lone = (Vec::new(), 1);
    let along_x = (vec![(1., 1.)], 2);
    assert_eq!(
        edges,
        [vec![(Vec::new(), 0); 4], vec![lone; 4], vec![along_x; 4]].concat(),
        "each edge's stretches along the other box's edges and number of nearby face planes"
    );
    // Each box's corners in the other box's x range are on its edges; the rest are new.
    for (operand, part) in [(0, &a), (1, &b)] {
        let on_edges = part
            .vertices()
            .filter(|&(v, _)| {
                matches!(mapping.vertex(operand, v), Some(VertexMatch::OnEdge { .. }))
            })
            .count();
        let new = part
            .vertices()
            .filter(|&(v, _)| mapping.vertex(operand, v) == Some(VertexMatch::New))
            .count();
        assert_eq!((on_edges, new), (4, 4));
    }
}

#[test]
fn a_mapping_filled_within_a_tolerance_finds_what_boxes_that_far_apart_share() {
    // The second of the offset boxes moved APART along y and z: no plane of one box is on a plane
    // of the other, but the four pairs of parallel planes are APART from each other.
    const APART: f64 = 1e-5;
    const WITHIN: f64 = 1e-4;
    let a = placed_box(2., 2., 2., [0., 0., 0.]);
    let b = placed_box(2., 2., 2., [1., APART, APART]);
    // For each operand, how many of its faces share a surface with one of the other's, and how
    // many of its vertices are on the other's edges and new.
    let found = |mapping: &Mapping| {
        [(0, &a), (1, &b)].map(|(operand, part)| {
            let shared = part
                .faces()
                .filter(|&(f, _)| {
                    !mapping
                        .face(operand, f)
                        .expect("every face is looked at")
                        .is_empty()
                })
                .count();
            let vertices = part
                .vertices()
                .map(|(v, _)| {
                    mapping
                        .vertex(operand, v)
                        .expect("every vertex is looked at")
                })
                .collect::<Vec<_>>();
            let on_edges = vertices
                .iter()
                .filter(|m| matches!(m, VertexMatch::OnEdge { .. }))
                .count();
            let new = vertices.iter().filter(|&&m| m == VertexMatch::New).count();
            (shared, on_edges, new)
        })
    };
    let mut plain = Mapping::new();
    plain.fill(&a, &b).expect("the mapping fills");
    assert_eq!(found(&plain), [(0, 0, 8); 2]);
    // Within WITHIN, the four pairs of planes are each one surface, and each box's corners in the
    // other's x range are on its edges.
    let mut within = Mapping::new();
    within
        .fill_within(&a, &b, WITHIN)
        .expect("the mapping fills");
    assert_eq!(found(&within), [(4, 4, 4); 2]);
}

#[test]
fn a_mapping_keeps_the_entries_it_is_given_and_fills_in_the_rest() {
    let (a, b) = offset_boxes();
    let mut found = Mapping::new();
    found.fill(&a, &b).expect("the mapping fills");
    let (top, shared) = b
        .faces()
        .find_map(|(f, _)| Some((f, found.face(1, f)?.first()?.face)))
        .expect("the tool has a face on a plane of the target's");
    // Given as on no surface of the target's, the face is not looked at again, so neither is the
    // target's face on its plane.
    let mut given = Mapping::new();
    given.set_face(1, top, Vec::new());
    given.fill(&a, &b).expect("the mapping fills");
    assert_eq!(given.face(1, top), Some(&[][..]));
    assert_eq!(given.face(0, shared), Some(&[][..]));
    assert!(b.faces().all(|(f, _)| given.face(1, f).is_some()));
}

#[test]
fn a_fuse_given_the_caps_two_boxes_share_is_the_box_a_plain_fuse_gives() {
    // Two unit boxes, one on the other: the lower's top is on the upper's bottom, facing the other
    // way, as a sweep's pieces meet.
    let lower = placed_box(1., 1., 1., [0., 0., 0.]);
    let upper = placed_box(1., 1., 1., [0., 0., 1.]);
    let at_height = |part: &Part, z: f64| {
        part.faces()
            .find(|(_, rec)| {
                let iso = &rec.surface_local().isometry;
                matches!(
                    rec.surface_local().geometry.as_ref(),
                    golf_core::geometry::Surface::Plane(_)
                ) && (iso.translation().z - z).abs() <= 1e-12
                    && (iso.rotation() * golf_spaces::Vector3::Z).z.abs() > 0.5
            })
            .expect("a face at that height")
            .0
    };
    let (top, bottom) = (at_height(&lower, 1.), at_height(&upper, 1.));
    let mut mapping = Mapping::new();
    let shared = |face| {
        vec![golf_ops::SharedFace {
            face,
            same_direction: false,
        }]
    };
    mapping.set_face(0, top, shared(bottom));
    mapping.set_face(1, bottom, shared(top));
    let (given, _) = edit_fork(&lower, |target| {
        golf_ops::boolean_with(target, &upper, BooleanOp::Fuse, mapping)
    })
    .expect("they fuse");
    let (plain, _) =
        edit_fork(&lower, |target| boolean(target, &upper, BooleanOp::Fuse)).expect("they fuse");
    check(&given, 2., 6, 12);
    check(&plain, 2., 6, 12);
}

/// A 40 × 40 × 2 plate about the z axis with a hole through it, 10 wide in x and from `y0` to `y1`.
fn plate_with_a_slot(y0: f64, y1: f64) -> Part {
    let plate = placed_box(40., 40., 2., [-20., -20., 0.]);
    let hole = placed_box(10., y1 - y0, 4., [-5., y0, -1.]);
    edit_fork(&plate, |target| boolean(target, &hole, BooleanOp::Cut))
        .expect("the hole cuts the plate")
        .0
}

#[test]
fn plates_whose_holes_share_an_end_and_part_of_their_sides_share_and_cut() {
    // The holes' sides are along each other from y = 0 to 10, and the long hole's sides run on
    // past the short one's corners, inside the short hole's plate.
    let long = plate_with_a_slot(-10., 10.);
    let short = plate_with_a_slot(0., 10.);
    let (common, _) = edit_fork(&long, |target| boolean(target, &short, BooleanOp::Common))
        .expect("the plates share");
    check(&common, 3200. - 400., 10, 24);
    let (left, _) = edit_fork(&short, |target| boolean(target, &long, BooleanOp::Cut))
        .expect("the long hole's plate cuts the short one's");
    check(&left, 200., 6, 12);
    let (nothing, _) = edit_fork(&long, |target| boolean(target, &short, BooleanOp::Cut))
        .expect("the short hole's plate cuts the long one's");
    assert_eq!((nothing.faces().count(), nothing.edges().count()), (0, 0));
    // A hole inside the other along its sides leaves a block at each end.
    let inner = plate_with_a_slot(-5., 5.);
    let (ends, _) = edit_fork(&inner, |target| boolean(target, &long, BooleanOp::Cut))
        .expect("the long hole's plate cuts the inner one's");
    check(&ends, 2. * 100., 12, 24);
}

/// A 40 × 40 pocket 2 deep in the top of an 80 × 80 × 10 block, its corners rounded to 10, its
/// sides drafted 24° out of the block below its top, and its floor's edges rounded to 0.381: the
/// rounding of each straight floor edge meets the drafted corner's cone where both are tangent to
/// the straight side.
fn block_with_a_drafted_pocket() -> Part {
    let (size, corner, depth, above) = (40., 10., 2., 0.5);
    let p = golf_spaces::Point2::new;
    let (h, r) = (size / 2., corner);
    let plane = Isometry3::translation(0., 0., -depth);
    let mut s = golf_sketch::Sketch::new(
        golf_sketch::SketchSurface::plane(plane).expect("finite sketch plane"),
    );
    s.segment(p(-h + r, -h), p(h - r, -h));
    s.arc(p(h - r, -h + r), p(h - r, -h), PI / 2.)
        .expect("the arc turns");
    s.segment(p(h, -h + r), p(h, h - r));
    s.arc(p(h - r, h - r), p(h, h - r), PI / 2.)
        .expect("the arc turns");
    s.segment(p(h - r, h), p(-h + r, h));
    s.arc(p(-h + r, h - r), p(-h + r, h), PI / 2.)
        .expect("the arc turns");
    s.segment(p(-h, h - r), p(-h, -h + r));
    s.arc(p(-h + r, -h + r), p(-h, -h + r), PI / 2.)
        .expect("the arc turns");
    let region = golf_sketch::regions(&golf_sketch::wires(&s, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    let (mut tool, _) =
        golf_ops::extrude(&region, &plane, depth + above).expect("the outline extrudes");
    let at = |part: &Part, v| part.vertex(v).expect("the vertex exists").point_local().z;
    // The sides: the faces with an edge that rises.
    let sides = tool
        .faces()
        .filter(|(_, rec)| {
            rec.loops().iter().flatten().any(|c| {
                let [a, b] = tool.edge(c.edge_key()).expect("the edge exists").ends();
                at(&tool, a) != at(&tool, b)
            })
        })
        .map(|(f, _)| f)
        .collect::<Vec<_>>();
    let neutral = golf_surfacing::Through {
        point: golf_spaces::Point3::new(0., 0., -depth),
        direction: golf_spaces::Vector3::Z,
    };
    golf_ops::draft(&mut tool, &sides, &neutral, 24_f64.to_radians()).expect("the sides draft");
    let floor = tool
        .edges()
        .filter(|(_, rec)| {
            rec.ends()
                .iter()
                .all(|&v| (at(&tool, v) + depth).abs() < 1e-9)
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    golf_ops::fillet(&mut tool, &floor, 0.381).expect("the floor's edges round");
    let block = placed_box(80., 80., 10., [-40., -40., -10.]);
    edit_fork(&block, |target| boolean(target, &tool, BooleanOp::Cut))
        .expect("the pocket cuts the block")
        .0
}

#[test]
fn a_block_with_a_drafted_rounded_pocket_shares_with_itself() {
    let mut common = block_with_a_drafted_pocket();
    let block = common.snapshot().expect("complete part snapshot");
    let volume = block
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    boolean(&mut common, &block, BooleanOp::Common).expect("the block shares with itself");
    check(
        &common,
        volume,
        block.faces().count(),
        block.edges().count(),
    );
}

#[test]
fn a_plate_with_a_split_hole_wall_and_a_box_over_the_hole_shares_into_itself() {
    // The hole's wall at x = 1 is two faces, split at y = 0. The box over the hole has one face
    // there, so the plate and the box meet along an edge with four faces on it.
    let hole = prism(
        &[[2., -1.], [1., -1.], [1., 0.], [1., 1.], [2., 1.]],
        Isometry3::IDENTITY,
        1.,
    );
    let mut part = placed_box(6., 6., 1., [-3., -3., 0.]);
    boolean(&mut part, &hole, BooleanOp::Cut).expect("the hole cuts the plate");
    let cap = placed_box(1., 2., 1., [1., -1., 1.]);
    boolean(&mut part, &cap, BooleanOp::Fuse).expect("the box fuses");
    let tool = part.snapshot().expect("complete part snapshot");
    boolean(&mut part, &tool, BooleanOp::Common).expect("the part shares into itself");
    assert_eq!(part.faces().count(), tool.faces().count());
}

/// A 16 high prism on the xy plane: an arc about `centre` from `from` to `to` degrees, `radius`
/// out, then straight lines to the point `tip` and back.
fn arc_prism(centre: [f64; 2], radius: f64, from: f64, to: f64, tip: [f64; 2]) -> Part {
    let p = golf_spaces::Point2::new;
    let at = |degrees: f64| {
        let a = degrees.to_radians();
        p(centre[0] + radius * a.cos(), centre[1] + radius * a.sin())
    };
    let plane = Isometry3::IDENTITY;
    let mut s = golf_sketch::Sketch::new(
        golf_sketch::SketchSurface::plane(plane).expect("finite sketch plane"),
    );
    s.arc(p(centre[0], centre[1]), at(from), (to - from).to_radians())
        .expect("the arc turns");
    s.segment(at(to), p(tip[0], tip[1]));
    s.segment(p(tip[0], tip[1]), at(from));
    let region = golf_sketch::regions(&golf_sketch::wires(&s, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude(&region, &plane, 16.61107)
        .expect("the outline extrudes")
        .0
}

#[test]
fn a_cylinder_and_a_prism_with_an_arc_a_little_off_its_side_cut() {
    // The arc's circle is 1e-4 from the cylinder's, so the two surfaces cross twice, and the arc
    // runs over the cylinder's seam.
    let cylinder = golf_ops::cylinder(17.0835, 16.61107).expect("valid").0;
    let prism = arc_prism(
        [8.924389e-5, 4.376737e-6],
        17.083417,
        -14.694284,
        24.502241,
        [49.11705, 0.],
    );
    let (fused, _) =
        edit_fork(&cylinder, |target| boolean(target, &prism, BooleanOp::Fuse)).expect("they fuse");
    let (added, _) = edit_fork(&fused, |target| boolean(target, &cylinder, BooleanOp::Cut))
        .expect("the cylinder cuts the fused part");
    let (nothing, _) = edit_fork(&cylinder, |target| boolean(target, &fused, BooleanOp::Cut))
        .expect("the fused part cuts the cylinder");
    assert_eq!((nothing.faces().count(), nothing.edges().count()), (0, 0));
    let (common, _) = edit_fork(&fused, |target| {
        boolean(target, &cylinder, BooleanOp::Common)
    })
    .expect("the fused part and the cylinder share");
    let prism_volume = prism.mass_properties().expect("domain").volume;
    check(&added, prism_volume, 5, 9);
    let volume = cylinder.mass_properties().expect("domain").volume;
    check(&common, volume, 3, 2);
}

#[test]
fn two_equal_cylinders_crossing_at_a_cap_fuse() {
    // The second cylinder's axis lies in the first's bottom cap, and the two have the same radius,
    // so their surfaces touch at two points of that cap's circle.
    const R: f64 = 17.51055;
    let first = golf_ops::cylinder(R, 50.).expect("valid").0;
    let second = common::placed(
        &golf_ops::cylinder(R, 50.).expect("valid").0,
        &Isometry3::rotation(golf_spaces::Vector3::X * core::f64::consts::FRAC_PI_2),
    );
    let (fused, _) =
        edit_fork(&first, |target| boolean(target, &second, BooleanOp::Fuse)).expect("they fuse");
    assert_eq!(fused.validate(), Vec::<Issue>::new());
    // They share a quarter of what whole crossed cylinders do, 16 r³ / 3.
    let volume = fused
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let expected = 2. * PI * R * R * 50. - 4. * R * R * R / 3.;
    assert!(
        (volume - expected).abs() <= VOLUME * expected,
        "the volume is {volume}, not {expected}"
    );
}

#[test]
fn equal_cylinders_at_right_angles_each_ending_on_the_other_s_axis_cut_share_and_fuse() {
    // An elbow of two drillings: one runs up y from its cap at y = 0, which holds the other's
    // axis, and the other along x from its cap at x = 0, which holds the first's. Their sides
    // touch at two points of each cap's circle, where the curve they cross along ends. Turned
    // each way, a circle's split there falls on the other side's period cut, or a hair off it.
    const R: f64 = 3.;
    let (up, along) = (24.59, 55.06);
    let shared = 4. * R * R * R / 3.;
    for x_turn in [FRAC_PI_2, -FRAC_PI_2] {
        for y_turn in [FRAC_PI_2, -FRAC_PI_2] {
            let a = common::placed(
                &centred_cylinder(R, up),
                &Isometry3::rotation(golf_spaces::Vector3::X * x_turn),
            );
            let a = moved(a, 0., up / 2., 0.);
            let b = common::placed(
                &centred_cylinder(R, along),
                &Isometry3::rotation(golf_spaces::Vector3::Y * y_turn),
            );
            let b = moved(b, along / 2., 0., 0.);
            for (p, q, own) in [(&a, &b, up), (&b, &a, along)] {
                for (op, volume) in [
                    (BooleanOp::Fuse, PI * R * R * (up + along) - shared),
                    (BooleanOp::Cut, PI * R * R * own - shared),
                    (BooleanOp::Common, shared),
                ] {
                    let (result, _) = edit_fork(p, |target| boolean(target, q, op))
                        .unwrap_or_else(|e| panic!("{op:?} turned {x_turn}, {y_turn}: {e}"));
                    assert_eq!(result.validate(), Vec::<Issue>::new());
                    let mass = result.mass_properties().expect("every face has a domain");
                    let got = mass.volume;
                    // At the cap the trimming curves touch. The cut and fuse must meet their
                    // analytic accuracy independently of the estimated trim uncertainty.
                    assert!(
                        (got - volume).abs() <= mass.volume_error,
                        "{mass:?} vs {volume}"
                    );
                    let near = match op {
                        BooleanOp::Common => 1e-7,
                        _ => VOLUME,
                    };
                    let tolerance = near * volume;
                    assert!(
                        (got - volume).abs() <= tolerance,
                        "{op:?} turned {x_turn}, {y_turn}: expected {volume}, got {got}"
                    );
                }
            }
        }
    }
}

/// The prism `distance` high on the plane `at`, over the region the sketch's curves bound.
fn prism_of(sketch: &golf_sketch::Sketch, at: &Isometry3, distance: f64) -> Part {
    let region = golf_sketch::regions(&golf_sketch::wires(sketch, 1e-9).expect("the curves join"))
        .pop()
        .expect("the curves bound a region");
    golf_ops::extrude(&region, at, distance)
        .expect("the region extrudes")
        .0
}

#[test]
fn a_box_between_two_parts_that_touch_along_a_line_joins_them() {
    // The small box stands on the plate's top edge, so the two touch along a line and keep an edge
    // each there; with the box between them, one edge is left there, used by the plate's side and
    // the small box's bottom.
    let plate = placed_box(10., 10., 1., [0., 0., 0.]);
    let small = placed_box(3., 2., 3., [3., -2., 1.]);
    let (touching, _) = edit_fork(&plate, |target| boolean(target, &small, BooleanOp::Fuse))
        .expect("the plate and the small box fuse");
    let between = placed_box(3., 5., 3., [3., 0., 1.]);
    let (fused, _) = edit_fork(&touching, |target| {
        boolean(target, &between, BooleanOp::Fuse)
    })
    .expect("the box joins them");
    check(&fused, 100. + 18. + 45., 12, 28);
}

#[test]
fn a_lens_between_two_parts_that_touch_along_a_line_joins_them() {
    // As above, with the plate's outline drawn so that its edge along the line is reached after
    // the outer lens's own edge there, which is on another curve.
    let p = golf_spaces::Point2::new;
    let mut outline = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    outline.segment(p(50., -30.), p(-50., -30.));
    outline.segment(p(-50., -30.), p(-50., 30.));
    outline.segment(p(50., 30.), p(-50., 30.));
    outline.segment(p(50., -30.), p(50., 30.));
    let plate = prism_of(&outline, &Isometry3::IDENTITY, 2.);
    let top = Isometry3::translation(0., 0., 2.);
    let lens = |bulge: f64| {
        let mut s = golf_sketch::Sketch::new(
            golf_sketch::SketchSurface::plane(top).expect("finite sketch plane"),
        );
        s.arc_through(p(36., -30.), p(33., bulge), p(30., -30.))
            .expect("the arc turns");
        s.segment(p(36., -30.), p(30., -30.));
        prism_of(&s, &top, 20.)
    };
    let (outside, inside) = (lens(-31.), lens(-20.));
    let (touching, _) = edit_fork(&plate, |target| boolean(target, &outside, BooleanOp::Fuse))
        .expect("the plate and the lens outside it fuse");
    let (fused, _) = edit_fork(&touching, |target| {
        boolean(target, &inside, BooleanOp::Fuse)
    })
    .expect("the lens on the plate joins them");
    let volume = [&plate, &outside, &inside]
        .iter()
        .map(|b| b.mass_properties().expect("every face has a domain").volume)
        .sum();
    check(&fused, volume, 10, 20);
}

#[test]
fn a_disc_fills_the_hollow_end_of_a_slot() {
    // The slot's end is the disc's half nearest the slot, and the point inside that end is on the
    // disc's seam.
    let p = golf_spaces::Point2::new;
    let below = Isometry3::translation(0., 0., -4.08163);
    let mut s = golf_sketch::Sketch::new(
        golf_sketch::SketchSurface::plane(below).expect("finite sketch plane"),
    );
    s.arc_through(p(-10., -2.), p(-8., 0.), p(-10., 2.))
        .expect("the arc turns");
    s.segment(p(-10., 2.), p(10., 2.));
    s.arc_through(p(10., -2.), p(8., 0.), p(10., 2.))
        .expect("the arc turns");
    s.segment(p(10., -2.), p(-10., -2.));
    let slot = prism_of(&s, &below, 4.08163);
    let mut s = golf_sketch::Sketch::new(
        golf_sketch::SketchSurface::plane(below).expect("finite sketch plane"),
    );
    s.circle(p(10., 0.), 2.);
    let disc = prism_of(&s, &below, 4.08163);
    let (fused, _) = edit_fork(&slot, |target| boolean(target, &disc, BooleanOp::Fuse))
        .expect("the disc and the slot fuse");
    check(&fused, 80. * 4.08163, 6, 12);
}

/// A cylinder of radius 50 and height 3.5 about the z axis, and on its top a crescent 12 high whose
/// outer arc lies on the cylinder's rim to 1e-5, as rounded coordinates in a file give: the arc is
/// of a circle a hair inside the cylinder's. The top face of the cylinder gets the crescent as a hole
/// that runs a hair inside its rim and touches it at one point.
#[test]
fn a_prism_whose_side_lies_on_a_cylinders_side_to_a_hair_fuses_with_it() {
    let p = golf_spaces::Point2::new;
    let (x, y) = (10.37791, 48.91112);
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch
        .arc_through(p(x, y), p(-50., 0.), p(x, -y))
        .expect("the arc has three points");
    sketch
        .arc_through(p(x, y), p(-31.98837, 0.), p(x, -y))
        .expect("the arc has three points");
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid"))
        .pop()
        .expect("the arcs bound a region");
    let plane = Isometry3::translation(0., 0., 3.5);
    let (crescent, _) = golf_ops::extrude(&region, &plane, 12.).expect("the crescent extrudes");
    let cylinder = golf_ops::cylinder(50., 3.5)
        .expect("the cylinder is valid")
        .0;
    let (fused, _) = edit_fork(&cylinder, |target| {
        boolean(target, &crescent, BooleanOp::Fuse)
    })
    .expect("the parts fuse");
    let volume = cylinder.mass_properties().expect("measures").volume
        + crescent.mass_properties().expect("measures").volume;
    check(&fused, volume, 6, 8);
}

/// A prism `height` along the normal of `plane`, whose outline is, in the plane's coordinates and
/// about the point `(centre, 0)`: the lines at `half` either side of it, and the arcs of the
/// circle of radius `radius` between them, each through the points where it meets the lines and
/// the circle's top or bottom. The lines' ends are rounded to five places, as a CAD file gives
/// them.
fn slab_of_a_cylinder(plane: Isometry3, centre: f64, radius: f64, half: f64, height: f64) -> Part {
    let p = golf_spaces::Point2::new;
    let (left, right) = (centre - half, centre + half);
    // The outline's corners, to five places: the true value is 38.490014.
    let y = 38.49002;
    let mut s = golf_sketch::Sketch::new(
        golf_sketch::SketchSurface::plane(plane).expect("finite sketch plane"),
    );
    s.segment(p(left, -y), p(left, y));
    s.arc_through(p(left, y), p(centre, radius), p(right, y))
        .expect("the arc is valid");
    s.segment(p(right, y), p(right, -y));
    s.arc_through(p(right, -y), p(centre, -radius), p(left, -y))
        .expect("the arc is valid");
    let region = golf_sketch::regions(&golf_sketch::wires(&s, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude(&region, &plane, height)
        .expect("the outline extrudes")
        .0
}

#[test]
fn a_cut_of_a_slab_whose_arcs_lie_within_microns_of_the_cylinder_it_cuts_removes_the_slab() {
    // The arcs, fitted through points rounded to five places, lie on cylinders a few microns
    // from this one: further than the Boolean's tolerance from it at the middle of each arc
    // and nearer at its ends. The slab's far end is the cylinder's end.
    let (radius, half, height, length) = (44.44444, 22.22222, 100., 55.55556);
    let upright = Isometry3::rotation(golf_spaces::Vector3::X * core::f64::consts::FRAC_PI_2);
    let mut circle = golf_sketch::Sketch::new(
        golf_sketch::SketchSurface::plane(upright).expect("finite sketch plane"),
    );
    circle.circle(golf_spaces::Point2::ZERO, radius);
    let disc = golf_sketch::regions(&golf_sketch::wires(&circle, 1e-9).expect("valid"))
        .pop()
        .expect("the circle bounds a region");
    let cylinder = golf_ops::extrude(&disc, &upright, height)
        .expect("the disc extrudes")
        .0;
    let plane = Isometry3::translation(-33.4, length - height, 0.) * upright;
    let slab = slab_of_a_cylinder(plane, 33.4, radius, half, length);
    let (cut, _) =
        edit_fork(&cylinder, |target| boolean(target, &slab, BooleanOp::Cut)).expect("it cuts");
    assert_eq!(cut.validate(), Vec::<Issue>::new());
    // The slab is the cylinder's part with |x| < half: two circular segments' worth of area,
    // r² asin(h / r) + h sqrt(r² - h²) on each side of the axis.
    let area = 2.
        * (radius * radius * (half / radius).asin()
            + half * (radius * radius - half * half).sqrt());
    let expected = PI * radius * radius * height - area * length;
    let volume = cut
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    assert!(
        (volume - expected).abs() <= 1e-6 * expected,
        "the volume is {volume}, not {expected}"
    );
}

/// A cylinder of radius 7.9375 standing 4 high on the origin, its side bounded by its two circles
/// and a seam edge along x = -7.9375, half way round from where its parameters start.
const SEAMED_CYLINDER: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,0.,4.));
#3=CARTESIAN_POINT('',(-7.9375,0.,0.));
#4=CARTESIAN_POINT('',(-7.9375,0.,4.));
#5=DIRECTION('',(0.,0.,1.));
#6=DIRECTION('',(1.,0.,0.));
#8=AXIS2_PLACEMENT_3D('',#1,#5,#6);
#9=AXIS2_PLACEMENT_3D('',#2,#5,#6);
#10=CYLINDRICAL_SURFACE('',#8,7.9375);
#11=PLANE('',#8);
#12=PLANE('',#9);
#13=CIRCLE('',#8,7.9375);
#14=CIRCLE('',#9,7.9375);
#15=VECTOR('',#5,1.);
#16=LINE('',#3,#15);
#20=VERTEX_POINT('',#3);
#21=VERTEX_POINT('',#4);
#30=EDGE_CURVE('',#20,#20,#13,.T.);
#31=EDGE_CURVE('',#21,#21,#14,.T.);
#32=EDGE_CURVE('',#20,#21,#16,.T.);
#40=ORIENTED_EDGE('',*,*,#30,.T.);
#41=ORIENTED_EDGE('',*,*,#32,.T.);
#42=ORIENTED_EDGE('',*,*,#31,.F.);
#43=ORIENTED_EDGE('',*,*,#32,.F.);
#44=ORIENTED_EDGE('',*,*,#30,.F.);
#45=ORIENTED_EDGE('',*,*,#31,.T.);
#50=EDGE_LOOP('',(#40,#41,#42,#43));
#51=FACE_OUTER_BOUND('',#50,.T.);
#52=ADVANCED_FACE('',(#51),#10,.T.);
#53=EDGE_LOOP('',(#44));
#54=FACE_OUTER_BOUND('',#53,.T.);
#55=ADVANCED_FACE('',(#54),#11,.F.);
#56=EDGE_LOOP('',(#45));
#57=FACE_OUTER_BOUND('',#56,.T.);
#58=ADVANCED_FACE('',(#57),#12,.T.);
#60=CLOSED_SHELL('',(#52,#55,#58));
#61=MANIFOLD_SOLID_BREP('',#60);
#62=AXIS2_PLACEMENT_3D('',#1,$,$);
#63=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#64=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#63))REPRESENTATION_CONTEXT('',''));
#65=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#62,#61),#64);
ENDSEC;
END-ISO-10303-21;";

/// The one part of a STEP file.
fn read_step(text: &str) -> Part {
    let read = golf_step_io::read(text.as_bytes(), &Default::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    entry.fork().expect("independent fixture").0
}

/// How many edges bound one face on both sides, as a seam does.
fn seams(part: &Part) -> usize {
    part.faces()
        .map(|(_, f)| {
            let edges = f
                .loops()
                .iter()
                .flatten()
                .map(|c| c.edge_key())
                .collect::<Vec<_>>();
            let twice = edges
                .iter()
                .filter(|e| edges.iter().filter(|x| x == e).count() == 2)
                .count();
            twice / 2
        })
        .sum()
}

#[test]
fn a_plane_across_a_cylinder_with_a_seam_half_way_round_cuts_it_in_a_circle() {
    let cylinder = read_step(SEAMED_CYLINDER);
    assert_eq!(seams(&cylinder), 1);
    // The plane z = 3 meets the side in a whole circle, cut at the seam half way round.
    let (cut, _) = edit_fork(&cylinder, |target| {
        boolean(
            target,
            &placed_box(20., 20., 2., [-10., -10., 3.]),
            BooleanOp::Cut,
        )
    })
    .expect("the top is cut off");
    // The result's side, like golf's own cylinders, has no seam.
    check(&cut, 3. * PI * 7.9375 * 7.9375, 3, 2);
}

#[test]
fn a_plane_along_a_cylinder_s_seam_and_axis_halves_it() {
    let cylinder = read_step(SEAMED_CYLINDER);
    // The plane y = 0 holds the axis and the seam at x = -7.9375.
    let half = placed_box(20., 10., 6., [-10., 0., -1.]);
    for op in [BooleanOp::Common, BooleanOp::Cut] {
        let (kept, _) = edit_fork(&cylinder, |target| boolean(target, &half, op))
            .unwrap_or_else(|e| panic!("{op:?} fails: {e:?}"));
        // The half side, two half discs and the cut; two half circles, two lines along the side
        // and two across the ends.
        check(&kept, 2. * PI * 7.9375 * 7.9375, 4, 6);
    }
}

/// A cylinder of radius 20 from z = -10 to 10, bored through at radius 9.55, with a groove of
/// radius 11 round the bore from z = -1.5 to 1.5. Each of its cylinders has a seam along y = 0 on
/// the side of positive x.
const GROOVED_BORE: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=DIRECTION('',(0.,0.,1.));
#2=DIRECTION('',(1.,0.,0.));
#3=VECTOR('',#1,1.);
#4=CARTESIAN_POINT('',(0.,0.,-10.));
#5=AXIS2_PLACEMENT_3D('',#4,#1,#2);
#6=CIRCLE('',#5,20.);
#7=CARTESIAN_POINT('',(20.,0.,-10.));
#8=VERTEX_POINT('',#7);
#9=EDGE_CURVE('',#8,#8,#6,.T.);
#10=CARTESIAN_POINT('',(0.,0.,10.));
#11=AXIS2_PLACEMENT_3D('',#10,#1,#2);
#12=CIRCLE('',#11,20.);
#13=CARTESIAN_POINT('',(20.,0.,10.));
#14=VERTEX_POINT('',#13);
#15=EDGE_CURVE('',#14,#14,#12,.T.);
#16=CIRCLE('',#5,9.55);
#17=CARTESIAN_POINT('',(9.55,0.,-10.));
#18=VERTEX_POINT('',#17);
#19=EDGE_CURVE('',#18,#18,#16,.T.);
#20=CARTESIAN_POINT('',(0.,0.,-1.5));
#21=AXIS2_PLACEMENT_3D('',#20,#1,#2);
#22=CIRCLE('',#21,9.55);
#23=CARTESIAN_POINT('',(9.55,0.,-1.5));
#24=VERTEX_POINT('',#23);
#25=EDGE_CURVE('',#24,#24,#22,.T.);
#26=CARTESIAN_POINT('',(0.,0.,1.5));
#27=AXIS2_PLACEMENT_3D('',#26,#1,#2);
#28=CIRCLE('',#27,9.55);
#29=CARTESIAN_POINT('',(9.55,0.,1.5));
#30=VERTEX_POINT('',#29);
#31=EDGE_CURVE('',#30,#30,#28,.T.);
#32=CIRCLE('',#11,9.55);
#33=CARTESIAN_POINT('',(9.55,0.,10.));
#34=VERTEX_POINT('',#33);
#35=EDGE_CURVE('',#34,#34,#32,.T.);
#36=CIRCLE('',#21,11.);
#37=CARTESIAN_POINT('',(11.,0.,-1.5));
#38=VERTEX_POINT('',#37);
#39=EDGE_CURVE('',#38,#38,#36,.T.);
#40=CIRCLE('',#27,11.);
#41=CARTESIAN_POINT('',(11.,0.,1.5));
#42=VERTEX_POINT('',#41);
#43=EDGE_CURVE('',#42,#42,#40,.T.);
#44=CARTESIAN_POINT('',(20.,0.,-10.));
#45=LINE('',#44,#3);
#46=EDGE_CURVE('',#8,#14,#45,.T.);
#47=CARTESIAN_POINT('',(9.55,0.,-10.));
#48=LINE('',#47,#3);
#49=EDGE_CURVE('',#18,#24,#48,.T.);
#50=CARTESIAN_POINT('',(9.55,0.,1.5));
#51=LINE('',#50,#3);
#52=EDGE_CURVE('',#30,#34,#51,.T.);
#53=CARTESIAN_POINT('',(11.,0.,-1.5));
#54=LINE('',#53,#3);
#55=EDGE_CURVE('',#38,#42,#54,.T.);
#56=CYLINDRICAL_SURFACE('',#5,20.);
#57=ORIENTED_EDGE('',*,*,#9,.T.);
#58=ORIENTED_EDGE('',*,*,#46,.T.);
#59=ORIENTED_EDGE('',*,*,#15,.F.);
#60=ORIENTED_EDGE('',*,*,#46,.F.);
#61=EDGE_LOOP('',(#57,#58,#59,#60));
#62=FACE_OUTER_BOUND('',#61,.T.);
#63=ADVANCED_FACE('',(#62),#56,.T.);
#64=CYLINDRICAL_SURFACE('',#5,9.55);
#65=ORIENTED_EDGE('',*,*,#49,.T.);
#66=ORIENTED_EDGE('',*,*,#25,.T.);
#67=ORIENTED_EDGE('',*,*,#49,.F.);
#68=ORIENTED_EDGE('',*,*,#19,.F.);
#69=EDGE_LOOP('',(#65,#66,#67,#68));
#70=FACE_OUTER_BOUND('',#69,.T.);
#71=ADVANCED_FACE('',(#70),#64,.F.);
#72=CYLINDRICAL_SURFACE('',#27,9.55);
#73=ORIENTED_EDGE('',*,*,#52,.T.);
#74=ORIENTED_EDGE('',*,*,#35,.T.);
#75=ORIENTED_EDGE('',*,*,#52,.F.);
#76=ORIENTED_EDGE('',*,*,#31,.F.);
#77=EDGE_LOOP('',(#73,#74,#75,#76));
#78=FACE_OUTER_BOUND('',#77,.T.);
#79=ADVANCED_FACE('',(#78),#72,.F.);
#80=CYLINDRICAL_SURFACE('',#21,11.);
#81=ORIENTED_EDGE('',*,*,#55,.T.);
#82=ORIENTED_EDGE('',*,*,#43,.T.);
#83=ORIENTED_EDGE('',*,*,#55,.F.);
#84=ORIENTED_EDGE('',*,*,#39,.F.);
#85=EDGE_LOOP('',(#81,#82,#83,#84));
#86=FACE_OUTER_BOUND('',#85,.T.);
#87=ADVANCED_FACE('',(#86),#80,.F.);
#88=PLANE('',#5);
#89=ORIENTED_EDGE('',*,*,#9,.F.);
#90=EDGE_LOOP('',(#89));
#91=ORIENTED_EDGE('',*,*,#19,.T.);
#92=EDGE_LOOP('',(#91));
#93=FACE_OUTER_BOUND('',#90,.T.);
#94=FACE_BOUND('',#92,.T.);
#95=ADVANCED_FACE('',(#93,#94),#88,.F.);
#96=PLANE('',#11);
#97=ORIENTED_EDGE('',*,*,#15,.T.);
#98=EDGE_LOOP('',(#97));
#99=ORIENTED_EDGE('',*,*,#35,.F.);
#100=EDGE_LOOP('',(#99));
#101=FACE_OUTER_BOUND('',#98,.T.);
#102=FACE_BOUND('',#100,.T.);
#103=ADVANCED_FACE('',(#101,#102),#96,.T.);
#104=PLANE('',#21);
#105=ORIENTED_EDGE('',*,*,#39,.T.);
#106=EDGE_LOOP('',(#105));
#107=ORIENTED_EDGE('',*,*,#25,.F.);
#108=EDGE_LOOP('',(#107));
#109=FACE_OUTER_BOUND('',#106,.T.);
#110=FACE_BOUND('',#108,.T.);
#111=ADVANCED_FACE('',(#109,#110),#104,.T.);
#112=PLANE('',#27);
#113=ORIENTED_EDGE('',*,*,#43,.F.);
#114=EDGE_LOOP('',(#113));
#115=ORIENTED_EDGE('',*,*,#31,.T.);
#116=EDGE_LOOP('',(#115));
#117=FACE_OUTER_BOUND('',#114,.T.);
#118=FACE_BOUND('',#116,.T.);
#119=ADVANCED_FACE('',(#117,#118),#112,.F.);
#120=CLOSED_SHELL('',(#63,#71,#79,#87,#95,#103,#111,#119));
#121=MANIFOLD_SOLID_BREP('',#120);
#122=CARTESIAN_POINT('',(0.,0.,0.));
#123=AXIS2_PLACEMENT_3D('',#122,$,$);
#124=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#125=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#124))REPRESENTATION_CONTEXT('',''));
#126=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#123,#121),#125);
ENDSEC;
END-ISO-10303-21;";

#[test]
fn a_ring_that_fills_a_seamed_groove_exactly_fuses_whichever_way_its_axis_points() {
    let bored = read_step(GROOVED_BORE);
    assert_eq!(seams(&bored), 4);
    let ring = edit_fork(&centred_cylinder(11., 3.), |target| {
        golf_ops::boolean(target, &centred_cylinder(9.55, 4.), BooleanOp::Cut)
    })
    .expect("the ring is cut")
    .0;
    for turn in [0., PI] {
        let ring = common::placed(
            &ring,
            &Isometry3::from_parts(
                golf_spaces::Vector3::ZERO,
                golf_spaces::Rotation3::from_rotation_x(turn),
            ),
        );
        let (filled, _) = edit_fork(&bored, |target| boolean(target, &ring, BooleanOp::Fuse))
            .unwrap_or_else(|e| panic!("the ring turned by {turn} does not fuse: {e:?}"));
        // The bored cylinder with no groove: its side, its ends and the bore in one face each; the
        // circles round its ends and the side's seam, which the fuse leaves as it was.
        check(&filled, PI * (400. - 9.55 * 9.55) * 20., 4, 5);
    }
}

#[test]
fn a_plane_through_a_cone_s_apex_and_axis_halves_it() {
    // A cone of radius 5 on the origin with its apex at z = 6; the planes y = 0 and x = 0 meet
    // its side in two lines crossing at the apex.
    let cone = golf_ops::cone(5., 0., 6.).expect("the cone is valid").0;
    for half in [
        placed_box(12., 6., 8., [-6., 0., -1.]),
        placed_box(6., 12., 8., [0., -6., -1.]),
    ] {
        for op in [BooleanOp::Common, BooleanOp::Cut] {
            let (kept, _) = edit_fork(&cone, |target| boolean(target, &half, op))
                .unwrap_or_else(|e| panic!("{op:?} fails: {e:?}"));
            // The half side, the half disc and the triangle of the cut; the half circle, the line
            // across the base and the two lines up to the apex.
            check(&kept, 25. * PI, 3, 4);
        }
    }
}

#[test]
fn a_plane_through_a_blind_hole_s_axis_halves_its_drill_point() {
    // A hole of radius 3 down to z = 0 in a 20 cube centred on the origin, its floor a cone down
    // to its apex at z = -3.
    let p = golf_spaces::Point2::new;
    let mut outline = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    outline.polygon(&[p(0., -3.), p(3., 0.), p(3., 11.), p(0., 11.)]);
    let region = golf_sketch::regions(&golf_sketch::wires(&outline, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    // Sketch x along the world's x, sketch y up the world's z.
    let upright = golf_core::geometry::isometry_from_axes(
        golf_spaces::Point3::ZERO,
        -golf_spaces::Vector3::Y,
        golf_spaces::Vector3::X,
    )
    .expect("the axes are square");
    let up = golf_ops::Axis {
        origin: golf_spaces::Point2::ZERO,
        direction: golf_spaces::Vector2::Y,
    };
    let drill = golf_ops::revolve(&region, &upright, up, core::f64::consts::TAU)
        .expect("the outline revolves")
        .0;
    let block = centred_box(20., 20., 20.);
    let (drilled, _) =
        edit_fork(&block, |target| boolean(target, &drill, BooleanOp::Cut)).expect("it is drilled");
    let half = placed_box(30., 15., 30., [-15., 0., -15.]);
    let (kept, _) = edit_fork(&drilled, |target| boolean(target, &half, BooleanOp::Common))
        .expect("the block is halved");
    // The block's five faces on that side and the cut, the half hole's side and its half point;
    // the cut's outline of nine edges, the block's eight others, and the hole's two half circles.
    // Not meshed: the mesh of a half cone with its apex at a corner of the face has collapsed
    // triangles there, as one revolved half way round has.
    assert_eq!(kept.validate(), Vec::<Issue>::new());
    let volume = (8000. - 90. * PI - 9. * PI) / 2.;
    let mass = kept.mass_properties().expect("every face has a domain");
    assert!(
        (mass.volume - volume).abs() <= VOLUME * volume,
        "the volume is {}, not {volume}",
        mass.volume
    );
    assert_eq!((kept.faces().count(), kept.edges().count()), (8, 19));
}

#[test]
fn a_plane_across_a_narrow_loose_face_cuts_it_from_edge_to_edge() {
    // A frustum 0.25 high, from radius 3 to 3.25, all of whose entities have a loose tolerance, so
    // that a plane that crosses its circles at an angle stays within their reach for a little way.
    const LOOSE: f64 = 1e-3;
    let mut frustum = golf_ops::cone(3., 3.25, 0.25)
        .expect("the frustum is valid")
        .0;
    let entities = frustum
        .faces()
        .map(|(k, _)| golf_core::part::Entity::Face(k))
        .chain(
            frustum
                .edges()
                .map(|(k, _)| golf_core::part::Entity::Edge(k)),
        )
        .chain(
            frustum
                .vertices()
                .map(|(k, _)| golf_core::part::Entity::Vertex(k)),
        )
        .collect::<Vec<_>>();
    {
        let mut operation = golf_core::part::Operation::new(frustum).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        for e in entities {
            raise(&mut edit, e, LOOSE, golf_core::part::Reason::Gap).expect("the entity exists");
        }
        edit.materialize()
            .expect("the batch preserves part structure");
        frustum = operation.commit().expect("the edit accepts").0;
    }
    let cut = |x: f64| {
        edit_fork(&frustum, |target| {
            boolean(
                target,
                &placed_box(10., 10., 1., [x, -5., -0.5]),
                BooleanOp::Cut,
            )
        })
        .expect("the frustum is cut")
        .0
    };
    // Through the axis: half the frustum.
    let (r1, r2, h) = (3., 3.25, 0.25);
    check(&cut(0.), PI * h * (r1 * r1 + r1 * r2 + r2 * r2) / 6., 4, 6);
    // Beside it, a sliver of it.
    let sliver = cut(-2.5);
    assert_eq!(sliver.validate(), Vec::<Issue>::new());
    assert_eq!((sliver.faces().count(), sliver.edges().count()), (4, 6));
}

#[test]
fn a_long_edge_crossing_a_cone_at_a_shallow_angle_far_along_it_cuts_a_sliver() {
    // The integral over z of the circular segments the cone, of radius 20 - z, cuts off past the
    // box's side y = 17.7. The side's bottom edge, 10,000 long, crosses the cone at about 10°
    // 9,995 along.
    const SLIVER: f64 = 0.157_085_278_372_907_96;
    let cone = golf_ops::cone(20., 10., 10.).expect("the cone is valid").0;
    let long = placed_box(10_000., 5., 6., [-9_995., 17.7, 2.]);
    let (common, _) = edit_fork(&cone, |target| boolean(target, &long, BooleanOp::Common))
        .expect("the parts meet");
    assert_eq!(common.validate(), Vec::<Issue>::new());
    assert_eq!((common.faces().count(), common.edges().count()), (3, 3));
    // A section traced within the tolerance moves the faces it bounds by no more than it.
    let mass = common.mass_properties().expect("every face has a domain");
    assert!(
        (mass.volume - SLIVER).abs() <= golf_core::part::BASE_TOLERANCE * mass.area,
        "the volume is {}, not {SLIVER}",
        mass.volume
    );
}

#[test]
fn a_box_flush_with_an_l_s_top_along_its_inner_corner_edge_and_past_it_shares_fuses_and_cuts() {
    // The box's top edge at y = 1, z = 1 runs along the L's inner corner edge from x = 1.8 to 1,
    // and on across the L's top face to x = 0.5.
    let l = prism(
        &[[0., 0.], [2., 0.], [2., 1.], [1., 1.], [1., 2.], [0., 2.]],
        Isometry3::IDENTITY,
        1.,
    );
    let flush = placed_box(1.3, 0.5, 0.5, [0.5, 1., 0.5]);
    for (op, volume, faces, edges) in [
        (BooleanOp::Common, 0.125, 6, 12),
        (BooleanOp::Fuse, 3.2, 11, 27),
        (BooleanOp::Cut, 2.875, 11, 27),
    ] {
        let (result, _) = edit_fork(&l, |target| boolean(target, &flush, op))
            .unwrap_or_else(|e| panic!("{op:?} fails: {e:?}"));
        check(&result, volume, faces, edges);
    }
}

#[test]
fn a_hook_round_a_pin_along_its_step_and_on_across_its_side_touches_it() {
    // A pin of radius 1, 2 long, cut down to 1 long over x > 0, so that its side's boundary there
    // is an arc at z = 1. A hook from z = 0 to 1 wraps it from -1.4 to π/2 + 0.6 round its axis,
    // its inner wall on the pin's side: the wall's top edge runs along the arc at z = 1 to x = 0,
    // and on across the side.
    use core::f64::consts::FRAC_PI_2;
    let (from, to) = (-1.4, FRAC_PI_2 + 0.6);
    let pin = golf_ops::cylinder(1., 2.).expect("the cylinder is valid").0;
    let notch = placed_box(2., 4., 2., [0., -2., 1.]);
    let (pin, _) = edit_fork(&pin, |target| boolean(target, &notch, BooleanOp::Cut))
        .expect("the notch is cut");
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    let at = |r: f64, a: f64| golf_spaces::Point2::new(r * a.cos(), r * a.sin());
    for r in [1., 2.] {
        sketch
            .arc(golf_spaces::Point2::ZERO, at(r, from), to - from)
            .expect("the arc turns less than a turn");
    }
    for a in [from, to] {
        sketch.segment(at(1., a), at(2., a));
    }
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    let hook = golf_ops::extrude(&region, &Isometry3::IDENTITY, 1.)
        .expect("the outline extrudes")
        .0;
    let pin_volume = 1.5 * PI;
    let hook_volume = 1.5 * (to - from);
    for (op, volume, faces, edges) in [
        (BooleanOp::Common, 0., 0, 0),
        (BooleanOp::Cut, pin_volume, 5, 7),
        (BooleanOp::Fuse, pin_volume + hook_volume, 8, 18),
    ] {
        let (result, _) = edit_fork(&pin, |target| boolean(target, &hook, op))
            .unwrap_or_else(|e| panic!("{op:?} fails: {e:?}"));
        check(&result, volume, faces, edges);
    }
}

#[test]
fn a_hole_cut_on_through_a_cylinder_that_crosses_it_leaves_the_parts_cutting_and_sharing() {
    // A plate with a hole, and a cylinder across the plate that runs into the hole and out above
    // and below the plate. Cutting the hole on through the cylinder leaves the loop where the two
    // cylinders meet along edges of each part: of the later part all round, and of the earlier
    // part where it is in the plate. The curve marched along the loop strays from it between its
    // points by more than the edges' reach, and is still along them, not a new section.
    let hole = centred_cylinder(16., 40.);
    let across = moved(
        common::placed(
            &centred_cylinder(12., 48.),
            &Isometry3::rotation(-golf_spaces::Vector3::Y * core::f64::consts::FRAC_PI_2),
        ),
        0.,
        25.,
        5.,
    );
    let plate = placed_box(60., 60., 10., [-30., -20., 0.]);
    let (holed, _) = edit_fork(&plate, |target| boolean(target, &hole, BooleanOp::Cut))
        .expect("the hole cuts the plate");
    let (before, _) = edit_fork(&holed, |target| boolean(target, &across, BooleanOp::Fuse))
        .expect("the cylinder fuses with the plate");
    let (after, _) = edit_fork(&before, |target| boolean(target, &hole, BooleanOp::Cut))
        .expect("the hole cuts the cylinder");
    let (added, _) = edit_fork(&after, |target| boolean(target, &before, BooleanOp::Cut))
        .expect("the earlier part cuts the later");
    let (removed, _) = edit_fork(&before, |target| boolean(target, &after, BooleanOp::Cut))
        .expect("the later part cuts the earlier");
    let (common, _) = edit_fork(&after, |target| boolean(target, &before, BooleanOp::Common))
        .expect("the parts share");
    assert_eq!((added.faces().count(), added.edges().count()), (0, 0));
    let volume = |b: &Part| b.mass_properties().expect("measures").volume;
    let cut = volume(&before) - volume(&after);
    assert!((volume(&removed) - cut).abs() <= VOLUME * volume(&before));
    assert!((volume(&common) - volume(&after)).abs() <= VOLUME * volume(&after));
}

/// A prism 20.5 high on the xy plane round the circle of radius 20.5 about the origin: its arc
/// runs through points at 200°, 270° and 340°, that far outside the circle by `off` in turn, and
/// its sides leave the arc's ends along the circle's tangents and meet below it.
fn prism_round_a_cylinder(off: [f64; 3]) -> Part {
    let r = 20.5;
    let p = golf_spaces::Point2::new;
    let on = |degrees: f64, r: f64| {
        let (s, c) = degrees.to_radians().sin_cos();
        p(r * c, r * s)
    };
    // The point `t` radii along the circle's tangent at `degrees`, anticlockwise where positive.
    let tangent = |degrees: f64, t: f64| {
        let (s, c) = degrees.to_radians().sin_cos();
        p(r * (c - t * s), r * (s + t * c))
    };
    let (start, end) = (on(200., r + off[0]), on(340., r + off[2]));
    let mut s = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    s.arc_through(start, on(270., r + off[1]), end)
        .expect("the arc is valid");
    let (a, b, bottom) = (tangent(200., 1.), tangent(340., -1.), p(0., -6. * r));
    s.segment(end, b);
    s.segment(b, bottom);
    s.segment(bottom, a);
    s.segment(a, start);
    let region = golf_sketch::regions(&golf_sketch::wires(&s, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, r)
        .expect("the outline extrudes")
        .0
}

#[test]
fn a_prism_whose_side_and_arc_leave_a_cylinder_along_its_tangent_microns_off_it_fuses_with_it() {
    // The arc, through points a few microns outside the cylinder, keeps clear of it, nearest at
    // its end at 340°, where the prism's edge is within the Boolean's reach of the cylinder. There
    // the prism's side and arc and the cylinder leave the edge too nearly alike to be told apart,
    // and the cylinder's side is kept whole across the edge, with no edge there, as the prism
    // only touches it.
    let cylinder = standing_cylinder(20.5, 20.5, [0., 0., 0.]);
    let prism = prism_round_a_cylinder([1e-5, 6.6e-6, 1.4e-6]);
    let (fused, _) =
        edit_fork(&cylinder, |target| boolean(target, &prism, BooleanOp::Fuse)).expect("they fuse");
    let volume = PI * 20.5 * 20.5 * 20.5 + volume_of(&prism);
    check_within(&fused, volume, 1.4e-6, 10, 17);
    assert_eq!(kinds(&fused), [ShellKind::Outer; 2]);
}

/// A prism 1 high on the xy plane between the arc from `(r, 0)` through the circle of radius `r`
/// about the origin at 15°, `off` outside it, to its point at 30°, and the circle's tangent at
/// `(r, 0)`, which the arc leaves along it.
fn wedge_on_a_cylinder(r: f64, off: f64) -> Part {
    let p = golf_spaces::Point2::new;
    let on = |degrees: f64, r: f64| {
        let (s, c) = degrees.to_radians().sin_cos();
        p(r * c, r * s)
    };
    let top = on(30., r);
    let mut s = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    s.arc_through(p(r, 0.), on(15., r + off), top)
        .expect("the arc is valid");
    s.segment(top, p(r, top.y));
    s.segment(p(r, top.y), p(r, 0.));
    let region = golf_sketch::regions(&golf_sketch::wires(&s, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 1.)
        .expect("the outline extrudes")
        .0
}

#[test]
fn a_wedge_on_a_cylinder_and_boxes_either_side_of_its_tangent_fuse_into_one_shell() {
    // The wedge's arc is a micron inside the cylinder at its middle, ten tolerances, so that the
    // wedge and the cylinder overlap there: the cylinder's side between the arc's ends is inside
    // the wedge and the arc inside the cylinder, and the parts fuse into one shell. The box below
    // leaves the line through (r, 0) along the cylinder's tangent plane.
    let r = 13.40052;
    let height = r * 0.5;
    let cylinder = standing_cylinder(r, 1., [0., 0., 0.]);
    let wedge = wedge_on_a_cylinder(r, -1e-6);
    let above = placed_box(r, height, 1., [r, 0., 0.]);
    let below = placed_box(r, height, 1., [r, -height, 0.]);
    let mut fused = cylinder.fork().expect("independent variant").0;
    for tool in [&wedge, &above, &below] {
        boolean(&mut fused, tool, BooleanOp::Fuse).expect("they fuse");
    }
    let volume = PI * r * r + volume_of(&wedge) + 2. * r * height;
    check_within(&fused, volume, 1e-6, 7, 15);
    assert_eq!(kinds(&fused), [ShellKind::Outer]);
}

#[test]
fn a_cylinder_filling_a_notch_whose_arc_crosses_its_circle_at_a_small_angle_fuses() {
    // The notch's arc is fitted through points rounded to five places, so it lies on a circle a
    // few microns from the cylinder's and crosses it at a small angle. The face's regions follow
    // which side of the circle the arc is on.
    let (cx, radius, side, thickness) = (0.123456, 3.27311, 10., 3.);
    let round = |x: f64| (x * 1e5).round() / 1e5;
    let p = golf_spaces::Point2::new;
    let on_circle = |degrees: f64| {
        let a = degrees.to_radians();
        p(round(cx + radius * a.cos()), round(side + radius * a.sin()))
    };
    let (start, middle, end) = (on_circle(180.), on_circle(250.), on_circle(360.));
    let mut s = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    s.segment(p(-side, -side), p(side, -side));
    s.segment(p(side, -side), p(side, side));
    s.segment(p(side, side), end);
    s.arc_through(end, middle, start).expect("the arc is valid");
    s.segment(start, p(-side, side));
    s.segment(p(-side, side), p(-side, -side));
    let region = golf_sketch::regions(&golf_sketch::wires(&s, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    let plate = golf_ops::extrude(&region, &Isometry3::IDENTITY, thickness)
        .expect("the outline extrudes")
        .0;
    let mut circle = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    circle.circle(p(cx, side), radius);
    let disc = golf_sketch::regions(&golf_sketch::wires(&circle, 1e-9).expect("valid"))
        .pop()
        .expect("the circle bounds a region");
    let cylinder = golf_ops::extrude(&disc, &Isometry3::IDENTITY, thickness)
        .expect("the disc extrudes")
        .0;
    let (fused, _) =
        edit_fork(&plate, |target| boolean(target, &cylinder, BooleanOp::Fuse)).expect("it fuses");
    assert_eq!(fused.validate(), Vec::<Issue>::new());
    let volume = fused
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    // The plate, and the half of the cylinder above its top side.
    let expected = 20. * 20. * thickness + 0.5 * PI * radius * radius * thickness;
    assert!(
        (volume - expected).abs() <= 1e-4 * expected,
        "the volume is {volume}, not {expected}"
    );
}

#[test]
fn a_disc_fuses_with_two_cylinders_touching_along_a_line_in_its_plane() {
    // The cylinders' axes are in the plane z = 0 and they touch along the line x = 0, z = 0, so
    // the disc's top face is cut along two sections on that line, one for each cylinder. The
    // region between them has no width.
    let along_y = |x: f64| {
        common::placed(
            &common::placed(
                &centred_cylinder(3., 20.),
                &Isometry3::rotation(golf_spaces::Vector3::X * core::f64::consts::FRAC_PI_2),
            ),
            &Isometry3::translation(x, 0., 0.),
        )
    };
    let (pair, _) = edit_fork(&along_y(-3.), |target| {
        boolean(target, &along_y(3.), BooleanOp::Fuse)
    })
    .expect("the cylinders fuse");
    let disc = moved(golf_ops::cylinder(15., 2.).expect("valid").0, 0., 0., -2.);
    let (fused, _) =
        edit_fork(&pair, |target| boolean(target, &disc, BooleanOp::Fuse)).expect("it fuses");
    assert_eq!(fused.validate(), Vec::<Issue>::new());
    let volume = fused
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    // The two cylinders and the disc, less the two segments of cylinders inside the disc.
    let shared = 2. * 20. * (2. * 5f64.sqrt() + 9. * (2f64 / 3.).asin());
    let expected = 2. * PI * 9. * 20. + PI * 225. * 2. - shared;
    assert!(
        (volume - expected).abs() <= 1e-6 * expected,
        "the volume is {volume}, not {expected}"
    );
}

/// A slab 6 high on the xy plane with a round left end, and a flat piece 3 high below it whose top
/// face lies in the slab's bottom face. The piece's edge along the slab's side ends 1e-5 from the
/// slab's corner, and its other corner is 2e-6 off the slab's round end, so that the fused part
/// has a vertex there whose tolerance is more than 10% of its face's shortest edge.
fn slab_with_a_piece_below() -> (Part, Part) {
    let p = golf_spaces::Point2::new;
    let (x, y) = (-39.93289, 20.13423);
    let mut s = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    s.segment(p(x, y), p(30., y));
    s.segment(p(30., y), p(30., -y));
    s.segment(p(30., -y), p(x, -y));
    s.arc_through(p(x, -y), p(-60.06711, 0.), p(x, y))
        .expect("the arc is valid");
    let slab = prism_of(&s, &Isometry3::IDENTITY, 6.);
    let piece = prism(
        &[
            [-54.94005, 13.42282],
            [-20.62186, 13.42282],
            [-20.62186, y],
            [-39.93288, y],
        ],
        Isometry3::IDENTITY,
        3.,
    );
    (slab, moved(piece, 0., 0., -3.))
}

#[test]
fn a_vertex_merged_in_a_fuse_keeps_its_reach_in_the_next_cut() {
    let (slab, piece) = slab_with_a_piece_below();
    let (fused, _) = edit_fork(&slab, |target| boolean(target, &piece, BooleanOp::Fuse))
        .expect("the piece fuses with the slab");
    // The piece's corner is merged with the points where its edges meet the slab's round end; a
    // cut finds the same points again and merges them into the same vertex.
    let (cut, _) = edit_fork(&fused, |target| boolean(target, &slab, BooleanOp::Cut))
        .expect("the slab cuts from the fused part");
    assert!((volume_of(&cut) - volume_of(&piece)).abs() <= VOLUME * volume_of(&piece));
    let (common, _) = edit_fork(&fused, |target| boolean(target, &slab, BooleanOp::Common))
        .expect("the slab and the fused part share the slab");
    let common = common
        .mass_properties()
        .expect("the merged faces have domains");
    let slab = slab.mass_properties().expect("the slab faces have domains");
    // Moving the merged corner leaves a mismatch between the trimmed faces.
    let off = (common.volume - slab.volume).abs();
    assert!(off <= common.volume_error + slab.volume_error);
    // Required accuracy of this merged-corner fixture, in cubic millimetres.
    assert!(off <= 6e-4);
}

/// A prism whose side at y = 0 is two faces, on two planes that are one, with a box on top: the
/// two faces and the box's face on that plane are one face.
#[test]
fn faces_on_one_plane_with_their_own_surfaces_are_merged() {
    let outline = [[0., 0.], [4., 0.], [10., 0.], [10., 10.], [0., 10.]];
    let split = prism(&outline, Isometry3::IDENTITY, 10.);
    assert_eq!(split.faces().count(), 7);
    let top = placed_box(10., 10., 10., [0., 0., 10.]);
    let (fused, _) =
        edit_fork(&split, |target| boolean(target, &top, BooleanOp::Fuse)).expect("they fuse");
    check(&fused, 2000., 6, 12);
}

/// A cylinder whose side is two half cylinders, on two cylinders that are one, with a cylinder on
/// top: the side is one face with no edge along it.
#[test]
fn faces_on_one_cylinder_with_their_own_surfaces_are_merged() {
    let p = golf_spaces::Point2::new;
    let mut outline = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    outline
        .arc(p(0., 0.), p(1., 0.), PI)
        .expect("the arc is valid");
    outline
        .arc(p(0., 0.), p(-1., 0.), PI)
        .expect("the arc is valid");
    let wires = golf_sketch::wires(&outline, 1e-9).expect("the arcs are valid");
    let region = golf_sketch::regions(&wires)
        .pop()
        .expect("the arcs bound a region");
    let (halves, _) = golf_ops::extrude_as_drawn(&region, &Isometry3::IDENTITY, 2.)
        .expect("the outline extrudes");
    assert_eq!(halves.faces().count(), 4);
    let top = standing_cylinder(1., 2., [0., 0., 1.]);
    let (fused, _) =
        edit_fork(&halves, |target| boolean(target, &top, BooleanOp::Fuse)).expect("they fuse");
    check(&fused, 3. * PI, 3, 2);
}

/// [`check`] on the result of `op` on `target` and `tool`, with its shells' kinds.
fn check_op(
    target: &Part,
    tool: &Part,
    op: BooleanOp,
    (volume, faces, edges): (f64, usize, usize),
    shells: &[ShellKind],
) {
    let (result, _) = edit_fork(target, |target| boolean(target, tool, op))
        .unwrap_or_else(|e| panic!("{op:?} fails: {e:?}"));
    check(&result, volume, faces, edges);
    assert_eq!(kinds(&result), shells, "{op:?}");
}

#[test]
fn a_box_less_the_cylinder_inscribed_in_it_is_four_solids_touching_along_lines() {
    // The cylinder runs along x and touches four of the box's sides along lines, one of them along
    // its own period cut unless it is turned about its axis first. The box less it is four
    // corners, each of five faces, which touch their neighbours along those lines.
    let cube = centred_box(2., 2., 2.);
    let across = Isometry3::rotation(golf_spaces::Vector3::Y * core::f64::consts::FRAC_PI_2);
    for turn in [0., 0.3] {
        let inscribed = common::placed(
            &common::placed(
                &centred_cylinder(1., 2.),
                &Isometry3::rotation(golf_spaces::Vector3::Z * turn),
            ),
            &across,
        );
        let corners = 8. - 2. * PI;
        check_op(
            &cube,
            &inscribed,
            BooleanOp::Cut,
            (corners, 20, 36),
            &[ShellKind::Outer; 4],
        );
        check_op(
            &cube,
            &inscribed,
            BooleanOp::Common,
            (2. * PI, 3, 2),
            &[ShellKind::Outer],
        );
        check_op(
            &inscribed,
            &cube,
            BooleanOp::Common,
            (2. * PI, 3, 2),
            &[ShellKind::Outer],
        );
        check_op(
            &cube,
            &inscribed,
            BooleanOp::Fuse,
            (8., 6, 12),
            &[ShellKind::Outer],
        );
    }
}

#[test]
fn cylinders_at_right_angles_whose_caps_touch_each_other_s_side_share_cut_and_fuse() {
    // Each cylinder's caps touch the other's side along a line, which ends where the curves the
    // sides cross along pass it; one of those curves only touches a cap's rim there.
    let along_z = centred_cylinder(1., 2.);
    let shared = 16. / 3.;
    for turn in [core::f64::consts::FRAC_PI_2, -core::f64::consts::FRAC_PI_2] {
        let along_y = common::placed(
            &centred_cylinder(1., 2.),
            &Isometry3::rotation(golf_spaces::Vector3::X * turn),
        );
        for (a, b) in [(&along_y, &along_z), (&along_z, &along_y)] {
            check_op(a, b, BooleanOp::Common, (shared, 4, 4), &[ShellKind::Outer]);
            let left = 2. * PI - shared;
            check_op(a, b, BooleanOp::Cut, (left, 12, 16), &[ShellKind::Outer; 4]);
            let both = 4. * PI - shared;
            check_op(a, b, BooleanOp::Fuse, (both, 12, 16), &[ShellKind::Outer]);
        }
    }
}

#[test]
fn a_hole_touching_a_boss_inside_along_a_line_cuts_shares_and_fuses() {
    // The hole, of radius 0.8 about (1.2, 0), touches the boss of radius 2 at (2, 0), and runs past
    // both of its caps.
    let boss = standing_cylinder(2., 2., [0., 0., 0.]);
    let hole = standing_cylinder(0.8, 4., [1.2, 0., -1.]);
    let inside = PI * 0.64 * 2.;
    let one = [ShellKind::Outer];
    check_op(&boss, &hole, BooleanOp::Cut, (8. * PI - inside, 4, 4), &one);
    check_op(&boss, &hole, BooleanOp::Common, (inside, 3, 2), &one);
    check_op(
        &boss,
        &hole,
        BooleanOp::Fuse,
        (8. * PI + inside, 7, 6),
        &one,
    );
}

#[test]
fn a_part_of_two_cylinders_touching_along_a_line_less_one_with_half_of_the_other_leaves_its_lower_half()
 {
    // Both parts are the large cylinder with the small one beside it, touching along x = 2, y = 0;
    // the second has only the small one's upper half, whose lower cap crosses the line where the
    // first's small cylinder touches the large one.
    let large = standing_cylinder(2., 2., [0., 0., 0.]);
    let beside = |z: f64, height: f64| {
        let small = standing_cylinder(1., height, [3., 0., z]);
        edit_fork(&large, |target| boolean(target, &small, BooleanOp::Fuse))
            .expect("the cylinders fuse")
            .0
    };
    let (whole, upper) = (beside(0., 2.), beside(1., 1.));
    check_op(
        &whole,
        &upper,
        BooleanOp::Cut,
        (PI, 3, 2),
        &[ShellKind::Outer],
    );
    let both = [ShellKind::Outer; 2];
    check_op(
        &whole,
        &upper,
        BooleanOp::Common,
        (8. * PI + PI, 6, 4),
        &both,
    );
}

#[test]
fn a_cylinder_touching_a_box_side_a_hair_from_its_edge_leaves_the_side_whole() {
    // The cylinder touches the side y = 0 along x = 2 - 5e-6: further from the side's edge at
    // x = 2 than the edge's reach, but the surfaces part by far less than the reach there.
    let block = placed_box(2., 2., 2., [0., 0., 0.]);
    let cylinder = standing_cylinder(1., 2., [2. - 5e-6, -1., 0.]);
    let apart = [ShellKind::Outer; 2];
    check_op(
        &block,
        &cylinder,
        BooleanOp::Fuse,
        (8. + 2. * PI, 9, 14),
        &apart,
    );
    check_op(
        &cylinder,
        &block,
        BooleanOp::Fuse,
        (8. + 2. * PI, 9, 14),
        &apart,
    );
    check_op(
        &block,
        &cylinder,
        BooleanOp::Cut,
        (8., 6, 12),
        &[ShellKind::Outer],
    );
}

/// A box 66.66667 wide and high and 33.33333 deep, and a half-cylinder through it: the arc from
/// `(0, 33.33333)` over `(33.33333, 66.66667)` to `(66.66667, 33.33333)`, whose circle is tangent
/// to the box's side at `x = 0` at the arc's start (microns off), closed by sides down to
/// `y = 16.66667`.
fn box_and_half_cylinder_tangent_to_its_side() -> (Part, Part) {
    let p = golf_spaces::Point2::new;
    let (c, w) = (33.33333, 66.66667);
    let mut s = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    s.arc_through(p(0., c), p(c, w), p(w, c))
        .expect("the arc is valid");
    s.segment(p(w, c), p(w, 16.66667));
    s.segment(p(w, 16.66667), p(0., 16.66667));
    s.segment(p(0., 16.66667), p(0., c));
    let tool = prism_of(&s, &Isometry3::IDENTITY, c);
    (placed_box(w, w, c, [0., 0., 0.]), tool)
}

#[test]
fn a_half_cylinder_whose_circle_is_tangent_to_a_side_of_a_box_in_it_is_common_with_it() {
    // The tool's arc starts on the box's side and leaves it along the tangent, microns off, and
    // its end cap lies in the box's top face.
    let (cuboid, tool) = box_and_half_cylinder_tangent_to_its_side();
    let (common, _) = edit_fork(&cuboid, |target| boolean(target, &tool, BooleanOp::Common))
        .expect("the box and the half-cylinder meet");
    assert_eq!(common.validate(), Vec::<Issue>::new());
    let want = volume_of(&tool);
    assert!((volume_of(&common) - want).abs() <= 1e-6 * want);
    assert_eq!(common.faces().count(), 6);
}

/// A ring about the y axis, `r0` to `r1` out and `2 h` thick across the xz plane, and two fins:
/// the half of the same ring below the xz plane, `2 h` thick across the xy plane, and the same
/// turned a quarter about the y axis, `2 h` thick across the yz plane. The fins' ends lie in the
/// ring's middle plane, where the circles the fins and the ring make on their cylinders cross.
fn ring_and_fins(r0: f64, r1: f64, h: f64) -> (Part, Part, Part) {
    use golf_spaces::Vector3;
    let p = golf_spaces::Point2::new;
    // The plane with the given x and normal, `h` behind the origin along the normal.
    let plane = |x: Vector3, z: Vector3| {
        let axes = golf_spaces::Matrix3::from_cols(x, z.cross(x), z);
        Isometry3::from_parts(z * -h, golf_spaces::Rotation3::from_mat3(&axes))
    };
    let mut s = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    s.circle(p(0., 0.), r1);
    s.circle(p(0., 0.), r0);
    let region = golf_sketch::regions(&golf_sketch::wires(&s, 1e-9).expect("valid"))
        .into_iter()
        .find(|r| !r.holes.is_empty())
        .expect("the circles bound a ring");
    let at = plane(Vector3::X, -Vector3::Y);
    let ring = golf_ops::extrude(&region, &at, 2. * h)
        .expect("the ring extrudes")
        .0;
    let half = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    let mut half_ring = half;
    half_ring
        .arc(p(0., 0.), p(-r0, 0.), PI)
        .expect("the arc turns");
    half_ring.segment(p(r0, 0.), p(r1, 0.));
    half_ring
        .arc(p(0., 0.), p(r1, 0.), -PI)
        .expect("the arc turns");
    half_ring.segment(p(-r1, 0.), p(-r0, 0.));
    let fin = prism_of(&half_ring, &plane(Vector3::X, Vector3::Z), 2. * h);
    let turned = prism_of(&half_ring, &plane(Vector3::Z, -Vector3::X), 2. * h);
    (ring, fin, turned)
}

/// `after` less `before`, and their common part, with `after` the fuse of `before` and `tool`:
/// the volumes must add up, and `before` less `after` is nothing.
fn check_fuse_cut_and_share(before: &Part, tool: &Part) {
    let volume_of = |b: &Part| b.mass_properties().expect("domain").volume;
    let (after, _) =
        edit_fork(before, |target| boolean(target, tool, BooleanOp::Fuse)).expect("they fuse");
    let (added, _) = edit_fork(&after, |target| boolean(target, before, BooleanOp::Cut))
        .expect("the part before cuts the part after");
    let (common, _) = edit_fork(&after, |target| boolean(target, before, BooleanOp::Common))
        .expect("the parts share");
    let (nothing, _) = edit_fork(before, |target| boolean(target, &after, BooleanOp::Cut))
        .expect("the part after cuts the part before");
    assert_eq!((nothing.faces().count(), nothing.edges().count()), (0, 0));
    let (v_before, v_after) = (volume_of(before), volume_of(&after));
    assert_eq!(added.validate(), Vec::<Issue>::new());
    assert_eq!(common.validate(), Vec::<Issue>::new());
    assert!((volume_of(&added) - (v_after - v_before)).abs() <= 1e-9 * v_after);
    assert!((volume_of(&common) - v_before).abs() <= 1e-9 * v_after);
}

#[test]
fn a_half_ring_fin_crossing_a_ring_it_ends_in_fuses_cuts_and_shares() {
    let (ring, fin, _) = ring_and_fins(4., 5., 0.5);
    check_fuse_cut_and_share(&ring, &fin);
}

#[test]
fn a_second_fin_ending_where_the_first_does_fuses_cuts_and_shares() {
    let (ring, fin, turned) = ring_and_fins(4., 5., 0.5);
    let (before, _) =
        edit_fork(&ring, |target| boolean(target, &turned, BooleanOp::Fuse)).expect("they fuse");
    check_fuse_cut_and_share(&before, &fin);
}

/// The prism of height 25 between the line `y = 60.58232` from `x` to `x = ±1.35305`, the line down
/// from `x` to `y = 10.58232`, and the arc through the middle point of a circle of radius 50 about
/// `(-1.35305, 10.58232)`, as a sketch with its numbers rounded to five places makes it. The arc
/// touches the line `y = 60.58232` at its end `(-1.35305, 60.58232)`.
fn corner_outside_a_circle(x: f64, middle: [f64; 2]) -> Part {
    let p = golf_spaces::Point2::new;
    let top = p(-1.35305, 60.58232);
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch
        .arc_through(top, p(middle[0], middle[1]), p(x, 10.58232))
        .expect("an arc");
    sketch.segment(p(x, 60.58232), top);
    sketch.segment(p(x, 60.58232), p(x, 10.58232));
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 25.)
        .expect("the outline extrudes")
        .0
}

#[test]
fn a_part_of_two_corners_and_a_ring_with_a_cylinder_touching_a_plane_along_a_line_meets_a_copy() {
    // The corners' arcs and the ring's outer cylinder, 0.25 lower, are one cylinder, which touches
    // the plane y = 60.58232 along the line both corners end on. Three solids meet along that line
    // below the ring's top, and six faces use it there; their order round it is from angles and
    // steps into each face that are equal within the edge's tolerance.
    let fuse = |part: &Part, tool: &Part| {
        edit_fork(part, |target| boolean(target, tool, BooleanOp::Fuse))
            .expect("they fuse")
            .0
    };
    let (ring, _) = edit_fork(
        &standing_cylinder(50., 24.75, [-1.35305, 10.58232, 0.]),
        |target| {
            boolean(
                target,
                &standing_cylinder(31.25, 30., [-1.35305, 10.58232, -1.]),
                BooleanOp::Cut,
            )
        },
    )
    .expect("the ring cuts");
    let corners = fuse(
        &corner_outside_a_circle(-51.35305, [-36.70839, 45.93766]),
        &corner_outside_a_circle(48.64695, [34.00229, 45.93766]),
    );
    let mut common = fuse(&corners, &ring);
    let part = common.snapshot().expect("complete part snapshot");
    boolean(&mut common, &part, BooleanOp::Common)
        .unwrap_or_else(|e| panic!("the common with a copy fails: {e:?}"));
    assert_eq!(common.validate(), Vec::<Issue>::new());
    assert!((volume_of(&common) - volume_of(&part)).abs() <= 1e-9 * volume_of(&part));
}

#[test]
fn a_taller_prism_sharing_two_bent_sides_with_a_prism_fuses_cuts_and_shares() {
    // The tool's sides over (0, 2) to (-2, 1) and (-2, 1) to (-4, 1) are the target's sides, with
    // the tool three high and the target one.
    let before = prism(
        &[[0., 2.], [-2., 1.], [-4., 1.], [-4., 0.], [0., 0.]],
        Isometry3::IDENTITY,
        1.,
    );
    let tool = prism(
        &[[0., 2.], [-2., 1.], [-4., 1.], [-5., 3.]],
        Isometry3::IDENTITY,
        3.,
    );
    check_fuse_cut_and_share(&before, &tool);
}

/// A plate 10 high whose end is a half round notch of radius `r` about the z axis, from `(0, r)`
/// round through `(r, 0)` to `(0, -r)`, with its sides tangent to the notch and running to
/// `x = 40`.
fn notched_plate(r: f64) -> Part {
    let p = golf_spaces::Point2::new;
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch
        .arc_through(p(0., r), p(r, 0.), p(0., -r))
        .expect("an arc");
    sketch.segment(p(0., -r), p(40., -r));
    sketch.segment(p(40., -r), p(40., r));
    sketch.segment(p(40., r), p(0., r));
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 10.)
        .expect("the outline extrudes")
        .0
}

#[test]
fn a_taller_cylinder_a_few_microns_wider_than_a_plate_s_notch_fuses_cuts_and_shares() {
    // The cylinder overlaps the plate in a crescent a few microns thick. Its circle crosses each
    // side of the plate, at a shallow angle, a hundredth of a millimetre from the notch: there
    // the cylinder's section with the plate's top leaves the crescent.
    let r: f64 = 15.;
    for dr in [5e-6, 5e-5] {
        let big = r + dr;
        // Where the cylinder's circle crosses the plate's sides, and the overlap's area: the half
        // annulus less what of it lies past the sides, a segment of the circle.
        let reach = (dr * (r + big)).sqrt();
        let segment = big * big * reach.atan2(r) - r * reach;
        let overlap = 10. * (PI * (big * big - r * r) / 2. - segment);
        let plate_volume = 10. * (40. * 2. * r - PI * r * r / 2.);
        let plate = notched_plate(r);
        let cylinder = standing_cylinder(big, 15., [0., 0., 0.]);
        // The crescent keeps the faces apart, with two sides of its own where it passes the
        // plate's sides.
        for (op, want, counts) in [
            (
                BooleanOp::Fuse,
                plate_volume + 15. * PI * big * big - overlap,
                (7, 13),
            ),
            (BooleanOp::Cut, plate_volume - overlap, (6, 12)),
            (BooleanOp::Common, overlap, (6, 12)),
        ] {
            let (result, _) = edit_fork(&plate, |target| boolean(target, &cylinder, op))
                .unwrap_or_else(|e| panic!("{dr} {op:?}: {e:?}"));
            assert_eq!(result.validate(), Vec::<Issue>::new());
            assert_eq!((result.faces().count(), result.edges().count()), counts);
            // Integrated over faces as large as the plate's, the volume is near only to within a
            // share of the plate's.
            let mass = result.mass_properties().expect("every face has a domain");
            assert!(
                (mass.volume - want).abs() <= VOLUME * plate_volume,
                "{dr} {op:?}: the volume is {}, not {want}",
                mass.volume
            );
        }
    }
}

#[test]
fn a_cylinder_on_a_box_whose_end_touches_every_side_of_its_top_fuses_cuts_and_shares() {
    // The cylinder's end, a circle in the box's top face, is tangent to all four of its sides, so
    // the top face keeps a hole that touches its outer boundary at four points.
    let cuboid = placed_box(2., 2., 1., [-1., -1., 0.]);
    let cylinder = moved(centred_cylinder(1., 1.), 0., 0., 1.5);
    for (op, want) in [
        (BooleanOp::Fuse, (4. + PI, 8, 14)),
        (BooleanOp::Cut, (4., 6, 12)),
        (BooleanOp::Common, (0., 0, 0)),
    ] {
        let (result, _) = edit_fork(&cuboid, |target| boolean(target, &cylinder, op))
            .unwrap_or_else(|e| panic!("{op:?} fails: {e:?}"));
        check(&result, want.0, want.1, want.2);
    }
}

/// The region between y = 0 and `top`, a curve above the x axis that runs towards -x.
fn under(top: golf_core::nurbs::Spline<golf_spaces::Point2>) -> golf_sketch::Region {
    let p = golf_spaces::Point2::new;
    let points = top.control_points().collect::<Vec<_>>();
    let (start, end) = (points[0], points[points.len() - 1]);
    let mut s = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    s.segment(p(end.x, 0.), p(start.x, 0.));
    s.segment(p(start.x, 0.), start);
    s.add(golf_sketch::Entity::Spline(top));
    s.segment(end, p(end.x, 0.));
    golf_sketch::regions(&golf_sketch::wires(&s, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region")
}

/// `region` extruded 5 along z.
fn extruded(region: &golf_sketch::Region) -> Part {
    golf_ops::extrude(region, &Isometry3::IDENTITY, 5.)
        .expect("it extrudes")
        .0
}

#[test]
fn a_spline_side_fuses_with_one_trimmed_shorter_along_it() {
    // A cubic from x = 0 to x = 10, and the same cubic cut at x = 6: the shorter part lies inside
    // the longer one, their tops one surface over x < 6, where the shorter's surface ends. The
    // longer top's part past it keeps its own surface, so the fused top is two faces.
    let p = golf_spaces::Point2::new;
    let cubic = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("degree 3"),
        vec![p(0., 1.), p(10. / 3., 2.), p(20. / 3., 0.5), p(10., 1.5)],
        None,
    )
    .expect("a cubic");
    let short = extruded(&under(cubic.segment(0., 0.6).expect("a piece").reversed()));
    let long = extruded(&under(cubic.reversed()));
    // With the longer first, the shorter's top is made on the longer's surface, so the fused top
    // is one face.
    for (a, b, fused_counts) in [(&short, &long, (7, 15)), (&long, &short, (6, 12))] {
        let (fused, _) =
            edit_fork(a, |target| boolean(target, b, BooleanOp::Fuse)).expect("the parts fuse");
        check(&fused, 62.5, fused_counts.0, fused_counts.1);
        let (common, _) = edit_fork(a, |target| boolean(target, b, BooleanOp::Common))
            .expect("the parts share the shorter");
        check(&common, 38.1, 6, 12);
    }
}

/// A 10 box whose top, z = 10, rises in a bump over x and y from 6 to 9, 9/16 high at (7.5, 7.5): a cubic
/// B-spline patch, its parameters x and y, flat outside the bump.
fn box_with_a_bump() -> Part {
    let knots = || {
        golf_core::nurbs::KnotVector::new(
            vec![0., 0., 0., 0., 6., 7., 7.5, 8., 9., 10., 10., 10., 10.],
            3,
            false,
        )
        .expect("valid")
    };
    // Each control point's x or y: the mean of the three knots after its first.
    let at = [0., 2., 13. / 3., 41. / 6., 7.5, 49. / 6., 9., 29. / 3., 10.];
    let points = at
        .iter()
        .enumerate()
        .flat_map(|(i, &x)| {
            at.iter().enumerate().map(move |(j, &y)| {
                golf_spaces::Point3::new(x, y, if (i, j) == (4, 4) { 11. } else { 10. })
            })
        })
        .collect();
    let nurbs = golf_core::nurbs::SplineSurface::new(knots(), knots(), points, None)
        .expect("a cubic patch");
    let part = placed_box(10., 10., 10., [0., 0., 0.]);
    with_top_patch(part, nurbs)
}

fn with_top_patch(part: Part, nurbs: golf_core::nurbs::SplineSurface) -> Part {
    let (patch, isometry) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the patch has size");
    let surface = golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Nurbs(patch),
        golf_spaces::Rigid::new(isometry).expect("finite placement"),
    );
    let (top, same_sense) = part
        .faces()
        .find_map(|(f, rec)| {
            let (_, p) = part.face(f).ok()?.point_inside_local()?;
            (p.z == 10.).then(|| (f, rec.same_sense()))
        })
        .expect("the box has a top");
    edit_fork(&part, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(top)?;
            let support = batch.add_surface(surface.geometry.clone())?;
            batch.set_face_surface(face, support, surface.isometry, same_sense)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the bumped top replaces the plane")
    .0
}

/// A measured gap of at most half a micron at the edges. The two fits lie on opposite
/// sides of the same trims. A raised interior control point models a real shallow feature.
fn fitted_box(degree: usize, side: f64, bump: f64) -> Part {
    let part = placed_box(10., 10., 10., [0., 0., 0.]);
    let edges = part.edges().map(|(e, _)| e).collect::<Vec<_>>();
    let mut operation = golf_core::part::Operation::new(part).expect("current");
    let mut batch = operation.batch().expect("editable");
    for e in edges {
        let edge = batch.edge(e).expect("present");
        batch
            .raise_edge_tolerance(edge, 0.001, golf_core::part::Reason::Gap)
            .expect("gap");
    }
    batch.materialize().expect("valid");
    let (part, _) = operation.commit().expect("looser edges");
    let knots = || golf_core::nurbs::KnotVector::bezier(degree).expect("valid degree");
    let points = (0..=degree)
        .flat_map(|i| {
            (0..=degree).map(move |j| {
                let x = 10. * i as f64 / degree as f64;
                let y = 10. * j as f64 / degree as f64;
                let height = side * (0.0005 - 0.00001 * x);
                let extra = if i == 1 && j == 1 { bump } else { 0. };
                golf_spaces::Point3::new(x, y, 10. + height + extra)
            })
        })
        .collect();
    let patch =
        golf_core::nurbs::SplineSurface::new(knots(), knots(), points, None).expect("patch");
    with_top_patch(part, patch)
}

#[test]
fn independent_fits_with_the_same_boundary_share_only_within_their_measured_gaps() {
    let low = fitted_box(2, -1., 0.);
    for (other, shared) in [
        (fitted_box(3, 1., 0.), true),
        (fitted_box(3, 1., 0.004), false),
        (fitted_box(2, 1., 0.), false),
    ] {
        for (a, b) in [(&low, &other), (&other, &low)] {
            let mut mapping = Mapping::new();
            mapping.fill(a, b).expect("the faces can be compared");
            let top = |part: &Part| {
                part.faces()
                    .find_map(|(key, face)| {
                        matches!(
                            face.surface_local().as_geometry(),
                            golf_core::geometry::Surface::Nurbs(_)
                        )
                        .then_some(key)
                    })
                    .expect("one patch")
            };
            assert_eq!(
                mapping
                    .face(0, top(a))
                    .expect("classified")
                    .iter()
                    .any(|m| m.face == top(b)),
                shared
            );
        }
    }
}

#[test]
fn a_box_under_a_bump_is_one_with_the_top_round_it() {
    // A box whose top, z = 10, lies on the bumped top round the bump and under it over the bump.
    // Their common part is the box. Fused, the top is two faces: the box's top plane all round the
    // bump, at most half the tolerance under the bumped surface, and the bump.
    let bumped = box_with_a_bump();
    let inner = placed_box(8., 8., 2., [1., 1., 8.]);
    let (common, _) = edit_fork(&inner, |target| boolean(target, &bumped, BooleanOp::Common))
        .expect("the box is inside");
    check(&common, 128., 6, 12);
    let (fused, _) = edit_fork(&inner, |target| boolean(target, &bumped, BooleanOp::Fuse))
        .expect("the parts fuse");
    check_within(
        &fused,
        1000.5625,
        golf_core::part::BASE_TOLERANCE / 2.,
        7,
        13,
    );
    // With the bumped box first, the common top is made on the bumped surface round the bump, and
    // keeps the inner box's plane under it.
    let (common, _) = edit_fork(&bumped, |target| boolean(target, &inner, BooleanOp::Common))
        .expect("the box is inside");
    check_within(&common, 128., golf_core::part::BASE_TOLERANCE / 2., 7, 13);
    // Fused, the inner box's top is made on the bumped surface, so the top is one face.
    let (fused, _) = edit_fork(&bumped, |target| boolean(target, &inner, BooleanOp::Fuse))
        .expect("the parts fuse");
    check_within(
        &fused,
        1000.5625,
        golf_core::part::BASE_TOLERANCE / 2.,
        6,
        12,
    );
    // Cut out, the box leaves a pocket under the top round the bump, and over it the bump on the
    // plane of the inner box's top: the outer box's five other faces, the top round the pocket,
    // the pocket's floor and four walls, and the bump's two faces.
    let (cut, _) = edit_fork(&bumped, |target| boolean(target, &inner, BooleanOp::Cut))
        .expect("the box is cut out");
    check_within(&cut, 872.5625, golf_core::part::BASE_TOLERANCE / 2., 13, 25);
}

#[test]
fn a_loose_block_rounded_along_its_foot_fuses_with_the_plate_it_stands_on() {
    // Each end of the block meets the plate along its foot, then along 0.04 of a round's arc,
    // which starts along the plate and rises 0.0008 from it before a corner face starts. That is
    // within the reach of the end's loose top edge, so the end's line on the plate runs on under
    // the arc, past where the end meets the plate.
    let block = placed_box(6., 4., 3., [2., 3., 0.]);
    let foot = block
        .edges()
        .filter(|(_, rec)| {
            let [a, b] = rec
                .ends()
                .map(|v| block.vertex(v).expect("the vertex exists").point_local());
            a.z == 0. && b.z == 0. && a.y == b.y
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    let (mut rounded, _) =
        edit_fork(&block, |target| golf_ops::fillet(target, &foot, 1.)).expect("the foot rounds");
    // Each corner is cut off by a vertical plane through the foot 1 from the end and the end 0.96
    // from the side.
    let p = golf_spaces::Point2::new;
    for (sx, sy) in [(1., 1.), (-1., 1.), (1., -1.), (-1., -1.)] {
        let at = |x: f64, y: f64| p(5. + sx * x, 5. + sy * y);
        let corner = [at(1., -2.96), at(4., -0.08), at(4., -2.96)];
        let mut s = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
        for (a, b) in corner.iter().zip(corner.iter().cycle().skip(1)) {
            s.segment(*a, *b);
        }
        let region =
            golf_sketch::regions(&golf_sketch::wires(&s, 1e-9).expect("the curves are valid"))
                .pop()
                .expect("the curves bound a region");
        let prism = moved(
            golf_ops::extrude(&region, &Isometry3::IDENTITY, 5.)
                .expect("it extrudes")
                .0,
            0.,
            0.,
            -1.,
        );
        boolean(&mut rounded, &prism, BooleanOp::Cut).expect("the corner is cut off");
    }
    // Only the ends' top edges are loose, as their faces are then.
    let rounded = moved(rounded, 0., 0., 10.);
    let tops = rounded
        .edges()
        .filter(|(_, rec)| {
            let [a, b] = rec
                .ends()
                .map(|v| rounded.vertex(v).expect("the vertex exists").point_local());
            a.z == 13. && b.z == 13. && a.x == b.x
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    let rounded = edit_fork(&rounded, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            for e in tops {
                raise(
                    &mut batch,
                    golf_core::part::Entity::Edge(e),
                    3e-4,
                    golf_core::part::Reason::Gap,
                )?;
            }
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the selected tolerances can be raised")
    .0;
    let plate = placed_box(10., 10., 10., [0., 0., 0.]);
    let block = rounded
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let (fused, _) = edit_fork(&plate, |target| boolean(target, &rounded, BooleanOp::Fuse))
        .expect("the parts fuse");
    check(&fused, 1000. + block, 17, 42);
    let (cut, _) = edit_fork(&plate, |target| boolean(target, &rounded, BooleanOp::Cut))
        .expect("the block cuts nothing");
    check(&cut, 1000., 6, 12);
    let (common, _) = edit_fork(&plate, |target| {
        boolean(target, &rounded, BooleanOp::Common)
    })
    .expect("the parts only touch");
    check(&common, 0., 0, 0);
}

/// A block over x from -0.1 to 0.1125, y from 0 to 0.106 and z from -0.106 to 0.106, whose bottom
/// is the plane y = 0 up to a line across it, then a quadratic tangent to the plane along that
/// line, `dip` below it a unit on. The line is `offset` along x from (0, 0, 0) and leans a fifth
/// along x per unit of z.
fn blended_block(offset: f64, dip: f64) -> Part {
    leaning_block(offset, dip, 0.2)
}

/// [`blended_block`], its bottom leaning `lean` along x for each unit up.
fn leaning_block(offset: f64, dip: f64, lean: f64) -> Part {
    let p = golf_spaces::Point2::new;
    let rotation = golf_spaces::Rotation3::from_axis_angle(golf_spaces::Vector3::Y, lean.atan());
    let plane = Isometry3::from_parts(-(rotation * golf_spaces::Vector3::Z), rotation);
    let mut s = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    let blend = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(2).expect("degree 2"),
        vec![p(offset, 0.), p(offset + 0.5, 0.), p(offset + 1., -dip)],
        None,
    )
    .expect("a quadratic");
    s.segment(p(-1., 1.), p(-1., 0.));
    s.segment(p(-1., 0.), p(offset, 0.));
    s.add(golf_sketch::Entity::Spline(blend));
    s.segment(p(offset + 1., -dip), p(offset + 1., 1.));
    s.segment(p(offset + 1., 1.), p(-1., 1.));
    let region = golf_sketch::regions(&golf_sketch::wires(&s, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region");
    let prism = golf_ops::extrude(&region, &plane, 2.)
        .expect("it extrudes")
        .0;
    let crop = placed_box(0.2125, 0.206, 0.212, [-0.1, -0.1, -0.106]);
    edit_fork(&prism, |target| boolean(target, &crop, BooleanOp::Common))
        .expect("the block is cut out")
        .0
}

/// `block` with the tolerance of the line where its bottom's plane and quadratic meet raised to
/// `edge`, where more than zero, and of that line's vertices to `vertex`.
fn with_loose_blend_line(block: Part, edge: f64, vertex: f64) -> Part {
    let line = block
        .edges()
        .filter(|(_, rec)| {
            let [a, b] = rec
                .ends()
                .map(|v| block.vertex(v).expect("the vertex exists").point_local());
            let inside = |q: golf_spaces::Point3| q.y.abs() < 1e-9 && q.x > -0.09 && q.x < 0.1;
            inside(a) && inside(b) && (a.z - b.z).abs() > 0.2
        })
        .map(|(e, rec)| (e, rec.ends()))
        .collect::<Vec<_>>();
    assert_eq!(line.len(), 1, "the block has one blend line");
    edit_fork(&block, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            for (e, ends) in line {
                for v in ends {
                    raise(
                        &mut batch,
                        golf_core::part::Entity::Vertex(v),
                        vertex,
                        golf_core::part::Reason::Gap,
                    )?;
                }
                if edge > 0. {
                    raise(
                        &mut batch,
                        golf_core::part::Entity::Edge(e),
                        edge,
                        golf_core::part::Reason::Gap,
                    )?;
                }
            }
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the selected tolerances can be raised")
    .0
}

/// `block` with the tolerance of the faces either side of the line where its bottom's plane and
/// quadratic meet raised to `face`.
fn with_loose_blend_faces(block: Part, face: f64) -> Part {
    let faces = block
        .edges()
        .filter(|(_, rec)| {
            let [a, b] = rec
                .ends()
                .map(|v| block.vertex(v).expect("the vertex exists").point_local());
            let inside = |q: golf_spaces::Point3| q.y.abs() < 1e-9 && q.x > -0.09 && q.x < 0.1;
            inside(a) && inside(b) && (a.z - b.z).abs() > 0.2
        })
        .flat_map(|(e, _)| {
            block
                .edge_faces(e)
                .expect("the edge is in the block")
                .iter()
                .copied()
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        faces.len(),
        2,
        "the block has one blend line, between two faces"
    );
    edit_fork(&block, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            for f in faces {
                raise(
                    &mut batch,
                    golf_core::part::Entity::Face(f),
                    face,
                    golf_core::part::Reason::Gap,
                )?;
            }
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the faces' tolerances can be raised")
    .0
}

/// The common part, cut and fuse of `a` and `b`, each valid, with common and cut adding up to `a`
/// and common and fuse to `a` and `b`, as [`check_within`] allows where points `tolerance` apart
/// are merged.
fn revisions(a: &Part, b: &Part, tolerance: f64) -> [Part; 3] {
    let [common, cut, fuse] = [BooleanOp::Common, BooleanOp::Cut, BooleanOp::Fuse].map(|op| {
        let (result, _) =
            edit_fork(a, |target| boolean(target, b, op)).expect("the revisions combine");
        assert_eq!(result.validate(), Vec::<Issue>::new());
        result
    });
    let volume = |part: &Part| {
        part.mass_properties()
            .expect("every face has a domain")
            .volume
    };
    let area = |part: &Part| {
        part.mass_properties()
            .expect("every face has a domain")
            .area
    };
    let (va, vb) = (volume(a), volume(b));
    let both = volume(&common);
    assert!(
        (both + volume(&cut) - va).abs() <= VOLUME * va + tolerance * (area(&common) + area(&cut))
    );
    assert!(
        (both + volume(&fuse) - va - vb).abs()
            <= VOLUME * (va + vb) + tolerance * (area(&common) + area(&fuse))
    );
    [common, cut, fuse]
}

#[test]
fn revisions_whose_blend_lines_are_apart_by_more_than_their_corners_reach_share_their_corners() {
    // Two revisions of a block whose bottom blends from a plane into a curve, the lines where they
    // meet 1.7e-4 apart. The first's line is loose, reaching 1.7e-4; its corners where it meets
    // the block's sides are further than their own reach from the second's, but within the line's.
    let a = with_loose_blend_line(blended_block(0., 0.05), 1.6e-5, 1.6e-5);
    let b = with_loose_blend_line(blended_block(1.7e-4, 0.01), 0., 4e-5);
    let counts = revisions(&a, &b, 1.6e-5).map(|r| (r.faces().count(), r.edges().count()));
    assert_eq!(counts, [(7, 15), (5, 9), (7, 15)]);
}

#[test]
fn revisions_whose_flat_bottoms_are_split_by_lines_one_reach_apart_combine() {
    // Two revisions of a block whose bottom is flat but in two faces, split along lines 1.7e-4
    // apart, the first's line loose and reaching that far. Where the second's line meets a side
    // of the block, a point found on the first's side edges is 2e-6 from the second's corner.
    let a = with_loose_blend_line(blended_block(0., 0.), 1.6e-5, 1.6e-5);
    let b = blended_block(1.7e-4, 0.);
    let counts = revisions(&a, &b, 1.6e-5).map(|r| (r.faces().count(), r.edges().count()));
    assert_eq!(counts, [(7, 15), (0, 0), (7, 15)]);
}

#[test]
fn revisions_whose_blends_touch_along_a_line_that_stops_short_of_the_sides_combine() {
    // Two revisions whose blends start 5e-5 apart and curve away at different rates. The blends
    // touch, within the tolerance, along a line beside the second's blend line; it is traced short
    // of the block's sides, where it meets nothing, and separates nothing.
    let a = blended_block(0., 0.01);
    let b = blended_block(5e-5, 0.05);
    let counts = revisions(&a, &b, golf_core::part::BASE_TOLERANCE)
        .map(|r| (r.faces().count(), r.edges().count()));
    assert_eq!(counts, [(7, 15), (0, 0), (8, 20)]);
}

#[test]
fn a_revision_whose_blend_starts_within_the_reach_of_the_others_loose_line_takes_that_line() {
    // The first block's bottom is flat, split by a line reaching 1e-3; the second's blends away
    // from a line 1e-4 beside it. The second's corners and line are moved onto the first's, and
    // its blend carried on back to meet them.
    let a = with_loose_blend_line(blended_block(0., 0.), 1e-4, 1e-4);
    let b = blended_block(1e-4, 0.05);
    let counts = revisions(&a, &b, 1e-4).map(|r| (r.faces().count(), r.edges().count()));
    assert_eq!(counts, [(7, 15), (0, 0), (7, 15)]);
}

#[test]
fn revisions_whose_lines_are_within_reach_and_corners_just_past_it_combine() {
    // The first block's bottom is flat, split by a line between faces reaching 1.01e-3; the
    // second's line is 1e-3 beside it, its corners 1.02e-3 from the first's. The second's corner
    // passes the first's line beside the line's end, which is not split there.
    let a = with_loose_blend_faces(blended_block(0., 0.), 1e-4);
    let b = blended_block(1e-3, 0.);
    let counts = revisions(&a, &b, 1e-4).map(|r| (r.faces().count(), r.edges().count()));
    assert_eq!(counts, [(7, 15), (0, 0), (7, 15)]);
}

#[test]
fn revisions_whose_corners_are_just_past_the_reach_of_a_loose_line_combine() {
    // The first block's flat bottom is split by a line reaching 1.001e-3, the second's line 1e-3
    // beside it. The first's top edge leaves the surface of the second's side by its reach just
    // past the second's corner, where it meets that side's boundary, and so is not split again.
    let a = with_loose_blend_line(blended_block(0., 0.), 1e-4, 1e-4);
    let b = blended_block(1e-3, 0.);
    let counts = revisions(&a, &b, 1e-4).map(|r| (r.faces().count(), r.edges().count()));
    assert_eq!(counts, [(7, 15), (0, 0), (7, 15)]);
}

#[test]
fn a_revision_whose_corner_is_off_a_plane_by_more_than_its_tolerance_is_not_moved_onto() {
    // The first block's blend dips, so its corner on the plane of a side is 1.4e-4 off the
    // second's plane there, within the reach of its loose faces. The second's corner, moved onto
    // it, would leave the second's edges as far off a plane, needing more reach than the move.
    let a = with_loose_blend_faces(leaning_block(0., 0.05, 0.5), 1e-4);
    let b = leaning_block(1e-3, 0., 0.5);
    let counts = revisions(&a, &b, 1e-4).map(|r| (r.faces().count(), r.edges().count()));
    assert_eq!(counts, [(8, 18), (4, 7), (7, 16)]);
}

#[test]
fn a_revision_whose_blend_starts_past_the_others_loose_line_fuses_onto_its_surface_carried_on() {
    // The first block's flat bottom is split by a line reaching 1.001e-3; the second's blends
    // away from a line 1e-3 beside it. The fuse bounds the second's blend with the first's line,
    // past where the blend starts, so the blend is carried on to it.
    let a = with_loose_blend_line(blended_block(0., 0.), 1e-4, 1e-4);
    let b = blended_block(1e-3, 0.05);
    let counts = revisions(&a, &b, 1e-4).map(|r| (r.faces().count(), r.edges().count()));
    assert_eq!(counts, [(7, 15), (0, 0), (7, 15)]);
}

#[test]
fn a_revision_meets_one_whose_loose_line_is_beside_its_blend_line_in_pieces_made_one_coedge() {
    // The second block's line reaches 1.001e-3 and lies 1e-3 beside the first's. Pieces of the
    // first's edges between points made one in the result are one coedge of a loop. The line lies
    // on its faces, so its tolerance does not loosen them: the cut keeps the thin wedge between the
    // two blends as five faces, where the line's reach once made its sides edges.
    let a = blended_block(1e-3, 0.05);
    let b = with_loose_blend_line(blended_block(0., 0.01), 1e-4, 1e-4);
    let counts = revisions(&a, &b, 1e-4).map(|r| (r.faces().count(), r.edges().count()));
    assert_eq!(counts, [(7, 16), (5, 10), (7, 15)]);
}

/// `part` with the tolerance of each vertex `select` takes by its point raised to `to`.
fn with_loose_vertices(part: Part, to: f64, select: impl Fn(golf_spaces::Point3) -> bool) -> Part {
    let vertices = part
        .vertices()
        .filter(|(_, rec)| select(rec.point_local()))
        .map(|(v, _)| v)
        .collect::<Vec<_>>();
    edit_fork(&part, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            for v in vertices {
                raise(
                    &mut batch,
                    golf_core::part::Entity::Vertex(v),
                    to,
                    golf_core::part::Reason::Gap,
                )?;
            }
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the vertices' tolerances can be raised")
    .0
}

#[test]
fn cubes_whose_loose_corners_are_within_reach_of_each_other_intersect_in_time() {
    // The first cube is 5e-4 above the second, its corners loose. The second's corners at x = 1
    // are loose too, so they reach the first's, but its corners at x = 0 do not. Moving some
    // corners and not others must end, and the common part is one box.
    let a = with_loose_vertices(placed_box(1., 1., 1., [0., 0., 5e-4]), 1e-4, |_| true);
    let b = with_loose_vertices(placed_box(1., 1., 1., [0., 0., 0.]), 1e-4, |p| {
        (p.x - 1.).abs() < 1e-9
    });
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(
            edit_fork(&a, |target| boolean(target, &b, BooleanOp::Common)).map(|(part, _)| part),
        );
    });
    let common = receive
        .recv_timeout(std::time::Duration::from_secs(12))
        .expect("the intersection ends within 12 s")
        .expect("the cubes intersect");
    check_within(&common, 1. - 5e-4, 5e-4, 6, 12);
    assert_eq!(kinds(&common), [ShellKind::Outer]);
}

#[test]
fn a_spline_side_fuses_with_one_a_little_longer_whose_loose_end_is_past_the_shorter_surface() {
    // The cubic of `a_spline_side_fuses_with_one_trimmed_shorter_along_it` cut at x = 6, and at
    // x = 6.004, the longer's end edges loose and reaching 2e-3. Past x = 6 the longer's top runs
    // beyond where the shorter's surface ends, so it keeps its own surface.
    let p = golf_spaces::Point2::new;
    let cubic = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("degree 3"),
        vec![p(0., 1.), p(10. / 3., 2.), p(20. / 3., 0.5), p(10., 1.5)],
        None,
    )
    .expect("a cubic");
    let short = extruded(&under(cubic.segment(0., 0.6).expect("a piece").reversed()));
    let long = extruded(&under(
        cubic.segment(0., 0.6004).expect("a piece").reversed(),
    ));
    let end = long
        .edges()
        .filter(|(_, rec)| {
            rec.ends().iter().all(|&v| {
                (long.vertex(v).expect("the vertex exists").point_local().x - 6.004).abs() < 1e-9
            })
        })
        .map(|(e, rec)| (e, rec.ends()))
        .collect::<Vec<_>>();
    let long = edit_fork(&long, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            for (e, ends) in end {
                for v in ends {
                    raise(
                        &mut batch,
                        golf_core::part::Entity::Vertex(v),
                        2e-4,
                        golf_core::part::Reason::Gap,
                    )?;
                }
                raise(
                    &mut batch,
                    golf_core::part::Entity::Edge(e),
                    2e-4,
                    golf_core::part::Reason::Gap,
                )?;
            }
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the selected tolerances can be raised")
    .0;
    // The volumes under the cubic to x = 6 and to x = 6.004, 5 deep.
    let (shorter, longer) = (38.1, 23_827_248_501_001. / 625_000_000_000.);
    let (common, _) = edit_fork(&short, |target| boolean(target, &long, BooleanOp::Common))
        .expect("the longer holds the shorter");
    check(&common, shorter, 6, 12);
    let (fused, _) = edit_fork(&short, |target| boolean(target, &long, BooleanOp::Fuse))
        .expect("the parts fuse");
    check(&fused, longer, 7, 15);
    let (cut, _) = edit_fork(&short, |target| boolean(target, &long, BooleanOp::Cut))
        .expect("the longer holds the shorter");
    check(&cut, 0., 0, 0);
}

#[test]
fn a_small_box_above_a_cones_apex_shares_nothing_with_it_and_cuts_nothing_from_it() {
    // The box is 0.003 above the apex, and further from every other part of the cone; the
    // nearest face it projects inside is the cone's base, 0.007 below it.
    let cone = golf_ops::cone(0.002, 0., 0.004)
        .expect("the cone is valid")
        .0;
    let block = placed_box(0.0005, 0.0005, 0.0005, [-0.00025, -0.00025, 0.007]);
    let counts = |b: &Part| (b.faces().count(), b.edges().count());
    for (target, tool) in [(&block, &cone), (&cone, &block)] {
        let (common, _) = edit_fork(target, |target| boolean(target, tool, BooleanOp::Common))
            .expect("the parts are apart");
        assert_eq!(counts(&common), (0, 0));
        let (cut, _) = edit_fork(target, |target| boolean(target, tool, BooleanOp::Cut))
            .expect("the parts are apart");
        assert_eq!(counts(&cut), counts(target));
    }
}

fn raise(
    batch: &mut golf_core::part::Batch<'_>,
    entity: golf_core::part::Entity,
    to: f64,
    reason: golf_core::part::Reason,
) -> Result<(), golf_core::part::OperationError> {
    match entity {
        golf_core::part::Entity::Vertex(key) => {
            let reference = batch.vertex(key)?;
            batch.raise_vertex_tolerance(reference, to, reason)
        }
        golf_core::part::Entity::Edge(key) => {
            let reference = batch.edge(key)?;
            batch.raise_edge_tolerance(reference, to, reason)
        }
        golf_core::part::Entity::Face(key) => {
            let reference = batch.face(key)?;
            batch.raise_face_tolerance(reference, to, reason)
        }
        _ => panic!("the fixture selects only vertices, edges and faces"),
    }
}

fn mark_maximum(
    batch: &mut golf_core::part::Batch<'_>,
    entity: golf_core::part::Entity,
    to: f64,
) -> Result<(), golf_core::part::OperationError> {
    match entity {
        golf_core::part::Entity::Vertex(key) => {
            let reference = batch.vertex(key)?;
            batch.set_vertex_tolerance(reference, to, true)
        }
        golf_core::part::Entity::Edge(key) => {
            let reference = batch.edge(key)?;
            batch.set_edge_tolerance(reference, to, true)
        }
        golf_core::part::Entity::Face(key) => {
            let reference = batch.face(key)?;
            batch.set_face_tolerance(reference, to, true)
        }
        _ => panic!("the fixture selects only vertices, edges and faces"),
    }
}

#[test]
fn a_sphere_on_the_end_of_a_cylinder_of_its_radius_fuses_whichever_way_the_cylinder_lies() {
    let r = 2.5;
    // Along x the circle where they meet runs through the sphere's poles; along z it is its
    // equator.
    for turn in [0., FRAC_PI_2] {
        let cylinder = common::placed(
            &centred_cylinder(r, 20.),
            &Isometry3::from_parts(
                golf_spaces::Vector3::ZERO,
                golf_spaces::Rotation3::from_rotation_y(turn),
            ),
        );
        let end = if turn == 0. {
            [0., 0., 10.]
        } else {
            [10., 0., 0.]
        };
        let sphere = moved(
            golf_ops::sphere(r).expect("the sphere is valid").0,
            end[0],
            end[1],
            end[2],
        );
        let (fused, _) = edit_fork(&cylinder, |target| {
            boolean(target, &sphere, BooleanOp::Fuse)
        })
        .unwrap_or_else(|e| panic!("the sphere does not fuse at a turn of {turn}: {e:?}"));
        // The cylinder's side and far end, and the half of the sphere outside it.
        check(&fused, PI * r * r * 20. + 2. / 3. * PI * r * r * r, 3, 2);
    }
}

#[test]
fn external_boolean_tools_must_be_committed_before_classification() {
    let tool = centred_box(1., 1., 1.);
    let mut operation = golf_core::part::Operation::new(tool).expect("edit the tool");
    operation
        .move_by(&Isometry3::translation(5., 0., 0.))
        .expect("move the tool");
    let (pending, _) = operation
        .snapshot()
        .expect("snapshot")
        .fork()
        .expect("fork the tool");
    let accepted = centred_box(1., 1., 1.);
    for multiple in [false, true] {
        let mut target = centred_box(1., 1., 1.);
        let key = target.key();
        let volume = target.mass_properties().expect("measure target").volume;
        let result = if multiple {
            golf_ops::boolean_all(&mut target, &[&accepted, &pending], BooleanOp::Common)
        } else {
            boolean(&mut target, &pending, BooleanOp::Common)
        };
        assert_eq!(
            result.err(),
            Some(OpError::Operation(
                golf_core::part::OperationError::UnacceptedSource
            ))
        );
        assert_eq!(target.key(), key);
        assert_eq!(
            target
                .mass_properties()
                .expect("measure retained target")
                .volume,
            volume
        );
    }
}

#[test]
fn an_operation_can_use_its_own_snapshot_as_a_boolean_tool() {
    let target = centred_box(1., 1., 1.);
    let mut op = golf_core::part::Operation::new(target).expect("start the edit");
    let tool = op.snapshot().expect("keep the original cube");
    op.move_by(&Isometry3::translation(5., 0., 0.))
        .expect("move the target");
    golf_ops::apply_booleans(&mut op, &[&tool], BooleanOp::Common)
        .expect("read the operation's own snapshot");
    assert_eq!(
        op.commit()
            .expect("commit the intersection")
            .0
            .faces()
            .count(),
        0
    );
}

#[test]
fn a_half_sphere_on_the_end_of_a_cylinder_of_its_radius_fuses_where_its_poles_were_on_its_edge() {
    let r = 2.5;
    let cylinder = common::placed(
        &centred_cylinder(r, 20.),
        &Isometry3::from_parts(
            golf_spaces::Vector3::ZERO,
            golf_spaces::Rotation3::from_rotation_y(FRAC_PI_2),
        ),
    );
    // The half of a ball beyond x = 10, cut through its poles: its circle at x = 10 runs through
    // them, and the cylinder touches the half sphere there.
    let ball = moved(
        golf_ops::sphere(r).expect("the sphere is valid").0,
        10.,
        0.,
        0.,
    );
    let half = placed_box(5., 10., 10., [10., -5., -5.]);
    let (dome, _) = edit_fork(&ball, |target| boolean(target, &half, BooleanOp::Common))
        .expect("the box halves the ball");
    let (fused, _) = edit_fork(&cylinder, |target| boolean(target, &dome, BooleanOp::Fuse))
        .expect("the half sphere fuses");
    check(&fused, PI * r * r * 20. + 2. / 3. * PI * r * r * r, 3, 2);
}

#[test]
fn gathering_parts_adds_each_as_solids_of_their_own_with_their_sources() {
    let a = placed_box(10., 10., 10., [0., 0., 0.]);
    // Touching the first along its face x = 10, which a fuse would join.
    let b = placed_box(10., 10., 10., [10., 0., 0.]);
    let (gathered, record) = edit_fork(&a, |target| {
        target.edit_with_report(|operation| golf_ops::apply_gather(operation, &[&b]))
    })
    .expect("the box is gathered");
    assert_eq!(golf_ops::solids(&gathered).expect("its solids").len(), 2);
    check(&gathered, 2000., 12, 24);
    let from_b = record
        .sources
        .iter()
        .filter(|(_, s)| s.part == b.key())
        .count();
    assert_eq!(
        from_b,
        b.faces().count()
            + b.edges().count()
            + b.vertices().count()
            + b.shells().count()
            + b.bodies().count()
            + b.curves().count()
            + b.surfaces().count()
    );
}

#[test]
fn a_scaled_part_chooses_what_its_chosen_product_became() {
    // A unit cube and, apart from it, a 2 x 1 x 1 box; scaling by 2 makes them 8 and 16.
    let (mut two, _) = edit_fork(&placed_box(1., 1., 1., [0., 0., 0.]), |target| {
        boolean(
            target,
            &placed_box(2., 1., 1., [5., 0., 0.]),
            BooleanOp::Fuse,
        )
    })
    .expect("the boxes are fused apart");
    let volume = |part: &Part, owner| {
        part.fork_owners(&[owner])
            .expect("the owner alone")
            .0
            .mass_properties()
            .expect("every face has a domain")
            .volume
    };
    let cube = two
        .bodies()
        .map(|(key, _)| golf_core::part::Owner::Body(key))
        .find(|&owner| (volume(&two, owner) - 1.).abs() <= VOLUME)
        .expect("the cube");
    let member = two.product_member(cube).expect("the cube's identity");
    two.edit(|operation| {
        let mut batch = operation.batch()?;
        batch.set_product(golf_core::part::Product::Explicit(BTreeSet::from([member])))?;
        batch.materialize()?;
        Ok::<_, golf_core::part::OperationError>(())
    })
    .expect("the cube is chosen");
    let (scaled, _) = golf_ops::scaled(&two, 2.).expect("the boxes scale");
    assert_eq!(scaled.bodies().count(), 2);
    let owners = scaled.product_owners().expect("the chosen owners resolve");
    let [chosen]: [_; 1] = owners.try_into().expect("one chosen owner");
    assert!((volume(&scaled, chosen) - 8.).abs() <= VOLUME * 8.);
}

#[test]
fn a_scaled_part_is_its_own_shape_with_every_length_times_the_factor() {
    let by = 2.5;
    // Across the box at a slant, so that the hole's edges are ellipses.
    let slant = common::placed(
        &centred_cylinder(2., 20.),
        &Isometry3::from_parts(
            golf_spaces::Vector3::new(5., 5., 2.),
            golf_spaces::Rotation3::from_rotation_x(0.3),
        ),
    );
    let holed = edit_fork(&placed_box(10., 10., 4., [0., 0., 0.]), |target| {
        boolean(target, &slant, BooleanOp::Cut)
    })
    .expect("the hole is cut")
    .0;
    let rounded = {
        let cube = placed_box(10., 10., 10., [0., 0., 0.]);
        let edges = cube.edges().map(|(e, _)| e).collect::<Vec<_>>();
        edit_fork(&cube, |target| golf_ops::fillet(target, &edges, 2.))
            .expect("the cube rounds")
            .0
    };
    for (name, part) in [
        ("box", placed_box(1., 2., 3., [1., -2., 0.5])),
        ("cylinder", centred_cylinder(2., 5.)),
        (
            "sphere",
            golf_ops::sphere(3.).expect("the sphere is valid").0,
        ),
        (
            "torus",
            golf_ops::torus(5., 1.).expect("the torus is valid").0,
        ),
        ("rounded cube", rounded),
        ("holed box", holed),
    ] {
        let volume = part
            .mass_properties()
            .expect("every face has a domain")
            .volume;
        let (scaled, record) =
            golf_ops::scaled(&part, by).unwrap_or_else(|e| panic!("the {name} scales: {e:?}"));
        check_within(
            &scaled,
            volume * by * by * by,
            0.,
            part.faces().count(),
            part.edges().count(),
        );
        // Each face comes from the face it scales.
        assert_eq!(
            record
                .sources
                .iter()
                .filter(
                    |(e, s)| matches!(e, golf_core::part::Entity::Face(_)) && s.part == part.key()
                )
                .count(),
            part.faces().count(),
            "the {name}'s faces' sources"
        );
    }
    assert!(matches!(
        golf_ops::scaled(&placed_box(1., 1., 1., [0., 0., 0.]), 0.),
        Err(OpError::Invalid(_))
    ));
}

/// A cylinder of radius 5 from z = 0 to 10 whose side is two half faces, and whose circles are two
/// arcs each, as some systems write a cylinder.
const SPLIT_CYLINDER: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=DIRECTION('',(0.,0.,1.));
#2=DIRECTION('',(1.,0.,0.));
#3=CARTESIAN_POINT('',(0.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#3,#1,#2);
#5=CARTESIAN_POINT('',(0.,0.,10.));
#6=AXIS2_PLACEMENT_3D('',#5,#1,#2);
#7=VECTOR('',#1,1.);
#8=CARTESIAN_POINT('',(5.,0.,0.));
#9=VERTEX_POINT('',#8);
#10=CARTESIAN_POINT('',(-5.,0.,0.));
#11=VERTEX_POINT('',#10);
#12=CARTESIAN_POINT('',(5.,0.,10.));
#13=VERTEX_POINT('',#12);
#14=CARTESIAN_POINT('',(-5.,0.,10.));
#15=VERTEX_POINT('',#14);
#16=CIRCLE('',#4,5.);
#17=CIRCLE('',#6,5.);
#18=EDGE_CURVE('',#9,#11,#16,.T.);
#19=EDGE_CURVE('',#11,#9,#16,.T.);
#20=EDGE_CURVE('',#13,#15,#17,.T.);
#21=EDGE_CURVE('',#15,#13,#17,.T.);
#22=CARTESIAN_POINT('',(5.,0.,0.));
#23=LINE('',#22,#7);
#24=EDGE_CURVE('',#9,#13,#23,.T.);
#25=CARTESIAN_POINT('',(-5.,0.,0.));
#26=LINE('',#25,#7);
#27=EDGE_CURVE('',#11,#15,#26,.T.);
#28=CYLINDRICAL_SURFACE('',#4,5.);
#29=ORIENTED_EDGE('',*,*,#18,.T.);
#30=ORIENTED_EDGE('',*,*,#27,.T.);
#31=ORIENTED_EDGE('',*,*,#20,.F.);
#32=ORIENTED_EDGE('',*,*,#24,.F.);
#33=EDGE_LOOP('',(#29,#30,#31,#32));
#34=FACE_OUTER_BOUND('',#33,.T.);
#35=ADVANCED_FACE('',(#34),#28,.T.);
#36=ORIENTED_EDGE('',*,*,#19,.T.);
#37=ORIENTED_EDGE('',*,*,#24,.T.);
#38=ORIENTED_EDGE('',*,*,#21,.F.);
#39=ORIENTED_EDGE('',*,*,#27,.F.);
#40=EDGE_LOOP('',(#36,#37,#38,#39));
#41=FACE_OUTER_BOUND('',#40,.T.);
#42=ADVANCED_FACE('',(#41),#28,.T.);
#43=PLANE('',#4);
#44=ORIENTED_EDGE('',*,*,#18,.F.);
#45=ORIENTED_EDGE('',*,*,#19,.F.);
#46=EDGE_LOOP('',(#44,#45));
#47=FACE_OUTER_BOUND('',#46,.T.);
#48=ADVANCED_FACE('',(#47),#43,.F.);
#49=PLANE('',#6);
#50=ORIENTED_EDGE('',*,*,#20,.T.);
#51=ORIENTED_EDGE('',*,*,#21,.T.);
#52=EDGE_LOOP('',(#50,#51));
#53=FACE_OUTER_BOUND('',#52,.T.);
#54=ADVANCED_FACE('',(#53),#49,.T.);
#55=CLOSED_SHELL('',(#35,#42,#48,#54));
#56=MANIFOLD_SOLID_BREP('',#55);
#57=CARTESIAN_POINT('',(0.,0.,0.));
#58=AXIS2_PLACEMENT_3D('',#57,$,$);
#59=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#60=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#59))REPRESENTATION_CONTEXT('',''));
#61=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#58,#56),#60);
ENDSEC;
END-ISO-10303-21;";

#[test]
fn healing_a_cylinder_in_halves_joins_its_faces_and_arcs_and_takes_out_its_seams() {
    let split = read_step(SPLIT_CYLINDER);
    assert_eq!((split.faces().count(), split.edges().count()), (4, 6));
    let (healed, _) = edit_fork(&split, golf_ops::heal).expect("the cylinder heals");
    // As golf makes a cylinder: its side, its ends, and the circle round each.
    check(&healed, PI * 25. * 10., 3, 2);
    // A part with nothing to join is left as it is.
    let (box_healed, _) =
        edit_fork(&placed_box(1., 2., 3., [0., 0., 0.]), golf_ops::heal).expect("the box heals");
    check(&box_healed, 6., 6, 12);
}

#[test]
fn contained_common_records_both_bodies_even_when_only_tool_faces_remain() {
    let mut target = centred_box(8., 8., 8.);
    let tool = centred_box(2., 2., 2.);
    let first = (target.key(), target.bodies().next().expect("target body").0);
    let second = (tool.key(), tool.bodies().next().expect("tool body").0);
    let report = boolean(&mut target, &tool, BooleanOp::Common).expect("contained common");
    let (key, _) = target.bodies().next().expect("result body");
    assert_eq!(report.body_sources[&key].targets, [first]);
    assert_eq!(report.body_sources[&key].tools, [second]);
    assert_eq!(
        report.revisions.body(first.1).expect("revisions"),
        Some(key)
    );
}

#[test]
fn disjoint_cut_survivor_records_only_its_own_target_body() {
    let mut target = centred_box(8., 8., 8.);
    let apart = placed_box(1., 1., 1., [20., 0., 0.]);
    target
        .edit(|op| golf_ops::apply_gather(op, &[&apart]))
        .expect("separate solids");
    let keys = target
        .bodies()
        .map(|(key, _)| (target.key(), key))
        .collect::<Vec<_>>();
    let tool = centred_box(2., 2., 2.);
    let sibling = keys[1].1;
    let original = target.snapshot().expect("retain sibling");
    let sibling_face = original
        .shell_record(original.body(sibling).expect("body").bounding)
        .expect("shell")
        .face_keys()
        .next()
        .expect("box face");
    let domain = original
        .face(sibling_face)
        .expect("face")
        .domain()
        .expect("domain");
    let second = (tool.key(), tool.bodies().next().expect("tool body").0);
    let report = boolean(&mut target, &tool, BooleanOp::Cut).expect("cut inside one body");
    for (i, input) in keys.into_iter().enumerate() {
        let key = report
            .revisions
            .body(input.1)
            .expect("revision")
            .expect("surviving body");
        assert_eq!(report.body_sources[&key].targets, [input]);
        let tools = &report.body_sources[&key].tools;
        if i == 0 {
            assert_eq!(tools, &[second]);
        } else {
            assert_eq!(key, sibling);
            assert!(std::ptr::eq(
                original.body(key).expect("before"),
                target.body(key).expect("after")
            ));
            assert!(std::sync::Arc::ptr_eq(
                &domain,
                &target
                    .face(sibling_face)
                    .expect("unchanged face")
                    .domain()
                    .expect("warm domain")
            ));
            assert!(tools.is_empty());
        }
    }
}

#[test]
fn same_version_on_both_sides_keeps_two_operand_lists() {
    let mut target = centred_box(4., 4., 4.);
    let tool = target.snapshot().expect("same version");
    let input = (tool.key(), tool.bodies().next().expect("one body").0);
    let report = boolean(&mut target, &tool, BooleanOp::Fuse).expect("same solid");
    let key = target.bodies().next().expect("result body").0;
    assert_eq!(report.body_sources[&key].targets, [input]);
    assert_eq!(report.body_sources[&key].tools, [input]);
}

#[test]
fn a_point_tool_is_rejected_before_changing_a_solid() {
    let mut make = golf_core::part::Operation::construction().expect("create point");
    let mut batch = make.batch().expect("point batch");
    let vertex = batch
        .add_vertex(golf_spaces::Point3::ZERO, golf_core::part::BASE_TOLERANCE)
        .expect("point");
    let shell = batch
        .add_shell_contents(golf_core::part::ShellContents::Point(vertex))
        .expect("point shell");
    batch.add_body(shell, vec![], None).expect("point body");
    batch.materialize().expect("install point");
    let tool = make.commit().expect("publish point").0;
    let mut target = centred_box(2., 2., 2.);
    let before = target.key();
    assert!(matches!(
        boolean(&mut target, &tool, BooleanOp::Cut),
        Err(OpError::Unsupported(
            "Boolean operations on a sheet, wire or point"
        ))
    ));
    assert_eq!(target.key(), before);
}

#[test]
fn splitting_replaces_all_pieces_and_joining_keeps_the_first_targets_colour() {
    let red = golf_core::part::Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let blue = golf_core::part::Colour {
        red: 0.,
        green: 0.,
        blue: 1.,
        alpha: None,
    };
    let mut beam = centred_box(8., 2., 2.);
    let first = beam.bodies().next().expect("beam body").0;
    beam.edit(|op| {
        let mut batch = op.batch()?;
        let body = batch.body(first)?;
        batch.set_body_colour(body, Some(red))?;
        batch.materialize()
    })
    .expect("red beam");
    let original = beam.bodies().next().expect("red body").0;
    let tool = centred_box(1., 6., 6.);
    let split = boolean(&mut beam, &tool, BooleanOp::Cut).expect("split beam");
    assert_eq!(
        split.revisions.body(original).expect("split revisions"),
        None
    );
    assert_eq!(beam.bodies().count(), 2);
    assert!(
        beam.bodies()
            .all(|(_, b)| b.colour == Some(red) && b.first_key != Some(first))
    );
    let second = beam.bodies().nth(1).expect("second piece").0;
    beam.edit(|op| {
        let mut batch = op.batch()?;
        let body = batch.body(second)?;
        batch.set_body_colour(body, Some(blue))?;
        batch.materialize()
    })
    .expect("different piece colours");
    let targets = beam
        .bodies()
        .map(|(key, _)| (beam.key(), key))
        .collect::<Vec<_>>();
    let colour = beam.body(targets[0].1).expect("first target").colour;
    let joined = boolean(&mut beam, &tool, BooleanOp::Fuse).expect("join beam");
    let (key, body) = beam.bodies().next().expect("joined beam");
    assert_eq!(beam.bodies().count(), 1);
    assert_eq!(
        joined.revisions.body(targets[0].1).expect("first revision"),
        Some(key)
    );
    assert_eq!(
        joined
            .revisions
            .body(targets[1].1)
            .expect("second revision"),
        None
    );
    assert_eq!(body.colour, colour);
    assert_eq!(joined.body_sources[&key].targets, targets);
}

#[test]
fn a_surviving_tool_body_keeps_face_and_occurrence_colour_precedence()
-> Result<(), Box<dyn std::error::Error>> {
    let (red, blue, green, yellow) = (
        colour(1., 0., 0.),
        colour(0., 0., 1.),
        colour(0., 1., 0.),
        colour(1., 1., 0.),
    );
    for x in [3., 1.] {
        let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
        let mut tool = coloured(placed_box(2., 2., 2., [x, 0., 0.]), red);
        let body = tool.bodies().next().expect("tool body").0;
        let face = tool.faces().last().expect("tool top").0;
        tool.edit(|op| {
            let mut batch = op.batch()?;
            let body = batch.body(body)?;
            batch.set_body_colour(body, Some(blue))?;
            let face = batch.face(face)?;
            batch.set_face_colour(face, Some(green))?;
            batch.materialize()
        })?;
        boolean(&mut target, &tool, BooleanOp::Fuse)?;
        assert_eq!(colours(&target, &[red]), [0]);
        let joined = x == 1.;
        assert_eq!(target.bodies().count(), if joined { 1 } else { 2 });
        let (body, record) = target
            .bodies()
            .find(|(_, b)| joined || b.colour == Some(blue))
            .expect("result owner");
        let faces = target
            .shell_record(record.bounding)?
            .face_keys()
            .collect::<Vec<_>>();
        let target = std::sync::Arc::new(target);
        let mut assembly = golf_core::part::Assembly::new();
        let key = assembly.store_part(target.clone())?;
        assembly.place_body(
            assembly.root_key(),
            golf_core::part::PlacedBody {
                owner: golf_core::part::Owner::Body(body),
                part: key,
                name: "piece".into(),
                placement: golf_spaces::typed::Isometry::identity(),
                colour: Some(yellow),
            },
        )?;
        let instance = &assembly.body_instances()[0];
        let effective = faces
            .iter()
            .map(|&f| assembly.instance_face_colour(instance, f))
            .collect::<Result<Vec<_>, _>>()?;
        assert!(effective.contains(&Some(green)));
        assert!(effective.contains(&Some(yellow)));
        assert_eq!(effective.contains(&Some(blue)), joined);
    }
    Ok(())
}

#[test]
fn common_with_an_enclosed_tool_has_its_target_as_owner() -> Result<(), Box<dyn std::error::Error>>
{
    let mut outer = centred_box(8., 8., 8.);
    let inner = centred_box(2., 2., 2.);
    let key = outer.bodies().next().expect("target").0;
    let report = boolean(&mut outer, &inner, BooleanOp::Common)?;
    let next = outer.bodies().next().expect("inside tool").0;
    assert_eq!(report.revisions.body(key)?, Some(next));
    assert_eq!(report.body_sources[&next].targets.len(), 1);
    assert_eq!(report.body_sources[&next].tools.len(), 1);
    Ok(())
}

#[test]
fn an_exclusive_or_keeps_each_body_less_the_other_as_solids_of_their_own() {
    // Two cubes of side 2 sharing a cube of side 1 at a corner.
    let a = placed_box(2., 2., 2., [0., 0., 0.]);
    let b = placed_box(2., 2., 2., [1., 1., 1.]);
    let (result, _) =
        edit_fork(&a, |target| golf_ops::exclusive_or(target, &b)).expect("the cubes overlap");
    assert_eq!(result.validate(), Vec::<Issue>::new());
    assert_eq!(kinds(&result), [ShellKind::Outer, ShellKind::Outer]);
    // vol(A) + vol(B) - 2 vol(A ∩ B).
    let expected = 8. + 8. - 2. * 1.;
    assert!((volume_of(&result) - expected).abs() <= VOLUME * expected);
    assert_eq!(result.faces().count(), 18);
}

/// Each piece's volume and whether it lies in the target and in the tool, in the pieces' order.
fn piece_volumes(pieces: &golf_ops::Pieces) -> Vec<(f64, bool, bool)> {
    pieces
        .pieces
        .iter()
        .map(|piece| {
            let (alone, _) = pieces
                .part
                .fork_bodies(&[piece.body])
                .expect("the piece is a body of the part");
            (volume_of(&alone), piece.in_target, piece.in_tool)
        })
        .collect()
}

/// For each shared pair, the places of its faces' pieces and the point inside its first face.
fn shared_places(pieces: &golf_ops::Pieces) -> Vec<([usize; 2], [f64; 3])> {
    let piece_of = |face| {
        pieces
            .pieces
            .iter()
            .position(|piece| {
                let body = pieces.part.body(piece.body).expect("piece body");
                body.shells().any(|shell| {
                    match pieces
                        .part
                        .shell_record(shell)
                        .expect("piece shell")
                        .contents()
                    {
                        golf_core::part::ShellContents::Faces(members) => {
                            members.iter().any(|member| member.key == face)
                        }
                        _ => false,
                    }
                })
            })
            .expect("a shared face belongs to a piece")
    };
    pieces
        .shared
        .iter()
        .map(|pair| {
            let point = pieces
                .part
                .face(pair.a)
                .expect("shared face")
                .point_inside()
                .expect("the face has a domain")
                .expect("the face has an interior point")
                .1
                .raw();
            (
                [piece_of(pair.a), piece_of(pair.b)],
                [point.x, point.y, point.z],
            )
        })
        .collect()
}

#[test]
fn pieces_of_two_overlapping_boxes_are_each_less_the_other_and_what_they_share()
-> Result<(), OpError> {
    // Two cubes of side 2 sharing a cube of side 1 at a corner.
    let a = placed_box(2., 2., 2., [0., 0., 0.]);
    let b = placed_box(2., 2., 2., [1., 1., 1.]);
    let pieces = golf_ops::pieces(&a, &b)?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let volumes = piece_volumes(&pieces);
    let flags = volumes.iter().map(|&(_, t, u)| (t, u)).collect::<Vec<_>>();
    assert_eq!(flags, [(true, false), (true, true), (false, true)]);
    for ((volume, _, _), expected) in volumes.iter().zip([7., 1., 7.]) {
        assert!((volume - expected).abs() <= VOLUME * expected);
    }
    // The union's volume, 8 + 8 - 1.
    let total = volumes.iter().map(|(volume, _, _)| volume).sum::<f64>();
    assert!((total - 15.).abs() <= VOLUME * 15.);
    // The shared cube's faces at 1 lie on the first piece's walls, those at 2 on the third's.
    let on_plane = |point: [f64; 3]| {
        (0..3)
            .flat_map(|axis| [1., 2.].map(|at| (axis, at)))
            .find(|&(axis, at)| (point[axis] - at).abs() <= golf_core::part::BASE_TOLERANCE)
            .map(|(axis, at)| (axis, at as u8))
            .expect("the face lies on a plane at 1 or 2")
    };
    let mut places = shared_places(&pieces)
        .into_iter()
        .map(|(owners, point)| (owners, on_plane(point)))
        .collect::<Vec<_>>();
    places.sort();
    let mut expected = [([0, 1], 1), ([1, 2], 2)]
        .into_iter()
        .flat_map(|(owners, at)| (0..3).map(move |axis| (owners, (axis, at))))
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(places, expected);
    Ok(())
}

#[test]
fn pieces_of_nested_boxes_are_the_hollow_and_the_inner_box_sharing_its_six_faces()
-> Result<(), OpError> {
    let outer = placed_box(4., 4., 4., [0., 0., 0.]);
    let inner = placed_box(2., 2., 2., [1., 1., 1.]);
    let pieces = golf_ops::pieces(&outer, &inner)?;
    let volumes = piece_volumes(&pieces);
    let flags = volumes.iter().map(|&(_, t, u)| (t, u)).collect::<Vec<_>>();
    assert_eq!(flags, [(true, false), (true, true)]);
    for ((volume, _, _), expected) in volumes.iter().zip([56., 8.]) {
        assert!((volume - expected).abs() <= VOLUME * expected);
    }
    let owners = shared_places(&pieces)
        .into_iter()
        .map(|(owners, _)| owners)
        .collect::<Vec<_>>();
    assert_eq!(owners, [[0, 1]; 6]);
    Ok(())
}

#[test]
fn pieces_of_disjoint_boxes_are_the_boxes_with_no_shared_faces() -> Result<(), OpError> {
    let a = placed_box(2., 2., 2., [0., 0., 0.]);
    let b = placed_box(2., 2., 2., [5., 0., 0.]);
    let pieces = golf_ops::pieces(&a, &b)?;
    let volumes = piece_volumes(&pieces);
    let flags = volumes.iter().map(|&(_, t, u)| (t, u)).collect::<Vec<_>>();
    assert_eq!(flags, [(true, false), (false, true)]);
    for (volume, _, _) in &volumes {
        assert!((volume - 8.).abs() <= VOLUME * 8.);
    }
    assert_eq!(pieces.shared, []);
    Ok(())
}

#[test]
fn pieces_of_boxes_touching_face_to_face_share_the_touching_faces() -> Result<(), OpError> {
    let a = placed_box(2., 2., 2., [0., 0., 0.]);
    let b = placed_box(2., 2., 2., [2., 0., 0.]);
    let pieces = golf_ops::pieces(&a, &b)?;
    let flags = piece_volumes(&pieces)
        .into_iter()
        .map(|(_, t, u)| (t, u))
        .collect::<Vec<_>>();
    assert_eq!(flags, [(true, false), (false, true)]);
    let places = shared_places(&pieces);
    assert_eq!(places.len(), 1);
    assert_eq!(places[0].0, [0, 1]);
    assert!((places[0].1[0] - 2.).abs() <= golf_core::part::BASE_TOLERANCE);
    Ok(())
}

#[test]
fn pieces_refuse_a_sheet_operand() {
    use golf_spaces::Point3;
    let facets =
        golf_facets::FacetBody::new(vec![Point3::ZERO, Point3::X, Point3::Y], vec![[0, 1, 2]])
            .expect("one triangle");
    let sheet = golf_core::part::from_facets(&facets, 0.5).expect("a triangle is a sheet");
    let solid = centred_box(2., 2., 2.);
    assert!(matches!(
        golf_ops::pieces(&sheet, &solid),
        Err(OpError::Unsupported(
            "Boolean operations on a sheet, wire or point"
        ))
    ));
    // A sheet tool slices the solid, which takes no mesh faces.
    assert!(matches!(
        golf_ops::pieces(&solid, &sheet),
        Err(OpError::Unsupported("slicing mesh faces"))
    ));
}

/// The number of faces and sheets of a cookie cut, its faces' total area, and whether each sheet
/// is closed.
fn cookie_cut_measures(target: &Part, tool: &Part, op: BooleanOp) -> (usize, f64, Vec<bool>) {
    let (mut part, _) = target.fork().expect("the part forks");
    let (sheets, record) = golf_ops::cookie_cut(&mut part, tool, op).expect("the Boolean runs");
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // Each face made comes from a face of the target.
    for (made, source) in &record.sources {
        if let golf_core::part::Entity::Face(face) = made
            && part.face_record(*face).is_ok()
        {
            assert!(
                record
                    .sources
                    .iter()
                    .any(|(m, s)| m == made && s.part == record.input),
                "{source:?}"
            );
        }
    }
    assert_eq!(part.bodies().count(), 0);
    assert_eq!(sheets.len(), part.sheets().count());
    let area = part
        .faces()
        .map(|(k, _)| part.face(k).expect("a face").area().expect("a domain"))
        .sum();
    let closed = sheets
        .iter()
        .map(|&sheet| {
            let shell = part.sheet(sheet).expect("a sheet").shell;
            part.shell_record(shell)
                .expect("the sheet's shell")
                .closed_by_face_uses()
        })
        .collect();
    (part.faces().count(), area, closed)
}

#[test]
fn a_cookie_cut_keeps_the_targets_faces_its_boolean_keeps_as_sheets() {
    // Cubes of side 2 sharing a cube of side 1 at a corner.
    let a = placed_box(2., 2., 2., [0., 0., 0.]);
    let b = placed_box(2., 2., 2., [1., 1., 1.]);
    // Outside the tool: three whole faces, and three with a unit square taken from a corner.
    for op in [BooleanOp::Cut, BooleanOp::Fuse] {
        let (faces, area, closed) = cookie_cut_measures(&a, &b, op);
        assert_eq!((faces, closed), (6, vec![false]));
        assert!((area - 21.).abs() <= VOLUME * 21.);
    }
    // Inside it: the three unit squares, which meet at the target's corner.
    let (faces, area, closed) = cookie_cut_measures(&a, &b, BooleanOp::Common);
    assert_eq!((faces, closed), (3, vec![false]));
    assert!((area - 3.).abs() <= VOLUME * 3.);
}

#[test]
fn a_cookie_cut_by_a_tool_apart_keeps_the_whole_target_or_nothing() {
    let a = placed_box(2., 2., 2., [0., 0., 0.]);
    let b = placed_box(2., 2., 2., [5., 0., 0.]);
    for op in [BooleanOp::Cut, BooleanOp::Fuse] {
        let (faces, area, closed) = cookie_cut_measures(&a, &b, op);
        assert_eq!((faces, closed), (6, vec![true]));
        assert!((area - 24.).abs() <= VOLUME * 24.);
    }
    assert_eq!(
        cookie_cut_measures(&a, &b, BooleanOp::Common),
        (0, 0., vec![])
    );
}

#[test]
fn a_cookie_cut_keeps_none_of_a_tool_face_its_boolean_joins_with_a_target_face() {
    // Side by side, so the fuse joins each pair of faces on the planes z = 0, z = 2, y = 0 and
    // y = 2 into one face; the target's face at x = 2 lies on the tool's, facing it, and goes.
    let a = placed_box(2., 2., 2., [0., 0., 0.]);
    let b = placed_box(2., 2., 2., [2., 0., 0.]);
    let (faces, area, closed) = cookie_cut_measures(&a, &b, BooleanOp::Fuse);
    assert_eq!((faces, closed), (5, vec![false]));
    // The face at x = 0 and the target's four 2 by 2 halves of the joined faces.
    let expected = 2. * 2. + 4. * (2. * 2.);
    assert!((area - expected).abs() <= VOLUME * expected);
}

#[test]
fn a_cookie_cut_keeps_only_the_targets_part_of_a_face_its_cut_joins_with_tool_faces() {
    // A 4 by 2 by 2 block with a notch 2 wide and 1 deep across its top, cut by a block over
    // z >= 1. The tool's bottom at z = 1 either side of the notch and the notch's floor make one
    // face of the cut; only the floor, 2 by 2, is the target's.
    let mut a = placed_box(4., 2., 2., [0., 0., 0.]);
    let notch = placed_box(2., 2., 1., [1., 0., 1.]);
    boolean(&mut a, &notch, BooleanOp::Cut).expect("the notch is cut");
    let b = placed_box(4., 2., 4., [0., 0., 1.]);
    let (faces, area, closed) = cookie_cut_measures(&a, &b, BooleanOp::Cut);
    assert_eq!((faces, closed), (6, vec![false]));
    // Below z = 1: the bottom, 4 by 2, two sides 4 by 1, two ends 2 by 1; then the floor.
    let expected = 4. * 2. + 2. * (4. * 1.) + 2. * (2. * 1.) + 2. * 2.;
    assert!((area - expected).abs() <= VOLUME * expected);
}

#[test]
fn a_cookie_cut_keeps_coincident_target_faces_by_the_way_they_face() {
    let a = placed_box(2., 2., 2., [0., 0., 0.]);
    // Flush with the target at x = 0, so the faces at x = 0 and the halves x <= 1 of the faces on
    // y = 0, y = 2, z = 0 and z = 2 lie on the tool's, facing the same way.
    let same = placed_box(1., 2., 2., [0., 0., 0.]);
    let half = 1. * 2.;
    // The cut keeps the face at x = 2 and the four halves x >= 1.
    let (faces, area, closed) = cookie_cut_measures(&a, &same, BooleanOp::Cut);
    assert_eq!((faces, closed), (5, vec![false]));
    let expected = 2. * 2. + 4. * half;
    assert!((area - expected).abs() <= VOLUME * expected);
    // The common part keeps the face at x = 0 and the four halves x <= 1.
    let (faces, area, closed) = cookie_cut_measures(&a, &same, BooleanOp::Common);
    assert_eq!((faces, closed), (5, vec![false]));
    assert!((area - expected).abs() <= VOLUME * expected);
    // The fuse keeps every face, those the tool crosses in two halves.
    let (faces, area, closed) = cookie_cut_measures(&a, &same, BooleanOp::Fuse);
    assert_eq!((faces, closed), (2 + 4 * 2, vec![true]));
    let whole = 6. * 2. * 2.;
    assert!((area - whole).abs() <= VOLUME * whole);
    // Against the target at x = 2, so the faces there lie on each other facing opposite ways.
    let opposite = placed_box(1., 2., 2., [2., 0., 0.]);
    let (faces, area, closed) = cookie_cut_measures(&a, &opposite, BooleanOp::Cut);
    assert_eq!((faces, closed), (6, vec![true]));
    assert!((area - whole).abs() <= VOLUME * whole);
    assert_eq!(
        cookie_cut_measures(&a, &opposite, BooleanOp::Common),
        (0, 0., vec![])
    );
}

#[test]
fn exclusive_or_tracks_both_original_bodies_of_each_placed_piece()
-> Result<(), Box<dyn std::error::Error>> {
    let mut left = placed_box(2., 2., 2., [10., 2., 3.]);
    let right = placed_box(2., 2., 2., [11., 3., 4.]);
    let target = (left.key(), left.bodies().next().expect("one target").0);
    let tool = (right.key(), right.bodies().next().expect("one tool").0);
    let report = golf_ops::exclusive_or(&mut left, &right)?;
    assert_eq!(left.bodies().count(), 2);
    for (key, _) in left.bodies() {
        assert_eq!(report.body_sources[&key].targets, [target]);
        assert_eq!(report.body_sources[&key].tools, [tool]);
    }
    assert!(
        report
            .sources
            .iter()
            .all(|(_, source)| [target.0, tool.0].contains(&source.part))
    );
    Ok(())
}

#[test]
fn rotated_exclusive_or_preserves_both_cut_walls_and_the_separate_tool_body()
-> Result<(), Box<dyn std::error::Error>> {
    use golf_core::part::Entity;
    let frame = Isometry3::from_parts(
        golf_spaces::Vector3::new(103., -207., 47.),
        golf_spaces::Rotation3::from_rotation_z(0.4) * golf_spaces::Rotation3::from_rotation_x(0.3),
    );
    let mut target = common::placed(&centred_box(6., 4., 2.), &frame);
    let mut tool = placed_box(6., 4., 2., [-1., -2., -1.]);
    let separate = placed_box(2., 2., 2., [12., 0., 0.]);
    tool.edit_with_report(|op| golf_ops::apply_gather(op, &[&separate]))?;
    let tool = common::placed(&tool, &frame);
    let wall = |part: &Part, x: f64| {
        let mut matches = part
            .faces()
            .map(|(key, _)| {
                let centre = part
                    .face(key)
                    .expect("fixture face")
                    .centre()
                    .expect("planar centre");
                (key, frame.inverse_transform_point(centre.raw()).x)
            })
            .filter(|(_, at)| (at - x).abs() < golf_core::part::BASE_TOLERANCE);
        let key = matches.next().expect("one face on the wall").0;
        assert!(matches.next().is_none());
        key
    };
    let owner = |part: &Part, face| {
        part.bodies()
            .find(|(_, body)| {
                part.shell_record(body.bounding)
                    .expect("outer shell")
                    .face_keys()
                    .any(|key| key == face)
            })
            .expect("wall owner")
            .0
    };
    let forward = wall(&tool, -1.);
    let reverse = wall(&target, 3.);
    let outside = wall(&tool, 5.);
    let apart = wall(&tool, 12.);
    let target_body = (target.key(), owner(&target, reverse));
    let tool_body = (tool.key(), owner(&tool, forward));
    let apart_body = (tool.key(), owner(&tool, apart));
    let report = golf_ops::exclusive_or(&mut target, &tool)?;
    assert_eq!(target.bodies().count(), 3);
    for (x, original, part) in [
        (-1., forward, tool_body.0),
        (3., reverse, target_body.0),
        (5., outside, tool_body.0),
    ] {
        let face = wall(&target, x);
        let row = &report.body_sources[&owner(&target, face)];
        assert_eq!(row.targets, [target_body]);
        assert_eq!(row.tools, [tool_body]);
        assert!(report.sources.contains(&(
            Entity::Face(face),
            golf_core::part::EntityIdentity {
                part,
                key: Entity::Face(original)
            }
        )));
    }
    let row = &report.body_sources[&owner(&target, wall(&target, 12.))];
    assert!(row.targets.is_empty());
    assert_eq!(row.tools, [apart_body]);
    Ok(())
}

#[test]
fn exclusive_or_rejects_a_report_for_another_reverse_cut_version()
-> Result<(), Box<dyn std::error::Error>> {
    let mut target = placed_box(2., 2., 2., [10., 2., 3.]);
    let tool = placed_box(2., 2., 2., [11., 3., 4.]);
    let (reverse, report) = golf_ops::reverse_cut(&target, &tool)?;
    let other_version = reverse.fork()?.0;
    let before = target.key();
    let result = target.edit_with_report(|operation| {
        golf_ops::apply_exclusive_or(operation, &tool, &other_version, &report)
    });
    assert!(matches!(result, Err(golf_ops::OpError::Invalid(_))));
    assert_eq!(target.key(), before);
    Ok(())
}

#[test]
fn exclusive_or_rejects_a_disjoint_reverse_cut_after_the_target_moves_onto_the_tool()
-> Result<(), Box<dyn std::error::Error>> {
    let mut target = placed_box(2., 2., 2., [-20., 0., 0.]);
    let tool = placed_box(2., 2., 2., [0., 0., 0.]);
    let (reverse, cut) = golf_ops::reverse_cut(&target, &tool)?;
    assert!(cut.history().sources.is_empty());
    let before = target.key();
    let result = target.edit_with_report(|op| {
        op.move_by(&Isometry3::translation(20., 0., 0.))?;
        golf_ops::apply_exclusive_or(op, &tool, &reverse, &cut)
    });
    assert!(matches!(result, Err(OpError::Invalid(_))));
    assert_eq!(target.key(), before);
    Ok(())
}

#[test]
fn exclusive_or_rejects_a_different_tool_with_the_same_topology()
-> Result<(), Box<dyn std::error::Error>> {
    let mut target = placed_box(2., 2., 2., [0., 0., 0.]);
    let tool = placed_box(2., 2., 2., [1., 0., 0.]);
    let other = placed_box(2., 2., 2., [30., 0., 0.]);
    let (reverse, cut) = golf_ops::reverse_cut(&target, &tool)?;
    let before = target.key();
    let result =
        target.edit_with_report(|op| golf_ops::apply_exclusive_or(op, &other, &reverse, &cut));
    assert!(matches!(result, Err(OpError::Invalid(_))));
    assert_eq!(target.key(), before);
    Ok(())
}

#[test]
fn an_exclusive_or_of_a_body_inside_another_is_the_shell_between_them() {
    let outer = placed_box(4., 4., 4., [0., 0., 0.]);
    let inner = placed_box(1., 1., 1., [1., 1., 1.]);
    let (result, _) = edit_fork(&outer, |target| golf_ops::exclusive_or(target, &inner))
        .expect("the inner box is inside");
    assert_eq!(result.validate(), Vec::<Issue>::new());
    let mut found = kinds(&result);
    found.sort_by_key(|k| *k == ShellKind::Void);
    assert_eq!(found, [ShellKind::Outer, ShellKind::Void]);
    let expected = 64. - 1.;
    assert!((volume_of(&result) - expected).abs() <= VOLUME * expected);
}

#[test]
fn fusing_a_prism_to_a_nearly_matching_cylinder_keeps_the_cap_arc_whole() {
    let p = golf_spaces::Point2::new;
    let frame = golf_core::geometry::isometry_from_axes(
        golf_spaces::Point3::ZERO,
        -golf_spaces::Vector3::Y,
        golf_spaces::Vector3::X,
    )
    .expect("orthogonal sketch axes");
    let mut disc = golf_sketch::Sketch::new(golf_sketch::SketchSurface::Plane(
        golf_spaces::Rigid::new(frame).expect("valid test placement"),
    ));
    disc.circle(p(0., 0.), 1.82105);
    let cylinder = prism_of(
        &disc,
        &(frame * Isometry3::translation(0.29991, 4.66984, 0.)),
        3.64213,
    );

    let mut profile = golf_sketch::Sketch::new(golf_sketch::SketchSurface::Plane(
        golf_spaces::Rigid::new(frame).expect("valid test placement"),
    ));
    let a = p(0.44518, 2.85458);
    let b = p(0.29991, 6.4909);
    let c = p(7.58416, 6.4909);
    let d = p(7.4389, 2.85458);
    profile
        .arc_through(a, p(2.11952, 4.74253), b)
        .expect("left arc");
    profile.segment(c, b);
    profile
        .arc_through(c, p(5.76455, 4.74253), d)
        .expect("right arc");
    profile.segment(a, d);
    let prism = prism_of(&profile, &frame, 3.64213);
    let (mut fused, _) = edit_fork(&cylinder, |part| boolean(part, &prism, BooleanOp::Fuse))
        .expect("the cylinder and prism fuse");
    boolean(&mut fused, &cylinder, BooleanOp::Cut).expect("the cylinder cuts back out");
    assert_eq!(fused.edges().count(), 12);
}

#[test]
fn a_pin_and_its_collar_fuse_to_a_plate_with_a_slightly_offset_hole() {
    let p = golf_spaces::Point2::new;
    let mut base = golf_sketch::Sketch::new(golf_sketch::SketchSurface::Plane(
        golf_spaces::Rigid::IDENTITY,
    ));
    let a = p(3.52941, 34.11765);
    let b = p(-3.52941, 34.11765);
    let c = p(-3.52941, -48.23529);
    let d = p(3.52941, -48.23529);
    base.segment(a, b);
    base.segment(b, c);
    base.segment(d, c);
    base.segment(a, d);
    base.circle(p(0., 24.70588), 1.05882);
    let mut plate = prism_of(&base, &Isometry3::IDENTITY, 2.35294);
    // The pin's axis is 0.00001 mm from the hole's axis.
    let underside = Isometry3::from_parts(
        golf_spaces::Point3::new(0., 24.70589, 0.),
        golf_spaces::Rotation3::from_xyzw(1., 0., 0., 0.),
    );
    let mut pin = golf_sketch::Sketch::new(golf_sketch::SketchSurface::Plane(
        golf_spaces::Rigid::new(underside).expect("valid test placement"),
    ));
    pin.circle(p(0., 0.), 1.05882);
    boolean(
        &mut plate,
        &prism_of(&pin, &underside, 4.70588),
        BooleanOp::Fuse,
    )
    .expect("the pin fuses to the plate");
    let mut collar = golf_sketch::Sketch::new(golf_sketch::SketchSurface::Plane(
        golf_spaces::Rigid::new(underside).expect("valid test placement"),
    ));
    collar.circle(p(0., 0.), 1.64706);
    collar.circle(p(0., 0.), 1.05882);
    boolean(
        &mut plate,
        &prism_of(&collar, &underside, 4.70588),
        BooleanOp::Fuse,
    )
    .expect("the collar fuses to the pin and plate");
    assert_eq!(plate.validate(), Vec::<Issue>::new());
}

#[test]
fn a_hole_cut_through_a_block_over_a_slightly_offset_hole_closes_its_faces() {
    let p = golf_spaces::Point2::new;
    let rectangle =
        |sketch: &mut golf_sketch::Sketch, (x0, y0): (f64, f64), (x1, y1): (f64, f64)| {
            sketch.segment(p(x0, y0), p(x1, y0));
            sketch.segment(p(x1, y0), p(x1, y1));
            sketch.segment(p(x1, y1), p(x0, y1));
            sketch.segment(p(x0, y1), p(x0, y0));
        };
    let mut base = golf_sketch::Sketch::new(golf_sketch::SketchSurface::Plane(
        golf_spaces::Rigid::IDENTITY,
    ));
    rectangle(&mut base, (0., -6.66667), (50., 6.66667));
    base.circle(p(20.83333, 0.), 1.875);
    let mut part = prism_of(&base, &Isometry3::IDENTITY, 5.83333);
    let bar = placed_box(29.16667, 5., 4.16667, [0., -2.5, 5.83333]);
    boolean(&mut part, &bar, BooleanOp::Fuse).expect("the bar fuses to the plate");
    // The block's hole, and the cylinder cut through it, are 0.00001 mm from the plate's hole.
    let top = Isometry3::translation(-25.83333, 0., 5.83333);
    let mut block = golf_sketch::Sketch::new(golf_sketch::SketchSurface::Plane(
        golf_spaces::Rigid::new(top).expect("valid test placement"),
    ));
    rectangle(&mut block, (38.33333, -6.66667), (59.16667, 6.66667));
    block.circle(p(46.66667, 0.), 1.875);
    boolean(&mut part, &prism_of(&block, &top, 4.16667), BooleanOp::Fuse)
        .expect("the block fuses to the bar and plate");
    let mut hole = golf_sketch::Sketch::new(golf_sketch::SketchSurface::Plane(
        golf_spaces::Rigid::new(top).expect("valid test placement"),
    ));
    hole.circle(p(46.66667, 0.), 1.875);
    boolean(&mut part, &prism_of(&hole, &top, 4.16667), BooleanOp::Cut)
        .expect("the hole cuts through the bar");
    assert_eq!(part.validate(), Vec::<Issue>::new());
}

#[test]
fn common_with_one_tool_uses_the_union_of_its_overlapping_bodies() {
    let mut tool = centred_box(2., 2., 2.);
    let shifted = moved(centred_box(2., 2., 2.), 1., 0., 0.);
    tool.edit(|op| golf_ops::apply_gather(op, &[&shifted]))
        .expect("two tool bodies");
    let mut target = centred_box(8., 8., 8.);
    boolean(&mut target, &tool, BooleanOp::Common).expect("intersection with the tool union");
    assert_eq!(target.bodies().count(), 1);
    assert!((target.mass_properties().expect("union volume").volume - 12.).abs() < 1e-8);
}

#[test]
fn a_distant_fuse_preserves_overlapping_target_bodies() {
    let mut target = centred_box(2., 2., 2.);
    let shifted = moved(centred_box(2., 2., 2.), 1., 0., 0.);
    target
        .edit(|op| golf_ops::apply_gather(op, &[&shifted]))
        .expect("two target bodies");
    let before = target.snapshot().expect("complete targets");
    let far = moved(centred_box(1., 1., 1.), 10., 0., 0.);
    let report = boolean(&mut target, &far, BooleanOp::Fuse).expect("fuse all bodies");
    assert_eq!(target.bodies().count(), 3);
    assert!((target.mass_properties().expect("union volume").volume - 17.).abs() < 1e-8);
    for (key, _) in before.bodies() {
        assert_eq!(report.body_sources[&key].targets, [(before.key(), key)]);
        assert!(report.body_sources[&key].tools.is_empty());
    }
}

#[test]
fn a_whole_copy_keeps_registered_geometry_outside_its_two_bodies() -> Result<(), OpError> {
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Plane;
    use golf_core::geometry::Surface;
    use golf_core::part::Entity;

    let mut pair = placed_box(1., 1., 1., [0.; 3]);
    let second = placed_box(1., 1., 1., [10., 0., 0.]);
    boolean(&mut pair, &second, BooleanOp::Fuse)?;
    let ((curve, surface), _) = pair.edit(|op| {
        let mut batch = op.batch()?;
        let curve = batch.add_free_curve(Arc::new(Curve::Line(
            Line::new(17.).expect("positive length"),
        )))?;
        let surface = batch.add_surface(Arc::new(Surface::Plane(Plane)))?;
        let result = batch.materialize()?;
        Ok::<_, OpError>((result.curve(curve)?, result.surface(surface)?))
    })?;
    let (copy, report) = golf_ops::scaled(&pair, 1.)?;
    assert_eq!(copy.curves().count(), pair.curves().count());
    assert_eq!(copy.surfaces().count(), pair.surfaces().count());
    for key in [Entity::Curve(curve), Entity::Surface(surface)] {
        assert!(
            report
                .sources
                .iter()
                .any(|(_, s)| s.part == pair.key() && s.key == key)
        );
    }
    let key = pair.bodies().next().expect("first cube").0;
    let (subset, _) = pair.fork_bodies(&[key])?;
    assert!(subset.curve(curve).is_err());
    assert!(subset.surface(surface).is_err());
    Ok(())
}

#[test]
fn shell_selections_skip_sheets_and_edit_only_solid_owners() -> Result<(), OpError> {
    use golf_spaces::Point3;
    let facets =
        golf_facets::FacetBody::new(vec![Point3::ZERO, Point3::X, Point3::Y], vec![[0, 1, 2]])
            .expect("one triangle");
    let mut part = golf_core::part::from_facets(&facets, 0.5)?;
    let (key, record) = part.sheets().next().expect("one sheet");
    let sheet = part
        .shell_record(record.shell)?
        .face_keys()
        .next()
        .expect("sheet face");
    golf_ops::shell(&mut part, 0.2, &[sheet])?;
    let cube = placed_box(3., 3., 3., [10., 0., 0.]);
    part.edit_with_report(|op| op.with_bodies(&[], |op| golf_ops::apply_gather(op, &[&cube])))?;
    let opening = part
        .faces()
        .find(|(key, _)| *key != sheet)
        .expect("box face")
        .0;
    let before = part.key();
    golf_ops::shell(&mut part, 0.2, &[sheet])?;
    assert_eq!(part.key(), before);
    golf_ops::shell(&mut part, 0.2, &[opening, sheet])?;
    assert!(part.sheet(key).is_ok());
    assert!(part.face_record(sheet).is_ok());
    assert!(part.mass_properties()?.volume < 27.);
    Ok(())
}

#[test]
fn a_cut_keeps_the_placed_cylinder_whose_box_alone_meets_the_tool() -> Result<(), OpError> {
    let mut part = moved(centred_cylinder(1., 3.), 7., 5., 0.);
    let changed = moved(centred_box(1., 1., 1.), 9.6, 6.6, 0.);
    part.edit_with_report(|op| golf_ops::apply_gather(op, &[&changed]))?;
    let original = part.snapshot()?;
    let (key, body) = original.bodies().next().expect("cylinder");
    let face = original
        .shell_record(body.bounding)?
        .face_keys()
        .next()
        .expect("cylinder face");
    let domain = original.face(face)?.domain().expect("cylinder domain");
    let tool = moved(centred_cylinder(1., 3.), 8.6, 6.6, 0.);
    let report = boolean(&mut part, &tool, BooleanOp::Cut)?;
    assert!(std::ptr::eq(part.body(key)?, body));
    assert_eq!(part.body(key)?.placement, body.placement);
    assert!(std::sync::Arc::ptr_eq(
        &domain,
        &part.face(face)?.domain().expect("retained domain")
    ));
    assert_eq!(report.body_sources[&key].targets, [(original.key(), key)]);
    assert!(report.body_sources[&key].tools.is_empty());
    assert!(report.body_sources.values().any(|r| !r.tools.is_empty()));
    Ok(())
}

#[test]
fn disjoint_cylinder_enclosures_keep_the_compound_version_and_cached_bounds() -> Result<(), OpError>
{
    let mut target = centred_cylinder(1., 3.);
    let sibling = moved(centred_cylinder(1., 3.), 20., 0., 0.);
    target.edit_with_report(|op| golf_ops::apply_gather(op, &[&sibling]))?;
    let input = target.key();
    let bounds = target.bounds().expect("valid compound bounds");
    assert!(target.holds_bounds());
    let tool = moved(centred_cylinder(1., 3.), 1.6, 1.6, 0.);
    let record = boolean(&mut target, &tool, BooleanOp::Cut)?;
    assert_eq!(target.key(), input);
    assert!(target.holds_bounds());
    assert_eq!(target.bounds().expect("retained compound bounds"), bounds);
    for (key, _) in target.bodies() {
        assert_eq!(record.body_sources[&key].targets, [(input, key)]);
        assert!(record.body_sources[&key].tools.is_empty());
    }
    Ok(())
}

#[test]
fn separate_cylinder_joins_keep_each_target_frame_and_the_containing_target() -> Result<(), OpError>
{
    let mut tools = centred_cylinder(1., 2.);
    let second = moved(centred_cylinder(1., 2.), 1.6, 1.6, 0.);
    tools.edit_with_report(|op| golf_ops::apply_gather(op, &[&second]))?;
    for contained in [false, true] {
        let mut target = moved(centred_box(0.7, 0.7, 0.7), 0., 0., -1.);
        let sibling = if contained {
            moved(centred_cylinder(1.05, 2.1), 1.6, 1.6, 0.)
        } else {
            moved(centred_box(0.7, 0.7, 0.7), 1.6, 1.6, -1.)
        };
        target.edit_with_report(|op| golf_ops::apply_gather(op, &[&sibling]))?;
        let before = target.snapshot()?;
        let history = boolean(&mut target, &tools, BooleanOp::Fuse)?;
        assert_eq!(target.bodies().count(), 2);
        for ((old_key, original), (tool_key, _)) in before.bodies().zip(tools.bodies()) {
            let (key, joined) = target
                .bodies()
                .find(|(key, _)| history.body_sources[key].targets == [(before.key(), old_key)])
                .expect("one output per target");
            assert_eq!(history.body_sources[&key].tools, [(tools.key(), tool_key)]);
            assert_eq!(joined.placement, original.placement);
            if contained && original.placement.rigid().translation().x > 1. {
                assert_eq!(key, old_key);
                assert!(std::ptr::eq(joined, original));
                for face in before.shell_record(original.bounding)?.face_keys() {
                    assert!(std::ptr::eq(
                        before.face_record(face)?,
                        target.face_record(face)?
                    ));
                }
            } else {
                assert_ne!(key, old_key);
            }
        }
    }
    Ok(())
}

#[test]
fn a_fuse_preserves_interleaved_original_body_sources_in_either_role() -> Result<(), OpError> {
    let cubes = [20., 30., 21., 40.].map(|x| moved(centred_box(2., 2., 2.), x, 0., 0.));
    let [mut compound, b, c, d] = cubes;
    compound.edit_with_report(|op| golf_ops::apply_gather(op, &[&b, &c, &d]))?;
    let stock = moved(centred_box(32., 10., 10.), 30., 0., 0.);
    for (target, tool) in [(&compound, &stock), (&stock, &compound)] {
        let (mut result, _) = target.fork()?;
        let inputs = |part: &Part| {
            part.bodies()
                .map(|(key, _)| (part.key(), key))
                .collect::<Vec<_>>()
        };
        let targets = inputs(&result);
        let tools = inputs(tool);
        let record = boolean(&mut result, tool, BooleanOp::Fuse)?;
        assert_eq!(record.body_sources.len(), 1);
        let key = result.bodies().next().expect("the joined body").0;
        assert_eq!(record.body_sources[&key].targets, targets);
        assert_eq!(record.body_sources[&key].tools, tools);
    }
    Ok(())
}

/// A crescent cut from a cylinder on another's rim, fused back onto it, wherever round the rim it
/// is: at a half turn its inner face's inside point lies on the cylinder's seam.
#[test]
fn crescent_fused_back_onto_its_cylinder_round_the_rim() {
    let big = || {
        golf_ops::cylinder(10., 10.)
            .expect("the cylinder is valid")
            .0
    };
    for angle in [0., FRAC_PI_2, PI] {
        let (s, c) = f64::sin_cos(angle);
        let mut crescent = moved(
            golf_ops::cylinder(6., 10.)
                .expect("the cylinder is valid")
                .0,
            10. * c,
            10. * s,
            0.,
        );
        boolean(&mut crescent, &big(), BooleanOp::Cut).expect("the crescent is cut");
        let mut fused = big();
        boolean(&mut fused, &crescent, BooleanOp::Fuse).expect("the crescent fuses back on");
        // The two caps, the large side outside the small cylinder and the small side outside the
        // large one; a cap's two arcs and the two lines where the sides meet.
        assert_eq!(fused.faces().count(), 4, "faces at {angle}");
        assert_eq!(fused.edges().count(), 6, "edges at {angle}");
    }
}

/// A prism `height` tall on a D: a rectangle from `x = -length` to 0 and from `y = -r` to `r`, with
/// a half circle of radius `r` about the origin on its right side.
fn rounded_end(r: f64, length: f64, height: f64) -> Part {
    let p = golf_spaces::Point2::new;
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.segment(p(-length, -r), p(0., -r));
    sketch.arc(p(0., 0.), p(0., -r), PI).expect("a half turn");
    sketch.segment(p(0., r), p(-length, r));
    sketch.segment(p(-length, r), p(-length, -r));
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, height)
        .expect("the outline extrudes")
        .0
}

#[test]
fn a_rounded_end_and_its_copy_moved_a_little_along_it_cut_each_other_to_a_slab_and_a_crescent() {
    // The half circle of one leaves the other's straight sides tangent and runs within d² / 2r,
    // just within reach, of them until the other's half circle begins. Either side of that sliver
    // lies on the other, so the crescent ends where the other's half circle begins.
    let (r, d) = (25., 0.01);
    let part = rounded_end(r, 10., 1.);
    let tool = common::placed(&part, &Isometry3::translation(d, 0., 0.));
    let moved = d * d / (2. * r);
    let (cut, _) =
        edit_fork(&part, |target| boolean(target, &tool, BooleanOp::Cut)).expect("the slab is cut");
    check_within(&cut, 2. * r * d, moved, 6, 12);
    let (shared, _) = edit_fork(&part, |target| boolean(target, &tool, BooleanOp::Common))
        .expect("the copies share");
    let whole = 10. * 2. * r + PI * r * r / 2.;
    check_within(&shared, whole - 2. * r * d, moved, 6, 12);
    let (back, _) = edit_fork(&tool, |target| boolean(target, &part, BooleanOp::Cut))
        .expect("the crescent is cut");
    check_within(&back, 2. * r * d, moved, 4, 6);
    let (shared, _) = edit_fork(&tool, |target| boolean(target, &part, BooleanOp::Common))
        .expect("the copies share");
    check_within(&shared, whole - 2. * r * d, moved, 6, 12);
}

/// [`rounded_end`] of radius 30, its straight sides 120 long, cut to a wedge as ctc_04's lugs are:
/// under a slope at 22° that runs from the round end's tip at the bottom to the far end at the top.
fn sloped_rounded_end() -> Part {
    let (r, length) = (30., 120.);
    let slope = 22f64.to_radians();
    let part = rounded_end(r, length, (r + length) * slope.tan());
    // Under the plane z = (r - x) tan(slope), through the tip's bottom and the far end's top.
    let under = common::placed(
        &placed_box(800., 200., 400., [-400., -100., -400.]),
        &Isometry3::from_parts(
            golf_spaces::Vector3::new(r, 0., 0.),
            golf_spaces::Rotation3::from_rotation_y(slope),
        ),
    );
    edit_fork(&part, |target| boolean(target, &under, BooleanOp::Cut))
        .expect("the slope cuts the end")
        .0
}

#[test]
fn a_sloped_rounded_end_and_its_copy_moved_a_little_along_it_cut_and_share() {
    // Moved d away from its tip, the copy's half circle runs within d² / 2r (1.7e-6 at d = 0.01) of
    // the straight sides from where they leave the end's, as for the upright end above; but the
    // slope crosses the copy's half circle there, which a section marks, and that section says the
    // sliver of the copy's side is inside the end, as it is within reach. It lies on the end's
    // side, as the sliver's other side lies on the copy's. The cut is the crescent at the tip,
    // over the slope.
    let (r, length) = (30., 120.);
    let tan = 22f64.to_radians().tan();
    let height = (r + length) * tan;
    let part = sloped_rounded_end();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    // The faces and edges of the cut and the common part, each way round: the other way, the cut
    // is the copy's far end and the strip under its slope.
    let counts = [[(4, 6), (5, 9)], [(6, 14), (5, 9)]];
    for d in [0.01, 0.001] {
        let crescent =
            2. * r * d * (height - r * tan) + tan * d * PI * r * r / 2. - tan * d * d * r;
        let tool = common::placed(&part, &Isometry3::translation(-d, 0., 0.));
        for (way, (target, tool)) in [(&part, &tool), (&tool, &part)].into_iter().enumerate() {
            let wanted = [
                (BooleanOp::Cut, crescent),
                (BooleanOp::Common, whole - crescent),
            ];
            let [cut, shared] = [0, 1].map(|k| {
                let ((op, volume), (faces, edges)) = (wanted[k], counts[way][k]);
                let (result, _) = edit_fork(target, |target| boolean(target, tool, op))
                    .unwrap_or_else(|e| panic!("{op:?} at {d}, way {way}, fails: {e}"));
                check_within(&result, volume, d * d / (2. * r), faces, edges);
                result
                    .mass_properties()
                    .expect("every face has a domain")
                    .volume
            });
            // Each face is measured out to its edges' curves, so the strips between the faces
            // either side of an edge within reach of the other part, d² / 2r wide, are not lost.
            assert!(
                (cut + shared - whole).abs() <= CLOSED_PARTS * whole,
                "at {d}, way {way}, the cut {cut} and common part {shared} are not the end"
            );
        }
    }
}

#[test]
fn a_rounded_end_and_its_copy_moved_past_reach_along_it_cut_each_other_to_a_slab_and_a_wedge() {
    // As above, but d² / 2r is past reach, so the sliver between the half circle of one and the
    // straight sides of the other is a thin wedge of the result.
    let (r, d) = (25., 0.012);
    let part = rounded_end(r, 10., 1.);
    let tool = common::placed(&part, &Isometry3::translation(d, 0., 0.));
    let whole = 10. * 2. * r + PI * r * r / 2.;
    for (target, tool) in [(&part, &tool), (&tool, &part)] {
        let (cut, _) = edit_fork(target, |target| boolean(target, tool, BooleanOp::Cut))
            .expect("the copies cut");
        let (shared, _) = edit_fork(target, |target| boolean(target, tool, BooleanOp::Common))
            .expect("the copies share");
        check(&cut, 2. * r * d, 6, 12);
        check(&shared, whole - 2. * r * d, 6, 12);
    }
}

/// A prism `height` tall on the cusp between the lines `y = 0` and `x = r` and the arc of radius `r`
/// about `(0, r)`, which leaves `y = 0` tangent at the origin and meets `x = r` tangent at `(r, r)`.
fn cusp(r: f64, height: f64) -> Part {
    let p = golf_spaces::Point2::new;
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.segment(p(0., 0.), p(r, 0.));
    sketch.segment(p(r, 0.), p(r, r));
    sketch
        .arc(p(0., r), p(r, r), -FRAC_PI_2)
        .expect("a quarter turn");
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, height)
        .expect("the outline extrudes")
        .0
}

#[test]
fn a_cusp_and_its_copy_moved_a_little_cut_each_other_to_a_crescent_without_its_tip() {
    // Moved d along x, the copy's tip lies within d² / 2r, within reach, of the arc, so the arc and
    // the line it leaves are split at one point there, which pinches off the cusp's tip: a part d
    // long and at most d² / 2r wide. It is left out with the faces either side of the cusp's edge
    // up to there, so the crescent between the two arcs ends in one edge at the copy's tip, a
    // little off the arc. Moved d along y, the same happens at the cusp at (r, r).
    let (r, h) = (25., 10.);
    // The area under a circle of radius r about the origin, from 0 to x.
    let under = |x: f64| (x * (r * r - x * x).sqrt() + r * r * (x / r).asin()) / 2.;
    let part = cusp(r, h);
    for d in [0.01, 0.001] {
        let moved = d * d / (2. * r);
        let tip = r * d - under(d);
        let crescent = h * (under(r - d) - under(r) + under(d));
        let slab = h * (r * d - under(r) + under(r - d));
        let shared = h * (r * r * (1. - PI / 4.) - tip) - crescent;
        // Each as a volume, how far its faces may have moved, and its faces and edges.
        let crescent = (crescent, moved, 5, 9);
        let slab = (slab, 0., 6, 12);
        for (along, [cut, back]) in [([d, 0.], [crescent, slab]), ([0., d], [slab, crescent])] {
            let tool = common::placed(&part, &Isometry3::translation(along[0], along[1], 0.));
            for (target, tool, (volume, off, faces, edges)) in
                [(&part, &tool, cut), (&tool, &part, back)]
            {
                let (result, _) = edit_fork(target, |target| boolean(target, tool, BooleanOp::Cut))
                    .unwrap_or_else(|e| panic!("the cut at {along:?} fails: {e}"));
                check_within(&result, volume, off, faces, edges);
                let (result, _) =
                    edit_fork(target, |target| boolean(target, tool, BooleanOp::Common))
                        .unwrap_or_else(|e| panic!("the common at {along:?} fails: {e}"));
                check(&result, shared, 5, 9);
            }
        }
    }
}

#[test]
fn a_cusp_against_a_taller_slab_and_its_copy_moved_a_little_cut_each_other_without_its_tip() {
    // The cusp stands against a slab's side, which carries on tangent into its arc below its top
    // and rises above it. Moved d along x, the tip of its top is pinched off as above: it is left
    // out, and its two sides are one edge, between the slab's side and the arc.
    let (r, h) = (25., 10.);
    let (back, depth, height) = (10., 5., 20.);
    let under = |x: f64| (x * (r * r - x * x).sqrt() + r * r * (x / r).asin()) / 2.;
    let slab = placed_box(back + r, depth, height, [-back, -depth, 0.]);
    let (part, _) = edit_fork(&cusp(r, h), |target| {
        boolean(target, &slab, BooleanOp::Fuse)
    })
    .expect("the cusp stands against the slab");
    let whole = (back + r) * depth * height + h * r * r * (1. - PI / 4.);
    for d in [0.01, 0.001] {
        let moved = d * d / (2. * r);
        let tip = h * (r * d - under(d));
        let crescent = h * (under(r - d) - under(r) + under(d));
        let slab = h * (r * d - under(r) + under(r - d));
        // For each way the copy is moved, with the part and then the copy as the target: the
        // volume of the cut and the common part, each with how far its faces may have moved, and
        // its faces and edges. With the part as the target, the common part keeps the strip of
        // its arc beside the copy's side, within d² / 2r of it, as a face of its own.
        let end = d * depth * height;
        let side = d * (back + r) * height;
        let shared = whole - end - crescent - tip;
        let cases = [
            (
                [d, 0.],
                [
                    [(end + crescent, moved, 11, 21), (shared, moved, 9, 21)],
                    [(end + slab, 0., 8, 18), (shared, 0., 8, 18)],
                ],
            ),
            (
                [0., d],
                [
                    [(side, 0., 6, 12), (whole - side, 0., 8, 18)],
                    [
                        (side - slab + crescent, moved, 10, 23),
                        (whole - side, 0., 8, 18),
                    ],
                ],
            ),
        ];
        for (along, expected) in cases {
            let tool = common::placed(&part, &Isometry3::translation(along[0], along[1], 0.));
            for ((target, tool), ops) in [(&part, &tool), (&tool, &part)].into_iter().zip(expected)
            {
                for (op, (volume, off, faces, edges)) in
                    [BooleanOp::Cut, BooleanOp::Common].into_iter().zip(ops)
                {
                    let (result, _) = edit_fork(target, |target| boolean(target, tool, op))
                        .unwrap_or_else(|e| panic!("{op:?} at {along:?} fails: {e}"));
                    check_within(&result, volume, off, faces, edges);
                }
            }
        }
    }
}

/// A disc 80 across and 10 thick, from z = 0, with a recess 60 across under it: 3 deep at its wall,
/// its roof a shallow cone up to a flat 2 deep at the middle.
fn disc_with_a_coned_recess() -> Part {
    let p = golf_spaces::Point2::new;
    let flat = 30. - 1. / 10f64.to_radians().tan();
    let mut outline = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    outline.polygon(&[p(0., -1.), p(30., -1.), p(30., 3.), p(flat, 2.), p(0., 2.)]);
    let region = golf_sketch::regions(&golf_sketch::wires(&outline, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    // Sketch x along the world's x, sketch y up the world's z.
    let upright = golf_core::geometry::isometry_from_axes(
        golf_spaces::Point3::ZERO,
        -golf_spaces::Vector3::Y,
        golf_spaces::Vector3::X,
    )
    .expect("the axes are square");
    let up = golf_ops::Axis {
        origin: golf_spaces::Point2::ZERO,
        direction: golf_spaces::Vector2::Y,
    };
    let recess = golf_ops::revolve(&region, &upright, up, core::f64::consts::TAU)
        .expect("the outline revolves")
        .0;
    let disc = golf_ops::cylinder(40., 10.)
        .expect("the cylinder is valid")
        .0;
    edit_fork(&disc, |target| boolean(target, &recess, BooleanOp::Cut))
        .expect("the recess is cut")
        .0
}

#[test]
fn a_disc_with_a_coned_recess_and_its_copy_moved_a_little_across_it_cut_and_share() {
    // Where the walls cross, the copy's cone leaves the edge between the wall and the cone at
    // d tan 10° / 30 rad, 5.9e-5 at d = 0.01, less than a fitted pcurve's tangent is known to, and
    // turns back towards it. The cut and the common part add up to the disc, and the cut is the
    // same either way round.
    let part = disc_with_a_coned_recess();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    for d in [0.01, 0.001] {
        let tool = common::placed(&part, &Isometry3::translation(d, 0., 0.));
        let [cut, back] = [(&part, &tool), (&tool, &part)].map(|(target, tool)| {
            let [cut, shared] = [BooleanOp::Cut, BooleanOp::Common].map(|op| {
                edit_fork(target, |target| boolean(target, tool, op))
                    .unwrap_or_else(|e| panic!("{op:?} at {d} fails: {e}"))
                    .0
            });
            let volume = |result: &Part| {
                result
                    .mass_properties()
                    .expect("every face has a domain")
                    .volume
            };
            check(&shared, whole - volume(&cut), 13, 20);
            check(&cut, volume(&cut), 12, 18);
            volume(&cut)
        });
        // Each cut is measured over faces as large as the disc's, so to within its share of the
        // disc.
        assert!(
            (cut - back).abs() <= VOLUME * whole,
            "the cuts are {cut} and {back}"
        );
    }
}

#[test]
fn a_disc_with_a_coned_recess_and_its_copy_moved_a_little_along_its_seam_cut_and_share() {
    // Moved 0.01 along y, the crescent between the edge atop the cone and the copy's cone ends
    // 0.005 past the cone's seam: there the copy's cone leaves the edge at 5.9e-5 rad and is 2.9e-7
    // below it at the seam, within reach of it all the way, and turns towards it by 4e-10 per unit
    // more. The angle, not the turn, says which side of the edge it runs. The copy's rim passes
    // 1.25e-6 from the rim's seam vertex, where the cut ends the copy's rim and the common part
    // does not: the pcurves stay where they are, so the cut and the common part add up to the
    // disc, and the disc is round, so the cut is the one along x.
    //
    // Moved 0.001, the rims cross 0.0005 from either part's seam vertex at 2.5e-5 rad, within
    // reach of each other for 0.08 either side: the walls' crossing ends there, not at a seam
    // vertex. On the cone, the crescent under its top edge runs from the seam to 0.0005 short of
    // the crossing opposite, past the window's side, and is 2.9e-9 wide there: the piece beyond
    // the side is part of it, and the copy's cone, not the edge, bounds the region below it.
    let part = disc_with_a_coned_recess();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let volume = |result: &Part| {
        result
            .mass_properties()
            .expect("every face has a domain")
            .volume
    };
    // The shift, and the numbers of edges of the common part and of the cut.
    for (d, [shared_edges, cut_edges]) in [(0.01, [23, 23]), (0.001, [22, 24])] {
        let cut_by = |target: &Part, tool: &Part, op| {
            edit_fork(target, |target| boolean(target, tool, op))
                .unwrap_or_else(|e| panic!("{op:?} at {d} fails: {e}"))
                .0
        };
        let tool = common::placed(&part, &Isometry3::translation(0., d, 0.));
        let [cut, back] = [(&part, &tool), (&tool, &part)].map(|(target, tool)| {
            let [cut, shared] =
                [BooleanOp::Cut, BooleanOp::Common].map(|op| cut_by(target, tool, op));
            check(&shared, whole - volume(&cut), 13, shared_edges);
            check(&cut, volume(&cut), 12, cut_edges);
            volume(&cut)
        });
        let along_x = volume(&cut_by(
            &part,
            &common::placed(&part, &Isometry3::translation(d, 0., 0.)),
            BooleanOp::Cut,
        ));
        // Each cut is measured over faces as large as the disc's, so to within its share of the
        // disc.
        assert!(
            (cut - back).abs() <= VOLUME * whole,
            "the cuts at {d} are {cut} and {back}"
        );
        assert!(
            (cut - along_x).abs() <= VOLUME * whole,
            "the cut at {d} is {cut} and along x {along_x}"
        );
    }
}
/// A plate 400 by 225 and 50 thick, under z = 0, with a notch out of one corner whose inside
/// corner is rounded to 25, on a block 150 by 100 under the notch's wall; the two edges where the
/// block's sides meet the plate's underside are rounded to 10. The wall, the block's side below it
/// and the R25 corner's end are tangent along x = 250, y = 150, from z = 0 down to the R10
/// rounding's tangent line at z = -60.
fn plate_on_a_rounded_foot() -> Part {
    let p = golf_spaces::Point2::new;
    let mut plan = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    plan.segment(p(0., 0.), p(400., 0.));
    plan.segment(p(400., 0.), p(400., 225.));
    plan.segment(p(400., 225.), p(250., 225.));
    plan.segment(p(250., 225.), p(250., 150.));
    plan.arc(p(225., 150.), p(250., 150.), -FRAC_PI_2)
        .expect("a quarter turn");
    plan.segment(p(225., 125.), p(0., 125.));
    plan.segment(p(0., 125.), p(0., 0.));
    let region = golf_sketch::regions(&golf_sketch::wires(&plan, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    let plate = golf_ops::extrude(&region, &Isometry3::translation(0., 0., -50.), 50.)
        .expect("the plate extrudes")
        .0;
    let foot = placed_box(150., 100., 50., [250., 125., -100.]);
    let (mut part, _) = edit_fork(&plate, |target| boolean(target, &foot, BooleanOp::Fuse))
        .expect("the foot joins the plate");
    let at = |q: golf_spaces::Point3, x: f64, y: f64| {
        (q.x - x).abs() < 1e-9 && (q.y - y).abs() < 1e-9 && (q.z + 50.).abs() < 1e-9
    };
    let inside = part
        .edges()
        .filter(|(_, rec)| {
            let ends = rec
                .ends()
                .map(|v| part.vertex(v).expect("the vertex exists").point_local());
            ends.iter().any(|&q| at(q, 250., 125.))
                && ends.iter().any(|&q| at(q, 400., 125.) || at(q, 250., 150.))
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    assert_eq!(inside.len(), 2);
    golf_ops::fillet(&mut part, &inside, 10.).expect("the foot's inside edges round");
    part
}

#[test]
fn a_plate_on_a_rounded_foot_and_its_copy_moved_a_little_cut_and_share() {
    // Moved along y, the wall's tangent edge lies within d^2 / 50 of the copy's R25 corner (2e-6
    // at d = 0.01) all the way down, and runs sqrt(20 * d^2 / 50) = 0.0063 at d = 0.01 past the
    // bottom of the corner's face, onto the copy's R10 rounding, which it also lies within reach
    // of there: it crosses the edge between them 2e-6 from it, where it leaves the one face for
    // the other. Each line along x or y crosses the plate once, so a cut takes d times the
    // plate's area seen along the move; the faces beside the tangent edges are within d^2 / 50 of
    // the other part's, which the volumes may be off by over the result's area.
    let part = plate_on_a_rounded_foot();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let rounding = 100. - 25. * PI;
    // The move, the area seen along it, and the faces and edges of: the cut, the common part,
    // the cut the other way round and its common part.
    let cases = [
        (
            [0., 0.01],
            27500. + rounding,
            [(15, 31), (13, 32), (14, 31), (15, 37)],
        ),
        (
            [0., 0.001],
            27500. + rounding,
            [(14, 29), (15, 37), (14, 31), (15, 37)],
        ),
        (
            [0.01, 0.],
            16250. + rounding,
            [(19, 42), (14, 35), (9, 21), (13, 32)],
        ),
        (
            [0.001, 0.],
            16250. + rounding,
            [(18, 41), (16, 40), (9, 21), (13, 32)],
        ),
    ];
    for (along, seen, counts) in cases {
        let d = along[0] + along[1];
        let off = d * d / 50.;
        let tool = common::placed(&part, &Isometry3::translation(along[0], along[1], 0.));
        let ways = [(&part, &tool), (&tool, &part)];
        for (way, (target, tool)) in ways.into_iter().enumerate() {
            for (k, (op, volume)) in [
                (BooleanOp::Cut, d * seen),
                (BooleanOp::Common, whole - d * seen),
            ]
            .into_iter()
            .enumerate()
            {
                let (result, _) = edit_fork(target, |target| boolean(target, tool, op))
                    .unwrap_or_else(|e| panic!("{op:?} at {along:?}, way {way}, fails: {e}"));
                let (faces, edges) = counts[2 * way + k];
                check_within(&result, volume, off, faces, edges);
            }
        }
    }
}

/// A plate 200 square and 50 thick, under z = 0, with a hexagonal boss 100 across its flats and 50
/// high on it, flats at x = ±50, rounded to 5 where it meets the plate: the roundings of each two
/// sides meet in a mitre, which reaches the plate at a corner 5.77 out from the boss's.
fn plate_with_a_rounded_hexagonal_boss() -> Part {
    let p = golf_spaces::Point2::new;
    let region = |sketch: &golf_sketch::Sketch| {
        golf_sketch::regions(&golf_sketch::wires(sketch, 1e-9).expect("valid"))
            .pop()
            .expect("the outline bounds a region")
    };
    let r = 100. / 3f64.sqrt();
    let mut hexagon = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    hexagon.polygon(
        &(0..6)
            .map(|k| {
                let a = (30. + 60. * f64::from(k)).to_radians();
                p(r * a.cos(), r * a.sin())
            })
            .collect::<Vec<_>>(),
    );
    let mut square = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    square.polygon(&[
        p(-100., -100.),
        p(100., -100.),
        p(100., 100.),
        p(-100., 100.),
    ]);
    let boss = golf_ops::extrude(&region(&hexagon), &Isometry3::IDENTITY, 50.)
        .expect("the boss extrudes")
        .0;
    let plate = golf_ops::extrude(&region(&square), &Isometry3::translation(0., 0., -50.), 50.)
        .expect("the plate extrudes")
        .0;
    let (mut part, _) = edit_fork(&plate, |target| boolean(target, &boss, BooleanOp::Fuse))
        .expect("the boss joins the plate");
    let root = part
        .edges()
        .filter(|(_, rec)| {
            rec.ends().iter().all(|&v| {
                let q = part.vertex(v).expect("the vertex exists").point_local();
                q.z.abs() < 1e-9 && q.x.hypot(q.y) < 100.
            })
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    assert_eq!(root.len(), 6);
    golf_ops::fillet(&mut part, &root, 5.).expect("the boss's root rounds");
    part
}

#[test]
fn a_rounded_hexagonal_boss_and_its_copy_moved_a_little_cut_and_share() {
    // Moved 0.001 along x, the copy's rounding on the flat at x = -50 meets the plate 0.001 inside
    // the boss's, within 1e-7 of the boss's rounding, and so do those on the slanted sides, 0.0005
    // inside. At the mitre's corner where the slanted sides meet, the copy's line along the plate
    // crosses the boss's line at 60°, runs 0.0006 over the boss's rounding on that side, crosses
    // the mitre 2.5e-8 above the plate and runs on over the rounding beside it, within reach of
    // it. The stretch over the first rounding is a section of it, as the rest is of the second.
    // Moved 0.01, the copy's line lies 2.5e-6 above the rounding past the mitre, out of reach:
    // the stretch is no section, and the roundings' crossing bounds the regions instead. The strip
    // of the rounding between the mitre and that crossing is 0.005 wide, and its mesh cannot split
    // the chords along the mitre: the rounding across the mitre must not split them either.
    let part = plate_with_a_rounded_hexagonal_boss();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let volume = |result: &Part| {
        result
            .mass_properties()
            .expect("every face has a domain")
            .volume
    };
    // The move, and the faces and edges of the cut and of the common part.
    let cases = [
        ([0.01, 0.], [(24, 52), (19, 42)]),
        ([0., 0.01], [(20, 42), (19, 42)]),
        ([0.001, 0.], [(23, 51), (24, 55)]),
        ([0., 0.001], [(19, 40), (23, 51)]),
    ];
    for (along, [(cut_faces, cut_edges), (shared_faces, shared_edges)]) in cases {
        let tool = common::placed(&part, &Isometry3::translation(along[0], along[1], 0.));
        let [cut, back] = [(&part, &tool), (&tool, &part)].map(|(target, tool)| {
            let [cut, shared] = [BooleanOp::Cut, BooleanOp::Common].map(|op| {
                edit_fork(target, |target| boolean(target, tool, op))
                    .unwrap_or_else(|e| panic!("{op:?} at {along:?} fails: {e}"))
                    .0
            });
            check(&shared, whole - volume(&cut), shared_faces, shared_edges);
            check(&cut, volume(&cut), cut_faces, cut_edges);
            volume(&cut)
        });
        assert!(
            (cut - back).abs() <= VOLUME * cut,
            "the cuts at {along:?} are {cut} and {back}"
        );
    }
}

/// A disc 113.5 across and 17.3 thick, under z = 0, with a port 6.35 across bored into its rim
/// along -y, from the rim's tangent plane at y = 56.74 to a flat bottom at y = 44.04, its axis at
/// x = 10.31, z = -10.97: the spectrometer flange's larger port.
fn disc_with_a_port() -> Part {
    let p = golf_spaces::Point2::new;
    let inch = 25.4;
    let (r_out, t) = (4.468 * inch / 2., 0.68 * inch);
    let (x, drop, radius, h) = (0.406 * inch, 0.432 * inch, inch / 8., inch / 2.);
    let disc = moved(
        golf_ops::cylinder(r_out, t)
            .expect("the cylinder is valid")
            .0,
        0.,
        0.,
        -t,
    );
    let mut outline = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    outline.polygon(&[p(0., -h), p(radius, -h), p(radius, h), p(0., h)]);
    let region = golf_sketch::regions(&golf_sketch::wires(&outline, 1e-9).expect("valid"))
        .pop()
        .expect("the outline bounds a region");
    // Sketch x along the world's x, sketch y along the world's y.
    let placed = golf_core::geometry::isometry_from_axes(
        golf_spaces::Point3::new(x, r_out, -drop),
        golf_spaces::Vector3::Z,
        golf_spaces::Vector3::X,
    )
    .expect("the axes are square");
    let along = golf_ops::Axis {
        origin: golf_spaces::Point2::ZERO,
        direction: golf_spaces::Vector2::Y,
    };
    let port = golf_ops::revolve(&region, &placed, along, core::f64::consts::TAU)
        .expect("the outline revolves")
        .0;
    edit_fork(&disc, |target| boolean(target, &port, BooleanOp::Cut))
        .expect("the port is cut")
        .0
}

#[test]
fn a_disc_with_a_port_and_its_copy_moved_a_little_across_it_cut_and_share() {
    // Moved 0.001 along x, the port's wall and the copy's meet along two lines at 3e-4 rad, at
    // its top and bottom, and where the copy's wall meets the rim, it leaves the port's wall at
    // that angle too: the line along the bottom and that curve end on the rim's edge round the
    // port 6.7e-5 apart, the one crossing found twice. The edge stays within 1.8e-7 of the copy's
    // wall between them, as the chord between their points shows, though its tangents spread
    // too far over the edge's leaf there to show it: the two ends are one point.
    let part = disc_with_a_port();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let volume = |result: &Part| {
        result
            .mass_properties()
            .expect("every face has a domain")
            .volume
    };
    // The move, and the faces and edges of the cut and the common part, each way round.
    let cases = [
        ([0.001, 0.], [[(8, 12), (7, 13)], [(7, 14), (7, 13)]]),
        ([0., 0.001], [[(4, 8), (6, 8)], [(8, 12), (6, 8)]]),
        ([0.01, 0.], [[(8, 12), (7, 13)], [(7, 14), (7, 13)]]),
        ([0., 0.01], [[(4, 8), (6, 10)], [(8, 12), (6, 8)]]),
    ];
    for (along, counts) in cases {
        let tool = common::placed(&part, &Isometry3::translation(along[0], along[1], 0.));
        let ways = [(&part, &tool), (&tool, &part)];
        let [cut, back] = [0, 1].map(|way| {
            let (target, tool) = ways[way];
            let [cut, shared] = [BooleanOp::Cut, BooleanOp::Common].map(|op| {
                edit_fork(target, |target| boolean(target, tool, op))
                    .unwrap_or_else(|e| panic!("{op:?} at {along:?}, way {way}, fails: {e}"))
                    .0
            });
            let [(cut_faces, cut_edges), (shared_faces, shared_edges)] = counts[way];
            check(&shared, whole - volume(&cut), shared_faces, shared_edges);
            check(&cut, volume(&cut), cut_faces, cut_edges);
            volume(&cut)
        });
        // Each cut is measured over faces as large as the disc's, so to within its share of the
        // disc.
        assert!(
            (cut - back).abs() <= VOLUME * whole,
            "the cuts at {along:?} are {cut} and {back}"
        );
    }
}

/// A block 200 by 300 and 60 thick, under z = 0, with a pocket 26.25 deep: 75 wide for 65 along y,
/// then narrowing to 31 over 65 more, as ctc_04's tapered pockets are; its upright corners and
/// floor rounded to 5 in one go.
fn block_with_a_tapered_pocket() -> Part {
    let p = golf_spaces::Point2::new;
    let region = |sketch: &golf_sketch::Sketch| {
        golf_sketch::regions(&golf_sketch::wires(sketch, 1e-9).expect("valid"))
            .pop()
            .expect("the outline bounds a region")
    };
    let mut plan = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    plan.polygon(&[p(-100., 0.), p(100., 0.), p(100., 300.), p(-100., 300.)]);
    let block = golf_ops::extrude(&region(&plan), &Isometry3::translation(0., 0., -60.), 60.)
        .expect("the block extrudes")
        .0;
    let mut outline = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    outline.polygon(&[
        p(-37.5, 100.),
        p(37.5, 100.),
        p(37.5, 165.),
        p(15.5, 230.),
        p(-15.5, 230.),
        p(-37.5, 165.),
    ]);
    let pocket = golf_ops::extrude(
        &region(&outline),
        &Isometry3::translation(0., 0., -26.25),
        26.25,
    )
    .expect("the pocket extrudes")
    .0;
    let (mut part, _) = edit_fork(&block, |target| boolean(target, &pocket, BooleanOp::Cut))
        .expect("the pocket is cut");
    let inside = part
        .edges()
        .filter(|(_, rec)| {
            let ends = rec
                .ends()
                .map(|v| part.vertex(v).expect("the vertex exists").point_local());
            ends.iter()
                .all(|q| q.x.abs() < 38. && q.y > 99. && q.y < 231.)
                && ends.iter().any(|q| q.z < -1.)
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    assert_eq!(inside.len(), 12);
    golf_ops::fillet(&mut part, &inside, 5.).expect("the pocket's corners and floor round");
    part
}

#[test]
fn a_block_with_a_rounded_tapered_pocket_and_its_copy_moved_a_little_cut_and_share() {
    // Moved 0.001 along y, the last 0.00095 of the copy's line where the floor's rounding meets
    // the floor along a tapered side lies on the pocket's rounding at the corner, past the floor's
    // edge: the line runs on onto it there, but leaves its surface far from it elsewhere, so no
    // pcurve of all the line fits that surface. The stretch has one of its own.
    // Moved 0.01 along y, the strip of the floor's rounding along a tapered side between its
    // tangent line and the copy's, 0.0032 wide, lies within 1.03e-6 of the copy's floor; the
    // strip of that floor across from it carries on round the corner, under the end's rounding,
    // where it is 1e-5 below it. The edge where the rounding meets the corner's lies on the floor
    // from the corner to the copy's line, and parts the floor's strip there.
    let part = block_with_a_tapered_pocket();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let volume = |result: &Part| {
        result
            .mass_properties()
            .expect("every face has a domain")
            .volume
    };
    // The move, and the faces and edges of the cut and the common part, each way round.
    let cases = [
        ([0.001, 0.], [[(27, 56), (38, 82)], [(27, 56), (38, 82)]]),
        ([0., 0.001], [[(35, 75), (40, 87)], [(19, 37), (36, 77)]]),
        ([0.01, 0.], [[(32, 66), (31, 66)], [(32, 66), (31, 66)]]),
        ([0., 0.01], [[(40, 86), (33, 74)], [(24, 48), (31, 66)]]),
    ];
    for (along, counts) in cases {
        let tool = common::placed(&part, &Isometry3::translation(along[0], along[1], 0.));
        let ways = [(&part, &tool), (&tool, &part)];
        let [cut, back] = [0, 1].map(|way| {
            let (target, tool) = ways[way];
            let [cut, shared] = [BooleanOp::Cut, BooleanOp::Common].map(|op| {
                edit_fork(target, |target| boolean(target, tool, op))
                    .unwrap_or_else(|e| panic!("{op:?} at {along:?}, way {way}, fails: {e}"))
                    .0
            });
            let [(cut_faces, cut_edges), (shared_faces, shared_edges)] = counts[way];
            check(&shared, whole - volume(&cut), shared_faces, shared_edges);
            check(&cut, volume(&cut), cut_faces, cut_edges);
            volume(&cut)
        });
        // Each cut is measured over faces as large as the block's, so to within its share of
        // the block.
        assert!(
            (cut - back).abs() <= VOLUME * whole,
            "the cuts at {along:?} are {cut} and {back}"
        );
    }
}

/// A plate 600 by 900 and 30 thick, over z = 0, with a boss 40 deep under it: 100 wide for 100
/// along y, then narrowing at 30° to 25 wide over 130, then 25 wide for 100 more, as ctc_04's boss
/// narrows to its neck; rounded to 5 where it meets the plate.
fn plate_on_a_narrowing_boss() -> Part {
    let p = golf_spaces::Point2::new;
    let region = |sketch: &golf_sketch::Sketch| {
        golf_sketch::regions(&golf_sketch::wires(sketch, 1e-9).expect("valid"))
            .pop()
            .expect("the outline bounds a region")
    };
    let mut boss = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    boss.polygon(&[
        p(0., 0.),
        p(100., 0.),
        p(100., 100.),
        p(25., 230.),
        p(25., 330.),
        p(0., 330.),
    ]);
    let boss = golf_ops::extrude(&region(&boss), &Isometry3::translation(0., 0., -40.), 40.)
        .expect("the boss extrudes")
        .0;
    let mut plate = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    plate.polygon(&[p(-300., -50.), p(300., -50.), p(300., 850.), p(-300., 850.)]);
    let plate = golf_ops::extrude(&region(&plate), &Isometry3::IDENTITY, 30.)
        .expect("the plate extrudes")
        .0;
    let (mut part, _) = edit_fork(&plate, |target| boolean(target, &boss, BooleanOp::Fuse))
        .expect("the boss joins the plate");
    let root = part
        .edges()
        .filter(|(_, rec)| {
            rec.ends().iter().all(|&v| {
                let q = part.vertex(v).expect("the vertex exists").point_local();
                q.z.abs() < 1e-9 && (-1.0..101.).contains(&q.x) && (-1.0..331.).contains(&q.y)
            })
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    assert_eq!(root.len(), 6);
    golf_ops::fillet(&mut part, &root, 5.).expect("the boss's root rounds");
    part
}

#[test]
fn a_plate_on_a_narrowing_boss_and_its_copy_moved_a_little_along_it_cut_and_share() {
    // Moved d = 0.01 towards -y, the copy's boss is narrower along the 30° side by d / 2, so the
    // copy's line where its rounding meets the plate there runs d / 2 inside the boss's, where
    // the boss's rounding is d² / 40 = 2.5e-6 under the plate, past reach. The strip of the
    // copy's plate between the two lines is the top of the wedge between the plate and the boss's
    // rounding, though a point inside it lies within reach of that rounding. Each line along y
    // crosses the part once, so the cut is d times the part's area seen along y.
    let part = plate_on_a_narrowing_boss();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let d = 0.01;
    // The plate's and the boss's ends, and the roundings at the boss's sides beyond them.
    let seen = 600. * 30. + 100. * 40. + 2. * (25. - 25. * PI / 4.);
    let tool = common::placed(&part, &Isometry3::translation(0., -d, 0.));
    // The faces and edges of the cut and the common part, each way round.
    let counts = [[(26, 52), (19, 42)], [(16, 32), (19, 42)]];
    for (way, (target, tool)) in [(&part, &tool), (&tool, &part)].into_iter().enumerate() {
        let wanted = [
            (BooleanOp::Cut, d * seen),
            (BooleanOp::Common, whole - d * seen),
        ];
        for ((op, volume), (faces, edges)) in wanted.into_iter().zip(counts[way]) {
            let (result, _) = edit_fork(target, |target| boolean(target, tool, op))
                .unwrap_or_else(|e| panic!("{op:?}, way {way}, fails: {e}"));
            check(&result, volume, faces, edges);
        }
    }
}

/// A drill's cut: a cylinder 10.106 across and 30 long down from z = 0, with a 118° point below it,
/// turned 22° about x past upside down, as a hole square to ctc_04's lug slope is.
fn tilted_drill() -> Part {
    let (r, depth) = (10.106 / 2., 30.);
    let tip = r / 59f64.to_radians().tan();
    let wall = moved(
        golf_ops::cylinder(r, depth)
            .expect("the cylinder is valid")
            .0,
        0.,
        0.,
        -depth,
    );
    let point = moved(
        golf_ops::cone(0., r, tip).expect("the cone is valid").0,
        0.,
        0.,
        -depth - tip,
    );
    let (drill, _) = edit_fork(&wall, |target| boolean(target, &point, BooleanOp::Fuse))
        .expect("the point joins the wall");
    common::placed(
        &drill,
        &Isometry3::from_parts(
            golf_spaces::Vector3::ZERO,
            golf_spaces::Rotation3::from_rotation_x(202f64.to_radians()),
        ),
    )
}

#[test]
fn a_tilted_drill_and_its_copy_moved_a_little_cut_and_share() {
    // Moved d along z, the copy moves d sin 22° across its axis: the walls cross along two lines
    // d sin 22° / 2 from the seam's side, and the circle where the wall meets the point crosses
    // the copy's wall at d sin 22° / r rad there, within reach of it from that crossing round to
    // its seam vertex, 0.0019 away at d = 0.01. It meets the copy's wall at the crossing, where
    // the line along the walls starts, not at the vertex.
    // Moved 0.001 along y, the copy's wall crosses the point's cone 5e-8 below the shoulder for
    // 0.00046 from the line along the walls to the side of the cone's window, where the crossing
    // is merged onto the shoulder: from there it heads 1.1e-4 rad above the shoulder, though it
    // lies below it all the way.
    let part = tilted_drill();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let volume = |result: &Part| {
        result
            .mass_properties()
            .expect("every face has a domain")
            .volume
    };
    // The move, and the faces and edges of the cut and the common part, each way round.
    let cases = [
        ([0., 0.01], [[(5, 8), (4, 7)], [(5, 8), (4, 6)]]),
        ([0., 0.001], [[(5, 8), (4, 7)], [(5, 8), (4, 6)]]),
        ([0.001, 0.], [[(5, 10), (5, 9)], [(6, 11), (5, 10)]]),
    ];
    for (d, counts) in cases {
        let tool = common::placed(&part, &Isometry3::translation(0., d[0], d[1]));
        let ways = [(&part, &tool), (&tool, &part)];
        let [cut, back] = [0, 1].map(|way| {
            let (target, tool) = ways[way];
            let [cut, shared] = [BooleanOp::Cut, BooleanOp::Common].map(|op| {
                edit_fork(target, |target| boolean(target, tool, op))
                    .unwrap_or_else(|e| panic!("{op:?} at {d:?}, way {way}, fails: {e}"))
                    .0
            });
            let [(cut_faces, cut_edges), (shared_faces, shared_edges)] = counts[way];
            check(&shared, whole - volume(&cut), shared_faces, shared_edges);
            check(&cut, volume(&cut), cut_faces, cut_edges);
            assert!(
                (volume(&cut) + volume(&shared) - whole).abs() <= CLOSED_PARTS * whole,
                "at {d:?}, way {way}, the cut and common part are not the drill"
            );
            volume(&cut)
        });
        // A part and its copy each hold as much of the other as the other of it.
        assert!(
            (cut - back).abs() <= VOLUME * whole,
            "the cuts at {d:?} are {cut} and {back}"
        );
    }
}

/// A round post 13 in radius and 40 long under a 100 × 100 × 30 plate, rounded 5 where it meets
/// the plate: a torus whose seam is at +x.
fn post_under_a_plate() -> Part {
    let plate = placed_box(100., 100., 30., [-50., -50., 0.]);
    let post = moved(
        golf_ops::cylinder(13., 40.)
            .expect("the cylinder is valid")
            .0,
        0.,
        0.,
        -40.,
    );
    let (mut part, _) = edit_fork(&plate, |target| boolean(target, &post, BooleanOp::Fuse))
        .expect("the post joins the plate");
    let root = part
        .edges()
        .filter(|(_, rec)| {
            let [p, q] = rec.ends();
            p == q
                && part
                    .vertex(p)
                    .expect("the vertex exists")
                    .point_local()
                    .z
                    .abs()
                    < 1e-9
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    assert_eq!(root.len(), 1);
    golf_ops::fillet(&mut part, &root, 5.).expect("the post's root rounds");
    part
}

#[test]
fn a_post_rounded_at_its_root_and_its_copy_moved_a_little_cut_and_share() {
    // Moved d = 0.001 along x, the roundings cross along the plane x = d / 2 from the post's wall up
    // to the plate, which both meet tangent there, at an angle that falls to nothing at the plate:
    // within 0.09 of it the march's next step leaves the face over its edge on the plate, which
    // lies within reach of the copy's rounding all along, so gives no start. The crossing ends on
    // that edge. Each line along x crosses the part once, so the cut is d times the part's area
    // seen along x: the plate's end, the post's side and the roundings beside it.
    let part = post_under_a_plate();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let d = 0.001;
    let seen = 100. * 30. + 26. * 40. + 50. - 12.5 * PI;
    let tool = common::placed(&part, &Isometry3::translation(d, 0., 0.));
    // The faces and edges of the cut and the common part, each way round.
    let counts = [[(11, 21), (12, 23)], [(11, 21), (12, 23)]];
    for (way, (target, tool)) in [(&part, &tool), (&tool, &part)].into_iter().enumerate() {
        let wanted = [
            (BooleanOp::Cut, d * seen),
            (BooleanOp::Common, whole - d * seen),
        ];
        for ((op, volume), (faces, edges)) in wanted.into_iter().zip(counts[way]) {
            let (result, _) = edit_fork(target, |target| boolean(target, tool, op))
                .unwrap_or_else(|e| panic!("{op:?}, way {way}, fails: {e}"));
            check(&result, volume, faces, edges);
        }
    }
}

/// A boss under a 200 × 150 × 30 plate, 40 deep, on the outline (0, 0), (100, 0), (50, 50),
/// (0, 50), rounded 13 at its 45° corner at (100, 0) and 5 where it meets the plate.
fn plate_on_a_boss_with_a_rounded_sharp_corner() -> Part {
    let p = golf_spaces::Point2::new;
    let region = |sketch: &golf_sketch::Sketch| {
        golf_sketch::regions(&golf_sketch::wires(sketch, 1e-9).expect("valid"))
            .pop()
            .expect("the outline bounds a region")
    };
    let mut outline = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    outline.polygon(&[p(0., 0.), p(100., 0.), p(50., 50.), p(0., 50.)]);
    let (mut boss, _) = golf_ops::extrude(
        &region(&outline),
        &Isometry3::translation(0., 0., -40.),
        40.,
    )
    .expect("the boss extrudes");
    let corner = boss
        .edges()
        .filter(|(_, rec)| {
            rec.ends().iter().all(|&v| {
                let q = boss.vertex(v).expect("the vertex exists").point_local();
                (q.x - 100.).abs() < 1e-9 && q.y.abs() < 1e-9
            })
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    assert_eq!(corner.len(), 1);
    golf_ops::fillet(&mut boss, &corner, 13.).expect("the corner rounds");
    let mut plate = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    plate.polygon(&[p(-50., -50.), p(150., -50.), p(150., 100.), p(-50., 100.)]);
    let plate = golf_ops::extrude(&region(&plate), &Isometry3::IDENTITY, 30.)
        .expect("the plate extrudes")
        .0;
    let (mut part, _) = edit_fork(&plate, |target| boolean(target, &boss, BooleanOp::Fuse))
        .expect("the boss joins the plate");
    let root = part
        .edges()
        .filter(|(_, rec)| {
            rec.ends().iter().all(|&v| {
                let q = part.vertex(v).expect("the vertex exists").point_local();
                q.z.abs() < 1e-9 && (-1.0..101.).contains(&q.x) && (-1.0..51.).contains(&q.y)
            })
        })
        .map(|(e, _)| e)
        .collect::<Vec<_>>();
    golf_ops::fillet(&mut part, &root, 5.).expect("the boss's root rounds");
    part
}

#[test]
fn a_boss_rounded_at_a_sharp_corner_and_its_copy_moved_a_little_along_a_side_cut_and_share() {
    // Moved d = 0.001 along x, along the boss's side y = 0, the line where the copy's corner
    // rounding meets the plate runs d cos θ inside the part's at θ round the corner, on the part's
    // rounding, to where the copy's 45° side starts, d cos 45° inside the part's. It passes the
    // part's edge between its corner rounding and its side's, 4.9e-8 under the plate, d cos 45°
    // short of that edge's end on the plate, at a right angle: there it leaves the corner rounding
    // for the side's. Each line along x crosses the part once, so the cut is d times the part's
    // area seen along x: the plate's end, the boss's and the roundings beside it.
    let part = plate_on_a_boss_with_a_rounded_sharp_corner();
    let whole = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let d = 0.001;
    let seen = 150. * 30. + 50. * 40. + 50. - 12.5 * PI;
    let tool = common::placed(&part, &Isometry3::translation(d, 0., 0.));
    // The faces and edges of the cut and the common part, each way round.
    let counts = [[(15, 31), (20, 44)], [(17, 36), (20, 44)]];
    for (way, (target, tool)) in [(&part, &tool), (&tool, &part)].into_iter().enumerate() {
        let wanted = [
            (BooleanOp::Cut, d * seen),
            (BooleanOp::Common, whole - d * seen),
        ];
        for ((op, volume), (faces, edges)) in wanted.into_iter().zip(counts[way]) {
            let (result, _) = edit_fork(target, |target| boolean(target, tool, op))
                .unwrap_or_else(|e| panic!("{op:?}, way {way}, fails: {e}"));
            check(&result, volume, faces, edges);
        }
    }
}

/// The region the polygon through `corners` bounds, in a sketch's coordinates.
fn polygon_region(corners: &[[f64; 2]]) -> golf_sketch::Region {
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.polygon(
        &corners
            .iter()
            .map(|&[x, y]| golf_spaces::Point2::new(x, y))
            .collect::<Vec<_>>(),
    );
    let mut found = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("joined"));
    assert_eq!(found.len(), 1);
    found.remove(0)
}

#[test]
fn a_thread_groove_then_its_run_out_cut_from_a_shaft_leave_one_solid() {
    // An M4 thread's groove, cut along a shaft of radius 2 from below its end at z = -10 to
    // z = -1.006, then the run-out that carries the groove on for a turn as it moves out of the
    // shaft. The run-out's flanks meet the groove's along its profile's sides; carried on past
    // the shaft's face, those lines are on neither flank, and are no section of them.
    let mut shaft = centred_cylinder(2., 20.);
    let (depth, root, crest) = (0.37888611415569184, 0.0875, 0.30625);
    let groove = polygon_region(&[[depth, root], [0., crest], [0., -crest], [depth, -root]]);
    // The sketch's x runs towards the z axis from the shaft's face at `turn` about z, its y along
    // z from `z`; the axis is its line x = 2.
    let plane = |z: f64, turn: f64| {
        let (sin, cos) = turn.sin_cos();
        let inward = golf_spaces::Vector3::new(-cos, -sin, 0.);
        let rotation = golf_spaces::Rotation3::from_mat3(&golf_spaces::Matrix3::from_cols(
            inward,
            golf_spaces::Vector3::Z,
            inward.cross(golf_spaces::Vector3::Z),
        ));
        Isometry3::from_parts(golf_spaces::Vector3::new(2. * cos, 2. * sin, z), rotation)
    };
    let axis = golf_ops::Axis {
        origin: golf_spaces::Point2::new(2., 0.),
        direction: golf_spaces::Vector2::Y,
    };
    let (pitch, height) = (0.7, 10.74375);
    let sweep = |z: f64, turn: f64, height: f64, taper: f64| {
        golf_ops::sweep_helical(
            &groove,
            &plane(z, turn),
            axis,
            golf_ops::Helical {
                pitch,
                height,
                taper,
            },
        )
        .expect("the groove sweeps")
        .0
    };
    let main = sweep(-11.75, 0., height, 0.);
    boolean(&mut shaft, &main, BooleanOp::Cut).expect("the groove cuts the shaft");
    let run_out = sweep(
        -11.75 + height,
        2. * PI * height / pitch,
        pitch,
        -(depth / pitch).atan(),
    );
    boolean(&mut shaft, &run_out, BooleanOp::Cut).expect("the run-out cuts the shaft");
    assert_eq!(shaft.validate(), Vec::<Issue>::new());
    assert_eq!((shaft.bodies().count(), shaft.faces().count()), (1, 9));
}

/// The groove whose section has `corners`, swept 22 turns of pitch 1 about the z axis from
/// z = -11.5 to 10.5: in the section, x runs towards the axis from distance 3 from it, and y
/// along z.
fn rod_groove(corners: &[[f64; 2]]) -> Part {
    let groove = polygon_region(corners);
    let rotation = golf_spaces::Rotation3::from_mat3(&golf_spaces::Matrix3::from_cols(
        -golf_spaces::Vector3::X,
        golf_spaces::Vector3::Z,
        golf_spaces::Vector3::Y,
    ));
    let plane = Isometry3::from_parts(golf_spaces::Vector3::new(3., 0., -11.5), rotation);
    let axis = golf_ops::Axis {
        origin: golf_spaces::Point2::new(3., 0.),
        direction: golf_spaces::Vector2::Y,
    };
    let helical = golf_ops::Helical {
        pitch: 1.,
        height: 22.,
        taper: 0.,
    };
    golf_ops::sweep_helical(&groove, &plane, axis, helical)
        .expect("the groove sweeps")
        .0
}

/// The corners of a groove with ISO's root for a pitch of 1, 5√3/16 deep and 1/8 wide, whose
/// sides run out to `half` either side of its middle at `x`, negative outside the rod's face.
fn groove_to(x: f64, half: f64) -> [[f64; 2]; 4] {
    let (depth, root) = (5. * 3f64.sqrt() / 16., 0.0625);
    [[depth, root], [x, half], [x, -half], [depth, -root]]
}

#[test]
fn a_helical_groove_cut_from_a_half_rod_is_the_groove_cut_before_halving() {
    // A rod of radius 3 from z = -10 to 10, its x < 0 half cut away, and an M6 thread's groove
    // with its crest on the rod's face. The half's end circles run from 3π/2 to 5π/2 about z,
    // past the end of their period. The groove's crest face meets each in two parts, the gap
    // between turns at x = 3 between them, one of them past the period's end.
    // ISO's groove is 7/8 wide at the face.
    let tool = rod_groove(&groove_to(0., 0.4375));
    let left = placed_box(10., 10., 30., [-10., -5., -15.]);
    let mut grooved_first = centred_cylinder(3., 20.);
    boolean(&mut grooved_first, &tool, BooleanOp::Cut).expect("the groove cuts the rod");
    boolean(&mut grooved_first, &left, BooleanOp::Cut).expect("the grooved rod halves");
    let volume = grooved_first
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    check(&grooved_first, volume, 86, 252);
    let mut half = centred_cylinder(3., 20.);
    boolean(&mut half, &left, BooleanOp::Cut).expect("the rod halves");
    boolean(&mut half, &tool, BooleanOp::Cut).expect("the groove cuts the half");
    check(&half, volume, 86, 252);
}

/// The volume of a rod of radius 3 from z = -10 to 10 less [`rod_groove`] of `corners`, a
/// section whose sides are straight and run out past the rod's face from inside it.
fn grooved_rod_volume(corners: [[f64; 2]; 4]) -> f64 {
    // Each turn of the groove takes 2π times the moment about the axis of its section inside the
    // rod. Every section across the axis is the same, turned, as the groove's middle runs on half
    // a turn or more past either end.
    // The section's width and distance from the axis are straight in x, so Simpson's rule is
    // exact for their product.
    let [[depth, root], [out, half], ..] = corners;
    let width = |x: f64| 2. * (root + (half - root) * (depth - x) / (depth - out));
    let moment = |x: f64| (3. - x) * width(x);
    let inside = depth / 6. * (moment(0.) + 4. * moment(depth / 2.) + moment(depth));
    PI * 9. * 20. - 20. * 2. * PI * inside
}

#[test]
fn a_helical_groove_that_runs_out_past_a_rod_cuts_it() {
    // The groove's sides run on 0.1 past the face, to 0.01 of the next turn there.
    let corners = groove_to(-0.1, 0.495);
    let mut rod = centred_cylinder(3., 20.);
    boolean(&mut rod, &rod_groove(&corners), BooleanOp::Cut).expect("the groove cuts the rod");
    check(&rod, grooved_rod_volume(corners), 6, 12);
}

#[test]
fn a_helical_groove_that_runs_out_past_a_half_rod_is_the_groove_cut_before_halving() {
    // The rod's half has half the groove: a section across the axis half a turn on is the section
    // turned half a turn, and the rod is a whole number of turns long.
    let corners = groove_to(-0.1, 0.495);
    let tool = rod_groove(&corners);
    let left = placed_box(10., 10., 30., [-10., -5., -15.]);
    let volume = grooved_rod_volume(corners) / 2.;
    let mut grooved_first = centred_cylinder(3., 20.);
    boolean(&mut grooved_first, &tool, BooleanOp::Cut).expect("the groove cuts the rod");
    boolean(&mut grooved_first, &left, BooleanOp::Cut).expect("the grooved rod halves");
    check(&grooved_first, volume, 86, 252);
    let mut half = centred_cylinder(3., 20.);
    boolean(&mut half, &left, BooleanOp::Cut).expect("the rod halves");
    boolean(&mut half, &tool, BooleanOp::Cut).expect("the groove cuts the half");
    check(&half, volume, 86, 252);
}

#[test]
fn a_shared_edge_ends_before_the_rest_of_its_line_leaves_the_tool() {
    // The bottom front edges share x=2..4. At x=2 and x=4 a face of
    // one box cuts through the other. Both ends must survive classification.
    let a = placed_box(4., 3., 2., [0., 0., 0.]);
    let b = placed_box(4., 2., 1., [2., 0., 0.]);
    for (first, second, cut) in [(&a, &b, 20.), (&b, &a, 4.)] {
        for (op, expected) in [
            (BooleanOp::Fuse, 28.),
            (BooleanOp::Common, 4.),
            (BooleanOp::Cut, cut),
        ] {
            let mut counts = None;
            for supplied in [false, true] {
                let mut mapping = Mapping::new();
                if supplied {
                    mapping
                        .fill(first, second)
                        .expect("the partial overlap is mapped");
                }
                let (made, _) = edit_fork(first, |target| {
                    golf_ops::boolean_with(target, second, op, mapping)
                })
                .expect("closed result");
                assert_eq!(made.validate(), Vec::<Issue>::new());
                assert_eq!(made.bodies().count(), 1);
                assert!((made.mass_properties().expect("volume").volume - expected).abs() < 1e-8);
                let actual = (
                    made.faces().count(),
                    made.edges().count(),
                    made.vertices().count(),
                );
                assert_eq!(*counts.get_or_insert(actual), actual);
            }
        }
    }
}
