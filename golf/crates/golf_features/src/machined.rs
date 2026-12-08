/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::FaceKey;
use golf_core::part::Part;

use crate::Approaches;
use crate::Groups;
use crate::Hints;
use crate::Hole;
use crate::Pocket;
use crate::SharpCorner;
use crate::Skipped;
use crate::ThinWall;
use crate::Thread;
use crate::corners::sharp_corners;
use crate::holes::holes;
use crate::neighbor_components;
use crate::pockets::pockets;
use crate::thin::thin_walls;
use crate::threads::threads;

/// Features a part's faces make that a machine would cut.
#[derive(Clone, Debug, PartialEq)]
pub struct Machined {
    /// The modelled threads, in the order of their larger chains' first cylinders.
    pub threads: Vec<Thread>,
    /// In the order of their coaxial groups, then of their lowest points along each group's axis.
    pub holes: Vec<Hole>,
    /// In the order of their regions.
    pub pockets: Vec<Pocket>,
    /// Faces neighbouring one another that no approach sees, in the order of their first faces,
    /// each in key order.
    pub occluded: Vec<Vec<FaceKey>>,
    /// Inside corners no round tool reaches, in the order of their first faces.
    pub sharp_corners: Vec<SharpCorner>,
    /// Pairs of faces with material between them nearer each other than
    /// [`THIN_WALL`](crate::THIN_WALL), in key order of their faces.
    pub thin_walls: Vec<ThinWall>,
    /// The faces no feature could be judged for, in the order they were met.
    pub skipped: Vec<Skipped>,
}

impl Machined {
    /// The machined features of `part`, from its hints, groups and approaches.
    pub fn build(part: &Part, hints: &Hints, groups: &Groups, approaches: &Approaches) -> Self {
        let mut skipped = Vec::new();
        let threads = threads(part, &mut skipped);
        let holes = holes(part, &groups.coaxial, &threads, &mut skipped);
        let pockets = pockets(part, &groups.regions, &holes, &threads);
        let thin = thin_walls(part, &threads, &mut skipped);
        let occluded = neighbor_components(part, approaches.seen_from_none(part), &mut skipped);
        Self {
            occluded,
            sharp_corners: sharp_corners(part, hints),
            thin_walls: thin,
            threads,
            holes,
            pockets,
            skipped,
        }
    }
}
