/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::hash::Hash;
use core::hash::Hasher;
use core::ops::Deref;

use golf_core::geometry::Curvature;
use golf_core::geometry::Key;
use golf_core::geometry::SpaceCurveRef;
use golf_core::geometry::Umm;
use golf_core::part::PartKey;
use golf_core::part::PartStreamKey;
use golf_core::part::StableId;
use golf_core::part::Tracked;
use golf_core::part::TrackedId;
use golf_core::part::TrackingError;
use golf_spaces::Coords;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use crate::Axis;
use crate::CurveMoments;
use crate::EntityId;
use crate::ErrorKind;
use crate::ModelError;
use crate::Part;
use crate::Plane;
use crate::Result;
use crate::owner::OwnerHandle;
use crate::part::BoundingBox;
use crate::placement::ANGULAR_TOLERANCE;
use crate::sketch::JOIN;

/// How many decimal places of a key `group_by` compares.
const GROUP_DIGITS: i32 = 6;
/// Shares of an edge's parameter at which three points of a circle or ellipse are apart, and two
/// tangents of a circle are not parallel, on a whole circle too.
const THIRDS: [f64; 3] = [0., 1. / 3., 2. / 3.];

pub(crate) fn failed(operation: &'static str, e: impl std::fmt::Display) -> ModelError {
    ModelError::new(ErrorKind::Failed, operation, e.to_string())
}

pub use golf_core::geometry::CurveKind;
pub use golf_core::geometry::SurfaceKind;

/// A handle as its `saved` method writes it: what kind of entity it names, the part version it was
/// read from, its key there and its identity, and the identity it was first given out as, which
/// saving and loading again keep.
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedHandle {
    kind: u8,
    read_at: PartKey,
    key: u64,
    tracked: u64,
    origin: PartKey,
    origin_tracked: u64,
    // Split or deleted handles can still name records from before the last load.
    binding: Option<PartStreamKey>,
}

// The low bits hold TrackedKind. The high bit preserves a historical edit selection.
const HISTORICAL_SELECTION: u8 = 1 << 7;

const SAVED_HANDLE_HEADER: &[u8] = b"GOLFHANDLE\x03";

/// A handle read back from its saved bytes.
pub(crate) struct SavedSelection<T: Tracked> {
    pub(crate) historical: bool,
    pub(crate) binding: PartStreamKey,
    pub(crate) read_at: PartKey,
    pub(crate) key: Key<T>,
    pub(crate) tracked: StableId<T>,
    /// The identity the handle was first given out as, before any save.
    pub(crate) origin: TrackedId<T>,
}

/// The identity a handle was first given out as: the one it was loaded with, or its own.
pub(crate) fn origin<T: Tracked>(
    read_at: PartKey,
    tracked: StableId<T>,
    loaded: Option<Loaded<T>>,
) -> TrackedId<T> {
    loaded.map_or(
        TrackedId {
            issuer: read_at,
            id: tracked,
        },
        |loaded| loaded.saved,
    )
}

pub(crate) fn save_handle<T: Tracked>(
    read_at: PartKey,
    key: Key<T>,
    (tracked, loaded): (StableId<T>, Option<Loaded<T>>),
) -> Result<Vec<u8>> {
    let origin = origin(read_at, tracked, loaded);
    crate::pickle::encode(
        SAVED_HANDLE_HEADER,
        &SavedHandle {
            kind: T::KIND as u8
                | if loaded.is_some_and(|loaded| loaded.historical) {
                    HISTORICAL_SELECTION
                } else {
                    0
                },
            read_at,
            key: key.to_bits(),
            tracked: tracked.value(),
            origin: origin.issuer,
            origin_tracked: origin.id.value(),
            binding: loaded
                .map(|l| l.stream)
                .filter(|stream| *stream != read_at.stream()),
        },
    )
}

pub(crate) fn read_handle<T: Tracked>(bytes: &[u8]) -> Result<SavedSelection<T>> {
    let saved: SavedHandle = crate::pickle::decode(SAVED_HANDLE_HEADER, bytes)?;
    let key = Key::from_bits(saved.key)
        .filter(|_| saved.kind & !HISTORICAL_SELECTION == T::KIND as u8)
        .ok_or_else(|| crate::pickle::decode_error("a saved handle of another kind"))?;
    Ok(SavedSelection {
        historical: saved.kind & HISTORICAL_SELECTION != 0,
        binding: saved.binding.unwrap_or_else(|| saved.read_at.stream()),
        read_at: saved.read_at,
        key,
        tracked: StableId::new(saved.tracked),
        origin: TrackedId {
            issuer: saved.origin,
            id: StableId::new(saved.origin_tracked),
        },
    })
}

/// Where a handle read from saved bytes came from: the identity it was first given out as, and
/// the history of the part restored with it, the only part it is used on without `resolve`.
#[derive(Debug)]
pub(crate) struct Loaded<T: Tracked> {
    /// The identity the handle was first given out as, before any save, which `resolve` falls
    /// back to in another part restored from the same save or descended from its first part.
    pub(crate) saved: TrackedId<T>,
    /// Keep the last binding for a later save even when this load is detached.
    pub(crate) stream: PartStreamKey,
    pub(crate) bound: bool,
    historical: bool,
    compare_in_binding: bool,
}

impl<T: Tracked> Clone for Loaded<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Tracked> Copy for Loaded<T> {}

impl<T: Tracked> Loaded<T> {
    /// Comparisons name the selection at comparison time, even if only one
    /// descendant survives when a later save is read.
    pub(crate) fn compared(saved: TrackedId<T>, stream: PartStreamKey, bound: bool) -> Self {
        Self {
            saved,
            stream,
            bound,
            historical: true,
            compare_in_binding: bound,
        }
    }

    pub(crate) fn historical(loaded: Option<Self>, issuer: PartKey, id: StableId<T>) -> Self {
        Self {
            historical: true,
            ..loaded.unwrap_or(Self {
                saved: TrackedId { issuer, id },
                stream: issuer.stream(),
                bound: true,
                historical: true,
                compare_in_binding: false,
            })
        }
    }
}

/// The history a handle belongs to: the part it was restored with, or else the one it was read
/// from. Handles of one history and identity are equal.
pub(crate) fn home<T: Tracked>(
    read_at: PartKey,
    loaded: Option<Loaded<T>>,
) -> Option<PartStreamKey> {
    loaded.map_or(Some(read_at.stream()), |loaded| {
        loaded.bound.then_some(loaded.stream)
    })
}

// Stable numbers are inherited through restores. A bound handle can compare within its
// current history even when it keeps the record key from the revision that issued it.
pub(crate) fn identity_scope<T: Tracked>(
    read_at: PartKey,
    loaded: Option<Loaded<T>>,
) -> (PartStreamKey, Option<PartStreamKey>) {
    let issuer = loaded
        .filter(|loaded| loaded.compare_in_binding)
        .map_or(read_at.stream(), |loaded| loaded.stream);
    (issuer, home(read_at, loaded))
}

/// A handle read from saved bytes without a part: it keeps the identity it was first given out
/// as, for `resolve`, and is used on no part without it.
pub(crate) fn unbound<T: Tracked>(
    origin: TrackedId<T>,
    stream: PartStreamKey,
    historical: bool,
) -> Option<Loaded<T>> {
    Some(Loaded {
        saved: origin,
        stream,
        bound: false,
        historical,
        compare_in_binding: false,
    })
}

/// A handle read back by [`load_handle`].
pub(crate) struct LoadedHandle<T: Tracked> {
    pub(crate) read_at: PartKey,
    pub(crate) key: Key<T>,
    pub(crate) tracked: StableId<T>,
    pub(crate) loaded: Loaded<T>,
}

/// Whether `current` is of the history of `read_at` or was restored from a save of it.
pub(crate) fn saved_with(
    current: &golf_core::part::Part,
    read_at: PartKey,
    binding: PartStreamKey,
) -> bool {
    let stream = current.key().stream();
    (stream == read_at.stream() || current.restored_from(read_at))
        && (binding == read_at.stream()
            || stream == binding
            || current.restored_from_stream(binding))
}

