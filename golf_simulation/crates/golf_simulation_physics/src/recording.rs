/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use golf::modelling_api::Group;
use golf::modelling_api::Member;
use serde_json::Value;
use serde_json::json;

use crate::AssemblyReport;
use crate::Error;
use crate::MotionReport;
use crate::PartPose;
use crate::Result;
use crate::Simulation;

impl Simulation {
    /// A versioned Cinema JS recording, as JSON, of `report`: each part's geometry, the poses,
    /// joint values and collision markers.
    ///
    /// # Errors
    ///
    /// - [`Error::Invalid`] when the report's frames are not in time order, are empty, have
    ///   values that are not finite, or do not hold exactly this simulation's parts.
    /// - [`Error::UnknownPart`] when a frame names a part this simulation does not have.
    /// - [`Error::Meshing`] when golf cannot export a part's geometry.
    /// - [`Error::Recording`] when the JSON cannot be written.
    pub fn motion_recording(&self, report: &MotionReport) -> Result<String> {
        let frames = report
            .frames
            .iter()
            .map(|frame| {
                for joint in &frame.joints {
                    if !joint.position.is_finite()
                        || joint
                            .anchor_mm
                            .iter()
                            .chain(joint.axis.iter())
                            .any(|v| !v.is_finite())
                        || [
                            joint.target,
                            joint.max_effort,
                            joint.response_hz,
                            joint.damping_ratio,
                            joint.motor_effort,
                        ]
                        .into_iter()
                        .flatten()
                        .any(|v| !v.is_finite())
                    {
                        return Err(Error::Invalid("recorded joint telemetry"));
                    }
                }
                Ok(json!({
                    "time_seconds": frame.time_seconds,
                    "parts": self.recorded_poses(&frame.parts)?,
                    "joints": frame.joints.iter().map(|joint| json!({
                        "name": joint.name, "position": joint.position,
                        "anchor_mm": joint.anchor_mm, "axis": joint.axis,
                        "target": joint.target, "max_effort": joint.max_effort,
                        "response_hz": joint.response_hz, "damping_ratio": joint.damping_ratio,
                        "motor_effort": joint.motor_effort,
                        "kind": match joint.kind {
                            crate::JointKind::Revolute => "revolute",
                            crate::JointKind::Prismatic => "prismatic",
                        },
                    })).collect::<Vec<_>>(),
                }))
            })
            .collect::<Result<Vec<_>>>()?;
        let events = report
            .collisions
            .iter()
            .map(|collision| {
                json!({
                    "time_seconds": collision.time_seconds,
                    "parts": [&collision.first, &collision.second],
                    "message": format!("{} collided with {}", collision.first, collision.second),
                })
            })
            .collect::<Vec<_>>();
        self.recording("motion", frames, events)
    }

    /// A versioned Cinema JS recording, as JSON, of `report`, with the obstruction as an event.
    ///
    /// Assembly playback uses `seconds_per_step` for a full insertion, scaled by the completed
    /// fraction.
    ///
    /// # Errors
    ///
    /// - [`Error::Invalid`] when `seconds_per_step` is not positive and finite, or the report's
    ///   frames are not valid for this simulation.
    /// - [`Error::UnknownPart`] when a frame names a part this simulation does not have.
    /// - [`Error::Meshing`] when golf cannot export a part's geometry.
    /// - [`Error::Recording`] when the JSON cannot be written.
    pub fn assembly_recording(
        &self,
        report: &AssemblyReport,
        seconds_per_step: f64,
    ) -> Result<String> {
        if !seconds_per_step.is_finite() || seconds_per_step <= 0. {
            return Err(Error::Invalid("assembly playback duration"));
        }
        let frames = report
            .frames
            .iter()
            .map(|frame| {
                Ok(json!({
                    "time_seconds": (frame.step as f64 + frame.path_fraction) * seconds_per_step,
                    "parts": self.recorded_poses(&frame.parts)?,
                    "joints": [],
                }))
            })
            .collect::<Result<Vec<_>>>()?;
        let events = report.obstruction.iter().map(|hit| json!({
            "time_seconds": (hit.step as f64 + hit.path_fraction) * seconds_per_step,
            "parts": [&hit.part, &hit.obstacle],
            "message": format!("Step {}: {} blocked by {}", hit.step, hit.part, hit.obstacle),
        })).collect::<Vec<_>>();
        self.recording("assembly", frames, events)
    }

