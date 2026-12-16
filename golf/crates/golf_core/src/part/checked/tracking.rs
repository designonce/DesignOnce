/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The identities a part keeps for its records through edits and forks.

use super::*;

/// The kinds of record whose identity a [`Part`] keeps through edits.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum TrackedKind {
    /// A [`Vertex`].
    Vertex,
    /// An [`Edge`].
    Edge,
    /// A [`Face`].
    Face,
    /// A solid [`Body`].
    Body,
    /// A [`Sheet`].
    Sheet,
    /// A [`Wireframe`].
    Wireframe,
    /// A [`Mark`].
    Mark,
    /// A [`Profile`].
    Profile,
    /// A [`ThreadNote`].
    Thread,
    /// A [`FaceNote`].
    FaceNote,
}

impl TrackedKind {
    /// Every kind, in the order [`TrackingBounds`] lists them.
    pub const ALL: [Self; KINDS] = [
        Self::Vertex,
        Self::Edge,
        Self::Face,
        Self::Body,
        Self::Sheet,
        Self::Wireframe,
        Self::Mark,
        Self::Profile,
        Self::Thread,
        Self::FaceNote,
    ];

    fn of(entity: Entity) -> Option<(Self, Key<()>)> {
        Some(match entity {
            Entity::Vertex(key) => (Self::Vertex, key.cast()),
            Entity::Edge(key) => (Self::Edge, key.cast()),
            Entity::Face(key) => (Self::Face, key.cast()),
            Entity::Body(key) => (Self::Body, key.cast()),
            Entity::Sheet(key) => (Self::Sheet, key.cast()),
            Entity::Wireframe(key) => (Self::Wireframe, key.cast()),
            Entity::Mark(key) => (Self::Mark, key.cast()),
            Entity::Profile(key) => (Self::Profile, key.cast()),
            Entity::Thread(key) => (Self::Thread, key.cast()),
            Entity::FaceNote(key) => (Self::FaceNote, key.cast()),
            _ => return None,
        })
    }

    fn entity(self, key: Key<()>) -> Entity {
        match self {
            Self::Vertex => Entity::Vertex(key.cast()),
            Self::Edge => Entity::Edge(key.cast()),
            Self::Face => Entity::Face(key.cast()),
            Self::Body => Entity::Body(key.cast()),
            Self::Sheet => Entity::Sheet(key.cast()),
            Self::Wireframe => Entity::Wireframe(key.cast()),
            Self::Mark => Entity::Mark(key.cast()),
            Self::Profile => Entity::Profile(key.cast()),
            Self::Thread => Entity::Thread(key.cast()),
            Self::FaceNote => Entity::FaceNote(key.cast()),
        }
    }

    fn keys(self, part: &Part) -> Vec<Key<()>> {
        match self {
            Self::Vertex => part.geometry.vertices.keys().map(Key::cast).collect(),
            Self::Edge => part.geometry.edges.keys().map(Key::cast).collect(),
            Self::Face => part.geometry.faces.keys().map(Key::cast).collect(),
            Self::Body => part.owners.bodies.keys().map(Key::cast).collect(),
            Self::Sheet => part.owners.sheets.keys().map(Key::cast).collect(),
            Self::Wireframe => part.owners.wireframes.keys().map(Key::cast).collect(),
            Self::Mark => part.geometry.marks.keys().map(Key::cast).collect(),
            Self::Profile => part.geometry.profiles.keys().map(Key::cast).collect(),
            Self::Thread => part.geometry.threads.keys().map(Key::cast).collect(),
            Self::FaceNote => part.geometry.face_notes.keys().map(Key::cast).collect(),
        }
    }
}

impl fmt::Display for TrackedKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Vertex => "vertex",
            Self::Edge => "edge",
            Self::Face => "face",
            Self::Body => "body",
            Self::Sheet => "sheet",
            Self::Wireframe => "wireframe",
            Self::Mark => "mark",
            Self::Profile => "profile",
            Self::Thread => "thread",
            Self::FaceNote => "face note",
        };
        f.write_str(name)
    }
}

const KINDS: usize = 10;

/// A record type whose identity a [`Part`] keeps: its [`StableId`]s name records of this type only.
pub trait Tracked: 'static {
    /// The kind of record.
    const KIND: TrackedKind;
}

impl Tracked for Vertex {
    const KIND: TrackedKind = TrackedKind::Vertex;
}

impl Tracked for Edge {
    const KIND: TrackedKind = TrackedKind::Edge;
}

impl Tracked for Face {
    const KIND: TrackedKind = TrackedKind::Face;
}

impl Tracked for Body {
    const KIND: TrackedKind = TrackedKind::Body;
}