/// The body a placement record names, as a saved selection.
fn chosen_selection(
    body: golf_transfer::ChosenBody,
) -> Result<SavedSelection<golf_core::part::Body>> {
    let key = Key::from_parts(body.key.index, body.key.version)
        .ok_or_else(|| ModelError::invalid("from_chosen", "a placement's body has no valid key"))?;
    Ok(SavedSelection {
        historical: false,
        binding: body.read_at.0.stream(),
        read_at: body.read_at.0,
        key,
        tracked: StableId::new(body.tracked),
        origin: TrackedId {
            issuer: body.origin.0,
            id: StableId::new(body.origin_tracked),
        },
    })
}

/// A handle bound to its restored part. Edit handles retain their recorded identity. Ordinary
/// handles that resolve to one entity take its current identity.
///
/// # Errors
///
/// [`Io`](ErrorKind::Io) where `bytes` is not a saved handle of this kind, and
/// [`WrongPart`](ErrorKind::WrongPart) where `part` was not restored from the handle's part.
pub(crate) fn load_handle<T: Tracked>(bytes: &[u8], part: &Part) -> Result<LoadedHandle<T>> {
    load_selection(read_handle(bytes)?, part)
}

/// `selection`, read back with `part`, as [`load_handle`] reads a saved handle.
fn load_selection<T: Tracked>(
    SavedSelection {
        historical,
        read_at,
        key,
        tracked,
        origin,
        binding,
    }: SavedSelection<T>,
    part: &Part,
) -> Result<LoadedHandle<T>> {
    let current = part.part();
    let saved = TrackedId {
        issuer: read_at,
        id: tracked,
    };
    if !saved_with(current, read_at, binding) {
        return Err(ModelError::new(
            ErrorKind::WrongPart,
            "load",
            "a saved handle was restored with a part it was not saved with",
        ));
    }
    let resolved = current.resolve(saved);
    let stream = current.key().stream();
    let loaded = Loaded {
        saved: origin,
        stream,
        bound: true,
        historical,
        compare_in_binding: matches!(resolved, Ok(_) | Err(TrackingError::Unresolved { .. })),
    };
    if historical {
        return Ok(LoadedHandle {
            read_at,
            key,
            tracked,
            loaded,
        });
    }
    match resolved.as_deref() {
        Ok(&[one]) => {
            let id = current
                .stable_id(one)
                .map_err(|error| failed("load", error))?;
            Ok(LoadedHandle {
                read_at: current.key(),
                key: one,
                tracked: id,
                loaded,
            })
        }
        _ => Ok(LoadedHandle {
            read_at,
            key,
            tracked,
            loaded,
        }),
    }
}

/// The keys of the part read now that the entity named by `key` at `read_at`, with the identity
/// `tracked`, became: the key itself where the part has not changed. Without `explicit`, the part
/// must be of the handle's history or, for a handle loaded with a part, of that part's history.
pub(crate) fn tracked_keys<T: Tracked>(
    part: &Part,
    read_at: PartKey,
    (key, id): (Key<T>, EntityId),
    (tracked, loaded): (StableId<T>, Option<Loaded<T>>),
    explicit: bool,
    operation: &'static str,
) -> Result<Vec<Key<T>>> {
    let current = part.part();
    let stream = current.key().stream();
    // A handle loaded with a part is used without `resolve` only on that part's history, even
    // where it still names the part it was saved from.
    let bound = Some(stream) == home(read_at, loaded);
    if current.key() == read_at && (explicit || bound) {
        return Ok(vec![key]);
    }
    if !explicit && !bound {
        return Err(ModelError::new(
            ErrorKind::WrongPart,
            operation,
            format!("{id} belongs to another part; resolve(part) finds it in a fork"),
        )
        .with_entities([id]));
    }
    resolve_saved(current, read_at, tracked, loaded.map(|loaded| loaded.saved))
        .map_err(|error| tracking_error(operation, id, error))
}

/// What the entity with the identity `tracked`, read at `read_at`, became in `current`. Where
/// `current` is not of that history, the identity the entity was first given out as, `origin`,
/// names it in another part restored from the same save or descended from its first part.
pub(crate) fn resolve_saved<T: Tracked>(
    current: &golf_core::part::Part,
    read_at: PartKey,
    tracked: StableId<T>,
    origin: Option<TrackedId<T>>,
) -> std::result::Result<Vec<Key<T>>, TrackingError> {
    let found = current.resolve(TrackedId {
        issuer: read_at,
        id: tracked,
    });
    match (found, origin) {
        (
            Err(TrackingError::ForeignPart { .. } | TrackingError::NotInherited { .. }),
            Some(origin),
        ) if origin.issuer != read_at => current.resolve(origin),
        (found, _) => found,
    }
}

/// The error for a handle whose identity cannot be resolved in a part.
pub(crate) fn tracking_error(
    operation: &'static str,
    id: EntityId,
    error: TrackingError,
) -> ModelError {
    let kind = match error {
        TrackingError::ForeignPart { .. } | TrackingError::NotInherited { .. } => {
            ErrorKind::WrongPart
        }
        TrackingError::Unresolved { .. } => ErrorKind::Untracked,
        TrackingError::Missing { .. } => ErrorKind::Failed,
    };
    ModelError::new(kind, operation, format!("{id}: {error}")).with_entities([id])
}

/// The one key of `keys`, which a handle with the id `id` resolved to.
pub(crate) fn single<K: Copy>(keys: &[K], id: EntityId, operation: &'static str) -> Result<K> {
    match keys {
        [key] => Ok(*key),
        [] => Err(ModelError::new(
            ErrorKind::NotFound,
            operation,
            format!("{id} was removed: it resolves to no entity of the part"),
        )
        .with_entities([id])),
        many => Err(ModelError::new(
            ErrorKind::Ambiguous,
            operation,
            format!(
                "{id} resolves to {} entities of the part; resolve(part) lists them",
                many.len()
            ),
        )
        .with_entities([id])),
    }
}

