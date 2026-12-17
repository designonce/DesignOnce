/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Read the public geometry of a configured model without loading project Python.

pub(crate) mod export;
pub(crate) mod pick;
mod reports;
mod snapshots;
pub(crate) mod targets;

use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::io::Read;
use std::io::Seek;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::PoisonError;

use anyhow::Context;
use golf::modelling_api as api;
pub(crate) use reports::remove as remove_report;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
pub(crate) use snapshots::snapshot;

use crate::live::confined;
use crate::page::valid_sha;

#[derive(Deserialize)]
struct ProjectConfig {
    #[serde(default)]
    tool: Tools,
}

#[derive(Default, Deserialize)]
struct Tools {
    golf: Option<ProjectTables>,
}

#[derive(Deserialize)]
struct ProjectTables {
    schema: Option<u32>,
    #[serde(default)]
    settings: BTreeMap<String, serde_json::Value>,
    reports: Option<PathBuf>,
    src: Option<PathBuf>,
    default: String,
    models: BTreeMap<String, ConfiguredTarget>,
    #[serde(default)]
    analyses: BTreeMap<String, ConfiguredTarget>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ConfiguredTarget {
    Path(PathBuf),
    Named {
        entry: String,
        output: Option<PathBuf>,
    },
}

struct Models {
    named: bool,
    analyses: BTreeMap<String, PathBuf>,
    settings: BTreeMap<String, serde_json::Value>,
    reports: Option<PathBuf>,
    default: String,
    models: BTreeMap<String, PathBuf>,
}

const MODEL_SCHEMA: u64 = 3;
pub(crate) const MODEL_GEOMETRY_PREFIX: &str = "golf/models/";
// The worker writes both arguments as BINBYTES8. The second contains private Python bytes.
const PICKLE_PREFIX: &[u8] = b"\x80\x05cgolf_live_worker.artifact\n_restore_model\n\x8e";
const PICKLE_SUFFIX: &[u8; 3] = b"\x86R.";
const BINBYTES8: u8 = 0x8e;
const SNAPSHOT_OFFSET: usize = PICKLE_PREFIX.len() + size_of::<u64>();
// Undistributed unit-test binaries use this tag for their synthetic fixtures.
#[cfg(test)]
const FIXTURE_BUILD: &str = "00000000000000000000000000000000";

fn snapshot_build() -> Option<&'static str> {
    #[cfg(test)]
    return crate::build_id::own().or(Some(FIXTURE_BUILD));
    #[cfg(not(test))]
    crate::build_id::own()
}
pub(crate) const TRANSFER_CHORD: f64 = 0.1;
pub(crate) const TRANSFER_ANGLE: f64 = 15.;

#[derive(Deserialize)]
struct Manifest {
    fingerprint: String,
    build_id: String,
    golf_protocol: String,
    payloads: Payloads,
    snapshot: Snapshot,
    build_record: Option<BuildRecord>,
}

#[derive(Deserialize)]
struct BuildRecord {
    requested: bool,
    retained: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Payloads {
    python: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    offset: usize,
    length: usize,
}

struct ModelPayload {
    path: PathBuf,
    file: Mutex<fs::File>,
    length: usize,
}

impl ModelPayload {
    fn open(folder: &Path, manifest: &Manifest) -> io::Result<Self> {
        if manifest
            .build_record
            .as_ref()
            .is_some_and(|record| !record.retained)
        {
            return Err(invalid_model(
                folder,
                "Intermediate model payload was not retained",
            ));
        }
        let path = confined(
            folder,
            &format!("payloads/{}.pickle", manifest.payloads.python),
        )
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                invalid_model(folder, "Missing model payload")
            } else {
                error
            }
        })?;
        if !path.is_file() {
            return Err(invalid_model(folder, "Missing model payload"));
        }
        Ok(Self {
            file: Mutex::new(fs::File::open(&path)?),
            path,
            length: manifest.snapshot.length,
        })
    }

    fn read_frame(&self, fingerprint: &str, keep: bool) -> anyhow::Result<Vec<u8>> {
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        file.rewind()?;
        let mut header = [0; SNAPSHOT_OFFSET];
        anyhow::ensure!(
            self.length <= golf_pickle::MAX_FRAME_BYTES,
            "Golf snapshot exceeds 2 GiB"
        );
        let expected = self.length as u64;
        file.read_exact(&mut header)?;
        let mut metadata_header = [0; 1 + size_of::<u64>()];
        let mut suffix = [0; PICKLE_SUFFIX.len()];
        let metadata_bytes = file
            .metadata()?
            .len()
            .checked_sub(expected)
            .and_then(|length| {
                length.checked_sub((SNAPSHOT_OFFSET + metadata_header.len() + suffix.len()) as u64)
            })
            .filter(|length| *length > 0)
            .context("Truncated Golf model pickle")?;
        anyhow::ensure!(
            header.starts_with(PICKLE_PREFIX)
                && header[PICKLE_PREFIX.len()..] == expected.to_le_bytes(),
            "Invalid Golf model snapshot envelope"
        );
        let mut hash = sha2::Sha256::new();
        hash.update(header);
        let mut frame = SnapshotBytes::default();
        let mut frame_reader = (&mut *file).take(expected);
        let frame_bytes = if keep {
            let count = io::copy(&mut frame_reader, &mut frame)?;
            hash.update(&frame.0);
            count
        } else {
            io::copy(&mut frame_reader, &mut hash)?
        };
        anyhow::ensure!(frame_bytes == expected, "Truncated Golf model snapshot");
        file.read_exact(&mut metadata_header)?;
        anyhow::ensure!(
            metadata_header[0] == BINBYTES8 && metadata_header[1..] == metadata_bytes.to_le_bytes(),
            "Invalid Golf model pickle metadata range"
        );
        hash.update(metadata_header);
        anyhow::ensure!(
            io::copy(&mut (&mut *file).take(metadata_bytes), &mut hash)? == metadata_bytes,
            "Truncated Golf model pickle metadata"
        );
        file.read_exact(&mut suffix)?;
        anyhow::ensure!(
            &suffix == PICKLE_SUFFIX && file.read(&mut [0])? == 0,
            "Invalid Golf model pickle trailer"
        );
        hash.update(suffix);
        anyhow::ensure!(
            format!("{:x}", hash.finalize()) == fingerprint,
            "Corrupt Golf model payload"
        );
        Ok(frame.0)
    }

    fn read_group(&self, fingerprint: &str) -> anyhow::Result<api::AssemblyModel> {
        let frame = self.read_frame(fingerprint, true)?;
        let build = snapshot_build()
            .context("Cannot read a model without the Golf distribution build id")?;
        Ok(api::AssemblyModel::from_pickle_bytes(
            &golf_pickle::decompress(&frame, build)?,
        )?)
    }
}

// Grow only as bytes arrive rather than reserving the declared size of a malformed file.
#[derive(Default)]
struct SnapshotBytes(Vec<u8>);

impl Write for SnapshotBytes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.try_reserve(bytes.len()).map_err(io::Error::other)?;
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A shared lock on a saved model's folder: the model is not published again while it is held.
pub(crate) struct ReadLock(fs::File);

impl ReadLock {
    pub(crate) fn open(folder: &Path) -> io::Result<Self> {
        let file = fs::File::open(confined(folder, ".lock")?)?;
        file.lock_shared()?;
        Ok(Self(file))
    }
}

impl Drop for ReadLock {
    fn drop(&mut self) {
        // A forked child may still hold a copy of the descriptor before exec.
        let _ = self.0.unlock();
    }
}

#[derive(Serialize)]
pub(crate) struct Catalog {
    reports: BTreeMap<String, reports::Report>,
    default: String,
    models: BTreeMap<String, Model>,
    #[serde(skip)]
    incompatible: BTreeMap<String, IncompatibleModel>,
}

