/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Compares each rebuilt target's prior and new saved models and records what each part changed.
//!
//! When an artifact page is recorded or a live server runs, the build graph worker writes a
//! per-publication snapshot in `.golf/compare/<generation>/` containing the prior and new saved
//! models. One child-process scheduler (`Diffs`) compares each snapshot in a child `golf live
//! diff-parts` process:
//!
//! - Reads both models' split `File::Index` page files to obtain each part row's SHA-256 and
//!   every placement (`[row, use]`) in leaf order.
//! - Pairs uses by the single-part rule or exact placement path, matching equal SHA and matrix
//!   first.
//! - Reuses cached comparison results by `(old SHA, new SHA)` under
//!   `.golf/part-changes/<writer version>/` with a per-pair OS file lock.
//! - Writes split change files into `.golf/page-files/` and emits `part_diff` records followed by
//!   one `part_diff_done` event per compared target.
//!
//! Children are killed at [`PART_LIMIT`] per pair, [`LOAD_LIMIT`] before pairing finishes, and
//! [`RUN_LIMIT`] after the build ends.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::io::BufRead;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::Weak;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use golf::modelling_api as api;
use golf::spaces::rounding;
use golf::transfer::Child as TransferChild;
use golf::transfer::Definition;
use golf::transfer::File as TransferFile;
use golf::transfer::Index as TransferIndex;
use golf::transfer::PlacementRecord;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use super::MAX_HIDDEN_FACES;
use super::MAX_HIDDEN_SOLIDS;
use super::MAX_PART_NAME;
use super::MAX_PLACEMENTS;
use super::MAX_REASON;
use crate::model_artifacts;
use crate::project::Project;

/// How long the exact Booleans of one part may take before the mesh Booleans take their place.
pub(crate) const EXACT_LIMIT: Duration = Duration::from_secs(5);
/// How long the work on one part pair may take in all.
pub(crate) const PART_LIMIT: Duration = Duration::from_secs(15);
/// How long a run's comparisons may go on after the build ends.
pub(crate) const RUN_LIMIT: Duration = Duration::from_secs(30);
/// How long a job may read the saved models and pair parts before the first pair starts.
pub(crate) const LOAD_LIMIT: Duration = Duration::from_secs(60);
/// How long a process waits for stopped comparison work to end and its children to be killed.
pub(crate) const STOP_WAIT: Duration = Duration::from_secs(2);
/// How old a comparison snapshot in `.golf/compare/` must be before runner startup removes it.
pub(crate) const SNAPSHOT_AGE: Duration = Duration::from_secs(60 * 60);
/// Parts with more faces are compared by their meshes only.
pub(crate) const MESH_FACES: usize = 1000;
/// The largest file written into `.golf/page-files/` for a change transfer.
const MAX_CHANGE_BYTES: usize = 12 * 1024 * 1024;
/// How often a worker checks for cancellation, deadline, and child lines.
const POLL: Duration = Duration::from_millis(100);
/// The share of the larger part's volume, and the least volume in mm³, below which a piece is too
/// small to show.
const SMALL_SHARE: f64 = 1e-6;
const SMALL_VOLUME: f64 = 1e-3;
/// The share of a part's size within which a face's measured area and centre count as equal in
/// its signature.
const SIGNATURE_SHARE: f64 = 1e-7;
/// The rounding terms each level of nesting adds to a placement: a matrix product sums four terms.
const PLACEMENT_TERMS: usize = 4;
/// The mesh settings of the change transfers: those of the parts' own transfers.
const CHORD: f64 = 0.1;
const ANGLE: f64 = 15.;
/// The colours of the solids in a change transfer.
const KEPT: api::Colour = colour(0.6, 0.64, 0.7);
const ADDED: api::Colour = colour(0.18, 0.72, 0.26);
const REMOVED: api::Colour = colour(0.86, 0.16, 0.14);

const fn colour(red: f32, green: f32, blue: f32) -> api::Colour {
    api::Colour {
        red,
        green,
        blue,
        alpha: None,
    }
}

