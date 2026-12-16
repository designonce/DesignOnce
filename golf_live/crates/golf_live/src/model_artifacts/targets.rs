/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `golf targets`: the project's build and analysis targets and snapshots, read from
//! `pyproject.toml` and the manifests in their outputs, without starting Python.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use anyhow::Context;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;

use super::configuration;
use super::manifest_value;

/// A target's state against its last build record.
const NEW: &str = "new";
const CHANGED: &str = "changed";
const CURRENT: &str = "current";

/// The targets as JSON: `schema`, `default` and `targets`, each with its `name`, `kind` (`model`,
/// `analysis` or `snapshot`), `default`, `entry`, `params`, `inputs`, `output`, `built` (the
/// fingerprint, or a report's publication id, and `failed` when a report's last attempt failed; or
/// `null`) and `state`: `new` (never built), `changed` (built, but something its build record
/// observed has changed since) or `current`.
pub(crate) fn listing(root: &Path) -> anyhow::Result<Value> {
    let root = root.canonicalize()?;
    let config = configuration(&root)?.context("No Golf project. Run golf init first.")?;
    let targets = read(&root)?;
    let mut states = BTreeMap::new();
    for index in 0..targets.len() {
        state(&root, &targets, index, &mut states);
    }
    let rows = targets
        .iter()
        .enumerate()
        .map(|(index, target)| {
            json!({
                "name": target.name,
                "kind": target.kind,
                "default": target.default,
                "entry": target.entry,
                "params": target.params,
                "inputs": target.inputs,
                "output": target.output,
                "built": built(target.manifest.as_ref()),
                "state": states[&index],
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "schema": if config.named { 2 } else { 1 },
        "default": config.default,
        "targets": rows,
    }))
}

/// The project's build and analysis targets and its snapshots, each with its manifest, from the
/// project at `root`, a canonical path.
pub(crate) fn read(root: &Path) -> anyhow::Result<Vec<Target>> {
    let config = configuration(root)?.context("No Golf project. Run golf init first.")?;
    let source: toml::Table = toml::from_str(&fs::read_to_string(root.join("pyproject.toml"))?)?;
    let golf = source.get("tool").and_then(|tool| tool.get("golf"));
    let mut targets = Vec::new();
    for (kind, table, outputs) in [
        ("model", "models", &config.models),
        ("analysis", "analyses", &config.analyses),
    ] {
        for (name, output) in outputs {
            if name.starts_with("snapshot:") {
                continue;
            }
            let spec = golf
                .and_then(|golf| golf.get(table))
                .and_then(|targets| targets.get(name))
                .and_then(toml::Value::as_table);
            // A schema-1 target's name is its entry.
            let entry = match spec {
                Some(spec) => spec
                    .get("entry")
                    .and_then(toml::Value::as_str)
                    .unwrap_or(name),
                None => name,
            };
            let files = spec
                .and_then(|spec| spec.get("files"))
                .and_then(toml::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(toml::Value::as_str)
                .map(str::to_owned)
                .collect();
            targets.push(Target {
                name: name.clone(),
                kind,
                default: kind == "model" && *name == config.default,
                entry: Some(entry.to_owned()),
                params: values(spec, "params"),
                inputs: values(spec, "inputs"),
                files,
                output: relative(root, output),
                manifest: manifest_value(&root.join(output)).ok(),
            });
        }
    }
    for (name, output) in &config.models {
        if let Some(snapshot) = name.strip_prefix("snapshot:") {
            targets.push(Target {
                name: snapshot.to_owned(),
                kind: "snapshot",
                default: false,
                entry: None,
                params: json!({}),
                inputs: json!({}),
                files: Vec::new(),
                output: relative(root, output),
                manifest: manifest_value(output).ok(),
            });
        }
    }
    Ok(targets)
}

pub(crate) struct Target {
    pub(crate) name: String,
    /// `model`, `analysis` or `snapshot`.
    pub(crate) kind: &'static str,
    default: bool,
    entry: Option<String>,
    params: Value,
    /// The targets it takes, by argument name.
    pub(crate) inputs: Value,
    /// The `files` entries as written, globs included.
    files: Vec<String>,
    /// Its output folder, relative to the project.
    pub(crate) output: String,
    pub(crate) manifest: Option<Value>,
}

impl Target {
    /// The name another target's `inputs` use for this one.
    fn input_name(&self) -> String {
        if self.kind == "snapshot" {
            format!("snapshot:{}", self.name)
        } else {
            self.name.clone()
        }
    }

    /// The fingerprint of its saved value, or a report's publication id.
    pub(crate) fn fingerprint(&self) -> Option<&Value> {
        let manifest = self.manifest.as_ref()?;
        manifest
            .get("fingerprint")
            .or_else(|| manifest.pointer("/published/id"))
            .filter(|value| !value.is_null())
    }

    /// The files its last build read, each with the SHA-256 it had then: the declared `files`,
    /// the CAD assets and the Python sources. Paths are relative to the project, as recorded.
    pub(crate) fn recorded(&self) -> Vec<(String, String)> {
        let Some(record) = self.manifest.as_ref().and_then(|m| m.get("build_record")) else {
            return Vec::new();
        };
        let observed = &record["observed"];
        let sources = observed["sources"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, source)| Some((source.get(0)?.as_str()?, source.get(1)?)));
        record["recipe"]["files"]
            .as_object()
            .into_iter()
            .flatten()
            .chain(observed["assets"].as_object().into_iter().flatten())
            .map(|(path, hash)| (path.as_str(), hash))
            .chain(sources)
            .filter_map(|(path, hash)| Some((path.to_owned(), hash.as_str()?.to_owned())))
            .collect()
    }

    /// Where each of its inputs is in `targets`, by argument name: `None` for an input the project
    /// does not have.
    pub(crate) fn input_positions(&self, targets: &[Target]) -> Vec<(String, Option<usize>)> {
        self.inputs
            .as_object()
            .into_iter()
            .flatten()
            .map(|(argument, child)| {
                let position = targets.iter().position(|other| {
                    other.kind != "analysis" && Some(other.input_name().as_str()) == child.as_str()
                });
                (argument.clone(), position)
            })
            .collect()
    }

    /// Whether its build record names `fingerprint` as the value of input `argument`.
    pub(crate) fn built_from(&self, argument: &str, fingerprint: Option<&Value>) -> bool {
        self.manifest
            .as_ref()
            .and_then(|m| m.pointer(&format!("/build_record/recipe/inputs/{argument}")))
            == fingerprint
    }
}

/// A target's state, from the checks Golf makes before it reuses a build: the recipe (entry,
/// bindings, parameters, declared files and Golf build), the Python sources and CAD assets it read,
/// the import candidates it looked for, and its inputs' fingerprints and states. Golf also checks
/// the project's file inventory and installed packages, which this does not, so `current` means
/// nothing recorded here has changed.
fn state<'a>(
    root: &Path,
    targets: &'a [Target],
    index: usize,
    states: &mut BTreeMap<usize, &'a str>,
) -> &'a str {
    if let Some(state) = states.get(&index) {
        return state;
    }
    // Golf refuses cyclic inputs; this guards the recursion for a project it would refuse.
    states.insert(index, CHANGED);
    let target = &targets[index];
    let found = if target.kind == "snapshot" {
        CURRENT
    } else if target.fingerprint().is_none() {
        NEW
    } else {
        let manifest = target
            .manifest
            .as_ref()
            .expect("a fingerprint has a manifest");
        let input_changed =
            target
                .input_positions(targets)
                .into_iter()
                .any(|(argument, position)| {
                    let Some(position) = position else {
                        return true;
                    };
                    state(root, targets, position, states) != CURRENT
                        || !target.built_from(&argument, targets[position].fingerprint())
                });
        let hash = &mut |path: &str| file_hash(&root.join(path)).ok();
        let exists = &mut |path: &str, directory: bool| {
            let path = root.join(path);
            if directory {
                path.is_dir()
            } else {
                path.is_file()
            }
        };
        if input_changed || stale(target, manifest, hash, exists).is_some() {
            CHANGED
        } else {
            CURRENT
        }
    };
    states.insert(index, found);
    found
}

