/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::part as kernel;
use golf_spaces::typed::Isometry;

use crate::Assembly;
use crate::AssemblyNode;
use crate::AssemblyRead;
use crate::ChangeError;
use crate::Child;
use crate::Colour;
use crate::Error;
use crate::Id;
use crate::Leaf;
use crate::LeafId;
use crate::Part;
use crate::TreeError;
use crate::geometry::Transform;

impl Assembly {
    pub(crate) fn from_kernel(assembly: &kernel::Assembly) -> Result<Self, Error> {
        let root = assembly.root_key();
        let mut nodes = Vec::new();
        let mut leaves = Vec::new();
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            let node = assembly.assembly_node(id)?;
            let children = node
                .children()
                .iter()
                .map(|child| match *child {
                    kernel::Child::Node(key) => Ok(Child::Node(key.into())),
                    kernel::Child::Leaf(key) => {
                        let leaf = assembly.placed_body(key)?;
                        leaves.push(Leaf {
                            id: key.into(),
                            part: leaf.part.into(),
                            owner: leaf.owner.into(),
                            name: leaf.name.clone(),
                            placement: Transform::from_kernel(leaf.placement.rigid()),
                            colour: leaf.colour.map(Colour::from_kernel).transpose()?,
                            occurrence_id: assembly.leaf_occurrence(key)?,
                        });
                        Ok(Child::Leaf(key.into()))
                    }
                })
                .collect::<Result<_, Error>>()?;
            pending.extend(node.children().iter().rev().filter_map(|c| match c {
                kernel::Child::Node(key) => Some(*key),
                _ => None,
            }));
            nodes.push(AssemblyNode {
                id: id.into(),
                name: node.name.clone(),
                placement: Transform::from_kernel(node.placement.rigid()),
                colour: node.colour.map(Colour::from_kernel).transpose()?,
                children,
                occurrence_id: node.occurrence_id,
            });
        }
        nodes.sort_by_key(|row| row.id);
        leaves.sort_by_key(|row| row.id);
        let retired = assembly
            .retired_leaves()
            .map(|(old, new)| (old.into(), new.iter().copied().map(LeafId::from).collect()))
            .collect();
        Ok(Self {
            root: root.into(),
            nodes,
            leaves,
            retired,
        })
    }

    pub(crate) fn install(
        &self,
        parts: &[Part],
        rows: &[crate::read::ReadPart],
        result: &mut AssemblyRead,
    ) -> Result<(), Error> {
        self.validate_tables(parts, None)?;
        let parts = indexed(
            parts
                .iter()
                .zip(rows)
                .map(|(part, row)| (part.ownership.part, row)),
        )?;
        let mut nodes = indexed(self.nodes.iter().map(|node| (node.id, node)))?;
        let mut leaves: HashMap<_, _> = self.leaves.iter().map(|leaf| (leaf.id, leaf)).collect();
        if leaves.len() != self.leaves.len() {
            return Err(Error::Tree(TreeError::Leaf));
        }
        let root = result.assembly.root_key();
        let mut pending = vec![(None, Child::Node(self.root))];
        while let Some((parent, child)) = pending.pop() {
            match child {
                Child::Node(id) => {
                    let row = nodes.remove(&id).ok_or(Error::Tree(TreeError::Node))?;
                    let pose = Isometry::from_rigid(row.placement.to_kernel()?);
                    let colour = row.colour.map(Colour::to_kernel).transpose()?;
                    let key = match parent {
                        Some(parent) => {
                            result
                                .assembly
                                .add_node(parent, row.name.clone(), pose, colour)?
                        }
                        None => {
                            result.assembly.set_node_metadata(
                                root,
                                row.name.clone(),
                                pose,
                                colour,
                            )?;
                            root
                        }
                    };
                    result
                        .assembly
                        .set_node_occurrence(key, row.occurrence_id)?;
                    pending.extend(row.children.iter().rev().map(|child| (Some(key), *child)));
                }
                Child::Leaf(id) => {
                    let parent = parent.ok_or(Error::Tree(TreeError::LeafOutsideNode))?;
                    let leaf = leaves.remove(&id).ok_or(Error::Tree(TreeError::Leaf))?;
                    let part = parts
                        .get(&leaf.part)
                        .ok_or(Error::Tree(TreeError::MissingLeafPart))?;
                    let owner = *part
                        .owners
                        .get(&leaf.owner)
                        .ok_or(Error::Tree(TreeError::MissingLeafOwner))?;
                    let row = kernel::PlacedBody {
                        part: part.part.key(),
                        owner,
                        name: leaf.name.clone(),
                        placement: Isometry::from_rigid(leaf.placement.to_kernel()?),
                        colour: leaf.colour.map(Colour::to_kernel).transpose()?,
                    };
                    let key = match id {
                        LeafId::Assembly(_) => {
                            let key = leaf_key(id)?;
                            result.assembly.install_leaf(parent, key, row)?;
                            key
                        }
                        LeafId::Script(..) => result.assembly.place_body(parent, row)?,
                    };
                    result
                        .assembly
                        .set_leaf_occurrence(key, leaf.occurrence_id)?;
                    result.maps.insert(key, part.owner_map(owner)?);
                    result.leaves.insert(id, key);
                }
            }
        }
        if !nodes.is_empty() || !leaves.is_empty() {
            return Err(Error::Tree(TreeError::Unreachable));
        }
        result.assembly.install_retired_leaves(
            self.retired
                .iter()
                .map(|(old, next)| {
                    Ok((
                        leaf_key(*old)?,
                        next.iter()
                            .copied()
                            .map(leaf_key)
                            .collect::<Result<_, Error>>()?,
                    ))
                })
                .collect::<Result<_, Error>>()?,
        )?;
        Ok(())
    }
}