#[derive(Serialize)]
struct Model {
    #[serde(skip)]
    name: String,
    fingerprint: String,
    geometry: String,
    #[serde(skip)]
    payload: ModelPayload,
}

fn configuration(root: &Path) -> io::Result<Option<Models>> {
    let path = root.join("pyproject.toml");
    let source = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let config: ProjectConfig = toml::from_str(&source).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {error}", path.display()),
        )
    })?;
    let Some(config) = config.tool.golf else {
        return Ok(None);
    };
    let schema = config.schema.unwrap_or(1);
    if !matches!(schema, 1 | 2) {
        return Err(io::Error::other(format!(
            "Invalid schema {schema}. Update Golf."
        )));
    }
    let named = schema == 2;
    let paths = |targets: BTreeMap<String, ConfiguredTarget>, base: &Path| {
        targets
            .into_iter()
            .map(|(name, target)| {
                let output = match (schema, target) {
                    (1, ConfiguredTarget::Path(path)) => path,
                    (2, ConfiguredTarget::Named { entry, output })
                        if portable_name(&name) && !entry.is_empty() =>
                    {
                        output.unwrap_or_else(|| base.join(&name))
                    }
                    _ => {
                        return Err(io::Error::other(format!(
                            "Invalid schema {schema} target {name}."
                        )));
                    }
                };
                Ok((name, output))
            })
            .collect::<io::Result<BTreeMap<_, _>>>()
    };
    let mut models = paths(config.models, Path::new("build"))?;
    let mut analyses = paths(
        config.analyses,
        config
            .reports
            .as_deref()
            .unwrap_or(Path::new("build/reports")),
    )?;
    if named {
        let root = root.canonicalize()?;
        let snapshots = canonical_output(&root, Path::new("build/snapshots"), 0)?;
        let mut used = std::collections::BTreeSet::new();
        let mut occupied = [
            Path::new(".git"),
            Path::new(".golf"),
            Path::new(".venv"),
            Path::new("pages"),
        ]
        .into_iter()
        .map(|path| canonical_output(&root, path, 0))
        .collect::<io::Result<Vec<_>>>()?;
        let source = canonical_output(&root, config.src.as_deref().unwrap_or(Path::new("src")), 0)?;
        if source != root {
            occupied.push(source);
        }
        occupied.push(snapshots.clone());
        for (name, output) in models.iter_mut().chain(analyses.iter_mut()) {
            if !used.insert(name.to_ascii_lowercase()) {
                return Err(io::Error::other(format!("Duplicate project target {name}")));
            }
            let resolved = canonical_output(&root, output, 0)?;
            if !resolved.starts_with(&root)
                || occupied
                    .iter()
                    .any(|path| path.starts_with(&resolved) || resolved.starts_with(path))
            {
                return Err(io::Error::other(format!(
                    "{name}: overlapping or out-of-project output {}",
                    resolved.display()
                )));
            }
            occupied.push(resolved.clone());
            *output = resolved;
        }
        if !models.contains_key(&config.default) {
            return Err(io::Error::other(format!(
                "Default model {:?} is missing from [tool.golf.models]",
                config.default
            )));
        }
        if snapshots.is_dir() {
            if snapshots != root.join("build/snapshots") {
                return Err(io::Error::other(
                    "The snapshots directory must not be linked",
                ));
            }
            for entry in fs::read_dir(snapshots)? {
                let entry = entry?;
                if entry.file_type()?.is_dir()
                    && let Some(name) = entry
                        .file_name()
                        .to_str()
                        .filter(|name| portable_name(name))
                    && entry.path().join("manifest.json").is_file()
                {
                    models.insert(format!("snapshot:{name}"), entry.path());
                }
            }
        }
    }
    Ok(Some(Models {
        named,
        models,
        analyses,
        default: config.default,
        settings: config.settings,
        reports: config.reports,
    }))
}

fn portable_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        && !matches!(
            lower.as_str(),
            "snapshots"
                | "reports"
                | "site"
                | "renders"
                | "exports"
                | "con"
                | "prn"
                | "aux"
                | "nul"
        )
        && !(lower.len() == 4
            && (lower.starts_with("com") || lower.starts_with("lpt"))
            && lower.as_bytes()[3].is_ascii_digit())
}

fn canonical_output(root: &Path, path: &Path, depth: usize) -> io::Result<PathBuf> {
    const MAX_LINKS: usize = 40;
    if depth > MAX_LINKS {
        return Err(io::Error::other("Too many linked output paths"));
    }
    let path = root.join(path);
    match path.canonicalize() {
        Ok(resolved) => return Ok(resolved),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Output parent unavailable"))?;
    let parent = canonical_output(root, parent, depth)?;
    if matches!(
        path.components().next_back(),
        Some(std::path::Component::ParentDir)
    ) {
        return Ok(parent.parent().unwrap_or(&parent).to_owned());
    }
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("Output filename unavailable"))?;
    let output = parent.join(name);
    match fs::symlink_metadata(&output) {
        Ok(metadata) if metadata.is_symlink() => {
            canonical_output(&parent, &fs::read_link(output)?, depth + 1)
        }
        Ok(_) => Ok(output),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(output),
        Err(error) => Err(error),
    }
}

pub(crate) fn settings(root: &Path) -> io::Result<Option<BTreeMap<String, serde_json::Value>>> {
    Ok(configuration(root)?.map(|config| config.settings))
}

pub(crate) fn project_root(start: &Path) -> io::Result<PathBuf> {
    let start = start.canonicalize()?;
    for parent in start.ancestors() {
        if configuration(parent)?.is_some() {
            return Ok(parent.to_owned());
        }
        if parent.join(".git").exists() {
            break;
        }
    }
    Ok(start)
}

fn invalid_model(folder: &Path, message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{message} at {}. Run golf build again.", folder.display()),
    )
}

#[derive(Clone, Debug, thiserror::Error)]
#[error("Incompatible model manifest at {}. {guidance}", .folder.display())]
struct IncompatibleModel {
    folder: PathBuf,
    fingerprint: String,
    guidance: String,
}

fn manifest_value(folder: &Path) -> io::Result<serde_json::Value> {
    Ok(serde_json::from_slice(&fs::read(confined(
        folder,
        "manifest.json",
    )?)?)?)
}

fn manifest(folder: &Path) -> io::Result<Manifest> {
    decode_manifest(folder, manifest_value(folder)?, true)
}

fn decode_manifest(
    folder: &Path,
    value: serde_json::Value,
    check_runtime: bool,
) -> io::Result<Manifest> {
    let invalid = || invalid_model(folder, "Invalid model manifest");
    let schema = value["schema"].as_u64();
    let guidance = if value["kind"] == "snapshot" {
        let build = value["build_id"].as_str().unwrap_or("unknown");
        let protocol = value["golf_protocol"].as_str().unwrap_or("unknown");
        format!("This snapshot requires Golf build {build} (protocol {protocol}).")
    } else {
        "Run golf build again.".to_owned()
    };
    let incompatible = |fingerprint: &str| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            IncompatibleModel {
                folder: folder.to_owned(),
                fingerprint: fingerprint.to_owned(),
                guidance: guidance.clone(),
            },
        )
    };
    if matches!(schema, Some(1 | 2))
        && let Some(fingerprint) = value["fingerprint"].as_str().filter(|s| valid_sha(s))
        && value["payloads"]["python"].as_str().is_some_and(valid_sha)
        && (schema == Some(2)
            || value["payloads"]["geometry"]
                .as_str()
                .is_some_and(valid_sha))
    {
        return Err(incompatible(fingerprint));
    }
    if schema != Some(MODEL_SCHEMA) {
        return Err(invalid());
    }
    let manifest: Manifest = serde_json::from_value(value).map_err(|_| invalid())?;
    if !valid_sha(&manifest.payloads.python)
        || manifest.fingerprint != manifest.payloads.python
        || manifest.snapshot.offset != SNAPSHOT_OFFSET
        || manifest.snapshot.length == 0
        || manifest.golf_protocol.is_empty()
        || crate::build_id::parse(&manifest.build_id).as_deref() != Some(manifest.build_id.as_str())
        || manifest
            .build_record
            .as_ref()
            .is_some_and(|r| r.requested && !r.retained)
    {
        return Err(invalid());
    }
    if check_runtime {
        let expected_build = snapshot_build().ok_or_else(|| {
            io::Error::other("Cannot read a model without the Golf distribution build id")
        })?;
        if manifest.golf_protocol != golf_live_protocol::PROTOCOL_VERSION.trim()
            || manifest.build_id != expected_build
        {
            return Err(incompatible(&manifest.fingerprint));
        }
    }
    Ok(manifest)
}

