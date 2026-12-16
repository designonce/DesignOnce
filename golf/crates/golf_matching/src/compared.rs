/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! In-memory assemblies to compare, and their comparison definitions: each distinct pair of a
//! part and the owners its placements select.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;

use golf_core::part::OccurrenceId;
use golf_core::part::OccurrenceRef;
use golf_core::part::Owner;
use golf_core::part::Part;
use golf_spaces::Isometry3;
use golf_spaces::Rigid;
use serde::Deserialize;
use serde::Serialize;

/// One assembly to compare, read from memory. Shared parts appear once in `parts`.
pub struct ComparedAssembly {
    pub root: OccurrenceId,
    pub parts: Vec<Arc<Part>>,
    pub occurrences: Vec<InputOccurrence>,
    /// `None` for an assembly that was not imported: only the supplied content is compared.
    pub import: Option<ImportEvidence>,
}

/// One placement of a part.
pub struct InputOccurrence {
    pub reference: OccurrenceRef,
    /// Index into [`ComparedAssembly::parts`].
    pub part: usize,
    /// The selected owners; `None` selects the part's product. An empty selection compares no
    /// geometry and is never expanded.
    pub owners: Option<Vec<Owner>>,
    /// World from part, composed through every parent.
    pub world: Rigid<Isometry3>,
    pub name: String,
    pub path_names: Vec<String>,
}

/// What an importer reported about how much of its file it read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportEvidence {
    pub warnings: Vec<String>,
    /// How many warnings describe validated repairs that kept all geometry.
    pub repairs: usize,
    pub complete: bool,
    pub faces_skipped: usize,
}

impl ImportEvidence {
    /// Whether an absence on this side may come from content the importer did not read.
    pub fn may_omit(&self) -> bool {
        !self.complete || self.faces_skipped > 0 || self.warnings.len() != self.repairs
    }
}

/// Names a comparison definition by its part and selected owners. `owners: None` names the
/// product in [`ComparisonDefinition::key`], and the part's only placed selection in
/// [`ComparisonDefinitions::resolve`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DefinitionKey {
    pub part: usize,
    pub owners: Option<Vec<Owner>>,
}

/// A part with one effective owner selection, and the placements that select it.
pub struct ComparisonDefinition {
    /// Canonical: `owners` is `None` when the selection equals the product.
    pub key: DefinitionKey,
    pub part: Arc<Part>,
    /// Sorted, without duplicates, never empty.
    pub owners: Vec<Owner>,
    /// Indices into [`ComparedAssembly::occurrences`], ascending.
    pub occurrences: Vec<usize>,
}

/// The comparison definitions of one assembly, in order of first placement.
pub struct ComparisonDefinitions {
    definitions: Vec<ComparisonDefinition>,
    occurrence_definitions: Vec<Option<usize>>,
    worlds: Vec<Rigid<Isometry3>>,
    names: Vec<String>,
    references: HashMap<OccurrenceRef, usize>,
    import: Option<ImportEvidence>,
}

#[derive(Debug, thiserror::Error)]
pub enum InputError {
    #[error("occurrence {occurrence} refers to part {part}, but the assembly has {parts} parts")]
    UnknownPart {
        occurrence: usize,
        part: usize,
        parts: usize,
    },
    #[error("occurrence {occurrence} selects an owner its part does not have: {owner:?}")]
    UnknownOwner { occurrence: usize, owner: Owner },
    #[error("occurrence {occurrence}'s part cannot say which owners make its product: {source}")]
    Product {
        occurrence: usize,
        source: golf_core::part::TrackingError,
    },
    #[error("occurrence {0} is not under the assembly root")]
    WrongRoot(usize),
    #[error("occurrences {0} and {1} have the same reference")]
    DuplicateReference(usize, usize),
    #[error("part {0} is not placed with any selected geometry")]
    NotPlaced(usize),
    #[error("part {part} is placed with {choices:?} owner selections; name the owners to compare")]
    Ambiguous {
        part: usize,
        choices: Vec<Vec<Owner>>,
    },
    #[error(
        "part {part} is never placed with owners {owners:?}; placed selections are {choices:?}"
    )]
    NotSelected {
        part: usize,
        owners: Vec<Owner>,
        choices: Vec<Vec<Owner>>,
    },
}

fn canonical(owners: &[Owner]) -> Vec<Owner> {
    let mut owners = owners.to_vec();
    owners.sort_unstable();
    owners.dedup();
    owners
}

