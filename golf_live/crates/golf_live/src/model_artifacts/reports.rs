/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Public report summaries and the overlays that still match their input models.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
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

#[derive(Serialize)]
pub(crate) struct InventoryEntry {
    name: String,
    status: String,
    path: PathBuf,
    configured: bool,
    removable: bool,
}

pub(crate) fn inventory(root: &Path) -> anyhow::Result<Vec<InventoryEntry>> {
    let root = root.canonicalize()?;
    let Some(config) = super::configuration(&root)? else {
        return Ok(Vec::new());
    };
    let base = super::canonical_output(
        &root,
        config
            .reports
            .as_deref()
            .unwrap_or(Path::new("build/reports")),
        0,
    )?;
    let registered_models = super::explicit_outputs(&root, "build")?;
    let models = config
        .models
        .values()
        .chain(registered_models.values())
        .map(|path| super::canonical_output(&root, path, 0))
        .collect::<io::Result<Vec<_>>>()?;
    let mut folders = BTreeMap::new();
    for (name, path) in &config.analyses {
        folders.insert(
            super::canonical_output(&root, path, 0)?,
            (name.clone(), true),
        );
    }
    for (name, path) in super::explicit_outputs(&root, "analyse")? {
        let path = super::canonical_output(&root, &path, 0)?;
        if !path.starts_with(&base) {
            folders.entry(path).or_insert((name, false));
        }
    }
    let mut pending = if base.is_dir() && base.starts_with(&root) && base != root {
        vec![base.clone()]
    } else {
        Vec::new()
    };
    while let Some(folder) = pending.pop() {
        if models.contains(&folder) {
            continue;
        }
        if folder.join("manifest.json").is_file() {
            let name = folder
                .strip_prefix(&base)?
                .to_string_lossy()
                .replace('\\', "/");
            folders.entry(folder).or_insert((name, false));
            continue;
        }
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() && !entry.file_name().to_string_lossy().starts_with('.')
            {
                pending.push(entry.path());
            }
        }
    }
    let mut reports = Vec::new();
    for (path, (name, configured)) in folders {
        if !path.join("manifest.json").is_file() {
            continue;
        }
        let manifest = fs::read(path.join("manifest.json"))
            .and_then(|bytes| Ok(serde_json::from_slice::<Manifest>(&bytes)?))
            .ok()
            .filter(|manifest| manifest.format == "golf-report" && manifest.schema == 1);
        let status = manifest
            .as_ref()
            .map_or("unreadable", |manifest| manifest.attempt.status.as_str())
            .to_owned();
        let removable = path.starts_with(&root)
            && path != root
            && path.join(".lock").is_file()
            && models
                .iter()
                .all(|model| !model.starts_with(&path) && !path.starts_with(model))
            && manifest.as_ref().is_some_and(|manifest| {
                manifest.attempt.status != "running" && removal_files(&path, manifest).is_ok()
            });
        reports.push(InventoryEntry {
            name,
            status,
            path,
            configured,
            removable,
        });
    }
    reports.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(reports)
}

pub(crate) fn remove(root: &Path, name: &str) -> anyhow::Result<Option<String>> {
    remove_with_cleanup(root, name, |path| fs::remove_file(path))
}

