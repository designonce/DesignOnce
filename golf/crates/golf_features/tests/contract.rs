/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md, on parts golf_ops builds.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::FRAC_PI_4;
use core::f64::consts::FRAC_PI_6;
use core::f64::consts::PI;
use core::f64::consts::SQRT_2;
use core::f64::consts::TAU;
use std::collections::BTreeMap;
use std::sync::Arc;

use golf_core::geometry::Curvature;
use golf_core::geometry::Dihedral;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::Entity;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Isometry;
use golf_core::geometry::Surface;
use golf_core::geometry::isometry_from_axes;
use golf_core::part::Part;
use golf_features::AXIS_TOLERANCE;
use golf_features::Approaches;
use golf_features::AssemblyFeatures;
use golf_features::AssemblyOptions;
use golf_features::AssemblyPart;
use golf_features::Bend;
use golf_features::BendClearance;
use golf_features::BendSegment;
use golf_features::Blockage;
use golf_features::CoaxialGroup;
use golf_features::EdgeChain;
use golf_features::FLAT_TOLERANCE;
use golf_features::FeatureError;
use golf_features::FilletKind;
use golf_features::FlatClash;
use golf_features::FlatPart;
use golf_features::FlatPattern;
use golf_features::FlatSkipped;
use golf_features::FoldOrder;
use golf_features::FolderTooling;
use golf_features::Folding;
use golf_features::Groups;
use golf_features::Hints;
use golf_features::Hole;
use golf_features::HoleKind;
use golf_features::HoleSection;
use golf_features::Hull;
use golf_features::Instance;
use golf_features::Join;
use golf_features::Machine;
use golf_features::Machined;
use golf_features::MadeBend;
use golf_features::Molded;
use golf_features::OffsetNormals;
use golf_features::OnHull;
use golf_features::PressBrakeTooling;
use golf_features::RegionClass;
use golf_features::STROKE_STEP;
use golf_features::Setup;
use golf_features::SheetMetal;
use golf_features::SheetOptions;
use golf_features::Skipped;
use golf_features::SmoothComponent;
use golf_features::Span;
use golf_features::StockConfidence;
use golf_features::StuckBend;
use golf_features::Thread;
use golf_features::Tool;
use golf_features::ToolWidth;
use golf_features::Tooling;
use golf_ops::Axis as SketchAxis;
use golf_ops::BooleanOp;
use golf_ops::Helical;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_spaces::Isometry3;
use golf_spaces::MeshTolerance;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_threads::Side as ThreadSide;
use golf_threads::Spec;
use golf_threads::Taper;
use golf_visibility::MeshedBody;

/// The angular tolerance and least radius the tests recognise an edge's shape with.
const SHAPE: (f64, f64) = (1e-9, 1e-6);

/// How far an angle or a radius found from a part may be from its closed form by rounding.
const ROUNDING: f64 = 1e-9;

fn placed(mut part: golf_core::part::Part, at: &golf_spaces::Isometry3) -> golf_core::part::Part {
    part.edit(|operation| operation.move_by(at))
        .expect("the fixture movement is rigid");
    part
}

fn block(x: f64, y: f64, z: f64) -> Part {
    golf_ops::cuboid(x, y, z).expect("a block").0
}

/// `target` less `tool` moved by `(x, y, z)`.
fn cut(target: &mut Part, tool: Part, (x, y, z): (f64, f64, f64)) {
    golf_ops::boolean(
        target,
        &placed(tool, &Isometry3::translation(x, y, z)),
        BooleanOp::Cut,
    )
    .expect("the cut");
}

fn cylinder(radius: f64, height: f64) -> Part {
    golf_ops::cylinder(radius, height).expect("a cylinder").0
}

/// The faces on the surfaces `keep` accepts, in key order.
fn faces_on(part: &Part, keep: impl Fn(&Surface) -> bool) -> Vec<FaceKey> {
    part.faces()
        .filter(|(_, face)| keep(face.surface_local().geometry))
        .map(|(key, _)| key)
        .collect()
}

fn cylinders_of(part: &Part, radius: f64) -> Vec<FaceKey> {
    faces_on(
        part,
        |s| matches!(s, Surface::Cylinder(c) if (c.radius() - radius).abs() <= ROUNDING),
    )
}

/// The edge both faces use.
fn edge_between(hints: &Hints, a: FaceKey, b: FaceKey) -> EdgeKey {
    let mut faces = [a, b];
    faces.sort();
    *hints
        .joins
        .iter()
        .find(|(_, join)| {
            let mut sides = join.faces;
            sides.sort();
            sides == faces
        })
        .expect("the faces share an edge")
        .0
}

#[test]
fn long_cylinder_and_bore_keep_their_bend() {
    let rod = cylinder(1., 900.);
    let mut bar = block(6., 6., 900.);
    cut(&mut bar, cylinder(1., 902.), (3., 3., -1.));
    for (part, expected) in [
        (&rod, golf_core::geometry::Curvature::Convex),
        (&bar, golf_core::geometry::Curvature::Concave),
    ] {
        let [side] = cylinders_of(part, 1.)[..] else {
            panic!("one cylindrical face")
        };
        assert_eq!(
            part.face(side)
                .expect("cylindrical face")
                .curvature()
                .expect("prepared domain"),
            Some(expected)
        );
    }
}

#[test]
fn a_block_s_edges_are_convex_at_three_right_angles_and_make_one_chain() {
    let part = block(4., 3., 2.);
    let hints = Hints::build(&part);
    assert_eq!(hints.joins.len(), 12);
    for join in hints.joins.values() {
        let (min, max) = join.dihedral.range();
        assert!(
            join.dihedral.is_convex()
                && join.dihedral.is_constant_angle()
                && (min - 3. * FRAC_PI_2).abs() <= ROUNDING,
            "{join:?} {max}"
        );
    }
    assert_eq!(hints.concave_edges().count(), 0);
    assert_eq!(hints.smooth_edges().count(), 0);
    assert!(hints.concave_fillets.is_empty() && hints.convex_fillets.is_empty());
    let groups = Groups::build(&part, &hints);
    assert_eq!(
        groups,
        Groups {
            coaxial: vec![],
            smooth_components: vec![],
            concave_chains: vec![],
            convex_chains: vec![EdgeChain {
                edges: hints.joins.keys().copied().collect()
            }],
            offset_groups: groups.offset_groups.clone(),
            regions: groups.regions.clone(),
            wall_loops: vec![],
            draft_loops: vec![],
            skipped: vec![],
        }
    );
    assert!(hints.skipped.is_empty());
}

#[test]
fn a_rounded_edge_is_a_convex_fillet_between_two_planes_joined_smoothly_to_both() {
    let mut part = block(4., 3., 2.);
    let edge = part.edges().next().expect("an edge").0;
    golf_ops::fillet(&mut part, &[edge], 0.5).expect("the round");
    let hints = Hints::build(&part);
    let [round] = cylinders_of(&part, 0.5)[..] else {
        panic!("one round");
    };
    let smooth = hints.smooth_edges().collect::<Vec<_>>();
    assert_eq!(smooth.len(), 2);
    for edge in &smooth {
        let (low, high) = hints.joins[edge].bend.expect("planes and a cylinder bend");
        assert!(
            (low + 2.).abs() <= ROUNDING && (high + 2.).abs() <= ROUNDING,
            "{low} {high}"
        );
    }
    let mut sides = smooth
        .iter()
        .map(|edge| {
            let join = hints.joins[edge];
            match join.faces {
                [f, other] | [other, f] if f == round => other,
                _ => panic!("a smooth edge of the round"),
            }
        })
        .collect::<Vec<_>>();
    sides.sort();
    assert!(hints.concave_fillets.is_empty());
    let [fillet] = &hints.convex_fillets[..] else {
        panic!("one fillet: {:?}", hints.convex_fillets);
    };
    assert_eq!(fillet.face, round);
    assert_eq!(fillet.kind, FilletKind::Cylindrical { radius: 0.5 });
    assert_eq!(fillet.sides, Some([sides[0], sides[1]]));
    let sweep = fillet.sweep.expect("a cylinder turns");
    assert!((sweep - FRAC_PI_2).abs() <= ROUNDING, "{sweep}");
    let groups = Groups::build(&part, &hints);
    let mut faces = vec![round, sides[0], sides[1]];
    faces.sort();
    assert_eq!(
        groups.smooth_components,
        vec![SmoothComponent {
            faces,
            edges: smooth
        }]
    );
    assert_eq!(
        groups
            .coaxial
            .iter()
            .map(|g| g.faces.clone())
            .collect::<Vec<_>>(),
        vec![vec![round]]
    );
}

#[test]
fn a_half_round_groove_is_a_concave_fillet_between_the_faces_either_side() {
    let mut part = block(4., 4., 2.);
    cut(&mut part, cylinder(1., 4.), (4., 2., -1.));
    let hints = Hints::build(&part);
    let [groove] = cylinders_of(&part, 1.)[..] else {
        panic!("one groove");
    };
    assert!(hints.convex_fillets.is_empty());
    let [fillet] = &hints.concave_fillets[..] else {
        panic!("one fillet: {:?}", hints.concave_fillets);
    };
    assert_eq!(fillet.face, groove);
    assert_eq!(fillet.kind, FilletKind::Cylindrical { radius: 1. });
    let sweep = fillet.sweep.expect("a cylinder turns");
    assert!((sweep - PI).abs() <= ROUNDING, "{sweep}");
    // The ends are arcs of the groove's radius; the sides are the two pieces of the face it cuts.
    let sides = faces_on(&part, |s| matches!(s, Surface::Plane(_)))
        .into_iter()
        .filter(|&f| {
            part.face(f)
                .expect("a face")
                .plane_frame_local()
                .expect("a plane's frame")
                .is_some_and(|frame| frame.z_dir.x > 0.5)
        })
        .collect::<Vec<_>>();
    assert_eq!(sides.len(), 2);
    assert_eq!(fillet.sides, Some([sides[0], sides[1]]));
}

#[test]
fn a_bore_its_counterbore_and_the_floor_between_them_are_one_coaxial_group() {
    let mut part = block(6., 6., 4.);
    cut(&mut part, cylinder(1., 6.), (3., 3., -1.));
    cut(&mut part, cylinder(2., 2.), (3., 3., 3.));
    cut(&mut part, cylinder(0.5, 6.), (1., 1., -1.));
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let [bore] = cylinders_of(&part, 1.)[..] else {
        panic!("one bore");
    };
    let [wall] = cylinders_of(&part, 2.)[..] else {
        panic!("one counterbore");
    };
    let [small] = cylinders_of(&part, 0.5)[..] else {
        panic!("one small bore");
    };
    let floors = faces_on(&part, |s| matches!(s, Surface::Plane(_)))
        .into_iter()
        .filter(|&f| part.face(f).expect("a face").loops().len() == 2)
        .filter(|&f| {
            part.face(f)
                .expect("a face")
                .loops()
                .iter()
                .flatten()
                .all(|c| c.edge.shape(SHAPE.0, SHAPE.1).1.is_some())
        })
        .collect::<Vec<_>>();
    let [floor] = floors[..] else {
        panic!("one floor: {floors:?}");
    };
    let mut first = vec![bore, wall, floor];
    first.sort();
    let mut found = groups
        .coaxial
        .iter()
        .map(|CoaxialGroup { faces, .. }| faces.clone())
        .collect::<Vec<_>>();
    found.sort();
    let mut expected = vec![first, vec![small]];
    expected.sort();
    assert_eq!(found, expected);
    // The floor meets the counterbore's wall at the one concave edge.
    assert_eq!(
        groups.concave_chains,
        vec![EdgeChain {
            edges: vec![edge_between(&hints, floor, wall)]
        }]
    );
    assert!(hints.concave_fillets.is_empty() && hints.convex_fillets.is_empty());
}

#[test]
fn a_pocket_s_concave_edges_are_one_chain_and_its_rim_a_convex_chain_apart_from_the_block_s() {
    let mut part = block(6., 6., 3.);
    cut(&mut part, block(2., 2., 2.), (2., 2., 2.));
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let sizes = |chains: &[EdgeChain]| {
        let mut sizes = chains.iter().map(|c| c.edges.len()).collect::<Vec<_>>();
        sizes.sort();
        sizes
    };
    assert_eq!(sizes(&groups.concave_chains), vec![8]);
    assert_eq!(sizes(&groups.convex_chains), vec![4, 12]);
    let concave = hints.concave_edges().collect::<Vec<_>>();
    assert_eq!(groups.concave_chains[0].edges, concave);
    for edge in concave {
        let dihedral = hints.joins[&edge].dihedral;
        assert!(
            matches!(dihedral, Dihedral::Concave { min, max }
                if min == max && (min - FRAC_PI_2).abs() <= ROUNDING),
            "{dihedral:?}"
        );
    }
}

/// The coaxial groups' faces, sorted.
fn coaxial_faces(groups: &Groups) -> Vec<Vec<FaceKey>> {
    let mut found = groups
        .coaxial
        .iter()
        .map(|group| group.faces.clone())
        .collect::<Vec<_>>();
    found.sort();
    found
}

#[test]
fn a_disc_is_about_the_axis_of_its_one_loop_of_circles() {
    let part = cylinder(1., 2.);
    let groups = Groups::build(&part, &Hints::build(&part));
    assert_eq!(
        coaxial_faces(&groups),
        vec![part.faces().map(|(key, _)| key).collect::<Vec<_>>()]
    );
}

#[test]
fn a_lone_cone_is_no_group() {
    let mut part = block(6., 6., 2.);
    let (cone, _) = golf_ops::cone(2., 1., 4.).expect("a cone");
    cut(&mut part, cone, (3., 3., -1.));
    assert_eq!(faces_on(&part, |s| matches!(s, Surface::Cone(_))).len(), 1);
    let groups = Groups::build(&part, &Hints::build(&part));
    assert_eq!(coaxial_faces(&groups), Vec::<Vec<FaceKey>>::new());
}

#[test]
fn bores_whose_axes_are_within_the_tolerance_are_one_group_and_further_apart_two() {
    for (offset, together) in [(0.5 * AXIS_TOLERANCE, true), (5. * AXIS_TOLERANCE, false)] {
        let mut part = block(6., 6., 4.);
        cut(&mut part, cylinder(1., 6.), (3., 3., -1.));
        cut(&mut part, cylinder(2., 2.), (3. + offset, 3., 3.));
        let groups = Groups::build(&part, &Hints::build(&part));
        let [bore] = cylinders_of(&part, 1.)[..] else {
            panic!("one bore");
        };
        let [wall] = cylinders_of(&part, 2.)[..] else {
            panic!("one counterbore");
        };
        let found = coaxial_faces(&groups);
        match together {
            true => {
                let [group] = &found[..] else {
                    panic!("one group: {found:?}");
                };
                assert!(group.contains(&bore) && group.contains(&wall), "{found:?}");
            }
            false => assert_eq!(found, vec![vec![bore], vec![wall]]),
        }
    }
}

#[test]
fn a_ball_end_on_a_bore_s_axis_joins_the_bore_s_group() {
    let mut part = block(6., 6., 6.);
    cut(&mut part, cylinder(1., 4.), (3., 3., 3.));
    let (ball, _) = golf_ops::sphere(1.5).expect("a ball");
    cut(&mut part, ball, (3., 3., 3.));
    let [bore] = cylinders_of(&part, 1.)[..] else {
        panic!("one bore");
    };
    let [end] = faces_on(&part, |s| matches!(s, Surface::Sphere(_)))[..] else {
        panic!("one ball end");
    };
    let groups = Groups::build(&part, &Hints::build(&part));
    let mut expected = vec![bore, end];
    expected.sort();
    assert_eq!(coaxial_faces(&groups), vec![expected]);
}

#[test]
fn an_edge_both_convex_and_concave_is_in_both_lists_and_not_smooth() {
    let edge = golf_core::geometry::SlotMap::<golf_core::geometry::Edge, ()>::new().insert(());
    let mut faces = golf_core::geometry::SlotMap::<golf_core::geometry::Face, ()>::new();
    let pair = [faces.insert(()), faces.insert(())];
    let hints = Hints {
        joins: [(
            edge,
            Join {
                faces: pair,
                dihedral: Dihedral::Variable { min: 2., max: 4. },
                bend: None,
            },
        )]
        .into(),
        concave_fillets: vec![],
        convex_fillets: vec![],
        offset_pairs: vec![],
        skipped: vec![],
    };
    assert_eq!(hints.concave_edges().collect::<Vec<_>>(), vec![edge]);
    assert_eq!(hints.convex_edges().collect::<Vec<_>>(), vec![edge]);
    assert_eq!(hints.smooth_edges().count(), 0);
}

/// The edges of `part` along z.
fn upright_edges(part: &Part) -> Vec<EdgeKey> {
    part.edges()
        .filter(|(_, edge)| {
            edge.tangent_at_share_local(0.5)
                .is_ok_and(|t| t.z.abs() > 1. - ROUNDING)
        })
        .map(|(key, _)| key)
        .collect()
}

/// A block `x` by `y` by `z` with its edges along z rounded to `radius`.
fn rounded_block(x: f64, y: f64, z: f64, radius: f64) -> Part {
    let mut part = block(x, y, z);
    let edges = upright_edges(&part);
    golf_ops::fillet(&mut part, &edges, radius).expect("the rounds");
    part
}

#[test]
fn tangent_convex_and_concave_cylinders_with_equal_radii_share_a_region() {
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::Plane(
        golf_spaces::Rigid::IDENTITY,
    ));
    sketch
        .arc(Point2::new(0., 5.), Point2::ZERO, FRAC_PI_2)
        .expect("first quarter circle");
    sketch
        .arc(Point2::new(10., 5.), Point2::new(5., 5.), -FRAC_PI_2)
        .expect("opposite quarter circle");
    let ends = [
        Point2::new(10., 10.),
        Point2::new(12., 10.),
        Point2::new(12., -2.),
        Point2::new(0., -2.),
        Point2::ZERO,
    ];
    for edge in ends.windows(2) {
        sketch.segment(edge[0], edge[1]);
    }
    let wires = golf_sketch::wires(&sketch, ROUNDING).expect("a closed outline");
    let [outline] = &golf_sketch::regions(&wires)[..] else {
        panic!("one sketch region")
    };
    let part = golf_ops::extrude(outline, &Isometry3::IDENTITY, 3.)
        .expect("extruded outline")
        .0;
    let [a, b] = cylinders_of(&part, 5.)[..] else {
        panic!("two radius-five walls")
    };
    let hints = Hints::build(&part);
    let edge = edge_between(&hints, a, b);
    assert_eq!(hints.joins[&edge].dihedral, Dihedral::Smooth);
    let (low, high) = hints.joins[&edge].bend.expect("cancelling bend");
    assert!(low.abs().max(high.abs()) < ROUNDING);
    let groups = Groups::build(&part, &hints);
    assert!(
        groups
            .regions
            .regions
            .iter()
            .any(|r| r.faces.contains(&a) && r.faces.contains(&b))
    );
}

#[test]
fn a_pocket_is_one_region_whose_rim_is_its_top_edges() {
    let mut part = block(6., 6., 3.);
    cut(&mut part, block(2., 2., 2.), (2., 2., 2.));
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let regions = &groups.regions;
    let pocket = regions
        .regions
        .iter()
        .position(|r| r.faces.len() > 1)
        .expect("a pocket region");
    assert_eq!(
        regions
            .regions
            .iter()
            .map(|r| r.faces.len())
            .collect::<Vec<_>>()
            .iter()
            .sum::<usize>(),
        part.faces().count()
    );
    assert_eq!(regions.regions[pocket].faces.len(), 5);
    let neighbors = regions.neighbors(pocket).collect::<Vec<_>>();
    let [(top, edges)] = neighbors[..] else {
        panic!("the pocket meets the top alone: {neighbors:?}");
    };
    assert_eq!(regions.regions[top].faces.len(), 1);
    assert_eq!(edges.len(), 4);
    assert_eq!(regions.rim(pocket), edges.to_vec());
    for edge in edges {
        assert!(hints.joins[edge].dihedral.is_convex());
    }
}

#[test]
fn a_boss_s_rounded_side_is_a_wall_loop_of_a_whole_turn_and_each_round_a_fillet_region() {
    let part = rounded_block(4., 4., 2., 0.5);
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let [wall] = &groups.wall_loops[..] else {
        panic!("one wall loop: {:?}", groups.wall_loops);
    };
    assert_eq!(groups.draft_loops, groups.wall_loops);
    assert_eq!(wall.faces.len(), 8);
    assert!((wall.turn - TAU).abs() <= ROUNDING, "{}", wall.turn);
    assert!(wall.direction.z.abs() > 1. - ROUNDING);
    assert!(wall.edges.iter().all(|e| e.turn == 0.));
    assert_eq!(wall.convex_edges, Vec::<EdgeKey>::new());
    let rounds = cylinders_of(&part, 0.5);
    assert_eq!(rounds.len(), 4);
    assert_eq!(groups.regions.regions.len(), part.faces().count());
    for region in &groups.regions.regions {
        let expected = match rounds.contains(&region.faces[0]) {
            true => vec![RegionClass::Fillet {
                curvature: Some(Curvature::Convex),
                radius: 0.5,
            }],
            false => vec![],
        };
        assert_eq!(region.classes, expected);
    }
}

#[test]
fn a_rounded_pocket_s_side_is_a_wall_loop_of_less_a_whole_turn_in_the_pocket_s_region() {
    let mut part = block(6., 6., 3.);
    cut(&mut part, rounded_block(2., 2., 2., 0.5), (2., 2., 2.));
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let [wall] = &groups.wall_loops[..] else {
        panic!("one wall loop: {:?}", groups.wall_loops);
    };
    assert_eq!(wall.faces.len(), 8);
    assert!((wall.turn + TAU).abs() <= ROUNDING, "{}", wall.turn);
    let mut sizes = groups
        .regions
        .regions
        .iter()
        .map(|r| r.faces.len())
        .collect::<Vec<_>>();
    sizes.sort();
    assert_eq!(sizes, vec![1, 1, 1, 1, 1, 1, 9]);
}

