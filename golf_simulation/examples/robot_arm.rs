/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::geometry::Axis;
use golf::modelling_api::Location;
use golf::modelling_api::Part;
use golf_simulation::physics::Body;
use golf_simulation::physics::CollisionShape;
use golf_simulation::physics::Joint;
use golf_simulation::physics::MotionReport;
use golf_simulation::physics::Motor;
use golf_simulation::physics::Result;
use golf_simulation::physics::Settings;
use golf_simulation::physics::Simulation;

const SHOULDER: &str = "shoulder";
const ELBOW: &str = "elbow";
const WRIST: &str = "wrist";
const LIFT: &str = "lift";
const UPPER_LENGTH_MM: f64 = 180.;
const FOREARM_LENGTH_MM: f64 = 150.;
const WRIST_X_MM: f64 = UPPER_LENGTH_MM + FOREARM_LENGTH_MM;
const SHOULDER_Z_MM: f64 = 120.;
const ELBOW_Z_MM: f64 = 150.;
const WRIST_LIMIT_DEGREES: f64 = 90.;
const LIFT_TRAVEL_MM: f64 = 60.;
/// Interval between motor targets along each smooth motion.
const COMMAND_INTERVAL_SECONDS: f64 = 1. / 60.;
/// Time at the final target before checking each motion phase.
const SETTLE_SECONDS: f64 = 1.;

/// Maximum final rotary position error for each motion phase.
const ANGULAR_TOLERANCE_DEGREES: f64 = 0.5;
/// Maximum final slider position error for each motion phase.
const LINEAR_TOLERANCE_MM: f64 = 0.5;

trait RigidBody {
    fn name(&self) -> &str;
    fn part(&self) -> &Part;
    fn mass_kg(&self) -> f64;
}

/// A solid link with circular bearing housings at both ends, in source CAD coordinates.
fn link(length: f64, radius: f64, height: f64, x: f64, z: f64) -> Result<Part> {
    let mut part = Part::cuboid(
        length,
        2. * radius,
        height,
        Some(&Location::translation(x + length / 2., 0., z)?),
    )?;
    for end in [x, x + length] {
        part.fuse(&Part::cylinder(
            radius,
            height,
            Some(&Location::translation(end, 0., z)?),
        )?)?;
    }
    Ok(part)
}

struct Base(Part);

impl RigidBody for Base {
    fn name(&self) -> &str {
        "base"
    }

    fn part(&self) -> &Part {
        &self.0
    }

    fn mass_kg(&self) -> f64 {
        20.
    }
}
impl Base {
    fn new() -> Result<Self> {
        let mut part = Part::cylinder(55., 10., Some(&Location::translation(0., 0., 5.)?))?;
        part.fuse(&Part::cylinder(
            26.,
            88.,
            Some(&Location::translation(0., 0., 50.)?),
        )?)?;
        part.fuse(&Part::cylinder(
            34.,
            16.,
            Some(&Location::translation(0., 0., 98.)?),
        )?)?;
        part.cut(&Part::cylinder(
            23.,
            140.,
            Some(&Location::translation(0., 0., 70.)?),
        )?)?;
        for x in [-34., 34.] {
            for y in [-34., 34.] {
                part.cut(&Part::cylinder(
                    3.5,
                    14.,
                    Some(&Location::translation(x, y, 5.)?),
                )?)?;
            }
        }
        Ok(Self(part))
    }
}

struct Upper(Part);

impl RigidBody for Upper {
    fn name(&self) -> &str {
        "upper_arm"
    }

    fn part(&self) -> &Part {
        &self.0
    }

    fn mass_kg(&self) -> f64 {
        2.
    }
}

impl Upper {
    fn new() -> Result<Self> {
        let mut part = link(UPPER_LENGTH_MM, 20., 24., 0., SHOULDER_Z_MM)?;
        part.fuse(&Part::cylinder(
            26.,
            24.,
            Some(&Location::translation(0., 0., SHOULDER_Z_MM)?),
        )?)?;
        part.fuse(&Part::cylinder(
            28.,
            30.,
            Some(&Location::translation(UPPER_LENGTH_MM, 0., 123.)?),
        )?)?;

        Ok(Self(part))
    }
}

