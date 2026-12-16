/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use golf_core::part::Owner;
use golf_core::part::Part;
use golf_core::part::PartKey;
use golf_core::part::VertexKey;
use golf_ops::PoseMatcher;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;

use super::DefinitionError;
use crate::ComparisonDefinitions;

/// One owner of a stored part, in its own coordinates.
pub(super) struct OwnerPart {
    /// The owner alone, at the identity placement.
    pub local: Arc<Part>,
    pub owner: Owner,
    /// Owner-local to part-local.
    pub frame: Rigid<Isometry3>,
    /// The vertices of `local` and the edges joining them.
    pub vertices: Vec<(VertexKey, Point3)>,
    pub edges: Vec<[VertexKey; 2]>,
    /// Part-local bounds of the owner: minimum and maximum corners.
    pub bounds: Option<[Point3; 2]>,
}

/// The distinct owners of one side, each prepared once however many definitions select it.
pub(super) struct SideOwners {
    pub owners: Vec<OwnerPart>,
    /// For each definition, its owners' indices in selection order.
    pub definition_owners: Vec<Vec<usize>>,
}

impl SideOwners {
    /// Prepares the owners of every definition, or only of those in `only`; the others get no
    /// owners.
    pub fn new(
        definitions: &ComparisonDefinitions,
        only: Option<&BTreeSet<usize>>,
    ) -> Result<Self, DefinitionError> {
        let mut by_key = BTreeMap::<(PartKey, Owner), usize>::new();
        let mut owners = Vec::new();
        let definition_owners = definitions
            .definitions()
            .iter()
            .enumerate()
            .map(|(index, definition)| {
                let wanted = only.is_none_or(|only| only.contains(&index));
                definition
                    .owners
                    .iter()
                    .filter(|_| wanted)
                    .map(|&owner| {
                        let key = (definition.part.key(), owner);
                        if let Some(&index) = by_key.get(&key) {
                            return Ok(index);
                        }
                        owners.push(owner_part(&definition.part, owner)?);
                        by_key.insert(key, owners.len() - 1);
                        Ok(owners.len() - 1)
                    })
                    .collect::<Result<Vec<_>, DefinitionError>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            owners,
            definition_owners,
        })
    }
}

fn owner_part(part: &Arc<Part>, owner: Owner) -> Result<OwnerPart, DefinitionError> {
    let placement = part
        .owner_placement(owner)
        .map_err(golf_ops::OpError::from)?;
    let identity = placement == golf_core::geometry::BodyPlacement::identity();
    let local = if identity && part.owners().nth(1).is_none() {
        part.clone()
    } else {
        let (mut local, revisions) = part
            .fork_owners(&[owner])
            .map_err(golf_ops::OpError::from)?;
        if !identity {
            local
                .edit(|op| {
                    let key = revisions
                        .owner(owner)?
                        .ok_or(golf_core::part::OperationError::Removed)?;
                    let mut batch = op.batch()?;
                    let owner = batch.owner(key)?;
                    batch.set_owner_placement(
                        owner,
                        golf_core::geometry::BodyPlacement::identity(),
                    )?;
                    batch.materialize()
                })
                .map_err(golf_ops::OpError::from)?;
        }
        Arc::new(local)
    };
    let frame = placement.rigid();
    let vertices = local
        .vertices()
        .map(|(key, vertex)| (key, vertex.point_local()))
        .collect::<Vec<_>>();
    let edges = local.edges().map(|(_, edge)| edge.ends()).collect();
    let bounds = local
        .bounds()
        .map_err(golf_ops::OpError::from)?
        .map(|b| corners([b.min, b.max]))
        .map(|points| around(points.into_iter().map(|p| frame * p)));
    Ok(OwnerPart {
        local,
        owner,
        frame,
        vertices,
        edges,
        bounds,
    })
}

pub(super) fn corners(b: [Point3; 2]) -> [Point3; 8] {
    std::array::from_fn(|i| {
        let pick = |axis: usize, lo: f64, hi: f64| if i >> axis & 1 == 0 { lo } else { hi };
        Point3::new(
            pick(0, b[0].x, b[1].x),
            pick(1, b[0].y, b[1].y),
            pick(2, b[0].z, b[1].z),
        )
    })
}

pub(super) fn around(points: impl Iterator<Item = Point3>) -> [Point3; 2] {
    points.fold(
        [
            Point3::splat(f64::INFINITY),
            Point3::splat(f64::NEG_INFINITY),
        ],
        |[lo, hi], p| [lo.min(p), hi.max(p)],
    )
}

/// The pose matchers of one side's owners. Freeform matchers are made only when a pair needs
/// them.
pub(super) struct Matchers<'a> {
    pub analytic: Vec<PoseMatcher<'a>>,
    freeform: Vec<OnceCell<PoseMatcher<'a>>>,
    parts: Vec<&'a Part>,
}

impl<'a> Matchers<'a> {
    pub fn new(owners: &'a SideOwners) -> Self {
        Self {
            analytic: owners
                .owners
                .iter()
                .map(|o| PoseMatcher::new(&o.local, false))
                .collect(),
            freeform: owners.owners.iter().map(|_| OnceCell::new()).collect(),
            parts: owners.owners.iter().map(|o| o.local.as_ref()).collect(),
        }
    }

    /// Whether the owner has no line, circle or ellipse that can fix a pose.
    pub fn needs_freeform(&self, owner: usize) -> bool {
        self.analytic[owner].preparation().prepared == 0
    }

    pub fn freeform(&self, owner: usize) -> &PoseMatcher<'a> {
        self.freeform[owner].get_or_init(|| PoseMatcher::new(self.parts[owner], true))
    }

    /// The matcher retrieval indexes: freeform only where the owner has no analytic edge.
    pub fn indexed(&self, owner: usize) -> &PoseMatcher<'a> {
        if self.needs_freeform(owner) {
            self.freeform(owner)
        } else {
            &self.analytic[owner]
        }
    }
}
