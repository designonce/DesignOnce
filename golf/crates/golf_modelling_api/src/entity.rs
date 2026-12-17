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
    /// The issuing identity, independent of which load this handle is bound to.
    pub fn stable_entity_id(self) -> crate::StableEntityId {
        match self {
            Self::Face(value) => value.stable_entity_id(),
            Self::Edge(value) => value.stable_entity_id(),
            Self::Vertex(value) => value.stable_entity_id(),
            Self::Body(value) => value.stable_entity_id(),
            Self::Sheet(value) => value.stable_entity_id(),
            Self::Wireframe(value) => value.stable_entity_id(),
            Self::Sketch(value) => value.stable_entity_id(),
            Self::Chain(value) => value.stable_entity_id(),
            Self::Mark(value) => value.stable_entity_id(),
            Self::Thread(value) => value.stable_entity_id(),
        }
    }

    /// The local record at selection time, for diagnostics.
    pub fn debug_record_key(self) -> EntityId {
        match self {
            Self::Face(value) => value.debug_record_key(),
            Self::Edge(value) => value.debug_record_key(),
            Self::Vertex(value) => value.debug_record_key(),
            Self::Body(value) => value.debug_record_key(),
            Self::Sheet(value) => value.debug_record_key(),
            Self::Wireframe(value) => value.debug_record_key(),
            Self::Sketch(value) => value.debug_record_key(),
            Self::Chain(value) => value.debug_record_key(),
            Self::Mark(value) => value.debug_record_key(),
            Self::Thread(value) => value.debug_record_key(),
        }
    }
}

impl Part {
    /// Look up a diagnostic key in this exact revision. Internal records and missing
    /// entities have no public handle.
    pub fn debug_entity_by_record_key(&self, id: EntityId) -> Option<EntityHandle> {
        EntityHandle::lookup(self.part(), id)
    }
}

impl EntityHandle {
    pub(crate) fn lookup(part: &golf_core::part::Part, id: EntityId) -> Option<Self> {
        match id.kind {
            EntityKind::Face => crate::ModellingFace::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.debug_record_key() == id)
                .map(EntityHandle::Face),
            EntityKind::Edge => crate::ModellingEdge::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.debug_record_key() == id)
                .map(EntityHandle::Edge),
            EntityKind::Vertex => crate::ModellingVertex::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.debug_record_key() == id)
                .map(EntityHandle::Vertex),
            EntityKind::Body => crate::ModellingBody::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.debug_record_key() == id)
                .map(EntityHandle::Body),
            EntityKind::Sheet => crate::ModellingSheet::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.debug_record_key() == id)
                .map(EntityHandle::Sheet),
            EntityKind::Wireframe => crate::ModellingWireframe::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.debug_record_key() == id)
                .map(EntityHandle::Wireframe),
            EntityKind::Sketch
                if part.profile(id.key(id.kind)?).ok()?.kind
                    == golf_core::part::ProfileKind::Sketch =>
            {
                crate::ModellingSketch::new(part, id.key(id.kind)?)
                    .ok()
                    .filter(|h| h.debug_record_key() == id)
                    .map(EntityHandle::Sketch)
            }
            EntityKind::Chain
                if part.profile(id.key(id.kind)?).ok()?.kind
                    == golf_core::part::ProfileKind::Chain =>
            {
                crate::ModellingChain::new(part, id.key(id.kind)?)
                    .ok()
                    .filter(|h| h.debug_record_key() == id)
                    .map(EntityHandle::Chain)
            }
            EntityKind::Mark => crate::ModellingMark::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.debug_record_key() == id)
                .map(EntityHandle::Mark),
            EntityKind::Thread => crate::ModellingThread::new(part, id.key(id.kind)?)
                .ok()
                .filter(|h| h.debug_record_key() == id)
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