pub(crate) struct SavedModel {
    pub(crate) folder: PathBuf,
    pub(crate) fingerprint: String,
    pub(crate) group: api::AssemblyModel,
}

pub(crate) fn model_folder(root: &Path, model: Option<&Path>) -> anyhow::Result<PathBuf> {
    Ok(match model {
        Some(path) => {
            let configured = configuration(root)?
                .filter(|config| config.named)
                .and_then(|config| config.models.get(path.to_str()?).cloned());
            if configured.is_none()
                && path
                    .to_str()
                    .is_some_and(|path| path.starts_with("snapshot:"))
            {
                anyhow::bail!("Unknown Golf snapshot {}", path.display());
            }
            root.join(configured.as_deref().unwrap_or(path))
        }
        None => {
            let config = configuration(root)?.context("No Golf project. Run golf init first.")?;
            root.join(
                config
                    .models
                    .get(&config.default)
                    .context("Missing default model entry")?,
            )
        }
    })
}

pub(crate) fn logical_name(root: &Path, folder: &Path) -> anyhow::Result<Option<String>> {
    let folder = folder.canonicalize()?;
    if let Some(config) = configuration(root)?
        && let Some((name, _)) = config.models.into_iter().find(|(_, path)| {
            root.join(path)
                .canonicalize()
                .is_ok_and(|path| path == folder)
        })
    {
        return Ok(Some(name));
    }
    Ok(folder.strip_prefix(root.canonicalize()?).ok().map(|path| {
        path.components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    }))
}

pub(crate) fn render(
    root: &Path,
    settings: &crate::settings::Settings,
    model: PathBuf,
    folder: &Path,
    arguments: &serde_json::Value,
) -> anyhow::Result<serde_json::Value> {
    let name = logical_name(root, &model)?;
    let render = golf_live_protocol::InFolder {
        folder: folder.to_string_lossy().into_owned(),
        params: serde_json::from_value(arguments.clone())?,
    };
    let mut worker = crate::worker::Worker::start(
        settings,
        crate::worker::Environment::Own,
        root,
        &root.join(".golf/worker"),
    )
    .map_err(|error| anyhow::anyhow!("{}", error.message))?;
    if worker.build.is_none() || worker.build.as_deref() != crate::build_id::own() {
        anyhow::bail!(
            "The render worker and native Golf CLI have different build IDs. Select the matching project worker."
        );
    }
    let mut reply = worker
        .ask(
            golf_live_protocol::Method::RenderModel { model, render },
            settings,
            &mut |_| {},
            &std::sync::atomic::AtomicBool::new(false),
        )
        .map_err(|failure| match failure {
            crate::worker::Failure::Died(error) | crate::worker::Failure::Reply(error) => {
                anyhow::anyhow!("{}", error.message)
            }
        })?;
    reply["artifact"] = serde_json::json!(name);
    Ok(reply)
}

/// Each configured model's name and the folder its saved model is in.
pub(crate) fn model_folders(root: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    Ok(configuration(root)?
        .map(|config| {
            config
                .models
                .into_iter()
                .map(|(name, path)| (name, root.join(path)))
                .collect()
        })
        .unwrap_or_default())
}

impl SavedModel {
    pub(crate) fn read(root: &Path, model: Option<&Path>) -> anyhow::Result<Self> {
        let folder = model_folder(root, model)?;
        let lock = ReadLock::open(&folder).with_context(|| {
            format!(
                "No saved model at {}. Run golf build first.",
                folder.display()
            )
        })?;
        let value = manifest_value(&folder)?;
        if model
            .and_then(Path::to_str)
            .is_some_and(|path| path.starts_with("snapshot:"))
            && value["kind"] != "snapshot"
        {
            anyhow::bail!("Unknown Golf snapshot at {}", folder.display());
        }
        let manifest = decode_manifest(&folder, value, true)?;
        let payload = ModelPayload::open(&folder, &manifest)?;
        drop(lock);
        let group = payload.read_group(&manifest.fingerprint).with_context(|| {
            format!(
                "Cannot restore model at {}. Run golf build again.",
                folder.display()
            )
        })?;
        Ok(Self {
            folder,
            fingerprint: manifest.fingerprint,
            group,
        })
    }

    /// A session of the saved model's placed parts, whose selections name it as `golf` does.
    pub(crate) fn session(&self, root: &Path) -> anyhow::Result<golf_session::Session> {
        let artifact =
            logical_name(root, &self.folder)?.map(|model| golf_session::ArtifactContext {
                model,
                fingerprint: self.fingerprint.clone(),
            });
        Ok(golf_session::Session::from_saved_model(
            &self.group,
            artifact,
        )?)
    }

    pub(crate) fn query(
        &self,
        root: &Path,
        name: &str,
        arguments: serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        let mut session = self.session(root)?;
        // The feature API qualifies IDs with a u32. Carry the full model identity in the reply.
        session.set_feature_version(u32::from_str_radix(&self.fingerprint[..8], 16)?);
        let request = serde_json::json!({"method":name,"params":arguments});
        let reply =
            session.handle_without_render(&request.to_string(), &mut golf_session::NoEvents);
        let mut value = reply.value;
        if let Some(error) = value.get("error") {
            anyhow::bail!(
                "{}",
                error["message"].as_str().unwrap_or("Geometry query failed")
            );
        }
        let mut result = value["ok"].take();
        result["model_fingerprint"] = serde_json::json!(self.fingerprint);
        Ok(result)
    }
}

/// The transfer file of the saved model `artifact`, a configured model's name or a folder relative
/// to `root`, when its fingerprint is still `fingerprint`.
pub(crate) fn saved_transfer(
    root: &Path,
    artifact: &str,
    fingerprint: &str,
) -> anyhow::Result<Vec<u8>> {
    let path = configuration(root)?
        .and_then(|config| config.models.get(artifact).cloned())
        .unwrap_or_else(|| PathBuf::from(artifact));
    let saved = SavedModel::read(root, Some(&path))?;
    anyhow::ensure!(
        saved.fingerprint == fingerprint,
        "The saved model changed. Run golf render again."
    );
    Ok(public_transfer(&saved.group)?)
}

pub(crate) fn public_transfer(group: &api::AssemblyModel) -> api::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    group.write_view_transfer(&mut bytes, TRANSFER_CHORD, TRANSFER_ANGLE)?;
    Ok(bytes)
}

pub(crate) fn write_public_transfer(
    group: &api::AssemblyModel,
    output: &mut impl Write,
    max_bytes: u64,
) -> io::Result<String> {
    let mut output = TransferOutput {
        writer: output,
        remaining: max_bytes,
        error: None,
        hash: sha2::Sha256::new(),
    };
    let exported = group.write_view_transfer(&mut output, TRANSFER_CHORD, TRANSFER_ANGLE);
    if let Some(error) = output.error {
        return Err(error);
    }
    exported.map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(format!("{:x}", output.hash.finalize()))
}