impl Tracked for Sheet {
    const KIND: TrackedKind = TrackedKind::Sheet;
}

impl Tracked for Wireframe {
    const KIND: TrackedKind = TrackedKind::Wireframe;
}

impl Tracked for Mark {
    const KIND: TrackedKind = TrackedKind::Mark;
}

impl Tracked for Profile {
    const KIND: TrackedKind = TrackedKind::Profile;
}

impl Tracked for ThreadNote {
    const KIND: TrackedKind = TrackedKind::Thread;
}

impl Tracked for FaceNote {
    const KIND: TrackedKind = TrackedKind::FaceNote;
}

/// The identity of a record of the type `T` within a part's history. Records an edit continues keep
/// it; a split or merge gives the pieces new ones, which the old identity leads to.
pub struct StableId<T> {
    value: u64,
    kind: PhantomData<fn() -> T>,
}

impl<T> StableId<T> {
    /// The identity numbered `value`.
    pub const fn new(value: u64) -> Self {
        Self {
            value,
            kind: PhantomData,
        }
    }

    /// The identity's number, unique for its kind within one history.
    pub const fn value(self) -> u64 {
        self.value
    }
}

impl<T> Clone for StableId<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for StableId<T> {}

impl<T> PartialEq for StableId<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T> Eq for StableId<T> {}

impl<T> PartialOrd for StableId<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<T> Ord for StableId<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.value.cmp(&other.value)
    }
}

/// Written as its number.
impl<T> serde::Serialize for StableId<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.value)
    }
}

impl<'de, T> serde::Deserialize<'de> for StableId<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        u64::deserialize(deserializer).map(Self::new)
    }
}

impl<T> std::hash::Hash for StableId<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}

impl<T: Tracked> fmt::Debug for StableId<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", T::KIND, self.value)
    }
}

/// A [`StableId`] with the version of the part it was read from, which says which histories may
/// resolve it.
pub struct TrackedId<T> {
    /// The part version the identity was read from.
    pub issuer: PartKey,
    /// The identity.
    pub id: StableId<T>,
}

impl<T> Clone for TrackedId<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for TrackedId<T> {}

impl<T> PartialEq for TrackedId<T> {
    fn eq(&self, other: &Self) -> bool {
        self.issuer == other.issuer && self.id == other.id
    }
}

impl<T> Eq for TrackedId<T> {}

impl<T> std::hash::Hash for TrackedId<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.issuer.hash(state);
        self.id.hash(state);
    }
}

impl<T: Tracked> fmt::Debug for TrackedId<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}@{}", self.id, self.issuer)
    }
}

/// Why an identity could not be read or resolved.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TrackingError {
    /// The part has no record with the key.
    #[error("part {part} has no {kind} {key:?}")]
    Missing {
        /// The part version read.
        part: PartKey,
        /// The kind of record.
        kind: TrackedKind,
        /// The key looked up.
        key: Key<()>,
    },
    /// The identity was read from a part that is neither this part's history nor one it was forked
    /// from.
    #[error("{kind} #{id} was read from part {issuer}, which part {part} does not descend from")]
    ForeignPart {
        /// The part version that gave the identity.
        issuer: PartKey,
        /// The part version asked to resolve it.
        part: PartKey,
        /// The kind of record.
        kind: TrackedKind,
        /// The identity's number.
        id: u64,
    },
    /// The identity was made in the part's source after this part was forked from it.
    #[error("{kind} #{id} was made in part {issuer} after part {part} was forked from it")]
    NotInherited {
        /// The part version that gave the identity.
        issuer: PartKey,
        /// The part version asked to resolve it.
        part: PartKey,
        /// The kind of record.
        kind: TrackedKind,
        /// The identity's number.
        id: u64,
    },
    /// An edit could not say what some record this identity leads to became.
    #[error("an edit of part {part} could not say what {kind} #{id} became")]
    Unresolved {
        /// The part version asked to resolve it.
        part: PartKey,
        /// The kind of record.
        kind: TrackedKind,
        /// The identity's number.
        id: u64,
    },
}

