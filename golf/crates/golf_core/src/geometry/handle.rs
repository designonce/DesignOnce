/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fmt::Debug;
use std::sync::Arc;

use crate::geometry::Key;
use crate::geometry::Keyed;

/// A record with its [key](crate::part#terms): the key, and a shared pointer to the record the
/// part held for that key when the handle was made.
///
/// A handle reads as its record through [`Deref`](std::ops::Deref). Because records never
/// change, the handle stays valid after the part is edited, but later versions may hold another
/// record for the key.
pub struct Handle<T: Keyed> {
    /// The record's key.
    pub key: Key<T::Kind>,
    /// The record.
    pub pointer: Arc<T>,
}

impl<T: Keyed> Clone for Handle<T> {
    fn clone(&self) -> Self {
        Self {
            key: self.key,
            pointer: self.pointer.clone(),
        }
    }
}

impl<T: Keyed> Debug for Handle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handle").field("key", &self.key).finish()
    }
}

impl<T: Keyed> Handle<T> {
    /// A handle to `pointer` under `key`. Nothing checks that a part holds this record for
    /// `key`.
    pub fn new(key: Key<T::Kind>, pointer: Arc<T>) -> Self {
        Self { key, pointer }
    }
}

impl<T: Keyed> std::ops::Deref for Handle<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.pointer
    }
}

/// A [`Handle`] to a [`Vertex`](crate::geometry::Vertex) record.
pub type VertexHandle = Handle<crate::geometry::Vertex>;
/// A [`Handle`] to an [`Edge`](crate::geometry::Edge) record.
pub type EdgeHandle = Handle<crate::geometry::Edge>;
/// A [`Handle`] to a [`Face`](crate::geometry::Face) record.
pub type FaceHandle = Handle<crate::geometry::Face>;
/// A [`Handle`] to a [`StoredCurve`](crate::geometry::StoredCurve) record.
pub type CurveHandle = Handle<crate::geometry::StoredCurve>;
/// A [`Handle`] to a [`Surface`](crate::geometry::Surface) record.
pub type SurfaceHandle = Handle<crate::geometry::Surface>;
/// A [`Handle`] to a [`Shell`](crate::geometry::Shell) record.
pub type ShellHandle = Handle<crate::geometry::Shell>;
