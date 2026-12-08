/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use serde::Deserialize;
use serde::Serialize;

use crate::EntityKind;
use crate::EntityRef;
use crate::Snapshot;
use crate::SnapshotId;

/// The correction format accepted by this implementation.
pub const CORRECTION_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Correction {
    MatchDefinition { old: EntityRef, new: EntityRef },
    RejectPair { old: EntityRef, new: EntityRef },
    MarkNew { new: EntityRef },
    MarkRemoved { old: EntityRef },
    Split { old: EntityRef, new: Vec<EntityRef> },
    Merge { old: Vec<EntityRef>, new: EntityRef },
    MatchOccurrence { old: EntityRef, new: EntityRef },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Corrections {
    pub version: u32,
    pub old_snapshot: SnapshotId,
    pub new_snapshot: SnapshotId,
    pub corrections: Vec<Correction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relationship {
    pub old: Vec<EntityRef>,
    pub new: Vec<EntityRef>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Constraints {
    effective: Vec<Correction>,
    definition_pairs: BTreeSet<(usize, usize)>,
    definition_claims: BTreeSet<(usize, usize)>,
    occurrence_pairs: BTreeSet<(usize, usize)>,
    rejected: BTreeSet<(usize, usize)>,
    new: BTreeSet<EntityRef>,
    removed: BTreeSet<EntityRef>,
    splits: Vec<Relationship>,
    merges: Vec<Relationship>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConstraintError {
    #[error("unsupported correction version {0}")]
    Version(u32),
    #[error("corrections belong to different snapshots")]
    Snapshots,
    #[error("unknown or stale {side} reference {reference:?}")]
    Reference {
        side: &'static str,
        reference: EntityRef,
    },
    #[error("correction requires {expected:?}, received {reference:?}")]
    Kind {
        expected: EntityKind,
        reference: EntityRef,
    },
    #[error(
        "group members must have one scope, be distinct, and contain at least two plural members"
    )]
    Group,
    #[error("conflicting corrections for {reference:?}: {reason}")]
    Conflict {
        reference: EntityRef,
        reason: &'static str,
    },
}

impl Corrections {
    pub fn validate(&self, old: &Snapshot, new: &Snapshot) -> Result<Constraints, ConstraintError> {
        if self.version != CORRECTION_VERSION {
            return Err(ConstraintError::Version(self.version));
        }
        if self.old_snapshot != old.manifest().id || self.new_snapshot != new.manifest().id {
            return Err(ConstraintError::Snapshots);
        }
        let mut effective = self.corrections.clone();
        effective
            .iter_mut()
            .for_each(|correction| match correction {
                Correction::Split { new, .. } => new.sort(),
                Correction::Merge { old, .. } => old.sort(),
                _ => (),
            });
        effective.sort();
        effective.dedup();
        let mut result = Constraints {
            effective,
            definition_pairs: BTreeSet::new(),
            definition_claims: BTreeSet::new(),
            occurrence_pairs: BTreeSet::new(),
            rejected: BTreeSet::new(),
            new: BTreeSet::new(),
            removed: BTreeSet::new(),
            splits: Vec::new(),
            merges: Vec::new(),
        };
        for correction in &result.effective {
            let (olds, news, required) = match correction {
                Correction::MatchDefinition { old, new } | Correction::RejectPair { old, new } => {
                    (vec![old], vec![new], Some(EntityKind::Definition))
                }
                Correction::MatchOccurrence { old, new } => {
                    (vec![old], vec![new], Some(EntityKind::Occurrence))
                }
                Correction::MarkNew { new } => (vec![], vec![new], None),
                Correction::MarkRemoved { old } => (vec![old], vec![], None),
                Correction::Split { old, new } => (vec![old], new.iter().collect(), None),
                Correction::Merge { old, new } => (old.iter().collect(), vec![new], None),
            };
            for (snapshot, side, references) in [(old, "old", &olds), (new, "new", &news)] {
                for &reference in references {
                    if !snapshot.contains(reference) {
                        return Err(ConstraintError::Reference {
                            side,
                            reference: reference.clone(),
                        });
                    }
                    if let Some(expected) = required
                        && reference.kind != expected
                    {
                        return Err(ConstraintError::Kind {
                            expected,
                            reference: reference.clone(),
                        });
                    }
                }
            }
            match correction {
                Correction::MatchDefinition { old, new } => {
                    result.definition_pairs.insert((old.ordinal, new.ordinal));
                }
                Correction::MatchOccurrence { old: a, new: b } => {
                    result.occurrence_pairs.insert((a.ordinal, b.ordinal));
                }
                Correction::RejectPair { old, new } => {
                    result.rejected.insert((old.ordinal, new.ordinal));
                }
                Correction::MarkNew { new } => {
                    result.new.insert(new.clone());
                }
                Correction::MarkRemoved { old } => {
                    result.removed.insert(old.clone());
                }
                Correction::Split { old, new } => {
                    validate_group(old, new)?;
                    result.splits.push(Relationship {
                        old: vec![old.clone()],
                        new: new.clone(),
                    });
                }
                Correction::Merge { old, new } => {
                    validate_group(new, old)?;
                    result.merges.push(Relationship {
                        old: old.clone(),
                        new: vec![new.clone()],
                    });
                }
            }
        }
        // Group membership owns the relationship at that scope. Overlapping groups require one
        // combined constraint instead of an order-dependent sequence of assignments.
        let mut owners = BTreeSet::new();
        for group in result.splits.iter().chain(&result.merges) {
            for (side, members) in [(0, &group.old), (1, &group.new)] {
                for member in members {
                    if !owners.insert((side, member.clone())) {
                        return Err(conflict(member, "overlapping relationship groups"));
                    }
                }
            }
            for a in &group.old {
                for b in &group.new {
                    match a.kind {
                        EntityKind::Definition => {
                            result.definition_pairs.insert((a.ordinal, b.ordinal));
                        }
                        EntityKind::Occurrence => {
                            result.occurrence_pairs.insert((a.ordinal, b.ordinal));
                        }
                    }
                }
            }
        }
        result.definition_claims = result.definition_pairs.clone();
        for &(a, b) in &result.occurrence_pairs {
            let ad = old.occurrence_definition(a).ok_or(ConstraintError::Group)?;
            let bd = new.occurrence_definition(b).ok_or(ConstraintError::Group)?;
            result.definition_pairs.insert((ad, bd));
            for (snapshot, ordinal, absent) in [(old, a, &result.removed), (new, b, &result.new)] {
                let reference = EntityRef {
                    snapshot: snapshot.manifest().id.clone(),
                    kind: EntityKind::Occurrence,
                    ordinal,
                };
                if absent.contains(&reference) {
                    return Err(conflict(
                        &reference,
                        "occurrence is both matched and absent",
                    ));
                }
            }
        }
        for &(a, b) in &result.definition_pairs {
            let ar = EntityRef {
                snapshot: old.manifest().id.clone(),
                kind: EntityKind::Definition,
                ordinal: a,
            };
            let br = EntityRef {
                snapshot: new.manifest().id.clone(),
                kind: EntityKind::Definition,
                ordinal: b,
            };
            if result.removed.contains(&ar) || result.new.contains(&br) {
                return Err(conflict(&br, "definition is both matched and absent"));
            }
            if result.rejected.contains(&(a, b)) {
                return Err(conflict(&br, "pair is both matched and rejected"));
            }
        }
        result.validate_claims(old, new)?;
        Ok(result)
    }
}

fn validate_group(single: &EntityRef, plural: &[EntityRef]) -> Result<(), ConstraintError> {
    if plural.len() < 2
        || plural.iter().any(|member| member.kind != single.kind)
        || plural.windows(2).any(|pair| pair[0] == pair[1])
    {
        return Err(ConstraintError::Group);
    }
    Ok(())
}

fn conflict(reference: &EntityRef, reason: &'static str) -> ConstraintError {
    ConstraintError::Conflict {
        reference: reference.clone(),
        reason,
    }
}

impl Constraints {
    fn validate_claims(&self, old: &Snapshot, new: &Snapshot) -> Result<(), ConstraintError> {
        for (kind, pairs) in [
            (EntityKind::Definition, &self.definition_claims),
            (EntityKind::Occurrence, &self.occurrence_pairs),
        ] {
            let mut old_claims = BTreeMap::<usize, BTreeSet<usize>>::new();
            let mut new_claims = BTreeMap::<usize, BTreeSet<usize>>::new();
            pairs.iter().for_each(|&(a, b)| {
                old_claims.entry(a).or_default().insert(b);
                new_claims.entry(b).or_default().insert(a);
            });
            for (side, claims, groups, snapshot) in [
                (0, old_claims, &self.splits, old),
                (1, new_claims, &self.merges, new),
            ] {
                for (ordinal, others) in claims {
                    if others.len() <= 1 || (side == 0 && kind == EntityKind::Definition) {
                        continue;
                    }
                    let permitted = groups.iter().any(|group| {
                        let (single, plural) = if side == 0 {
                            (&group.old, &group.new)
                        } else {
                            (&group.new, &group.old)
                        };
                        single[0].kind == kind
                            && single[0].ordinal == ordinal
                            && plural
                                .iter()
                                .map(|reference| reference.ordinal)
                                .collect::<BTreeSet<_>>()
                                == others
                    });
                    if !permitted {
                        return Err(conflict(
                            &EntityRef {
                                snapshot: snapshot.manifest().id.clone(),
                                kind,
                                ordinal,
                            },
                            "multiple claims require an explicit split or merge",
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn effective(&self) -> &[Correction] {
        &self.effective
    }
    pub fn definition_pairs(&self) -> &BTreeSet<(usize, usize)> {
        &self.definition_pairs
    }
    /// Definition-wide constraints, excluding pairs nominated only by occurrence corrections.
    pub fn definition_claims(&self) -> &BTreeSet<(usize, usize)> {
        &self.definition_claims
    }
    pub fn occurrence_pairs(&self) -> &BTreeSet<(usize, usize)> {
        &self.occurrence_pairs
    }
    pub fn rejected(&self) -> &BTreeSet<(usize, usize)> {
        &self.rejected
    }
    pub fn marked_new(&self) -> &BTreeSet<EntityRef> {
        &self.new
    }
    pub fn marked_removed(&self) -> &BTreeSet<EntityRef> {
        &self.removed
    }
    pub fn splits(&self) -> &[Relationship] {
        &self.splits
    }
    pub fn merges(&self) -> &[Relationship] {
        &self.merges
    }
}