#[test]
fn a_drafted_side_is_in_the_draft_loop_and_not_the_wall_loop() {
    let mut part = block(4., 4., 2.);
    let drafted = faces_on(&part, |s| matches!(s, Surface::Plane(_)))
        .into_iter()
        .filter(|&f| {
            part.face(f)
                .expect("a face")
                .plane_frame_local()
                .expect("a plane's frame")
                .is_some_and(|frame| frame.z_dir.x > 0.5)
        })
        .collect::<Vec<_>>();
    let neutral = golf_surfacing::Through {
        point: golf_spaces::Point3::ZERO,
        direction: golf_spaces::Vector3::Z,
    };
    golf_ops::draft(&mut part, &drafted, &neutral, 5f64.to_radians()).expect("the draft");
    // Round the upright edge at the origin, away from the drafted side.
    let edge = upright_edges(&part)
        .into_iter()
        .find(|&e| {
            part.edge(e)
                .expect("an edge")
                .point_at_share_local(0.5)
                .x
                .abs()
                <= ROUNDING
                && part
                    .edge(e)
                    .expect("an edge")
                    .point_at_share_local(0.5)
                    .y
                    .abs()
                    <= ROUNDING
        })
        .expect("the edge at the origin");
    golf_ops::fillet(&mut part, &[edge], 0.5).expect("the round");
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let [wall] = &groups.wall_loops[..] else {
        panic!("one wall loop: {:?}", groups.wall_loops);
    };
    let [draft] = &groups.draft_loops[..] else {
        panic!("one draft loop: {:?}", groups.draft_loops);
    };
    let faces = |l: &golf_features::WallLoop| {
        let mut faces = l.faces.iter().map(|f| f.face).collect::<Vec<_>>();
        faces.sort();
        faces
    };
    let side = part
        .faces()
        .find(|(key, _)| {
            part.face(*key)
                .expect("a listed face")
                .plane_frame_local()
                .ok()
                .flatten()
                .is_some_and(|frame| frame.z_dir.x > 0.5)
        })
        .expect("the drafted side")
        .0;
    assert_eq!(faces(wall).len(), 4);
    assert!(!faces(wall).contains(&side));
    let mut with_side = faces(wall);
    with_side.push(side);
    with_side.sort();
    assert_eq!(faces(draft), with_side);
}

#[test]
fn a_chamfered_bore_rim_is_a_chamfer_of_one_cone_as_wide_as_its_slant() {
    let mut part = block(6., 6., 4.);
    cut(&mut part, cylinder(1., 6.), (3., 3., -1.));
    let rim = part
        .edges()
        .find(|(_, e)| {
            e.shape(SHAPE.0, SHAPE.1).1.is_some()
                && (e.point_at_share_local(0.).z - 4.).abs() <= ROUNDING
        })
        .expect("the bore's top rim")
        .0;
    golf_ops::chamfer(&mut part, &[rim], 0.5).expect("the chamfer");
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let [cone] = faces_on(&part, |s| matches!(s, Surface::Cone(_)))[..] else {
        panic!("one cone");
    };
    let region = groups
        .regions
        .regions
        .iter()
        .find(|r| r.faces == vec![cone])
        .expect("the cone's region");
    let [RegionClass::Chamfer(chamfer)] = &region.classes[..] else {
        panic!("a chamfer: {:?}", region.classes);
    };
    let slant = 0.5 * 2f64.sqrt();
    assert!((chamfer.width - slant).abs() <= ROUNDING, "{chamfer:?}");
    assert_eq!((chamfer.long.len(), chamfer.short.len()), (1, 1));
    let radius = |edge: EdgeKey| part.edge(edge).expect("a rim").shape(SHAPE.0, SHAPE.1).1;
    assert_eq!(
        (
            radius(chamfer.long[0]).map(|r| (r * 1e6).round()),
            radius(chamfer.short[0]).map(|r| (r * 1e6).round())
        ),
        (Some(1.5e6), Some(1e6))
    );
    let [face] = &chamfer.faces[..] else {
        panic!("one face");
    };
    let distance = face.rim_distance.expect("a distance");
    assert!((distance - slant).abs() <= ROUNDING, "{face:?}");
    for angle in [face.long_angle, face.short_angle] {
        let angle = angle.expect("an angle");
        assert!((angle - 5. * PI / 4.).abs() <= ROUNDING, "{face:?}");
    }
}

#[test]
fn rounds_about_two_axes_grow_a_wall_loop_about_each_whatever_order_they_are_met_in() {
    let mut part = block(4., 4., 2.);
    let at = |x: f64, y: f64, z: f64| {
        part.edges()
            .find(|(_, e)| {
                let m = e.point_at_share_local(0.5);
                (m.x - x).abs() <= ROUNDING
                    && (m.y - y).abs() <= ROUNDING
                    && (m.z - z).abs() <= ROUNDING
            })
            .expect("an edge there")
            .0
    };
    let edges = [at(4., 0., 1.), at(2., 4., 2.), at(2., 4., 0.)];
    golf_ops::fillet(&mut part, &edges, 0.5).expect("the rounds");
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let mut loops = groups
        .wall_loops
        .iter()
        .map(|l| {
            (
                l.faces.len(),
                l.convex_edges.len(),
                l.edges.iter().filter(|e| e.turn != 0.).count(),
            )
        })
        .collect::<Vec<_>>();
    loops.sort();
    // About z: the round and four sides, turning at three corners; about x: two rounds, the top,
    // the bottom and two sides, turning at the two corners of the open side.
    assert_eq!(loops, vec![(5, 3, 3), (6, 2, 2)]);
    for wall in &groups.wall_loops {
        assert!((wall.turn - TAU).abs() <= ROUNDING, "{}", wall.turn);
        for edge in wall.edges.iter().filter(|e| e.turn != 0.) {
            assert!((edge.turn - FRAC_PI_2).abs() <= ROUNDING, "{edge:?}");
        }
    }
}

#[test]
fn sides_meeting_within_a_degree_of_flat_are_smooth_and_one_region() {
    let bend = 0.5_f64.to_radians();
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.polygon(&[
        golf_spaces::Point2::new(0., 0.),
        golf_spaces::Point2::new(4., 0.),
        golf_spaces::Point2::new(8., 4. * golf_spaces::real::tan(bend)),
        golf_spaces::Point2::new(8., 4.),
        golf_spaces::Point2::new(0., 4.),
    ]);
    let wires = golf_sketch::wires(&sketch, 1e-9).expect("the outline");
    let [region] = &golf_sketch::regions(&wires)[..] else {
        panic!("one region");
    };
    let (part, _) = golf_ops::extrude(region, &Isometry3::IDENTITY, 2.).expect("the block");
    let hints = Hints::build(&part);
    let smooth = hints.smooth_edges().collect::<Vec<_>>();
    let [edge] = smooth[..] else {
        panic!("one smooth edge: {smooth:?}");
    };
    let join = hints.joins[&edge];
    assert_eq!(join.bend, Some((0., 0.)));
    let groups = Groups::build(&part, &hints);
    let mut faces = join.faces.to_vec();
    faces.sort();
    assert!(
        groups.regions.regions.iter().any(|r| r.faces == faces),
        "{:?}",
        groups.regions
    );
}

/// The offset pairs, as their faces' surface kinds, separations to the nearest 1e-6 mm and facings.
fn pairs_of(part: &Part, hints: &Hints) -> Vec<(String, String, i64, OffsetNormals)> {
    let kind = |f| {
        format!(
            "{:?}",
            part.face(f)
                .expect("a face")
                .surface_local()
                .geometry
                .kind()
        )
    };
    let mut found = hints
        .offset_pairs
        .iter()
        .map(|p| {
            (
                kind(p.faces[0]),
                kind(p.faces[1]),
                (p.separation * 1e6).round() as i64,
                p.normals,
            )
        })
        .collect::<Vec<_>>();
    found.sort();
    found
}

#[test]
fn a_block_s_opposite_sides_are_back_to_back_offset_pairs_one_group_each() {
    let part = block(4., 3., 2.);
    let hints = Hints::build(&part);
    let plane = || "Plane".to_owned();
    assert_eq!(
        pairs_of(&part, &hints),
        [2_000_000, 3_000_000, 4_000_000]
            .map(|s| (plane(), plane(), s, OffsetNormals::BackToBack))
            .to_vec()
    );
    let groups = Groups::build(&part, &hints);
    let mut found = groups
        .offset_groups
        .iter()
        .map(|g| {
            let mut sides = [g.sides[0].clone(), g.sides[1].clone()];
            sides.sort();
            sides
        })
        .collect::<Vec<_>>();
    found.sort();
    let mut expected = hints
        .offset_pairs
        .iter()
        .map(|p| [vec![p.faces[0]], vec![p.faces[1]]])
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(found, expected);
}

#[test]
fn a_slot_s_faces_pair_wherever_they_come_within_the_tolerance_across_their_separation() {
    let mut slotted = block(6., 4., 2.);
    cut(&mut slotted, block(2., 6., 2.), (2., -1., 1.));
    let hints = Hints::build(&slotted);
    let plane = |s: i64, n| ("Plane".to_owned(), "Plane".to_owned(), s * 1_000_000, n);
    use OffsetNormals::BackToBack as B;
    use OffsetNormals::Facing as F;
    use OffsetNormals::Same as S;
    // The slot's floor pairs with the top on either side, which it only meets in projection at the
    // slot's edges; the walls face each other, and each pairs with the block's end beyond it.
    let mut expected = vec![
        plane(1, S),
        plane(1, S),
        plane(1, B),
        plane(2, F),
        plane(2, B),
        plane(2, B),
        plane(2, B),
        plane(2, B),
        plane(4, S),
        plane(4, S),
        plane(4, B),
        plane(6, B),
    ];
    expected.sort();
    assert_eq!(pairs_of(&slotted, &hints), expected);
}

#[test]
fn a_tube_s_walls_are_back_to_back_and_a_pin_in_a_bore_faces_it() {
    let mut tube = cylinder(2., 3.);
    cut(&mut tube, cylinder(1., 5.), (0., 0., -1.));
    let hints = Hints::build(&tube);
    // Pairs of planes come first, then pairs of cylinders.
    let found = hints
        .offset_pairs
        .iter()
        .map(|p| ((p.separation * 1e6).round() as i64, p.normals))
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        vec![
            (3_000_000, OffsetNormals::BackToBack),
            (1_000_000, OffsetNormals::BackToBack)
        ]
    );

    let mut pinned = block(6., 6., 4.);
    cut(&mut pinned, cylinder(2., 3.), (3., 3., 2.));
    let pin = placed(cylinder(1., 2.), &Isometry3::translation(3., 3., 2.));
    golf_ops::boolean(&mut pinned, &pin, BooleanOp::Fuse).expect("the pin");
    let hints = Hints::build(&pinned);
    let cylinders = hints
        .offset_pairs
        .iter()
        .filter(|p| {
            p.faces.iter().all(|&f| {
                matches!(
                    pinned
                        .face(f)
                        .expect("a face")
                        .surface_local()
                        .geometry
                        .as_ref(),
                    Surface::Cylinder(_)
                )
            })
        })
        .map(|p| ((p.separation * 1e6).round() as i64, p.normals))
        .collect::<Vec<_>>();
    assert_eq!(cylinders, vec![(1_000_000, OffsetNormals::Facing)]);
}

#[test]
fn a_bent_sheet_s_two_legs_are_one_offset_group_its_skins_on_either_side() {
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    let p = golf_spaces::Point2::new;
    sketch.polygon(&[
        p(0., 0.),
        p(10., 0.),
        p(10., 1.),
        p(1., 1.),
        p(1., 10.),
        p(0., 10.),
    ]);
    let wires = golf_sketch::wires(&sketch, 1e-9).expect("the outline");
    let [region] = &golf_sketch::regions(&wires)[..] else {
        panic!("one region");
    };
    let (part, _) = golf_ops::extrude(region, &Isometry3::IDENTITY, 5.).expect("the sheet");
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let skins = groups
        .offset_groups
        .iter()
        .filter(|g| (g.separation - 1.).abs() <= ROUNDING)
        .collect::<Vec<_>>();
    let [skin] = skins[..] else {
        panic!("one group a millimetre thick: {:?}", groups.offset_groups);
    };
    assert_eq!(skin.normals, OffsetNormals::BackToBack);
    let normal = |f| {
        part.face(f)
            .expect("a face")
            .plane_frame_local()
            .expect("a plane's frame")
            .expect("a plane")
            .z_dir
    };
    // One side is the outer skin, facing -x and -y; the other the inner, facing +x and +y.
    let outward = |side: &[FaceKey]| {
        side.iter()
            .map(|&f| (normal(f).x + normal(f).y).signum())
            .collect::<Vec<_>>()
    };
    let mut found = [outward(&skin.sides[0]), outward(&skin.sides[1])];
    found.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(found, [vec![-1., -1.], vec![1., 1.]]);
}

/// The chord, in mm, parts are meshed for to find what each approach sees.
const CHORD: f64 = 0.01;

fn approaches(part: &Part) -> Approaches {
    let mesh = MeshedBody::new(part, &MeshTolerance::new(CHORD, 0.5)).expect("the mesh");
    Approaches::build(part, &mesh)
}

fn machined(part: &Part) -> Machined {
    let hints = Hints::build(part);
    let groups = Groups::build(part, &hints);
    Machined::build(part, &hints, &groups, &approaches(part))
}

/// The plane face with outward normal `normal` whose box holds `point`, on its plane.
fn plane(part: &Part, normal: Vector3, point: Vector3) -> FaceKey {
    part.faces()
        .find(|(key, _)| {
            let face = part.face(*key).expect("a listed face");
            let held = face
                .bounds_local()
                .is_ok_and(|b| b.grown(ROUNDING).distance_squared(&point) == 0.);
            held && face
                .plane_frame_local()
                .ok()
                .flatten()
                .is_some_and(|frame| {
                    frame.z_dir.dot(normal) > 1. - ROUNDING
                        && (point - frame.origin).dot(frame.z_dir).abs() <= ROUNDING
                })
        })
        .expect("the plane face")
        .0
}

#[test]
fn a_block_is_approached_along_each_axis_both_ways_and_each_sees_the_face_toward_it() {
    let part = block(4., 3., 2.);
    let found = approaches(&part);
    assert_eq!(found.skipped, vec![]);
    let directions = found
        .approaches
        .iter()
        .map(|a| a.direction)
        .collect::<Vec<_>>();
    assert_eq!(
        directions,
        vec![
            -Vector3::X,
            -Vector3::Y,
            -Vector3::Z,
            Vector3::Z,
            Vector3::Y,
            Vector3::X
        ]
    );
    let top = plane(&part, Vector3::Z, Vector3::new(0., 0., 2.));
    let bottom = plane(&part, -Vector3::Z, Vector3::ZERO);
    let up = &found.approaches[3];
    assert!(up.sees(top));
    assert_eq!(up.hidden_share(bottom), 1.);
    assert!(!up.sees(bottom));
    assert_eq!(found.seen_from_none(&part).count(), 0);
}

#[test]
fn a_sealed_cavity_s_faces_are_one_region_no_approach_sees() {
    let mut part = block(6., 6., 6.);
    cut(&mut part, block(2., 2., 2.), (2., 2., 2.));
    let found = approaches(&part);
    let hints = Hints::build(&part);
    let machined = Machined::build(&part, &hints, &Groups::build(&part, &hints), &found);
    let cavity = part
        .faces()
        .filter(|(key, _)| {
            part.face(*key)
                .expect("a listed face")
                .bounds_local()
                .is_ok_and(|b| {
                    b.min.min_element() >= 2. - ROUNDING && b.max.max_element() <= 4. + ROUNDING
                })
        })
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    assert_eq!(cavity.len(), 6);
    assert_eq!(machined.occluded, vec![cavity]);
}

#[test]
fn a_square_pocket_s_floor_corners_are_one_sharp_corner_of_its_floor_and_walls() {
    let mut part = block(6., 6., 4.);
    cut(&mut part, block(2., 2., 2.), (2., 2., 3.));
    let hints = Hints::build(&part);
    let machined = Machined::build(
        &part,
        &hints,
        &Groups::build(&part, &hints),
        &approaches(&part),
    );
    let floor = plane(&part, Vector3::Z, Vector3::new(3., 3., 3.));
    let walls = [
        (Vector3::X, Vector3::new(2., 3., 3.5)),
        (-Vector3::X, Vector3::new(4., 3., 3.5)),
        (Vector3::Y, Vector3::new(3., 2., 3.5)),
        (-Vector3::Y, Vector3::new(3., 4., 3.5)),
    ]
    .map(|(n, p)| plane(&part, n, p));
    let mut faces = walls.to_vec();
    faces.push(floor);
    faces.sort();
    let [corner] = &machined.sharp_corners[..] else {
        panic!("one sharp corner: {:?}", machined.sharp_corners);
    };
    assert_eq!(corner.faces, faces);
    assert_eq!(corner.vertices.len(), 4);
    assert_eq!(corner.edges.len(), 8);
    assert!(
        corner
            .edges
            .iter()
            .all(|e| hints.joins[e].dihedral.is_concave())
    );
}

#[test]
fn an_open_box_s_walls_and_floor_are_thin_walls_as_thick_as_they_are() {
    let mut part = block(10., 10., 10.);
    cut(&mut part, block(8., 8., 10.), (1., 1., 1.));
    let machined = machined(&part);
    let pairs = [
        (
            -Vector3::X,
            Vector3::new(0., 5., 5.),
            Vector3::X,
            Vector3::new(1., 5., 5.),
        ),
        (
            Vector3::X,
            Vector3::new(10., 5., 5.),
            -Vector3::X,
            Vector3::new(9., 5., 5.),
        ),
        (
            -Vector3::Y,
            Vector3::new(5., 0., 5.),
            Vector3::Y,
            Vector3::new(5., 1., 5.),
        ),
        (
            Vector3::Y,
            Vector3::new(5., 10., 5.),
            -Vector3::Y,
            Vector3::new(5., 9., 5.),
        ),
        (
            -Vector3::Z,
            Vector3::new(5., 5., 0.),
            Vector3::Z,
            Vector3::new(5., 5., 1.),
        ),
    ];
    let mut expected = pairs
        .iter()
        .map(|&(na, pa, nb, pb)| {
            let mut faces = [plane(&part, na, pa), plane(&part, nb, pb)];
            faces.sort();
            faces
        })
        .collect::<Vec<_>>();
    expected.sort();
    let found = machined
        .thin_walls
        .iter()
        .map(|w| w.faces)
        .collect::<Vec<_>>();
    assert_eq!(found, expected);
    for wall in &machined.thin_walls {
        assert!((wall.thickness - 1.).abs() <= ROUNDING, "{wall:?}");
    }
}

#[test]
fn crossing_bores_have_the_least_wall_thickness_at_the_end_of_the_short_bore() {
    /// How far the search's nearest points may differ from the cylindrical surfaces' exact points.
    const WALL_ROUNDING: f64 = 0.01;
    let mut part = block(44., 35., 30.);
    let along_y =
        golf_core::geometry::isometry_from_axes(Vector3::new(10., 5., 15.), Vector3::Y, Vector3::X)
            .expect("perpendicular bore axes");
    let bore = placed(cylinder(11., 12.5), &along_y);
    cut(&mut part, bore, (0., 0., 0.));
    cut(&mut part, cylinder(11.11, 30.), (32., 20., 0.));
    let [a] = &cylinders_of(&part, 11.)[..] else {
        panic!("one short bore face");
    };
    let [b] = &cylinders_of(&part, 11.11)[..] else {
        panic!("one channel face");
    };
    let walls = machined(&part).thin_walls;
    let wall = walls
        .iter()
        .find(|w| w.faces.contains(a) && w.faces.contains(b))
        .unwrap_or_else(|| panic!("no bore wall: {a:?} {b:?} {walls:?}"));
    let centre_distance = (11f64.powi(2) + 2.5f64.powi(2)).sqrt();
    let expected = centre_distance - 11.11;
    assert!(
        (wall.thickness - expected).abs() <= WALL_ROUNDING,
        "{wall:?}"
    );
    let points = if wall.faces[0] == *a {
        wall.points
    } else {
        [wall.points[1], wall.points[0]]
    };
    let expected_points = [
        Vector3::new(21., 17.5, 15.),
        Vector3::new(
            32. - 11.11 * 11. / centre_distance,
            20. - 11.11 * 2.5 / centre_distance,
            15.,
        ),
    ];
    for (point, expected) in points.into_iter().zip(expected_points) {
        assert!((point - expected).length() <= WALL_ROUNDING, "{wall:?}");
    }
}

/// A drill of `radius`, its bore `length` long up from its tip's base, its tip `tip` long below.
fn drill(radius: f64, length: f64, tip: f64) -> Part {
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    let p = golf_spaces::Point2::new;
    sketch.polygon(&[p(0., -tip), p(radius, 0.), p(radius, length), p(0., length)]);
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("the wires"))
        .pop()
        .expect("the profile");
    // Sketch x along the world's x, sketch y up the world's z.
    let upright = golf_core::geometry::isometry_from_axes(Vector3::ZERO, -Vector3::Y, Vector3::X)
        .expect("square");
    let up = golf_ops::Axis {
        origin: golf_spaces::Point2::ZERO,
        direction: golf_spaces::Vector2::Y,
    };
    golf_ops::revolve(&region, &upright, up, TAU)
        .expect("it revolves")
        .0
}

/// The holes of `part`, with its machined features.
fn holes_of(part: &Part) -> Vec<Hole> {
    let machined = machined(part);
    assert_eq!(machined.skipped, vec![]);
    machined.holes
}

#[test]
fn a_hole_through_a_block_is_a_through_hole_entered_from_the_top() {
    let mut part = block(10., 10., 5.);
    cut(&mut part, cylinder(1., 7.), (5., 5., -1.));
    let [hole] = &holes_of(&part)[..] else {
        panic!("one hole");
    };
    assert_eq!(hole.kind, HoleKind::Through);
    assert!((hole.diameter - 2.).abs() <= ROUNDING);
    assert!((hole.depth - 5.).abs() <= ROUNDING);
    assert!((hole.axis.origin() - Vector3::new(5., 5., 5.)).length() <= ROUNDING);
    assert!((hole.axis.direction() + Vector3::Z).length() <= ROUNDING);
    assert_eq!(
        hole.sections,
        vec![HoleSection::Cylinder {
            start: 0.,
            length: 5.,
            diameter: hole.diameter,
            faces: cylinders_of(&part, 1.)
        }]
    );
    assert_eq!(
        (hole.entry_occluded, hole.exit_occluded),
        (Some(false), Some(false))
    );
}

