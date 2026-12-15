/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use golf::geometry::Axis;
use golf::modelling_api::GroupTransferOccurrences;
use golf::modelling_api::Location;
use golf::modelling_api::Part;
use rapier3d_f64::prelude::*;

use crate::CollisionShape;
use crate::Error;
use crate::METRES_PER_MM;
use crate::Result;

const MAX_MESH_ANGLE: f64 = 180.;
const DEFAULT_TIMESTEP: f64 = 1. / 240.;
const DEFAULT_CHORD_MM: f64 = 0.1;
const DEFAULT_ANGLE_DEGREES: f64 = 10.;
const DEFAULT_CONTACT_ERROR_MM: f64 = 0.01;
const DEFAULT_RESPONSE_HZ: f64 = 5.;
/// Constraint solver iterations per step for articulated mechanisms.
const SOLVER_ITERATIONS: usize = 16;

/// The settings of a [`Simulation`]. The default has a timestep of 1/240 s, no gravity, a chord
/// tolerance of 0.1 mm, an angle tolerance of 10 degrees and a contact error of 0.01 mm.
#[derive(Clone, Debug)]
pub struct Settings {
    /// The simulation step, in seconds; positive.
    pub timestep_seconds: f64,
    /// Gravity in world coordinates, in mm/s²; finite.
    pub gravity_mm_s2: [f64; 3],
    /// How far a part's mesh may be from its surface, in millimetres; positive.
    pub chord_mm: f64,
    /// The largest angle, in degrees, a mesh normal may turn across a facet; above 0 and at most
    /// 180.
    pub angle_degrees: f64,
    /// The overlap of touching parts the contact solver allows, in millimetres; positive.
    pub contact_error_mm: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            timestep_seconds: DEFAULT_TIMESTEP,
            gravity_mm_s2: [0.; 3],
            chord_mm: DEFAULT_CHORD_MM,
            angle_degrees: DEFAULT_ANGLE_DEGREES,
            contact_error_mm: DEFAULT_CONTACT_ERROR_MM,
        }
    }
}

/// Whether a part moves in the simulation.
#[derive(Clone, Copy, Debug)]
pub enum Body {
    /// The part stays where it was added.
    Fixed,
    /// Forces, contacts and joints move the part.
    Dynamic {
        /// The part's mass, in kilograms; positive.
        mass_kg: f64,
    },
}

/// Whether a joint turns or slides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointKind {
    /// A hinge that turns about its axis; positions in degrees.
    Revolute,
    /// A slider that moves along its axis; positions in millimetres.
    Prismatic,
}

/// A joint between two parts, for [`Simulation::add_joint`].
///
/// Axes are in world coordinates at creation. The initial relative placement is the joint's zero
/// position. Limits are `[lower, upper]` with lower < upper, and include 0.
#[derive(Clone, Copy, Debug)]
pub enum Joint {
    /// A hinge. Limits must stay strictly inside -180 to 180 degrees.
    Revolute {
        /// The hinge line, in millimetres in world coordinates.
        axis: Axis,
        /// The lowest and highest angles, in degrees.
        limits_degrees: [f64; 2],
    },
    /// A slider.
    Prismatic {
        /// The direction of travel, in world coordinates.
        axis: Axis,
        /// The lowest and highest positions, in millimetres.
        limits_mm: [f64; 2],
    },
}

/// A motor that drives a joint to a target position, as a damped spring with an effort limit.
#[derive(Clone, Copy, Debug)]
pub struct Motor {
    /// Maximum torque in N m for a hinge, or force in N for a slider.
    pub max_effort: f64,
    /// The spring's natural frequency, in hertz; positive.
    pub response_hz: f64,
    /// The damping as a fraction of critical damping; positive. 1 is critically damped.
    pub damping_ratio: f64,
}

impl Motor {
    /// A motor with `max_effort` (N m for a hinge, N for a slider), a 5 Hz response and critical
    /// damping.
    pub fn new(max_effort: f64) -> Self {
        Self {
            max_effort,
            response_hz: DEFAULT_RESPONSE_HZ,
            damping_ratio: 1.,
        }
    }
}