macro_rules! handle {
    (kind $kind:ident; $(#[$doc:meta])* $name:ident, $record:ty) => {
        handle!(
            @define $(#[$doc])* $name,
            $record,
            |key| EntityId::of(crate::EntityKind::$kind, key),
            |handle: Self, error: ModelError| error.selection(handle)
        );

        impl $name {
            pub(crate) fn historical(mut self) -> Self {
                self.loaded = Some(Loaded::historical(self.loaded, self.read_at, self.tracked));
                self
            }
        }
    };
    // A handle that is no `EntityHandle`: errors name its id.
    (unlisted $kind:ident; $(#[$doc:meta])* $name:ident, $record:ty) => {
        handle!(
            @define $(#[$doc])* $name,
            $record,
            |key| EntityId::of(crate::EntityKind::$kind, key),
            |handle: Self, error: ModelError| error.with_entities([handle.debug_record_key()])
        );
    };
    ($(#[$doc:meta])* $name:ident, $record:ty, $view:ident) => {
        handle!($(#[$doc])* $name, $record);

        impl $name {
            pub(crate) fn view<'a>(
                &self,
                part: &'a Part,
                operation: &'static str,
            ) -> Result<golf_core::geometry::$view<'a>> {
                let key = self.key_at(part, operation)?;
                golf_core::geometry::$view::new(key, part.part().view())
                    .map_err(|error| failed(operation, error))
            }
        }
    };
    ($(#[$doc:meta])* $name:ident, $record:ty) => {
        handle!(
            @define $(#[$doc])* $name,
            $record,
            |key: Key<$record>| EntityId::from(key),
            |handle: Self, error: ModelError| error.selection(handle)
        );

        impl $name {
            pub(crate) fn historical(mut self) -> Self {
                self.loaded = Some(Loaded::historical(self.loaded, self.read_at, self.tracked));
                self
            }
        }
    };
    (@define $(#[$doc:meta])* $name:ident, $record:ty, $id:expr, $select:expr) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug)]
        pub struct $name {
            read_at: PartKey,
            key: Key<$record>,
            tracked: StableId<$record>,
            loaded: Option<Loaded<$record>>,
        }

        impl $name {
            pub(crate) fn new(
                part: &golf_core::part::Part,
                key: Key<$record>,
            ) -> Result<Self> {
                let tracked = part
                    .stable_id(key)
                    .map_err(|error| tracking_error("select", Self::entity_id(key), error))?;
                Ok(Self {
                    read_at: part.key(),
                    key,
                    tracked,
                    loaded: None,
                })
            }

            /// A handle with a saved identity, read from the part version `read_at`.
            pub(crate) fn restored(
                read_at: PartKey,
                key: Key<$record>,
                tracked: StableId<$record>,
            ) -> Self {
                Self {
                    read_at,
                    key,
                    tracked,
                    loaded: None,
                }
            }

            fn entity_id(key: Key<$record>) -> EntityId {
                ($id)(key)
            }

            fn selected(self, error: ModelError) -> ModelError {
                ($select)(self, error)
            }

            /// The diagnostic record key in the revision where the handle was selected.
            pub fn debug_record_key(&self) -> EntityId {
                Self::entity_id(self.key)
            }

            /// The handle as bytes that [`from_saved`](Self::from_saved) reads, to save with its
            /// part.
            ///
            /// # Errors
            ///
            /// [`Failed`](ErrorKind::Failed) where the bytes cannot be written.
            pub fn saved(&self) -> Result<Vec<u8>> {
                save_handle(self.read_at, self.key, (self.tracked, self.loaded))
            }

            /// The handle [`saved`](Self::saved) wrote, with no part restored with it: it names
            /// its entity in a part restored from its save only through
            /// [`resolve`](Self::resolve).
            ///
            /// # Errors
            ///
            /// [`Io`](ErrorKind::Io) where `bytes` is not a saved handle of this kind.
            pub fn from_saved(bytes: &[u8]) -> Result<Self> {
                let SavedSelection { historical, read_at, key, tracked, origin, binding } = read_handle(bytes)?;
                Ok(Self {
                    loaded: unbound(origin, binding, historical),
                    ..Self::restored(read_at, key, tracked)
                })
            }

            /// Binds a saved handle to the part restored with it. Ordinary handles that resolve to
            /// one entity take its current identity. Handles in [`Changes`](crate::Changes) preserve
            /// the recorded identity. Use [`resolve`](Self::resolve) for current entities.
            ///
            /// # Errors
            ///
            /// [`Io`](ErrorKind::Io) where `bytes` is not a saved handle of this kind, and
            /// [`WrongPart`](ErrorKind::WrongPart) where `part` was not restored from the
            /// handle's part.
            pub fn from_saved_in(bytes: &[u8], part: &Part) -> Result<Self> {
                let LoadedHandle { read_at, key, tracked, loaded } = load_handle(bytes, part)?;
                Ok(Self {
                    read_at,
                    key,
                    tracked,
                    loaded: Some(loaded),
                })
            }

            /// The part version the handle was selected from.
            pub fn read_at(&self) -> PartKey {
                self.read_at
            }

            /// The entity's identity in its part's history, which edits that continue the entity
            /// keep.
            pub fn stable_id(&self) -> StableId<$record> {
                self.tracked
            }

            /// The history of the part the handle is used on without `resolve`: the part it was
            /// loaded with, or else the part it was read from. `None` for a handle read from
            /// saved bytes without a part, which only `resolve` uses.
            pub fn history(&self) -> Option<PartStreamKey> {
                home(self.read_at, self.loaded)
            }

            /// The exact history to match when saving this handle, even while detached.
            pub fn saved_history(&self) -> PartStreamKey {
                self.loaded.map_or(self.read_at.stream(), |loaded| loaded.stream)
            }

            /// [`stable_id`](Self::stable_id) with the history that gave it out.
            pub fn stable_entity_id(&self) -> crate::StableEntityId {
                crate::StableEntityId {
                    history: self.read_at.stream(),
                    kind: self.debug_record_key().kind,
                    number: self.tracked.value(),
                }
            }

            pub(crate) fn key_at(&self, part: &Part, operation: &'static str) -> Result<Key<$record>> {
                let keys = self.keys_at(part, operation)?;
                single(&keys, self.debug_record_key(), operation).map_err(|error| self.selected(error))
            }

            pub(crate) fn keys_at(
                &self,
                part: &Part,
                operation: &'static str,
            ) -> Result<Vec<Key<$record>>> {
                tracked_keys(part, self.read_at, (self.key, self.debug_record_key()), (self.tracked, self.loaded), false, operation).map_err(|error| self.selected(error))
            }

            /// The entities of `part` this one became: itself where `part` keeps it, its pieces
            /// where an edit split it, none where an edit removed it. `part` is this handle's part
            /// at a later version, or a fork of it made after the handle was selected.
            ///
            /// # Errors
            ///
            /// [`WrongPart`](ErrorKind::WrongPart) where `part` is not such a part, and
            /// [`Untracked`](ErrorKind::Untracked) where an edit could not say what the entity
            /// became.
            pub fn resolve(&self, part: &Part) -> Result<Vec<Self>> {
                tracked_keys(part, self.read_at, (self.key, self.debug_record_key()), (self.tracked, self.loaded), true, "resolve").map_err(|error| self.selected(error))?
                    .into_iter()
                    .map(|key| Self::new(part.part(), key))
                    .collect()
            }

        }

        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                identity_scope(self.read_at, self.loaded)
                    == identity_scope(other.read_at, other.loaded)
                    && self.tracked == other.tracked
            }
        }

        impl Eq for $name {}

        impl Hash for $name {
            fn hash<H: Hasher>(&self, state: &mut H) {
                identity_scope(self.read_at, self.loaded).hash(state);
                self.tracked.hash(state);
            }
        }
    };
}

/// A face, edge or vertex handle, as [`EntityMatches`](crate::EntityMatches) reads and makes
/// them.
pub(crate) trait TrackedHandle: Copy + Into<crate::EntityHandle> {
    type Record: Tracked;

    /// A handle of the record `key` at `read_at`, used on the part `loaded` names.
    fn bound_as(
        read_at: PartKey,
        key: Key<Self::Record>,
        tracked: StableId<Self::Record>,
        loaded: Option<Loaded<Self::Record>>,
    ) -> Self;

    fn identity(&self) -> HandleIdentity<Self::Record>;
}

/// The version a handle was read at, its identity there, and where it was loaded.
pub(crate) struct HandleIdentity<T: Tracked> {
    pub(crate) read_at: PartKey,
    pub(crate) tracked: StableId<T>,
    pub(crate) loaded: Option<Loaded<T>>,
}

macro_rules! tracked_handle {
    ($($name:ident: $record:ty),*) => {$(
        impl TrackedHandle for $name {
            type Record = $record;

            fn bound_as(
                read_at: PartKey,
                key: Key<$record>,
                tracked: StableId<$record>,
                loaded: Option<Loaded<$record>>,
            ) -> Self {
                Self {
                    read_at,
                    key,
                    tracked,
                    loaded,
                }
            }

            fn identity(&self) -> HandleIdentity<$record> {
                HandleIdentity {
                    read_at: self.read_at,
                    tracked: self.tracked,
                    loaded: self.loaded,
                }
            }


        }
    )*};
}

tracked_handle!(
    ModellingFace: golf_core::part::Face,
    ModellingEdge: golf_core::part::Edge,
    ModellingVertex: golf_core::part::Vertex
);

/// A body of one retained part version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModellingBody(pub(crate) OwnerHandle<golf_core::part::BodyKey>);

impl ModellingBody {
    pub(crate) fn new(part: &golf_core::part::Part, key: golf_core::part::BodyKey) -> Result<Self> {
        OwnerHandle::new(part, key).map(Self)
    }

    /// The keys of what it became in `part`, where the handle may be used on `part`.
    pub(crate) fn keys_at(
        &self,
        part: &Part,
        operation: &'static str,
    ) -> Result<Vec<golf_core::part::BodyKey>> {
        self.0.keys_at(part, false, operation)
    }

    /// The handle as bytes that [`from_saved`](Self::from_saved) reads, to save with its part.
    ///
    /// # Errors
    ///
    /// [`Failed`](ErrorKind::Failed) where the bytes cannot be written.
    pub fn saved(&self) -> Result<Vec<u8>> {
        self.0.saved()
    }

    /// The handle [`saved`](Self::saved) wrote. It names the same entity in the part saved with
    /// it, once that part is restored.
    ///
    /// # Errors
    ///
    /// [`Io`](ErrorKind::Io) where `bytes` is not a saved handle of this kind.
    pub fn from_saved(bytes: &[u8]) -> Result<Self> {
        OwnerHandle::from_saved(bytes).map(Self)
    }

    /// Binds a saved body to the part restored with it. An ordinary handle with one successor
    /// takes its current identity. Handles in [`Changes`](crate::Changes) keep their recorded
    /// identities. Use [`resolve`](Self::resolve) for current bodies.
    ///
    /// # Errors
    ///
    /// [`Io`](crate::ErrorKind::Io) where `bytes` is not a saved handle of this kind, and
    /// [`WrongPart`](crate::ErrorKind::WrongPart) where `part` was not restored from the handle's
    /// part.
    pub fn from_saved_in(bytes: &[u8], part: &Part) -> Result<Self> {
        OwnerHandle::from_saved_in(bytes, part).map(Self)
    }

    pub(crate) fn historical(self) -> Self {
        Self(self.0.historical())
    }

    pub(crate) fn restored(
        read_at: PartKey,
        key: golf_core::part::BodyKey,
        tracked: StableId<golf_core::part::Body>,
    ) -> Self {
        Self(OwnerHandle::restored(read_at, key, tracked))
    }

    /// The diagnostic record key in the revision where the handle was selected.
    pub fn debug_record_key(&self) -> EntityId {
        self.0.debug_record_key()
    }

    /// The body as a saved model records a placement that places it.
    pub fn chosen(&self) -> golf_transfer::ChosenBody {
        let first = origin(self.0.read_at, self.0.tracked, self.0.loaded);
        golf_transfer::ChosenBody {
            read_at: self.0.read_at.into(),
            key: self.0.key.into(),
            tracked: self.0.tracked.value(),
            origin: first.issuer.into(),
            origin_tracked: first.id.value(),
        }
    }

    /// The body a saved model's placement places, as [`chosen`](Self::chosen) recorded it, read
    /// without a part: as [`from_saved`](Self::from_saved) reads a saved body, only `resolve`
    /// uses it.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the record's key is not a key.
    pub fn from_chosen(body: golf_transfer::ChosenBody) -> Result<Self> {
        let SavedSelection {
            historical,
            read_at,
            key,
            tracked,
            origin,
            binding,
        } = chosen_selection(body)?;
        Ok(Self(OwnerHandle {
            read_at,
            key,
            tracked,
            loaded: unbound(origin, binding, historical),
        }))
    }

    /// The body a saved model's placement places, read back with `part`, the part the placement
    /// places restored from the same model, as the selection it was: it keeps the identity it was
    /// read with, even where that is now one body that others also became, and is bound to `part`
    /// as [`from_saved_in`](Self::from_saved_in) binds a saved body. A body of a part `part` was
    /// not restored from, such as the part a placed fork came from, is read as
    /// [`from_chosen`](Self::from_chosen) reads it.
    ///
    /// # Errors
    ///
    /// [`InvalidArgument`](ErrorKind::InvalidArgument) where the record's key is not a key.
    pub fn from_chosen_in(body: golf_transfer::ChosenBody, part: &Part) -> Result<Self> {
        Ok(Self::selection_in(chosen_selection(body)?, part))
    }

    /// The body [`saved`](Self::saved) wrote, read back with `part` as the selection it was, as
    /// [`from_chosen_in`](Self::from_chosen_in) reads a placement's body.
    ///
    /// # Errors
    ///
    /// [`Io`](ErrorKind::Io) where `bytes` is not a saved body.
    pub fn from_saved_selection_in(bytes: &[u8], part: &Part) -> Result<Self> {
        Ok(Self::selection_in(read_handle(bytes)?, part))
    }

    fn selection_in(
        SavedSelection {
            historical,
            read_at,
            key,
            tracked,
            origin,
            binding,
        }: SavedSelection<golf_core::part::Body>,
        part: &Part,
    ) -> Self {
        let load = saved_with(part.part(), read_at, binding).then(|| part.part().key().stream());
        Self(OwnerHandle {
            read_at,
            key,
            tracked,
            loaded: Some(Loaded {
                saved: origin,
                stream: load.unwrap_or(binding),
                bound: load.is_some(),
                historical,
                compare_in_binding: false,
            }),
        })
    }

    pub(crate) fn key(&self) -> golf_core::part::BodyKey {
        self.0.key
    }

    /// The part version the body was selected from.
    pub fn read_at(&self) -> PartKey {
        self.0.read_at
    }

    /// The body's identity in its part's history, which edits that continue it keep.
    pub fn stable_id(&self) -> StableId<golf_core::part::Body> {
        self.0.tracked
    }

    /// [`stable_id`](Self::stable_id) with the history that gave it out.
    pub fn stable_entity_id(&self) -> crate::StableEntityId {
        self.0.stable_entity_id()
    }

    /// The history of the part the body is used on without `resolve`: the part it was loaded
    /// with, or else the part it was read from. `None` for a body read from saved bytes or a
    /// placement record without a part, which only `resolve` uses.
    pub fn history(&self) -> Option<PartStreamKey> {
        self.0.history()
    }

    /// The exact history to match when saving this handle, even while detached.
    pub fn saved_history(&self) -> PartStreamKey {
        self.0.saved_history()
    }

    /// What the body became in `part`, a later version of its part or a fork of it made after it
    /// was selected: itself, the pieces an edit split it into, or none where an edit removed it or
    /// turned it into sheets.
    ///
    /// # Errors
    ///
    /// [`WrongPart`](ErrorKind::WrongPart) where `part` is not such a part, and
    /// [`Untracked`](ErrorKind::Untracked) where an edit could not say what it became.
    pub fn resolve(&self, part: &Part) -> Result<Vec<Self>> {
        Ok(self.0.resolve(part)?.into_iter().map(Self).collect())
    }

    /// The body's own colour, or `None` where it has none.
    pub fn colour(&self, part: &Part) -> Result<Option<crate::Colour>> {
        self.0.colour(part)
    }

    /// Moves this body in its part and returns its revised handle.
    pub fn move_by(&self, part: &mut Part, location: &crate::Location) -> Result<Self> {
        self.0.move_by(part, location).map(Self)
    }

    /// Triangles of this body alone in `part`'s frame, as [`Part::mesh`] makes them, whether or
    /// not the body is in the part's product. Its issues, single precision included, are those of
    /// this mesh alone.
    ///
    /// # Errors
    ///
    /// [`NotFound`](ErrorKind::NotFound) or [`Ambiguous`](ErrorKind::Ambiguous) where an edit
    /// removed or split the body, [`WrongPart`](ErrorKind::WrongPart) for a part of another
    /// history, and [`Failed`](ErrorKind::Failed) only where no mesh can be made at all.
    pub fn mesh(&self, part: &Part, chord: f64, angle: f64) -> Result<crate::Mesh> {
        self.0.mesh(part, chord, angle)
    }

    /// [`mesh`](Self::mesh) where it is a closed surface, as [`Mesh::single_precision`]
    /// gives it, so that it is closed in an STL or GLB file too.
    ///
    /// # Errors
    ///
    /// Those of [`mesh`](Self::mesh), and [`Failed`](ErrorKind::Failed) where the mesh is not a
    /// closed surface, counting its issues by kind and naming their faces and edges, as
    /// [`Part::closed_mesh`] does.
    ///
    /// [`Mesh::single_precision`]: crate::Mesh::single_precision
    pub fn closed_mesh(&self, part: &Part, chord: f64, angle: f64) -> Result<crate::Mesh> {
        let mesh = part.owners_mesh([self.0.checked(part, "closed_mesh")?], chord, angle)?;
        // A body's open side is a `Side` issue of its mesh, so this error is not reached.
        part.closed(mesh, || {
            Err(failed("closed_mesh", "a body's open side gave no issue"))
        })
    }

    /// A new part of this body alone, with its key and identity, whose product is the body:
    /// explicit where `part`'s is, and otherwise automatic.
    ///
    /// # Errors
    ///
    /// [`NotFound`](ErrorKind::NotFound) or [`Ambiguous`](ErrorKind::Ambiguous) where an edit
    /// removed or split the body, and [`WrongPart`](ErrorKind::WrongPart) for a part of another
    /// history.
    pub fn isolated(&self, part: &Part) -> Result<Part> {
        self.0.isolated(part)
    }

    /// Turns this body into sheets in its part, with its placement and colour, and returns them.
    /// Each sheet is one shell, or one set of a shell's joined faces, in the order of the shells.
    pub fn into_sheet(&self, part: &mut Part) -> Result<crate::SheetsEdit> {
        let key = self.0.key_at(part, "into_sheet")?;
        let mut sheets = Vec::new();
        let changes = part.edit_tracked("into_sheet", &[self.debug_record_key()], |op| {
            sheets = golf_ops::apply_into_sheet(op, key)?;
            Ok(())
        })?;
        let sheets = sheets
            .into_iter()
            .map(|key| crate::ModellingSheet::new(part.part(), key))
            .collect::<Result<_>>()?;
        Ok(crate::SheetsEdit { changes, sheets })
    }

    /// Removes this body, with its faces, edges and vertices, from its part. Its handle then
    /// resolves to nothing; the part's other owners do not change.
    pub fn remove(&self, part: &mut Part) -> Result<crate::Changes> {
        let key = self.0.key_at(part, "remove")?;
        part.edit_tracked("remove", &[self.debug_record_key()], |op| {
            let read = op.part()?;
            let body = read.body(key)?;
            let gone = std::iter::once(body.bounding)
                .chain(body.voids.iter().copied())
                .collect::<Vec<_>>();
            let kept = read
                .shells()
                .map(|(shell, _)| shell)
                .filter(|shell| !gone.contains(shell))
                .collect::<Vec<_>>();
            golf_ops::retain_shells(op, &kept)
        })
    }
}

handle!(
    /// A face of a part: a copyable handle that names the face and the part it was selected from.
    ///
    /// Each method takes the part to read, which must be a version of that part, or else the error
    /// is [`WrongPart`](ErrorKind::WrongPart). Where that version no longer has the face, the error
    /// is [`NotFound`](ErrorKind::NotFound). Handles compare and hash by their id and part.
    ModellingFace,
    golf_core::part::Face,
    FaceQuery
);
handle!(
    /// An edge of a part: a copyable handle that names the edge and the part it was selected from.
    ///
    /// Each method takes the part to read, as [`ModellingFace`]'s do, with the same errors.
    ModellingEdge,
    golf_core::part::Edge,
    EdgeQuery
);
handle!(
    /// A vertex of a part: a copyable handle that names the vertex and the part it was selected
    /// from.
    ///
    /// Each method takes the part to read, as [`ModellingFace`]'s do, with the same errors.
    ModellingVertex,
    golf_core::part::Vertex,
    VertexQuery
);

handle!(
    /// A mark of a part, a curve on a face that bounds nothing: a copyable handle that names the
    /// mark and the part it was selected from. It is in none of the face's loops, so the face's
    /// area, mass, mesh and edges do not include it.
    ///
    /// Each method takes the part to read, as [`ModellingFace`]'s do, with the same errors. An
    /// edit that keeps the mark keeps the handle's mark; one that cuts it leads to its pieces.
    ModellingMark,
    golf_core::part::Mark
);

handle!(
    kind Sketch;
    /// A sketch a part keeps: closed curves on a plane that bound an area, held with the part as
    /// construction geometry. It is in no body, so the part's product, mass, mesh and exports do
    /// not include it.
    ///
    /// An edit of the sketch changes it in place and keeps its identity. Extruding it, or any
    /// other use, leaves it in the part.
    ModellingSketch,
    golf_core::part::Profile
);

handle!(
    kind Chain;
    /// A chain a part keeps: an open run of curves on a plane, held with the part as construction
    /// geometry, as a [`ModellingSketch`] is.
    ModellingChain,
    golf_core::part::Profile
);

handle!(
    kind Thread;
    /// A thread a part records on a cylinder and does not model: a copyable handle that names the
    /// thread and the part it was selected from. Its faces stay plain cylinders, so the part's
    /// mass, meshes and exports do not include its groove.
    ///
    /// Each method takes the part to read, as [`ModellingFace`]'s do, with the same errors. An
    /// edit keeps the thread while it keeps some of its faces on its cylinder.
    ModellingThread,
    golf_core::part::ThreadNote
);

impl ModellingFace {
    /// The key the face had in the version it was selected from.
    pub(crate) fn selected_key(&self) -> Key<golf_core::part::Face> {
        self.key
    }
}

impl ModellingFace {
    /// The kind of the face's surface, such as a plane or a cylinder.
    pub fn kind(&self, part: &Part) -> Result<SurfaceKind> {
        Ok(self.view(part, "kind")?.surface_local().geometry.kind())
    }

    /// The face's area, in square millimetres.
    pub fn area(&self, part: &Part) -> Result<f64> {
        self.view(part, "area")?
            .area()
            .map_err(|e| failed("area", e))
    }

    /// The centre of the face's area, integrated over it.
    pub fn centre(&self, part: &Part) -> Result<Point3> {
        self.view(part, "centre")?
            .centre()
            .map(|p| p.raw())
            .map_err(|e| failed("centre", e))
    }

    /// The outward unit normal at the point of the face nearest `p`: on its boundary where the
    /// nearest point of its surface is outside it.
    pub fn normal_at(&self, part: &Part, p: Point3) -> Result<Vector3> {
        let face = self.view(part, "normal_at")?;
        face.nearest(golf_spaces::typed::Point::from_raw(p))
            .and_then(|(uv, _)| {
                face.normal(uv)?
                    .map(|v| v.raw())
                    .ok_or(golf_core::geometry::FaceError::NoNormal)
            })
            .map_err(|e| ModelError::face("normal_at", e))
    }

    /// The point of the face nearest `p`: on its boundary where the nearest point of its surface
    /// is outside it.
    pub fn closest_point(&self, part: &Part, p: Point3) -> Result<Point3> {
        self.view(part, "closest_point")?
            .nearest(golf_spaces::typed::Point::from_raw(p))
            .map(|(_, point)| point.raw())
            .map_err(|e| ModelError::face("closest_point", e))
    }

    /// The outward unit normal at a point inside the face.
    pub fn normal(&self, part: &Part) -> Result<Vector3> {
        let (_, p) = self
            .view(part, "normal")?
            .point_inside()
            .map_err(|error| failed("normal", error))?
            .ok_or_else(|| failed("normal", "the face has no point inside it"))?;
        self.normal_at(part, p.raw())
    }

    /// The plane of a flat face, facing out, with x along its surface's x axis, and its origin
    /// where the centre of the face's bounding box is nearest.
    pub fn plane(&self, part: &Part) -> Result<Plane> {
        let Some(frame) = self
            .view(part, "plane")?
            .plane_frame()
            .map_err(|e| ModelError::face("plane", e))?
        else {
            return Err(ModelError::invalid("plane", "the face is not flat").selection(*self));
        };
        Plane::new(frame.origin.raw(), frame.x_dir.raw(), frame.z_dir.raw())
            .map_err(|e| e.during("plane"))
    }

    /// The radius of a cylinder or sphere, and `None` for other surfaces.
    pub fn radius(&self, part: &Part) -> Result<Option<f64>> {
        Ok(self.view(part, "radius")?.surface_local().geometry.radius())
    }

    /// The axis of a cylinder, cone, torus or surface of revolution, its origin where the centre of
    /// the face's bounding box is nearest; `None` for other surfaces.
    pub fn axis(&self, part: &Part) -> Result<Option<Axis>> {
        self.view(part, "axis")?
            .axis()
            .map(|a| a.map(|a| a.raw()))
            .map_err(|e| ModelError::face("axis", e))
    }

    /// The lowest and highest positions of the face's points along the axis, from its origin.
    pub fn extent_along(&self, part: &Part, axis: &Axis) -> Result<(f64, f64)> {
        self.view(part, "extent_along")?
            .extent_along_axis(&golf_core::geometry::typed::Axis::from_raw(*axis))
            .map_err(|e| ModelError::face("extent_along", e))?
            .ok_or_else(|| failed("extent_along", "the face has no loops"))
    }

    /// How far round its axis a face of a cylinder, cone, sphere, torus or surface of revolution
    /// turns, in degrees; `None` for other surfaces.
    pub fn angular_range(&self, part: &Part) -> Result<Option<f64>> {
        let range = self
            .view(part, "angular_range")?
            .angular_range()
            .map_err(|e| failed("angular_range", e))?;
        Ok(range.map(f64::to_degrees))
    }

    /// Which way the face bends against its outward normal; `None` for a mesh face and a surface
    /// with no second derivatives.
    pub fn curvature(&self, part: &Part) -> Result<Option<Curvature>> {
        self.view(part, "curvature")?
            .curvature()
            .map_err(|e| failed("curvature", e))
    }

    /// Whether the two faces turn about one axis, within the larger of their tolerances wherever
    /// it crosses the box round both: a sphere about its centre on the other's axis, or at the
    /// other sphere's centre. `false` where either is not a cylinder, cone, sphere, torus or
    /// surface of revolution.
    pub fn is_coaxial(
        &self,
        part: &Part,
        other: &ModellingFace,
        other_part: Option<&Part>,
    ) -> Result<bool> {
        self.view(part, "is_coaxial")?
            .is_coaxial(&other.view(other_part.unwrap_or(part), "is_coaxial")?)
            .map_err(|e| ModelError::face("is_coaxial", e))
    }

    /// The edges the face's loops use, each once.
    pub fn edges(&self, part: &Part) -> Result<ShapeList<ModellingEdge>> {
        self.view(part, "edges")?
            .edges()
            .map_err(|e| failed("edges", e))?
            .iter()
            .copied()
            .map(|key| ModellingEdge::new(part.part(), key))
            .collect()
    }

    /// The vertices of the face's loops, each once.
    pub fn vertices(&self, part: &Part) -> Result<ShapeList<ModellingVertex>> {
        self.view(part, "vertices")?
            .vertex_keys()
            .into_iter()
            .map(|key| ModellingVertex::new(part.part(), key))
            .collect()
    }

    /// The box round the face, each side moved in to the furthest point found on the face.
    pub fn bounding_box(&self, part: &Part) -> Result<BoundingBox> {
        let b = self
            .view(part, "bounding_box")?
            .tight_bounds()
            .map_err(|e| failed("bounding_box", e))?;
        Ok(BoundingBox {
            min: b.min.raw(),
            max: b.max.raw(),
        })
    }

    /// An explicit face colour takes precedence over its body and part colours.
    pub fn colour(&self, part: &Part) -> Result<Option<golf_core::part::Colour>> {
        Ok(part.part().face_colour(self.key_at(part, "colour")?))
    }
}

impl ModellingEdge {
    /// The kind of the edge's curve, such as a line or a circle. A straight pcurve on a plane is a
    /// line, one round the axis of a surface of revolution a circle, and one along a sweep whose
    /// frame carries its point round a circle or circular helix that circle or a helix.
    pub fn kind(&self, part: &Part) -> Result<CurveKind> {
        Ok(self.view(part, "kind")?.shape(ANGULAR_TOLERANCE, JOIN).0)
    }

    /// Its length, integrated along its range.
    pub fn length(&self, part: &Part) -> Result<f64> {
        Ok(self.view(part, "length")?.length())
    }

    /// Its length and the integrals along it, by arc length, of its points and of the products
    /// of their coordinates, in the part's frame: the mass properties of a wire of unit mass per
    /// unit length. Exact for lines and arcs of circles, and integrated to
    /// [`MEASURE_AGREEMENT`](golf_core::geometry::MEASURE_AGREEMENT) of each integral's size
    /// otherwise; `converged` is false where the integrals did not agree that far.
    pub fn moments(&self, part: &Part) -> Result<CurveMoments> {
        let view = self.view(part, "moments")?;
        let curve = view.curve().map_err(|e| failed("moments", e))?;
        Ok(curve.moments(view.range(), golf_core::geometry::MEASURE_AGREEMENT))
    }

    /// The point a share `t`, from 0 at its start to 1 at its end, along its parameter.
    pub fn point_at(&self, part: &Part, t: f64) -> Result<Point3> {
        self.view(part, "point_at")?
            .point_at_share(t)
            .map(|p| p.raw())
            .map_err(|e| failed("point_at", e))
    }

    /// The unit tangent a share `t` along its parameter, in the direction it runs.
    pub fn tangent_at(&self, part: &Part, t: f64) -> Result<Vector3> {
        self.view(part, "tangent_at")?
            .tangent_at_share(t)
            .map(|v| v.raw())
            .map_err(ModelError::space_curve)
    }

    /// The points at its start and end.
    pub fn ends(&self, part: &Part) -> Result<[Point3; 2]> {
        Ok([self.point_at(part, 0.)?, self.point_at(part, 1.)?])
    }

    /// The point half way along its parameter.
    pub fn centre(&self, part: &Part) -> Result<Point3> {
        self.view(part, "centre")?
            .centre()
            .map(|p| p.raw())
            .map_err(|e| failed("centre", e))
    }

    /// The radius of a circle, and `None` for other curves.
    pub fn radius(&self, part: &Part) -> Result<Option<f64>> {
        Ok(self.view(part, "radius")?.shape(ANGULAR_TOLERANCE, JOIN).1)
    }

    /// The axis of a circle, through its centre, about which the edge runs anticlockwise; `None`
    /// for other curves.
    pub fn axis(&self, part: &Part) -> Result<Option<Axis>> {
        self.view(part, "axis")?
            .axis(ANGULAR_TOLERANCE, JOIN)
            .map(|a| a.map(|a| a.raw()))
            .map_err(ModelError::space_curve)
    }

    /// Whether the two edges are arcs of circles about one axis, within the larger of their
    /// tolerances along each axis from either circle's centre out by the larger radius. `false`
    /// where either is not a circle.
    pub fn is_coaxial(
        &self,
        part: &Part,
        other: &ModellingEdge,
        other_part: Option<&Part>,
    ) -> Result<bool> {
        self.view(part, "is_coaxial")?
            .is_coaxial(
                &other.view(other_part.unwrap_or(part), "is_coaxial")?,
                ANGULAR_TOLERANCE,
                JOIN,
            )
            .map_err(ModelError::space_curve)
    }

    /// The faces whose loops use the edge.
    pub fn faces(&self, part: &Part) -> Result<ShapeList<ModellingFace>> {
        self.view(part, "faces")?
            .incident_faces()
            .map_err(|e| failed("faces", e))?
            .iter()
            .copied()
            .map(|key| ModellingFace::new(part.part(), key))
            .collect()
    }

    /// How many times the faces' loops use the edge: twice where the part is closed there, both
    /// times by one face along a seam.
    pub fn uses(&self, part: &Part) -> Result<usize> {
        self.view(part, "uses")?
            .uses()
            .map_err(|e| failed("uses", e))
    }

    /// Whether one face's loops use the edge once, as along the edge of a sheet. A seam, which one
    /// face uses twice, is not a boundary.
    pub fn is_boundary(&self, part: &Part) -> Result<bool> {
        let view = self.view(part, "is_boundary")?;
        match view.faces_around().map_err(|e| failed("is_boundary", e))? {
            golf_core::geometry::EdgeFaces::One(_) => {
                Ok(view.uses().map_err(|e| failed("is_boundary", e))? == 1)
            }
            golf_core::geometry::EdgeFaces::Two(_) | golf_core::geometry::EdgeFaces::None => {
                Ok(false)
            }
        }
    }

    /// Whether no face uses the edge, as for an edge of a wire.
    pub fn is_free(&self, part: &Part) -> Result<bool> {
        Ok(self
            .view(part, "is_free")?
            .faces_around()
            .map_err(|e| failed("is_free", e))?
            == golf_core::geometry::EdgeFaces::None)
    }

    /// The vertices of the edge's ends, each once.
    pub fn vertices(&self, part: &Part) -> Result<ShapeList<ModellingVertex>> {
        self.view(part, "vertices")?
            .vertex_keys()
            .map(|key| ModellingVertex::new(part.part(), key))
            .collect()
    }
}

impl ModellingVertex {
    /// The vertex's point, in millimetres.
    pub fn point(&self, part: &Part) -> Result<Point3> {
        self.view(part, "point")?
            .point()
            .map(|p| p.raw())
            .map_err(|e| failed("point", e))
    }

    /// The edges that end at the vertex.
    pub fn edges(&self, part: &Part) -> Result<ShapeList<ModellingEdge>> {
        self.view(part, "edges")?
            .incident_edges()
            .map_err(|e| failed("edges", e))?
            .iter()
            .copied()
            .map(|key| ModellingEdge::new(part.part(), key))
            .collect()
    }
}

/// What a list of faces, edges or vertices can be filtered by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter {
    /// Flat faces whose normal, and straight edges whose direction, is along the axis either way.
    Parallel(Axis),
    /// Flat faces parallel to the plane, and edges that lie in a plane parallel to it.
    ParallelToPlane(Plane),
    /// Faces whose surface is of this kind.
    Surface(SurfaceKind),
    /// Edges whose curve is of this kind.
    Curve(CurveKind),
}

/// What a list of faces, edges or vertices can be sorted and grouped by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SortBy {
    /// How far each one's centre is along the axis.
    Axis(Axis),
    /// Each edge's length.
    Length,
    /// Each face's area.
    Area,
    /// Shapes with no radius are left out.
    Radius,
    /// How far each one's centre is from the origin.
    Distance,
}

/// A face, edge or vertex, as the selectors of a [`ShapeList`] see it.
pub trait Shape: Clone {
    /// The shape's id.
    fn debug_record_key(&self) -> EntityId;
    /// `Ok` where `part` has the shape; otherwise the error a read of it gives, naming `operation`.
    fn check(&self, part: &Part, operation: &'static str) -> Result<()>;
    /// The point selectors place the shape at: a face's at the centre of its bounding box, an
    /// edge's half way along its parameter, a vertex's at its point.
    fn position(&self, part: &Part) -> Result<Point3>;
    /// Whether `filter` keeps the shape.
    fn matches(&self, part: &Part, filter: &Filter) -> Result<bool>;
    /// The value `by` sorts by; `None` where the shape has none, as a line has no radius.
    fn key(&self, part: &Part, by: &SortBy) -> Result<Option<f64>>;
}

fn not_applicable(what: &str) -> ModelError {
    ModelError::invalid("sort_by", format!("{what} have no such measure"))
}

impl Shape for ModellingFace {
    fn check(&self, part: &Part, operation: &'static str) -> Result<()> {
        self.view(part, operation).map(|_| ())
    }

    fn debug_record_key(&self) -> EntityId {
        ModellingFace::debug_record_key(self)
    }

    fn position(&self, part: &Part) -> Result<Point3> {
        Ok(self.bounding_box(part)?.centre())
    }

    fn matches(&self, part: &Part, filter: &Filter) -> Result<bool> {
        let flat_normal = || -> Result<Option<Vector3>> {
            Ok(match self.kind(part)? {
                SurfaceKind::Plane => Some(self.normal(part)?),
                _ => None,
            })
        };
        Ok(match filter {
            Filter::Parallel(axis) => flat_normal()?
                .is_some_and(|n| axis.direction().cross(n).length() <= ANGULAR_TOLERANCE),
            Filter::ParallelToPlane(plane) => {
                flat_normal()?.is_some_and(|n| n.cross(plane.z_dir).length() <= ANGULAR_TOLERANCE)
            }
            Filter::Surface(kind) => self.kind(part)? == *kind,
            Filter::Curve(_) => {
                self.check(part, "filter_by")?;
                false
            }
        })
    }

    fn key(&self, part: &Part, by: &SortBy) -> Result<Option<f64>> {
        Ok(Some(match by {
            SortBy::Axis(axis) => axis.position_of(self.position(part)?),
            SortBy::Area => self.area(part)?,
            SortBy::Radius => return self.radius(part),
            SortBy::Distance => self.position(part)?.length(),
            SortBy::Length => {
                self.check(part, "sort_by")?;
                return Err(not_applicable("faces"));
            }
        }))
    }
}

impl Shape for ModellingEdge {
    fn check(&self, part: &Part, operation: &'static str) -> Result<()> {
        self.view(part, operation).map(|_| ())
    }

    fn debug_record_key(&self) -> EntityId {
        ModellingEdge::debug_record_key(self)
    }

    fn position(&self, part: &Part) -> Result<Point3> {
        ModellingEdge::centre(self, part)
    }

    fn matches(&self, part: &Part, filter: &Filter) -> Result<bool> {
        Ok(match filter {
            Filter::Parallel(axis) => {
                self.kind(part)? == CurveKind::Line
                    && axis.direction().cross(self.tangent_at(part, 0.)?).length()
                        <= ANGULAR_TOLERANCE
            }
            Filter::ParallelToPlane(plane) => match self.kind(part)? {
                CurveKind::Line => {
                    self.tangent_at(part, 0.)?.dot(plane.z_dir).abs() <= ANGULAR_TOLERANCE
                }
                CurveKind::Circle | CurveKind::Ellipse => {
                    let edge = self.view(part, "point_at")?;
                    let curve = edge.curve().map_err(|e| failed("parallel_to_plane", e))?;
                    let (from, to) = edge.range();
                    let samples = THIRDS.map(|t| {
                        let u = Umm(from.0 + (to.0 - from.0) * t);
                        let (point, at) = match curve {
                            SpaceCurveRef::Free(c) => (c.geometry.point(u), c.isometry),
                            SpaceCurveRef::OnSurface {
                                free: Some(c),
                                pcurve,
                                ..
                            } if (0. ..=pcurve.span()).contains(&u.0) => {
                                (c.geometry.point(u), c.isometry)
                            }
                            SpaceCurveRef::OnSurface {
                                surface, pcurve, ..
                            } => (surface.geometry.point(pcurve.point(u)), surface.isometry),
                        };
                        let placed = at * point;
                        (placed, rounding::size_of([point, placed, at.translation()]))
                    });
                    let [a, b, c] = samples.map(|(p, _)| p);
                    let corner = samples.into_iter().map(|(_, size)| size).fold(0., f64::max);
                    let (u, v) = (b - a, c - a);
                    u.cross(v)
                        .try_normalize_over(rounding::of_cross(corner, u.length(), v.length()))
                        .is_some_and(|n| n.cross(plane.z_dir).length() <= ANGULAR_TOLERANCE)
                }
                _ => false,
            },
            Filter::Curve(kind) => self.kind(part)? == *kind,
            Filter::Surface(_) => {
                self.check(part, "filter_by")?;
                false
            }
        })
    }

    fn key(&self, part: &Part, by: &SortBy) -> Result<Option<f64>> {
        Ok(Some(match by {
            SortBy::Axis(axis) => axis.position_of(self.position(part)?),
            SortBy::Length => self.length(part)?,
            SortBy::Radius => return self.radius(part),
            SortBy::Distance => self.position(part)?.length(),
            SortBy::Area => {
                self.check(part, "sort_by")?;
                return Err(not_applicable("edges"));
            }
        }))
    }
}

impl Shape for ModellingVertex {
    fn check(&self, part: &Part, operation: &'static str) -> Result<()> {
        self.view(part, operation).map(|_| ())
    }

    fn debug_record_key(&self) -> EntityId {
        ModellingVertex::debug_record_key(self)
    }

    fn position(&self, part: &Part) -> Result<Point3> {
        self.point(part)
    }

    fn matches(&self, part: &Part, _filter: &Filter) -> Result<bool> {
        self.check(part, "filter_by")?;
        Ok(false)
    }

    fn key(&self, part: &Part, by: &SortBy) -> Result<Option<f64>> {
        Ok(Some(match by {
            SortBy::Axis(axis) => axis.position_of(self.point(part)?),
            SortBy::Distance => self.point(part)?.length(),
            SortBy::Radius => {
                self.check(part, "sort_by")?;
                return Ok(None);
            }
            SortBy::Length | SortBy::Area => {
                self.check(part, "sort_by")?;
                return Err(not_applicable("vertices"));
            }
        }))
    }
}

/// Faces, edges or vertices, in order, with selectors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapeList<T>(Vec<T>);

impl<T> Deref for ShapeList<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> Default for ShapeList<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> FromIterator<T> for ShapeList<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl<T> IntoIterator for ShapeList<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<T> From<Vec<T>> for ShapeList<T> {
    fn from(shapes: Vec<T>) -> Self {
        Self(shapes)
    }
}

impl ShapeList<ModellingEdge> {
    /// The selected edges shared by two distinct faces, one from each set, in selection order.
    /// Resolves all three selections on `part`, expanding splits and keeping each edge once.
    ///
    /// # Errors
    ///
    /// [`WrongPart`](ErrorKind::WrongPart), [`NotFound`](ErrorKind::NotFound) or
    /// [`Untracked`](ErrorKind::Untracked) for foreign, deleted or untracked handles.
    /// [`Failed`](ErrorKind::Failed) if the part cannot supply the incident faces.
    pub fn between(
        &self,
        part: &Part,
        faces_a: &[ModellingFace],
        faces_b: &[ModellingFace],
    ) -> Result<Self> {
        let operation = "between";
        let face_set = |faces| {
            part.face_keys(operation, faces)
                .map(|(keys, _)| keys.into_iter().collect::<std::collections::HashSet<_>>())
        };
        let a = face_set(faces_a)?;
        let b = face_set(faces_b)?;
        if self.is_empty() {
            return Ok(Self::default());
        }
        let (edges, _) = part.edge_keys(operation, self)?;
        edges
            .into_iter()
            .filter_map(|key| {
                let faces = match part.part().edge_faces(key) {
                    Ok(faces) => faces,
                    Err(e) => return Some(Err(failed(operation, e))),
                };
                faces
                    .iter()
                    .any(|x| a.contains(x) && faces.iter().any(|y| x != y && b.contains(y)))
                    .then(|| ModellingEdge::new(part.part(), key))
            })
            .collect()
    }
}

impl<T: Shape> ShapeList<T> {
    /// The shapes, in order.
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }

    /// The diagnostic record keys at selection time, in order.
    pub fn debug_record_keys(&self) -> Vec<EntityId> {
        self.0.iter().map(Shape::debug_record_key).collect()
    }

    /// Adds `shape` at the end.
    pub fn push(&mut self, shape: T) {
        self.0.push(shape);
    }

    /// The shapes that match the filter, in order.
    pub fn filter_by(&self, part: &Part, filter: &Filter) -> Result<Self> {
        self.filter_with(part, |s| s.matches(part, filter))
    }

    /// The shapes that do not match the filter, in order.
    pub fn filter_out(&self, part: &Part, filter: &Filter) -> Result<Self> {
        self.filter_with(part, |s| s.matches(part, filter).map(|m| !m))
    }

    /// The shapes `keep` keeps, in order; its first error is returned, and it is not asked again.
    pub fn filter_with(
        &self,
        part: &Part,
        mut keep: impl FnMut(&T) -> Result<bool>,
    ) -> Result<Self> {
        self.0
            .iter()
            .filter_map(|s| {
                s.check(part, "filter_by")
                    .and_then(|()| keep(s))
                    .map(|k| k.then(|| s.clone()))
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()
            .map(Self)
    }

    /// The shapes whose centres are from `min` to `max` along the axis, both included, sorted
    /// along it.
    pub fn filter_by_position(&self, part: &Part, axis: &Axis, min: f64, max: f64) -> Result<Self> {
        self.filter_with(part, |s| {
            Ok((min..=max).contains(&axis.position_of(s.position(part)?)))
        })?
        .sort_by(part, &SortBy::Axis(*axis))
    }

    fn keyed(&self, part: &Part, by: &SortBy) -> Result<Vec<(f64, T)>> {
        let mut keyed = Vec::new();
        for s in &self.0 {
            if let Some(k) = s.key(part, by)? {
                keyed.push((k, s.clone()));
            }
        }
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(keyed)
    }

    /// The shapes sorted by `by`, lowest first, keeping the order of equal ones.
    pub fn sort_by(&self, part: &Part, by: &SortBy) -> Result<Self> {
        Ok(self.keyed(part, by)?.into_iter().map(|(_, s)| s).collect())
    }

    /// The shapes in groups whose values of `by` agree to six decimal places, lowest first.
    pub fn group_by(&self, part: &Part, by: &SortBy) -> Result<Vec<Self>> {
        let scale = 10f64.powi(GROUP_DIGITS);
        let mut groups: Vec<(f64, Vec<T>)> = Vec::new();
        for (k, s) in self.keyed(part, by)? {
            let k = (k * scale).round() / scale;
            match groups.last_mut() {
                Some((at, group)) if *at == k => group.push(s),
                _ => groups.push((k, vec![s])),
            }
        }
        Ok(groups.into_iter().map(|(_, g)| Self(g)).collect())
    }

    /// These shapes, then those of `other` that are not among them, each once, in order.
    pub fn union(&self, other: &Self) -> Self
    where
        T: Eq + std::hash::Hash,
    {
        let mut seen = std::collections::HashSet::new();
        self.0
            .iter()
            .chain(&other.0)
            .filter(|s| seen.insert(*s))
            .cloned()
            .collect()
    }

    /// These shapes that are not among those of `other`, in order.
    pub fn difference(&self, other: &Self) -> Self
    where
        T: Eq + std::hash::Hash,
    {
        let theirs = other.0.iter().collect::<std::collections::HashSet<_>>();
        self.0
            .iter()
            .filter(|s| !theirs.contains(s))
            .cloned()
            .collect()
    }

    /// The shapes in reverse order.
    pub fn reversed(&self) -> Self {
        Self(self.0.iter().rev().cloned().collect())
    }

    /// The shapes of the group highest along the axis.
    pub fn highest(&self, part: &Part, axis: &Axis) -> Result<Self> {
        Ok(self
            .group_by(part, &SortBy::Axis(*axis))?
            .pop()
            .unwrap_or_else(|| Self(Vec::new())))
    }

    /// The shapes of the group lowest along the axis.
    pub fn lowest(&self, part: &Part, axis: &Axis) -> Result<Self> {
        Ok(self
            .group_by(part, &SortBy::Axis(*axis))?
            .into_iter()
            .next()
            .unwrap_or_else(|| Self(Vec::new())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_rims_need_a_resolvable_normal_at_their_placement() {
        for (x, count) in [(1e9, 2), (1e12, 0)] {
            let at = crate::Location::translation(x, 0., 0.).expect("finite location");
            let part = Part::cylinder(1., 2., Some(&at)).expect("cylinder");
            let rims = part
                .edges()
                .filter_by(&part, &Filter::Curve(CurveKind::Circle))
                .expect("circle filter");
            assert_eq!(rims.len(), 2);
            let parallel = rims
                .filter_by(&part, &Filter::ParallelToPlane(Plane::XY))
                .expect("plane filter");
            assert_eq!(parallel.len(), count);
        }
    }
}