struct TransferOutput<'a, W> {
    writer: &'a mut W,
    remaining: u64,
    error: Option<io::Error>,
    hash: sha2::Sha256,
}

impl<W: Write> Write for TransferOutput<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = if bytes.len() as u64 <= self.remaining {
            self.writer.write(bytes)
        } else {
            Err(transfer_too_large())
        };
        match written {
            Ok(len) => {
                self.remaining -= len as u64;
                self.hash.update(&bytes[..len]);
                Ok(len)
            }
            Err(error) => {
                let kind = error.kind();
                if kind != io::ErrorKind::Interrupted {
                    self.error = Some(error);
                }
                Err(kind.into())
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

fn transfer_too_large() -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        "Public model transfer exceeds the output limit",
    )
}

pub(crate) struct Geometry<'a>(GeometrySource<'a>);

enum GeometrySource<'a> {
    Model(&'a Model),
    Overlay(&'a Path),
}

pub(crate) struct PublicFile {
    pub(crate) file: fs::File,
    pub(crate) sha256: Option<String>,
}

impl Geometry<'_> {
    pub(crate) fn model_fingerprint(&self) -> Option<&str> {
        match self.0 {
            GeometrySource::Model(model) => Some(&model.fingerprint),
            GeometrySource::Overlay(_) => None,
        }
    }

    pub(crate) fn check_payload_exists(&self) -> io::Result<()> {
        match self.0 {
            GeometrySource::Model(model) => {
                if !model.payload.path.is_file() {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("Missing model payload for '{}'", model.name),
                    ));
                }
                Ok(())
            }
            GeometrySource::Overlay(path) => {
                fs::metadata(path)?;
                Ok(())
            }
        }
    }

    pub(crate) fn open(self, max_bytes: u64) -> io::Result<PublicFile> {
        match self.0 {
            GeometrySource::Model(model) => model.transfer(max_bytes),
            GeometrySource::Overlay(path) => {
                let file = fs::File::open(path)?;
                if file.metadata()?.len() > max_bytes {
                    return Err(transfer_too_large());
                }
                Ok(PublicFile { file, sha256: None })
            }
        }
    }
}

// Per-process cache of generated public files. Its contents never outlive this exporter build.
const MAX_KEPT_TRANSFERS: usize = 8;
const MAX_KEPT_TRANSFER_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone)]
struct KeptTransfer {
    fingerprint: String,
    sha256: String,
    bytes: Arc<Vec<u8>>,
}

#[derive(Default)]
struct TransferCache {
    entries: VecDeque<KeptTransfer>,
    bytes: u64,
}

impl TransferCache {
    fn find(&mut self, fingerprint: &str, max_bytes: u64) -> io::Result<Option<KeptTransfer>> {
        let Some(entry) = self
            .entries
            .iter()
            .position(|item| item.fingerprint == fingerprint)
            .and_then(|index| self.entries.remove(index))
        else {
            return Ok(None);
        };
        let fits = entry.bytes.len() as u64 <= max_bytes;
        let kept = entry.clone();
        self.entries.push_back(entry);
        if !fits {
            return Err(transfer_too_large());
        }
        Ok(Some(kept))
    }

    fn insert(&mut self, entry: KeptTransfer) {
        let len = entry.bytes.len() as u64;
        while self.entries.len() >= MAX_KEPT_TRANSFERS || self.bytes + len > MAX_KEPT_TRANSFER_BYTES
        {
            let Some(evicted) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= evicted.bytes.len() as u64;
        }
        self.bytes += len;
        self.entries.push_back(entry);
    }
}

#[derive(Default)]
struct TransferStore {
    cache: Mutex<TransferCache>,
    cold: Mutex<()>,
}

enum Transfer {
    Kept(KeptTransfer),
    Generated(fs::File, String),
}

impl TransferStore {
    fn transfer(
        &self,
        fingerprint: &str,
        max_bytes: u64,
        generate: impl FnOnce() -> io::Result<(fs::File, String)>,
    ) -> io::Result<Transfer> {
        let find = || {
            self.cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .find(fingerprint, max_bytes)
        };
        if let Some(kept) = find()? {
            return Ok(Transfer::Kept(kept));
        }
        // Read the cache again once admitted. Another request may have filled it while we waited.
        let _cold = self.cold.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(kept) = find()? {
            return Ok(Transfer::Kept(kept));
        }
        let (mut file, sha256) = generate()?;
        let len = file.metadata()?.len();
        if len <= MAX_KEPT_TRANSFER_BYTES {
            let mut bytes = SnapshotBytes::default();
            io::copy(&mut file, &mut bytes)?;
            file.rewind()?;
            self.cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(KeptTransfer {
                    fingerprint: fingerprint.to_owned(),
                    sha256: sha256.clone(),
                    bytes: Arc::new(bytes.0),
                });
        }
        Ok(Transfer::Generated(file, sha256))
    }
}

impl Model {
    fn transfer(&self, max_bytes: u64) -> io::Result<PublicFile> {
        static STORE: LazyLock<TransferStore> = LazyLock::new(TransferStore::default);
        let invalid = |error: anyhow::Error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Cannot export saved model '{}' geometry. {error:#}",
                    self.name
                ),
            )
        };
        let (file, sha256) = match STORE.transfer(&self.fingerprint, max_bytes, || {
            let group = self
                .payload
                .read_group(&self.fingerprint)
                .map_err(invalid)?;
            let mut file = tempfile::tempfile()?;
            let sha256 = {
                let mut writer = io::BufWriter::new(&mut file);
                let sha256 = write_public_transfer(&group, &mut writer, max_bytes)?;
                writer.flush()?;
                sha256
            };
            file.rewind()?;
            Ok((file, sha256))
        })? {
            Transfer::Kept(kept) => {
                let _ = self
                    .payload
                    .read_frame(&self.fingerprint, false)
                    .map_err(invalid)?;
                let mut file = tempfile::tempfile()?;
                file.write_all(&kept.bytes)?;
                file.rewind()?;
                (file, kept.sha256)
            }
            Transfer::Generated(file, sha256) => (file, sha256),
        };
        Ok(PublicFile {
            file,
            sha256: Some(sha256),
        })
    }
}

pub(crate) fn check_public_digest(expected: Option<&str>, digest: &str) -> io::Result<()> {
    if expected.is_some_and(|expected| expected != digest) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Saved geometry changed during publication. Rebuild the model.",
        ));
    }
    Ok(())
}

fn explicit_outputs(root: &Path, operation: &str) -> io::Result<BTreeMap<String, PathBuf>> {
    let directory = root.join(".golf/outputs").join(operation);
    let mut outputs = BTreeMap::new();
    if !directory.is_dir() {
        return Ok(outputs);
    }
    for record in fs::read_dir(directory)? {
        let record = record?;
        if !record.file_type()?.is_file()
            || record.path().extension().is_none_or(|ext| ext != "json")
        {
            continue;
        }
        let name: String =
            match fs::read(record.path()).and_then(|bytes| Ok(serde_json::from_slice(&bytes)?)) {
                Ok(name) => name,
                Err(error) => {
                    eprintln!(
                        "golf: ignoring output registration {}: {error}",
                        record.path().display()
                    );
                    continue;
                }
            };
        let path = PathBuf::from(&name);
        if path
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
            && !path.as_os_str().is_empty()
        {
            outputs.insert(name, path);
        }
    }
    Ok(outputs)
}

impl Catalog {
    pub(crate) fn still_overlay(&self, report: &str, name: &str) -> Option<&Path> {
        self.reports
            .get(report)?
            .overlays
            .get(name)
            .map(|overlay| overlay.file.as_path())
    }

    pub(crate) fn still_inputs(&self, report: &str) -> Option<&BTreeMap<String, String>> {
        self.reports.get(report).map(|report| &report.inputs)
    }