fn remove_with_cleanup(
    root: &Path,
    name: &str,
    cleanup: impl Fn(&Path) -> io::Result<()>,
) -> anyhow::Result<Option<String>> {
    let root = root.canonicalize()?;
    let config = super::configuration(&root)?.context("Not a Golf project")?;
    let base = config
        .reports
        .as_deref()
        .unwrap_or(Path::new("build/reports"));
    let registered = super::explicit_outputs(&root, "analyse")?;
    let path = config
        .analyses
        .get(name)
        .cloned()
        .or_else(|| registered.get(name).cloned())
        .or_else(|| {
            let relative = Path::new(name);
            (relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
                && !name.is_empty())
            .then(|| base.join(relative))
        })
        .context("Unknown report name")?;
    let folder = root.join(&path);
    anyhow::ensure!(
        folder.join("manifest.json").is_file(),
        "Unknown report name {name:?}"
    );
    let folder = folder.canonicalize()?;
    anyhow::ensure!(
        folder.starts_with(&root) && folder != root,
        "Report is outside the project"
    );
    let base = super::canonical_output(&root, base, 0)?;
    anyhow::ensure!(
        folder.starts_with(&base)
            || config.analyses.contains_key(name)
            || registered.contains_key(name),
        "Report is outside project report outputs"
    );
    let model_outputs = super::explicit_outputs(&root, "build")?;
    for model in config.models.values().chain(model_outputs.values()) {
        let model = super::canonical_output(&root, model, 0)?;
        anyhow::ensure!(
            !model.starts_with(&folder) && !folder.starts_with(&model),
            "Cannot remove report containing a model output: {}",
            model.display()
        );
    }
    let lock = fs::File::open(folder.join(".lock"))?;
    lock.lock()?;
    anyhow::ensure!(
        folder.canonicalize()? == folder,
        "Report path changed while locking"
    );
    let manifest: Manifest = serde_json::from_slice(&fs::read(folder.join("manifest.json"))?)?;
    anyhow::ensure!(
        manifest.format == "golf-report" && manifest.schema == 1,
        "Not a Golf report"
    );
    if manifest.attempt.status == "running" && manifest.attempt.lease {
        let lease = folder.join(format!(".attempt-{}", manifest.attempt.id));
        if lease.is_file() {
            let file = fs::File::open(lease)?;
            if file.try_lock().is_err() {
                anyhow::bail!(
                    "Report {name:?} is being published; try again after the analysis finishes"
                );
            }
        }
    }
    let (owned, directories) = removal_files(&folder, &manifest)?;
    // A plain path can match only this folder. Symlink paths may alias it, so
    // resolve those while the folder still exists; broken aliases are unrelated.
    let registrations = registered
        .iter()
        .filter(|(_, path)| {
            let candidate = root.join(path);
            candidate == folder
                || candidate.ancestors().any(|part| {
                    fs::symlink_metadata(part).is_ok_and(|metadata| metadata.is_symlink())
                })
        })
        .filter_map(|(name, path)| {
            root.join(path)
                .canonicalize()
                .ok()
                .filter(|candidate| candidate == &folder)
                .map(|_| name)
        })
        .collect::<Vec<_>>();
    anyhow::ensure!(
        folder.canonicalize()? == folder,
        "Report path changed before removal"
    );
    for path in owned {
        if folder.join(&path).exists() {
            fs::remove_file(folder.join(path))?;
        }
    }
    for path in directories {
        fs::remove_dir(folder.join(path))?;
    }
    drop(lock);
    fs::remove_dir(&folder)?;
    let mut warnings = Vec::new();
    for registered_name in registrations {
        let record = root
            .join(".golf/outputs/analyse")
            .join(format!("{}.json", sha256_hex(registered_name.as_bytes())));
        if record.is_file()
            && let Err(error) = cleanup(&record)
        {
            warnings.push(format!(
                "Could not remove registration for {registered_name}: {error}"
            ));
        }
    }
    Ok((!warnings.is_empty()).then(|| {
        format!(
            "{}; remove the stale registration in .golf/outputs/analyse before reusing this name",
            warnings.join("; ")
        )
    }))
}

