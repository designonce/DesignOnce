/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_bind_macro::class;
#[cfg(feature = "python")]
use golf_simulation::physics as sim;

#[cfg(feature = "python")]
use crate::api;

#[cfg(feature = "python")]
mod types {
    pub use golf_simulation::physics::Body as SimulationBody;
    pub use golf_simulation::physics::Collision as SimulationCollision;
    pub use golf_simulation::physics::Frame as MotionFrame;
    pub use golf_simulation::physics::Insertion as SimulationInsertion;
    pub use golf_simulation::physics::Joint as SimulationJoint;
    pub use golf_simulation::physics::Motor as SimulationMotor;
    pub use golf_simulation::physics::Obstruction as AssemblyObstruction;
    pub use golf_simulation::physics::Settings as SimulationSettings;
}

#[cfg(feature = "python")]
fn error(error: sim::Error) -> api::ModelError {
    if let sim::Error::Meshing(error) = error {
        return error;
    }
    let kind = match &error {
        sim::Error::Invalid(_) | sim::Error::DuplicateName(_) => api::ErrorKind::InvalidArgument,
        sim::Error::UnknownPart(_) | sim::Error::UnknownJoint(_) => api::ErrorKind::NotFound,
        sim::Error::UnsupportedQuery => api::ErrorKind::Unsupported,
        _ => api::ErrorKind::Failed,
    };
    api::ModelError::new(kind, "simulation", error.to_string())
}

#[class(wraps = sim::Settings, python_only)]
impl SimulationSettings {
    #[bind(constructor)]
    fn new(
        #[bind(default = 1. / 240.)] timestep_seconds: f64,
        #[bind(default = golf::modelling_api::Vector3::ZERO)]
        gravity_mm_s2: golf::modelling_api::Vector3,
    ) -> types::SimulationSettings {
        sim::Settings {
            timestep_seconds,
            gravity_mm_s2: gravity_mm_s2.to_array(),
            ..Default::default()
        }
    }
    fn with_meshing(&self, chord_mm: f64, angle_degrees: f64) -> types::SimulationSettings {
        sim::Settings {
            chord_mm,
            angle_degrees,
            ..self.clone()
        }
    }
    fn with_contact_error(&self, contact_error_mm: f64) -> types::SimulationSettings {
        sim::Settings {
            contact_error_mm,
            ..self.clone()
        }
    }
}

#[class(wraps = sim::Body, python_only)]
impl SimulationBody {
    fn fixed() -> types::SimulationBody {
        sim::Body::Fixed
    }
    fn dynamic(mass_kg: f64) -> types::SimulationBody {
        sim::Body::Dynamic { mass_kg }
    }
}

#[class(wraps = sim::Joint, python_only)]
impl SimulationJoint {
    fn revolute(
        axis: &api::Axis,
        minimum_degrees: f64,
        maximum_degrees: f64,
    ) -> types::SimulationJoint {
        sim::Joint::Revolute {
            axis: *axis,
            limits_degrees: [minimum_degrees, maximum_degrees],
        }
    }
    fn prismatic(axis: &api::Axis, minimum_mm: f64, maximum_mm: f64) -> types::SimulationJoint {
        sim::Joint::Prismatic {
            axis: *axis,
            limits_mm: [minimum_mm, maximum_mm],
        }
    }
}

#[class(wraps = sim::Motor, python_only)]
impl SimulationMotor {
    #[bind(constructor)]
    fn new(
        max_effort: f64,
        #[bind(default = 5.)] response_hz: f64,
        #[bind(default = 1.)] damping_ratio: f64,
    ) -> types::SimulationMotor {
        sim::Motor {
            max_effort,
            response_hz,
            damping_ratio,
        }
    }
}

#[class(wraps = sim::Insertion, python_only)]
impl SimulationInsertion {
    #[bind(constructor)]
    fn new(
        part: String,
        displacement_mm: golf::modelling_api::Vector3,
        #[bind(default = 0.)] clearance_mm: f64,
    ) -> types::SimulationInsertion {
        sim::Insertion {
            part,
            displacement_mm: displacement_mm.to_array(),
            clearance_mm,
        }
    }
}

