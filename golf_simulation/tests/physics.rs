/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Contract: golf_simulation/CONTRACT.md, assembly procedures and jointed motion.
use golf::geometry::Axis;
use golf::modelling_api::Location;
use golf::modelling_api::Part;
use golf_simulation::physics::*;

#[test]
fn insertion_detects_an_obstacle_between_clear_endpoints() -> Result<()> {
    const FRACTION_ROUNDING: f64 = 1e-8;
    const FIRST_CONTACT: f64 = 18.5 / 40.;
    let peg = Part::cuboid(2., 2., 10., None)?;
    let wall = Part::cuboid(1., 20., 20., None)?;
    let mut simulation = Simulation::default();
    simulation.add_part_with_shape(
        "peg",
        &peg,
        Body::Fixed,
        Location::translation(-20., 0., 0.)?,
        CollisionShape::ConvexHull,
    )?;
    simulation.add_part_with_shape(
        "wall",
        &wall,
        Body::Fixed,
        Location::IDENTITY,
        CollisionShape::ConvexHull,
    )?;
    let report = simulation.check_assembly(&[Insertion {
        part: "peg".into(),
        displacement_mm: [40., 0., 0.],
        clearance_mm: 0.,
    }])?;
    assert_eq!(report.completed_steps, 0);
    let hit = report
        .obstruction
        .as_ref()
        .expect("the peg crosses the wall");
    assert_eq!(hit.obstacle, "wall");
    assert!((hit.path_fraction - FIRST_CONTACT).abs() <= FRACTION_ROUNDING);
    assert!(matches!(
        report.check_clear(),
        Err(Error::AssemblyBlocked { step: 0, .. })
    ));
    assert_eq!(simulation.frame()?.parts[0].location.position().x, -20.);
    Ok(())
}

#[test]
fn assembly_order_changes_whether_the_procedure_is_possible() -> Result<()> {
    let peg = Part::cuboid(2., 2., 10., None)?;
    let wall = Part::cuboid(1., 20., 20., None)?;
    let mut simulation = Simulation::default();
    simulation.add_part(
        "peg",
        &peg,
        Body::Fixed,
        Location::translation(-20., 0., 0.)?,
    )?;
    simulation.add_part("wall", &wall, Body::Fixed, Location::IDENTITY)?;
    let move_wall = Insertion {
        part: "wall".into(),
        displacement_mm: [0., 30., 0.],
        clearance_mm: 0.1,
    };
    let insert_peg = Insertion {
        part: "peg".into(),
        displacement_mm: [40., 0., 0.],
        clearance_mm: 0.1,
    };
    let clear = simulation.check_assembly(&[move_wall.clone(), insert_peg.clone()])?;
    clear.check_clear()?;
    assert_eq!(clear.completed_steps, 2);
    assert_eq!(clear.frames.len(), 3);
    let blocked = simulation.check_assembly(&[insert_peg, move_wall])?;
    assert!(matches!(
        blocked.check_clear(),
        Err(Error::AssemblyBlocked { step: 0, .. })
    ));
    Ok(())
}

#[test]
fn insertion_clearance_is_a_design_requirement() -> Result<()> {
    let peg = Part::cuboid(2., 2., 2., None)?;
    let wall = Part::cuboid(20., 2., 20., None)?;
    let mut simulation = Simulation::default();
    simulation.add_part_with_shape(
        "peg",
        &peg,
        Body::Fixed,
        Location::translation(-20., 0., 0.)?,
        CollisionShape::ConvexHull,
    )?;
    simulation.add_part_with_shape(
        "wall",
        &wall,
        Body::Fixed,
        Location::translation(0., 3., 0.)?,
        CollisionShape::ConvexHull,
    )?;
    let mut insertion = Insertion {
        part: "peg".into(),
        displacement_mm: [40., 0., 0.],
        clearance_mm: 0.5,
    };
    simulation
        .check_assembly(std::slice::from_ref(&insertion))?
        .check_clear()?;
    insertion.clearance_mm = 1.1;
    assert!(matches!(
        simulation.check_assembly(&[insertion])?.check_clear(),
        Err(Error::AssemblyBlocked { .. })
    ));
    Ok(())
}

#[test]
fn robot_hinge_reaches_a_commanded_angle_and_records_cad_poses() -> Result<()> {
    let base = Part::cuboid(5., 5., 5., None)?;
    let arm = Part::cuboid(80., 5., 5., None)?;
    let mut simulation = Simulation::default();
    simulation.add_part("base", &base, Body::Fixed, Location::IDENTITY)?;
    simulation.add_part(
        "arm",
        &arm,
        Body::Dynamic { mass_kg: 0.2 },
        Location::translation(50., 0., 0.)?,
    )?;
    simulation.add_joint(
        "shoulder",
        "base",
        "arm",
        Joint::Revolute {
            axis: Axis::Z,
            limits_degrees: [-90., 90.],
        },
    )?;
    simulation.drive_joint("shoulder", 60., Motor::new(10.))?;
    let report = simulation.run_for(2.)?;
    report.check_joint_position("shoulder", 60., 0.1)?;
    report.check_no_collisions()?;
    assert_eq!(report.frames.len(), 481);
    assert_eq!(
        report
            .frames
            .last()
            .expect("motion records its final frame")
            .time_seconds,
        2.
    );
    let final_arm = &report.frames.last().expect("final frame").parts[0];
    assert_eq!(final_arm.name, "arm");
    const POSITION_TOLERANCE_MM: f64 = 0.1;
    assert!((final_arm.location.position().x - 25.).abs() <= POSITION_TOLERANCE_MM);
    assert!(matches!(
        report.check_joint_position("shoulder", -60., 0.1),
        Err(Error::TargetNotReached { .. })
    ));
    assert!(matches!(
        simulation.drive_joint("shoulder", 100., Motor::new(10.)),
        Err(Error::Invalid(_))
    ));
    Ok(())
}

