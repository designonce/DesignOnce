/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use golf_spaces::Point3;

use crate::geometry::AccessError;
use crate::geometry::Body;
use crate::geometry::BodyKey;
use crate::geometry::BodyPlacement;
use crate::geometry::Coedge;
use crate::geometry::Colour;
use crate::geometry::ContextError;
use crate::geometry::Curve;
use crate::geometry::CurveKey;
use crate::geometry::Depth;
use crate::geometry::Edge;
use crate::geometry::EdgeKey;
use crate::geometry::Entity;
use crate::geometry::Face;
use crate::geometry::FaceKey;
use crate::geometry::FaceNote;
use crate::geometry::FaceNoteKey;
use crate::geometry::Handle;
use crate::geometry::Key;
use crate::geometry::Keyed;
use crate::geometry::Mark;
use crate::geometry::MarkKey;
use crate::geometry::Owner;
use crate::geometry::Pcurve;
use crate::geometry::Profile;
use crate::geometry::ProfileKey;
use crate::geometry::Sheet;
use crate::geometry::SheetKey;
use crate::geometry::Shell;
use crate::geometry::ShellContents;
use crate::geometry::ShellKey;
use crate::geometry::ShellKind;
use crate::geometry::SlotMap;
use crate::geometry::StoredCurve;
use crate::geometry::Surface;
use crate::geometry::SurfaceKey;
use crate::geometry::ThreadKey;
use crate::geometry::ThreadNote;
use crate::geometry::Umm;
use crate::geometry::Vertex;
use crate::geometry::VertexKey;
use crate::geometry::Wireframe;
use crate::geometry::WireframeKey;
use crate::part::context::EditValidity;
use crate::part::context::PartContext;
use crate::part::context::PartStream;
use crate::part::context::PendingEdit;
mod frame;
mod scope;
pub use frame::BodyFrame;
use frame::PendingFrame;
use frame::StagedFrames;
pub use owners::BatchOwner;
pub use owners::Members;
pub use owners::Supports;
pub use product::Product;
pub use product::ProductMember;
pub use provenance::BatchEntity;
pub use provenance::BodySources;
pub use provenance::DroppedMarks;
pub use provenance::EntityIdentity;
pub use provenance::OperationReport;
pub use provenance::SourceEntity;
pub use provenance::ToleranceEvent;
pub use topology::EdgeJoin;
pub use topology::EdgeSplit;
pub use topology::FaceMerge;
pub use topology::FaceSplit;
pub use tracking::ForkLink;
pub use tracking::StableId;
pub use tracking::Tracked;
pub use tracking::TrackedChanges;
pub use tracking::TrackedId;
pub use tracking::TrackedKind;
pub use tracking::TrackedNode;
pub use tracking::TrackingBounds;
pub use tracking::TrackingError;
pub use tracking::TrackingSnapshot;
pub use tracking::TrackingTable;

/// Why an [`Operation`], one of its batches, or a read of its part failed.
///
/// An error from a batch command fails the whole operation: later calls on it return the same
/// error, and it cannot commit.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum OperationError {
    /// A saved mesh cache refers to a change of a record's tolerance that the saved data does not
    /// hold.
    #[error(transparent)]
    MissingSnapshotEvent(#[from] golf_spaces::MissingRecordEvent),
    /// A shell could not be read or grouped.
    #[error(transparent)]
    Shell(#[from] crate::geometry::ShellError),
    /// The part comes from an operation that was aborted: dropped before it committed, or stopped
    /// by a failed command. Also given when an operation is used after it was aborted, when the
    /// part's own tables lack a record they should hold, when no more part histories or versions
    /// can be made, and when a cache lock was poisoned by a panic on another thread.
    #[error(transparent)]
    Context(#[from] ContextError),
    /// A record given to a command is not valid.
    #[error(transparent)]
    Record(#[from] crate::part::PartError),
    /// A record given to a command is not valid, in the named part.
    #[error("part {part}: {source}")]
    RecordAt {
        /// The version of the part the command read.
        part: PartKey,
        /// What is wrong with the record.
        source: crate::part::PartError,
    },
    /// The part is a read-only [`snapshot`](Part::snapshot); [`fork`](Part::fork) it to edit.
    #[error("fork the read-only snapshot before editing")]
    Frozen,
    /// The keys and vacant slots given to [`Part::with_slots`] do not make a valid table.
    #[error("invalid saved topology slot layout")]
    InvalidSlotLayout,
    /// A [`BatchRef`] from another batch was given to this batch or its result.
    #[error("the reference belongs to another batch")]
    ForeignBatch,
    /// A source record comes from an operation that has not committed.
    #[error("a source from another operation must be committed before use")]
    UnacceptedSource,
    /// A curve on a surface does not use the surface given with it.
    #[error("the curve does not use the supplied supporting surface allocation")]
    MismatchedCurveSupport,
    /// Two [`ChangeMap`]s, or a map and a record, are of different parts: the second does not
    /// start from the part the first ends in.
    #[error("revision map expects part {expected}, received {actual}")]
    UnrelatedChanges {
        /// The part the first map ends in.
        expected: PartKey,
        /// The part the second map or record is of.
        actual: PartKey,
    },
    /// A record kept by the batch still uses a record the batch removed.
    #[error("{0:?} still refers to a removed record")]
    RemovedMember(Entity),
    /// A batch reference or key names a record that the batch removed.
    #[error("the batch reference was removed")]
    Removed,
    /// A record could not be read from the part.
    #[error(transparent)]
    Access(AccessError),
    /// [`ChangeMap::copied`] was given a pair of records of different kinds.
    #[error("a copy must map records of the same kind")]
    WrongEntityKind,
    /// A thread given to a batch has no faces.
    #[error("a thread must lie on one or more faces")]
    ThreadFaces,
    /// A face note given to a batch has no faces.
    #[error("a face note must be on one or more faces")]
    FaceNoteFaces,
    /// A batch's marks keep or continue one mark of the part more than once.
    #[error("a batch keeps or continues the mark {0:?} more than once")]
    RepeatedMark(MarkKey),
    /// A body lists one shell more than once among its bounding and void shells.
    #[error("a body lists a shell more than once")]
    RepeatedBodyShell,
    /// A record of the part has no owner, or more than one, or a shell is empty, when the part
    /// must be complete.
    #[error(
        "part {part} has incomplete topology ownership{detail}",
        detail = empty_shell.map(|key| format!(" (empty shell {key:?})")).unwrap_or_default()
    )]
    IncompleteOwnership {
        /// The version of the part.
        part: PartKey,
        /// An empty shell of the part, where it has one.
        empty_shell: Option<ShellKey>,
    },
    /// A wire shell's edges repeat an edge or are not all joined.
    #[error("a wire must contain a connected set of distinct edges")]
    InvalidWire,
    /// Two owners hold the same shell.
    #[error("two bodies own shell {0:?}")]
    SharedShell(ShellKey),
    /// A [`BodyFrame`] was not opened in this operation, or is already bound to an owner.
    #[error("the body frame does not belong to this edit")]
    ForeignFrame,
    /// A record staged in one [`BodyFrame`] ended up in an owner other than the frame's.
    #[error("{0:?} was installed in another body frame")]
    WrongFrame(Entity),
    /// The owner bound to a [`BodyFrame`] has a different placement from the frame.
    #[error("the reserved frame and the body have different placements")]
    BodyPlacement,
    /// A vertex's point is not finite.
    #[error("a vertex point must be finite")]
    InvalidPoint,
    /// A [`Product`] names an identity the part's history never gave out.
    #[error("the product names an owner identity the part never had")]
    UnknownProductMember,
    /// The finished operation did not keep the requested number of new threads.
    #[error("expected {expected} new threads after finishing, found {actual}")]
    ThreadCount {
        /// The number requested by the caller.
        expected: usize,
        /// The number of new, live thread identities at commit.
        actual: usize,
    },
    /// A placement is not finite or not rigid.
    #[error("a placement must be finite and rigid")]
    InvalidPlacement,
    /// A batch with commands was dropped without being materialized.
    #[error("a batch with submitted commands was dropped without being materialized")]
    UnmaterializedBatch,
    /// Another batch, a step, a snapshot or a commit started while a batch was open.
    #[error("a batch is still open")]
    BatchOpen,
    /// A batch replaced or removed a surface but left a curve on it that it neither replaced nor
    /// removed.
    #[error(
        "surface {surface:?} in part {part} still supports a curve \
         that this batch does not replace or remove"
    )]
    UnhandledSurfaceCurves {
        /// The version of the part.
        part: PartKey,
        /// The surface.
        surface: SurfaceKey,
    },
}