#[test]
fn a_blind_hole_ends_at_its_flat_floor_and_is_as_deep_as_it_is_drilled() {
    let mut part = block(10., 10., 5.);
    cut(&mut part, cylinder(1., 4.), (5., 5., 2.));
    let [hole] = &holes_of(&part)[..] else {
        panic!("one hole");
    };
    assert_eq!(hole.kind, HoleKind::BlindFlat);
    assert!((hole.depth - 3.).abs() <= ROUNDING);
    let floor = plane(&part, Vector3::Z, Vector3::new(5., 5., 2.));
    let HoleSection::FlatBase {
        start,
        length,
        diameter,
        faces,
        fillet: None,
    } = &hole.sections[1]
    else {
        panic!("a flat base: {:?}", hole.sections);
    };
    assert!((*start - 3.).abs() <= ROUNDING);
    assert_eq!(*length, 0.);
    assert!((diameter - 2.).abs() <= ROUNDING);
    assert_eq!(faces, &vec![floor]);
    assert_eq!(
        (hole.entry_occluded, hole.exit_occluded),
        (Some(false), Some(false))
    );
}

#[test]
fn a_counterbored_hole_through_a_block_is_a_through_hole_with_its_counterbore_first() {
    let mut part = block(10., 10., 5.);
    cut(&mut part, cylinder(1., 7.), (5., 5., -1.));
    cut(&mut part, cylinder(2., 3.), (5., 5., 3.));
    let [hole] = &holes_of(&part)[..] else {
        panic!("one hole");
    };
    assert_eq!(hole.kind, HoleKind::Through);
    assert!((hole.diameter - 2.).abs() <= ROUNDING);
    let floor = plane(&part, Vector3::Z, Vector3::new(6.5, 5., 3.));
    let bore = cylinders_of(&part, 2.);
    assert_eq!(
        hole.sections[0].faces(),
        bore.iter().copied().chain([floor]).collect::<Vec<_>>()
    );
    assert_eq!(
        hole.sections,
        vec![
            HoleSection::Counterbore {
                start: 0.,
                length: 2.,
                diameter: 4.,
                faces: bore,
                fillet: None,
                base: vec![floor],
            },
            HoleSection::Cylinder {
                start: 2.,
                length: 3.,
                diameter: 2.,
                faces: cylinders_of(&part, 1.)
            },
        ]
    );
}

#[test]
fn counterbore_floor_position_changes_section_lengths() {
    for depth in [10.5, 6.5] {
        let mut part = block(20., 20., 15.);
        cut(&mut part, cylinder(4.25, 17.), (10., 10., -1.));
        cut(&mut part, cylinder(7., depth + 1.), (10., 10., 15. - depth));
        let [hole] = &holes_of(&part)[..] else {
            panic!("one counterbored hole");
        };
        let [bore, shaft] = &hole.sections[..] else {
            panic!("two sections: {:?}", hole.sections);
        };
        assert!((bore.start() - 0.).abs() <= ROUNDING);
        assert!((bore.length() - depth).abs() <= ROUNDING);
        assert!((shaft.start() - depth).abs() <= ROUNDING);
        assert!((shaft.length() - (15. - depth)).abs() <= ROUNDING);
    }
}

#[test]
fn a_drilled_hole_ends_at_its_tip_and_is_as_deep_as_its_bore() {
    // A tip of 118 degrees, below a bore of radius 1 from z = 2 up.
    let tip = 118_f64.to_radians();
    let height = 1. / golf_spaces::real::tan(tip / 2.);
    let mut part = block(10., 10., 5.);
    cut(&mut part, drill(1., 4., height), (5., 5., 2.));
    let [hole] = &holes_of(&part)[..] else {
        panic!("one hole");
    };
    assert_eq!(hole.kind, HoleKind::BlindCone);
    assert!((hole.depth - 3.).abs() <= ROUNDING);
    let HoleSection::ConeTip { tip_angle, .. } = hole.sections[1] else {
        panic!("a tip: {:?}", hole.sections);
    };
    assert!((tip_angle - tip).abs() <= ROUNDING);
    assert!((hole.sections[1].start() - 3.).abs() <= ROUNDING);
    assert!((hole.sections[1].length() - height).abs() <= ROUNDING);
}

#[test]
fn a_square_pocket_is_a_pocket_from_its_floor_and_a_boss_and_a_blind_hole_are_none() {
    let mut pocketed = block(6., 6., 4.);
    cut(&mut pocketed, block(2., 2., 2.), (2., 2., 3.));
    let machined = machined(&pocketed);
    let floor = plane(&pocketed, Vector3::Z, Vector3::new(3., 3., 3.));
    let [pocket] = &machined.pockets[..] else {
        panic!("one pocket: {:?}", machined.pockets);
    };
    assert_eq!(pocket.floors, vec![floor]);
    assert_eq!(pocket.up, Vector3::Z);
    let mut boss = block(6., 6., 4.);
    golf_ops::boolean(
        &mut boss,
        &placed(block(2., 2., 2.), &Isometry3::translation(2., 2., 4.)),
        BooleanOp::Fuse,
    )
    .expect("the boss");
    assert_eq!(machined_pockets(&boss), vec![]);
    let mut drilled = block(10., 10., 5.);
    cut(&mut drilled, cylinder(1., 4.), (5., 5., 2.));
    assert_eq!(machined_pockets(&drilled), vec![]);
}

fn machined_pockets(part: &Part) -> Vec<golf_features::Pocket> {
    machined(part).pockets
}

fn molded(part: &Part) -> Molded {
    let hints = Hints::build(part);
    let groups = Groups::build(part, &hints);
    Molded::build(part, &groups, &approaches(part))
}

#[test]
fn a_tapered_post_is_pulled_up_and_down_with_its_side_drafted_up() {
    // A cone from radius 2 at the bottom to 1.8 at the top, 4 high: its side leans in by
    // atan(0.2 / 4) as it rises.
    let part = golf_ops::cone(2., 1.8, 4.).expect("a cone").0;
    let found = molded(&part);
    assert_eq!(found.skipped, vec![]);
    let side = faces_on(&part, |s| matches!(s, Surface::Cone(_)));
    let top = plane(&part, Vector3::Z, Vector3::new(0., 0., 4.));
    let bottom = plane(&part, -Vector3::Z, Vector3::ZERO);
    let [up, down] = &found.drafts[..] else {
        panic!("two drafts: {:?}", found.drafts);
    };
    assert_eq!((up.direction, down.direction), (Vector3::Z, -Vector3::Z));
    assert!(up.main_mold && down.main_mold);
    let lean = golf_spaces::real::atan(0.2 / 4.);
    let [drafted] = &up.drafted[..] else {
        panic!("one drafted face: {:?}", up.drafted);
    };
    assert_eq!(vec![drafted.face], side);
    assert!((drafted.min_angle - lean).abs() <= ROUNDING, "{drafted:?}");
    assert!((drafted.max_angle - lean).abs() <= ROUNDING, "{drafted:?}");
    let mut made_up = side.clone();
    made_up.push(top);
    made_up.sort();
    assert_eq!(up.assigned, made_up);
    assert_eq!(down.assigned, vec![bottom]);
    assert_eq!(found.unmoldable, vec![]);
    assert_eq!(found.undercuts, vec![]);
}

#[test]
fn a_sealed_cavity_is_one_undercut_hidden_from_every_pull_by_the_block() {
    let mut part = block(6., 6., 6.);
    cut(&mut part, block(2., 2., 2.), (2., 2., 2.));
    let found = molded(&part);
    let cavity = part
        .faces()
        .filter(|(key, _)| {
            part.face(*key)
                .expect("a listed face")
                .bounds_local()
                .is_ok_and(|b| {
                    b.min.min_element() >= 2. - ROUNDING && b.max.max_element() <= 4. + ROUNDING
                })
        })
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    assert_eq!(found.unmoldable, cavity);
    let [undercut] = &found.undercuts[..] else {
        panic!("one undercut: {:?}", found.undercuts);
    };
    assert_eq!(undercut.faces, cavity);
    assert_eq!(undercut.blocked_by.len(), found.drafts.len());
    for (draft, blockers) in found.drafts.iter().zip(&undercut.blocked_by) {
        let outside = plane(
            &part,
            draft.direction,
            Vector3::splat(3.) + draft.direction * 3.,
        );
        assert!(blockers.contains(&outside), "{draft:?}: {blockers:?}");
    }
}

#[test]
fn a_ball_has_no_approaches_so_no_face_is_seen_from_none_and_no_draft_forms_it() {
    let part = golf_ops::sphere(2.).expect("a ball").0;
    let found = approaches(&part);
    assert_eq!(found.approaches.len(), 0);
    assert_eq!(found.seen_from_none(&part).count(), 0);
    let molded = molded(&part);
    assert_eq!(molded.drafts, vec![]);
    assert_eq!(
        molded.unmoldable,
        part.faces().map(|(key, _)| key).collect::<Vec<_>>()
    );
}

#[test]
fn a_hole_drilled_from_below_is_entered_from_below() {
    let mut part = block(10., 10., 5.);
    cut(&mut part, cylinder(1., 4.), (5., 5., -1.));
    let [hole] = &holes_of(&part)[..] else {
        panic!("one hole");
    };
    assert_eq!(hole.kind, HoleKind::BlindFlat);
    assert!((hole.depth - 3.).abs() <= ROUNDING);
    assert!((hole.axis.origin() - Vector3::new(5., 5., 0.)).length() <= ROUNDING);
    assert!((hole.axis.direction() - Vector3::Z).length() <= ROUNDING);
}

#[test]
fn half_a_cylinder_opening_onto_a_block_s_side_is_no_hole() {
    let mut part = block(10., 10., 5.);
    cut(&mut part, cylinder(1., 7.), (0., 5., -1.));
    assert_eq!(holes_of(&part), vec![]);
}

#[test]
fn a_hole_in_a_floor_under_a_ledge_has_its_entry_occluded() {
    // A T-slot along y, its floor at z = 1 and its ledges at z = 3 over x from 1 to 2.5 and 3.5
    // to 5, and a hole down from the floor under the left ledge.
    let mut part = block(6., 3., 4.);
    cut(&mut part, block(1., 5., 2.), (2.5, -1., 2.5));
    cut(&mut part, block(4., 5., 2.), (1., -1., 1.));
    cut(&mut part, cylinder(0.3, 1.), (1.6, 1.5, 0.5));
    let [hole] = &holes_of(&part)[..] else {
        panic!("one hole");
    };
    assert_eq!(hole.kind, HoleKind::BlindFlat);
    assert!((hole.axis.origin() - Vector3::new(1.6, 1.5, 1.)).length() <= ROUNDING);
    assert_eq!(hole.entry_occluded, Some(true));
    assert_eq!(hole.exit_occluded, Some(false));
}

fn meshed(part: &Part) -> MeshedBody {
    MeshedBody::new(part, &MeshTolerance::new(CHORD, 0.5)).expect("the mesh")
}

/// `part` meshed as `meshed` does, with `face` left without triangles as if the mesher had failed
/// on it.
fn meshed_without(part: &Part, face: FaceKey) -> MeshedBody {
    let tolerance = MeshTolerance::new(CHORD, 0.5);
    let owners = part.owners().map(|owner| {
        golf_core::mesh::mesh(part, owner, &tolerance, golf_core::mesh::UvSource::Pcurve)
    });
    let mut made = golf_core::mesh::join_owners(owners, &tolerance).expect("the mesh");
    made.mesh.triangles.retain(|t| t.face != face);
    made.failed
        .push((face, golf_core::mesh::MeshError::Omitted { face }));
    MeshedBody::from_mesh(part, made, &tolerance).expect("a positive chord")
}

fn hull(part: &Part) -> Hull {
    Hull::build(part, &meshed(part)).expect("the hull")
}

