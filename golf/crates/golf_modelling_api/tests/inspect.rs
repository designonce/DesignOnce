/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part::OccurrenceId;
use golf_modelling_api::EntityHandle;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Location;
use golf_modelling_api::MeasurementField;
use golf_modelling_api::MeasurementInput;
use golf_modelling_api::MeasurementOptions;
use golf_modelling_api::MeasurementSelection;
use golf_modelling_api::MeasurementSettings;
use golf_modelling_api::MeasurementStatus;
use golf_modelling_api::MeasurementTarget as Target;
use golf_modelling_api::OccurrenceRef;
use golf_modelling_api::Part;
use golf_modelling_api::Path;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::measure;

const ROUNDING: f64 = 1e-8;

fn select(target: Target, occurrence: Option<usize>) -> MeasurementSelection {
    MeasurementSelection { target, occurrence }
}

#[test]
fn measurement_places_shared_parts_and_keeps_historical_witnesses() {
    let mut part = Part::cuboid(2., 2., 2., None).expect("cube builds");
    let offset = Location::translation(10., 0., 0.).expect("finite location");
    let reference = OccurrenceRef {
        root: OccurrenceId::new(),
        path: vec![OccurrenceId::new()],
    };
    let input = MeasurementInput {
        occurrence_ref: Some(&reference),
        ..MeasurementInput::new(&part)
    };
    let report = measure(
        &[select(Target::Part, Some(0)), select(Target::Part, Some(1))],
        Some(&MeasurementOptions {
            inputs: vec![
                input,
                MeasurementInput {
                    location: offset,
                    ..input
                },
            ],
            settings: MeasurementSettings {
                properties: false,
                ..Default::default()
            },
        }),
    )
    .expect("measurement valid");
    assert!(part.centre().expect("cube has centre").length() <= ROUNDING);
    part.move_by(&offset)
        .expect("moves without affecting prior measurements");
    assert!((report.minimum_distance().expect("minimum value") - 8.).abs() <= ROUNDING);
    let [a, b] = report.minimum_distance_points().expect("pair of points");
    assert!((a.x - 1.).abs() <= ROUNDING);
    assert!((b.x - 9.).abs() <= ROUNDING);
    let witnesses = &report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == MeasurementField::MinimumDistance)
        .expect("minimum exists")
        .witnesses;
    assert_eq!(
        witnesses.iter().map(|w| w.occurrence).collect::<Vec<_>>(),
        [Some(0), Some(1)]
    );
    assert!(witnesses.iter().all(|w| w.entity.is_some()));
    assert!(
        witnesses
            .iter()
            .all(|w| w.occurrence_ref.as_ref() == Some(&reference))
    );
}

#[test]
fn limits_and_explicit_pairs_preserve_partial_reports() {
    let selections = [
        select(Target::Point(Point3::ZERO), None),
        select(Target::Point(Point3::X), None),
        select(Target::Point(Point3::Y), None),
    ];
    let mut options = MeasurementOptions {
        settings: MeasurementSettings {
            search_limit: 0,
            pairs: Some(vec![[2, 0], [0, 1]]),
            ..Default::default()
        },
        ..Default::default()
    };
    let report = measure(&selections, Some(&options)).expect("budget gives a partial report");
    assert_eq!(report.items.len(), 3);
    assert_eq!(
        report
            .pairs
            .iter()
            .map(|p| p.selections)
            .collect::<Vec<_>>(),
        [[2, 0], [0, 1]]
    );
    assert_eq!(
        report.pairs[0].measurements[0].status,
        MeasurementStatus::WorkLimit
    );
    assert_eq!(
        report
            .minimum_distance()
            .expect_err("ambiguous convenience value")
            .kind,
        ErrorKind::Ambiguous
    );
    options.settings.significant_figures = 0;
    assert_eq!(
        measure(&selections, Some(&options))
            .expect_err("invalid precision")
            .kind,
        ErrorKind::InvalidArgument
    );
}

#[test]
fn a_face_selection_validates_its_part_and_requires_explicit_fork_resolution() {
    let part = Part::cuboid(2., 2., 2., None).expect("cube");
    let face = part.faces()[0];
    let report = part
        .measure(&[Target::Face(face)], None)
        .expect("valid face");
    let area = report.items[0]
        .measurements
        .iter()
        .find(|m| m.field == MeasurementField::Area)
        .expect("reports area");
    assert!((area.value.expect("measured face area") - 4.).abs() <= ROUNDING);
    let other = Part::cuboid(2., 2., 2., None).expect("unrelated cube");
    assert_eq!(face.debug_record_key(), other.faces()[0].debug_record_key());
    assert_eq!(
        other
            .measure(&[Target::Face(face)], None)
            .expect_err("foreign face")
            .kind,
        ErrorKind::WrongPart
    );
    let fork = part.fork().expect("fork");
    assert_eq!(
        fork.measure(&[Target::Face(face)], None)
            .expect_err("requires explicit resolution")
            .kind,
        ErrorKind::WrongPart
    );
    let resolved = face.resolve(&fork).expect("inherited face");
    assert_eq!(resolved.len(), 1);
    let after = fork
        .measure(&[Target::Face(resolved[0])], None)
        .expect("resolved face");
    assert_eq!(report, after);
    assert_eq!(
        report.minimum_distance().expect_err("no pair").kind,
        ErrorKind::NotFound
    );
}