fn leaf_key(key: LeafId) -> Result<kernel::LeafKey, Error> {
    if let LeafId::Assembly(id) = key
        && id.index > 0
        && id.index < u32::MAX
        && id.version % 2 == 1
    {
        kernel::LeafKey::from_parts(id.index, id.version).ok_or(Error::Tree(TreeError::LeafId))
    } else {
        Err(Error::Tree(TreeError::LeafId))
    }
}

/// A key a table of an assembly file indexes its rows by.
trait RowKey: Copy + Eq + std::hash::Hash {
    /// Whether the kernel could have given out the key.
    fn valid(self) -> bool;
}

impl RowKey for Id {
    fn valid(self) -> bool {
        self.index != u32::MAX && !self.version.is_multiple_of(2)
    }
}

impl RowKey for crate::PartRevision {
    fn valid(self) -> bool {
        self.0.part() != 0 && self.0.version() != 0
    }
}

fn indexed<K: RowKey, T>(rows: impl IntoIterator<Item = (K, T)>) -> Result<HashMap<K, T>, Error> {
    let mut out = HashMap::new();
    for (key, value) in rows {
        if !key.valid() || out.insert(key, value).is_some() {
            return Err(Error::Tree(TreeError::AssemblyId));
        }
    }
    Ok(out)
}

impl crate::PartVersions {
    /// Follows every source body to the target and checks the identifiers issued by each step.
    pub(crate) fn terminal(
        &self,
        owner: &crate::Ownership,
        target: &crate::Ownership,
    ) -> Result<Vec<(crate::OwnerId, Vec<crate::OwnerId>)>, Error> {
        let mut terminal: Vec<_> = owner.owners().map(|(id, _)| (id, vec![id])).collect();
        if self.steps.is_empty() {
            return Err(Error::Change(ChangeError::MissingSuccessorStep));
        }
        for step in &self.steps {
            let rules: std::collections::BTreeMap<_, _> = step
                .successors
                .iter()
                .map(|(id, next)| (*id, next))
                .collect();
            let active: std::collections::BTreeSet<_> = terminal
                .iter()
                .flat_map(|(_, next)| next.iter().copied())
                .collect();
            let created: std::collections::BTreeSet<_> = rules
                .values()
                .flat_map(|v| v.iter().copied())
                .filter(|k| !active.contains(k))
                .collect();
            if rules
                .values()
                .any(|ids| ids.iter().collect::<HashSet<_>>().len() != ids.len())
                || rules.len() != step.successors.len()
                || !active.iter().eq(rules.keys())
                || created.len() != step.created.len()
                || created != step.created.iter().copied().collect()
            {
                return Err(Error::Change(ChangeError::SuccessorStep));
            }
            for (_, next) in &mut terminal {
                *next = next
                    .iter()
                    .flat_map(|k| rules[k].iter().copied())
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect();
            }
        }
        let bodies: HashSet<_> = target.owners().map(|(id, _)| id).collect();
        if target.part != self.target
            || terminal
                .iter()
                .flat_map(|(_, next)| next)
                .any(|id| !bodies.contains(id))
        {
            return Err(Error::Change(ChangeError::MissingTerminalBody));
        }
        Ok(terminal)
    }
}

impl Assembly {
    /// Returns the replacements of each use after a part-only change.
    pub(crate) fn advance(
        &mut self,
        change: &crate::PartChange,
        owner: &crate::Ownership,
    ) -> Result<Vec<(LeafId, Vec<LeafId>)>, Error> {
        let versions = &change.versions;
        let source = owner.part;
        let target = &change.added.ownership;
        let terminal = versions.terminal(owner, target)?;
        if self
            .leaves
            .iter()
            .any(|l| matches!(l.id, LeafId::Script(..)))
        {
            return self.advance_step(change, source, versions.target, &terminal);
        }
        let mut replacements = Vec::new();
        for (index, rules) in versions.steps.iter().enumerate() {
            let target = if index + 1 == versions.steps.len() {
                versions.target
            } else {
                source
            };
            replacements.extend(self.advance_step(change, source, target, &rules.successors)?);
        }
        Ok(replacements)
    }

