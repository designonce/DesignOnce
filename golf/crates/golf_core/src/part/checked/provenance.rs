/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::btree_map::Entry;

use super::*;

/// A record of a part version, named by the version's [`PartKey`] and the record's [`Entity`]: an
/// [`Identity`](crate::geometry::Identity) of an [`Entity`].
pub type EntityIdentity = crate::geometry::Identity<Entity>;

/// A record of a part version that an operation may name as an origin, from [`Part::source`].
#[derive(Clone, Debug)]
pub struct SourceEntity {
    pub(super) context: PartContext,
    pub(super) entity: Entity,
    chain: bool,
    pub(super) contribution_only: bool,
}

impl SourceEntity {
    /// Attribute geometry made from this record without continuing its identity, even when a
    /// later operation copies or trims that geometry. For example, a cutter's boundary edges
    /// come from the edge being rounded but do not follow its curve.
    #[must_use]
    pub fn contribution_only(mut self) -> Self {
        self.contribution_only = true;
        self
    }

    /// The part version and key of the record.
    pub fn identity(&self) -> EntityIdentity {
        EntityIdentity {
            part: self.context.key(),
            key: self.entity,
        }
    }
}

/// A record of any kind in a [`Batch`], named by its [`BatchRef`].
#[derive(Clone, Copy, Debug)]
pub enum BatchEntity {
    /// A vertex.
    Vertex(BatchRef<Vertex>),
    /// A curve.
    Curve(BatchRef<StoredCurve>),
    /// A surface.
    Surface(BatchRef<Surface>),
    /// An edge.
    Edge(BatchRef<Edge>),
    /// A face.
    Face(BatchRef<Face>),
    /// A shell.
    Shell(BatchRef<Shell>),
    /// A body.
    Body(BatchRef<Body>),
    /// A sheet.
    Sheet(BatchRef<Sheet>),
    /// A wireframe.
    Wireframe(BatchRef<Wireframe>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum DraftEntity {
    Vertex(DraftId),
    Curve(DraftId),
    Surface(DraftId),
    Edge(DraftId),
    Face(DraftId),
    Shell(DraftId),
    Body(DraftId),
    Sheet(DraftId),
    Wireframe(DraftId),
}

impl BatchEntity {
    pub(super) fn draft(self) -> DraftEntity {
        match self {
            Self::Vertex(reference) => DraftEntity::Vertex(reference.id),
            Self::Curve(reference) => DraftEntity::Curve(reference.id),
            Self::Surface(reference) => DraftEntity::Surface(reference.id),
            Self::Edge(reference) => DraftEntity::Edge(reference.id),
            Self::Face(reference) => DraftEntity::Face(reference.id),
            Self::Shell(reference) => DraftEntity::Shell(reference.id),
            Self::Body(reference) => DraftEntity::Body(reference.id),
            Self::Sheet(reference) => DraftEntity::Sheet(reference.id),
            Self::Wireframe(reference) => DraftEntity::Wireframe(reference.id),
        }
    }
}

impl DraftEntity {
    pub(super) fn resolved(self, batch: &BatchResult) -> Option<Entity> {
        match self {
            Self::Vertex(id) => batch.vertices.get(&id).copied().map(Entity::Vertex),
            Self::Curve(id) => batch.curves.get(&id).copied().map(Entity::Curve),
            Self::Surface(id) => batch.surfaces.get(&id).copied().map(Entity::Surface),
            Self::Edge(id) => batch.edges.get(&id).copied().map(Entity::Edge),
            Self::Face(id) => batch.faces.get(&id).copied().map(Entity::Face),
            Self::Shell(id) => batch.shells.get(&id).copied().map(Entity::Shell),
            Self::Body(id) => batch.bodies.get(&id).copied().map(Entity::Body),
            Self::Sheet(id) => batch.sheets.get(&id).copied().map(Entity::Sheet),
            Self::Wireframe(id) => batch.wireframes.get(&id).copied().map(Entity::Wireframe),
        }
    }

    pub(super) fn existing(self) -> Option<Entity> {
        match self {
            Self::Vertex(id) => id.existing().map(Entity::Vertex),
            Self::Curve(id) => id.existing().map(Entity::Curve),
            Self::Surface(id) => id.existing().map(Entity::Surface),
            Self::Edge(id) => id.existing().map(Entity::Edge),
            Self::Face(id) => id.existing().map(Entity::Face),
            Self::Shell(id) => id.existing().map(Entity::Shell),
            Self::Body(id) => id.existing().map(Entity::Body),
            Self::Sheet(id) => id.existing().map(Entity::Sheet),
            Self::Wireframe(id) => id.existing().map(Entity::Wireframe),
        }
    }
}

/// A change of a record's [tolerance](crate::part#terms) made by an operation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToleranceEvent {
    /// The installed candidate record, or the previous candidate's record when removed.
    pub target: EntityIdentity,
    /// The tolerance before the change, in millimetres.
    pub from: f64,
    /// The tolerance after the change, in millimetres.
    pub to: f64,
    /// None for an explicit field replacement without a modelling reason.
    pub reason: Option<crate::part::Reason>,
}

pub(super) struct PendingTolerance {
    pub target: DraftEntity,
    pub from: f64,
    pub to: f64,
    pub reason: Option<crate::part::Reason>,
}

/// Original body identities in operand order for one Boolean result.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BodySources {
    /// The target bodies, each by part version and key, in operand order.
    pub targets: Vec<(PartKey, BodyKey)>,
    /// The tool bodies, each by part version and key, in operand order.
    pub tools: Vec<(PartKey, BodyKey)>,
}