#[test]
fn slider_moves_in_millimetres_and_an_obstacle_causes_a_failed_target_check() -> Result<()> {
    let base = Part::cuboid(5., 5., 5., None)?;
    let carriage = Part::cuboid(5., 5., 5., None)?;
    let mut simulation = Simulation::default();
    simulation.add_part("base", &base, Body::Fixed, Location::IDENTITY)?;
    simulation.add_part(
        "carriage",
        &carriage,
        Body::Dynamic { mass_kg: 1. },
        Location::translation(10., 0., 0.)?,
    )?;
    simulation.add_joint(
        "slide",
        "base",
        "carriage",
        Joint::Prismatic {
            axis: Axis::X,
            limits_mm: [0., 50.],
        },
    )?;
    simulation.drive_joint("slide", 20., Motor::new(100.))?;
    let clear = simulation.run_for(1.)?;
    clear.check_joint_position("slide", 20., 0.1)?;
    clear.check_no_collisions()?;
    simulation.add_part(
        "stop",
        &base,
        Body::Fixed,
        Location::translation(40., 0., 0.)?,
    )?;
    simulation.drive_joint("slide", 45., Motor::new(100.))?;
    let blocked = simulation.run_for(1.)?;
    assert!(matches!(
        blocked.check_joint_position("slide", 45., 0.1),
        Err(Error::TargetNotReached { .. })
    ));
    assert!(matches!(
        blocked.check_no_collisions(),
        Err(Error::Collision { .. })
    ));
    Ok(())
}

#[test]
fn collisions_are_reported_initially_and_contact_permissions_are_explicit() -> Result<()> {
    let part = Part::cuboid(10., 10., 10., None)?;
    let mut simulation = Simulation::default();
    simulation.add_part("fixture", &part, Body::Fixed, Location::IDENTITY)?;
    simulation.add_part(
        "workpiece",
        &part,
        Body::Fixed,
        Location::translation(5., 0., 0.)?,
    )?;
    let report = simulation.run_for(0.001)?;
    assert!(matches!(
        report.check_no_collisions(),
        Err(Error::Collision {
            time_seconds: 0.,
            ..
        })
    ));
    simulation.allow_contact("workpiece", "fixture")?;
    simulation.run_for(0.001)?.check_no_collisions()?;
    Ok(())
}

#[test]
fn invalid_inputs_fail_without_adding_parts() -> Result<()> {
    let empty = Part::from_part(golf::part::Part::new().expect("empty kernel part"))?;
    let mut simulation = Simulation::default();
    assert!(matches!(
        simulation.add_part("empty", &empty, Body::Fixed, Location::IDENTITY),
        Err(Error::CollisionShape)
    ));
    let part = Part::cuboid(5., 5., 5., None)?;
    assert!(matches!(
        simulation.add_part(
            "bad_mass",
            &part,
            Body::Dynamic { mass_kg: f64::NAN },
            Location::IDENTITY
        ),
        Err(Error::Invalid(_))
    ));
    assert_eq!(simulation.frame()?.parts.len(), 0);
    assert!(matches!(
        simulation.run_for(f64::INFINITY),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        Simulation::new(Settings {
            timestep_seconds: 0.,
            ..Default::default()
        }),
        Err(Error::Invalid(_))
    ));
    Ok(())
}

#[test]
fn a_pin_can_pass_through_a_cad_hole_with_the_default_collision_model() -> Result<()> {
    let mut plate = Part::cuboid(20., 20., 5., None)?;
    plate.cut(&Part::cuboid(6., 6., 10., None)?)?;
    let pin = Part::cuboid(2., 2., 10., None)?;
    let insertion = Insertion {
        part: "pin".into(),
        displacement_mm: [0., 0., -40.],
        clearance_mm: 0.2,
    };
    let mut assembly = Simulation::default();
    assembly.add_part("plate", &plate, Body::Fixed, Location::IDENTITY)?;
    assembly.add_part(
        "pin",
        &pin,
        Body::Fixed,
        Location::translation(0., 0., 20.)?,
    )?;
    assembly
        .check_assembly(std::slice::from_ref(&insertion))?
        .check_clear()?;
    let mut hull_assembly = Simulation::default();
    hull_assembly.add_part_with_shape(
        "plate",
        &plate,
        Body::Fixed,
        Location::IDENTITY,
        CollisionShape::ConvexHull,
    )?;
    hull_assembly.add_part(
        "pin",
        &pin,
        Body::Fixed,
        Location::translation(0., 0., 20.)?,
    )?;
    hull_assembly.check_assembly(&[insertion])?.check_clear()?;
    Ok(())
}

