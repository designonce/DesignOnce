/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;
use std::sync::atomic::AtomicU8;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use crate::geometry::ContextError;
use crate::geometry::PartKey;

/// Successive occupied slot-map generations are odd.
const VERSION_STEP: u32 = 2;

static NEXT_STREAM: AtomicU32 = AtomicU32::new(1);

#[derive(Clone, Copy)]
#[repr(u8)]
enum Status {
    Working,
    Committed,
    Aborted,
}

#[derive(Debug)]
pub(in crate::part) struct EditValidity {
    status: AtomicU8,
    parent: Option<Arc<EditValidity>>,
}

impl EditValidity {
    fn new(status: Status) -> Self {
        Self {
            status: AtomicU8::new(status as u8),
            parent: None,
        }
    }

    pub fn abort(&self) {
        let _ = self.status.compare_exchange(
            Status::Working as u8,
            Status::Aborted as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    fn valid(&self) -> bool {
        self.status.load(Ordering::Acquire) != Status::Aborted as u8
            && self.parent.as_ref().is_none_or(|p| p.valid())
    }

    pub fn check_working(&self) -> Result<(), ContextError> {
        if self.status.load(Ordering::Acquire) != Status::Working as u8 {
            return Err(ContextError::Failed);
        }
        if self.parent.as_ref().is_some_and(|parent| !parent.valid()) {
            return Err(ContextError::Aborted);
        }
        Ok(())
    }

    fn commit(&self) -> Result<(), ContextError> {
        if let Some(parent) = &self.parent {
            if !parent.valid() {
                return Err(ContextError::Aborted);
            }
            if parent.status.load(Ordering::Acquire) != Status::Committed as u8 {
                return Err(ContextError::Failed);
            }
        }
        self.status
            .compare_exchange(
                Status::Working as u8,
                Status::Committed as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map(|_| ())
            .map_err(|_| ContextError::Failed)
    }
}

#[derive(Debug)]
pub(in crate::part) struct PendingEdit {
    validity: Arc<EditValidity>,
}

impl PendingEdit {
    pub fn validity(&self) -> &Arc<EditValidity> {
        &self.validity
    }

    pub fn commit(&self) -> Result<(), ContextError> {
        let result = self.validity.commit();
        if result.is_err() {
            self.validity.abort();
        }
        result
    }
}

impl Drop for PendingEdit {
    fn drop(&mut self) {
        self.validity.abort();
    }
}

#[derive(Clone, Debug)]
pub(in crate::part) struct PartContext {
    key: PartKey,
    validity: Arc<EditValidity>,
}

fn allocate_stream(next: &AtomicU32) -> Result<PartKey, ContextError> {
    let slot = next
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |slot| {
            slot.checked_add(1)
        })
        .map_err(|_| ContextError::Exhausted)?;
    PartKey::from_parts(slot, 1).ok_or(ContextError::Exhausted)
}

impl PartContext {
    pub fn is_committed(&self) -> bool {
        self.validity.status.load(Ordering::Acquire) == Status::Committed as u8
    }

    pub fn fork_stream(&self) -> Result<PartStream, ContextError> {
        if !self.is_valid() {
            return Err(ContextError::Aborted);
        }
        PartStream::fresh(self.validity.clone())
    }

    pub fn key(&self) -> PartKey {
        self.key
    }

    pub fn is_valid(&self) -> bool {
        self.validity.valid()
    }

    pub fn same_operation(&self, other: &Self) -> bool {
        self.key.index() == other.key.index() && Arc::ptr_eq(&self.validity, &other.validity)
    }
}

#[derive(Debug)]
struct Versions {
    initial: PartContext,
    last: AtomicU32,
}

#[derive(Clone, Debug)]
pub(in crate::part) struct PartStream {
    context: PartContext,
    versions: Arc<Versions>,
}

impl PartStream {
    pub fn new() -> Result<Self, ContextError> {
        Self::fresh(Arc::new(EditValidity::new(Status::Committed)))
    }

    fn fresh(validity: Arc<EditValidity>) -> Result<Self, ContextError> {
        let key = allocate_stream(&NEXT_STREAM)?;
        let context = PartContext { key, validity };
        Ok(Self {
            versions: Arc::new(Versions {
                initial: context.clone(),
                last: AtomicU32::new(key.version()),
            }),
            context,
        })
    }

    pub fn initial_context(&self) -> PartContext {
        self.versions.initial.clone()
    }

    pub fn context(&self) -> &PartContext {
        &self.context
    }

    pub fn begin_edit(&self) -> Result<(Self, PendingEdit), ContextError> {
        if !self.context.is_valid() {
            return Err(ContextError::Aborted);
        }
        let validity = Arc::new(EditValidity {
            parent: (!self.context.is_committed()).then(|| self.context.validity.clone()),
            ..EditValidity::new(Status::Working)
        });
        Ok((
            Self {
                context: PartContext {
                    key: self.context.key,
                    validity: validity.clone(),
                },
                versions: self.versions.clone(),
            },
            PendingEdit { validity },
        ))
    }

    pub fn advance(&mut self) -> Result<PartContext, ContextError> {
        self.context.validity.check_working()?;
        let last = self
            .versions
            .last
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
                last.checked_add(VERSION_STEP)
            })
            .map_err(|_| {
                self.context.validity.abort();
                ContextError::Exhausted
            })?;
        self.context.key = PartKey::from_parts(self.context.key.index(), last + VERSION_STEP)
            .ok_or(ContextError::Exhausted)?;
        Ok(self.context.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_and_version_exhaustion_never_wrap() -> Result<(), ContextError> {
        let next = AtomicU32::new(u32::MAX - 1);
        assert_eq!(allocate_stream(&next)?.index(), u32::MAX - 1);
        assert_eq!(allocate_stream(&next), Err(ContextError::Exhausted));

        let stream = PartStream::new()?;
        stream
            .versions
            .last
            .store(u32::MAX - VERSION_STEP, Ordering::Relaxed);
        let (mut candidate, edit) = stream.begin_edit()?;
        assert_eq!(candidate.advance()?.key().version(), u32::MAX);
        assert_eq!(candidate.advance().err(), Some(ContextError::Exhausted));
        assert_eq!(edit.commit(), Err(ContextError::Failed));
        let (mut retry, _edit) = stream.begin_edit()?;
        assert_eq!(retry.advance().err(), Some(ContextError::Exhausted));
        Ok(())
    }
}
