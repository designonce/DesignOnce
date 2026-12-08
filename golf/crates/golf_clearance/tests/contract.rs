/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md.

use std::collections::BTreeSet;

use golf_clearance::ClearanceError;
use golf_clearance::How;
use golf_clearance::MeshedFaces;
use golf_clearance::Overlap;
use golf_clearance::State;
use golf_core::part::Part;
use golf_facets::FacetError;
use golf_ops::BooleanOp;
use golf_spaces::Isometry3;
use golf_spaces::Vector3;

/// How far a distance or volume found on faces may be from its closed form, relative to it.
const NEAR: f64 = 1e-9;

fn block(x: f64, y: f64, z: f64) -> Part {
    golf_ops::cuboid(x, y, z).expect("a block").0
}

fn moved(mut part: Part, (x, y, z): (f64, f64, f64)) -> Part {
    part.edit(|op| op.move_by(&Isometry3::translation(x, y, z)))
        .expect("the fixture movement is rigid");
    part
}

fn meshed(part: Part) -> MeshedFaces<'static> {
    MeshedFaces::of_part(std::sync::Arc::new(part), None).expect("the part meshes")
}

#[test]
fn blocks_side_by_side_touch_where_their_sides_face_each_other() {
    let a = meshed(block(10., 10., 10.));
    let b = meshed(moved(block(10., 10., 10.), (10., 0., 0.)));
    let c = golf_clearance::contacts(&a, &b, 0.).expect("the blocks are measured");
    assert_eq!(c.state, State::Touch);
    assert_eq!(c.warnings, vec![]);
    assert!(c.nearest.distance <= NEAR, "{:?}", c.nearest);
    let facing = c
        .faces
        .iter()
        .filter(|f| matches!(f.how, How::Facing { .. }))
        .collect::<Vec<_>>();
    let [facing] = facing[..] else {
        panic!("one pair of faces facing each other: {:?}", c.faces);
    };
    let How::Facing { normal, gap } = facing.how else {
        unreachable!()
    };
    assert!((normal - Vector3::X).length() <= NEAR, "{normal:?}");
    assert!(gap.abs() <= NEAR, "{gap}");
    // Every other pair meets only along the blocks' shared edges.
    assert!(
        c.faces
            .iter()
            .all(|f| matches!(f.how, How::Facing { .. } | How::Edge))
    );
}

#[test]
fn blocks_apart_are_a_gap_within_a_distance_beyond_it_and_none_closer() {
    let a = meshed(block(10., 10., 10.));
    let b = meshed(moved(block(10., 10., 10.), (10.3, 0., 0.)));
    let c = golf_clearance::contacts_within(&a, &b, 0.5)
        .expect("the blocks are measured")
        .expect("the blocks are within half a millimetre");
    assert_eq!(c.state, State::Gap);
    assert!((c.nearest.distance - 0.3).abs() <= NEAR, "{:?}", c.nearest);
    assert_eq!(c.overlap, Overlap::None);
    assert_eq!(
        golf_clearance::contacts_within(&a, &b, 0.1).expect("the blocks are measured"),
        None
    );
    let far = golf_clearance::contacts(&a, &b, 0.1).expect("the blocks are measured");
    assert_eq!(far.state, State::Gap);
    assert_eq!(far.faces, vec![]);
    assert!(
        (far.nearest.distance - 0.3).abs() <= NEAR,
        "{:?}",
        far.nearest
    );
}

#[test]
fn overlapping_blocks_enclose_their_intersection() {
    let a = meshed(block(10., 10., 10.));
    let b = meshed(moved(block(10., 10., 10.), (8., 0., 0.)));
    for (first, second) in [(&a, &b), (&b, &a)] {
        let c = golf_clearance::contacts(first, second, 0.).expect("the blocks are measured");
        assert_eq!(c.state, State::Overlap);
        let Overlap::Volume {
            volume,
            bounds,
            pieces,
        } = &c.overlap
        else {
            panic!("the intersection is found: {:?}", c.overlap);
        };
        assert!((volume - 200.).abs() <= NEAR * 200., "{volume}");
        let bounds = bounds.expect("the intersection has a box");
        assert!((bounds.min - Vector3::new(8., 0., 0.)).length() <= NEAR);
        assert!((bounds.max - Vector3::new(10., 10., 10.)).length() <= NEAR);
        // One piece, the whole of it.
        let [piece] = &pieces[..] else {
            panic!("one piece: {pieces:?}");
        };
        assert_eq!((piece.volume, piece.bounds), (*volume, bounds));
    }
}

