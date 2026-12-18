/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;

use golf_core::part as kernel;
use serde::Deserialize;
use serde::Serialize;

use crate::Error;
use crate::Id;
use crate::Model;
use crate::Part;
use crate::PartRevision;

/// The source revision and current tracking numbers of one definition in a view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefinitionIds {
    /// The revision before the view assigned file-local ownership.
    pub revision: PartRevision,
    /// Tracking numbers in body, vertex, edge, face, mark, thread and face note order.
    /// Each row follows its record table. Marks follow face groups, then each group's marks.
    pub numbers: [Vec<String>; 7],
}

impl Part {
    fn record_ids(&self) -> [Vec<Id>; 7] {
        [
            self.ownership.bodies.iter().map(|r| r.id).collect(),
            self.vertices.iter().map(|r| r.id).collect(),
            self.edges.iter().map(|r| r.id).collect(),
            self.faces.iter().map(|r| r.id).collect(),
            self.marks
                .iter()
                .flat_map(|group| group.marks.iter().map(|r| r.id))
                .collect(),
            self.threads.iter().map(|r| r.id).collect(),
            self.face_notes.iter().map(|r| r.id).collect(),
        ]
    }
}

fn numbers<T: kernel::Tracked>(part: &kernel::Part, ids: Vec<Id>) -> Result<Vec<String>, Error> {
    let tracked: HashMap<_, _> = part
        .tracked::<T>()
        .map(|(key, id)| (Id::from(key), id.value()))
        .collect();
    ids.into_iter()
        .map(|key| {
            tracked
                .get(&key)
                .map(|n| format!("{n:016x}"))
                .ok_or(Error::Identity)
        })
        .collect()
}

impl DefinitionIds {
    /// The identities in the order of the records in `row`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Identity`] if the revision differs or a record has no tracking number.
    pub fn from_part(part: &kernel::Part, row: &Part) -> Result<Self, Error> {
        let revision = PartRevision(part.key());
        if revision != row.ownership.part {
            return Err(Error::Identity);
        }
        let [bodies, vertices, edges, faces, marks, threads, notes] = row.record_ids();
        Ok(Self {
            revision,
            numbers: [
                numbers::<kernel::Body>(part, bodies)?,
                numbers::<kernel::Vertex>(part, vertices)?,
                numbers::<kernel::Edge>(part, edges)?,
                numbers::<kernel::Face>(part, faces)?,
                numbers::<kernel::Mark>(part, marks)?,
                numbers::<kernel::ThreadNote>(part, threads)?,
                numbers::<kernel::FaceNote>(part, notes)?,
            ],
        })
    }

    pub(crate) fn check(rows: Option<&[Self]>, count: usize) -> Result<(), Error> {
        let Some(rows) = rows else { return Ok(()) };
        let mut revisions = HashSet::new();
        if rows.len() != count
            || rows.iter().any(|row| {
                row.revision.is_file_local()
                    || !revisions.insert(row.revision)
                    || row.numbers.iter().any(|values| {
                        let mut seen = HashSet::new();
                        values.iter().any(|s| {
                            s.len() != 16
                                || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                                || !seen.insert(s)
                        })
                    })
            })
        {
            return Err(Error::Identity);
        }
        Ok(())
    }
}

impl Model {
    pub(crate) fn check_identities(&self) -> Result<(), Error> {
        DefinitionIds::check(self.identities.as_deref(), self.parts.len())?;
        if let Some(rows) = &self.identities {
            for (row, part) in rows.iter().zip(&self.parts) {
                for (values, ids) in row.numbers.iter().zip(part.record_ids()) {
                    if values.len() != ids.len()
                        || ids.iter().collect::<HashSet<_>>().len() != ids.len()
                    {
                        return Err(Error::Identity);
                    }
                }
            }
        }
        Ok(())
    }
}

impl DefinitionIds {
    pub(crate) fn sort_by_record(&mut self, part: &Part) {
        for (numbers, keys) in self.numbers.iter_mut().zip(part.record_ids()) {
            let mut pairs: Vec<_> = keys.into_iter().zip(std::mem::take(numbers)).collect();
            pairs.sort_unstable_by_key(|p| p.0);
            numbers.extend(pairs.into_iter().map(|p| p.1));
        }
    }

    fn restore_order(&mut self, part: &Part) -> Result<(), Error> {
        for (numbers, keys) in self.numbers.iter_mut().zip(part.record_ids()) {
            if numbers.len() != keys.len() {
                return Err(Error::Identity);
            }
            let mut order: Vec<_> = (0..keys.len()).collect();
            order.sort_unstable_by_key(|&i| keys[i]);
            let sorted = std::mem::replace(numbers, vec![String::new(); keys.len()]);
            for (i, value) in order.into_iter().zip(sorted) {
                numbers[i] = value;
            }
        }
        Ok(())
    }
}

impl Model {
    fn rekey(&mut self, revisions: &[PartRevision]) -> Result<(), Error> {
        let mut map = HashMap::new();
        for (part, &revision) in self.parts.iter_mut().zip(revisions) {
            map.insert(
                std::mem::replace(&mut part.ownership.part, revision),
                revision,
            );
        }
        for id in self
            .assembly
            .leaves
            .iter_mut()
            .map(|l| &mut l.part)
            .chain(self.script_uses.iter_mut().flatten().map(|u| &mut u.part))
        {
            *id = *map.get(id).ok_or(Error::Identity)?;
        }
        Ok(())
    }

    pub(crate) fn apply_view(
        &mut self,
        change: &crate::Change,
    ) -> Result<Vec<(crate::LeafId, Vec<crate::LeafId>)>, Error> {
        let refresh = |_| Error::Change(crate::ChangeError::RefreshRequired);
        self.check_identities().map_err(refresh)?;
        let mut staged = self.clone();
        let mut rows = staged.identities.take().ok_or(Error::Identity)?;
        let local: Vec<_> = staged.parts.iter().map(|p| p.ownership.part).collect();
        staged
            .rekey(&rows.iter().map(|row| row.revision).collect::<Vec<_>>())
            .map_err(refresh)?;
        let mut replacements = Vec::new();
        if change.occurrences.is_some() {
            return Err(Error::Change(crate::ChangeError::Mixed));
        }
        for c in &change.parts {
            let Some(mut next) = c
                .identity
                .clone()
                .filter(|row| row.revision == c.versions.target)
            else {
                return Err(refresh(Error::Identity));
            };
            let index = rows
                .iter()
                .position(|r| r.revision == c.versions.source)
                .or_else(|| {
                    rows.iter()
                        .position(|r| Some(r.revision) == c.versions.origin)
                })
                .ok_or(Error::Change(crate::ChangeError::WrongBase))?;
            replacements.extend(staged.apply(&crate::Change {
                parts: vec![c.clone()],
                ..Default::default()
            })?);
            if staged.parts.len() != local.len() {
                return Err(refresh(Error::Identity));
            }
            next.restore_order(&staged.parts[index]).map_err(refresh)?;
            rows[index] = next;
        }
        staged.rekey(&local).map_err(refresh)?;
        staged.identities = Some(rows);
        staged.check_identities().map_err(refresh)?;
        *self = staged;
        Ok(replacements)
    }
}