/// An aborted read stays [`Context`](OperationError::Context), as an aborted edit reports it.
impl From<AccessError> for OperationError {
    fn from(error: AccessError) -> Self {
        match error {
            AccessError::Context(error) => Self::Context(error),
            error => Self::Access(error),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct BatchId(u64);

static NEXT_BATCH: AtomicU64 = AtomicU64::new(1);

impl BatchId {
    fn new() -> Result<Self, OperationError> {
        NEXT_BATCH
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map(Self)
            .map_err(|_| ContextError::Exhausted.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum DraftId {
    Existing(Key<()>),
    Added(usize),
}

impl DraftId {
    fn existing<K>(self) -> Option<Key<K>> {
        match self {
            Self::Existing(key) => Some(key.cast()),
            Self::Added(_) => None,
        }
    }
}

/// A record of the kind `T` that a [`Batch`] added or bound, named only within that batch.
///
/// After [`Batch::materialize`], the [`BatchResult`] gives the record's key in the part.
pub struct BatchRef<T: Keyed> {
    batch: BatchId,
    id: DraftId,
    kind: PhantomData<fn() -> T>,
}

impl<T: Keyed> PartialEq for BatchRef<T> {
    fn eq(&self, other: &Self) -> bool {
        self.batch == other.batch && self.id == other.id
    }
}

impl<T: Keyed> Eq for BatchRef<T> {}

impl<T: Keyed> std::hash::Hash for BatchRef<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.batch, state);
        std::hash::Hash::hash(&self.id, state);
    }
}

impl<T: Keyed> Clone for BatchRef<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Keyed> Copy for BatchRef<T> {}

impl<T: Keyed> fmt::Debug for BatchRef<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BatchRef")
            .field("batch", &self.batch)
            .field("record", &self.id)
            .finish()
    }
}

#[derive(Clone, Debug, Default)]
struct Geometry {
    vertices: SlotMap<Vertex, Arc<Vertex>>,
    curves: SlotMap<StoredCurve, Arc<StoredCurve>>,
    surfaces: SlotMap<Surface, Arc<Surface>>,
    edges: SlotMap<Edge, Arc<Edge>>,
    faces: SlotMap<Face, Arc<Face>>,
    shells: SlotMap<Shell, Arc<Shell>>,
    marks: SlotMap<Mark, Arc<Mark>>,
    profiles: SlotMap<Profile, Arc<Profile>>,
    threads: SlotMap<ThreadNote, Arc<ThreadNote>>,
    face_notes: SlotMap<FaceNote, Arc<FaceNote>>,
}

#[derive(Clone, Debug, Default)]
struct Metadata {
    colour: Option<Colour>,
    name: Option<String>,
    /// The program that wrote the file the part was read from.
    program: Option<String>,
    face_colours: BTreeMap<FaceKey, Colour>,
    /// Each face's marks, in the order the face lists them.
    face_marks: BTreeMap<FaceKey, Arc<[MarkKey]>>,
    product: Product,
}

/// A mark for [`Batch::set_face_marks`], with the marks it comes from.
#[derive(Clone, Debug)]
pub enum MarkInput {
    /// The part's mark with this key, unchanged.
    Kept(MarkKey),
    /// A mark that continues the part's mark with this key, as when it is trimmed or its face's
    /// parameters change. It takes over the key's identity.
    Continues(MarkKey, Mark),
    /// A mark made from these marks, of this part or of a committed part: a piece of one, or one
    /// carried over from another part. Each source leads to it; with none, it is new.
    Made(Mark, Vec<SourceEntity>),
}

#[derive(Default)]
struct MetadataEdit {
    colour: Option<Option<Colour>>,
    name: Option<String>,
    program: Option<String>,
    product: Option<Product>,
    faces: BTreeMap<DraftId, Option<Colour>>,
    marks: BTreeMap<DraftId, Vec<MarkInput>>,
    /// Profile edits, in the order they were made.
    profiles: Vec<ProfileEdit>,
    /// Thread edits, in the order they were made.
    threads: Vec<ThreadEdit>,
    /// Face note edits, in the order they were made.
    face_notes: Vec<FaceNoteEdit>,
}

/// One edit of a part's profiles in a batch.
enum ProfileEdit {
    Add(Profile),
    Replace(ProfileKey, Profile),
    Remove(ProfileKey),
}

/// One edit of a part's threads in a batch. A replacement's faces are keys of the part before
/// the batch; an addition's are the faces of the batch's references.
enum ThreadEdit {
    Add(ThreadNote, Vec<DraftId>, Vec<SourceEntity>),
    Replace(ThreadKey, ThreadNote),
    Remove(ThreadKey),
}

/// One edit of a part's face notes in a batch, with faces as in [`ThreadEdit`].
enum FaceNoteEdit {
    Add(FaceNote, Vec<DraftId>, Vec<SourceEntity>),
    Replace(FaceNoteKey, FaceNote),
    Remove(FaceNoteKey),
}

impl Geometry {
    fn prepare_cache(&self) -> crate::part::cache::CacheOwner {
        crate::part::cache::CacheOwner::prepared(
            self.edges.keys(),
            self.faces.keys(),
            self.shells.keys(),
        )
    }
}

pub use crate::part::revision::PartKey;

/// One version of a boundary representation: a set of records and the keys that name them.
///
/// The [`part`](crate::part) module defines the terms. A part's records never change. An edit
/// through [`Part::edit`], or an [`Operation`] that is committed, gives a new version of the part
/// with a new [`PartKey`]. Records it did not change keep their keys.
///
/// Read records with [`vertices`](Part::vertices), [`faces`](Part::faces) and the like, or as
/// queries in the part's frame with [`face`](Part::face), [`edge`](Part::edge) and
/// [`vertex_query`](Part::vertex_query). Most parts are made by the operations of the `golf_ops`
/// crate or read from files; [`Operation::construction`] makes one from records.
///
/// # Examples
///
/// ```
/// use golf_core::part::{Operation, ShellContents};
/// use golf_spaces::{Isometry3, Point3, Vector3};
///
/// // A part that holds one point.
/// let mut construction = Operation::construction()?;
/// let mut batch = construction.batch()?;
/// let point = batch.add_vertex(Point3::ZERO, 1e-7)?;
/// let shell = batch.add_shell_contents(ShellContents::Point(point))?;
/// batch.add_wireframe(shell, None)?;
/// let point = batch.materialize()?.vertex(point)?;
/// let (mut part, _) = construction.commit()?;
///
/// // Move it, keeping the first version to read.
/// let before = part.snapshot()?;
/// part.edit(|op| op.move_by(&Isometry3::from_translation(Vector3::X)))?;
/// assert_ne!(part.key(), before.key());
/// assert_eq!(before.vertex_query(point)?.point()?.raw(), Point3::ZERO);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct Part {
    geometry: Arc<Geometry>,
    owners: owners::OwnerTables,
    /// Maps each shell to its owner's first key.
    shell_owners: Arc<BTreeMap<ShellKey, Owner>>,
    /// An owner moves to a different slot only when its old slot exhausts its generation.
    retired_slots: Arc<BTreeMap<Owner, u32>>,
    complete: Arc<OnceLock<bool>>,
    working_frames: Arc<BTreeMap<Entity, BodyPlacement>>,
    scope_frame: Option<BodyPlacement>,
    metadata: Arc<Metadata>,
    derived: Arc<once_cell::sync::OnceCell<Derived>>,
    stream: PartStream,
    cache: Arc<OnceLock<crate::part::cache::CacheOwner>>,
    pub(in crate::part) placed_bounds: Arc<crate::part::cache::PartBounds>,
    frozen: bool,
    tracking: Arc<tracking::Tracking>,
    owner_history: Option<Arc<OwnerRevision>>,
}

/// The versions of the empty slots of each table whose keys a saved copy of a part keeps, each
/// in index order, as [`SlotMap::vacant_versions`] gives them.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VacantSlots {
    /// The vertex table's.
    pub vertices: Vec<u32>,
    /// The edge table's.
    pub edges: Vec<u32>,
    /// The face table's.
    pub faces: Vec<u32>,
    /// The body table's.
    pub bodies: Vec<u32>,
    /// The sheet table's.
    pub sheets: Vec<u32>,
    /// The wireframe table's.
    pub wireframes: Vec<u32>,
    /// The mark table's.
    pub marks: Vec<u32>,
    /// The profile table's.
    pub profiles: Vec<u32>,
    /// The thread table's.
    pub threads: Vec<u32>,
    /// The face note table's.
    pub face_notes: Vec<u32>,
}

/// The keys one table gives its first insertions, in order, and the versions of its other slots in
/// index order, as [`SlotMap::with_key_order`] takes them.
#[derive(Clone, Debug)]
pub struct SlotOrder<T> {
    /// The keys of the first insertions, in order.
    pub keys: Vec<Key<T>>,
    /// The versions of the other slots, in index order.
    pub vacancies: Vec<u32>,
}

impl<T> Default for SlotOrder<T> {
    fn default() -> Self {
        Self {
            keys: Vec::new(),
            vacancies: Vec::new(),
        }
    }
}

/// The slots each table of a part made by [`Part::with_slots`] starts with. A table left at its
/// default starts empty.
#[derive(Clone, Debug, Default)]
pub struct SlotLayout {
    /// The vertex table's.
    pub vertices: SlotOrder<Vertex>,
    /// The edge table's.
    pub edges: SlotOrder<Edge>,
    /// The face table's.
    pub faces: SlotOrder<Face>,
    /// The body table's.
    pub bodies: SlotOrder<Body>,
    /// The sheet table's.
    pub sheets: SlotOrder<Sheet>,
    /// The wireframe table's.
    pub wireframes: SlotOrder<Wireframe>,
    /// The mark table's.
    pub marks: SlotOrder<Mark>,
    /// The profile table's.
    pub profiles: SlotOrder<Profile>,
    /// The thread table's.
    pub threads: SlotOrder<ThreadNote>,
    /// The face note table's.
    pub face_notes: SlotOrder<FaceNote>,
}

/// Each owner's successors through committed revisions, under their current keys.
pub type Successors = BTreeMap<Owner, BTreeSet<Owner>>;

#[derive(Debug)]
struct OwnerRevision {
    input: PartKey,
    output: PartKey,
    replacements: Successors,
    batch: Option<(PartKey, Successors)>,
    previous: Option<Arc<OwnerRevision>>,
}

impl Drop for OwnerRevision {
    fn drop(&mut self) {
        // Release a long edit stream without recursing through its unshared tail.
        let mut previous = self.previous.take();
        while let Some(mut revision) = previous.and_then(Arc::into_inner) {
            previous = revision.previous.take();
        }
    }
}

/// A [`Part`] whose operation has committed and whose every record has one owner.
#[derive(Debug)]
pub struct CommittedPart(Part);

