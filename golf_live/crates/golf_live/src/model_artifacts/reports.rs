/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Public report summaries and the overlays that still match their input models.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::live::confined;
use crate::live::site_push::sha256_hex;

#[derive(Deserialize)]
struct Manifest {
    format: String,
    schema: u32,
    attempt: Attempt,
    published: Option<Generation>,
}

#[derive(Deserialize)]
struct Attempt {
    #[serde(default)]
    id: String,
    #[serde(default)]
    lease: bool,
    #[serde(default)]
    provenance: Option<Inputs>,
    status: String,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Generation {
    id: String,
    provenance: Inputs,
    overlays: BTreeMap<String, OverlayRecord>,
}

#[derive(Deserialize)]
struct Inputs {
    inputs: BTreeMap<String, String>,
    input_paths: BTreeMap<String, PathBuf>,
    command: String,
}

#[derive(Deserialize)]
struct OverlayRecord {
    file: String,
    model: String,
    fingerprint: String,
}

#[derive(Serialize)]
pub(super) struct Report {
    // Overlay files belong to a report generation the next publication can reclaim.
    #[serde(skip)]
    _lock: Option<super::ReadLock>,
    status: String,
    error: Option<String>,
    summary: Option<Value>,
    command: Option<String>,
    stale_inputs: Vec<String>,
    pub(super) inputs: BTreeMap<String, String>,
    pub(super) overlays: BTreeMap<String, Overlay>,
}

#[derive(Serialize)]
pub(super) struct Overlay {
    model: String,
    fingerprint: String,
    pub(super) geometry: String,
    #[serde(skip)]
    pub(super) file: PathBuf,
}

pub(super) fn discover(
    root: &Path,
    reports: &Path,
    named: &BTreeMap<PathBuf, String>,
    fingerprints: &mut BTreeMap<PathBuf, Option<String>>,
    sources: &BTreeMap<String, PathBuf>,
) -> io::Result<BTreeMap<String, Report>> {
    let base = match root.join(reports).canonicalize() {
        Ok(base) if base.starts_with(root) && base != root => base,
        Ok(_) => {
            return Err(io::Error::other(
                "reports must have a dedicated project folder",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error),
    };
    let mut results = BTreeMap::new();
    let mut folders = vec![base.clone()];
    while let Some(folder) = folders.pop() {
        if fingerprints.contains_key(&folder) {
            continue;
        }
        if folder.join("manifest.json").is_file() {
            let key = if let Some(name) = named.get(&folder) {
                name.clone()
            } else {
                folder
                    .strip_prefix(&base)
                    .map_err(io::Error::other)?
                    .iter()
                    .map(|part| part.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            };
            let report = catalog_entry(&folder, root, &key, fingerprints, sources);
            results.insert(key, report);
            continue;
        }
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() && !entry.file_name().to_string_lossy().starts_with('.')
            {
                folders.push(entry.path());
            }
        }
    }
    Ok(results)
}

pub(super) fn catalog_entry(
    folder: &Path,
    root: &Path,
    key: &str,
    fingerprints: &mut BTreeMap<PathBuf, Option<String>>,
    sources: &BTreeMap<String, PathBuf>,
) -> Report {
    read(folder, root, key, fingerprints, sources).unwrap_or_else(|error| {
        eprintln!("Golf could not load report {key}: {error}");
        Report {
            _lock: None,
            status: "failed".into(),
            error: Some("Could not load the saved report".into()),
            summary: None,
            command: None,
            stale_inputs: Vec::new(),
            inputs: BTreeMap::new(),
            overlays: BTreeMap::new(),
        }
    })
}

/// Repair the public JSON after an interrupted writer before exposing its committed generation.
fn report_lock(folder: &Path) -> io::Result<super::ReadLock> {
    let lock = super::ReadLock::open(folder)?;
    let journal = folder.join(".summary-pending");
    if !journal.try_exists()? {
        return Ok(lock);
    }
    drop(lock);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(confined(folder, ".lock")?)?;
    file.lock()?;
    if journal.try_exists()? {
        let manifest: Manifest =
            serde_json::from_slice(&fs::read(confined(folder, "manifest.json")?)?)?;
        if manifest.format != "golf-report" || manifest.schema != 1 {
            return Err(io::Error::other("Unsupported analysis report"));
        }
        let destination = folder.join("report.json");
        if let Some(published) = manifest.published {
            if published.id.len() != 32 || !published.id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(io::Error::other("Invalid report generation"));
            }
            let source = confined(folder, &format!("generations/{}/report.json", published.id))?;
            let mut staged = tempfile::NamedTempFile::new_in(folder)?;
            io::copy(&mut fs::File::open(source)?, staged.as_file_mut())?;
            if let Ok(metadata) = fs::metadata(&destination) {
                staged.as_file().set_permissions(metadata.permissions())?;
            }
            staged.as_file().sync_all()?;
            staged.persist(destination)?;
        } else if destination.try_exists()? {
            fs::remove_file(destination)?;
        }
        fs::remove_file(journal)?;
    }
    drop(file);
    super::ReadLock::open(folder)
}

// An assembly overlay may show either input in either context. Both sources must
// still identify the same catalog entries, even when their geometry is identical.
fn check_comparison(
    summary: Option<&Value>,
    provenance: &Inputs,
    sources: &BTreeMap<String, PathBuf>,
    root: &Path,
) -> io::Result<bool> {
    let Some(comparison) = summary.and_then(|value| value.get("assembly_comparison")) else {
        return Ok(false);
    };
    if comparison["schema"] != 1 {
        return Err(io::Error::other("Unsupported assembly comparison"));
    }
    for side in ["before", "after"] {
        let source = &comparison[side];
        let invalid = || io::Error::other(format!("Invalid assembly comparison {side} source"));
        let input = source["input"].as_str().ok_or_else(invalid)?;
        let artifact = source["artifact"].as_str().ok_or_else(invalid)?;
        let digest = source["fingerprint"].as_str().ok_or_else(invalid)?;
        let expected = provenance.input_paths.get(input).ok_or_else(invalid)?;
        if provenance.inputs.get(input).map(String::as_str) != Some(digest)
            || root.join(expected).canonicalize().ok().as_ref()
                != Some(sources.get(artifact).ok_or_else(invalid)?)
        {
            return Err(invalid());
        }
    }
    Ok(true)
}

fn validate_revision_sources(
    summary: Option<&mut Value>,
    provenance: &Inputs,
    sources: &BTreeMap<String, PathBuf>,
    root: &Path,
) -> io::Result<()> {
    // The worker records the name from its input path; fingerprint equality is not identity.
    let Some(stops) = summary
        .and_then(|summary| summary.get_mut("revision_slider"))
        .and_then(|slider| slider.get_mut("stops"))
        .and_then(Value::as_array_mut)
    else {
        return Ok(());
    };
    for stop in stops {
        let Some(input) = stop.get("input").and_then(Value::as_str) else {
            return Err(io::Error::other("Invalid revision stop input"));
        };
        let source = stop
            .get("source")
            .and_then(|value| value.get("artifact"))
            .and_then(Value::as_str);
        let expected = provenance
            .input_paths
            .get(input)
            .and_then(|path| root.join(path).canonicalize().ok());
        if let Some(artifact) = source
            && sources
                .get(artifact)
                .is_some_and(|actual| Some(actual) != expected.as_ref())
        {
            return Err(io::Error::other(
                "Revision source does not match input path",
            ));
        }
        if source.is_some_and(|artifact| !sources.contains_key(artifact)) {
            stop["source"] = Value::Null;
        }
    }
    Ok(())
}

fn read(
    folder: &Path,
    root: &Path,
    key: &str,
    fingerprints: &mut BTreeMap<PathBuf, Option<String>>,
    sources: &BTreeMap<String, PathBuf>,
) -> io::Result<Report> {
    let lock = report_lock(folder)?;
    let manifest: Manifest =
        serde_json::from_slice(&fs::read(confined(folder, "manifest.json")?)?)?;
    if manifest.format != "golf-report" || manifest.schema != 1 {
        return Err(io::Error::other("Unsupported analysis report"));
    }
    let mut result = Report {
        _lock: Some(lock),
        status: manifest.attempt.status,
        error: manifest.attempt.error,
        summary: None,
        command: manifest.attempt.provenance.map(|attempt| attempt.command),
        stale_inputs: Vec::new(),
        inputs: BTreeMap::new(),
        overlays: BTreeMap::new(),
    };
    if result.status == "running" && manifest.attempt.lease {
        let id = &manifest.attempt.id;
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(io::Error::other("Invalid analysis attempt ID"));
        }
        let active = match fs::File::open(folder.join(format!(".attempt-{id}"))) {
            Ok(file) => match file.try_lock_shared() {
                Ok(()) => false,
                Err(fs::TryLockError::WouldBlock) => true,
                Err(fs::TryLockError::Error(error)) => return Err(error),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        if !active {
            result.status = "failed".to_owned();
            result.error = Some("Analysis process stopped before publishing".to_owned());
        }
    }
    let Some(published) = manifest.published else {
        return Ok(result);
    };
    if published.id.len() != 32 || !published.id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::Error::other("Invalid report generation"));
    }
    let generation = confined(folder, &format!("generations/{}", published.id))?;
    result.summary = Some(serde_json::from_slice(&fs::read(confined(
        &generation,
        "report.json",
    )?)?)?);
    let provenance = published.provenance;
    result.inputs = provenance.inputs.clone();
    let comparison = check_comparison(result.summary.as_ref(), &provenance, sources, root)?;
    validate_revision_sources(result.summary.as_mut(), &provenance, sources, root)?;
    result.command.get_or_insert(provenance.command);
    for (role, digest) in &provenance.inputs {
        let input = provenance
            .input_paths
            .get(role)
            .and_then(|path| root.join(path).canonicalize().ok())
            .filter(|path| path.starts_with(root));
        let matches = input.is_some_and(|path| {
            fingerprints
                .entry(path)
                .or_insert_with_key(|path| {
                    // An explicit analysis can read a saved model absent from the catalog.
                    let _lock = super::ReadLock::open(path).ok()?;
                    let manifest = super::manifest(path).ok()?;
                    if manifest
                        .build_record
                        .as_ref()
                        .is_none_or(|record| record.retained)
                    {
                        let _payload = super::ModelPayload::open(path, &manifest).ok()?;
                    }
                    Some(manifest.fingerprint)
                })
                .as_ref()
                == Some(digest)
        });
        if !matches {
            result.stale_inputs.push(role.clone());
        }
    }
    if comparison && (result.status != "complete" || !result.stale_inputs.is_empty()) {
        return Ok(result);
    }
    if result.status != "failed" {
        for (name, overlay) in published.overlays {
            if result.stale_inputs.contains(&overlay.model)
                || provenance.inputs.get(&overlay.model) != Some(&overlay.fingerprint)
            {
                continue;
            }
            if !overlay
                .file
                .strip_prefix("overlay-")
                .and_then(|s| s.strip_suffix(".golf-transfer"))
                .is_some_and(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()))
            {
                return Err(io::Error::other("Invalid report overlay filename"));
            }
            let file = confined(&generation, &overlay.file)?;
            let geometry = format!(
                "/golf/overlays/{}/{}/{}",
                sha256_hex(key.as_bytes()),
                published.id,
                overlay.file
            );
            result.overlays.insert(
                name,
                Overlay {
                    model: overlay.model,
                    fingerprint: overlay.fingerprint,
                    geometry,
                    file,
                },
            );
        }
    }
    Ok(result)
}