/// What differs now from what a target's build record observed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stale {
    /// Its last analysis failed.
    Failed,
    /// Its entry, bindings, parameters, declared files or Golf build changed.
    Recipe,
    /// A file it read changed, or is gone.
    File(String),
    /// A module that would take the place of an import it made appeared or went.
    Search(String),
    /// Its build read something Golf cannot check, so it may have changed.
    Volatile,
}

/// What differs from what `target`'s build record in `manifest` observed, or `None`. `hash` gives
/// a file's SHA-256 now, by its recorded path, and `exists` whether a path is a file, or a folder
/// where asked. A volatile build is checked last, so that a changed file it read is named.
pub(crate) fn stale(
    target: &Target,
    manifest: &Value,
    hash: &mut dyn FnMut(&str) -> Option<String>,
    exists: &mut dyn FnMut(&str, bool) -> bool,
) -> Option<Stale> {
    if manifest.pointer("/attempt/status") == Some(&json!("failed")) {
        return Some(Stale::Failed);
    }
    // A schema-1 build keeps no record, and Golf rebuilds it on each request.
    let record = manifest.get("build_record")?;
    let recipe = &record["recipe"];
    if record["version"] != 1
        || recipe["entry"].as_str() != target.entry.as_deref()
        || recipe["bindings"] != target.inputs
        || recipe["params"] != target.params
        || crate::build_id::own()
            .is_some_and(|own| recipe.pointer("/runtime/build") != Some(&json!(own)))
    {
        return Some(Stale::Recipe);
    }
    let recorded = recipe["files"].as_object().cloned().unwrap_or_default();
    // A literal `files` entry missing from the record was added since; globs are rechecked only
    // through the files they matched.
    if target
        .files
        .iter()
        .any(|path| !path.contains(['*', '?', '[']) && !recorded.contains_key(path))
    {
        return Some(Stale::Recipe);
    }
    for (path, expected) in target.recorded() {
        if hash(&path).as_deref() != Some(expected.as_str()) {
            return Some(Stale::File(path));
        }
    }
    let observed = &record["observed"];
    for (key, directory) in [("search", false), ("search_dirs", true)] {
        for (path, present) in observed[key].as_object().into_iter().flatten() {
            if Some(exists(path, directory)) != present.as_bool() {
                return Some(Stale::Search(path.clone()));
            }
        }
    }
    let truthy =
        |value: &Value| !(value.is_null() || *value == json!(false) || *value == json!(""));
    truthy(&record["volatile"]).then_some(Stale::Volatile)
}