struct Gripper(Part);

impl RigidBody for Gripper {
    fn name(&self) -> &str {
        "gripper"
    }

    fn part(&self) -> &Part {
        &self.0
    }

    fn mass_kg(&self) -> f64 {
        0.1
    }
}
impl Gripper {
    fn new() -> Result<Self> {
        let mut part = Part::cuboid(
            36.,
            62.,
            20.,
            Some(&Location::translation(WRIST_X_MM, 0., 126.)?),
        )?;
        part.fuse(&Part::cylinder(
            16.,
            20.,
            Some(&Location::translation(WRIST_X_MM, 0., 128.)?),
        )?)?;
        Ok(Self(part))
    }
}

struct Forearm(Part);

impl RigidBody for Forearm {
    fn name(&self) -> &str {
        "forearm"
    }

    fn part(&self) -> &Part {
        &self.0
    }

    fn mass_kg(&self) -> f64 {
        2.
    }
}

impl Forearm {
    fn new() -> Result<Self> {
        let mut part = link(FOREARM_LENGTH_MM, 18., 20., UPPER_LENGTH_MM, ELBOW_Z_MM)?;
        part.fuse(&Part::cylinder(
            22.,
            20.,
            Some(&Location::translation(UPPER_LENGTH_MM, 0., ELBOW_Z_MM)?),
        )?)?;

        Ok(Self(part))
    }
}

#[derive(Clone, Copy)]
enum Side {
    Left,
    Right,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Self::Left => "left_finger",
            Self::Right => "right_finger",
        }
    }

    fn y_mm(self) -> f64 {
        match self {
            Self::Left => 23.,
            Self::Right => -23.,
        }
    }

    fn target_mm(self, closure_mm: f64) -> f64 {
        match self {
            Self::Left => -closure_mm,
            Self::Right => closure_mm,
        }
    }
}

struct Finger {
    part: Part,
    side: Side,
}

impl RigidBody for Finger {
    fn name(&self) -> &str {
        self.side.name()
    }

    fn part(&self) -> &Part {
        &self.part
    }

    fn mass_kg(&self) -> f64 {
        0.1
    }
}

impl Finger {
    fn new(side: Side) -> Result<Self> {
        let y = side.y_mm();
        let mut part = Part::cuboid(
            12.,
            8.,
            40.,
            Some(&Location::translation(WRIST_X_MM, y, 94.)?),
        )?;
        part.fuse(&Part::cuboid(
            24.,
            8.,
            8.,
            Some(&Location::translation(WRIST_X_MM + 6., y, 78.)?),
        )?)?;
        Ok(Self { part, side })
    }
}

#[derive(Clone, Copy, Default)]
struct ArmPose {
    shoulder_degrees: f64,
    elbow_degrees: f64,
    closure_mm: f64,
    lift_mm: f64,
}

impl ArmPose {
    fn interpolate(self, target: Self, fraction: f64) -> Self {
        let fraction = fraction.clamp(0., 1.);
        let eased = fraction * fraction * (3. - 2. * fraction);
        let blend = |start, end| start + (end - start) * eased;
        Self {
            shoulder_degrees: blend(self.shoulder_degrees, target.shoulder_degrees),
            elbow_degrees: blend(self.elbow_degrees, target.elbow_degrees),
            closure_mm: blend(self.closure_mm, target.closure_mm),
            lift_mm: blend(self.lift_mm, target.lift_mm),
        }
    }

    fn commands(self) -> [Command; 6] {
        [
            Command::rotary(SHOULDER, self.shoulder_degrees, 40.),
            Command::rotary(ELBOW, self.elbow_degrees, 18.),
            Command::rotary(WRIST, -self.shoulder_degrees - self.elbow_degrees, 3.),
            Command::finger(Side::Left, self.closure_mm),
            Command::finger(Side::Right, self.closure_mm),
            Command {
                joint: LIFT,
                target: self.lift_mm,
                motor: Motor {
                    max_effort: 200.,
                    response_hz: 50.,
                    damping_ratio: 1.,
                },
                tolerance: LINEAR_TOLERANCE_MM,
            },
        ]
    }
}

