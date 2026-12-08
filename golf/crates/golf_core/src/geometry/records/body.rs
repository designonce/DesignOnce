/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::typed::Isometry;

use crate::geometry::Colour;
use crate::geometry::ShellKey;

/// A solid: the space inside one closed shell and outside its void shells. The body record of a
/// part.
#[derive(Clone, Debug)]
pub struct Body {
    /// The first key of a revised body. A new body uses its own key.
    pub first_key: Option<crate::geometry::Key<Self>>,
    /// The closed shell that bounds the solid from outside.
    pub bounding: ShellKey,
    /// The closed shells of the voids inside the solid.
    pub voids: std::sync::Arc<[ShellKey]>,
    /// The placement that takes the body's frame, which its records are in, into the part's frame.
    pub placement: Isometry<golf_spaces::Body, golf_spaces::Part, 3>,
    /// The body's colour, or `None` when none was given.
    pub colour: Option<Colour>,
    /// Largest absolute local coordinate of a vertex or translation among all shells.
    pub(crate) coordinate_limit_local: f64,
}

impl Body {
    /// The bounding shell, then each void shell.
    pub fn shells(&self) -> impl Iterator<Item = ShellKey> + '_ {
        std::iter::once(self.bounding).chain(self.voids.iter().copied())
    }
}

impl crate::geometry::Keyed for Body {
    type Kind = Self;
}