/// What one identity of a kind leads to in a part's history.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TrackedNode {
    /// The record with this key holds the identity.
    Live(u64),
    /// The identity's records became the records of these identities.
    Next(Arc<[u64]>),
    /// The identity's record was removed.
    Deleted,
    /// An edit could not say what the identity's record became; these are the successors it did
    /// name.
    Unresolved(Arc<[u64]>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Graph {
    nodes: Vec<TrackedNode>,
    live: BTreeMap<Key<()>, u64>,
}

impl Graph {
    fn push(&mut self, key: Key<()>) -> u64 {
        let id = self.nodes.len() as u64;
        self.nodes.push(TrackedNode::Live(key.to_bits()));
        self.live.insert(key, id);
        id
    }

    /// The current keys `id` leads to, each once, in key order.
    fn resolve(&self, id: u64) -> Result<BTreeSet<Key<()>>, u64> {
        let mut found = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut stack = vec![id];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            match self.nodes.get(id as usize).ok_or(id)? {
                TrackedNode::Live(bits) => {
                    found.insert(Key::from_bits(*bits).ok_or(id)?);
                }
                TrackedNode::Next(next) => stack.extend(next.iter().copied()),
                TrackedNode::Deleted => {}
                TrackedNode::Unresolved(_) => return Err(id),
            }
        }
        Ok(found)
    }

    fn flattened(&self) -> Self {
        let nodes = (0..self.nodes.len() as u64)
            .map(|id| match &self.nodes[id as usize] {
                TrackedNode::Next(_) => match self.resolve(id) {
                    Ok(keys) if keys.is_empty() => TrackedNode::Deleted,
                    Ok(keys) => TrackedNode::Next(keys.iter().map(|key| self.live[key]).collect()),
                    Err(_) => TrackedNode::Unresolved(Arc::default()),
                },
                TrackedNode::Unresolved(_) => TrackedNode::Unresolved(Arc::default()),
                node => node.clone(),
            })
            .collect();
        Self {
            nodes,
            live: self.live.clone(),
        }
    }
}

/// How many identities of each kind a history had made, in the order of [`TrackedKind::ALL`].
pub type TrackingBounds = [u64; KINDS];

/// A fork in a part's history: the version copied, and the identities that existed then.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ForkLink {
    /// The version the fork copied.
    pub source: PartKey,
    /// Whether that version was still the first version of its own history.
    pub source_unedited: bool,
    /// Whether the fork copied every owner of the source.
    pub whole: bool,
    /// Whether the fork is the source restored from a saved copy, rather than a fork made by an
    /// edit or a script.
    pub restored: bool,
    /// How many identities of each kind the source's history had made.
    pub bounds: TrackingBounds,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Tracking {
    graphs: [Arc<Graph>; KINDS],
    ancestry: Arc<[ForkLink]>,
}

/// A part's identities in a form that can be saved, for [`Part::restore_tracking`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TrackingSnapshot {
    /// For each kind in the order of [`TrackedKind::ALL`], what each identity leads to, by number.
    pub nodes: Vec<Vec<TrackedNode>>,
    /// The forks this history descends from, oldest first.
    pub ancestry: Vec<ForkLink>,
    /// The version saved.
    pub revision: PartKey,
    /// Whether the version saved was not edited since its last fork.
    pub unedited: bool,
    /// The owners that make up the part, by their identities here.
    pub product: Product,
}

/// A part version's identities of some kinds, without its records, from
/// [`Part::tracking_table`]: what each identity led to at that version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackingTable {
    tracking: Tracking,
    revision: PartKey,
    kept: [bool; KINDS],
}

/// A [`TrackingTable`] as it is saved: the nodes of each kind, empty for kinds not kept.
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedTrackingTable {
    nodes: Vec<Vec<TrackedNode>>,
    ancestry: Vec<ForkLink>,
    revision: PartKey,
    kinds: Vec<TrackedKind>,
}

impl TrackingTable {
    /// The part version the identities are of.
    pub fn revision(&self) -> PartKey {
        self.revision
    }

    /// The records of [`revision`](Self::revision) that `id` leads to, as [`Part::resolve`]
    /// gave at that version.
    ///
    /// # Errors
    ///
    /// As [`Part::resolve`]. Every identity of a kind the table does not keep is
    /// [`TrackingError::ForeignPart`].
    pub fn resolve<T: Tracked>(&self, id: TrackedId<T>) -> Result<Vec<Key<T>>, TrackingError> {
        if !self.kept[T::KIND as usize] {
            return Err(TrackingError::ForeignPart {
                issuer: id.issuer,
                part: self.revision,
                kind: T::KIND,
                id: id.id.value(),
            });
        }
        self.tracking.resolve(self.revision, id)
    }

    /// Every record of the type `T` at [`revision`](Self::revision), in key order, with its
    /// identity.
    pub fn tracked<T: Tracked>(&self) -> impl Iterator<Item = (Key<T>, StableId<T>)> + '_ {
        self.tracking
            .graph(T::KIND)
            .live
            .iter()
            .map(|(&key, &id)| (key.cast(), StableId::new(id)))
    }

    /// The identity of the record `key` at [`revision`](Self::revision).
    pub fn stable_id<T: Tracked>(&self, key: Key<T>) -> Option<StableId<T>> {
        self.tracking
            .graph(T::KIND)
            .live
            .get(&key.cast())
            .map(|&id| StableId::new(id))
    }

    /// How many identities of `kind` the history had given out at
    /// [`revision`](Self::revision).
    pub fn given_out(&self, kind: TrackedKind) -> u64 {
        self.tracking.graph(kind).nodes.len() as u64
    }

    /// The forks the history descends from, oldest first.
    pub fn ancestry(&self) -> &[ForkLink] {
        self.tracking.ancestry()
    }
}