fn removal_files(
    folder: &Path,
    manifest: &Manifest,
) -> anyhow::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut owned = vec![PathBuf::from("manifest.json"), PathBuf::from(".lock")];
    if folder.join("report.json").exists() {
        owned.push(PathBuf::from("report.json"));
    }
    if !manifest.attempt.id.is_empty() {
        anyhow::ensure!(
            manifest.attempt.id.len() == 32
                && manifest.attempt.id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid report attempt ID"
        );
        let lease = PathBuf::from(format!(".attempt-{}", manifest.attempt.id));
        if folder.join(&lease).exists() {
            owned.push(lease);
        }
    }
    let mut directories = Vec::new();
    if let Some(published) = &manifest.published {
        anyhow::ensure!(
            published.id.len() == 32 && published.id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid report generation ID"
        );
        let generation = PathBuf::from("generations").join(&published.id);
        owned.push(generation.join("report.json"));
        for overlay in published.overlays.values() {
            anyhow::ensure!(
                overlay
                    .file
                    .strip_prefix("overlay-")
                    .and_then(|s| s.strip_suffix(".golf-transfer"))
                    .is_some_and(
                        |index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit())
                    ),
                "Invalid report overlay filename"
            );
            owned.push(generation.join(&overlay.file));
        }
        directories.extend([generation, PathBuf::from("generations")]);
    }
    // Validate the entire tree before removing anything. A report with other project files is
    // not a disposable directory, even if its manifest is valid.
    let mut remaining = vec![PathBuf::new()];
    while let Some(relative) = remaining.pop() {
        for entry in fs::read_dir(folder.join(&relative))? {
            let entry = entry?;
            let path = relative.join(entry.file_name());
            let kind = entry.file_type()?;
            anyhow::ensure!(
                (kind.is_file() && owned.contains(&path))
                    || (kind.is_dir() && directories.contains(&path)),
                "Report contains unrelated file: {}",
                path.display()
            );
            if kind.is_dir() {
                remaining.push(path);
            }
        }
    }
    Ok((owned, directories))
}

#[cfg(test)]
mod removal_tests {
    use super::*;

    #[test]
    fn inventory_lists_publications_without_catalog_or_removal_locks() {
        let project = tempfile::tempdir().expect("project directory");
        let root = project.path();
        assert!(inventory(root).expect("no project inventory").is_empty());
        fs::write(root.join("pyproject.toml"), "[tool.golf]\nschema=2\ndefault='arm'\n[tool.golf.models.arm]\nentry='arm:build'\n[tool.golf.analyses.named]\nentry='check:analyse'\n[tool.golf.analyses.unpublished]\nentry='check:analyse'\n").expect("configuration");
        assert!(inventory(root).expect("no reports inventory").is_empty());
        let mut locks = Vec::new();
        for (path, status) in [
            ("build/reports/named", "complete"),
            ("build/reports/probe/check", "failed"),
            ("custom/report", "complete"),
            ("build/reports/stale", "complete"),
        ] {
            let folder = root.join(path);
            fs::create_dir_all(&folder).expect("report folder");
            let lock = fs::File::create(folder.join(".lock")).expect("report lock");
            lock.lock().expect("hold exclusive lock while listing");
            locks.push(lock);
            fs::write(folder.join("manifest.json"), serde_json::json!({
                "format": "golf-report", "schema": 1,
                "attempt": {"status": status, "provenance": {
                    "inputs": {"arm": "old"}, "input_paths": {"arm": "build/arm"}, "command": "analyse",
                }}, "published": null,
            }).to_string()).expect("manifest");
        }
        let registry = root.join(".golf/outputs/analyse");
        fs::create_dir_all(&registry).expect("registry");
        fs::write(registry.join("report.json"), "\"custom/report\"").expect("registration");
        let corrupt = root.join("build/reports/corrupt");
        fs::create_dir_all(&corrupt).expect("corrupt folder");
        fs::write(corrupt.join("manifest.json"), "not json").expect("corrupt manifest");
        let listed = serde_json::to_value(inventory(root).expect("inventory under held locks"))
            .expect("JSON inventory");
        assert_eq!(
            listed,
            serde_json::json!([
                {"name": "corrupt", "status": "unreadable", "path": corrupt, "configured": false, "removable": false},
                {"name": "custom/report", "status": "complete", "path": root.join("custom/report"), "configured": false, "removable": true},
                {"name": "named", "status": "complete", "path": root.join("build/reports/named"), "configured": true, "removable": true},
                {"name": "probe/check", "status": "failed", "path": root.join("build/reports/probe/check"), "configured": false, "removable": true},
                {"name": "stale", "status": "complete", "path": root.join("build/reports/stale"), "configured": false, "removable": true},
            ])
        );
    }

