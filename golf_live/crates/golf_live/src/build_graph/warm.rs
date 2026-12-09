/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::fs::File;
use std::io;
use std::io::Read;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::Instant;

use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;

use super::Request;
use crate::ModelFunction;
use crate::build_id;
use crate::project_python;
use crate::source_version;

const MODEL_SCHEMA: u64 = 3;
const PICKLE_PROTOCOL: u64 = 5;

#[derive(Deserialize)]
struct Probe {
    name: String,
    targets: BTreeMap<String, Target>,
    checks: BTreeMap<String, Option<String>>,
    python: [u64; 2],
    snapshots: PathBuf,
}

#[derive(Deserialize)]
struct Target {
    folder: PathBuf,
    recipe: Value,
}

pub(super) fn run(request: &Request<'_>, args: &ModelFunction) -> Option<Value> {
    let root = request.root;
    let lock_path = root.join(".golf/project-commit");
    if !matches!(request.operation, "build" | "analyse")
        || args.entry.as_ref().is_some_and(|entry| entry.contains(':'))
        || !args.models.is_empty()
        || !args.params.is_empty()
        || args.out.is_some()
        || !regular_file(&lock_path)
    {
        return None;
    }

    let build = build_id::own()?;
    let protocol = golf_live_protocol::PROTOCOL_VERSION;
    let source = source_version();
    let mut command = project_python("golf_live_worker.targets");
    command
        .arg(root)
        .arg(request.operation)
        .arg(args.entry.as_deref().unwrap_or_default())
        .arg(build)
        .arg(protocol)
        .arg(source.unwrap_or_default())
        .stderr(std::process::Stdio::null());
    let clock = Clock {
        start: request.start,
        limit: request.settings.limit(golf_live_protocol::Phase::Script),
    };
    let mut checked = None;
    let stable = request
        .process(command, args, true, |sample| {
            let probe: Probe = serde_json::from_value(sample)?;
            let mut read = WarmRead {
                clock,
                root,
                probe: &probe,
                build,
                operation: request.operation,
                manifests: BTreeMap::new(),
                fingerprints: BTreeMap::new(),
                active: BTreeSet::new(),
                trace: BTreeMap::new(),
                observations: Vec::new(),
            };
            if let Some(mut reply) = read.resolve(&probe.name, true) {
                reply["targets"] = json!(read.trace);
                reply["planner"] = json!("native");
                checked = Some((read.manifests, read.observations, probe.checks, reply));
                Ok(true)
            } else {
                Ok(false)
            }
        })
        .ok()?;
    if stable != true {
        return None;
    }
    let (manifests, observations, checks, reply) = checked?;
    if !observations
        .iter()
        .all(|record| observed(clock, root, record))
    {
        return None;
    }

    let lock = File::open(lock_path).ok()?;
    lock.try_lock_shared().ok()?;
    (unchanged(clock, root, &manifests, &checks) && !clock.exceeded()).then_some(reply)
}

fn unchanged(
    clock: Clock,
    root: &Path,
    manifests: &BTreeMap<PathBuf, Vec<u8>>,
    checks: &BTreeMap<String, Option<String>>,
) -> bool {
    manifests
        .iter()
        .all(|(path, before)| clock.read(path).is_some_and(|current| current == *before))
        && checks.iter().all(|(path, sum)| {
            let path = root.join(path);
            match sum {
                Some(sum) => clock.checksum(&path).as_ref() == Some(sum),
                None => path.try_exists().is_ok_and(|exists| !exists),
            }
        })
}

struct WarmRead<'a> {
    clock: Clock,
    root: &'a Path,
    probe: &'a Probe,
    build: &'a str,
    operation: &'a str,
    manifests: BTreeMap<PathBuf, Vec<u8>>,
    fingerprints: BTreeMap<String, String>,
    active: BTreeSet<String>,
    trace: BTreeMap<String, Value>,
    observations: Vec<Value>,
}