impl CommittedPart {
    /// Checks that `part` is committed and complete.
    ///
    /// # Errors
    ///
    /// [`OperationError::IncompleteOwnership`] where a record has no owner,
    /// [`OperationError::UnacceptedSource`] where the part comes from an operation that has not
    /// committed, and [`OperationError::Context`] where that operation was aborted.
    pub fn new(part: Part) -> Result<Self, OperationError> {
        part.check_committed_source()?;
        Ok(Self(part))
    }

    /// A read-only copy of this version, as [`Part::snapshot`] gives.
    pub fn snapshot(&self) -> Self {
        Self(Part {
            frozen: true,
            ..self.0.shared()
        })
    }

    /// An operation that edits this part, as [`Operation::new`] starts.
    pub fn into_edit(self) -> Result<Operation, OperationError> {
        Operation::new(self.0)
    }

    /// Flattens the part's identities, as [`Part::flatten_tracking`] does.
    pub fn flatten_tracking(&mut self) {
        self.0.flatten_tracking();
    }

    /// A read-only copy of this version, as a [`Part`].
    pub fn read_part(&self) -> Part {
        self.snapshot().0
    }

    /// Replaces this part with the result of `edit`, as [`Part::edit`] does.
    pub fn edit<T, E: From<OperationError>>(
        &mut self,
        edit: impl FnOnce(&mut Operation) -> Result<T, E>,
    ) -> Result<(T, ChangeMap), E> {
        self.0.edit(edit)
    }

    /// Replaces this part with the result of `edit`, as [`Part::edit_with_report`] does.
    pub fn edit_with_report<E: From<OperationError>>(
        &mut self,
        edit: impl FnOnce(&mut Operation) -> Result<(), E>,
    ) -> Result<OperationReport, E> {
        self.0.edit_with_report(edit)
    }
}

impl std::ops::Deref for CommittedPart {
    type Target = Part;
    fn deref(&self) -> &Part {
        &self.0
    }
}

impl Part {
    /// An empty part, the first version of a new [history](crate::part#terms).
    ///
    /// # Errors
    ///
    /// [`OperationError::Context`] when no more part histories can be made.
    pub fn new() -> Result<Self, OperationError> {
        let stream = PartStream::new()?;
        Ok(Self {
            geometry: Arc::default(),
            owners: owners::OwnerTables::default(),
            shell_owners: Arc::default(),
            retired_slots: Arc::default(),
            complete: Arc::default(),
            working_frames: Arc::default(),
            scope_frame: None,
            metadata: Arc::default(),
            derived: Arc::new(Derived::default().into()),
            stream,
            cache: Arc::default(),
            placed_bounds: Arc::default(),
            frozen: false,
            tracking: Arc::default(),
            owner_history: None,
        })
    }

    /// Vacant generations in slot-index order for the vertices, edges and faces.
    pub fn vacant_topology_slots(&self) -> [Vec<u32>; 3] {
        [
            self.geometry.vertices.vacant_versions(),
            self.geometry.edges.vacant_versions(),
            self.geometry.faces.vacant_versions(),
        ]
    }

    /// Vacant generations in slot-index order for each table whose keys a saved copy keeps.
    pub fn vacant_slots(&self) -> VacantSlots {
        VacantSlots {
            vertices: self.geometry.vertices.vacant_versions(),
            edges: self.geometry.edges.vacant_versions(),
            faces: self.geometry.faces.vacant_versions(),
            bodies: self.owners.bodies.vacant_versions(),
            sheets: self.owners.sheets.vacant_versions(),
            wireframes: self.owners.wireframes.vacant_versions(),
            marks: self.geometry.marks.vacant_versions(),
            profiles: self.geometry.profiles.vacant_versions(),
            threads: self.geometry.threads.vacant_versions(),
            face_notes: self.geometry.face_notes.vacant_versions(),
        }
    }

    /// An empty construction part whose first insertions into each table take the keys `layout`
    /// gives, in order.
    ///
    /// # Errors
    ///
    /// [`OperationError::InvalidSlotLayout`] where a table's keys and vacancies do not describe
    /// a slot map, as [`SlotMap::with_key_order`] checks.
    pub fn with_slots(layout: &SlotLayout) -> Result<Self, OperationError> {
        fn table<T, V>(order: &SlotOrder<T>) -> Result<SlotMap<T, V>, OperationError> {
            SlotMap::with_key_order(&order.keys, &order.vacancies)
                .ok_or(OperationError::InvalidSlotLayout)
        }
        let geometry = Geometry {
            vertices: table(&layout.vertices)?,
            edges: table(&layout.edges)?,
            faces: table(&layout.faces)?,
            marks: table(&layout.marks)?,
            profiles: table(&layout.profiles)?,
            threads: table(&layout.threads)?,
            face_notes: table(&layout.face_notes)?,
            ..Geometry::default()
        };
        Ok(Self {
            geometry: Arc::new(geometry),
            owners: owners::OwnerTables {
                bodies: Arc::new(table(&layout.bodies)?),
                sheets: Arc::new(table(&layout.sheets)?),
                wireframes: Arc::new(table(&layout.wireframes)?),
            },
            ..Self::new()?
        })
    }

    /// Replaces this part with the result of `edit`, and returns `edit`'s value with the map from
    /// this version's keys to the new version's.
    ///
    /// The closure edits through the [`Operation`] it is given. Cached values, such as face
    /// meshes, carry over to the new version where their records did not change.
    ///
    /// # Errors
    ///
    /// The closure's error, or an [`OperationError`] when the edit cannot start or commit. On an
    /// error or a panic the part is left as it was, with its cached values dropped.
    pub fn edit<T, E: From<OperationError>>(
        &mut self,
        edit: impl FnOnce(&mut Operation) -> Result<T, E>,
    ) -> Result<(T, ChangeMap), E> {
        let mut operation = self.start_edit().map_err(E::from)?;
        let value = operation.step(edit)?;
        let (successor, changes) = operation.commit()?;
        *self = successor;
        Ok((value, changes))
    }

    fn start_edit(&mut self) -> Result<Operation, OperationError> {
        let (stream, edit) = self.begin_edit()?;
        let retained = Self {
            placed_bounds: Arc::default(),
            ..self.with_tables(Arc::default(), Arc::default())
        };
        Ok(Operation::from_working(
            std::mem::replace(self, retained),
            stream,
            edit,
        ))
    }

    fn derived(&self) -> Result<&Derived, ContextError> {
        Derived::get(&self.derived, &self.geometry).map_err(|_| ContextError::Inconsistent)
    }

    pub(in crate::part) fn warm_derived_parallel(&self) -> Result<(), crate::part::Issue> {
        if self.derived.get().is_none() {
            let built = Derived::from_geometry_parallel(&self.geometry)?;
            let _ = self.derived.set(built);
        }
        Ok(())
    }

    pub(in crate::part) fn cache(&self) -> &crate::part::cache::CacheOwner {
        self.cache.get_or_init(|| self.geometry.prepare_cache())
    }

    fn shared(&self) -> Self {
        self.with_tables(self.derived.clone(), self.cache.clone())
    }

    fn with_tables(
        &self,
        derived: Arc<once_cell::sync::OnceCell<Derived>>,
        cache: Arc<OnceLock<crate::part::cache::CacheOwner>>,
    ) -> Self {
        Self {
            geometry: self.geometry.clone(),
            owners: self.owners.clone(),
            shell_owners: self.shell_owners.clone(),
            retired_slots: self.retired_slots.clone(),
            complete: self.complete.clone(),
            working_frames: self.working_frames.clone(),
            scope_frame: self.scope_frame,
            metadata: self.metadata.clone(),
            derived,
            cache,
            stream: self.stream.clone(),
            placed_bounds: self.placed_bounds.clone(),
            frozen: self.frozen,
            tracking: self.tracking.clone(),
            owner_history: self.owner_history.clone(),
        }
    }

    fn begin_edit(&self) -> Result<(PartStream, PendingEdit), OperationError> {
        if self.frozen {
            return Err(OperationError::Frozen);
        }
        Ok(self.stream.begin_edit()?)
    }

    /// Whether this is a read-only [`snapshot`](Self::snapshot), which cannot be edited.
    pub fn frozen(&self) -> bool {
        self.frozen
    }

    /// The version this part was copied from by [`fork`](Self::fork); `None` for a part that is not
    /// a fork.
    pub fn origin(&self) -> Option<PartKey> {
        self.tracking
            .ancestry()
            .last()
            .filter(|link| link.whole)
            .map(|link| link.source)
    }

    /// The source key when this version still holds the initial state of its fork.
    pub fn unedited_origin(&self) -> Option<PartKey> {
        self.origin()
            .filter(|_| self.key() == self.stream.initial_context().key())
    }

    /// A read-only copy of this version, with the same key and records, which later edits of this
    /// part do not change. [`fork`](Self::fork) the copy to edit it.
    ///
    /// # Errors
    ///
    /// [`OperationError::IncompleteOwnership`] where a record has no owner, and
    /// [`OperationError::Context`] where the operation that made this version was aborted.
    pub fn snapshot(&self) -> Result<Self, OperationError> {
        self.check_ownership()?;
        Ok(Self {
            frozen: true,
            ..self.shared()
        })
    }

    #[doc(hidden)]
    pub fn with_empty_cache_for_test(mut self) -> Self {
        self.cache = Arc::default();
        self
    }

    /// The part's cached values (bounds, face domains and kept meshes) in a form that can be saved,
    /// for [`restore_snapshot_caches`](Self::restore_snapshot_caches), with the events of its edge
    /// plans' records added to `events`.
    ///
    /// # Errors
    ///
    /// [`OperationError::Context`] where a cache lock was poisoned by a panic on another thread.
    pub fn snapshot_caches(
        &self,
        events: &mut golf_spaces::RecordEventIndex,
    ) -> Result<crate::part::PartCacheSnapshot, OperationError> {
        let mut snapshot = crate::part::PartCacheSnapshot::capture(
            self.cache.get(),
            &self.placed_bounds,
            self,
            events,
        )?;
        // A domain carried from a face this one replaced names that face's records, so the
        // domain the restored part builds would not match it; the restored part computes its
        // values again.
        snapshot.domains = self.derived.get().map(|d| {
            d.faces
                .iter()
                .filter(|(_, face)| face.names_own_records())
                .filter_map(|(key, face)| {
                    let domain = face.domain().ok()?.parametric()?;
                    Some(([key.index(), key.version()], domain.domain.snapshot_cache()))
                })
                .collect()
        });
        Ok(snapshot)
    }