/// A target publication reported by the build graph worker for comparison.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Publication {
    pub target: String,
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Merges `publication` into `list`, deduplicating by snapshot id (or by `(target, fingerprint)`
/// for failed snapshots with no snapshot id). Returns `true` if the entry was new.
pub(crate) fn push_publication(list: &mut Vec<Publication>, publication: Publication) -> bool {
    let duplicate = match &publication.snapshot {
        Some(id) => list.iter().any(|p| p.snapshot.as_deref() == Some(id)),
        None => list.iter().any(|p| {
            p.snapshot.is_none()
                && p.target == publication.target
                && p.fingerprint == publication.fingerprint
        }),
    };
    if duplicate {
        return false;
    }
    list.push(publication);
    true
}

/// Extracts compared publications from the final build-graph reply's `targets` map.
pub(crate) fn publications_from_targets(targets: &Value) -> Vec<Publication> {
    let Some(map) = targets.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (target, info) in map {
        let Some(fingerprint) = info["fingerprint"].as_str() else {
            continue;
        };
        if let Some(snapshot) = info["snapshot"].as_str() {
            if valid_snapshot_id(snapshot) {
                out.push(Publication {
                    target: target.clone(),
                    fingerprint: fingerprint.to_owned(),
                    snapshot: Some(snapshot.to_owned()),
                    reason: None,
                });
            } else {
                out.push(Publication {
                    target: target.clone(),
                    fingerprint: fingerprint.to_owned(),
                    snapshot: None,
                    reason: Some("invalid comparison snapshot id".to_owned()),
                });
            }
        } else if let Some(reason) = info["snapshot_error"].as_str() {
            out.push(Publication {
                target: target.clone(),
                fingerprint: fingerprint.to_owned(),
                snapshot: None,
                reason: Some(reason.to_owned()),
            });
        }
    }
    out
}

/// Parses a one-way `published` message from the build graph worker.
pub(crate) fn parse_published_message(value: &Value) -> Option<Publication> {
    let target = value["target"].as_str()?.to_owned();
    let fingerprint = value["fingerprint"].as_str()?.to_owned();
    let snapshot = value["snapshot"].as_str().map(str::to_owned);
    if snapshot.as_deref().is_some_and(|id| !valid_snapshot_id(id)) {
        return None;
    }
    let reason = value["reason"].as_str().map(str::to_owned);
    if snapshot.is_none() && reason.is_none() {
        return None;
    }
    Some(Publication {
        target,
        fingerprint,
        snapshot,
        reason,
    })
}

/// Whether `id` is a single 32-character lowercase hex UUID generation component.
pub(crate) fn valid_snapshot_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Folder holding per-publication comparison snapshots: `<root>/.golf/compare`.
pub(crate) fn compare_dir(root: &Path) -> PathBuf {
    root.join(".golf/compare")
}

/// Checked path `<root>/.golf/compare/<id>`, returning `None` if `id` is not a valid hex UUID.
pub(crate) fn snapshot_path(root: &Path, id: &str) -> Option<PathBuf> {
    valid_snapshot_id(id).then(|| compare_dir(root).join(id))
}

/// Removes `<root>/.golf/compare/<id>` if `id` is a valid hex UUID.
pub(crate) fn remove_snapshot(root: &Path, id: &str) {
    if let Some(path) = snapshot_path(root, id) {
        let _ = fs::remove_dir_all(path);
    }
}

/// Folder holding cached pair comparison results for `writer_version`:
/// `<root>/.golf/part-changes/<writer_version>`.
pub(crate) fn pair_cache_dir(root: &Path, writer_version: &str) -> PathBuf {
    root.join(".golf/part-changes").join(writer_version)
}

/// Removes comparison snapshots in `.golf/compare/` older than `max_age`.
pub(crate) fn clean_old_snapshots(root: &Path, max_age: Duration) {
    let dir = compare_dir(root);
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let is_old = |path: &Path| {
        let probe = path.join("new/.lock");
        let meta = fs::metadata(&probe).or_else(|_| fs::metadata(path));
        meta.and_then(|m| m.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|elapsed| elapsed > max_age)
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && is_old(&path) {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

/// `text` cut to at most `most` bytes, on a character boundary.
pub(crate) fn cut(mut text: String, most: usize) -> String {
    text.truncate(text.floor_char_boundary(most));
    text
}

/// Why a part could not be compared, or why its exact comparison gave way to the mesh one.
#[derive(Clone, Debug, thiserror::Error)]
enum Failure {
    #[error("the saved model before the run cannot be read: {0:#}")]
    OldModel(Arc<anyhow::Error>),
    #[error("the saved model cannot be read: {0:#}")]
    NewModel(Arc<anyhow::Error>),
    #[error("the saved model index cannot be read: {0}")]
    BadIndex(String),
    #[error("the part's page file cannot be read: {0}")]
    UnreadPart(String),
    #[error("the parts have more than {MESH_FACES} faces")]
    ManyFaces,
    #[error("the exact Booleans failed: {0}")]
    Exact(Box<api::ModelError>),
    #[error("the exact Booleans stopped with a panic")]
    Panicked,
    #[error("the exact Booleans took more than {0} s")]
    Slow(f64),
    #[error("the exact pieces cannot be read: {0}")]
    Pieces(Box<api::ModelError>),
    #[error("the {0} part's volume cannot be measured: {1}")]
    Volume(&'static str, Box<api::ModelError>),
    #[error("the exact pieces do not make up the {label} part ({total} of {volume} mm³)")]
    Unmade {
        label: &'static str,
        total: f64,
        volume: f64,
    },
    #[error("the mesh Booleans failed: {0}")]
    Mesh(Box<api::ModelError>),
    #[error("a region cannot be made a part: {0}")]
    Region(Box<api::ModelError>),
    #[error("{0}; {1}")]
    Both(Box<Failure>, Box<Failure>),
    #[error("the change cannot be written: {0}")]
    Unwritten(Box<api::ModelError>),
    #[error("the change cannot be saved: {0}")]
    Unsaved(Arc<io::Error>),
    #[error("the change's transfer is too large")]
    TooLarge,
    #[error("the change hides more than {MAX_HIDDEN_FACES} faces of {MAX_HIDDEN_SOLIDS} solids")]
    TooManyHidden,
}

// Indexing and pairing from split `File::Index`.

/// One part placement extracted from a split `File::Index` in `assembly.leaves` order, grouped by
/// occurrence per assembly node.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IndexUse {
    /// Row index in `index.parts`.
    pub row: usize,
    /// Placement index among all occurrences of `row` in `assembly.leaves` order.
    pub use_index: usize,
    /// Part file SHA-256 read from `index.parts[row].sha256`.
    pub sha: String,
    /// Exact placement path segments from below the root node down to the leaf name.
    pub path: Vec<String>,
    /// Accumulated part-to-world 4x4 column-major matrix (excludes `bodyToPart`).
    pub matrix: [f64; 16],
}

/// Extracts every part placement from `index` in `index.assembly.leaves` table order, grouping
/// sibling leaves that share one occurrence path into a single placement.
pub(crate) fn index_uses(index: &TransferIndex) -> Result<Vec<IndexUse>, String> {
    struct LeafParent {
        node_matrix: [f64; 16],
        prefix: Vec<String>,
        occurrence_path: Vec<golf::transfer::OccurrenceId>,
    }

    let nodes: HashMap<_, _> = index
        .assembly
        .nodes
        .iter()
        .map(|node| (node.id, node))
        .collect();
    let leaf_ids: HashSet<_> = index.assembly.leaves.iter().map(|leaf| leaf.id).collect();
    let mut visited = HashSet::new();
    let mut leaf_parents: HashMap<golf::transfer::LeafId, LeafParent> = HashMap::new();

    #[allow(clippy::too_many_arguments)]
    fn walk(
        nodes: &HashMap<golf::transfer::Id, &golf::transfer::AssemblyNode>,
        leaf_ids: &HashSet<golf::transfer::LeafId>,
        node_id: golf::transfer::Id,
        parent_matrix: &[f64; 16],
        prefix: &[String],
        occurrence_path: &[golf::transfer::OccurrenceId],
        is_root: bool,
        visited: &mut HashSet<golf::transfer::Id>,
        leaf_parents: &mut HashMap<golf::transfer::LeafId, LeafParent>,
    ) -> Result<(), String> {
        if !visited.insert(node_id) {
            return Err("cycle in assembly nodes".to_owned());
        }
        let node = nodes
            .get(&node_id)
            .ok_or_else(|| "missing assembly node".to_owned())?;
        let node_matrix = multiply(parent_matrix, &transform(&node.placement));
        let (child_prefix, child_occ_path) = if is_root {
            (prefix.to_vec(), occurrence_path.to_vec())
        } else {
            let mut next_prefix = prefix.to_vec();
            next_prefix.push(node.name.clone());
            let mut next_occ = occurrence_path.to_vec();
            next_occ.push(node.occurrence_id);
            (next_prefix, next_occ)
        };
        for child in &node.children {
            match child {
                TransferChild::Node(child_id) => {
                    walk(
                        nodes,
                        leaf_ids,
                        *child_id,
                        &node_matrix,
                        &child_prefix,
                        &child_occ_path,
                        false,
                        visited,
                        leaf_parents,
                    )?;
                }
                TransferChild::Leaf(leaf_id) => {
                    if !leaf_ids.contains(leaf_id) {
                        return Err("missing assembly leaf".to_owned());
                    }
                    leaf_parents.insert(
                        *leaf_id,
                        LeafParent {
                            node_matrix,
                            prefix: child_prefix.clone(),
                            occurrence_path: child_occ_path.clone(),
                        },
                    );
                }
            }
        }
        Ok(())
    }

    walk(
        &nodes,
        &leaf_ids,
        index.assembly.root,
        &IDENTITY,
        &[],
        &[],
        true,
        &mut visited,
        &mut leaf_parents,
    )?;

    let mut row_counts = vec![0usize; index.parts.len()];
    let mut seen_occurrences: HashSet<(usize, Vec<golf::transfer::OccurrenceId>)> = HashSet::new();
    let mut out = Vec::new();
    for leaf in &index.assembly.leaves {
        let Some(parent) = leaf_parents.get(&leaf.id) else {
            continue;
        };
        if !leaf.part.is_file_local() || leaf.part.0.part() == 0 {
            return Err("leaf part reference is not file-local".to_owned());
        }
        let row = (leaf.part.0.part() - 1) as usize;
        let part_ref = index
            .parts
            .get(row)
            .ok_or_else(|| format!("leaf row {row} out of range"))?;
        let mut occ_key = parent.occurrence_path.clone();
        occ_key.push(leaf.occurrence_id);
        if !seen_occurrences.insert((row, occ_key)) {
            continue;
        }
        let use_index = row_counts[row];
        row_counts[row] += 1;
        let matrix = multiply(&parent.node_matrix, &transform(&leaf.placement));
        let mut path = parent.prefix.clone();
        path.push(leaf.name.clone());
        out.push(IndexUse {
            row,
            use_index,
            sha: part_ref.sha256.clone(),
            path,
            matrix,
        });
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
struct PairKey {
    old: Option<String>,
    new: Option<String>,
}

/// One grouped work item produced by pairing an old index's uses against a new index's uses.
#[derive(Clone, Debug)]
struct PairWork {
    key: PairKey,
    kind: PairKind,
    /// `[row, use]` in the new index (empty for `Removed`).
    uses: Vec<[usize; 2]>,
    /// Old part-to-world matrices (populated for `Removed`, `Moved`, and `Compare`).
    old_matrices: Vec<[f64; 16]>,
    /// For `Compare`: whether each corresponding use in `uses` moved relative to its old matrix.
    moved_flags: Vec<bool>,
    /// Display name from the first use's path.
    name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum PairKind {
    New,
    Removed,
    Moved,
    Compare,
}

/// Summary emitted by the child before any Boolean work, so the parent can produce a drawable
/// `failed` record with `uses` if the child is killed or times out.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct PlannedPair {
    key: PairKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uses: Option<Vec<[usize; 2]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placements: Option<Vec<[f64; 16]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    more: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    has_moved: bool,
}

impl PairWork {
    fn to_planned(&self) -> PlannedPair {
        let uses = (!self.uses.is_empty()).then(|| self.uses.clone());
        let (placements, more) = if self.kind == PairKind::Removed {
            let (capped, extra) = cap_placements(&self.old_matrices);
            (Some(capped), extra)
        } else {
            (None, None)
        };
        let name = (!self.name.is_empty()).then(|| cut(self.name.clone(), MAX_PART_NAME));
        PlannedPair {
            key: self.key.clone(),
            uses,
            placements,
            more,
            name,
            has_moved: self.kind == PairKind::Compare && self.moved_flags.iter().any(|&m| m),
        }
    }
}

fn cap_placements(matrices: &[[f64; 16]]) -> (Vec<[f64; 16]>, Option<usize>) {
    if matrices.len() > MAX_PLACEMENTS {
        (
            matrices[..MAX_PLACEMENTS].to_vec(),
            Some(matrices.len() - MAX_PLACEMENTS),
        )
    } else {
        (matrices.to_vec(), None)
    }
}

fn pair_uses(
    old: &[IndexUse],
    new: &[IndexUse],
    same_place_fn: &mut impl FnMut(&IndexUse, &IndexUse) -> bool,
) -> Vec<PairWork> {
    let mut paired: Vec<(usize, usize)> = Vec::new();
    let mut leftover_new: Vec<usize> = Vec::new();
    let mut leftover_old: Vec<usize> = Vec::new();

    if old.len() == 1 && new.len() == 1 {
        paired.push((0, 0));
    } else {
        let mut path_order: Vec<&[String]> = Vec::new();
        let mut old_by_path: HashMap<&[String], Vec<usize>> = HashMap::new();
        let mut new_by_path: HashMap<&[String], Vec<usize>> = HashMap::new();
        for (i, item) in new.iter().enumerate() {
            let entry = new_by_path.entry(item.path.as_slice()).or_insert_with(|| {
                path_order.push(item.path.as_slice());
                Vec::new()
            });
            entry.push(i);
        }
        for (i, item) in old.iter().enumerate() {
            let entry = old_by_path.entry(item.path.as_slice()).or_insert_with(|| {
                if !new_by_path.contains_key(item.path.as_slice()) {
                    path_order.push(item.path.as_slice());
                }
                Vec::new()
            });
            entry.push(i);
        }
        for path in path_order {
            let olds = old_by_path.get(path).map_or(&[][..], Vec::as_slice);
            let news = new_by_path.get(path).map_or(&[][..], Vec::as_slice);
            let mut old_used = vec![false; olds.len()];
            let mut new_used = vec![false; news.len()];

            // First pair uses with equal SHA and equal matrix.
            for (ni_pos, &ni) in news.iter().enumerate() {
                if let Some(oi_pos) = olds.iter().enumerate().position(|(oi_pos, &oi)| {
                    !old_used[oi_pos]
                        && old[oi].sha == new[ni].sha
                        && same_place_fn(&old[oi], &new[ni])
                }) {
                    old_used[oi_pos] = true;
                    new_used[ni_pos] = true;
                    paired.push((olds[oi_pos], ni));
                }
            }
            // Pair remaining uses in leaf order.
            let mut rem_old = olds
                .iter()
                .enumerate()
                .filter(|(pos, _)| !old_used[*pos])
                .map(|(_, &idx)| idx);
            let mut rem_new = news
                .iter()
                .enumerate()
                .filter(|(pos, _)| !new_used[*pos])
                .map(|(_, &idx)| idx);
            loop {
                match (rem_old.next(), rem_new.next()) {
                    (Some(oi), Some(ni)) => paired.push((oi, ni)),
                    (None, Some(ni)) => leftover_new.push(ni),
                    (Some(oi), None) => leftover_old.push(oi),
                    (None, None) => break,
                }
            }
        }
    }

    let mut groups: Vec<PairWork> = Vec::new();
    let mut index_by_key: HashMap<(PairKind, PairKey), usize> = HashMap::new();

    let mut add_group = |kind: PairKind,
                         key: PairKey,
                         use_entry: Option<[usize; 2]>,
                         old_matrix: Option<[f64; 16]>,
                         moved: bool,
                         name: String| {
        if let Some(&idx) = index_by_key.get(&(kind, key.clone())) {
            let group = &mut groups[idx];
            if let Some(u) = use_entry {
                group.uses.push(u);
            }
            if let Some(m) = old_matrix {
                group.old_matrices.push(m);
            }
            if kind == PairKind::Compare {
                group.moved_flags.push(moved);
            }
        } else {
            let idx = groups.len();
            index_by_key.insert((kind, key.clone()), idx);
            groups.push(PairWork {
                key,
                kind,
                uses: use_entry.into_iter().collect(),
                old_matrices: old_matrix.into_iter().collect(),
                moved_flags: if kind == PairKind::Compare {
                    vec![moved]
                } else {
                    Vec::new()
                },
                name,
            });
        }
    };

    for (oi, ni) in paired {
        let old_u = &old[oi];
        let new_u = &new[ni];
        let moved = !same_place_fn(old_u, new_u);
        if old_u.sha == new_u.sha {
            if !moved {
                // Identical SHA and placement: unchanged, no record.
                continue;
            }
            add_group(
                PairKind::Moved,
                PairKey {
                    old: Some(old_u.sha.clone()),
                    new: Some(new_u.sha.clone()),
                },
                Some([new_u.row, new_u.use_index]),
                Some(old_u.matrix),
                true,
                new_u.path.join("."),
            );
        } else {
            add_group(
                PairKind::Compare,
                PairKey {
                    old: Some(old_u.sha.clone()),
                    new: Some(new_u.sha.clone()),
                },
                Some([new_u.row, new_u.use_index]),
                Some(old_u.matrix),
                moved,
                new_u.path.join("."),
            );
        }
    }

    for ni in leftover_new {
        let new_u = &new[ni];
        add_group(
            PairKind::New,
            PairKey {
                old: None,
                new: Some(new_u.sha.clone()),
            },
            Some([new_u.row, new_u.use_index]),
            None,
            false,
            new_u.path.join("."),
        );
    }

    for oi in leftover_old {
        let old_u = &old[oi];
        add_group(
            PairKind::Removed,
            PairKey {
                old: Some(old_u.sha.clone()),
                new: None,
            },
            None,
            Some(old_u.matrix),
            false,
            old_u.path.join("."),
        );
    }

    groups
}

// Geometry helpers.

const IDENTITY: [f64; 16] = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

fn transform(location: &golf::transfer::geometry::Transform) -> [f64; 16] {
    let [x, y, z, w] = location.rotation;
    let [tx, ty, tz] = location.translation;
    [
        1. - 2. * (y * y + z * z),
        2. * (x * y + z * w),
        2. * (x * z - y * w),
        0.,
        2. * (x * y - z * w),
        1. - 2. * (x * x + z * z),
        2. * (y * z + x * w),
        0.,
        2. * (x * z + y * w),
        2. * (y * z - x * w),
        1. - 2. * (x * x + y * y),
        0.,
        tx,
        ty,
        tz,
        1.,
    ]
}

fn multiply(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut out = [0.; 16];
    for column in 0..4 {
        for row in 0..4 {
            out[column * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[column * 4 + k]).sum();
        }
    }
    out
}

fn place(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|row| m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row])
}

fn same_place(a: &[f64; 16], b: &[f64; 16], levels: usize, corners: &[[f64; 3]]) -> bool {
    let placed = corners
        .iter()
        .map(|&corner| (place(a, corner), place(b, corner)))
        .collect::<Vec<_>>();
    let size = placed
        .iter()
        .flat_map(|(p, q)| p.iter().chain(q))
        .chain(corners.iter().flatten())
        .fold(0., |size: f64, value| size.max(value.abs()));
    let bound = rounding::over(PLACEMENT_TERMS * levels.max(1), size);
    placed
        .iter()
        .all(|(p, q)| (0..3).all(|axis| (p[axis] - q[axis]).abs() <= bound))
}

fn corners(part: &api::Part) -> Vec<[f64; 3]> {
    let Ok(bounds) = part.bounding_box() else {
        return vec![[0.; 3]];
    };
    let (lo, hi) = (bounds.min, bounds.max);
    (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            ]
        })
        .collect()
}

fn small(volume: f64) -> f64 {
    (volume.abs() * SMALL_SHARE).max(SMALL_VOLUME)
}

fn round(value: f64) -> f64 {
    (value * 1000.).round() / 1000.
}

fn part_scale(part: &api::Part) -> f64 {
    corners(part)
        .iter()
        .flatten()
        .fold(0., |size: f64, value| size.max(value.abs()))
}

fn signature_at_scale(part: &api::Part, size: f64) -> Option<Vec<[i64; 4]>> {
    if size == 0. {
        return None;
    }
    let length = size * SIGNATURE_SHARE;
    let area = size * size * SIGNATURE_SHARE;
    let step = |value: f64, step_size: f64| (value / step_size).round() as i64;
    let mut faces = part
        .faces()
        .into_iter()
        .map(|face| {
            let face_area = face.area(part).ok()?;
            let centre = face.centre(part).ok()?;
            Some([
                step(face_area, area),
                step(centre.x, length),
                step(centre.y, length),
                step(centre.z, length),
            ])
        })
        .collect::<Option<Vec<_>>>()?;
    faces.sort_unstable();
    faces.push([
        part.num_edges() as i64,
        part.num_vertices() as i64,
        part.bodies().len() as i64,
        0,
    ]);
    Some(faces)
}

fn same_signature(old: &api::Part, new: &api::Part) -> bool {
    let size = part_scale(old).max(part_scale(new));
    if size == 0. {
        return false;
    }
    signature_at_scale(old, size).is_some_and(|sign| Some(sign) == signature_at_scale(new, size))
}

struct Solid {
    role: &'static str,
    part: api::Part,
    volume: f64,
    faces: Vec<String>,
}

struct Change {
    method: &'static str,
    solids: Vec<Solid>,
    hidden: BTreeSet<String>,
    ignored: usize,
}

fn hide_shared(a: &str, b: &str) -> (bool, bool) {
    match (a, b) {
        ("kept", "added") | ("added", "kept") => (true, true),
        ("removed", _) => (true, false),
        (_, "removed") => (false, true),
        _ => (false, false),
    }
}

fn exact(old: &api::Part, new: &api::Part) -> Result<Change, Failure> {
    let pieces = old.pieces(new).map_err(|e| Failure::Exact(Box::new(e)))?;
    let solids = pieces
        .part
        .solids()
        .map_err(|e| Failure::Pieces(Box::new(e)))?;
    let mut out = Vec::new();
    let mut roles = HashMap::new();
    for solid in solids {
        let Some(body) = solid
            .bodies()
            .first()
            .map(api::ModellingBody::debug_record_key)
        else {
            continue;
        };
        let Some(piece) = pieces
            .pieces
            .iter()
            .find(|piece| piece.body.debug_record_key() == body)
        else {
            continue;
        };
        let role = match (piece.in_target, piece.in_tool) {
            (true, true) => "kept",
            (true, false) => "removed",
            (false, true) => "added",
            (false, false) => continue,
        };
        let volume = solid
            .volume()
            .map_err(|e| Failure::Volume("piece", Box::new(e)))?;
        let faces = solid
            .faces()
            .into_iter()
            .map(|face| face.debug_record_key().to_string())
            .collect::<Vec<_>>();
        for face in &faces {
            roles.insert(face.clone(), role);
        }
        out.push(Solid {
            role,
            part: solid,
            volume,
            faces,
        });
    }
    let sum = |a: &str, b: &str| -> f64 {
        out.iter()
            .filter(|s| s.role == a || s.role == b)
            .map(|s| s.volume)
            .sum()
    };
    for (label, part, total) in [
        ("old", old, sum("kept", "removed")),
        ("new", new, sum("kept", "added")),
    ] {
        let volume = part
            .volume()
            .map_err(|e| Failure::Volume(label, Box::new(e)))?;
        if (volume - total).abs() > small(volume) {
            return Err(Failure::Unmade {
                label,
                total,
                volume,
            });
        }
    }
    let mut hidden = BTreeSet::new();
    for pair in &pieces.shared {
        let (a, b) = (
            pair.a.debug_record_key().to_string(),
            pair.b.debug_record_key().to_string(),
        );
        let (Some(role_a), Some(role_b)) = (roles.get(&a), roles.get(&b)) else {
            continue;
        };
        let (hide_a, hide_b) = hide_shared(role_a, role_b);
        if hide_a {
            hidden.insert(a);
        }
        if hide_b {
            hidden.insert(b);
        }
    }
    Ok(Change {
        method: "exact",
        solids: out,
        hidden,
        ignored: 0,
    })
}

fn mesh(old: &api::Part, new: &api::Part) -> Result<Change, Failure> {
    let options = api::DiffOptions {
        method: api::DiffMethod::Mesh,
        ..api::DiffOptions::default()
    };
    let diff = old
        .diff(new, &options)
        .map_err(|e| Failure::Mesh(Box::new(e)))?;
    let mut solids = Vec::new();
    let mut hidden = BTreeSet::new();
    for (role, regions) in [
        ("kept", &diff.common),
        ("added", &diff.added),
        ("removed", &diff.removed),
    ] {
        for region in regions {
            let (part, sources) = match region.part_with_sources() {
                Ok(made) => made,
                Err(_) => (
                    region.part().map_err(|e| Failure::Region(Box::new(e)))?,
                    Vec::new(),
                ),
            };
            for face in sources {
                let [on_old, on_new] = &face.sources;
                let hide = match role {
                    "kept" => on_new.is_empty() && !on_old.is_empty(),
                    "added" => !on_old.is_empty(),
                    _ => !on_new.is_empty(),
                };
                if hide {
                    hidden.insert(face.face.debug_record_key().to_string());
                }
            }
            let faces = part
                .faces()
                .into_iter()
                .map(|face| face.debug_record_key().to_string())
                .collect();
            solids.push(Solid {
                role,
                part,
                volume: region.volume,
                faces,
            });
        }
    }
    Ok(Change {
        method: "mesh",
        solids,
        hidden,
        ignored: diff.ignored,
    })
}

// Pair cache on disk under `.golf/part-changes/<writer_version>/<old>-<new>.json`.

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CachedPair {
    outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    added_mm3: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    removed_mm3: Option<f64>,
    #[serde(default)]
    ignored: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hidden: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fallback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blob: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files: Option<Vec<(String, u64)>>,
}

fn pair_cache_path(root: &Path, writer_version: &str, old_sha: &str, new_sha: &str) -> PathBuf {
    pair_cache_dir(root, writer_version).join(format!("{old_sha}-{new_sha}.json"))
}

fn pair_lock_path(root: &Path, writer_version: &str, old_sha: &str, new_sha: &str) -> PathBuf {
    pair_cache_dir(root, writer_version).join(format!("{old_sha}-{new_sha}.lock"))
}

fn read_pair_cache(
    root: &Path,
    writer_version: &str,
    old_sha: &str,
    new_sha: &str,
) -> Option<CachedPair> {
    let path = pair_cache_path(root, writer_version, old_sha, new_sha);
    let bytes = fs::read(&path).ok()?;
    let entry: CachedPair = serde_json::from_slice(&bytes).ok()?;
    if !matches!(entry.outcome.as_str(), "same" | "changed") {
        return None;
    }
    if let Some(files) = &entry.files {
        for (sha, size) in files {
            if !crate::page::valid_sha(sha) {
                return None;
            }
            let meta = fs::metadata(model_artifacts::page_file_path(root, sha)).ok()?;
            if !meta.is_file() || meta.len() != *size {
                return None;
            }
        }
    }
    Some(entry)
}

fn write_pair_cache_atomic(
    root: &Path,
    writer_version: &str,
    old_sha: &str,
    new_sha: &str,
    entry: &CachedPair,
) -> io::Result<()> {
    let dir = pair_cache_dir(root, writer_version);
    fs::create_dir_all(&dir)?;
    let path = pair_cache_path(root, writer_version, old_sha, new_sha);
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(&mut tmp, entry)?;
    tmp.flush()?;
    tmp.persist(&path).map_err(|error| error.error)?;
    Ok(())
}

/// Returns a cached pair comparison result or computes it under an exclusive OS file lock so
/// concurrent jobs (in this runner or another process) compute a given `(old_sha, new_sha)` once.
fn cached_or_compute(
    root: &Path,
    writer_version: &str,
    old_sha: &str,
    new_sha: &str,
    compute: impl FnOnce() -> (Option<CachedPair>, Outcome),
) -> Outcome {
    if let Some(cached) = read_pair_cache(root, writer_version, old_sha, new_sha) {
        return Outcome::from_cached(cached);
    }
    let dir = pair_cache_dir(root, writer_version);
    let _lock = fs::create_dir_all(&dir).ok().and_then(|()| {
        let lock_file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(pair_lock_path(root, writer_version, old_sha, new_sha))
            .ok()?;
        lock_file.lock().ok()?;
        Some(lock_file)
    });
    if let Some(cached) = read_pair_cache(root, writer_version, old_sha, new_sha) {
        return Outcome::from_cached(cached);
    }
    let (cacheable, outcome) = compute();
    if let Some(entry) = cacheable {
        let _ = write_pair_cache_atomic(root, writer_version, old_sha, new_sha, &entry);
    }
    outcome
}

#[derive(Clone, Debug)]
struct Outcome {
    change: &'static str,
    fields: Value,
}

impl Outcome {
    fn failed(reason: impl std::fmt::Display) -> Self {
        Self {
            change: "failed",
            fields: json!({"reason": cut(reason.to_string(), MAX_REASON)}),
        }
    }

    fn from_cached(cached: CachedPair) -> Self {
        if cached.outcome == "same" {
            let mut fields = json!({});
            if cached.ignored > 0 {
                fields["ignored"] = json!(cached.ignored);
            }
            return Self {
                change: "same",
                fields,
            };
        }
        let mut fields = json!({
            "ignored": cached.ignored,
        });
        if let Some(blob) = cached.blob {
            fields["blob"] = json!(blob);
        }
        if let Some(files) = cached.files {
            fields["files"] = json!(files);
        }
        if let Some(method) = cached.method {
            fields["method"] = json!(method);
        }
        if let Some(added) = cached.added_mm3 {
            fields["added_mm3"] = json!(added);
        }
        if let Some(removed) = cached.removed_mm3 {
            fields["removed_mm3"] = json!(removed);
        }
        if let Some(hidden) = cached.hidden {
            fields["hidden"] = hidden;
        }
        if let Some(fallback) = cached.fallback {
            fields["fallback"] = json!(fallback);
        }
        Self {
            change: "changed",
            fields,
        }
    }
}

// Child process.

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Start {
    root: PathBuf,
    exact_seconds: f64,
    writer_version: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
struct Job {
    id: u64,
    snapshot: PathBuf,
    fingerprint: String,
    #[serde(default)]
    skip: Vec<PairKey>,
}

/// `golf live diff-parts`: reads a [`Start`] line, then [`Job`] lines, from standard input, and
/// writes JSON lines for planned pairs, per-pair starts/outcomes, and job completion.
pub(crate) fn child() -> ExitCode {
    let stdin = io::stdin();
    let stdout = io::stdout();
    child_loop(stdin.lock(), &mut stdout.lock())
}

fn child_loop(input: impl BufRead, output: &mut impl Write) -> ExitCode {
    let mut lines = input.lines();
    let start: Start = match lines.next().map(|line| {
        line.map_err(|e| e.to_string())
            .and_then(|l| serde_json::from_str(&l).map_err(|e| e.to_string()))
    }) {
        Some(Ok(start)) => start,
        Some(Err(error)) => {
            eprintln!("golf live diff-parts: {error}");
            return ExitCode::FAILURE;
        }
        None => return ExitCode::FAILURE,
    };
    let mut differ = Differ::new(start);
    for line in lines {
        let Ok(line) = line else { break };
        let job: Job = match serde_json::from_str(&line) {
            Ok(job) => job,
            Err(error) => {
                eprintln!("golf live diff-parts: {error}");
                return ExitCode::FAILURE;
            }
        };
        let id = job.id;
        let completed = differ.run(job, &mut |mut line| {
            line["id"] = json!(id);
            writeln!(output, "{line}").and_then(|()| output.flush())
        });
        if completed && emit_to(output, id, json!({"done": true})).is_err() {
            break;
        }
        if differ.abandoned {
            return ExitCode::SUCCESS;
        }
    }
    ExitCode::SUCCESS
}

fn emit_to(output: &mut impl Write, id: u64, mut line: Value) -> io::Result<()> {
    line["id"] = json!(id);
    writeln!(output, "{line}").and_then(|()| output.flush())
}

struct Differ {
    start: Start,
    parts: HashMap<String, Result<Arc<api::Part>, Failure>>,
    /// The identity rows of the old saved index by part SHA, for change indexes that reuse an old
    /// part file.
    old_identities: HashMap<String, golf::transfer::DefinitionIds>,
    abandoned: bool,
}

impl Differ {
    fn new(start: Start) -> Self {
        Self {
            start,
            parts: HashMap::new(),
            old_identities: HashMap::new(),
            abandoned: false,
        }
    }

    fn load_part(&mut self, sha: &str) -> Result<Arc<api::Part>, Failure> {
        let root = &self.start.root;
        self.parts
            .entry(sha.to_owned())
            .or_insert_with(|| load_part_from_page_file(root, sha))
            .clone()
    }

    /// The uses of a saved side's index and its identity rows by part SHA.
    fn load_side_uses(
        &self,
        folder: &Path,
        is_old: bool,
    ) -> Result<
        (
            Vec<IndexUse>,
            HashMap<String, golf::transfer::DefinitionIds>,
        ),
        Failure,
    > {
        let page_files =
            model_artifacts::page_files(&self.start.root, Some(folder)).map_err(|error| {
                if is_old {
                    Failure::OldModel(Arc::new(error))
                } else {
                    Failure::NewModel(Arc::new(error))
                }
            })?;
        let index_bytes = fs::read(model_artifacts::page_file_path(
            &self.start.root,
            &page_files.index.sha256,
        ))
        .map_err(|e| Failure::BadIndex(e.to_string()))?;
        let file =
            TransferFile::from_bytes(&index_bytes).map_err(|e| Failure::BadIndex(e.to_string()))?;
        let TransferFile::Index { index } = file else {
            return Err(Failure::BadIndex(
                "page file is not a split index".to_owned(),
            ));
        };
        let identities = index
            .identities
            .iter()
            .flatten()
            .zip(&index.parts)
            .map(|(row, part)| (part.sha256.clone(), row.clone()))
            .collect();
        Ok((index_uses(&index).map_err(Failure::BadIndex)?, identities))
    }

    /// Runs one job and returns whether every planned pair finished (so the caller should emit
    /// `{"done": true}`). Returns `false` if output failed or an exact-Boolean thread was
    /// abandoned with further pairs still remaining.
    fn run(&mut self, job: Job, out: &mut dyn FnMut(Value) -> io::Result<()>) -> bool {
        let old_uses = match self.load_side_uses(&job.snapshot.join("old"), true) {
            Ok((uses, identities)) => {
                self.old_identities = identities;
                uses
            }
            Err(error) => {
                let _ = out(json!({
                    "record": {
                        "fingerprint": job.fingerprint,
                        "change": "failed",
                        "reason": cut(error.to_string(), MAX_REASON),
                    }
                }));
                return true;
            }
        };
        let new_uses = match self.load_side_uses(&job.snapshot.join("new"), false) {
            Ok((uses, _)) => uses,
            Err(error) => {
                let _ = out(json!({
                    "record": {
                        "fingerprint": job.fingerprint,
                        "change": "failed",
                        "reason": cut(error.to_string(), MAX_REASON),
                    }
                }));
                return true;
            }
        };

        let mut same_place_fn = |old_u: &IndexUse, new_u: &IndexUse| {
            if old_u.matrix == new_u.matrix {
                return true;
            }
            let Ok(part) = self.load_part(&old_u.sha) else {
                return false;
            };
            same_place(
                &old_u.matrix,
                &new_u.matrix,
                old_u.path.len() + new_u.path.len(),
                &corners(&part),
            )
        };
        let skip: HashSet<PairKey> = job.skip.into_iter().collect();
        let work_items: Vec<PairWork> = pair_uses(&old_uses, &new_uses, &mut same_place_fn)
            .into_iter()
            .filter(|item| !skip.contains(&item.key))
            .collect();

        // Report every pair with its uses before any Boolean work so kills or timeouts still get
        // drawable failed records.
        let planned: Vec<PlannedPair> = work_items.iter().map(PairWork::to_planned).collect();
        if out(json!({"pairs": planned})).is_err() {
            return false;
        }

        let total = work_items.len();
        for (idx, item) in work_items.into_iter().enumerate() {
            if out(json!({"start": item.key})).is_err() {
                return false;
            }
            let line = self.run_pair(&job.fingerprint, &item);
            if out(line).is_err() {
                return false;
            }
            if self.abandoned {
                return idx + 1 == total;
            }
        }
        true
    }

    fn run_pair(&mut self, fingerprint: &str, item: &PairWork) -> Value {
        let name_value = (!item.name.is_empty()).then(|| cut(item.name.clone(), MAX_PART_NAME));
        match item.kind {
            PairKind::New => {
                let mut record = json!({
                    "fingerprint": fingerprint,
                    "change": "new",
                    "new": item.key.new,
                    "uses": item.uses,
                });
                if let Some(name) = name_value {
                    record["name"] = json!(name);
                }
                json!({"key": item.key, "record": record})
            }
            PairKind::Removed => {
                let old_sha = item.key.old.as_deref().unwrap_or_default();
                let (placements, more) = cap_placements(&item.old_matrices);
                let result = self.write_split_change_with_old(
                    Vec::new(),
                    Some((old_sha, "removed[0]", Some(REMOVED))),
                );
                let mut record = match result {
                    Ok((blob, files)) => json!({
                        "fingerprint": fingerprint,
                        "change": "removed",
                        "old": old_sha,
                        "placements": placements,
                        "blob": blob,
                        "files": files,
                    }),
                    Err(error) => json!({
                        "fingerprint": fingerprint,
                        "change": "failed",
                        "old": old_sha,
                        "placements": placements,
                        "reason": cut(error.to_string(), MAX_REASON),
                    }),
                };
                if let Some(extra) = more {
                    record["more"] = json!(extra);
                }
                if let Some(name) = name_value {
                    record["name"] = json!(name);
                }
                json!({"key": item.key, "record": record})
            }
            PairKind::Moved => {
                let old_sha = item.key.old.as_deref().unwrap_or_default();
                let new_sha = item.key.new.as_deref().unwrap_or_default();
                let record = self.moved_record(
                    fingerprint,
                    old_sha,
                    new_sha,
                    &item.uses,
                    &item.old_matrices,
                    name_value,
                );
                json!({"key": item.key, "record": record})
            }
            PairKind::Compare => {
                let old_sha = item.key.old.as_deref().unwrap_or_default();
                let new_sha = item.key.new.as_deref().unwrap_or_default();
                let outcome = self.compare_shas(old_sha, new_sha);
                match outcome.change {
                    "same" => {
                        let moved_uses: Vec<[usize; 2]> = item
                            .uses
                            .iter()
                            .zip(&item.moved_flags)
                            .filter(|(_, moved)| **moved)
                            .map(|(u, _)| *u)
                            .collect();
                        if moved_uses.is_empty() {
                            return json!({"same": item.key});
                        }
                        let moved_matrices: Vec<[f64; 16]> = item
                            .old_matrices
                            .iter()
                            .zip(&item.moved_flags)
                            .filter(|(_, moved)| **moved)
                            .map(|(m, _)| *m)
                            .collect();
                        let record = self.moved_record(
                            fingerprint,
                            old_sha,
                            new_sha,
                            &moved_uses,
                            &moved_matrices,
                            name_value,
                        );
                        json!({"key": item.key, "record": record})
                    }
                    "changed" => {
                        let mut record = outcome.fields;
                        record["fingerprint"] = json!(fingerprint);
                        record["change"] = json!("changed");
                        record["old"] = json!(old_sha);
                        record["new"] = json!(new_sha);
                        record["uses"] = json!(item.uses);
                        if let Some(name) = name_value {
                            record["name"] = json!(name);
                        }
                        json!({"key": item.key, "record": record})
                    }
                    _ => {
                        let mut record = outcome.fields;
                        record["fingerprint"] = json!(fingerprint);
                        record["change"] = json!("failed");
                        record["old"] = json!(old_sha);
                        record["new"] = json!(new_sha);
                        record["uses"] = json!(item.uses);
                        if let Some(name) = name_value {
                            record["name"] = json!(name);
                        }
                        json!({"key": item.key, "record": record})
                    }
                }
            }
        }
    }

    fn moved_record(
        &mut self,
        fingerprint: &str,
        old_sha: &str,
        new_sha: &str,
        uses: &[[usize; 2]],
        old_matrices: &[[f64; 16]],
        name: Option<String>,
    ) -> Value {
        let (placements, more) = cap_placements(old_matrices);
        let result = self.write_split_change_with_old(Vec::new(), Some((old_sha, "before", None)));
        let mut record = match result {
            Ok((blob, files)) => json!({
                "fingerprint": fingerprint,
                "change": "moved",
                "old": old_sha,
                "new": new_sha,
                "uses": uses,
                "placements": placements,
                "blob": blob,
                "files": files,
            }),
            Err(error) => json!({
                "fingerprint": fingerprint,
                "change": "failed",
                "old": old_sha,
                "new": new_sha,
                "uses": uses,
                "placements": placements,
                "reason": cut(error.to_string(), MAX_REASON),
            }),
        };
        if let Some(extra) = more {
            record["more"] = json!(extra);
        }
        if let Some(name) = name {
            record["name"] = json!(name);
        }
        record
    }

    fn compare_shas(&mut self, old_sha: &str, new_sha: &str) -> Outcome {
        let root = self.start.root.clone();
        let writer_version = self.start.writer_version.clone();
        cached_or_compute(&root, &writer_version, old_sha, new_sha, || {
            let old_part = match self.load_part(old_sha) {
                Ok(part) => part,
                Err(error) => return (None, Outcome::failed(error)),
            };
            let new_part = match self.load_part(new_sha) {
                Ok(part) => part,
                Err(error) => return (None, Outcome::failed(error)),
            };
            self.compare_parts(&old_part, &new_part, Some(old_sha))
        })
    }

    fn compare_parts(
        &mut self,
        old: &Arc<api::Part>,
        new: &Arc<api::Part>,
        old_sha: Option<&str>,
    ) -> (Option<CachedPair>, Outcome) {
        if same_signature(old, new) {
            let cached = CachedPair {
                outcome: "same".to_owned(),
                method: None,
                added_mm3: None,
                removed_mm3: None,
                ignored: 0,
                hidden: None,
                fallback: None,
                blob: None,
                files: None,
            };
            return (
                Some(cached),
                Outcome::from_cached(CachedPair {
                    outcome: "same".to_owned(),
                    method: None,
                    added_mm3: None,
                    removed_mm3: None,
                    ignored: 0,
                    hidden: None,
                    fallback: None,
                    blob: None,
                    files: None,
                }),
            );
        }
        let faces = old.num_faces().max(new.num_faces());
        let mut reason = None;
        let exact = if faces > MESH_FACES {
            reason = Some(Failure::ManyFaces);
            None
        } else {
            match self.exact(old, new) {
                Ok(change) => Some(change),
                Err(why) => {
                    reason = Some(why);
                    None
                }
            }
        };
        let change = match exact {
            Some(change) => change,
            None => match mesh(old, new) {
                Ok(change) => change,
                Err(why) => {
                    let failure = match reason {
                        Some(first) => Failure::Both(Box::new(first), Box::new(why)),
                        None => why,
                    };
                    return (None, Outcome::failed(failure));
                }
            },
        };
        let Change {
            method,
            solids,
            hidden,
            ignored,
        } = change;
        let floor = small(old.volume().unwrap_or(0.).max(new.volume().unwrap_or(0.)));
        let mut kept = Vec::new();
        let mut dropped = ignored;
        let mut added = 0.;
        let mut removed = 0.;
        for solid in solids {
            if solid.role != "kept" && solid.volume < floor {
                dropped += 1;
                continue;
            }
            match solid.role {
                "added" => added += solid.volume,
                "removed" => removed += solid.volume,
                _ => {}
            }
            kept.push(solid);
        }
        if kept.iter().all(|solid| solid.role == "kept") {
            let entry = CachedPair {
                outcome: "same".to_owned(),
                method: None,
                added_mm3: None,
                removed_mm3: None,
                ignored: dropped,
                hidden: None,
                fallback: None,
                blob: None,
                files: None,
            };
            let cacheable = (!self.abandoned).then(|| entry.clone());
            return (cacheable, Outcome::from_cached(entry));
        }
        if hidden.len() > MAX_HIDDEN_FACES {
            return (None, Outcome::failed(Failure::TooManyHidden));
        }
        let mut counts = BTreeMap::<&str, usize>::new();
        let mut members: Vec<(String, api::Part, Option<api::Colour>)> = Vec::new();
        // When `old_sha` is not on disk (direct unit test), export `old` as `before` directly;
        // otherwise append `old_sha` to the split index without re-meshing so the page reuses it.
        if old_sha.is_none() {
            members.push(("before".to_owned(), (**old).snapshot(), None));
        }
        let mut hidden_by_name = serde_json::Map::new();
        for solid in kept {
            let index = counts.entry(solid.role).or_default();
            let name = format!("{}[{index}]", solid.role);
            *index += 1;
            let ids = solid
                .faces
                .iter()
                .filter(|id| hidden.contains(*id))
                .cloned()
                .collect::<Vec<_>>();
            if !ids.is_empty() {
                hidden_by_name.insert(name.clone(), json!(ids));
            }
            let colour = match solid.role {
                "added" => Some(ADDED),
                "removed" => Some(REMOVED),
                _ => Some(KEPT),
            };
            members.push((name, solid.part, colour));
        }
        if hidden_by_name.len() > MAX_HIDDEN_SOLIDS {
            return (None, Outcome::failed(Failure::TooManyHidden));
        }
        let reused_old = old_sha.map(|sha| (sha, "before", None));
        match self.write_split_change_with_old(members, reused_old) {
            Ok((blob, files)) => {
                let fallback = reason.map(|r| cut(r.to_string(), MAX_REASON));
                let entry = CachedPair {
                    outcome: "changed".to_owned(),
                    method: Some(method.to_owned()),
                    added_mm3: Some(round(added)),
                    removed_mm3: Some(round(removed)),
                    ignored: dropped,
                    hidden: Some(Value::Object(hidden_by_name)),
                    fallback,
                    blob: Some(blob),
                    files: Some(files),
                };
                // Results from exact timeouts (abandoned exact thread) are not cached.
                let cacheable = (!self.abandoned).then(|| entry.clone());
                (cacheable, Outcome::from_cached(entry))
            }
            Err(error) => (None, Outcome::failed(error)),
        }
    }

    fn exact(&mut self, old: &Arc<api::Part>, new: &Arc<api::Part>) -> Result<Change, Failure> {
        let limit = Duration::from_secs_f64(self.start.exact_seconds.max(0.));
        if limit.is_zero() {
            // Test-only branch: force the exact-timeout path (including the abandoned-thread exit
            // and uncached mesh fallback) without spawning a thread or waiting on a real timer.
            self.abandoned = true;
            return Err(Failure::Slow(self.start.exact_seconds));
        }
        let (send, receive) = mpsc::channel();
        let (old, new) = (old.clone(), new.clone());
        std::thread::spawn(move || {
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exact(&old, &new)))
                .unwrap_or(Err(Failure::Panicked));
            let _ = send.send(made);
        });
        match receive.recv_timeout(limit) {
            Ok(made) => made,
            Err(_) => {
                self.abandoned = true;
                Err(Failure::Slow(self.start.exact_seconds))
            }
        }
    }

    /// Writes a split change index and its distinct part files into `.golf/page-files/`.
    /// When `reused_old` is `Some((old_sha, name, colour))`, the existing `File::Part` blob for
    /// `old_sha` is referenced directly by the index without re-meshing or rewriting its bytes.
    fn write_split_change_with_old(
        &self,
        members: Vec<(String, api::Part, Option<api::Colour>)>,
        reused_old: Option<(&str, &str, Option<api::Colour>)>,
    ) -> Result<(String, Vec<(String, u64)>), Failure> {
        let (mut index, split_parts) = if members.is_empty() {
            let root_id = golf::transfer::Model::default().assembly.root;
            let root_occ = golf::transfer::OccurrenceId::new();
            let empty_index = TransferIndex {
                parts: Vec::new(),
                warnings: Vec::new(),
                display: None,
                assembly: golf::transfer::Assembly {
                    root: root_id,
                    nodes: vec![golf::transfer::AssemblyNode {
                        id: root_id,
                        name: "change".to_owned(),
                        placement: golf::transfer::geometry::Transform::default(),
                        colour: None,
                        children: Vec::new(),
                        occurrence_id: root_occ,
                    }],
                    leaves: Vec::new(),
                    retired: Vec::new(),
                },
                script_uses: Some(Vec::new()),
                layout: Some(golf::transfer::AssemblyLayout {
                    occurrence_id: root_occ,
                    name: "change".to_owned(),
                    assemblies: Vec::new(),
                    roots: Vec::new(),
                }),
                identities: Some(Vec::new()),
            };
            (empty_index, Vec::new())
        } else {
            let mut parts = Vec::with_capacity(members.len());
            let mut roots = Vec::with_capacity(members.len());
            for (index, (name, part, colour)) in members.into_iter().enumerate() {
                parts.push(Arc::new(part));
                roots.push(PlacementRecord {
                    occurrence_id: golf::transfer::OccurrenceId::new(),
                    target: Definition::Part(index),
                    location: golf::transfer::geometry::Transform::default(),
                    name: Some(name),
                    colour: colour.map(Into::into),
                    bodies: None,
                });
            }
            let model = api::AssemblyModel {
                parts,
                layout: golf::transfer::AssemblyLayout {
                    occurrence_id: golf::transfer::OccurrenceId::new(),
                    name: "change".to_owned(),
                    assemblies: Vec::new(),
                    roots,
                },
            };
            let split = model
                .split_view_transfer(CHORD, ANGLE)
                .map_err(|e| Failure::Unwritten(Box::new(e)))?;
            let TransferFile::Index { index } = TransferFile::from_bytes(&split.index)
                .map_err(|e| Failure::BadIndex(e.to_string()))?
            else {
                return Err(Failure::BadIndex("split output is not an index".to_owned()));
            };
            (*index, split.parts)
        };

        let mut reused_file: Option<(String, u64)> = None;
        if let Some((old_sha, name, colour)) = reused_old {
            let old_size = append_existing_part_to_index(
                &self.start.root,
                &mut index,
                old_sha,
                self.old_identities.get(old_sha),
                name,
                colour,
            )?;
            reused_file = Some((old_sha.to_owned(), old_size));
        }

        let index_bytes = TransferFile::Index {
            index: Box::new(index),
        }
        .to_bytes()
        .map_err(|e| Failure::BadIndex(e.to_string()))?;

        if index_bytes.len() > MAX_CHANGE_BYTES
            || split_parts
                .iter()
                .any(|(_, bytes)| bytes.len() > MAX_CHANGE_BYTES)
        {
            return Err(Failure::TooLarge);
        }
        let index_sha = super::site_push::sha256_hex(&index_bytes);
        let mut files =
            Vec::with_capacity(1 + split_parts.len() + usize::from(reused_file.is_some()));
        let mut seen = HashSet::new();
        for (sha, bytes) in &split_parts {
            model_artifacts::write_page_file(&self.start.root, sha, bytes)
                .map_err(|e| Failure::Unsaved(Arc::new(e)))?;
            if seen.insert(sha.clone()) {
                files.push((sha.clone(), bytes.len() as u64));
            }
        }
        if let Some((sha, size)) = reused_file
            && seen.insert(sha.clone())
        {
            files.push((sha, size));
        }
        model_artifacts::write_page_file(&self.start.root, &index_sha, &index_bytes)
            .map_err(|e| Failure::Unsaved(Arc::new(e)))?;
        files.insert(0, (index_sha.clone(), index_bytes.len() as u64));
        Ok((index_sha, files))
    }
}

fn append_existing_part_to_index(
    root: &Path,
    index: &mut TransferIndex,
    old_sha: &str,
    identity: Option<&golf::transfer::DefinitionIds>,
    name: &str,
    colour: Option<api::Colour>,
) -> Result<u64, Failure> {
    if !crate::page::valid_sha(old_sha) {
        return Err(Failure::UnreadPart(format!("invalid part SHA {old_sha}")));
    }
    let bytes = fs::read(model_artifacts::page_file_path(root, old_sha))
        .map_err(|e| Failure::UnreadPart(e.to_string()))?;
    let size = bytes.len() as u64;
    let file = TransferFile::from_bytes(&bytes).map_err(|e| Failure::UnreadPart(e.to_string()))?;
    let TransferFile::Part { part, .. } = file else {
        return Err(Failure::UnreadPart("page file is not a part".to_owned()));
    };
    let ownership = &part.ownership;
    let chosen_owners: Vec<golf::transfer::OwnerId> = if let Some(product) = &ownership.product {
        product.clone()
    } else if !ownership.bodies.is_empty() {
        ownership
            .bodies
            .iter()
            .map(|b| golf::transfer::OwnerId::Body(b.id))
            .collect()
    } else {
        let sheets: Vec<_> = ownership
            .sheets_and_wireframes
            .iter()
            .filter(|s| s.kind == golf::transfer::ShellOwner::Sheet)
            .map(|s| golf::transfer::OwnerId::Other(s.kind, s.id))
            .collect();
        if !sheets.is_empty() {
            sheets
        } else {
            ownership
                .sheets_and_wireframes
                .iter()
                .map(|s| golf::transfer::OwnerId::Other(s.kind, s.id))
                .collect()
        }
    };
    let row = index.parts.len();
    let part_rev = golf::transfer::PartRevision::file_local((row + 1) as u64);
    index.parts.push(golf::transfer::PartRef {
        sha256: old_sha.to_owned(),
        size,
    });
    // The old part keeps the identities its saved index gave it; without them the change index
    // carries none, as a split of a model without identities does.
    match (index.identities.as_mut(), identity) {
        (Some(rows), Some(row)) => rows.push(row.clone()),
        _ => index.identities = None,
    }
    let occ = golf::transfer::OccurrenceId::new();
    let use_index = index.script_uses.as_ref().map_or(0, Vec::len) as u32;
    let position = index.layout.as_ref().map_or(0, |l| l.roots.len()) as u32;
    let root_id = index.assembly.root;
    let root_node = index
        .assembly
        .nodes
        .iter_mut()
        .find(|n| n.id == root_id)
        .ok_or_else(|| Failure::BadIndex("missing root node in change index".to_owned()))?;
    let transfer_colour = colour.map(Into::into);
    for owner in chosen_owners {
        let first_owner = match owner {
            golf::transfer::OwnerId::Body(id) => ownership
                .bodies
                .iter()
                .find(|b| b.id == id)
                .map(|b| golf::transfer::OwnerId::Body(b.first_key))
                .ok_or_else(|| Failure::BadIndex("missing body owner in old part".to_owned()))?,
            golf::transfer::OwnerId::Other(kind, id) => ownership
                .sheets_and_wireframes
                .iter()
                .find(|s| s.kind == kind && s.id == id)
                .map(|s| golf::transfer::OwnerId::Other(s.kind, s.first_key))
                .ok_or_else(|| {
                    Failure::BadIndex("missing sheet/wireframe owner in old part".to_owned())
                })?,
        };
        let leaf_id = golf::transfer::LeafId::Script(use_index, first_owner);
        root_node.children.push(TransferChild::Leaf(leaf_id));
        index.assembly.leaves.push(golf::transfer::Leaf {
            id: leaf_id,
            part: part_rev,
            owner,
            name: name.to_owned(),
            placement: golf::transfer::geometry::Transform::default(),
            colour: transfer_colour,
            occurrence_id: occ,
        });
    }
    if let Some(script_uses) = index.script_uses.as_mut() {
        script_uses.push(golf::transfer::ScriptUse {
            parent: root_id,
            position,
            part: part_rev,
            fallback_name: format!("part{position}"),
            name: Some(name.to_owned()),
            colour: transfer_colour,
            location: golf::transfer::geometry::Transform::default(),
            owners: None,
            occurrence_id: occ,
        });
    }
    if let Some(layout) = index.layout.as_mut() {
        layout.roots.push(PlacementRecord {
            occurrence_id: occ,
            target: Definition::Part(row),
            location: golf::transfer::geometry::Transform::default(),
            name: Some(name.to_owned()),
            colour: transfer_colour,
            bodies: None,
        });
    }
    Ok(size)
}

fn load_part_from_page_file(root: &Path, sha: &str) -> Result<Arc<api::Part>, Failure> {
    if !crate::page::valid_sha(sha) {
        return Err(Failure::UnreadPart(format!("invalid part SHA {sha}")));
    }
    let bytes = fs::read(model_artifacts::page_file_path(root, sha))
        .map_err(|e| Failure::UnreadPart(e.to_string()))?;
    let file = TransferFile::from_bytes(&bytes).map_err(|e| Failure::UnreadPart(e.to_string()))?;
    let TransferFile::Part { part, slots } = file else {
        return Err(Failure::UnreadPart("page file is not a part".to_owned()));
    };
    let (kernel_part, _) = match slots {
        Some(slots) => part.to_part_with_slots(&slots, &[]),
        None => part.to_part(),
    }
    .map_err(|e| Failure::UnreadPart(e.to_string()))?;
    api::Part::from_part(kernel_part)
        .map(Arc::new)
        .map_err(|e| Failure::UnreadPart(e.to_string()))
}

// The bounded-concurrency comparison scheduler (`Diffs`).

#[derive(Clone)]
pub(crate) struct Limits {
    pub exact: Duration,
    pub part: Duration,
    pub run: Duration,
    pub load: Duration,
    pub snapshot_age: Duration,
    pub concurrency: usize,
    pub writer_version: Option<String>,
}

impl Default for Limits {
    fn default() -> Self {
        let concurrency = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4));
        Self {
            exact: EXACT_LIMIT,
            part: PART_LIMIT,
            run: RUN_LIMIT,
            load: LOAD_LIMIT,
            snapshot_age: SNAPSHOT_AGE,
            concurrency,
            writer_version: None,
        }
    }
}