    #[test]
    fn removes_named_and_discovered_reports_without_changing_the_declaration() {
        let project = tempfile::tempdir().expect("project directory");
        let root = project.path();
        let config = "[tool.golf]\nschema=2\ndefault='arm'\n[tool.golf.models.arm]\nentry='arm:build'\n[tool.golf.analyses.check]\nentry='check:analyse'\n";
        fs::write(root.join("pyproject.toml"), config).expect("project configuration");
        for path in ["build/reports/check", "build/reports/probe/inspect"] {
            let folder = root.join(path);
            fs::create_dir_all(&folder).expect("report folder");
            fs::write(folder.join(".lock"), "").expect("report lock");
            fs::write(
                folder.join("manifest.json"),
                r#"{"format":"golf-report","schema":1,"attempt":{"status":"failed"},"published":null}"#,
            )
            .expect("report manifest");
        }
        assert!(remove(root, "unknown").is_err());
        remove(root, "check").expect("remove configured report");
        remove(root, "probe/inspect").expect("remove one-off report");
        assert!(!root.join("build/reports/check").exists());
        assert!(!root.join("build/reports/probe/inspect").exists());
        assert_eq!(
            fs::read_to_string(root.join("pyproject.toml")).expect("configuration kept"),
            config
        );
        let catalog = super::super::Catalog::read(root)
            .expect("read catalog")
            .expect("project catalog");
        let value = serde_json::to_value(catalog).expect("serialize catalog");
        assert_eq!(value["reports"], serde_json::json!({}));
    }

