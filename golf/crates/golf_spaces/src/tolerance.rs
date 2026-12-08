/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::ops::Add;
use core::ops::AddAssign;
use std::collections::HashMap;
use std::sync::Arc;

/// A bound on how far a value lies from what it stands for, in millimetres.
///
/// The bound is proven, or estimated from samples. Errors of steps done one after another add with
/// `+`; [`max`](Self::max) takes the worse of two.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Error {
    /// Not negative; NaN where no bound could be found.
    bound: f64,
    /// Whether the bound is proven, rather than estimated from samples.
    proven: bool,
}

impl Error {
    /// What exact construction gives.
    pub const ZERO: Error = Error {
        bound: 0.,
        proven: true,
    };

    /// An error of at most `bound`, which must not be negative.
    pub fn new(bound: f64, proven: bool) -> Self {
        debug_assert!(bound >= 0. || bound.is_nan(), "an error bound of {bound}");
        Self { bound, proven }
    }

    /// A proven error of at most `bound` millimetres, which must not be negative.
    pub fn proven(bound: f64) -> Self {
        Self::new(bound, true)
    }

    /// An error of about `bound` millimetres, estimated from samples. It must not be negative.
    pub fn estimated(bound: f64) -> Self {
        Self::new(bound, false)
    }

    /// The bound in millimetres: not negative, or NaN where no bound could be found.
    pub fn bound(&self) -> f64 {
        self.bound
    }

    /// Whether the bound is proven; `false` means it was estimated from samples.
    pub fn is_proven(&self) -> bool {
        self.proven
    }

    /// The worst of two values' errors: the larger bound, proven only if both are. A NaN bound
    /// gives a NaN bound that is not proven.
    pub fn max(self, other: Self) -> Self {
        match self.bound.is_nan() || other.bound.is_nan() {
            true => Self::estimated(f64::NAN),
            false => Self {
                bound: self.bound.max(other.bound),
                proven: self.proven && other.proven,
            },
        }
    }
}

impl Default for Error {
    fn default() -> Self {
        Self::ZERO
    }
}

impl Add for Error {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            bound: self.bound + other.bound,
            proven: self.proven && other.proven,
        }
    }
}

impl AddAssign for Error {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

/// Whether an event approximated a value or repaired it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EventKind {
    /// A value stands for another within its error, as a fitted curve does.
    Approximation,
    /// A value was changed to make it consistent, as a seam or an orientation is corrected.
    Repair,
}

/// One approximation or repair behind a value.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Event {
    /// Whether it approximated or repaired the value.
    pub kind: EventKind,
    /// A short description of what was done, for a person to read.
    pub what: std::borrow::Cow<'static, str>,
    /// The error that was asked for, in millimetres, or `None` where none was.
    pub requested: Option<f64>,
    /// The error reached; zero for an action that introduces none.
    pub achieved: Error,
}

impl Event {
    /// Whether the error reached is within what was asked for.
    pub fn met(&self) -> bool {
        self.requested.is_none_or(|r| self.achieved.bound <= r)
    }
}

/// The events behind a value, oldest first. Each event is shared, so a record is cheap to copy and
/// a value built from two values that share history lists each event once.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Record(Option<Arc<[Arc<Event>]>>);

impl Record {
    /// The record of one event.
    pub fn of(event: Event) -> Self {
        Self(Some(Arc::new([Arc::new(event)])))
    }

    /// The events, oldest first.
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        self.0.iter().flat_map(|e| e.iter().map(|e| &**e))
    }

    /// Whether there are no events: the value is exact.
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// Whether every event reached what was asked of it.
    pub fn met(&self) -> bool {
        self.events().all(Event::met)
    }

    /// This record's events, then those of `other` it does not already hold.
    pub fn and(&self, other: &Record) -> Record {
        match (&self.0, &other.0) {
            (_, None) => self.clone(),
            (None, _) => other.clone(),
            (Some(a), Some(b)) if Arc::ptr_eq(a, b) => self.clone(),
            (Some(a), Some(b)) => {
                let mut events = a.to_vec();
                for e in b.iter() {
                    if !events.iter().any(|x| Arc::ptr_eq(x, e)) {
                        events.push(e.clone());
                    }
                }
                Record(Some(events.into()))
            }
        }
    }

    /// This record with `event` added last.
    pub fn with(&self, event: Event) -> Record {
        self.and(&Record::of(event))
    }
}