/// An event emitted by the comparison runner for recording in the live log or headless collector.
#[derive(Clone, Debug)]
pub(crate) enum DiffEvent {
    Record {
        run: usize,
        target: String,
        data: Value,
    },
    Done {
        run: usize,
        target: String,
        fingerprint: String,
        cut: bool,
    },
}

pub(crate) type Sink = Arc<dyn Fn(DiffEvent) + Send + Sync>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetJobState {
    Queued,
    Running,
    /// Cancellation or superseding claimed this job; `DiffEvent::Done` is being emitted before
    /// transitioning to `Done` and notifying `activity_done`.
    Finishing,
    Done,
}

struct TargetJob {
    fingerprint: String,
    snapshot: Option<String>,
    reason: Option<String>,
    state: TargetJobState,
    cancel: Arc<AtomicBool>,
    cut: bool,
}

#[derive(Default)]
struct ActivityState {
    finished: bool,
    deadline: Option<Instant>,
    targets: BTreeMap<String, TargetJob>,
    seen_snapshots: BTreeSet<String>,
    cut_off: usize,
}

impl ActivityState {
    fn all_done(&self) -> bool {
        self.finished
            && self
                .targets
                .values()
                .all(|job| job.state == TargetJobState::Done)
    }
}

#[derive(Default)]
struct Scheduler {
    activities: BTreeMap<usize, ActivityState>,
    queue: VecDeque<(usize, String)>,
    running_workers: usize,
    stopped: bool,
}

pub(crate) struct Diffs {
    project: Project,
    program: Vec<OsString>,
    limits: Limits,
    sink: Mutex<Option<Sink>>,
    scheduler: Mutex<Scheduler>,
    wake: Condvar,
    activity_done: Condvar,
}

impl Diffs {
    pub(crate) fn new(project: Project) -> Self {
        let program = std::env::current_exe()
            .map(|exe| vec![exe.into_os_string(), "live".into(), "diff-parts".into()])
            .unwrap_or_default();
        Self::with(project, program, Limits::default())
    }

    pub(crate) fn with(project: Project, program: Vec<OsString>, limits: Limits) -> Self {
        clean_old_snapshots(&project.root, limits.snapshot_age);
        Self {
            project,
            program,
            limits,
            sink: Mutex::new(None),
            scheduler: Mutex::new(Scheduler::default()),
            wake: Condvar::new(),
            activity_done: Condvar::new(),
        }
    }