impl serde::Serialize for TrackingTable {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SavedTrackingTable {
            nodes: self
                .tracking
                .graphs
                .iter()
                .map(|graph| graph.nodes.clone())
                .collect(),
            ancestry: self.tracking.ancestry.to_vec(),
            revision: self.revision,
            kinds: TrackedKind::ALL
                .into_iter()
                .filter(|kind| self.kept[*kind as usize])
                .collect(),
        }
        .serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for TrackingTable {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let saved = SavedTrackingTable::deserialize(deserializer)?;
        let nodes: [Vec<TrackedNode>; KINDS] = saved
            .nodes
            .try_into()
            .map_err(|_| D::Error::custom("a tracking table needs one list per kind"))?;
        let graphs = nodes
            .into_iter()
            .map(|nodes| {
                let count = nodes.len();
                let mut live = BTreeMap::new();
                for (id, node) in nodes.iter().enumerate() {
                    let valid = match node {
                        TrackedNode::Live(bits) => Key::from_bits(*bits)
                            .is_some_and(|key| live.insert(key, id as u64).is_none()),
                        TrackedNode::Next(next) | TrackedNode::Unresolved(next) => {
                            next.iter().all(|&n| (n as usize) < count)
                        }
                        TrackedNode::Deleted => true,
                    };
                    if !valid {
                        return Err(D::Error::custom("an inconsistent tracking table"));
                    }
                }
                Ok(Arc::new(Graph { nodes, live }))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let graphs: [Arc<Graph>; KINDS] = graphs
            .try_into()
            .map_err(|_| D::Error::custom("a tracking table needs one list per kind"))?;
        Ok(Self {
            tracking: Tracking {
                graphs,
                ancestry: saved.ancestry.into(),
            },
            revision: saved.revision,
            kept: TrackedKind::ALL.map(|kind| saved.kinds.contains(&kind)),
        })
    }
}

/// The changes one committed operation made to the records of one kind.
struct Transitions {
    successors: BTreeMap<Key<()>, BTreeSet<Key<()>>>,
    predecessors: BTreeMap<Key<()>, usize>,
}

impl Tracking {
    pub(super) fn new_threads_since(&self, previous: &Self) -> usize {
        let first_new = previous.graph(TrackedKind::Thread).nodes.len() as u64;
        self.graph(TrackedKind::Thread)
            .live
            .values()
            .filter(|&&id| id >= first_new)
            .count()
    }

    fn graph(&self, kind: TrackedKind) -> &Graph {
        &self.graphs[kind as usize]
    }

    fn bounds(&self) -> TrackingBounds {
        TrackedKind::ALL.map(|kind| self.graph(kind).nodes.len() as u64)
    }

    pub(super) fn fork(&self, source: &Part, whole: bool, restored: bool) -> Self {
        let link = ForkLink {
            source: source.key(),
            source_unedited: source.key() == source.stream.initial_context().key(),
            whole,
            restored,
            bounds: self.bounds(),
        };
        Self {
            graphs: self.graphs.clone(),
            ancestry: self.ancestry.iter().cloned().chain([link]).collect(),
        }
    }

    pub(super) fn ancestry(&self) -> &[ForkLink] {
        &self.ancestry
    }

    /// The records of the version `revision` of this history that `id` leads to, as
    /// [`Part::resolve`] gives.
    fn resolve<T: Tracked>(
        &self,
        revision: PartKey,
        id: TrackedId<T>,
    ) -> Result<Vec<Key<T>>, TrackingError> {
        let local = self.local_id(revision, T::KIND, id.issuer, id.id.value())?;
        self.graph(T::KIND)
            .resolve(local)
            .map(|keys| keys.into_iter().map(Key::cast).collect())
            .map_err(|_| TrackingError::Unresolved {
                part: revision,
                kind: T::KIND,
                id: local,
            })
    }

    fn local_id(
        &self,
        revision: PartKey,
        kind: TrackedKind,
        issuer: PartKey,
        id: u64,
    ) -> Result<u64, TrackingError> {
        let error = |inherited: bool| {
            let part = revision;
            if inherited {
                TrackingError::NotInherited {
                    issuer,
                    part,
                    kind,
                    id,
                }
            } else {
                TrackingError::ForeignPart {
                    issuer,
                    part,
                    kind,
                    id,
                }
            }
        };
        let made = self.graph(kind).nodes.len() as u64;
        if issuer.stream() == revision.stream() {
            return if id < made { Ok(id) } else { Err(error(false)) };
        }
        let link = self
            .ancestry
            .iter()
            .rev()
            .find(|link| link.source.stream() == issuer.stream())
            .ok_or_else(|| error(false))?;
        if id < link.bounds[kind as usize] {
            Ok(id)
        } else {
            Err(error(true))
        }
    }

    /// Marks every identity whose record `keep` does not hold as removed.
    pub(super) fn restrict(&mut self, keep: &BTreeSet<Entity>) {
        for kind in TrackedKind::ALL {
            let graph = &self.graphs[kind as usize];
            let gone: Vec<_> = graph
                .live
                .iter()
                .filter(|(key, _)| !keep.contains(&kind.entity(**key)))
                .map(|(&key, &id)| (key, id))
                .collect();
            if gone.is_empty() {
                continue;
            }
            let graph = Arc::make_mut(&mut self.graphs[kind as usize]);
            for (key, id) in gone {
                graph.live.remove(&key);
                graph.nodes[id as usize] = TrackedNode::Deleted;
            }
        }
    }

    /// The identities after an operation from `input` (with these identities) to `output`.
    fn committed(
        &self,
        output: &Part,
        changes: &ChangeMap,
        links: &BTreeMap<Entity, BTreeSet<(Entity, bool)>>,
        unresolved: &BTreeSet<Entity>,
    ) -> Self {
        let mut next = self.clone();
        for kind in TrackedKind::ALL {
            let input = self.graph(kind);
            let quiet = changes.implicit_identity
                && !changes.changes_kind(kind)
                && !changes
                    .created
                    .iter()
                    .any(|entity| TrackedKind::of(*entity).is_some_and(|(k, _)| k == kind))
                && !links
                    .keys()
                    .chain(unresolved)
                    .any(|entity| TrackedKind::of(*entity).is_some_and(|(k, _)| k == kind));
            if quiet {
                continue;
            }
            let keys = kind.keys(output);
            let present = keys.iter().copied().collect::<BTreeSet<_>>();
            let transitions = Transitions::of(kind, input, &present, changes, links);
            next.graphs[kind as usize] =
                Arc::new(input.after(kind, &keys, &transitions, links, unresolved));
        }
        next
    }

    pub(super) fn snapshot(
        &self,
        revision: PartKey,
        unedited: bool,
        product: Product,
    ) -> TrackingSnapshot {
        TrackingSnapshot {
            nodes: self
                .graphs
                .iter()
                .map(|graph| graph.nodes.clone())
                .collect(),
            ancestry: self.ancestry.to_vec(),
            revision,
            unedited,
            product,
        }
    }
}

impl Transitions {
    fn of(
        kind: TrackedKind,
        input: &Graph,
        present: &BTreeSet<Key<()>>,
        changes: &ChangeMap,
        links: &BTreeMap<Entity, BTreeSet<(Entity, bool)>>,
    ) -> Self {
        let mut successors = BTreeMap::<Key<()>, BTreeSet<Key<()>>>::new();
        for &old in input.live.keys() {
            let next = changes
                .mapped(kind.entity(old))
                .and_then(TrackedKind::of)
                .filter(|(k, key)| *k == kind && present.contains(key));
            let entry = successors.entry(old).or_default();
            if let Some((_, new)) = next {
                entry.insert(new);
            }
        }
        for (&new, origins) in links {
            let Some((k, new)) = TrackedKind::of(new).filter(|(k, _)| *k == kind) else {
                continue;
            };
            debug_assert_eq!(k, kind);
            if !present.contains(&new) {
                continue;
            }
            for &(origin, continues) in origins {
                if let Some((k, old)) = TrackedKind::of(origin)
                    && continues
                    && k == kind
                    && let Some(entry) = successors.get_mut(&old)
                {
                    entry.insert(new);
                }
            }
        }
        let predecessors = successors.values().flatten().fold(
            BTreeMap::<Key<()>, usize>::new(),
            |mut counts, &new| {
                *counts.entry(new).or_default() += 1;
                counts
            },
        );
        Self {
            successors,
            predecessors,
        }
    }
}

impl Graph {
    fn after(
        &self,
        kind: TrackedKind,
        keys: &[Key<()>],
        transitions: &Transitions,
        links: &BTreeMap<Entity, BTreeSet<(Entity, bool)>>,
        unresolved: &BTreeSet<Entity>,
    ) -> Self {
        let mut graph = Self {
            nodes: self.nodes.clone(),
            live: BTreeMap::new(),
        };
        let contributed = links
            .iter()
            .filter(|(new, _)| TrackedKind::of(**new).is_some_and(|(k, _)| k == kind))
            .flat_map(|(_, origins)| origins)
            .filter(|(_, continues)| !continues)
            .filter_map(|(origin, _)| TrackedKind::of(*origin))
            .filter(|(k, _)| *k == kind)
            .map(|(_, key)| key)
            .collect::<BTreeSet<_>>();
        let mut split = Vec::new();
        for (&old, next) in &transitions.successors {
            let id = self.live[&old];
            let marked = unresolved.contains(&kind.entity(old));
            match next.iter().copied().collect::<Vec<_>>().as_slice() {
                &[new] if transitions.predecessors[&new] == 1 && !marked => {
                    graph.nodes[id as usize] = TrackedNode::Live(new.to_bits());
                    graph.live.insert(new, id);
                }
                [] if marked || contributed.contains(&old) => {
                    graph.nodes[id as usize] = TrackedNode::Unresolved(Arc::default());
                }
                [] => graph.nodes[id as usize] = TrackedNode::Deleted,
                _ => split.push((id, next, marked)),
            }
        }
        for &key in keys {
            if !graph.live.contains_key(&key) {
                graph.push(key);
            }
        }
        for (id, next, marked) in split {
            let next = next.iter().map(|key| graph.live[key]).collect();
            graph.nodes[id as usize] = if marked {
                TrackedNode::Unresolved(next)
            } else {
                TrackedNode::Next(next)
            };
        }
        graph
    }
}

impl ChangeMap {
    fn changes_kind(&self, kind: TrackedKind) -> bool {
        match kind {
            TrackedKind::Vertex => !self.vertices.is_empty(),
            TrackedKind::Edge => !self.edges.is_empty(),
            TrackedKind::Face => !self.faces.is_empty(),
            TrackedKind::Body => !self.bodies.is_empty(),
            TrackedKind::Sheet => !self.sheets.is_empty(),
            TrackedKind::Wireframe => !self.wireframes.is_empty(),
            TrackedKind::Mark => !self.marks.is_empty(),
            TrackedKind::Profile => !self.profiles.is_empty(),
            TrackedKind::Thread => !self.threads.is_empty(),
            TrackedKind::FaceNote => !self.face_notes.is_empty(),
        }
    }
}

impl Operation {
    /// Records that the operation cannot say what `entity`, a record of its input part, became:
    /// its identity then fails to resolve, even where the operation names some of its successors.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure, and an [`OperationError::Access`] where the input part has
    /// no such record.
    pub fn record_unresolved(&mut self, entity: Entity) -> Result<(), OperationError> {
        self.part()?;
        if !self.original.contains(entity, &self.original_owners) {
            return Err(AccessError::Missing {
                part: self.changes.source(),
                entity,
            }
            .into());
        }
        self.unresolved.insert(entity);
        Ok(())
    }

    /// A copy of the working part on a history of its own, as [`Part::detach`] gives, whose
    /// identities follow its records from the operation's input as a commit would.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure, and the errors of [`Part::detach`].
    pub fn detach_working(&self) -> Result<(Part, ChangeMap), OperationError> {
        let (mut part, changes) = self.part()?.detach()?;
        let tracking = self.committed_tracking()?;
        part.tracking = Arc::new(Tracking {
            ancestry: part.tracking.ancestry.clone(),
            ..tracking
        });
        Ok((part, changes))
    }

    pub(super) fn committed_tracking(&self) -> Result<Tracking, OperationError> {
        let links = self.provenance.links(self)?;
        Ok(self
            .working
            .tracking
            .committed(&self.working, &self.changes, &links, &self.unresolved))
    }
}

impl Part {
    /// The identity of the record `key` of this version.
    ///
    /// # Errors
    ///
    /// [`TrackingError::Missing`] where the part has no such record.
    pub fn stable_id<T: Tracked>(&self, key: Key<T>) -> Result<StableId<T>, TrackingError> {
        self.tracking
            .graph(T::KIND)
            .live
            .get(&key.cast())
            .map(|&id| StableId::new(id))
            .ok_or(TrackingError::Missing {
                part: self.key(),
                kind: T::KIND,
                key: key.cast(),
            })
    }

    /// Every record of the type `T`, in key order, with its identity.
    pub fn tracked<T: Tracked>(&self) -> impl Iterator<Item = (Key<T>, StableId<T>)> + '_ {
        self.tracking
            .graph(T::KIND)
            .live
            .iter()
            .map(|(&key, &id)| (key.cast(), StableId::new(id)))
    }

    /// The identity of the record `key`, with this version as its issuer.
    ///
    /// # Errors
    ///
    /// As [`stable_id`](Self::stable_id).
    pub fn tracked_id<T: Tracked>(&self, key: Key<T>) -> Result<TrackedId<T>, TrackingError> {
        Ok(TrackedId {
            issuer: self.key(),
            id: self.stable_id(key)?,
        })
    }

    /// The records of this version that `id` leads to, each once, in key order: none where its
    /// records were removed.
    ///
    /// The identity resolves where it was read from this part's history, or from a version this
    /// part was forked from, made before the fork.
    ///
    /// # Errors
    ///
    /// [`TrackingError::ForeignPart`] and [`TrackingError::NotInherited`] where it does not, and
    /// [`TrackingError::Unresolved`] where an edit could not say what one of its records became.
    pub fn resolve<T: Tracked>(&self, id: TrackedId<T>) -> Result<Vec<Key<T>>, TrackingError> {
        self.tracking.resolve(self.key(), id)
    }

    /// Whether the part's history has given out identity `id` of `kind`.
    pub(super) fn gave_out(&self, kind: TrackedKind, id: u64) -> bool {
        id < self.tracking.graph(kind).nodes.len() as u64
    }

    /// This version's identities of `kinds`, without its records, which resolve identities as
    /// this version does.
    pub fn tracking_table(&self, kinds: &[TrackedKind]) -> TrackingTable {
        TrackingTable {
            tracking: Tracking {
                graphs: TrackedKind::ALL.map(|kind| {
                    if kinds.contains(&kind) {
                        self.tracking.graphs[kind as usize].clone()
                    } else {
                        Arc::default()
                    }
                }),
                ancestry: self.tracking.ancestry.clone(),
            },
            revision: self.key(),
            kept: TrackedKind::ALL.map(|kind| kinds.contains(&kind)),
        }
    }

    /// Points every identity straight at the identities of the records it leads to, which keeps
    /// what each identity resolves to. The part's version and records do not change.
    pub fn flatten_tracking(&mut self) {
        self.tracking = Arc::new(Tracking {
            graphs: self
                .tracking
                .graphs
                .clone()
                .map(|graph| Arc::new(graph.flattened())),
            ancestry: self.tracking.ancestry.clone(),
        });
    }

    /// The forks this part's history descends from, oldest first.
    pub fn ancestry(&self) -> &[ForkLink] {
        self.tracking.ancestry()
    }

    /// Whether this part is a saved copy of a version of `issuer`'s history restored, with no
    /// fork made since but other restores: so that what a script saved with that version names
    /// the same records here.
    pub fn restored_from(&self, issuer: PartKey) -> bool {
        self.restored_from_stream(issuer.stream())
    }

    /// Whether this history was restored from `stream` without an intervening explicit fork.
    pub fn restored_from_stream(&self, stream: crate::part::PartStreamKey) -> bool {
        self.tracking
            .ancestry
            .iter()
            .rev()
            .take_while(|link| link.restored)
            .any(|link| link.source.stream() == stream)
    }

    /// The earliest version that this version holds the same model as, by its forks: this version
    /// where it was edited since its last fork, or else the version that fork copied, and so on
    /// back. Two parts with the same unchanged origin hold the same model.
    pub fn unchanged_origin(&self) -> PartKey {
        let mut origin = self.key();
        if origin != self.stream.initial_context().key() {
            return origin;
        }
        for link in self.tracking.ancestry.iter().rev() {
            if !link.whole {
                break;
            }
            origin = link.source;
            if !link.source_unedited {
                break;
            }
        }
        origin
    }

    /// The part's identities in a form that can be saved.
    pub fn tracking_snapshot(&self) -> TrackingSnapshot {
        self.tracking.snapshot(
            self.key(),
            self.key() == self.stream.initial_context().key(),
            self.metadata.product.clone(),
        )
    }

    /// Replaces this part's identities with saved ones for the same records, and makes this part
    /// a fork of the version they were saved from, on a history of its own. `renamed` gives the key of each record
    /// that has another key here than in the version saved; the rest keep theirs.
    ///
    /// # Errors
    ///
    /// [`ContextError::Inconsistent`] where the saved identities do not name exactly this part's
    /// records.
    pub fn restore_tracking(
        &mut self,
        snapshot: TrackingSnapshot,
        renamed: &BTreeMap<Entity, Entity>,
    ) -> Result<(), OperationError> {
        let TrackingSnapshot {
            nodes,
            ancestry,
            revision: source,
            unedited: source_unedited,
            product,
        } = snapshot;
        let nodes: [Vec<TrackedNode>; KINDS] = nodes
            .try_into()
            .map_err(|_| OperationError::from(ContextError::Inconsistent))?;
        let mut graphs = Vec::with_capacity(KINDS);
        for (kind, mut nodes) in TrackedKind::ALL.into_iter().zip(nodes) {
            let mut live = BTreeMap::new();
            let count = nodes.len();
            for (id, node) in nodes.iter_mut().enumerate() {
                let valid = match node {
                    TrackedNode::Live(bits) => {
                        let saved = Key::from_bits(*bits).ok_or(ContextError::Inconsistent)?;
                        let key = match renamed
                            .get(&kind.entity(saved))
                            .map(|&e| TrackedKind::of(e))
                        {
                            None => saved,
                            Some(Some((found, key))) if found == kind => key,
                            Some(_) => return Err(ContextError::Inconsistent.into()),
                        };
                        *bits = key.to_bits();
                        live.insert(key, id as u64).is_none()
                    }
                    TrackedNode::Next(next) | TrackedNode::Unresolved(next) => {
                        next.iter().all(|&n| (n as usize) < count)
                    }
                    TrackedNode::Deleted => true,
                };
                if !valid {
                    return Err(ContextError::Inconsistent.into());
                }
            }
            let present = kind.keys(self).into_iter().collect::<BTreeSet<_>>();
            if live.keys().copied().collect::<BTreeSet<_>>() != present {
                return Err(ContextError::Inconsistent.into());
            }
            graphs.push(Arc::new(Graph { nodes, live }));
        }
        let graphs: [Arc<Graph>; KINDS] = graphs
            .try_into()
            .map_err(|_| OperationError::from(ContextError::Inconsistent))?;
        let bounds = TrackedKind::ALL.map(|kind| graphs[kind as usize].nodes.len() as u64);
        let link = ForkLink {
            source,
            source_unedited,
            whole: true,
            restored: true,
            bounds,
        };
        let (mut fork, _) = self.forked(PartStream::new()?, true)?;
        fork.tracking = Arc::new(Tracking {
            graphs,
            ancestry: ancestry.into_iter().chain([link]).collect(),
        });
        fork.owner_history = None;
        if !fork.knows_members(&product) {
            return Err(ContextError::Inconsistent.into());
        }
        Arc::make_mut(&mut fork.metadata).product = product;
        *self = fork;
        Ok(())
    }
}

/// The input and output records of a committed edit, classified by tracking identity.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackedChanges {
    /// New output entities with no same-kind input identity.
    pub created: Vec<Entity>,
    /// Each continued input entity with its output entities.
    pub continued: Vec<(Entity, Vec<Entity>)>,
    /// Input entities with no successor.
    pub removed: Vec<Entity>,
    /// Input entities whose successors could not be fully established.
    pub unresolved: Vec<Entity>,
}