/// Numbers the events of many [`Record`]s for saving, giving one index to each shared event, so
/// that an event several records share is saved once. Two equal events that are not shared get two
/// indices.
///
/// [`capture`](Self::capture) each record, then save the indices it returns and the
/// [`RecordEventTable`] from [`into_table`](Self::into_table).
#[derive(Default)]
pub struct RecordEventIndex {
    indices: HashMap<*const Event, usize>,
    events: RecordEventTable,
}

impl RecordEventIndex {
    /// The indices of `record`'s events, oldest first, adding to the table the events it has not
    /// seen.
    pub fn capture(&mut self, record: &Record) -> Vec<usize> {
        record
            .0
            .iter()
            .flat_map(|events| events.iter())
            .map(|event| {
                *self.indices.entry(Arc::as_ptr(event)).or_insert_with(|| {
                    let index = self.events.0.len();
                    self.events.0.push(event.clone());
                    index
                })
            })
            .collect()
    }

    /// The events captured, each at its index.
    pub fn into_table(self) -> RecordEventTable {
        self.events
    }
}

/// The events of saved [`Record`]s, each at the index a [`RecordEventIndex`] gave it.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct RecordEventTable(Vec<Arc<Event>>);

/// A saved record names an event index that its [`RecordEventTable`] does not hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("snapshot record references missing event {0}")]
pub struct MissingRecordEvent(usize);

impl RecordEventTable {
    /// The record whose events are at `indices`, sharing each event with the other records
    /// restored from this table.
    ///
    /// # Errors
    ///
    /// [`MissingRecordEvent`] where an index is not in the table.
    pub fn restore(&self, indices: &[usize]) -> Result<Record, MissingRecordEvent> {
        if indices.is_empty() {
            return Ok(Record::default());
        }
        let events = indices
            .iter()
            .map(|&index| self.0.get(index).cloned().ok_or(MissingRecordEvent(index)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Record(Some(events.into())))
    }
}

impl PartialEq for Record {
    fn eq(&self, other: &Self) -> bool {
        self.events().eq(other.events())
    }
}

/// A value with its error, and the record of the approximations and repairs behind it. The error
/// is composed on its own, so an event's error is not counted again when records are joined.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Toleranced<T> {
    /// The value.
    pub value: T,
    /// How far the value may be from what it stands for.
    pub error: Error,
    /// The approximations and repairs that made the value.
    pub record: Record,
}

impl<T> Toleranced<T> {
    /// `value` with `error` and an empty record.
    pub fn new(value: T, error: Error) -> Self {
        Self {
            value,
            error,
            record: Record::default(),
        }
    }

    /// `value` with no error and an empty record.
    pub fn exact(value: T) -> Self {
        Self::new(value, Error::ZERO)
    }

    /// A value made by `event`, with the event's error.
    pub fn from_event(value: T, event: Event) -> Self {
        Self {
            value,
            error: event.achieved,
            record: Record::of(event),
        }
    }