/// What an [`Operation`] did: the records it made, changed and removed, where they came from, and
/// the tolerances it changed.
#[derive(Clone, Debug, PartialEq)]
pub struct OperationReport {
    /// The version the operation started from.
    pub input: PartKey,
    /// The version the operation made, or its working part's version before it commits.
    pub output: PartKey,
    /// The map from `input`'s keys to `output`'s.
    pub revisions: ChangeMap,
    /// The records of `output` the operation added.
    pub made: Vec<Entity>,
    /// The records of `output` that replace records of `input`.
    pub changed: Vec<Entity>,
    /// The records of `input` the operation removed.
    pub removed: Vec<Entity>,
    /// Chain profiles among removed records and recorded origins, with their issuing revisions.
    pub chain_inputs: BTreeSet<EntityIdentity>,
    /// Input records whose provenance the operation could not establish.
    pub unresolved: Vec<Entity>,
    pub(super) continued_inputs: BTreeSet<Entity>,
    /// Each record of `output` paired with a record of another version it came from.
    pub sources: Vec<(Entity, EntityIdentity)>,
    /// The bodies each result body of a Boolean came from, by the result's key in `output`.
    pub body_sources: BTreeMap<BodyKey, BodySources>,
    /// Submission order; additions removed before materialization contribute no event.
    pub tolerances: Vec<ToleranceEvent>,
    /// The marks of source faces the operation left out, in the order it recorded them.
    pub dropped_marks: Vec<DroppedMarks>,
    /// The threads of source parts the operation left out, in the order it recorded them.
    pub dropped_threads: Vec<EntityIdentity>,
    /// Each thread of `output` the operation made to mate with a thread of a source part, on the
    /// other side of its faces, with that thread, in the order it recorded them.
    pub made_threads: Vec<(ThreadKey, EntityIdentity)>,
}

/// What an operation recorded of the marks and threads of its sources.
#[derive(Clone, Default)]
pub(super) struct AnnotationEvents {
    pub(super) dropped_marks: Vec<DroppedMarks>,
    pub(super) dropped_threads: Vec<EntityIdentity>,
    pub(super) made_threads: Vec<(ThreadKey, EntityIdentity)>,
}

/// How many of the marks of a source part's face an operation left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DroppedMarks {
    /// The source face, by its part version and key.
    pub face: EntityIdentity,
    /// How many of the face's marks were left out.
    pub count: usize,
}

