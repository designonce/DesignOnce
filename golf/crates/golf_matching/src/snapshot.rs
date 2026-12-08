/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::HashMap;

use golf_core::part::Assembly;
use golf_core::part::Child;
use golf_core::part::Owner;
use golf_spaces::typed::Isometry;
type Placement = Isometry<golf_spaces::Part, golf_spaces::World, 3>;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotId {
    pub sha256: [u8; 32],
    pub reader_version: u32,
    /// The normalized default tolerance's IEEE bits; `None` selects the reader's default.
    pub tolerance_bits: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Definition,
    Occurrence,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntityRef {
    pub snapshot: SnapshotId,
    pub kind: EntityKind,
    pub ordinal: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameOrigin {
    Explicit,
    Inherited,
    Generated,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: SnapshotId,
    pub warnings: Vec<String>,
    pub incomplete: bool,
    /// In the order returned by `Assembly::parts`.
    pub definition_names: Vec<NameOrigin>,
    #[serde(default)]
    pub node_names: Vec<(Vec<usize>, NameOrigin)>,
}

/// A stored part version in definition order.
pub struct Definition {
    pub name: String,
    pub part: std::sync::Arc<golf_core::part::Part>,
    pub colour: Option<golf_core::part::Colour>,
}

pub struct Occurrence {
    pub owner: Owner,
    pub placement: Isometry<golf_spaces::Body, golf_spaces::World, 3>,
    pub path: Vec<usize>,
}

pub struct PathMember<'a> {
    pub name: &'a str,
    pub placement: Placement,
}

pub struct Snapshot {
    scoped: BTreeMap<(golf_core::part::PartKey, Owner), golf_core::part::Part>,
    assembly: Assembly,
    manifest: Manifest,
    definitions: Vec<Definition>,
    occurrences: Vec<Occurrence>,
    occurrence_definitions: Vec<usize>,
    definition_occurrences: Vec<Vec<usize>>,
    node_names: BTreeMap<Vec<usize>, NameOrigin>,
    context_bounds: Vec<[usize; 2]>,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SnapshotError {
    #[error(transparent)]
    Body(#[from] golf_ops::OpError),
    #[error("invalid or duplicate node name reference {0:?}")]
    NodeName(Vec<usize>),
    #[error("node {0:?} has a nonrigid or nonfinite placement")]
    Placement(Vec<usize>),
    #[error("name provenance has {actual} definitions; assembly has {expected}")]
    NameCount { expected: usize, actual: usize },
    #[error("occurrence {0} refers to an absent definition")]
    MissingPart(usize),
    #[error("snapshot tolerance must be finite and positive")]
    InvalidTolerance,
    #[error("reader compatibility version must be positive")]
    InvalidVersion,
}

impl Snapshot {
    pub fn new(assembly: Assembly, manifest: Manifest) -> Result<Self, SnapshotError> {
        if manifest.id.reader_version == 0 {
            return Err(SnapshotError::InvalidVersion);
        }
        if manifest.id.tolerance_bits.is_some_and(|bits| {
            let value = f64::from_bits(bits);
            !value.is_finite() || value <= 0.
        }) {
            return Err(SnapshotError::InvalidTolerance);
        }
        let mut definitions = Vec::new();
        let mut by_key = HashMap::new();
        for (part_key, part) in assembly.parts() {
            by_key.insert(part_key, definitions.len());
            definitions.push(Definition {
                name: part.name().unwrap_or_default().to_owned(),
                part: part.clone(),
                colour: part.colour(),
            });
        }
        let mut occurrences = Vec::new();
        let mut ordinals = Vec::new();
        for instance in assembly.body_instances() {
            let missing = || SnapshotError::MissingPart(occurrences.len());
            let leaf = assembly.placed_body(instance.key).map_err(|_| missing())?;
            ordinals.push(*by_key.get(&leaf.part).ok_or_else(missing)?);
            occurrences.push(Occurrence {
                owner: leaf.owner,
                placement: instance.world_from_body,
                path: instance.path,
            });
        }
        let occurrence_definitions = ordinals;
        let mut node_names = BTreeMap::new();
        for (path, origin) in &manifest.node_names {
            let exists = assembly.child_at(path).is_some();
            if !exists || node_names.insert(path.clone(), *origin).is_some() {
                return Err(SnapshotError::NodeName(path.clone()));
            }
        }
        if definitions.len() != manifest.definition_names.len() {
            return Err(SnapshotError::NameCount {
                expected: definitions.len(),
                actual: manifest.definition_names.len(),
            });
        }
        let mut definition_occurrences = vec![Vec::new(); definitions.len()];
        for (ordinal, &definition) in occurrence_definitions.iter().enumerate() {
            definition_occurrences[definition].push(ordinal);
        }
        let mut scoped = BTreeMap::new();
        for (instance, &ordinal) in occurrences.iter().zip(&occurrence_definitions) {
            let source = &definitions[ordinal].part;
            let owner = instance.owner;
            let placed = source
                .owner_placement(owner)
                .map_err(golf_ops::OpError::from)?
                != golf_core::geometry::BodyPlacement::identity();
            if (source.owners().nth(1).is_some() || placed)
                && let std::collections::btree_map::Entry::Vacant(slot) =
                    scoped.entry((source.key(), owner))
            {
                let (mut local, revisions) = source
                    .fork_owners(&[owner])
                    .map_err(golf_ops::OpError::from)?;
                if placed {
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
                slot.insert(local);
            }
        }
        let context_bounds = vec![[0; 2]; definitions.len()];
        let mut snapshot = Self {
            scoped,
            assembly,
            manifest,
            definitions,
            occurrences,
            occurrence_definitions,
            definition_occurrences,
            node_names,
            context_bounds,
        };
        for ordinal in 0..snapshot.occurrences.len() {
            let definition = snapshot.occurrence_definitions[ordinal];
            snapshot.context_bounds[definition][0] = snapshot.context_bounds[definition][0]
                .max(snapshot.occurrences[ordinal].path.len());
            snapshot.context_bounds[definition][1] = snapshot.context_bounds[definition][1]
                .max(snapshot.ancestor_signature(ordinal).len());
        }
        Ok(snapshot)
    }

    pub(crate) fn context_bounds(&self, definition: usize) -> [usize; 2] {
        self.context_bounds
            .get(definition)
            .copied()
            .unwrap_or_default()
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn node_name_origin(&self, path: &[usize]) -> NameOrigin {
        self.node_names
            .get(path)
            .copied()
            .unwrap_or(NameOrigin::Generated)
    }

    pub fn assembly(&self) -> &Assembly {
        &self.assembly
    }

    pub fn definitions(&self) -> impl Iterator<Item = &Definition> {
        self.definitions.iter()
    }

    pub fn definition(&self, ordinal: usize) -> Option<&Definition> {
        self.definitions.get(ordinal)
    }

    pub fn occurrences(&self) -> &[Occurrence] {
        &self.occurrences
    }

    pub(crate) fn occurrence_part(&self, ordinal: usize) -> Option<&golf_core::part::Part> {
        let part = &self.definition(self.occurrence_definition(ordinal)?)?.part;
        Some(
            self.scoped
                .get(&(part.key(), self.occurrences[ordinal].owner))
                .unwrap_or(part),
        )
    }

    pub(crate) fn has_scoped_owners(&self, definition: usize) -> bool {
        self.definition(definition).is_some_and(|entry| {
            self.definition_occurrences(definition)
                .iter()
                .any(|&index| {
                    self.scoped
                        .contains_key(&(entry.part.key(), self.occurrences[index].owner))
                })
        })
    }
    pub fn occurrence_definition(&self, ordinal: usize) -> Option<usize> {
        self.occurrence_definitions.get(ordinal).copied()
    }

    pub fn definition_occurrences(&self, ordinal: usize) -> &[usize] {
        self.definition_occurrences
            .get(ordinal)
            .map_or(&[], Vec::as_slice)
    }

    pub fn ancestry(&self, ordinal: usize) -> Option<Vec<PathMember<'_>>> {
        let occurrence = self.occurrences.get(ordinal)?;
        (0..=occurrence.path.len())
            .map(
                |depth| match self.assembly.child_at(&occurrence.path[..depth])? {
                    Child::Node(key) => {
                        let node = self.assembly.assembly_node(key).ok()?;
                        Some(PathMember {
                            name: &node.name,
                            placement: node.placement,
                        })
                    }
                    Child::Leaf(key) => {
                        let leaf = self.assembly.placed_body(key).ok()?;
                        Some(PathMember {
                            name: &leaf.name,
                            placement: leaf.placement,
                        })
                    }
                },
            )
            .collect()
    }

    pub fn reference(&self, kind: EntityKind, ordinal: usize) -> Option<EntityRef> {
        let count = match kind {
            EntityKind::Definition => self.definitions.len(),
            EntityKind::Occurrence => self.occurrences.len(),
        };
        (ordinal < count).then(|| EntityRef {
            snapshot: self.manifest.id.clone(),
            kind,
            ordinal,
        })
    }

    pub fn contains(&self, reference: &EntityRef) -> bool {
        reference.snapshot == self.manifest.id
            && self.reference(reference.kind, reference.ordinal).is_some()
    }
}