    fn recorded_poses(&self, poses: &[PartPose]) -> Result<Vec<Value>> {
        let names = poses
            .iter()
            .map(|pose| pose.name.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        if poses.len() != self.parts.len() || names.len() != poses.len() {
            return Err(Error::Invalid("recording part set"));
        }
        poses
            .iter()
            .map(|pose| {
                if !self.parts.contains_key(&pose.name) {
                    return Err(Error::UnknownPart(pose.name.clone()));
                }
                let location = pose.location.pose();
                Ok(json!({
                    "name": pose.name,
                    "position_mm": pose.location.position().to_array(),
                    "rotation_xyzw": location.rotation().to_array(),
                }))
            })
            .collect()
    }

    fn recording(&self, kind: &str, frames: Vec<Value>, events: Vec<Value>) -> Result<String> {
        if frames.is_empty() {
            return Err(Error::Invalid("recording frames"));
        }
        let mut previous = 0.;
        for frame in &frames {
            let time = frame["time_seconds"]
                .as_f64()
                .ok_or(Error::Invalid("recording time"))?;
            if time < previous
                || frame["joints"]
                    .as_array()
                    .is_none_or(|joints| joints.iter().any(|joint| !joint["position"].is_number()))
            {
                return Err(Error::Invalid("recording frame"));
            }
            previous = time;
        }
        let start = frames[0]["time_seconds"]
            .as_f64()
            .ok_or(Error::Invalid("recording time"))?;
        for event in &events {
            let time = event["time_seconds"]
                .as_f64()
                .ok_or(Error::Invalid("recording event time"))?;
            if time < start
                || time > previous
                || event["parts"].as_array().is_none_or(|names| {
                    names.iter().any(|name| {
                        name.as_str()
                            .is_none_or(|name| !self.parts.contains_key(name))
                    })
                })
            {
                return Err(Error::Invalid("recording event"));
            }
        }
        let parts = self
            .parts
            .iter()
            .map(|(name, part)| {
                let group = Group {
                    name: name.clone(),
                    members: vec![Member::Part(std::sync::Arc::new(part.part.snapshot()))],
                };
                let transfer = part.transfer_occurrences.export(
                    &group,
                    self.settings.chord_mm,
                    self.settings.angle_degrees,
                    None,
                )?;
                let body = &self.world.bodies[part.handle];
                Ok(json!({"name": name, "transfer": STANDARD.encode(transfer),
                    "body": if body.is_dynamic() { "dynamic" } else { "fixed" },
                    "mass_kg": if body.is_dynamic() { Some(body.mass()) } else { None },
                }))
            })
            .collect::<Result<Vec<_>>>()?;
        let joints = self
            .joints
            .iter()
            .map(|(name, joint)| {
                json!({
                    "name": name, "parent": joint.parent_name, "child": joint.child_name,
                    "limits": joint.limits,
                    "kind": match joint.kind {
                        crate::JointKind::Revolute => "revolute",
                        crate::JointKind::Prismatic => "prismatic",
                    },
                })
            })
            .collect::<Vec<_>>();
        Ok(serde_json::to_string(&json!({
            "version": 1, "kind": kind, "parts": parts, "frames": frames, "events": events,
            "joints": joints,
            "settings": { "gravity_mm_s2": self.settings.gravity_mm_s2,
                "timestep_seconds": self.settings.timestep_seconds },
        }))?)
    }
}
