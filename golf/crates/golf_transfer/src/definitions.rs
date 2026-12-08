/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use serde::Deserialize;
use serde::Serialize;

use crate::Colour;
use crate::Error;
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
}

/// An assembly a script defines once and can place many times.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssemblyDefinition {
    /// The assembly's name.
    pub name: String,
    /// What the assembly places, in order.
    pub children: Vec<PlacementRecord>,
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
    /// [`Error::Invalid`] for a broken rule, and the errors of [`Transform::to_kernel`].
    pub fn validate(&self, parts: usize) -> Result<(), Error> {
        let count = self.assemblies.len();
        if parts > Self::MAX_OCCURRENCES
            || count > Self::MAX_OCCURRENCES
            || self.roots.len() > Self::MAX_OCCURRENCES
        {
            return Err(Error::Invalid("too many assembly definitions or roots"));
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
                Definition::Assembly(index) if index < count => Ok(()),
                _ => Err(Error::Invalid(
                    "assembly placement refers to a missing definition",
                )),
            }
        };
        let add = |size: &mut usize, n: usize| {
            *size = size
                .checked_add(n)
                .filter(|&sum| sum <= Self::MAX_OCCURRENCES)
                .ok_or(Error::Invalid("assembly occurrence limit exceeded"))?;
            Ok::<_, Error>(())
        };
        let mut edges = 0;
        for (index, assembly) in self.assemblies.iter().enumerate() {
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
                    return Err(Error::Invalid("assembly nesting limit exceeded"));
                }
                pending[parent] -= 1;
                if pending[parent] == 0 {
                    ready.push(parent);
                }
            }
        }
        if visited != count {
            return Err(Error::Invalid("assembly definitions contain a cycle"));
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
    /// Checks that [`layout`](Self::layout), when the model has one, is valid and expands to the
    /// model's assembly tree and [`script_uses`](Self::script_uses): the same nodes, leaves, names,
    /// placements and colours, in the same order.
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when they differ, a part version is listed twice, or the tree has
    /// removed leaves; and the errors of [`AssemblyLayout::validate`].
    pub fn validate_layout(&self) -> Result<(), Error> {
        use std::collections::HashMap;
        use std::collections::HashSet;

        use crate::Child;
        use crate::LeafId;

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
            return Err(Error::Invalid("duplicate authored part version"));
        }
        if !self.assembly.retired.is_empty() {
            return Err(Error::Invalid("native leaf history in an authored model"));
        }
        let invalid = || Error::Invalid("assembly layout differs from its occurrence tree");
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
        if root.placement != Transform::default() || root.colour.is_some() {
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
                        if node.name != *row.name.as_ref().unwrap_or(&definition.name)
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
                        if member.part != part.ownership.part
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
                        for (owner, first) in part.ownership.owners() {
                            let leaf_id = LeafId::Script(scope, first);
                            if children.next() != Some(&Child::Leaf(leaf_id)) {
                                return Err(invalid());
                            }
                            let leaf = leaves.get(&leaf_id).ok_or_else(invalid)?;
                            if leaf.owner != owner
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