#[test]
fn a_block_and_a_cylinder_lie_wholly_on_their_hulls_and_each_region_is_on_it() {
    for part in [block(4., 3., 2.), cylinder(1.5, 2.)] {
        let found = hull(&part);
        assert_eq!(found.skipped, vec![]);
        let faces = part.faces().map(|(k, _)| k).collect::<Vec<_>>();
        assert_eq!(found.faces.keys().copied().collect::<Vec<_>>(), faces);
        assert!(
            found.faces.values().all(|&o| o == OnHull::Fully),
            "{found:?}"
        );
        assert_eq!(found.edges.len(), part.edges().count());
        assert!(
            found.edges.values().all(|&o| o == OnHull::Fully),
            "{found:?}"
        );
        let regions = Groups::build(&part, &Hints::build(&part)).regions;
        assert_eq!(
            found.regions(&regions),
            (0..regions.regions.len()).collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_pocket_s_floor_is_off_the_hull_its_sides_partly_on_and_the_top_around_it_on() {
    let mut part = block(6., 6., 3.);
    cut(&mut part, block(2., 2., 4.), (2., 2., 1.));
    let found = hull(&part);
    let floor = plane(&part, Vector3::Z, Vector3::new(3., 3., 1.));
    let top = plane(&part, Vector3::Z, Vector3::new(1., 1., 3.));
    let sides = [
        (-Vector3::X, Vector3::new(4., 3., 2.)),
        (Vector3::X, Vector3::new(2., 3., 2.)),
        (-Vector3::Y, Vector3::new(3., 4., 2.)),
        (Vector3::Y, Vector3::new(3., 2., 2.)),
    ]
    .map(|(normal, point)| plane(&part, normal, point));
    assert_eq!(found.faces[&floor], OnHull::Not);
    assert_eq!(found.faces[&top], OnHull::Fully);
    for side in sides {
        assert_eq!(found.faces[&side], OnHull::Partly);
    }
    // The floor's edges are off the hull and the rim's on it; the edges down the pocket's corners
    // reach from one to the other.
    let edges_of = |face: FaceKey| {
        part.face(face)
            .expect("a face")
            .edges()
            .expect("the boundary is available")
            .to_vec()
    };
    assert!(
        edges_of(floor)
            .iter()
            .all(|e| found.edges[e] == OnHull::Not)
    );
    let rim = edges_of(top)
        .into_iter()
        .filter(|e| sides.iter().any(|&s| edges_of(s).contains(e)))
        .collect::<Vec<_>>();
    assert_eq!(rim.len(), 4);
    assert!(rim.iter().all(|e| found.edges[e] == OnHull::Fully));
    let corners = sides
        .iter()
        .flat_map(|&s| edges_of(s))
        .filter(|e| !rim.contains(e) && !edges_of(floor).contains(e))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(corners.len(), 4);
    assert!(corners.iter().all(|e| found.edges[e] == OnHull::Partly));
}

#[test]
fn a_groove_whose_edges_all_lie_on_the_hull_is_only_partly_on_it() {
    // A half-round groove down one side: its edges are on the side and the top and bottom, and
    // the rest of it is inside.
    let mut part = block(4., 4., 2.);
    cut(&mut part, cylinder(1., 4.), (4., 2., -1.));
    let found = hull(&part);
    let [groove] = cylinders_of(&part, 1.)[..] else {
        panic!("one groove");
    };
    let edges = part
        .face(groove)
        .expect("a face")
        .edges()
        .expect("the boundary is available")
        .to_vec();
    assert_eq!(edges.len(), 4);
    assert!(edges.iter().all(|e| found.edges[e] == OnHull::Fully));
    assert_eq!(found.faces[&groove], OnHull::Partly);
}

#[test]
fn a_recess_just_deeper_than_the_mesh_s_margin_is_off_the_hull() {
    let mut part = block(6., 6., 3.);
    let depth = 2. * meshed(&part).margin();
    cut(&mut part, block(2., 2., 1.), (2., 2., 3. - depth));
    let found = hull(&part);
    let floor = plane(&part, Vector3::Z, Vector3::new(3., 3., 3. - depth));
    assert_eq!(found.faces[&floor], OnHull::Not);
}

#[test]
fn a_face_left_without_triangles_is_skipped_by_the_hull_and_the_molds() {
    let part = golf_ops::cone(2., 1.8, 4.).expect("a cone").0;
    let top = plane(&part, Vector3::Z, Vector3::new(0., 0., 4.));
    let mesh = meshed_without(&part, top);
    let entity = golf_core::geometry::Entity::Face(top);
    let found = Hull::build(&part, &mesh).expect("the hull");
    assert_eq!(
        found.skipped.iter().map(|s| s.entity).collect::<Vec<_>>(),
        vec![entity]
    );
    assert!(!found.faces.contains_key(&top));
    assert_eq!(found.faces.len(), part.faces().count() - 1);
    let groups = Groups::build(&part, &Hints::build(&part));
    let molded = Molded::build(&part, &groups, &Approaches::build(&part, &mesh));
    assert_eq!(
        molded.skipped.iter().map(|s| s.entity).collect::<Vec<_>>(),
        vec![entity]
    );
    assert!(molded.drafts.iter().all(|d| !d.assigned.contains(&top)));
    let side = faces_on(&part, |s| matches!(s, Surface::Cone(_)));
    assert!(
        molded
            .drafts
            .iter()
            .any(|d| d.drafted.iter().any(|f| f.face == side[0]))
    );
}

fn instance(part: usize, placement: Isometry3) -> Instance {
    Instance {
        part,
        placement: golf_spaces::Rigid::new(placement).expect("finite placement"),
    }
}

/// The assembly features of `instances` of `parts`, with their holes, within `within` mm.
fn assembly(parts: &[Part], instances: &[Instance], within: f64) -> AssemblyFeatures {
    let options = AssemblyOptions {
        within,
        overlap_thickness: None,
    };
    assembly_with(parts, instances, &options)
}

fn assembly_with(
    parts: &[Part],
    instances: &[Instance],
    options: &AssemblyOptions,
) -> AssemblyFeatures {
    let parts = parts
        .iter()
        .map(|b| Arc::new(b.snapshot().expect("complete feature fixture")))
        .collect::<Vec<_>>();
    let holes = parts.iter().map(|b| holes_of(b)).collect::<Vec<_>>();
    let assembly_parts = parts
        .iter()
        .zip(&holes)
        .map(|(part, holes)| AssemblyPart { part, holes })
        .collect::<Vec<_>>();
    AssemblyFeatures::build(&assembly_parts, instances, options).expect("the assembly is measured")
}

#[test]
fn cubes_half_overlapping_enclose_half_a_cube_and_cubes_apart_nothing() {
    let cube = block(10., 10., 10.);
    let at = |x: f64| instance(0, Isometry3::translation(x, 0., 0.));
    let found = assembly(std::slice::from_ref(&cube), &[at(0.), at(5.)], 0.);
    assert_eq!(found.skipped, vec![]);
    let [overlap] = &found.overlaps[..] else {
        panic!("one overlap: {:?}", found.overlaps);
    };
    assert_eq!(overlap.instances, [0, 1]);
    assert!(overlap.exact);
    assert!(
        (overlap.volume - 500.).abs() <= ROUNDING * 500.,
        "{overlap:?}"
    );
    assert!((overlap.bounds.min - Vector3::new(5., 0., 0.)).length() <= ROUNDING);
    assert!((overlap.bounds.max - Vector3::splat(10.)).length() <= ROUNDING);
    let [contact] = &found.contacts[..] else {
        panic!("one contact: {:?}", found.contacts);
    };
    assert_eq!(contact.contacts.state, golf_clearance::State::Overlap);
    let apart = assembly(&[cube], &[at(0.), at(20.)], 0.5);
    assert_eq!(
        (apart.overlaps, apart.contacts, apart.skipped),
        (vec![], vec![], vec![])
    );
}

#[test]
fn an_overlap_thinner_than_the_least_thickness_is_no_overlap_and_one_thicker_is() {
    let cube = block(10., 10., 10.);
    let pieces = |depth: f64, overlap_thickness: Option<f64>| {
        let options = AssemblyOptions {
            within: 0.,
            overlap_thickness,
        };
        let instances = [
            instance(0, Isometry3::IDENTITY),
            instance(0, Isometry3::translation(10. - depth, 0., 0.)),
        ];
        assembly_with(std::slice::from_ref(&cube), &instances, &options)
            .overlaps
            .iter()
            .map(|o| o.volume)
            .collect::<Vec<_>>()
    };
    let thick = 0.01;
    assert_eq!(pieces(thick / 2., Some(thick)), vec![]);
    let slab = |depth: f64| {
        move |found: Vec<f64>| {
            let [volume] = found[..] else {
                panic!("one overlap: {found:?}");
            };
            assert!(
                (volume - depth * 100.).abs() <= ROUNDING * depth * 100.,
                "{volume}"
            );
        }
    };
    slab(thick * 2.)(pieces(thick * 2., Some(thick)));
    // By default the least thickness is the larger of the parts' tolerances, far below a
    // hundredth of a millimetre for a block golf_ops makes.
    let tolerance = cube
        .vertices()
        .map(|(_, v)| v.tolerance())
        .chain(cube.edges().map(|(_, e)| e.tolerance()))
        .chain(cube.faces().map(|(_, f)| f.tolerance()))
        .fold(0., f64::max);
    assert!(tolerance < thick / 2., "{tolerance}");
    slab(thick / 2.)(pieces(thick / 2., None));
}

#[test]
fn a_block_inside_another_overlaps_it_by_its_own_volume() {
    let found = assembly(
        &[block(10., 10., 10.), block(2., 3., 4.)],
        &[
            instance(0, Isometry3::IDENTITY),
            instance(1, Isometry3::translation(1., 2., 3.)),
        ],
        0.,
    );
    assert_eq!(found.skipped, vec![]);
    let [overlap] = &found.overlaps[..] else {
        panic!("one overlap: {:?}", found.overlaps);
    };
    assert_eq!(overlap.instances, [0, 1]);
    assert!(overlap.exact);
    assert!(
        (overlap.volume - 24.).abs() <= ROUNDING * 24.,
        "{overlap:?}"
    );
}

#[test]
fn a_bar_through_both_arms_of_a_fork_overlaps_it_in_two_pieces() {
    // A fork with arms from x 0 to 2 and 8 to 10, rising from z 2 to 10, and a bar 2 by 2 along x
    // through both at z 5.
    let mut fork = block(10., 4., 10.);
    cut(&mut fork, block(6., 6., 9.), (2., -1., 2.));
    let bar = block(14., 2., 2.);
    let found = assembly(
        &[fork, bar],
        &[
            instance(0, Isometry3::IDENTITY),
            instance(1, Isometry3::translation(-2., 1., 5.)),
        ],
        0.,
    );
    let pieces = found
        .overlaps
        .iter()
        .map(|o| (o.instances, o.bounds.min.x, o.volume))
        .collect::<Vec<_>>();
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    for ((instances, x, volume), at) in pieces.into_iter().zip([0., 8.]) {
        assert_eq!(instances, [0, 1]);
        assert!((x - at).abs() <= ROUNDING, "{x}");
        assert!((volume - 8.).abs() <= ROUNDING * 8., "{volume}");
    }
}

/// A plate 10 by 10 by 4 with a hole 2 across through it at its middle.
fn drilled_plate() -> Part {
    let mut plate = block(10., 10., 4.);
    cut(&mut plate, cylinder(1., 6.), (5., 5., -1.));
    plate
}

#[test]
fn holes_through_stacked_plates_pair_within_a_diameter_of_each_other_along_their_axis() {
    let below = |gap: f64| instance(0, Isometry3::translation(0., 0., -4. - gap));
    let gaps = |second: Instance| {
        assembly(
            &[drilled_plate()],
            &[instance(0, Isometry3::IDENTITY), second],
            0.,
        )
        .coaxial_holes
        .into_iter()
        .map(|c| {
            assert_eq!(
                c.holes.map(|h| (h.instance, h.hole)),
                [(0, 0), (1, 0)],
                "{c:?}"
            );
            c.gap
        })
        .collect::<Vec<_>>()
    };
    let near = |found: Vec<f64>, gap: f64| {
        let [found] = found[..] else {
            panic!("one pair: {found:?}");
        };
        assert!((found - gap).abs() <= ROUNDING, "{found} {gap}");
    };
    near(gaps(below(1.5)), 1.5);
    assert_eq!(gaps(below(2.5)), vec![]);
    near(gaps(below(0.)), 0.);
    near(gaps(below(-2.)), 0.);
    // Turned over about x, from z 0 to 4 to -4 to 0, and moved down 1.5, the second plate's hole
    // points the other way along the same axis.
    let turned = Isometry3::translation(0., 10., -1.5) * Isometry3::rotation(Vector3::X * PI);
    near(gaps(instance(0, turned)), 1.5);
    // Moved across by more than the axis tolerance, the holes are on different axes.
    let across = Isometry3::translation(10. * AXIS_TOLERANCE, 0., -5.5);
    assert_eq!(gaps(instance(0, across)), vec![]);
    // Holes of one instance never pair; those of three stacked plates pair each with each, in
    // order of their holes.
    let mut two = block(10., 10., 4.);
    cut(&mut two, cylinder(1., 6.), (3., 5., -1.));
    cut(&mut two, cylinder(1., 6.), (7., 5., -1.));
    let stacked = |count: usize| {
        let instances = (0..count)
            .map(|i| instance(0, Isometry3::translation(0., 0., -5. * i as f64)))
            .collect::<Vec<_>>();
        assembly(std::slice::from_ref(&two), &instances, 0.)
            .coaxial_holes
            .into_iter()
            .map(|c| (c.holes.map(|h| (h.instance, h.hole)), c.gap))
            .collect::<Vec<_>>()
    };
    assert_eq!(stacked(1), vec![]);
    let holes = holes_of(&two);
    let left = (0..2)
        .find(|&h| holes[h].axis.origin().x < 5.)
        .expect("a hole at x 3");
    let right = 1 - left;
    let mut expected = [left, right]
        .into_iter()
        .flat_map(|h| {
            [
                ((0, h), (1, h), 1.),
                ((0, h), (2, h), 6.),
                ((1, h), (2, h), 1.),
            ]
        })
        .map(|(a, b, gap)| ([a, b], gap))
        .collect::<Vec<_>>();
    expected.sort_by_key(|(holes, _)| *holes);
    let found = stacked(3);
    // The holes of the top and bottom plates are 6 apart, more than a diameter.
    expected.retain(|(_, gap)| *gap <= 2.);
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for ((holes, gap), (want, want_gap)) in found.into_iter().zip(expected) {
        assert_eq!(holes, want);
        assert!((gap - want_gap).abs() <= ROUNDING, "{gap} {want_gap}");
    }
}

#[test]
fn blocks_apart_are_in_contact_within_a_distance_beyond_their_gap_by_their_facing_sides() {
    let cube = block(10., 10., 10.);
    let instances = [
        instance(0, Isometry3::IDENTITY),
        instance(0, Isometry3::translation(10.3, 0., 0.)),
    ];
    let found = assembly(std::slice::from_ref(&cube), &instances, 0.5);
    let [contact] = &found.contacts[..] else {
        panic!("one contact: {:?}", found.contacts);
    };
    assert_eq!(contact.instances, [0, 1]);
    let clearance = contact.clearance().expect("the blocks are apart");
    assert!((clearance - 0.3).abs() <= ROUNDING, "{clearance}");
    let right = plane(&cube, Vector3::X, Vector3::new(10., 5., 5.));
    let left = plane(&cube, -Vector3::X, Vector3::new(0., 5., 5.));
    assert_eq!(contact.faces(), [vec![right], vec![left]]);
    assert_eq!(found.overlaps, vec![]);
    assert_eq!(assembly(&[cube], &instances, 0.1).contacts, vec![]);
}

#[test]
fn an_instance_of_a_part_that_is_not_there_is_refused() {
    let part = Arc::new(block(1., 1., 1.));
    let parts = [AssemblyPart {
        part: &part,
        holes: &[],
    }];
    assert_eq!(
        AssemblyFeatures::build(
            &parts,
            &[instance(1, Isometry3::IDENTITY)],
            &AssemblyOptions {
                within: 0.,
                overlap_thickness: None,
            }
        ),
        Err(golf_features::FeatureError::NoPart {
            instance: 0,
            part: 1
        })
    );
}

/// A sheet `thickness` thick and `width` wide along z, its middle starting at the origin along x:
/// it runs `legs[0]`, then turns `bends[0]` radians, anticlockwise where positive, with an inside
/// radius of `radius`, then runs `legs[1]`, and so on. An inside radius of 0 leaves a sharp
/// inside corner and an outside round as wide as the sheet is thick.
fn bent_sheet(legs: &[f64], bends: &[f64], thickness: f64, radius: f64, width: f64) -> Part {
    let half = thickness / 2.;
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    let left = |heading: f64| Vector2::new(-real::sin(heading), real::cos(heading));
    let (mut at, mut heading) = (Point2::ZERO, 0.);
    sketch.segment(at + left(heading) * half, at - left(heading) * half);
    for (k, &leg) in legs.iter().enumerate() {
        let n = left(heading);
        let next = at + Vector2::new(real::cos(heading), real::sin(heading)) * leg;
        sketch.segment(at + n * half, next + n * half);
        sketch.segment(at - n * half, next - n * half);
        at = next;
        let Some(&angle) = bends.get(k) else {
            continue;
        };
        let centre = at + n * ((radius + half) * angle.signum());
        for from in [at + n * half, at - n * half] {
            if (from - centre).length() > ROUNDING {
                sketch.arc(centre, from, angle).expect("an arc");
            }
        }
        at = centre + real::rotation2(angle) * (at - centre);
        heading += angle;
    }
    sketch.segment(at + left(heading) * half, at - left(heading) * half);
    let wires = golf_sketch::wires(&sketch, ROUNDING).expect("the outline");
    let [region] = &golf_sketch::regions(&wires)[..] else {
        panic!("one region");
    };
    golf_ops::extrude(region, &Isometry3::IDENTITY, width)
        .expect("the sheet")
        .0
}

/// An L of two legs 10 long and 1 thick, 5 wide, sharp inside, its outside corner at the origin
/// cut to `corner`.
fn sharp_l(corner: &[Point2]) -> Part {
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    let p = Point2::new;
    let outline = [
        &[p(10., 0.), p(10., 1.), p(1., 1.), p(1., 10.), p(0., 10.)],
        corner,
    ]
    .concat();
    sketch.polygon(&outline);
    let wires = golf_sketch::wires(&sketch, ROUNDING).expect("the outline");
    let [region] = &golf_sketch::regions(&wires)[..] else {
        panic!("one region");
    };
    golf_ops::extrude(region, &Isometry3::IDENTITY, 5.)
        .expect("the sheet")
        .0
}

fn sheet_metal(part: &Part) -> SheetMetal {
    let hints = Hints::build(part);
    let groups = Groups::build(part, &hints);
    SheetMetal::build(part, &hints, &groups, &SheetOptions::default())
}

/// Each flange's `sides[k]` are on the stock's `sides[k]`, and its normal is the outward normal of
/// its first face.
fn assert_flanges_on_their_sides(part: &Part, sheet: &SheetMetal) {
    let stock = sheet.stock.as_ref().expect("stock");
    for flange in &sheet.flanges {
        for k in 0..2 {
            assert!(flange.sides[k].iter().all(|f| stock.sides[k].contains(f)));
        }
        let frame = part
            .face(flange.sides[0][0])
            .expect("a face")
            .plane_frame_local()
            .expect("a plane's frame")
            .expect("a plane");
        assert_eq!(flange.normal, frame.z_dir);
    }
}

/// `part`'s faces but those `drop` accepts by their plane normal, as one open sheet.
fn sheet_without(part: &Part, drop: impl Fn(Vector3) -> bool) -> Part {
    let kept = part
        .faces()
        .map(|(key, _)| key)
        .filter(|&key| {
            let frame = part
                .face(key)
                .expect("a listed face")
                .plane_frame_local()
                .expect("a plane's frame");
            !frame.is_some_and(|frame| drop(frame.z_dir))
        })
        .collect::<Vec<_>>();
    let mut sheet = part.fork().expect("a copy of the part").0;
    sheet
        .edit(|op| golf_ops::apply_sheets_from_faces(op, &kept))
        .expect("the kept faces make a sheet");
    assert_eq!((sheet.bodies().count(), sheet.sheets().count()), (0, 1));
    sheet
}

#[test]
fn an_open_sheet_s_boundary_edges_have_no_join_and_its_chamfer_has_no_angle_across_the_opening() {
    let mut part = block(6., 6., 4.);
    cut(&mut part, block(2., 2., 6.), (2., 2., -1.));
    let rim = part
        .edges()
        .filter(|(_, e)| {
            [0., 1.].iter().all(|&s| {
                let p = e.point_at_share_local(s);
                (p.z - 4.).abs() <= ROUNDING
                    && (2. ..=4.).contains(&p.x)
                    && (2. ..=4.).contains(&p.y)
            })
        })
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    assert_eq!(rim.len(), 4);
    golf_ops::chamfer(&mut part, &rim, 0.5).expect("the chamfer");
    let bottom = |normal: Vector3| normal == -Vector3::Z;
    let sheet = sheet_without(&part, bottom);
    let opening = sheet
        .edges()
        .filter(|(_, e)| e.point_at_share_local(0.5).z.abs() <= ROUNDING)
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    assert_eq!(opening.len(), 8);
    let (solid_hints, sheet_hints) = (Hints::build(&part), Hints::build(&sheet));
    assert_eq!(sheet_hints.skipped, vec![]);
    let mut expected = solid_hints.joins.clone();
    expected.retain(|edge, _| !opening.contains(edge));
    assert_eq!(sheet_hints.joins, expected);
    let chamfers = |part: &Part, hints: &Hints| {
        Groups::build(part, hints)
            .regions
            .regions
            .into_iter()
            .filter(|r| {
                r.classes
                    .iter()
                    .any(|c| matches!(c, RegionClass::Chamfer(_)))
            })
            .collect::<Vec<_>>()
    };
    let mut expected = chamfers(&part, &solid_hints);
    let [region] = &mut expected[..] else {
        panic!("one chamfer region: {expected:?}");
    };
    // The short rim runs along the opening, where no face gives an angle.
    for class in &mut region.classes {
        if let RegionClass::Chamfer(chamfer) = class {
            assert!(chamfer.short.iter().all(|e| opening.contains(e)));
            for face in &mut chamfer.faces {
                face.short_angle = None;
            }
        }
    }
    assert_eq!(chamfers(&sheet, &sheet_hints), expected);
}

#[test]
fn a_sharp_l_sheet_open_at_its_ends_has_the_bend_and_flanges_of_the_solid() {
    let part = sharp_l(&[Point2::ZERO]);
    let ends = |normal: Vector3| normal == Vector3::Z || normal == -Vector3::Z;
    let sheet = sheet_without(&part, ends);
    let (on_solid, on_sheet) = (sheet_metal(&part), sheet_metal(&sheet));
    assert_eq!(on_solid.bends.len(), 1);
    assert_eq!(on_sheet.bends, on_solid.bends);
    assert_eq!(flange_faces(&on_sheet), flange_faces(&on_solid));
    assert_eq!(on_sheet.skipped, vec![]);
}

fn sorted<T: Ord>(mut items: Vec<T>) -> Vec<T> {
    items.sort();
    items
}

/// The two sides, the lower first.
fn pair(a: Vec<FaceKey>, b: Vec<FaceKey>) -> [Vec<FaceKey>; 2] {
    let mut sides = [sorted(a), sorted(b)];
    sides.sort();
    sides
}

/// Each flange's sides, the lower first, in key order.
fn flange_faces(sheet: &SheetMetal) -> Vec<[Vec<FaceKey>; 2]> {
    sorted(
        sheet
            .flanges
            .iter()
            .map(|f| pair(f.sides[0].clone(), f.sides[1].clone()))
            .collect(),
    )
}

#[test]
fn a_rounded_l_is_two_flanges_joined_by_one_bend_of_its_radius_and_angle() {
    let part = bent_sheet(&[10., 10.], &[FRAC_PI_2], 1., 1., 5.);
    let sheet = sheet_metal(&part);
    let stock = sheet.stock.as_ref().expect("stock");
    assert!((stock.thickness - 1.).abs() <= ROUNDING);
    assert_eq!(stock.confidence, StockConfidence::Confident);
    assert!(sheet.is_sheet_metal());
    // The middle runs along y = 0, turns about (10, 1.5) and runs up x = 11.5.
    let bottom = plane(&part, -Vector3::Y, Vector3::new(5., -0.5, 2.5));
    let top = plane(&part, Vector3::Y, Vector3::new(5., 0.5, 2.5));
    let inside = plane(&part, -Vector3::X, Vector3::new(11., 6., 2.5));
    let outside = plane(&part, Vector3::X, Vector3::new(12., 6., 2.5));
    let [inner] = cylinders_of(&part, 1.)[..] else {
        panic!("one inner cylinder");
    };
    let [outer] = cylinders_of(&part, 2.)[..] else {
        panic!("one outer cylinder");
    };
    assert_eq!(
        pair(stock.sides[0].clone(), stock.sides[1].clone()),
        pair(vec![top, inner, inside], vec![bottom, outer, outside])
    );
    let [bend] = &sheet.bends[..] else {
        panic!("one bend: {:?}", sheet.bends);
    };
    assert_eq!(
        bend.segments,
        vec![BendSegment {
            inner: Entity::Face(inner),
            outer: Entity::Face(outer),
        }]
    );
    assert!((bend.radius - 1.).abs() <= ROUNDING);
    assert!((bend.angle - FRAC_PI_2).abs() <= ROUNDING);
    assert!((bend.length - 5.).abs() <= ROUNDING);
    assert!(bend.axis.distance_to(Vector3::new(10., 1.5, 0.)) <= ROUNDING);
    assert!(bend.axis.direction().cross(Vector3::Z).length() <= ROUNDING);
    assert_eq!(
        flange_faces(&sheet),
        sorted(vec![
            pair(vec![top], vec![bottom]),
            pair(vec![inside], vec![outside])
        ])
    );
    assert!(sheet.flanges.iter().all(|f| f.bends == [0]));
    assert_flanges_on_their_sides(&part, &sheet);
    assert_eq!(sheet.skipped, vec![]);
}

#[test]
fn a_u_bends_the_same_way_twice_and_a_z_each_way_with_three_flanges_in_a_row() {
    for (turns, same_side) in [
        ([FRAC_PI_2, FRAC_PI_2], true),
        ([FRAC_PI_2, -FRAC_PI_2], false),
    ] {
        let part = bent_sheet(&[10., 20., 10.], &turns, 1., 1., 5.);
        let sheet = sheet_metal(&part);
        let stock = sheet.stock.as_ref().expect("stock");
        assert_eq!(stock.confidence, StockConfidence::Confident);
        let [first, second] = &sheet.bends[..] else {
            panic!("two bends: {:?}", sheet.bends);
        };
        let side = |bend: &Bend| match bend.segments[..] {
            [
                BendSegment {
                    inner: Entity::Face(f),
                    ..
                },
            ] => stock.sides[1].contains(&f),
            _ => panic!("one segment of cylinders: {bend:?}"),
        };
        assert_eq!(side(first) == side(second), same_side);
        for bend in [first, second] {
            assert!((bend.radius - 1.).abs() <= ROUNDING);
            assert!((bend.angle - FRAC_PI_2).abs() <= ROUNDING);
        }
        assert_eq!(
            sorted(sheet.flanges.iter().map(|f| f.bends.clone()).collect()),
            vec![vec![0], vec![0, 1], vec![1]]
        );
        assert!(
            sheet
                .flanges
                .iter()
                .all(|f| f.sides.each_ref().map(Vec::len) == [1, 1])
        );
        assert_flanges_on_their_sides(&part, &sheet);
        assert_eq!(sheet.skipped, vec![]);
    }
}

#[test]
fn a_thirty_degree_bend_turns_through_thirty_degrees() {
    let part = bent_sheet(&[40., 40.], &[PI / 6.], 1.5, 2., 20.);
    let sheet = sheet_metal(&part);
    assert!(sheet.is_sheet_metal());
    let [bend] = &sheet.bends[..] else {
        panic!("one bend: {:?}", sheet.bends);
    };
    assert!((bend.angle - PI / 6.).abs() <= ROUNDING);
    assert!((bend.radius - 2.).abs() <= ROUNDING);
    assert_eq!(sheet.flanges.len(), 2);
    assert!(sheet.flanges.iter().all(|f| f.bends == [0]));
    // The first leg's flange faces along y; the second's 30 degrees round from it.
    let mut turns = sheet
        .flanges
        .iter()
        .map(|f| (f.normal.y.abs() - 1.).abs() <= ROUNDING)
        .collect::<Vec<_>>();
    turns.sort();
    assert_eq!(turns, [false, true]);
    assert_eq!(sheet.skipped, vec![]);
}

#[test]
fn a_slot_through_a_sharp_fold_pairs_each_inside_edge_with_the_outside_edge_across_from_it() {
    let mut part = sharp_l(&[Point2::ZERO]);
    // Through the corner, 1 wide, from z 2 to 3: each side of the fold keeps one face.
    cut(&mut part, block(4., 4., 1.), (-1., -1., 2.));
    let hints = Hints::build(&part);
    let sheet = sheet_metal(&part);
    let [bend] = &sheet.bends[..] else {
        panic!("one bend: {:?}", sheet.bends);
    };
    let below = |e: &Entity| match e {
        Entity::Edge(e) => part.edge(*e).expect("an edge").centre_local().z < 2.,
        _ => panic!("an edge: {e:?}"),
    };
    let top = plane(&part, Vector3::Y, Vector3::new(5., 1., 2.5));
    let inside = plane(&part, Vector3::X, Vector3::new(1., 5., 2.5));
    let bottom = plane(&part, -Vector3::Y, Vector3::new(5., 0., 0.5));
    let outside = plane(&part, -Vector3::X, Vector3::new(0., 5., 0.5));
    let between = |a, b| {
        hints
            .joins
            .iter()
            .filter(|(_, join)| sorted(join.faces.to_vec()) == sorted(vec![a, b]))
            .map(|(&edge, _)| Entity::Edge(edge))
            .collect::<Vec<_>>()
    };
    let (inner, outer) = (between(top, inside), between(bottom, outside));
    assert_eq!((inner.len(), outer.len()), (2, 2));
    let mut found = bend
        .segments
        .iter()
        .map(|s| (below(&s.inner), below(&s.outer)))
        .collect::<Vec<_>>();
    found.sort();
    assert_eq!(found, [(false, false), (true, true)]);
    let mut used = bend.segments.iter().map(|s| s.outer).collect::<Vec<_>>();
    used.sort_by_key(|e| below(e));
    let mut expected = outer.clone();
    expected.sort_by_key(|e| below(e));
    assert_eq!(used, expected);
    assert_eq!(bend.radius, 0.);
    assert!((bend.length - 4.).abs() <= ROUNDING);
    assert_eq!(sheet.skipped, vec![]);
}

#[test]
fn a_sharp_fold_is_a_bend_of_no_radius_between_its_concave_and_convex_edges_or_round() {
    let part = sharp_l(&[Point2::ZERO]);
    let hints = Hints::build(&part);
    let sheet = sheet_metal(&part);
    let top = plane(&part, Vector3::Y, Vector3::new(5., 1., 2.5));
    let bottom = plane(&part, -Vector3::Y, Vector3::new(5., 0., 2.5));
    let inside = plane(&part, Vector3::X, Vector3::new(1., 5., 2.5));
    let outside = plane(&part, -Vector3::X, Vector3::new(0., 5., 2.5));
    let [bend] = &sheet.bends[..] else {
        panic!("one bend: {:?}", sheet.bends);
    };
    assert_eq!(
        bend.segments,
        vec![BendSegment {
            inner: Entity::Edge(edge_between(&hints, top, inside)),
            outer: Entity::Edge(edge_between(&hints, bottom, outside)),
        }]
    );
    assert_eq!(bend.radius, 0.);
    assert!((bend.angle - FRAC_PI_2).abs() <= ROUNDING);
    assert!((bend.length - 5.).abs() <= ROUNDING);
    assert!(bend.axis.distance_to(Vector3::new(1., 1., 0.)) <= ROUNDING);
    assert_eq!(
        flange_faces(&sheet),
        sorted(vec![
            pair(vec![top], vec![bottom]),
            pair(vec![inside], vec![outside])
        ])
    );
    assert_eq!(sheet.skipped, vec![]);

    // A sharp inside corner with an outside round as wide as the sheet is thick.
    let part = bent_sheet(&[10., 10.], &[FRAC_PI_2], 1., 0., 5.);
    let hints = Hints::build(&part);
    let sheet = sheet_metal(&part);
    let [round] = cylinders_of(&part, 1.)[..] else {
        panic!("one round");
    };
    let top = plane(&part, Vector3::Y, Vector3::new(5., 0.5, 2.5));
    let inside = plane(&part, -Vector3::X, Vector3::new(10., 6., 2.5));
    let [bend] = &sheet.bends[..] else {
        panic!("one bend: {:?}", sheet.bends);
    };
    assert_eq!(
        bend.segments,
        vec![BendSegment {
            inner: Entity::Edge(edge_between(&hints, top, inside)),
            outer: Entity::Face(round),
        }]
    );
    assert_eq!(bend.radius, 0.);
    assert!((bend.angle - FRAC_PI_2).abs() <= ROUNDING);
    assert_eq!(sheet.flanges.len(), 2);
    assert!(sheet.flanges.iter().all(|f| f.bends == [0]));
    assert_eq!(sheet.skipped, vec![]);
}

#[test]
fn a_sharp_fold_chamfered_outside_is_no_bend_and_its_inside_edge_is_skipped() {
    let p = Point2::new;
    let part = sharp_l(&[p(0., 0.5), p(0.5, 0.)]);
    let hints = Hints::build(&part);
    let sheet = sheet_metal(&part);
    let top = plane(&part, Vector3::Y, Vector3::new(5., 1., 2.5));
    let inside = plane(&part, Vector3::X, Vector3::new(1., 5., 2.5));
    assert_eq!(sheet.bends, vec![]);
    assert_eq!(
        sheet.skipped,
        vec![Skipped {
            entity: Entity::Edge(edge_between(&hints, top, inside)),
            error: FeatureError::NoOuterFold,
        }]
    );
    assert_eq!(sheet.flanges.len(), 2);
    assert!(sheet.flanges.iter().all(|f| f.bends.is_empty()));
}

#[test]
fn a_slot_through_a_bend_leaves_one_bend_of_two_segments_and_one_flange_of_both_prongs() {
    let mut part = bent_sheet(&[20., 20.], &[FRAC_PI_2], 1., 1., 10.);
    // Through the bend and up the whole of the upright leg, 2 wide in the middle of the width.
    cut(&mut part, block(3.5, 24., 2.), (19.5, -1., 4.));
    let sheet = sheet_metal(&part);
    assert!(sheet.is_sheet_metal());
    let inner = cylinders_of(&part, 1.);
    let outer = cylinders_of(&part, 2.);
    let [bend] = &sheet.bends[..] else {
        panic!("one bend: {:?}", sheet.bends);
    };
    // Each inner cylinder is across from the outer cylinder of its own prong, below the slot or
    // above it.
    let above = |f: &FaceKey| {
        let (_, point) = part
            .face(*f)
            .expect("a face")
            .point_inside_local()
            .expect("a point inside");
        point.z > 5.
    };
    let found = sorted(
        bend.segments
            .iter()
            .map(|s| match (s.inner, s.outer) {
                (Entity::Face(i), Entity::Face(o)) => (above(&i), i, o),
                _ => panic!("cylinders: {s:?}"),
            })
            .collect(),
    );
    let expected = sorted(
        inner
            .iter()
            .map(|i| {
                let o = outer
                    .iter()
                    .find(|o| above(o) == above(i))
                    .expect("the outer cylinder of the prong");
                (above(i), *i, *o)
            })
            .collect(),
    );
    assert_eq!(expected.len(), 2);
    assert_eq!(found, expected);
    assert!((bend.length - 8.).abs() <= ROUNDING);
    let upright = sheet
        .flanges
        .iter()
        .find(|f| f.normal.x.abs() > 1. - ROUNDING)
        .expect("the upright flange");
    assert_eq!(upright.sides.each_ref().map(Vec::len), [2, 2]);
    assert_eq!(sheet.flanges.len(), 2);
    assert!(sheet.flanges.iter().all(|f| f.bends == [0]));
    assert_eq!(sheet.skipped, vec![]);
}

#[test]
fn a_thin_plate_is_one_flange_a_thick_one_covers_too_little_or_is_too_thick() {
    let plate = block(20., 20., 1.);
    let sheet = sheet_metal(&plate);
    assert!(sheet.is_sheet_metal());
    assert_eq!(sheet.bends, vec![]);
    let [flange] = &sheet.flanges[..] else {
        panic!("one flange: {:?}", sheet.flanges);
    };
    assert_eq!(flange.bends, Vec::<usize>::new());
    assert_eq!(flange.sides.each_ref().map(Vec::len), [1, 1]);

    let thick = block(10., 10., 3.);
    let hints = Hints::build(&thick);
    let groups = Groups::build(&thick, &hints);
    let confidence = |options: &SheetOptions| {
        SheetMetal::build(&thick, &hints, &groups, options)
            .stock
            .expect("stock")
            .confidence
    };
    // Its top and bottom are 200 of its 320 square mm.
    let StockConfidence::LowCoverage { covered, required } = confidence(&SheetOptions::default())
    else {
        panic!("too little covered");
    };
    assert!((covered - 0.625).abs() <= ROUNDING);
    assert_eq!(required, 0.75);
    let options = SheetOptions {
        min_coverage: 0.5,
        ..SheetOptions::default()
    };
    let StockConfidence::NotThin { thickness, limit } = confidence(&options) else {
        panic!("too thick");
    };
    assert!((thickness - 3.).abs() <= ROUNDING);
    assert!((limit - 2.5).abs() <= ROUNDING);
}

#[test]
fn a_ball_has_no_stock() {
    let part = golf_ops::sphere(2.).expect("a ball").0;
    assert_eq!(
        sheet_metal(&part),
        SheetMetal {
            stock: None,
            bends: vec![],
            flanges: vec![],
            skipped: vec![],
        }
    );
}

#[test]
fn a_flat_pattern_needs_stock_and_a_flat_flange() {
    let part = golf_ops::sphere(2.).expect("a ball").0;
    let options = SheetOptions::default();
    let ball = sheet_metal(&part);
    assert_eq!(
        FlatPattern::build(&part, &ball, &options).map(|_| ()),
        Err(FeatureError::NoStock)
    );
    let plate = block(20., 20., 1.);
    let (mut sheet, _) = flat_pattern(&plate, &options);
    sheet.flanges.clear();
    assert_eq!(
        FlatPattern::build(&plate, &sheet, &options).map(|_| ()),
        Err(FeatureError::NoFlatFlange)
    );
}

fn flat_pattern(part: &Part, options: &SheetOptions) -> (SheetMetal, FlatPattern) {
    let hints = Hints::build(part);
    let groups = Groups::build(part, &hints);
    let sheet = SheetMetal::build(part, &hints, &groups, options);
    let flat = FlatPattern::build(part, &sheet, options).expect("a flat pattern");
    (sheet, flat)
}

fn area_of(regions: &[golf_sketch::Region]) -> f64 {
    regions.iter().map(golf_sketch::Region::area).sum()
}

/// The length a bend of `angle` and inside radius `radius` lays flat to, in a sheet `thickness`
/// thick, at the default k-factor.
fn allowance(angle: f64, radius: f64, thickness: f64) -> f64 {
    angle * (radius + SheetOptions::default().k_factor * thickness)
}

/// Every point of a mesh of the part lies flat within the sheet's thickness behind the blank's
/// plane.
fn assert_mesh_lies_flat(part: &Part, flat: &FlatPattern, thickness: f64) {
    let mesh = MeshedBody::new(part, &MeshTolerance::new(CHORD, 0.5)).expect("the mesh");
    for (_, corners) in mesh.triangles() {
        for p in corners {
            let q = flat.place(p).expect("the point lies on the sheet");
            let height = flat.plane.z_dir.dot(q - flat.plane.origin);
            assert!(
                (-thickness - ROUNDING..=ROUNDING).contains(&height),
                "{p:?} lies {height} off the blank"
            );
        }
    }
}

#[test]
fn a_rounded_l_lays_flat_along_one_line_its_bend_as_long_as_its_neutral_arc() {
    let part = bent_sheet(&[10., 10.], &[FRAC_PI_2], 1., 1., 5.);
    let (sheet, flat) = flat_pattern(&part, &SheetOptions::default());
    let bend = allowance(FRAC_PI_2, 1., 1.);
    assert_eq!(flat.root, 0);
    assert_eq!(
        flat.folds
            .iter()
            .map(|f| (f.bend, f.parent, f.child))
            .collect::<Vec<_>>(),
        [(0, 0, 1)]
    );
    assert_eq!(flat.placements[0], Some(Isometry3::IDENTITY));
    // The top of the upright leg's middle lies along the line of the first leg's middle, past its
    // length and the bend's.
    let top = flat
        .place(Vector3::new(11.5, 11.5, 2.5))
        .expect("the point lies on the sheet");
    assert!((top - Vector3::new(20. + bend, 0., 2.5)).length() <= ROUNDING);
    assert_eq!(
        flat.flanges.iter().map(Vec::len).collect::<Vec<_>>(),
        [1, 1]
    );
    assert!(
        flat.flanges
            .iter()
            .all(|r| (area_of(r) - 50.).abs() <= ROUNDING)
    );
    assert!((area_of(&flat.bends[0]) - 5. * bend).abs() <= ROUNDING);
    assert_eq!(flat.blank.len(), 1);
    assert!((area_of(&flat.blank) - 5. * (20. + bend)).abs() <= ROUNDING);
    assert_eq!(flat.plane.z_dir, sheet.flanges[0].normal);
    assert_eq!(flat.clashes, vec![]);
    assert_eq!(flat.skipped, vec![]);
    assert_mesh_lies_flat(&part, &flat, 1.);
    assert_eq!(flat.place(Vector3::new(30., 30., 30.)), None);
}

#[test]
fn a_u_and_a_z_lay_flat_to_their_legs_and_two_neutral_arcs() {
    for (turns, radius) in [([FRAC_PI_2, FRAC_PI_2], 1.), ([FRAC_PI_2, -FRAC_PI_2], 2.)] {
        let part = bent_sheet(&[10., 20., 10.], &turns, 1., radius, 5.);
        let (_, flat) = flat_pattern(&part, &SheetOptions::default());
        // The middle leg runs into both bends.
        assert_eq!(flat.root, 1);
        assert_eq!(flat.folds.len(), 2);
        assert_eq!(flat.blank.len(), 1);
        let expected = 5. * (40. + 2. * allowance(FRAC_PI_2, radius, 1.));
        assert!((area_of(&flat.blank) - expected).abs() <= ROUNDING);
        assert_eq!(flat.clashes, vec![]);
        assert_eq!(flat.skipped, vec![]);
        assert_mesh_lies_flat(&part, &flat, 1.);
        // The first bend turns about (10, m), m its middle radius, into the upright middle leg,
        // which stays where it is: a point half way round the bend lies below the leg's foot by the
        // neutral length of a quarter turn, as far out as it is from the axis.
        let middle = radius + 0.5;
        let half = SQRT_2 / 2.;
        let down = middle - FRAC_PI_4 * (radius + SheetOptions::default().k_factor);
        for out in [middle - 0.5, middle, middle + 0.5] {
            let point = Vector3::new(10. + out * half, middle - out * half, 2.5);
            let laid = flat.place(point).expect("the point lies on the bend");
            assert!((laid - Vector3::new(10. + out, down, 2.5)).length() <= ROUNDING);
        }
    }
}

#[test]
fn a_sharp_l_s_flanges_end_at_its_inside_edge_whichever_side_is_drawn() {
    for part in [
        sharp_l(&[Point2::ZERO]),
        bent_sheet(&[10., 10.], &[FRAC_PI_2], 1., 0., 5.),
    ] {
        let (sheet, flat) = flat_pattern(&part, &SheetOptions::default());
        let bend = allowance(FRAC_PI_2, 0., 1.);
        // The sharp L's legs are 10 long outside and 9 inside; the other's 10 on both sides, its
        // outside round taking the corner.
        let legs = match sheet.bends[0].segments[0].outer {
            Entity::Edge(_) => 9.,
            _ => 10.,
        };
        assert!(
            flat.flanges
                .iter()
                .all(|r| (area_of(r) - 5. * legs).abs() <= ROUNDING)
        );
        assert!((area_of(&flat.bends[0]) - 5. * bend).abs() <= ROUNDING);
        assert!((area_of(&flat.blank) - 5. * (2. * legs + bend)).abs() <= ROUNDING);
        assert_eq!(flat.clashes, vec![]);
        assert_eq!(flat.skipped, vec![]);
        assert_mesh_lies_flat(&part, &flat, 1.);
    }
}

/// `part` with blocks of the sizes given fused to it, each with its least corner at its point.
/// A block's size and its least corner.
type BlockAt = ((f64, f64, f64), (f64, f64, f64));

fn with_blocks(part: Part, blocks: &[BlockAt]) -> Part {
    blocks
        .iter()
        .fold(part, |mut part, &((x, y, z), (px, py, pz))| {
            let block = placed(block(x, y, z), &Isometry3::translation(px, py, pz));
            golf_ops::boolean(&mut part, &block, BooleanOp::Fuse).expect("the fuse");
            part
        })
}

fn flange_where(part: &Part, sheet: &SheetMetal, keep: impl Fn(Vector3) -> bool) -> usize {
    sheet
        .flanges
        .iter()
        .position(|flange| {
            let (low, high) = flange
                .sides
                .iter()
                .flatten()
                .map(|&key| {
                    part.face(key)
                        .expect("the flange face exists")
                        .bounds_local()
                        .expect("the flange face is bounded")
                })
                .fold(
                    (
                        Vector3::splat(f64::INFINITY),
                        Vector3::splat(f64::NEG_INFINITY),
                    ),
                    |(low, high), bounds| (low.min(bounds.min), high.max(bounds.max)),
                );
            keep((low + high) / 2.)
        })
        .expect("the flange")
}

#[test]
fn walls_on_two_sides_of_a_plate_clash_in_the_blank_only_within_a_wider_clearance() {
    // A plate 20 square and 1 thick, with walls 10 high and 18 long standing on its +x and +y
    // edges, folded sharp, the plate's corner beyond both cut away.
    let mut part = with_blocks(
        block(20., 20., 1.),
        &[
            ((1., 18., 10.), (19., 0., 0.)),
            ((18., 1., 10.), (0., 19., 0.)),
        ],
    );
    cut(&mut part, block(2., 2., 1.), (18., 18., 0.));
    let (sheet, flat) = flat_pattern(&part, &SheetOptions::default());
    assert_eq!(flat.clashes, vec![]);
    assert_eq!(flat.skipped, vec![]);
    let (_, flat) = flat_pattern(
        &part,
        &SheetOptions {
            flat_clearance: Some(3.),
            ..SheetOptions::default()
        },
    );
    let a = flange_where(&part, &sheet, |p| p.x > 18.5 && p.z > 1.5);
    let b = flange_where(&part, &sheet, |p| p.y > 18.5 && p.z > 1.5);
    let bend_of = |flange: usize| {
        *sheet.flanges[flange]
            .bends
            .first()
            .expect("the wall's bend")
    };
    // Laid flat, each wall starts its bend's flat length past the plate's inside edge, at 19.
    let start = 1. + allowance(FRAC_PI_2, 0., 1.);
    let mut expected = vec![
        (
            [FlatPart::Flange(a.min(b)), FlatPart::Flange(a.max(b))],
            SQRT_2 * start,
        ),
        (
            [FlatPart::Flange(a), FlatPart::Bend(bend_of(b))],
            (start * start + 1.).sqrt(),
        ),
        (
            [FlatPart::Flange(b), FlatPart::Bend(bend_of(a))],
            (start * start + 1.).sqrt(),
        ),
    ];
    expected.sort_by_key(|(parts, _)| *parts);
    assert_eq!(flat.clashes.len(), 3);
    for (clash, (parts, gap)) in flat.clashes.iter().zip(&expected) {
        assert_eq!(clash.parts, *parts);
        let found = clash.gap.expect("a gap");
        assert!((found - gap).abs() <= ROUNDING, "{found} against {gap}");
    }
    assert_eq!(flat.skipped, vec![]);
}

#[test]
fn a_side_flange_that_lays_flat_onto_another_wall_overlaps_it() {
    // As the plate with two walls, wall B running on to x = 25, and wall A with a side flange
    // folded in at its end from z = 1.5. Below the side flange, the plate and wall A are cut
    // away, and wall B down to the plate's top.
    let mut part = with_blocks(
        block(20., 20., 1.),
        &[
            ((1., 18., 10.), (19., 0., 0.)),
            ((25., 1., 10.), (0., 19., 0.)),
            ((9., 1., 8.5), (10., 17., 1.5)),
        ],
    );
    cut(&mut part, block(1., 2., 1.5), (19., 17., 0.));
    cut(&mut part, block(6., 1., 1.), (19., 19., 0.));
    let (sheet, flat) = flat_pattern(&part, &SheetOptions::default());
    assert_eq!(sheet.skipped, vec![]);
    assert_eq!(flat.folds.len(), 3);
    let side = flange_where(&part, &sheet, |p| (17. ..18.).contains(&p.y));
    let wall_b = flange_where(&part, &sheet, |p| p.y > 18.5 && p.z > 1.5);
    let plate = flange_where(&part, &sheet, |p| p.z < 1.5);
    let wall_a = flange_where(&part, &sheet, |p| p.x > 18.5 && p.y < 17.);
    let bend_between = |f: usize, g: usize| {
        *sheet.flanges[f]
            .bends
            .iter()
            .find(|b| sheet.flanges[g].bends.contains(b))
            .expect("a bend between")
    };
    let mut expected = vec![
        FlatClash {
            parts: [
                FlatPart::Flange(side.min(wall_b)),
                FlatPart::Flange(side.max(wall_b)),
            ],
            gap: None,
        },
        // The side flange's foot, 0.5 above the plate's top, is the bend's flat length along from
        // the end of the bend between the plate and wall A, at y = 17.
        FlatClash {
            parts: [
                FlatPart::Flange(side),
                FlatPart::Bend(bend_between(plate, wall_a)),
            ],
            gap: Some((0.25 + allowance(FRAC_PI_2, 0., 1.).powi(2)).sqrt()),
        },
    ];
    expected.sort_by_key(|c| c.parts);
    assert_eq!(flat.clashes.len(), 2, "{:?}", flat.clashes);
    for (clash, expected) in flat.clashes.iter().zip(&expected) {
        assert_eq!(clash.parts, expected.parts);
        match (clash.gap, expected.gap) {
            (Some(found), Some(gap)) => assert!((found - gap).abs() <= ROUNDING),
            (found, gap) => assert_eq!(found, gap),
        }
    }
    assert_eq!(flat.skipped, vec![]);
}

#[test]
fn a_square_tube_lays_flat_about_three_of_its_folds_and_skips_the_fourth() {
    let mut tube = block(10., 10., 5.);
    cut(&mut tube, block(8., 8., 7.), (1., 1., -1.));
    let (sheet, flat) = flat_pattern(&tube, &SheetOptions::default());
    assert_eq!((sheet.flanges.len(), sheet.bends.len()), (4, 4));
    assert_eq!(flat.folds.len(), 3);
    let crossed = flat.folds.iter().map(|f| f.bend).collect::<Vec<_>>();
    let [closing] = (0..4).filter(|b| !crossed.contains(b)).collect::<Vec<_>>()[..] else {
        panic!("one bend left out");
    };
    assert_eq!(
        flat.skipped,
        vec![FlatSkipped {
            parts: vec![FlatPart::Bend(closing)],
            error: FeatureError::ClosesLoop,
        }]
    );
    assert!(flat.placements.iter().all(Option::is_some));
    assert_eq!(flat.bends[closing].len(), 0);
    // Four walls 8 long inside, 5 wide, and three folds' flat lengths.
    let expected = 5. * (32. + 3. * allowance(FRAC_PI_2, 0., 1.));
    assert!((area_of(&flat.blank) - expected).abs() <= ROUNDING);
}

#[test]
fn a_hole_through_a_plate_is_a_hole_in_its_blank() {
    let mut plate = block(20., 20., 1.);
    cut(&mut plate, cylinder(2., 3.), (10., 10., -1.));
    let (_, flat) = flat_pattern(&plate, &SheetOptions::default());
    let [blank] = &flat.blank[..] else {
        panic!("one region: {}", flat.blank.len());
    };
    assert_eq!(blank.holes.len(), 1);
    assert!((blank.area() - (400. - 4. * PI)).abs() <= ROUNDING);
}

#[test]
fn a_wall_shorter_than_the_plate_s_edge_leaves_the_plate_whole_beside_it() {
    // A plate 20 square and 1 thick with a wall 8 long standing on its +x edge, from y = 6 to 14.
    let part = with_blocks(block(20., 20., 1.), &[((1., 8., 10.), (19., 6., 0.))]);
    let (sheet, flat) = flat_pattern(&part, &SheetOptions::default());
    let plate = flange_where(&part, &sheet, |p| p.z < 1.5);
    // Whichever side is drawn, only the plate under the wall is the fold's.
    assert!((area_of(&flat.flanges[plate]) - 392.).abs() <= ROUNDING);
    // A point of the plate beside the wall, within the wall's thickness of the plate's edge, moves
    // with the plate.
    let beside = Vector3::new(19.5, 2., 0.5);
    let placed = flat.placements[plate].expect("the plate is reached");
    assert_eq!(flat.place(beside), Some(placed.transform_point(beside)));
    assert_eq!(flat.skipped, vec![]);
}

#[test]
fn paired_flange_sides_keep_plate_points_outside_a_short_wall_with_the_plate() {
    let part = with_blocks(block(20., 20., 1.), &[((1., 8., 10.), (19., 6., 0.))]);
    let options = SheetOptions::default();
    let (mut sheet, _) = flat_pattern(&part, &options);
    assert_eq!(sheet.flanges.len(), 2);
    let wall = flange_where(&part, &sheet, |p| p.z > 1.5);
    sheet.flanges.swap(0, wall);
    let plate = flange_where(&part, &sheet, |p| p.z < 1.5);
    assert_eq!(plate, 1);
    let flat = FlatPattern::build(&part, &sheet, &options).expect("both flanges unfold");
    let point = Vector3::new(19.5, 2., 0.5);
    let wall = &sheet.flanges[0];
    let first = part
        .face(wall.sides[0][0])
        .expect("the wall face exists")
        .plane_frame_local()
        .expect("the face can be queried")
        .expect("the wall is planar");
    let legacy_bounds = wall
        .sides
        .iter()
        .flatten()
        .map(|&key| {
            part.face(key)
                .expect("the wall face exists")
                .bounds_local()
                .expect("the wall face has bounds")
        })
        .reduce(|a, b| a.union(&b))
        .expect("the wall has two sides");
    assert_eq!(
        legacy_bounds.grown(FLAT_TOLERANCE).distance_squared(&point),
        0.
    );
    let thickness = sheet
        .stock
        .as_ref()
        .expect("the stock is identified")
        .thickness;
    assert!(
        (-thickness - FLAT_TOLERANCE..=FLAT_TOLERANCE)
            .contains(&first.z_dir.dot(point - first.origin))
    );
    let expected = flat.placements[plate]
        .expect("the plate is reached")
        .transform_point(point);
    assert_ne!(
        flat.placements[0]
            .expect("the wall is reached")
            .transform_point(point),
        expected,
        "the old first-flange rule follows the wall instead of the plate"
    );
    assert_eq!(flat.place(point), Some(expected));
    assert_eq!(flat.skipped, Vec::new());
}

#[test]
fn a_flange_across_a_fold_that_is_no_bend_is_not_reached() {
    // The sharp L with its outside corner cut off has no bend between its legs.
    let part = sharp_l(&[Point2::new(0., 0.5), Point2::new(0.5, 0.)]);
    let (_, flat) = flat_pattern(&part, &SheetOptions::default());
    assert_eq!(flat.root, 0);
    assert_eq!(flat.folds, vec![]);
    assert_eq!(flat.placements[1], None);
    assert_eq!(
        flat.skipped,
        vec![FlatSkipped {
            parts: vec![FlatPart::Flange(1)],
            error: FeatureError::Unreached,
        }]
    );
    assert_eq!(flat.flanges[1].len(), 0);
    assert!((area_of(&flat.blank) - area_of(&flat.flanges[0])).abs() <= ROUNDING);
}

#[test]
fn a_bend_lays_flat_to_its_angle_times_the_radius_the_k_factor_gives() {
    let part = bent_sheet(&[10., 10.], &[FRAC_PI_2], 1., 1., 5.);
    for k_factor in [0., 0.5] {
        let options = SheetOptions {
            k_factor,
            ..SheetOptions::default()
        };
        let (_, flat) = flat_pattern(&part, &options);
        let expected = 5. * (20. + FRAC_PI_2 * (1. + k_factor));
        assert!((area_of(&flat.blank) - expected).abs() <= ROUNDING);
    }
}

fn folding(part: &Part) -> (SheetMetal, FlatPattern, MeshedBody, Folding) {
    let (sheet, flat) = flat_pattern(part, &SheetOptions::default());
    let mesh = MeshedBody::new(part, &MeshTolerance::new(CHORD, 0.5)).expect("the mesh");
    let folding = Folding::new(&sheet, &flat, &mesh);
    (sheet, flat, mesh, folding)
}

fn press_brake() -> Tooling {
    Tooling::PressBrake(PressBrakeTooling::default())
}

#[test]
fn a_part_posed_as_modelled_is_its_mesh_and_posed_flat_its_blank() {
    // A sharp fold's inside edge lies flat twice, at the parent's end of the fold and at the
    // child's start, so only the rounded part's corners are each where the blank has them.
    for (part, rounded) in [
        (
            bent_sheet(&[30., 30., 30.], &[FRAC_PI_2, -FRAC_PI_2], 1., 2., 20.),
            true,
        ),
        (sharp_l(&[Point2::ZERO]), false),
    ] {
        let (_, flat, mesh, folding) = folding(&part);
        assert_eq!(folding.unplaced, 0);
        let corners = mesh.triangles().flat_map(|(_, c)| c).collect::<Vec<_>>();
        let formed = folding.posed(&folding.formed());
        let laid = folding.posed(&vec![0.; folding.formed().len()]);
        assert_eq!(formed.len(), corners.len());
        for ((p, formed), laid) in corners.iter().zip(&formed).zip(&laid) {
            assert!((*formed - *p).length() <= ROUNDING);
            if rounded {
                let flat = flat.place(*p).expect("the point lies on the sheet");
                assert!((*laid - flat).length() <= ROUNDING);
            }
        }
    }
}

#[test]
fn an_l_is_made_with_the_standard_punch_and_die_or_clamped_by_its_first_leg() {
    let part = bent_sheet(&[30., 30.], &[FRAC_PI_2], 1., 1., 20.);
    let (_, _, _, folding) = folding(&part);
    let brake = PressBrakeTooling::default();
    let order = folding.order(&Tooling::PressBrake(brake.clone()));
    assert_eq!(
        order,
        FoldOrder {
            made: vec![MadeBend {
                bend: 0,
                setup: Setup::PressBrake {
                    punch: brake.punches[0],
                    die: brake.dies[0],
                },
                widths: vec![(Tool::Punch, ToolWidth::Free), (Tool::Die, ToolWidth::Free)],
            }],
            stuck: vec![],
        }
    );
    let order = folding.order(&Tooling::Folder(FolderTooling::default()));
    assert_eq!(order.order(), [0]);
    assert_eq!(order.made[0].setup, Setup::Folder { clamped: 0 });
    let shapes = folding.tool_shapes(&BTreeMap::new(), &[press_brake()]);
    let [(0, pieces)] = &shapes[..] else {
        panic!("bend 0's tools: {shapes:?}");
    };
    // The wedge and the body of the punch, and two die blocks, over the bend: the shortest tool is
    // no longer than it.
    let count = |tool: Tool| pieces.iter().filter(|p| p.tool == tool).count();
    assert_eq!((count(Tool::Punch), count(Tool::Die)), (2, 2));
    assert!(pieces.iter().all(|p| !matches!(p.span, Span::Beyond(_))));
}

#[test]
fn a_u_is_made_without_turning_over_and_a_z_with_one_turnover() {
    // The U's back is wide enough for the punch to clear the leg already made.
    for (legs, turns, turn, over) in [
        ([30., 60., 30.], [FRAC_PI_2, FRAC_PI_2], FRAC_PI_4, false),
        (
            [30., 30., 30.],
            [FRAC_PI_2, -FRAC_PI_2],
            3. * FRAC_PI_4,
            true,
        ),
    ] {
        let part = bent_sheet(&legs, &turns, 1., 2., 20.);
        let (_, _, _, folding) = folding(&part);
        let order = folding.order(&press_brake());
        assert!(order.is_whole());
        // The first bend in key order is given up first, so made last.
        assert_eq!(order.order(), [1, 0]);
        let [found] = folding.reorientations(&order.order())[..] else {
            panic!("one turn");
        };
        assert!((found - turn).abs() <= ROUNDING);
        assert_eq!(folding.turnovers(&order.order()), [false, over]);
        let clear = folding.clearances(&order.order(), &press_brake());
        assert_eq!(clear.len(), 2);
        assert!(clear.iter().all(BendClearance::is_clear));
    }
}

#[test]
fn a_channel_narrower_than_the_punch_cannot_be_made_and_its_punch_meets_the_far_leg() {
    // Legs 60 long either side of a back 8 long, inside 6 apart.
    let part = bent_sheet(&[60., 8., 60.], &[FRAC_PI_2, FRAC_PI_2], 1., 1., 20.);
    let (_, _, _, folding) = folding(&part);
    let order = folding.order(&press_brake());
    assert_eq!(order.made, vec![]);
    assert_eq!(
        order.stuck.iter().map(|s| s.bend).collect::<Vec<_>>(),
        [0, 1]
    );
    // The first leg lies along y = 0, the second along y = 11. Each bend's punch, standing at 45
    // degrees from the back, passes through the other leg: its inside, its outside and its end.
    let leg = |y: f64| {
        let mut faces = vec![
            plane(&part, -Vector3::Y, Vector3::new(30., y - 0.5, 10.)),
            plane(&part, Vector3::Y, Vector3::new(30., y + 0.5, 10.)),
            plane(&part, -Vector3::X, Vector3::new(0., y, 10.)),
        ];
        faces.sort();
        faces
    };
    for (stuck, faces_of) in order.stuck.iter().zip([leg(11.), leg(0.)]) {
        let [Blockage::Fouls { tool, faces, angle }] = &stuck.blocked_by[..] else {
            panic!("one tool in the way: {stuck:?}");
        };
        assert_eq!(*tool, Tool::Punch);
        assert_eq!(faces, &faces_of);
        // Already at the first step past flat.
        assert_eq!(*angle, STROKE_STEP);
    }
}

#[test]
fn a_hem_needs_platens_and_the_folder_cannot_close_it() {
    let part = bent_sheet(&[30., 30.], &[PI], 1., 0.5, 20.);
    let (_, _, _, folding) = folding(&part);
    let order = folding.order(&press_brake());
    assert_eq!(
        order.stuck,
        vec![StuckBend {
            bend: 0,
            blocked_by: vec![Blockage::NoTool],
            setup: Some(Setup::Hem {
                punch: PressBrakeTooling::default().punches[0],
                die: PressBrakeTooling::default().dies[0],
            }),
        }]
    );
    let shop = PressBrakeTooling::shop();
    let order = folding.order(&Tooling::PressBrake(shop.clone()));
    assert!(order.is_whole());
    assert_eq!(
        order.made[0].setup,
        Setup::Hem {
            punch: shop.punches[0],
            die: shop.dies[0],
        }
    );
    let (machine, order) =
        folding.best_order(&PressBrakeTooling::shop(), &FolderTooling::default());
    assert_eq!(machine, Machine::PressBrake);
    assert!(order.is_whole());
    let order = folding.order(&Tooling::Folder(FolderTooling::default()));
    let [stuck] = &order.stuck[..] else {
        panic!("one bend stuck");
    };
    assert!(matches!(
        stuck.blocked_by[..],
        [Blockage::Fouls {
            tool: Tool::Clamp,
            ..
        }]
    ));
}

#[test]
fn a_sharp_fold_is_made_through_its_stroke_with_its_flanges_moving_whole() {
    let part = sharp_l(&[Point2::ZERO]);
    let (_, _, mesh, folding) = folding(&part);
    let order = folding.order(&press_brake());
    assert!(order.is_whole(), "{:?}", order.stuck);
    assert_eq!(order.order(), [0]);
    // Half way, the child leg's inside face is still a plane 9 by 5: its triangles keep their
    // shape, the corners on the fold's inside edge moving with it.
    let inside = plane(&part, Vector3::X, Vector3::new(1., 5., 2.5));
    let posed = folding.posed(&[FRAC_PI_4]);
    let corners = mesh.triangles().collect::<Vec<_>>();
    for (k, (face, before)) in corners.iter().enumerate() {
        if *face != inside {
            continue;
        }
        let after = &posed[3 * k..3 * k + 3];
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            let (was, is) = (
                (before[i] - before[j]).length(),
                (after[i] - after[j]).length(),
            );
            assert!((was - is).abs() <= ROUNDING);
        }
    }
}

// Threads of helicoid faces, made by sweeping a ridge about the z axis.

/// How far apart sketch curve ends may be and join.
const JOIN: f64 = 1e-9;

fn region(sketch: &Sketch) -> golf_sketch::Region {
    golf_sketch::regions(&golf_sketch::wires(sketch, JOIN).expect("joined curves"))
        .into_iter()
        .next()
        .expect("one region")
}

/// The plane through the z axis whose sketch x is the world's x and sketch y the world's z.
fn upright() -> Isometry<3> {
    isometry_from_axes(Point3::ZERO, -Vector3::Y, Vector3::X).expect("square axes")
}

/// The solid the polygon `profile`, in the plane of distance from the z axis and height along
/// it, sweeps turning about the z axis and advancing `lead` each turn for `height`, moving
/// out from the axis by `spread` for each unit it advances.
fn swept(profile: &[Point2], lead: f64, height: f64, spread: f64) -> Part {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(profile);
    let up = SketchAxis {
        origin: Point2::ZERO,
        direction: Vector2::Y,
    };
    let helical = Helical {
        pitch: lead,
        height,
        taper: -real::atan(spread),
    };
    golf_ops::sweep_helical(&region(&sketch), &upright(), up, helical)
        .expect("a helical sweep")
        .0
}

/// A cylinder about the z axis from `bottom` to `top`.
fn rod(radius: f64, bottom: f64, top: f64) -> Part {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.circle(Point2::ZERO, radius);
    let plane = Isometry3::from_translation(Vector3::new(0., 0., bottom));
    golf_ops::extrude(&region(&sketch), &plane, top - bottom)
        .expect("a cylinder")
        .0
}

/// The basic ISO 68-1 ridge of a thread of `pitch` from `minor` to `major` diameter, centred
/// at `centre`, reaching `overlap` further in than the minor diameter.
fn iso_ridge(pitch: f64, major: f64, minor: f64, centre: f64, overlap: f64) -> Vec<Point2> {
    let (outer, inner) = (major / 2., minor / 2. - overlap);
    // Each flank leans 30° from the line square to the axis; the crest is P/8 wide.
    let crest = pitch / 16.;
    let root = crest + (outer - inner) * real::tan(FRAC_PI_6);
    [
        (inner, centre - root),
        (outer, centre - crest),
        (outer, centre + crest),
        (inner, centre + root),
    ]
    .map(|(r, z)| Point2::new(r, z))
    .to_vec()
}

/// The threads of `part`, which skips no face.
fn found(part: &Part) -> Vec<Thread> {
    let hints = Hints::build(part);
    let machined = Machined::build_without_occlusion(part, &hints, &Groups::build(part, &hints));
    assert_eq!(machined.skipped, [], "nothing is skipped");
    machined.threads
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= ROUNDING
}

/// Asserts that the one thread of `part` has `spec`'s pitch, diameters on `side` and the ISO
/// 60° form, and returns it.
fn one_iso_thread(part: &Part, spec: &Spec, side: ThreadSide) -> Thread {
    let [thread] = &found(part)[..] else {
        panic!("one thread: {:?}", found(part));
    };
    let basic = spec.diameters(side);
    assert_eq!(thread.side, side);
    assert!(close(thread.major_diameter, basic.major), "{thread:?}");
    assert!(close(thread.minor_diameter, basic.minor), "{thread:?}");
    assert!(
        thread.pitch_diameter.is_some_and(|d| close(d, basic.pitch)),
        "{thread:?}"
    );
    assert!(
        thread.pitch.is_some_and(|p| close(p, spec.pitch())),
        "{thread:?}"
    );
    assert!(
        thread
            .flank_angle
            .is_some_and(|a| close(a, 60_f64.to_radians())),
        "{thread:?}"
    );
    assert_eq!(thread.taper, 0.);
    thread.clone()
}

#[test]
fn a_ridge_fused_to_a_core_is_an_outside_thread() {
    let spec = Spec::named("M6").expect("M6 is listed");
    let basic = spec.diameters(ThreadSide::External);
    // Three turns of the ridge, centred at z = 1 to start, on a core from z = 0 to 5.
    let ridge = swept(
        &iso_ridge(1., basic.major, basic.minor, 1., 0.1),
        1.,
        3.,
        0.,
    );
    let mut part = rod(basic.minor / 2., 0., 5.);
    golf_ops::boolean(&mut part, &ridge, BooleanOp::Fuse).expect("the ridge fused");
    let thread = one_iso_thread(&part, &spec, ThreadSide::External);
    assert_eq!(
        (
            thread.major_faces.len(),
            thread.minor_faces.len(),
            thread.flanks.len()
        ),
        (1, 1, 2),
        "{thread:?}"
    );
    assert_eq!(
        (thread.hand, thread.starts, thread.designation),
        (Some(golf_threads::Hand::Right), Some(1), spec.designation())
    );
    // The lower flank starts at the core, 3/8 below the ridge's centre, and the upper flank
    // ends there 3/8 above it, three turns up.
    assert!(close(thread.length, 3. + 0.75), "{thread:?}");
    assert!(close(thread.axis.origin().z, 1. - 0.375), "{thread:?}");
    assert_eq!(thread.axis.direction(), Vector3::Z);
}

#[test]
fn a_groove_cut_into_a_hole_is_an_inside_thread() {
    let spec = Spec::named("M6").expect("M6 is listed");
    let basic = spec.diameters(ThreadSide::Internal);
    let mut block = Sketch::new(SketchSurface::XY);
    block.polygon(&[(-6., -6.), (6., -6.), (6., 6.), (-6., 6.)].map(|(x, y)| Point2::new(x, y)));
    let mut part = golf_ops::extrude(&region(&block), &Isometry3::IDENTITY, 5.)
        .expect("a block")
        .0;
    golf_ops::boolean(&mut part, &rod(basic.minor / 2., -1., 6.), BooleanOp::Cut)
        .expect("the hole cut");
    // The basic profile's ridge is the inside thread's groove.
    let groove = swept(
        &iso_ridge(1., basic.major, basic.minor, 1., 0.1),
        1.,
        3.,
        0.,
    );
    golf_ops::boolean(&mut part, &groove, BooleanOp::Cut).expect("the groove cut");
    let thread = one_iso_thread(&part, &spec, ThreadSide::Internal);
    assert_eq!(
        (
            thread.major_faces.len(),
            thread.minor_faces.len(),
            thread.flanks.len()
        ),
        (1, 1, 2),
        "{thread:?}"
    );
    assert_eq!(thread.designation, spec.designation());
}

#[test]
fn two_left_handed_ridges_are_a_two_start_thread() {
    let spec = Spec::named("M16xPh3P1.5-LH").expect("M16x1.5 is listed");
    let basic = spec.diameters(ThreadSide::External);
    let mut part = rod(basic.minor / 2., 0., 7.);
    for centre in [1., 2.5] {
        let ridge = swept(
            &iso_ridge(1.5, basic.major, basic.minor, centre, 0.1),
            -3.,
            3.,
            0.,
        );
        golf_ops::boolean(&mut part, &ridge, BooleanOp::Fuse).expect("a ridge fused");
    }
    let thread = one_iso_thread(&part, &spec, ThreadSide::External);
    assert_eq!(thread.flanks.len(), 4, "{thread:?}");
    assert_eq!(
        (thread.hand, thread.starts, thread.designation),
        (Some(golf_threads::Hand::Left), Some(2), spec.designation())
    );
}

#[test]
fn a_tapered_ridge_is_a_taper_pipe_thread() {
    let spec = Spec::named("1/2-14 NPT").expect("1/2 NPT is listed");
    let pitch = spec.pitch();
    let gauge = spec.diameters(ThreadSide::External);
    let length = spec.taper().expect("NPT is a taper thread").gauge_length;
    let spread = Taper::RATE / 2.;
    // The ASME B1.20.1 form: 60°, crests and roots on cones 0.4 P either side of the pitch
    // cone. Drawn about the height `centre`, where the pitch line is `rise` from the gauge
    // plane's, so that the lower flank starts at z = 0, the gauge length below that plane.
    let lean = real::tan(FRAC_PI_6);
    let root = 0.4 * pitch;
    let centre = pitch / 4. + root * lean / (1. - spread * lean);
    let pitch_radius = gauge.pitch / 2. - spread * (length - centre);
    // Where the flank on `side` of the ridge, through the pitch cone at `centre ± P/4` and
    // leaning in towards the ridge's middle, meets the cone `offset` out from the pitch cone.
    let corner = |side: f64, offset: f64| {
        let out = offset / (1. + spread * lean * side);
        let z = centre + side * (pitch / 4. - out * lean);
        Point2::new(pitch_radius + offset + spread * (z - centre), z)
    };
    let profile = [
        corner(-1., -root),
        corner(-1., root),
        corner(1., root),
        corner(1., -root),
    ];
    let part = swept(&profile, pitch, 3. * pitch, spread);
    let [thread] = &found(&part)[..] else {
        panic!("one thread: {:?}", found(&part));
    };
    assert!(close(thread.taper, Taper::RATE), "{thread:?}");
    assert!(close(thread.axis.origin().z, 0.), "{thread:?}");
    assert!(
        thread
            .pitch_diameter
            .is_some_and(|d| close(d + Taper::RATE * length, gauge.pitch)),
        "{thread:?}"
    );
    assert_eq!(thread.designation, spec.designation(), "{thread:?}");
}

#[test]
fn a_box_chamfer_perimeter_bevel_and_bore_cone_are_chamfers_and_prisms_are_not() {
    let slant = core::f64::consts::SQRT_2;
    let check_none = |part: &Part, label: &str| {
        let hints = Hints::build(part);
        let groups = Groups::build(part, &hints);
        let found = Machined::build_without_occlusion(part, &hints, &groups);
        assert!(found.chamfers.is_empty(), "{label}: {:?}", found.chamfers);
    };
    check_none(&block(20., 20., 20.), "plain box");
    for (sides, label) in [(6, "hex prism"), (8, "octagonal prism")] {
        let points = (0..sides)
            .map(|i| {
                let a = TAU * i as f64 / sides as f64;
                Point2::new(10. * real::cos(a), 10. * real::sin(a))
            })
            .collect::<Vec<_>>();
        let mut sketch = Sketch::new(SketchSurface::XY);
        sketch.polygon(&points);
        let prism = golf_ops::extrude(&region(&sketch), &Isometry3::IDENTITY, 20.)
            .expect("prism")
            .0;
        check_none(&prism, label);
    }

    // One chamfered edge on a box.
    let mut one_edge = block(20., 20., 20.);
    let top_edges = one_edge
        .edges()
        .filter(|(_, e)| (e.point_at_share_local(0.5).z - 20.).abs() <= ROUNDING)
        .map(|(k, _)| k)
        .collect::<Vec<_>>();
    golf_ops::chamfer(&mut one_edge, &[top_edges[0]], 1.).expect("single chamfer");
    let hints = Hints::build(&one_edge);
    let groups = Groups::build(&one_edge, &hints);
    let found = Machined::build_without_occlusion(&one_edge, &hints, &groups);
    let [chamfer] = &found.chamfers[..] else {
        panic!("one chamfer: {:?}", found.chamfers);
    };
    assert_eq!(chamfer.faces.len(), 1);
    assert!((chamfer.width - slant).abs() <= ROUNDING, "{chamfer:?}");

    // Four-plane perimeter bevel around the top face: one chamfer, no duplicates.
    let mut perimeter = block(20., 20., 20.);
    let top_edges = perimeter
        .edges()
        .filter(|(_, e)| (e.point_at_share_local(0.5).z - 20.).abs() <= ROUNDING)
        .map(|(k, _)| k)
        .collect::<Vec<_>>();
    assert_eq!(top_edges.len(), 4);
    golf_ops::chamfer(&mut perimeter, &top_edges, 1.).expect("perimeter chamfer");
    let hints = Hints::build(&perimeter);
    let groups = Groups::build(&perimeter, &hints);
    let found = Machined::build_without_occlusion(&perimeter, &hints, &groups);
    let [bevel] = &found.chamfers[..] else {
        panic!("one four-plane chamfer: {:?}", found.chamfers);
    };
    assert_eq!(bevel.faces.len(), 4);
    assert!((bevel.width - slant).abs() <= ROUNDING, "{bevel:?}");
    let [group] = &found.blends[..] else {
        panic!("one blend group for four-plane chamfer: {:?}", found.blends);
    };
    assert!(group.fillets.is_empty());
    assert_eq!(group.chamfers, vec![0]);
    assert!(group.others.is_empty());
    assert_eq!(group.faces.len(), 4);
}

#[test]
fn full_turn_torus_rounds_on_hole_entry_and_boss_base_are_fillets_and_a_torus_alone_is_not() {
    // Standalone torus is not a fillet.
    let donut = golf_ops::torus(5., 1.).expect("torus").0;
    let hints = Hints::build(&donut);
    assert!(hints.concave_fillets.is_empty() && hints.convex_fillets.is_empty());

    // Hole entry round is a convex full-turn torus fillet.
    let mut hole = block(20., 20., 10.);
    cut(&mut hole, cylinder(3., 20.), (10., 10., -5.));
    let rim = hole
        .edges()
        .find(|(_, e)| {
            (e.point_at_share_local(0.5).z - 10.).abs() <= ROUNDING
                && e.shape(SHAPE.0, SHAPE.1).0 == golf_core::geometry::CurveKind::Circle
        })
        .map(|(k, _)| k)
        .expect("hole top rim");
    golf_ops::fillet(&mut hole, &[rim], 1.).expect("entry round");
    let hints = Hints::build(&hole);
    let groups = Groups::build(&hole, &hints);
    let found = Machined::build_without_occlusion(&hole, &hints, &groups);
    let [ring] = &found.fillets[..] else {
        panic!("one convex ring: {:?}", found.fillets);
    };
    assert_eq!(ring.bend, Curvature::Convex);
    assert_eq!(ring.faces.len(), 1);
    assert!((ring.min_radius - 1.).abs() <= ROUNDING);
    let [ring_group] = &found.blends[..] else {
        panic!("one blend group for rounded hole: {:?}", found.blends);
    };
    assert_eq!(ring_group.fillets, vec![0]);
    assert!(ring_group.chamfers.is_empty());
    assert!(ring_group.others.is_empty());
    assert_eq!(ring_group.faces, ring.faces);

    // Boss base round is a concave full-turn torus fillet.
    let mut boss = block(20., 20., 5.);
    let mut pin = cylinder(3., 6.);
    pin.edit(|op| {
        op.move_by(&golf_spaces::Isometry3::from_translation(Vector3::new(
            10., 10., 5.,
        )))
    })
    .expect("move pin");
    golf_ops::boolean(&mut boss, &pin, BooleanOp::Fuse).expect("boss");
    let rim = boss
        .edges()
        .find(|(_, e)| {
            (e.point_at_share_local(0.5).z - 5.).abs() <= ROUNDING
                && e.shape(SHAPE.0, SHAPE.1).0 == golf_core::geometry::CurveKind::Circle
        })
        .map(|(k, _)| k)
        .expect("boss base rim");
    golf_ops::fillet(&mut boss, &[rim], 1.).expect("base round");
    let hints = Hints::build(&boss);
    let groups = Groups::build(&boss, &hints);
    let found = Machined::build_without_occlusion(&boss, &hints, &groups);
    let [ring] = &found.fillets[..] else {
        panic!("one concave ring: {:?}", found.fillets);
    };
    assert_eq!(ring.bend, Curvature::Concave);
    assert_eq!(ring.faces.len(), 1);
    assert!((ring.min_radius - 1.).abs() <= ROUNDING);
}

#[test]
fn pipe_elbow_split_elbow_and_bent_bar_report_no_fillets() {
    let revolved_tube = |major: f64, minor: f64, angle: f64| {
        let mut sketch = Sketch::new(SketchSurface::XY);
        sketch.circle(Point2::new(major, 0.), minor);
        let upright =
            isometry_from_axes(Vector3::ZERO, -Vector3::Y, Vector3::X).expect("upright frame");
        let up = SketchAxis {
            origin: Point2::ZERO,
            direction: Vector2::Y,
        };
        golf_ops::revolve(&region(&sketch), &upright, up, angle)
            .expect("revolved tube")
            .0
    };

    let elbow = revolved_tube(6., 2., FRAC_PI_2);
    let mut split_elbow = revolved_tube(6., 2., FRAC_PI_2);
    let splitter = placed(
        block(20., 20., 10.),
        &Isometry3::translation(-10., -10., 0.),
    );
    golf_ops::imprint(&mut split_elbow, &splitter).expect("split elbow");
    let bent_bar = revolved_tube(6., 1.5, PI);

    for (label, part) in [
        ("pipe elbow", &elbow),
        ("split pipe elbow", &split_elbow),
        ("bent bar", &bent_bar),
    ] {
        let hints = Hints::build(part);
        let groups = Groups::build(part, &hints);
        let found = Machined::build_without_occlusion(part, &hints, &groups);
        assert!(
            hints.concave_fillets.is_empty() && hints.convex_fillets.is_empty(),
            "{label}: hints={:?}/{:?}",
            hints.concave_fillets,
            hints.convex_fillets
        );
        assert!(found.fillets.is_empty(), "{label}: {:?}", found.fillets);
    }
}

#[test]
fn drafted_rib_reports_no_chamfer_and_weld_prep_plate_does_not_report_the_land() {
    let extrude_profile = |points: &[Point2], depth: f64| {
        let mut sketch = Sketch::new(SketchSurface::XY);
        sketch.polygon(points);
        golf_ops::extrude(&region(&sketch), &Isometry3::IDENTITY, depth)
            .expect("extrude profile")
            .0
    };

    // Long rib with drafted sides (5-, 10- and 15-degree draft): flat top is not a chamfer
    // (15 degrees hits the exclusive 75-degree upper bound).
    for draft_deg in [5.0_f64, 10.0_f64, 15.0_f64] {
        let h = 12.;
        let dx = h * real::tan(draft_deg.to_radians());
        let rib = extrude_profile(
            &[
                Point2::new(-1. - dx, 0.),
                Point2::new(1. + dx, 0.),
                Point2::new(1., h),
                Point2::new(-1., h),
            ],
            40.,
        );
        let hints = Hints::build(&rib);
        let groups = Groups::build(&rib, &hints);
        let found = Machined::build_without_occlusion(&rib, &hints, &groups);
        assert!(
            found.chamfers.is_empty(),
            "draft {draft_deg} deg rib: {:?}",
            found.chamfers
        );
    }

    // Just below the 75-degree upper bound (16-degree draft => 74-degree normal angle): accepted.
    let h = 12.;
    let dx = h * real::tan(16.0_f64.to_radians());
    let wide_angle_top = extrude_profile(
        &[
            Point2::new(-1. - dx, 0.),
            Point2::new(1. + dx, 0.),
            Point2::new(1., h),
            Point2::new(-1., h),
        ],
        40.,
    );
    let hints = Hints::build(&wide_angle_top);
    let groups = Groups::build(&wide_angle_top, &hints);
    let found = Machined::build_without_occlusion(&wide_angle_top, &hints, &groups);
    assert_eq!(
        found.chamfers.len(),
        1,
        "74-degree normal angle passes: {:?}",
        found.chamfers
    );
    assert!((found.chamfers[0].width - 2.).abs() <= ROUNDING);

    // Single-V weld-prep plate with a narrow vertical root face (land): never report the land.
    let weld_narrow_land = extrude_profile(
        &[
            Point2::new(0., 0.),
            Point2::new(20., 0.),
            Point2::new(20., 2.),
            Point2::new(12., 10.),
            Point2::new(0., 10.),
        ],
        40.,
    );
    let hints = Hints::build(&weld_narrow_land);
    let groups = Groups::build(&weld_narrow_land, &hints);
    let found = Machined::build_without_occlusion(&weld_narrow_land, &hints, &groups);
    assert!(
        found.chamfers.is_empty(),
        "narrow land weld prep should report no chamfer: {:?}",
        found.chamfers
    );

    // Plate with a small 2 mm bevel and wide 8 mm root face: reports the bevel, not the land.
    let weld_wide_land = extrude_profile(
        &[
            Point2::new(0., 0.),
            Point2::new(20., 0.),
            Point2::new(20., 8.),
            Point2::new(18., 10.),
            Point2::new(0., 10.),
        ],
        40.,
    );
    let hints = Hints::build(&weld_wide_land);
    let groups = Groups::build(&weld_wide_land, &hints);
    let found = Machined::build_without_occlusion(&weld_wide_land, &hints, &groups);
    let [bevel] = &found.chamfers[..] else {
        panic!("wide-land bevel: {:?}", found.chamfers);
    };
    assert_eq!(bevel.faces.len(), 1);
    assert!((bevel.width - 2. * SQRT_2).abs() <= ROUNDING, "{bevel:?}");
    let bevel_normal = weld_wide_land
        .face(bevel.faces[0].face)
        .expect("bevel face")
        .plane_frame_local()
        .expect("frame")
        .expect("plane")
        .z_dir;
    assert!(
        (bevel_normal - Vector3::new(1., 1., 0.).normalize()).length() <= ROUNDING,
        "expected 45-degree bevel normal, got {bevel_normal:?}"
    );

    // Secondary chamfer on the end edge of a wider one-plane chamfer: the narrow face passes
    // every single-face check (45-degree angles, parallel convex rims, neighbours meet beyond,
    // both neighbours >= 2x wider) and is refused solely because its rim neighbour is itself a
    // one-plane chamfer candidate.
    let mut stepped = block(30., 30., 30.);
    let main_edge = stepped
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.x - 30.).abs() <= ROUNDING && (p.z - 30.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .expect("+X/+Z top edge");
    golf_ops::chamfer(&mut stepped, &[main_edge], 4.).expect("primary bevel B");
    let expected_bevel_normal = Vector3::new(1., 0., 1.).normalize();
    let bevel_b = stepped
        .faces()
        .find(|(k, _)| {
            stepped
                .face(*k)
                .ok()
                .and_then(|q| q.plane_frame_local().ok().flatten())
                .is_some_and(|f| (f.z_dir - expected_bevel_normal).length() <= ROUNDING)
        })
        .map(|(k, _)| k)
        .expect("primary bevel face B");
    let front_face = stepped
        .faces()
        .find(|(k, _)| {
            stepped
                .face(*k)
                .ok()
                .and_then(|q| q.plane_frame_local().ok().flatten())
                .is_some_and(|f| (f.z_dir - Vector3::Y).length() <= ROUNDING)
        })
        .map(|(k, _)| k)
        .expect("+Y front face");
    let end_edge = stepped
        .face(bevel_b)
        .expect("B")
        .neighbors_by_edge()
        .expect("neighbors")
        .into_iter()
        .find(|&(_, other)| other == front_face)
        .expect("edge between B and +Y front face")
        .0;
    golf_ops::chamfer(&mut stepped, &[end_edge], 1.).expect("secondary bevel A on B's end");
    let hints = Hints::build(&stepped);
    let groups = Groups::build(&stepped, &hints);
    let found = Machined::build_without_occlusion(&stepped, &hints, &groups);
    let [kept] = &found.chamfers[..] else {
        panic!(
            "only primary bevel B should be reported, not secondary bevel A: {:?}",
            found.chamfers
        );
    };
    assert_eq!(kept.faces.len(), 1);
    assert!((kept.width - 4. * SQRT_2).abs() <= ROUNDING, "{kept:?}");
    let kept_normal = stepped
        .face(kept.faces[0].face)
        .expect("kept face")
        .plane_frame_local()
        .expect("frame")
        .expect("plane")
        .z_dir;
    assert!((kept_normal - expected_bevel_normal).length() <= ROUNDING);
}

#[test]
fn concentric_circle_chamfer_rims_report_one_chamfer() {
    // 90-degree revolved V-ridge truncated by a horizontal flat top of width 1.0 between two
    // 45-degree coaxial cones (rims are concentric arcs of radii 9.5 and 10.5).
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(&[
        Point2::new(6., 0.),
        Point2::new(14., 0.),
        Point2::new(10.5, 3.5),
        Point2::new(9.5, 3.5),
    ]);
    let upright =
        isometry_from_axes(Vector3::ZERO, -Vector3::Y, Vector3::X).expect("upright frame");
    let up = SketchAxis {
        origin: Point2::ZERO,
        direction: Vector2::Y,
    };
    let part = golf_ops::revolve(&region(&sketch), &upright, up, FRAC_PI_2)
        .expect("revolved ridge")
        .0;
    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let found = Machined::build_without_occlusion(&part, &hints, &groups);
    let [chamfer] = &found.chamfers[..] else {
        panic!("one concentric-circle chamfer: {:?}", found.chamfers);
    };
    assert_eq!(chamfer.faces.len(), 1);
    assert!((chamfer.width - 1.).abs() <= ROUNDING, "{chamfer:?}");
}

#[test]
fn failing_fillet_hint_is_skipped_by_face_without_dropping_valid_fillet_chain() {
    let mut part = block(10., 10., 10.);
    let edge = part
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.x - 10.).abs() <= ROUNDING && (p.z - 10.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .expect("top edge");
    golf_ops::fillet(&mut part, &[edge], 1.5).expect("fillet");
    let mut hints = Hints::build(&part);
    let valid_face = hints.convex_fillets[0].face;
    let (mut edited, _) = part.fork().expect("fork");
    let other_edge = edited
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            p.x.abs() <= ROUNDING && (p.z - 10.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .expect("opposite top edge");
    golf_ops::fillet(&mut edited, &[other_edge], 1.5).expect("second fillet");
    let missing_face = edited
        .faces()
        .find(|(k, _)| part.face_record(*k).is_err())
        .map(|(k, _)| k)
        .expect("face absent from original part");
    let mut broken = hints.convex_fillets[0].clone();
    broken.face = missing_face;
    hints.convex_fillets.push(broken);
    let groups = Groups::build(&part, &hints);
    let found = Machined::build_without_occlusion(&part, &hints, &groups);
    let [chain] = &found.fillets[..] else {
        panic!("valid chain should survive: {:?}", found.fillets);
    };
    assert_eq!(chain.faces, vec![valid_face]);
    assert!(
        found
            .skipped
            .iter()
            .any(|skip| skip.entity == Entity::Face(missing_face)),
        "expected missing face in skipped: {:?}",
        found.skipped
    );
    assert!(
        found
            .skipped
            .iter()
            .all(|skip| skip.entity != Entity::Face(valid_face)),
        "valid face must not be blamed: {:?}",
        found.skipped
    );
}

#[test]
fn keyhole_chamber_and_coaxial_short_arc_are_excluded_consistently_while_half_cylinder_stays() {
    use core::f64::consts::PI;

    let mut plate = block(40., 40., 10.);
    cut(&mut plate, cylinder(6., 20.), (20., 20., -5.));
    cut(&mut plate, block(16., 6., 20.), (20., 17., -5.));
    cut(&mut plate, block(4., 12., 20.), (16., 20., -5.));

    let cyl_faces: Vec<FaceKey> = plate
        .faces()
        .filter_map(|(k, f)| {
            matches!(
                f.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cylinder(_)
            )
            .then_some(k)
        })
        .collect();
    assert_eq!(
        cyl_faces.len(),
        2,
        "keyhole has wide and short coaxial arcs"
    );

    let hints = Hints::build(&plate);
    let groups = Groups::build(&plate, &hints);
    let machined = Machined::build_without_occlusion(&plate, &hints, &groups);

    for &key in &cyl_faces {
        assert!(
            golf_ops::blends::fillet_face(&plate, key)
                .expect("fillet_face")
                .is_none(),
            "fillet_face must reject keyhole cylinder face {key}"
        );
        assert!(
            !hints.concave_fillets.iter().any(|f| f.face == key)
                && !hints.convex_fillets.iter().any(|f| f.face == key),
            "Hints must reject keyhole cylinder face {key}"
        );
        assert!(
            !machined.fillets.iter().any(|c| c.faces.contains(&key)),
            "Machined::fillets must reject keyhole cylinder face {key}"
        );
        for region in &groups.regions.regions {
            if region.faces.contains(&key) {
                assert!(
                    !region
                        .classes
                        .iter()
                        .any(|c| matches!(c, RegionClass::Fillet { .. })),
                    "RegionClass::Fillet must reject keyhole cylinder face {key}"
                );
            }
        }
    }

    // Half-cylinder slot end stays a fillet across all three paths.
    let mut slot_sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    slot_sketch.segment(Point2::new(0., 0.), Point2::new(10., 0.));
    slot_sketch
        .arc(Point2::new(10., 3.), Point2::new(10., 0.), PI)
        .expect("half-cylinder end");
    slot_sketch.segment(Point2::new(10., 6.), Point2::new(0., 6.));
    slot_sketch.segment(Point2::new(0., 6.), Point2::new(0., 0.));
    let region = golf_sketch::regions(&golf_sketch::wires(&slot_sketch, 1e-9).expect("wires"))
        .into_iter()
        .next()
        .expect("region");
    let (slot_end, _) =
        golf_ops::extrude(&region, &golf_spaces::Isometry3::IDENTITY, 8.).expect("extrude");
    let half_key = slot_end
        .faces()
        .find_map(|(k, f)| {
            matches!(
                f.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cylinder(_)
            )
            .then_some(k)
        })
        .expect("half cylinder face");

    let hints = Hints::build(&slot_end);
    let groups = Groups::build(&slot_end, &hints);
    let machined = Machined::build_without_occlusion(&slot_end, &hints, &groups);
    assert!(
        golf_ops::blends::fillet_face(&slot_end, half_key)
            .expect("half fillet_face")
            .is_some()
    );
    assert!(hints.convex_fillets.iter().any(|f| f.face == half_key));
    assert!(machined.fillets.iter().any(|c| c.faces.contains(&half_key)));
    let half_region = groups
        .regions
        .regions
        .iter()
        .find(|r| r.faces.contains(&half_key))
        .expect("half region");
    assert!(
        half_region
            .classes
            .iter()
            .any(|c| matches!(c, RegionClass::Fillet { .. })),
        "half cylinder stays RegionClass::Fillet"
    );
}

fn assert_blends_contract(found: &Machined) {
    let mut seen_fillets = std::collections::BTreeSet::new();
    let mut seen_chamfers = std::collections::BTreeSet::new();
    let mut seen_faces = std::collections::BTreeSet::new();
    for window in found.blends.windows(2) {
        assert!(
            window[0].faces.first() < window[1].faces.first(),
            "blends must be ordered by first face: {:?}",
            found.blends
        );
    }
    for blend in &found.blends {
        assert!(!blend.fillets.is_empty() || !blend.chamfers.is_empty());
        assert!(blend.others.windows(2).all(|w| w[0] < w[1]));
        assert!(blend.faces.windows(2).all(|w| w[0] < w[1]));
        for &i in &blend.fillets {
            assert!(seen_fillets.insert(i), "duplicate fillet chain {i}");
        }
        for &j in &blend.chamfers {
            assert!(seen_chamfers.insert(j), "duplicate chamfer {j}");
        }
        for &face in &blend.faces {
            assert!(
                seen_faces.insert(face),
                "face {face:?} appears in more than one blend group: {:?}",
                found.blends
            );
        }
    }
    assert_eq!(seen_fillets.len(), found.fillets.len());
    assert_eq!(seen_chamfers.len(), found.chamfers.len());
}

fn replace_plane_with_nurbs(part: Part, target: FaceKey) -> (Part, FaceKey) {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Coedge;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::NurbsSurface;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Placed;
    use golf_core::nurbs::KnotVector;
    use golf_core::nurbs::SplineSurface;
    use golf_core::part::Operation;
    use golf_spaces::Rigid;

    let face_q = part.face(target).expect("target face");
    let rec = face_q.record();
    let old_iso = rec.surface_local().isometry;
    let same_sense = rec.same_sense();
    let knots = KnotVector::new(vec![0., 0., 80., 80.], 1, false).expect("linear knots");
    let spline_surf = SplineSurface::new(
        knots.clone(),
        knots,
        vec![
            Vector3::new(-40., -40., 0.),
            Vector3::new(-40., 40., 0.),
            Vector3::new(40., -40., 0.),
            Vector3::new(40., 40., 0.),
        ],
        None,
    )
    .expect("bilinear NURBS plane");
    let (nurbs_surf, back) = NurbsSurface::standardised(spline_surf).expect("standardised");
    let new_iso = Rigid::new(old_iso.raw() * back).expect("rigid");
    let new_surf = Surface::Nurbs(nurbs_surf);
    let placed = Placed::new(new_surf.clone(), new_iso);

    let raw_loops: Vec<Vec<_>> = rec
        .loops()
        .iter()
        .map(|l| {
            l.iter()
                .map(|c| {
                    let edge_q = part.edge(c.edge_key()).expect("edge");
                    let [p0, p1] = edge_q.vertex_positions().expect("ends");
                    let uv0 = placed.project(&p0.raw(), None).expect("uv0").0;
                    let uv1 = placed.project(&p1.raw(), None).expect("uv1").0;
                    let pc = match edge_q.record().shape(SHAPE.0, SHAPE.1).0 {
                        golf_core::geometry::CurveKind::Circle => {
                            let pm = edge_q.record().point_at_share_local(0.5);
                            let uvm = placed.project(&pm, None).expect("uvm").0;
                            let (circle, ciso) =
                                Circle::through(&uv0, &uvm, &uv1).expect("circular pcurve");
                            Arc::new(Pcurve::new(
                                Curve::Circle(circle),
                                Rigid::new(ciso).expect("rigid 2d"),
                            ))
                        }
                        _ => {
                            let (line, liso) = Line::between(&uv0, &uv1).expect("linear pcurve");
                            Arc::new(Pcurve::new(
                                Curve::Line(line),
                                Rigid::new(liso).expect("rigid 2d"),
                            ))
                        }
                    };
                    (c.edge_key(), c.reversed, Some(pc))
                })
                .collect()
        })
        .collect();

    let mut op = Operation::new(part).expect("op opens");
    {
        let mut batch = op.batch().expect("batch");
        let fref = batch.face(target).expect("fref");
        let sref = batch.add_surface(Arc::new(new_surf)).expect("sref");
        batch
            .set_face_surface(fref, sref, new_iso, same_sense)
            .expect("set surface");
        let loops = raw_loops
            .into_iter()
            .map(|l| {
                l.into_iter()
                    .map(|(ek, reversed, pcurve)| Coedge {
                        edge: batch.edge(ek).expect("edge ref"),
                        reversed,
                        pcurve,
                    })
                    .collect()
            })
            .collect();
        batch.set_face_loops(fref, loops).expect("set loops");
        batch.materialize().expect("materialize");
    }
    let (updated, changes) = op.commit().expect("commit");
    assert!(
        updated.validate().is_empty(),
        "NURBS-replaced part validates: {:?}",
        updated.validate()
    );
    let new_key = changes.face(target).expect("rev").expect("kept");
    (updated, new_key)
}

#[test]
fn blend_group_lone_fillet() {
    let mut lone = block(20., 20., 10.);
    let one_edge = lone
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.x - 20.).abs() <= ROUNDING && (p.z - 10.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .expect("one top edge");
    golf_ops::fillet(&mut lone, &[one_edge], 1.5).expect("lone fillet");
    let hints = Hints::build(&lone);
    let groups = Groups::build(&lone, &hints);
    let found = Machined::build_without_occlusion(&lone, &hints, &groups);
    assert_blends_contract(&found);
    assert_eq!(found.blends.len(), 1);
    assert_eq!(found.blends[0].fillets, vec![0]);
    assert!(found.blends[0].chamfers.is_empty());
    assert!(found.blends[0].others.is_empty());
    assert_eq!(found.blends[0].faces.len(), 1);
}

#[test]
fn blend_group_box_corner_sphere() {
    let mut corner = block(20., 20., 10.);
    let corner_edges: Vec<_> = corner
        .edges()
        .filter(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            ((p.x - 20.).abs() <= ROUNDING && (p.z - 10.).abs() <= ROUNDING)
                || ((p.y - 20.).abs() <= ROUNDING && (p.z - 10.).abs() <= ROUNDING)
                || ((p.x - 20.).abs() <= ROUNDING && (p.y - 20.).abs() <= ROUNDING)
        })
        .map(|(k, _)| k)
        .collect();
    assert_eq!(corner_edges.len(), 3);
    golf_ops::fillet(&mut corner, &corner_edges, 1.5).expect("corner fillet");
    let hints = Hints::build(&corner);
    let groups = Groups::build(&corner, &hints);
    let found = Machined::build_without_occlusion(&corner, &hints, &groups);
    assert_blends_contract(&found);
    assert_eq!(found.blends.len(), 1);
    assert_eq!(found.blends[0].faces.len(), 4);
    assert!(found.blends[0].others.is_empty());
}

#[test]
fn blend_group_pocket_floor_and_corners() {
    let mut pocket = block(30., 30., 15.);
    cut(&mut pocket, block(16., 16., 10.), (7., 7., 6.));
    let vert_edges: Vec<_> = pocket
        .edges()
        .filter(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            p.x > 6. && p.x < 24. && p.y > 6. && p.y < 24. && p.z > 6.5 && p.z < 14.5
        })
        .map(|(k, _)| k)
        .collect();
    assert_eq!(vert_edges.len(), 4);
    golf_ops::fillet(&mut pocket, &vert_edges, 2.0).expect("pocket corners");
    let floor_edges: Vec<_> = pocket
        .edges()
        .filter(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            p.x > 6. && p.x < 24. && p.y > 6. && p.y < 24. && (p.z - 6.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .collect();
    assert_eq!(floor_edges.len(), 8);
    golf_ops::fillet(&mut pocket, &floor_edges, 0.5).expect("pocket floor fillet");
    let hints = Hints::build(&pocket);
    let groups = Groups::build(&pocket, &hints);
    let found = Machined::build_without_occlusion(&pocket, &hints, &groups);
    assert_blends_contract(&found);
    assert_eq!(
        found.blends.len(),
        1,
        "pocket fillets and tori form one group"
    );
    assert_eq!(found.blends[0].faces.len(), 12);
}

#[test]
fn blend_group_fillet_ending_on_chamfer_corner_cone() {
    let mut fil_cham = block(20., 20., 15.);
    let v_edge = fil_cham
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.x - 20.).abs() <= ROUNDING && (p.y - 20.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .expect("vertical edge");
    golf_ops::fillet(&mut fil_cham, &[v_edge], 2.0).expect("vertical fillet");
    let top_edges: Vec<_> = fil_cham
        .edges()
        .filter(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.z - 15.).abs() <= ROUNDING && (p.x > 17.5 || p.y > 17.5) && p.x > 5. && p.y > 5.
        })
        .map(|(k, _)| k)
        .collect();
    assert_eq!(top_edges.len(), 3);
    golf_ops::chamfer(&mut fil_cham, &top_edges, 1.0).expect("top chamfer");
    let fil_cham_cone = fil_cham
        .faces()
        .find_map(|(k, f)| {
            matches!(
                f.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cone(_)
            )
            .then_some(k)
        })
        .expect("chamfer corner cone");
    let hints = Hints::build(&fil_cham);
    let groups = Groups::build(&fil_cham, &hints);
    let found = Machined::build_without_occlusion(&fil_cham, &hints, &groups);
    assert_blends_contract(&found);
    assert_eq!(
        found.blends.len(),
        1,
        "vertical fillet + top chamfers + corner cone = 1 group"
    );
    assert_eq!(found.blends[0].fillets.len(), 1);
    assert_eq!(found.blends[0].chamfers.len(), 1);
    assert!(
        found.blends[0].faces.contains(&fil_cham_cone),
        "corner cone joins the group"
    );
    assert_eq!(found.blends[0].faces.len(), 4);
}

#[test]
fn blend_group_half_cylinder_stays_standalone() {
    use core::f64::consts::PI;

    let mut slot_sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    slot_sketch.segment(Point2::new(0., 0.), Point2::new(15., 0.));
    slot_sketch
        .arc(Point2::new(15., 5.), Point2::new(15., 0.), PI)
        .expect("half cylinder");
    slot_sketch.segment(Point2::new(15., 10.), Point2::new(0., 10.));
    slot_sketch.segment(Point2::new(0., 10.), Point2::new(0., 0.));
    let slot_region = golf_sketch::regions(&golf_sketch::wires(&slot_sketch, 1e-9).expect("wires"))
        .into_iter()
        .next()
        .expect("region");
    let (mut slot_part, _) =
        golf_ops::extrude(&slot_region, &golf_spaces::Isometry3::IDENTITY, 12.).expect("extrude");
    let top_rim: Vec<_> = slot_part
        .edges()
        .filter(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.z - 12.).abs() <= ROUNDING && p.x > 1.
        })
        .map(|(k, _)| k)
        .collect();
    assert_eq!(top_rim.len(), 3);
    golf_ops::chamfer(&mut slot_part, &top_rim, 0.8).expect("top chamfer");
    let half_face = slot_part
        .faces()
        .find_map(|(k, f)| {
            matches!(
                f.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cylinder(_)
            )
            .then_some(k)
        })
        .expect("half cylinder face");
    let hints = Hints::build(&slot_part);
    let groups = Groups::build(&slot_part, &hints);
    let found = Machined::build_without_occlusion(&slot_part, &hints, &groups);
    assert_blends_contract(&found);
    let half_group = found
        .blends
        .iter()
        .find(|b| b.faces.contains(&half_face))
        .expect("half cylinder group");
    assert_eq!(
        half_group.faces,
        vec![half_face],
        "half cylinder stays its own group"
    );
    assert!(half_group.chamfers.is_empty() && half_group.others.is_empty());
}