pub(crate) fn file_hash(path: &Path) -> io::Result<String> {
    let mut hash = sha2::Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// A target's `params` or `inputs` table, with TOML values as JSON.
fn values(spec: Option<&toml::Table>, key: &str) -> Value {
    let table = spec
        .and_then(|spec| spec.get(key))
        .and_then(toml::Value::as_table);
    Value::Object(
        table
            .into_iter()
            .flatten()
            .map(|(name, value)| {
                let value =
                    serde_json::to_value(value).unwrap_or_else(|_| json!(value.to_string()));
                (name.clone(), value)
            })
            .collect(),
    )
}

fn relative(root: &Path, output: &Path) -> String {
    output
        .strip_prefix(root)
        .unwrap_or(output)
        .to_string_lossy()
        .replace('\\', "/")
}

fn built(manifest: Option<&Value>) -> Value {
    let Some(manifest) = manifest else {
        return Value::Null;
    };
    let fingerprint = manifest
        .get("fingerprint")
        .or_else(|| manifest.pointer("/published/id"))
        .cloned()
        .unwrap_or(Value::Null);
    let failed = manifest.pointer("/attempt/status") == Some(&json!("failed"));
    if fingerprint.is_null() && !failed {
        return Value::Null;
    }
    json!({"fingerprint": fingerprint, "failed": failed})
}

const SECTIONS: [(&str, &str); 3] = [
    ("model", "Build targets: golf build <name>"),
    ("analysis", "Analysis targets: golf analyse <name>"),
    ("snapshot", "Snapshots: bind as snapshot:<name> in inputs"),
];

fn mark(target: &Value) -> &'static str {
    match target["state"].as_str() {
        Some(NEW) => "+",
        Some(CHANGED) => "~",
        _ => " ",
    }
}

fn notes(target: &Value) -> String {
    let mut notes = Vec::new();
    if target["default"] == true {
        notes.push("(*default)");
    }
    if target["built"]["failed"] == true {
        notes.push("(last run failed)");
    }
    notes.join(" ")
}

fn legend(targets: &[Value]) -> Option<&'static str> {
    let marked = |state| targets.iter().any(|target| target["state"] == state);
    match (marked(NEW), marked(CHANGED)) {
        (true, true) => Some("+ not built yet   ~ changed since its last build"),
        (true, false) => Some("+ not built yet"),
        (false, true) => Some("~ changed since its last build"),
        (false, false) => None,
    }
}