    /// Restores cache rows from the same trusted snapshot as this part's geometry, reading the
    /// edge plans' events from `events`.
    ///
    /// # Errors
    ///
    /// [`ContextError::Inconsistent`] where the snapshot names a record the part does not have,
    /// or a face domain that does not match the face's.
    pub fn restore_snapshot_caches(
        &mut self,
        mut snapshot: crate::part::PartCacheSnapshot,
        events: &golf_spaces::RecordEventTable,
    ) -> Result<(), OperationError> {
        let mut cache = self.geometry.prepare_cache();
        let domains = snapshot.domains.take();
        let bounds = snapshot.restore(&mut cache, self, events)?;
        if let Some(domains) = domains {
            let mut derived = self.derived()?.clone();
            for ([index, version], saved) in domains {
                let key = FaceKey::from_parts(index, version).ok_or(ContextError::Inconsistent)?;
                let face = derived
                    .faces
                    .get_mut(key)
                    .ok_or(ContextError::Inconsistent)?;
                let geometry = face
                    .geometry
                    .as_mut()
                    .map_err(|_| ContextError::Inconsistent)?;
                let crate::geometry::FaceDomain::Parametric(domain) =
                    Arc::make_mut(&mut geometry.domain)
                else {
                    return Err(ContextError::Inconsistent.into());
                };
                Arc::make_mut(&mut domain.domain).restore_cache(saved)?;
            }
            self.derived = Arc::new(once_cell::sync::OnceCell::with_value(derived));
        } else {
            self.derived = Arc::default();
        }
        self.cache = Arc::new(OnceLock::from(cache));
        self.placed_bounds = Arc::new(bounds);
        Ok(())
    }

    /// Whether the part holds its [`bounds`](Self::bounds), computed and kept.
    pub fn holds_bounds(&self) -> bool {
        self.placed_bounds.holds(self.context())
    }

    /// Drops this part's kept bounds and cached values. Copies of the part keep theirs, and values
    /// this part computes later are not shared with them.
    pub fn release_bounds(&mut self) {
        // Releasing derived values starts an independent cache session for this reader.
        Arc::make_mut(&mut self.cache);
        self.placed_bounds = Arc::default();
    }

    /// Whether both parts are the same version, holding the same records.
    pub fn same_model(&self, other: &Self) -> bool {
        self.key() == other.key() && Arc::ptr_eq(&self.geometry, &other.geometry)
    }

    /// The [`PartKey`] that names this version; each edit gives a new one.
    pub fn key(&self) -> PartKey {
        self.context().key()
    }

    pub(in crate::part) fn context(&self) -> &PartContext {
        self.stream.context()
    }

    /// The part's colour, where it has one.
    pub fn colour(&self) -> Option<Colour> {
        self.metadata.colour
    }

    /// The part's name, where it has one.
    pub fn name(&self) -> Option<&str> {
        self.metadata.name.as_deref()
    }

    /// The program that wrote the file the part was read from, as the file names it; `None`
    /// where the file did not say or the part was not read from a file.
    pub fn program(&self) -> Option<&str> {
        self.metadata.program.as_deref()
    }

    pub(in crate::part) fn missing(&self, entity: Entity) -> AccessError {
        AccessError::Missing {
            part: self.key(),
            entity,
        }
    }

    fn revision_interval(&self, before: &Part) -> Option<Vec<&Successors>> {
        let mut chain = Vec::new();
        let mut tip = self.key();
        let mut history = self.owner_history.as_deref();
        while tip != before.key() && Some(tip) != before.unedited_origin() {
            let step = history.filter(|step| step.output == tip)?;
            let start = before
                .unedited_origin()
                .filter(|origin| origin.stream() == tip.stream())
                .unwrap_or(before.key());
            if start.stream() == tip.stream()
                && step.input.stream() == tip.stream()
                && start.version() > step.input.version()
                && let Some((input, replacements)) = &step.batch
            {
                chain.push(replacements);
                tip = *input;
                history = step.previous.as_deref();
            } else {
                chain.push(&step.replacements);
                tip = step.input;
                history = step.previous.as_deref();
                while history.is_some_and(|prior| prior.output != tip && prior.input == step.input)
                {
                    history = history?.previous.as_deref();
                }
            }
        }
        Some(chain)
    }

    /// Whether committed body revisions link this edited stream to the source.
    pub fn descends_from(&self, before: &Part) -> bool {
        self.unedited_origin().is_none()
            && self
                .revision_interval(before)
                .is_some_and(|steps| !steps.is_empty())
    }

    /// Follows each source body through committed revisions. A missing revision returns `None`.
    pub fn successors_since(&self, before: &Part) -> Option<Successors> {
        self.successor_history_since(before)
            .map(|(terminal, _)| terminal)
    }

    /// Returns the terminal successors and the ordered edits that produced them.
    pub fn successor_history_since(&self, before: &Part) -> Option<(Successors, Vec<Successors>)> {
        let mut terminal: Successors = before
            .owners()
            .map(|key| (key, BTreeSet::from([key])))
            .collect();
        let mut steps = Vec::new();
        for rule in self
            .revision_interval(before)?
            .into_iter()
            .rev()
            .filter(|rule| !rule.is_empty())
        {
            let mut step = Successors::new();
            for current in terminal.values_mut() {
                *current = current
                    .iter()
                    .flat_map(|key| {
                        step.entry(*key)
                            .or_insert_with(|| {
                                rule.get(key)
                                    .cloned()
                                    .unwrap_or_else(|| BTreeSet::from([*key]))
                            })
                            .clone()
                    })
                    .collect();
            }
            steps.push(step);
        }
        Some((terminal, steps))
    }

    /// A copy of this version that can be edited separately, with a new
    /// [history](crate::part#terms), and a map from this version's keys to the copy's.
    ///
    /// A fork of a part an uncommitted operation is still making stays readable only while that
    /// operation is not aborted.
    ///
    /// # Errors
    ///
    /// [`OperationError::IncompleteOwnership`] where a record has no owner, and
    /// [`OperationError::Context`] where no more part histories can be made.
    pub fn fork(&self) -> Result<(Self, ChangeMap), OperationError> {
        let stream = self.context().fork_stream()?;
        self.forked(stream, false)
    }

    /// [`Self::fork`] as a copy of this part loaded from where it was saved: what a script saved
    /// with this part names the same records in the copy, as in this part.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::fork`].
    pub fn fork_loaded(&self) -> Result<(Self, ChangeMap), OperationError> {
        let stream = self.context().fork_stream()?;
        self.forked(stream, true)
    }

    /// [`Self::fork`] on a stream of its own, so the copy stays readable after an operation it
    /// came from fails. Every record keeps its key.
    pub fn detach(&self) -> Result<(Self, ChangeMap), OperationError> {
        if !self.context().is_valid() {
            return Err(ContextError::Aborted.into());
        }
        self.forked(PartStream::new()?, false)
    }

    fn forked(
        &self,
        stream: PartStream,
        loaded: bool,
    ) -> Result<(Self, ChangeMap), OperationError> {
        self.check_ownership()?;
        let fork = Self {
            tracking: Arc::new(self.tracking.fork(self, true, loaded)),
            owner_history: Some(Arc::new(OwnerRevision {
                input: self.key(),
                output: stream.context().key(),
                replacements: BTreeMap::new(),
                batch: None,
                previous: self.owner_history.clone(),
            })),
            stream,
            frozen: false,
            ..self.shared()
        };
        let changes = ChangeMap {
            implicit_identity: true,
            source: self.context().clone(),
            target: fork.context().clone(),
            vertices: BTreeMap::new(),
            curves: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            edges: BTreeMap::new(),
            faces: BTreeMap::new(),
            shells: BTreeMap::new(),
            bodies: BTreeMap::new(),
            sheets: BTreeMap::new(),
            wireframes: BTreeMap::new(),
            marks: BTreeMap::new(),
            profiles: BTreeMap::new(),
            threads: BTreeMap::new(),
            face_notes: BTreeMap::new(),
            created: BTreeSet::new(),
        };
        Ok((fork, changes))
    }
}

/// The map from the record keys of one part version to those of a later version.
///
/// Each key maps to its replacement, or to `None` where the record was removed. A key the map
/// does not list maps to itself, except in a map from [`ChangeMap::copied`].
#[derive(Clone, Debug)]
pub struct ChangeMap {
    implicit_identity: bool,
    source: PartContext,
    target: PartContext,
    vertices: BTreeMap<VertexKey, Option<VertexKey>>,
    curves: BTreeMap<CurveKey, Option<CurveKey>>,
    surfaces: BTreeMap<SurfaceKey, Option<SurfaceKey>>,
    edges: BTreeMap<EdgeKey, Option<EdgeKey>>,
    faces: BTreeMap<FaceKey, Option<FaceKey>>,
    shells: BTreeMap<ShellKey, Option<ShellKey>>,
    bodies: BTreeMap<BodyKey, Option<BodyKey>>,
    sheets: BTreeMap<SheetKey, Option<SheetKey>>,
    wireframes: BTreeMap<WireframeKey, Option<WireframeKey>>,
    marks: BTreeMap<MarkKey, Option<MarkKey>>,
    profiles: BTreeMap<ProfileKey, Option<ProfileKey>>,
    threads: BTreeMap<ThreadKey, Option<ThreadKey>>,
    face_notes: BTreeMap<FaceNoteKey, Option<FaceNoteKey>>,
    created: BTreeSet<Entity>,
}