impl OperationReport {
    /// The values `row` gives for each result body of [`body_sources`](Self::body_sources) with
    /// each of its source bodies' part version and key: the targets' values first, then the tools',
    /// each in operand order.
    pub fn body_operands<T>(&self, row: impl Fn(BodyKey, PartKey, BodyKey) -> T) -> [Vec<T>; 2] {
        let mut lists = [Vec::new(), Vec::new()];
        for (&result, group) in &self.body_sources {
            for (list, inputs) in lists.iter_mut().zip([&group.targets, &group.tools]) {
                list.extend(inputs.iter().map(|&(part, body)| row(result, part, body)));
            }
        }
        lists
    }
}

struct ReportEntities {
    chain_inputs: BTreeSet<EntityIdentity>,
    continued_inputs: BTreeSet<Entity>,
    body_sources: BTreeMap<BodyKey, BodySources>,
    made: Vec<Entity>,
    changed: Vec<Entity>,
    removed: Vec<Entity>,
    sources: Vec<(Entity, EntityIdentity)>,
}

impl ReportEntities {
    fn finish(
        self,
        revisions: ChangeMap,
        tolerances: Vec<ToleranceEvent>,
        annotations: AnnotationEvents,
        unresolved: Vec<Entity>,
    ) -> OperationReport {
        OperationReport {
            input: revisions.source(),
            output: revisions.target(),
            revisions,
            made: self.made,
            changed: self.changed,
            removed: self.removed,
            chain_inputs: self.chain_inputs,
            unresolved,
            continued_inputs: self.continued_inputs,
            sources: self.sources,
            body_sources: self.body_sources,
            tolerances,
            dropped_marks: annotations.dropped_marks,
            dropped_threads: annotations.dropped_threads,
            made_threads: annotations.made_threads,
        }
    }
}

/// A record an entity came from, and whether the entity continues it (as a trimmed or split face
/// continues the face it was cut from) rather than being made from it.
pub(super) type Origin = (SourceEntity, bool);

#[derive(Default)]
pub(super) struct History {
    bodies: BTreeMap<BodyKey, BodySources>,
    body_order: [BTreeMap<(PartKey, BodyKey), usize>; 2],
    entries: BTreeMap<Entity, Vec<(PartKey, Vec<Origin>)>>,
}

