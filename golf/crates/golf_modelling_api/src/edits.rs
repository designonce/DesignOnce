/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;

use golf_core::part::Entity;
use golf_core::part::Operation;
use golf_core::part::PartKey;
use golf_ops::OpError;

use crate::EntityHandle;
use crate::EntityId;
use crate::EntityKind;
use crate::ModelError;
use crate::ModellingBody;
use crate::ModellingChain;
use crate::ModellingEdge;
use crate::ModellingFace;
use crate::ModellingMark;
use crate::ModellingSheet;
use crate::ModellingSketch;
use crate::ModellingThread;
use crate::ModellingVertex;
use crate::ModellingWireframe;
use crate::Part;
use crate::Result;
use crate::ShapeList;

/// Tracked entities, grouped by kind and in record order within each kind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntitySet {
    /// Solid bodies.
    pub bodies: Vec<ModellingBody>,
    /// Sheets.
    pub sheets: Vec<ModellingSheet>,
    /// Wireframes.
    pub wireframes: Vec<ModellingWireframe>,
    /// Faces.
    pub faces: ShapeList<ModellingFace>,
    /// Edges.
    pub edges: ShapeList<ModellingEdge>,
    /// Vertices.
    pub vertices: ShapeList<ModellingVertex>,
    /// Marks.
    pub marks: Vec<ModellingMark>,
    /// Threads the part records.
    pub threads: Vec<ModellingThread>,
    /// Sketches.
    pub sketches: Vec<ModellingSketch>,
    /// Chains.
    pub chains: Vec<ModellingChain>,
}

impl FromIterator<EntityHandle> for EntitySet {
    fn from_iter<I: IntoIterator<Item = EntityHandle>>(handles: I) -> Self {
        let mut set = Self::default();
        let mut faces = Vec::new();
        let mut edges = Vec::new();
        let mut vertices = Vec::new();
        for handle in handles {
            match handle {
                EntityHandle::Body(value) => set.bodies.push(value),
                EntityHandle::Sheet(value) => set.sheets.push(value),
                EntityHandle::Wireframe(value) => set.wireframes.push(value),
                EntityHandle::Face(value) => faces.push(value),
                EntityHandle::Edge(value) => edges.push(value),
                EntityHandle::Vertex(value) => vertices.push(value),
                EntityHandle::Mark(value) => set.marks.push(value),
                EntityHandle::Thread(value) => set.threads.push(value),
                EntityHandle::Sketch(value) => set.sketches.push(value),
                EntityHandle::Chain(value) => set.chains.push(value),
            }
        }
        set.faces = faces.into();
        set.edges = edges.into();
        set.vertices = vertices.into();
        set
    }
}

/// An input entity and its proven successors, including pieces of a split or the result of a merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Continuation {
    /// The entity in the input revision.
    pub before: EntityHandle,
    /// Its successors in the output revision.
    pub after: EntitySet,
}

/// What one committed modelling edit changed, without retaining either revision.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// New entities with no predecessor of the same kind in the edited part.
    pub created: EntitySet,
    /// Entities in the result that continue entities of the edited part.
    pub modified: EntitySet,
    /// Entities of the input part that have no successors.
    pub removed: EntitySet,
    /// Entities of the input part whose successors the edit could not determine.
    pub unresolved: EntitySet,
    /// Each affected input entity whose successors the edit established.
    pub continuations: Vec<Continuation>,
    /// The edited part's threads the edit left out, as none of their faces are left on their
    /// cylinders, in record order. They refer to the input revision.
    pub dropped_threads: Vec<ModellingThread>,
}

/// A Boolean edit and its operand-derived geometry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BooleanEdit {
    /// The changes to the target part.
    pub changes: Changes,
    /// Faces in the result whose geometry came from a tool face.
    pub tool_faces: ShapeList<ModellingFace>,
    /// New edges where faces of different operands meet.
    pub intersection_edges: ShapeList<ModellingEdge>,
    /// The threads the edit made to mate with a tool's threads, as a cut does with a tool that
    /// records a thread, in the order it made them.
    pub threads_made: Vec<ModellingThread>,
}