    pub(crate) fn limits(&self) -> Limits {
        self.limits.clone()
    }

    fn writer_version(&self) -> String {
        self.limits
            .writer_version
            .clone()
            .unwrap_or_else(model_artifacts::page_files_writer_version)
    }

    pub(crate) fn connect(&self, sink: Sink) {
        *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink);
    }

    fn connected(&self) -> bool {
        self.sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    fn emit(&self, event: DiffEvent) {
        let sink = self.sink.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(sink) = sink {
            sink(event);
        }
    }

    /// Removes snapshots for cancelled/superseded jobs, emits their `DiffEvent::Done { cut: true }`
    /// events, and only then marks each job `Done` and wakes `await_activity` waiters.
    fn finish_cut_jobs(&self, jobs: Vec<(usize, String, String, Option<String>)>) {
        if jobs.is_empty() {
            return;
        }
        for (run, target, fingerprint, snapshot) in &jobs {
            if let Some(snap) = snapshot {
                remove_snapshot(&self.project.root, snap);
            }
            self.emit(DiffEvent::Done {
                run: *run,
                target: target.clone(),
                fingerprint: fingerprint.clone(),
                cut: true,
            });
        }
        let mut sched = self.scheduler.lock().unwrap_or_else(|e| e.into_inner());
        let mut any_done = false;
        for (run, target, _, _) in jobs {
            if let Some(act) = sched.activities.get_mut(&run) {
                if let Some(entry) = act.targets.get_mut(&target) {
                    entry.state = TargetJobState::Done;
                }
                if act.all_done() {
                    any_done = true;
                }
            }
        }
        if any_done {
            self.activity_done.notify_all();
        }
    }

    /// Enqueues a target publication for `run`, deduplicating by snapshot id and target name.
    pub(crate) fn compare(self: &Arc<Self>, run: usize, publication: Publication) {
        self.enqueue(run, publication, false);
    }

    /// Records a publication already superseded by a newer run so `Finish` will not re-enqueue it,
    /// removes its snapshot, and emits one `part_diff_done { cut: true }` before marking it done.
    pub(crate) fn compare_superseded(self: &Arc<Self>, run: usize, publication: Publication) {
        self.enqueue(run, publication, true);
    }

    fn enqueue(self: &Arc<Self>, run: usize, publication: Publication, superseded: bool) {
        if !self.connected() {
            if superseded && let Some(snap) = &publication.snapshot {
                remove_snapshot(&self.project.root, snap);
            }
            return;
        }
        let mut to_finish = Vec::new();
        let mut dropped_snapshots = Vec::new();
        {
            let mut sched = self.scheduler.lock().unwrap_or_else(|e| e.into_inner());
            if sched.stopped {
                if let Some(snap) = &publication.snapshot {
                    remove_snapshot(&self.project.root, snap);
                }
                return;
            }
            Self::enqueue_locked(
                &mut sched,
                run,
                publication,
                superseded,
                &mut to_finish,
                &mut dropped_snapshots,
            );
            self.maybe_spawn_workers_locked(&mut sched);
            self.wake.notify_all();
        }
        for snap in dropped_snapshots {
            remove_snapshot(&self.project.root, &snap);
        }
        self.finish_cut_jobs(to_finish);
    }

    fn enqueue_locked(
        sched: &mut Scheduler,
        run: usize,
        mut publication: Publication,
        superseded: bool,
        to_finish: &mut Vec<(usize, String, String, Option<String>)>,
        dropped_snapshots: &mut Vec<String>,
    ) {
        if publication
            .snapshot
            .as_deref()
            .is_some_and(|id| !valid_snapshot_id(id))
        {
            publication.snapshot = None;
            publication.reason = Some("invalid comparison snapshot id".to_owned());
        }
        // If a newer run already queued, ran, or superseded this target, mark it cut immediately.
        let newer_exists = superseded
            || sched
                .activities
                .iter()
                .any(|(&other, act)| other > run && act.targets.contains_key(&publication.target));
        // Cancel older runs of this target.
        for (&other, act) in &mut sched.activities {
            if other < run
                && let Some(older) = act.targets.get_mut(&publication.target)
                && older.state != TargetJobState::Done
            {
                older.cancel.store(true, Ordering::SeqCst);
                older.cut = true;
            }
        }
        let act = sched.activities.entry(run).or_default();
        if let Some(ref snap) = publication.snapshot
            && !act.seen_snapshots.insert(snap.clone())
        {
            return;
        }
        if act.targets.contains_key(&publication.target) {
            if let Some(snap) = publication.snapshot {
                dropped_snapshots.push(snap);
            }
            return;
        }
        if newer_exists {
            act.targets.insert(
                publication.target.clone(),
                TargetJob {
                    fingerprint: publication.fingerprint.clone(),
                    snapshot: None,
                    reason: publication.reason,
                    state: TargetJobState::Finishing,
                    cancel: Arc::new(AtomicBool::new(true)),
                    cut: true,
                },
            );
            to_finish.push((
                run,
                publication.target,
                publication.fingerprint,
                publication.snapshot,
            ));
            return;
        }
        act.targets.insert(
            publication.target.clone(),
            TargetJob {
                fingerprint: publication.fingerprint,
                snapshot: publication.snapshot,
                reason: publication.reason,
                state: TargetJobState::Queued,
                cancel: Arc::new(AtomicBool::new(false)),
                cut: false,
            },
        );
        sched.queue.push_back((run, publication.target));
    }

    /// Cancels all pending comparison jobs for `target` from runs older than `newer_run`.
    /// Queued jobs are removed from the queue, their snapshots deleted, and their
    /// `DiffEvent::Done { cut: true }` events emitted before marking them `Done` and waking
    /// waiters.
    pub(crate) fn cancel_target(&self, target: &str, newer_run: usize) {
        let mut to_finish = Vec::new();
        {
            let mut sched = self.scheduler.lock().unwrap_or_else(|e| e.into_inner());
            let mut remove_from_queue = HashSet::new();
            for (&other, act) in &mut sched.activities {
                if other >= newer_run {
                    continue;
                }
                if let Some(job) = act.targets.get_mut(target)
                    && job.state != TargetJobState::Done
                {
                    job.cancel.store(true, Ordering::SeqCst);
                    job.cut = true;
                    if job.state == TargetJobState::Queued {
                        job.state = TargetJobState::Finishing;
                        remove_from_queue.insert((other, target.to_owned()));
                        to_finish.push((
                            other,
                            target.to_owned(),
                            job.fingerprint.clone(),
                            job.snapshot.take(),
                        ));
                    }
                }
            }
            if !remove_from_queue.is_empty() {
                sched.queue.retain(|item| !remove_from_queue.contains(item));
            }
            self.wake.notify_all();
        }
        self.finish_cut_jobs(to_finish);
    }

    /// Marks `run` as finished, enqueues any publications not yet seen, and starts the run's
    /// comparison deadline (`RUN_LIMIT`).
    pub(crate) fn finish_activity(self: &Arc<Self>, run: usize, publications: Vec<Publication>) {
        self.finish_activity_with_superseded(run, publications, &HashSet::new());
    }

    /// Like [`Self::finish_activity`], marking any publication whose target is in `superseded` as
    /// cut without spawning a child.
    pub(crate) fn finish_activity_with_superseded(
        self: &Arc<Self>,
        run: usize,
        publications: Vec<Publication>,
        superseded: &HashSet<String>,
    ) {
        if !self.connected() {
            return;
        }
        let mut to_finish = Vec::new();
        let mut dropped_snapshots = Vec::new();
        {
            let mut sched = self.scheduler.lock().unwrap_or_else(|e| e.into_inner());
            if sched.stopped {
                return;
            }
            for pub_item in publications {
                let is_superseded = superseded.contains(&pub_item.target);
                Self::enqueue_locked(
                    &mut sched,
                    run,
                    pub_item,
                    is_superseded,
                    &mut to_finish,
                    &mut dropped_snapshots,
                );
            }
            let deadline = Instant::now() + self.limits.run;
            let act = sched.activities.entry(run).or_default();
            act.finished = true;
            act.deadline.get_or_insert(deadline);
            if act.all_done() {
                self.activity_done.notify_all();
            } else {
                self.maybe_spawn_workers_locked(&mut sched);
                self.wake.notify_all();
            }
            // Keep finished activity table bounded.
            while sched.activities.len() > 64 {
                let oldest = sched
                    .activities
                    .iter()
                    .find(|(id, a)| **id != run && a.all_done())
                    .map(|(id, _)| *id);
                match oldest {
                    Some(id) => {
                        sched.activities.remove(&id);
                    }
                    None => break,
                }
            }
        }
        for snap in dropped_snapshots {
            remove_snapshot(&self.project.root, &snap);
        }
        self.finish_cut_jobs(to_finish);
    }

    fn unfinished_or_cut_off(&self, run: usize) -> usize {
        let sched = self.scheduler.lock().unwrap_or_else(|e| e.into_inner());
        let Some(act) = sched.activities.get(&run) else {
            return 0;
        };
        let unfinished = act
            .targets
            .values()
            .filter(|job| job.state != TargetJobState::Done)
            .count();
        (act.cut_off + unfinished).max(usize::from(!act.targets.is_empty()))
    }

    /// Waits until `run` is finished and every compared target of `run` has emitted its
    /// `part_diff_done` event, up to `timeout`. Returns the number of comparisons cut off by
    /// `RUN_LIMIT`.
    pub(crate) fn await_activity(&self, run: usize, timeout: Duration) -> io::Result<usize> {
        let until = Instant::now() + timeout;
        let mut sched = self.scheduler.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if sched.stopped {
                return Ok(sched.activities.get(&run).map_or(0, |act| act.cut_off));
            }
            if let Some(act) = sched.activities.get(&run)
                && act.all_done()
            {
                return Ok(act.cut_off);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timed out waiting for part comparisons",
                ));
            }
            sched = self
                .activity_done
                .wait_timeout(sched, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Stops every running job and wakes waiters.
    pub(crate) fn stop(&self) {
        let mut sched = self.scheduler.lock().unwrap_or_else(|e| e.into_inner());
        sched.stopped = true;
        for act in sched.activities.values() {
            for job in act.targets.values() {
                job.cancel.store(true, Ordering::SeqCst);
            }
        }
        sched.queue.clear();
        self.wake.notify_all();
        self.activity_done.notify_all();
    }

    /// Waits until all worker threads have exited, at most `most`.
    pub(crate) fn wait(&self, most: Duration) {
        let until = Instant::now() + most;
        let mut sched = self.scheduler.lock().unwrap_or_else(|e| e.into_inner());
        while sched.running_workers > 0 {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            sched = self
                .activity_done
                .wait_timeout(sched, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn maybe_spawn_workers_locked(self: &Arc<Self>, sched: &mut Scheduler) {
        let running_jobs: usize = sched
            .activities
            .values()
            .flat_map(|act| act.targets.values())
            .filter(|job| job.state == TargetJobState::Running)
            .count();
        let needed = (running_jobs + sched.queue.len()).min(self.limits.concurrency.max(1));
        while sched.running_workers < needed && !sched.stopped {
            sched.running_workers += 1;
            let me = Arc::downgrade(self);
            let spawned = std::thread::Builder::new()
                .name("golf part diffs".into())
                .spawn(move || worker_loop(me));
            if let Err(error) = spawned {
                sched.running_workers -= 1;
                eprintln!("golf live: could not start comparing parts: {error}");
                break;
            }
        }
    }
}

struct RunningJob {
    run: usize,
    target: String,
    fingerprint: String,
    snapshot: Option<String>,
    reason: Option<String>,
    cancel: Arc<AtomicBool>,
    cut: bool,
    deadline: Option<Instant>,
}

fn worker_loop(diffs: Weak<Diffs>) {
    loop {
        let Some(diffs) = diffs.upgrade() else {
            return;
        };
        let next = {
            let mut sched = diffs.scheduler.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if sched.stopped {
                    sched.running_workers -= 1;
                    diffs.activity_done.notify_all();
                    return;
                }
                if let Some((run, target)) = sched.queue.pop_front() {
                    let deadline = sched.activities.get(&run).and_then(|a| a.deadline);
                    let Some(job) = sched
                        .activities
                        .get_mut(&run)
                        .and_then(|a| a.targets.get_mut(&target))
                    else {
                        continue;
                    };
                    if job.state != TargetJobState::Queued {
                        continue;
                    }
                    job.state = TargetJobState::Running;
                    break Some(RunningJob {
                        run,
                        target,
                        fingerprint: job.fingerprint.clone(),
                        snapshot: job.snapshot.clone(),
                        reason: job.reason.clone(),
                        cancel: job.cancel.clone(),
                        cut: job.cut,
                        deadline,
                    });
                }
                // No more queued work: exit worker thread.
                sched.running_workers -= 1;
                diffs.activity_done.notify_all();
                return;
            }
        };
        let Some(job) = next else {
            return;
        };
        let cut_off = execute_target_job(&diffs, &job);
        // Remove the comparison snapshot once this job is done.
        if let Some(snap) = &job.snapshot {
            remove_snapshot(&diffs.project.root, snap);
        }
        // Mark Done AFTER all records and `part_diff_done` have been emitted.
        let mut sched = diffs.scheduler.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(act) = sched.activities.get_mut(&job.run) {
            act.cut_off += cut_off;
            if let Some(entry) = act.targets.get_mut(&job.target) {
                entry.state = TargetJobState::Done;
            }
            if act.all_done() {
                diffs.activity_done.notify_all();
            }
        }
    }
}

fn execute_target_job(diffs: &Diffs, job: &RunningJob) -> usize {
    let emit_target_failed = |reason: &str| {
        let mut data = json!({
            "fingerprint": job.fingerprint,
            "change": "failed",
            "reason": cut(reason.to_owned(), MAX_REASON),
        });
        if !job.target.is_empty() {
            data["name"] = json!(cut(job.target.clone(), MAX_PART_NAME));
        }
        diffs.emit(DiffEvent::Record {
            run: job.run,
            target: job.target.clone(),
            data,
        });
    };
    let emit_done = |cut_flag: bool| {
        diffs.emit(DiffEvent::Done {
            run: job.run,
            target: job.target.clone(),
            fingerprint: job.fingerprint.clone(),
            cut: cut_flag,
        });
    };

    // Check cancellation before starting.
    if job.cancel.load(Ordering::SeqCst) {
        if job.cut || is_cut(diffs, job.run, &job.target) {
            emit_done(true);
        }
        return 0;
    }

    // Case 1: Snapshot creation failed in worker.
    let Some(snapshot_id) = &job.snapshot else {
        let reason = job
            .reason
            .as_deref()
            .unwrap_or("comparison snapshot failed");
        emit_target_failed(reason);
        emit_done(false);
        return 0;
    };

    // Case 2: Target never started before the run deadline.
    let current_deadline = job.deadline.or_else(|| activity_deadline(diffs, job.run));
    if current_deadline.is_some_and(|d| Instant::now() >= d) {
        emit_target_failed("time limit");
        emit_done(false);
        return 1;
    }

    // Case 3: Snapshot id is invalid or snapshot folder was removed (e.g. by the 1 h cleanup)
    // before the job started.
    let Some(snapshot_path) = snapshot_path(&diffs.project.root, snapshot_id) else {
        emit_target_failed("invalid comparison snapshot id");
        emit_done(false);
        return 0;
    };
    if !snapshot_path.is_dir() {
        emit_target_failed("comparison snapshot was removed before comparison started");
        emit_done(false);
        return 0;
    }

    // Run child process (retrying with `skip` if a pair times out or exact thread is abandoned).
    let mut skip: Vec<PairKey> = Vec::new();
    let mut remaining: Option<Vec<PlannedPair>> = None;
    let mut retried_cached: HashSet<PairKey> = HashSet::new();
    let writer_version = diffs.writer_version();
    let mut cut_off = 0usize;

    loop {
        if job.cancel.load(Ordering::SeqCst) {
            if job.cut || is_cut(diffs, job.run, &job.target) {
                emit_done(true);
            }
            return cut_off;
        }
        if let Some(deadline) = activity_deadline(diffs, job.run)
            && Instant::now() >= deadline
        {
            cut_off += emit_remaining_time_limit(diffs, job, remaining.as_deref());
            emit_done(false);
            return cut_off;
        }

        let mut child = match spawn_child(diffs) {
            Ok(child) => child,
            Err(error) => {
                emit_target_failed(&format!("the comparison could not start: {error}"));
                emit_done(false);
                return cut_off;
            }
        };

        match run_child_job(
            diffs,
            job,
            &mut child,
            &snapshot_path,
            &mut skip,
            &mut remaining,
        ) {
            ChildOutcome::Done => {
                emit_done(false);
                return cut_off;
            }
            ChildOutcome::Cancelled { cut: was_cut } => {
                drop(child);
                if was_cut {
                    emit_done(true);
                }
                return cut_off;
            }
            ChildOutcome::RunDeadline => {
                drop(child);
                cut_off += emit_remaining_time_limit(diffs, job, remaining.as_deref());
                emit_done(false);
                return cut_off;
            }
            ChildOutcome::Retry => {
                drop(child);
                if remaining.as_ref().is_some_and(Vec::is_empty) {
                    emit_done(false);
                    return cut_off;
                }
            }
            ChildOutcome::PairTimeout { key, pair, reason } => {
                drop(child);
                match resolve_timed_out_pair(diffs, job, &writer_version, &key) {
                    TimedOutPair::Cancelled { cut: was_cut } => {
                        if was_cut {
                            emit_done(true);
                        }
                        return cut_off;
                    }
                    TimedOutPair::RunDeadline => {
                        cut_off += emit_remaining_time_limit(diffs, job, remaining.as_deref());
                        emit_done(false);
                        return cut_off;
                    }
                    TimedOutPair::Cached(cached) => {
                        if cached.outcome == "changed" {
                            if let Some(pair) = pair {
                                emit_cached_changed(diffs, job, &pair, cached);
                            }
                            skip.push(key.clone());
                            if let Some(rem) = remaining.as_mut() {
                                rem.retain(|p| p.key != key);
                            }
                        } else if pair.as_ref().is_some_and(|p| p.has_moved)
                            && retried_cached.insert(key.clone())
                        {
                            // Retry once without skipping so a fresh child hits the cache and
                            // writes the moved change file.
                        } else {
                            skip.push(key.clone());
                            if let Some(rem) = remaining.as_mut() {
                                rem.retain(|p| p.key != key);
                            }
                        }
                        if remaining.as_ref().is_some_and(Vec::is_empty) {
                            emit_done(false);
                            return cut_off;
                        }
                    }
                    TimedOutPair::TimedOut => {
                        if let Some(pair) = pair {
                            emit_pair_failed(diffs, job, &pair, &reason);
                        }
                        skip.push(key.clone());
                        if let Some(rem) = remaining.as_mut() {
                            rem.retain(|p| p.key != key);
                        }
                        if remaining.as_ref().is_some_and(Vec::is_empty) {
                            emit_done(false);
                            return cut_off;
                        }
                    }
                }
            }
            ChildOutcome::Fatal(reason) => {
                drop(child);
                if let Some(left) = remaining.as_deref()
                    && !left.is_empty()
                {
                    for pair in left {
                        emit_pair_failed(diffs, job, pair, &reason);
                    }
                } else {
                    emit_target_failed(&reason);
                }
                emit_done(false);
                return cut_off;
            }
        }
    }
}

enum TimedOutPair {
    Cached(CachedPair),
    Cancelled { cut: bool },
    RunDeadline,
    TimedOut,
}

fn resolve_timed_out_pair(
    diffs: &Diffs,
    job: &RunningJob,
    writer_version: &str,
    key: &PairKey,
) -> TimedOutPair {
    let (Some(old_sha), Some(new_sha)) = (key.old.as_deref(), key.new.as_deref()) else {
        return TimedOutPair::TimedOut;
    };
    if let Some(cached) = read_pair_cache(&diffs.project.root, writer_version, old_sha, new_sha) {
        return TimedOutPair::Cached(cached);
    }
    let lock_path = pair_lock_path(&diffs.project.root, writer_version, old_sha, new_sha);
    let Ok(lock_file) = fs::OpenOptions::new().write(true).open(&lock_path) else {
        return TimedOutPair::TimedOut;
    };
    match lock_file.try_lock() {
        Ok(()) => {
            drop(lock_file);
            match read_pair_cache(&diffs.project.root, writer_version, old_sha, new_sha) {
                Some(cached) => TimedOutPair::Cached(cached),
                None => TimedOutPair::TimedOut,
            }
        }
        Err(fs::TryLockError::WouldBlock) => {
            // Another job holds the pair lock and is actively computing this pair: wait up to one
            // pair limit (bounded by cancellation and the run deadline) for it to finish.
            let wait_until = Instant::now() + diffs.limits.part;
            loop {
                if job.cancel.load(Ordering::SeqCst) {
                    return TimedOutPair::Cancelled {
                        cut: job.cut || is_cut(diffs, job.run, &job.target),
                    };
                }
                if activity_deadline(diffs, job.run).is_some_and(|d| Instant::now() >= d) {
                    return TimedOutPair::RunDeadline;
                }
                if let Some(cached) =
                    read_pair_cache(&diffs.project.root, writer_version, old_sha, new_sha)
                {
                    return TimedOutPair::Cached(cached);
                }
                match lock_file.try_lock() {
                    Ok(()) => {
                        drop(lock_file);
                        return match read_pair_cache(
                            &diffs.project.root,
                            writer_version,
                            old_sha,
                            new_sha,
                        ) {
                            Some(cached) => TimedOutPair::Cached(cached),
                            None => TimedOutPair::TimedOut,
                        };
                    }
                    Err(fs::TryLockError::WouldBlock) => {
                        let left = wait_until.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            return match read_pair_cache(
                                &diffs.project.root,
                                writer_version,
                                old_sha,
                                new_sha,
                            ) {
                                Some(cached) => TimedOutPair::Cached(cached),
                                None => TimedOutPair::TimedOut,
                            };
                        }
                        std::thread::sleep(left.min(POLL));
                    }
                    Err(fs::TryLockError::Error(_)) => return TimedOutPair::TimedOut,
                }
            }
        }
        Err(fs::TryLockError::Error(_)) => TimedOutPair::TimedOut,
    }
}

fn emit_cached_changed(diffs: &Diffs, job: &RunningJob, pair: &PlannedPair, cached: CachedPair) {
    let outcome = Outcome::from_cached(cached);
    let mut data = outcome.fields;
    data["fingerprint"] = json!(job.fingerprint);
    data["change"] = json!("changed");
    if let Some(old) = &pair.key.old {
        data["old"] = json!(old);
    }
    if let Some(new) = &pair.key.new {
        data["new"] = json!(new);
    }
    if let Some(uses) = &pair.uses {
        data["uses"] = json!(uses);
    }
    if let Some(name) = &pair.name {
        data["name"] = json!(name);
    }
    diffs.emit(DiffEvent::Record {
        run: job.run,
        target: job.target.clone(),
        data,
    });
}

fn emit_remaining_time_limit(
    diffs: &Diffs,
    job: &RunningJob,
    remaining: Option<&[PlannedPair]>,
) -> usize {
    match remaining {
        Some(pairs) if !pairs.is_empty() => {
            for pair in pairs {
                emit_pair_failed(diffs, job, pair, "time limit");
            }
            pairs.len()
        }
        _ => {
            let mut data = json!({
                "fingerprint": job.fingerprint,
                "change": "failed",
                "reason": "time limit",
            });
            if !job.target.is_empty() {
                data["name"] = json!(cut(job.target.clone(), MAX_PART_NAME));
            }
            diffs.emit(DiffEvent::Record {
                run: job.run,
                target: job.target.clone(),
                data,
            });
            1
        }
    }
}

fn emit_pair_failed(diffs: &Diffs, job: &RunningJob, pair: &PlannedPair, reason: &str) {
    let mut data = json!({
        "fingerprint": job.fingerprint,
        "change": "failed",
        "reason": cut(reason.to_owned(), MAX_REASON),
    });
    if let Some(old) = &pair.key.old {
        data["old"] = json!(old);
    }
    if let Some(new) = &pair.key.new {
        data["new"] = json!(new);
    }
    if let Some(uses) = &pair.uses {
        data["uses"] = json!(uses);
    }
    if let Some(placements) = &pair.placements {
        data["placements"] = json!(placements);
        if let Some(more) = pair.more {
            data["more"] = json!(more);
        }
    }
    if let Some(name) = &pair.name {
        data["name"] = json!(name);
    }
    diffs.emit(DiffEvent::Record {
        run: job.run,
        target: job.target.clone(),
        data,
    });
}

fn activity_deadline(diffs: &Diffs, run: usize) -> Option<Instant> {
    diffs
        .scheduler
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .activities
        .get(&run)
        .and_then(|act| act.deadline)
}

fn is_cut(diffs: &Diffs, run: usize, target: &str) -> bool {
    diffs
        .scheduler
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .activities
        .get(&run)
        .and_then(|act| act.targets.get(target))
        .is_some_and(|job| job.cut)
}

struct Child {
    process: std::process::Child,
    input: std::process::ChildStdin,
    lines: mpsc::Receiver<String>,
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn spawn_child(diffs: &Diffs) -> io::Result<Child> {
    let (program, args) = diffs
        .program
        .split_first()
        .ok_or_else(|| io::Error::other("no golf program to compare parts with"))?;
    let mut process = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let mut input = process
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("no input"))?;
    let output = process
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no output"))?;
    let writer_version = diffs.writer_version();
    let start = Start {
        root: diffs.project.root.clone(),
        exact_seconds: diffs.limits.exact.as_secs_f64(),
        writer_version,
    };
    writeln!(input, "{}", serde_json::to_string(&start)?)?;
    input.flush()?;
    let (send, lines) = mpsc::channel();
    std::thread::Builder::new()
        .name("golf part diff output".into())
        .spawn(move || {
            for line in io::BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if send.send(line).is_err() {
                    break;
                }
            }
        })?;
    Ok(Child {
        process,
        input,
        lines,
    })
}

