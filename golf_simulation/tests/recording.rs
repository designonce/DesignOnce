/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Location;
use golf::modelling_api::Part;
use golf_simulation::physics::Body;
use golf_simulation::physics::Error;
use golf_simulation::physics::Insertion;
use golf_simulation::physics::Simulation;
use serde_json::Value;
use serde_json::json;

#[test]
fn consecutive_motion_segments_keep_collisions_without_duplicate_boundaries()
-> golf_simulation::physics::Result<()> {
    let mut simulation = Simulation::default();
    let cube = Part::cuboid(2., 2., 2., None)?;
    simulation.add_part("first", &cube, Body::Fixed, Location::IDENTITY)?;
    simulation.add_part(
        "second",
        &cube,
        Body::Fixed,
        Location::translation(1., 0., 0.)?,
    )?;
    let timestep = 1. / 240.;
    let mut report = simulation.run_for(timestep)?;
    let next = simulation.run_for(timestep)?;
    report.append(next.clone())?;
    let times = report
        .frames
        .iter()
        .map(|frame| frame.time_seconds)
        .collect::<Vec<_>>();
    assert_eq!(times, vec![0., timestep, 2. * timestep]);
    assert_eq!(
        report
            .collisions
            .iter()
            .map(|collision| collision.time_seconds)
            .collect::<Vec<_>>(),
        times,
    );
    let before = simulation.motion_recording(&report)?;
    assert!(matches!(report.append(next), Err(Error::Invalid(_))));
    assert_eq!(simulation.motion_recording(&report)?, before);
    let mut empty = golf_simulation::physics::MotionReport {
        frames: Vec::new(),
        collisions: Vec::new(),
    };
    report.append(empty.clone())?;
    empty.append(report)?;
    assert_eq!(simulation.motion_recording(&empty)?, before);
    Ok(())
}

#[test]
fn assembly_recording_keeps_step_times_and_cad_units() {
    let mut simulation = Simulation::default();
    simulation
        .add_part(
            "pin",
            &Part::cuboid(2., 2., 2., None).expect("valid cube"),
            Body::Fixed,
            Location::translation(5., 0., 0.).expect("finite pin placement"),
        )
        .expect("add pin");
    let report = simulation
        .check_assembly(&[
            Insertion {
                part: "pin".into(),
                displacement_mm: [10., 0., 0.],
                clearance_mm: 0.,
            },
            Insertion {
                part: "pin".into(),
                displacement_mm: [20., 0., 0.],
                clearance_mm: 0.,
            },
        ])
        .expect("clear moves");
    let text = simulation
        .assembly_recording(&report, 2.)
        .expect("export recording");
    let value: Value = serde_json::from_str(&text).expect("recording is JSON");
    assert_eq!(value["version"], 1);
    assert_eq!(value["kind"], "assembly");
    assert_eq!(value["events"], json!([]));
    assert_eq!(
        value["frames"]
            .as_array()
            .expect("frame array")
            .iter()
            .map(|frame| frame["time_seconds"].clone())
            .collect::<Vec<_>>(),
        vec![json!(0.), json!(2.), json!(4.)]
    );
    const MM_ROUNDING: f64 = 1e-10;
    let position = &value["frames"][2]["parts"][0]["position_mm"];
    assert!((position[0].as_f64().expect("x coordinate") - 35.).abs() < MM_ROUNDING);
    assert_eq!(position[1], json!(0.));
    assert_eq!(position[2], json!(0.));
    assert_eq!(
        value["frames"][2]["parts"][0]["rotation_xyzw"],
        json!([0., 0., 0., 1.])
    );
    assert!(matches!(
        simulation.assembly_recording(&report, f64::INFINITY),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn recording_rejects_stale_part_sets_and_nonfinite_report_values() {
    let mut simulation = Simulation::default();
    let cube = Part::cuboid(2., 2., 2., None).expect("valid cube");
    simulation
        .add_part("part", &cube, Body::Fixed, Location::IDENTITY)
        .expect("add part");
    let mut report = simulation.run_for(0.1).expect("run fixed part");
    report.frames[0].time_seconds = f64::NAN;
    assert!(matches!(
        simulation.motion_recording(&report),
        Err(Error::Invalid(_))
    ));
    report.frames[0].time_seconds = 0.;
    simulation
        .add_part(
            "later",
            &cube,
            Body::Fixed,
            Location::translation(10., 0., 0.).expect("finite later placement"),
        )
        .expect("add later part");
    assert!(matches!(
        simulation.motion_recording(&report),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn recording_keeps_historical_motor_commands_and_rejects_invalid_loads()
-> golf_simulation::physics::Result<()> {
    use golf::geometry::Axis;
    use golf_simulation::physics::Joint;
    use golf_simulation::physics::Motor;
    let mut simulation = Simulation::default();
    let cube = Part::cuboid(2., 2., 2., None)?;
    simulation.add_part("base", &cube, Body::Fixed, Location::IDENTITY)?;
    simulation.add_part(
        "slider",
        &cube,
        Body::Dynamic { mass_kg: 1. },
        Location::translation(10., 0., 0.)?,
    )?;
    simulation.add_joint(
        "slide",
        "base",
        "slider",
        Joint::Prismatic {
            axis: Axis::X,
            limits_mm: [0., 30.],
        },
    )?;
    simulation.drive_joint("slide", 10., Motor::new(5.))?;
    let mut report = simulation.run_for(0.1)?;
    simulation.drive_joint("slide", 20., Motor::new(15.))?;
    let value: Value =
        serde_json::from_str(&simulation.motion_recording(&report)?).expect("valid JSON");
    assert_eq!(value["joints"][0]["parent"], "base");
    assert_eq!(value["joints"][0]["child"], "slider");
    assert_eq!(value["joints"][0]["limits"], json!([0., 30.]));
    assert_eq!(value["frames"][0]["joints"][0]["target"], 10.);
    assert_eq!(value["frames"][0]["joints"][0]["max_effort"], 5.);
    assert_eq!(value["frames"][0]["joints"][0]["motor_effort"], Value::Null);
    assert_eq!(value["parts"][1]["mass_kg"], 1.);
    report.frames[0].joints[0].motor_effort = Some(f64::NAN);
    assert!(matches!(
        simulation.motion_recording(&report),
        Err(Error::Invalid(_))
    ));
    Ok(())
}