#[test]
fn blend_group_mixed_half_cylinder_chain_stays_disjoint_from_other_blends() {
    use core::f64::consts::PI;

    // A half-cylinder end filleted along its top circular rim forms a mixed standalone chain
    // containing both the half cylinder and the smooth torus. Replacing the top face with a NURBS
    // face smooth to two other active fillet chains turns that top face into a patch of the other
    // group; the torus from the standalone chain must stay out of that group so all groups remain
    // pairwise disjoint.
    let mut tab_sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    tab_sketch.segment(Point2::new(0., 0.), Point2::new(15., 0.));
    tab_sketch
        .arc(Point2::new(15., 5.), Point2::new(15., 0.), PI)
        .expect("half cylinder");
    tab_sketch.segment(Point2::new(15., 10.), Point2::new(0., 10.));
    tab_sketch.segment(Point2::new(0., 10.), Point2::new(0., 0.));
    let tab_region = golf_sketch::regions(&golf_sketch::wires(&tab_sketch, 1e-9).expect("wires"))
        .into_iter()
        .next()
        .expect("region");
    let (mut part, _) =
        golf_ops::extrude(&tab_region, &golf_spaces::Isometry3::IDENTITY, 12.).expect("extrude");
    cut(&mut part, block(4., 4., 5.), (5., 3., 7.));

    let top_arc = part
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.z - 12.).abs() <= ROUNDING
                && e.shape(SHAPE.0, SHAPE.1).0 == golf_core::geometry::CurveKind::Circle
        })
        .map(|(k, _)| k)
        .expect("top semicircle edge");
    golf_ops::fillet(&mut part, &[top_arc], 1.5).expect("semicircle top fillet");

    let left_top = part
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            p.x.abs() <= ROUNDING && (p.z - 12.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .expect("left top edge");
    golf_ops::fillet(&mut part, &[left_top], 1.0).expect("left top fillet");

    let pocket_rim = part
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.x - 5.).abs() <= ROUNDING && (p.z - 12.).abs() <= ROUNDING && p.y > 3. && p.y < 7.
        })
        .map(|(k, _)| k)
        .expect("pocket top rim edge");
    golf_ops::fillet(&mut part, &[pocket_rim], 0.5).expect("pocket rim fillet");

    let top_plane = part
        .faces()
        .find_map(|(k, f)| {
            matches!(f.surface_local().geometry.as_ref(), Surface::Plane(_))
                .then(|| {
                    let b = part.face(k).expect("f").bounds_local().expect("b");
                    ((b.min.z - 12.).abs() <= ROUNDING && (b.max.z - 12.).abs() <= ROUNDING)
                        .then_some(k)
                })
                .flatten()
        })
        .expect("z = 12 top plane");
    let (part, top_nurbs) = replace_plane_with_nurbs(part, top_plane);

    let torus_face = part
        .faces()
        .find_map(|(k, f)| {
            matches!(f.surface_local().geometry.as_ref(), Surface::Torus(_)).then_some(k)
        })
        .expect("top torus face");
    let half_cyl_face = part
        .faces()
        .find_map(|(k, f)| match f.surface_local().geometry.as_ref() {
            Surface::Cylinder(c) if (c.radius() - 5.).abs() < 0.01 => Some(k),
            _ => None,
        })
        .expect("half cylinder face");

    let hints = Hints::build(&part);
    let groups = Groups::build(&part, &hints);
    let found = Machined::build_without_occlusion(&part, &hints, &groups);
    assert_blends_contract(&found);

    let mixed_chain = found
        .fillets
        .iter()
        .find(|c| c.faces.contains(&half_cyl_face))
        .expect("mixed half-cylinder fillet chain");
    assert!(
        mixed_chain.faces.contains(&torus_face),
        "test setup must put both the half cylinder and its smooth torus in one fillet chain: {mixed_chain:?}"
    );

    let standalone_group = found
        .blends
        .iter()
        .find(|b| b.faces.contains(&half_cyl_face))
        .expect("standalone half-cylinder group");
    assert!(standalone_group.faces.contains(&torus_face));
    assert!(standalone_group.others.is_empty());

    assert!(
        hints.joins.values().any(|j| {
            j.dihedral.is_smooth()
                && j.faces == [top_nurbs.min(torus_face), top_nurbs.max(torus_face)]
        }),
        "torus from the standalone chain must meet the other blend's NURBS face smoothly"
    );

    let nurbs_group = found
        .blends
        .iter()
        .find(|b| b.faces.contains(&top_nurbs))
        .expect("blend group containing the NURBS face uniting the two active fillet chains");
    assert_eq!(nurbs_group.fillets.len(), 2);
    assert!(
        !nurbs_group.faces.contains(&torus_face) && !nurbs_group.faces.contains(&half_cyl_face),
        "standalone half-cylinder chain faces must not leak into adjacent blend group: {nurbs_group:?}"
    );
}

