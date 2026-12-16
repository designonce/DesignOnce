/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Machined features.

use golf_features as source;
use golf_modelling_api::Axis;
use golf_modelling_api::EntityId;
use golf_modelling_api::EntityKind;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::FeatureStage;
use golf_modelling_api::FeatureStatus;
use golf_modelling_api::Hand;
use golf_modelling_api::HoleSectionKind;
use golf_modelling_api::Location;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Sketch;
use golf_modelling_api::ThreadSide;
use golf_spaces::MeshTolerance;
use golf_visibility::MeshedBody;

fn ids(keys: impl IntoIterator<Item = impl Into<EntityId>>) -> Vec<EntityId> {
    keys.into_iter().map(Into::into).collect()
}

fn entity_id(entity: golf_core::geometry::Entity) -> EntityId {
    use golf_core::geometry::Entity;
    match entity {
        Entity::Face(key) => key.into(),
        Entity::Edge(key) => key.into(),
        Entity::Vertex(key) => key.into(),
        Entity::Shell(key) => key.into(),
        Entity::Body(key) => key.into(),
        Entity::Sheet(_)
        | Entity::Wireframe(_)
        | Entity::Curve(_)
        | Entity::Surface(_)
        | Entity::Mark(..)
        | Entity::Profile(_)
        | Entity::Thread(_)
        | Entity::FaceNote(_) => {
            panic!("features diagnose the topology of bodies")
        }
    }
}

