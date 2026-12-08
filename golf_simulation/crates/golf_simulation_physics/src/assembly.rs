/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use rapier3d_f64::parry::query::ShapeCastOptions;
use rapier3d_f64::parry::query::ShapeCastStatus;
use rapier3d_f64::parry::query::cast_shapes;
use rapier3d_f64::prelude::Pose;
use rapier3d_f64::prelude::Vector;

use crate::Error;
use crate::METRES_PER_MM;
use crate::PartPose;
use crate::Result;
use crate::Simulation;
use crate::simulation::Component;

/// One straight move of one part, for [`Simulation::check_assembly`].
#[derive(Clone, Debug)]
pub struct Insertion {
    /// The name of the part that moves.
    pub part: String,
    /// A straight displacement in world coordinates. Rotation stays fixed.
    pub displacement_mm: [f64; 3],
    /// Required separation from every other part throughout the move. Touching this boundary blocks
    /// the step.
    pub clearance_mm: f64,
}

/// Where an assembly move is first blocked.
#[derive(Clone, Debug)]
pub struct Obstruction {
    /// The index of the blocked move, from 0.
    pub step: usize,
    /// The moving part.
    pub part: String,
    /// The part that blocks it.
    pub obstacle: String,
    /// How far along the move the part gets before it comes within the clearance, from 0 to 1.
    /// 0 when one part starts inside the other.
    pub path_fraction: f64,
}

/// Every part's pose after some fraction of one assembly move.
#[derive(Clone, Debug)]
pub struct AssemblyFrame {
    /// The index of the move, from 0. The initial frame has step 0 and fraction 0.
    pub step: usize,
    /// How far along the move the part is, from 0 to 1.
    pub path_fraction: f64,
    /// Each part's pose, by name in sorted order.
    pub parts: Vec<PartPose>,
}

impl AssemblyFrame {
    fn new(step: usize, path_fraction: f64, poses: &BTreeMap<String, Pose>) -> Result<Self> {
        Ok(Self {
            step,
            path_fraction,
            parts: poses
                .iter()
                .map(|(name, pose)| PartPose::from_solver(name, *pose))
                .collect::<Result<_>>()?,
        })
    }
}

/// The result of [`Simulation::check_assembly`].
#[derive(Clone, Debug)]
pub struct AssemblyReport {
    /// The number of moves completed before the first obstruction, or all of them.
    pub completed_steps: usize,
    /// The first obstruction, or `None` when every move is clear.
    pub obstruction: Option<Obstruction>,
    /// Initial placement, followed by each completed move or the first obstruction. Interpolate
    /// translations for playback.
    pub frames: Vec<AssemblyFrame>,
}

impl AssemblyReport {
    /// Checks that every move is clear.
    ///
    /// # Errors
    ///
    /// [`Error::AssemblyBlocked`] with the obstruction.
    pub fn check_clear(&self) -> Result<()> {
        if let Some(hit) = &self.obstruction {
            return Err(Error::AssemblyBlocked {
                step: hit.step,
                part: hit.part.clone(),
                obstacle: hit.obstacle.clone(),
                fraction: hit.path_fraction,
            });
        }
        Ok(())
    }
}

impl Simulation {
    /// Checks ordered straight moves without changing the simulation. Each completed move changes
    /// the geometry for subsequent checks.
    /// Other parts stay fixed. This checks geometric access, not insertion force, friction, or
    /// joint constraints.
    ///
    /// Each move sweeps the part's CAD surface mesh along the whole path, start and end
    /// included. The check stops at the first obstruction.
    ///
    /// # Errors
    ///
    /// - [`Error::UnknownPart`] when a move names no part.
    /// - [`Error::Invalid`] when a displacement is not finite or a clearance is negative or not
    ///   finite.
    /// - [`Error::UnsupportedQuery`] or [`Error::InconclusiveQuery`] when the sweep cannot decide
    ///   whether a move is clear.
    /// - [`Error::Meshing`] when a pose is not a valid
    ///   [`Location`](golf::modelling_api::Location).
    pub fn check_assembly(&self, steps: &[Insertion]) -> Result<AssemblyReport> {
        let mut poses = self
            .parts
            .iter()
            .map(|(name, part)| (name.clone(), *self.world.bodies[part.handle].position()))
            .collect::<BTreeMap<_, _>>();
        let mut report = AssemblyReport {
            completed_steps: 0,
            obstruction: None,
            frames: vec![AssemblyFrame::new(0, 0., &poses)?],
        };
        for (step, insertion) in steps.iter().enumerate() {
            let moving = self.component(&insertion.part)?;
            let displacement = Vector::from_array(insertion.displacement_mm) * METRES_PER_MM;
            if !displacement.is_finite()
                || !insertion.clearance_mm.is_finite()
                || insertion.clearance_mm < 0.
            {
                return Err(Error::Invalid("insertion displacement or clearance"));
            }
            let position = *poses.get(&insertion.part).ok_or(Error::MissingHandle)?;
            let mut obstruction: Option<Obstruction> = None;
            for (name, other) in &self.parts {
                if *name == insertion.part {
                    continue;
                }
                let other_position = poses.get(name).ok_or(Error::MissingHandle)?;
                if moving.contains_vertex(&position, other, other_position)?
                    || other.contains_vertex(other_position, moving, &position)?
                {
                    obstruction = Some(Obstruction {
                        step,
                        part: insertion.part.clone(),
                        obstacle: name.clone(),
                        path_fraction: 0.,
                    });
                    break;
                }
                let hit = cast_shapes(
                    &position,
                    displacement,
                    moving.surface.as_ref(),
                    poses.get(name).ok_or(Error::MissingHandle)?,
                    Vector::ZERO,
                    other.surface.as_ref(),
                    ShapeCastOptions {
                        max_time_of_impact: 1.,
                        target_distance: insertion.clearance_mm * METRES_PER_MM,
                        ..Default::default()
                    },
                )
                .map_err(|_| Error::UnsupportedQuery)?;
                if let Some(hit) = hit {
                    if matches!(
                        hit.status,
                        ShapeCastStatus::Failed | ShapeCastStatus::OutOfIterations
                    ) {
                        return Err(Error::InconclusiveQuery);
                    }
                    if !hit.time_of_impact.is_finite() {
                        return Err(Error::InconclusiveQuery);
                    }
                    if obstruction
                        .as_ref()
                        .is_none_or(|previous| hit.time_of_impact < previous.path_fraction)
                    {
                        obstruction = Some(Obstruction {
                            step,
                            part: insertion.part.clone(),
                            obstacle: name.clone(),
                            path_fraction: hit.time_of_impact,
                        });
                    }
                }
            }
            let fraction = obstruction.as_ref().map_or(1., |hit| hit.path_fraction);
            let mut end = position;
            end.translation += displacement * fraction;
            poses.insert(insertion.part.clone(), end);
            report
                .frames
                .push(AssemblyFrame::new(step, fraction, &poses)?);
            if obstruction.is_some() {
                report.obstruction = obstruction;
                break;
            }
            report.completed_steps += 1;
        }
        Ok(report)
    }
}

impl Component {
    pub(crate) fn contains_vertex(
        &self,
        position: &Pose,
        other: &Self,
        other_position: &Pose,
    ) -> Result<bool> {
        let mesh = other.surface.as_trimesh().ok_or(Error::MissingHandle)?;
        Ok(mesh.vertices().iter().any(|point| {
            self.surface
                .contains_point(position, other_position.transform_point(*point))
        }))
    }
}