impl History {
    pub(super) fn revised_owners(&self) -> impl Iterator<Item = Owner> + '_ {
        self.entries.keys().filter_map(|entity| entity.owner())
    }

    /// The records of other versions that `source` came from, each marked as continued or not.
    pub fn sources(
        &self,
        source: &SourceEntity,
        operation: &Operation,
    ) -> Result<Vec<Origin>, OperationError> {
        if !source.context.is_valid() {
            return Err(ContextError::Aborted.into());
        }
        if operation.working.context().same_operation(&source.context) {
            if let Some(entries) = self.entries.get(&source.entity)
                && let Some((_, sources)) = entries
                    .iter()
                    .rev()
                    .find(|(key, _)| key.version() <= source.context.key().version())
            {
                return Ok(sources.clone());
            }
            if operation
                .original
                .contains(source.entity, &operation.original_owners)
            {
                return Ok(vec![(
                    SourceEntity {
                        context: operation.changes.source.clone(),
                        entity: source.entity,
                        chain: operation.original.is_chain(source.entity),
                        contribution_only: false,
                    },
                    true,
                )]);
            }
            return Ok(Vec::new());
        }
        Ok(vec![(source.clone(), true)])
    }

    pub fn record(&mut self, entity: Entity, context: PartKey, mut sources: Vec<Origin>) {
        // A record both continued and made from is continued.
        sources.sort_by_key(|(source, continues)| (source.identity(), !continues));
        sources.dedup_by_key(|(source, _)| source.identity());
        self.entries
            .entry(entity)
            .or_default()
            .push((context, sources));
    }

    /// For each record of the working part, the records of the input part it came from, each
    /// marked as continued or not. A Boolean's result body continues its input part's bodies.
    pub(super) fn links(
        &self,
        operation: &Operation,
    ) -> Result<BTreeMap<Entity, BTreeSet<(Entity, bool)>>, OperationError> {
        let part = operation.part()?;
        let input = operation.changes.source();
        let mut links = BTreeMap::<Entity, BTreeSet<(Entity, bool)>>::new();
        for &entity in self.entries.keys() {
            if !part.geometry.contains(entity, &part.owners) {
                continue;
            }
            let current = SourceEntity {
                context: part.context().clone(),
                entity,
                chain: part.geometry.is_chain(entity),
                contribution_only: false,
            };
            let origins = self
                .sources(&current, operation)?
                .into_iter()
                .filter(|(source, _)| source.context.key() == input)
                .map(|(source, continues)| (source.entity, continues));
            links.entry(entity).or_default().extend(origins);
        }
        for (&body, group) in &self.bodies {
            if !part.owners.bodies.contains_key(body) {
                continue;
            }
            let origins = group
                .targets
                .iter()
                .chain(&group.tools)
                .filter(|(part, _)| *part == input)
                .map(|&(_, key)| (Entity::Body(key), true));
            links.entry(Entity::Body(body)).or_default().extend(origins);
        }
        Ok(links)
    }

    fn report_entities(&self, operation: &Operation) -> Result<ReportEntities, OperationError> {
        let part = operation.part()?;
        let mut changed = Vec::new();
        let mut removed = Vec::new();
        for (old, new) in operation.changes.replacements() {
            if let Some(new) = new {
                changed.push(new);
            } else {
                removed.push(old);
            }
        }
        let made = operation.changes.created.iter().copied().collect();
        let mut sources = Vec::new();
        let mut continued_inputs = BTreeSet::new();
        let input = operation.changes.source();
        let mut chain_inputs = removed
            .iter()
            .copied()
            .filter(|&key| operation.original.is_chain(key))
            .map(|key| EntityIdentity { part: input, key })
            .collect::<BTreeSet<_>>();
        for &entity in self.entries.keys() {
            if part.geometry.contains(entity, &part.owners) {
                let current = SourceEntity {
                    context: part.context().clone(),
                    entity,
                    chain: part.geometry.is_chain(entity),
                    contribution_only: false,
                };
                for (source, continues) in self.sources(&current, operation)? {
                    let identity = source.identity();
                    if continues
                        && identity.part == input
                        && std::mem::discriminant(&entity) == std::mem::discriminant(&identity.key)
                    {
                        continued_inputs.insert(identity.key);
                    }
                    if source.chain {
                        chain_inputs.insert(identity);
                    }
                    sources.push((entity, identity));
                }
            }
        }
        Ok(ReportEntities {
            chain_inputs,
            continued_inputs,
            body_sources: self
                .bodies
                .iter()
                .filter(|(key, _)| part.owners.bodies.contains_key(**key))
                .map(|(&key, group)| (key, group.clone()))
                .collect(),
            made,
            changed,
            removed,
            sources,
        })
    }
}

impl super::Geometry {
    fn is_chain(&self, entity: Entity) -> bool {
        match entity {
            Entity::Profile(key) => self
                .profiles
                .get(key)
                .is_some_and(|profile| profile.kind == crate::geometry::ProfileKind::Chain),
            _ => false,
        }
    }

    pub(super) fn contains(&self, entity: Entity, owners: &owners::OwnerTables) -> bool {
        match entity {
            Entity::Vertex(key) => self.vertices.contains_key(key),
            Entity::Curve(key) => self.curves.contains_key(key),
            Entity::Surface(key) => self.surfaces.contains_key(key),
            Entity::Edge(key) => self.edges.contains_key(key),
            Entity::Face(key) => self.faces.contains_key(key),
            Entity::Shell(key) => self.shells.contains_key(key),
            Entity::Body(key) => owners.bodies.contains_key(key),
            Entity::Sheet(key) => owners.sheets.contains_key(key),
            Entity::Wireframe(key) => owners.wireframes.contains_key(key),
            Entity::Mark(key) => self.marks.contains_key(key),
            Entity::Profile(key) => self.profiles.contains_key(key),
            Entity::Thread(key) => self.threads.contains_key(key),
            Entity::FaceNote(key) => self.face_notes.contains_key(key),
        }
    }
}