    pub(crate) fn fingerprints(&self) -> BTreeMap<&str, &str> {
        self.models
            .iter()
            .map(|(name, model)| (name.as_str(), model.fingerprint.as_str()))
            .collect()
    }

    pub(crate) fn digest(&self) -> io::Result<String> {
        Ok(crate::live::site_push::sha256_hex(&serde_json::to_vec(
            self,
        )?))
    }

    pub(crate) fn read(root: &Path) -> io::Result<Option<Self>> {
        let Some(config) = configuration(root)? else {
            return Ok(None);
        };
        let mut models = BTreeMap::new();
        let mut incompatible = BTreeMap::new();
        let mut fingerprints = BTreeMap::new();
        let mut sources = BTreeMap::new();
        let root = root.canonicalize()?;
        let configured_paths = config
            .models
            .values()
            .filter_map(|p| root.join(p).canonicalize().ok())
            .collect::<std::collections::BTreeSet<_>>();
        let registered = explicit_outputs(&root, "build")?;
        let entries = config
            .models
            .into_iter()
            .map(|(name, path)| (name, path, false))
            .chain(
                registered
                    .into_iter()
                    .map(|(name, path)| (name, path, true)),
            );
        for (entry, path, registered) in entries {
            let mut load = || -> io::Result<Option<(PathBuf, Model)>> {
                let folder = root.join(&path).canonicalize()?;
                if !folder.starts_with(&root) {
                    return Err(io::Error::other("model is outside the project"));
                }
                if registered && (configured_paths.contains(&folder) || models.contains_key(&entry))
                {
                    return Ok(None);
                }
                let lock = ReadLock::open(&folder)?;
                let value = manifest_value(&folder)?;
                if entry.starts_with("snapshot:") && value["kind"] != "snapshot" {
                    return Ok(None);
                }
                let manifest = decode_manifest(&folder, value, true)?;
                if config.named
                    && let Some(record) = &manifest.build_record
                    && !record.requested
                {
                    if record.retained {
                        let _payload = ModelPayload::open(&folder, &manifest)?;
                    }
                    fingerprints.insert(folder, Some(manifest.fingerprint));
                    return Ok(None);
                }
                let geometry = format!(
                    "/{MODEL_GEOMETRY_PREFIX}{}.golf-transfer",
                    manifest.fingerprint
                );
                let payload = ModelPayload::open(&folder, &manifest)?;
                drop(lock);
                Ok(Some((
                    folder,
                    Model {
                        name: entry.clone(),
                        fingerprint: manifest.fingerprint,
                        geometry,
                        payload,
                    },
                )))
            };
            match load() {
                Ok(Some((folder, model))) => {
                    fingerprints.insert(folder.clone(), Some(model.fingerprint.clone()));
                    sources.insert(entry.clone(), folder);
                    models.insert(entry, model);
                }
                Ok(None) => {}
                Err(error) => {
                    if let Some(stale) = error
                        .get_ref()
                        .and_then(|cause| cause.downcast_ref::<IncompatibleModel>())
                    {
                        fingerprints.insert(stale.folder.clone(), None);
                        incompatible.insert(stale.fingerprint.clone(), stale.clone());
                    } else if error.kind() == io::ErrorKind::NotFound {
                        continue;
                    } else if registered {
                        eprintln!("golf: ignoring registered model {entry}: {error}");
                    } else {
                        return Err(error);
                    }
                }
            }
        }
        let reports_base = config
            .reports
            .as_deref()
            .unwrap_or(Path::new("build/reports"));
        let roots = config
            .analyses
            .into_iter()
            .map(|(name, path)| (path, name))
            .collect::<BTreeMap<_, _>>();
        let mut reports =
            reports::discover(&root, reports_base, &roots, &mut fingerprints, &sources)?;
        for (path, name) in roots {
            if !reports.contains_key(&name) && path.join("manifest.json").is_file() {
                let report =
                    reports::catalog_entry(&path, &root, &name, &mut fingerprints, &sources);
                reports.insert(name, report);
            }
        }
        let reports_base = canonical_output(&root, reports_base, 0)?;
        for (name, path) in explicit_outputs(&root, "analyse")? {
            let folder = root.join(path);
            if !folder.join("manifest.json").is_file() {
                continue;
            }
            let folder = folder.canonicalize()?;
            if folder.starts_with(&root)
                && !folder.starts_with(&reports_base)
                && !reports.contains_key(&name)
            {
                let report =
                    reports::catalog_entry(&folder, &root, &name, &mut fingerprints, &sources);
                reports.insert(name, report);
            }
        }
        Ok(Some(Self {
            reports,
            default: config.default,
            models,
            incompatible,
        }))
    }

    pub(crate) fn overlay_files(&self) -> impl Iterator<Item = (&str, &str, &Path)> {
        self.reports.iter().flat_map(|(report, value)| {
            value.overlays.iter().map(move |(name, overlay)| {
                (report.as_str(), name.as_str(), overlay.file.as_path())
            })
        })
    }

    pub(crate) fn assets(&self) -> impl Iterator<Item = (&str, Geometry<'_>)> {
        self.models
            .values()
            .map(|m| (m.geometry.as_str(), Geometry(GeometrySource::Model(m))))
            .chain(
                self.reports
                    .values()
                    .flat_map(|r| r.overlays.values())
                    .map(|o| {
                        (
                            o.geometry.as_str(),
                            Geometry(GeometrySource::Overlay(&o.file)),
                        )
                    }),
            )
    }

