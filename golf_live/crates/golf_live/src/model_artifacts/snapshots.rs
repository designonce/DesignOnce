/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;

use super::MODEL_SCHEMA;
use super::ReadLock;
use super::configuration;
use super::decode_manifest;
use super::manifest_value;
use super::portable_name;
use crate::live::http::random_hex;
use crate::page::valid_sha;

pub(crate) fn snapshot(
    root: &Path,
    target: &str,
    name: Option<&str>,
    snapshot_name: Option<&str>,
    replace: bool,
) -> anyhow::Result<Value> {
    let root = root.canonicalize()?;
    let config = configuration(&root)?
        .filter(|config| config.named)
        .context("Snapshots require a schema-2 Golf project")?;
    if target == "list" && snapshot_name.is_none() {
        anyhow::ensure!(
            name.is_none() && !replace,
            "Use golf snapshot list without options"
        );
        let build = directory(&root, "build", false)?;
        let snapshots = directory(&build, "snapshots", false)?;
        let mut names = Vec::new();
        if snapshots.is_dir() {
            for entry in fs::read_dir(&snapshots)? {
                let entry = entry?;
                let name = entry.file_name();
                if entry.file_type()?.is_dir()
                    && let Some(name) = name.to_str().filter(|name| portable_name(name))
                    && entry.path().join("manifest.json").is_file()
                {
                    let folder = directory(&snapshots, name, false)?;
                    let _lock = ReadLock::open(&folder)?;
                    if own_manifest(&folder)?
                        .is_some_and(|value| ensure_snapshot_owner(&folder, &value).is_ok())
                    {
                        names.push(name.to_owned());
                    }
                }
            }
        }
        names.sort();
        return Ok(json!({"snapshots": names}));
    }

    let removal = target == "remove" && snapshot_name.is_none();
    let name = if removal {
        anyhow::ensure!(!replace, "Do not use --replace with golf snapshot remove");
        name.context("Specify a snapshot name to remove")?
    } else {
        anyhow::ensure!(name.is_none(), "Use golf snapshot <target> --as <name>");
        snapshot_name.context("Specify --as <name> to capture a snapshot")?
    };
    anyhow::ensure!(
        portable_name(name),
        "Choose a portable snapshot name: {name}"
    );
    if removal {
        let build = directory(&root, "build", false)?;
        let snapshots = directory(&build, "snapshots", false)?;
        let folder = directory(&snapshots, name, false)?;
        anyhow::ensure!(folder.is_dir(), "No snapshot {name}");
        let _writer = lock(&folder, ".lock")?;
        let state = own_manifest(&folder)?.with_context(|| format!("No snapshot {name}"))?;
        ensure_snapshot_owner(&folder, &state)?;
        let payloads = directory(&folder, "payloads", false)?;
        let commit_directory = directory(&root, ".golf", true)?;
        {
            let _commit = lock(&commit_directory, "project-commit")?;
            fs::remove_file(folder.join("manifest.json"))?;
        }
        reclaim(&payloads, None)?;
        return Ok(json!({"removed": name}));
    }

    let path = config
        .models
        .get(target)
        .filter(|_| !target.starts_with("snapshot:"))
        .with_context(|| format!("Unknown model {target}"))?;
    let source = root.join(path);
    let _reader =
        ReadLock::open(&source).with_context(|| format!("Build {target} before capturing it"))?;
    let mut state =
        own_manifest(&source)?.with_context(|| format!("Build {target} before capturing it"))?;
    let manifest = decode_manifest(&source, state.clone(), false)?;
    anyhow::ensure!(
        manifest
            .build_record
            .as_ref()
            .is_none_or(|record| record.retained),
        "Build {target} to retain its pickle before capturing it"
    );
    let filename = format!("{}.pickle", manifest.fingerprint);
    let source_payloads = directory(&source, "payloads", false)?;
    let source_file = source_payloads.join(&filename);
    anyhow::ensure!(
        has_digest(&source_file, &manifest.fingerprint)?,
        "Corrupt pickle at {}",
        source.display()
    );

    let build = directory(&root, "build", true)?;
    let snapshots = directory(&build, "snapshots", true)?;
    let folder = directory(&snapshots, name, true)?;
    let _writer = lock(&folder, ".lock")?;
    if let Some(previous) = own_manifest(&folder)? {
        ensure_snapshot_owner(&folder, &previous)?;
        anyhow::ensure!(replace, "Snapshot {name} already exists. Use --replace");
    }
    let payloads = directory(&folder, "payloads", true)?;
    check_destination(&folder, &payloads)?;

    let destination = payloads.join(&filename);
    if !has_digest(&destination, &manifest.fingerprint)? {
        let staged = payloads.join(format!(".golf-write-{}", random_hex(16)));
        let publish = || -> io::Result<()> {
            if fs::hard_link(&source_file, &staged).is_err() {
                let mut output = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&staged)?;
                io::copy(&mut fs::File::open(&source_file)?, &mut output)?;
                output.sync_all()?;
            }
            fs::rename(&staged, destination)
        };
        let result = publish();
        if result.is_err() {
            let _ = fs::remove_file(staged);
        }
        result?;
    }
    state["kind"] = json!("snapshot");
    state["source_target"] = json!(target);
    if !state["build_record"].is_object() {
        state["build_record"] = json!({});
    }
    state["build_record"]["generation"] = json!(random_hex(16));
    state["build_record"]["requested"] = json!(true);
    state["build_record"]["retained"] = json!(true);
    state["build_record"]["retention"] = json!("snapshot");
    let mut staged = tempfile::Builder::new()
        .prefix(".snapshot-manifest-")
        .rand_bytes(16)
        .tempfile_in(&folder)?;
    serde_json::to_writer_pretty(staged.as_file_mut(), &state)?;
    staged.as_file().sync_all()?;
    let commit_directory = directory(&root, ".golf", true)?;
    {
        let _commit = lock(&commit_directory, "project-commit")?;
        staged.persist(folder.join("manifest.json"))?;
    }
    reclaim(&payloads, Some(&filename))?;
    Ok(
        json!({"snapshot": format!("snapshot:{name}"), "fingerprint": manifest.fingerprint, "model": folder}),
    )
}