fn check_source(
    context: &PartContext,
    editing: Option<&PartContext>,
) -> Result<(), OperationError> {
    if !context.is_valid() {
        return Err(ContextError::Aborted.into());
    }
    if context.is_committed() || editing.is_some_and(|own| own.same_operation(context)) {
        return Ok(());
    }
    Err(OperationError::UnacceptedSource)
}

impl Part {
    /// Checks whether an independent operation may name this version in its published report.
    pub fn check_committed_source(&self) -> Result<(), OperationError> {
        self.check_ownership()?;
        check_source(self.context(), None)
    }

    /// The record `entity` of this version as a [`SourceEntity`], which [`Batch::add_source`] can
    /// name as a record's origin.
    ///
    /// # Errors
    ///
    /// [`OperationError::IncompleteOwnership`] where a record of the part has no owner,
    /// [`OperationError::Context`] where the part comes from an aborted operation, and
    /// [`OperationError::Access`] where the part has no such record.
    pub fn source(&self, entity: Entity) -> Result<SourceEntity, OperationError> {
        self.check_ownership()?;
        self.local_source(entity)
    }

    pub(super) fn local_source(&self, entity: Entity) -> Result<SourceEntity, OperationError> {
        if !self.context().is_valid() {
            return Err(ContextError::Aborted.into());
        }
        if !self.geometry.contains(entity, &self.owners) {
            return Err(self.missing(entity).into());
        }
        Ok(SourceEntity {
            context: self.context().clone(),
            entity,
            chain: self.geometry.is_chain(entity),
            contribution_only: false,
        })
    }

    /// Every record of this version: vertices, curves, surfaces, edges, faces, shells, owners, then
    /// marks, profiles, threads and face notes, each kind in key order.
    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.geometry
            .vertices
            .iter()
            .map(|(key, _)| Entity::Vertex(key))
            .chain(
                self.geometry
                    .curves
                    .iter()
                    .map(|(key, _)| Entity::Curve(key)),
            )
            .chain(
                self.geometry
                    .surfaces
                    .iter()
                    .map(|(key, _)| Entity::Surface(key)),
            )
            .chain(self.geometry.edges.iter().map(|(key, _)| Entity::Edge(key)))
            .chain(self.geometry.faces.iter().map(|(key, _)| Entity::Face(key)))
            .chain(
                self.geometry
                    .shells
                    .iter()
                    .map(|(key, _)| Entity::Shell(key)),
            )
            .chain(self.owners().map(Entity::from))
            .chain(self.geometry.marks.iter().map(|(key, _)| Entity::Mark(key)))
            .chain(
                self.geometry
                    .profiles
                    .iter()
                    .map(|(key, _)| Entity::Profile(key)),
            )
            .chain(
                self.geometry
                    .threads
                    .iter()
                    .map(|(key, _)| Entity::Thread(key)),
            )
            .chain(
                self.geometry
                    .face_notes
                    .iter()
                    .map(|(key, _)| Entity::FaceNote(key)),
            )
    }
}