pub(crate) struct Component {
    pub handle: RigidBodyHandle,
    pub collider: ColliderHandle,
    pub shape: SharedShape,
    pub surface: SharedShape,
    pub part: Part,
    // Each component has its own one-part display tree across recording exports.
    pub transfer_occurrences: GroupTransferOccurrences,
}

pub(crate) struct Connection {
    pub handle: ImpulseJointHandle,
    pub parent: RigidBodyHandle,
    pub parent_name: String,
    pub child_name: String,
    pub child: RigidBodyHandle,
    pub kind: JointKind,
    pub limits: [f64; 2],
}

/// A physics scene of named golf parts and the joints between them, at one time.
///
/// Add parts with [`add_part`](Self::add_part), joints with [`add_joint`](Self::add_joint), set
/// targets with [`drive_joint`](Self::drive_joint), then simulate with
/// [`run_for`](Self::run_for) or check assembly moves with
/// [`check_assembly`](Self::check_assembly). The default has the default [`Settings`].
pub struct Simulation {
    pub(crate) settings: Settings,
    pub(crate) world: PhysicsWorld,
    pub(crate) parts: BTreeMap<String, Component>,
    pub(crate) joints: BTreeMap<String, Connection>,
    pub(crate) allowed_contacts: BTreeSet<(String, String)>,
    pub(crate) time: f64,
    pub(crate) last_step_seconds: Option<f64>,
}

impl Default for Simulation {
    fn default() -> Self {
        Self::with_settings(Settings::default())
    }
}

impl Simulation {
    /// An empty simulation with `settings`.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when a setting is out of the range its field gives.
    pub fn new(settings: Settings) -> Result<Self> {
        if !settings.timestep_seconds.is_finite()
            || settings.timestep_seconds <= 0.
            || !settings.chord_mm.is_finite()
            || settings.chord_mm <= 0.
            || !settings.angle_degrees.is_finite()
            || settings.angle_degrees <= 0.
            || settings.angle_degrees > MAX_MESH_ANGLE
            || !settings.contact_error_mm.is_finite()
            || settings.contact_error_mm <= 0.
            || settings.gravity_mm_s2.iter().any(|v| !v.is_finite())
        {
            return Err(Error::Invalid("simulation settings"));
        }
        Ok(Self::with_settings(settings))
    }

    fn with_settings(settings: Settings) -> Self {
        let mut world = PhysicsWorld::new();
        world.gravity = Vector::from_array(settings.gravity_mm_s2) * METRES_PER_MM;
        world.integration_parameters.dt = settings.timestep_seconds;
        world.integration_parameters.num_solver_iterations = SOLVER_ITERATIONS;
        world.integration_parameters.normalized_allowed_linear_error =
            settings.contact_error_mm * METRES_PER_MM;
        Self {
            settings,
            world,
            parts: BTreeMap::new(),
            joints: BTreeMap::new(),
            allowed_contacts: BTreeSet::new(),
            time: 0.,
            last_step_seconds: None,
        }
    }

    /// Adds a closed `part` named `name`, moved by `location` from its CAD coordinates.
    ///
    /// Fixed parts collide with their CAD surface mesh; dynamic parts with a convex decomposition
    /// ([`CollisionShape::Automatic`]).
    ///
    /// # Errors
    ///
    /// As [`add_part_with_shape`](Self::add_part_with_shape).
    pub fn add_part(
        &mut self,
        name: &str,
        part: &Part,
        body: Body,
        location: Location,
    ) -> Result<()> {
        self.add_part_with_shape(name, part, body, location, CollisionShape::default())
    }