impl Part {
    /// The entity of this part that `id` names, where this part's history gave `id` out or was
    /// loaded from one that did. Edits since then resolve as [`resolve`](Self::resolve) does.
    ///
    /// # Errors
    ///
    /// - [`WrongPart`](crate::ErrorKind::WrongPart) where `id` comes from another history or one
    ///   this part was forked from: resolve a handle on the fork instead.
    /// - [`NotFound`](crate::ErrorKind::NotFound) where an edit removed the entity.
    /// - [`Ambiguous`](crate::ErrorKind::Ambiguous) where an edit split it.
    /// - [`Untracked`](crate::ErrorKind::Untracked) where an edit could not say what it became.
    /// - [`InvalidArgument`](crate::ErrorKind::InvalidArgument) for a kind with no handle.
    pub fn entity_by_stable_id(&self, id: &crate::StableEntityId) -> crate::Result<EntityHandle> {
        const OP: &str = "entity_by_id";
        let part = self.part();
        if part.key().stream() != id.history && !part.restored_from_stream(id.history) {
            return Err(crate::ModelError::new(
                crate::ErrorKind::WrongPart,
                OP,
                format!(
                    "{id} was not given out by this part's history or a load of it; resolve a \
                     handle on a fork instead"
                ),
            ));
        }
        let issuer = if part.key().stream() == id.history {
            part.key()
        } else {
            part.ancestry()
                .iter()
                .rev()
                .find(|link| link.source.stream() == id.history)
                .map_or(part.key(), |link| link.source)
        };
        fn one<T: golf_core::part::Tracked>(
            part: &golf_core::part::Part,
            id: &crate::StableEntityId,
            issuer: golf_core::part::PartKey,
        ) -> crate::Result<golf_core::geometry::Key<T>> {
            let keys = part
                .resolve(golf_core::part::TrackedId {
                    issuer,
                    id: golf_core::part::StableId::new(id.number),
                })
                .map_err(|error| {
                    let kind = match error {
                        golf_core::part::TrackingError::Unresolved { .. } => {
                            crate::ErrorKind::Untracked
                        }
                        golf_core::part::TrackingError::Missing { .. } => crate::ErrorKind::Failed,
                        golf_core::part::TrackingError::ForeignPart { .. }
                        | golf_core::part::TrackingError::NotInherited { .. } => {
                            crate::ErrorKind::WrongPart
                        }
                    };
                    crate::ModelError::new(kind, OP, format!("{id}: {error}"))
                })?;
            match keys.as_slice() {
                [key] => Ok(*key),
                [] => Err(crate::ModelError::new(
                    crate::ErrorKind::NotFound,
                    OP,
                    format!("{id} was removed: it names no entity of the part"),
                )),
                many => Err(crate::ModelError::new(
                    crate::ErrorKind::Ambiguous,
                    OP,
                    format!(
                        "{id} was split into {} entities of the part; resolve a handle to list them",
                        many.len()
                    ),
                )),
            }
        }
        let profile = |kind: golf_core::part::ProfileKind| -> crate::Result<_> {
            let key = one::<golf_core::part::Profile>(part, id, issuer)?;
            let found = part
                .profile(key)
                .map_err(|error| {
                    crate::ModelError::new(crate::ErrorKind::Failed, OP, error.to_string())
                })?
                .kind;
            if found != kind {
                return Err(crate::ModelError::invalid(
                    OP,
                    format!("{id} names a profile of another kind"),
                ));
            }
            Ok(key)
        };
        Ok(match id.kind {
            EntityKind::Face => {
                EntityHandle::Face(crate::ModellingFace::new(part, one(part, id, issuer)?)?)
            }
            EntityKind::Edge => {
                EntityHandle::Edge(crate::ModellingEdge::new(part, one(part, id, issuer)?)?)
            }
            EntityKind::Vertex => {
                EntityHandle::Vertex(crate::ModellingVertex::new(part, one(part, id, issuer)?)?)
            }
            EntityKind::Body => {
                EntityHandle::Body(crate::ModellingBody::new(part, one(part, id, issuer)?)?)
            }
            EntityKind::Sheet => {
                EntityHandle::Sheet(crate::ModellingSheet::new(part, one(part, id, issuer)?)?)
            }
            EntityKind::Wireframe => EntityHandle::Wireframe(crate::ModellingWireframe::new(
                part,
                one(part, id, issuer)?,
            )?),
            EntityKind::Mark => {
                EntityHandle::Mark(crate::ModellingMark::new(part, one(part, id, issuer)?)?)
            }
            EntityKind::Thread => {
                EntityHandle::Thread(crate::ModellingThread::new(part, one(part, id, issuer)?)?)
            }
            EntityKind::Sketch => EntityHandle::Sketch(crate::ModellingSketch::new(
                part,
                profile(golf_core::part::ProfileKind::Sketch)?,
            )?),
            EntityKind::Chain => EntityHandle::Chain(crate::ModellingChain::new(
                part,
                profile(golf_core::part::ProfileKind::Chain)?,
            )?),
            EntityKind::FaceNote | EntityKind::Shell | EntityKind::Curve | EntityKind::Surface => {
                return Err(crate::ModelError::invalid(
                    OP,
                    format!("{id} names a kind of entity that has no handle"),
                ));
            }
        })
    }

