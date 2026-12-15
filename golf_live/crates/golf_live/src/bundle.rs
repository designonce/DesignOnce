/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;
use std::fs;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use base64::Engine;
use golf::transfer::File;
use golf_live_protocol::BundleWasm;
use serde::Serialize;
#[cfg(test)]
use sha2::Digest;

use crate::live::runtime_file_names;
use crate::model_artifacts::SavedModel;
use crate::model_artifacts::write_public_transfer;
use crate::project::Project;

const MIB: usize = 1024 * 1024;
const WARN_MODEL_TEXT: usize = 12 * MIB;
const MAX_MODEL_TEXT: usize = 16 * MIB;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct InvalidBundle(pub String);

#[derive(Debug, Serialize)]
pub struct BundleReport {
    pub folder: PathBuf,
    pub bundle: String,
    pub files: Vec<String>,
    pub model_fingerprint: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SizeCheck {
    Fine,
    Warn,
    Refuse,
}

pub fn check_size(len: usize) -> SizeCheck {
    if len > MAX_MODEL_TEXT {
        SizeCheck::Refuse
    } else if len > WARN_MODEL_TEXT {
        SizeCheck::Warn
    } else {
        SizeCheck::Fine
    }
}

pub fn write_bundle(
    project: &Project,
    request: golf_live_protocol::Bundle,
    bundled: bool,
) -> Result<BundleReport> {
    let out = Path::new(&request.out);
    if !out.is_absolute() {
        validate_relative_out(project, out)?;
    }
    let out = project.root.join(out);
    ensure_new_folder(&out)?;
    let runtime = if bundled {
        crate::runtime::Runtime::Bundled
    } else {
        crate::runtime::Runtime::installed()?
    };
    let assets = runtime.assets()?;
    let saved = SavedModel::read(&project.root, request.model.as_deref().map(Path::new))
        .context("read saved model for bundle")?;
    let mut report = write_bundle_with_assets(&saved, request.wasm, &out, &assets, &runtime)?;
    report.folder = PathBuf::from(project.relative(&report.folder));
    Ok(report)
}

fn write_bundle_with_assets(
    saved: &SavedModel,
    wasm: BundleWasm,
    out: &Path,
    assets: &Path,
    runtime: &crate::runtime::Runtime,
) -> Result<BundleReport> {
    ensure_new_folder(out)?;
    let mut bytes = Vec::new();
    let sha256 = write_public_transfer(&saved.group, &mut bytes, (MAX_MODEL_TEXT / 4 * 3) as u64)
        .map_err(|error| match error.kind() {
        std::io::ErrorKind::FileTooLarge => {
            anyhow::Error::from(InvalidBundle("model text exceeds 16 MiB".into()))
        }
        _ => anyhow::Error::from(error).context("export geometry for bundle"),
    })?;
    let mut warnings = Vec::new();
    match check_size(bytes.len().div_ceil(3) * 4) {
        SizeCheck::Fine => {}
        SizeCheck::Warn => warnings.push("model text exceeds 12 MiB".into()),
        SizeCheck::Refuse => anyhow::bail!(InvalidBundle("model text exceeds 16 MiB".into())),
    }
    let file = File::from_bytes(&bytes).context("read bundle transfer")?;
    let File::Model { model } = file else {
        anyhow::bail!("saved transfer is not a model");
    };
    let read = model.read_assembly().context("read saved assembly")?;
    let parts = drawable_parts(&read.assembly)?;
    warnings.extend(model.warnings.iter().map(ToString::to_string));
    let parent = out
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temporary = tempfile::Builder::new()
        .prefix(".golf-bundle-")
        .tempdir_in(parent)
        .with_context(|| format!("create temporary bundle beside {}", out.display()))?;
    fs::create_dir(temporary.path().join("models"))?;
    let path = format!("models/{sha256}.golf-transfer.b64.txt");
    fs::write(
        temporary.path().join(&path),
        base64::engine::general_purpose::STANDARD.encode(bytes),
    )?;
    let descriptor = serde_json::json!({
        "schema": 2, "transfer_version": golf::transfer::VERSION, "wasm": wasm, "runtime": runtime,
        "model": {"fingerprint": saved.fingerprint, "path": path, "sha256": sha256, "parts": parts}
    });
    fs::write(
        temporary.path().join("bundle.json"),
        serde_json::to_vec_pretty(&descriptor)?,
    )?;
    let mut files = vec![path, "bundle.json".to_owned()];
    runtime_file_names()
        .filter(|name| runtime.includes(name))
        .filter(|name| match *name {
            "golf_js_bg.wasm" => wasm != BundleWasm::Base64,
            "golf_js_wasm.js" => wasm != BundleWasm::Binary,
            _ => true,
        })
        .try_for_each(|name| -> Result<()> {
            runtime
                .read(assets, name)
                .and_then(|bytes| fs::write(temporary.path().join(name), bytes))
                .with_context(|| {
                    format!(
                        "missing or unreadable Cinema JS runtime file {}",
                        assets.join(name).display()
                    )
                })?;
            files.push(name.to_owned());
            Ok(())
        })?;
    files.sort();
    ensure_new_folder(out)?;
    rename_folder(temporary.path(), out)
        .with_context(|| format!("publish bundle to {}", out.display()))?;
    Ok(BundleReport {
        folder: out.to_owned(),
        bundle: "bundle.json".to_owned(),
        files,
        model_fingerprint: saved.fingerprint.clone(),
        warnings,
    })
}

fn rename_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            from,
            rustix::fs::CWD,
            to,
            rustix::fs::RenameFlags::NOREPLACE,
        )?;
        Ok(())
    }
    // Windows refuses to replace an existing directory.
    #[cfg(not(unix))]
    fs::rename(from, to)
}

