/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use serde::Deserialize;
use serde::Serialize;

use crate::Colour;
use crate::Error;
use crate::TreeError;
use crate::geometry::Transform;

/// What a [`PlacementRecord`] places: a part or an assembly definition, by index.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Definition {
    /// A part, by its index in [`Model::parts`](crate::Model::parts).
    Part(usize),
    /// An assembly definition, by its index in [`AssemblyLayout::assemblies`].
    Assembly(usize),
}

/// One placement of a part or an assembly definition in a scripted model's layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacementRecord {
    /// What is placed.
    pub target: Definition,
    /// Where it is placed in its parent's frame.
    pub location: Transform,
    /// The name of this placement, in place of the definition's or part's own.
    pub name: Option<String>,
    /// The colour of this placement, where it has one.
    pub colour: Option<Colour>,
    /// The bodies of the placed part this placement places, where it places chosen bodies rather
    /// than the part's product: what each became, possibly none. Only a saved model holds them; a
    /// transfer file gives the owners each use places instead.
    pub bodies: Option<Vec<ChosenBody>>,
    /// The durable identity of this placement within its assembly.
    pub occurrence_id: crate::OccurrenceId,
}

/// A body handle saved with a placement: the part version it was read from, its key there, its
/// identity in the part's history, which edits that continue it keep, and the identity it was
/// first given out as, which names it in parts restored from an earlier save.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChosenBody {
    /// The part version the body was read from.
    pub read_at: crate::PartRevision,
    /// The body's key in that version.
    pub key: crate::Id,
    /// The body's identity in the part's history.
    pub tracked: u64,
    /// The part version that first gave the body out, before any save.
    pub origin: crate::PartRevision,
    /// The body's identity there.
    pub origin_tracked: u64,
}

/// An assembly a script defines once and can place many times.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssemblyDefinition {
    /// The assembly's name.
    pub name: String,
    /// What the assembly places, in order.
    pub children: Vec<PlacementRecord>,
    /// The assembly identity when this definition is used as an explicit root.
    pub occurrence_id: crate::OccurrenceId,
}

/// The assembly definitions of a scripted model, and what its root places. Expanding it gives the
/// model's assembly tree, with one node per placed assembly and one leaf per body, sheet or
/// wireframe of each placed part.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AssemblyLayout {
    /// The assembly definitions.
    pub assemblies: Vec<AssemblyDefinition>,
    /// What the root places, in order.
    pub roots: Vec<PlacementRecord>,
    /// The identity of the root that contains the root placements.
    pub occurrence_id: crate::OccurrenceId,
    /// The name of the root assembly.
    pub name: String,
}

impl AssemblyLayout {
    /// The most parts, definitions, root placements or placed parts a layout may have, counted
    /// after it is expanded. A design value, not a measured limit.
    pub const MAX_OCCURRENCES: usize = 1_000_000;
    /// The most levels of assembly definitions inside each other a layout may have.
    pub const MAX_DEPTH: usize = 256;

