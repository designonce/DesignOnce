/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Only the project's own catalog supplies paths. Pixels never select a file to open.
use std::path::Path;

use anyhow::Context;

use super::ModelPayload;
use super::ReadLock;
use super::SavedModel;
use super::decode_manifest;
use super::explicit_outputs;
use super::manifest_value;
use super::model_folders;
use crate::pick_png::model_hash;

/// Only embed a name the CLI can look up again without accepting a path from an image.
pub(crate) fn registered_name(root: &Path, folder: &Path) -> anyhow::Result<Option<String>> {
    let root = root.canonicalize()?;
    let folder = folder.canonicalize()?;
    if !folder.starts_with(&root) {
        return Ok(None);
    }
    for (name, path) in model_folders(&root)?
        .into_iter()
        .chain(explicit_outputs(&root, "build")?)
    {
        if root
            .join(path)
            .canonicalize()
            .is_ok_and(|path| path == folder)
        {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

/// Returns the logical name of the exact model used, including the snapshot prefix if historical.
pub(crate) fn find(
    root: &Path,
    hash: &str,
    fingerprint: &str,
) -> anyhow::Result<(String, SavedModel)> {
    let root = root.canonicalize()?;
    let targets = model_folders(&root)?;
    let registered = explicit_outputs(&root, "build")?;
    let entries = targets
        .into_iter()
        .filter(|(name, _)| name.starts_with("snapshot:") || model_hash(name) == hash)
        .map(|(name, path)| (name, path, false))
        .chain(
            registered
                .into_iter()
                .filter(|(name, _)| model_hash(name) == hash)
                .map(|(name, path)| (name, path, true)),
        );
    let mut best: Option<(u8, String, SavedModel)> = None;
    let mut failure = None;
    for (name, path, registered) in entries {
        let snapshot = name.starts_with("snapshot:");
        let direct = model_hash(&name) == hash;
        let folder = root.join(path);
        if !folder.is_dir() {
            continue;
        }
        let mut matched = false;
        let candidate = (|| -> anyhow::Result<Option<_>> {
            let folder = folder.canonicalize()?;
            anyhow::ensure!(folder.starts_with(&root), "Model outside the project");
            let _lock = ReadLock::open(&folder)?;
            let value = manifest_value(&folder)?;
            if value["fingerprint"] != fingerprint || (snapshot && value["kind"] != "snapshot") {
                return Ok(None);
            }
            matched = true;
            let same_target = value["source_target"]
                .as_str()
                .is_some_and(|s| model_hash(s) == hash);
            let rank = if registered {
                3
            } else if direct {
                0
            } else if same_target {
                1
            } else {
                2
            };
            let manifest = decode_manifest(&folder, value, true)?;
            let payload = ModelPayload::open(&folder, &manifest)?;
            Ok(Some((rank, name, folder, payload)))
        })();
        match candidate {
            Ok(Some((rank, name, folder, payload)))
                if best.as_ref().is_none_or(|(prior, _, _)| rank < *prior) =>
            {
                // An open file pins the candidate but only decoding verifies its digest and
                // saved records. Do that after releasing the lock, before skipping snapshots.
                match payload.read_group(fingerprint) {
                    Ok(group) => {
                        let saved = SavedModel {
                            group,
                            folder,
                            fingerprint: fingerprint.to_owned(),
                        };
                        if rank == 0 {
                            return Ok((name, saved));
                        }
                        best = Some((rank, name, saved));
                    }
                    Err(error) => {
                        failure.get_or_insert(error);
                    }
                }
            }
            Err(error) if matched || direct => {
                failure.get_or_insert(error);
            }
            _ => {}
        }
    }
    let Some((_, name, saved)) = best else {
        if let Some(error) = failure {
            return Err(error).context("Cannot read the saved geometry for this PNG. Restore the matching build or run golf build and golf render again.");
        }
        anyhow::bail!("The saved model for this PNG changed or is missing. Run golf render again.");
    };
    Ok((name, saved))
}