impl ChangeMap {
    /// The record of the target version that `entity` of the source version became; `None` where it
    /// was removed.
    ///
    /// # Errors
    ///
    /// As the method for `entity`'s kind, such as [`face`](Self::face).
    pub fn entity(&self, entity: Entity) -> Result<Option<Entity>, OperationError> {
        match entity {
            Entity::Vertex(key) => self.vertex(key).map(|key| key.map(Entity::Vertex)),
            Entity::Curve(key) => self.curve(key).map(|key| key.map(Entity::Curve)),
            Entity::Surface(key) => self.surface(key).map(|key| key.map(Entity::Surface)),
            Entity::Edge(key) => self.edge(key).map(|key| key.map(Entity::Edge)),
            Entity::Face(key) => self.face(key).map(|key| key.map(Entity::Face)),
            Entity::Shell(key) => self.shell(key).map(|key| key.map(Entity::Shell)),
            Entity::Body(key) => self.body(key).map(|key| key.map(Entity::Body)),
            Entity::Sheet(key) => self.sheet(key).map(|key| key.map(Entity::Sheet)),
            Entity::Wireframe(key) => self.wireframe(key).map(|key| key.map(Entity::Wireframe)),
            Entity::Mark(key) => self.mark(key).map(|key| key.map(Entity::Mark)),
            Entity::Profile(key) => self.profile(key).map(|key| key.map(Entity::Profile)),
            Entity::Thread(key) => self.thread(key).map(|key| key.map(Entity::Thread)),
            Entity::FaceNote(key) => self.face_note(key).map(|key| key.map(Entity::FaceNote)),
        }
    }

    pub(super) fn replacements(&self) -> impl Iterator<Item = (Entity, Option<Entity>)> + '_ {
        self.vertices
            .iter()
            .map(|(&old, &new)| (Entity::Vertex(old), new.map(Entity::Vertex)))
            .chain(
                self.curves
                    .iter()
                    .map(|(&old, &new)| (Entity::Curve(old), new.map(Entity::Curve))),
            )
            .chain(
                self.surfaces
                    .iter()
                    .map(|(&old, &new)| (Entity::Surface(old), new.map(Entity::Surface))),
            )
            .chain(
                self.edges
                    .iter()
                    .map(|(&old, &new)| (Entity::Edge(old), new.map(Entity::Edge))),
            )
            .chain(
                self.faces
                    .iter()
                    .map(|(&old, &new)| (Entity::Face(old), new.map(Entity::Face))),
            )
            .chain(
                self.shells
                    .iter()
                    .map(|(&old, &new)| (Entity::Shell(old), new.map(Entity::Shell))),
            )
            .chain(
                self.owner_replacements()
                    .map(|(old, new)| (old.into(), new.map(Entity::from))),
            )
            .chain(
                self.marks
                    .iter()
                    .map(|(&old, &new)| (Entity::Mark(old), new.map(Entity::Mark))),
            )
            .chain(
                self.profiles
                    .iter()
                    .map(|(&old, &new)| (Entity::Profile(old), new.map(Entity::Profile))),
            )
            .chain(
                self.threads
                    .iter()
                    .map(|(&old, &new)| (Entity::Thread(old), new.map(Entity::Thread))),
            )
            .chain(
                self.face_notes
                    .iter()
                    .map(|(&old, &new)| (Entity::FaceNote(old), new.map(Entity::FaceNote))),
            )
    }
}

impl Operation {
    /// Checks that this operation may name records of `source` as origins: `source` is a committed
    /// version, or a version made by this operation.
    ///
    /// # Errors
    ///
    /// [`OperationError::UnacceptedSource`] where `source` is from another operation that has not
    /// committed, [`OperationError::Context`] where it comes from an aborted operation, and
    /// [`OperationError::IncompleteOwnership`] where a record of it has no owner.
    pub fn check_source_part(&self, source: &Part) -> Result<(), OperationError> {
        source.check_ownership()?;
        self.check_source_context(source.context())
    }

    pub(super) fn check_source_context(&self, context: &PartContext) -> Result<(), OperationError> {
        check_source(context, Some(self.working.context()))
    }

    /// The records of other versions that `source` came from. A record made or changed by this
    /// operation gives the origins noted for it, or none; a record of the input part or of another
    /// part gives itself.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure, and [`OperationError::Context`] where `source` comes from
    /// an aborted operation.
    pub fn source_origins(
        &self,
        source: &SourceEntity,
    ) -> Result<Vec<EntityIdentity>, OperationError> {
        self.part()?;
        self.provenance.sources(source, self).map(|sources| {
            sources
                .iter()
                .map(|(source, _)| source.identity())
                .collect()
        })
    }