#[test]
fn parts_that_cross_in_two_places_enclose_two_pieces() {
    // A fork with arms from x 0 to 2 and 8 to 10, and a bar along x through both.
    let mut fork = block(10., 4., 10.);
    let gap = moved(block(6., 6., 9.), (2., -1., 2.));
    golf_ops::boolean(&mut fork, &gap, BooleanOp::Cut).expect("the fork");
    let bar = meshed(moved(block(14., 2., 2.), (-2., 1., 5.)));
    let c = golf_clearance::contacts(&meshed(fork), &bar, 0.).expect("the parts are measured");
    let Overlap::Volume { volume, pieces, .. } = &c.overlap else {
        panic!("the intersection is found: {:?}", c.overlap);
    };
    assert!((volume - 16.).abs() <= NEAR * 16., "{volume}");
    let found = pieces
        .iter()
        .map(|p| (p.bounds.min.x, p.volume))
        .collect::<Vec<_>>();
    assert_eq!(found.len(), 2, "{found:?}");
    for ((x, volume), at) in found.into_iter().zip([0., 8.]) {
        assert!((x - at).abs() <= NEAR, "{x}");
        assert!((volume - 8.).abs() <= NEAR * 8., "{volume}");
    }
}

#[test]
fn a_block_inside_another_overlaps_it_by_its_own_volume_with_no_faces_crossing() {
    let outer = meshed(block(10., 10., 10.));
    let inner = meshed(moved(block(2., 3., 4.), (1., 2., 3.)));
    let c = golf_clearance::contacts(&outer, &inner, 0.).expect("the blocks are measured");
    assert_eq!(c.state, State::Overlap);
    assert_eq!(c.overlap, Overlap::Inside { inner: 1 });
    let [piece] =
        &golf_clearance::common_pieces(&outer, &inner).expect("the intersection is found")[..]
    else {
        panic!("one piece");
    };
    assert!((piece.volume - 24.).abs() <= NEAR * 24., "{piece:?}");
    assert!((piece.area - 52.).abs() <= NEAR * 52., "{piece:?}");
    assert!((piece.bounds.min - Vector3::new(1., 2., 3.)).length() <= NEAR);
    assert!((piece.bounds.max - Vector3::new(3., 5., 7.)).length() <= NEAR);
}

#[test]
fn the_meshes_estimate_of_an_overlap_has_each_piece_and_a_moved_mesh_keeps_its_faces() {
    let mut fork = block(10., 4., 10.);
    let gap = moved(block(6., 6., 9.), (2., -1., 2.));
    golf_ops::boolean(&mut fork, &gap, BooleanOp::Cut).expect("the fork");
    let fork = meshed(fork);
    // The bar is meshed where it starts and moved into place.
    let bar = meshed(block(14., 2., 2.))
        .moved(&Isometry3::translation(-2., 1., 5.))
        .expect("the mesh moves");
    let keys = |m: &MeshedFaces| m.part().faces().map(|(k, _)| k).collect::<Vec<_>>();
    assert_eq!(keys(&bar), keys(&meshed(block(14., 2., 2.))));
    // Flat faces are meshed exactly, so each piece of the estimate is a piece of the overlap.
    let estimate = fork.estimate_overlap(&bar).expect("the meshes are closed");
    assert!((estimate.volume - 16.).abs() <= NEAR * 16., "{estimate:?}");
    let found = estimate
        .pieces
        .iter()
        .map(|p| (p.bounds.min.x, p.volume))
        .collect::<Vec<_>>();
    assert_eq!(found.len(), 2, "{found:?}");
    for ((x, volume), at) in found.into_iter().zip([0., 8.]) {
        assert!((x - at).abs() <= NEAR, "{x}");
        assert!((volume - 8.).abs() <= NEAR * 8., "{volume}");
    }
    let c = golf_clearance::contacts(&fork, &bar, 0.).expect("the parts are measured");
    let Overlap::Volume { volume, .. } = c.overlap else {
        panic!("the intersection is found: {:?}", c.overlap);
    };
    assert!((volume - 16.).abs() <= NEAR * 16., "{volume}");
}