    #[test]
    fn refuses_nested_model_and_unrelated_files() {
        let project = tempfile::tempdir().expect("project directory");
        let root = project.path();
        fs::write(root.join("pyproject.toml"), "[tool.golf]\nschema=1\ndefault='arm'\n[tool.golf.models]\narm='build/reports/check/nested/model'\n")
            .expect("project configuration");
        let folder = root.join("build/reports/check");
        fs::create_dir_all(folder.join("nested/model")).expect("model folder");
        fs::write(folder.join(".lock"), "").expect("report lock");
        fs::write(
            folder.join("manifest.json"),
            r#"{"format":"golf-report","schema":1,"attempt":{"status":"failed"},"published":null}"#,
        )
        .expect("report manifest");
        fs::write(folder.join("nested/model/manifest.json"), "model").expect("model manifest");
        assert!(
            remove(root, "check")
                .expect_err("nested model is protected")
                .to_string()
                .contains("model output")
        );
        assert!(folder.join("nested/model/manifest.json").exists());
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\nschema=1\ndefault='arm'\n[tool.golf.models]\narm='build/arm'\n",
        )
        .expect("update project configuration");
        fs::write(folder.join("notes.txt"), "keep").expect("unrelated content");
        assert!(
            remove(root, "check")
                .expect_err("unrelated file is protected")
                .to_string()
                .contains("unrelated file")
        );
        assert!(folder.join("notes.txt").exists());
        assert!(folder.join("manifest.json").exists());
    }

    #[test]
    fn a_configured_report_outside_report_outputs_never_removes_other_contents() {
        let project = tempfile::tempdir().expect("project directory");
        let root = project.path();
        fs::write(root.join("pyproject.toml"), "[tool.golf]\nschema=1\ndefault='arm'\n[tool.golf.models]\narm='build/arm'\n[tool.golf.analyses]\ncheck='custom/check'\n")
            .expect("project configuration");
        let folder = root.join("custom/check");
        fs::create_dir_all(&folder).expect("report folder");
        fs::write(folder.join(".lock"), "").expect("report lock");
        fs::write(
            folder.join("manifest.json"),
            r#"{"format":"golf-report","schema":1,"attempt":{"status":"failed"},"published":null}"#,
        )
        .expect("report manifest");
        fs::write(folder.join("keep.txt"), "keep").expect("unrelated content");
        assert!(
            remove(root, "check")
                .expect_err("other contents are protected")
                .to_string()
                .contains("unrelated file")
        );
        assert!(folder.join("keep.txt").exists());
        fs::remove_file(folder.join("keep.txt")).expect("remove unrelated content");
        remove(root, "check").expect("remove only the report");
        assert!(!folder.exists());
        assert!(root.join("custom").exists());
    }

    #[test]
    fn registered_nested_model_is_not_removed_with_its_parent_report() {
        let project = tempfile::tempdir().expect("project directory");
        let root = project.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\nschema=1\ndefault='arm'\n[tool.golf.models]\narm='build/arm'\n",
        )
        .expect("project configuration");
        let folder = root.join("build/reports/probe");
        fs::create_dir_all(folder.join("child/model")).expect("nested model folder");
        fs::write(folder.join("child/model/manifest.json"), "model").expect("model manifest");
        fs::write(folder.join(".lock"), "").expect("report lock");
        fs::write(
            folder.join("manifest.json"),
            r#"{"format":"golf-report","schema":1,"attempt":{"status":"failed"},"published":null}"#,
        )
        .expect("report manifest");
        let records = root.join(".golf/outputs/build");
        fs::create_dir_all(&records).expect("output registry");
        fs::write(
            records.join("model.json"),
            r#""build/reports/probe/child/model""#,
        )
        .expect("model registration");
        assert!(
            remove(root, "probe")
                .expect_err("nested registered model is protected")
                .to_string()
                .contains("model output")
        );
        assert!(folder.join("child/model/manifest.json").exists());
    }

    #[test]
    fn removes_only_manifest_owned_published_files() {
        let project = tempfile::tempdir().expect("project directory");
        let root = project.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\nschema=1\ndefault='arm'\n[tool.golf.models]\narm='build/arm'\n",
        )
        .expect("project configuration");
        let folder = root.join("build/reports/probe");
        let id = "0123456789abcdef0123456789abcdef";
        let generation = folder.join("generations").join(id);
        fs::create_dir_all(&generation).expect("generation folder");
        fs::write(folder.join(".lock"), "").expect("report lock");
        fs::write(folder.join("report.json"), "{}").expect("public summary");
        fs::write(generation.join("report.json"), "{}").expect("saved summary");
        fs::write(generation.join("overlay-0.golf-transfer"), "overlay").expect("saved overlay");
        fs::write(folder.join("manifest.json"), format!(r#"{{"format":"golf-report","schema":1,"attempt":{{"status":"complete"}},"published":{{"id":"{id}","provenance":{{"inputs":{{}},"input_paths":{{}},"command":""}},"overlays":{{"delta":{{"file":"overlay-0.golf-transfer","model":"arm","fingerprint":"hash"}}}}}}}}"#))
            .expect("report manifest");
        remove(root, "probe").expect("owned published files are removed");
        assert!(!folder.exists());
    }

    #[test]
    fn active_publication_is_not_removed() {
        let project = tempfile::tempdir().expect("project directory");
        let root = project.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\nschema=2\ndefault='arm'\n[tool.golf.models.arm]\nentry='arm:build'\n",
        )
        .expect("project configuration");
        let folder = root.join("build/reports/probe");
        fs::create_dir_all(&folder).expect("report folder");
        fs::write(folder.join(".lock"), "").expect("report lock");
        fs::write(folder.join("manifest.json"), r#"{"format":"golf-report","schema":1,"attempt":{"status":"running","lease":true,"id":"0123456789abcdef0123456789abcdef"},"published":null}"#)
            .expect("report manifest");
        let lease = fs::File::create(folder.join(".attempt-0123456789abcdef0123456789abcdef"))
            .expect("active lease");
        lease.lock().expect("publication holds its lease");
        assert!(
            remove(root, "probe")
                .expect_err("must not remove a running analysis")
                .to_string()
                .contains("being published")
        );
        assert!(folder.join("manifest.json").is_file());
        lease
            .unlock()
            .expect("release publication lease before child processes can retain it");
        drop(lease);
        remove(root, "probe").expect("remove after publisher stops");
    }

    #[cfg(unix)]
    #[test]
    fn unrelated_broken_registration_does_not_block_removal() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\nschema=2\ndefault='arm'\n[tool.golf.models.arm]\nentry='arm:build'\n",
        )
        .expect("config");
        let folder = root.join("build/reports/retire");
        fs::create_dir_all(&folder).expect("report");
        fs::write(folder.join(".lock"), "").expect("lock");
        fs::write(
            folder.join("manifest.json"),
            r#"{"format":"golf-report","schema":1,"attempt":{"status":"failed"},"published":null}"#,
        )
        .expect("manifest");
        let registry = root.join(".golf/outputs/analyse");
        fs::create_dir_all(&registry).expect("registry");
        fs::write(registry.join("broken.json"), r#""build/loop""#).expect("broken registration");
        std::os::unix::fs::symlink("loop", root.join("build/loop")).expect("symlink loop");
        remove(root, "retire").expect("unrelated registration must not block removal");
        assert!(!folder.exists());
        assert!(registry.join("broken.json").exists());
    }

    #[test]
    fn failed_registration_cleanup_still_reports_success() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\nschema=2\ndefault='arm'\n[tool.golf.models.arm]\nentry='arm:build'\n",
        )
        .expect("config");
        let folder = root.join("build/reports/retire");
        fs::create_dir_all(&folder).expect("report");
        fs::write(folder.join(".lock"), "").expect("lock");
        fs::write(
            folder.join("manifest.json"),
            r#"{"format":"golf-report","schema":1,"attempt":{"status":"failed"},"published":null}"#,
        )
        .expect("manifest");
        let registry = root.join(".golf/outputs/analyse");
        fs::create_dir_all(&registry).expect("registry");
        fs::write(
            registry.join(format!("{}.json", sha256_hex(b"build/reports/retire"))),
            r#""build/reports/retire""#,
        )
        .expect("registration");
        let warning =
            remove_with_cleanup(root, "retire", |_| Err(io::Error::other("cleanup blocked")))
                .expect("report removal succeeded despite cleanup failure")
                .expect("cleanup warning");
        assert!(warning.contains("cleanup blocked"));
        assert!(!folder.exists());
        assert!(
            registry
                .join(format!("{}.json", sha256_hex(b"build/reports/retire")))
                .exists()
        );
    }

    #[test]
    fn removes_registered_report_and_refuses_a_path_outside_report_outputs() {
        let project = tempfile::tempdir().expect("project directory");
        let root = project.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\nschema=2\ndefault='arm'\n[tool.golf.models.arm]\nentry='arm:build'\n",
        )
        .expect("project configuration");
        let folder = root.join("build/custom-report");
        fs::create_dir_all(&folder).expect("report folder");
        fs::write(folder.join(".lock"), "").expect("report lock");
        fs::write(
            folder.join("manifest.json"),
            r#"{"format":"golf-report","schema":1,"attempt":{"status":"failed"},"published":null}"#,
        )
        .expect("report manifest");
        assert!(remove(root, "build/custom-report").is_err());
        let records = root.join(".golf/outputs/analyse");
        fs::create_dir_all(&records).expect("output registry");
        let record = records.join(format!("{}.json", sha256_hex(b"build/custom-report")));
        fs::write(&record, r#""build/custom-report""#).expect("output registration");
        remove(root, "build/custom-report").expect("remove registered report");
        assert!(!folder.exists());
        assert!(!record.exists());
    }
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

