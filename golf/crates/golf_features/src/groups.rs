/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::part::Part;

use crate::CoaxialGroup;
use crate::DRAFT_TOLERANCE;
use crate::EdgeChain;
use crate::Hints;
use crate::OffsetGroup;
use crate::Regions;
use crate::Skipped;
use crate::SmoothComponent;
use crate::WALL_TOLERANCE;
use crate::WallLoop;
use crate::chains::chains;
use crate::coaxial::coaxial_groups;
use crate::offsets::offset_groups;
use crate::regions::regions;
use crate::smooth::smooth_components;
use crate::walls::wall_loops;

/// Sets of faces and edges of a part that belong together, found from its [`Hints`].
#[derive(Clone, Debug, PartialEq)]
pub struct Groups {
    /// The faces about one axis, in the order of their first faces.
    pub coaxial: Vec<CoaxialGroup>,
    /// The faces joined across smooth edges, in the order of their first faces.
    pub smooth_components: Vec<SmoothComponent>,
    /// Chains of the edges concave along any part of them.
    pub concave_chains: Vec<EdgeChain>,
    /// Chains of the edges convex along any part of them.
    pub convex_chains: Vec<EdgeChain>,
    /// The offset pairs of [`Hints::offset_pairs`] joined into groups of one separation.
    pub offset_groups: Vec<OffsetGroup>,
    /// The faces cut into regions at the edges that stand out from the material.
    pub regions: Regions,
    /// Made with [`WALL_TOLERANCE`].
    pub wall_loops: Vec<WallLoop>,
    /// Made with [`DRAFT_TOLERANCE`].
    pub draft_loops: Vec<WallLoop>,
    /// The faces no group could be judged for, in the order they were met.
    pub skipped: Vec<Skipped>,
}

impl Groups {
    /// The groups of `part`, from `hints`, its [`Hints`].
    pub fn build(part: &Part, hints: &Hints) -> Self {
        let mut skipped = Vec::new();
        let smooth_components = smooth_components(&hints.joins);
        Self {
            coaxial: coaxial_groups(part, &mut skipped),
            concave_chains: chains(part, hints.concave_edges()),
            convex_chains: chains(part, hints.convex_edges()),
            offset_groups: offset_groups(part, &hints.offset_pairs, &mut skipped),
            regions: regions(part, &hints.joins, &mut skipped),
            wall_loops: wall_loops(
                part,
                &smooth_components,
                &hints.joins,
                WALL_TOLERANCE,
                &mut skipped,
            ),
            draft_loops: wall_loops(
                part,
                &smooth_components,
                &hints.joins,
                DRAFT_TOLERANCE,
                &mut skipped,
            ),
            smooth_components,
            skipped,
        }
    }
}