impl ComparisonDefinitions {
    /// Groups the placements by part and effective owner set. Equal selections share one
    /// definition, whatever their order and whether given explicitly or as the product.
    ///
    /// # Errors
    ///
    /// [`InputError`] when an occurrence names an absent part or owner, is outside the root or
    /// repeats a reference, or a part's product cannot be resolved.
    pub fn new(assembly: &ComparedAssembly) -> Result<Self, InputError> {
        let mut products = BTreeMap::<usize, Vec<Owner>>::new();
        let mut by_key = BTreeMap::<(usize, Vec<Owner>), usize>::new();
        let mut definitions = Vec::<ComparisonDefinition>::new();
        let mut occurrence_definitions = Vec::with_capacity(assembly.occurrences.len());
        let mut references = HashMap::with_capacity(assembly.occurrences.len());
        for (index, occurrence) in assembly.occurrences.iter().enumerate() {
            if occurrence.reference.root != assembly.root {
                return Err(InputError::WrongRoot(index));
            }
            if let Some(first) = references.insert(occurrence.reference.clone(), index) {
                return Err(InputError::DuplicateReference(first, index));
            }
            let part = assembly
                .parts
                .get(occurrence.part)
                .ok_or(InputError::UnknownPart {
                    occurrence: index,
                    part: occurrence.part,
                    parts: assembly.parts.len(),
                })?;
            let product = match products.entry(occurrence.part) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(canonical(&part.product_owners().map_err(|source| {
                        InputError::Product {
                            occurrence: index,
                            source,
                        }
                    })?))
                }
            };
            let owners = match &occurrence.owners {
                None => product.clone(),
                Some(owners) => {
                    let owners = canonical(owners);
                    if let Some(&owner) = owners.iter().find(|&&o| !part.owners().any(|p| p == o)) {
                        return Err(InputError::UnknownOwner {
                            occurrence: index,
                            owner,
                        });
                    }
                    owners
                }
            };
            if owners.is_empty() {
                occurrence_definitions.push(None);
                continue;
            }
            let is_product = owners == *product;
            let definition = *by_key
                .entry((occurrence.part, owners.clone()))
                .or_insert_with(|| {
                    definitions.push(ComparisonDefinition {
                        key: DefinitionKey {
                            part: occurrence.part,
                            owners: (!is_product).then(|| owners.clone()),
                        },
                        part: part.clone(),
                        owners,
                        occurrences: Vec::new(),
                    });
                    definitions.len() - 1
                });
            definitions[definition].occurrences.push(index);
            occurrence_definitions.push(Some(definition));
        }
        Ok(Self {
            definitions,
            occurrence_definitions,
            worlds: assembly.occurrences.iter().map(|o| o.world).collect(),
            names: assembly
                .occurrences
                .iter()
                .map(|o| o.name.clone())
                .collect(),
            references,
            import: assembly.import.clone(),
        })
    }

    pub fn definitions(&self) -> &[ComparisonDefinition] {
        &self.definitions
    }

    /// `None` for an occurrence with an empty selection, or an index out of range.
    pub fn occurrence_definition(&self, occurrence: usize) -> Option<usize> {
        self.occurrence_definitions
            .get(occurrence)
            .copied()
            .flatten()
    }

    pub fn occurrence_world(&self, occurrence: usize) -> Option<Rigid<Isometry3>> {
        self.worlds.get(occurrence).copied()
    }

    pub fn occurrence_name(&self, occurrence: usize) -> Option<&str> {
        self.names.get(occurrence).map(String::as_str)
    }

    pub fn occurrence(&self, reference: &OccurrenceRef) -> Option<usize> {
        self.references.get(reference).copied()
    }

    pub fn occurrence_count(&self) -> usize {
        self.occurrence_definitions.len()
    }

    pub fn import(&self) -> Option<&ImportEvidence> {
        self.import.as_ref()
    }

    /// The definition `key` names. Without owners, the part must have exactly one placed
    /// selection; with owners, they must equal a placed selection in any order.
    ///
    /// # Errors
    ///
    /// [`InputError::NotPlaced`], [`InputError::Ambiguous`] or [`InputError::NotSelected`], each
    /// listing the placed selections to choose from.
    pub fn resolve(&self, key: &DefinitionKey) -> Result<usize, InputError> {
        let placed = self
            .definitions
            .iter()
            .enumerate()
            .filter(|(_, d)| d.key.part == key.part)
            .collect::<Vec<_>>();
        let choices = || placed.iter().map(|(_, d)| d.owners.clone()).collect();
        match &key.owners {
            None => match placed.as_slice() {
                [] => Err(InputError::NotPlaced(key.part)),
                [(index, _)] => Ok(*index),
                _ => Err(InputError::Ambiguous {
                    part: key.part,
                    choices: choices(),
                }),
            },
            Some(owners) => {
                let owners = canonical(owners);
                placed
                    .iter()
                    .find(|(_, d)| d.owners == owners)
                    .map(|(index, _)| *index)
                    .ok_or_else(|| InputError::NotSelected {
                        part: key.part,
                        owners,
                        choices: choices(),
                    })
            }
        }
    }
}

#[cfg(test)]
mod import_tests {
    use super::ImportEvidence;

    #[test]
    fn a_repaired_void_keeps_the_warning_without_implying_an_omission() {
        let mut import = ImportEvidence {
            warnings: vec!["repaired cavity".into()],
            repairs: 1,
            complete: true,
            faces_skipped: 0,
        };
        assert!(!import.may_omit());
        import.warnings.push("NotPlaced".into());
        assert!(import.may_omit());
        import.warnings.pop();
        import.faces_skipped = 1;
        assert!(import.may_omit());
    }
}