fn assert_matches(part: &Part, chord: f64, angle: f64) {
    let inner = part.part();
    let hints = source::Hints::build(inner);
    let groups = source::Groups::build(inner, &hints);
    let mesh = MeshedBody::new(inner, &MeshTolerance::new(chord, angle.to_radians()))
        .expect("fixture must mesh for independent analysis");
    let approaches = source::Approaches::build(inner, &mesh);
    let expected = source::Machined::build(inner, &hints, &groups, &approaches);
    let actual = part
        .features(chord, angle)
        .expect("fixture analysis must succeed");
    let mut all_ids = Vec::new();
    assert_eq!(actual.thin_walls.len(), expected.thin_walls.len());
    actual
        .thin_walls
        .iter()
        .zip(&expected.thin_walls)
        .for_each(|(a, e)| {
            assert_eq!(a.faces, e.faces.map(EntityId::from));
            assert_eq!(a.thickness, e.thickness);
            assert_eq!(a.points, e.points);
            all_ids.extend(&a.faces);
        });
    assert_eq!(actual.holes.len(), expected.holes.len());
    actual.holes.iter().zip(&expected.holes).for_each(|(a, e)| {
        assert_eq!(a.axis, e.axis);
        assert_eq!(a.kind, e.kind);
        assert_eq!(a.diameter, e.diameter);
        assert_eq!(a.depth, e.depth);
        assert_eq!(a.entry_occluded, e.entry_occluded);
        assert_eq!(a.exit_occluded, e.exit_occluded);
        assert_eq!(
            a.thread.as_ref(),
            e.thread.and_then(|i| actual.threads.get(i))
        );
        assert_eq!(a.faces, ids(e.faces()));
        all_ids.extend(&a.faces);
        assert_eq!(a.sections.len(), e.sections.len());
        a.sections.iter().zip(&e.sections).for_each(|(a, e)| {
            use source::HoleSection as S;
            assert_eq!(a.faces, ids(e.faces()));
            all_ids.extend(&a.faces);
            let (kind, diameter, min, max, depth, tip, half, fillet, base) = match e {
                S::Cylinder { diameter, .. } => (
                    HoleSectionKind::Cylinder,
                    Some(*diameter),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                ),
                S::ConeTip { tip_angle, .. } => (
                    HoleSectionKind::ConeTip,
                    None,
                    None,
                    None,
                    None,
                    Some(*tip_angle),
                    None,
                    None,
                    None,
                ),
                S::Countersink {
                    half_angle,
                    min_diameter,
                    max_diameter,
                    ..
                } => (
                    HoleSectionKind::Countersink,
                    None,
                    Some(*min_diameter),
                    Some(*max_diameter),
                    None,
                    None,
                    Some(*half_angle),
                    None,
                    None,
                ),
                S::FlatBase {
                    diameter, fillet, ..
                } => (
                    HoleSectionKind::FlatBase,
                    Some(*diameter),
                    None,
                    None,
                    None,
                    None,
                    None,
                    fillet.as_ref().map(|f| ids(f.iter().copied())),
                    None,
                ),
                S::Undercut {
                    length,
                    min_diameter,
                    max_diameter,
                    ..
                } => (
                    HoleSectionKind::Undercut,
                    None,
                    Some(*min_diameter),
                    Some(*max_diameter),
                    Some(*length),
                    None,
                    None,
                    None,
                    None,
                ),
                S::Counterbore {
                    diameter,
                    fillet,
                    base,
                    ..
                } => (
                    HoleSectionKind::Counterbore,
                    Some(*diameter),
                    None,
                    None,
                    None,
                    None,
                    None,
                    fillet.as_ref().map(|f| ids(f.iter().copied())),
                    Some(ids(base.iter().copied())),
                ),
                S::Other { .. } => (
                    HoleSectionKind::Other,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                ),
            };
            assert_eq!(
                (
                    a.kind,
                    a.diameter,
                    a.min_diameter,
                    a.max_diameter,
                    a.depth,
                    a.tip_angle_radians,
                    a.half_angle_radians,
                    a.fillet.clone(),
                    a.base.clone()
                ),
                (kind, diameter, min, max, depth, tip, half, fillet, base)
            );
            all_ids.extend(a.fillet.iter().flatten());
            all_ids.extend(a.base.iter().flatten());
        });
    });
    assert_eq!(actual.threads.len(), expected.threads.len());
    actual
        .threads
        .iter()
        .zip(&expected.threads)
        .for_each(|(a, e)| {
            assert_eq!(a.kind, e.kind);
            assert_eq!(a.axis, e.axis);
            assert_eq!(a.major_diameter, e.major_diameter);
            assert_eq!(a.minor_diameter, e.minor_diameter);
            assert_eq!(a.major_faces, ids(e.major_faces.iter().copied()));
            assert_eq!(a.minor_faces, ids(e.minor_faces.iter().copied()));
            assert_eq!(a.flanks, ids(e.flanks.iter().copied()));
            assert_eq!(
                (a.side, a.hand, a.pitch, a.starts, a.taper, a.length),
                (e.side, e.hand, e.pitch, e.starts, e.taper, e.length)
            );
            assert_eq!(a.designation, e.designation.map(|d| d.to_string()));
            assert_eq!(a.faces, ids(e.faces()));
            all_ids.extend(&a.faces);
        });
    assert_eq!(actual.pockets.len(), expected.pockets.len());
    actual
        .pockets
        .iter()
        .zip(&expected.pockets)
        .for_each(|(a, e)| {
            assert_eq!(a.region, e.region);
            assert_eq!(a.floors, ids(e.floors.iter().copied()));
            assert_eq!(a.up, e.up);
            assert_eq!(
                a.faces,
                ids(groups.regions.regions[e.region].faces.iter().copied())
            );
            all_ids.extend(&a.faces);
            all_ids.extend(&a.floors);
        });
    assert_eq!(actual.occluded.len(), expected.occluded.len());
    actual
        .occluded
        .iter()
        .zip(&expected.occluded)
        .for_each(|(a, e)| {
            assert_eq!(a.faces, ids(e.iter().copied()));
            all_ids.extend(&a.faces);
        });
    assert_eq!(actual.sharp_corners.len(), expected.sharp_corners.len());
    actual
        .sharp_corners
        .iter()
        .zip(&expected.sharp_corners)
        .for_each(|(a, e)| {
            assert_eq!(a.faces, ids(e.faces.iter().copied()));
            assert_eq!(a.edges, ids(e.edges.iter().copied()));
            assert_eq!(a.vertices, ids(e.vertices.iter().copied()));
            all_ids.extend(&a.faces);
            all_ids.extend(&a.edges);
            all_ids.extend(&a.vertices);
        });
    assert_eq!(actual.skipped.len(), expected.skipped.len());
    actual
        .skipped
        .iter()
        .zip(&expected.skipped)
        .for_each(|(a, e)| {
            assert_eq!(a.debug_record_key, entity_id(e.entity));
            assert_eq!(a.message, e.error.to_string());
            all_ids.push(a.debug_record_key);
        });
    let preparation = [
        (FeatureStage::Hints, &hints.skipped),
        (FeatureStage::Groups, &groups.skipped),
        (FeatureStage::Approaches, &approaches.skipped),
    ]
    .into_iter()
    .flat_map(|(stage, skipped)| {
        skipped
            .iter()
            .map(move |s| (stage, entity_id(s.entity), s.error.to_string()))
    })
    .collect::<Vec<_>>();
    assert_eq!(
        actual
            .preparation_skipped
            .iter()
            .map(|s| (s.stage, s.debug_record_key, s.message.clone()))
            .collect::<Vec<_>>(),
        preparation
    );
    all_ids.extend(
        actual
            .preparation_skipped
            .iter()
            .map(|s| s.debug_record_key),
    );
    all_ids.iter().for_each(|id| match id.kind {
        EntityKind::Face => assert_eq!(
            part.face(id)
                .expect("feature face must belong to original part")
                .id(),
            *id
        ),
        EntityKind::Edge => assert_eq!(
            part.edge(id)
                .expect("feature edge must belong to original part")
                .id(),
            *id
        ),
        EntityKind::Vertex => assert_eq!(
            part.vertex(id)
                .expect("feature vertex must belong to original part")
                .id(),
            *id
        ),
        EntityKind::Body
        | EntityKind::Shell
        | EntityKind::Curve
        | EntityKind::Surface
        | EntityKind::Sheet
        | EntityKind::Wireframe
        | EntityKind::Mark
        | EntityKind::Sketch
        | EntityKind::Chain
        | EntityKind::Thread
        | EntityKind::FaceNote => {
            panic!("unexpected feature entity {id:?}")
        }
    });
}