    pub(crate) fn geometry(&self, path: &str) -> io::Result<fs::File> {
        let max_bytes = if path.starts_with(MODEL_GEOMETRY_PREFIX) {
            crate::live::site_push::MAX_FILE_BYTES
        } else {
            u64::MAX
        };
        self.assets()
            .find_map(|(url, asset)| (url.strip_prefix('/') == Some(path)).then_some(asset))
            .ok_or_else(|| {
                if let Some(stale) = path
                    .strip_prefix(MODEL_GEOMETRY_PREFIX)
                    .and_then(|name| name.strip_suffix(".golf-transfer"))
                    .and_then(|fingerprint| self.incompatible.get(fingerprint))
                {
                    io::Error::new(io::ErrorKind::InvalidData, stale.clone())
                } else {
                    io::Error::new(io::ErrorKind::NotFound, "Unknown project geometry")
                }
            })?
            .open(max_bytes)
            .map(|asset| asset.file)
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;

    pub(crate) fn box_group(name: &str) -> api::AssemblyModel {
        let mut part = api::Part::cuboid(1., 2., 3., None).expect("fixture box");
        part.set_name("box").expect("name box");
        api::AssemblyModel {
            parts: vec![Arc::new(part)],
            layout: golf::transfer::AssemblyLayout {
                occurrence_id: Default::default(),
                name: "model".into(),
                assemblies: vec![golf::transfer::AssemblyDefinition {
                    occurrence_id: Default::default(),
                    name: name.into(),
                    children: vec![golf::transfer::PlacementRecord {
                        occurrence_id: Default::default(),
                        target: golf::transfer::Definition::Part(0),
                        name: None,
                        colour: None,
                        location: Default::default(),
                        bodies: None,
                    }],
                }],
                roots: vec![golf::transfer::PlacementRecord {
                    occurrence_id: Default::default(),
                    target: golf::transfer::Definition::Assembly(0),
                    name: None,
                    colour: None,
                    location: Default::default(),
                    bodies: None,
                }],
            },
        }
    }

    pub(crate) fn save(folder: &Path, group: &api::AssemblyModel, private: &[u8]) -> String {
        let snapshot = group.pickle_bytes().expect("serialize group");
        let build = snapshot_build().expect("fixture build");
        let frame = golf_pickle::compress(&snapshot, build).expect("compress group");
        let mut pickle = PICKLE_PREFIX.to_vec();
        pickle.extend((frame.len() as u64).to_le_bytes());
        pickle.extend(&frame);
        pickle.push(BINBYTES8);
        pickle.extend((private.len() as u64).to_le_bytes());
        pickle.extend(private);
        pickle.extend(PICKLE_SUFFIX);
        let fingerprint = crate::live::site_push::sha256_hex(&pickle);
        fs::create_dir_all(folder.join("payloads")).expect("model payload folder");
        fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(folder.join(".lock"))
            .expect("model lock");
        fs::write(
            folder.join(format!("payloads/{fingerprint}.pickle")),
            &pickle,
        )
        .expect("model payload");
        fs::write(
            folder.join("manifest.json"),
            json!({
                "schema": MODEL_SCHEMA,
                "pickle_protocol": 5,
                "golf_protocol": golf_live_protocol::PROTOCOL_VERSION.trim(),
                "build_id": build,
                "fingerprint": fingerprint,
                "payloads": {"python": fingerprint},
                "snapshot": {"offset": SNAPSHOT_OFFSET, "length": frame.len()},
            })
            .to_string(),
        )
        .expect("model manifest");
        fingerprint
    }

    pub(crate) fn expected_transfer(group: &api::AssemblyModel) -> Vec<u8> {
        let saved = group
            .pickle_bytes()
            .expect("serialize the expected geometry");
        let group =
            api::AssemblyModel::from_pickle_bytes(&saved).expect("restore the expected geometry");
        public_transfer(&group).expect("export the expected geometry")
    }

    pub(crate) fn configure(root: &Path) {
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\ndefault='stand'\n[tool.golf.models]\nstand='build/stand'",
        )
        .expect("configuration");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_two_catalog_exposes_requested_geometry_and_keeps_recipe_only_report_inputs_current() {
        use serde_json::json;

        let root = tempfile::tempdir().expect("project");
        let root = root.path();
        fs::write(
            root.join("pyproject.toml"),
            r#"
[tool.golf]
schema = 2
default = "machine"
[tool.golf.models.machine]
entry = "machine:build"
[tool.golf.models.frame]
entry = "frame:build"
[tool.golf.models.bracket]
entry = "bracket:build"
[tool.golf.analyses.review]
entry = "checks:analyse"
output = "build/reports/renamed/review"
"#,
        )
        .expect("named configuration");
        let save = |name, requested, retained| {
            let folder = root.join("build").join(name);
            let id = fixture::save(&folder, &fixture::box_group(name), b"private metadata");
            let mut manifest = manifest_value(&folder).expect("read fixture manifest");
            manifest["build_record"] = json!({"requested": requested, "retained": retained});
            fs::write(folder.join("manifest.json"), manifest.to_string())
                .expect("record retention");
            id
        };
        let machine = save("machine", true, true);
        let frame = save("frame", false, true);
        let bracket = save("bracket", false, false);
        // An interruption can leave bytes after the manifest commits their eviction.
        let bracket_folder = root.join("build/bracket");
        let bracket_path = bracket_folder.join(format!("payloads/{bracket}.pickle"));
        assert!(bracket_path.is_file());

        let report = root.join("build/reports/renamed/review");
        let generation = "1".repeat(32);
        let files = report.join("generations").join(&generation);
        fs::create_dir_all(&files).expect("report generation");
        fs::write(report.join(".lock"), "").expect("report lock");
        fs::write(files.join("report.json"), b"42").expect("report summary");
        fs::write(files.join("overlay-0.golf-transfer"), b"machine overlay").expect("overlay");
        fs::write(
            report.join("manifest.json"),
            json!({
                "format": "golf-report",
                "schema": 1,
                "attempt": {"status": "complete"},
                "published": {
                    "id": generation,
                    "provenance": {
                        "inputs": {"machine": machine, "frame": frame, "bracket": bracket},
                        "input_paths": {
                            "machine": "build/machine",
                            "frame": "build/frame",
                            "bracket": "build/bracket",
                        },
                        "command": "golf analyse review",
                    },
                    "overlays": {
                        "machine": {"file": "overlay-0.golf-transfer", "model": "machine", "fingerprint": machine},
                    },
                },
            })
            .to_string(),
        )
        .expect("report manifest");
        let check_catalog = || {
            let catalog = Catalog::read(root).expect("read catalog").expect("project");
            assert_eq!(
                catalog.fingerprints(),
                BTreeMap::from([("machine", machine.as_str())])
            );
            let report = serde_json::to_value(&catalog).expect("serializable catalog");
            assert_eq!(
                report["reports"]
                    .as_object()
                    .expect("reports")
                    .keys()
                    .collect::<Vec<_>>(),
                ["review"]
            );
            assert_eq!(report["reports"]["review"]["summary"], 42);
            assert_eq!(report["reports"]["review"]["stale_inputs"], json!([]));
            assert_eq!(
                report["reports"]["review"]["overlays"]["machine"]["fingerprint"],
                machine
            );
            for fingerprint in [&frame, &bracket] {
                let url = format!("{MODEL_GEOMETRY_PREFIX}{fingerprint}.golf-transfer");
                assert_eq!(
                    catalog.geometry(&url).expect_err("private geometry").kind(),
                    io::ErrorKind::NotFound
                );
            }
        };
        check_catalog();
        let error = SavedModel::read(root, Some(Path::new("bracket")))
            .err()
            .expect("recipe-only model cannot be loaded");
        assert!(
            error
                .to_string()
                .contains("Intermediate model payload was not retained")
        );
        fs::remove_file(bracket_path).expect("complete interrupted cleanup");
        check_catalog();
    }

    #[cfg(unix)]
    #[test]
    fn schema_two_resolves_custom_named_outputs_and_detects_alias_overlap_before_building() {
        let root = tempfile::tempdir().expect("project");
        let root = root.path();
        fs::create_dir(root.join("output")).expect("output parent");
        std::os::unix::fs::symlink(root.join("output"), root.join("alias")).expect("output alias");
        let config = r#"
[tool.golf]
schema = 2
default = "machine"
[tool.golf.models.machine]
entry = "machine:build"
output = "alias/future/machine"
"#;
        fs::write(root.join("pyproject.toml"), config).expect("named project");
        assert_eq!(
            model_folder(root, Some(Path::new("machine"))).expect("resolve configured output"),
            root.canonicalize()
                .expect("canonical project")
                .join("output/future/machine"),
        );
        fs::write(
            root.join("pyproject.toml"),
            format!(
                "{config}
[tool.golf.analyses.check]
entry='check:analyse'
output='output/future'"
            ),
        )
        .expect("overlapping project");
        let error = configuration(root)
            .err()
            .expect("reject overlapping named outputs");
        assert!(
            error
                .to_string()
                .contains("overlapping or out-of-project output")
        );
    }

    #[test]
    fn snapshot_captures_previous_payload_and_keeps_its_runtime_identity() {
        use serde_json::json;

        let root = tempfile::tempdir().expect("project");
        let root = root.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\nschema=2\nsrc='.'\ndefault='stand'\n[tool.golf.models.stand]\nentry='stand:build'",
        )
        .expect("named configuration");
        let working = root.join("build/stand");
        let old = fixture::save(&working, &fixture::box_group("old"), b"original state");
        for name in ["com0", "LPT0", "-leading"] {
            let error = snapshot(root, "stand", None, Some(name), false)
                .expect_err("reject the name before publishing a snapshot");
            assert!(
                error.to_string().contains("portable snapshot name"),
                "{error:#}"
            );
        }
        let reply =
            snapshot(root, "stand", None, Some("_accepted-1"), false).expect("capture saved model");
        assert_eq!(reply["snapshot"], "snapshot:_accepted-1");
        assert_eq!(reply["fingerprint"], old);
        assert_eq!(
            snapshot(root, "list", None, None, false).expect("list snapshots"),
            json!({"snapshots": ["_accepted-1"]}),
        );
        let hash = crate::pick_png::model_hash("stand");
        assert_eq!(
            pick::find(root, &hash, &old).expect("prefer live").0,
            "stand"
        );
        let replacement = fixture::save(&working, &fixture::box_group("new"), b"new state");
        assert_eq!(
            pick::find(root, &hash, &old).expect("historical").0,
            "snapshot:_accepted-1"
        );
        let selected = Some(Path::new("snapshot:_accepted-1"));
        assert_eq!(
            SavedModel::read(root, selected)
                .expect("read frozen model")
                .fingerprint,
            old
        );
        snapshot(root, "stand", None, Some("_accepted-1"), true)
            .expect("explicit snapshot replacement");
        assert!(pick::find(root, &hash, &old).is_err());
        assert_eq!(
            SavedModel::read(root, selected)
                .expect("read replacement")
                .fingerprint,
            replacement
        );

        let frozen = root.join("build/snapshots/_accepted-1");
        let other_build = if snapshot_build() == Some("ffffffffffffffffffffffffffffffff") {
            "0".repeat(32)
        } else {
            "f".repeat(32)
        };
        let mut manifest = manifest_value(&frozen).expect("read snapshot manifest");
        assert_eq!(manifest["source_target"], "stand");
        manifest["build_id"] = json!(other_build);
        fs::write(frozen.join("manifest.json"), manifest.to_string())
            .expect("set historical runtime");
        let result = SavedModel::read(root, selected)
            .err()
            .expect("historical runtime required");
        let message = result.to_string();
        assert!(message.contains(&other_build), "{message}");
        assert!(!message.contains("Run golf build"), "{message}");
        assert_eq!(
            snapshot(root, "remove", Some("_accepted-1"), None, false).expect("remove snapshot"),
            json!({"removed": "_accepted-1"})
        );
        assert_eq!(
            snapshot(root, "list", None, None, false).expect("list after removal"),
            json!({"snapshots": []})
        );
        assert_eq!(
            SavedModel::read(root, None)
                .expect("working model unaffected")
                .fingerprint,
            replacement
        );
    }