impl OperationReport {
    /// Classifies the affected records using the tracking graphs of the committed revisions.
    ///
    /// # Errors
    ///
    /// [`OperationError::Context`] where the parts do not match the report's input and output.
    pub fn tracked_changes(
        &self,
        before: &Part,
        after: &Part,
    ) -> Result<TrackedChanges, OperationError> {
        if before.key() != self.input || after.key() != self.output {
            return Err(ContextError::Inconsistent.into());
        }
        let affected = self
            .revisions
            .replacements()
            .map(|(old, _)| old)
            .chain(self.continued_inputs.iter().copied())
            .chain(self.body_sources.values().flat_map(|sources| {
                sources
                    .targets
                    .iter()
                    .chain(&sources.tools)
                    .filter_map(|&(part, key)| (part == self.input).then_some(Entity::Body(key)))
            }))
            .chain(self.unresolved.iter().copied())
            .collect::<BTreeSet<_>>();
        let mut result = TrackedChanges::default();
        let mut successors = BTreeSet::new();
        for old in affected {
            let Some((kind, key)) = TrackedKind::of(old) else {
                continue;
            };
            let Some(&id) = before.tracking.graph(kind).live.get(&key) else {
                continue;
            };
            let graph = after.tracking.graph(kind);
            match graph.resolve(id) {
                Ok(keys) if keys.is_empty() => result.removed.push(old),
                Ok(keys) => {
                    let next: Vec<_> = keys.into_iter().map(|key| kind.entity(key)).collect();
                    successors.extend(next.iter().copied());
                    result.continued.push((old, next));
                }
                Err(_) => {
                    if let Some(TrackedNode::Unresolved(next)) = graph.nodes.get(id as usize) {
                        for &id in next.iter() {
                            if let Ok(keys) = graph.resolve(id) {
                                successors.extend(keys.into_iter().map(|key| kind.entity(key)));
                            }
                        }
                    }
                    result.unresolved.push(old);
                }
            }
        }
        result.created = self
            .made
            .iter()
            .chain(&self.changed)
            .copied()
            .filter(|key| TrackedKind::of(*key).is_some() && !successors.contains(key))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        Ok(result)
    }
}