#[test]
fn features_match_machined_on_the_same_part() {
    let block = || Part::cuboid(10., 10., 10., None).expect("fixture block");
    let top = Location::translation(0., 0., 5.).expect("finite location");
    let parts = [
        Part::cuboid(10., 10., 1., None).expect("thin plate"),
        {
            let mut part = block();
            part.hole(&[top], 1., None).expect("through hole");
            part
        },
        {
            let mut part = block();
            part.hole(&[top], 1., Some(3.)).expect("blind hole");
            part
        },
        {
            let mut part = block();
            part.counter_bore_hole(&[top], 1., 2., 1., None)
                .expect("counterbore");
            part
        },
        {
            let mut part = block();
            part.counter_sink_hole(&[top], 1., 2., None, 90.)
                .expect("countersink");
            part
        },
        {
            let mut part = block();
            part.cut(&{
                let mut part = Part::cuboid(4., 4., 4., None).expect("pocket tool");
                part.move_by(&Location::translation(0., 0., 4.).expect("finite location"))
                    .expect("the pocket tool moves");
                part
            })
            .expect("rectangular pocket");
            part
        },
    ];
    parts.iter().for_each(|part| assert_matches(part, 0.1, 15.));
}

#[test]
fn featureless_box_returns_empty_results() {
    let part = Part::cuboid(10., 10., 10., None).expect("fixture cube");
    let before = (
        part.faces().ids(),
        part.edges().ids(),
        part.vertices().ids(),
    );
    let found = part.features(0.1, 15.).expect("cube analysis");
    assert_eq!(found.status, FeatureStatus::Complete);
    assert_eq!(found.occlusion_status, FeatureStatus::Complete);
    assert!(found.thin_walls.is_empty());
    assert!(found.holes.is_empty());
    assert!(found.threads.is_empty());
    assert!(found.pockets.is_empty());
    assert!(found.occluded.is_empty());
    assert!(found.sharp_corners.is_empty());
    assert!(found.skipped.is_empty());
    assert!(found.preparation_skipped.is_empty());
    assert_eq!(
        (part.num_faces(), part.num_edges(), part.num_vertices()),
        (6, 12, 8)
    );
    assert_eq!(
        (
            part.faces().ids(),
            part.edges().ids(),
            part.vertices().ids()
        ),
        before
    );
}

#[test]
fn features_reject_invalid_meshing_arguments() {
    let part = Part::cuboid(10., 10., 10., None).expect("fixture cube");
    [0., -0.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY]
        .into_iter()
        .for_each(|invalid| {
            [(invalid, 15.), (0.1, invalid)]
                .into_iter()
                .for_each(|(chord, angle)| {
                    let error = part
                        .features(chord, angle)
                        .expect_err("invalid meshing setting must fail");
                    assert_eq!(error.kind, ErrorKind::InvalidArgument);
                    assert_eq!(error.operation, "features");
                });
        });
    assert_matches(&part, 0.2, 20.);
}

#[test]
fn recognition_uses_the_current_product_and_preserves_source_face_keys()
-> golf_modelling_api::Result<()> {
    let cube = Part::cuboid(10., 10., 10., None)?;
    let at = Location::translation(0., 0., 12.)?;
    let plate = Part::cuboid(10., 10., 1., Some(&at))?;
    let mut part = Part::union(&[&cube, &plate])?;
    let [cube, plate]: [_; 2] = part.bodies().try_into().expect("two bodies");

    part.set_product(&[cube], &[], &[])?;
    let cube = part.features(0.1, 15.)?;
    assert_eq!(cube.status, FeatureStatus::Complete);
    assert!(cube.thin_walls.is_empty());
    assert!(cube.occluded.is_empty());

    part.set_product(&[plate], &[], &[])?;
    let plate_result = part.features(0.1, 15.)?;
    let [wall] = &plate_result.thin_walls[..] else {
        panic!("one wall between the plate's large faces");
    };
    assert!((wall.thickness - 1.).abs() <= golf_spaces::rounding::of(12.));
    let plate_faces = part.product_part()?.faces().ids();
    for face in &wall.faces {
        assert_eq!(part.face(face)?.id(), *face);
        assert!(plate_faces.contains(face));
    }

    part.set_product(&[], &[], &[])?;
    let empty = part.features(0.1, 15.)?;
    assert_eq!(part.num_faces(), 12);
    assert_eq!(empty, cube);
    let disabled = part.features_with_occlusion(0.1, 15., false)?;
    assert_eq!(disabled.status, FeatureStatus::Complete);
    assert_eq!(disabled.occlusion_status, FeatureStatus::Disabled);
    Ok(())
}