    #[test]
    fn catalog_reads_identity_without_opening_or_meshing_the_snapshot() {
        let root = tempfile::tempdir().expect("project");
        fixture::configure(root.path());
        let model = root.path().join("build/stand");
        let group = fixture::box_group("stand");
        let fingerprint = fixture::save(&model, &group, b"private metadata");
        let payload = model.join(format!("payloads/{fingerprint}.pickle"));
        let mut bytes = fs::read(&payload).expect("pickle bytes");
        let digest_byte = bytes.len() - PICKLE_SUFFIX.len() - 1;
        bytes[digest_byte] ^= 1;
        fs::write(&payload, bytes).expect("corrupt only the private pickle bytes");

        let catalog = Catalog::read(root.path())
            .expect("catalog must not read the corrupt contents")
            .expect("configured project");
        assert_eq!(catalog.fingerprints()["stand"], fingerprint);
        let value = serde_json::to_value(&catalog).expect("serialize catalog");
        let url = format!("/{MODEL_GEOMETRY_PREFIX}{fingerprint}.golf-transfer");
        assert_eq!(
            value["models"]["stand"],
            serde_json::json!({"fingerprint":fingerprint, "geometry":url}),
        );
        let error = catalog
            .geometry(&url[1..])
            .expect_err("check the full pickle digest");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(
            error
                .to_string()
                .contains("Cannot export saved model 'stand' geometry. Corrupt Golf model payload"),
            "{error}"
        );

        drop(catalog);
        fixture::save(&model, &group, b"private metadata");
        let mut public = Vec::new();
        Catalog::read(root.path())
            .expect("read restored catalog")
            .expect("configured project")
            .geometry(&url[1..])
            .expect("generate public transfer")
            .read_to_end(&mut public)
            .expect("read public transfer");
        assert_eq!(public, fixture::expected_transfer(&group));
        assert_eq!(
            fs::read_dir(model.join("payloads"))
                .expect("payloads")
                .count(),
            1
        );
    }

