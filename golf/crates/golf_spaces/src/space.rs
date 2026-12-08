/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use core::fmt::Debug;

/// A coordinate space of dimension `N`. Implementors are markers with no data.
pub trait Space<const N: usize>: 'static + Copy + Debug + Send + Sync {}

macro_rules! space {
    ($(#[$doc:meta])* $name:ident: $($n:literal),+) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub struct $name;
        $(impl Space<$n> for $name {})+
    };
}

space!(
    /// An assembly's frame.
    World: 3
);
space!(
    /// A part's own frame.
    Part: 3
);
space!(
    /// A body's own frame.
    Body: 3
);
space!(
    /// A curve's or surface's standard position.
    Local: 2, 3
);
space!(
    /// Surface parameters, about a millimetre per unit.
    UVmm: 2
);
space!(
    /// Surface parameters normalised over a box, 0 to 1.
    UV01: 2
);
space!(
    /// A sketch's coordinates: a plane's, or a surface's UVmm.
    Sketch: 2, 3
);