#[test]
fn a_mesh_naming_a_point_that_is_not_there_is_refused_with_the_mesh_s_error() {
    let part = block(1., 1., 1.);
    let face = part.faces().next().expect("a face").0;
    assert_eq!(
        MeshedFaces::new(
            std::sync::Arc::new(part),
            vec![Vector3::ZERO],
            &[([0, 1, 2], face)],
            None,
            None
        )
        .err(),
        Some(ClearanceError::Facet {
            operation: "distance",
            error: FacetError::Index {
                triangle: 0,
                index: 1,
                points: 1,
            },
        })
    );
}

#[test]
fn a_pin_in_a_wider_bore_is_coaxial_with_it_by_the_difference_of_their_radii() {
    let mut plate = block(10., 10., 4.);
    let bore = moved(
        golf_ops::cylinder(1.2, 6.).expect("a cylinder").0,
        (5., 5., -1.),
    );
    golf_ops::boolean(&mut plate, &bore, BooleanOp::Cut).expect("the bore");
    let pin = moved(
        golf_ops::cylinder(1., 8.).expect("a cylinder").0,
        (5., 5., -2.),
    );
    let c = golf_clearance::contacts_within(&meshed(plate), &meshed(pin), 0.5)
        .expect("the parts are measured")
        .expect("the pin is within half a millimetre of the bore");
    assert_eq!(c.state, State::Gap);
    assert!((c.nearest.distance - 0.2).abs() <= NEAR, "{:?}", c.nearest);
    let coaxial = c
        .faces
        .iter()
        .find_map(|f| match f.how {
            How::Coaxial { radii, gap } => Some((radii, gap)),
            _ => None,
        })
        .expect("the bore and the pin are coaxial");
    assert_eq!(coaxial.0, [1.2, 1.]);
    let gap = coaxial.1.expect("the pin faces out and the bore in");
    assert!((gap - 0.2).abs() <= NEAR, "{gap}");
}

#[test]
fn some_faces_alone_are_not_checked_for_an_overlap_and_a_negative_distance_is_refused() {
    let a = block(10., 10., 10.);
    let face = a.faces().next().expect("a face").0;
    let some = MeshedFaces::of_part(std::sync::Arc::new(a), Some(&BTreeSet::from([face])))
        .expect("the face meshes");
    let b = meshed(moved(block(10., 10., 10.), (5., 0., 0.)));
    let c = golf_clearance::contacts(&some, &b, 0.).expect("the faces are measured");
    assert_eq!(c.overlap, Overlap::Unchecked);
    assert!(c.faces.iter().all(|f| f.faces[0] == face));
    assert!(matches!(
        golf_clearance::contacts(&some, &b, -1.),
        Err(ClearanceError::Invalid {
            operation: "contacts",
            ..
        })
    ));
}

#[test]
fn two_placements_of_one_part_match_a_forked_copy() {
    for offset in [(8., 0., 0.), (8., 3., 2.), (4., 4., 4.)] {
        let part = block(10., 10., 10.);
        let fork = part.fork().expect("the idle part forks").0;
        let a = meshed(part);
        let at = Isometry3::translation(offset.0, offset.1, offset.2);
        let same = a.moved(&at).expect("the mesh moves");
        let other = meshed(fork).moved(&at).expect("the forked mesh moves");
        let shared = golf_clearance::contacts(&a, &same, 0.).expect("one part twice");
        let apart = golf_clearance::contacts(&a, &other, 0.).expect("a part and its fork");
        assert_eq!(shared.warnings, apart.warnings, "{offset:?}");
        assert_eq!(shared.faces, apart.faces, "{offset:?}");
        assert_eq!(shared, apart, "{offset:?}");
    }
}

#[test]
fn single_precision_turn_keeps_the_block_on_the_slab() -> Result<(), Box<dyn std::error::Error>> {
    let upper = moved(block(5., 5., 10.), (0., 0., 100.));
    let lower = moved(block(40., 40., 10.), (-20., -20., 90.));
    let a = MeshedFaces::borrowed_with_chord(&upper, 1e-8)?;
    let b = MeshedFaces::borrowed_with_chord(&lower, 1e-8)?;
    let (s, c) = golf_spaces::real::sin_cos(4_f64.to_radians());
    let q = golf_spaces::Rotation3::from_array([0., 0., f64::from(s as f32), f64::from(c as f32)]);
    let raw = Isometry3::from_rotation(q);
    let actual = a.moved(&raw)?;
    let tolerance = 1e-7;
    assert!(actual.may_be_within(&b, tolerance));
    assert_eq!(
        golf_clearance::contacts_within(&actual, &b, tolerance)?.map(|c| c.state),
        Some(State::Touch)
    );
    Ok(())
}