enum ChildOutcome {
    Done,
    Cancelled {
        cut: bool,
    },
    RunDeadline,
    Retry,
    PairTimeout {
        key: PairKey,
        pair: Option<PlannedPair>,
        reason: String,
    },
    Fatal(String),
}

fn run_child_job(
    diffs: &Diffs,
    job: &RunningJob,
    child: &mut Child,
    snapshot_path: &Path,
    skip: &mut Vec<PairKey>,
    remaining: &mut Option<Vec<PlannedPair>>,
) -> ChildOutcome {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let request = Job {
        id,
        snapshot: snapshot_path.to_owned(),
        fingerprint: job.fingerprint.clone(),
        skip: skip.clone(),
    };
    let line = match serde_json::to_string(&request) {
        Ok(line) => line,
        Err(error) => return ChildOutcome::Fatal(format!("could not encode job: {error}")),
    };
    if let Err(error) = writeln!(child.input, "{line}").and_then(|()| child.input.flush()) {
        return ChildOutcome::Fatal(format!("the comparison stopped: {error}"));
    }
    let mut loading = true;
    let mut current: Option<PairKey> = None;
    let mut progressed = false;
    let mut part_deadline = Instant::now() + diffs.limits.load;

    loop {
        if job.cancel.load(Ordering::SeqCst) {
            return ChildOutcome::Cancelled {
                cut: job.cut || is_cut(diffs, job.run, &job.target),
            };
        }
        let run_deadline = activity_deadline(diffs, job.run);
        let deadline = run_deadline.map_or(part_deadline, |run| run.min(part_deadline));
        let wait = deadline.saturating_duration_since(Instant::now()).min(POLL);
        match child.lines.recv_timeout(wait) {
            Ok(line) => {
                let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
                    continue;
                };
                if value["id"] != json!(id) {
                    continue;
                }
                if value["done"] == true {
                    return ChildOutcome::Done;
                }
                if let Some(pairs_val) = value.get("pairs")
                    && let Ok(parsed) =
                        serde_json::from_value::<Vec<PlannedPair>>(pairs_val.clone())
                {
                    loading = false;
                    if remaining.is_none() {
                        *remaining = Some(parsed);
                    }
                    part_deadline = Instant::now() + diffs.limits.part;
                    continue;
                }
                if let Some(start_val) = value.get("start")
                    && let Ok(key) = serde_json::from_value::<PairKey>(start_val.clone())
                {
                    loading = false;
                    current = Some(key);
                    part_deadline = Instant::now() + diffs.limits.part;
                    continue;
                }
                if let Some(same_val) = value.get("same")
                    && let Ok(key) = serde_json::from_value::<PairKey>(same_val.clone())
                {
                    loading = false;
                    progressed = true;
                    skip.push(key.clone());
                    if let Some(rem) = remaining.as_mut() {
                        rem.retain(|p| p.key != key);
                    }
                    current = None;
                    part_deadline = Instant::now() + diffs.limits.part;
                    continue;
                }
                if let Some(record) = value.get("record") {
                    loading = false;
                    progressed = true;
                    if let Some(key_val) = value.get("key")
                        && let Ok(key) = serde_json::from_value::<PairKey>(key_val.clone())
                    {
                        skip.push(key.clone());
                        if let Some(rem) = remaining.as_mut() {
                            rem.retain(|p| p.key != key);
                        }
                    }
                    diffs.emit(DiffEvent::Record {
                        run: job.run,
                        target: job.target.clone(),
                        data: record.clone(),
                    });
                    current = None;
                    part_deadline = Instant::now() + diffs.limits.part;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if Instant::now() < deadline {
                    continue;
                }
                if run_deadline.is_some_and(|run| run <= part_deadline) {
                    return ChildOutcome::RunDeadline;
                }
                if loading {
                    return ChildOutcome::Fatal(format!(
                        "timeout: reading the saved models took more than {} s",
                        diffs.limits.load.as_secs()
                    ));
                }
                let reason = format!(
                    "timeout: the comparison took more than {} s",
                    diffs.limits.part.as_secs()
                );
                if let Some(key) = current.take() {
                    let pair = remaining
                        .as_ref()
                        .and_then(|rem| rem.iter().find(|p| p.key == key))
                        .cloned();
                    return ChildOutcome::PairTimeout { key, pair, reason };
                }
                return ChildOutcome::Fatal(reason);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(key) = current.take() {
                    if let Some(pair) = remaining
                        .as_ref()
                        .and_then(|rem| rem.iter().find(|p| p.key == key))
                        .cloned()
                    {
                        emit_pair_failed(diffs, job, &pair, "the comparison process stopped");
                    }
                    skip.push(key.clone());
                    if let Some(rem) = remaining.as_mut() {
                        rem.retain(|p| p.key != key);
                    }
                    return ChildOutcome::Retry;
                }
                if progressed {
                    if remaining.as_ref().is_some_and(Vec::is_empty) {
                        return ChildOutcome::Done;
                    }
                    if remaining.as_ref().is_some_and(|r| !r.is_empty()) {
                        // Child exited cleanly after an abandoned exact-Boolean thread: continue
                        // with a fresh child for the remaining pairs.
                        return ChildOutcome::Retry;
                    }
                }
                return ChildOutcome::Fatal("the comparison process stopped".to_owned());
            }
        }
    }
}

/// Results collected by [`HeadlessRunner`] for one command.
pub(crate) struct HeadlessResults {
    pub events: Vec<(String, Value)>,
    pub cut_off: usize,
    pub warning: Option<String>,
}

/// Runs headless comparisons for one command, collecting its `part_diff` and `part_diff_done`
/// events for `headless::record` to append before `activity_finished`.
pub(crate) struct HeadlessRunner {
    activity: usize,
    diffs: Arc<Diffs>,
    events: Arc<Mutex<Vec<(String, Value)>>>,
    publications: Vec<Publication>,
    finished: bool,
    cut_off: usize,
    wait_warning: Option<String>,
}

impl HeadlessRunner {
    pub(crate) fn new(project: Project, activity: usize) -> Self {
        Self::with(activity, Diffs::new(project))
    }

    fn with(activity: usize, diffs: Diffs) -> Self {
        let diffs = Arc::new(diffs);
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        diffs.connect(Arc::new(move |event| {
            let mut guard = sink_events.lock().unwrap_or_else(|e| e.into_inner());
            match event {
                DiffEvent::Record {
                    run,
                    target,
                    mut data,
                } => {
                    data["activity"] = json!(run);
                    data["target"] = json!(target);
                    guard.push(("part_diff".to_owned(), data));
                }
                DiffEvent::Done {
                    run,
                    target,
                    fingerprint,
                    cut,
                } => {
                    guard.push((
                        "part_diff_done".to_owned(),
                        json!({
                            "activity": run,
                            "target": target,
                            "fingerprint": fingerprint,
                            "cut": cut,
                        }),
                    ));
                }
            }
        }));
        Self {
            activity,
            diffs,
            events,
            publications: Vec::new(),
            finished: false,
            cut_off: 0,
            wait_warning: None,
        }
    }

    pub(crate) fn published(&mut self, publication: Publication) {
        if push_publication(&mut self.publications, publication.clone()) {
            self.diffs.compare(self.activity, publication);
        }
    }

    pub(crate) fn merge_targets(&mut self, targets: &Value) {
        for publication in publications_from_targets(targets) {
            self.published(publication);
        }
    }

    /// Starts the run deadline and waits for all comparisons (up to `RUN_LIMIT`), killing any
    /// remaining children cleanly.
    pub(crate) fn finish(&mut self) {
        let wait_limit = self.diffs.limits().run + Duration::from_secs(15);
        self.finish_with_wait(wait_limit);
    }

    fn finish_with_wait(&mut self, wait_limit: Duration) {
        if self.finished {
            return;
        }
        self.finished = true;
        if self.publications.is_empty() {
            return;
        }
        let pubs = self.publications.clone();
        self.diffs.finish_activity(self.activity, pubs);
        match self.diffs.await_activity(self.activity, wait_limit) {
            Ok(cut_off) => self.cut_off = cut_off,
            Err(error) => {
                let message = format!("timed out waiting for part comparisons: {error}");
                eprintln!("golf: {message}");
                self.wait_warning = Some(message);
                self.cut_off = self.diffs.unfinished_or_cut_off(self.activity);
            }
        }
        self.diffs.stop();
        self.diffs.wait(STOP_WAIT);
    }

    pub(crate) fn take_results(&mut self) -> HeadlessResults {
        self.finish();
        let events = std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner()));
        HeadlessResults {
            events,
            cut_off: self.cut_off,
            warning: self.wait_warning.take(),
        }
    }
}