    /// Sets the operand order a Boolean's [`BodySources`] are sorted in: the input part's bodies in
    /// key order as targets, then each of `tools` in the order first given. Call it before the
    /// Boolean groups, copies or joins the bodies.
    pub fn register_body_operands(&mut self, tools: impl IntoIterator<Item = (PartKey, BodyKey)>) {
        let [targets, tool_order] = &mut self.provenance.body_order;
        if targets.is_empty() {
            let input = self.changes.source.key();
            targets.extend(
                self.original_owners
                    .bodies
                    .keys()
                    .enumerate()
                    .map(|(i, key)| ((input, key), i)),
            );
        }
        for tool in tools {
            let ordinal = tool_order.len();
            tool_order.entry(tool).or_insert(ordinal);
        }
    }

    /// Records that the body `result` comes from the bodies of `targets` and `tools`, which the
    /// report's [`body_sources`](OperationReport::body_sources) gives. A target that is a result
    /// this operation recorded before gives that result's sources.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure, an [`OperationError::Access`] where the working part has no
    /// body `result`, and [`OperationError::UnacceptedSource`] where a source is from another
    /// operation that has not committed.
    pub fn record_body_sources(
        &mut self,
        result: BodyKey,
        targets: &[SourceEntity],
        tools: &[SourceEntity],
    ) -> Result<(), OperationError> {
        self.part()?.body(result)?;
        let mut group = BodySources::default();
        for (target, inputs) in [(true, targets), (false, tools)] {
            for input in inputs {
                self.check_source_context(&input.context)?;
                if target
                    && self.working.context().same_operation(&input.context)
                    && let Entity::Body(key) = input.entity
                    && let Some(previous) = self.provenance.bodies.get(&key)
                {
                    for source in &previous.targets {
                        if !group.targets.contains(source) {
                            group.targets.push(*source);
                        }
                    }
                    for source in &previous.tools {
                        if !group.tools.contains(source) {
                            group.tools.push(*source);
                        }
                    }
                    continue;
                }
                let list = if target {
                    &mut group.targets
                } else {
                    &mut group.tools
                };
                for source in self.source_origins(input)? {
                    if let Entity::Body(key) = source.key {
                        list.push((source.part, key));
                    }
                }
            }
        }
        for (inputs, order) in [&mut group.targets, &mut group.tools]
            .into_iter()
            .zip(&self.provenance.body_order)
        {
            inputs.sort_by_key(|input| order.get(input).copied().unwrap_or(usize::MAX));
            inputs.dedup();
        }
        self.provenance.bodies.insert(result, group);
        Ok(())
    }

    /// The [`OperationReport`] of the operation so far, from its input to its working part.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure, and [`OperationError::Context`] where it was aborted.
    pub fn report(&self) -> Result<OperationReport, OperationError> {
        let entities = self.provenance.report_entities(self)?;
        Ok(entities.finish(
            self.changes.clone(),
            self.tolerances.clone(),
            self.annotations.clone(),
            self.unresolved.iter().copied().collect(),
        ))
    }

    /// Commits the operation, as [`commit`](Self::commit) does, and gives the new version with its
    /// [`OperationReport`], which holds the map from the input's keys.
    ///
    /// # Errors
    ///
    /// As [`commit`](Self::commit).
    pub fn commit_report(mut self) -> Result<(Part, OperationReport), OperationError> {
        let entities = self.provenance.report_entities(&self)?;
        let tolerances = std::mem::take(&mut self.tolerances);
        let annotations = std::mem::take(&mut self.annotations);
        let unresolved = self.unresolved.iter().copied().collect();
        let (part, changes) = self.commit()?;
        Ok((
            part,
            entities.finish(changes, tolerances, annotations, unresolved),
        ))
    }

    /// Commits the operation, as [`commit_report`](Self::commit_report) does, and also gives a copy
    /// of the report's [`ChangeMap`].
    ///
    /// # Errors
    ///
    /// As [`commit`](Self::commit).
    pub fn commit_with_report(self) -> Result<(Part, ChangeMap, OperationReport), OperationError> {
        let (part, report) = self.commit_report()?;
        Ok((part, report.revisions.clone(), report))
    }
}

