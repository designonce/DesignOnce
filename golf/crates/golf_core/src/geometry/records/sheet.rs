/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::typed::Isometry;

use crate::geometry::Colour;
use crate::geometry::ShellKey;

/// One connected face shell, open or closed, with no inside.
#[derive(Clone, Debug)]
pub struct Sheet {
    /// The first key of a revised sheet. A new sheet uses its own key.
    pub first_key: Option<crate::geometry::Key<Self>>,
    /// The shell.
    pub shell: ShellKey,
    /// The placement that takes the frame of the shell's records into the part's frame.
    pub placement: Isometry<golf_spaces::Body, golf_spaces::Part, 3>,
    /// The colour, or `None` when none was given.
    pub colour: Option<Colour>,
    /// Largest absolute local coordinate of a vertex or translation in the shell.
    pub(crate) coordinate_limit_local: f64,
}

impl crate::geometry::Keyed for Sheet {
    type Kind = Self;
}

/// One wire shell of connected edges, or one point shell of a single vertex.
#[derive(Clone, Debug)]
pub struct Wireframe {
    /// The first key of a revised wireframe. A new wireframe uses its own key.
    pub first_key: Option<crate::geometry::Key<Self>>,
    /// The shell.
    pub shell: ShellKey,
    /// The placement that takes the frame of the shell's records into the part's frame.
    pub placement: Isometry<golf_spaces::Body, golf_spaces::Part, 3>,
    /// The colour, or `None` when none was given.
    pub colour: Option<Colour>,
    /// Largest absolute local coordinate of a vertex or translation in the shell.
    pub(crate) coordinate_limit_local: f64,
}

impl crate::geometry::Keyed for Wireframe {
    type Kind = Self;
}