    /// `f` of the value, with the same error and record.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Toleranced<U> {
        Toleranced {
            value: f(self.value),
            error: self.error,
            record: self.record,
        }
    }

    /// The value made from this and `other`: their errors added and their records joined.
    pub fn zip<U, V>(self, other: Toleranced<U>, f: impl FnOnce(T, U) -> V) -> Toleranced<V> {
        Toleranced {
            value: f(self.value, other.value),
            error: self.error + other.error,
            record: self.record.and(&other.record),
        }
    }

    /// This value with `error` added to its error, and no event recorded.
    pub fn with_added(self, error: Error) -> Self {
        Self {
            error: self.error + error,
            ..self
        }
    }

    /// This value with `event` recorded and its error added.
    pub fn with_event(self, event: Event) -> Self {
        Self {
            error: self.error + event.achieved,
            record: self.record.with(event),
            value: self.value,
        }
    }

    /// A reference to the value, with a copy of the error and record.
    pub fn as_ref(&self) -> Toleranced<&T> {
        Toleranced {
            value: &self.value,
            error: self.error,
            record: self.record.clone(),
        }
    }
}

/// How closely a mesh must follow the shape. A limit of zero is not applied.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MeshTolerance {
    /// The largest distance, in millimetres, from a chord or facet to the shape.
    pub chord: f64,
    /// The largest angle, in radians, a tangent or normal turns along one chord or across a facet.
    pub angle: f64,
    /// The longest a chord or a facet's side may be, in millimetres.
    pub max_length: f64,
}

impl MeshTolerance {
    /// The limits `chord`, in millimetres, and `angle`, in radians, with no limit on length.
    pub fn new(chord: f64, angle: f64) -> Self {
        Self {
            chord,
            angle,
            max_length: 0.,
        }
    }
}

/// How far apart, in millimetres, an operation may take two points to be one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tolerance {
    /// golf chooses: the operation's own base tolerance, or the rounding of the model's size where
    /// that is larger.
    #[default]
    Default,
    /// This distance.
    Given(Positive),
}

/// A finite distance above zero, in millimetres. [`Tolerance::given`] makes one.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Positive(f64);

impl Positive {
    /// The distance in millimetres.
    pub fn get(self) -> f64 {
        self.0
    }
}

/// A tolerance that is not finite and above zero.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
#[error("a tolerance of {0} mm: give a finite distance above zero")]
pub struct ToleranceError(pub f64);

impl Tolerance {
    /// `tolerance` millimetres.
    ///
    /// # Errors
    ///
    /// [`ToleranceError`] where `tolerance` is zero, negative, NaN or infinite.
    pub fn given(tolerance: f64) -> Result<Self, ToleranceError> {
        match tolerance.is_finite() && tolerance > 0. {
            true => Ok(Self::Given(Positive(tolerance))),
            false => Err(ToleranceError(tolerance)),
        }
    }

    /// The distance to work to, in millimetres: the given one, or for [`Default`](Self::Default)
    /// the larger of `base` and [`rounding::of`](crate::rounding::of) `size`, the rounding of
    /// values of that size.
    pub fn resolve(self, base: f64, size: f64) -> f64 {
        match self {
            Self::Default => base.max(crate::rounding::of(size)),
            Self::Given(given) => given.get(),
        }
    }
}

impl TryFrom<f64> for Tolerance {
    type Error = ToleranceError;

    fn try_from(tolerance: f64) -> Result<Self, ToleranceError> {
        Self::given(tolerance)
    }
}

/// What a function that takes a tolerance accepts: a [`Tolerance`], or a number of millimetres,
/// which must be finite and above zero.
pub trait IntoTolerance {
    /// The tolerance this value gives.
    ///
    /// # Errors
    ///
    /// [`ToleranceError`] where a number is zero, negative, NaN or infinite.
    fn into_tolerance(self) -> Result<Tolerance, ToleranceError>;
}

impl IntoTolerance for Tolerance {
    fn into_tolerance(self) -> Result<Tolerance, ToleranceError> {
        Ok(self)
    }
}

impl IntoTolerance for f64 {
    fn into_tolerance(self) -> Result<Tolerance, ToleranceError> {
        Tolerance::given(self)
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "an error bound of -0.5")]
    fn a_negative_bound_is_refused() {
        let _ = Error::proven(-0.5);
    }
}