impl Part {
    /// Replaces this part with the result of `edit`, as [`Part::edit`] does, and gives the
    /// operation's [`OperationReport`].
    ///
    /// # Errors
    ///
    /// As [`Part::edit`].
    pub fn edit_with_report<E: From<OperationError>>(
        &mut self,
        edit: impl FnOnce(&mut Operation) -> Result<(), E>,
    ) -> Result<OperationReport, E> {
        let mut operation = self.start_edit()?;
        operation.step(edit)?;
        let (part, report) = operation.commit_report()?;
        *self = part;
        Ok(report)
    }
}

impl Batch<'_> {
    pub(super) fn record_tolerances(&mut self, result: &BatchResult) {
        let events = std::mem::take(&mut self.tolerances)
            .into_iter()
            .filter_map(|event| {
                let target = match event.target.resolved(result) {
                    Some(entity) => EntityIdentity {
                        part: result.changes.target.key(),
                        key: entity,
                    },
                    None => EntityIdentity {
                        part: result.changes.source.key(),
                        key: event.target.existing()?,
                    },
                };
                Some(ToleranceEvent {
                    target,
                    from: event.from,
                    to: event.to,
                    reason: event.reason,
                })
            });
        self.operation.tolerances.extend(events);
    }

    pub(super) fn record_provenance(&mut self, result: &BatchResult) -> Result<(), OperationError> {
        let mut outputs = BTreeMap::<Entity, Vec<Origin>>::new();
        for (old, new) in result.changes.replacements() {
            if let (Entity::Body(before), Some(Entity::Body(after))) = (old, new)
                && let Some(sources) = self.operation.provenance.bodies.get(&before).cloned()
            {
                self.operation.provenance.bodies.insert(after, sources);
            }
            if let Some(new) = new {
                let source = SourceEntity {
                    context: result.changes.source.clone(),
                    entity: old,
                    chain: self.operation.original.is_chain(old),
                    contribution_only: false,
                };
                outputs.insert(
                    new,
                    self.operation.provenance.sources(&source, self.operation)?,
                );
            }
        }
        for (target, sources) in &self.sources {
            let Some(entity) = target.resolved(result) else {
                continue;
            };
            let output = match outputs.entry(entity) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let old = SourceEntity {
                        context: result.changes.source.clone(),
                        entity,
                        chain: self.operation.original.is_chain(entity),
                        contribution_only: false,
                    };
                    let inherited = if self
                        .operation
                        .original
                        .contains(entity, &self.operation.original_owners)
                        || self.operation.provenance.entries.contains_key(&entity)
                    {
                        self.operation.provenance.sources(&old, self.operation)?
                    } else {
                        Vec::new()
                    };
                    entry.insert(inherited)
                }
            };
            let origins = sources
                .iter()
                .map(|(source, continues)| {
                    let origins = self.operation.provenance.sources(source, self.operation)?;
                    Ok(origins
                        .into_iter()
                        .map(move |(origin, through)| (origin, through && *continues)))
                })
                .collect::<Result<Vec<_>, OperationError>>()?
                .into_iter()
                .flatten();
            output.extend(origins);
        }
        let made = (result.made_marks.iter())
            .map(|(mark, sources)| (Entity::Mark(*mark), sources))
            .chain(
                (result.made_threads.iter())
                    .map(|(thread, sources)| (Entity::Thread(*thread), sources)),
            )
            .chain(
                (result.made_face_notes.iter())
                    .map(|(note, sources)| (Entity::FaceNote(*note), sources)),
            );
        for (entity, sources) in made {
            let output = outputs.entry(entity).or_default();
            for source in sources {
                output.extend(self.operation.provenance.sources(source, self.operation)?);
            }
        }
        outputs.into_iter().for_each(|(entity, sources)| {
            self.operation
                .provenance
                .record(entity, result.changes.target.key(), sources);
        });
        Ok(())
    }
}