impl BooleanEdit {
    pub(crate) fn new(part: &Part, changes: Changes, tools: &BTreeSet<PartKey>) -> Self {
        let tool_faces = source_faces(part, |key, entity| {
            tools.contains(&key) && matches!(entity, Entity::Face(_))
        });
        let mut intersections = BTreeSet::new();
        if let Some(report) = part.operation_record() {
            let mut origins = std::collections::BTreeMap::<_, BTreeSet<_>>::new();
            for &(entity, source) in &report.sources {
                if matches!(entity, Entity::Edge(_)) && matches!(source.key, Entity::Face(_)) {
                    origins.entry(entity).or_default().insert(source.part);
                }
            }
            intersections.extend(
                origins
                    .into_iter()
                    .filter_map(|(edge, parts)| (parts.len() > 1).then_some(EntityId::from(edge))),
            );
        }
        let intersection_edges = changes
            .created
            .edges
            .iter()
            .copied()
            .filter(|edge| intersections.contains(&edge.debug_record_key()))
            .collect();
        let threads_made = part
            .operation_record()
            .into_iter()
            .flat_map(|report| &report.made_threads)
            .filter_map(|&(key, _)| ModellingThread::new(part.part(), key).ok())
            .collect();
        Self {
            changes,
            tool_faces,
            intersection_edges,
            threads_made,
        }
    }
}

/// An edge treatment and the faces it added for selected edges and their corners.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeTreatment {
    /// The changes to the part.
    pub changes: Changes,
    /// Faces built from an edge or a vertex for the treatment.
    pub treatment_faces: ShapeList<ModellingFace>,
}

/// A drilling edit, with the faces of each hole as they remain in the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drilled {
    /// The changes to the part.
    pub changes: Changes,
    /// One group per location in input order, including locations that missed the part.
    pub holes: Vec<DrilledHole>,
}

/// The surviving geometry from one drilling tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrilledHole {
    /// All faces from this tool, including any caps, recess and drill point.
    pub faces: ShapeList<ModellingFace>,
    /// The cylindrical walls at the drill radius, excluding any wider counterbore.
    pub bore_faces: ShapeList<ModellingFace>,
    /// A circular edge at the entry end of the bore, or `None` if none survives.
    pub entry_rim: Option<ModellingEdge>,
}

/// A solid split with the remaining bodies on each known side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    /// The changes to the part.
    pub changes: Changes,
    /// Remaining bodies above the tool. Empty for an unsided split.
    pub above: Vec<ModellingBody>,
    /// Remaining bodies below the tool. Empty for an unsided split.
    pub below: Vec<ModellingBody>,
}

/// A cookie cut and the sheets it kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookieCut {
    /// The changes to the part.
    pub changes: Changes,
    /// The kept sheets.
    pub sheets: Vec<ModellingSheet>,
}

/// An edit that converts or trims geometry into sheets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetsEdit {
    /// The changes to the part.
    pub changes: Changes,
    /// The resulting sheets.
    pub sheets: Vec<ModellingSheet>,
}

/// A sheet converted to a solid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SolidEdit {
    /// The changes to the part.
    pub changes: Changes,
    /// The resulting solid body.
    pub body: ModellingBody,
}

pub(crate) fn edit_handle(part: &Part, entity: Entity) -> Option<EntityHandle> {
    let id = match entity {
        Entity::Profile(key) => {
            let kind = match part.part().profile(key).ok()?.kind {
                golf_core::part::ProfileKind::Sketch => EntityKind::Sketch,
                golf_core::part::ProfileKind::Chain => EntityKind::Chain,
            };
            EntityId::of(kind, key)
        }
        _ => entity.into(),
    };
    part.debug_entity_by_record_key(id)
}

pub(crate) fn tool_faces<'a>(
    part: &Part,
    tools: impl IntoIterator<Item = &'a Part>,
) -> ShapeList<ModellingFace> {
    let keys = tools
        .into_iter()
        .map(|p| p.part().key())
        .collect::<std::collections::HashSet<_>>();
    if keys.is_empty() {
        return ShapeList::default();
    }
    source_faces(part, |key, entity| {
        keys.contains(&key) && matches!(entity, Entity::Face(_))
    })
}