#[cfg(test)]
mod revision_tests {
    #[test]
    fn a_comparison_binds_both_inputs_even_with_identical_fingerprints() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut sources = BTreeMap::new();
        for name in ["old", "new"] {
            let path = root.join(name);
            fs::create_dir(&path)?;
            sources.insert(name.to_owned(), path.canonicalize()?);
        }
        let provenance = Inputs {
            inputs: BTreeMap::from([("a".into(), "hash".into()), ("b".into(), "hash".into())]),
            input_paths: BTreeMap::from([("a".into(), "old".into()), ("b".into(), "new".into())]),
            command: String::new(),
        };
        let summary = json!({"assembly_comparison": {
            "schema": 1,
            "before": {"input":"a", "artifact":"old", "fingerprint":"hash"},
            "after": {"input":"b", "artifact":"new", "fingerprint":"hash"}
        }});
        assert!(check_comparison(
            Some(&summary),
            &provenance,
            &sources,
            root
        )?);
        for side in ["before", "after"] {
            for field in ["artifact", "fingerprint", "input"] {
                let mut bad = summary.clone();
                bad["assembly_comparison"][side][field] = json!("missing");
                assert!(check_comparison(Some(&bad), &provenance, &sources, root).is_err());
            }
        }
        sources.insert("new".into(), sources["old"].clone());
        assert!(check_comparison(Some(&summary), &provenance, &sources, root).is_err());
        Ok(())
    }

    use serde_json::json;

    use super::*;

    #[test]
    fn sources_use_recorded_paths_not_equal_fingerprints() {
        let temp = tempfile::tempdir().expect("create revision source test directory");
        let root = temp.path();
        fs::create_dir(root.join("first")).expect("create first source");
        fs::create_dir(root.join("second")).expect("create second source");
        let provenance = Inputs {
            inputs: BTreeMap::from([("before".into(), "same-fingerprint".into())]),
            input_paths: BTreeMap::from([("before".into(), PathBuf::from("first"))]),
            command: String::new(),
        };
        let sources = BTreeMap::from([
            ("correct".into(), root.join("first")),
            ("wrong".into(), root.join("second")),
        ]);
        let mut summary = json!({"revision_slider": {"stops": [
            {"input": "before", "source": {"artifact": "wrong", "occurrence": "/2"}}
        ]}});
        assert!(
            validate_revision_sources(Some(&mut summary), &provenance, &sources, root).is_err()
        );
        summary["revision_slider"]["stops"][0]["source"]["artifact"] = json!("correct");
        validate_revision_sources(Some(&mut summary), &provenance, &sources, root)
            .expect("validate matching source");
        assert_eq!(
            summary["revision_slider"]["stops"][0]["source"]["occurrence"],
            "/2"
        );
        validate_revision_sources(Some(&mut summary), &provenance, &BTreeMap::new(), root)
            .expect("discard missing source");
        assert!(summary["revision_slider"]["stops"][0]["source"].is_null());
    }
}
