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
use golf_modelling_api::SketchCurve;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::ThreadSide;
use golf_modelling_api::Vector3;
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

fn records<T: Copy + Into<golf_modelling_api::EntityHandle>>(handles: &[T]) -> Vec<EntityId> {
    handles
        .iter()
        .map(|&h| h.into().debug_record_key())
        .collect()
}

fn assert_matches(part: &Part, chord: f64, angle: f64) {
    let inner = part.part();
    let hints = source::Hints::build(inner);
    let groups = source::Groups::build(inner, &hints);
    let mesh = MeshedBody::new(inner, &MeshTolerance::new(chord, angle.to_radians()))
        .expect("fixture must mesh for independent analysis");
    let approaches = source::Approaches::build(inner, &mesh);
    let mut expected = source::Machined::build(inner, &hints, &groups, &approaches);
    let actual = part
        .features(chord, angle)
        .expect("fixture analysis must succeed");
    expected
        .thin_walls
        .sort_by(|a, b| a.thickness.total_cmp(&b.thickness));
    expected.holes.sort_by(|a, b| {
        a.axis
            .origin()
            .to_array()
            .into_iter()
            .zip(b.axis.origin().to_array())
            .map(|(x, y)| x.total_cmp(&y))
            .find(|order| !order.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut all_ids = Vec::new();
    assert_eq!(actual.thin_walls.len(), expected.thin_walls.len());
    actual
        .thin_walls
        .iter()
        .zip(&expected.thin_walls)
        .for_each(|(a, e)| {
            assert_eq!(records(&a.faces), e.faces.map(EntityId::from));
            assert_eq!(a.thickness, e.thickness);
            assert_eq!(a.points, e.points);
            all_ids.extend(records(&a.faces));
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
        assert_eq!(records(&a.faces), ids(e.faces()));
        all_ids.extend(records(&a.faces));
        assert_eq!(a.sections.len(), e.sections.len());
        a.sections.iter().zip(&e.sections).for_each(|(a, e)| {
            use source::HoleSection as S;
            assert_eq!(records(&a.faces), ids(e.faces()));
            all_ids.extend(records(&a.faces));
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
                    a.fillet.as_deref().map(records),
                    a.base.as_deref().map(records)
                ),
                (kind, diameter, min, max, depth, tip, half, fillet, base)
            );
            all_ids.extend(a.fillet.iter().flatten().map(|f| f.debug_record_key()));
            all_ids.extend(a.base.iter().flatten().map(|f| f.debug_record_key()));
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
            assert_eq!(records(&a.major_faces), ids(e.major_faces.iter().copied()));
            assert_eq!(records(&a.minor_faces), ids(e.minor_faces.iter().copied()));
            assert_eq!(records(&a.flanks), ids(e.flanks.iter().copied()));
            assert_eq!(
                (a.side, a.hand, a.pitch, a.starts, a.taper, a.length),
                (e.side, e.hand, e.pitch, e.starts, e.taper, e.length)
            );
            assert_eq!(a.designation, e.designation.map(|d| d.to_string()));
            assert_eq!(records(&a.faces), ids(e.faces()));
            all_ids.extend(records(&a.faces));
        });
    assert_eq!(actual.pockets.len(), expected.pockets.len());
    actual
        .pockets
        .iter()
        .zip(&expected.pockets)
        .for_each(|(a, e)| {
            assert_eq!(a.region, e.region);
            assert_eq!(records(&a.floors), ids(e.floors.iter().copied()));
            assert_eq!(a.up, e.up);
            assert_eq!(
                records(&a.faces),
                ids(groups.regions.regions[e.region].faces.iter().copied())
            );
            all_ids.extend(records(&a.faces));
            all_ids.extend(records(&a.floors));
        });
    assert_eq!(actual.fillets.len(), expected.fillets.len());
    actual
        .fillets
        .iter()
        .zip(&expected.fillets)
        .for_each(|(a, e)| {
            assert_eq!(records(&a.faces), ids(e.faces.iter().copied()));
            assert_eq!(a.min_radius, e.min_radius);
            assert_eq!(a.max_radius, e.max_radius);
            assert_eq!(a.convex, e.bend == golf_modelling_api::Curvature::Convex);
            all_ids.extend(records(&a.faces));
        });
    assert_eq!(actual.chamfers.len(), expected.chamfers.len());
    actual
        .chamfers
        .iter()
        .zip(&expected.chamfers)
        .for_each(|(a, e)| {
            assert_eq!(records(&a.faces), ids(e.faces.iter().map(|face| face.face)));
            assert_eq!(a.width, e.width);
            all_ids.extend(records(&a.faces));
        });
    assert_eq!(actual.occluded.len(), expected.occluded.len());
    actual
        .occluded
        .iter()
        .zip(&expected.occluded)
        .for_each(|(a, e)| {
            assert_eq!(records(&a.faces), ids(e.iter().copied()));
            all_ids.extend(records(&a.faces));
        });
    assert_eq!(actual.sharp_corners.len(), expected.sharp_corners.len());
    actual
        .sharp_corners
        .iter()
        .zip(&expected.sharp_corners)
        .for_each(|(a, e)| {
            assert_eq!(records(&a.faces), ids(e.faces.iter().copied()));
            assert_eq!(records(&a.edges), ids(e.edges.iter().copied()));
            assert_eq!(records(&a.vertices), ids(e.vertices.iter().copied()));
            all_ids.extend(records(&a.faces));
            all_ids.extend(records(&a.edges));
            all_ids.extend(records(&a.vertices));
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
            part.debug_face_by_record_key(id)
                .expect("feature face must belong to original part")
                .debug_record_key(),
            *id
        ),
        EntityKind::Edge => assert_eq!(
            part.debug_edge_by_record_key(id)
                .expect("feature edge must belong to original part")
                .debug_record_key(),
            *id
        ),
        EntityKind::Vertex => assert_eq!(
            part.debug_vertex_by_record_key(id)
                .expect("feature vertex must belong to original part")
                .debug_record_key(),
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
        part.faces().debug_record_keys(),
        part.edges().debug_record_keys(),
        part.vertices().debug_record_keys(),
    );
    let found = part.features(0.1, 15.).expect("cube analysis");
    assert_eq!(found.status, FeatureStatus::Complete);
    assert_eq!(found.occlusion_status, FeatureStatus::Complete);
    assert!(found.thin_walls.is_empty());
    assert!(found.holes.is_empty());
    assert!(found.threads.is_empty());
    assert!(found.pockets.is_empty());
    assert!(found.fillets.is_empty());
    assert!(found.chamfers.is_empty());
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
            part.faces().debug_record_keys(),
            part.edges().debug_record_keys(),
            part.vertices().debug_record_keys()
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
    let plate_faces = part.product_part()?.faces().debug_record_keys();
    for face in &wall.faces {
        assert_eq!(face.resolve(&part)?, [*face]);
        assert!(plate_faces.contains(&face.debug_record_key()));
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

fn regular_prism(sides: usize, radius: f64, height: f64) -> golf_modelling_api::Result<Part> {
    let points = (0..sides)
        .map(|i| {
            let angle = core::f64::consts::TAU * i as f64 / sides as f64;
            Point2::new(
                radius * golf_spaces::real::cos(angle),
                radius * golf_spaces::real::sin(angle),
            )
        })
        .collect::<Vec<_>>();
    Sketch::polygon(&points)?.extrude(height)
}

/// Coordinate tolerance, in mm, for matching expected positions, radii and widths in feature tests.
const FEATURE_TOL: f64 = 1e-6;

/// Coarse midpoint filter, in mm, for selecting pocket vertical edges.
const EDGE_FILTER_TOL: f64 = 1e-3;

/// Mesh settings used by feature recognition calls in these tests.
const FEATURE_CHORD: f64 = 0.1;
const FEATURE_ANGLE: f64 = 15.;

fn top_edges(part: &Part, z: f64) -> Vec<golf_modelling_api::ModellingEdge> {
    part.edges()
        .into_iter()
        .filter(|edge| {
            let mid = edge.point_at(part, 0.5).expect("edge midpoint");
            (mid.z - z).abs() <= FEATURE_TOL
        })
        .collect()
}

fn face_signatures(part: &Part) -> golf_modelling_api::Result<Vec<(SurfaceKind, [f64; 6])>> {
    part.faces()
        .into_iter()
        .map(|face| {
            let kind = face.kind(part)?;
            let bb = face.bounding_box(part)?;
            Ok((
                kind,
                [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z],
            ))
        })
        .collect()
}

fn assert_same_shape(actual: &Part, expected: &Part) -> golf_modelling_api::Result<()> {
    assert_eq!(
        (
            actual.num_faces(),
            actual.num_edges(),
            actual.num_vertices()
        ),
        (
            expected.num_faces(),
            expected.num_edges(),
            expected.num_vertices()
        ),
        "topology counts differ"
    );
    let actual_box = actual.bounding_box()?;
    let expected_box = expected.bounding_box()?;
    assert!(
        (actual_box.min - expected_box.min).length() <= FEATURE_TOL
            && (actual_box.max - expected_box.max).length() <= FEATURE_TOL,
        "bounds differ: actual={actual_box:?}, expected={expected_box:?}"
    );
    let actual_sigs = face_signatures(actual)?;
    let mut expected_sigs = face_signatures(expected)?;
    assert_eq!(actual_sigs.len(), expected_sigs.len());
    for (ka, ba) in &actual_sigs {
        let Some(pos) = expected_sigs.iter().position(|(kb, bb)| {
            ka == kb && ba.iter().zip(bb).all(|(x, y)| (x - y).abs() <= FEATURE_TOL)
        }) else {
            panic!("no matching face for ({ka:?}, {ba:?}) in remaining {expected_sigs:?}");
        };
        expected_sigs.remove(pos);
    }
    Ok(())
}

fn rounded_pocket(
    corner_radius: f64,
    floor_radius: f64,
) -> golf_modelling_api::Result<(Part, Part)> {
    let mut sharp = Part::cuboid(30., 30., 15., None)?;
    let cutter = Part::cuboid(16., 16., 10., Some(&Location::translation(0., 0., 4.5)?))?;
    sharp.cut(&cutter)?;
    let mut part = sharp.fork()?;
    let vertical_corners = part
        .edges()
        .into_iter()
        .filter(|edge| {
            let mid = edge.point_at(&part, 0.5).expect("midpoint");
            (mid.x.abs() - 8.).abs() <= FEATURE_TOL
                && (mid.y.abs() - 8.).abs() <= FEATURE_TOL
                && (mid.z - 3.5).abs() <= EDGE_FILTER_TOL
        })
        .collect::<Vec<_>>();
    assert_eq!(vertical_corners.len(), 4);
    part.fillet(&vertical_corners, corner_radius)?;
    let floor_edges = part
        .edges()
        .into_iter()
        .filter(|edge| {
            let mid = edge.point_at(&part, 0.5).expect("midpoint");
            (mid.z + 0.5).abs() <= FEATURE_TOL && mid.x.abs() < 9. && mid.y.abs() < 9.
        })
        .collect::<Vec<_>>();
    assert_eq!(floor_edges.len(), 8);
    part.fillet(&floor_edges, floor_radius)?;
    Ok((sharp, part))
}

#[test]
fn chamfers_report_single_edge_perimeter_bevel_and_bore_cone_and_skip_prisms()
-> golf_modelling_api::Result<()> {
    let slant = core::f64::consts::SQRT_2;

    // Plain box, regular hexagonal prism and regular octagonal prism report no chamfers.
    for part in [
        Part::cuboid(20., 20., 20., None)?,
        regular_prism(6, 10., 20.)?,
        regular_prism(8, 10., 20.)?,
    ] {
        let found = part.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
        assert!(
            found.chamfers.is_empty(),
            "expected no chamfers: {:?}",
            found.chamfers
        );
    }

    // One chamfered edge on a box: exactly one opposite pair of the rectangle passes.
    let mut one_edge = Part::cuboid(20., 20., 20., None)?;
    let edge = top_edges(&one_edge, 10.)[0];
    one_edge.chamfer(&[edge], 1.)?;
    let found = one_edge.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [chamfer] = &found.chamfers[..] else {
        panic!("one chamfer: {:?}", found.chamfers);
    };
    assert_eq!(chamfer.faces.len(), 1);
    assert!((chamfer.width - slant).abs() <= FEATURE_TOL, "{chamfer:?}");

    // Four-plane perimeter bevel around the top face: one chamfer, no one-face duplicates.
    let mut perimeter = Part::cuboid(20., 20., 20., None)?;
    let top = top_edges(&perimeter, 10.);
    assert_eq!(top.len(), 4);
    perimeter.chamfer(&top, 1.)?;
    let found = perimeter.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [bevel] = &found.chamfers[..] else {
        panic!("one four-plane chamfer: {:?}", found.chamfers);
    };
    assert_eq!(bevel.faces.len(), 4);
    assert!((bevel.width - slant).abs() <= FEATURE_TOL, "{bevel:?}");

    // A bore's chamfer (whole-turn cone) still reports one chamfer.
    let mut bore = Part::cuboid(20., 20., 10., None)?;
    bore.hole(&[Location::translation(0., 0., 5.)?], 3., None)?;
    let rim = bore
        .edges()
        .into_iter()
        .find(|e| {
            e.kind(&bore).expect("edge kind") == golf_modelling_api::CurveKind::Circle
                && (e.point_at(&bore, 0.5).expect("mid").z - 5.).abs() <= FEATURE_TOL
        })
        .expect("top bore rim");
    bore.chamfer(&[rim], 0.5)?;
    let found = bore.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [cone_chamfer] = &found.chamfers[..] else {
        panic!("one cone chamfer: {:?}", found.chamfers);
    };
    assert_eq!(cone_chamfer.faces.len(), 1);
    assert!(
        (cone_chamfer.width - 0.5 * slant).abs() <= FEATURE_TOL,
        "{cone_chamfer:?}"
    );
    Ok(())
}

#[test]
fn box_with_two_filleted_edges_meeting_at_a_corner() -> golf_modelling_api::Result<()> {
    let mut part = Part::cuboid(20., 20., 20., None)?;
    let corner_edges = part
        .edges()
        .into_iter()
        .filter(|e| {
            let p = e.point_at(&part, 0.5).expect("mid");
            (p.z - 10.).abs() <= FEATURE_TOL
                && ((p.x - 10.).abs() <= FEATURE_TOL || (p.y - 10.).abs() <= FEATURE_TOL)
        })
        .collect::<Vec<_>>();
    assert_eq!(corner_edges.len(), 2);
    part.fillet(&corner_edges, 2.)?;
    let found = part.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    // Two adjacent filleted edges meeting at a box corner meet at a mitre edge (not smooth),
    // so they are reported as two separate convex fillets.
    assert_eq!(found.fillets.len(), 2, "found fillets: {:?}", found.fillets);
    for fillet in &found.fillets {
        assert_eq!(fillet.faces.len(), 1);
        assert!(fillet.convex);
        assert!((fillet.min_radius - 2.).abs() <= FEATURE_TOL);
        assert!((fillet.max_radius - 2.).abs() <= FEATURE_TOL);
    }
    Ok(())
}

#[test]
fn pocket_with_rounded_corners_and_floor_reports_one_concave_fillet_chain()
-> golf_modelling_api::Result<()> {
    // Corner radius == floor radius (sphere corners).
    let (_, same_radii) = rounded_pocket(2., 2.)?;
    let found = same_radii.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [chain] = &found.fillets[..] else {
        panic!("one concave chain: {:?}", found.fillets);
    };
    assert!(!chain.convex);
    assert_eq!(chain.faces.len(), 12);
    assert!((chain.min_radius - 2.).abs() <= FEATURE_TOL);
    assert!((chain.max_radius - 2.).abs() <= FEATURE_TOL);

    // Corner radius > floor radius (torus corners).
    let (_, larger_corner) = rounded_pocket(3., 1.)?;
    let found = larger_corner.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [chain] = &found.fillets[..] else {
        panic!("one concave chain with torus corners: {:?}", found.fillets);
    };
    assert!(!chain.convex);
    assert_eq!(chain.faces.len(), 12);
    assert!((chain.min_radius - 1.).abs() <= FEATURE_TOL);
    assert!((chain.max_radius - 3.).abs() <= FEATURE_TOL);
    Ok(())
}

#[test]
fn full_turn_fillet_rings_on_hole_entry_and_boss_base() -> golf_modelling_api::Result<()> {
    // Hole with a rounded entry: convex full-turn ring.
    let mut hole = Part::cuboid(20., 20., 10., None)?;
    hole.hole(&[Location::translation(0., 0., 5.)?], 3., None)?;
    let top_rim = hole
        .edges()
        .into_iter()
        .find(|e| {
            e.kind(&hole).expect("kind") == golf_modelling_api::CurveKind::Circle
                && (e.point_at(&hole, 0.5).expect("mid").z - 5.).abs() <= FEATURE_TOL
        })
        .expect("hole top rim");
    hole.fillet(&[top_rim], 1.)?;
    let found = hole.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [ring] = &found.fillets[..] else {
        panic!("one entry ring: {:?}", found.fillets);
    };
    assert!(ring.convex);
    assert_eq!(ring.faces.len(), 1);
    assert!((ring.min_radius - 1.).abs() <= FEATURE_TOL);
    assert!((ring.max_radius - 1.).abs() <= FEATURE_TOL);

    // Boss with a rounded base: concave full-turn ring.
    let mut boss = Part::cuboid(20., 20., 5., None)?;
    let pin = Part::cylinder(3., 6., Some(&Location::translation(0., 0., 5.5)?))?;
    boss.fuse(&pin)?;
    let base_rim = boss
        .edges()
        .into_iter()
        .find(|e| {
            e.kind(&boss).expect("kind") == golf_modelling_api::CurveKind::Circle
                && (e.point_at(&boss, 0.5).expect("mid").z - 2.5).abs() <= FEATURE_TOL
        })
        .expect("boss base rim");
    boss.fillet(&[base_rim], 1.)?;
    let found = boss.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [ring] = &found.fillets[..] else {
        panic!("one base ring: {:?}", found.fillets);
    };
    assert!(!ring.convex);
    assert_eq!(ring.faces.len(), 1);
    assert!((ring.min_radius - 1.).abs() <= FEATURE_TOL);
    assert!((ring.max_radius - 1.).abs() <= FEATURE_TOL);
    Ok(())
}

#[test]
fn split_bore_reports_no_fillet_and_rounded_split_bore_reports_only_the_ring()
-> golf_modelling_api::Result<()> {
    let mut plain = Part::cuboid(20., 20., 10., None)?;
    plain.hole(&[Location::translation(0., 0., 5.)?], 3., None)?;
    let cutter = Part::cuboid(10., 20., 10., Some(&Location::translation(5., 0., 0.)?))?;
    plain.imprint(&cutter)?;
    let found = plain.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    assert!(
        found.fillets.is_empty(),
        "plain split bore: {:?}",
        found.fillets
    );

    let mut rounded = Part::cuboid(20., 20., 10., None)?;
    rounded.hole(&[Location::translation(0., 0., 5.)?], 3., None)?;
    let top_rim = rounded
        .edges()
        .into_iter()
        .find(|e| {
            e.kind(&rounded).expect("kind") == golf_modelling_api::CurveKind::Circle
                && (e.point_at(&rounded, 0.5).expect("mid").z - 5.).abs() <= FEATURE_TOL
        })
        .expect("hole top rim");
    rounded.fillet(&[top_rim], 1.)?;
    rounded.imprint(&cutter)?;
    let found = rounded.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [ring] = &found.fillets[..] else {
        panic!(
            "rounded split bore should report only the ring: {:?}",
            found.fillets
        );
    };
    assert!(ring.convex);
    assert!((ring.min_radius - 1.).abs() <= FEATURE_TOL);
    assert!((ring.max_radius - 1.).abs() <= FEATURE_TOL);
    for face in &ring.faces {
        assert_eq!(face.kind(&rounded)?, SurfaceKind::Torus);
    }
    Ok(())
}

#[test]
fn removing_reported_pocket_fillet_chain_gives_sharp_pocket() -> golf_modelling_api::Result<()> {
    for (corner_radius, floor_radius) in [(2., 2.), (3., 1.)] {
        let (sharp, mut rounded) = rounded_pocket(corner_radius, floor_radius)?;
        let found = rounded.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
        let [chain] = &found.fillets[..] else {
            panic!("one pocket fillet chain");
        };
        rounded.remove_faces(&chain.faces)?;
        assert_same_shape(&rounded, &sharp)?;
        let after = rounded.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
        assert!(after.fillets.is_empty(), "{:?}", after.fillets);
        let [pocket] = &after.pockets[..] else {
            panic!("one restored sharp pocket: {:?}", after.pockets);
        };
        assert_eq!(pocket.floors.len(), 1);
        let floor = pocket.floors[0];
        let floor_box = floor.bounding_box(&rounded)?;
        assert!((floor_box.min.x + 8.).abs() <= FEATURE_TOL);
        assert!((floor_box.max.x - 8.).abs() <= FEATURE_TOL);
        assert!((floor_box.min.y + 8.).abs() <= FEATURE_TOL);
        assert!((floor_box.max.y - 8.).abs() <= FEATURE_TOL);
        assert!((floor_box.min.z + 0.5).abs() <= FEATURE_TOL);
        assert!((floor_box.max.z + 0.5).abs() <= FEATURE_TOL);
        let depth = rounded.bounding_box()?.max.z - floor_box.max.z;
        assert!((depth - 8.).abs() <= FEATURE_TOL, "pocket depth {depth}");
    }
    Ok(())
}

#[test]
fn removing_each_reported_fillet_and_chamfer_gives_part_without_it()
-> golf_modelling_api::Result<()> {
    let slant = core::f64::consts::SQRT_2;
    let plain = Part::cuboid(20., 20., 20., None)?;
    let mut both = plain.fork()?;
    let top = top_edges(&both, 10.);
    let edge_a = top[0];
    let edge_b = top[2];
    both.fillet(&[edge_a], 1.5)?;
    let edge_b_now = edge_b.resolve(&both)?[0];
    both.chamfer(&[edge_b_now], 1.)?;

    let mut only_chamfer = plain.fork()?;
    let mut only_fillet = plain.fork()?;
    only_fillet.fillet(&[top_edges(&only_fillet, 10.)[0]], 1.5)?;
    only_chamfer.chamfer(&[top_edges(&only_chamfer, 10.)[2]], 1.)?;

    let found = both.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [fillet] = &found.fillets[..] else {
        panic!("one fillet: {:?}", found.fillets);
    };
    let [chamfer] = &found.chamfers[..] else {
        panic!("one chamfer: {:?}", found.chamfers);
    };

    // Remove fillet alone -> matches chamfer-only box (same surfaces, position and width).
    let mut without_fillet = both.fork()?;
    let fillet_faces = fillet
        .faces
        .iter()
        .map(|face| {
            face.resolve(&without_fillet).map(|v| {
                assert_eq!(v.len(), 1);
                v[0]
            })
        })
        .collect::<golf_modelling_api::Result<Vec<_>>>()?;
    without_fillet.remove_faces(&fillet_faces)?;
    assert_same_shape(&without_fillet, &only_chamfer)?;
    let after = without_fillet.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    assert!(after.fillets.is_empty());
    let [kept_chamfer] = &after.chamfers[..] else {
        panic!("one surviving chamfer: {:?}", after.chamfers);
    };
    assert!((kept_chamfer.width - slant).abs() <= FEATURE_TOL);
    let kept_face = kept_chamfer.faces[0];
    let kept_box = kept_face.bounding_box(&without_fillet)?;
    let ref_chamfer = only_chamfer.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let ref_face = ref_chamfer.chamfers[0].faces[0];
    let ref_box = ref_face.bounding_box(&only_chamfer)?;
    assert!((kept_box.min - ref_box.min).length() <= FEATURE_TOL);
    assert!((kept_box.max - ref_box.max).length() <= FEATURE_TOL);
    assert!(
        (kept_face.normal(&without_fillet)? - ref_face.normal(&only_chamfer)?).length()
            <= FEATURE_TOL
    );

    // Remove chamfer alone -> matches fillet-only box (same surfaces, position and radius).
    let mut without_chamfer = both.fork()?;
    let chamfer_faces = chamfer
        .faces
        .iter()
        .map(|face| {
            face.resolve(&without_chamfer).map(|v| {
                assert_eq!(v.len(), 1);
                v[0]
            })
        })
        .collect::<golf_modelling_api::Result<Vec<_>>>()?;
    without_chamfer.remove_faces(&chamfer_faces)?;
    assert_same_shape(&without_chamfer, &only_fillet)?;
    let after = without_chamfer.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    assert!(after.chamfers.is_empty());
    let [kept_fillet] = &after.fillets[..] else {
        panic!("one surviving fillet: {:?}", after.fillets);
    };
    assert!(kept_fillet.convex);
    assert!((kept_fillet.min_radius - 1.5).abs() <= FEATURE_TOL);
    assert!((kept_fillet.max_radius - 1.5).abs() <= FEATURE_TOL);
    let kept_box = kept_fillet.faces[0].bounding_box(&without_chamfer)?;
    let ref_fillet = only_fillet.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let ref_box = ref_fillet.fillets[0].faces[0].bounding_box(&only_fillet)?;
    assert!((kept_box.min - ref_box.min).length() <= FEATURE_TOL);
    assert!((kept_box.max - ref_box.max).length() <= FEATURE_TOL);

    // Remove both in one call -> matches plain box.
    let mut without_both = both.fork()?;
    let all_faces = fillet
        .faces
        .iter()
        .chain(&chamfer.faces)
        .map(|face| {
            face.resolve(&without_both).map(|v| {
                assert_eq!(v.len(), 1);
                v[0]
            })
        })
        .collect::<golf_modelling_api::Result<Vec<_>>>()?;
    without_both.remove_faces(&all_faces)?;
    assert_same_shape(&without_both, &plain)?;
    let after = without_both.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    assert!(after.fillets.is_empty() && after.chamfers.is_empty());
    Ok(())
}

#[test]
fn removing_reported_torus_ring_perimeter_bevel_and_bore_cone_restores_sharp_geometry()
-> golf_modelling_api::Result<()> {
    // 1. Full-turn torus fillet ring on a hole entry -> restores sharp hole.
    let mut sharp_hole = Part::cuboid(20., 20., 10., None)?;
    sharp_hole.hole(&[Location::translation(0., 0., 5.)?], 3., None)?;
    let mut rounded_hole = sharp_hole.fork()?;
    let top_rim = rounded_hole
        .edges()
        .into_iter()
        .find(|e| {
            e.kind(&rounded_hole).expect("kind") == golf_modelling_api::CurveKind::Circle
                && (e.point_at(&rounded_hole, 0.5).expect("mid").z - 5.).abs() <= FEATURE_TOL
        })
        .expect("hole top rim");
    rounded_hole.fillet(&[top_rim], 1.)?;
    let found = rounded_hole.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [ring] = &found.fillets[..] else {
        panic!("one torus ring: {:?}", found.fillets);
    };
    rounded_hole.remove_faces(&ring.faces)?;
    assert_same_shape(&rounded_hole, &sharp_hole)?;
    let after = rounded_hole.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    assert!(after.fillets.is_empty());
    let [hole] = &after.holes[..] else {
        panic!("one sharp hole: {:?}", after.holes);
    };
    assert!((hole.diameter - 6.).abs() <= FEATURE_TOL);

    // 2. Four-plane perimeter bevel around a box top -> restores plain box.
    let plain = Part::cuboid(20., 20., 20., None)?;
    let mut perimeter = plain.fork()?;
    let top = top_edges(&perimeter, 10.);
    perimeter.chamfer(&top, 1.)?;
    let found = perimeter.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [bevel] = &found.chamfers[..] else {
        panic!("one perimeter bevel: {:?}", found.chamfers);
    };
    assert_eq!(bevel.faces.len(), 4);
    perimeter.remove_faces(&bevel.faces)?;
    assert_same_shape(&perimeter, &plain)?;
    let after = perimeter.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    assert!(after.chamfers.is_empty());

    // 3. Bore cone chamfer -> restores sharp hole.
    let mut chamfered_hole = sharp_hole.fork()?;
    let top_rim = chamfered_hole
        .edges()
        .into_iter()
        .find(|e| {
            e.kind(&chamfered_hole).expect("kind") == golf_modelling_api::CurveKind::Circle
                && (e.point_at(&chamfered_hole, 0.5).expect("mid").z - 5.).abs() <= FEATURE_TOL
        })
        .expect("hole top rim");
    chamfered_hole.chamfer(&[top_rim], 0.5)?;
    let found = chamfered_hole.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [cone] = &found.chamfers[..] else {
        panic!("one bore cone chamfer: {:?}", found.chamfers);
    };
    chamfered_hole.remove_faces(&cone.faces)?;
    assert_same_shape(&chamfered_hole, &sharp_hole)?;
    let after = chamfered_hole.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    assert!(after.chamfers.is_empty());
    let [hole] = &after.holes[..] else {
        panic!("one sharp hole: {:?}", after.holes);
    };
    assert!((hole.diameter - 6.).abs() <= FEATURE_TOL);
    Ok(())
}

#[test]
fn negative_chain_boundaries_concentric_chamfer_and_far_from_origin_features()
-> golf_modelling_api::Result<()> {
    // 1. Two tangent convex cylindrical fillets meeting along a straight side edge stay separate.
    let profile = Sketch::from_curves(&[
        SketchCurve::Line {
            start: Point2::new(0., 0.),
            end: Point2::new(4., 0.),
        },
        SketchCurve::Line {
            start: Point2::new(4., 0.),
            end: Point2::new(4., 7.5),
        },
        SketchCurve::Arc {
            centre: Point2::new(1.5, 7.5),
            start: Point2::new(4., 7.5),
            angle: 90.,
        },
        SketchCurve::Arc {
            centre: Point2::new(1.5, 8.5),
            start: Point2::new(1.5, 10.),
            angle: 90.,
        },
        SketchCurve::Line {
            start: Point2::new(0., 8.5),
            end: Point2::new(0., 0.),
        },
    ])?;
    let tangent_side = profile.extrude(20.)?;
    let found = tangent_side.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    assert_eq!(
        found.fillets.len(),
        2,
        "tangent fillets sharing a side edge must stay separate: {:?}",
        found.fillets
    );
    let mut radii = found
        .fillets
        .iter()
        .map(|f| {
            assert_eq!(f.faces.len(), 1);
            assert!(f.convex);
            assert!((f.min_radius - f.max_radius).abs() <= FEATURE_TOL);
            f.min_radius
        })
        .collect::<Vec<_>>();
    radii.sort_by(f64::total_cmp);
    assert!((radii[0] - 1.5).abs() <= FEATURE_TOL);
    assert!((radii[1] - 2.5).abs() <= FEATURE_TOL);

    // 2. Concave base fillet loop meeting convex vertical boss fillets at circular end edges stays
    //    separate from the convex fillets.
    let mut boss_plate = Part::cuboid(30., 30., 5., None)?;
    let boss = Part::cuboid(12., 12., 8., Some(&Location::translation(0., 0., 6.5)?))?;
    boss_plate.fuse(&boss)?;
    let vertical_boss_edges = boss_plate
        .edges()
        .into_iter()
        .filter(|e| {
            let p = e.point_at(&boss_plate, 0.5).expect("mid");
            (p.x.abs() - 6.).abs() <= FEATURE_TOL
                && (p.y.abs() - 6.).abs() <= FEATURE_TOL
                && p.z > 3.
        })
        .collect::<Vec<_>>();
    assert_eq!(vertical_boss_edges.len(), 4);
    boss_plate.fillet(&vertical_boss_edges, 2.)?;
    let base_edges = boss_plate
        .edges()
        .into_iter()
        .filter(|e| {
            let p = e.point_at(&boss_plate, 0.5).expect("mid");
            (p.z - 2.5).abs() <= FEATURE_TOL && p.x.abs() < 7. && p.y.abs() < 7.
        })
        .collect::<Vec<_>>();
    assert_eq!(base_edges.len(), 8);
    boss_plate.fillet(&base_edges, 1.)?;
    let found = boss_plate.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let concave = found
        .fillets
        .iter()
        .filter(|f| !f.convex)
        .collect::<Vec<_>>();
    let convex = found
        .fillets
        .iter()
        .filter(|f| f.convex)
        .collect::<Vec<_>>();
    assert_eq!(concave.len(), 1, "one concave base chain: {concave:?}");
    assert_eq!(concave[0].faces.len(), 8);
    assert!((concave[0].min_radius - 1.).abs() <= FEATURE_TOL);
    assert_eq!(convex.len(), 4, "four convex vertical fillets: {convex:?}");
    for c in convex {
        assert_eq!(c.faces.len(), 1);
        assert!((c.min_radius - 2.).abs() <= FEATURE_TOL);
    }

    // 3. Concentric-circle chamfer rims (revolved truncated V-ridge) report one chamfer.
    let ridge_sketch = Sketch::polygon(&[
        Point2::new(6., 0.),
        Point2::new(14., 0.),
        Point2::new(10.5, 3.5),
        Point2::new(9.5, 3.5),
    ])?
    .placed_on(&Plane::XZ)?;
    let ridge = ridge_sketch.revolve(&Axis::Z, 90.)?;
    let found = ridge.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [chamfer] = &found.chamfers[..] else {
        panic!("one concentric-circle chamfer: {:?}", found.chamfers);
    };
    assert_eq!(chamfer.faces.len(), 1);
    assert!((chamfer.width - 1.).abs() <= FEATURE_TOL);

    // 4. Part translated far from the origin (1e6 mm) keeps identical fillet and chamfer findings.
    let far = Location::translation(1e6, -1e6, 1e6)?;
    let mut far_plain = Part::cuboid(20., 20., 20., None)?;
    far_plain.move_by(&far)?;
    let found_plain = far_plain.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    assert!(found_plain.fillets.is_empty() && found_plain.chamfers.is_empty());

    let mut far_part = Part::cuboid(20., 20., 20., None)?;
    let top = top_edges(&far_part, 10.);
    far_part.fillet(&[top[0]], 1.5)?;
    let opp = top[2].resolve(&far_part)?[0];
    far_part.chamfer(&[opp], 1.)?;
    far_part.move_by(&far)?;
    let found_far = far_part.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [far_fillet] = &found_far.fillets[..] else {
        panic!("one far fillet: {:?}", found_far.fillets);
    };
    assert!(far_fillet.convex);
    assert!((far_fillet.min_radius - 1.5).abs() <= FEATURE_TOL);
    let [far_chamfer] = &found_far.chamfers[..] else {
        panic!("one far chamfer: {:?}", found_far.chamfers);
    };
    assert!((far_chamfer.width - core::f64::consts::SQRT_2).abs() <= FEATURE_TOL);
    Ok(())
}

#[test]
fn refused_remove_faces_returns_unsupported_with_named_entities() -> golf_modelling_api::Result<()>
{
    // 1. Removing one box side refuses with DoesNotClose and names the +Z neighbour face.
    let mut box_part = Part::cuboid(20., 20., 10., None)?;
    let side = box_part
        .faces()
        .into_iter()
        .find(|f| {
            f.normal(&box_part)
                .is_ok_and(|n| (n - Vector3::X).length() <= FEATURE_TOL)
        })
        .expect("right side face");
    let top = box_part
        .faces()
        .into_iter()
        .find(|f| {
            f.normal(&box_part)
                .is_ok_and(|n| (n - Vector3::Z).length() <= FEATURE_TOL)
        })
        .expect("+Z top neighbour face");
    let front = box_part
        .faces()
        .into_iter()
        .find(|f| {
            f.normal(&box_part)
                .is_ok_and(|n| (n + Vector3::Y).length() <= FEATURE_TOL)
        })
        .expect("-Y front neighbour face");
    let err = box_part
        .remove_faces(&[side])
        .expect_err("removing one box side refuses");
    assert_eq!(err.kind, golf_modelling_api::ErrorKind::Unsupported);
    assert!(
        err.message.contains("opening does not close (Face("),
        "expected DoesNotClose reason with faces, got: {}",
        err.message
    );
    let [
        Some(golf_modelling_api::EntityHandle::Face(first)),
        Some(golf_modelling_api::EntityHandle::Face(second)),
    ] = err.entities.as_slice()
    else {
        panic!("expected two named face handles, got: {:?}", err.entities);
    };
    assert_eq!(first.resolve(&box_part)?, vec![top]);
    assert_eq!(second.resolve(&box_part)?, vec![front]);
    assert_eq!(box_part.num_faces(), 6);

    // 2. Removing one cylinder of a 3-edge corner fillet chain refuses with Tangent and names the
    //    unique adjacent corner sphere.
    let mut rounded = Part::cuboid(20., 20., 10., None)?;
    let corner_edges = rounded
        .edges()
        .into_iter()
        .filter(|e| {
            let p = e.point_at(&rounded, 0.5).expect("mid");
            ((p.x - 10.).abs() <= FEATURE_TOL && (p.z - 5.).abs() <= FEATURE_TOL)
                || ((p.y - 10.).abs() <= FEATURE_TOL && (p.z - 5.).abs() <= FEATURE_TOL)
                || ((p.x - 10.).abs() <= FEATURE_TOL && (p.y - 10.).abs() <= FEATURE_TOL)
        })
        .collect::<Vec<_>>();
    assert_eq!(corner_edges.len(), 3);
    rounded.fillet(&corner_edges, 1.5)?;
    let sphere = rounded
        .faces()
        .into_iter()
        .find(|f| f.kind(&rounded).ok() == Some(SurfaceKind::Sphere))
        .expect("corner sphere");
    let one_cylinder = rounded
        .faces()
        .into_iter()
        .find(|f| f.kind(&rounded).ok() == Some(SurfaceKind::Cylinder))
        .expect("one corner cylinder");
    let err = rounded
        .remove_faces(&[one_cylinder])
        .expect_err("removing part of a fillet chain refuses");
    assert_eq!(err.kind, golf_modelling_api::ErrorKind::Unsupported);
    assert!(
        err.message.contains("neighbour faces meet tangentially"),
        "expected Tangent reason, got: {}",
        err.message
    );
    let [Some(golf_modelling_api::EntityHandle::Face(named))] = err.entities.as_slice() else {
        panic!("expected corner sphere handle, got: {:?}", err.entities);
    };
    assert_eq!(named.resolve(&rounded)?, vec![sphere]);
    assert_eq!(rounded.num_faces(), 10);
    Ok(())
}

#[test]
fn skipped_entities_keep_their_issued_keys_through_two_saves() {
    use golf_modelling_api::FeatureDetails;
    use golf_modelling_api::FeatureDiagnostic;
    use golf_modelling_api::FeatureRow;
    use golf_modelling_api::FeatureSkipped;

    let mut part = Part::cuboid(4., 5., 6., None).expect("box");
    let mut row = part.features(0.1, 0.3).expect("features");
    let key = part.faces()[0].debug_record_key();
    let entity = part.debug_entity_by_record_key(key);
    assert!(entity.is_some());
    row.skipped.push(FeatureSkipped {
        debug_record_key: key,
        entity,
        message: "face".into(),
    });
    row.preparation_skipped.push(FeatureDiagnostic {
        stage: FeatureStage::Hints,
        debug_record_key: key,
        entity,
        message: "hint".into(),
    });
    let original = row.clone();
    for _ in 0..2 {
        let bytes = row.saved().expect("save");
        let detached = FeatureDetails::from_saved(&bytes, None).expect("detached");
        assert_eq!(detached, original);
        part = Part::from_pickle_bytes(&part.pickle_bytes().expect("part bytes")).expect("part");
        row = FeatureDetails::from_saved(&bytes, Some(&part)).expect("paired");
        assert_eq!(row, original);
        for handle in [row.skipped[0].entity, row.preparation_skipped[0].entity] {
            assert_eq!(handle.expect("diagnostic").debug_record_key(), key);
        }
    }
}

#[test]
fn blends_round_trip_remove_and_refuse_version_3_headers() -> golf_modelling_api::Result<()> {
    use golf_modelling_api::Blend;
    use golf_modelling_api::FEATURE_FORMAT_VERSION;
    use golf_modelling_api::FeatureDetails;
    use golf_modelling_api::FeatureRow;

    assert_eq!(FEATURE_FORMAT_VERSION, 4);

    let mut rounded = Part::cuboid(20., 20., 10., None)?;
    let corner_edges = rounded
        .edges()
        .into_iter()
        .filter(|e| {
            let p = e.point_at(&rounded, 0.5).expect("mid");
            ((p.x - 10.).abs() <= FEATURE_TOL && (p.z - 5.).abs() <= FEATURE_TOL)
                || ((p.y - 10.).abs() <= FEATURE_TOL && (p.z - 5.).abs() <= FEATURE_TOL)
                || ((p.x - 10.).abs() <= FEATURE_TOL && (p.y - 10.).abs() <= FEATURE_TOL)
        })
        .collect::<Vec<_>>();
    assert_eq!(corner_edges.len(), 3);
    rounded.fillet(&corner_edges, 1.5)?;

    let found = rounded.features_with_occlusion(FEATURE_CHORD, FEATURE_ANGLE, false)?;
    let [blend] = &found.blends[..] else {
        panic!("expected one corner blend group, got: {:?}", found.blends);
    };
    assert_eq!(blend.fillets, found.fillets);
    assert!(blend.chamfers.is_empty());
    assert!(blend.others.is_empty());
    assert_eq!(blend.faces.len(), 4);

    // Pack and unpack both FeatureDetails and standalone Blend.
    let (details_bytes, details_handles) = found.pack()?;
    assert_eq!(
        FeatureDetails::unpack(&details_bytes, &details_handles)?,
        found
    );
    let (blend_bytes, blend_handles) = blend.pack()?;
    assert_eq!(Blend::unpack(&blend_bytes, &blend_handles)?, *blend);

    // Version 3 headers are refused for both FeatureDetails and Blend.
    let old_details = details_bytes
        .strip_prefix(b"golf.feature.4/")
        .expect("v4 details prefix");
    let mut v3_details = b"golf.feature.3/".to_vec();
    v3_details.extend_from_slice(old_details);
    let err = FeatureDetails::unpack(&v3_details, &details_handles)
        .expect_err("version 3 FeatureDetails header must be refused");
    assert!(err.message.contains("wrong feature type or version"));

    let old_blend = blend_bytes
        .strip_prefix(b"golf.feature.4/")
        .expect("v4 blend prefix");
    let mut v3_blend = b"golf.feature.3/".to_vec();
    v3_blend.extend_from_slice(old_blend);
    let err = Blend::unpack(&v3_blend, &blend_handles)
        .expect_err("version 3 Blend header must be refused");
    assert!(err.message.contains("wrong feature type or version"));

    // Removing blend.faces restores the 6-face cuboid.
    rounded.remove_faces(&blend.faces)?;
    assert_eq!(rounded.num_faces(), 6);
    Ok(())
}
