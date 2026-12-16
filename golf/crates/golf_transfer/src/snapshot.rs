/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part::Entity;
use golf_spaces::RecordEventIndex;
use golf_spaces::RecordEventTable;
use serde::Deserialize;
use serde::Serialize;

use crate::Error;
use crate::Options;
use crate::schema::SnapshotPart;

// MessagePack uses tagged enums and omitted fields. Derive a positional Bitcode record from
// the same declaration when those attributes would prevent Bitcode from reading the record.
macro_rules! snapshot_record {
    (
        $(#[$public:meta])*
        pub struct $name:ident as $record:ident {
            $($(#[$attrs:meta])* pub $field:ident: $ty:ty,)*
        }
    ) => {
        $(#[$public])*
        pub struct $name {
            $($(#[$attrs])* pub $field: $ty,)*
        }

        #[derive(serde::Serialize, serde::Deserialize)]
        pub(crate) struct $record {
            $(pub(crate) $field: <$ty as $crate::snapshot::SnapshotType>::Record,)*
        }

        impl $crate::snapshot::SnapshotType for $name {
            type Record = $record;

            fn into_snapshot(self) -> Self::Record {
                $record {
                    $($field: $crate::snapshot::SnapshotType::into_snapshot(self.$field),)*
                }
            }

            fn from_snapshot(record: Self::Record) -> Self {
                Self {
                    $($field: <$ty as $crate::snapshot::SnapshotType>::from_snapshot(record.$field),)*
                }
            }
        }
    };
}

macro_rules! snapshot_enum {
    (
        $(#[$public:meta])*
        pub enum $name:ident as $record:ident {
            $($(#[$variant_attrs:meta])* $variant:ident $({$($(#[$attrs:meta])* $field:ident: $ty:ty),* $(,)?})?,)*
        }
    ) => {
        $(#[$public])*
        pub enum $name {
            $($(#[$variant_attrs])* $variant $({$($(#[$attrs])* $field: $ty,)*})?,)*
        }

        #[derive(serde::Serialize, serde::Deserialize)]
        pub(crate) enum $record {
            $($variant $({$($field: <$ty as $crate::snapshot::SnapshotType>::Record,)*})?,)*
        }

        impl $crate::snapshot::SnapshotType for $name {
            type Record = $record;

            fn into_snapshot(self) -> Self::Record {
                match self {
                    $(Self::$variant $({$($field,)*})? => $record::$variant $({
                        $($field: $crate::snapshot::SnapshotType::into_snapshot($field),)*
                    })?,)*
                }
            }

            fn from_snapshot(record: Self::Record) -> Self {
                match record {
                    $($record::$variant $({$($field,)*})? => Self::$variant $({
                        $($field: <$ty as $crate::snapshot::SnapshotType>::from_snapshot($field),)*
                    })?,)*
                }
            }
        }
    };
}

pub(crate) use snapshot_enum;
pub(crate) use snapshot_record;

pub(crate) trait SnapshotType: Sized {
    type Record;

    fn into_snapshot(self) -> Self::Record;
    fn from_snapshot(record: Self::Record) -> Self;
}

macro_rules! same_record {
    ($($ty:ty),* $(,)?) => {$(
        impl SnapshotType for $ty {
            type Record = Self;

            fn into_snapshot(self) -> Self {
                self
            }

            fn from_snapshot(record: Self) -> Self {
                record
            }
        }
    )*};
}

same_record!(
    bool,
    f64,
    u8,
    u32,
    String,
    crate::Colour,
    crate::EdgeLine,
    crate::FaceMesh,
    crate::Id,
    crate::FaceNoteKind,
    crate::ThreadEnd,
    crate::ThreadHand,
    crate::ThreadSide,
    crate::Vertex,
    crate::geometry::CanalSurfaceRecord,
    crate::geometry::FrameSample,
    crate::geometry::Knots,
    crate::geometry::LoftSplineRecord,
    crate::geometry::PieceRecord,
    crate::geometry::Transform,
    crate::geometry::WeightedPoint,
);

/// An [`Ownership`](crate::Ownership) with a tagged owner id, which Bitcode can read.
#[derive(Serialize, Deserialize)]
pub(crate) struct SnapshotOwnership {
    part: crate::PartRevision,
    bodies: Vec<crate::Body>,
    sheets_and_wireframes: Vec<crate::SheetOrWireframe>,
    product: Option<Vec<SnapshotOwnerId>>,
}

#[derive(Serialize, Deserialize)]
enum SnapshotOwnerId {
    Body(crate::Id),
    Other(crate::schema::ShellOwner, crate::Id),
}

impl SnapshotType for crate::Ownership {
    type Record = SnapshotOwnership;

    fn into_snapshot(self) -> Self::Record {
        SnapshotOwnership {
            part: self.part,
            bodies: self.bodies,
            sheets_and_wireframes: self.sheets_and_wireframes,
            product: self.product.map(|owners| {
                owners
                    .into_iter()
                    .map(|owner| match owner {
                        crate::OwnerId::Body(id) => SnapshotOwnerId::Body(id),
                        crate::OwnerId::Other(kind, id) => SnapshotOwnerId::Other(kind, id),
                    })
                    .collect()
            }),
        }
    }

    fn from_snapshot(record: Self::Record) -> Self {
        Self {
            part: record.part,
            bodies: record.bodies,
            sheets_and_wireframes: record.sheets_and_wireframes,
            product: record.product.map(|owners| {
                owners
                    .into_iter()
                    .map(|owner| match owner {
                        SnapshotOwnerId::Body(id) => crate::OwnerId::Body(id),
                        SnapshotOwnerId::Other(kind, id) => crate::OwnerId::Other(kind, id),
                    })
                    .collect()
            }),
        }
    }
}

impl<T: SnapshotType> SnapshotType for Vec<T> {
    type Record = Vec<T::Record>;

    fn into_snapshot(self) -> Self::Record {
        self.into_iter().map(T::into_snapshot).collect()
    }

    fn from_snapshot(record: Self::Record) -> Self {
        record.into_iter().map(T::from_snapshot).collect()
    }
}

impl<T: SnapshotType> SnapshotType for Option<T> {
    type Record = Option<T::Record>;

    fn into_snapshot(self) -> Self::Record {
        self.map(T::into_snapshot)
    }

    fn from_snapshot(record: Self::Record) -> Self {
        record.map(T::from_snapshot)
    }
}

impl<T: SnapshotType, const N: usize> SnapshotType for [T; N] {
    type Record = [T::Record; N];

    fn into_snapshot(self) -> Self::Record {
        self.map(T::into_snapshot)
    }

    fn from_snapshot(record: Self::Record) -> Self {
        record.map(T::from_snapshot)
    }
}

impl<T: SnapshotType> SnapshotType for Box<T> {
    type Record = Box<T::Record>;

    fn into_snapshot(self) -> Self::Record {
        Box::new(T::into_snapshot(*self))
    }

    fn from_snapshot(record: Self::Record) -> Self {
        Box::new(T::from_snapshot(*record))
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) enum SnapshotReference {
    Index(u32),
    Id(crate::Id),
}

impl SnapshotType for crate::Reference {
    type Record = SnapshotReference;

    fn into_snapshot(self) -> Self::Record {
        match self {
            Self::Index(index) => SnapshotReference::Index(index),
            Self::Id { id } => SnapshotReference::Id(id),
        }
    }

    fn from_snapshot(record: Self::Record) -> Self {
        match record {
            SnapshotReference::Index(index) => Self::Index(index),
            SnapshotReference::Id(id) => Self::Id { id },
        }
    }
}

/// A copy of a part and its filled caches, to save with serde in a format such as bitcode and
/// restore in the same build. It is not a transfer file: it has no version, and only a part this
/// program wrote should be restored.
#[derive(Serialize, Deserialize)]
pub struct PartSnapshot {
    geometry: PartGeometrySnapshot,
    queries: PartQuerySnapshot,
    events: RecordEventTable,
}

impl PartSnapshot {
    /// The snapshot of `part`'s records, slots and caches.
    ///
    /// # Errors
    ///
    /// Those of [`PartGeometrySnapshot::capture`] and [`PartQuerySnapshot::capture`].
    pub fn capture(part: &golf_core::part::Part) -> Result<Self, Error> {
        let mut events = RecordEventIndex::default();
        let queries = PartQuerySnapshot::capture(part, &mut events)?;
        Ok(Self {
            geometry: PartGeometrySnapshot::capture(part)?,
            queries,
            events: events.into_table(),
        })
    }

    /// The part, with the same keys and records, and its caches filled.
    ///
    /// # Errors
    ///
    /// Those of [`PartGeometrySnapshot::restore`] and [`PartQuerySnapshot::restore`].
    pub fn restore(self) -> Result<golf_core::part::Part, Error> {
        let mut part = self.geometry.restore()?;
        self.queries.restore(&mut part, &self.events)?;
        Ok(part)
    }
}

/// A part's records, the versions of its empty vertex, edge and face slots and the identities of
/// its records: the [`PartSnapshot`] without caches.
#[derive(Serialize, Deserialize)]
pub struct PartGeometrySnapshot {
    records: SnapshotPart,
    slots: [Vec<u32>; 3],
    profiles: Vec<SnapshotProfile>,
    tracking: golf_core::part::TrackingSnapshot,
}

/// A profile of a part, which transfer files do not hold.
#[derive(Serialize, Deserialize)]
struct SnapshotProfile {
    id: crate::Id,
    chain: bool,
    plane: crate::geometry::Transform,
    wires: Vec<SnapshotProfileWire>,
}

#[derive(Serialize, Deserialize)]
struct SnapshotProfileWire {
    closed: bool,
    curves: Vec<(
        <crate::geometry::PcurveRecord as SnapshotType>::Record,
        bool,
    )>,
}

impl SnapshotProfile {
    fn capture(
        key: golf_core::part::ProfileKey,
        profile: &golf_core::part::Profile,
    ) -> Result<Self, Error> {
        Ok(Self {
            id: crate::Id::from(key),
            chain: profile.kind == golf_core::part::ProfileKind::Chain,
            plane: crate::geometry::Transform::from_kernel(profile.plane),
            wires: profile
                .wires
                .iter()
                .map(|wire| {
                    Ok(SnapshotProfileWire {
                        closed: wire.closed,
                        curves: wire
                            .curves
                            .iter()
                            .map(|c| {
                                Ok((
                                    crate::geometry::PcurveRecord::from_kernel(&c.pcurve)?
                                        .into_snapshot(),
                                    c.reversed,
                                ))
                            })
                            .collect::<Result<_, Error>>()?,
                    })
                })
                .collect::<Result<_, Error>>()?,
        })
    }

    fn restore(self) -> Result<golf_core::part::Profile, Error> {
        use golf_core::part::ProfileCurve;
        use golf_core::part::ProfileKind;
        use golf_core::part::ProfileWire;
        Ok(golf_core::part::Profile {
            kind: match self.chain {
                true => ProfileKind::Chain,
                false => ProfileKind::Sketch,
            },
            plane: self.plane.to_kernel()?,
            wires: self
                .wires
                .into_iter()
                .map(|wire| {
                    Ok(ProfileWire {
                        closed: wire.closed,
                        curves: wire
                            .curves
                            .into_iter()
                            .map(|(pcurve, reversed)| {
                                Ok(ProfileCurve {
                                    pcurve: std::sync::Arc::new(
                                        crate::geometry::PcurveRecord::from_snapshot(pcurve)
                                            .to_kernel()?,
                                    ),
                                    reversed,
                                })
                            })
                            .collect::<Result<_, Error>>()?,
                    })
                })
                .collect::<Result<_, Error>>()?,
        })
    }
}

impl PartGeometrySnapshot {
    /// The definition's name, if the captured part has one.
    pub fn name(&self) -> Option<&str> {
        self.records.name.as_deref()
    }

    /// The records, empty slots and identities of `part`, without meshes.
    ///
    /// # Errors
    ///
    /// Those of [`Part::from_part`](crate::Part::from_part).
    pub fn capture(part: &golf_core::part::Part) -> Result<Self, Error> {
        let (records, _) = crate::Part::from_part(part, &Options { meshes: None })?;
        Ok(Self {
            records: records.into_snapshot(),
            slots: part.vacant_topology_slots(),
            profiles: part
                .profiles()
                .map(|(key, profile)| SnapshotProfile::capture(key, profile))
                .collect::<Result<_, Error>>()?,
            tracking: part.tracking_snapshot(),
        })
    }

    /// The part, with the same keys, records and identities as the part captured, as a fork of
    /// the version captured.
    ///
    /// # Errors
    ///
    /// Those of [`Part::to_part_with_slots`](crate::Part::to_part_with_slots), and
    /// [`Error::Operation`] where the identities do not fit the records.
    pub fn restore(self) -> Result<golf_core::part::Part, Error> {
        let records = crate::Part::from_snapshot(self.records);
        let ids = self.profiles.iter().map(|p| p.id).collect::<Vec<_>>();
        let profiles = self
            .profiles
            .into_iter()
            .map(SnapshotProfile::restore)
            .collect::<Result<Vec<_>, Error>>()?;
        let (mut part, map) = records.to_part_with_slots(&self.slots, &profiles)?;
        let renamed = map
            .owners
            .iter()
            .map(|(&id, &owner)| {
                let key = |id: crate::schema::Id| {
                    golf_core::geometry::Key::<()>::from_parts(id.index, id.version)
                        .ok_or(Error::Records(crate::RecordError::TopologyKey))
                };
                let saved = match id {
                    crate::schema::OwnerId::Body(id) => Entity::Body(key(id)?.cast()),
                    crate::schema::OwnerId::Other(crate::schema::ShellOwner::Sheet, id) => {
                        Entity::Sheet(key(id)?.cast())
                    }
                    crate::schema::OwnerId::Other(crate::schema::ShellOwner::Wireframe, id) => {
                        Entity::Wireframe(key(id)?.cast())
                    }
                };
                Ok((saved, Entity::from(owner)))
            })
            .chain(ids.iter().zip(&map.profiles).map(|(&id, &key)| {
                let saved = golf_core::geometry::Key::from_parts(id.index, id.version)
                    .ok_or(Error::Records(crate::RecordError::TopologyKey))?;
                Ok((Entity::Profile(saved), Entity::Profile(key)))
            }))
            .chain(map.marks.iter().map(|(&id, keys)| {
                let saved = golf_core::geometry::Key::from_parts(id.index, id.version)
                    .ok_or(Error::Records(crate::RecordError::TopologyKey))?;
                match keys.as_slice() {
                    &[key] => Ok((Entity::Mark(saved), Entity::Mark(key))),
                    _ => Err(Error::Records(crate::RecordError::TopologyKey)),
                }
            }))
            .chain(map.threads.iter().map(|(&id, &key)| {
                let saved = golf_core::geometry::Key::from_parts(id.index, id.version)
                    .ok_or(Error::Records(crate::RecordError::TopologyKey))?;
                Ok((Entity::Thread(saved), Entity::Thread(key)))
            }))
            .chain(map.face_notes.iter().map(|(&id, &key)| {
                let saved = golf_core::geometry::Key::from_parts(id.index, id.version)
                    .ok_or(Error::Records(crate::RecordError::TopologyKey))?;
                Ok((Entity::FaceNote(saved), Entity::FaceNote(key)))
            }))
            .collect::<Result<_, Error>>()?;
        part.restore_tracking(self.tracking, &renamed)?;
        Ok(part)
    }
}

/// The filled caches of a part: answers to queries and meshes, to put back on the same part.
#[derive(Serialize, Deserialize)]
pub struct PartQuerySnapshot {
    caches: golf_core::part::PartCacheSnapshot,
}

impl PartQuerySnapshot {
    /// The filled caches of `part`. The meshes' records go in `events`, which
    /// [`restore`](Self::restore) needs as a table.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when `part` is not committed or its caches can't be read.
    pub fn capture(
        part: &golf_core::part::Part,
        events: &mut RecordEventIndex,
    ) -> Result<Self, Error> {
        part.check_committed_source()?;
        Ok(Self {
            caches: part.snapshot_caches(events)?,
        })
    }

    /// Puts the caches back on `part`, which has the records of the part captured.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the caches do not fit `part` or `events`.
    pub fn restore(
        self,
        part: &mut golf_core::part::Part,
        events: &RecordEventTable,
    ) -> Result<(), Error> {
        part.restore_snapshot_caches(self.caches, events)?;
        Ok(())
    }
}