impl WarmRead<'_> {
    fn read_manifest(&mut self, folder: &Path) -> Option<Value> {
        let path = folder.join("manifest.json");
        if !regular_file(&path) {
            return None;
        }
        let data = self.clock.read(&path)?;
        let state = serde_json::from_slice(&data).ok()?;
        self.manifests.insert(path, data);
        Some(state)
    }

    fn model(&self, folder: &Path, state: &Value, retained: bool) -> Option<String> {
        let fingerprint = state["fingerprint"].as_str()?;
        if state["schema"] != MODEL_SCHEMA
            || state["build_id"] != self.build
            || state["golf_protocol"] != golf_live_protocol::PROTOCOL_VERSION
            || state["pickle_protocol"] != PICKLE_PROTOCOL
            || state["python_version"] != json!(self.probe.python)
            || !hex(fingerprint, 64)
            || state["payloads"] != json!({"python": fingerprint})
        {
            return None;
        }
        if retained {
            let payloads = folder.join("payloads");
            let payload = payloads.join(format!("{fingerprint}.pickle"));
            if !fs::symlink_metadata(&payloads).is_ok_and(|m| m.is_dir())
                || !regular_file(&payload)
                || self.clock.checksum(&payload).as_deref() != Some(fingerprint)
            {
                return None;
            }
        }
        Some(fingerprint.to_owned())
    }

    fn resolve(&mut self, name: &str, requested: bool) -> Option<Value> {
        if !requested && self.fingerprints.contains_key(name) {
            return Some(Value::Null);
        }
        if let Some(name) = name.strip_prefix("snapshot:") {
            let folder = self.probe.snapshots.join(name);
            let state = self.read_manifest(&folder)?;
            if state["kind"] != "snapshot" {
                return None;
            }
            let fingerprint = self.model(&folder, &state, true)?;
            self.fingerprints
                .insert(format!("snapshot:{name}"), fingerprint);
            return Some(Value::Null);
        }
        if !self.active.insert(name.to_owned()) {
            return None;
        }
        let target = self.probe.targets.get(name)?;
        let mut recipe = target.recipe.clone();
        let inputs = recipe["bindings"]
            .as_object()?
            .into_iter()
            .map(|(arg, child)| {
                let child = child.as_str()?;
                self.resolve(child, false)?;
                Some((arg.clone(), self.fingerprints.get(child)?.clone()))
            })
            .collect::<Option<BTreeMap<_, _>>>()?;
        recipe["inputs"] = json!(inputs);
        let state = self.read_manifest(&target.folder)?;
        let record = &state["build_record"];
        if record["version"] != 1
            || record["recipe"] != recipe
            || record.get("volatile")? != &Value::Null
            || recipe["policy"] == "volatile"
            || (requested && record["requested"] != true)
            || !observed(self.clock, self.root, &record["observed"])
        {
            return None;
        }
        self.observations.push(record["observed"].clone());
        let reply = if requested && self.operation == "analyse" {
            let (path, summary) = report(self.clock, &target.folder, &state, record)?;
            json!({"report": path, "result": summary, "inputs": inputs})
        } else {
            let retained = record["retained"].as_bool()?;
            let fingerprint = self.model(&target.folder, &state, retained)?;
            if requested && !retained {
                return None;
            }
            let reply =
                json!({"model": target.folder, "artifact": name, "fingerprint": fingerprint});
            self.fingerprints.insert(name.to_owned(), fingerprint);
            reply
        };
        self.active.remove(name);
        self.trace.insert(name.to_owned(), json!({
            "status": "hit", "reason": "inputs match", "retention": record["retention"], "bytes": record["bytes"],
        }));
        Some(reply)
    }
}

fn report(clock: Clock, folder: &Path, state: &Value, record: &Value) -> Option<(PathBuf, Value)> {
    if state["format"] != "golf-report"
        || state["attempt"]["status"] != "complete"
        || state["schema"] != 1
    {
        return None;
    }
    let id = state["published"]["id"].as_str()?;
    if !hex(id, 32) {
        return None;
    }
    let generation = folder.join("generations").join(id);
    let files = record["report_files"].as_object()?;
    for (path, sum) in files {
        let relative = Path::new(path);
        if relative
            .components()
            .any(|item| !matches!(item, Component::Normal(_)))
            || clock.checksum(&generation.join(relative)).as_deref() != Some(sum.as_str()?)
        {
            return None;
        }
    }
    let summary = folder.join("report.json");
    let bytes = clock.read(&summary)?;
    if format!("{:x}", Sha256::digest(&bytes)) != files.get("report.json")?.as_str()? {
        return None;
    }
    Some((summary, serde_json::from_slice(&bytes).ok()?))
}

fn observed(clock: Clock, root: &Path, value: &Value) -> bool {
    let (Some(sources), Some(assets)) = (value["sources"].as_object(), value["assets"].as_object())
    else {
        return false;
    };
    sources.values().all(|record| {
        record[0]
            .as_str()
            .zip(record[1].as_str())
            .is_some_and(|(path, sum)| clock.checksum(&root.join(path)).as_deref() == Some(sum))
    }) && assets.iter().all(|(path, sum)| {
        sum.as_str()
            .is_some_and(|sum| clock.checksum(&root.join(path)).as_deref() == Some(sum))
    }) && candidates(root, value, "search", Path::is_file)
        && candidates(root, value, "search_dirs", Path::is_dir)
}

fn candidates(root: &Path, value: &Value, key: &str, exists: fn(&Path) -> bool) -> bool {
    value.get(key).is_none_or(|checks| {
        checks.as_object().is_some_and(|checks| {
            checks.iter().all(|(path, present)| {
                present
                    .as_bool()
                    .is_some_and(|present| exists(&root.join(path)) == present)
            })
        })
    })
}

fn regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

fn hex(value: &str, n: usize) -> bool {
    value.len() == n
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Copy)]
struct Clock {
    start: Instant,
    limit: Duration,
}

impl Clock {
    fn exceeded(self) -> bool {
        self.start.elapsed() >= self.limit
    }

    fn read(self, path: &Path) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        self.file(path)?.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    fn checksum(self, path: &Path) -> Option<String> {
        let mut hash = Sha256::new();
        io::copy(&mut self.file(path)?, &mut hash).ok()?;
        Some(format!("{:x}", hash.finalize()))
    }