pub(crate) fn validate_relative_out(project: &Project, out: &Path) -> Result<()> {
    if !out
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    {
        anyhow::bail!(InvalidBundle(
            "relative output must stay inside the project folder".into()
        ));
    }
    let root = project.root.canonicalize().context("find project folder")?;
    let destination = project.root.join(out);
    let mut parent = destination.parent().unwrap_or(&project.root);
    loop {
        match parent.canonicalize() {
            Ok(resolved) => {
                if !resolved.starts_with(&root) {
                    anyhow::bail!(InvalidBundle(
                        "relative output must stay inside the project folder".into()
                    ));
                }
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                parent = parent.parent().context("find existing output ancestor")?;
            }
            Err(error) => return Err(error).context("resolve output parent"),
        }
    }
}

fn ensure_new_folder(out: &Path) -> Result<()> {
    match out.symlink_metadata() {
        Ok(_) => anyhow::bail!(InvalidBundle(format!(
            "output {} already exists",
            out.display()
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("check output {}", out.display())),
    }
}

fn drawable_parts(assembly: &golf::part::Assembly) -> anyhow::Result<Vec<String>> {
    let mut labels = Vec::new();
    for instance in assembly.body_instances() {
        labels.push(assembly.placed_body(instance.key)?.name.as_str());
    }
    let mut names = BTreeSet::new();
    Ok(labels
        .into_iter()
        .enumerate()
        .map(|(index, label)| {
            let wanted = if label.is_empty() {
                format!("part-{}", index + 1)
            } else {
                label.into()
            };
            let mut name = wanted.clone();
            let mut suffix = 1;
            while !names.insert(name.clone()) {
                suffix += 1;
                name = format!("{wanted}_{suffix}");
            }
            name
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use golf::modelling_api::AssemblyModel;
    use golf::modelling_api::Part;
    use serde_json::Value;
    use serde_json::json;

    use super::*;
    use crate::model_artifacts::fixture;
    struct Fixture {
        dir: tempfile::TempDir,
        project: Project,
        assets: PathBuf,
        model: AssemblyModel,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("create writer fixture");
            let project = Project::new(dir.path().join("project"));
            let assets = dir.path().join("assets");
            fs::create_dir(&assets).expect("create fixture runtime");
            runtime_file_names().for_each(|name| {
                fs::write(assets.join(name), name).expect("write fixture runtime file");
            });
            let model = fixture::box_group("fixture");
            fs::create_dir(&project.root).unwrap();
            Self {
                dir,
                project,
                assets,
                model,
            }
        }

        fn out(&self) -> PathBuf {
            self.dir.path().join("bundle")
        }

        fn write(&self, wasm: BundleWasm) -> Result<BundleReport> {
            let saved = SavedModel::read(&self.project.root, Some(Path::new("built")))?;
            write_bundle_with_assets(
                &saved,
                wasm,
                &self.out(),
                &self.assets,
                &crate::runtime::Runtime::Bundled,
            )
        }

        fn save(&self, model: &AssemblyModel) -> String {
            fixture::save(&self.project.root.join("built"), model, b"private")
        }
    }

    #[test]
    fn bundle_reads_saved_geometry_and_selects_wasm() {
        for wasm in [BundleWasm::Both, BundleWasm::Binary, BundleWasm::Base64] {
            let fixture = Fixture::new();
            fixture.save(&fixture.model);
            let report = fixture.write(wasm).unwrap();
            let descriptor: Value =
                serde_json::from_slice(&fs::read(fixture.out().join("bundle.json")).unwrap())
                    .unwrap();
            assert_eq!(descriptor["transfer_version"], golf::transfer::VERSION);
            assert_eq!(descriptor["model"]["fingerprint"], report.model_fingerprint);
            assert_eq!(descriptor["model"]["parts"], json!(["box"]));
            let geometry = fixture
                .out()
                .join(descriptor["model"]["path"].as_str().unwrap());
            assert_eq!(
                base64::engine::general_purpose::STANDARD
                    .decode(fs::read(geometry).unwrap())
                    .unwrap(),
                fixture::expected_transfer(&fixture.model)
            );
            assert_eq!(
                fixture.out().join("golf_js_bg.wasm").exists(),
                wasm != BundleWasm::Base64
            );
            assert_eq!(
                fixture.out().join("golf_js_wasm.js").exists(),
                wasm != BundleWasm::Binary
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn relative_bundle_out_refuses_escaping_parent_symlink() {
        use std::os::unix::fs::symlink;

        let fixture = Fixture::new();
        let outside = tempfile::tempdir().expect("create outside publication directory");
        symlink(outside.path(), fixture.project.root.join("published"))
            .expect("link publication parent");
        let out = Path::new("published/new/bundle");
        let error = validate_relative_out(&fixture.project, out)
            .expect_err("relative output must not escape through an existing ancestor");
        assert!(
            format!("{error:#}").contains("inside the project"),
            "{error:#}"
        );
        assert!(!outside.path().join("new").exists());
    }

    #[test]
    fn npm_bundle_keeps_model_integrity_and_small_runtime_modules() {
        let fixture = Fixture::new();
        fixture.save(&fixture.model);
        let saved =
            SavedModel::read(&fixture.project.root, Some(Path::new("built"))).expect("saved model");
        let runtime =
            crate::runtime::Runtime::select(Some("full"), "1.2.3").expect("release identity");
        crate::runtime::NPM_FILES
            .into_iter()
            .for_each(|name| fs::remove_file(fixture.assets.join(name)).expect("slim assets"));
        let report = write_bundle_with_assets(
            &saved,
            BundleWasm::Both,
            &fixture.out(),
            &fixture.assets,
            &runtime,
        )
        .expect("npm bundle without local runtime");
        assert_eq!(report.files.len(), 5);
        let descriptor: Value = serde_json::from_slice(
            &fs::read(fixture.out().join("bundle.json")).expect("descriptor"),
        )
        .expect("JSON");
        assert_eq!(descriptor["runtime"], json!(runtime));
        assert_eq!(
            descriptor["model"]["sha256"],
            format!(
                "{:x}",
                sha2::Sha256::digest(fixture::expected_transfer(&fixture.model))
            )
        );
        assert_eq!(
            fs::read_to_string(fixture.out().join("cinema.js")).expect("shim"),
            runtime.shim("cinema.js").expect("npm shim")
        );
        assert!(!fixture.out().join("worker.js").exists());
        assert!(!fixture.out().join("golf_js_bg.wasm").exists());
    }

    #[test]
    fn bundle_refuses_existing_folder() {
        let fixture = Fixture::new();
        fixture.save(&fixture.model);
        fs::create_dir(fixture.out()).expect("create existing destination");
        let error = fixture
            .write(BundleWasm::Both)
            .expect_err("existing empty directory must be refused");
        assert!(format!("{error:#}").contains("exists"), "{error:#}");
        assert_eq!(
            fs::read_dir(fixture.out())
                .expect("existing folder is untouched")
                .count(),
            0
        );
    }

    #[test]
    fn runtime_inventory_includes_fallback_and_licences() {
        let names = runtime_file_names().collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "cinema.js",
                "golf-feed.js",
                "worker.js",
                "golf_js.js",
                "golf_js_bg.wasm",
                "golf_js_wasm.js",
                "LICENSE-three.txt",
                "LICENSE-golf-MIT.txt",
                "LICENSE-golf-APACHE.txt",
            ]
        );
        assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), names.len());
    }

    #[test]
    fn bundle_reports_missing_runtime() {
        [
            "cinema.js",
            "golf-feed.js",
            "worker.js",
            "golf_js.js",
            "golf_js_bg.wasm",
            "golf_js_wasm.js",
            "LICENSE-three.txt",
            "LICENSE-golf-MIT.txt",
            "LICENSE-golf-APACHE.txt",
        ]
        .into_iter()
        .for_each(|name| {
            let fixture = Fixture::new();
            fs::remove_file(fixture.assets.join(name)).expect("remove required runtime file");
            fixture.save(&fixture.model);
            let err = fixture.write(BundleWasm::Both).unwrap_err();
            assert!(format!("{err:#}").contains(name));
            assert!(!fixture.out().exists());
        });
    }

    #[test]
    fn publishing_does_not_replace_a_folder_created_during_the_write() {
        let dir = tempfile::tempdir().expect("create rename fixture");
        let source = dir.path().join("source");
        let target = dir.path().join("target");
        fs::create_dir(&source).expect("create temporary output");
        fs::write(source.join("file"), "bundle").expect("write temporary output");
        fs::create_dir(&target).expect("another process created the destination");
        rename_folder(&source, &target).expect_err("publication must not replace an empty folder");
        assert_eq!(
            fs::read_dir(&target)
                .expect("destination is untouched")
                .count(),
            0
        );
        assert_eq!(
            fs::read_to_string(source.join("file")).expect("source remains"),
            "bundle"
        );
    }

    #[test]
    fn bundle_refuses_a_corrupt_saved_model() {
        let fixture = Fixture::new();
        let fingerprint = fixture.save(&fixture.model);
        let payload = fixture
            .project
            .root
            .join(format!("built/payloads/{fingerprint}.pickle"));
        let mut pickle = fs::read(&payload).expect("read saved model");
        let metadata = pickle
            .windows(b"private".len())
            .rposition(|bytes| bytes == b"private")
            .expect("fixture metadata is present");
        pickle[metadata] ^= 1;
        fs::write(payload, pickle).expect("damage saved metadata");

        let error = fixture
            .write(BundleWasm::Both)
            .expect_err("reject a model with a mismatched digest");
        assert!(
            format!("{error:#}").contains("Corrupt Golf model payload"),
            "{error:#}"
        );
        assert!(!fixture.out().exists());
    }

    #[test]
    fn bundle_refuses_oversized_encoded_model() {
        let fixture = Fixture::new();
        let mut oversized = fixture::box_group("fixture");
        oversized.layout.assemblies[0].name = "x".repeat(MAX_MODEL_TEXT / 4 * 3 + 1);
        fixture.save(&oversized);

        let error = fixture
            .write(BundleWasm::Both)
            .expect_err("reject the export before writing a bundle");
        assert!(format!("{error:#}").contains("16 MiB"), "{error:#}");
        assert!(!fixture.out().exists());
    }

    #[test]
    fn size_limits() {
        assert_eq!(check_size(12 * MIB), SizeCheck::Fine);
        assert_eq!(check_size(12 * MIB + 1), SizeCheck::Warn);
        assert_eq!(check_size(16 * MIB), SizeCheck::Warn);
        assert_eq!(check_size(16 * MIB + 1), SizeCheck::Refuse);
    }

    #[test]
    fn bundle_uses_viewer_names_for_repeated_parts() {
        let fixture = Fixture::new();
        let mut model = AssemblyModel {
            parts: Vec::new(),
            layout: Default::default(),
        };
        for (index, name) in ["same", "same", "same_2", ""].into_iter().enumerate() {
            let mut part = Part::sphere((index + 1) as f64, None).expect("sphere");
            part.set_name(name).expect("name");
            model.parts.push(std::sync::Arc::new(part));
            model.layout.roots.push(golf::transfer::PlacementRecord {
                occurrence_id: Default::default(),
                target: golf::transfer::Definition::Part(index),
                name: None,
                colour: None,
                location: Default::default(),
                bodies: None,
            });
        }
        fixture.save(&model);
        fixture
            .write(BundleWasm::Both)
            .expect("write repeated parts");
        let descriptor: Value = serde_json::from_slice(
            &fs::read(fixture.out().join("bundle.json")).expect("read descriptor"),
        )
        .expect("parse descriptor");
        assert_eq!(
            descriptor["model"]["parts"],
            json!(["same", "same_2", "same_2_2", "part-4"])
        );
    }
}
