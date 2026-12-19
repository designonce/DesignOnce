/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md, on parts from golf_test_data.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::SQRT_2;
use std::collections::BTreeMap;
use std::sync::Arc;

use golf_core::geometry::Curvature;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::part::Part;
use golf_features::Approaches;
use golf_features::AssemblyFeatures;
use golf_features::AssemblyOptions;
use golf_features::AssemblyPart;
use golf_features::DIRECTION_TOLERANCE;
use golf_features::FeatureError;
use golf_features::FilletKind;
use golf_features::Groups;
use golf_features::Hints;
use golf_features::Hole;
use golf_features::HoleKind;
use golf_features::HoleSection;
use golf_features::Hull;
use golf_features::Instance;
use golf_features::Machined;
use golf_features::Molded;
use golf_features::OFFSET_TOLERANCE;
use golf_features::OffsetNormals;
use golf_features::OnHull;
use golf_features::RegionClass;
use golf_spaces::MeshTolerance;
use golf_spaces::Vector3;
use golf_test_data::TestData;
use golf_visibility::MeshedBody;

/// The chord, in mm, parts are meshed for to find what each approach sees.
const CHORD: f64 = 0.05;

fn approaches(part: &Part) -> Approaches {
    let mesh = MeshedBody::new(part, &MeshTolerance::new(CHORD, 0.5)).expect("the mesh");
    Approaches::build(part, &mesh)
}

fn machined(part: &Part) -> Machined {
    let hints = Hints::build(part);
    let groups = Groups::build(part, &hints);
    Machined::build(part, &hints, &groups, &approaches(part))
}

/// How far an angle read from a file may be from its closed form by rounding.
const ROUNDING: f64 = 1e-9;

/// How far a radius or width read from a file may be from its design: the files are written to
/// 1e-4 mm.
const WIDTH: f64 = 1e-4;

/// How far a volume a part's faces enclose, integrated over them, may be from its closed form,
/// relative to it.
const VOLUME: f64 = 1e-6;

/// Each part with its counts of joins, convex, concave and smooth edges, and concave and convex
/// fillets, then how many coaxial groups, smooth components, concave chains and convex chains it
/// has of each size.
type Counts = (
    &'static str,
    [usize; 6],
    &'static [(usize, usize)],
    &'static [(usize, usize)],
    &'static [(usize, usize)],
    &'static [(usize, usize)],
);

const PARTS: [(&TestData, Counts); 10] = [
    (&golf_test_data::CUBE_BLOCK, ROWS[0]),
    (&golf_test_data::SEMICIRCLE_POCKET, ROWS[1]),
    (&golf_test_data::FILLET_POCKET, ROWS[2]),
    (&golf_test_data::DOUBLE_FLOOR_FILLET_POCKET, ROWS[3]),
    (&golf_test_data::THRU_ROUNDED, ROWS[4]),
    (&golf_test_data::THRU_CHAMFERED, ROWS[5]),
    (&golf_test_data::NURBS_CHAMFER, ROWS[6]),
    (&golf_test_data::SIDE_POCKETS_CLOSED, ROWS[7]),
    (&golf_test_data::SIDE_POCKETS_OPEN, ROWS[8]),
    (&golf_test_data::MULTIFEATURE, ROWS[9]),
];

#[rustfmt::skip]
const ROWS: [Counts; 10] = [
    ("cube_block", [12, 12, 0, 0, 0, 0], &[], &[], &[], &[(12, 1)]),
    ("semicircle_pocket", [18, 14, 4, 0, 1, 0], &[(1, 1)], &[], &[(4, 1)], &[(2, 1), (12, 1)]),
    ("fillet-pocket", [52, 20, 0, 32, 12, 0], &[(1, 4), (2, 4)], &[(17, 1)], &[], &[(8, 1), (12, 1)]),
    ("double_floor_fillet_pocket", [84, 28, 0, 56, 24, 0], &[(3, 8), (4, 4)], &[(17, 2)], &[], &[(8, 2), (12, 1)]),
    ("thru_rounded", [68, 12, 0, 56, 4, 16], &[(1, 8), (3, 4)], &[(26, 1)], &[], &[(12, 1)]),
    ("thru_chamfered", [68, 44, 0, 24, 4, 0], &[(3, 4)], &[(8, 3)], &[], &[(8, 4), (12, 1)]),
    ("nurbs_chamfer", [0, 0, 0, 0, 0, 0], &[], &[], &[], &[]),
    ("side_pockets_closed", [576, 48, 0, 528, 100, 56], &[(1, 72), (2, 32), (5, 4)], &[(240, 1)], &[], &[(24, 2)]),
    ("side_pockets_open", [464, 104, 0, 360, 76, 40], &[(1, 56), (2, 24), (3, 4)], &[(184, 1)], &[], &[(52, 2)]),
    ("multifeature", [321, 140, 81, 100, 26, 0], &[(1, 21), (2, 9), (3, 1), (42, 1)], &[(4, 1), (6, 1), (8, 2), (17, 1), (21, 2)], &[(1, 11), (4, 3), (8, 2), (21, 2)], &[(1, 18), (4, 5), (8, 4), (20, 1), (50, 1)]),
];