#[test]
fn blend_group_excludes_tangent_boss_and_sharp_bore_cylinders() {
    let mut boss_part = block(30., 30., 8.);
    let mut boss = cylinder(4., 10.);
    boss.edit(|op| {
        op.move_by(&golf_spaces::Isometry3::from_translation(Vector3::new(
            15., 15., 8.,
        )))
    })
    .expect("move boss");
    golf_ops::boolean(&mut boss_part, &boss, BooleanOp::Fuse).expect("fuse boss");
    let boss_rim = boss_part
        .edges()
        .find(|(_, e)| {
            (e.point_at_share_local(0.5).z - 8.).abs() <= ROUNDING
                && e.shape(SHAPE.0, SHAPE.1).0 == golf_core::geometry::CurveKind::Circle
        })
        .map(|(k, _)| k)
        .expect("boss base rim");
    golf_ops::fillet(&mut boss_part, &[boss_rim], 1.0).expect("boss base fillet");
    let boss_cyl = boss_part
        .faces()
        .find_map(|(k, f)| {
            matches!(
                f.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cylinder(_)
            )
            .then_some(k)
        })
        .expect("boss cylinder");
    let hints = Hints::build(&boss_part);
    let groups = Groups::build(&boss_part, &hints);
    let found = Machined::build_without_occlusion(&boss_part, &hints, &groups);
    assert_blends_contract(&found);
    assert!(
        found.blends.iter().all(|b| !b.faces.contains(&boss_cyl)),
        "tangent boss cylinder must stay out of blend groups"
    );

    let mut bore_part = block(20., 20., 10.);
    // Centered inside the x = 20 wall so the cut cylinder sweeps more than 180° (a bore, not a
    // half-cylinder fillet).
    cut(&mut bore_part, cylinder(3., 20.), (18.5, 10., -5.));
    let sharp_edge = bore_part
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.x - 20.).abs() <= ROUNDING && (p.z - 10.).abs() <= ROUNDING && p.y < 7.
        })
        .map(|(k, _)| k)
        .expect("edge running into bore");
    golf_ops::fillet(&mut bore_part, &[sharp_edge], 1.0).expect("fillet into bore");
    let bore_cyl = bore_part
        .faces()
        .find_map(|(k, f)| match f.surface_local().geometry.as_ref() {
            golf_core::geometry::Surface::Cylinder(c) if (c.radius() - 3.).abs() < 0.01 => Some(k),
            _ => None,
        })
        .expect("bore cylinder");
    let hints = Hints::build(&bore_part);
    let groups = Groups::build(&bore_part, &hints);
    let found = Machined::build_without_occlusion(&bore_part, &hints, &groups);
    assert_blends_contract(&found);
    assert!(
        found.blends.iter().all(|b| !b.faces.contains(&bore_cyl)),
        "bore cylinder met at sharp edge must stay out of blend groups"
    );
}