    #[test]
    fn incompatible_models_do_not_hide_current_geometry_or_report_results() {
        use serde_json::json;

        let root = tempfile::tempdir().expect("project");
        let root = root.path();
        fs::write(
            root.join("pyproject.toml"),
            "[tool.golf]\ndefault='previous'\n[tool.golf.models]\nprevious='build/previous'\nstand='build/stand'\nlegacy='build/legacy'",
        )
        .expect("configuration");
        let current_group = fixture::box_group("stand");
        let current = fixture::save(&root.join("build/stand"), &current_group, b"current");
        let previous_folder = root.join("build/previous");
        let previous = fixture::save(
            &previous_folder,
            &fixture::box_group("previous"),
            b"previous",
        );
        let path = previous_folder.join("manifest.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).expect("previous manifest")).expect("JSON");
        let other_build = if snapshot_build() == Some("ffffffffffffffffffffffffffffffff") {
            "0".repeat(32)
        } else {
            "f".repeat(32)
        };
        manifest["build_id"] = json!(other_build);
        fs::write(path, manifest.to_string()).expect("mark previous distribution");

        let legacy_folder = root.join("build/legacy");
        fs::create_dir_all(&legacy_folder).expect("legacy folder");
        fs::write(legacy_folder.join(".lock"), "").expect("legacy lock");
        fs::write(
            legacy_folder.join("manifest.json"),
            json!({
                "schema": 1,
                "fingerprint": "a".repeat(64),
                "payloads": {"python": "b".repeat(64), "geometry": "c".repeat(64)},
            })
            .to_string(),
        )
        .expect("legacy manifest");

        let report = root.join("build/reports/check");
        let generation = "1".repeat(32);
        let files = report.join("generations").join(&generation);
        fs::create_dir_all(&files).expect("report generation");
        fs::write(report.join(".lock"), "").expect("report lock");
        fs::write(files.join("report.json"), b"42").expect("report summary");
        fs::write(files.join("overlay-0.golf-transfer"), b"stand overlay")
            .expect("current overlay");
        fs::write(
            report.join("manifest.json"),
            json!({
                "format": "golf-report",
                "schema": 1,
                "attempt": {"status": "complete"},
                "published": {
                    "id": generation,
                    "provenance": {
                        "inputs": {"stand": current, "previous": previous},
                        "input_paths": {"stand": "build/stand", "previous": "build/previous"},
                        "command": "golf analyse",
                    },
                    "overlays": {
                        "stand": {"file": "overlay-0.golf-transfer", "model": "stand", "fingerprint": current},
                        "previous": {"file": "overlay-1.golf-transfer", "model": "previous", "fingerprint": previous},
                    },
                },
            })
            .to_string(),
        )
        .expect("report manifest");

        let catalog = Catalog::read(root)
            .expect("read catalog")
            .expect("configured project");
        assert_eq!(
            catalog.fingerprints(),
            BTreeMap::from([("stand", current.as_str())])
        );
        let output = serde_json::to_value(&catalog).expect("catalog JSON");
        let report = &output["reports"]["check"];
        assert_eq!(report["summary"], 42);
        assert_eq!(report["stale_inputs"], json!(["previous"]));
        assert_eq!(
            report["overlays"]
                .as_object()
                .expect("report overlays")
                .keys()
                .collect::<Vec<_>>(),
            ["stand"],
        );
        let mut bytes = Vec::new();
        catalog
            .geometry(&format!("{MODEL_GEOMETRY_PREFIX}{current}.golf-transfer"))
            .expect("download current model")
            .read_to_end(&mut bytes)
            .expect("read transfer");
        assert_eq!(bytes, fixture::expected_transfer(&current_group));
        let stale_download = catalog
            .geometry(&format!("{MODEL_GEOMETRY_PREFIX}{previous}.golf-transfer"))
            .expect_err("outdated model cannot be downloaded");
        assert!(stale_download.to_string().contains("Run golf build again"));
        for folder in [&previous_folder, &legacy_folder] {
            let error = SavedModel::read(root, Some(folder))
                .err()
                .expect("outdated model");
            assert!(
                error.to_string().contains("Run golf build again"),
                "{error:#}"
            );
        }
    }

    #[test]
    fn cached_transfer_does_not_wait_for_another_cold_conversion() {
        use std::sync::mpsc;
        use std::time::Duration;

        const WAIT_FOR_REQUEST: Duration = Duration::from_secs(10);
        let generated = || -> io::Result<(fs::File, String)> {
            let mut file = tempfile::tempfile()?;
            file.write_all(b"geometry")?;
            file.rewind()?;
            Ok((file, "digest".to_owned()))
        };
        let store = TransferStore::default();
        assert!(matches!(
            store
                .transfer("warm", u64::MAX, generated)
                .expect("cache geometry"),
            Transfer::Generated(..)
        ));
        std::thread::scope(|scope| {
            let (started, running) = mpsc::channel();
            let (release, wait) = mpsc::channel();
            let store = &store;
            let cold = scope.spawn(move || {
                store.transfer("cold", u64::MAX, || {
                    started.send(()).expect("cold generation started");
                    wait.recv().expect("release cold generation");
                    generated()
                })
            });
            running
                .recv_timeout(WAIT_FOR_REQUEST)
                .expect("cold generation is active");
            let (result, received) = mpsc::channel();
            scope.spawn(move || {
                let warm = store.transfer("warm", u64::MAX, || panic!("warm geometry regenerated"));
                result.send(warm).expect("warm request observer");
            });
            let warm = received.recv_timeout(WAIT_FOR_REQUEST);
            release.send(()).expect("unblock cold generation");
            assert!(matches!(
                warm.expect("warm request does not wait for cold generation")
                    .expect("warm geometry"),
                Transfer::Kept(_)
            ));
            assert!(matches!(
                cold.join()
                    .expect("cold request completed")
                    .expect("cold geometry"),
                Transfer::Generated(..)
            ));
        });
    }

    #[test]
    fn model_publication_limits_both_first_export_and_reused_transfer() {
        let root = tempfile::tempdir().expect("project");
        fixture::configure(root.path());
        let folder = root.path().join("build/stand");
        let group = fixture::box_group("stand");
        let fingerprint = fixture::save(&folder, &group, b"publication limits");
        let catalog = Catalog::read(root.path())
            .expect("load catalog")
            .expect("configured project");
        let open = |budget| {
            catalog
                .assets()
                .next()
                .expect("a model")
                .1
                .open(budget)
                .map(|opened| opened.file)
        };
        let expected = fixture::expected_transfer(&group);
        let max = expected.len() as u64;
        assert_eq!(
            open(max - 1).expect_err("limited first export").kind(),
            io::ErrorKind::FileTooLarge
        );
        let mut actual = Vec::new();
        open(max)
            .expect("the transfer fits the exact limit")
            .read_to_end(&mut actual)
            .expect("read transfer");
        assert_eq!(actual, expected);
        assert_eq!(
            open(max - 1).expect_err("limited cached export").kind(),
            io::ErrorKind::FileTooLarge
        );
        let payload = folder.join(format!("payloads/{fingerprint}.pickle"));
        let mut pickle = fs::read(&payload).expect("payload");
        let private_end = pickle.len() - PICKLE_SUFFIX.len() - 1;
        pickle[private_end] ^= 1;
        fs::write(payload, pickle).expect("damage the private metadata");
        assert!(
            open(max)
                .expect_err("cache reuse rechecks the private payload digest")
                .to_string()
                .contains("Corrupt Golf model payload")
        );
    }

    #[test]
    fn public_geometry_refuses_a_shifted_snapshot_range() {
        let root = tempfile::tempdir().expect("project");
        fixture::configure(root.path());
        let folder = root.path().join("build/stand");
        fixture::save(&folder, &fixture::box_group("stand"), b"private metadata");
        let path = folder.join("manifest.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).expect("model manifest")).expect("JSON");
        value["snapshot"]["offset"] = serde_json::json!(SNAPSHOT_OFFSET + 1);
        fs::write(path, value.to_string()).expect("shift offset");
        let error = Catalog::read(root.path()).err().expect("invalid range");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn catalog_readers_pin_payloads_without_blocking_model_publication() {
        let root = tempfile::tempdir().expect("project");
        fs::write(
            root.path().join("pyproject.toml"),
            "[tool.golf]\ndefault='stand'\n[tool.golf.models]\nstand='build/stand'",
        )
        .expect("configuration");
        let model = root.path().join("build/stand");
        let report = root.path().join("build/reports/measurements");
        fs::create_dir_all(model.join("payloads")).expect("model payload folder");
        fs::create_dir_all(&report).expect("report folder");
        let model_writer = fs::File::create(model.join(".lock")).expect("model lock");
        let report_writer = fs::File::create(report.join(".lock")).expect("report lock");
        let fingerprint = fixture::save(&model, &fixture::box_group("stand"), b"private");
        fs::write(
            report.join("manifest.json"),
            serde_json::json!({
                "format":"golf-report", "schema":1, "attempt":{"status":"running"}, "published":null
            })
            .to_string(),
        )
        .expect("report manifest");
        let read = || {
            Catalog::read(root.path())
                .expect("read catalog")
                .expect("configured project")
        };
        let generation = "1".repeat(32);
        let files = report.join("generations").join(&generation);
        fs::create_dir_all(&files).expect("generation");
        fs::write(files.join("report.json"), b"42").expect("committed summary");
        fs::write(report.join("report.json"), b"0").expect("previous stable summary");
        fs::write(report.join(".summary-pending"), &generation).expect("interrupted commit");
        fs::write(report.join("manifest.json"), serde_json::json!({
            "format":"golf-report", "schema":1, "attempt":{"status":"complete"},
            "published":{"id":generation, "provenance":{"inputs":{},"input_paths":{},"command":"golf analyse"},
                "overlays":{}}
        }).to_string()).expect("committed manifest");
        let outputs = root.path().join(".golf/outputs/build");
        fs::create_dir_all(&outputs).expect("registrations");
        fs::write(outputs.join("malformed.json"), "{").expect("damaged registration");
        fs::write(outputs.join("broken.json"), r#""build/broken""#).expect("variant registration");
        let broken = root.path().join("build/broken");
        fs::create_dir_all(&broken).expect("variant");
        fs::write(broken.join(".lock"), "").expect("variant lock");
        fs::write(broken.join("manifest.json"), "{").expect("damaged variant");
        let first = read();
        assert_eq!(
            fs::read(report.join("report.json")).expect("recovered summary"),
            b"42"
        );
        assert!(!report.join(".summary-pending").exists());
        assert_eq!(first.models.keys().collect::<Vec<_>>(), ["stand"]);
        let second = read();
        model_writer.try_lock().expect("model can be replaced");
        fs::remove_file(model.join(format!("payloads/{fingerprint}.pickle")))
            .expect("writer can retire the earlier payload");
        let geometry = format!("{MODEL_GEOMETRY_PREFIX}{fingerprint}.golf-transfer");
        for reader in [first, second] {
            assert!(matches!(
                report_writer.try_lock(),
                Err(fs::TryLockError::WouldBlock)
            ));
            assert!(
                reader.geometry(&geometry).is_ok(),
                "earlier payload still readable"
            );
            drop(reader);
        }
        report_writer.try_lock().expect("report can be replaced");
    }
}