#[test]
fn retained_tools_do_not_block_the_product_hole_rays() -> golf_modelling_api::Result<()> {
    let top = Location::translation(0., 0., 5.)?;
    let mut block = Part::cuboid(10., 10., 10., None)?;
    block.counter_bore_hole(&[top], 1., 2., 1., None)?;
    let at = Location::translation(0., 0., 10.)?;
    let tool = Part::cuboid(10., 10., 1., Some(&at))?;
    let mut part = Part::union(&[&block, &tool])?;
    let [product, _]: [_; 2] = part.bodies().try_into().expect("two bodies");
    let full = part.features_with_occlusion(0.1, 15., false)?;
    assert_eq!(full.holes.len(), 1);
    assert_eq!(
        (full.holes[0].entry_occluded, full.holes[0].exit_occluded),
        (Some(false), Some(true))
    );

    part.set_product(&[product], &[], &[])?;
    let selected = part.features_with_occlusion(0.1, 15., false)?;
    assert_eq!(selected.holes.len(), 1);
    assert_eq!(selected.holes[0].entry_occluded, Some(false));
    assert_eq!(selected.holes[0].exit_occluded, Some(false));
    assert_eq!(selected.holes[0].diameter, full.holes[0].diameter);
    Ok(())
}

/// The basic ISO 68-1 ridge of `spec` on the plane XZ, for a sweep about the z axis: 60° flanks,
/// P/8 wide at the major diameter, reaching 0.1 further in than the minor diameter, centred at
/// height `centre`. It is also the groove of the inside thread.
fn iso_ridge(spec: &golf_threads::Spec, centre: f64) -> golf_modelling_api::Result<Sketch> {
    let basic = spec.diameters(ThreadSide::External);
    let (outer, inner) = (basic.major / 2., basic.minor / 2. - 0.1);
    let crest = spec.pitch() / 16.;
    let root = crest + (outer - inner) * golf_spaces::real::tan(30_f64.to_radians());
    Sketch::polygon(&[
        Point2::new(inner, centre - root),
        Point2::new(outer, centre - crest),
        Point2::new(outer, centre + crest),
        Point2::new(inner, centre + root),
    ])?
    .placed_on(&Plane::XZ)
}

#[test]
fn a_thread_swept_about_its_axis_is_found_and_named() -> golf_modelling_api::Result<()> {
    let spec = golf_threads::Spec::named("M6").expect("M6 is listed");
    let basic = spec.diameters(ThreadSide::External);
    // Three turns of the ridge on a rod of the minor diameter.
    let mut rod = Part::cylinder(
        basic.minor / 2.,
        5.,
        Some(&Location::translation(0., 0., 2.5)?),
    )?;
    rod.fuse(&iso_ridge(&spec, 1.)?.sweep_helical(&Axis::Z, 1., 3.)?)?;
    // The same profile cut as a groove into a hole of the minor diameter.
    let mut nut = Part::cuboid(12., 12., 6., None)?;
    nut.hole(
        &[Location::translation(0., 0., 3.)?],
        basic.minor / 2.,
        None,
    )?;
    nut.cut(&iso_ridge(&spec, -1.)?.sweep_helical(&Axis::Z, 1., 3.)?)?;
    for (part, side) in [(rod, ThreadSide::External), (nut, ThreadSide::Internal)] {
        let found = part.features_with_occlusion(0.1, 15., false)?;
        let [thread] = &found.threads[..] else {
            panic!("one thread: {:?}", found.threads);
        };
        assert_eq!(
            (
                thread.designation.as_deref(),
                thread.side,
                thread.hand,
                thread.starts,
                thread.pitch
            ),
            (Some("M6"), side, Some(Hand::Right), Some(1), Some(1.))
        );
        assert_eq!(
            (
                thread.major_faces.len(),
                thread.minor_faces.len(),
                thread.flanks.len()
            ),
            (1, 1, 2)
        );
    }
    Ok(())
}
