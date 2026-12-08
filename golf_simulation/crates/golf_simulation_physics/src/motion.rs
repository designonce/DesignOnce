/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api::Location;
use rapier3d_f64::parry::query::intersection_test;
use rapier3d_f64::prelude::JointAxis;
use rapier3d_f64::prelude::Pose;
use rapier3d_f64::prelude::Vector;

use crate::Error;
use crate::JointKind;
use crate::METRES_PER_MM;
use crate::Result;
use crate::Simulation;

const MAX_RECORDED_STEPS: usize = 1_000_000;

/// Where one part is at one time.
#[derive(Clone, Debug)]
pub struct PartPose {
    /// The part's name.
    pub name: String,
    /// Transforms the source part in CAD coordinates, in millimetres.
    pub location: Location,
}

impl PartPose {
    pub(crate) fn from_solver(name: &str, mut pose: Pose) -> Result<Self> {
        pose.translation /= METRES_PER_MM;
        Ok(Self {
            name: name.into(),
            location: Location::from_pose(pose)?,
        })
    }
}

/// One joint's state at one time. The motor fields are `None` when the joint has no motor.
#[derive(Clone, Debug)]
pub struct JointPosition {
    /// The joint's name.
    pub name: String,
    /// Whether the joint turns or slides.
    pub kind: JointKind,
    /// Degrees for hinges, millimetres for sliders, relative to the initial assembly.
    pub position: f64,
    /// A point on the joint's axis, in millimetres in world coordinates.
    pub anchor_mm: [f64; 3],
    /// The joint's axis direction in world coordinates, a unit vector.
    pub axis: [f64; 3],
    /// The motor's target, in degrees or millimetres.
    pub target: Option<f64>,
    /// The motor's [`max_effort`](crate::Motor::max_effort).
    pub max_effort: Option<f64>,
    /// The motor's [`response_hz`](crate::Motor::response_hz).
    pub response_hz: Option<f64>,
    /// The motor's [`damping_ratio`](crate::Motor::damping_ratio).
    pub damping_ratio: Option<f64>,
    /// Signed motor effort on the child along the joint axis, in N m for hinges or N for sliders.
    pub motor_effort: Option<f64>,
}

/// Every part's pose and every joint's position at one time.
#[derive(Clone, Debug)]
pub struct Frame {
    /// The simulation's time, in seconds.
    pub time_seconds: f64,
    /// Each part's pose, by name in sorted order.
    pub parts: Vec<PartPose>,
    /// Each joint's position, by name in sorted order.
    pub joints: Vec<JointPosition>,
}

/// Two parts that overlap, or that the solver pushed apart, at one frame.
#[derive(Clone, Debug)]
pub struct Collision {
    /// The frame's time, in seconds.
    pub time_seconds: f64,
    /// The name of the part that sorts first.
    pub first: String,
    /// The name of the other part.
    pub second: String,
}

/// Includes the initial frame and each completed integration step. Collisions are checked at these
/// frames.
#[derive(Clone, Debug)]
pub struct MotionReport {
    /// The frames in time order.
    pub frames: Vec<Frame>,
    /// The collisions at each frame, in time order, leaving out pairs that
    /// [`Simulation::allow_contact`] allows.
    pub collisions: Vec<Collision>,
}

impl MotionReport {
    /// Appends a consecutive segment, omitting its duplicate boundary frame and collision samples.
    /// Nonempty segments must meet at the same time.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when this report's last frame and `next`'s first frame have different
    /// times.
    pub fn append(&mut self, next: Self) -> Result<()> {
        let boundary = self.frames.last().map(|frame| frame.time_seconds);
        if let (Some(time), Some(first)) = (boundary, next.frames.first())
            && time != first.time_seconds
        {
            return Err(Error::Invalid("motion segments must meet at the same time"));
        }
        self.frames.extend(
            next.frames
                .into_iter()
                .skip(usize::from(boundary.is_some())),
        );
        self.collisions.extend(
            next.collisions
                .into_iter()
                .filter(|collision| boundary.is_none_or(|time| collision.time_seconds > time)),
        );
        Ok(())
    }