    /// Checks that every placement is rigid, has a colour from 0 to 1, and names one of `parts`
    /// parts or a definition, that no definition contains itself, and that the expanded layout is
    /// within [`MAX_OCCURRENCES`](Self::MAX_OCCURRENCES) and [`MAX_DEPTH`](Self::MAX_DEPTH).
    ///
    /// # Errors
    ///
    /// [`Error::Tree`] for a broken rule, and the errors of [`Transform::to_kernel`].
    pub fn validate(&self, parts: usize) -> Result<(), Error> {
        let count = self.assemblies.len();
        if parts > Self::MAX_OCCURRENCES
            || count > Self::MAX_OCCURRENCES
            || self.roots.len() > Self::MAX_OCCURRENCES
        {
            return Err(Error::Tree(TreeError::TooManyDefinitions));
        }
        let mut parents = vec![Vec::new(); count];
        let mut pending = vec![0usize; count];
        let mut sizes = vec![1usize; count];
        let mut depths = vec![1usize; count];
        let validate = |placement: &PlacementRecord| {
            placement.location.to_kernel()?;
            placement.colour.map(|c| c.to_kernel()).transpose()?;
            match placement.target {
                Definition::Part(index) if index < parts => Ok(()),
                Definition::Assembly(_) if placement.bodies.is_some() => {
                    Err(Error::Tree(TreeError::ChosenBodiesOfAssembly))
                }
                Definition::Assembly(index) if index < count => Ok(()),
                _ => Err(Error::Tree(TreeError::MissingDefinition)),
            }
        };
        let add = |size: &mut usize, n: usize| {
            *size = size
                .checked_add(n)
                .filter(|&sum| sum <= Self::MAX_OCCURRENCES)
                .ok_or(Error::Tree(TreeError::OccurrenceLimit))?;
            Ok::<_, Error>(())
        };
        let check_siblings = |placements: &[PlacementRecord]| {
            let mut seen = std::collections::HashSet::new();
            if placements.iter().all(|row| seen.insert(row.occurrence_id)) {
                Ok(())
            } else {
                Err(Error::Tree(TreeError::OccurrenceIdentity))
            }
        };
        check_siblings(&self.roots)?;
        let mut edges = 0;
        for (index, assembly) in self.assemblies.iter().enumerate() {
            check_siblings(&assembly.children)?;
            add(&mut edges, assembly.children.len())?;
            for child in &assembly.children {
                validate(child)?;
                match child.target {
                    Definition::Assembly(n) => {
                        parents[n].push(index);
                        pending[index] += 1;
                    }
                    Definition::Part(_) => add(&mut sizes[index], 1)?,
                }
            }
        }
        let mut ready: Vec<_> = (0..count).filter(|&i| pending[i] == 0).collect();
        let mut visited = 0;
        while let Some(child) = ready.pop() {
            visited += 1;
            let size = sizes[child];
            for &parent in &parents[child] {
                add(&mut sizes[parent], size)?;
                depths[parent] = depths[parent].max(depths[child] + 1);
                if depths[parent] > Self::MAX_DEPTH {
                    return Err(Error::Tree(TreeError::NestingLimit));
                }
                pending[parent] -= 1;
                if pending[parent] == 0 {
                    ready.push(parent);
                }
            }
        }
        if visited != count {
            return Err(Error::Tree(TreeError::DefinitionCycle));
        }
        let mut displayed = 0;
        self.roots.iter().try_for_each(|root| {
            validate(root)?;
            add(
                &mut displayed,
                match root.target {
                    Definition::Assembly(index) => sizes[index],
                    Definition::Part(_) => 1,
                },
            )
        })
    }
}

impl crate::Model {
    fn validate_chosen_owners(&self) -> Result<(), Error> {
        let parts: std::collections::HashMap<_, _> = self
            .parts
            .iter()
            .map(|part| (part.ownership.part, &part.ownership))
            .collect();
        let products = self
            .parts
            .iter()
            .filter_map(|part| Some((part.ownership.part, part.ownership.product.as_ref()?)));
        let uses = self
            .script_uses
            .iter()
            .flatten()
            .filter_map(|member| Some((member.part, member.owners.as_ref()?)));
        let refused = products.chain(uses).any(|(part, chosen)| {
            !parts
                .get(&part)
                .is_some_and(|ownership| ownership.is_chosen(chosen))
        });
        if refused {
            return Err(Error::Records(crate::RecordError::ChosenOwner));
        }
        Ok(())
    }