    /// The face that `id` names, as [`entity_by_stable_id`](Self::entity_by_stable_id) finds it.
    ///
    /// # Errors
    ///
    /// Those of [`entity_by_stable_id`](Self::entity_by_stable_id), and
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where `id` names no face.
    pub fn face_by_stable_id(
        &self,
        id: &crate::StableEntityId,
    ) -> crate::Result<crate::ModellingFace> {
        match self.entity_by_stable_id(id)? {
            EntityHandle::Face(face) => Ok(face),
            _ => Err(crate::ModelError::invalid(
                "face_by_id",
                format!("{id} names no face"),
            )),
        }
    }

    /// The edge that `id` names, as [`entity_by_stable_id`](Self::entity_by_stable_id) finds it.
    ///
    /// # Errors
    ///
    /// Those of [`entity_by_stable_id`](Self::entity_by_stable_id), and
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where `id` names no edge.
    pub fn edge_by_stable_id(
        &self,
        id: &crate::StableEntityId,
    ) -> crate::Result<crate::ModellingEdge> {
        match self.entity_by_stable_id(id)? {
            EntityHandle::Edge(edge) => Ok(edge),
            _ => Err(crate::ModelError::invalid(
                "edge_by_id",
                format!("{id} names no edge"),
            )),
        }
    }

    /// The vertex that `id` names, as [`entity_by_stable_id`](Self::entity_by_stable_id) finds it.
    ///
    /// # Errors
    ///
    /// Those of [`entity_by_stable_id`](Self::entity_by_stable_id), and
    /// [`InvalidArgument`](crate::ErrorKind::InvalidArgument) where `id` names no vertex.
    pub fn vertex_by_stable_id(
        &self,
        id: &crate::StableEntityId,
    ) -> crate::Result<crate::ModellingVertex> {
        match self.entity_by_stable_id(id)? {
            EntityHandle::Vertex(vertex) => Ok(vertex),
            _ => Err(crate::ModelError::invalid(
                "vertex_by_id",
                format!("{id} names no vertex"),
            )),
        }
    }
}

impl Part {
    /// Whether a placement of this part that places `bodies`, or the part's product where `None`,
    /// draws `entity`: a face, edge or vertex of a placed owner, or a placed body, sheet or
    /// wireframe. Marks, threads, sketches and chains belong to the definition and always count.
    ///
    /// # Errors
    ///
    /// Those of resolving `entity` and `bodies` on this part, and
    /// [`Untracked`](crate::ErrorKind::Untracked) where an edit could not say what a chosen owner
    /// of the product became.
    pub fn places_entity(
        &self,
        entity: EntityHandle,
        bodies: Option<&[crate::ModellingBody]>,
    ) -> crate::Result<bool> {
        const OP: &str = "places_entity";
        let part = self.part();
        let owners = match bodies {
            Some(bodies) => bodies
                .iter()
                .map(|body| body.keys_at(self, OP))
                .collect::<crate::Result<Vec<_>>>()?
                .into_iter()
                .flatten()
                .map(golf_core::part::Owner::Body)
                .collect::<Vec<_>>(),
            None => part.product_owners().map_err(|error| {
                crate::ModelError::new(crate::ErrorKind::Untracked, OP, error.to_string())
            })?,
        };
        let members = || {
            owners
                .iter()
                .map(|&owner| part.owner_members(owner))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| {
                    crate::ModelError::new(crate::ErrorKind::Failed, OP, error.to_string())
                })
        };
        Ok(match entity {
            EntityHandle::Face(face) => {
                let key = face.key_at(self, OP)?;
                members()?.iter().any(|m| m.faces.contains(&key))
            }
            EntityHandle::Edge(edge) => {
                let key = edge.key_at(self, OP)?;
                members()?.iter().any(|m| m.edges.contains(&key))
            }
            EntityHandle::Vertex(vertex) => {
                let key = vertex.key_at(self, OP)?;
                members()?.iter().any(|m| m.vertices.contains(&key))
            }
            EntityHandle::Body(body) => body
                .keys_at(self, OP)?
                .into_iter()
                .any(|key| owners.contains(&golf_core::part::Owner::Body(key))),
            EntityHandle::Sheet(sheet) => sheet
                .keys_at(self, OP)?
                .into_iter()
                .any(|key| owners.contains(&golf_core::part::Owner::Sheet(key))),
            EntityHandle::Wireframe(wireframe) => wireframe
                .keys_at(self, OP)?
                .into_iter()
                .any(|key| owners.contains(&golf_core::part::Owner::Wireframe(key))),
            EntityHandle::Mark(_)
            | EntityHandle::Thread(_)
            | EntityHandle::Sketch(_)
            | EntityHandle::Chain(_) => true,
        })
    }
}