    /// Adds a closed `part` named `name`, moved by `location` from its CAD coordinates, with the
    /// collision shape `collision_shape`.
    ///
    /// # Errors
    ///
    /// - [`Error::Invalid`] when `name` is empty or a dynamic body's mass is not positive and
    ///   finite.
    /// - [`Error::DuplicateName`] when a part already has `name`.
    /// - [`Error::Meshing`] when golf cannot mesh `part` as a closed solid.
    /// - [`Error::CollisionShape`] when the mesh gives no solid collision shape.
    pub fn add_part_with_shape(
        &mut self,
        name: &str,
        part: &Part,
        body: Body,
        location: Location,
        collision_shape: CollisionShape,
    ) -> Result<()> {
        if name.is_empty() {
            return Err(Error::Invalid("part name"));
        }
        if self.parts.contains_key(name) {
            return Err(Error::DuplicateName(name.into()));
        }
        let builder = match body {
            Body::Fixed => RigidBodyBuilder::fixed(),
            Body::Dynamic { mass_kg } => {
                if !mass_kg.is_finite() || mass_kg <= 0. {
                    return Err(Error::Invalid("mass_kg"));
                }
                RigidBodyBuilder::dynamic()
                    .can_sleep(false)
                    .ccd_enabled(true)
            }
        };
        let (shape, surface) =
            collision_shape.build(part, &self.settings, matches!(body, Body::Dynamic { .. }))?;
        let mut pose = *location.pose().raw();
        pose.translation *= METRES_PER_MM;
        let mut collider = ColliderBuilder::new(shape.clone());
        if let Body::Dynamic { mass_kg } = body {
            collider = collider.mass(mass_kg);
        }
        let (handle, collider) = self.world.insert(builder.pose(pose), collider);
        self.parts.insert(
            name.into(),
            Component {
                handle,
                collider,
                shape,
                surface,
                part: part.snapshot(),
                transfer_occurrences: GroupTransferOccurrences::default(),
            },
        );
        Ok(())
    }

    /// The part named `name`, as it was added, in its CAD coordinates.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownPart`] when no part has `name`.
    pub fn part(&self, name: &str) -> Result<Part> {
        Ok(self.component(name)?.part.snapshot())
    }

    pub(crate) fn component(&self, name: &str) -> Result<&Component> {
        self.parts
            .get(name)
            .ok_or_else(|| Error::UnknownPart(name.into()))
    }

    /// Allows this pair in motion reports. Physical contact response remains enabled; assembly
    /// checks still check the pair.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownPart`] when either name is not a part.
    pub fn allow_contact(&mut self, first: &str, second: &str) -> Result<()> {
        self.component(first)?;
        self.component(second)?;
        self.allowed_contacts.insert(if first < second {
            (first.into(), second.into())
        } else {
            (second.into(), first.into())
        });
        Ok(())
    }