impl PartialEq for ChangeMap {
    fn eq(&self, other: &Self) -> bool {
        self.implicit_identity == other.implicit_identity
            && self.source() == other.source()
            && self.target() == other.target()
            && self.vertices == other.vertices
            && self.curves == other.curves
            && self.surfaces == other.surfaces
            && self.edges == other.edges
            && self.faces == other.faces
            && self.shells == other.shells
            && self.bodies == other.bodies
            && self.sheets == other.sheets
            && self.wireframes == other.wireframes
            && self.marks == other.marks
            && self.profiles == other.profiles
            && self.threads == other.threads
            && self.face_notes == other.face_notes
            && self.created == other.created
    }
}

impl Eq for ChangeMap {}

impl ChangeMap {
    fn replacement<K>(
        &self,
        key: Key<K>,
        table: &BTreeMap<Key<K>, Option<Key<K>>>,
    ) -> Result<Option<Key<K>>, OperationError> {
        if !self.source.is_valid() || !self.target.is_valid() {
            return Err(ContextError::Aborted.into());
        }
        Ok(table
            .get(&key)
            .copied()
            .unwrap_or_else(|| self.implicit_identity.then_some(key)))
    }

    /// The map from `part` to itself, which keeps every key.
    pub fn identity(part: &Part) -> Self {
        Self {
            implicit_identity: true,
            source: part.context().clone(),
            target: part.context().clone(),
            vertices: BTreeMap::new(),
            curves: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            edges: BTreeMap::new(),
            faces: BTreeMap::new(),
            shells: BTreeMap::new(),
            bodies: BTreeMap::new(),
            sheets: BTreeMap::new(),
            wireframes: BTreeMap::new(),
            marks: BTreeMap::new(),
            profiles: BTreeMap::new(),
            threads: BTreeMap::new(),
            face_notes: BTreeMap::new(),
            created: BTreeSet::new(),
        }
    }

    /// Maps only the records copied into a new part. All other source records have no successor.
    pub fn copied(
        source: &Part,
        target: &Part,
        pairs: impl IntoIterator<Item = (Entity, Entity)>,
    ) -> Result<Self, OperationError> {
        source.check_committed_source()?;
        target.check_committed_source()?;
        let mut map = Self::identity(source);
        map.target = target.context().clone();
        map.implicit_identity = false;
        for (old, new) in pairs {
            source.local_source(old)?;
            target.local_source(new)?;
            match (old, new) {
                (Entity::Vertex(a), Entity::Vertex(b)) => {
                    map.vertices.insert(a, Some(b));
                }
                (Entity::Edge(a), Entity::Edge(b)) => {
                    map.edges.insert(a, Some(b));
                }
                (Entity::Face(a), Entity::Face(b)) => {
                    map.faces.insert(a, Some(b));
                }
                (Entity::Shell(a), Entity::Shell(b)) => {
                    map.shells.insert(a, Some(b));
                }
                (Entity::Body(a), Entity::Body(b)) => {
                    map.bodies.insert(a, Some(b));
                }
                (Entity::Sheet(a), Entity::Sheet(b)) => {
                    map.sheets.insert(a, Some(b));
                }
                (Entity::Wireframe(a), Entity::Wireframe(b)) => {
                    map.wireframes.insert(a, Some(b));
                }
                (Entity::Mark(a), Entity::Mark(b)) => {
                    map.marks.insert(a, Some(b));
                }
                (Entity::Profile(a), Entity::Profile(b)) => {
                    map.profiles.insert(a, Some(b));
                }
                (Entity::Thread(a), Entity::Thread(b)) => {
                    map.threads.insert(a, Some(b));
                }
                (Entity::FaceNote(a), Entity::FaceNote(b)) => {
                    map.face_notes.insert(a, Some(b));
                }
                (Entity::Curve(a), Entity::Curve(b)) => {
                    map.curves.insert(a, Some(b));
                }
                (Entity::Surface(a), Entity::Surface(b)) => {
                    map.surfaces.insert(a, Some(b));
                }
                _ => return Err(OperationError::WrongEntityKind),
            }
        }
        Ok(map)
    }

    /// The record that `source` became in the target part; `None` where it was removed.
    ///
    /// # Errors
    ///
    /// [`OperationError::UnrelatedChanges`] where `source` is not of this map's source part, and
    /// [`OperationError::Context`] where either part's operation was aborted.
    pub fn convert(
        &self,
        source: EntityIdentity,
    ) -> Result<Option<EntityIdentity>, OperationError> {
        if !self.source.is_valid() || !self.target.is_valid() {
            return Err(ContextError::Aborted.into());
        }
        if source.part != self.source() {
            return Err(OperationError::UnrelatedChanges {
                expected: self.source(),
                actual: source.part,
            });
        }
        Ok(self.mapped(source.key).map(|key| EntityIdentity {
            part: self.target(),
            key,
        }))
    }

    fn mapped(&self, entity: Entity) -> Option<Entity> {
        match entity {
            Entity::Vertex(key) => self
                .vertices
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Vertex),
            Entity::Curve(key) => self
                .curves
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Curve),
            Entity::Surface(key) => self
                .surfaces
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Surface),
            Entity::Edge(key) => self
                .edges
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Edge),
            Entity::Face(key) => self
                .faces
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Face),
            Entity::Body(key) => self
                .bodies
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Body),
            Entity::Shell(key) => self
                .shells
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Shell),
            Entity::Sheet(key) => self
                .sheets
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Sheet),
            Entity::Wireframe(key) => self
                .wireframes
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Wireframe),
            Entity::Mark(key) => self
                .marks
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Mark),
            Entity::Profile(key) => self
                .profiles
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Profile),
            Entity::Thread(key) => self
                .threads
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::Thread),
            Entity::FaceNote(key) => self
                .face_notes
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.implicit_identity.then_some(key))
                .map(Entity::FaceNote),
        }
    }

    /// The version this map starts from.
    pub fn source(&self) -> PartKey {
        self.source.key()
    }

    /// The version this map ends in.
    pub fn target(&self) -> PartKey {
        self.target.key()
    }

    /// The key of the vertex that `key` became; `None` where it was removed.
    pub fn vertex(&self, key: VertexKey) -> Result<Option<VertexKey>, OperationError> {
        self.replacement(key, &self.vertices)
    }

    /// The key of the curve that `key` became; `None` where it was removed.
    pub fn curve(&self, key: CurveKey) -> Result<Option<CurveKey>, OperationError> {
        self.replacement(key, &self.curves)
    }

    /// The key of the surface that `key` became; `None` where it was removed.
    pub fn surface(&self, key: SurfaceKey) -> Result<Option<SurfaceKey>, OperationError> {
        self.replacement(key, &self.surfaces)
    }

    /// The key of the edge that `key` became; `None` where it was removed.
    pub fn edge(&self, key: EdgeKey) -> Result<Option<EdgeKey>, OperationError> {
        self.replacement(key, &self.edges)
    }

    /// The key of the face that `key` became; `None` where it was removed.
    pub fn face(&self, key: FaceKey) -> Result<Option<FaceKey>, OperationError> {
        self.replacement(key, &self.faces)
    }

    /// The key of the body that `key` became; `None` where it was removed.
    pub fn body(&self, key: BodyKey) -> Result<Option<BodyKey>, OperationError> {
        self.replacement(key, &self.bodies)
    }

    /// The key of the shell that `key` became; `None` where it was removed.
    pub fn shell(&self, key: ShellKey) -> Result<Option<ShellKey>, OperationError> {
        self.replacement(key, &self.shells)
    }

    /// The key of the sheet that `key` became; `None` where it was removed.
    pub fn sheet(&self, key: SheetKey) -> Result<Option<SheetKey>, OperationError> {
        self.replacement(key, &self.sheets)
    }

    /// The key of the wireframe that `key` became; `None` where it was removed.
    pub fn wireframe(&self, key: WireframeKey) -> Result<Option<WireframeKey>, OperationError> {
        self.replacement(key, &self.wireframes)
    }

    /// The key of the mark that `key` became; `None` where it was removed or cut into pieces.
    pub fn mark(&self, key: MarkKey) -> Result<Option<MarkKey>, OperationError> {
        self.replacement(key, &self.marks)
    }

    /// The key of the profile that `key` became; `None` where it was removed.
    pub fn profile(&self, key: ProfileKey) -> Result<Option<ProfileKey>, OperationError> {
        self.replacement(key, &self.profiles)
    }

    /// The key of the thread that `key` became; `None` where it was removed.
    pub fn thread(&self, key: ThreadKey) -> Result<Option<ThreadKey>, OperationError> {
        self.replacement(key, &self.threads)
    }

    /// The key of the face note that `key` became; `None` where it was removed.
    pub fn face_note(&self, key: FaceNoteKey) -> Result<Option<FaceNoteKey>, OperationError> {
        self.replacement(key, &self.face_notes)
    }

    /// Each body, sheet and wireframe this map replaces or removes, with its replacement.
    pub(super) fn owner_replacements(&self) -> impl Iterator<Item = (Owner, Option<Owner>)> + '_ {
        self.bodies
            .iter()
            .map(|(&old, &new)| (Owner::Body(old), new.map(Owner::Body)))
            .chain(
                self.sheets
                    .iter()
                    .map(|(&old, &new)| (Owner::Sheet(old), new.map(Owner::Sheet))),
            )
            .chain(
                self.wireframes
                    .iter()
                    .map(|(&old, &new)| (Owner::Wireframe(old), new.map(Owner::Wireframe))),
            )
    }

    /// The body, sheet or wireframe that `owner` became; `None` where it was removed.
    pub fn owner(&self, owner: Owner) -> Result<Option<Owner>, OperationError> {
        Ok(match owner {
            Owner::Body(key) => self.body(key)?.map(Owner::Body),
            Owner::Sheet(key) => self.sheet(key)?.map(Owner::Sheet),
            Owner::Wireframe(key) => self.wireframe(key)?.map(Owner::Wireframe),
        })
    }

    /// Extends this map with `next`, which starts where this one ends, so that it maps to `next`'s
    /// target.
    ///
    /// # Errors
    ///
    /// [`OperationError::UnrelatedChanges`] where `next` does not start at this map's target, and
    /// [`OperationError::Context`] where the operation that made any of the parts was aborted.
    pub fn then(&mut self, next: &Self) -> Result<(), OperationError> {
        if !self.source.is_valid()
            || !self.target.is_valid()
            || !next.source.is_valid()
            || !next.target.is_valid()
        {
            return Err(ContextError::Aborted.into());
        }
        if self.target() != next.source() {
            return Err(OperationError::UnrelatedChanges {
                expected: self.target(),
                actual: next.source(),
            });
        }
        Self::compose(
            &mut self.vertices,
            &next.vertices,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Vertex,
        );
        Self::compose(
            &mut self.curves,
            &next.curves,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Curve,
        );
        Self::compose(
            &mut self.surfaces,
            &next.surfaces,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Surface,
        );
        Self::compose(
            &mut self.edges,
            &next.edges,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Edge,
        );
        Self::compose(
            &mut self.faces,
            &next.faces,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Face,
        );
        Self::compose(
            &mut self.shells,
            &next.shells,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Shell,
        );
        Self::compose(
            &mut self.bodies,
            &next.bodies,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Body,
        );
        Self::compose(
            &mut self.sheets,
            &next.sheets,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Sheet,
        );
        Self::compose(
            &mut self.wireframes,
            &next.wireframes,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Wireframe,
        );
        Self::compose(
            &mut self.marks,
            &next.marks,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Mark,
        );
        Self::compose(
            &mut self.profiles,
            &next.profiles,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Profile,
        );
        Self::compose(
            &mut self.threads,
            &next.threads,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::Thread,
        );
        Self::compose(
            &mut self.face_notes,
            &next.face_notes,
            (
                self.implicit_identity,
                next.implicit_identity,
                &self.created,
            ),
            Entity::FaceNote,
        );
        self.implicit_identity &= next.implicit_identity;
        self.created = std::mem::take(&mut self.created)
            .into_iter()
            .filter_map(|entity| next.mapped(entity))
            .chain(next.created.iter().copied())
            .collect();
        self.target = next.target.clone();
        Ok(())
    }

    fn compose<K>(
        current: &mut BTreeMap<Key<K>, Option<Key<K>>>,
        next: &BTreeMap<Key<K>, Option<Key<K>>>,
        (source_identity, target_identity, created): (bool, bool, &BTreeSet<Entity>),
        entity: fn(Key<K>) -> Entity,
    ) {
        let successors = current
            .values()
            .filter_map(|key| *key)
            .collect::<BTreeSet<_>>();
        current.values_mut().for_each(|key| {
            if let Some(old) = *key {
                *key = next
                    .get(&old)
                    .copied()
                    .unwrap_or_else(|| target_identity.then_some(old));
            }
        });
        next.iter().for_each(|(&old, &new)| {
            if source_identity
                && !current.contains_key(&old)
                && !created.contains(&entity(old))
                && !successors.contains(&old)
            {
                current.insert(old, new);
            }
        });
    }
}

