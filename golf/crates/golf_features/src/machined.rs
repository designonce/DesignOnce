/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_core::geometry::FaceKey;
use golf_core::part::Part;

use crate::Approaches;
use crate::Blend;
use crate::Chamfer;
use crate::FilletChain;
use crate::Groups;
use crate::Hints;
use crate::Hole;
use crate::Pocket;
use crate::SharpCorner;
use crate::Skipped;
use crate::ThinWall;
use crate::Thread;
use crate::ThreadKind;
use crate::blends::blends;
use crate::classes::chamfers;
use crate::corners::sharp_corners;
use crate::fillets::fillet_chains;
use crate::holes::holes;
use crate::neighbor_components;
use crate::pockets::pockets;
use crate::thin::thin_walls;
use crate::threads::threads;

/// Features a part's faces make that a machine would cut.
#[derive(Clone, Debug, PartialEq)]
pub struct Machined {
    /// The threads, modelled and cosmetic, in the order of their least face keys.
    pub threads: Vec<Thread>,
    /// In the order of their coaxial groups, then of their lowest points along each group's axis.
    pub holes: Vec<Hole>,
    /// In the order of their regions.
    pub pockets: Vec<Pocket>,
    /// Chains of fillet faces joined across smooth edges, in the order of their first faces.
    pub fillets: Vec<FilletChain>,
    /// Bands of chamfer faces, in the order of their first faces.
    pub chamfers: Vec<Chamfer>,
    /// Connected groups of fillet chains, chamfers, and joining corner or chamfer patches, in the
    /// order of their first faces.
    pub blends: Vec<Blend>,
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
        let mut machined = Self::build_without_occlusion(part, hints, groups);
        machined.find_occluded(part, approaches);
        machined
    }

    /// The machined features supported by topology, surfaces and hole entry and exit rays.
    pub fn build_without_occlusion(part: &Part, hints: &Hints, groups: &Groups) -> Self {
        let mut skipped = Vec::new();
        let threads = threads(part, &mut skipped);
        // A cosmetic thread's cylinder is still a hole's bore.
        let modelled = threads
            .iter()
            .filter(|thread| thread.kind == ThreadKind::Modelled)
            .cloned()
            .collect::<Vec<_>>();
        let mut holes = holes(part, &groups.coaxial, &modelled, &mut skipped);
        for hole in &mut holes {
            let faces = hole.faces();
            hole.thread = threads.iter().position(|thread| {
                thread.kind == ThreadKind::Cosmetic && thread.faces().any(|f| faces.contains(&f))
            });
        }
        let pockets = pockets(part, &groups.regions, &holes, &threads);
        let fillets = fillet_chains(part, hints, &mut skipped);
        let chamfers = chamfers(part, &hints.joins, &mut skipped);
        let blends = blends(part, hints, &fillets, &chamfers, &mut skipped);
        let thin = thin_walls(part, &threads, &mut skipped);
        Self {
            occluded: Vec::new(),
            sharp_corners: sharp_corners(part, hints),
            thin_walls: thin,
            threads,
            holes,
            pockets,
            fillets,
            chamfers,
            blends,
            skipped,
        }
    }

    /// Populates the occluded regions and appends diagnostics from grouping their faces.
    /// Returns whether every occluded face could be grouped.
    pub fn find_occluded(&mut self, part: &Part, approaches: &Approaches) -> bool {
        self.group_occluded(part, approaches.seen_from_none(part))
    }

    fn group_occluded(&mut self, part: &Part, faces: impl IntoIterator<Item = FaceKey>) -> bool {
        let mut skipped = Vec::new();
        self.occluded = neighbor_components(part, faces, &mut skipped);
        let complete = skipped.is_empty();
        self.skipped.extend(skipped);
        complete
    }
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Entity;

    use super::*;
    use crate::FeatureError;

    #[test]
    fn an_existing_skip_cannot_hide_a_failed_occlusion_grouping() {
        let part = golf_ops::cuboid(4., 3., 2.).expect("a block").0;
        let hints = Hints::build(&part);
        let groups = Groups::build(&part, &hints);
        let mut found = Machined::build_without_occlusion(&part, &hints, &groups);
        let missing = FaceKey::from_parts(100, 1).expect("a well-formed key absent from the block");
        found
            .skipped
            .push((missing, FeatureError::NoPointInside).into());

        assert!(!found.group_occluded(&part, [missing]));
        assert_eq!(found.skipped.len(), 2);
        assert_eq!(found.skipped[1].entity, Entity::Face(missing));
        assert!(matches!(found.skipped[1].error, FeatureError::Access(_)));
    }
}
