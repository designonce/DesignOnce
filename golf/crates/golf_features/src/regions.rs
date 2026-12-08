/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use golf_core::geometry::Dihedral;
use golf_core::geometry::EdgeKey;
use golf_core::geometry::FaceKey;
use golf_core::part::Part;

use crate::Join;
use crate::RegionClass;
use crate::Skipped;
use crate::classes::classes;
use crate::components::components;

/// How sharply, in 1/mm, two tangent faces may bend together across an edge and still count as
/// level there: a bend of radius 10 m.
pub const FLAT_BEND: f64 = 1e-4;

/// Faces joined across edges that do not stand out from the material.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// In key order.
    pub faces: Vec<FaceKey>,
    /// What the faces together are: a fillet, a chamfer, both or neither.
    pub classes: Vec<RegionClass>,
}

/// Two regions that meet, and the edges where they meet.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionLink {
    /// Places in [`Regions::regions`], the lower first.
    pub regions: [usize; 2],
    /// In key order.
    pub edges: Vec<EdgeKey>,
}

/// A part's faces cut into regions at the edges that stand out from the material.
#[derive(Clone, Debug, PartialEq)]
pub struct Regions {
    /// Every face is in one, and they come in the order of their first faces.
    pub regions: Vec<Region>,
    /// In the order of their regions.
    pub links: Vec<RegionLink>,
}

impl Regions {
    /// The edges where the region meets others, in key order.
    pub fn rim(&self, region: usize) -> Vec<EdgeKey> {
        let mut rim = self
            .neighbors(region)
            .flat_map(|(_, edges)| edges.iter().copied())
            .collect::<Vec<_>>();
        rim.sort();
        rim
    }

    /// Each region that meets `region`, with the edges where they meet, in the order of the
    /// links.
    pub fn neighbors(&self, region: usize) -> impl Iterator<Item = (usize, &[EdgeKey])> + '_ {
        self.links
            .iter()
            .filter_map(move |link| match link.regions {
                [a, b] if a == region => Some((b, link.edges.as_slice())),
                [a, b] if b == region => Some((a, link.edges.as_slice())),
                _ => None,
            })
    }
}

pub(crate) fn joins_bend((min, max): (f64, f64)) -> bool {
    max > FLAT_BEND || min >= -FLAT_BEND
}

/// Whether the two faces of a join are in one region across it. They are where it is concave along
/// any part, or smooth with the faces not bending away from their normals together.
pub(crate) fn joins_region(join: &Join) -> bool {
    match join.dihedral {
        Dihedral::Concave { .. } | Dihedral::Variable { .. } => true,
        Dihedral::Convex { .. } => false,
        Dihedral::Smooth => join.bend.is_some_and(joins_bend),
    }
}

pub(crate) fn regions(
    part: &Part,
    joins: &BTreeMap<EdgeKey, Join>,
    skipped: &mut Vec<Skipped>,
) -> Regions {
    let faces = part.faces().map(|(key, _)| key).collect::<Vec<_>>();
    let groups = components(
        faces.iter().copied(),
        joins
            .values()
            .filter(|join| joins_region(join))
            .map(|join| (join.faces[0], join.faces[1])),
    );
    let owner = groups
        .iter()
        .enumerate()
        .flat_map(|(region, faces)| faces.iter().map(move |&face| (face, region)))
        .collect::<BTreeMap<_, _>>();
    let links = joins
        .iter()
        .filter(|(_, join)| !joins_region(join))
        .filter_map(|(&edge, join)| {
            let (a, b) = (owner.get(&join.faces[0])?, owner.get(&join.faces[1])?);
            (a != b).then(|| ([*a.min(b), *a.max(b)], edge))
        })
        .fold(
            BTreeMap::<[usize; 2], Vec<EdgeKey>>::new(),
            |mut links, (regions, edge)| {
                links.entry(regions).or_default().push(edge);
                links
            },
        )
        .into_iter()
        .map(|(regions, edges)| RegionLink { regions, edges })
        .collect::<Vec<_>>();
    let regions = groups
        .into_iter()
        .map(|faces| Region {
            classes: classes(part, &faces, joins, skipped),
            faces,
        })
        .collect();
    Regions { regions, links }
}