struct Command {
    joint: &'static str,
    target: f64,
    motor: Motor,
    tolerance: f64,
}

impl Command {
    fn rotary(joint: &'static str, target_degrees: f64, max_torque_nm: f64) -> Self {
        Self {
            joint,
            target: target_degrees,
            motor: Motor {
                max_effort: max_torque_nm,
                response_hz: if joint == ELBOW { 4. } else { 30. },
                damping_ratio: 1.,
            },
            tolerance: ANGULAR_TOLERANCE_DEGREES,
        }
    }

    fn finger(side: Side, closure_mm: f64) -> Self {
        Self {
            joint: side.name(),
            target: side.target_mm(closure_mm),
            motor: Motor {
                max_effort: 15.,
                response_hz: 100.,
                damping_ratio: 1.,
            },
            tolerance: LINEAR_TOLERANCE_MM,
        }
    }
}

struct MotionStep {
    pose: ArmPose,
    seconds: f64,
}

struct Robot {
    sim: Simulation,
    pose: ArmPose,
}

impl Robot {
    fn new() -> Result<Self> {
        let base = Base::new()?;
        let upper = Upper::new()?;
        let forearm = Forearm::new()?;
        let gripper = Gripper::new()?;
        let fingers = [Finger::new(Side::Left)?, Finger::new(Side::Right)?];
        let mut robot = Self {
            sim: Simulation::new(Settings {
                gravity_mm_s2: [0., 0., -9810.],
                ..Settings::default()
            })?,
            pose: ArmPose::default(),
        };
        robot
            .sim
            .add_part(base.name(), base.part(), Body::Fixed, Location::IDENTITY)?;
        robot
            .add_body(&upper)?
            .add_body(&forearm)?
            .add_body(&gripper)?;
        robot.sim.add_part_with_shape(
            "lift_carriage",
            &Part::cylinder(22., 90., Some(&Location::translation(0., 0., 61.)?))?,
            Body::Dynamic { mass_kg: 2. },
            Location::IDENTITY,
            CollisionShape::ConvexHull,
        )?;
        for finger in &fingers {
            robot.add_body(finger)?;
            robot.sim.add_joint(
                finger.name(),
                gripper.name(),
                finger.name(),
                Joint::Prismatic {
                    axis: Axis::Y
                        .moved(Location::translation(WRIST_X_MM, finger.side.y_mm(), 114.)?.pose()),
                    limits_mm: [-10., 10.],
                },
            )?;
        }
        robot.sim.add_joint(
            SHOULDER,
            "lift_carriage",
            upper.name(),
            Joint::Revolute {
                axis: Axis::Z.moved(Location::translation(0., 0., SHOULDER_Z_MM)?.pose()),
                limits_degrees: [-100., 100.],
            },
        )?;
        robot.sim.add_joint(
            ELBOW,
            upper.name(),
            forearm.name(),
            Joint::Revolute {
                axis: Axis::Z.moved(Location::translation(UPPER_LENGTH_MM, 0., ELBOW_Z_MM)?.pose()),
                limits_degrees: [-120., 120.],
            },
        )?;
        robot.sim.add_joint(
            WRIST,
            forearm.name(),
            gripper.name(),
            Joint::Revolute {
                axis: Axis::Z.moved(Location::translation(WRIST_X_MM, 0., ELBOW_Z_MM)?.pose()),
                limits_degrees: [-WRIST_LIMIT_DEGREES, WRIST_LIMIT_DEGREES],
            },
        )?;
        robot.sim.add_joint(
            LIFT,
            base.name(),
            "lift_carriage",
            Joint::Prismatic {
                axis: Axis::Z.moved(Location::translation(0., 0., SHOULDER_Z_MM)?.pose()),
                limits_mm: [0., LIFT_TRAVEL_MM],
            },
        )?;
        robot.sim.add_part_with_shape(
            "floor",
            &Part::cuboid(
                900.,
                800.,
                10.,
                Some(&Location::translation(100., 0., -5.)?),
            )?,
            Body::Fixed,
            Location::IDENTITY,
            CollisionShape::ConvexHull,
        )?;
        robot.sim.add_part_with_shape(
            "pickup_stand",
            &Part::cuboid(
                14.,
                14.,
                82.,
                Some(&Location::translation(WRIST_X_MM, 0., 41.)?),
            )?,
            Body::Fixed,
            Location::IDENTITY,
            CollisionShape::ConvexHull,
        )?;
        robot.sim.add_part_with_shape(
            "box",
            &Part::cuboid(
                20.,
                24.,
                24.,
                Some(&Location::translation(WRIST_X_MM, 0., 94.)?),
            )?,
            Body::Dynamic { mass_kg: 0.05 },
            Location::IDENTITY,
            CollisionShape::ConvexHull,
        )?;
        Ok(robot)
    }

