/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Stored part versions and their placed bodies.

use std::collections::BTreeMap;
use std::sync::Arc;

use golf_spaces::Part as PartSpace;
use golf_spaces::World;
use golf_spaces::typed::Isometry;

use crate::geometry::Key;
use crate::geometry::SlotMap;
use crate::part::Assembly;
use crate::part::ChangeMap;
use crate::part::Colour;
use crate::part::OccurrenceId;
use crate::part::OperationError;
use crate::part::Owner;
use crate::part::Part;
use crate::part::PartKey;

/// The key of a [`PlacedBody`] in an [`Assembly`], a [`Key`] of it. A placed body that is split
/// or removed keeps its key retired, and the bodies that replace it get new keys.
pub type LeafKey = Key<PlacedBody>;
/// The key of an [`AssemblyNode`] in an [`Assembly`], a [`Key`] of it.
pub type NodeKey = Key<AssemblyNode>;
/// A rigid placement, an [`Isometry`], from a part's coordinates to the coordinates of the node
/// that holds it, in millimetres.
pub type Placement = Isometry<PartSpace, World, 3>;

/// One use of a body, sheet or wireframe of a stored part version in an [`Assembly`].
#[derive(Clone, Debug)]
pub struct PlacedBody {
    /// The stored part version that holds `owner`.
    pub part: PartKey,
    /// The body, sheet or wireframe the leaf places.
    pub owner: Owner,
    /// The name of this use.
    pub name: String,
    /// The colour of this use's faces that have no colour of their own, or `None` to use the
    /// owner's, the part's or a node's colour.
    pub colour: Option<Colour>,
    /// Where the part lies in the coordinates of the node that holds this use.
    pub placement: Placement,
}

/// One child of an [`AssemblyNode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Child {
    /// A node, which has children of its own.
    Node(NodeKey),
    /// A placed body.
    Leaf(LeafKey),
}

/// A node of an [`Assembly`]'s tree: a named group of nodes and placed bodies, placed in its
/// parent node.
#[derive(Clone, Debug)]
pub struct AssemblyNode {
    /// The durable placement identity, or the assembly identity for the root.
    pub occurrence_id: OccurrenceId,
    /// The name of the node. The root's is empty.
    pub name: String,
    /// The colour of faces under this node that have no colour from their face, placed body,
    /// owner, part or a lower node; `None` for none.
    pub colour: Option<Colour>,
    /// Where the node's coordinates lie in its parent's. The root's is the identity.
    pub placement: Placement,
    parent: Option<NodeKey>,
    world: Placement,
    children: Vec<Child>,
}

impl AssemblyNode {
    /// The node's children, in order.
    pub fn children(&self) -> &[Child] {
        &self.children
    }
}

#[derive(Clone, Debug)]
pub(in crate::part) struct Occurrences {
    parts: BTreeMap<PartKey, Arc<Part>>,
    order: Vec<PartKey>,
    nodes: SlotMap<AssemblyNode, AssemblyNode>,
    leaves: BTreeMap<LeafKey, PlacedBody>,
    world_leaves: BTreeMap<LeafKey, (NodeKey, Placement)>,
    leaf_occurrences: BTreeMap<LeafKey, OccurrenceId>,
    last_leaf_slot: u32,
    root: NodeKey,
    splits: BTreeMap<LeafKey, Vec<LeafKey>>,
    steps: Arc<Vec<LeafStep>>,
}

/// The placed bodies' keys made and retired by one edit of an [`Assembly`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeafStep {
    /// The keys of the placed bodies the edit made.
    pub created: Vec<LeafKey>,
    /// The key the edit retired, with the keys that replace it, or `None` if it retired none.
    /// The list is empty where the edit removed the placed body.
    pub retired: Option<(LeafKey, Vec<LeafKey>)>,
}

impl Default for Occurrences {
    fn default() -> Self {
        let mut nodes = SlotMap::new();
        let root = nodes.insert(AssemblyNode {
            occurrence_id: OccurrenceId::new(),
            name: String::new(),
            colour: None,
            placement: Placement::identity(),
            parent: None,
            world: Placement::identity(),
            children: Vec::new(),
        });
        Self {
            nodes,
            root,
            splits: BTreeMap::new(),
            steps: Arc::default(),
            leaves: BTreeMap::new(),
            world_leaves: BTreeMap::new(),
            leaf_occurrences: BTreeMap::new(),
            last_leaf_slot: 0,
            parts: BTreeMap::new(),
            order: Vec::new(),
        }
    }
}