const MATRIX_ELEMENTS: usize = 16;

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
    if comparison["schema"] == 1 {
        return Err(io::Error::other(
            "Assembly comparison made by an older golf; run golf analyse again",
        ));
    }
    if comparison["schema"] != 2 {
        return Err(io::Error::other("Unsupported assembly comparison schema"));
    }
    let placements = comparison["placements"]
        .as_array()
        .ok_or_else(|| io::Error::other("Invalid assembly comparison placements"))?;
    let ids: BTreeSet<_> = placements
        .iter()
        .filter_map(|placement| placement.get("id").and_then(Value::as_str))
        .collect();
    for placement in placements {
        let aligned_by = placement
            .get("aligned_by")
            .ok_or_else(|| io::Error::other("Invalid assembly comparison aligned_by"))?;
        if !aligned_by.is_null() && !aligned_by.as_str().is_some_and(|id| ids.contains(id)) {
            return Err(io::Error::other(
                "Invalid assembly comparison aligned_by: expected null or a placement id",
            ));
        }
        let transform = placement
            .get("after_to_before")
            .ok_or_else(|| io::Error::other("Invalid assembly comparison after_to_before"))?;
        if !transform.is_null()
            && !transform.as_array().is_some_and(|values| {
                values.len() == MATRIX_ELEMENTS
                    && values
                        .iter()
                        .all(|value| value.as_f64().is_some_and(f64::is_finite))
            })
        {
            return Err(io::Error::other(
                "Invalid assembly comparison after_to_before: expected null or 16 finite numbers",
            ));
        }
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
            "schema": 2,
            "placements": [
                {"id": "p0", "aligned_by": null,
                 "after_to_before": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 2, 3, 4, 1]},
                {"id": "p1", "relationship": "added", "aligned_by": "p0",
                 "after_to_before": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 2, 3, 4, 1]}
            ],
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
        for aligned_by in [json!("missing"), json!(false), json!(3)] {
            let mut bad = summary.clone();
            bad["assembly_comparison"]["placements"][1]["aligned_by"] = aligned_by;
            let error = check_comparison(Some(&bad), &provenance, &sources, root)
                .expect_err("invalid alignment id must not be read");
            assert!(error.to_string().contains("aligned_by"));
        }
        let mut bad = summary.clone();
        bad["assembly_comparison"]["placements"][1]
            .as_object_mut()
            .expect("placement is an object")
            .remove("aligned_by");
        let error = check_comparison(Some(&bad), &provenance, &sources, root)
            .expect_err("missing alignment id must not be read");
        assert!(error.to_string().contains("aligned_by"));
        sources.insert("new".into(), sources["old"].clone());
        assert!(check_comparison(Some(&summary), &provenance, &sources, root).is_err());
        Ok(())
    }

    #[test]
    fn old_assembly_comparison_requires_a_new_analysis() {
        let summary = json!({"assembly_comparison": {"schema": 1}});
        let error = check_comparison(
            Some(&summary),
            &Inputs {
                inputs: BTreeMap::new(),
                input_paths: BTreeMap::new(),
                command: String::new(),
            },
            &BTreeMap::new(),
            Path::new("."),
        )
        .expect_err("schema 1 must not be read");
        assert!(
            error
                .to_string()
                .contains("made by an older golf; run golf analyse again")
        );
    }

    #[test]
    fn invalid_placement_transform_is_refused() {
        let provenance = Inputs {
            inputs: BTreeMap::new(),
            input_paths: BTreeMap::new(),
            command: String::new(),
        };
        let mut summary = json!({"assembly_comparison": {"schema": 2, "placements": [
            {"id": "p0", "aligned_by": null, "after_to_before": null}
        ]}});
        for transform in [
            json!([0, 1]),
            json!(vec![false; 16]),
            json!(vec![f64::NAN; 16]),
        ] {
            summary["assembly_comparison"]["placements"][0]["after_to_before"] = transform;
            let error = check_comparison(
                Some(&summary),
                &provenance,
                &BTreeMap::new(),
                Path::new("."),
            )
            .expect_err("invalid matrix must not be read");
            assert!(error.to_string().contains("after_to_before"));
        }
        summary["assembly_comparison"]["placements"][0]
            .as_object_mut()
            .expect("placement is an object")
            .remove("after_to_before");
        let error = check_comparison(
            Some(&summary),
            &provenance,
            &BTreeMap::new(),
            Path::new("."),
        )
        .expect_err("a missing matrix must not be read");
        assert!(error.to_string().contains("after_to_before"));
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