/// An edit of a [`Part`] that makes its next version, in batches of commands.
///
/// Each [`batch`](Operation::batch) stages commands that add, replace or remove records, and
/// [`Batch::materialize`] applies them to the operation's working part, which
/// [`part`](Operation::part) reads. [`commit`](Operation::commit) gives the new version. An error
/// in any command fails the whole operation; [`Part::edit`] then leaves its part as it was.
/// [`editing`](crate::part::editing) shows the rules in full.
///
/// # Examples
///
/// ```
/// use golf_core::part::{Operation, ShellContents};
/// use golf_spaces::Point3;
///
/// let mut operation = Operation::construction()?;
/// let mut batch = operation.batch()?;
/// let a = batch.add_vertex(Point3::ZERO, 1e-7)?;
/// let shell = batch.add_shell_contents(ShellContents::Point(a))?;
/// batch.add_wireframe(shell, None)?;
/// let a = batch.materialize()?.vertex(a)?;
/// assert_eq!(operation.part()?.vertex(a)?.point_local(), Point3::ZERO);
/// let (part, _) = operation.commit()?;
/// assert_eq!(part.vertices().count(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct Operation {
    original: Arc<Geometry>,
    original_owners: owners::OwnerTables,
    shared_supports: BTreeSet<Entity>,
    frames: BTreeMap<BodyFrame, PendingFrame>,
    bound_frames: BTreeMap<BodyFrame, Owner>,
    working: Part,
    edit: PendingEdit,
    callback_depth: usize,
    failure: Option<OperationError>,
    changes: ChangeMap,
    provenance: provenance::History,
    command_targets: BTreeSet<Entity>,
    batch_open: bool,
    tolerances: Vec<ToleranceEvent>,
    annotations: provenance::AnnotationEvents,
    unresolved: BTreeSet<Entity>,
    /// The owners [`Operation::choose_product`] chose, made the product at the commit.
    chosen_product: Option<BTreeSet<Owner>>,
    expected_new_threads: Option<usize>,
}

impl Operation {
    /// Runs `step` on this operation and returns its value. An error or panic in `step` fails the
    /// operation, even when the caller catches it.
    ///
    /// # Errors
    ///
    /// `step`'s error; [`OperationError::BatchOpen`] where a batch is open before or after
    /// it; and the operation's earlier failure, if it has one.
    pub fn step<T, E: From<OperationError>>(
        &mut self,
        step: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        self.part().map_err(E::from)?;
        if self.batch_open {
            return self.fail(OperationError::BatchOpen).map_err(E::from);
        }
        self.callback_depth += 1;
        let mut guard = Step {
            original: Arc::clone(self.edit.validity()),
            operation: self,
            succeeded: false,
        };
        let result = step(guard.operation);
        if !Arc::ptr_eq(&guard.original, guard.operation.edit.validity()) {
            return Err(E::from(ContextError::Failed.into()));
        }
        if result.is_ok() {
            guard.operation.part().map_err(E::from)?;
        }
        if guard.operation.batch_open {
            return guard
                .operation
                .fail(OperationError::BatchOpen)
                .map_err(E::from);
        }
        guard.succeeded = result.is_ok();
        result
    }

    /// An operation that edits `part`.
    ///
    /// # Errors
    ///
    /// [`OperationError::Frozen`] where `part` is a read-only copy from [`Part::snapshot`], and
    /// [`OperationError::Context`] where `part` comes from an operation that was aborted: dropped
    /// before it committed, or stopped by a failed command.
    pub fn new(part: Part) -> Result<Self, OperationError> {
        let (stream, edit) = part.begin_edit()?;
        Ok(Self::from_working(part, stream, edit))
    }

    fn from_working(mut working: Part, stream: PartStream, edit: PendingEdit) -> Self {
        let mut changes = ChangeMap::identity(&working);
        changes.target = stream.context().clone();
        working.stream = stream;
        Self {
            original: working.geometry.clone(),
            original_owners: working.owners.clone(),
            shared_supports: BTreeSet::new(),
            changes,
            working,
            edit,
            frames: BTreeMap::new(),
            bound_frames: BTreeMap::new(),
            callback_depth: 0,
            failure: None,
            provenance: provenance::History::default(),
            command_targets: BTreeSet::new(),
            batch_open: false,
            tolerances: Vec::new(),
            annotations: provenance::AnnotationEvents::default(),
            unresolved: BTreeSet::new(),
            chosen_product: None,
            expected_new_threads: None,
        }
    }

    /// Records that the operation left out `count` of the marks of `face`, a face of a source
    /// part, as when the face it would carry them onto was removed or rebuilt on another surface.
    /// A face recorded again keeps the larger count.
    pub fn record_dropped_marks(&mut self, face: EntityIdentity, count: usize) {
        if count == 0 {
            return;
        }
        let dropped = &mut self.annotations.dropped_marks;
        match dropped.iter_mut().find(|d| d.face == face) {
            Some(held) => held.count = held.count.max(count),
            None => dropped.push(DroppedMarks { face, count }),
        }
    }

    /// Records that the operation left out `thread`, a thread of a source part, as when it
    /// removed or rebuilt every face of its cylinder. A thread recorded again is listed once.
    pub fn record_dropped_thread(&mut self, thread: EntityIdentity) {
        if !self.annotations.dropped_threads.contains(&thread) {
            self.annotations.dropped_threads.push(thread);
        }
    }

    /// Records that the operation made `thread`, a thread of its part, to mate with `from`, a
    /// thread of a source part, on the other side of its faces, as a cut does where its tool
    /// records a thread. A pair recorded again is listed once.
    pub fn record_made_thread(&mut self, thread: ThreadKey, from: EntityIdentity) {
        if !self.annotations.made_threads.contains(&(thread, from)) {
            self.annotations.made_threads.push((thread, from));
        }
    }

    /// An operation that builds a new part from nothing.
    pub fn construction() -> Result<Self, OperationError> {
        Self::new(Part::new()?)
    }