pub(crate) fn source_faces(
    part: &Part,
    source_matches: impl Fn(PartKey, Entity) -> bool,
) -> ShapeList<ModellingFace> {
    part.operation_record()
        .into_iter()
        .flat_map(|report| &report.sources)
        .filter_map(|&(result, source)| {
            (matches!(result, Entity::Face(_)) && source_matches(source.part, source.key))
                .then_some(result)
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(
            |entity| match part.debug_entity_by_record_key(entity.into()) {
                Some(EntityHandle::Face(face)) => Some(face),
                _ => None,
            },
        )
        .collect()
}

impl EntityHandle {
    pub(crate) fn historical(self) -> Self {
        match self {
            Self::Body(value) => Self::Body(value.historical()),
            Self::Sheet(value) => Self::Sheet(value.historical()),
            Self::Wireframe(value) => Self::Wireframe(value.historical()),
            Self::Face(value) => Self::Face(value.historical()),
            Self::Edge(value) => Self::Edge(value.historical()),
            Self::Vertex(value) => Self::Vertex(value.historical()),
            Self::Mark(value) => Self::Mark(value.historical()),
            Self::Thread(value) => Self::Thread(value.historical()),
            Self::Sketch(value) => Self::Sketch(value.historical()),
            Self::Chain(value) => Self::Chain(value.historical()),
        }
    }
}

impl Part {
    pub(crate) fn edit_tracked(
        &mut self,
        operation: &'static str,
        inputs: &[EntityId],
        stage: impl FnOnce(&mut Operation) -> Result<(), OpError>,
    ) -> Result<Changes> {
        let before = self.snapshot();
        self.edit_session(operation, inputs, stage)?;
        let report = self.operation_record().ok_or_else(|| {
            ModelError::new(
                crate::ErrorKind::Failed,
                operation,
                "missing operation report",
            )
        })?;
        let changes = report
            .tracked_changes(before.part(), self.part())
            .map_err(|error| ModelError::kernel(operation, error.into(), inputs))?;
        let modified = changes
            .continued
            .iter()
            .flat_map(|(_, after)| after.iter().copied())
            .collect::<BTreeSet<_>>();
        let handles = |part: &Self, ids: Vec<Entity>| {
            ids.into_iter()
                .filter_map(|id| edit_handle(part, id).map(EntityHandle::historical))
                .collect()
        };
        let dropped_threads = report
            .dropped_threads
            .iter()
            .filter(|thread| thread.part == report.input)
            .filter_map(|thread| edit_handle(&before, thread.key))
            .filter_map(|handle| match handle.historical() {
                EntityHandle::Thread(thread) => Some(thread),
                _ => None,
            })
            .collect();
        Ok(Changes {
            dropped_threads,
            created: handles(self, changes.created),
            modified: handles(self, modified.into_iter().collect()),
            removed: handles(&before, changes.removed),
            unresolved: handles(&before, changes.unresolved),
            continuations: changes
                .continued
                .into_iter()
                .filter_map(|(old, new)| {
                    Some(Continuation {
                        before: edit_handle(&before, old)?.historical(),
                        after: handles(self, new),
                    })
                })
                .collect(),
        })
    }

    pub(crate) fn edge_treatment(
        &mut self,
        operation: &'static str,
        inputs: &[EntityId],
        stage: impl FnOnce(&mut Operation) -> Result<(), OpError>,
    ) -> Result<EdgeTreatment> {
        let changes = self.edit_tracked(operation, inputs, stage)?;
        let input = self.operation_record().map(|report| report.input);
        let treatment_faces = source_faces(self, |part, entity| {
            Some(part) == input && matches!(entity, Entity::Edge(_) | Entity::Vertex(_))
        });
        Ok(EdgeTreatment {
            changes,
            treatment_faces,
        })
    }
}
