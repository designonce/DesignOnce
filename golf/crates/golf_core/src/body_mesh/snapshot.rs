/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;

use golf_spaces::Error;
use golf_spaces::RecordEventIndex;
use golf_spaces::RecordEventTable;
use golf_spaces::Toleranced;

use super::EdgePoints;
use super::FaceMeshes;
use super::Kept;
use crate::geometry::Entity;
use crate::mesh::Tolerance;
use crate::part::EdgeKey;
use crate::part::FaceKey;
use crate::part::MeshValue;
use crate::part::OperationError;
use crate::part::Part;

impl serde::Serialize for EdgePoints {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut events = RecordEventIndex::default();
        let points = SavedEdgePoints::capture(self, &mut events);
        serde::Serialize::serialize(&(points, events.into_table()), serializer)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedEdgePoints {
    tolerance: Tolerance,
    range: (f64, f64),
    points: Vec<f64>,
    error: Error,
    events: Vec<usize>,
}

impl SavedEdgePoints {
    fn capture(points: &EdgePoints, events: &mut RecordEventIndex) -> Self {
        Self {
            tolerance: points.tolerance,
            range: points.range,
            points: points.plan.value.clone(),
            error: points.plan.error,
            events: events.capture(&points.plan.record),
        }
    }

    fn restore(self, events: &RecordEventTable) -> Result<EdgePoints, OperationError> {
        Ok(EdgePoints {
            tolerance: self.tolerance,
            range: self.range,
            plan: Toleranced {
                value: self.points,
                error: self.error,
                record: events.restore(&self.events)?,
            },
        })
    }
}

/// The edge plans and face triangulations retained by this mesher.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct MeshCacheSnapshot {
    edges: Vec<(EdgeKey, [Option<SavedEdgePoints>; 2])>,
    faces: Vec<(FaceKey, Arc<Kept<FaceMeshes>>)>,
}

impl MeshCacheSnapshot {
    /// Adds `value`, the value this module keeps for `entity` (an edge's points or a face's
    /// meshes), to the snapshot, with its records' events saved in `events`.
    ///
    /// # Errors
    ///
    /// [`OperationError::UnsupportedSnapshotCache`] where `entity` is not an edge or a face, or
    /// `value` is not a value this module keeps for it.
    pub fn capture(
        &mut self,
        entity: Entity,
        value: MeshValue,
        events: &mut RecordEventIndex,
    ) -> Result<(), OperationError> {
        let unsupported = || OperationError::UnsupportedSnapshotCache(entity);
        match entity {
            Entity::Edge(key) => {
                let plans = value
                    .downcast::<Kept<EdgePoints>>()
                    .map_err(|_| unsupported())?;
                let saved = [&plans.base, &plans.refined].map(|plan| {
                    plan.as_deref()
                        .map(|plan| SavedEdgePoints::capture(plan, events))
                });
                self.edges.push((key, saved));
            }
            Entity::Face(key) => self
                .faces
                .push((key, value.downcast().map_err(|_| unsupported())?)),
            _ => return Err(unsupported()),
        }
        Ok(())
    }

    /// Puts the saved values into the [`MeshCache`](crate::part::MeshCache)s of `part`, a part
    /// read from the same saved data as the snapshot, where a cell is empty.
    pub fn restore(self, part: &Part, events: &RecordEventTable) -> Result<(), OperationError> {
        for (key, plans) in self.edges {
            let [base, refined] = plans.map(|plan| {
                plan.map(|row| row.restore(events).map(Arc::new))
                    .transpose()
            });
            let plans = Kept {
                base: base?,
                refined: refined?,
            };
            part.edge_parameters(key)?
                .get_or_init(|| plans)?
                .ok_or(OperationError::UnsupportedSnapshotCache(Entity::Edge(key)))?;
        }
        for (key, meshes) in self.faces {
            part.face_mesh(key)?
                .get_or_init(|| Arc::unwrap_or_clone(meshes))?
                .ok_or(OperationError::UnsupportedSnapshotCache(Entity::Face(key)))?;
        }
        Ok(())
    }
}