    /// The working part, with every materialized batch applied.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure, if it has one, or [`OperationError::Context`] where it
    /// was aborted.
    pub fn part(&self) -> Result<&Part, OperationError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        self.edit.validity().check_working()?;
        Ok(&self.working)
    }

    /// Records explicitly created or replaced by commands, excluding automatically rebuilt parents.
    pub fn command_targets(&self) -> Result<impl Iterator<Item = Entity> + '_, OperationError> {
        self.part()?;
        Ok(self.command_targets.iter().copied())
    }

    /// Retains the current records and shares their cache under the operation’s validity.
    pub fn snapshot(&mut self) -> Result<Arc<Part>, OperationError> {
        if self.batch_open {
            return self.fail(OperationError::BatchOpen);
        }
        Ok(Arc::new(self.part()?.snapshot()?))
    }

    /// Stages a batch while its starting records are available for local reads.
    pub fn stage<T, E: From<OperationError>>(
        &mut self,
        stage: impl FnOnce(&mut Batch<'_>, &Part) -> Result<T, E>,
    ) -> Result<(T, BatchResult), E> {
        let source = Part {
            frozen: true,
            ..self.part()?.shared()
        };
        let mut batch = self.batch()?;
        let output = stage(&mut batch, &source)?;
        drop(source);
        Ok((output, batch.materialize()?))
    }

    /// Opens a batch of commands on the working part.
    ///
    /// # Errors
    ///
    /// [`OperationError::BatchOpen`] where another batch is open, and the operation's
    /// earlier failure, if it has one.
    pub fn batch(&mut self) -> Result<Batch<'_>, OperationError> {
        self.part()?;
        if self.batch_open {
            return self.fail(OperationError::BatchOpen);
        }
        let id = match BatchId::new() {
            Ok(id) => id,
            Err(error) => return self.fail(error),
        };
        self.batch_open = true;
        Ok(Batch {
            operation: self,
            frames: StagedFrames::default(),
            id,
            vertices: BTreeMap::new(),
            curves: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            edges: BTreeMap::new(),
            faces: BTreeMap::new(),
            shells: BTreeMap::new(),
            bodies: owners::OwnerDrafts::default(),
            sheets: owners::OwnerDrafts::default(),
            wireframes: owners::OwnerDrafts::default(),
            references: BTreeSet::new(),
            curve_references: BTreeSet::new(),
            surface_references: BTreeSet::new(),
            edge_references: BTreeSet::new(),
            face_references: BTreeSet::new(),
            shell_references: BTreeSet::new(),
            metadata: MetadataEdit::default(),
            sources: BTreeMap::new(),
            tolerances: Vec::new(),
            added: 0,
            registration: registration::Registration::default(),
            submitted: false,
            materialized: false,
        })
    }

    fn fail<T>(&mut self, error: OperationError) -> Result<T, OperationError> {
        self.failure.get_or_insert_with(|| error.clone());
        self.edit.validity().abort();
        Err(error)
    }

    fn retain_owner_history(
        &mut self,
        batch: Option<(PartKey, Successors)>,
    ) -> Result<(), OperationError> {
        let input = self.changes.source();
        if self
            .working
            .owner_history
            .as_ref()
            .is_none_or(|step| step.output != self.working.key())
            && input != self.working.key()
        {
            let mut replacements: Successors = self
                .changes
                .owner_replacements()
                .map(|(owner, next)| (owner, next.into_iter().collect()))
                .collect();
            let tables = self.working.owner_tables();
            for key in self
                .provenance
                .revised_owners()
                .filter(|key| tables.contains(*key))
            {
                let source = self.working.local_source(key.into())?;
                for origin in self.source_origins(&source)? {
                    if origin.part == input
                        && let Some(old) = origin.key.owner()
                    {
                        replacements
                            .entry(old)
                            .or_insert_with(|| {
                                tables.contains(old).then_some(old).into_iter().collect()
                            })
                            .insert(key);
                    }
                }
            }
            self.working.owner_history = Some(Arc::new(OwnerRevision {
                input,
                output: self.working.key(),
                replacements,
                batch,
                previous: self.working.owner_history.clone(),
            }));
        }
        Ok(())
    }

    /// Makes `owners` the part's product when the operation commits: [`Product::Explicit`] of
    /// the identities they have then, which an owner made in this operation has only from the
    /// commit. It replaces any product a batch of the operation set; no owners give an empty
    /// product.
    ///
    /// # Errors
    ///
    /// [`OperationError::Access`] where the part has no such owner now. The commit fails the same
    /// way where a later step removes one.
    pub fn choose_product(&mut self, owners: BTreeSet<Owner>) -> Result<(), OperationError> {
        self.part()?;
        if let Some(error) = owners
            .iter()
            .find_map(|&owner| self.working.owner_shells(owner).err())
        {
            return self.fail(error.into());
        }
        self.chosen_product = Some(owners);
        Ok(())
    }

    /// Require this many new thread identities to survive all cuts and annotation settlement.
    /// A mismatch fails the commit before the revision is published.
    pub fn expect_new_threads(&mut self, count: usize) {
        self.expected_new_threads = Some(count);
    }

    /// The new version of the part, with the map from the source part's keys to its keys.
    ///
    /// # Errors
    ///
    /// The operation's earlier failure, if it has one; [`OperationError::BatchOpen`] where a
    /// batch is open; and [`OperationError::IncompleteOwnership`] where a record has no owner.
    pub fn commit(mut self) -> Result<(Part, ChangeMap), OperationError> {
        self.part()?;
        if self.batch_open {
            return self.fail(OperationError::BatchOpen);
        }
        if self.callback_depth != 0 {
            return self.fail(ContextError::Failed.into());
        }
        self.working.check_ownership()?;
        self.retain_owner_history(None)?;
        let tracking = Arc::new(self.committed_tracking()?);
        if let Some(expected) = self.expected_new_threads {
            let actual = tracking.new_threads_since(&self.working.tracking);
            if actual != expected {
                return self.fail(OperationError::ThreadCount { expected, actual });
            }
        }
        self.working.tracking = tracking;
        if let Some(owners) = self.chosen_product.take() {
            let members = owners
                .into_iter()
                .map(|owner| {
                    self.working.owner_shells(owner)?;
                    self.working
                        .product_member(owner)
                        .map_err(|_| OperationError::UnknownProductMember)
                })
                .collect::<Result<_, OperationError>>();
            let members = match members {
                Ok(members) => members,
                Err(error) => return self.fail(error),
            };
            Arc::make_mut(&mut self.working.metadata).product = Product::Explicit(members);
        }
        self.edit.commit()?;
        Ok((self.working, self.changes))
    }
}

struct Step<'a> {
    original: Arc<EditValidity>,
    operation: &'a mut Operation,
    succeeded: bool,
}

impl Drop for Step<'_> {
    fn drop(&mut self) {
        if Arc::ptr_eq(&self.original, self.operation.edit.validity()) {
            self.operation.callback_depth -= 1;
        } else {
            self.original.abort();
        }
        if !self.succeeded {
            let _: Result<(), _> = self.operation.fail(ContextError::Failed.into());
        }
    }
}

/// A set of commands on an [`Operation`]'s working part, applied together by
/// [`materialize`](Batch::materialize).
///
/// Commands that add records return [`BatchRef`]s; [`vertex`](Batch::vertex),
/// [`face`](Batch::face) and the like give batch references for existing records. A batch dropped with
/// commands but not materialized fails its operation.
pub struct Batch<'a> {
    operation: &'a mut Operation,
    id: BatchId,
    frames: StagedFrames,
    vertices: BTreeMap<DraftId, Option<VertexDraft>>,
    curves: BTreeMap<DraftId, Option<CurveDraft>>,
    surfaces: BTreeMap<DraftId, Option<Arc<Surface>>>,
    edges: BTreeMap<DraftId, Option<EdgeDraft>>,
    faces: BTreeMap<DraftId, Option<FaceDraft>>,
    shells: BTreeMap<DraftId, Option<ShellDraft>>,
    bodies: owners::OwnerDrafts,
    sheets: owners::OwnerDrafts,
    wireframes: owners::OwnerDrafts,
    references: BTreeSet<DraftId>,
    curve_references: BTreeSet<DraftId>,
    surface_references: BTreeSet<DraftId>,
    edge_references: BTreeSet<DraftId>,
    face_references: BTreeSet<DraftId>,
    shell_references: BTreeSet<DraftId>,
    metadata: MetadataEdit,
    sources: BTreeMap<provenance::DraftEntity, Vec<provenance::Origin>>,
    tolerances: Vec<provenance::PendingTolerance>,
    registration: registration::Registration<DraftId>,
    added: usize,
    submitted: bool,
    materialized: bool,
}

#[derive(Clone)]
enum CurveDraft {
    Free(Arc<Curve>),
    OnSurface {
        surface: BatchRef<Surface>,
        pcurve: Arc<Pcurve>,
        depth: Option<u8>,
    },
}

#[derive(Clone)]
struct VertexDraft {
    record: Vertex,
    point_changed: bool,
    tolerance_changed: bool,
}

#[derive(Default, Clone, Copy)]
pub(in crate::part) struct EdgeAffected {
    vertices: bool,
    pub(in crate::part) curve: bool,
    pub(in crate::part) placement: bool,
    pub(in crate::part) range: bool,
    pub(in crate::part) tolerance: bool,
}

#[derive(Clone)]
struct EdgeDraft {
    curve: BatchRef<StoredCurve>,
    placement: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
    range: (Umm, Umm),
    ends: [BatchRef<Vertex>; 2],
    tolerance: f64,
    maximum: bool,
    affected: EdgeAffected,
}

#[derive(Clone)]
struct FaceDraft {
    surface: BatchRef<Surface>,
    placement: golf_spaces::Rigid<crate::geometry::Isometry<3>>,
    same_sense: bool,
    loops: Vec<Vec<Coedge<BatchRef<Edge>>>>,
    tolerance: f64,
    maximum: bool,
    colour: Option<Colour>,
    original: Option<Arc<Face>>,
    affected: FaceAffected,
}