    /// Checks that each part's product and each script use's owners are owners of the part, and
    /// that
    /// [`layout`](Self::layout), when the model has one, is valid and expands to the
    /// model's assembly tree and [`script_uses`](Self::script_uses): the same nodes, leaves, names,
    /// placements and colours, in the same order.
    ///
    /// # Errors
    ///
    /// [`Error::Tree`] when they differ, a part version is listed twice, or the tree has
    /// removed leaves; [`RecordError::ChosenOwner`](crate::RecordError::ChosenOwner) where a
    /// product or script use names an owner its part lacks, twice or out of order; and the errors of
    /// [`AssemblyLayout::validate`].
    pub fn validate_layout(&self) -> Result<(), Error> {
        use std::collections::HashMap;
        use std::collections::HashSet;

        use crate::Child;
        use crate::LeafId;

        self.validate_chosen_owners()?;
        self.assembly
            .validate_occurrences(self.script_uses.as_deref())?;
        let Some(layout) = &self.layout else {
            return Ok(());
        };
        layout.validate(self.parts.len())?;
        let mut versions = HashSet::new();
        if !self
            .parts
            .iter()
            .all(|part| versions.insert(part.ownership.part))
        {
            return Err(Error::Tree(TreeError::RepeatedAuthoredPart));
        }
        if !self.assembly.retired.is_empty() {
            return Err(Error::Tree(TreeError::NativeHistory));
        }
        let invalid = || Error::Tree(TreeError::LayoutMismatch);
        if layout
            .assemblies
            .iter()
            .flat_map(|a| &a.children)
            .chain(&layout.roots)
            .any(|row| row.bodies.is_some())
        {
            return Err(invalid());
        }
        let uses = self.script_uses.as_deref().ok_or_else(invalid)?;
        let nodes: HashMap<_, _> = self.assembly.nodes.iter().map(|n| (n.id, n)).collect();
        let leaves: HashMap<_, _> = self.assembly.leaves.iter().map(|l| (l.id, l)).collect();
        let slots: HashMap<_, _> = uses
            .iter()
            .enumerate()
            .map(|(i, u)| ((u.parent, u.position), (i, u)))
            .collect();
        if nodes.len() != self.assembly.nodes.len()
            || leaves.len() != self.assembly.leaves.len()
            || slots.len() != uses.len()
        {
            return Err(invalid());
        }
        let root = nodes.get(&self.assembly.root).ok_or_else(invalid)?;
        if root.placement != Transform::default()
            || root.colour.is_some()
            || root.occurrence_id != layout.occurrence_id
            || root.name != layout.name
        {
            return Err(invalid());
        }
        let mut seen = HashSet::new();
        let mut visited_uses = 0;
        let mut visited_leaves = 0;
        let mut stack = vec![(root.id, layout.roots.as_slice())];
        while let Some((id, placements)) = stack.pop() {
            if !seen.insert(id) {
                return Err(invalid());
            }
            let mut children = nodes.get(&id).ok_or_else(invalid)?.children.iter();
            for (position, row) in placements.iter().enumerate() {
                match row.target {
                    Definition::Assembly(index) => {
                        let Some(Child::Node(child)) = children.next() else {
                            return Err(invalid());
                        };
                        let node = nodes.get(child).ok_or_else(invalid)?;
                        let definition = &layout.assemblies[index];
                        if node.occurrence_id != row.occurrence_id
                            || node.name != *row.name.as_ref().unwrap_or(&definition.name)
                            || node.placement != row.location
                            || node.colour != row.colour
                        {
                            return Err(invalid());
                        }
                        stack.push((node.id, &definition.children));
                    }
                    Definition::Part(index) => {
                        let (scope, member) = slots
                            .get(&(id, u32::try_from(position)?))
                            .ok_or_else(invalid)?;
                        let part = &self.parts[index];
                        if member.occurrence_id != row.occurrence_id
                            || member.part != part.ownership.part
                            || member.location != row.location
                            || member.name != row.name
                            || member.colour != row.colour
                        {
                            return Err(invalid());
                        }
                        let name = row
                            .name
                            .as_ref()
                            .or(part.name.as_ref())
                            .unwrap_or(&member.fallback_name);
                        let scope = u32::try_from(*scope)?;
                        let placed = match &member.owners {
                            Some(chosen) => part.ownership.chosen(chosen),
                            None => part.ownership.product_owners(),
                        };
                        for (owner, first) in placed {
                            let leaf_id = LeafId::Script(scope, first);
                            if children.next() != Some(&Child::Leaf(leaf_id)) {
                                return Err(invalid());
                            }
                            let leaf = leaves.get(&leaf_id).ok_or_else(invalid)?;
                            if leaf.occurrence_id != member.occurrence_id
                                || leaf.owner != owner
                                || leaf.part != member.part
                                || leaf.name != *name
                                || leaf.placement != member.location
                                || leaf.colour != member.colour
                            {
                                return Err(invalid());
                            }
                            visited_leaves += 1;
                        }
                        visited_uses += 1;
                    }
                }
            }
            if children.next().is_some() {
                return Err(invalid());
            }
        }
        if seen.len() != nodes.len() || visited_uses != uses.len() || visited_leaves != leaves.len()
        {
            return Err(invalid());
        }
        Ok(())
    }
}
