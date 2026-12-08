/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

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
            $($field: <$ty as $crate::snapshot::SnapshotType>::Record,)*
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
    crate::Ownership,
    crate::Vertex,
    crate::geometry::CanalRecord,
    crate::geometry::FrameSample,
    crate::geometry::Knots,
    crate::geometry::LoftSpline,
    crate::geometry::Piece,
    crate::geometry::Transform,
    crate::geometry::WeightedPoint,
);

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

/// A part's records and the versions of its empty vertex, edge and face slots: the
/// [`PartSnapshot`] without caches.
#[derive(Serialize, Deserialize)]
pub struct PartGeometrySnapshot {
    records: SnapshotPart,
    slots: [Vec<u32>; 3],
}

impl PartGeometrySnapshot {
    /// The records and empty slots of `part`, without meshes.
    ///
    /// # Errors
    ///
    /// Those of [`Part::from_part`](crate::Part::from_part).
    pub fn capture(part: &golf_core::part::Part) -> Result<Self, Error> {
        let (records, _) = crate::Part::from_part(part, &Options { meshes: None })?;
        Ok(Self {
            records: records.into_snapshot(),
            slots: part.vacant_topology_slots(),
        })
    }

    /// The part, with the same keys and records as the part captured.
    ///
    /// # Errors
    ///
    /// Those of [`Part::to_part_with_slots`](crate::Part::to_part_with_slots).
    pub fn restore(self) -> Result<golf_core::part::Part, Error> {
        let records = crate::Part::from_snapshot(self.records);
        let (part, _) = records.to_part_with_slots(&self.slots)?;
        Ok(part)
    }
}

/// The filled caches of a part: answers to queries and meshes, to put back on the same part.
#[derive(Serialize, Deserialize)]
pub struct PartQuerySnapshot {
    caches: golf_core::part::PartCacheSnapshot,
    meshes: golf_core::body_mesh::MeshCacheSnapshot,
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
        let mut meshes = golf_core::body_mesh::MeshCacheSnapshot::default();
        let caches = part.snapshot_caches(|entity, value| meshes.capture(entity, value, events))?;
        Ok(Self { caches, meshes })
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
        part.restore_snapshot_caches(self.caches)
            .map_err(golf_core::part::OperationError::from)?;
        self.meshes.restore(part, events)?;
        Ok(())
    }
}
