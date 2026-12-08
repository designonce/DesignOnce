/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The placed inspection contract in CONTRACT.md.

use golf_modelling_api::Inspection;
use golf_modelling_api::InspectionField;
use golf_modelling_api::InspectionStatus;
use golf_modelling_api::Location;
use golf_modelling_api::Part;
use golf_modelling_api::Path;
use golf_modelling_api::Point3;

const ROUNDING: f64 = 1e-8;

#[test]
fn inspection_places_shared_parts_without_moving_them() {
    let part = Part::cuboid(2., 2., 2., None).expect("cube builds");
    let mut inspection = Inspection::new();
    let a = inspection.add_part(&part, Location::IDENTITY);
    let b = inspection.add_part(
        &part,
        Location::translation(10., 0., 0.).expect("finite location"),
    );
    inspection.part(a).expect("occurrence exists");
    inspection.part(b).expect("occurrence exists");
    inspection.options.properties = false;
    let report = inspection.run().expect("inspection valid");
    let d = report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == InspectionField::MinimumDistance)
        .expect("minimum exists");
    assert!((d.value.expect("minimum value") - 8.).abs() <= ROUNDING);
    assert!(part.centre().expect("cube has centre").length() <= ROUNDING);
}

#[test]
fn inspection_limits_and_explicit_pairs_preserve_partial_reports() {
    let mut inspection = Inspection::new();
    let a = inspection.point(Point3::ZERO, None);
    let b = inspection.point(Point3::X, None);
    inspection.point(Point3::Y, None);
    inspection.options.pairs = Some(vec![[a, b]]);
    inspection.options.search_limit = 0;
    let report = inspection
        .run()
        .expect("budget limits do not reject request");
    assert_eq!(report.items.len(), 3);
    assert_eq!(report.pairs.len(), 1);
    assert_eq!(
        report.pairs[0].measurements[0].status,
        InspectionStatus::WorkLimit
    );
    inspection.options.significant_figures = 0;
    assert!(inspection.run().is_err());
}

#[test]
fn inspection_measures_a_face_s_area() {
    let part = Part::cuboid(2., 2., 2., None).expect("cube");
    let mut inspection = Inspection::new();
    let occurrence = inspection.add_part(&part, Location::IDENTITY);
    inspection
        .entity(occurrence, part.faces()[0].id())
        .expect("face");
    let report = inspection.run().expect("inspect");
    let area = report.items[0]
        .measurements
        .iter()
        .find(|m| m.field == InspectionField::Area)
        .expect("area");
    assert!((area.value.expect("measured face area") - 4.).abs() <= ROUNDING);
}

#[test]
fn a_path_is_measured_to_a_part_as_free_curves() {
    let part = Part::cuboid(2., 2., 2., None).expect("cube builds");
    let mut inspection = Inspection::new();
    let cube = inspection.add_part(&part, Location::IDENTITY);
    let path = Path::polyline(&[
        Point3::new(4., 3., 0.),
        Point3::new(4., -3., 0.),
        Point3::new(6., -3., 0.),
    ])
    .expect("a polyline");
    inspection.path(&path, None).expect("a path of lines");
    inspection.part(cube).expect("occurrence exists");
    inspection.options.properties = false;
    let report = inspection.run().expect("inspection valid");
    let d = report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == InspectionField::MinimumDistance)
        .expect("minimum exists");
    // The cube is centred on the origin, so its face x = 1 is 3 from the line x = 4.
    assert!((d.value.expect("minimum value") - 3.).abs() <= ROUNDING);
    assert_eq!(d.witnesses[0].entity, None);
}