fn directory(parent: &Path, name: &str, create: bool) -> anyhow::Result<PathBuf> {
    let path = parent.join(name);
    if create {
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    match fs::symlink_metadata(&path) {
        Ok(metadata) => anyhow::ensure!(
            metadata.is_dir() && path.canonicalize()?.parent() == Some(parent),
            "Not an unlinked directory: {}",
            path.display()
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound && !create => {}
        Err(error) => return Err(error.into()),
    }
    Ok(path)
}

fn lock(folder: &Path, name: &str) -> anyhow::Result<fs::File> {
    let path = folder.join(name);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => anyhow::ensure!(
            metadata.is_file(),
            "Not a plain lock file: {}",
            path.display()
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

fn own_manifest(folder: &Path) -> anyhow::Result<Option<Value>> {
    let path = folder.join("manifest.json");
    match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            anyhow::ensure!(
                metadata.is_file(),
                "Not a plain manifest: {}",
                path.display()
            );
            Ok(Some(manifest_value(folder)?))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn has_digest(path: &Path, expected: &str) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {
            let mut hash = sha2::Sha256::new();
            io::copy(&mut fs::File::open(path)?, &mut hash)?;
            Ok(format!("{:x}", hash.finalize()) == expected)
        }
        Ok(_) => Err(io::Error::other(format!(
            "Not a plain model payload: {}",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn ensure_snapshot_owner(folder: &Path, state: &Value) -> anyhow::Result<()> {
    let schema = state["schema"].as_u64();
    let payloads = state["payloads"].as_object();
    let owned = payloads.is_some_and(|payloads| {
        let has_digest = |key| {
            payloads
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(valid_sha)
        };
        match schema {
            Some(1) => payloads.len() == 2 && has_digest("python") && has_digest("geometry"),
            Some(2 | MODEL_SCHEMA) => payloads.len() == 1 && has_digest("python"),
            _ => false,
        }
    });
    anyhow::ensure!(
        state["kind"] == "snapshot" && owned,
        "Refusing to change a foreign snapshot manifest at {}",
        folder.display()
    );
    Ok(())
}

fn payload_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(digest, extension)| {
        matches!(extension, "pickle" | "golf-transfer") && valid_sha(digest)
    })
}

fn check_destination(folder: &Path, payloads: &Path) -> anyhow::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        match name.to_str() {
            Some("manifest.json" | ".lock" | "payloads") => {}
            Some(name)
                if entry.file_type()?.is_file()
                    && name
                        .strip_prefix(".snapshot-manifest-")
                        .is_some_and(|suffix| {
                            suffix.len() == 16
                                && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
                        }) =>
            {
                fs::remove_file(entry.path())?;
            }
            _ => anyhow::bail!(
                "Snapshot directory contains unrelated files: {}",
                entry.path().display()
            ),
        }
    }
    for entry in fs::read_dir(payloads)? {
        let entry = entry?;
        let name = entry.file_name();
        match name.to_str() {
            Some(name) if entry.file_type()?.is_file() && payload_name(name) => {}
            Some(name)
                if entry.file_type()?.is_file()
                    && name.strip_prefix(".golf-write-").is_some_and(|suffix| {
                        suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
                    }) =>
            {
                fs::remove_file(entry.path())?;
            }
            _ => anyhow::bail!(
                "Snapshot payload directory contains unrelated files: {}",
                entry.path().display()
            ),
        }
    }
    Ok(())
}

fn reclaim(folder: &Path, keep: Option<&str>) -> io::Result<()> {
    if !folder.is_dir() {
        return Ok(());
    }
    fs::read_dir(folder)?.try_for_each(|entry| {
        let entry = entry?;
        if let Some(name) = entry.file_name().to_str()
            && Some(name) != keep
            && payload_name(name)
            && entry.file_type()?.is_file()
        {
            // Windows can still have the old payload open in a native reader.
            match fs::remove_file(entry.path()) {
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {}
                result => result?,
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::model_artifacts::fixture;

    fn configure(root: &Path) {
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\nschema=2\ndefault='stand'\n[tool.golf.models.stand]\nentry='stand:build'",
        )
        .expect("named configuration");
    }

    #[test]
    fn old_snapshot_ownership_allows_explicit_removal_and_replacement() {
        let root = tempfile::tempdir().expect("project");
        let root = root.path();
        configure(root);
        let working = root.join("build/stand");
        let current = fixture::save(&working, &fixture::box_group("stand"), b"new state");
        let old = "a".repeat(64);
        let geometry = "b".repeat(64);
        for schema in [1, 2] {
            for (name, replace) in [("retired", false), ("accepted", true)] {
                let folder = root.join("build/snapshots").join(name);
                let payloads = folder.join("payloads");
                fs::create_dir_all(&payloads).expect("old snapshot directory");
                fs::write(folder.join(".lock"), "").expect("snapshot reader lock");
                let python_path = payloads.join(format!("{old}.pickle"));
                let geometry_path = payloads.join(format!("{geometry}.golf-transfer"));
                fs::write(&python_path, "old format").expect("old Python payload");
                let mut state = json!({
                    "schema": schema, "kind": "snapshot", "fingerprint": old,
                    "payloads": {"python": old},
                });
                if schema == 1 {
                    state["payloads"]["geometry"] = json!(geometry);
                    fs::write(&geometry_path, "old geometry").expect("old geometry payload");
                }
                let manifest = folder.join("manifest.json");
                fs::write(&manifest, state.to_string()).expect("old snapshot manifest");
                if replace {
                    let value = snapshot(root, "stand", None, Some(name), true)
                        .expect("replace snapshot without reading its old format");
                    assert_eq!(value["fingerprint"], current);
                    assert_eq!(
                        manifest_value(&folder).expect("current manifest")["schema"],
                        MODEL_SCHEMA,
                    );
                    assert!(!python_path.exists());
                    assert!(!geometry_path.exists());
                    snapshot(root, "remove", Some(name), None, false)
                        .expect("remove replacement before the next historical format");
                } else {
                    assert_eq!(
                        snapshot(root, "remove", Some(name), None, false)
                            .expect("remove snapshot without reading its old format"),
                        json!({"removed": name}),
                    );
                    assert!(!manifest.exists());
                }
                assert!(!python_path.exists());
                assert!(!geometry_path.exists());
            }
        }
    }

    #[test]
    fn a_snapshot_marker_does_not_grant_ownership_of_a_foreign_manifest() {
        let root = tempfile::tempdir().expect("project");
        let root = root.path();
        configure(root);
        fixture::save(
            &root.join("build/stand"),
            &fixture::box_group("stand"),
            b"current model",
        );
        let foreign = root.join("build/snapshots/accepted");
        fs::create_dir_all(&foreign).expect("foreign directory");
        let path = foreign.join("manifest.json");
        let original = br#"{"kind":"snapshot","schema":2,"payloads":{"python":"foreign"}}"#;
        fs::write(&path, original).expect("foreign document");
        for (target, name, as_name, replace) in [
            ("remove", Some("accepted"), None, false),
            ("stand", None, Some("accepted"), true),
        ] {
            let error = snapshot(root, target, name, as_name, replace)
                .expect_err("leave an unrecognized manifest intact");
            assert!(
                error.to_string().contains("foreign snapshot manifest"),
                "{error:#}"
            );
            assert_eq!(fs::read(&path).expect("foreign bytes remain"), original);
        }
    }

    #[test]
    fn capture_checks_source_before_creating_snapshot_directories() {
        let root = tempfile::tempdir().expect("project");
        let root = root.path();
        configure(root);
        let output = root.join("build/snapshots");
        let capture = |target| snapshot(root, target, None, Some("accepted"), false);
        let no_model = capture("unknown").expect_err("unknown build target");
        assert!(no_model.to_string().contains("Unknown model"));
        let unbuilt = capture("stand").expect_err("unbuilt target");
        assert!(unbuilt.to_string().contains("Build stand"));
        assert!(!output.exists());

        let working = root.join("build/stand");
        let id = fixture::save(&working, &fixture::box_group("stand"), b"geometry");
        let path = working.join(format!("payloads/{id}.pickle"));
        fs::write(path, "corrupt data").expect("damage saved payload");
        let corrupt = capture("stand").expect_err("corrupt payload");
        assert!(corrupt.to_string().contains("Corrupt pickle"));
        assert!(!output.exists());
    }
}
