/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::sync::Arc;
use std::sync::OnceLock;

/// A curve's or surface's hierarchy, built the first time it is asked for and shared by its
/// clones, whether made before or after it was built.
#[derive(Clone)]
pub(in crate::geometry) struct KeptHierarchy<H>(Arc<OnceLock<H>>);

impl<H> KeptHierarchy<H> {
    pub(in crate::geometry) fn get_or_init(&self, build: impl FnOnce() -> H) -> &H {
        self.0.get_or_init(build)
    }
}

impl<H> Default for KeptHierarchy<H> {
    fn default() -> Self {
        Self(Arc::new(OnceLock::new()))
    }
}

/// Made from what holds it, a kept hierarchy never tells two curves or surfaces apart.
impl<H> PartialEq for KeptHierarchy<H> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<H> core::fmt::Debug for KeptHierarchy<H> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("KeptHierarchy").finish_non_exhaustive()
    }
}