#[test]
fn assembly_rejects_a_part_already_inside_solid_material() -> Result<()> {
    let fixture = Part::cuboid(20., 20., 20., None)?;
    let pin = Part::cuboid(2., 2., 2., None)?;
    let mut simulation = Simulation::default();
    simulation.add_part("fixture", &fixture, Body::Fixed, Location::IDENTITY)?;
    simulation.add_part("pin", &pin, Body::Fixed, Location::IDENTITY)?;
    let report = simulation.check_assembly(&[Insertion {
        part: "pin".into(),
        displacement_mm: [0., 0., 30.],
        clearance_mm: 0.,
    }])?;
    let hit = report
        .obstruction
        .expect("the pin starts inside the fixture material");
    assert_eq!(hit.path_fraction, 0.);
    assert_eq!(hit.obstacle, "fixture");
    Ok(())
}

#[test]
fn a_slow_millimetre_scale_motor_does_not_sleep_before_reaching_its_target() -> Result<()> {
    let cube = Part::cuboid(2., 2., 2., None)?;
    let mut simulation = Simulation::default();
    simulation.add_part("base", &cube, Body::Fixed, Location::IDENTITY)?;
    simulation.add_part(
        "slider",
        &cube,
        Body::Dynamic { mass_kg: 0.1 },
        Location::translation(10., 0., 0.)?,
    )?;
    simulation.add_joint(
        "slide",
        "base",
        "slider",
        Joint::Prismatic {
            axis: Axis::X,
            limits_mm: [0., 20.],
        },
    )?;
    simulation.drive_joint(
        "slide",
        10.,
        Motor {
            max_effort: 1.,
            response_hz: 0.5,
            damping_ratio: 1.,
        },
    )?;
    let motion = simulation.run_for(4.)?;
    motion.check_joint_position("slide", 10., 0.01)?;
    motion.check_no_collisions()?;
    Ok(())
}

#[test]
fn joint_loads_balance_gravity_and_use_the_short_final_step() -> Result<()> {
    let cube = Part::cuboid(2., 2., 2., None)?;
    let mut simulation = Simulation::new(Settings {
        gravity_mm_s2: [0., 0., -9810.],
        ..Settings::default()
    })?;
    simulation.add_part("base", &cube, Body::Fixed, Location::IDENTITY)?;
    simulation.add_part(
        "load",
        &cube,
        Body::Dynamic { mass_kg: 1. },
        Location::translation(10., 0., 0.)?,
    )?;
    simulation.add_joint(
        "lift",
        "base",
        "load",
        Joint::Prismatic {
            axis: Axis::Z.moved(Location::translation(10., 0., 0.)?.pose()),
            limits_mm: [-20., 20.],
        },
    )?;
    simulation.drive_joint(
        "lift",
        0.,
        Motor {
            max_effort: 20.,
            response_hz: 20.,
            damping_ratio: 1.,
        },
    )?;
    assert_eq!(simulation.frame()?.joints[0].motor_effort, None);
    let report = simulation.run_for(2.001)?;
    const FORCE_ERROR_N: f64 = 0.01;
    for frame in [
        report.frames.last().expect("final recorded frame").clone(),
        simulation.frame()?,
    ] {
        let joint = &frame.joints[0];
        assert!((joint.motor_effort.expect("measured motor force") - 9.81).abs() < FORCE_ERROR_N);

        assert_eq!(joint.target, Some(0.));
        assert_eq!(joint.max_effort, Some(20.));
    }
    Ok(())
}

#[test]
fn rotary_motor_telemetry_preserves_torque_units_and_direction() -> Result<()> {
    let cube = Part::cuboid(20., 20., 20., None)?;
    let mut simulation = Simulation::default();
    simulation.add_part(
        "base",
        &cube,
        Body::Fixed,
        Location::translation(-50., 0., 0.)?,
    )?;
    simulation.add_part(
        "rotor",
        &cube,
        Body::Dynamic { mass_kg: 1. },
        Location::IDENTITY,
    )?;
    simulation.add_joint(
        "hinge",
        "base",
        "rotor",
        Joint::Revolute {
            axis: Axis::Z,
            limits_degrees: [-90., 90.],
        },
    )?;
    simulation.drive_joint(
        "hinge",
        30.,
        Motor {
            max_effort: 0.01,
            response_hz: 100.,
            damping_ratio: 1.,
        },
    )?;
    let report = simulation.run_for(0.01)?;
    let joint = &report.frames.last().expect("final frame").joints[0];
    const TORQUE_ROUNDING_NM: f64 = 1e-12;
    assert!(
        (joint.motor_effort.expect("motor torque") - 0.01).abs() < TORQUE_ROUNDING_NM,
        "{joint:?}"
    );
    assert!(joint.position > 0.);
    Ok(())
}
