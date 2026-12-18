/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt::Write as _;

use sha2::Digest;
use sha2::Sha256;

use crate::Error;
use crate::File;
use crate::Index;
use crate::Model;
use crate::Part;
use crate::PartRef;
use crate::PartRevision;
use crate::RecordError;
use crate::SplitError;
use crate::TreeError;

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut text = String::with_capacity(64);
    for byte in digest {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn is_valid_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Index {
    pub(crate) fn check_tables(&self) -> Result<(), Error> {
        crate::DefinitionIds::check(self.identities.as_deref(), self.parts.len())?;
        let mut sizes = HashMap::with_capacity(self.parts.len());
        for part in &self.parts {
            if !is_valid_digest(&part.sha256) {
                return Err(Error::Split(SplitError::InvalidDigest));
            }
            if let Some(&existing) = sizes.get(part.sha256.as_str())
                && existing != part.size
            {
                return Err(Error::Split(SplitError::SizeMismatch {
                    sha256: part.sha256.clone(),
                    expected: existing,
                    actual: part.size,
                }));
            }
            sizes.insert(part.sha256.as_str(), part.size);
        }
        let count = u64::try_from(self.parts.len())?;
        let valid_row = |part: PartRevision| {
            part.is_file_local() && part.0.version() == 1 && (1..=count).contains(&part.0.part())
        };
        if !self.assembly.leaves.iter().all(|leaf| valid_row(leaf.part))
            || !self
                .script_uses
                .iter()
                .flatten()
                .all(|member| valid_row(member.part))
        {
            return Err(Error::Tree(TreeError::MissingLeafPart));
        }
        self.assembly
            .validate_occurrences(self.script_uses.as_deref())?;
        if let Some(layout) = &self.layout {
            layout.validate(self.parts.len())?;
            if !self.assembly.retired.is_empty() {
                return Err(Error::Tree(TreeError::NativeHistory));
            }
            if layout
                .assemblies
                .iter()
                .flat_map(|a| &a.children)
                .chain(&layout.roots)
                .any(|row| row.bodies.is_some())
                || self.script_uses.is_none()
            {
                return Err(Error::Tree(TreeError::LayoutMismatch));
            }
        }
        Ok(())
    }
}

/// One encoded [`File::Part`] file paired with its 64-digit lowercase hex SHA-256 digest.
pub type EncodedPart = (String, Vec<u8>);

struct DecodedPart {
    size: u64,
    part: Part,
    slots: Option<[Vec<u32>; 3]>,
}

/// Splits a whole [`Model`] into an [`Index`] and its distinct encoded [`File::Part`] files.
///
/// Each part row in `model` is assigned `PartRevision::file_local(row + 1)` in the index's leaves
/// and script uses, and encoded as a [`File::Part`] with `ownership.part` set to
/// [`PartRevision::file_local(1)`](PartRevision::file_local) and its matching row of
/// [`Model::script_slots`]. The returned part list contains each distinct `(sha256, bytes)` pair
/// once, in first-seen row order.
///
/// # Errors
///
/// - [`RecordError::OpenBody`] when a body's bounding shell is open, a wire or a point.
/// - [`TreeError::ScriptSlots`] when [`Model::script_slots`] has no script uses or not one row per
///   part.
/// - [`TreeError::AssemblyId`] when a part revision is invalid or repeated.
/// - [`TreeError::MissingLeafPart`] when a leaf or script use names a part not in `model.parts`.
/// - The errors of [`Model::validate_layout`] and [`File::to_bytes`].
pub fn split(mut model: Model) -> Result<(Index, Vec<EncodedPart>), Error> {
    let open_body = |part: &Part| {
        part.ownership.bodies.iter().any(|body| {
            !body.bounding.closed || !matches!(body.bounding.contents, crate::Members::Faces(_))
        })
    };
    if model.parts.iter().any(open_body) {
        return Err(Error::Records(RecordError::OpenBody));
    }
    model.check_identities()?;
    if let Some(slots) = &model.script_slots
        && (model.script_uses.is_none() || slots.len() != model.parts.len())
    {
        return Err(Error::Tree(TreeError::ScriptSlots));
    }
    model.validate_layout()?;

    let mut ids = HashMap::with_capacity(model.parts.len());
    for (row, part) in model.parts.iter().enumerate() {
        let old = part.ownership.part;
        if old.0.part() == 0 || old.0.version() == 0 {
            return Err(Error::Tree(TreeError::AssemblyId));
        }
        let local = PartRevision::file_local(u64::try_from(row + 1)?);
        if ids.insert(old, local).is_some() {
            return Err(Error::Tree(TreeError::AssemblyId));
        }
    }
    let remap = |id: &mut PartRevision| {
        *id = ids
            .get(id)
            .copied()
            .ok_or(Error::Tree(TreeError::MissingLeafPart))?;
        Ok::<_, Error>(())
    };
    model
        .assembly
        .leaves
        .iter_mut()
        .try_for_each(|leaf| remap(&mut leaf.part))?;
    model
        .script_uses
        .iter_mut()
        .flatten()
        .try_for_each(|member| remap(&mut member.part))?;

    let part_count = model.parts.len();
    let slots_rows: Vec<Option<[Vec<u32>; 3]>> = match model.script_slots {
        Some(rows) => rows.into_iter().map(Some).collect(),
        None => vec![None; part_count],
    };
    let mut refs = Vec::with_capacity(part_count);
    let mut part_files = Vec::new();
    let mut seen = HashSet::new();
    for (mut part, slots) in model.parts.into_iter().zip(slots_rows) {
        part.ownership.part = PartRevision::file_local(1);
        let bytes = File::Part {
            part: Box::new(part),
            slots,
        }
        .to_bytes()?;
        let sha256 = sha256_hex(&bytes);
        let size = u64::try_from(bytes.len())?;
        refs.push(PartRef {
            sha256: sha256.clone(),
            size,
        });
        if seen.insert(sha256.clone()) {
            part_files.push((sha256, bytes));
        }
    }
    let index = Index {
        parts: refs,
        warnings: model.warnings,
        display: model.display,
        assembly: model.assembly,
        script_uses: model.script_uses,
        layout: model.layout,
        identities: model.identities,
    };
    index.check_tables()?;
    Ok((index, part_files))
}

/// Joins an [`Index`] and its encoded [`File::Part`] files into a whole [`Model`].
///
/// For each row in [`Index::parts`], this copies the decoded part matching that row's SHA-256
/// digest, sets its `ownership.part` to [`PartRevision::file_local(row + 1)`](PartRevision::file_local),
/// and rebuilds [`Model::script_slots`] from the part files' slot rows in row order. Each distinct
/// SHA-256 is looked up through `part_bytes`, verified against its digest and size, and decoded
/// once.
///
/// # Errors
///
/// - [`SplitError::MissingPart`] when `part_bytes` returns `None` for a SHA-256 in `index.parts`.
/// - [`SplitError::DigestMismatch`] when the supplied bytes do not hash to the listed SHA-256.
/// - [`SplitError::SizeMismatch`] when the supplied bytes' length disagrees with `PartRef::size`.
/// - [`SplitError::NotAPart`] when the supplied bytes are not a [`File::Part`].
/// - [`SplitError::MixedSlots`] when some part files carry `slots` and others do not.
/// - [`TreeError::ScriptSlots`] when part files carry `slots` but `index.script_uses` is `None`.
/// - The errors of [`File::from_bytes`] and [`Model::validate_layout`].
pub fn join<B: AsRef<[u8]>>(
    index: &Index,
    mut part_bytes: impl FnMut(&str) -> Option<B>,
) -> Result<Model, Error> {
    index.check_tables()?;
    let mut cache: HashMap<&str, DecodedPart> = HashMap::new();
    let mut parts = Vec::with_capacity(index.parts.len());
    let mut row_slots = Vec::with_capacity(index.parts.len());

    for (row, entry) in index.parts.iter().enumerate() {
        let sha = entry.sha256.as_str();
        let cached = match cache.entry(sha) {
            std::collections::hash_map::Entry::Occupied(found) => found.into_mut(),
            std::collections::hash_map::Entry::Vacant(slot) => {
                let raw = part_bytes(sha).ok_or_else(|| {
                    Error::Split(SplitError::MissingPart {
                        sha256: entry.sha256.clone(),
                    })
                })?;
                let bytes = raw.as_ref();
                let actual_sha = sha256_hex(bytes);
                if actual_sha != entry.sha256 {
                    return Err(Error::Split(SplitError::DigestMismatch {
                        expected: entry.sha256.clone(),
                        actual: actual_sha,
                    }));
                }
                let actual_size = u64::try_from(bytes.len())?;
                if actual_size != entry.size {
                    return Err(Error::Split(SplitError::SizeMismatch {
                        sha256: entry.sha256.clone(),
                        expected: entry.size,
                        actual: actual_size,
                    }));
                }
                let File::Part { part, slots } = File::from_bytes(bytes)? else {
                    return Err(Error::Split(SplitError::NotAPart {
                        sha256: entry.sha256.clone(),
                    }));
                };
                slot.insert(DecodedPart {
                    size: actual_size,
                    part: *part,
                    slots,
                })
            }
        };
        if cached.size != entry.size {
            return Err(Error::Split(SplitError::SizeMismatch {
                sha256: entry.sha256.clone(),
                expected: entry.size,
                actual: cached.size,
            }));
        }
        let mut part = cached.part.clone();
        part.ownership.part = PartRevision::file_local(u64::try_from(row + 1)?);
        parts.push(part);
        row_slots.push(cached.slots.clone());
    }

    let script_slots = if index.parts.is_empty() {
        index.script_uses.as_ref().map(|_| Vec::new())
    } else if row_slots.iter().all(Option::is_some) {
        if index.script_uses.is_none() {
            return Err(Error::Tree(TreeError::ScriptSlots));
        }
        row_slots.into_iter().collect::<Option<Vec<_>>>()
    } else if row_slots.iter().all(Option::is_none) {
        None
    } else {
        return Err(Error::Split(SplitError::MixedSlots));
    };

    let model = Model {
        parts,
        warnings: index.warnings.clone(),
        display: index.display.clone(),
        assembly: index.assembly.clone(),
        script_uses: index.script_uses.clone(),
        script_slots,
        layout: index.layout.clone(),
        identities: index.identities.clone(),
    };
    model.check_identities()?;
    model.validate_layout()?;
    Ok(model)
}