#[class(wraps = sim::Simulation, mutable, python_only)]
impl Simulation {
    #[bind(constructor)]
    fn new(settings: Option<&types::SimulationSettings>) -> api::Result<sim::Simulation> {
        sim::Simulation::new(settings.cloned().unwrap_or_default()).map_err(error)
    }
    fn add_part(
        &mut self,
        name: String,
        part: &api::Part,
        body: &types::SimulationBody,
        location: Option<&api::Location>,
        #[bind(default = "automatic".into())] collision_shape: String,
    ) -> api::Result<()> {
        let shape = match collision_shape.as_str() {
            "automatic" => sim::CollisionShape::Automatic,
            "convex_hull" => sim::CollisionShape::ConvexHull,
            "convex_decomposition" => sim::CollisionShape::ConvexDecomposition,
            _ => return Err(error(sim::Error::Invalid("collision shape"))),
        };
        self.add_part_with_shape(
            &name,
            part,
            *body,
            location.copied().unwrap_or(api::Location::IDENTITY),
            shape,
        )
        .map_err(error)
    }
    fn part(&self, name: String) -> api::Result<api::Part> {
        self.part(&name).map_err(error)
    }
    fn add_joint(
        &mut self,
        name: String,
        parent: String,
        child: String,
        joint: &types::SimulationJoint,
    ) -> api::Result<()> {
        self.add_joint(&name, &parent, &child, *joint)
            .map_err(error)
    }
    fn drive_joint(
        &mut self,
        name: String,
        target: f64,
        motor: &types::SimulationMotor,
    ) -> api::Result<()> {
        self.drive_joint(&name, target, *motor).map_err(error)
    }
    fn allow_contact(&mut self, first: String, second: String) -> api::Result<()> {
        self.allow_contact(&first, &second).map_err(error)
    }
    fn frame(&self) -> api::Result<types::MotionFrame> {
        self.frame().map_err(error)
    }
    fn run_for(&mut self, seconds: f64) -> api::Result<sim::MotionReport> {
        self.run_for(seconds).map_err(error)
    }
    fn check_assembly(
        &self,
        steps: Vec<types::SimulationInsertion>,
    ) -> api::Result<sim::AssemblyReport> {
        self.check_assembly(&steps).map_err(error)
    }
    /// JSON for CinemaJS loadSimulation, including the CAD geometry and recorded motion.
    fn motion_recording(&self, report: &sim::MotionReport) -> api::Result<String> {
        self.motion_recording(report).map_err(error)
    }
    fn assembly_recording(
        &self,
        report: &sim::AssemblyReport,
        #[bind(default = 1.)] seconds_per_step: f64,
    ) -> api::Result<String> {
        self.assembly_recording(report, seconds_per_step)
            .map_err(error)
    }
}

#[class(wraps = sim::MotionReport, mutable, python_only)]
impl MotionReport {
    /// Appends a consecutive segment without duplicate boundary samples.
    fn append(&mut self, next: &sim::MotionReport) -> api::Result<()> {
        self.append(next.clone()).map_err(error)
    }

    fn frames(&self) -> Vec<types::MotionFrame> {
        self.frames.clone()
    }
    fn collisions(&self) -> Vec<types::SimulationCollision> {
        self.collisions.clone()
    }
    fn check_no_collisions(&self) -> api::Result<()> {
        self.check_no_collisions().map_err(error)
    }
    fn check_joint_position(&self, name: String, target: f64, tolerance: f64) -> api::Result<()> {
        self.check_joint_position(&name, target, tolerance)
            .map_err(error)
    }
}

#[class(wraps = sim::AssemblyReport, python_only)]
impl AssemblyReport {
    fn completed_steps(&self) -> usize {
        self.completed_steps
    }
    fn obstruction(&self) -> Option<types::AssemblyObstruction> {
        self.obstruction.clone()
    }
    fn frames(&self) -> Vec<sim::AssemblyFrame> {
        self.frames.clone()
    }
    fn check_clear(&self) -> api::Result<()> {
        self.check_clear().map_err(error)
    }
}

#[class(wraps = sim::Frame, python_only)]
impl MotionFrame {
    fn time_seconds(&self) -> f64 {
        self.time_seconds
    }
    fn parts(&self) -> Vec<sim::PartPose> {
        self.parts.clone()
    }
    fn joints(&self) -> Vec<sim::JointPosition> {
        self.joints.clone()
    }
}

#[class(wraps = sim::AssemblyFrame, python_only)]
impl AssemblyFrame {
    fn step(&self) -> usize {
        self.step
    }
    fn path_fraction(&self) -> f64 {
        self.path_fraction
    }
    fn parts(&self) -> Vec<sim::PartPose> {
        self.parts.clone()
    }
}

#[class(wraps = sim::PartPose, python_only)]
impl PartPose {
    fn name(&self) -> String {
        self.name.clone()
    }
    fn location(&self) -> api::Location {
        self.location
    }
}

#[class(wraps = sim::JointPosition, python_only)]
impl JointPosition {
    fn name(&self) -> String {
        self.name.clone()
    }
    fn position(&self) -> f64 {
        self.position
    }
    fn target(&self) -> Option<f64> {
        self.target
    }
    fn max_effort(&self) -> Option<f64> {
        self.max_effort
    }
    fn response_hz(&self) -> Option<f64> {
        self.response_hz
    }
    fn damping_ratio(&self) -> Option<f64> {
        self.damping_ratio
    }
    fn motor_effort(&self) -> Option<f64> {
        self.motor_effort
    }
    fn anchor_mm(&self) -> (f64, f64, f64) {
        self.anchor_mm.into()
    }
    fn axis(&self) -> (f64, f64, f64) {
        self.axis.into()
    }
    fn kind(&self) -> String {
        match self.kind {
            sim::JointKind::Revolute => "revolute",
            sim::JointKind::Prismatic => "prismatic",
        }
        .into()
    }
}

#[class(wraps = sim::Collision, python_only)]
impl SimulationCollision {
    fn time_seconds(&self) -> f64 {
        self.time_seconds
    }
    fn first(&self) -> String {
        self.first.clone()
    }
    fn second(&self) -> String {
        self.second.clone()
    }
}

#[class(wraps = sim::Obstruction, python_only)]
impl AssemblyObstruction {
    fn step(&self) -> usize {
        self.step
    }
    fn part(&self) -> String {
        self.part.clone()
    }
    fn obstacle(&self) -> String {
        self.obstacle.clone()
    }
    fn path_fraction(&self) -> f64 {
        self.path_fraction
    }
}