/// The listing as text: a table for each command, with a header row, `+` before a target never
/// built and `~` before one changed since its last build.
pub(crate) fn text(listing: &Value) -> String {
    let targets = listing["targets"].as_array().cloned().unwrap_or_default();
    let field = |target: &Value, key: &str| target[key].as_str().unwrap_or("").to_owned();
    let mut out = String::new();
    for (kind, heading) in SECTIONS {
        let section: Vec<_> = targets
            .iter()
            .filter(|target| target["kind"] == kind)
            .collect();
        if section.is_empty() {
            continue;
        }
        let snapshot = kind == "snapshot";
        let header: Vec<&str> = if snapshot {
            vec!["NAME", "OUTPUT"]
        } else {
            vec!["NAME", "ENTRY", "OUTPUT"]
        };
        let rows: Vec<Vec<String>> = section
            .iter()
            .map(|target| {
                let mut row = vec![field(target, "name")];
                if !snapshot {
                    row.push(field(target, "entry"));
                }
                row.push(field(target, "output"));
                row
            })
            .collect();
        let widths: Vec<usize> = (0..header.len())
            .map(|column| {
                rows.iter()
                    .map(|row| row[column].chars().count())
                    .chain([header[column].len()])
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let line = |mark: &str, cells: &[&str], note: &str| {
            let mut text = format!("{mark} ");
            for (cell, width) in cells.iter().zip(&widths) {
                text.push_str(&format!("{cell:width$}  "));
            }
            text.push_str(note);
            format!("{}\n", text.trim_end())
        };
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(heading);
        out.push('\n');
        out.push_str(&line(" ", &header, ""));
        for (target, row) in section.iter().zip(&rows) {
            let cells: Vec<&str> = row.iter().map(String::as_str).collect();
            out.push_str(&line(mark(target), &cells, &notes(target)));
            for detail in details(target) {
                out.push_str(&format!("  {:w$}  {detail}\n", "", w = widths[0]));
            }
        }
    }
    if out.is_empty() {
        return "No targets in pyproject.toml.\n".to_owned();
    }
    if let Some(legend) = legend(&targets) {
        out.push('\n');
        out.push_str(legend);
        out.push('\n');
    }
    out
}

fn details(target: &Value) -> Vec<String> {
    [("params", &target["params"]), ("inputs", &target["inputs"])]
        .into_iter()
        .filter_map(|(label, values)| {
            let values = values.as_object().filter(|values| !values.is_empty())?;
            Some(format!("{label}: {}", arguments(values)))
        })
        .collect()
}

/// The listing as dependency trees: each analysis, then each build target that no other build
/// target takes as an input, with its inputs below it.
pub(crate) fn tree(listing: &Value) -> String {
    let targets = listing["targets"].as_array().cloned().unwrap_or_default();
    let named = |name: &str| {
        targets.iter().find(|target| {
            target["kind"] != "analysis"
                && match name.strip_prefix("snapshot:") {
                    Some(snapshot) => target["kind"] == "snapshot" && target["name"] == snapshot,
                    None => target["kind"] == "model" && target["name"] == name,
                }
        })
    };
    let consumed: Vec<&str> = targets
        .iter()
        .filter(|target| target["kind"] == "model")
        .flat_map(|target| target["inputs"].as_object().into_iter().flatten())
        .filter_map(|(_, child)| child.as_str())
        .collect();
    let mut out = String::new();
    for (kind, heading) in &SECTIONS[..2] {
        let roots: Vec<_> = targets
            .iter()
            .filter(|target| {
                target["kind"] == *kind
                    && (*kind == "analysis"
                        || !consumed.contains(&target["name"].as_str().unwrap_or("")))
            })
            .collect();
        if roots.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(heading);
        out.push('\n');
        for root in roots {
            let label = format!("{}  {}", root["name"].as_str().unwrap_or(""), notes(root));
            out.push_str(&format!("{} {}\n", mark(root), label.trim_end()));
            branches(&named, root, "", &mut out, 0);
        }
    }
    if out.is_empty() {
        return "No targets in pyproject.toml.\n".to_owned();
    }
    if let Some(legend) = legend(&targets) {
        out.push('\n');
        out.push_str(legend);
        out.push('\n');
    }
    out
}

fn branches<'a>(
    named: &impl Fn(&str) -> Option<&'a Value>,
    target: &Value,
    prefix: &str,
    out: &mut String,
    depth: usize,
) {
    let inputs: Vec<_> = target["inputs"].as_object().into_iter().flatten().collect();
    for (position, (argument, child)) in inputs.iter().enumerate() {
        let last = position + 1 == inputs.len();
        let child = child.as_str().unwrap_or("");
        let found = named(child);
        let mut label = child.to_owned();
        if argument.as_str() != child {
            label.push_str(&format!(" (as {argument})"));
        }
        let mark = found.map_or("?", mark);
        out.push_str(&format!(
            "{mark} {prefix}{}{label}\n",
            if last { "└── " } else { "├── " }
        ));
        // Golf refuses cyclic inputs; the depth limit guards a project it would refuse.
        if let Some(found) = found
            && depth < 64
        {
            let deeper = format!("{prefix}{}", if last { "    " } else { "│   " });
            branches(named, found, &deeper, out, depth + 1);
        }
    }
}

fn arguments(values: &Map<String, Value>) -> String {
    values
        .iter()
        .map(|(name, value)| match value {
            Value::String(text) => format!("{name}={text}"),
            other => format!("{name}={other}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"
[tool.golf]
schema = 2
default = "machine"
[tool.golf.models.machine]
entry = "machine:build"
inputs = { frame = "frame", bracket = "bracket-thick" }
[tool.golf.models.frame]
entry = "frame:build"
output = "build/supplied/frame"
files = ["assets/frame.step"]
[tool.golf.models.bracket-thick]
entry = "bracket:build"
params = { thickness = 8, finish = "anodised" }
[tool.golf.analyses.volume]
entry = "checks:analyse"
inputs = { machine = "machine", before = "snapshot:accepted" }
"#;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        fs::write(path, text).expect("file");
    }

    fn hash(root: &Path, path: &str) -> String {
        file_hash(&root.join(path)).expect("hash")
    }

    /// A publication in `folder` whose build record matches the configuration and the files now.
    fn publish(root: &Path, folder: &str, fingerprint: &str, recipe: Value, source: &str) {
        let manifest = json!({
            "fingerprint": fingerprint,
            "build_record": {
                "version": 1,
                "recipe": recipe,
                "observed": {
                    "sources": {"module": [source, hash(root, source)]},
                    "search": {source: true, "src/shadow.py": false},
                },
            },
        });
        write(
            root,
            &format!("{folder}/manifest.json"),
            &manifest.to_string(),
        );
    }

    fn project() -> tempfile::TempDir {
        let directory = tempfile::tempdir().expect("project");
        let root = directory.path();
        write(root, "pyproject.toml", CONFIG);
        for path in [
            "src/machine.py",
            "src/frame.py",
            "src/bracket.py",
            "assets/frame.step",
        ] {
            write(root, path, path);
        }
        publish(
            root,
            "build/supplied/frame",
            &"f".repeat(64),
            json!({"entry": "frame:build", "bindings": {}, "params": {},
                   "files": {"assets/frame.step": hash(root, "assets/frame.step")}}),
            "src/frame.py",
        );
        publish(
            root,
            "build/bracket-thick",
            &"b".repeat(64),
            json!({"entry": "bracket:build", "bindings": {}, "files": {},
                   "params": {"thickness": 8, "finish": "anodised"}}),
            "src/bracket.py",
        );
        publish(
            root,
            "build/machine",
            &"a".repeat(64),
            json!({"entry": "machine:build", "params": {}, "files": {},
                   "bindings": {"frame": "frame", "bracket": "bracket-thick"},
                   "inputs": {"frame": "f".repeat(64), "bracket": "b".repeat(64)}}),
            "src/machine.py",
        );
        write(
            root,
            "build/snapshots/accepted/manifest.json",
            &json!({"fingerprint": "c".repeat(64)}).to_string(),
        );
        directory
    }

    fn states(root: &Path) -> Vec<(String, String)> {
        let listing = listing(root).expect("listing");
        listing["targets"]
            .as_array()
            .expect("targets")
            .iter()
            .map(|target| {
                (
                    target["name"].as_str().unwrap().to_owned(),
                    target["state"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected
            .iter()
            .map(|(name, state)| (name.to_string(), state.to_string()))
            .collect()
    }

    #[test]
    fn states_follow_the_build_records() {
        let directory = project();
        let root = directory.path();
        assert_eq!(
            states(root),
            pairs(&[
                ("bracket-thick", CURRENT),
                ("frame", CURRENT),
                ("machine", CURRENT),
                ("volume", NEW),
                ("accepted", CURRENT),
            ])
        );

        // A changed source changes its target and every target built from it.
        write(root, "src/bracket.py", "edited");
        assert_eq!(
            states(root),
            pairs(&[
                ("bracket-thick", CHANGED),
                ("frame", CURRENT),
                ("machine", CHANGED),
                ("volume", NEW),
                ("accepted", CURRENT),
            ])
        );
        write(root, "src/bracket.py", "src/bracket.py");

        // So do a declared file, a new module that would shadow an import, and new parameters.
        write(root, "assets/frame.step", "edited");
        assert_eq!(states(root)[1], ("frame".into(), CHANGED.into()));
        write(root, "assets/frame.step", "assets/frame.step");
        write(root, "src/shadow.py", "");
        assert_eq!(states(root)[0], ("bracket-thick".into(), CHANGED.into()));
        fs::remove_file(root.join("src/shadow.py")).expect("remove");
        write(
            root,
            "pyproject.toml",
            &CONFIG.replace("thickness = 8", "thickness = 9"),
        );
        assert_eq!(states(root)[0], ("bracket-thick".into(), CHANGED.into()));
        write(root, "pyproject.toml", CONFIG);

        // An input rebuilt since its consumer was built changes the consumer.
        let frame = root.join("build/supplied/frame/manifest.json");
        let text = fs::read_to_string(&frame).expect("manifest");
        fs::write(&frame, text.replace(&"f".repeat(64), &"e".repeat(64))).expect("manifest");
        assert_eq!(
            states(root)[1..3],
            pairs(&[("frame", CURRENT), ("machine", CHANGED)])
        );
    }

    #[test]
    fn text_lists_each_command_in_a_table() {
        let directory = project();
        let root = directory.path();
        write(root, "src/bracket.py", "edited");
        let listing = listing(root).expect("listing");
        assert_eq!(
            text(&listing),
            "\
Build targets: golf build <name>
  NAME           ENTRY          OUTPUT
~ bracket-thick  bracket:build  build/bracket-thick
                 params: finish=anodised, thickness=8
  frame          frame:build    build/supplied/frame
~ machine        machine:build  build/machine         (*default)
                 inputs: bracket=bracket-thick, frame=frame

Analysis targets: golf analyse <name>
  NAME    ENTRY           OUTPUT
+ volume  checks:analyse  build/reports/volume
          inputs: before=snapshot:accepted, machine=machine

Snapshots: bind as snapshot:<name> in inputs
  NAME      OUTPUT
  accepted  build/snapshots/accepted

+ not built yet   ~ changed since its last build
"
        );
        assert_eq!(
            tree(&listing),
            "\
Build targets: golf build <name>
~ machine  (*default)
~ ├── bracket-thick (as bracket)
  └── frame

Analysis targets: golf analyse <name>
+ volume
  ├── snapshot:accepted (as before)
~ └── machine
~     ├── bracket-thick (as bracket)
      └── frame

+ not built yet   ~ changed since its last build
"
        );
    }

    #[test]
    fn a_failed_report_shows_changed_with_a_note() {
        let directory = project();
        let root = directory.path();
        write(
            root,
            "build/reports/volume/manifest.json",
            &json!({"format": "golf-report", "published": {"id": "d".repeat(32)},
                    "attempt": {"status": "failed"}})
            .to_string(),
        );
        let text = text(&listing(root).expect("listing"));
        assert!(
            text.contains("~ volume  checks:analyse  build/reports/volume  (last run failed)\n")
        );
        assert!(text.ends_with("\n~ changed since its last build\n"));
    }

    #[test]
    fn schema_one_names_each_target_by_its_entry() {
        let directory = tempfile::tempdir().expect("project");
        write(
            directory.path(),
            "pyproject.toml",
            r#"
[tool.golf]
default = "model:build"
[tool.golf.models]
"model:build" = "build/model"
"model:other" = "build/other"
"#,
        );
        let listing = listing(directory.path()).expect("listing");
        assert_eq!(listing["schema"], 1);
        assert!(text(&listing).starts_with(
            "Build targets: golf build <name>\n  NAME         ENTRY        OUTPUT\n\
             + model:build  model:build  build/model  (*default)\n"
        ));
    }
}