#[test]
fn blend_group_two_fillets_bridged_by_smooth_middle_cone() {
    let mut mid_cone = block(40., 40., 5.);
    // Centered inside the y = 0 face so the chamber sweeps > 180° (a bore, not a fillet).
    cut(&mut mid_cone, cylinder(6., 12.), (20., 3., -3.));
    let front_verts: Vec<_> = mid_cone
        .edges()
        .filter(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            p.y.abs() <= 0.1 && p.z > 1. && p.z < 4. && (p.x - 20.).abs() < 7.
        })
        .map(|(k, _)| k)
        .collect();
    assert_eq!(front_verts.len(), 2);
    golf_ops::fillet(&mut mid_cone, &front_verts, 2.0).expect("two corner fillets");
    let top_chain: Vec<_> = mid_cone
        .edges()
        .filter(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.z - 5.).abs() <= ROUNDING
                && (e.shape(SHAPE.0, SHAPE.1).0 == golf_core::geometry::CurveKind::Circle
                    || p.y.abs() <= ROUNDING)
        })
        .map(|(k, _)| k)
        .collect();
    assert_eq!(
        top_chain.len(),
        5,
        "two front straights + two fillet arcs + chamber arc"
    );
    // Chamfer distance 1.5 on a height-5 block leaves a wall shorter than 2 * slant width,
    // so the planar bevels and open 3-cone band are not recognised as chamfers; the outer two
    // cones join as fillet ends and the middle cone joins smoothly as a patch.
    golf_ops::chamfer(&mut mid_cone, &top_chain, 1.5).expect("three smooth cones");
    let hints = Hints::build(&mid_cone);
    let groups = Groups::build(&mid_cone, &hints);
    let found = Machined::build_without_occlusion(&mid_cone, &hints, &groups);
    assert_blends_contract(&found);
    assert!(
        found.chamfers.is_empty(),
        "open cone band beside wide bevels is not a recognised chamfer: {:?}",
        found.chamfers
    );
    let [cone_group] = &found.blends[..] else {
        panic!(
            "expected one group with two fillets and three cones: {:?}",
            found.blends
        );
    };
    assert_eq!(cone_group.fillets.len(), 2);
    assert_eq!(
        cone_group.others.len(),
        3,
        "all three cones join: {cone_group:?}"
    );
    assert_eq!(cone_group.faces.len(), 5);
}