impl Drop for HeadlessRunner {
    fn drop(&mut self) {
        self.diffs.stop();
        self.diffs.wait(STOP_WAIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(ch: &str) -> String {
        ch.repeat(64)
    }

    fn use_item(row: usize, use_index: usize, s: &str, path: &[&str], tx: f64) -> IndexUse {
        let mut matrix = IDENTITY;
        matrix[12] = tx;
        IndexUse {
            row,
            use_index,
            sha: sha(s),
            path: path.iter().map(|p| (*p).to_owned()).collect(),
            matrix,
        }
    }

    #[test]
    fn pairing_single_part_exact_path_equal_sha_first_and_repeated_unnamed() {
        let mut exact_mat = |a: &IndexUse, b: &IndexUse| a.matrix == b.matrix;

        // 1. Single-part rule: pairs even when path differs.
        let old = [use_item(0, 0, "a", &["old_name"], 0.)];
        let new = [use_item(0, 0, "b", &["new_name"], 0.)];
        let pairs = pair_uses(&old, &new, &mut exact_mat);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].kind, PairKind::Compare);
        assert_eq!(pairs[0].uses, [[0, 0]]);

        // 2. Exact path only (no suffix or last-segment fallback): "a.leg" != "b.leg".
        let old = [
            use_item(0, 0, "a", &["a", "leg"], 0.),
            use_item(1, 0, "c", &["top"], 0.),
        ];
        let new = [
            use_item(0, 0, "b", &["b", "leg"], 0.),
            use_item(1, 0, "c", &["top"], 0.),
        ];
        let pairs = pair_uses(&old, &new, &mut exact_mat);
        assert_eq!(pairs.len(), 2);
        assert!(
            pairs
                .iter()
                .any(|p| p.kind == PairKind::New && p.uses == [[0, 0]])
        );
        assert!(
            pairs
                .iter()
                .any(|p| p.kind == PairKind::Removed && p.old_matrices.len() == 1)
        );

        // 3. Repeated unnamed placements: 8 to 8 with equal SHA+matrix matched first, and 8 to 6.
        let old8: Vec<_> = (0..8)
            .map(|i| use_item(0, i, "a", &["bolt"], i as f64 * 10.))
            .collect();
        // Reorder new8 and move one bolt from 70 -> 99.
        let mut new8: Vec<_> = (0..7)
            .rev()
            .map(|i| use_item(0, 6 - i, "a", &["bolt"], i as f64 * 10.))
            .collect();
        new8.push(use_item(0, 7, "a", &["bolt"], 99.));
        let pairs = pair_uses(&old8, &new8, &mut exact_mat);
        assert_eq!(pairs.len(), 1, "7 identical matched first, only 1 moved");
        assert_eq!(pairs[0].kind, PairKind::Moved);
        assert_eq!(pairs[0].uses, [[0, 7]]);
        assert_eq!(pairs[0].old_matrices[0][12], 70.);

        // 8 to 6: 6 identical matched, 2 removed.
        let new6: Vec<_> = (0..6)
            .map(|i| use_item(0, i, "a", &["bolt"], i as f64 * 10.))
            .collect();
        let pairs = pair_uses(&old8, &new6, &mut exact_mat);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].kind, PairKind::Removed);
        assert_eq!(pairs[0].old_matrices.len(), 2);
        assert_eq!(pairs[0].old_matrices[0][12], 60.);
        assert_eq!(pairs[0].old_matrices[1][12], 70.);
    }

    #[test]
    fn mixed_outcomes_for_one_row_and_placements_cap() {
        let mut exact_mat = |a: &IndexUse, b: &IndexUse| a.matrix == b.matrix;
        // One new row `0` used in 3 places: one kept, one moved, one new; plus two old parts into
        // one new row.
        let old = [
            use_item(0, 0, "a", &["p1"], 0.),
            use_item(0, 1, "a", &["p2"], 10.),
            use_item(1, 0, "x", &["p3"], 20.),
            use_item(2, 0, "y", &["p4"], 30.),
        ];
        let new = [
            use_item(0, 0, "a", &["p1"], 0.),  // same
            use_item(0, 1, "a", &["p2"], 15.), // moved
            use_item(0, 2, "a", &["p5"], 50.), // new
            use_item(0, 3, "a", &["p3"], 20.), // changed (x -> a)
            use_item(0, 4, "a", &["p4"], 30.), // changed (y -> a)
        ];
        let pairs = pair_uses(&old, &new, &mut exact_mat);
        assert_eq!(pairs.len(), 4);
        assert!(
            pairs
                .iter()
                .any(|p| p.kind == PairKind::Moved && p.uses == [[0, 1]])
        );
        assert!(
            pairs
                .iter()
                .any(|p| p.kind == PairKind::New && p.uses == [[0, 2]])
        );
        assert!(pairs.iter().any(|p| p.kind == PairKind::Compare
            && p.key.old == Some(sha("x"))
            && p.uses == [[0, 3]]));
        assert!(pairs.iter().any(|p| p.kind == PairKind::Compare
            && p.key.old == Some(sha("y"))
            && p.uses == [[0, 4]]));

        // Cap placements at MAX_PLACEMENTS with `more`.
        let many: Vec<[f64; 16]> = (0..MAX_PLACEMENTS + 15)
            .map(|i| {
                let mut m = IDENTITY;
                m[12] = i as f64;
                m
            })
            .collect();
        let (capped, extra) = cap_placements(&many);
        assert_eq!(capped.len(), MAX_PLACEMENTS);
        assert_eq!(extra, Some(15));
    }

    #[test]
    fn check_part_diff_validates_new_fields_and_caps() {
        let fp = sha("f");
        let a = sha("a");
        let b = sha("b");
        let blob = sha("c");
        let part_blob = sha("d");
        let good = json!({
            "fingerprint": fp,
            "change": "changed",
            "old": a,
            "new": b,
            "uses": [[0, 0], [0, 1]],
            "blob": blob,
            "files": [[blob, 100], [part_blob, 200]],
            "method": "exact",
            "added_mm3": 1.5,
            "removed_mm3": 0.0,
            "ignored": 0,
            "hidden": {"removed[0]": ["Face(1v1)"]},
            "name": "stand.top",
        });
        super::super::check_part_diff("stand", &good).expect("valid changed");

        // Target-level failed record with no uses is accepted.
        let target_failed = json!({
            "fingerprint": fp,
            "change": "failed",
            "reason": "time limit",
        });
        super::super::check_part_diff("stand", &target_failed).expect("valid target failure");

        // New record without blob/files is accepted.
        let added = json!({
            "fingerprint": fp,
            "change": "new",
            "new": b,
            "uses": [[0, 0]],
        });
        super::super::check_part_diff("stand", &added).expect("valid new");

        // Removed record with placements and `more` is accepted.
        let removed = json!({
            "fingerprint": fp,
            "change": "removed",
            "old": a,
            "placements": [IDENTITY],
            "more": 3,
            "blob": blob,
            "files": [[blob, 100]],
        });
        super::super::check_part_diff("stand", &removed).expect("valid removed");

        // Rejected cases.
        let mut with_same = good.clone();
        with_same["change"] = json!("same");
        super::super::check_part_diff("stand", &with_same).expect_err("no same records");

        let mut old_field = good.clone();
        old_field["part"] = json!("stand.top");
        super::super::check_part_diff("stand", &old_field).expect_err("removed field rejected");

        let mut too_many_placements = removed.clone();
        too_many_placements["placements"] = json!(vec![IDENTITY; MAX_PLACEMENTS + 1]);
        super::super::check_part_diff("stand", &too_many_placements).expect_err("placements cap");

        let mut too_many_uses = added.clone();
        too_many_uses["uses"] = json!(vec![[0, 0]; super::super::MAX_USES + 1]);
        super::super::check_part_diff("stand", &too_many_uses).expect_err("uses cap");

        let mut missing_files = good.clone();
        missing_files.as_object_mut().expect("obj").remove("files");
        super::super::check_part_diff("stand", &missing_files).expect_err("blob requires files");
    }

    #[test]
    fn rows_a_a_b_read_shas_from_index_parts_not_distinct_file_list() {
        // Two identical parts (rows 0 and 1 share one SHA) and one distinct part (row 2).
        let part_a1 = Arc::new(api::Part::cuboid(10., 10., 5., None).expect("a1"));
        let part_a2 = Arc::new(api::Part::cuboid(10., 10., 5., None).expect("a2"));
        let part_b = Arc::new(api::Part::cuboid(20., 10., 5., None).expect("b"));
        let placement = |target, tx: f64, name: &str| PlacementRecord {
            occurrence_id: golf::transfer::OccurrenceId::new(),
            target,
            location: golf::transfer::geometry::Transform::from_kernel(
                api::Location::translation(tx, 0., 0.).expect("loc").pose(),
            ),
            name: Some(name.to_owned()),
            colour: None,
            bodies: None,
        };
        let model = api::AssemblyModel {
            parts: vec![part_a1, part_a2, part_b],
            layout: golf::transfer::AssemblyLayout {
                occurrence_id: golf::transfer::OccurrenceId::new(),
                name: "aab".to_owned(),
                assemblies: Vec::new(),
                roots: vec![
                    placement(Definition::Part(0), 0., "first_a"),
                    placement(Definition::Part(1), 20., "second_a"),
                    placement(Definition::Part(2), 40., "third_b"),
                ],
            },
        };
        let split = model.split_view_transfer(CHORD, ANGLE).expect("split");
        assert_eq!(split.parts.len(), 2, "only 2 distinct part files");
        let TransferFile::Index { index } =
            TransferFile::from_bytes(&split.index).expect("decode index")
        else {
            panic!("expected Index");
        };
        assert_eq!(index.parts.len(), 3, "index still has 3 rows: A, A, B");
        let uses = index_uses(&index).expect("extract uses");
        assert_eq!(uses.len(), 3);
        let by_name: HashMap<_, _> = uses.iter().map(|u| (u.path.join("."), u)).collect();
        assert_eq!(by_name["first_a"].sha, by_name["second_a"].sha);
        assert_ne!(by_name["first_a"].sha, by_name["third_b"].sha);
        assert_ne!(by_name["first_a"].row, by_name["second_a"].row);
    }

    #[test]
    fn split_change_for_hole_includes_before_kept_and_removed_by_default() {
        let dir = tempfile::tempdir().expect("dir");
        let old = Arc::new(api::Part::cuboid(40., 30., 5., None).expect("plate"));
        let mut cut_plate = api::Part::cuboid(40., 30., 5., None).expect("plate");
        cut_plate
            .cut(&api::Part::cylinder(4., 10., None).expect("tool"))
            .expect("hole");
        let new = Arc::new(cut_plate);

        let mut differ = Differ::new(Start {
            root: dir.path().to_owned(),
            exact_seconds: 60.,
            writer_version: "test-v1".to_owned(),
        });
        let (cacheable, outcome) = differ.compare_parts(&old, &new, None);
        assert_eq!(outcome.change, "changed");
        assert!(cacheable.is_some());
        let blob = outcome.fields["blob"].as_str().expect("blob");
        let files = outcome.fields["files"].as_array().expect("files");
        assert!(files.iter().any(|f| f[0] == blob));
        let index_bytes =
            fs::read(model_artifacts::page_file_path(dir.path(), blob)).expect("index bytes");
        let TransferFile::Index { index } =
            TransferFile::from_bytes(&index_bytes).expect("decode change index")
        else {
            panic!("expected split change index");
        };
        let names: Vec<String> = index
            .assembly
            .leaves
            .iter()
            .map(|l| l.name.clone())
            .collect();
        assert!(names.contains(&"before".to_owned()), "{names:?}");
        assert!(names.contains(&"kept[0]".to_owned()), "{names:?}");
        assert!(names.contains(&"removed[0]".to_owned()), "{names:?}");
    }

    #[test]
    fn pair_cache_waits_for_running_pair_respects_writer_version_and_skips_limit_failures() {
        let dir = tempfile::tempdir().expect("dir");
        let old_sha = sha("1");
        let new_sha = sha("2");
        let blob_sha = sha("3");
        model_artifacts::write_page_file(dir.path(), &blob_sha, b"index-bytes").expect("blob");

        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let computes = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let root1 = dir.path().to_owned();
        let (o1, n1, b1, c1) = (
            old_sha.clone(),
            new_sha.clone(),
            blob_sha.clone(),
            computes.clone(),
        );
        let t1 = std::thread::spawn(move || {
            cached_or_compute(&root1, "v1", &o1, &n1, || {
                c1.fetch_add(1, Ordering::SeqCst);
                entered_tx.send(()).expect("signal entered");
                release_rx.recv().expect("wait release");
                let entry = CachedPair {
                    outcome: "changed".to_owned(),
                    method: Some("exact".to_owned()),
                    added_mm3: Some(5.0),
                    removed_mm3: Some(0.0),
                    ignored: 0,
                    hidden: Some(json!({})),
                    fallback: None,
                    blob: Some(b1.clone()),
                    files: Some(vec![(b1, 11)]),
                };
                (Some(entry.clone()), Outcome::from_cached(entry))
            })
        });

        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("t1 acquired lock");
        let root2 = dir.path().to_owned();
        let (o2, n2, c2) = (old_sha.clone(), new_sha.clone(), computes.clone());
        let t2 = std::thread::spawn(move || {
            cached_or_compute(&root2, "v1", &o2, &n2, || {
                c2.fetch_add(1, Ordering::SeqCst);
                (None, Outcome::failed("should not compute twice"))
            })
        });
        release_tx.send(()).expect("release t1");
        let r1 = t1.join().expect("t1");
        let r2 = t2.join().expect("t2");
        assert_eq!(
            computes.load(Ordering::SeqCst),
            1,
            "computed once across waiters"
        );
        assert_eq!(r1.change, "changed");
        assert_eq!(r2.change, "changed");
        assert_eq!(r2.fields["blob"], blob_sha);

        // Changing writer version computes again.
        let r3 = cached_or_compute(dir.path(), "v2", &old_sha, &new_sha, || {
            computes.fetch_add(1, Ordering::SeqCst);
            (None, Outcome::failed("time limit"))
        });
        assert_eq!(
            computes.load(Ordering::SeqCst),
            2,
            "new writer version recomputed"
        );
        assert_eq!(r3.change, "failed");
        assert!(
            !pair_cache_path(dir.path(), "v2", &old_sha, &new_sha).exists(),
            "limit failure not cached"
        );
    }

    fn write_saved_model_snapshot(
        root: &Path,
        snapshot_id: &str,
        old_model: &api::AssemblyModel,
        new_model: &api::AssemblyModel,
    ) -> String {
        let dir = compare_dir(root).join(snapshot_id);
        let _old_fp = model_artifacts::fixture::save(&dir.join("old"), old_model, b"old");
        model_artifacts::fixture::save(&dir.join("new"), new_model, b"new")
    }

    #[test]
    fn part_target_and_assembly_share_one_pair_computation_and_change_file() {
        let dir = tempfile::tempdir().expect("project");
        let old_plate = Arc::new(api::Part::cuboid(40., 30., 5., None).expect("old plate"));
        let mut new_plate_val = api::Part::cuboid(40., 30., 5., None).expect("new plate");
        new_plate_val
            .cut(&api::Part::cylinder(4., 10., None).expect("tool"))
            .expect("hole");
        let new_plate = Arc::new(new_plate_val);
        let pin = Arc::new(api::Part::cylinder(2., 10., None).expect("pin"));

        let single = |part: &Arc<api::Part>| api::AssemblyModel {
            parts: vec![part.clone()],
            layout: golf::transfer::AssemblyLayout {
                occurrence_id: golf::transfer::OccurrenceId::new(),
                name: "plate".to_owned(),
                assemblies: Vec::new(),
                roots: vec![PlacementRecord {
                    occurrence_id: golf::transfer::OccurrenceId::new(),
                    target: Definition::Part(0),
                    location: golf::transfer::geometry::Transform::default(),
                    name: Some("plate".to_owned()),
                    colour: None,
                    bodies: None,
                }],
            },
        };
        let assembly = |plate: &Arc<api::Part>| api::AssemblyModel {
            parts: vec![plate.clone(), pin.clone()],
            layout: golf::transfer::AssemblyLayout {
                occurrence_id: golf::transfer::OccurrenceId::new(),
                name: "stand".to_owned(),
                assemblies: Vec::new(),
                roots: vec![
                    PlacementRecord {
                        occurrence_id: golf::transfer::OccurrenceId::new(),
                        target: Definition::Part(0),
                        location: golf::transfer::geometry::Transform::default(),
                        name: Some("top".to_owned()),
                        colour: None,
                        bodies: None,
                    },
                    PlacementRecord {
                        occurrence_id: golf::transfer::OccurrenceId::new(),
                        target: Definition::Part(1),
                        location: golf::transfer::geometry::Transform::from_kernel(
                            api::Location::translation(15., 0., 0.).expect("loc").pose(),
                        ),
                        name: Some("pin".to_owned()),
                        colour: None,
                        bodies: None,
                    },
                ],
            },
        };

        let snap_plate = "00000000000000000000000000000001";
        let snap_stand = "00000000000000000000000000000002";
        let plate_fp = write_saved_model_snapshot(
            dir.path(),
            snap_plate,
            &single(&old_plate),
            &single(&new_plate),
        );
        let stand_fp = write_saved_model_snapshot(
            dir.path(),
            snap_stand,
            &assembly(&old_plate),
            &assembly(&new_plate),
        );

        let mut differ = Differ::new(Start {
            root: dir.path().to_owned(),
            exact_seconds: 60.,
            writer_version: "shared-v1".to_owned(),
        });
        let mut plate_lines = Vec::new();
        differ.run(
            Job {
                id: 1,
                snapshot: compare_dir(dir.path()).join(snap_plate),
                fingerprint: plate_fp,
                skip: Vec::new(),
            },
            &mut |line| {
                plate_lines.push(line);
                Ok(())
            },
        );
        let plate_rec = plate_lines
            .iter()
            .find_map(|l| l.get("record"))
            .expect("plate changed record");
        assert_eq!(plate_rec["change"], "changed");
        // `before` reuses the old part's exact SHA-256 file in `.golf/page-files/`, and the
        // change index joins cleanly via `golf::transfer::join`.
        let plate_old = plate_rec["old"].as_str().expect("old sha");
        let plate_files = plate_rec["files"].as_array().expect("files");
        assert!(
            plate_files.iter().any(|f| f[0] == plate_old),
            "before should reuse old part SHA {plate_old}: {plate_files:?}"
        );
        let change_idx_bytes = fs::read(model_artifacts::page_file_path(
            dir.path(),
            plate_rec["blob"].as_str().expect("blob"),
        ))
        .expect("change index");
        let TransferFile::Index { index: change_idx } =
            TransferFile::from_bytes(&change_idx_bytes).expect("decode change index")
        else {
            panic!("expected Index");
        };
        let joined = golf::transfer::join(&change_idx, |sha| {
            fs::read(model_artifacts::page_file_path(dir.path(), sha)).ok()
        })
        .expect("change index joins with reused old part");
        assert!(joined.assembly.leaves.iter().any(|l| l.name == "before"));

        let cache_dir = pair_cache_dir(dir.path(), "shared-v1");
        let cached_files: Vec<_> = fs::read_dir(&cache_dir)
            .expect("cache dir")
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "json"))
            .collect();
        assert_eq!(cached_files.len(), 1, "one pair cache entry written");

        // Fresh Differ compares the assembly: reuses the exact cached pair & blob without
        // recomputing (even with exact_seconds = 0, proving exact Booleans were not run again!).
        let mut differ2 = Differ::new(Start {
            root: dir.path().to_owned(),
            exact_seconds: 0.,
            writer_version: "shared-v1".to_owned(),
        });
        let mut stand_lines = Vec::new();
        differ2.run(
            Job {
                id: 2,
                snapshot: compare_dir(dir.path()).join(snap_stand),
                fingerprint: stand_fp,
                skip: Vec::new(),
            },
            &mut |line| {
                stand_lines.push(line);
                Ok(())
            },
        );
        let stand_records: Vec<_> = stand_lines.iter().filter_map(|l| l.get("record")).collect();
        assert_eq!(stand_records.len(), 1, "unchanged pin gets no record");
        assert_eq!(stand_records[0]["change"], "changed");
        assert_eq!(
            stand_records[0]["blob"], plate_rec["blob"],
            "assembly reuses part target's change file"
        );
        assert_eq!(stand_records[0]["files"], plate_rec["files"]);
        assert_eq!(
            stand_records[0]["method"], "exact",
            "served from cache, not recomputed with 0s exact limit"
        );
    }

    #[cfg(unix)]
    fn sh_diffs(
        dir: &Path,
        script: &str,
        limits: Limits,
    ) -> (Arc<Diffs>, Arc<Mutex<Vec<DiffEvent>>>) {
        let diffs = Arc::new(Diffs::with(
            Project::new(dir),
            vec!["sh".into(), "-c".into(), script.into()],
            limits,
        ));
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        diffs.connect(Arc::new(move |ev| {
            sink.lock().expect("events").push(ev);
        }));
        (diffs, events)
    }

    #[cfg(unix)]
    fn short_limits(run: Duration) -> Limits {
        Limits {
            exact: Duration::from_millis(100),
            part: Duration::from_millis(300),
            run,
            load: Duration::from_millis(300),
            snapshot_age: SNAPSHOT_AGE,
            concurrency: 2,
            writer_version: Some("test-v1".to_owned()),
        }
    }

    #[cfg(unix)]
    fn fake_snapshot(dir: &Path, id: &str) {
        let path = compare_dir(dir).join(id);
        fs::create_dir_all(path.join("old")).expect("old");
        fs::create_dir_all(path.join("new")).expect("new");
        fs::write(path.join("new/.lock"), b"").expect("lock");
    }

    #[cfg(unix)]
    #[test]
    fn done_events_emitted_for_failed_snapshot_cleaned_snapshot_cancelled_job_and_unstarted_deadline()
     {
        let dir = tempfile::tempdir().expect("dir");
        let fp = sha("f");
        let snap_old = "00000000000000000000000000000010";
        let snap_slow = "00000000000000000000000000000011";
        let snap_unstarted = "00000000000000000000000000000012";
        let snap_cancel = "00000000000000000000000000000013";

        // 1. Old snapshot (> 1 h) is cleaned when the runner starts, so its job gets a failed
        //    record + done event.
        fake_snapshot(dir.path(), snap_old);
        let old_lock = compare_dir(dir.path()).join(snap_old).join("new/.lock");
        let two_hours_ago = std::time::SystemTime::now() - Duration::from_secs(7200);
        fs::File::options()
            .write(true)
            .open(&old_lock)
            .expect("open lock")
            .set_modified(two_hours_ago)
            .expect("backdate");

        // Script sleeps briefly on snap_slow so concurrency=1 leaves snap_unstarted queued past
        // the short run deadline.
        let script = r#"
read -r _start
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *00000000000000000000000000000011*)
      printf '{"id":%s,"pairs":[{"key":{"old":"%s","new":"%s"},"uses":[[0,0]],"name":"slow"}]}\n' "$id" "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
      printf '{"id":%s,"start":{"old":"%s","new":"%s"}}\n' "$id" "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
      sleep 5
      ;;
  esac
done
"#;
        let mut limits = short_limits(Duration::from_millis(250));
        limits.concurrency = 1;
        limits.part = Duration::from_secs(10);
        let (diffs, events) = sh_diffs(dir.path(), script, limits);
        assert!(
            !compare_dir(dir.path()).join(snap_old).exists(),
            "old snapshot cleaned on runner start"
        );

        fake_snapshot(dir.path(), snap_slow);
        fake_snapshot(dir.path(), snap_unstarted);

        // Failed snapshot (no snapshot id, with reason).
        diffs.compare(
            1,
            Publication {
                target: "failed_snap".to_owned(),
                fingerprint: fp.clone(),
                snapshot: None,
                reason: Some("disk full".to_owned()),
            },
        );
        // Cleaned snapshot (snapshot id no longer exists on disk).
        diffs.compare(
            1,
            Publication {
                target: "cleaned_snap".to_owned(),
                fingerprint: fp.clone(),
                snapshot: Some(snap_old.to_owned()),
                reason: None,
            },
        );
        // Slow target + unstarted queued target hit run deadline.
        diffs.compare(
            1,
            Publication {
                target: "slow".to_owned(),
                fingerprint: fp.clone(),
                snapshot: Some(snap_slow.to_owned()),
                reason: None,
            },
        );
        diffs.compare(
            1,
            Publication {
                target: "unstarted".to_owned(),
                fingerprint: fp.clone(),
                snapshot: Some(snap_unstarted.to_owned()),
                reason: None,
            },
        );
        diffs.finish_activity(1, Vec::new());
        let cut_off = diffs
            .await_activity(1, Duration::from_secs(10))
            .expect("await activity 1");
        assert_eq!(
            cut_off, 2,
            "slow pair + unstarted target both cut off by run limit"
        );

        let recorded = events.lock().expect("events").clone();
        for target in ["failed_snap", "cleaned_snap", "slow", "unstarted"] {
            let dones: Vec<_> = recorded
                .iter()
                .filter(
                    |e| matches!(e, DiffEvent::Done { target: t, cut: false, .. } if t == target),
                )
                .collect();
            assert_eq!(
                dones.len(),
                1,
                "exactly one done event for {target}: {recorded:?}"
            );
            let failed = recorded.iter().find_map(|e| match e {
                DiffEvent::Record {
                    target: t, data, ..
                } if t == target => Some(data),
                _ => None,
            });
            let failed = failed.unwrap_or_else(|| panic!("expected failed record for {target}"));
            assert_eq!(failed["change"], "failed");
            if target == "slow" {
                assert_eq!(failed["reason"], "time limit");
                assert_eq!(failed["uses"], json!([[0, 0]]), "slow pair keeps uses");
            } else if target == "unstarted" {
                assert_eq!(failed["reason"], "time limit");
                assert!(failed.get("uses").is_none());
            } else if target == "failed_snap" {
                assert_eq!(failed["reason"], "disk full");
            }
        }

        // Cancelled job produces cut: true done event and deletes snapshot.
        fake_snapshot(dir.path(), snap_cancel);
        let (diffs2, events2) = sh_diffs(dir.path(), script, short_limits(Duration::from_secs(10)));
        // Use snap_slow id so child stays running while cancel_target arrives.
        fake_snapshot(dir.path(), snap_slow);
        diffs2.compare(
            1,
            Publication {
                target: "plate".to_owned(),
                fingerprint: fp.clone(),
                snapshot: Some(snap_slow.to_owned()),
                reason: None,
            },
        );
        diffs2.finish_activity(1, Vec::new());
        diffs2.cancel_target("plate", 2);
        let _ = diffs2.await_activity(1, Duration::from_secs(10));
        let rec2 = events2.lock().expect("events2").clone();
        let cut_dones: Vec<_> = rec2
            .iter()
            .filter(|e| matches!(e, DiffEvent::Done { target, cut: true, .. } if target == "plate"))
            .collect();
        assert_eq!(cut_dones.len(), 1, "one cut done event: {rec2:?}");
        assert!(
            !compare_dir(dir.path()).join(snap_slow).exists(),
            "cancelled snapshot removed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn killed_pair_keeps_uses_and_killed_before_pairing_gives_target_level_failure() {
        let dir = tempfile::tempdir().expect("dir");
        let fp = sha("f");
        let snap_kill_pair = "00000000000000000000000000000020";
        let snap_kill_load = "00000000000000000000000000000021";
        fake_snapshot(dir.path(), snap_kill_pair);
        fake_snapshot(dir.path(), snap_kill_load);

        let script = r#"
read -r _start
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *00000000000000000000000000000020*)
      printf '{"id":%s,"pairs":[{"key":{"old":"%s","new":"%s"},"uses":[[2,1]],"name":"stand.bracket"}]}\n' "$id" "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
      printf '{"id":%s,"start":{"old":"%s","new":"%s"}}\n' "$id" "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
      exit 1
      ;;
    *00000000000000000000000000000021*)
      exit 1
      ;;
  esac