/// The one part of a STEP file.
fn read(data: &TestData) -> Arc<Part> {
    let read = golf_step_io::read(&data.bytes(), &Default::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    entry.clone()
}

/// How many of each size there are.
fn sizes(lengths: impl Iterator<Item = usize>) -> Vec<(usize, usize)> {
    lengths
        .fold(BTreeMap::new(), |mut sizes, length| {
            *sizes.entry(length).or_insert(0) += 1;
            sizes
        })
        .into_iter()
        .collect()
}

/// How many smooth edges join a face `a` accepts to one `b` accepts.
fn smooth_between(
    part: &Part,
    hints: &Hints,
    a: impl Fn(&Surface) -> bool,
    b: impl Fn(&Surface) -> bool,
) -> usize {
    let on = |face, keep: &dyn Fn(&Surface) -> bool| {
        part.face(face)
            .is_ok_and(|f| keep(f.surface_local().geometry))
    };
    hints
        .smooth_edges()
        .filter(|edge| {
            let [f, g] = hints.joins[edge].faces;
            (on(f, &a) && on(g, &b)) || (on(f, &b) && on(g, &a))
        })
        .count()
}

#[test]
fn each_part_s_hints_and_groups_are_its_recorded_counts_and_keep_their_rules() {
    for (data, (label, counts, coaxial, smooth, concave, convex)) in PARTS {
        assert_eq!(data.label, label);
        let part = read(data);
        let hints = Hints::build(&part);
        let groups = Groups::build(&part, &hints);
        assert_eq!(hints.skipped, vec![], "{label}");
        assert_eq!(groups.skipped, vec![], "{label}");
        let two_faces = part
            .edges()
            .filter(|&(key, _)| {
                part.edge_faces(key)
                    .expect("the enumerated edge has adjacency")
                    .len()
                    == 2
            })
            .map(|(key, _)| key)
            .collect::<Vec<_>>();
        assert_eq!(
            hints.joins.keys().copied().collect::<Vec<_>>(),
            two_faces,
            "{label}"
        );
        assert_eq!(
            [
                hints.joins.len(),
                hints.convex_edges().count(),
                hints.concave_edges().count(),
                hints.smooth_edges().count(),
                hints.concave_fillets.len(),
                hints.convex_fillets.len(),
            ],
            counts,
            "{label}"
        );
        assert_eq!(
            sizes(groups.coaxial.iter().map(|g| g.faces.len())),
            coaxial,
            "{label}"
        );
        assert_eq!(
            sizes(groups.smooth_components.iter().map(|g| g.faces.len())),
            smooth,
            "{label}"
        );
        assert_eq!(
            sizes(groups.concave_chains.iter().map(|g| g.edges.len())),
            concave,
            "{label}"
        );
        assert_eq!(
            sizes(groups.convex_chains.iter().map(|g| g.edges.len())),
            convex,
            "{label}"
        );
        for fillet in hints.concave_fillets.iter().chain(&hints.convex_fillets) {
            assert!(
                match fillet.kind {
                    FilletKind::Cylindrical { .. } => {
                        fillet
                            .sweep
                            .is_some_and(|sweep| sweep <= PI + golf_features::SMOOTH_ANGLE)
                    }
                    FilletKind::Toroidal { .. } => true,
                    FilletKind::Spherical { .. } => fillet.sweep.is_none(),
                },
                "{label}: {fillet:?}"
            );
            assert!(
                fillet
                    .sides
                    .is_none_or(|sides| !sides.contains(&fillet.face) && sides[0] < sides[1]),
                "{label}: {fillet:?}"
            );
        }
        for component in &groups.smooth_components {
            for edge in &component.edges {
                assert!(hints.joins[edge].dihedral.is_smooth(), "{label}");
            }
        }
    }
}

/// Each part with how many regions it has of each size, how many links between them, how many
/// fillet and chamfer classes, and how many wall loops and draft loops of each size, as found.
type Layout = (
    &'static str,
    &'static [(usize, usize)],
    usize,
    [usize; 2],
    &'static [(usize, usize)],
    &'static [(usize, usize)],
);

#[rustfmt::skip]
const LAYOUTS: [Layout; 10] = [
    ("cube_block", &[(1, 6)], 12, [0, 0], &[], &[]),
    ("semicircle_pocket", &[(1, 6), (3, 1)], 13, [0, 0], &[], &[]),
    ("fillet-pocket", &[(1, 6), (17, 1)], 13, [0, 0], &[(8, 1), (9, 2)], &[(8, 1), (9, 2)]),
    ("double_floor_fillet_pocket", &[(1, 6), (17, 2)], 14, [0, 0], &[(8, 2), (14, 2)], &[(8, 2), (14, 2)]),
    ("thru_rounded", &[(1, 6), (8, 3)], 16, [2, 0], &[(8, 1), (10, 2)], &[(8, 1), (10, 2)]),
    ("thru_chamfered", &[(1, 6), (8, 3)], 16, [0, 2], &[(8, 1)], &[(8, 1)]),
    ("nurbs_chamfer", &[(1, 1)], 0, [0, 1], &[], &[]),
    ("side_pockets_closed", &[(1, 14), (3, 4), (5, 16), (17, 8)], 88, [8, 0], &[(5, 8), (8, 8), (24, 2), (80, 1)], &[(5, 8), (8, 8), (24, 2), (80, 1)]),
    ("side_pockets_open", &[(1, 14), (3, 12), (4, 8), (11, 4), (15, 4)], 112, [8, 0], &[(16, 2), (17, 2), (21, 2), (80, 1)], &[(16, 2), (17, 2), (21, 2), (80, 1)]),
    ("multifeature", &[(1, 16), (2, 5), (4, 1), (5, 2), (8, 1), (9, 2), (17, 1), (21, 1), (23, 1)], 50, [0, 5], &[(4, 1), (6, 1), (8, 3), (21, 3), (29, 1)], &[(4, 1), (6, 1), (8, 3), (21, 3), (29, 1)]),
];

#[test]
fn each_part_s_regions_classes_and_wall_loops_are_its_recorded_layout() {
    for ((data, _), (label, regions, links, classes, walls, drafts)) in PARTS.iter().zip(LAYOUTS) {
        assert_eq!(data.label, label);
        let part = read(data);
        let hints = Hints::build(&part);
        let groups = Groups::build(&part, &hints);
        let found = &groups.regions;
        assert_eq!(
            sizes(found.regions.iter().map(|r| r.faces.len())),
            regions,
            "{label}"
        );
        assert_eq!(found.links.len(), links, "{label}");
        let kinds =
            found
                .regions
                .iter()
                .flat_map(|r| &r.classes)
                .fold([0, 0], |mut kinds, class| {
                    match class {
                        RegionClass::Fillet { .. } => kinds[0] += 1,
                        RegionClass::Chamfer(_) => kinds[1] += 1,
                    }
                    kinds
                });
        assert_eq!(kinds, classes, "{label}");
        assert_eq!(
            sizes(groups.wall_loops.iter().map(|w| w.faces.len())),
            walls,
            "{label}"
        );
        assert_eq!(
            sizes(groups.draft_loops.iter().map(|w| w.faces.len())),
            drafts,
            "{label}"
        );
        // Every face is in one region, and each link's edges cut between faces of its two regions.
        let mut faces = found
            .regions
            .iter()
            .flat_map(|r| r.faces.iter().copied())
            .collect::<Vec<_>>();
        faces.sort();
        assert_eq!(
            faces,
            part.faces().map(|(key, _)| key).collect::<Vec<_>>(),
            "{label}"
        );
        let region_of = |face| found.regions.iter().position(|r| r.faces.contains(&face));
        for link in &found.links {
            for edge in &link.edges {
                let mut ends = hints.joins[edge].faces.map(region_of);
                ends.sort();
                assert_eq!(ends, link.regions.map(Some), "{label}");
            }
        }
    }
}

/// Each part with how many offset pairs it has whose faces are the same way, facing and back to
/// back, how many offset groups of each count of faces, and how many threads, as found.
type Offsets = (&'static str, [usize; 3], &'static [(usize, usize)], usize);

#[rustfmt::skip]
const OFFSETS: [Offsets; 10] = [
    ("cube_block", [0, 0, 3], &[(6, 1)], 0),
    ("semicircle_pocket", [2, 0, 5], &[(2, 7)], 0),
    ("fillet-pocket", [4, 2, 8], &[(2, 14)], 0),
    ("double_floor_fillet_pocket", [8, 4, 12], &[(2, 8), (3, 8)], 0),
    ("thru_rounded", [4, 2, 7], &[(2, 13)], 0),
    ("thru_chamfered", [4, 2, 7], &[(2, 13)], 0),
    ("nurbs_chamfer", [0, 0, 0], &[], 0),
    ("side_pockets_closed", [16, 16, 23], &[(2, 23), (5, 8)], 0),
    ("side_pockets_open", [0, 8, 15], &[(2, 15), (5, 2)], 0),
    ("multifeature", [56, 22, 46], &[(2, 71), (3, 5), (4, 5), (10, 3), (15, 1)], 1),
];

#[test]
fn each_part_s_offset_pairs_groups_and_threads_are_its_recorded_counts() {
    for ((data, _), (label, normals, groups_of, threads)) in PARTS.iter().zip(OFFSETS) {
        assert_eq!(data.label, label);
        let part = read(data);
        let hints = Hints::build(&part);
        let groups = Groups::build(&part, &hints);
        let machined = Machined::build(&part, &hints, &groups, &approaches(&part));
        let count = |k| hints.offset_pairs.iter().filter(|p| p.normals == k).count();
        assert_eq!(
            [
                count(OffsetNormals::Same),
                count(OffsetNormals::Facing),
                count(OffsetNormals::BackToBack)
            ],
            normals,
            "{label}"
        );
        assert_eq!(
            sizes(
                groups
                    .offset_groups
                    .iter()
                    .map(|g| g.sides[0].len() + g.sides[1].len())
            ),
            groups_of,
            "{label}"
        );
        assert_eq!(machined.threads.len(), threads, "{label}");
        for pair in &hints.offset_pairs {
            assert!(pair.faces[0] < pair.faces[1], "{label}: {pair:?}");
            assert!(pair.separation > OFFSET_TOLERANCE, "{label}: {pair:?}");
        }
        for group in &groups.offset_groups {
            assert!(
                group.sides[0].iter().all(|f| !group.sides[1].contains(f)),
                "{label}"
            );
        }
    }
}

/// Fusion 360's modelled threads: chains of cylinders at the major and minor diameters between two
/// NURBS flanks, which are helicoids within the gaps the reader measured beside them.
#[test]
fn a_thread_with_nurbs_helicoid_flanks_is_named_by_its_pitch() {
    for (data, major, minor, faces, designation) in [
        (&golf_test_data::MULTIFEATURE, 10.198, 8.526, 21, "M10"),
        (
            &golf_test_data::S_12_24_UNC_2B,
            5.4864,
            4.4704,
            25,
            "#12-24 UNC",
        ),
    ] {
        let part = read(data);
        let machined = machined(&part);
        let [thread] = &machined.threads[..] else {
            panic!("{}: one thread: {:?}", data.label, machined.threads);
        };
        assert!(
            (thread.major_diameter - major).abs() <= WIDTH
                && (thread.minor_diameter - minor).abs() <= WIDTH,
            "{}: {thread:?}",
            data.label
        );
        assert_eq!(
            (thread.major_faces.len(), thread.minor_faces.len()),
            (faces, faces),
            "{}",
            data.label
        );
        assert_eq!(
            (
                thread.side,
                thread.hand,
                thread.starts,
                thread.designation.as_ref().map(ToString::to_string)
            ),
            (
                golf_threads::Side::Internal,
                Some(golf_threads::Hand::Right),
                Some(1),
                Some(designation.to_owned())
            ),
            "{}",
            data.label
        );
        for &flank in &thread.flanks {
            assert!(matches!(
                part.face(flank)
                    .expect("a flank")
                    .surface_local()
                    .geometry
                    .as_ref(),
                Surface::Nurbs(_)
            ));
        }
    }
}

#[test]
fn a_rounded_through_cut_s_two_convex_rims_are_fillet_regions() {
    let part = read(&golf_test_data::THRU_ROUNDED);
    let groups = Groups::build(&part, &Hints::build(&part));
    let fillets = groups
        .regions
        .regions
        .iter()
        .flat_map(|r| &r.classes)
        .collect::<Vec<_>>();
    assert_eq!(fillets.len(), 2);
    for fillet in fillets {
        let RegionClass::Fillet { curvature, radius } = fillet else {
            panic!("a fillet: {fillet:?}");
        };
        assert_eq!(*curvature, Some(Curvature::Convex));
        assert!((radius - 337.9899).abs() <= WIDTH, "{radius}");
    }
}

#[test]
fn a_chamfered_through_cut_s_two_rims_are_chamfers_of_eight_faces_as_wide_as_their_slant() {
    let part = read(&golf_test_data::THRU_CHAMFERED);
    let groups = Groups::build(&part, &Hints::build(&part));
    let chamfers = groups
        .regions
        .regions
        .iter()
        .flat_map(|r| &r.classes)
        .filter_map(|c| match c {
            RegionClass::Chamfer(chamfer) => Some(chamfer),
            RegionClass::Fillet { .. } => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(chamfers.len(), 2);
    for chamfer in chamfers {
        assert!((chamfer.width - 4. * SQRT_2).abs() <= WIDTH, "{chamfer:?}");
        assert_eq!(chamfer.faces.len(), 8);
        for face in &chamfer.faces {
            let distance = face.rim_distance.expect("a distance");
            assert!((distance - 4. * SQRT_2).abs() <= WIDTH, "{face:?}");
            assert!(
                face.long_angle.is_some() && face.short_angle.is_some(),
                "{face:?}"
            );
        }
    }
}

#[test]
fn a_nurbs_band_alone_is_a_chamfer_as_wide_as_its_straight_lines() {
    let part = read(&golf_test_data::NURBS_CHAMFER);
    let groups = Groups::build(&part, &Hints::build(&part));
    let [region] = &groups.regions.regions[..] else {
        panic!("one region");
    };
    let [RegionClass::Chamfer(chamfer)] = &region.classes[..] else {
        panic!("a chamfer: {:?}", region.classes);
    };
    assert!((chamfer.width - SQRT_2).abs() <= WIDTH, "{chamfer:?}");
    assert_eq!(chamfer.faces.len(), 1);
}

#[test]
fn a_part_s_hints_and_groups_are_the_same_each_time() {
    let part = read(&golf_test_data::MULTIFEATURE);
    let hints = Hints::build(&part);
    assert_eq!(Hints::build(&part), hints);
    assert_eq!(Groups::build(&part, &hints), Groups::build(&part, &hints));
}

#[test]
fn a_pocket_s_floor_meets_its_corner_rounds_smoothly_at_sixteen_edges() {
    let part = read(&golf_test_data::FILLET_POCKET);
    let hints = Hints::build(&part);
    assert_eq!(
        smooth_between(
            &part,
            &hints,
            |s| matches!(s, Surface::Plane(_)),
            |s| matches!(s, Surface::Cylinder(_))
        ),
        16
    );
}

#[test]
fn a_rounded_through_cut_s_rims_meet_the_planes_smoothly_at_eight_torus_edges() {
    let part = read(&golf_test_data::THRU_ROUNDED);
    let hints = Hints::build(&part);
    assert_eq!(
        smooth_between(
            &part,
            &hints,
            |s| matches!(s, Surface::Plane(_)),
            |s| matches!(s, Surface::Torus(_))
        ),
        8
    );
}

#[test]
fn a_pocket_s_rounded_corner_is_a_quarter_torus_fillet_between_its_floor_and_a_wall_round() {
    let part = read(&golf_test_data::TORUS_POCKET);
    let hints = Hints::build(&part);
    let concave = hints
        .concave_fillets
        .iter()
        .filter(|f| matches!(f.kind, FilletKind::Toroidal { .. }))
        .collect::<Vec<_>>();
    let convex = hints
        .convex_fillets
        .iter()
        .filter(|f| matches!(f.kind, FilletKind::Toroidal { .. }))
        .collect::<Vec<_>>();
    assert_eq!(concave.len(), 4, "{concave:?}");
    assert_eq!(convex.len(), 4, "{convex:?}");
    for torus in concave.iter().chain(&convex) {
        let FilletKind::Toroidal {
            major_radius,
            minor_radius,
            tube_sweep,
        } = torus.kind
        else {
            panic!("a torus");
        };
        if hints.concave_fillets.contains(torus) {
            assert!((major_radius - 62.7695526217006).abs() <= ROUNDING);
            assert!((minor_radius - 50.698484809835).abs() <= ROUNDING);
        } else {
            assert!((major_radius - 137.61017305526698).abs() <= ROUNDING);
            assert!((minor_radius - 24.142135623731).abs() <= ROUNDING);
        }
        let sweep = torus.sweep.expect("a torus turns");
        assert!(
            (tube_sweep - FRAC_PI_2).abs() <= ROUNDING && (sweep - FRAC_PI_2).abs() <= ROUNDING,
            "{torus:?}"
        );
        assert!(torus.axis.is_some());
        let sides = torus.sides.expect("a plane and a wall round");
        let mut kinds = sides.map(|face| {
            format!(
                "{:?}",
                part.face(face)
                    .expect("a side")
                    .surface_local()
                    .geometry
                    .kind()
            )
        });
        kinds.sort();
        assert_eq!(kinds, ["Cylinder", "Plane"]);
    }
}

#[test]
fn a_ball_cut_by_six_planes_is_a_spherical_fillet_with_no_axis_turn_or_two_sides() {
    let part = read(&golf_test_data::CRYSTAL_BALL);
    let hints = Hints::build(&part);
    assert!(hints.concave_fillets.is_empty());
    let [ball] = &hints.convex_fillets[..] else {
        panic!("one fillet: {:?}", hints.convex_fillets);
    };
    assert_eq!(
        ball.kind,
        FilletKind::Spherical {
            radius: 9.25354335389803
        }
    );
    assert_eq!((ball.axis, ball.sweep, ball.sides), (None, None, None));
}

/// Each part with the kinds of its holes, how many pockets it has, how many vertices each sharp
/// corner has, how many thin walls, how many faces each region no approach sees has, how many
/// drafts, and how many faces no draft forms.
type Whole = (
    &'static str,
    &'static [HoleKind],
    usize,
    &'static [usize],
    usize,
    &'static [usize],
    usize,
    usize,
);

const WHOLE: [Whole; 10] = [
    ("cube_block", &[], 0, &[], 3, &[], 2, 0),
    ("semicircle_pocket", &[], 1, &[2], 0, &[], 2, 0),
    ("fillet-pocket", &[], 1, &[], 6, &[], 2, 0),
    ("double_floor_fillet_pocket", &[], 2, &[], 0, &[], 2, 0),
    ("thru_rounded", &[], 0, &[], 0, &[], 2, 0),
    ("thru_chamfered", &[], 2, &[], 18, &[], 2, 0),
    ("nurbs_chamfer", &[], 0, &[], 0, &[], 0, 1),
    ("side_pockets_closed", &[], 12, &[], 12, &[], 4, 0),
    ("side_pockets_open", &[], 12, &[], 16, &[], 7, 0),
    (
        "multifeature",
        &[
            HoleKind::Through,
            HoleKind::BlindFlat,
            HoleKind::BlindCone,
            HoleKind::Through,
            HoleKind::Through,
            HoleKind::Through,
            HoleKind::BlindFlat,
            HoleKind::BlindCone,
            HoleKind::Through,
        ],
        5,
        &[4],
        7,
        &[23],
        5,
        22,
    ),
];

#[test]
fn each_part_s_holes_pockets_corners_walls_and_drafts_are_its_recorded_counts() {
    for ((data, _), whole) in PARTS.iter().zip(WHOLE) {
        let (label, kinds, pockets, corners, thin, occluded, drafts, unmoldable) = whole;
        assert_eq!(data.label, label);
        let part = read(data);
        let hints = Hints::build(&part);
        let groups = Groups::build(&part, &hints);
        let found = approaches(&part);
        assert_eq!(found.skipped, vec![], "{label}");
        let machined = Machined::build(&part, &hints, &groups, &found);
        let unknown_rays = machined
            .holes
            .iter()
            .flat_map(|hole| [hole.entry_occluded, hole.exit_occluded])
            .filter(Option::is_none)
            .count();
        // Three rays on multifeature can exhaust the offset retries. Allow improvements.
        let limit = if label == "multifeature" { 3 } else { 0 };
        assert!(
            unknown_rays <= limit,
            "{label}: {unknown_rays} inconclusive rays"
        );
        assert_eq!(
            machined.skipped.len(),
            unknown_rays,
            "{label}: {:?}",
            machined.skipped
        );
        for skip in &machined.skipped {
            assert!(
                matches!(skip.error, FeatureError::IndeterminateHoleRay(_)),
                "{label}: {skip:?}"
            );
        }
        let molded = Molded::build(&part, &groups, &found);
        assert_eq!(molded.skipped, vec![], "{label}");
        assert_eq!(
            machined.holes.iter().map(|h| h.kind).collect::<Vec<_>>(),
            kinds,
            "{label}"
        );
        assert_eq!(machined.pockets.len(), pockets, "{label}");
        assert_eq!(
            machined
                .sharp_corners
                .iter()
                .map(|c| c.vertices.len())
                .collect::<Vec<_>>(),
            corners,
            "{label}"
        );
        assert_eq!(machined.thin_walls.len(), thin, "{label}");
        assert_eq!(
            machined.occluded.iter().map(Vec::len).collect::<Vec<_>>(),
            occluded,
            "{label}"
        );
        assert_eq!(molded.drafts.len(), drafts, "{label}");
        assert_eq!(molded.unmoldable.len(), unmoldable, "{label}");
        // Every face is made by one draft or by none.
        let mut made = molded
            .drafts
            .iter()
            .flat_map(|d| d.assigned.iter().copied())
            .chain(molded.unmoldable.iter().copied())
            .collect::<Vec<_>>();
        made.sort();
        assert_eq!(
            made,
            part.faces().map(|(k, _)| k).collect::<Vec<_>>(),
            "{label}"
        );
    }
}

/// How far a draft angle, in radians, found on a file may be from its design.
const DRAFT_ANGLE: f64 = 1e-6;

/// What a hole is, by its sections: each section's kind with its cylinder's, base's or largest
/// diameter, a countersink's half angle and a tip's angle in degrees, rounded to a thousandth.
fn shape(hole: &Hole) -> (HoleKind, Vec<String>, i64) {
    let r = |x: f64| (x * 1e3).round() / 1e3;
    let sections = hole
        .sections
        .iter()
        .map(|s| match s {
            HoleSection::Cylinder { diameter, .. } => format!("cylinder {}", r(*diameter)),
            HoleSection::ConeTip { tip_angle, .. } => format!("tip {}", r(tip_angle.to_degrees())),
            HoleSection::Countersink {
                half_angle,
                min_diameter,
                max_diameter,
                ..
            } => format!(
                "countersink {} {}-{}",
                r(half_angle.to_degrees()),
                r(*min_diameter),
                r(*max_diameter)
            ),
            HoleSection::FlatBase { diameter, .. } => format!("base {}", r(*diameter)),
            HoleSection::Counterbore { diameter, .. } => format!("counterbore {}", r(*diameter)),
            HoleSection::Undercut { .. } => "undercut".into(),
            HoleSection::Other { .. } => "other".into(),
        })
        .collect();
    (hole.kind, sections, (hole.depth * 1e3).round() as i64)
}

fn shapes(machined: &Machined) -> Vec<(HoleKind, Vec<String>, i64)> {
    let mut found = machined.holes.iter().map(shape).collect::<Vec<_>>();
    found.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
    found
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn feat_diff_base_has_four_countersunk_drilled_holes_and_four_sharp_corners() {
    // As designed: an 82 degree countersink to 10 mm over a 5 mm bore 25 mm deep, and a 118
    // degree tip.
    let part = read(&golf_test_data::FEATDIFF_BASE);
    let machined = machined(&part);
    let drilled = (
        HoleKind::BlindCone,
        strings(&["countersink 41 5-10", "cylinder 5", "tip 118"]),
        25_000,
    );
    assert_eq!(shapes(&machined), vec![drilled; 4]);
    let [corner] = &machined.sharp_corners[..] else {
        panic!("one cluster of corners: {:?}", machined.sharp_corners);
    };
    assert_eq!(corner.vertices.len(), 4);
}

/// The holes of FeatDiff-Mod, as designed: one bore widened to 7 mm, one countersink removed,
/// one hole a plain 10 mm through hole, and one countersink made a 10 mm counterbore over a 5 mm
/// bore with a flat floor.
fn modified_holes() -> Vec<(HoleKind, Vec<String>, i64)> {
    let mut holes = vec![
        (
            HoleKind::BlindCone,
            strings(&["countersink 41 7-10", "cylinder 7", "tip 118"]),
            25_000,
        ),
        (
            HoleKind::BlindCone,
            strings(&["cylinder 5", "tip 118"]),
            25_000,
        ),
        (HoleKind::Through, strings(&["cylinder 10"]), 50_000),
        (
            HoleKind::BlindFlat,
            strings(&["counterbore 10", "cylinder 5", "base 5"]),
            25_000,
        ),
    ];
    holes.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
    holes
}

#[test]
fn feat_diff_mod_swap_and_transform_have_the_modified_holes_and_no_sharp_corners() {
    for data in [
        &golf_test_data::FEATDIFF_MOD,
        &golf_test_data::FEATDIFF_SWAP,
        &golf_test_data::FEATDIFF_TRANSFORM,
    ] {
        let part = read(data);
        let hints = Hints::build(&part);
        let machined = machined(&part);
        assert_eq!(shapes(&machined), modified_holes(), "{}", data.label);
        assert_eq!(machined.sharp_corners, vec![], "{}", data.label);
        if data.label == "FeatDiff-Mod" {
            // The sharp corners are rounds of 5 mm instead.
            let rounds = hints
                .concave_fillets
                .iter()
                .filter(|f| (f.kind.radius() - 5.).abs() <= WIDTH)
                .count();
            assert_eq!(rounds, 4);
        }
    }
}

#[test]
fn csink_thru_is_one_countersunk_hole_through_its_plate_entered_from_the_countersink() {
    // As designed: 5 mm across, through a plate 10 mm thick.
    let part = read(&golf_test_data::CSINK_THRU);
    let machined = machined(&part);
    let [hole] = &machined.holes[..] else {
        panic!("one hole: {:?}", machined.holes);
    };
    assert_eq!(
        shape(hole),
        (
            HoleKind::Through,
            strings(&["countersink 45 5-9", "cylinder 5"]),
            10_000
        )
    );
    assert_eq!(hole.axis.direction(), -Vector3::Z);
}

#[test]
fn im01_is_pulled_along_z_both_ways_with_its_walls_drafted_three_degrees_toward_the_pull_down() {
    // As designed: a pull along z, its side walls drafted 3 degrees and their corner rounds from
    // 3 degrees where they meet the walls to atan(sqrt(2) tan 3) across the corner.
    let part = read(&golf_test_data::IM01);
    let molded = molded(&part);
    assert_eq!(molded.skipped, vec![]);
    assert!(molded.drafts.iter().all(|d| d.main_mold));
    let directions = molded
        .drafts
        .iter()
        .map(|d| d.direction)
        .collect::<Vec<_>>();
    assert_eq!(directions, vec![Vector3::Z, -Vector3::Z]);
    let three = 3_f64.to_radians();
    let corner = golf_spaces::real::atan(SQRT_2 * golf_spaces::real::tan(three));
    let down = &molded.drafts[1];
    let mut walls = down
        .drafted
        .iter()
        .filter(|f| f.min_angle > 0.)
        .map(|f| (f.min_angle, f.max_angle))
        .collect::<Vec<_>>();
    walls.sort_by(|a, b| a.1.total_cmp(&b.1));
    let near = |a: f64, b: f64| (a - b).abs() <= DRAFT_ANGLE;
    assert_eq!(walls.len(), 8, "{walls:?}");
    assert!(
        walls[..4]
            .iter()
            .all(|w| near(w.0, three) && near(w.1, three)),
        "{walls:?}"
    );
    assert!(
        walls[4..]
            .iter()
            .all(|w| near(w.0, three) && near(w.1, corner)),
        "{walls:?}"
    );
    // The pull up takes those walls back as drafted the wrong way, and no others.
    let back = molded.drafts[0]
        .drafted
        .iter()
        .filter(|f| f.min_angle < 0.)
        .map(|f| f.face)
        .collect::<Vec<_>>();
    let forward = down
        .drafted
        .iter()
        .filter(|f| f.min_angle > 0.)
        .map(|f| f.face)
        .collect::<Vec<_>>();
    assert_eq!(back, forward);
    assert!(forward.iter().all(|f| down.assigned.contains(f)));
}

#[test]
fn im01_turned_is_drafted_as_im01_is() {
    let counts = |data: &TestData| {
        molded(&read(data))
            .drafts
            .iter()
            .map(|d| {
                (
                    d.drafted.len(),
                    d.occluded.len(),
                    d.flat.len(),
                    d.assigned.len(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        counts(&golf_test_data::IM01_ROT),
        counts(&golf_test_data::IM01)
    );
}

#[test]
fn the_upper_control_arm_s_faces_marked_hidden_from_either_side_are_hidden_and_the_others_seen() {
    // Faces by their places in the file, marked by hand as hidden from the direction of one plane
    // face, and seen from the opposite one's.
    const RIGHT: (usize, [usize; 6]) = (26, [125, 123, 111, 109, 60, 62]);
    const LEFT: (usize, [usize; 6]) = (2, [41, 39, 166, 164, 7, 5]);
    let part = read(&golf_test_data::UPPER_CONTROL_ARM);
    let keys = part.faces().map(|(k, _)| k).collect::<Vec<_>>();
    let found = approaches(&part);
    for ((datum, hidden), (_, seen)) in [(RIGHT, LEFT), (LEFT, RIGHT)] {
        let normal = part
            .face(keys[datum])
            .expect("the face")
            .plane_frame_local()
            .expect("its frame")
            .expect("a plane")
            .z_dir;
        let approach = found
            .approaches
            .iter()
            .find(|a| (a.direction - normal).length() <= DIRECTION_TOLERANCE)
            .expect("an approach along the plane's normal");
        for i in hidden {
            assert_eq!(approach.hidden_share(keys[i]), 1., "{datum}: {i}");
        }
        for i in seen {
            assert!(approach.sees(keys[i]), "{datum}: {i}");
        }
    }
}

fn molded(part: &Part) -> Molded {
    let hints = Hints::build(part);
    let groups = Groups::build(part, &hints);
    Molded::build(part, &groups, &approaches(part))
}

fn hull(part: &Part) -> Hull {
    let mesh = MeshedBody::new(part, &MeshTolerance::new(CHORD, 0.5)).expect("the mesh");
    Hull::build(part, &mesh).expect("the hull")
}

/// The faces `hull` finds `on` it as much as that, in key order.
fn on_hull(hull: &Hull, on: OnHull) -> Vec<FaceKey> {
    hull.faces
        .iter()
        .filter(|(_, o)| **o == on)
        .map(|(face, _)| *face)
        .collect()
}

#[test]
fn feat_diff_base_is_on_its_hull_but_for_its_countersinks_and_pocket_sides_partly_and_the_rest_of_its_holes_and_pocket()
 {
    let part = read(&golf_test_data::FEATDIFF_BASE);
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let machined = Machined::build(&part, &hints, &groups, &approaches(&part));
    let found = hull(&part);
    assert_eq!(found.skipped, vec![]);
    assert_eq!(found.faces.len(), part.faces().count());
    let (mut partly, mut not) = (Vec::new(), Vec::new());
    for section in machined.holes.iter().flat_map(|h| &h.sections) {
        match section {
            HoleSection::Countersink { faces, .. } => partly.extend(faces),
            _ => not.extend(section.faces()),
        }
    }
    let [pocket] = &machined.pockets[..] else {
        panic!("one pocket: {:?}", machined.pockets);
    };
    not.extend(&pocket.floors);
    partly.extend(
        groups.regions.regions[pocket.region]
            .faces
            .iter()
            .filter(|f| !pocket.floors.contains(f)),
    );
    partly.sort();
    not.sort();
    assert_eq!(on_hull(&found, OnHull::Partly), partly);
    assert_eq!(on_hull(&found, OnHull::Not), not);
    let off = [partly, not].concat();
    let regions = (0..groups.regions.regions.len())
        .filter(|&r| {
            groups.regions.regions[r]
                .faces
                .iter()
                .all(|f| !off.contains(f))
        })
        .collect::<Vec<_>>();
    assert_eq!(found.regions(&groups.regions), regions);
}

#[test]
fn a_nurbs_band_alone_is_one_region_on_its_hull_and_a_chamfer() {
    let part = read(&golf_test_data::NURBS_CHAMFER);
    let groups = Groups::build(&part, &Hints::build(&part));
    assert_eq!(hull(&part).regions(&groups.regions), vec![0]);
    assert!(matches!(
        groups.regions.regions[0].classes[..],
        [RegionClass::Chamfer(_)]
    ));
}

#[test]
fn multifeature_s_faces_on_its_hull_are_its_box_s_six_sides_and_the_four_chamfers_round_one() {
    let part = read(&golf_test_data::MULTIFEATURE);
    let found = hull(&part);
    let s = core::f64::consts::FRAC_1_SQRT_2;
    let mut expected = vec![
        Vector3::X,
        -Vector3::X,
        Vector3::Y,
        -Vector3::Y,
        Vector3::Z,
        -Vector3::Z,
        Vector3::new(0., s, s),
        Vector3::new(0., s, -s),
        Vector3::new(s, s, 0.),
        Vector3::new(-s, s, 0.),
    ];
    for face in on_hull(&found, OnHull::Fully) {
        let normal = part
            .face(face)
            .expect("a face")
            .plane_frame_local()
            .expect("its frame")
            .expect("a plane")
            .z_dir;
        let place = expected
            .iter()
            .position(|n| (*n - normal).length() <= ROUNDING)
            .unwrap_or_else(|| panic!("{face:?} along {normal:?}"));
        expected.remove(place);
    }
    assert_eq!(expected, vec![]);
    let groups = Groups::build(&part, &Hints::build(&part));
    assert_eq!(found.regions(&groups.regions).len(), 10);
}

/// The parts of an assembly file, with their names, and its instances.
fn assembly_of(data: &TestData) -> (Vec<(String, Arc<Part>)>, Vec<Instance>) {
    let read = golf_step_io::read(&data.bytes(), &Default::default()).expect("the file reads");
    let keys = read.assembly.parts().map(|(k, _)| k).collect::<Vec<_>>();
    let parts = read
        .assembly
        .parts()
        .map(|(_, p)| (p.name().unwrap_or("").to_owned(), p.clone()))
        .collect();
    let instances = read
        .assembly
        .body_instances()
        .iter()
        .map(|i| Instance {
            part: keys
                .iter()
                .position(|&k| k == read.assembly.placed_body(i.key).expect("placed body").part)
                .expect("an instance's part is a part"),
            placement: i.placement.rigid(),
        })
        .collect();
    (parts, instances)
}

/// The assembly features of `instances` of `parts` within half a millimetre.
fn assembly_features(parts: &[(String, Arc<Part>)], instances: &[Instance]) -> AssemblyFeatures {
    let holes = parts
        .iter()
        .map(|(_, part)| machined(part).holes)
        .collect::<Vec<_>>();
    let parts = parts
        .iter()
        .zip(&holes)
        .map(|((_, part), holes)| AssemblyPart { part, holes })
        .collect::<Vec<_>>();
    let options = AssemblyOptions {
        within: 0.5,
        overlap_thickness: None,
    };
    let found =
        AssemblyFeatures::build(&parts, instances, &options).expect("the assembly is measured");
    assert_eq!(found.skipped, vec![]);
    found
}

/// The faces at `places` in the part's key order.
fn faces_at(part: &Part, places: &[usize]) -> Vec<FaceKey> {
    let keys = part.faces().map(|(k, _)| k).collect::<Vec<_>>();
    places.iter().map(|&p| keys[p]).collect()
}

#[test]
fn wet3_s_balls_overlap_where_each_molecule_s_small_balls_meet_its_big_one_by_their_lens() {
    let (parts, instances) = assembly_of(&golf_test_data::WET3);
    assert_eq!(
        parts.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["big_ball", "smol_ball"]
    );
    let found = assembly_features(&parts, &instances);
    let pairs = [[0, 1], [0, 2], [3, 5], [4, 5], [6, 7], [7, 8]];
    assert_eq!(
        found
            .contacts
            .iter()
            .map(|c| c.instances)
            .collect::<Vec<_>>(),
        pairs
    );
    for contact in &found.contacts {
        let [a, b] = contact.instances.map(|i| &parts[instances[i].part].1);
        assert_eq!(contact.faces(), [faces_at(a, &[0]), faces_at(b, &[0])]);
    }
    // Each overlap is the lens two balls enclose, from their radii and how far apart their centres
    // are.
    let ball = |i: usize| {
        let part = &parts[instances[i].part].1;
        let (_, face) = part.faces().next().expect("a ball's face");
        let surface = face.surface_local();
        let radius = surface.geometry.radius().expect("a sphere's radius");
        let centre = instances[i].placement * (surface.isometry * Vector3::ZERO);
        (centre, radius)
    };
    assert_eq!(
        found
            .overlaps
            .iter()
            .map(|o| o.instances)
            .collect::<Vec<_>>(),
        pairs
    );
    for overlap in &found.overlaps {
        let [(p, r), (q, s)] = overlap.instances.map(ball);
        let d = (p - q).length();
        let lens = PI
            * (r + s - d).powi(2)
            * (d * d + 2. * d * s - 3. * s * s + 2. * d * r + 6. * s * r - 3. * r * r)
            / (12. * d);
        assert!(overlap.exact);
        assert!(
            (overlap.volume - lens).abs() <= VOLUME * lens,
            "{overlap:?} {lens}"
        );
    }
}

#[test]
fn project_v3_s_hub_touches_its_trapezoid_rectangle_and_circle_on_their_shared_faces() {
    let (parts, instances) = assembly_of(&golf_test_data::PROJECT_V3);
    assert_eq!(
        parts.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["Hub", "Trapezoid", "Rectangle", "Circle"]
    );
    let found = assembly_features(&parts, &instances);
    assert_eq!(found.overlaps, vec![]);
    let touching = found
        .contacts
        .iter()
        .map(|c| (c.instances, c.contacts.state))
        .collect::<Vec<_>>();
    assert_eq!(
        touching,
        [[0, 1], [0, 2], [0, 3]].map(|pair| (pair, golf_clearance::State::Touch))
    );
    let [hub, trapezoid] = [0, 1].map(|i| &parts[i].1);
    assert_eq!(
        found.contacts[0].faces(),
        [
            faces_at(hub, &[0, 1, 2, 3, 4, 30, 31, 32, 33]),
            faces_at(trapezoid, &[1, 2, 3, 4, 5, 16, 17, 18, 19])
        ]
    );
}

#[test]
fn a_longer_rectangle_through_project_v0_s_hub_overlaps_it_in_two_places() {
    let (mut parts, instances) = assembly_of(&golf_test_data::PROJECT_V0);
    let (rectangle, _) = assembly_of(&golf_test_data::RECTANGLE_V2_0);
    let old = parts
        .iter()
        .position(|(n, _)| n == "Rectangle")
        .expect("a rectangle");
    parts[old] = rectangle.into_iter().next().expect("the new rectangle");
    let hub = parts.iter().position(|(n, _)| n == "Hub").expect("a hub");
    let found = assembly_features(&parts, &instances);
    let at = |part: usize| {
        instances
            .iter()
            .position(|i| i.part == part)
            .expect("an instance")
    };
    let mut pair = [at(old), at(hub)];
    pair.sort();
    assert_eq!(
        found
            .overlaps
            .iter()
            .map(|o| o.instances)
            .collect::<Vec<_>>(),
        [pair, pair],
        "{:?}",
        found.overlaps
    );
    // The rectangle passes through either side of the hub alike: the pieces mirror each other
    // across x = 0, each of the volume measured when this was written.
    let [left, right] = &found.overlaps[..] else {
        unreachable!()
    };
    assert!(left.exact && right.exact);
    assert!((left.bounds.min.x + right.bounds.max.x).abs() <= WIDTH);
    assert!((left.bounds.max.x + right.bounds.min.x).abs() <= WIDTH);
    for piece in [left, right] {
        assert!(
            (piece.volume - 147.871_419).abs() <= VOLUME * 147.871_419,
            "{piece:?}"
        );
    }
}