    /// Checks that the report has no collisions.
    ///
    /// # Errors
    ///
    /// [`Error::Collision`] with the first collision.
    pub fn check_no_collisions(&self) -> Result<()> {
        if let Some(collision) = self.collisions.first() {
            return Err(Error::Collision {
                first: collision.first.clone(),
                second: collision.second.clone(),
                time_seconds: collision.time_seconds,
            });
        }
        Ok(())
    }

    /// Checks that joint `name`'s position in the last frame is within `tolerance` of `target`,
    /// in degrees for a hinge or millimetres for a slider.
    ///
    /// # Errors
    ///
    /// - [`Error::Invalid`] when `target` or `tolerance` is not finite, or `tolerance` is
    ///   negative.
    /// - [`Error::UnknownJoint`] when the last frame has no joint `name`, or the report has no
    ///   frames.
    /// - [`Error::NonFiniteState`] when the joint's position is not finite.
    /// - [`Error::TargetNotReached`] when the position is outside the tolerance.
    pub fn check_joint_position(&self, name: &str, target: f64, tolerance: f64) -> Result<()> {
        if !target.is_finite() || !tolerance.is_finite() || tolerance < 0. {
            return Err(Error::Invalid("joint assertion"));
        }
        let actual = self
            .frames
            .last()
            .and_then(|frame| frame.joints.iter().find(|joint| joint.name == name))
            .ok_or_else(|| Error::UnknownJoint(name.into()))?
            .position;
        if !actual.is_finite() {
            return Err(Error::NonFiniteState);
        }
        if (actual - target).abs() > tolerance {
            return Err(Error::TargetNotReached {
                name: name.into(),
                actual,
                target,
                tolerance,
            });
        }
        Ok(())
    }
}

impl Simulation {
    /// Advances by `seconds`, with a shorter final step when needed. Records at most one million
    /// steps per call.
    ///
    /// The report has the frame at the start and one after each step, with the collisions at
    /// each.
    ///
    /// # Errors
    ///
    /// - [`Error::Invalid`] when `seconds` is not positive and finite, or needs more than one
    ///   million steps.
    /// - [`Error::NonFiniteState`] when the simulation gives a value that is not finite.
    /// - [`Error::UnsupportedQuery`] when a collision check cannot compare two parts.
    /// - [`Error::Meshing`] when a pose is not a valid
    ///   [`Location`](golf::modelling_api::Location).
    pub fn run_for(&mut self, seconds: f64) -> Result<MotionReport> {
        let steps = (seconds / self.settings.timestep_seconds).ceil();
        if !seconds.is_finite()
            || seconds <= 0.
            || !steps.is_finite()
            || steps > MAX_RECORDED_STEPS as f64
            || !(self.time + seconds).is_finite()
        {
            return Err(Error::Invalid("simulation duration"));
        }
        let start = self.time;
        let mut report = MotionReport {
            frames: vec![self.frame()?],
            collisions: self.collisions()?,
        };
        for step in 0..steps as usize {
            let elapsed = ((step + 1) as f64 * self.settings.timestep_seconds).min(seconds);
            let previous = step as f64 * self.settings.timestep_seconds;
            self.world.integration_parameters.dt = elapsed - previous;
            self.world.step();
            self.last_step_seconds = Some(elapsed - previous);
            self.time = start + elapsed;
            report.frames.push(self.frame()?);
            report.collisions.extend(self.collisions()?);
        }
        self.world.integration_parameters.dt = self.settings.timestep_seconds;
        Ok(report)
    }