/// Why an edit or read of an [`Assembly`] failed.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum AssemblyError {
    /// A placement, combined with those of the nodes above it, goes outside the range of finite
    /// coordinates. The list gives the child indices from the root to the node or placed body.
    #[error("the world placement overflows at child path {0:?}")]
    PlacementOverflow(Vec<usize>),
    /// A placement is not a valid rigid placement, as the
    /// [`PlacementError`](golf_spaces::PlacementError) says.
    #[error(transparent)]
    Placement(#[from] golf_spaces::PlacementError),
    /// A stored part could not be read, or is not a committed version: an [`OperationError`].
    #[error(transparent)]
    Operation(#[from] OperationError),
    /// The assembly stores no part version with this key.
    #[error("the assembly has no part version {0}")]
    Part(PartKey),
    /// The assembly has no node with this key.
    #[error("the assembly has no node {0:?}")]
    Node(NodeKey),
    /// The assembly has no placed body with this key, or the key is retired.
    #[error("the assembly has no leaf {0:?}")]
    Leaf(LeafKey),
    /// A placed body to move to a new part version does not use the source version.
    #[error("leaf {0:?} does not use the source part version")]
    WrongSource(LeafKey),
    /// The [`ChangeMap`] does not lead from the source version to the target, or the two are not
    /// versions of one part.
    #[error("the revision map does not link the source and target versions of this part")]
    Versions,
    /// The list of bodies to place in a placed body's stead is empty or names one twice.
    #[error("retargeting requires at least one distinct body")]
    InvalidTargets,
    /// A placed body's key given to the assembly is not valid or is already used, or no more keys
    /// can be made.
    #[error("invalid or exhausted placed body identifiers")]
    LeafIds,
    /// The body, sheet or wireframe this placed body uses was removed in the new part version.
    #[error("the body, sheet or wireframe of leaf {0:?} has no successor")]
    Removed(LeafKey),
}

impl From<crate::geometry::AccessError> for AssemblyError {
    fn from(error: crate::geometry::AccessError) -> Self {
        Self::Operation(error.into())
    }
}

impl Assembly {
    /// The key of the root node, which every node and placed body is under.
    pub fn root_key(&self) -> NodeKey {
        self.occurrences.root
    }

    /// The stored part version with this key, or `None` if the assembly does not store it.
    pub fn part(&self, key: PartKey) -> Option<&Arc<Part>> {
        self.occurrences.parts.get(&key)
    }

    /// Each stored part version with its key, in the order they were stored. A version that
    /// replaces another takes its place in the order.
    pub fn parts(&self) -> impl Iterator<Item = (PartKey, &Arc<Part>)> {
        self.occurrences
            .order
            .iter()
            .map(|&key| (key, &self.occurrences.parts[&key]))
    }

    /// Stores a part version for placed bodies to use, and gives its key. Storing a version
    /// again changes nothing.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Operation`] where `part` is not a committed version, or comes from an
    /// operation that was aborted.
    pub fn store_part(&mut self, part: Arc<Part>) -> Result<PartKey, AssemblyError> {
        part.check_committed_source()?;
        let key = part.key();
        if let std::collections::btree_map::Entry::Vacant(entry) = self.occurrences.parts.entry(key)
        {
            entry.insert(part);
            self.occurrences.order.push(key);
        }
        Ok(key)
    }

    /// The node with this key.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Node`] where the assembly has no such node.
    pub fn assembly_node(&self, key: NodeKey) -> Result<&AssemblyNode, AssemblyError> {
        self.occurrences
            .nodes
            .get(key)
            .ok_or(AssemblyError::Node(key))
    }

    fn node_path(&self, mut key: NodeKey) -> Vec<usize> {
        let mut path = Vec::new();
        while let Some(parent) = self.occurrences.nodes[key].parent {
            let children = &self.occurrences.nodes[parent].children;
            path.push(
                children
                    .iter()
                    .position(|c| *c == Child::Node(key))
                    .expect("installed node has a parent link"),
            );
            key = parent;
        }
        path.reverse();
        path
    }

    fn child_overflow(&self, parent: NodeKey, index: usize) -> AssemblyError {
        let mut path = self.node_path(parent);
        path.push(index);
        AssemblyError::PlacementOverflow(path)
    }

    fn first_leaf_path(&self, root: NodeKey) -> Option<Vec<usize>> {
        let mut stack = vec![Child::Node(root)];
        while let Some(child) = stack.pop() {
            match child {
                Child::Node(n) => {
                    stack.extend(self.occurrences.nodes[n].children.iter().rev().copied())
                }
                Child::Leaf(l) => {
                    let (parent, index) = self.leaf_position(l).ok()?;
                    let mut path = self.node_path(parent);
                    path.push(index);
                    return Some(path);
                }
            }
        }
        None
    }

    fn body_world(
        &self,
        leaf: &PlacedBody,
        world: Placement,
        parent: NodeKey,
        index: usize,
    ) -> Result<Isometry<golf_spaces::Body, World, 3>, AssemblyError> {
        let placement = self
            .part(leaf.part)
            .ok_or(AssemblyError::Part(leaf.part))?
            .owner_placement(leaf.owner)?;
        world
            .compose(placement)
            .map_err(|_| self.child_overflow(parent, index))
    }

    fn update_world(&mut self, key: NodeKey, local: Placement) -> Result<(), AssemblyError> {
        let parent = self
            .assembly_node(key)?
            .parent
            .map_or(Placement::identity(), |p| self.occurrences.nodes[p].world);
        let mut stack = vec![(Child::Node(key), parent, local)];
        let mut updates = Vec::new();
        while let Some((child, parent, local)) = stack.pop() {
            let world = parent
                .compose(local.retyped::<PartSpace, PartSpace>())
                .map_err(|_| match child {
                    Child::Leaf(k) => {
                        let (parent, index) = self
                            .leaf_position(k)
                            .expect("installed leaf has a parent link");
                        self.child_overflow(parent, index)
                    }
                    Child::Node(k) => AssemblyError::PlacementOverflow(
                        self.first_leaf_path(k).unwrap_or_else(|| self.node_path(k)),
                    ),
                })?;
            if let Child::Leaf(k) = child {
                let leaf = &self.occurrences.leaves[&k];
                let placement = self
                    .part(leaf.part)
                    .ok_or(AssemblyError::Part(leaf.part))?
                    .owner_placement(leaf.owner)?;
                world.compose(placement).map_err(|_| {
                    let (parent, index) = self.leaf_position(k).expect("installed leaf");
                    self.child_overflow(parent, index)
                })?;
            }
            updates.push((child, world));
            if let Child::Node(k) = child {
                stack.extend(self.occurrences.nodes[k].children.iter().rev().map(|&c| {
                    let local = match c {
                        Child::Node(n) => self.occurrences.nodes[n].placement,
                        Child::Leaf(l) => self.occurrences.leaves[&l].placement,
                    };
                    (c, world, local)
                }));
            }
        }
        for (child, world) in updates {
            match child {
                Child::Node(k) => self.occurrences.nodes[k].world = world,
                Child::Leaf(k) => {
                    self.occurrences
                        .world_leaves
                        .get_mut(&k)
                        .expect("installed leaf")
                        .1 = world;
                }
            }
        }
        Ok(())
    }

    /// Sets a node's name, placement and colour.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Node`] where the assembly has no such node, and
    /// [`AssemblyError::PlacementOverflow`] where the new placement puts a node or placed body
    /// under it outside the range of finite coordinates. The assembly is not changed then.
    pub fn set_node_metadata(
        &mut self,
        key: NodeKey,
        name: String,
        placement: Placement,
        colour: Option<Colour>,
    ) -> Result<(), AssemblyError> {
        if self.assembly_node(key)?.placement != placement {
            self.update_world(key, placement)?;
        }
        let node = self
            .occurrences
            .nodes
            .get_mut(key)
            .ok_or(AssemblyError::Node(key))?;
        node.name = name;
        node.placement = placement;
        node.colour = colour;
        Ok(())
    }

    /// Adds a node with no children as the last child of `parent`, and gives its key.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Node`] where `parent` is not a node of the assembly, and
    /// [`AssemblyError::PlacementOverflow`] where the node's placement goes outside the range of
    /// finite coordinates.
    pub fn add_node(
        &mut self,
        parent: NodeKey,
        name: String,
        placement: Placement,
        colour: Option<Colour>,
    ) -> Result<NodeKey, AssemblyError> {
        let node = self.assembly_node(parent)?;
        let world = node
            .world
            .compose(placement.retyped())
            .map_err(|_| self.child_overflow(parent, node.children.len()))?;
        let key = self.occurrences.nodes.insert(AssemblyNode {
            occurrence_id: OccurrenceId::new(),
            name,
            placement,
            colour,
            parent: Some(parent),
            world,
            children: Vec::new(),
        });
        self.occurrences.nodes[parent]
            .children
            .push(Child::Node(key));
        Ok(key)
    }

    /// Restores a node's durable identity from an authored placement or transfer.
    ///
    /// # Errors
    ///
    /// Returns an error when the assembly has no node with this key.
    pub fn set_node_occurrence(
        &mut self,
        key: NodeKey,
        identity: OccurrenceId,
    ) -> Result<(), AssemblyError> {
        self.occurrences
            .nodes
            .get_mut(key)
            .ok_or(AssemblyError::Node(key))?
            .occurrence_id = identity;
        Ok(())
    }

    /// Returns the durable placement identity of a live leaf.
    ///
    /// # Errors
    ///
    /// Returns an error when the assembly has no leaf with this key.
    pub fn leaf_occurrence(&self, key: LeafKey) -> Result<OccurrenceId, AssemblyError> {
        self.occurrences
            .leaf_occurrences
            .get(&key)
            .copied()
            .ok_or(AssemblyError::Leaf(key))
    }

    /// Restores a leaf's durable identity. Several owners may share a placement.
    ///
    /// # Errors
    ///
    /// Returns an error when the assembly has no leaf with this key.
    pub fn set_leaf_occurrence(
        &mut self,
        key: LeafKey,
        identity: OccurrenceId,
    ) -> Result<(), AssemblyError> {
        *self
            .occurrences
            .leaf_occurrences
            .get_mut(&key)
            .ok_or(AssemblyError::Leaf(key))? = identity;
        Ok(())
    }

    /// The placed body with this key.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Leaf`] where the assembly has no such placed body.
    pub fn placed_body(&self, key: LeafKey) -> Result<&PlacedBody, AssemblyError> {
        self.occurrences
            .leaves
            .get(&key)
            .ok_or(AssemblyError::Leaf(key))
    }

    /// Sets where a placed body's part lies in the coordinates of its node.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Leaf`] where the assembly has no such placed body, and
    /// [`AssemblyError::PlacementOverflow`] where the placement goes outside the range of finite
    /// coordinates.
    pub fn set_leaf_placement(
        &mut self,
        key: LeafKey,
        placement: Placement,
    ) -> Result<(), AssemblyError> {
        let (parent, index) = self.leaf_position(key)?;
        let world = self.occurrences.nodes[parent]
            .world
            .compose(placement.retyped())
            .map_err(|_| self.child_overflow(parent, index))?;
        self.body_world(self.placed_body(key)?, world, parent, index)?;
        self.occurrences.world_leaves.insert(key, (parent, world));
        self.occurrences
            .leaves
            .get_mut(&key)
            .ok_or(AssemblyError::Leaf(key))?
            .placement = placement;
        Ok(())
    }

    /// Adds `leaf` as the last child of `parent`, and gives its new key.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Node`] where `parent` is not a node of the assembly,
    /// [`AssemblyError::Part`] where the assembly does not store the leaf's part version,
    /// [`AssemblyError::Operation`] where that version has no such owner,
    /// [`AssemblyError::PlacementOverflow`] where the placement goes outside the range of finite
    /// coordinates, and [`AssemblyError::LeafIds`] where no more keys can be made.
    pub fn place_body(
        &mut self,
        parent: NodeKey,
        leaf: PlacedBody,
    ) -> Result<LeafKey, AssemblyError> {
        let key = next_leaf(self.occurrences.last_leaf_slot)?;
        self.install_leaf(parent, key, leaf)?;
        Arc::make_mut(&mut self.occurrences.steps).push(LeafStep {
            created: vec![key],
            retired: None,
        });
        Ok(key)
    }

    /// Adds `leaf` as the last child of `parent` under the given key, as when reading a saved
    /// assembly. Unlike [`place_body`](Self::place_body), it records no [`LeafStep`].
    ///
    /// # Errors
    ///
    /// [`AssemblyError::LeafIds`] where `key` is not a valid placed body key or its slot is in use
    /// or retired, and the errors of [`place_body`](Self::place_body) otherwise.
    pub fn install_leaf(
        &mut self,
        parent: NodeKey,
        key: LeafKey,
        leaf: PlacedBody,
    ) -> Result<(), AssemblyError> {
        let first = LeafKey::from_parts(key.index(), 1).ok_or(AssemblyError::LeafIds)?;
        if key.index() == 0
            || key.is_null()
            || key.version().is_multiple_of(2)
            || (key.index() <= self.occurrences.last_leaf_slot
                && self
                    .occurrences
                    .leaves
                    .range(first..)
                    .next()
                    .is_some_and(|(live, _)| live.index() == key.index()))
            || self.occurrences.splits.contains_key(&key)
        {
            return Err(AssemblyError::LeafIds);
        }
        let node = self.assembly_node(parent)?;
        let world = node
            .world
            .compose(leaf.placement.retyped())
            .map_err(|_| self.child_overflow(parent, node.children.len()))?;
        self.body_world(&leaf, world, parent, node.children.len())?;
        self.occurrences.last_leaf_slot = self.occurrences.last_leaf_slot.max(key.index());
        self.occurrences.leaves.insert(key, leaf);
        self.occurrences
            .leaf_occurrences
            .insert(key, OccurrenceId::new());
        self.occurrences.world_leaves.insert(key, (parent, world));
        self.occurrences.nodes[parent]
            .children
            .push(Child::Leaf(key));
        Ok(())
    }

    /// Restores which placed bodies a saved assembly retired, each with the keys that replaced it
    /// (none where it was removed), as [`retired_leaves`](Self::retired_leaves) gives them.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::LeafIds`] where the assembly already has retired keys, or the map is not
    /// one the assembly could have made: a retired key that is not valid or is still in use, a
    /// key replaced by exactly one, or a replacement that is older than the key it replaces,
    /// given twice, or neither in use nor retired.
    pub fn install_retired_leaves(
        &mut self,
        retired: BTreeMap<LeafKey, Vec<LeafKey>>,
    ) -> Result<(), AssemblyError> {
        let mut children = std::collections::BTreeSet::new();
        if !self.occurrences.splits.is_empty()
            || retired.iter().any(|(old, next)| {
                old.index() == 0
                    || old.is_null()
                    || old.version().is_multiple_of(2)
                    || self
                        .occurrences
                        .leaves
                        .range(..=*old)
                        .next_back()
                        .is_some_and(|(live, _)| live.index() == old.index())
                    || next.len() == 1
                    || next.iter().any(|id| {
                        id <= old
                            || !children.insert(*id)
                            || (!self.occurrences.leaves.contains_key(id)
                                && !retired.contains_key(id))
                    })
            })
        {
            return Err(AssemblyError::LeafIds);
        }
        for old in retired.keys() {
            self.occurrences.last_leaf_slot = self.occurrences.last_leaf_slot.max(old.index());
        }
        self.occurrences.splits = retired;
        Ok(())
    }

    /// Moves every placed body that uses version `source` to the version `target`, which
    /// `changes` leads to, each using the body, sheet or wireframe its owner became. `source` is
    /// dropped once no placed body uses it.
    ///
    /// # Errors
    ///
    /// As [`replace_part_for`](Self::replace_part_for). The assembly is not changed then.
    pub fn replace_part(
        &mut self,
        source: PartKey,
        target: Arc<Part>,
        changes: &ChangeMap,
    ) -> Result<(), AssemblyError> {
        let leaves = self
            .occurrences
            .leaves
            .iter()
            .filter(|(_, leaf)| leaf.part == source)
            .map(|(&id, _)| id)
            .collect::<Vec<_>>();
        self.replace_part_for(source, target, changes, &leaves)
    }

    /// Moves the placed bodies `leaves`, which use version `source`, to the version `target`,
    /// which `changes` leads to, each using the body, sheet or wireframe its owner became.
    /// `source` is dropped once no placed body uses it.
    ///
    /// # Errors
    ///
    /// The assembly is not changed where any of these fail:
    ///
    /// - [`AssemblyError::Part`]: the assembly does not store `source`.
    /// - [`AssemblyError::Versions`]: `changes` does not lead from `source` to `target`, or they
    ///   are not versions of one part.
    /// - [`AssemblyError::Leaf`] or [`AssemblyError::WrongSource`]: a key in `leaves` names no
    ///   placed body, or one that does not use `source`.
    /// - [`AssemblyError::Removed`]: a placed body's owner was removed in `target`.
    /// - [`AssemblyError::PlacementOverflow`]: a placed body goes outside the range of finite
    ///   coordinates.
    /// - [`AssemblyError::Operation`]: `target` is not a committed version.
    pub fn replace_part_for(
        &mut self,
        source: PartKey,
        target: Arc<Part>,
        changes: &ChangeMap,
        leaves: &[LeafKey],
    ) -> Result<(), AssemblyError> {
        self.part(source).ok_or(AssemblyError::Part(source))?;
        if source.stream() != target.key().stream()
            || changes.source() != source
            || changes.target() != target.key()
        {
            return Err(AssemblyError::Versions);
        }
        let updates = leaves
            .iter()
            .map(|&id| {
                let leaf = self.placed_body(id)?;
                if leaf.part != source {
                    return Err(AssemblyError::WrongSource(id));
                }
                let owner = changes
                    .owner(leaf.owner)?
                    .ok_or(AssemblyError::Removed(id))?;
                let (_, world) = self.occurrences.world_leaves[&id];
                world.compose(target.owner_placement(owner)?).map_err(|_| {
                    let (parent, index) = self.leaf_position(id).expect("installed leaf");
                    self.child_overflow(parent, index)
                })?;
                Ok((id, owner))
            })
            .collect::<Result<Vec<_>, AssemblyError>>()?;
        let target_key = self.store_part(target)?;
        for (id, owner) in updates {
            let leaf = self
                .occurrences
                .leaves
                .get_mut(&id)
                .ok_or(AssemblyError::Leaf(id))?;
            leaf.part = target_key;
            leaf.owner = owner;
        }
        self.drop_unused_source(source, target_key);
        Ok(())
    }

    fn drop_unused_source(&mut self, source: PartKey, target: PartKey) {
        if source != target
            && self
                .occurrences
                .leaves
                .values()
                .all(|leaf| leaf.part != source)
        {
            self.occurrences.parts.remove(&source);
            self.occurrences.order.retain(|&key| key != target);
            if let Some(slot) = self
                .occurrences
                .order
                .iter_mut()
                .find(|key| **key == source)
            {
                *slot = target;
            }
        }
    }

    /// Makes the placed body `id` use the stored version `target`, placing each of `owners` in its
    /// stead, in order. Gives `id` and the keys of the placed bodies that now stand in its place.
    ///
    /// With one owner the placed body keeps its key. With more, its key is retired and the new
    /// placed bodies take its place among its node's children, each with a new key.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Leaf`] where `id` names no placed body, [`AssemblyError::Part`] where the
    /// assembly does not store `target`, [`AssemblyError::InvalidTargets`] where `owners` is empty
    /// or names one twice, [`AssemblyError::Operation`] where `target` has no such owner,
    /// [`AssemblyError::PlacementOverflow`] where a placement goes outside the range of finite
    /// coordinates, and [`AssemblyError::LeafIds`] where no more keys can be made.
    pub fn retarget_leaf(
        &mut self,
        id: LeafKey,
        target: PartKey,
        owners: &[Owner],
    ) -> Result<(LeafKey, Vec<LeafKey>), AssemblyError> {
        let original = self.placed_body(id)?.clone();
        let part = self.part(target).ok_or(AssemblyError::Part(target))?;
        let mut seen = std::collections::BTreeSet::new();
        let (_, world) = self.occurrences.world_leaves[&id];
        for &key in owners {
            world.compose(part.owner_placement(key)?).map_err(|_| {
                let (parent, index) = self.leaf_position(id).expect("installed leaf");
                self.child_overflow(parent, index)
            })?;
            if !seen.insert(key) {
                return Err(AssemblyError::InvalidTargets);
            }
        }
        match owners {
            [] => return Err(AssemblyError::InvalidTargets),
            [owner] => {
                let leaf = self
                    .occurrences
                    .leaves
                    .get_mut(&id)
                    .ok_or(AssemblyError::Leaf(id))?;
                leaf.part = target;
                leaf.owner = *owner;
                self.drop_unused_source(original.part, target);
                return Ok((id, vec![id]));
            }
            _ => {}
        }
        let (parent, position) = self.leaf_position(id)?;
        let first = id
            .version()
            .checked_add(2)
            .and_then(|v| LeafKey::from_parts(id.index(), v))
            .ok_or(AssemblyError::LeafIds)?;
        let mut last_slot = self.occurrences.last_leaf_slot;
        let mut replacements = vec![first];
        for _ in &owners[1..] {
            let new = next_leaf(last_slot)?;
            replacements.push(new);
            last_slot = new.index();
        }
        let occurrence = self.occurrences.leaf_occurrences.remove(&id);
        let world = self
            .occurrences
            .world_leaves
            .remove(&id)
            .expect("installed leaf has a world placement");
        self.occurrences.leaves.remove(&id);
        self.occurrences.last_leaf_slot = last_slot;
        for (&key, &owner) in replacements.iter().zip(owners) {
            if let Some(occurrence) = occurrence {
                self.occurrences.leaf_occurrences.insert(key, occurrence);
            }
            self.occurrences.world_leaves.insert(key, world);
            self.occurrences.leaves.insert(
                key,
                PlacedBody {
                    part: target,
                    owner,
                    ..original.clone()
                },
            );
        }
        self.occurrences.nodes[parent].children.splice(
            position..=position,
            replacements.iter().copied().map(Child::Leaf),
        );
        self.occurrences.splits.insert(id, replacements.clone());
        Arc::make_mut(&mut self.occurrences.steps).push(LeafStep {
            created: replacements.clone(),
            retired: Some((id, replacements.clone())),
        });
        self.drop_unused_source(original.part, target);
        Ok((id, replacements))
    }

    /// The [`LeafStep`]s made since `before`, an earlier copy of this assembly, in order; `None`
    /// where this assembly is not `before` with more edits.
    pub fn leaf_steps_since(&self, before: &Assembly) -> Option<&[LeafStep]> {
        self.occurrences
            .steps
            .strip_prefix(before.occurrences.steps.as_slice())
    }

    /// Removes a placed body and retires its key with no replacements.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Leaf`] where the assembly has no such placed body.
    pub fn remove_leaf(&mut self, key: LeafKey) -> Result<(), AssemblyError> {
        self.placed_body(key)?;
        let (parent, index) = self.leaf_position(key)?;
        self.occurrences.nodes[parent].children.remove(index);
        self.occurrences.leaves.remove(&key);
        self.occurrences.world_leaves.remove(&key);
        self.occurrences.leaf_occurrences.remove(&key);
        self.occurrences.splits.insert(key, Vec::new());
        Arc::make_mut(&mut self.occurrences.steps).push(LeafStep {
            created: Vec::new(),
            retired: Some((key, Vec::new())),
        });
        Ok(())
    }

    fn leaf_position(&self, id: LeafKey) -> Result<(NodeKey, usize), AssemblyError> {
        let &(parent, _) = self
            .occurrences
            .world_leaves
            .get(&id)
            .ok_or(AssemblyError::Leaf(id))?;
        self.occurrences.nodes[parent]
            .children
            .iter()
            .position(|c| *c == Child::Leaf(id))
            .map(|index| (parent, index))
            .ok_or(AssemblyError::Leaf(id))
    }

    /// Each retired placed body's key, with the keys that replaced it (none where it was
    /// removed), in key order.
    pub fn retired_leaves(&self) -> impl Iterator<Item = (LeafKey, &[LeafKey])> {
        self.occurrences
            .splits
            .iter()
            .map(|(&id, new)| (id, new.as_slice()))
    }

    /// The keys that replaced the retired placed body `old`, empty where it was removed; `None`
    /// where `old` is not retired.
    pub fn split_replacements(&self, old: LeafKey) -> Option<&[LeafKey]> {
        self.occurrences.splits.get(&old).map(Vec::as_slice)
    }

    /// The node or placed body at a path of child indices from the root; `None` where the path
    /// leads nowhere. The empty path gives the root.
    pub fn child_at(&self, path: &[usize]) -> Option<Child> {
        path.iter()
            .try_fold(Child::Node(self.root_key()), |child, &index| match child {
                Child::Node(key) => self
                    .occurrences
                    .nodes
                    .get(key)?
                    .children
                    .get(index)
                    .copied(),
                Child::Leaf(_) => None,
            })
    }

    /// Every placed body with its world placement, depth first, children in order.
    pub fn body_instances(&self) -> Vec<BodyInstance> {
        let mut result = Vec::new();
        let mut stack = vec![(Child::Node(self.root_key()), None, Vec::new())];
        while let Some((child, ancestor_colour, path)) = stack.pop() {
            match child {
                Child::Node(key) => {
                    let node = &self.occurrences.nodes[key];
                    let colour = node.colour.or(ancestor_colour);
                    stack.extend(
                        node.children
                            .iter()
                            .enumerate()
                            .rev()
                            .map(|(index, &child)| {
                                let mut path = path.clone();
                                path.push(index);
                                (child, colour, path)
                            }),
                    );
                }
                Child::Leaf(key) => {
                    let (_, placement) = self.occurrences.world_leaves[&key];
                    let leaf = &self.occurrences.leaves[&key];
                    let owner_placement = self.occurrences.parts[&leaf.part]
                        .owner_placement(leaf.owner)
                        .expect("installed owner");
                    let world_from_body = placement
                        .compose(owner_placement)
                        .expect("world path checked at install");
                    result.push(BodyInstance {
                        world_from_body,
                        key,
                        placement,
                        ancestor_colour,
                        path,
                    });
                }
            }
        }
        result
    }

    /// The colour of `face` in this placed body: the face's own colour, else the placed body's,
    /// the owner's, the part's, and last the nearest node's above it; `None` where none has one.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Leaf`] where the placed body is not in this assembly, and
    /// [`AssemblyError::Part`] or [`AssemblyError::Operation`] where its part version or owner
    /// cannot be read.
    pub fn instance_face_colour(
        &self,
        instance: &BodyInstance,
        face: crate::part::FaceKey,
    ) -> Result<Option<Colour>, AssemblyError> {
        let leaf = self.placed_body(instance.key)?;
        let part = self.part(leaf.part).ok_or(AssemblyError::Part(leaf.part))?;
        let owner_colour = part.owner_colour(leaf.owner)?;
        Ok(part
            .own_face_colour(face)
            .or(leaf.colour)
            .or(owner_colour)
            .or(part.colour())
            .or(instance.ancestor_colour))
    }

    /// Gives the placed body `id` a [fork](crate::part#terms) of its part version of its own, so
    /// it can be edited without changing other uses, and gives the fork's key. The placed body
    /// keeps its key.
    ///
    /// # Errors
    ///
    /// [`AssemblyError::Leaf`] where `id` names no placed body, [`AssemblyError::Part`] where its
    /// version is not stored, and [`AssemblyError::Operation`] where the fork fails, as
    /// [`Part::fork`] does.
    pub fn make_unique(&mut self, id: LeafKey) -> Result<PartKey, AssemblyError> {
        let leaf = self.placed_body(id)?;
        let source = self.part(leaf.part).ok_or(AssemblyError::Part(leaf.part))?;
        let (part, changes) = source.fork()?;
        let owner = changes
            .owner(leaf.owner)?
            .ok_or(AssemblyError::Removed(id))?;
        part.owner_placement(owner)?;
        let key = self.store_part(Arc::new(part))?;
        self.retarget_leaf(id, key, &[owner])?;
        Ok(key)
    }
}

fn next_leaf(last: u32) -> Result<LeafKey, AssemblyError> {
    last.checked_add(1)
        .filter(|&i| i != u32::MAX)
        .and_then(|i| LeafKey::from_parts(i, 1))
        .ok_or(AssemblyError::LeafIds)
}

/// A placed body of an [`Assembly`] with its placement in world coordinates, as
/// [`Assembly::body_instances`] gives it.
#[derive(Clone, Debug)]
pub struct BodyInstance {
    /// Child indices from the root to the placed body.
    pub path: Vec<usize>,
    /// The placed body's key.
    pub key: LeafKey,
    /// Maps points in the selected body directly to the world.
    pub world_from_body: Isometry<golf_spaces::Body, World, 3>,
    /// Maps points in the containing part to the world.
    pub placement: Placement,
    /// The colour of the nearest node above the placed body that has one, or `None`.
    pub ancestor_colour: Option<Colour>,
}

#[cfg(test)]
mod tests {
    use golf_spaces::Point3;

    use super::*;
    use crate::part::BASE_TOLERANCE;
    use crate::part::Operation;
    use crate::part::ShellContents;

    #[test]
    fn a_leaf_places_a_wireframe_and_follows_its_revision() -> Result<(), AssemblyError> {
        let mut op = Operation::construction()?;
        let mut batch = op.batch()?;
        let frame = batch.reserve_body(
            Isometry::translation_by(0., 0., 1.).expect("finite fixture placement"),
        )?;
        let vertex = batch.add_vertex(Point3::X, BASE_TOLERANCE)?;
        let shell = batch.add_shell_contents(ShellContents::Point(vertex))?;
        let wireframe = batch.finish_wireframe(frame, shell, None)?;
        let installed = batch.materialize()?;
        let (wireframe, vertex) = (installed.wireframe(wireframe)?, installed.vertex(vertex)?);
        let (mut part, _) = op.commit()?;
        let mut assembly = Assembly::new();
        let source = assembly.store_part(Arc::new(part.snapshot()?))?;
        let leaf = assembly.place_body(
            assembly.root_key(),
            PlacedBody {
                part: source,
                owner: Owner::Wireframe(wireframe),
                placement: Placement::translation_by(2., 0., 0.).expect("finite fixture placement"),
                name: "point".into(),
                colour: None,
            },
        )?;
        let world = |assembly: &Assembly| {
            assembly.body_instances()[0]
                .world_from_body
                .rigid()
                .translation()
        };
        assert_eq!(world(&assembly), golf_spaces::Vector3::new(2., 0., 1.));
        let (_, changes) = part.edit(|op| {
            let mut batch = op.batch()?;
            let vertex = batch.vertex(vertex)?;
            batch.set_vertex_point(vertex, Point3::Y)?;
            batch.materialize()
        })?;
        let revised = changes
            .wireframe(wireframe)?
            .expect("the wireframe survives");
        assembly.replace_part(source, Arc::new(part.snapshot()?), &changes)?;
        assert_eq!(assembly.placed_body(leaf)?.owner, Owner::Wireframe(revised));
        assert_eq!(world(&assembly), golf_spaces::Vector3::new(2., 0., 1.));
        Ok(())
    }

    #[test]
    fn replacing_selected_uses_and_retargeting_a_split() -> Result<(), AssemblyError> {
        let mut op = Operation::construction()?;
        let mut batch = op.batch()?;
        let mut bodies = Vec::new();
        for at in [Point3::ZERO, Point3::X] {
            let vertex = batch.add_vertex(at, BASE_TOLERANCE)?;
            let shell = batch.add_shell_contents(ShellContents::Point(vertex))?;
            bodies.push(batch.add_body(shell, Vec::new(), None)?);
        }
        let installed = batch.materialize()?;
        let a = installed.body(bodies[0])?;
        let b = installed.body(bodies[1])?;
        let (mut part, _) = op.commit()?;
        let mut assembly = Assembly::new();
        let source =
            assembly.store_part(Arc::new(part.snapshot().expect("complete part snapshot")))?;
        let unrelated = assembly.store_part(Arc::new(part.fork()?.0))?;
        assert_eq!(
            assembly.parts().map(|(k, _)| k).collect::<Vec<_>>(),
            [source, unrelated]
        );
        let root = assembly.root_key();
        let node = assembly.add_node(
            root,
            "group".into(),
            Placement::translation_by(3., 0., 0.).expect("finite fixture placement"),
            None,
        )?;
        let leaf = PlacedBody {
            part: source,
            owner: Owner::Body(a),
            placement: Placement::translation_by(0., 2., 0.).expect("finite fixture placement"),
            name: "marker".into(),
            colour: None,
        };
        let first = assembly.place_body(node, leaf.clone())?;
        let second = assembly.place_body(node, leaf)?;
        let retained = part.snapshot()?;
        let source_map = ChangeMap::identity(&retained);
        let mut removed = part.fork()?.0;
        let mut stale = Assembly::new();
        let fork_source = stale.store_part(Arc::new(removed.snapshot()?))?;
        let doomed = stale.place_body(
            stale.root_key(),
            PlacedBody {
                part: fork_source,
                owner: Owner::Body(a),
                placement: Placement::identity(),
                name: "removed".into(),
                colour: None,
            },
        )?;
        let shell = removed.body(a)?.bounding;
        let vertex = removed
            .shell_record(shell)?
            .vertex_keys()
            .next()
            .expect("point vertex");
        let (_, removal) = removed.edit(|op| -> Result<(), OperationError> {
            let mut batch = op.batch()?;
            let body = batch.body(a)?;
            let shell = batch.shell(shell)?;
            let vertex = batch.vertex(vertex)?;
            batch.remove_body(body)?;
            batch.remove_shell(shell)?;
            batch.remove_vertex(vertex)?;
            batch.materialize()?;
            Ok(())
        })?;
        let removed = Arc::new(removed);
        assert_eq!(
            stale.replace_part_for(fork_source, removed.clone(), &source_map, &[doomed]),
            Err(AssemblyError::Versions)
        );
        assert_eq!(
            stale.replace_part_for(fork_source, removed, &removal, &[doomed]),
            Err(AssemblyError::Removed(doomed))
        );
        assert_eq!(stale.placed_body(doomed)?.part, fork_source);
        let (_, changes) =
            part.edit(|op| op.move_by(&golf_spaces::Isometry3::translation(0., 0., 1.)))?;
        let target = Arc::new(part);
        assembly.replace_part_for(source, target.clone(), &changes, &[second])?;
        assert_eq!(
            assembly.parts().map(|(k, _)| k).collect::<Vec<_>>(),
            [source, unrelated, target.key()]
        );
        assert_eq!(
            assembly.replace_part_for(source, target.clone(), &changes, &[first, second]),
            Err(AssemblyError::WrongSource(second))
        );
        assert_eq!(assembly.placed_body(first)?.part, source);
        assembly.replace_part(source, target.clone(), &changes)?;
        assert_eq!(
            assembly.parts().map(|(k, _)| k).collect::<Vec<_>>(),
            [target.key(), unrelated]
        );
        let a = Owner::Body(changes.body(a)?.expect("first successor"));
        let b = Owner::Body(changes.body(b)?.expect("second successor"));
        assert_eq!(
            assembly.retarget_leaf(first, target.key(), &[b])?,
            (first, vec![first])
        );
        let (_, ids) = assembly.retarget_leaf(second, target.key(), &[b, a])?;
        assert!(
            matches!(assembly.placed_body(second), Err(AssemblyError::Leaf(key)) if key == second)
        );
        assert_eq!(assembly.split_replacements(second), Some(ids.as_slice()));
        let instances = assembly.body_instances();
        assert_eq!(
            instances.iter().map(|i| i.key).collect::<Vec<_>>(),
            [first, ids[0], ids[1]]
        );
        for (id, key) in ids.into_iter().zip([b, a]) {
            let leaf = assembly.placed_body(id)?;
            assert_eq!(leaf.name, "marker");
            assert_eq!(leaf.owner, key);
            assert_eq!(
                leaf.placement,
                Placement::translation_by(0., 2., 0.).expect("finite fixture placement")
            );
        }
        let fork = assembly.make_unique(first)?;
        assert_ne!(fork.stream(), target.key().stream());
        assert_eq!(assembly.placed_body(instances[1].key)?.part, target.key());
        Ok(())
    }
}