/// Clear flags guarantee unchanged inputs; set flags may conservatively include unchanged inputs.
#[derive(Clone, Copy, Default)]
pub(in crate::part) struct FaceAffected {
    pub(in crate::part) rigid_motion: bool,
    boundary_keys: bool,
    vertices: bool,
    edges: bool,
    surface: bool,
    placement: bool,
    orientation: bool,
    loops: bool,
    tolerance: bool,
}

impl FaceAffected {
    const ALL: Self = Self {
        rigid_motion: false,
        boundary_keys: true,
        vertices: true,
        edges: true,
        surface: true,
        placement: true,
        orientation: true,
        loops: true,
        tolerance: true,
    };

    fn extend(&mut self, other: Self) {
        self.rigid_motion |= other.rigid_motion;
        self.boundary_keys |= other.boundary_keys;
        self.vertices |= other.vertices;
        self.edges |= other.edges;
        self.surface |= other.surface;
        self.placement |= other.placement;
        self.orientation |= other.orientation;
        self.loops |= other.loops;
        self.tolerance |= other.tolerance;
    }

    pub(in crate::part) fn is_empty(self) -> bool {
        !self.boundary_keys && !self.bounds_changed()
    }

    pub(in crate::part) fn bounds_changed(self) -> bool {
        self.vertices
            || self.edges
            || self.surface
            || self.placement
            || self.orientation
            || self.loops
            || self.tolerance
    }
}

/// The contents of a shell a [`Batch`] adds: faces, a wire of edges or one vertex, as batch
/// references.
pub type ShellInput = ShellContents<BatchRef<Face>, BatchRef<Edge>, BatchRef<Vertex>>;

#[derive(Clone)]
struct ShellDraft {
    contents: ShellInput,
    affected: ShellAffected,
}

#[derive(Default, Clone, Copy)]
pub(in crate::part) struct ShellAffected {
    indexed_members: bool,
    membership: bool,
    face_bounds: bool,
}

impl ShellAffected {
    pub(in crate::part) fn tree_inputs_changed(self) -> bool {
        self.membership || self.face_bounds
    }
}

impl Drop for Batch<'_> {
    fn drop(&mut self) {
        self.operation.batch_open = false;
        if self.submitted && !self.materialized {
            let _: Result<(), _> = self.operation.fail(OperationError::UnmaterializedBatch);
        }
    }
}

/// What a materialized [`Batch`] did: the key of each record it added or kept, and the
/// [`ChangeMap`] from the part before it to the part after.
#[derive(Clone, Debug)]
pub struct BatchResult {
    id: BatchId,
    changes: ChangeMap,
    vertices: BTreeMap<DraftId, VertexKey>,
    curves: BTreeMap<DraftId, CurveKey>,
    surfaces: BTreeMap<DraftId, SurfaceKey>,
    edges: BTreeMap<DraftId, EdgeKey>,
    faces: BTreeMap<DraftId, FaceKey>,
    shells: BTreeMap<DraftId, ShellKey>,
    bodies: BTreeMap<DraftId, BodyKey>,
    sheets: BTreeMap<DraftId, SheetKey>,
    wireframes: BTreeMap<DraftId, WireframeKey>,
    /// Each mark the batch made, with the marks it came from.
    made_marks: Vec<(MarkKey, Vec<SourceEntity>)>,
    /// The key of each profile the batch added or replaced, in the order of the calls.
    profiles: Vec<ProfileKey>,
    /// Each thread the batch added, with the threads it came from.
    made_threads: Vec<(ThreadKey, Vec<SourceEntity>)>,
    /// The key of each thread the batch added or replaced, in the order of the calls.
    threads: Vec<ThreadKey>,
    /// Each face note the batch added, with the face notes it came from.
    made_face_notes: Vec<(FaceNoteKey, Vec<SourceEntity>)>,
}

impl BatchResult {
    /// The key of each profile the batch added or replaced, in the order of
    /// [`Batch::add_profile`] and [`Batch::replace_profile`] calls.
    pub fn profiles(&self) -> &[ProfileKey] {
        &self.profiles
    }

    /// The key of each thread the batch added or replaced, in the order of
    /// [`Batch::add_thread`] and [`Batch::replace_thread`] calls.
    pub fn threads(&self) -> &[ThreadKey] {
        &self.threads
    }

    /// Each thread [`Batch::add_thread`] added, with the sources it was given.
    pub fn made_threads(&self) -> &[(ThreadKey, Vec<SourceEntity>)] {
        &self.made_threads
    }

    /// The key of each face note the batch added, in the order of [`Batch::add_face_note`]
    /// calls.
    pub fn face_notes(&self) -> impl Iterator<Item = FaceNoteKey> + '_ {
        self.made_face_notes.iter().map(|(key, _)| *key)
    }

    fn key<T: Keyed>(
        &self,
        reference: BatchRef<T>,
        table: &BTreeMap<DraftId, Key<T::Kind>>,
    ) -> Result<Key<T::Kind>, OperationError> {
        if reference.batch != self.id {
            return Err(OperationError::ForeignBatch);
        }
        if !self.changes.target.is_valid() {
            return Err(ContextError::Aborted.into());
        }
        table
            .get(&reference.id)
            .copied()
            .ok_or(OperationError::Removed)
    }

    /// The record that `reference` names in the materialized part.
    ///
    /// # Errors
    ///
    /// [`OperationError::ForeignBatch`] where `reference` is from another batch, and
    /// [`OperationError::Removed`] where the batch removed its record.
    pub fn resolve(&self, reference: BatchEntity) -> Result<Entity, OperationError> {
        match reference {
            BatchEntity::Vertex(reference) => self.vertex(reference).map(Entity::Vertex),
            BatchEntity::Curve(reference) => self.curve(reference).map(Entity::Curve),
            BatchEntity::Surface(reference) => self.surface(reference).map(Entity::Surface),
            BatchEntity::Edge(reference) => self.edge(reference).map(Entity::Edge),
            BatchEntity::Face(reference) => self.face(reference).map(Entity::Face),
            BatchEntity::Shell(reference) => self.shell(reference).map(Entity::Shell),
            BatchEntity::Body(reference) => self.body(reference).map(Entity::Body),
            BatchEntity::Sheet(reference) => self.sheet(reference).map(Entity::Sheet),
            BatchEntity::Wireframe(reference) => self.wireframe(reference).map(Entity::Wireframe),
        }
    }

    /// The map from the part before the batch to the part after it.
    pub fn changes(&self) -> &ChangeMap {
        &self.changes
    }

    /// The key of the vertex that `reference` names, as [`resolve`](Self::resolve) gives.
    pub fn vertex(&self, reference: BatchRef<Vertex>) -> Result<VertexKey, OperationError> {
        self.key(reference, &self.vertices)
    }

    /// The key of the curve that `reference` names, as [`resolve`](Self::resolve) gives.
    pub fn curve(&self, reference: BatchRef<StoredCurve>) -> Result<CurveKey, OperationError> {
        self.key(reference, &self.curves)
    }

    /// The key of the surface that `reference` names, as [`resolve`](Self::resolve) gives.
    pub fn surface(&self, reference: BatchRef<Surface>) -> Result<SurfaceKey, OperationError> {
        self.key(reference, &self.surfaces)
    }

    /// The key of the edge that `reference` names, as [`resolve`](Self::resolve) gives.
    pub fn edge(&self, reference: BatchRef<Edge>) -> Result<EdgeKey, OperationError> {
        self.key(reference, &self.edges)
    }

    /// The key of the face that `reference` names, as [`resolve`](Self::resolve) gives.
    pub fn face(&self, reference: BatchRef<Face>) -> Result<FaceKey, OperationError> {
        self.key(reference, &self.faces)
    }

    /// The key of the body that `reference` names, as [`resolve`](Self::resolve) gives.
    pub fn body(&self, reference: BatchRef<Body>) -> Result<BodyKey, OperationError> {
        self.key(reference, &self.bodies)
    }

    /// The key of the shell that `reference` names, as [`resolve`](Self::resolve) gives.
    pub fn shell(&self, reference: BatchRef<Shell>) -> Result<ShellKey, OperationError> {
        self.key(reference, &self.shells)
    }

    /// The key of the sheet that `reference` names, as [`resolve`](Self::resolve) gives.
    pub fn sheet(&self, reference: BatchRef<Sheet>) -> Result<SheetKey, OperationError> {
        self.key(reference, &self.sheets)
    }

    /// The key of the wireframe that `reference` names, as [`resolve`](Self::resolve) gives.
    pub fn wireframe(
        &self,
        reference: BatchRef<Wireframe>,
    ) -> Result<WireframeKey, OperationError> {
        self.key(reference, &self.wireframes)
    }

    /// The body, sheet or wireframe that `reference` names, as [`resolve`](Self::resolve) gives.
    pub fn owner(&self, reference: owners::BatchOwner) -> Result<Owner, OperationError> {
        match reference {
            owners::BatchOwner::Body(reference) => self.body(reference).map(Owner::Body),
            owners::BatchOwner::Sheet(reference) => self.sheet(reference).map(Owner::Sheet),
            owners::BatchOwner::Wireframe(reference) => {
                self.wireframe(reference).map(Owner::Wireframe)
            }
        }
    }
}

mod cache_maintenance;
mod cleanup;
mod commands;
mod construction;
mod derived;
use derived::Derived;
pub(in crate::part) mod indexes;
mod install;
mod marks;
pub(in crate::part) mod owners;
mod placed_part;
mod product;
mod provenance;
mod queries;
mod read;
mod registration;
#[cfg(test)]
pub(in crate::part) mod tests;
mod topology;
mod tracking;
mod transform;
mod validation;
pub use marks::MarkContact;
pub use marks::MarkMeet;
pub use placed_part::PlacedPart;
pub use read::PartView;
pub use validation::ValidationWarning;

#[cfg(test)]
mod validation_tests;
