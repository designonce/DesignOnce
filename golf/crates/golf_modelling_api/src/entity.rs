/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::EntityId;
use crate::EntityKind;
use crate::Part;

/// A typed selection without a reference to its issuing part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityHandle {
    /// A tracked face.
    Face(crate::ModellingFace),
    /// A tracked edge.
    Edge(crate::ModellingEdge),
    /// A tracked vertex.
    Vertex(crate::ModellingVertex),
    /// A tracked body.
    Body(crate::ModellingBody),
    /// A tracked sheet.
    Sheet(crate::ModellingSheet),
    /// A tracked wireframe.
    Wireframe(crate::ModellingWireframe),
    /// A tracked sketch.
    Sketch(crate::ModellingSketch),
    /// A tracked chain.
    Chain(crate::ModellingChain),
    /// A tracked mark.
    Mark(crate::ModellingMark),
    /// A tracked thread.
    Thread(crate::ModellingThread),
}

macro_rules! conversions {
    ($($kind:ident: $handle:ty),+ $(,)?) => {
        $(impl From<$handle> for EntityHandle {
            fn from(value: $handle) -> Self { Self::$kind(value) }
        })+
    };
}

conversions! {
    Face: crate::ModellingFace, Edge: crate::ModellingEdge, Vertex: crate::ModellingVertex,
    Body: crate::ModellingBody, Sheet: crate::ModellingSheet, Wireframe: crate::ModellingWireframe,
    Sketch: crate::ModellingSketch, Chain: crate::ModellingChain, Mark: crate::ModellingMark,
    Thread: crate::ModellingThread,
}

impl EntityHandle {
    /// The local record at selection time, for diagnostics.
    pub fn debug_record_key(self) -> EntityId {
        match self {
            Self::Face(value) => value.id(),
            Self::Edge(value) => value.id(),
            Self::Vertex(value) => value.id(),
            Self::Body(value) => value.id(),
            Self::Sheet(value) => value.id(),
            Self::Wireframe(value) => value.id(),
            Self::Sketch(value) => value.id(),
            Self::Chain(value) => value.id(),
            Self::Mark(value) => value.id(),
            Self::Thread(value) => value.id(),
        }
    }
}

impl Part {
    /// Look up a diagnostic key in this exact revision. Internal records and missing
    /// entities have no public handle.
    pub fn entity_handle(&self, id: EntityId) -> Option<EntityHandle> {
        EntityHandle::lookup(self.part(), id)
    }
}

impl EntityHandle {
    pub(crate) fn lookup(part: &golf_core::part::Part, id: EntityId) -> Option<Self> {
        match id.kind {
            EntityKind::Face => crate::ModellingFace::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.id() == id)
                .map(EntityHandle::Face),
            EntityKind::Edge => crate::ModellingEdge::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.id() == id)
                .map(EntityHandle::Edge),
            EntityKind::Vertex => crate::ModellingVertex::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.id() == id)
                .map(EntityHandle::Vertex),
            EntityKind::Body => crate::ModellingBody::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.id() == id)
                .map(EntityHandle::Body),
            EntityKind::Sheet => crate::ModellingSheet::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.id() == id)
                .map(EntityHandle::Sheet),
            EntityKind::Wireframe => crate::ModellingWireframe::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.id() == id)
                .map(EntityHandle::Wireframe),
            EntityKind::Sketch
                if part.profile(id.key(id.kind)?).ok()?.kind
                    == golf_core::part::ProfileKind::Sketch =>
            {
                crate::ModellingSketch::new(part, id.key(id.kind)?)
                    .ok()
                    .filter(|h| h.id() == id)
                    .map(EntityHandle::Sketch)
            }
            EntityKind::Chain
                if part.profile(id.key(id.kind)?).ok()?.kind
                    == golf_core::part::ProfileKind::Chain =>
            {
                crate::ModellingChain::new(part, id.key(id.kind)?)
                    .ok()
                    .filter(|h| h.id() == id)
                    .map(EntityHandle::Chain)
            }
            EntityKind::Mark => crate::ModellingMark::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.id() == id)
                .map(EntityHandle::Mark),
            EntityKind::Thread => crate::ModellingThread::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.id() == id)
                .map(EntityHandle::Thread),
            EntityKind::Chain
            | EntityKind::Sketch
            | EntityKind::FaceNote
            | EntityKind::Shell
            | EntityKind::Curve
            | EntityKind::Surface => None,
        }
    }
}

impl Part {
    /// Resolve a collection in order, expanding splits and dropping deleted and duplicate entities.
    ///
    /// # Errors
    /// Returns the first resolution error, including foreign and untracked entities.
    pub fn resolve(&self, handles: &[EntityHandle]) -> crate::Result<Vec<EntityHandle>> {
        let mut seen = std::collections::HashSet::new();
        let mut result = Vec::new();
        for handle in handles {
            match handle {
                EntityHandle::Face(v) => result.extend(
                    v.resolve(self)?
                        .into_iter()
                        .map(EntityHandle::Face)
                        .filter(|h| seen.insert(*h)),
                ),
                EntityHandle::Edge(v) => result.extend(
                    v.resolve(self)?
                        .into_iter()
                        .map(EntityHandle::Edge)
                        .filter(|h| seen.insert(*h)),
                ),
                EntityHandle::Vertex(v) => result.extend(
                    v.resolve(self)?
                        .into_iter()
                        .map(EntityHandle::Vertex)
                        .filter(|h| seen.insert(*h)),
                ),
                EntityHandle::Body(v) => result.extend(
                    v.resolve(self)?
                        .into_iter()
                        .map(EntityHandle::Body)
                        .filter(|h| seen.insert(*h)),
                ),
                EntityHandle::Sheet(v) => result.extend(
                    v.resolve(self)?
                        .into_iter()
                        .map(EntityHandle::Sheet)
                        .filter(|h| seen.insert(*h)),
                ),
                EntityHandle::Wireframe(v) => result.extend(
                    v.resolve(self)?
                        .into_iter()
                        .map(EntityHandle::Wireframe)
                        .filter(|h| seen.insert(*h)),
                ),
                EntityHandle::Sketch(v) => result.extend(
                    v.resolve(self)?
                        .into_iter()
                        .map(EntityHandle::Sketch)
                        .filter(|h| seen.insert(*h)),
                ),
                EntityHandle::Chain(v) => result.extend(
                    v.resolve(self)?
                        .into_iter()
                        .map(EntityHandle::Chain)
                        .filter(|h| seen.insert(*h)),
                ),
                EntityHandle::Mark(v) => result.extend(
                    v.resolve(self)?
                        .into_iter()
                        .map(EntityHandle::Mark)
                        .filter(|h| seen.insert(*h)),
                ),
                EntityHandle::Thread(v) => result.extend(
                    v.resolve(self)?
                        .into_iter()
                        .map(EntityHandle::Thread)
                        .filter(|h| seen.insert(*h)),
                ),
            }
        }
        Ok(result)
    }
}