#[test]
fn vertex_and_world_point_witnesses_distinguish_their_origins() {
    let part = Part::cuboid(2., 2., 2., None).expect("cube");
    let vertex = part.vertices()[0];
    let local = vertex.point(&part).expect("vertex location");
    let world = local + Point3::X;
    let report = measure(
        &[
            select(Target::Vertex(vertex), Some(0)),
            select(Target::Point(world), None),
        ],
        Some(&MeasurementOptions {
            inputs: vec![MeasurementInput::new(&part)],
            ..Default::default()
        }),
    )
    .expect("pair");
    assert_eq!(
        report.minimum_distance_points().expect("points"),
        [local, world]
    );
    let distance = report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == MeasurementField::MinimumDistance)
        .expect("distance");
    assert_eq!(
        distance.witnesses[0].entity,
        Some(EntityHandle::Vertex(vertex))
    );
    assert_eq!(distance.witnesses[1].occurrence, None);
    assert_eq!(distance.witnesses[1].entity, None);
}

#[test]
fn a_path_is_measured_to_a_part_as_free_curves() {
    let part = Part::cuboid(2., 2., 2., None).expect("cube builds");
    let path = Path::polyline(&[
        Point3::new(4., 3., 0.),
        Point3::new(4., -3., 0.),
        Point3::new(6., -3., 0.),
    ])
    .expect("polyline");
    let report = measure(
        &[
            select(Target::Path(path), None),
            select(Target::Part, Some(0)),
        ],
        Some(&MeasurementOptions {
            inputs: vec![MeasurementInput::new(&part)],
            settings: MeasurementSettings {
                properties: false,
                ..Default::default()
            },
        }),
    )
    .expect("measurement valid");
    let d = report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == MeasurementField::MinimumDistance)
        .expect("minimum exists");
    assert!((d.value.expect("minimum value") - 3.).abs() <= ROUNDING);
    assert_eq!(d.witnesses[0].entity, None);
}

#[test]
fn parameterized_points_keep_their_typed_entities_and_parameters() {
    let part = Part::cuboid(2., 2., 2., None).expect("cube");
    let edge = part.edges()[0];
    let face = part.faces()[0];
    let (_, record) = part.part().edges().next().expect("first edge");
    let (u0, u1) = record.range();
    let u = (u0.0 + u1.0) / 2.;
    let uv = Point2::new(1., 1.);
    let report = part
        .measure(
            &[Target::EdgePoint(edge, u), Target::FacePoint(face, uv)],
            None,
        )
        .expect("parameterized measurement");
    let d = report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == MeasurementField::MinimumDistance)
        .expect("minimum exists");
    let [a, b] = d.witnesses.as_slice() else {
        panic!("the minimum distance needs two witnesses");
    };
    assert_eq!(a.entity, Some(EntityHandle::Edge(edge)));
    assert_eq!(b.entity, Some(EntityHandle::Face(face)));
    assert_eq!(
        a.parameter,
        golf_core::geometry::inspection::Parameter::Curve(golf_core::geometry::Umm(u))
    );
    assert_eq!(
        b.parameter,
        golf_core::geometry::inspection::Parameter::Surface(golf_core::geometry::UVmm(uv))
    );
    assert!((a.local - edge.point_at(&part, 0.5).expect("edge midpoint")).length() <= ROUNDING);
}

#[test]
fn measuring_a_body_subset_rejects_a_face_from_an_excluded_body() {
    let left = Part::cuboid(2., 2., 2., None).expect("first cube");
    let move_right = Location::translation(10., 0., 0.).expect("finite move");
    let right = Part::cuboid(2., 2., 2., Some(&move_right)).expect("second cube");
    let part = Part::union(&[&left, &right]).expect("disjoint cubes");
    let bodies = part.bodies();
    assert_eq!(bodies.len(), 2);
    let selected = &bodies[..1];
    let options = MeasurementOptions {
        inputs: vec![MeasurementInput {
            bodies: Some(selected),
            trusted_solid: true,
            ..MeasurementInput::new(&part)
        }],
        ..Default::default()
    };
    let report = measure(&[select(Target::Part, Some(0))], Some(&options)).expect("one body");
    let volume = report.items[0]
        .measurements
        .iter()
        .find(|m| m.field == MeasurementField::Volume)
        .expect("solid volume");
    assert!((volume.value.expect("volume value") - 8.).abs() <= ROUNDING);
    let included = part
        .with_only_bodies(selected)
        .expect("selected body's geometry");
    let faces = part.faces();
    let excluded = faces
        .iter()
        .find(|face| {
            face.resolve(&included)
                .expect("same tracking lineage")
                .is_empty()
        })
        .expect("outside the selected body");
    let rejected = measure(&[select(Target::Face(*excluded), Some(0))], Some(&options));
    assert_eq!(
        rejected.expect_err("face is out of scope").kind,
        ErrorKind::NotFound
    );
}