#[test]
fn blend_group_excludes_countersink_cone() {
    let mut csink = block(30., 30., 14.);
    cut(&mut csink, cylinder(2., 16.), (15., 15., -1.));
    let mut sink_cone = golf_ops::cone(2., 6., 8.).expect("sink cone").0;
    sink_cone
        .edit(|op| {
            op.move_by(&golf_spaces::Isometry3::from_translation(Vector3::new(
                15., 15., 6.,
            )))
        })
        .expect("move sink cone");
    golf_ops::boolean(&mut csink, &sink_cone, BooleanOp::Cut).expect("cut countersink cone");
    cut(&mut csink, block(20., 6., 20.), (15., 12., -2.));
    let slot_edge = csink
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            p.x > 21. && (p.y - 12.).abs() <= ROUNDING && (p.z - 14.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .expect("slot top edge into cone");
    golf_ops::fillet(&mut csink, &[slot_edge], 1.0).expect("fillet into cone");
    let csink_cone = csink
        .faces()
        .find_map(|(k, f)| {
            matches!(
                f.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cone(_)
            )
            .then_some(k)
        })
        .expect("countersink cone face");
    let hints = Hints::build(&csink);
    let groups = Groups::build(&csink, &hints);
    let found = Machined::build_without_occlusion(&csink, &hints, &groups);
    assert_blends_contract(&found);
    let fillet_face = found
        .fillets
        .iter()
        .flat_map(|ch| ch.faces.iter().copied())
        .next()
        .expect("slot fillet");
    assert!(
        hints
            .joins
            .values()
            .any(|j| j.faces == [fillet_face.min(csink_cone), fillet_face.max(csink_cone)]),
        "fillet must directly touch the countersink cone"
    );
    assert!(
        found.blends.iter().all(|b| !b.faces.contains(&csink_cone)),
        "countersink cone met by a fillet must stay out of blend groups"
    );
}

#[test]
fn blend_group_fillet_end_cone_with_unrecognised_wide_bevel() {
    let mut wide_bevel = block(20., 20., 5.);
    let v_edge = wide_bevel
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.x - 20.).abs() <= ROUNDING && (p.y - 20.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .expect("vertical edge");
    golf_ops::fillet(&mut wide_bevel, &[v_edge], 2.0).expect("vertical fillet");
    let top_two: Vec<_> = wide_bevel
        .edges()
        .filter(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.z - 5.).abs() <= ROUNDING && (p.x > 17.5 || p.y > 17.5) && p.x > 5. && p.y > 5.
        })
        .map(|(k, _)| k)
        .collect();
    assert_eq!(top_two.len(), 3, "two straight top edges and corner arc");
    // Chamfer distance 1.5 on a height-5 block leaves a wall shorter than 2 * slant width,
    // so the planar bevels are not recognised as chamfers, while the cone stays a fillet end.
    golf_ops::chamfer(&mut wide_bevel, &top_two, 1.5).expect("wide bevel");
    let bevel_cone = wide_bevel
        .faces()
        .find_map(|(k, f)| {
            matches!(
                f.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Cone(_)
            )
            .then_some(k)
        })
        .expect("bevel cone");
    let hints = Hints::build(&wide_bevel);
    let groups = Groups::build(&wide_bevel, &hints);
    let found = Machined::build_without_occlusion(&wide_bevel, &hints, &groups);
    assert_blends_contract(&found);
    assert!(
        found.chamfers.is_empty(),
        "wide planar bevels must remain unrecognised: {:?}",
        found.chamfers
    );
    let [bevel_group] = &found.blends[..] else {
        panic!(
            "expected one blend group with fillet and cone: {:?}",
            found.blends
        );
    };
    assert_eq!(bevel_group.fillets, vec![0]);
    assert_eq!(bevel_group.others, vec![bevel_cone]);
    assert_eq!(bevel_group.faces.len(), 2);
}

#[test]
fn blend_group_nurbs_patch_joins_two_fillet_chains_but_not_one() {
    let base_block = block(20., 15., 12.);
    let left_vert = base_block
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            p.x.abs() <= ROUNDING && (p.y - 15.).abs() <= ROUNDING && (p.z - 6.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .expect("left vertical edge");
    let right_vert = base_block
        .edges()
        .find(|(_, e)| {
            let p = e.point_at_share_local(0.5);
            (p.x - 20.).abs() <= ROUNDING
                && (p.y - 15.).abs() <= ROUNDING
                && (p.z - 6.).abs() <= ROUNDING
        })
        .map(|(k, _)| k)
        .expect("right vertical edge");
    let find_back_wall = |p: &Part| -> FaceKey {
        p.faces()
            .find_map(|(k, f)| {
                matches!(f.surface_local().geometry.as_ref(), Surface::Plane(_))
                    .then(|| {
                        let b = p.face(k).expect("f").bounds_local().expect("b");
                        ((b.min.y - 15.).abs() <= ROUNDING && (b.max.y - 15.).abs() <= ROUNDING)
                            .then_some(k)
                    })
                    .flatten()
            })
            .expect("y = 15 planar wall")
    };

    // One fillet only: the NURBS face is smooth to a single fillet chain and must stay out.
    let (mut one_fillet, _) = base_block.fork().expect("fork");
    golf_ops::fillet(&mut one_fillet, &[left_vert], 1.5).expect("left fillet");
    let back_one = find_back_wall(&one_fillet);
    let (one_fillet, nurbs_one) = replace_plane_with_nurbs(one_fillet, back_one);
    let hints = Hints::build(&one_fillet);
    let groups = Groups::build(&one_fillet, &hints);
    let found = Machined::build_without_occlusion(&one_fillet, &hints, &groups);
    assert_blends_contract(&found);
    assert_eq!(found.fillets.len(), 1);
    assert!(
        found.blends.iter().all(|b| !b.faces.contains(&nurbs_one)),
        "NURBS face smooth to only one fillet chain must stay out"
    );

    // Two distinct fillets: the NURBS face meets two different fillet chains smoothly and joins
    // as a patch uniting both chains into one group.
    let (mut two_fillets, _) = base_block.fork().expect("fork");
    golf_ops::fillet(&mut two_fillets, &[left_vert, right_vert], 1.5).expect("two fillets");
    let back_two = find_back_wall(&two_fillets);
    let (two_fillets, nurbs_two) = replace_plane_with_nurbs(two_fillets, back_two);
    let hints = Hints::build(&two_fillets);
    let groups = Groups::build(&two_fillets, &hints);
    let found = Machined::build_without_occlusion(&two_fillets, &hints, &groups);
    assert_blends_contract(&found);
    assert_eq!(found.fillets.len(), 2);
    let [joined] = &found.blends[..] else {
        panic!(
            "expected two fillet chains and bridging NURBS face to form one group: {:?}",
            found.blends
        );
    };
    assert_eq!(joined.fillets, vec![0, 1]);
    assert_eq!(joined.others, vec![nurbs_two]);
    assert_eq!(joined.faces.len(), 3);
}