    fn add_body(&mut self, body: &impl RigidBody) -> Result<&mut Self> {
        self.sim.add_part_with_shape(
            body.name(),
            body.part(),
            Body::Dynamic {
                mass_kg: body.mass_kg(),
            },
            Location::IDENTITY,
            CollisionShape::ConvexHull,
        )?;
        Ok(self)
    }

    fn move_to(&mut self, pose: ArmPose, seconds: f64) -> Result<MotionReport> {
        let ramp_seconds = (seconds - SETTLE_SECONDS).max(COMMAND_INTERVAL_SECONDS);
        let steps = (seconds / COMMAND_INTERVAL_SECONDS).ceil() as usize;
        let motion = (0..steps).try_fold(
            MotionReport {
                frames: Vec::new(),
                collisions: Vec::new(),
            },
            |mut recording, step| -> Result<_> {
                let elapsed = ((step + 1) as f64 * COMMAND_INTERVAL_SECONDS).min(seconds);
                let target_pose = self.pose.interpolate(pose, elapsed / ramp_seconds);
                target_pose.commands().iter().try_for_each(|command| {
                    // The wrist can reach its stop before it can preserve the gripper orientation.
                    let target = if command.joint == WRIST {
                        command
                            .target
                            .clamp(-WRIST_LIMIT_DEGREES, WRIST_LIMIT_DEGREES)
                    } else {
                        command.target
                    };
                    self.sim.drive_joint(command.joint, target, command.motor)
                })?;
                let duration =
                    COMMAND_INTERVAL_SECONDS.min(seconds - step as f64 * COMMAND_INTERVAL_SECONDS);
                recording.append(self.sim.run_for(duration)?)?;
                Ok(recording)
            },
        )?;
        self.pose = pose;
        // Keep failed engineering checks visible without preventing playback of the failure.
        if let Err(error) = motion.check_no_collisions() {
            eprintln!("{error}");
        }
        pose.commands().iter().for_each(|command| {
            if let Err(error) =
                motion.check_joint_position(command.joint, command.target, command.tolerance)
            {
                eprintln!("{error}");
            }
        });
        Ok(motion)
    }

    fn run_cycle(&mut self) -> Result<MotionReport> {
        let pickup = ArmPose::default();
        let transfer = ArmPose {
            shoulder_degrees: -35.,
            elbow_degrees: -90.,
            closure_mm: 8.,
            lift_mm: 40.,
        };
        let steps = [
            MotionStep {
                pose: ArmPose {
                    closure_mm: 8.,
                    ..pickup
                },
                seconds: 2.,
            },
            MotionStep {
                pose: ArmPose {
                    closure_mm: 8.,
                    lift_mm: 40.,
                    ..pickup
                },
                seconds: 2.,
            },
            MotionStep {
                pose: transfer,
                seconds: 4.,
            },
            MotionStep {
                pose: ArmPose {
                    closure_mm: 0.,
                    ..transfer
                },
                seconds: 4.,
            },
        ];
        steps.into_iter().try_fold(
            MotionReport {
                frames: Vec::new(),
                collisions: Vec::new(),
            },
            |mut recording, step| {
                recording.append(self.move_to(step.pose, step.seconds)?)?;
                Ok(recording)
            },
        )
    }
}

fn main() -> Result<()> {
    let mut robot = Robot::new()?;
    let recording = robot.run_cycle()?;
    println!("{}", robot.sim.motion_recording(&recording)?);
    Ok(())
}