    /// Every part's pose and every joint's position now.
    ///
    /// # Errors
    ///
    /// - [`Error::NonFiniteState`] when a pose, velocity or joint value is not finite.
    /// - [`Error::Meshing`] when a pose is not a valid
    ///   [`Location`](golf::modelling_api::Location).
    pub fn frame(&self) -> Result<Frame> {
        let parts = self
            .parts
            .iter()
            .map(|(name, part)| {
                let body = &self.world.bodies[part.handle];
                let pose = *body.position();
                if !golf::spaces::is_rigid(pose)
                    || !body.linvel().is_finite()
                    || !body.angvel().is_finite()
                {
                    return Err(Error::NonFiniteState);
                }
                PartPose::from_solver(name, pose)
            })
            .collect::<Result<Vec<_>>>()?;
        let joints = self
            .joints
            .iter()
            .map(|(name, connection)| {
                let joint = self
                    .world
                    .impulse_joints
                    .get(connection.handle)
                    .ok_or(Error::MissingHandle)?;
                let data = &joint.data;
                let parent = &self.world.bodies[connection.parent];
                let child = &self.world.bodies[connection.child];
                let position = match connection.kind {
                    JointKind::Revolute => data
                        .as_revolute()
                        .ok_or(Error::MissingHandle)?
                        .angle(parent.rotation(), child.rotation())
                        .to_degrees(),
                    JointKind::Prismatic => {
                        let first = parent.position() * data.local_frame1;
                        let second = child.position() * data.local_frame2;
                        (second.translation - first.translation).dot(first.rotation * Vector::X)
                            / METRES_PER_MM
                    }
                };
                if !position.is_finite() {
                    return Err(Error::NonFiniteState);
                }
                let axis = match connection.kind {
                    JointKind::Revolute => JointAxis::AngX,
                    JointKind::Prismatic => JointAxis::LinX,
                };
                let motor = data.motor(axis);
                let frame = parent.position() * data.local_frame1;
                let inv_dt = self
                    .last_step_seconds
                    .map(|dt| self.world.integration_parameters.num_solver_iterations as f64 / dt);
                let motor_effort = motor.zip(inv_dt).map(|(motor, dt)| -motor.impulse * dt);
                if motor_effort.is_some_and(|effort| !effort.is_finite()) {
                    return Err(Error::NonFiniteState);
                }
                Ok(JointPosition {
                    name: name.clone(),
                    kind: connection.kind,
                    position,
                    anchor_mm: (frame.translation / METRES_PER_MM).to_array(),
                    axis: (frame.rotation * Vector::X).to_array(),
                    target: motor.map(|motor| match connection.kind {
                        JointKind::Revolute => motor.target_pos.to_degrees(),
                        JointKind::Prismatic => motor.target_pos / METRES_PER_MM,
                    }),
                    max_effort: motor.map(|motor| motor.max_force),
                    response_hz: motor.map(|motor| motor.stiffness.sqrt() / std::f64::consts::TAU),
                    damping_ratio: motor.map(|motor| motor.damping / (2. * motor.stiffness.sqrt())),
                    motor_effort,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Frame {
            time_seconds: self.time,
            parts,
            joints,
        })
    }

    fn collisions(&self) -> Result<Vec<Collision>> {
        let parts = self.parts.iter().collect::<Vec<_>>();
        parts
            .iter()
            .enumerate()
            .try_fold(Vec::new(), |mut collisions, (index, (first, a))| {
                for (second, b) in &parts[index + 1..] {
                    if self
                        .allowed_contacts
                        .contains(&((*first).clone(), (*second).clone()))
                    {
                        continue;
                    }
                    let intersects = intersection_test(
                        self.world.bodies[a.handle].position(),
                        a.shape.as_ref(),
                        self.world.bodies[b.handle].position(),
                        b.shape.as_ref(),
                    )
                    .map_err(|_| Error::UnsupportedQuery)?;
                    if intersects.intersecting
                        || a.contains_vertex(
                            self.world.bodies[a.handle].position(),
                            b,
                            self.world.bodies[b.handle].position(),
                        )?
                        || b.contains_vertex(
                            self.world.bodies[b.handle].position(),
                            a,
                            self.world.bodies[a.handle].position(),
                        )?
                        || self
                            .world
                            .contact_pair(a.collider, b.collider)
                            .is_some_and(|pair| pair.total_impulse_magnitude() > 0.)
                    {
                        collisions.push(Collision {
                            time_seconds: self.time,
                            first: (*first).clone(),
                            second: (*second).clone(),
                        });
                    }
                }
                Ok(collisions)
            })
    }
}