    fn file(self, path: &Path) -> Option<TimedFile> {
        if self.exceeded() {
            return None;
        }
        if !fs::metadata(path).ok()?.is_file() {
            return None;
        }
        Some(TimedFile {
            file: File::open(path).ok()?,
            clock: self,
        })
    }
}

struct TimedFile {
    file: File,
    clock: Clock,
}

impl Read for TimedFile {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.clock.exceeded() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.file.read(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> Clock {
        Clock {
            start: Instant::now(),
            limit: Duration::MAX,
        }
    }

    #[test]
    fn warm_snapshot_guards_include_recipe_only_manifest_replacement() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let probe = Probe {
            name: "machine".into(),
            targets: BTreeMap::new(),
            checks: BTreeMap::new(),
            python: [3, 11],
            snapshots: temp.path().join("snapshots"),
        };
        let mut request = WarmRead {
            clock: clock(),
            root: temp.path(),
            probe: &probe,
            build: "build",
            operation: "build",
            manifests: BTreeMap::new(),
            fingerprints: BTreeMap::new(),
            active: BTreeSet::new(),
            trace: BTreeMap::new(),
            observations: Vec::new(),
        };
        let path = temp.path().join("manifest.json");
        let before = json!({"build_record": {"generation": "first", "retained": false}});
        fs::write(&path, before.to_string())?;
        assert_eq!(request.read_manifest(temp.path()), Some(before));
        assert!(unchanged(
            clock(),
            temp.path(),
            &request.manifests,
            &probe.checks
        ));

        fs::write(
            &path,
            json!({"build_record": {"generation": "second", "retained": false}}).to_string(),
        )?;
        assert!(!unchanged(
            clock(),
            temp.path(),
            &request.manifests,
            &probe.checks
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn warm_traversal_rejects_observations_from_a_different_revision() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let first = root.join("old");
        let second = root.join("new");
        let revision = root.join("revision");
        let folder = root.join("output");
        for path in [&first, &second, &folder] {
            fs::create_dir(path)?;
        }
        fs::write(first.join("dimensions"), "matching dimensions")?;
        fs::write(first.join("frame.step"), "other STEP")?;
        fs::write(second.join("dimensions"), "other dimensions")?;
        fs::write(second.join("frame.step"), "matching STEP")?;
        std::os::unix::fs::symlink(&first, &revision)?;

        let clock = clock();
        let dimensions = clock.checksum(&first.join("dimensions"));
        let asset = clock.checksum(&second.join("frame.step"));
        let recipe = json!({
            "bindings": {}, "files": {"revision/dimensions": dimensions}, "policy": false,
        });
        let recorded = json!({
            "sources": {}, "assets": {"revision/frame.step": asset},
        });
        let fingerprint = "a".repeat(64);
        let probe = Probe {
            name: "frame".into(),
            targets: BTreeMap::from([(
                "frame".into(),
                Target {
                    folder: folder.clone(),
                    recipe: recipe.clone(),
                },
            )]),
            checks: BTreeMap::new(),
            python: [3, 11],
            snapshots: root.join("snapshots"),
        };
        let mut complete_recipe = recipe;
        complete_recipe["inputs"] = json!({});
        let manifest = json!({
            "schema": MODEL_SCHEMA, "build_id": "build", "golf_protocol": golf_live_protocol::PROTOCOL_VERSION,
            "pickle_protocol": PICKLE_PROTOCOL, "python_version": probe.python,
            "fingerprint": fingerprint, "payloads": {"python": fingerprint},
            "build_record": {"version": 1, "recipe": complete_recipe, "volatile": null, "retained": false,
                "observed": recorded},
        });
        fs::write(folder.join("manifest.json"), manifest.to_string())?;
        let mut request = WarmRead {
            clock,
            root,
            probe: &probe,
            build: "build",
            operation: "build",
            manifests: BTreeMap::new(),
            fingerprints: BTreeMap::new(),
            active: BTreeSet::new(),
            trace: BTreeMap::new(),
            observations: Vec::new(),
        };
        assert_eq!(clock.checksum(&revision.join("dimensions")), dimensions);
        let sampled = request.resolve("frame", false);
        assert_eq!(clock.checksum(&revision.join("dimensions")), dimensions);

        let updated = root.join("updated");
        std::os::unix::fs::symlink(&second, &updated)?;
        fs::rename(updated, &revision)?;
        assert_ne!(clock.checksum(&revision.join("dimensions")), dimensions);
        assert!(observed(clock, root, &recorded));
        assert_eq!(sampled, None);
        Ok(())
    }

    #[test]
    fn directory_appearance_invalidates_the_observed_import() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let record = json!({
            "sources": {}, "assets": {}, "search_dirs": {"src/optional": false},
        });
        assert!(observed(clock(), root.path(), &record));
        fs::create_dir_all(root.path().join("src/optional"))?;
        assert!(!observed(clock(), root.path(), &record));
        Ok(())
    }
}