done
"#;
        let (diffs, events) = sh_diffs(dir.path(), script, short_limits(Duration::from_secs(10)));
        diffs.compare(
            1,
            Publication {
                target: "pair_crash".to_owned(),
                fingerprint: fp.clone(),
                snapshot: Some(snap_kill_pair.to_owned()),
                reason: None,
            },
        );
        diffs.compare(
            1,
            Publication {
                target: "load_crash".to_owned(),
                fingerprint: fp.clone(),
                snapshot: Some(snap_kill_load.to_owned()),
                reason: None,
            },
        );
        diffs.finish_activity(1, Vec::new());
        diffs
            .await_activity(1, Duration::from_secs(10))
            .expect("await");
        let rec = events.lock().expect("events").clone();

        let pair_rec = rec
            .iter()
            .find_map(|e| match e {
                DiffEvent::Record { target, data, .. } if target == "pair_crash" => Some(data),
                _ => None,
            })
            .expect("pair failure");
        assert_eq!(pair_rec["change"], "failed");
        assert_eq!(pair_rec["uses"], json!([[2, 1]]));
        assert_eq!(pair_rec["name"], "stand.bracket");

        let load_rec = rec
            .iter()
            .find_map(|e| match e {
                DiffEvent::Record { target, data, .. } if target == "load_crash" => Some(data),
                _ => None,
            })
            .expect("load failure");
        assert_eq!(load_rec["change"], "failed");
        assert!(load_rec.get("uses").is_none(), "no uses before pairing");
    }

    #[cfg(unix)]
    #[test]
    fn live_server_handles_compare_lost_compare_delayed_compare_failing_analyse_and_await() {
        let dir = tempfile::tempdir().expect("project");
        let project = Project::new(dir.path());
        crate::page::record(
            &project,
            "https://claude.ai/artifact/live-compare",
            crate::project::Audience::Private,
        )
        .expect("record artifact page");
        let fp = sha("f");
        let snap_ok = "00000000000000000000000000000030";
        let snap_lost = "00000000000000000000000000000031";
        let snap_analyse = "00000000000000000000000000000032";
        fake_snapshot(dir.path(), snap_ok);
        fake_snapshot(dir.path(), snap_lost);
        fake_snapshot(dir.path(), snap_analyse);

        let script = r#"
read -r _start
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  fp=$(printf '%s' "$line" | sed -n 's/.*"fingerprint":"\([^"]*\)".*/\1/p')
  new_sha="bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
  printf '{"id":%s,"pairs":[{"key":{"old":null,"new":"%s"},"uses":[[0,0]],"name":"part"}]}\n' "$id" "$new_sha"
  printf '{"id":%s,"start":{"old":null,"new":"%s"}}\n' "$id" "$new_sha"
  printf '{"id":%s,"key":{"old":null,"new":"%s"},"record":{"fingerprint":"%s","change":"new","new":"%s","uses":[[0,0]],"name":"part"}}\n' "$id" "$new_sha" "$fp" "$new_sha"
  printf '{"id":%s,"done":true}\n' "$id"
done
"#;
        let diffs = Arc::new(Diffs::with(
            project.clone(),
            vec!["sh".into(), "-c".into(), script.into()],
            short_limits(Duration::from_secs(10)),
        ));
        let live = super::super::Live::with_diffs(project.clone(), diffs);
        live.load_log().expect("load log");
        live.serve_commands();
        live.compare_parts();

        // Scenario 1: live route Compare + lost Compare started from Finish's publications +
        // AwaitComparisons returns after all records and done events are written.
        let begin = live
            .agent_request(json!({"request": "begin", "tool": "build", "arguments": {}}))
            .expect("begin build");
        let entry = begin["entry"].as_u64().expect("entry") as usize;
        live.agent_request(json!({
            "request": "compare",
            "activity": entry,
            "target": "plate",
            "fingerprint": fp,
            "snapshot": snap_ok,
        }))
        .expect("compare plate");
        live.agent_request(json!({
            "request": "finish",
            "entry": entry,
            "outcome": {"value": {"artifact": "stand", "fingerprint": fp}, "error": false, "images": []},
            "publications": [
                {"target": "plate", "fingerprint": fp, "snapshot": snap_ok},
                {"target": "stand", "fingerprint": fp, "snapshot": snap_lost},
            ],
        }))
        .expect("finish build");
        let waited = live
            .agent_request(json!({"request": "await_comparisons", "activity": entry}))
            .expect("await");
        assert_eq!(waited["cut_off"], 0);
        let snap = live.page_snapshot();
        assert_eq!(snap["part_diffs"].as_array().expect("diffs").len(), 2);
        assert_eq!(snap["part_diffs_done"].as_array().expect("done").len(), 2);

        // Scenario 2: failing analyse after a rebuilt input, with a delayed Compare arriving
        // AFTER Finish: produces the input's result and EXACTLY ONE done event.
        let begin2 = live
            .agent_request(json!({"request": "begin", "tool": "analyse", "arguments": {}}))
            .expect("begin analyse");
        let entry2 = begin2["entry"].as_u64().expect("entry2") as usize;
        live.agent_request(json!({
            "request": "finish",
            "entry": entry2,
            "outcome": {"value": {"error": {"kind": "script", "message": "analyse failed"}}, "error": true, "images": []},
            "publications": [
                {"target": "rebuilt_input", "fingerprint": fp, "snapshot": snap_analyse},
            ],
        }))
        .expect("finish failing analyse");
        // Delayed Compare arrives after Finish: deduplicated!
        live.agent_request(json!({
            "request": "compare",
            "activity": entry2,
            "target": "rebuilt_input",
            "fingerprint": fp,
            "snapshot": snap_analyse,
        }))
        .expect("delayed compare");
        live.agent_request(json!({"request": "await_comparisons", "activity": entry2}))
            .expect("await analyse");
        let records = super::super::headless::records_after(dir.path(), 0).expect("read log");
        let input_dones: Vec<_> = records
            .records
            .iter()
            .filter(|r| {
                r["type"] == "part_diff_done"
                    && r["data"]["activity"] == entry2
                    && r["data"]["target"] == "rebuilt_input"
            })
            .collect();
        assert_eq!(
            input_dones.len(),
            1,
            "exactly one done event despite delayed Compare"
        );
        let input_diffs: Vec<_> = records
            .records
            .iter()
            .filter(|r| {
                r["type"] == "part_diff"
                    && r["data"]["activity"] == entry2
                    && r["data"]["target"] == "rebuilt_input"
            })
            .collect();
        assert_eq!(
            input_diffs.len(),
            1,
            "rebuilt input recorded despite analyse failure"
        );
    }

    #[test]
    fn cross_language_uses_fixture_matches_rust_index_uses() {
        use base64::Engine as _;

        // Optionally regenerate the committed fixture by setting WRITE_PART_DIFF_USES_FIXTURE=<path>.
        if let Some(out_path) = std::env::var_os("WRITE_PART_DIFF_USES_FIXTURE") {
            let mut two_body = api::Part::cuboid(20., 10., 5., None).expect("block");
            two_body
                .cut(&api::Part::cuboid(4., 20., 20., None).expect("slot"))
                .expect("two bodies");
            assert_eq!(two_body.bodies().len(), 2);
            let duo = Arc::new(two_body);
            let pin_a = Arc::new(api::Part::cylinder(2., 8., None).expect("pin a"));
            let pin_b = Arc::new(api::Part::cylinder(2., 8., None).expect("pin b"));
            let half = std::f64::consts::FRAC_1_SQRT_2;
            let place = |target, tx: f64, ty: f64, rot: [f64; 4], name: &str| PlacementRecord {
                occurrence_id: golf::transfer::OccurrenceId::new(),
                target,
                location: golf::transfer::geometry::Transform {
                    translation: [tx, ty, 0.],
                    rotation: rot,
                },
                name: Some(name.to_owned()),
                colour: None,
                bodies: None,
            };
            let id_rot = [0., 0., 0., 1.];
            let rot_z90 = [0., 0., half, half];
            let model = api::AssemblyModel {
                parts: vec![duo, pin_a, pin_b],
                layout: golf::transfer::AssemblyLayout {
                    occurrence_id: golf::transfer::OccurrenceId::new(),
                    name: "uses_fixture".to_owned(),
                    assemblies: vec![golf::transfer::AssemblyDefinition {
                        occurrence_id: golf::transfer::OccurrenceId::new(),
                        name: "sub".to_owned(),
                        children: vec![
                            place(Definition::Part(0), 5., 0., id_rot, "duo_b"),
                            place(Definition::Part(1), 0., 5., id_rot, "pin_in_sub"),
                        ],
                    }],
                    roots: vec![
                        place(Definition::Part(0), 10., 0., id_rot, "duo_a"),
                        place(Definition::Assembly(0), 0., 20., rot_z90, "sub"),
                        place(Definition::Part(1), 30., 0., id_rot, "pin_first"),
                        place(Definition::Part(2), 40., 0., id_rot, "pin_second"),
                        place(Definition::Part(2), 50., 0., id_rot, "pin_third"),
                    ],
                },
            };
            let split = model.split_view_transfer(CHORD, ANGLE).expect("split");
            let TransferFile::Index { mut index } =
                TransferFile::from_bytes(&split.index).expect("decode index")
            else {
                panic!("expected Index");
            };
            // Place `pin_first` ahead of `sub/pin_in_sub` in `assembly.leaves` while `root.children`
            // keeps `sub` before `pin_first`, so table order differs from depth-first order.
            let pos_sub = index
                .assembly
                .leaves
                .iter()
                .position(|l| l.name == "pin_in_sub")
                .expect("pin_in_sub leaf");
            let pos_root = index
                .assembly
                .leaves
                .iter()
                .position(|l| l.name == "pin_first")
                .expect("pin_first leaf");
            index.assembly.leaves.swap(pos_sub, pos_root);
            let index_bytes = TransferFile::Index {
                index: index.clone(),
            }
            .to_bytes()
            .expect("encode index");
            let uses = index_uses(&index).expect("index_uses");
            let b64 = base64::engine::general_purpose::STANDARD;
            let parts_map: BTreeMap<String, String> = split
                .parts
                .iter()
                .map(|(sha, bytes)| (sha.clone(), b64.encode(bytes)))
                .collect();
            let row_shas: Vec<String> = index.parts.iter().map(|p| p.sha256.clone()).collect();
            // Count bodies per row from the index's leaf entries for the first occurrence of each row.
            let mut body_counts: HashMap<usize, usize> = HashMap::new();
            for leaf in &index.assembly.leaves {
                let row = (leaf.part.0.part() - 1) as usize;
                let occ = leaf.occurrence_id;
                let first_occ = index
                    .assembly
                    .leaves
                    .iter()
                    .find(|l| (l.part.0.part() - 1) as usize == row)
                    .map(|l| l.occurrence_id);
                if Some(occ) == first_occ {
                    *body_counts.entry(row).or_default() += 1;
                }
            }
            let fixture = json!({
                "index_base64": b64.encode(&index_bytes),
                "parts": parts_map,
                "row_shas": row_shas,
                "uses": uses.iter().map(|u| json!({
                    "row": u.row,
                    "use": u.use_index,
                    "sha256": u.sha,
                    "bodies": body_counts.get(&u.row).copied().unwrap_or(1),
                    "path": u.path,
                    "matrix": u.matrix,
                })).collect::<Vec<_>>(),
            });
            fs::write(
                &out_path,
                serde_json::to_string_pretty(&fixture).expect("json") + "\n",
            )
            .expect("write fixture");
            return;
        }

        let fixture: Value = serde_json::from_str(include_str!("part_diff_uses_fixture.json"))
            .expect("parse fixture");
        let b64 = base64::engine::general_purpose::STANDARD;
        let index_bytes = b64
            .decode(fixture["index_base64"].as_str().expect("index_base64"))
            .expect("decode index b64");
        let TransferFile::Index { index } =
            TransferFile::from_bytes(&index_bytes).expect("parse transfer index")
        else {
            panic!("fixture is not File::Index");
        };
        let row_shas: Vec<String> = index.parts.iter().map(|p| p.sha256.clone()).collect();
        assert_eq!(json!(row_shas), fixture["row_shas"]);
        assert_eq!(row_shas.len(), 3, "three rows (two share one SHA)");
        assert_eq!(
            fixture["parts"].as_object().expect("parts").len(),
            2,
            "two distinct part files"
        );
        let uses = index_uses(&index).expect("index_uses");
        let expected = fixture["uses"].as_array().expect("uses array");
        assert_eq!(uses.len(), expected.len());
        assert_eq!(uses.len(), 6);
        let row1: Vec<_> = uses.iter().filter(|u| u.row == 1).collect();
        assert_eq!(row1.len(), 2);
        // `root.children` lists `sub` before `pin_first`, while `assembly.leaves` lists
        // `pin_first` before `pin_in_sub`: both sides must follow `assembly.leaves` table order.
        let root_node = index
            .assembly
            .nodes
            .iter()
            .find(|n| n.id == index.assembly.root)
            .expect("root node");
        let sub_node_id = index
            .assembly
            .nodes
            .iter()
            .find(|n| n.name == "sub")
            .expect("sub node")
            .id;
        let pin_first_leaf_id = index
            .assembly
            .leaves
            .iter()
            .find(|l| l.name == "pin_first")
            .expect("pin_first leaf")
            .id;
        let sub_child_pos = root_node
            .children
            .iter()
            .position(|c| matches!(c, golf::transfer::Child::Node(id) if *id == sub_node_id))
            .expect("sub in root.children");
        let pin_child_pos = root_node
            .children
            .iter()
            .position(|c| matches!(c, golf::transfer::Child::Leaf(id) if *id == pin_first_leaf_id))
            .expect("pin_first in root.children");
        assert!(
            sub_child_pos < pin_child_pos,
            "tree order has sub before pin_first"
        );
        assert_eq!(row1[0].path, vec!["pin_first".to_owned()]);
        assert_eq!(row1[0].use_index, 0);
        assert_eq!(
            row1[1].path,
            vec!["sub".to_owned(), "pin_in_sub".to_owned()]
        );
        assert_eq!(row1[1].use_index, 1);
        for (actual, want) in uses.iter().zip(expected) {
            assert_eq!(actual.row as u64, want["row"].as_u64().expect("row"));
            assert_eq!(actual.use_index as u64, want["use"].as_u64().expect("use"));
            assert_eq!(actual.sha, want["sha256"].as_str().expect("sha256"));
            assert_eq!(json!(actual.path), want["path"]);
            let want_mat: Vec<f64> = want["matrix"]
                .as_array()
                .expect("matrix")
                .iter()
                .map(|v| v.as_f64().expect("f64"))
                .collect();
            assert_eq!(actual.matrix.as_slice(), want_mat.as_slice());
        }
    }

    #[test]
    fn index_uses_follows_assembly_leaves_table_order_over_dfs_children() {
        let pin = Arc::new(api::Part::cylinder(2., 8., None).expect("pin"));
        let place = |target, tx: f64, name: &str| PlacementRecord {
            occurrence_id: golf::transfer::OccurrenceId::new(),
            target,
            location: golf::transfer::geometry::Transform {
                translation: [tx, 0., 0.],
                rotation: [0., 0., 0., 1.],
            },
            name: Some(name.to_owned()),
            colour: None,
            bodies: None,
        };
        let model = api::AssemblyModel {
            parts: vec![pin],
            layout: golf::transfer::AssemblyLayout {
                occurrence_id: golf::transfer::OccurrenceId::new(),
                name: "order".to_owned(),
                assemblies: vec![golf::transfer::AssemblyDefinition {
                    occurrence_id: golf::transfer::OccurrenceId::new(),
                    name: "sub".to_owned(),
                    children: vec![place(Definition::Part(0), 5., "pin_sub")],
                }],
                roots: vec![
                    place(Definition::Assembly(0), 0., "sub"),
                    place(Definition::Part(0), 20., "pin_root"),
                ],
            },
        };
        let split = model.split_view_transfer(CHORD, ANGLE).expect("split");
        let TransferFile::Index { mut index } =
            TransferFile::from_bytes(&split.index).expect("decode index")
        else {
            panic!("expected Index");
        };
        // Put the direct root leaf ahead of the sub-assembly leaf in `assembly.leaves` even though
        // `root.children` lists `sub` first.
        index.assembly.leaves.reverse();
        assert_eq!(index.assembly.leaves[0].name, "pin_root");
        assert_eq!(index.assembly.leaves[1].name, "pin_sub");
        let uses = index_uses(&index).expect("index_uses");
        assert_eq!(uses.len(), 2);
        assert_eq!(uses[0].path, vec!["pin_root".to_owned()]);
        assert_eq!(uses[0].use_index, 0);
        assert_eq!(uses[1].path, vec!["sub".to_owned(), "pin_sub".to_owned()]);
        assert_eq!(uses[1].use_index, 1);
    }

    #[test]
    fn uniform_cube_resize_is_detected_as_changed_and_cached() {
        let dir = tempfile::tempdir().expect("project");
        let small_cube = Arc::new(api::Part::cuboid(10., 10., 10., None).expect("10mm cube"));
        let large_cube = Arc::new(api::Part::cuboid(20., 20., 20., None).expect("20mm cube"));
        let same_cube = Arc::new(api::Part::cuboid(10., 10., 10., None).expect("10mm cube copy"));
        assert!(!same_signature(&small_cube, &large_cube));
        assert!(same_signature(&small_cube, &same_cube));

        let single = |part: &Arc<api::Part>| api::AssemblyModel {
            parts: vec![part.clone()],
            layout: golf::transfer::AssemblyLayout {
                occurrence_id: golf::transfer::OccurrenceId::new(),
                name: "cube".to_owned(),
                assemblies: Vec::new(),
                roots: vec![PlacementRecord {
                    occurrence_id: golf::transfer::OccurrenceId::new(),
                    target: Definition::Part(0),
                    location: golf::transfer::geometry::Transform::default(),
                    name: Some("cube".to_owned()),
                    colour: None,
                    bodies: None,
                }],
            },
        };
        let snap_id = "0123456789abcdef0123456789abcdef";
        let fp = write_saved_model_snapshot(
            dir.path(),
            snap_id,
            &single(&small_cube),
            &single(&large_cube),
        );

        let mut differ = Differ::new(Start {
            root: dir.path().to_owned(),
            exact_seconds: 60.,
            writer_version: "resize-v1".to_owned(),
        });
        let mut lines = Vec::new();
        assert!(differ.run(
            Job {
                id: 1,
                snapshot: compare_dir(dir.path()).join(snap_id),
                fingerprint: fp.clone(),
                skip: Vec::new(),
            },
            &mut |line| {
                lines.push(line);
                Ok(())
            },
        ));
        let rec = lines
            .iter()
            .find_map(|l| l.get("record"))
            .expect("changed record");
        assert_eq!(rec["change"], "changed");
        assert_eq!(rec["method"], "exact");
        assert_eq!(rec["added_mm3"], 7000.0);
        assert_eq!(rec["removed_mm3"], 0.0);

        // Second run with exact_seconds = 0 must serve the cached "changed" result, not "same".
        let mut differ2 = Differ::new(Start {
            root: dir.path().to_owned(),
            exact_seconds: 0.,
            writer_version: "resize-v1".to_owned(),
        });
        let mut lines2 = Vec::new();
        assert!(differ2.run(
            Job {
                id: 2,
                snapshot: compare_dir(dir.path()).join(snap_id),
                fingerprint: fp,
                skip: Vec::new(),
            },
            &mut |line| {
                lines2.push(line);
                Ok(())
            },
        ));
        let rec2 = lines2
            .iter()
            .find_map(|l| l.get("record"))
            .expect("cached changed record");
        assert_eq!(rec2["change"], "changed");
        assert_eq!(rec2["method"], "exact");
        assert_eq!(rec2["blob"], rec["blob"]);
    }

    #[cfg(unix)]
    #[test]
    fn exact_timeout_on_last_pair_writes_done_and_emits_no_target_failure() {
        let dir = tempfile::tempdir().expect("project");
        let old_plate = Arc::new(api::Part::cuboid(20., 20., 5., None).expect("old"));
        let mut new_plate_val = api::Part::cuboid(20., 20., 5., None).expect("new");
        new_plate_val
            .cut(&api::Part::cylinder(3., 10., None).expect("hole"))
            .expect("cut");
        let new_plate = Arc::new(new_plate_val);
        let single = |part: &Arc<api::Part>| api::AssemblyModel {
            parts: vec![part.clone()],
            layout: golf::transfer::AssemblyLayout {
                occurrence_id: golf::transfer::OccurrenceId::new(),
                name: "plate".to_owned(),
                assemblies: Vec::new(),
                roots: vec![PlacementRecord {
                    occurrence_id: golf::transfer::OccurrenceId::new(),
                    target: Definition::Part(0),
                    location: golf::transfer::geometry::Transform::default(),
                    name: Some("plate".to_owned()),
                    colour: None,
                    bodies: None,
                }],
            },
        };
        let snap_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let fp = write_saved_model_snapshot(
            dir.path(),
            snap_id,
            &single(&old_plate),
            &single(&new_plate),
        );

        // 1. Child loop on a single changed pair whose exact Booleans time out writes the mesh
        //    `changed` record AND `{"id": 1, "done": true}` before exiting.
        let start = Start {
            root: dir.path().to_owned(),
            exact_seconds: 0.,
            writer_version: "mesh-last-v1".to_owned(),
        };
        let job = Job {
            id: 1,
            snapshot: compare_dir(dir.path()).join(snap_id),
            fingerprint: fp.clone(),
            skip: Vec::new(),
        };
        let input = format!(
            "{}\n{}\n",
            serde_json::to_string(&start).expect("start"),
            serde_json::to_string(&job).expect("job"),
        );
        let mut out_bytes = Vec::new();
        let code = child_loop(io::Cursor::new(input.as_bytes()), &mut out_bytes);
        assert_eq!(code, ExitCode::SUCCESS);
        let out_lines: Vec<Value> = String::from_utf8(out_bytes)
            .expect("utf8")
            .lines()
            .map(|l| serde_json::from_str(l).expect("json"))
            .collect();
        let records: Vec<_> = out_lines.iter().filter_map(|l| l.get("record")).collect();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["change"], "changed");
        assert_eq!(records[0]["method"], "mesh");
        assert_eq!(out_lines.last(), Some(&json!({"id": 1, "done": true})));
        let cache_dir = pair_cache_dir(dir.path(), "mesh-last-v1");
        let cached_json = fs::read_dir(&cache_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
            .count();
        assert_eq!(
            cached_json, 0,
            "abandoned exact timeout does not cache the mesh fallback result"
        );

        // 2. Scheduler with a child that emits one changed pair and exits without `done`
        //    (abandoned last pair) records one `changed` record, one Done event, and no `failed`.
        let snap_sched = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        fake_snapshot(dir.path(), snap_sched);
        let script = r#"
read -r _start
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  fp=$(printf '%s' "$line" | sed -n 's/.*"fingerprint":"\([^"]*\)".*/\1/p')
  old_sha="1111111111111111111111111111111111111111111111111111111111111111"
  new_sha="2222222222222222222222222222222222222222222222222222222222222222"
  blob_sha="3333333333333333333333333333333333333333333333333333333333333333"
  printf '{"id":%s,"pairs":[{"key":{"old":"%s","new":"%s"},"uses":[[0,0]],"name":"plate"}]}\n' "$id" "$old_sha" "$new_sha"
  printf '{"id":%s,"start":{"old":"%s","new":"%s"}}\n' "$id" "$old_sha" "$new_sha"
  printf '{"id":%s,"key":{"old":"%s","new":"%s"},"record":{"fingerprint":"%s","change":"changed","old":"%s","new":"%s","uses":[[0,0]],"blob":"%s","files":[["%s",10]],"method":"mesh","added_mm3":0.0,"removed_mm3":5.0,"ignored":0,"name":"plate"}}\n' "$id" "$old_sha" "$new_sha" "$fp" "$old_sha" "$new_sha" "$blob_sha" "$blob_sha"
  exit 0
done
"#;
        let (diffs, events) = sh_diffs(dir.path(), script, short_limits(Duration::from_secs(10)));
        diffs.compare(
            1,
            Publication {
                target: "plate".to_owned(),
                fingerprint: fp,
                snapshot: Some(snap_sched.to_owned()),
                reason: None,
            },
        );
        diffs.finish_activity(1, Vec::new());
        let cut_off = diffs
            .await_activity(1, Duration::from_secs(10))
            .expect("await");
        assert_eq!(cut_off, 0);
        let recorded = events.lock().expect("events").clone();
        let changed: Vec<_> = recorded
            .iter()
            .filter(|e| matches!(e, DiffEvent::Record { data, .. } if data["change"] == "changed"))
            .collect();
        let failed: Vec<_> = recorded
            .iter()
            .filter(|e| matches!(e, DiffEvent::Record { data, .. } if data["change"] == "failed"))
            .collect();
        let dones: Vec<_> = recorded
            .iter()
            .filter(|e| matches!(e, DiffEvent::Done { cut: false, .. }))
            .collect();
        assert_eq!(changed.len(), 1, "one changed record: {recorded:?}");
        assert_eq!(
            failed.len(),
            0,
            "no target-level failed record: {recorded:?}"
        );
        assert_eq!(dones.len(), 1, "one done event: {recorded:?}");
    }

    #[cfg(unix)]
    #[test]
    fn superseded_compare_then_finish_writes_one_done_and_cancel_logs_before_waking_waiter() {
        let dir = tempfile::tempdir().expect("project");
        let project = Project::new(dir.path());
        let fp = sha("f");
        let snap_superseded = "00000000000000000000000000000040";
        let snap_slow = "00000000000000000000000000000041";
        let snap_queued = "00000000000000000000000000000042";
        fake_snapshot(dir.path(), snap_superseded);
        fake_snapshot(dir.path(), snap_slow);
        fake_snapshot(dir.path(), snap_queued);

        let started_flag = dir.path().join("slow-started");
        let release_flag = dir.path().join("slow-release");
        let script = format!(
            r#"
read -r _start
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *{snap_slow}*)
      touch "{started}"
      while [ ! -f "{release}" ]; do sleep 0.02; done
      printf '{{"id":%s,"pairs":[]}}\n' "$id"
      printf '{{"id":%s,"done":true}}\n' "$id"
      ;;
    *)
      printf '{{"id":%s,"pairs":[]}}\n' "$id"
      printf '{{"id":%s,"done":true}}\n' "$id"
      ;;
  esac