    fn advance_step(
        &mut self,
        change: &crate::PartChange,
        source: crate::PartRevision,
        target: crate::PartRevision,
        rules: &[(crate::OwnerId, Vec<crate::OwnerId>)],
    ) -> Result<Vec<(LeafId, Vec<LeafId>)>, Error> {
        let successors: HashMap<_, _> = rules.iter().map(|(old, next)| (*old, next)).collect();
        if successors.len() != rules.len() {
            return Err(Error::Change(ChangeError::RepeatedSuccessorRule));
        }
        let mut next_index = self
            .leaves
            .iter()
            .map(|leaf| leaf.id)
            .chain(self.retired.iter().map(|(id, _)| *id))
            .filter_map(|id| match id {
                LeafId::Assembly(id) => Some(id.index),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let mut replacements = Vec::new();
        let mut leaves = Vec::new();
        self.leaves.sort_by_key(|leaf| leaf.id);
        for leaf in &self.leaves {
            if leaf.part != source {
                leaves.push(leaf.clone());
                continue;
            }
            let targets = successors
                .get(&leaf.owner)
                .ok_or(Error::Change(ChangeError::MissingSuccessorRule))?;
            let mut ids = Vec::new();
            for (i, &owner) in targets.iter().enumerate() {
                let id = match leaf.id {
                    LeafId::Script(scope, _) => {
                        let (_, first_key) = change
                            .added
                            .ownership
                            .owners()
                            .find(|(id, _)| *id == owner)
                            .ok_or(Error::Change(ChangeError::MissingSuccessorBody))?;
                        LeafId::Script(scope, first_key)
                    }
                    LeafId::Assembly(key) if targets.len() == 1 => LeafId::Assembly(key),
                    LeafId::Assembly(key) if i == 0 => LeafId::Assembly(Id {
                        index: key.index,
                        version: key
                            .version
                            .checked_add(2)
                            .ok_or(Error::Change(ChangeError::LeafIdOverflow))?,
                    }),
                    LeafId::Assembly(_) => {
                        next_index = next_index
                            .checked_add(1)
                            .ok_or(Error::Change(ChangeError::LeafIdOverflow))?;
                        LeafId::Assembly(Id {
                            index: next_index,
                            version: 1,
                        })
                    }
                };
                if matches!(id, LeafId::Assembly(_)) {
                    leaf_key(id)?;
                }
                leaves.push(Leaf {
                    id,
                    part: target,
                    owner,
                    ..leaf.clone()
                });
                ids.push(id);
            }
            replacements.push((leaf.id, ids));
        }
        self.retired.extend(
            replacements
                .iter()
                .filter(|(id, ids)| matches!(id, LeafId::Assembly(_)) && ids.len() != 1)
                .cloned(),
        );
        self.retired.sort_by_key(|pair| pair.0);
        let remap: HashMap<_, _> = replacements
            .iter()
            .map(|(key, ids)| (*key, ids.as_slice()))
            .collect();
        for node in &mut self.nodes {
            node.children = node
                .children
                .iter()
                .flat_map(|child| match child {
                    Child::Leaf(id) if remap.contains_key(id) => {
                        remap[id].iter().copied().map(Child::Leaf).collect()
                    }
                    _ => vec![*child],
                })
                .collect();
        }
        let mut seen = std::collections::HashSet::new();
        leaves.retain(|leaf| seen.insert(leaf.id));
        for node in &mut self.nodes {
            let mut seen = std::collections::HashSet::new();
            node.children.retain(|child| match child {
                Child::Leaf(LeafId::Script(scope, body)) => seen.insert((*scope, *body)),
                _ => true,
            });
        }
        leaves.sort_by_key(|leaf| leaf.id);
        self.leaves = leaves;
        Ok(replacements)
    }

    pub(crate) fn validate_occurrences(
        &self,
        uses: Option<&[crate::ScriptUse]>,
    ) -> Result<(), Error> {
        let invalid = || Error::Tree(TreeError::OccurrenceIdentity);
        let nodes: HashMap<_, _> = self.nodes.iter().map(|node| (node.id, node)).collect();
        let leaves: HashMap<_, _> = self.leaves.iter().map(|leaf| (leaf.id, leaf)).collect();
        let mut uses_by_parent = HashMap::<_, HashSet<_>>::new();
        for row in uses.into_iter().flatten() {
            if !nodes.contains_key(&row.parent)
                || !uses_by_parent
                    .entry(row.parent)
                    .or_default()
                    .insert(row.occurrence_id)
            {
                return Err(invalid());
            }
        }
        for node in &self.nodes {
            let mut siblings = uses_by_parent.remove(&node.id).unwrap_or_default();
            let mut groups: HashMap<_, (&Leaf, HashSet<_>)> = HashMap::new();
            for child in &node.children {
                match *child {
                    Child::Node(id) => {
                        if let Some(child) = nodes.get(&id)
                            && !siblings.insert(child.occurrence_id)
                        {
                            return Err(invalid());
                        }
                    }
                    Child::Leaf(id) => {
                        let Some(leaf) = leaves.get(&id) else {
                            continue;
                        };
                        let scope = match id {
                            LeafId::Script(scope, _) => Some(scope as usize),
                            LeafId::Assembly(_) => None,
                        };
                        if let Some(scope) = scope {
                            let row = uses.and_then(|rows| rows.get(scope)).ok_or_else(invalid)?;
                            if row.occurrence_id != leaf.occurrence_id
                                || row.parent != node.id
                                || row.part != leaf.part
                            {
                                return Err(invalid());
                            }
                        } else if siblings.contains(&leaf.occurrence_id) {
                            return Err(invalid());
                        }
                        let (first, owners) = groups
                            .entry(leaf.occurrence_id)
                            .or_insert_with(|| (leaf, HashSet::new()));
                        if first.part != leaf.part
                            || first.placement != leaf.placement
                            || first.name != leaf.name
                            || first.colour != leaf.colour
                            || (scope.is_some() && !owners.insert(leaf.owner))
                        {
                            return Err(invalid());
                        }
                    }
                }
            }
            if uses.is_none() && groups.keys().any(|id| siblings.contains(id)) {
                return Err(invalid());
            }
        }
        Ok(())
    }

    fn root_identity(&self) -> Result<crate::OccurrenceId, Error> {
        self.nodes
            .iter()
            .find(|node| node.id == self.root)
            .map(|node| node.occurrence_id)
            .ok_or(Error::Tree(TreeError::Node))
    }

    fn validate_occurrence_interval(&self, before: &Self) -> Result<(), Error> {
        let invalid = || Error::Tree(TreeError::OccurrenceIdentity);
        if self.root_identity()? != before.root_identity()? {
            return Err(invalid());
        }
        let old_nodes: HashMap<_, _> = before
            .nodes
            .iter()
            .map(|n| (n.id, n.occurrence_id))
            .collect();
        let old_leaves: HashMap<_, _> = before
            .leaves
            .iter()
            .map(|l| (l.id, l.occurrence_id))
            .collect();
        if self.nodes.iter().any(|n| {
            old_nodes
                .get(&n.id)
                .is_some_and(|id| *id != n.occurrence_id)
        }) || self.leaves.iter().any(|l| {
            old_leaves
                .get(&l.id)
                .is_some_and(|id| *id != l.occurrence_id)
        }) {
            return Err(invalid());
        }
        let current: HashMap<_, _> = self
            .leaves
            .iter()
            .map(|l| (l.id, l.occurrence_id))
            .collect();
        let mut carried = old_leaves;
        for (retired, replacements) in &self.retired {
            if let Some(id) = carried.remove(retired) {
                for replacement in replacements {
                    if current.get(replacement).is_some_and(|other| *other != id) {
                        return Err(invalid());
                    }
                    carried.insert(*replacement, id);
                }
            }
        }
        Ok(())
    }

    fn validate_tables(&self, parts: &[Part], before: Option<&Self>) -> Result<(), Error> {
        indexed(self.nodes.iter().map(|node| (node.id, ())))?;
        self.names_since(before)?;
        let mut bodies = HashMap::new();
        for part in parts {
            let owner = &part.ownership;
            let keys = owner.owners().map(|(id, _)| id).collect::<HashSet<_>>();
            if !owner.part.valid() || bodies.insert(owner.part, keys).is_some() {
                return Err(Error::Tree(TreeError::AssemblyId));
            }
        }
        for leaf in &self.leaves {
            if !bodies
                .get(&leaf.part)
                .is_some_and(|keys| keys.contains(&leaf.owner))
            {
                return Err(Error::Tree(TreeError::MissingLeafOwner));
            }
            leaf.colour.map(Colour::to_kernel).transpose()?;
            leaf.placement.to_kernel()?;
        }
        for node in &self.nodes {
            node.colour.map(Colour::to_kernel).transpose()?;
            node.placement.to_kernel()?;
        }
        Ok(())
    }

    fn check_interval(&self, before: &Self) -> Result<(), Error> {
        let live: HashSet<_> = self.leaves.iter().map(|leaf| leaf.id).collect();
        let previous: HashSet<_> = before.leaves.iter().map(|leaf| leaf.id).collect();
        let history: HashMap<_, _> = before
            .retired
            .iter()
            .map(|(id, next)| (*id, next))
            .collect();
        let retired: HashMap<_, _> = self.retired.iter().map(|(id, next)| (*id, next)).collect();
        if history
            .iter()
            .any(|(id, next)| retired.get(id) != Some(next))
            || previous
                .difference(&live)
                .any(|id| matches!(id, LeafId::Assembly(_)) && !retired.contains_key(id))
        {
            return Err(Error::Tree(TreeError::MissingRetirement));
        }
        for (_, next) in self
            .retired
            .iter()
            .filter(|(id, _)| !history.contains_key(id))
        {
            if next
                .iter()
                .any(|child| previous.contains(child) || history.contains_key(child))
            {
                return Err(Error::Tree(TreeError::ReusedLeaf));
            }
        }
        Ok(())
    }

    fn check_retired(&self, live: &HashMap<LeafId, String>) -> Result<(), Error> {
        let retired: HashMap<_, _> = self.retired.iter().map(|(id, next)| (*id, next)).collect();
        if live.keys().any(|id| matches!(id, LeafId::Script(..)))
            && (!retired.is_empty() || live.keys().any(|id| matches!(id, LeafId::Assembly(_))))
        {
            return Err(Error::Tree(TreeError::MixedLeafIds));
        }
        let mut children = std::collections::HashSet::new();
        if retired.len() != self.retired.len() {
            return Err(Error::Tree(TreeError::RepeatedRetired));
        }
        let slots: HashMap<_, _> = live
            .keys()
            .filter_map(|id| match id {
                LeafId::Assembly(key) => Some((key.index, key.version)),
                LeafId::Script(..) => None,
            })
            .collect();
        for (&id, next) in &retired {
            let key = leaf_key(id)?;
            if slots.get(&key.index()).is_some_and(|v| *v <= key.version()) || next.len() == 1 {
                return Err(Error::Tree(TreeError::RetiredLeaf));
            }
            for &child in next.iter() {
                leaf_key(child)?;
                if child <= id
                    || !children.insert(child)
                    || !(live.contains_key(&child) || retired.contains_key(&child))
                {
                    return Err(Error::Tree(TreeError::ReplacementChain));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn names(&self) -> Result<HashMap<LeafId, String>, Error> {
        self.names_since(None)
    }

    fn names_since(&self, before: Option<&Self>) -> Result<HashMap<LeafId, String>, Error> {
        let nodes: HashMap<_, _> = self.nodes.iter().map(|n| (n.id, n)).collect();
        let leaves: HashMap<_, _> = self.leaves.iter().map(|n| (n.id, n)).collect();
        let mut slots = std::collections::HashSet::new();
        for &id in leaves.keys() {
            if matches!(id, LeafId::Assembly(_)) && !slots.insert(leaf_key(id)?.index()) {
                return Err(Error::Tree(TreeError::RepeatedLeafSlot));
            }
        }
        let mut pending = vec![Child::Node(self.root)];
        let mut visited = std::collections::HashSet::new();
        let mut used = std::collections::HashSet::new();
        let mut names = HashMap::new();
        while let Some(child) = pending.pop() {
            match child {
                Child::Node(key) => {
                    if !visited.insert(key) {
                        return Err(Error::Tree(TreeError::Node));
                    }
                    pending.extend(
                        nodes
                            .get(&key)
                            .ok_or(Error::Tree(TreeError::Node))?
                            .children
                            .iter()
                            .rev()
                            .copied(),
                    );
                }
                Child::Leaf(key) => {
                    let leaf = leaves.get(&key).ok_or(Error::Tree(TreeError::Leaf))?;
                    let base = if leaf.name.is_empty() {
                        format!("part-{}", names.len() + 1)
                    } else {
                        leaf.name.clone()
                    };
                    let mut name = base.clone();
                    let mut i = 2;
                    while !used.insert(name.clone()) {
                        name = format!("{base}_{i}");
                        i += 1
                    }
                    if names.insert(key, name).is_some() {
                        return Err(Error::Tree(TreeError::Leaf));
                    }
                }
            }
        }
        if visited.len() != self.nodes.len() || names.len() != self.leaves.len() {
            return Err(Error::Tree(TreeError::Unreachable));
        }
        self.check_retired(&names)?;
        if let Some(before) = before {
            self.check_interval(before)?;
        }
        Ok(names)
    }
}

impl crate::Change {
    /// Changes to a scripted assembly, including changes to definitions with no geometry.
    /// Callers supply the two materialized models so the render rows and definitions agree.
    pub fn between_authored_models(
        before: &crate::Model,
        after: &crate::Model,
    ) -> Result<Self, Error> {
        let tables = |model: &crate::Model| {
            model.validate_layout()?;
            Ok::<_, Error>(crate::Authoring {
                layout: model
                    .layout
                    .clone()
                    .ok_or(Error::Change(ChangeError::NotAuthored))?,
                uses: model
                    .script_uses
                    .clone()
                    .ok_or(Error::Change(ChangeError::NotAuthored))?,
            })
        };
        let authoring = [tables(before)?, tables(after)?];
        // View rows reuse file-local numbers. An occurrence edit cannot replace their definitions.
        if before.identities != after.identities {
            return Err(Error::Change(ChangeError::RefreshRequired));
        }
        if before.assembly.root != after.assembly.root
            || before.assembly.root_identity()? != after.assembly.root_identity()?
            || !before.assembly.retired.is_empty()
            || !after.assembly.retired.is_empty()
        {
            return Err(Error::Change(ChangeError::ChangedRoot));
        }
        let source_parts: Vec<_> = before.parts.iter().map(|p| p.ownership.part).collect();
        let known: HashSet<_> = source_parts.iter().copied().collect();
        Ok(Self {
            occurrences: Some(crate::OccurrenceChange {
                source_root: before.assembly.root_identity()?,
                source_parts,
                target_parts: after.parts.iter().map(|p| p.ownership.part).collect(),
                added_parts: after
                    .parts
                    .iter()
                    .filter(|p| !known.contains(&p.ownership.part))
                    .cloned()
                    .collect(),
                leaves: diff(&before.assembly.leaves, &after.assembly.leaves, |row| {
                    row.id
                }),
                nodes: diff(&before.assembly.nodes, &after.assembly.nodes, |row| row.id),
                steps: Vec::new(),
                authoring: Some(authoring),
            }),
            ..Self::default()
        })
    }

    /// The concrete edits between assemblies, including changes that retarget only some leaves.
    pub fn between_assemblies(
        before: &kernel::Assembly,
        after: &kernel::Assembly,
        options: &crate::Options,
    ) -> Result<Self, Error> {
        let old = Assembly::from_kernel(before)?;
        let new = Assembly::from_kernel(after)?;
        new.names_since(Some(&old))?;
        new.validate_occurrence_interval(&old)?;
        new.validate_occurrences(None)?;
        let added_parts = after
            .parts()
            .filter(|(id, _)| before.part(*id).is_none())
            .map(|(_, part)| Part::from_part(part, options).map(|(row, _)| row))
            .collect::<Result<_, _>>()?;
        let recorded = after.leaf_steps_since(before).map(|steps| {
            steps
                .iter()
                .map(|s| crate::SuccessorStep {
                    created: s.created.iter().copied().map(Into::into).collect(),
                    successors: s
                        .retired
                        .iter()
                        .map(|(old, next)| {
                            (
                                (*old).into(),
                                next.iter().copied().map(Into::into).collect(),
                            )
                        })
                        .collect(),
                })
                .collect::<Vec<_>>()
        });
        let steps = match recorded {
            Some(steps)
                if replay_occurrence_steps(&old, &new.leaves, &steps)
                    .is_ok_and(|history| history == new.retired) =>
            {
                steps
            }
            _ => {
                let steps = occurrence_steps(&old, &new);
                if replay_occurrence_steps(&old, &new.leaves, &steps)? != new.retired {
                    return Err(Error::Change(ChangeError::MissingOccurrenceHistory));
                }
                steps
            }
        };
        Ok(Self {
            occurrences: Some(crate::OccurrenceChange {
                authoring: None,
                source_root: old.root_identity()?,
                source_parts: before.parts().map(|(id, _)| id.into()).collect(),
                target_parts: after.parts().map(|(id, _)| id.into()).collect(),
                added_parts,
                nodes: diff(&old.nodes, &new.nodes, |n| n.id),
                leaves: diff(&old.leaves, &new.leaves, |n| n.id),
                steps,
            }),
            ..Self::default()
        })
    }
}

/// Visible additions and split children prove creation between independent snapshots.
fn occurrence_steps(old: &Assembly, new: &Assembly) -> Vec<crate::SuccessorStep<LeafId>> {
    let prior: HashSet<_> = old
        .leaves
        .iter()
        .map(|l| l.id)
        .chain(old.retired.iter().map(|r| r.0))
        .collect();
    let retired: Vec<_> = new
        .retired
        .iter()
        .filter(|(id, _)| !prior.contains(id) || old.leaves.iter().any(|l| l.id == *id))
        .collect();
    let descendants: HashSet<_> = retired
        .iter()
        .flat_map(|(_, next)| next.iter().copied())
        .collect();
    let additions = new
        .leaves
        .iter()
        .map(|l| l.id)
        .filter(|id| !prior.contains(id) && !descendants.contains(id))
        .map(|id| crate::SuccessorStep {
            created: vec![id],
            successors: vec![],
        });
    let replacements = retired.into_iter().map(|(id, next)| crate::SuccessorStep {
        created: next.clone(),
        successors: vec![(*id, next.clone())],
    });
    let mut steps: Vec<_> = additions.chain(replacements).collect();
    // A split allocates its fresh slots together. A removal needs only its parent to exist.
    steps.sort_by_key(|step| {
        step.created
            .iter()
            .filter_map(|id| match id {
                LeafId::Assembly(k) if k.version == 1 => Some(k.index),
                _ => None,
            })
            .min()
            .unwrap_or(u32::MAX)
    });
    steps
}

/// Only an explicit creation can issue a key. Retirements consume keys live at step entry.
fn replay_occurrence_steps(
    before: &Assembly,
    after: &[Leaf],
    steps: &[crate::SuccessorStep<LeafId>],
) -> Result<Vec<(LeafId, Vec<LeafId>)>, Error> {
    let mut live: HashSet<_> = before.leaves.iter().map(|l| l.id).collect();
    let mut history: std::collections::BTreeMap<_, _> = before.retired.iter().cloned().collect();
    let mut highest_slot = live
        .iter()
        .chain(history.keys())
        .filter_map(|id| match id {
            LeafId::Assembly(k) => Some(k.index),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    for step in steps {
        let prior_slot = highest_slot;
        let mut revisions = HashSet::new();
        for (id, next) in &step.successors {
            let old = leaf_key(*id)?;
            if !live.remove(id) || history.insert(*id, next.clone()).is_some() || next.len() == 1 {
                return Err(Error::Change(ChangeError::ReplacementSource));
            }
            for child in next {
                let k = leaf_key(*child)?;
                if !step.created.contains(child) {
                    return Err(Error::Tree(TreeError::ReusedLeaf));
                }
                if k.index() == old.index() && old.version().checked_add(2) == Some(k.version()) {
                    revisions.insert(*child);
                }
            }
        }
        for &id in &step.created {
            let k = leaf_key(id)?;
            if !(revisions.contains(&id) || k.version() == 1 && k.index() > prior_slot)
                || history.contains_key(&id)
                || !live.insert(id)
            {
                return Err(Error::Change(ChangeError::LeafCreation));
            }
            highest_slot = highest_slot.max(k.index());
        }
    }
    if live != after.iter().map(|l| l.id).collect() {
        return Err(Error::Change(ChangeError::StepsMismatch));
    }
    Ok(history.into_iter().collect())
}

fn diff<T: Clone + PartialEq, K: Ord + Copy>(
    old: &[T],
    new: &[T],
    key: impl Fn(&T) -> K,
) -> Vec<(Option<T>, Option<T>)> {
    let old: std::collections::BTreeMap<_, _> = old.iter().map(|row| (key(row), row)).collect();
    let new: std::collections::BTreeMap<_, _> = new.iter().map(|row| (key(row), row)).collect();
    old.keys()
        .chain(new.keys())
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|id| {
            let before = old.get(&id).copied();
            let after = new.get(&id).copied();
            (before != after).then(|| (before.cloned(), after.cloned()))
        })
        .collect()
}

fn edit_rows<T: Clone + PartialEq, K: Ord + Copy + std::hash::Hash>(
    rows: &[T],
    edits: &[(Option<T>, Option<T>)],
    key: impl Fn(&T) -> K,
    placement: impl Fn(&mut T) -> &mut Transform,
) -> Result<Vec<T>, Error> {
    let canonical = |row: &T| -> Result<T, Error> {
        let mut row = row.clone();
        let transform = placement(&mut row);
        *transform = Transform::from_kernel(transform.to_kernel()?);
        Ok(row)
    };
    let mut by_id: std::collections::BTreeMap<_, _> = rows
        .iter()
        .map(|row| Ok((key(row), canonical(row)?)))
        .collect::<Result<_, Error>>()?;
    let mut seen = std::collections::HashSet::new();
    for (old, new) in edits {
        let id = key(old
            .as_ref()
            .or(new.as_ref())
            .ok_or(Error::Change(ChangeError::EmptyRow))?);
        if !seen.insert(id)
            || by_id.get(&id) != old.as_ref().map(&canonical).transpose()?.as_ref()
            || new.as_ref().is_some_and(|row| key(row) != id)
        {
            return Err(Error::Change(ChangeError::StaleRow));
        }
        match new {
            Some(row) => {
                by_id.insert(id, canonical(row)?);
            }
            None => {
                by_id.remove(&id);
            }
        }
    }
    Ok(by_id.into_values().collect())
}

impl crate::OccurrenceChange {
    pub(crate) fn apply(&self, before: &crate::Model) -> Result<(Vec<Part>, Assembly), Error> {
        if self.source_root != before.assembly.root_identity()? {
            return Err(Error::Change(ChangeError::ChangedRoot));
        }
        let source = before
            .parts
            .iter()
            .map(|part| part.ownership.part)
            .collect::<Vec<_>>();
        if source != self.source_parts {
            return Err(Error::Change(ChangeError::StaleParts));
        }
        let mut rows = indexed(
            before
                .parts
                .iter()
                .zip(source)
                .map(|(part, key)| (key, part)),
        )?;
        for part in &self.added_parts {
            if rows.insert(part.ownership.part, part).is_some() {
                return Err(Error::Change(ChangeError::RepeatedAddedPart));
            }
            part.to_part()?;
        }
        let parts = self
            .target_parts
            .iter()
            .map(|id| {
                rows.remove(id)
                    .cloned()
                    .ok_or(Error::Change(ChangeError::MissingTargetPart))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let old = &before.assembly;
        let leaves = edit_rows(
            &old.leaves,
            &self.leaves,
            |row| row.id,
            |row| &mut row.placement,
        )?;
        let retired = match &self.authoring {
            Some([source, _]) => {
                if before.layout.as_ref() != Some(&source.layout)
                    || before.script_uses.as_ref() != Some(&source.uses)
                {
                    return Err(Error::Change(ChangeError::StaleDefinitions));
                }
                if !self.steps.is_empty() || !old.retired.is_empty() {
                    return Err(Error::Change(ChangeError::NativeHistory));
                }
                Vec::new()
            }
            None if before.layout.is_some() || before.script_uses.is_some() => {
                return Err(Error::Change(ChangeError::NativeChange));
            }
            None => replay_occurrence_steps(old, &leaves, &self.steps)?,
        };
        let tree = Assembly {
            root: old.root,
            retired,
            leaves,
            nodes: edit_rows(
                &old.nodes,
                &self.nodes,
                |row| row.id,
                |row| &mut row.placement,
            )?,
        };
        if tree.root_identity()? != self.source_root {
            return Err(Error::Change(ChangeError::ChangedRoot));
        }
        if self.authoring.is_none() {
            tree.validate_occurrences(None)?;
            tree.validate_occurrence_interval(old)?;
        }
        tree.validate_tables(&parts, self.authoring.is_none().then_some(old))?;
        Ok((parts, tree))
    }
}

impl crate::Model {
    /// Assigns stable file-local IDs to the ordered uses in a script group.
    pub fn set_script_uses(
        &mut self,
        uses: Vec<(crate::ScriptUse, Vec<kernel::LeafKey>)>,
    ) -> Result<(), Error> {
        let tree = &mut self.assembly;
        let origins: HashMap<_, _> = self
            .parts
            .iter()
            .map(|part| &part.ownership)
            .flat_map(|own| own.owners().map(|(id, first)| ((own.part, id), first)))
            .collect();
        let mut scopes = HashMap::new();
        for (scope, (_, leaves)) in uses.iter().enumerate() {
            let scope = u32::try_from(scope)?;
            for &key in leaves {
                scopes.insert(LeafId::from(key), scope);
            }
        }
        let mut remap = HashMap::new();
        for leaf in &mut tree.leaves {
            let scope = *scopes
                .get(&leaf.id)
                .ok_or(Error::Tree(TreeError::MissingScriptUse))?;
            let first = *origins
                .get(&(leaf.part, leaf.owner))
                .ok_or(Error::Tree(TreeError::MissingScriptBody))?;
            let id = LeafId::Script(scope, first);
            remap.insert(leaf.id, id);
            leaf.id = id;
            leaf.occurrence_id = uses[scope as usize].0.occurrence_id;
        }
        for node in &mut tree.nodes {
            for child in &mut node.children {
                if let Child::Leaf(id) = child {
                    *id = *remap
                        .get(id)
                        .ok_or(Error::Tree(TreeError::MissingScriptLeaf))?;
                }
            }
        }
        tree.leaves.sort_by_key(|leaf| leaf.id);
        self.script_uses = Some(uses.into_iter().map(|(row, _)| row).collect());
        Ok(())
    }
}

impl Assembly {
    /// Rebuilds ordered script member leaves from the part-use table after a change.
    pub(crate) fn script_members(
        &mut self,
        uses: &mut [crate::ScriptUse],
        change: &crate::PartChange,
        before: &crate::Ownership,
        target: &Part,
    ) -> Result<(), Error> {
        let versions = &change.versions;
        let source = before.part;
        let own = &target.ownership;
        let terminal = versions
            .terminal(before, own)?
            .into_iter()
            .collect::<HashMap<_, _>>();
        let mut members = HashMap::<Id, std::collections::BTreeMap<u32, Vec<Child>>>::new();
        for (scope, member) in uses.iter_mut().enumerate() {
            let scope = u32::try_from(scope)?;
            let ids = if member.part == source {
                member.part = versions.target;
                let mut previous: HashMap<_, _> = self
                    .leaves
                    .iter()
                    .filter(|l| matches!(l.id,LeafId::Script(s,_) if s==scope))
                    .map(|l| (l.id, l.clone()))
                    .collect();
                self.leaves.retain(|l| !previous.contains_key(&l.id));
                let placed = match &mut member.owners {
                    Some(chosen) => {
                        // A chosen owner leads only to owners of its own kind, as tracking does.
                        let kind = |id: &crate::OwnerId| match id {
                            crate::OwnerId::Body(_) => None,
                            crate::OwnerId::Other(kind, _) => Some(*kind),
                        };
                        let next = chosen
                            .iter()
                            .flat_map(|id| {
                                terminal
                                    .get(id)
                                    .into_iter()
                                    .flatten()
                                    .copied()
                                    .filter(|next| kind(next) == kind(id))
                            })
                            .collect::<Vec<_>>();
                        let placed = own.chosen(&next);
                        *chosen = placed.iter().map(|&(id, _)| id).collect();
                        placed
                    }
                    None => own.product_owners(),
                };
                let mut ids = Vec::new();
                for (owner, first_key) in placed {
                    let id = LeafId::Script(scope, first_key);
                    let name = member.name.clone().unwrap_or_else(|| {
                        target
                            .name
                            .clone()
                            .filter(|n| !n.is_empty())
                            .unwrap_or_else(|| member.fallback_name.clone())
                    });
                    let mut leaf = previous.remove(&id).unwrap_or_else(|| Leaf {
                        id,
                        part: versions.target,
                        owner,
                        name: String::new(),
                        placement: member.location.clone(),
                        colour: None,
                        occurrence_id: member.occurrence_id,
                    });
                    leaf.name = name;
                    leaf.colour = member.colour;
                    ids.push(Child::Leaf(id));
                    self.leaves.push(leaf);
                }
                ids
            } else {
                let node = self
                    .nodes
                    .iter()
                    .find(|n| n.id == member.parent)
                    .ok_or(Error::Tree(TreeError::MissingScriptParent))?;
                node.children
                    .iter()
                    .copied()
                    .filter(|child| matches!(child,Child::Leaf(LeafId::Script(s,_)) if *s==scope))
                    .collect()
            };
            if members
                .entry(member.parent)
                .or_default()
                .insert(member.position, ids)
                .is_some()
            {
                return Err(Error::Tree(TreeError::ScriptPosition));
            }
        }
        for node in &mut self.nodes {
            let Some(mut slots) = members.remove(&node.id) else {
                continue;
            };
            let mut groups = node
                .children
                .iter()
                .copied()
                .filter(|c| matches!(c, Child::Node(_)))
                .peekable();
            let count = slots.len() + groups.clone().count();
            let mut children = Vec::new();
            for pos in 0..u32::try_from(count)? {
                match slots.remove(&pos) {
                    Some(mut ids) => children.append(&mut ids),
                    None => children.push(
                        groups
                            .next()
                            .ok_or(Error::Tree(TreeError::ScriptPosition))?,
                    ),
                }
            }
            node.children = children;
        }
        if !members.is_empty() {
            return Err(Error::Tree(TreeError::MissingScriptParent));
        }
        self.leaves.sort_by_key(|l| l.id);
        Ok(())
    }
}