    /// Adds a joint named `name` between two parts, at their current placement as its zero
    /// position. At least one of the parts must be dynamic.
    ///
    /// # Errors
    ///
    /// - [`Error::Invalid`] when `name` is empty, `parent` and `child` are the same part, neither
    ///   is dynamic, or the axis or limits are not valid (see [`Joint`]).
    /// - [`Error::DuplicateName`] when a joint already has `name`.
    /// - [`Error::UnknownPart`] when `parent` or `child` is not a part.
    pub fn add_joint(&mut self, name: &str, parent: &str, child: &str, joint: Joint) -> Result<()> {
        if name.is_empty() {
            return Err(Error::Invalid("joint name"));
        }
        if self.joints.contains_key(name) {
            return Err(Error::DuplicateName(name.into()));
        }
        if parent == child {
            return Err(Error::Invalid("joint must connect distinct parts"));
        }
        let parent_name = parent.to_owned();
        let child_name = child.to_owned();
        let parent = self.component(parent)?.handle;
        let child = self.component(child)?.handle;
        if !self.world.bodies[parent].is_dynamic() && !self.world.bodies[child].is_dynamic() {
            return Err(Error::Invalid("joint requires a dynamic part"));
        }
        let (axis, limits, kind, mask, free_axis) = match joint {
            Joint::Revolute {
                axis,
                limits_degrees,
            } => {
                if limits_degrees[0] <= -MAX_MESH_ANGLE || limits_degrees[1] >= MAX_MESH_ANGLE {
                    return Err(Error::Invalid(
                        "hinge limits must lie inside -180 to 180 degrees",
                    ));
                }
                (
                    axis,
                    limits_degrees,
                    JointKind::Revolute,
                    JointAxesMask::LOCKED_REVOLUTE_AXES,
                    JointAxis::AngX,
                )
            }
            Joint::Prismatic { axis, limits_mm } => (
                axis,
                limits_mm,
                JointKind::Prismatic,
                JointAxesMask::LOCKED_PRISMATIC_AXES,
                JointAxis::LinX,
            ),
        };
        if limits.iter().any(|v| !v.is_finite())
            || limits[0] > 0.
            || limits[1] < 0.
            || limits[0] >= limits[1]
            || !axis.origin().is_finite()
            || !axis.direction().is_finite()
            || !axis.direction().is_normalized()
        {
            return Err(Error::Invalid(
                "joint axis or limits; limits must include the initial zero position",
            ));
        }
        let frame = Pose::from_parts(
            axis.origin() * METRES_PER_MM,
            Rotation::from_rotation_arc(Vector::X, axis.direction()),
        );
        let to_solver = |v: f64| match kind {
            JointKind::Revolute => v.to_radians(),
            JointKind::Prismatic => v * METRES_PER_MM,
        };
        let data = GenericJointBuilder::new(mask)
            .local_frame1(self.world.bodies[parent].position().inverse() * frame)
            .local_frame2(self.world.bodies[child].position().inverse() * frame)
            .limits(free_axis, limits.map(to_solver))
            .contacts_enabled(true)
            .build();
        let handle = self.world.insert_impulse_joint(parent, child, data);
        self.joints.insert(
            name.into(),
            Connection {
                handle,
                parent,
                parent_name,
                child_name,
                child,
                kind,
                limits,
            },
        );
        Ok(())
    }

    /// Drives joint `name` towards `target` with `motor`, from the next step on.
    ///
    /// Targets use degrees for hinges and millimetres for sliders.
    ///
    /// # Errors
    ///
    /// - [`Error::UnknownJoint`] when no joint has `name`.
    /// - [`Error::Invalid`] when `target` is outside the joint's limits or a [`Motor`] value is
    ///   not positive and finite.
    pub fn drive_joint(&mut self, name: &str, target: f64, motor: Motor) -> Result<()> {
        let connection = self
            .joints
            .get(name)
            .ok_or_else(|| Error::UnknownJoint(name.into()))?;
        if !target.is_finite()
            || target < connection.limits[0]
            || target > connection.limits[1]
            || !motor.max_effort.is_finite()
            || motor.max_effort <= 0.
            || !motor.response_hz.is_finite()
            || motor.response_hz <= 0.
            || !motor.damping_ratio.is_finite()
            || motor.damping_ratio <= 0.
        {
            return Err(Error::Invalid("motor target or settings"));
        }
        let frequency = std::f64::consts::TAU * motor.response_hz;
        let stiffness = frequency * frequency;
        let damping = 2. * motor.damping_ratio * frequency;
        if !stiffness.is_finite() || !damping.is_finite() {
            return Err(Error::Invalid("motor response"));
        }
        let (axis, target) = match connection.kind {
            JointKind::Revolute => (JointAxis::AngX, target.to_radians()),
            JointKind::Prismatic => (JointAxis::LinX, target * METRES_PER_MM),
        };
        let joint = self
            .world
            .impulse_joints
            .get_mut(connection.handle, true)
            .ok_or(Error::MissingHandle)?;
        joint
            .data
            .set_motor_model(axis, MotorModel::AccelerationBased)
            .set_motor_position(axis, target, stiffness, damping)
            .set_motor_max_force(axis, motor.max_effort);
        Ok(())
    }
}
