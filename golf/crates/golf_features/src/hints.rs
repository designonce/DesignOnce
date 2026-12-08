/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use golf_core::geometry::EdgeKey;
use golf_core::part::Part;

use crate::Fillet;
use crate::Join;
use crate::OffsetPair;
use crate::Skipped;
use crate::fillets::fillets;
use crate::joins::joins;
use crate::offsets::offset_pairs;

/// What single edges and faces of a part are.
#[derive(Clone, Debug, PartialEq)]
pub struct Hints {
    /// Each edge between exactly two faces, with how they meet.
    pub joins: BTreeMap<EdgeKey, Join>,
    /// The fillet faces that bend inwards, in face key order.
    pub concave_fillets: Vec<Fillet>,
    /// The fillet faces that bend outwards, in face key order.
    pub convex_fillets: Vec<Fillet>,
    /// The pairs of faces a constant distance apart.
    pub offset_pairs: Vec<OffsetPair>,
    /// The faces and edges no hint could be found for, in the order they were met.
    pub skipped: Vec<Skipped>,
}

impl Hints {
    /// The hints of `part`. A face or edge that cannot be judged is in
    /// [`skipped`](Self::skipped).
    pub fn build(part: &Part) -> Self {
        let (joins, mut skipped) = joins(part);
        let (concave_fillets, convex_fillets) = fillets(part, &mut skipped);
        let offset_pairs = offset_pairs(part, &mut skipped);
        Self {
            joins,
            concave_fillets,
            convex_fillets,
            offset_pairs,
            skipped,
        }
    }

    /// The edges concave along any part of them, in key order.
    pub fn concave_edges(&self) -> impl Iterator<Item = EdgeKey> + '_ {
        self.edges(|join| join.dihedral.any_concave())
    }

    /// The edges convex along any part of them, in key order.
    pub fn convex_edges(&self) -> impl Iterator<Item = EdgeKey> + '_ {
        self.edges(|join| join.dihedral.any_convex())
    }

    /// The edges whose faces meet smoothly, in key order.
    pub fn smooth_edges(&self) -> impl Iterator<Item = EdgeKey> + '_ {
        self.edges(|join| join.dihedral.is_smooth())
    }

    fn edges<'a>(
        &'a self,
        keep: impl Fn(&Join) -> bool + 'a,
    ) -> impl Iterator<Item = EdgeKey> + 'a {
        self.joins
            .iter()
            .filter(move |(_, join)| keep(join))
            .map(|(&edge, _)| edge)
    }
}