done
"#,
            started = started_flag.display(),
            release = release_flag.display(),
        );
        let mut limits = short_limits(Duration::from_secs(10));
        limits.concurrency = 1;
        limits.load = Duration::from_secs(10);
        let diffs = Arc::new(Diffs::with(
            project.clone(),
            vec!["sh".into(), "-c".into(), script.into()],
            limits,
        ));
        let live = super::super::Live::with_diffs(project.clone(), diffs);
        live.load_log().expect("load log");
        live.serve_commands();
        live.compare_parts();

        // Part 1: newer build starts building `plate` before older build's Compare, then older
        // Finish arrives with `plate` in publications. Raw log must contain ONE cut done event and
        // zero failed records.
        let b1 = live
            .agent_request(json!({"request": "begin", "tool": "build", "arguments": {}}))
            .expect("begin 1")["entry"]
            .as_u64()
            .expect("entry 1") as usize;
        let b2 = live
            .agent_request(json!({"request": "begin", "tool": "build", "arguments": {}}))
            .expect("begin 2")["entry"]
            .as_u64()
            .expect("entry 2") as usize;
        live.agent_request(json!({
            "request": "targets",
            "entry": b2,
            "targets": [{"target": "plate", "state": "building"}],
        }))
        .expect("targets b2");
        live.agent_request(json!({
            "request": "compare",
            "activity": b1,
            "target": "plate",
            "fingerprint": fp,
            "snapshot": snap_superseded,
        }))
        .expect("superseded compare");
        assert!(
            !compare_dir(dir.path()).join(snap_superseded).exists(),
            "superseded snapshot removed immediately"
        );
        live.agent_request(json!({
            "request": "finish",
            "entry": b1,
            "outcome": {"value": {"artifact": "plate", "fingerprint": fp}, "error": false, "images": []},
            "publications": [
                {"target": "plate", "fingerprint": fp, "snapshot": snap_superseded},
            ],
        }))
        .expect("finish b1");
        live.agent_request(json!({"request": "await_comparisons", "activity": b1}))
            .expect("await b1");

        let raw = super::super::headless::records_after(dir.path(), 0).expect("raw log");
        let b1_dones: Vec<_> = raw
            .records
            .iter()
            .filter(|r| {
                r["type"] == "part_diff_done"
                    && r["data"]["activity"] == b1
                    && r["data"]["target"] == "plate"
            })
            .collect();
        let b1_diffs: Vec<_> = raw
            .records
            .iter()
            .filter(|r| r["type"] == "part_diff" && r["data"]["activity"] == b1)
            .collect();
        assert_eq!(b1_dones.len(), 1, "exactly one done event: {b1_dones:?}");
        assert_eq!(b1_dones[0]["data"]["cut"], true);
        assert_eq!(
            b1_diffs.len(),
            0,
            "no bogus diff/failed record: {b1_diffs:?}"
        );

        // Part 2: queued job cancelled while AwaitComparisons waits must already be written to the
        // log the moment AwaitComparisons returns.
        let b3 = live
            .agent_request(json!({"request": "begin", "tool": "build", "arguments": {}}))
            .expect("begin 3")["entry"]
            .as_u64()
            .expect("entry 3") as usize;
        live.agent_request(json!({
            "request": "compare",
            "activity": b3,
            "target": "blocker",
            "fingerprint": fp,
            "snapshot": snap_slow,
        }))
        .expect("compare blocker");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !started_flag.exists() {
            assert!(Instant::now() < deadline, "blocker job never started");
            std::thread::sleep(Duration::from_millis(10));
        }
        // `queued_target` stays queued because concurrency=1 and `blocker` is running.
        live.agent_request(json!({
            "request": "compare",
            "activity": b3,
            "target": "queued_target",
            "fingerprint": fp,
            "snapshot": snap_queued,
        }))
        .expect("compare queued");
        live.agent_request(json!({
            "request": "finish",
            "entry": b3,
            "outcome": {"value": {"artifact": "queued_target", "fingerprint": fp}, "error": false, "images": []},
            "publications": [],
        }))
        .expect("finish b3");

        let live_wait = live.clone();
        let waiter = std::thread::spawn(move || {
            live_wait
                .agent_request(json!({"request": "await_comparisons", "activity": b3}))
                .expect("await b3");
            super::super::headless::records_after(&live_wait.project.root, 0).expect("log on wake")
        });

        // Cancel `queued_target` via a newer build, then release `blocker`.
        let b4 = live
            .agent_request(json!({"request": "begin", "tool": "build", "arguments": {}}))
            .expect("begin 4")["entry"]
            .as_u64()
            .expect("entry 4") as usize;
        live.agent_request(json!({
            "request": "targets",
            "entry": b4,
            "targets": [{"target": "queued_target", "state": "building"}],
        }))
        .expect("cancel queued via b4");
        fs::write(&release_flag, b"go").expect("release blocker");

        let log_on_wake = waiter.join().expect("waiter");
        let queued_dones: Vec<_> = log_on_wake
            .records
            .iter()
            .filter(|r| {
                r["type"] == "part_diff_done"
                    && r["data"]["activity"] == b3
                    && r["data"]["target"] == "queued_target"
            })
            .collect();
        assert_eq!(
            queued_dones.len(),
            1,
            "queued cancellation logged before waiter woke: {queued_dones:?}"
        );
        assert_eq!(queued_dones[0]["data"]["cut"], true);
    }

    #[test]
    fn snapshot_id_validation_rejects_traversal_and_non_uuid_at_every_entry() {
        let dir = tempfile::tempdir().expect("project");
        let project = Project::new(dir.path());
        let victim = dir.path().join(".golf/victim");
        fs::create_dir_all(&victim).expect("victim");

        for bad in [
            "../victim",
            "/tmp/evil",
            "a/b",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            "0123456789ABCDEF0123456789ABCDEF",
            "0123456789abcdef0123456789abcdeg",
            "",
        ] {
            assert!(!valid_snapshot_id(bad), "should reject {bad:?}");
            assert!(snapshot_path(dir.path(), bad).is_none());
            remove_snapshot(dir.path(), bad);
            assert!(
                parse_published_message(&json!({
                    "target": "plate",
                    "fingerprint": sha("f"),
                    "snapshot": bad,
                }))
                .is_none(),
                "parse_published_message should reject {bad:?}"
            );
            let pubs = publications_from_targets(&json!({
                "plate": {"fingerprint": sha("f"), "snapshot": bad}
            }));
            assert_eq!(pubs.len(), 1);
            assert!(pubs[0].snapshot.is_none());
            assert!(pubs[0].reason.is_some());
        }
        assert!(
            victim.is_dir(),
            "victim folder outside compare dir survived"
        );

        let live = super::super::Live::new(project);
        live.load_log().expect("load log");
        live.serve_commands();
        live.compare_parts();
        let entry = live
            .agent_request(json!({"request": "begin", "tool": "build", "arguments": {}}))
            .expect("begin")["entry"]
            .as_u64()
            .expect("entry") as usize;
        assert!(
            live.agent_request(json!({
                "request": "compare",
                "activity": entry,
                "target": "plate",
                "fingerprint": sha("f"),
                "snapshot": "../victim",
            }))
            .is_err()
        );
        live.agent_request(json!({
            "request": "finish",
            "entry": entry,
            "outcome": {"value": {}, "error": false, "images": []},
            "publications": [{"target": "plate", "fingerprint": sha("f"), "snapshot": "../victim"}],
        }))
        .expect("finish converts bad snapshot id to a per-target failure");
        live.agent_request(json!({
            "request": "await_comparisons",
            "activity": entry,
        }))
        .expect("await comparisons");
        let snap = live.page_snapshot();
        let diffs = snap["part_diffs"].as_array().expect("part_diffs");
        assert!(
            diffs.iter().any(|r| {
                r["target"] == "plate"
                    && r["change"] == "failed"
                    && r["reason"] == "invalid comparison snapshot id"
            }),
            "expected per-target failure: {diffs:?}"
        );
        assert!(victim.is_dir(), "victim survived bad snapshot id");
        live.stop_for_test();
    }

    #[cfg(unix)]
    #[test]
    fn scheduler_starts_second_worker_when_first_job_is_running() {
        let dir = tempfile::tempdir().expect("dir");
        let fp = sha("f");
        let snap1 = "00000000000000000000000000000050";
        let snap2 = "00000000000000000000000000000051";
        fake_snapshot(dir.path(), snap1);
        fake_snapshot(dir.path(), snap2);

        let first_started = dir.path().join("first-started");
        let first_release = dir.path().join("first-release");
        let script = format!(
            r#"
read -r _start
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *{snap1}*)
      touch "{started}"
      while [ ! -f "{release}" ]; do sleep 0.02; done
      printf '{{"id":%s,"pairs":[]}}\n' "$id"
      printf '{{"id":%s,"done":true}}\n' "$id"
      ;;
    *{snap2}*)
      printf '{{"id":%s,"pairs":[]}}\n' "$id"
      printf '{{"id":%s,"done":true}}\n' "$id"
      ;;
  esac
done
"#,
            started = first_started.display(),
            release = first_release.display(),
        );
        let mut limits = short_limits(Duration::from_secs(10));
        limits.concurrency = 2;
        limits.load = Duration::from_secs(10);
        let (diffs, events) = sh_diffs(dir.path(), &script, limits);

        // Publish first target and wait until Worker 1 has popped and started it.
        diffs.compare(
            1,
            Publication {
                target: "first".to_owned(),
                fingerprint: fp.clone(),
                snapshot: Some(snap1.to_owned()),
                reason: None,
            },
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while !first_started.exists() {
            assert!(Instant::now() < deadline, "first worker never started");
            std::thread::sleep(Duration::from_millis(10));
        }

        // Now publish second target: scheduler must spawn a second worker so `second` completes
        // while `first` is still blocked.
        diffs.compare(
            1,
            Publication {
                target: "second".to_owned(),
                fingerprint: fp,
                snapshot: Some(snap2.to_owned()),
                reason: None,
            },
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let second_done = events
                .lock()
                .expect("events")
                .iter()
                .any(|e| matches!(e, DiffEvent::Done { target, .. } if target == "second"));
            if second_done {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "second target did not finish while first was blocked"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        fs::write(&first_release, b"go").expect("release first");
        diffs.finish_activity(1, Vec::new());
        diffs
            .await_activity(1, Duration::from_secs(10))
            .expect("await");
    }

    #[cfg(unix)]
    #[test]
    fn waiting_pair_reads_cache_instead_of_timing_out_when_first_job_completes_after_limit() {
        let dir = tempfile::tempdir().expect("dir");
        let fp = sha("f");
        let old_sha = sha("a");
        let new_sha = sha("b");
        let blob_sha = sha("c");
        let snap = "00000000000000000000000000000060";
        fake_snapshot(dir.path(), snap);
        model_artifacts::write_page_file(dir.path(), &blob_sha, b"change-index").expect("blob");

        // Hold the pair lock from a helper thread to simulate Job 1 computing `(old_sha, new_sha)`.
        let writer_version = "wait-pair-v1";
        let lock_dir = pair_cache_dir(dir.path(), writer_version);
        fs::create_dir_all(&lock_dir).expect("lock dir");
        let lock_path = pair_lock_path(dir.path(), writer_version, &old_sha, &new_sha);
        let (locked_tx, locked_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let root_t1 = dir.path().to_owned();
        let (o1, n1, b1) = (old_sha.clone(), new_sha.clone(), blob_sha.clone());
        let job1 = std::thread::spawn(move || {
            let lock_file = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&lock_path)
                .expect("open lock");
            lock_file.lock().expect("acquire pair lock");
            locked_tx.send(()).expect("signal locked");
            release_rx.recv().expect("wait release");
            let entry = CachedPair {
                outcome: "changed".to_owned(),
                method: Some("exact".to_owned()),
                added_mm3: Some(12.5),
                removed_mm3: Some(0.0),
                ignored: 0,
                hidden: Some(json!({})),
                fallback: None,
                blob: Some(b1.clone()),
                files: Some(vec![(b1, 12)]),
            };
            write_pair_cache_atomic(&root_t1, writer_version, &o1, &n1, &entry)
                .expect("write pair cache");
            drop(lock_file);
        });
        locked_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("job 1 holds pair lock");

        // Job 2 announces the pair, records its child PID, and blocks (simulating waiting on lock)
        // until its short `part` limit kills the child.
        let pid_file = dir.path().join("child2.pid");
        let script = format!(
            r#"
read -r _start
read -r line
id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
printf '{{"id":%s,"pairs":[{{"key":{{"old":"{old_sha}","new":"{new_sha}"}},"uses":[[0,0]],"name":"part"}}]}}\n' "$id"
printf '{{"id":%s,"start":{{"old":"{old_sha}","new":"{new_sha}"}}}}\n' "$id"
printf '%s\n' "$$" > "{pid_file}"
exec sleep 30
"#,
            pid_file = pid_file.display(),
        );
        let mut limits = short_limits(Duration::from_secs(10));
        limits.part = Duration::from_millis(150);
        limits.load = Duration::from_secs(5);
        limits.writer_version = Some(writer_version.to_owned());
        let (diffs, events) = sh_diffs(dir.path(), &script, limits);
        diffs.compare(
            1,
            Publication {
                target: "stand".to_owned(),
                fingerprint: fp,
                snapshot: Some(snap.to_owned()),
                reason: None,
            },
        );
        diffs.finish_activity(1, Vec::new());

        // Wait until Job 2's child has started AND been killed by Job 2's `part` limit.
        let deadline = Instant::now() + Duration::from_secs(5);
        let pid_str = loop {
            if let Ok(text) = fs::read_to_string(&pid_file) {
                let trimmed = text.trim().to_owned();
                if !trimmed.is_empty() {
                    break trimmed;
                }
            }
            assert!(Instant::now() < deadline, "child 2 never wrote pid");
            std::thread::sleep(Duration::from_millis(10));
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while std::process::Command::new("kill")
            .args(["-0", &pid_str])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            assert!(
                Instant::now() < deadline,
                "child 2 was not killed at part limit"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        // Job 1 now finishes and writes the pair cache AFTER Job 2's part limit elapsed.
        release_tx.send(()).expect("release job 1");
        job1.join().expect("job 1");

        diffs
            .await_activity(1, Duration::from_secs(10))
            .expect("await job 2");
        let recorded = events.lock().expect("events").clone();
        let changed: Vec<_> = recorded
            .iter()
            .filter(|e| matches!(e, DiffEvent::Record { data, .. } if data["change"] == "changed"))
            .collect();
        let failed: Vec<_> = recorded
            .iter()
            .filter(|e| matches!(e, DiffEvent::Record { data, .. } if data["change"] == "failed"))
            .collect();
        let dones: Vec<_> = recorded
            .iter()
            .filter(|e| matches!(e, DiffEvent::Done { cut: false, .. }))
            .collect();
        assert_eq!(
            changed.len(),
            1,
            "expected cached changed record: {recorded:?}"
        );
        assert_eq!(failed.len(), 0, "expected no timeout failure: {recorded:?}");
        assert_eq!(dones.len(), 1, "expected one done event: {recorded:?}");
        if let DiffEvent::Record { data, .. } = changed[0] {
            assert_eq!(data["blob"], blob_sha);
            assert_eq!(data["uses"], json!([[0, 0]]));
        }
    }

    #[cfg(unix)]
    #[test]
    fn headless_runner_cleans_old_snapshots_in_project_and_reports_wait_timeout() {
        let proj = tempfile::tempdir().expect("project");
        let snap_old = "00000000000000000000000000000070";
        fake_snapshot(proj.path(), snap_old);
        let old_lock = compare_dir(proj.path()).join(snap_old).join("new/.lock");
        let two_hours_ago = std::time::SystemTime::now() - Duration::from_secs(7200);
        fs::File::options()
            .write(true)
            .open(&old_lock)
            .expect("open lock")
            .set_modified(two_hours_ago)
            .expect("backdate");

        // Constructing HeadlessRunner::new cleans snapshots inside `proj`, not `.`.
        let _runner = HeadlessRunner::new(Project::new(proj.path()), 1);
        assert!(
            !compare_dir(proj.path()).join(snap_old).exists(),
            "HeadlessRunner::new must clean stale snapshots in project root"
        );

        // When await_activity times out in HeadlessRunner::finish_with_wait, the timeout is
        // reported as a warning and non-zero cut_off (never cut_off == 0 with no warning).
        let snap_stuck = "00000000000000000000000000000071";
        fake_snapshot(proj.path(), snap_stuck);
        let script = "read -r _start\nsleep 30\n";
        let mut limits = short_limits(Duration::from_secs(30));
        limits.load = Duration::from_secs(30);
        let diffs = Diffs::with(
            Project::new(proj.path()),
            vec!["sh".into(), "-c".into(), script.into()],
            limits,
        );
        let mut runner = HeadlessRunner::with(2, diffs);
        runner.published(Publication {
            target: "stuck".to_owned(),
            fingerprint: sha("f"),
            snapshot: Some(snap_stuck.to_owned()),
            reason: None,
        });
        runner.finish_with_wait(Duration::from_millis(80));
        let results = runner.take_results();
        assert!(
            results
                .warning
                .as_deref()
                .is_some_and(|w| w.contains("timed out")),
            "expected timeout warning, got {:?}",
            results.warning
        );
        assert_eq!(results.cut_off, 1);
    }

    #[cfg(unix)]
    #[test]
    fn duplicate_publication_for_same_target_removes_dropped_snapshot() {
        let dir = tempfile::tempdir().expect("dir");
        let fp = sha("f");
        let snap1 = "00000000000000000000000000000080";
        let snap2 = "00000000000000000000000000000081";
        fake_snapshot(dir.path(), snap1);
        fake_snapshot(dir.path(), snap2);

        let release = dir.path().join("release-dup");
        let script = format!(
            r#"
read -r _start
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  while [ ! -f "{release}" ]; do sleep 0.02; done
  printf '{{"id":%s,"pairs":[]}}\n' "$id"
  printf '{{"id":%s,"done":true}}\n' "$id"
done
"#,
            release = release.display(),
        );
        let mut limits = short_limits(Duration::from_secs(10));
        limits.load = Duration::from_secs(10);
        let (diffs, _events) = sh_diffs(dir.path(), &script, limits);
        diffs.compare(
            1,
            Publication {
                target: "plate".to_owned(),
                fingerprint: fp.clone(),
                snapshot: Some(snap1.to_owned()),
                reason: None,
            },
        );
        diffs.compare(
            1,
            Publication {
                target: "plate".to_owned(),
                fingerprint: fp,
                snapshot: Some(snap2.to_owned()),
                reason: None,
            },
        );
        assert!(
            !compare_dir(dir.path()).join(snap2).exists(),
            "dropped duplicate publication snapshot removed immediately"
        );
        fs::write(&release, b"go").expect("release");
        diffs.finish_activity(1, Vec::new());
        diffs
            .await_activity(1, Duration::from_secs(10))
            .expect("await");
        assert!(!compare_dir(dir.path()).join(snap1).exists());
    }
}
