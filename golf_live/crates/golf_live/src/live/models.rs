/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Which saved models the agent is editing and which are out of date, for the live page.
//!
//! Each saved model's build record names the files its build read, with their SHA-256: the
//! declared `files`, the CAD assets and the Python sources (`golf_live_worker.project`). The page
//! server watches those files, with watchman where it runs and otherwise by reading their size and
//! modification time each second, and hashes a file again only when they change. Files outside
//! the project, which watchman does not watch, are read each second all the same. Records name no
//! path outside the project: a reason counts those files, and `files` leaves them out. A model is
//! `editing` while a file it read changed within [`EDITING`], `out_of_date` when a file it read
//! differs from its build, an input is out of date, or its last build failed or was not valid,
//! `maybe_out_of_date` when its build read something golf cannot check (a volatile build), and
//! `current` otherwise. Each change of state is a `model_state` record.
//!
//! A saved model's manifest also says which of its drawn nodes (`/0`, `/1` and on, as pages draw
//! it) were parts of which input (`provenance.parts`, written by the worker). A node from an input
//! takes the state of that input's node, so a change to one input marks only the parts it gave.
//! The other nodes are the script's own: they take the state of the model's own files, and that of
//! any input that is out of date and gave no part, which the script may have used another way. A
//! record's `parts` lists the nodes that are not current, grouped by state and reason; without it,
//! the state is the whole model's.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::io::BufReader;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::mpsc::Sender;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use crate::model_artifacts::targets;
use crate::model_artifacts::targets::Stale;
use crate::model_artifacts::targets::Target;

/// How long a model counts as being edited after a file its build read changed.
pub(crate) const EDITING: Duration = Duration::from_secs(3);
/// How often the server looks at the files again without watchman, and checks the states.
pub(crate) const TICK: Duration = Duration::from_secs(1);
/// The most saved models the server follows.
pub(crate) const MAX_MODELS: usize = 256;
/// The most recorded files the server watches; files past it are not watched, and count as
/// unchanged.
pub(crate) const MAX_WATCHED: usize = 4096;
/// The most files a record names.
pub(crate) const MAX_FILES: usize = 8;
/// The most characters of a record's reason.
const MAX_REASON_CHARS: usize = 200;
/// The deepest chain of inputs followed to find a model's state.
const MAX_INPUT_DEPTH: usize = 64;
/// The most drawn nodes of a model whose states are found one by one; a larger model takes one
/// state.
const MAX_NODES: usize = 100_000;
/// The most runs of nodes a record's `parts` lists; past it, the record gives the whole model's
/// state only.
pub(crate) const MAX_PART_RANGES: usize = 64;

/// A saved model's state, from least to most urgent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ModelState {
    Current,
    /// Its build read something golf cannot check.
    MaybeOutOfDate,
    OutOfDate,
    /// A file its build read changed within [`EDITING`].
    Editing,
}

/// Why the last build of a target left it out of date, whatever its files say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Problem {
    Failed,
    Invalid,
}

/// A model's state, with why and the files that make it so.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Found {
    state: ModelState,
    reason: Option<String>,
    files: Vec<String>,
    /// Each drawn node's state, by its index; `None` where the whole model takes `state`.
    parts: Option<Vec<Part>>,
}

/// A drawn node's state and why.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    state: ModelState,
    reason: Option<Rc<str>>,
}

impl Part {
    const CURRENT: Self = Self {
        state: ModelState::Current,
        reason: None,
    };

    fn worst(&mut self, other: &Self) {
        if other.state > self.state {
            *self = other.clone();
        }
    }
}

impl Found {
    fn current() -> Self {
        Self {
            state: ModelState::Current,
            reason: None,
            files: Vec::new(),
            parts: None,
        }
    }

    fn new(state: ModelState, reason: String, files: Vec<String>) -> Self {
        Self {
            state,
            reason: Some(reason),
            files,
            parts: None,
        }
    }

    /// Its state and reason, as a drawn node's.
    fn part(&self) -> Part {
        Part {
            state: self.state,
            reason: self.reason.as_deref().map(Rc::from),
        }
    }

    /// Keeps the more urgent of the two; the earlier one where they are equal.
    fn worst(self, other: Self) -> Self {
        if other.state > self.state {
            other
        } else {
            self
        }
    }
}

/// What the server knows of a recorded file.
#[derive(Clone, Debug)]
struct Seen {
    /// Its size and modification time when it was last hashed; `None` when it is missing.
    stamp: Option<Stamp>,
    hash: Option<String>,
    /// When its contents last changed while watched.
    changed: Option<Instant>,
}

/// A file's size and modification time.
type Stamp = (u64, Option<SystemTime>);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
    Some((meta.len(), meta.modified().ok()))
}

/// Which drawn nodes of a saved model were parts of which input, from its manifest's
/// `provenance.parts`.
#[derive(Debug, PartialEq, Eq)]
struct Origins {
    nodes: usize,
    /// By argument name: each run's first node, its length, and its first node in the input.
    inputs: BTreeMap<String, Vec<[usize; 3]>>,
}

impl Origins {
    /// `None` where the manifest does not say, or says something out of bounds.
    fn read(manifest: &Value) -> Option<Self> {
        let parts = manifest.pointer("/provenance/parts")?;
        let count = |value: Option<&Value>| usize::try_from(value?.as_u64()?).ok();
        let nodes = count(parts.get("nodes")).filter(|&nodes| nodes <= MAX_NODES)?;
        let inputs = parts
            .get("inputs")?
            .as_object()?
            .iter()
            .map(|(argument, runs)| {
                let runs = runs
                    .as_array()?
                    .iter()
                    .map(|run| {
                        let run = [count(run.get(0))?, count(run.get(1))?, count(run.get(2))?];
                        (run[0].checked_add(run[1])? <= nodes).then_some(run)
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some((argument.clone(), runs))
            })
            .collect::<Option<BTreeMap<_, _>>>()?;
        Some(Self { nodes, inputs })
    }
}

/// A record's `parts`: the nodes of `parts` that are not current, as runs `[first, count]` grouped
/// by state and reason, in node order. `None` when the runs are more than [`MAX_PART_RANGES`], or
/// one group holds every node, where the whole model's state says the same.
fn part_groups(parts: &[Part]) -> Option<Value> {
    let mut groups: Vec<(&Part, Vec<[usize; 2]>)> = Vec::new();
    let mut runs = 0;
    let mut start = 0;
    while start < parts.len() {
        let part = &parts[start];
        let end = (start..parts.len())
            .find(|&index| parts[index] != *part)
            .unwrap_or(parts.len());
        if part.state != ModelState::Current {
            runs += 1;
            if runs > MAX_PART_RANGES {
                return None;
            }
            let run = [start, end - start];
            match groups.iter_mut().find(|(group, _)| *group == part) {
                Some((_, nodes)) => nodes.push(run),
                None => groups.push((part, vec![run])),
            }
        }
        start = end;
    }
    if let [(_, nodes)] = groups.as_slice()
        && *nodes == [[0, parts.len()]]
    {
        return None;
    }
    Some(Value::Array(
        groups
            .into_iter()
            .map(|(part, nodes)| {
                let mut group = json!({"state": part.state, "nodes": nodes});
                if let Some(reason) = &part.reason {
                    group["reason"] =
                        json!(reason.chars().take(MAX_REASON_CHARS).collect::<String>());
                }
                group
            })
            .collect(),
    ))
}

/// The recorded files of a project's saved models, and the targets their manifests describe.
pub(crate) struct Watch {
    root: PathBuf,
    targets: Vec<Target>,
    /// `pyproject.toml` and each target's manifest, with their stamps when the targets were read.
    stamps: Vec<(PathBuf, Option<Stamp>)>,
    files: BTreeMap<String, Seen>,
}

impl Watch {
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            root: root.canonicalize().unwrap_or_else(|_| root.to_owned()),
            targets: Vec::new(),
            stamps: Vec::new(),
            files: BTreeMap::new(),
        }
    }

    /// Reads the targets again when `pyproject.toml` or a manifest changed, or none were read.
    fn reload(&mut self) {
        if !self.stamps.is_empty()
            && self
                .stamps
                .iter()
                .all(|(path, before)| stamp(path) == *before)
        {
            return;
        }
        let mut paths = vec![self.root.join("pyproject.toml")];
        // A project golf cannot read has no models to follow.
        self.targets = targets::read(&self.root).unwrap_or_default();
        paths.extend(
            self.targets
                .iter()
                .map(|target| self.root.join(&target.output).join("manifest.json")),
        );
        self.stamps = paths
            .into_iter()
            .map(|path| {
                let stamp = stamp(&path);
                (path, stamp)
            })
            .collect();
    }

    /// The saved models followed: at most [`MAX_MODELS`], by their place in `targets`.
    fn models(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.targets.len())
            .filter(|&index| {
                self.targets[index].kind == "model" && self.targets[index].fingerprint().is_some()
            })
            .take(MAX_MODELS)
    }

    /// The files the saved models' builds read, relative to the project: at most [`MAX_WATCHED`].
    pub(crate) fn paths(&self) -> BTreeSet<String> {
        self.targets
            .iter()
            .filter(|target| target.kind == "model")
            .flat_map(Target::recorded)
            .map(|(path, _)| path)
            .take(MAX_WATCHED)
            .collect()
    }

    /// Reads the targets again if they changed, then looks at the recorded files: every one, or
    /// with `only`, the files it names, those not seen before and those outside the project, which
    /// watchman does not watch. A file is hashed again only when its size or modification time
    /// changed; one whose contents changed counts as changed `now`.
    pub(crate) fn look(&mut self, now: Instant, only: Option<&BTreeSet<String>>) {
        self.reload();
        let paths = self.paths();
        self.files.retain(|path, _| paths.contains(path));
        for path in paths {
            let known = self.files.contains_key(&path);
            if known && inside(&path) && only.is_some_and(|only| !only.contains(&path)) {
                continue;
            }
            let full = self.root.join(&path);
            let now_stamp = stamp(&full);
            match self.files.get_mut(&path) {
                Some(seen) if seen.stamp == now_stamp => {}
                Some(seen) => {
                    let hash = now_stamp.and_then(|_| targets::file_hash(&full).ok());
                    if hash != seen.hash {
                        seen.changed = Some(now);
                    }
                    seen.stamp = now_stamp;
                    seen.hash = hash;
                }
                None => {
                    let hash = now_stamp.and_then(|_| targets::file_hash(&full).ok());
                    self.files.insert(
                        path,
                        Seen {
                            stamp: now_stamp,
                            hash,
                            changed: None,
                        },
                    );
                }
            }
        }
    }

    /// Each saved model's `model_state` record at `now`: its `model`, `state`, `fingerprint` and,
    /// unless current, `reason`, the `files` that make it so and, where known, the `parts` that are
    /// not current (`part_groups`). `problems` are the targets whose last build failed or was not
    /// valid.
    pub(crate) fn states(
        &self,
        now: Instant,
        problems: &BTreeMap<String, Problem>,
    ) -> BTreeMap<String, Value> {
        let mut memo = BTreeMap::new();
        self.models()
            .map(|index| {
                let found = self.found(index, now, problems, &mut memo, 0);
                let target = &self.targets[index];
                let mut record = json!({"model": target.name, "state": found.state,
                    "fingerprint": target.fingerprint()});
                if let Some(reason) = found.reason {
                    record["reason"] =
                        json!(reason.chars().take(MAX_REASON_CHARS).collect::<String>());
                }
                if !found.files.is_empty() {
                    record["files"] = json!(found.files);
                }
                if let Some(parts) = found
                    .parts
                    .as_deref()
                    .filter(|_| found.state != ModelState::Current)
                    .and_then(part_groups)
                {
                    record["parts"] = parts;
                }
                (target.name.clone(), record)
            })
            .collect()
    }

    fn found(
        &self,
        index: usize,
        now: Instant,
        problems: &BTreeMap<String, Problem>,
        memo: &mut BTreeMap<usize, Found>,
        depth: usize,
    ) -> Found {
        if let Some(found) = memo.get(&index) {
            return found.clone();
        }
        let target = &self.targets[index];
        if target.kind == "snapshot" {
            return Found::current();
        }
        let Some(manifest) = target.manifest.as_ref().filter(|_| depth < MAX_INPUT_DEPTH) else {
            return Found::new(
                ModelState::OutOfDate,
                format!("{} is not built", target.name),
                Vec::new(),
            );
        };
        let root = &self.root;
        // A recorded file past [`MAX_WATCHED`] counts as unchanged; another is hashed only where
        // it is a file.
        let recorded: BTreeMap<String, String> = target.recorded().into_iter().collect();
        let hash = &mut |path: &str| match self.files.get(path) {
            Some(seen) => seen.hash.clone(),
            None => recorded.get(path).cloned().or_else(|| {
                let path = root.join(path);
                path.is_file()
                    .then(|| targets::file_hash(&path).ok())
                    .flatten()
            }),
        };
        let exists = &mut |path: &str, directory: bool| {
            let path = root.join(path);
            if directory {
                path.is_dir()
            } else {
                path.is_file()
            }
        };
        // The state of the model's own files and build, which its own parts take.
        let stale = targets::stale(target, manifest, hash, exists);
        // A changed recipe may bind other inputs: no part keeps its own state.
        let whole_model = matches!(stale, Some(Stale::Recipe));
        let mut own = match stale {
            None => Found::current(),
            Some(Stale::Failed) => Found::new(
                ModelState::OutOfDate,
                "its last run failed".into(),
                Vec::new(),
            ),
            Some(Stale::Recipe) => Found::new(
                ModelState::OutOfDate,
                "its target in pyproject.toml changed".into(),
                Vec::new(),
            ),
            Some(Stale::File(path)) => {
                let paths = vec![path];
                Found::new(
                    ModelState::OutOfDate,
                    format!("{} changed", named(&paths)),
                    shown(paths),
                )
            }
            Some(Stale::Search(path)) => {
                let paths = vec![path];
                Found::new(
                    ModelState::OutOfDate,
                    format!("{} appeared or was removed", named(&paths)),
                    shown(paths),
                )
            }
            Some(Stale::Volatile) => Found::new(
                ModelState::MaybeOutOfDate,
                "its build read inputs golf cannot check".into(),
                Vec::new(),
            ),
        };
        match problems.get(&target.name) {
            Some(Problem::Failed) => {
                own = own.worst(Found::new(
                    ModelState::OutOfDate,
                    "its last build failed".into(),
                    Vec::new(),
                ));
            }
            Some(Problem::Invalid) => {
                own = own.worst(Found::new(
                    ModelState::OutOfDate,
                    "its last build was not valid".into(),
                    Vec::new(),
                ));
            }
            None => {}
        }
        let edited: Vec<String> = target
            .recorded()
            .into_iter()
            .map(|(path, _)| path)
            .filter(|path| {
                self.files
                    .get(path)
                    .and_then(|seen| seen.changed)
                    .is_some_and(|changed| now.saturating_duration_since(changed) < EDITING)
            })
            .take(MAX_FILES)
            .collect();
        if !edited.is_empty() {
            own = own.worst(Found::new(
                ModelState::Editing,
                format!("{} changed", named(&edited)),
                shown(edited),
            ));
        }
        let origins = Origins::read(manifest).filter(|_| !whole_model);
        // Which nodes are the script's own: those no input gave.
        let mut own_nodes = origins.as_ref().map(|origins| vec![true; origins.nodes]);
        if let (Some(origins), Some(own_nodes)) = (&origins, &mut own_nodes) {
            for [first, count, _] in origins.inputs.values().flatten() {
                own_nodes[*first..first + count].fill(false);
            }
        }
        let own_part = own.part();
        let mut parts = own_nodes.as_ref().map(|own_nodes| {
            own_nodes
                .iter()
                .map(|&mine| {
                    if mine {
                        own_part.clone()
                    } else {
                        Part::CURRENT
                    }
                })
                .collect::<Vec<_>>()
        });
        let mut found = own;
        for (argument, position) in target.input_positions(&self.targets) {
            let Some(position) = position else {
                found = found.worst(Found::new(
                    ModelState::OutOfDate,
                    format!("its input {argument} is missing"),
                    Vec::new(),
                ));
                parts = None;
                continue;
            };
            let input = &self.targets[position];
            let inner = self.found(position, now, problems, memo, depth + 1);
            let rebuilt = !target.built_from(&argument, input.fingerprint());
            let why = |state| match state {
                ModelState::Editing => Some("is being edited"),
                ModelState::OutOfDate => Some("is out of date"),
                ModelState::MaybeOutOfDate => Some("may be out of date"),
                ModelState::Current if rebuilt => Some("was rebuilt"),
                ModelState::Current => None,
            };
            let named = |state: ModelState| match why(state) {
                Some(why) => Found::new(
                    if state == ModelState::Current {
                        ModelState::OutOfDate
                    } else {
                        state
                    },
                    format!("its input {} {why}", input.name),
                    inner.files.clone(),
                ),
                None => Found::current(),
            };
            let from_input = named(inner.state);
            found = found.worst(from_input.clone());
            let (Some(parts), Some(origins), Some(own_nodes)) =
                (parts.as_mut(), origins.as_ref(), own_nodes.as_ref())
            else {
                continue;
            };
            let runs = origins.inputs.get(&argument).map_or(&[][..], Vec::as_slice);
            if runs.is_empty() {
                // An input that gave no part was used some other way: the script's own parts
                // take its state.
                let part = from_input.part();
                parts
                    .iter_mut()
                    .zip(own_nodes)
                    .filter(|(_, mine)| **mine)
                    .for_each(|(own, _)| own.worst(&part));
                continue;
            }
            // Each state of the input's nodes, as the nodes it gave take it.
            let mut by_state: BTreeMap<ModelState, Part> = BTreeMap::new();
            let mut part_of = |state: ModelState| {
                by_state
                    .entry(state)
                    .or_insert_with(|| named(state).part())
                    .clone()
            };
            for &[first, count, from] in runs {
                for offset in 0..count {
                    let state = inner
                        .parts
                        .as_ref()
                        .and_then(|inner| inner.get(from + offset))
                        .map_or(inner.state, |part| part.state);
                    parts[first + offset] = part_of(state);
                }
            }
        }
        found.parts = parts;
        found.files.truncate(MAX_FILES);
        memo.insert(index, found.clone());
        found
    }
}

/// The recorded `paths` as a record's reason names them: those inside the project by their paths,
/// those outside it by their count, so pages, a Site's among them, get no path outside the project.
fn named(paths: &[String]) -> String {
    let outside = paths.iter().filter(|path| !inside(path)).count();
    let mut names = paths
        .iter()
        .filter(|path| inside(path))
        .cloned()
        .collect::<Vec<_>>();
    match outside {
        0 => {}
        1 => names.push("a file outside the project".to_owned()),
        count => names.push(format!("{count} files outside the project")),
    }
    names.join(", ")
}

/// The recorded `paths` a record's `files` gives: those inside the project.
fn shown(paths: Vec<String>) -> Vec<String> {
    paths.into_iter().filter(|path| inside(path)).collect()
}

/// What the finished build or analysis `item` says of its targets' last builds: each target it
/// failed or built not valid, with its problem, and each it built or reused, with none.
pub(crate) fn run_problems(item: &super::Activity) -> Vec<(String, Option<Problem>)> {
    use super::TargetState;
    if !matches!(item.tool.as_str(), "build" | "analyse") || item.finished.is_none() {
        return Vec::new();
    }
    let mut out: Vec<(String, Option<Problem>)> = item
        .targets
        .iter()
        .filter_map(|target| match target.state {
            TargetState::Failed => Some((target.target.clone(), Some(Problem::Failed))),
            TargetState::Built | TargetState::Reused => Some((target.target.clone(), None)),
            TargetState::Queued | TargetState::Building | TargetState::Skipped => None,
        })
        .collect();
    let result = item.result.as_ref();
    let named = result
        .and_then(|result| result["artifact"].as_str())
        .or_else(|| item.arguments["entry"].as_str())
        .map(str::to_owned);
    let Some(named) = named else {
        return out;
    };
    let problem = if item.error {
        Some(Problem::Failed)
    } else if result.is_some_and(|result| result["valid"] == json!(false)) {
        Some(Problem::Invalid)
    } else {
        None
    };
    // A failure names the target that failed; the run's own target is out of date with it.
    out.retain(|(target, _)| *target != named);
    out.push((named, problem));
    out
}

/// What wakes the watching thread before its next look.
pub(crate) enum Wake {
    /// A build or analysis finished: look at everything again now.
    Recheck,
    /// Watchman says these files, relative to the project, changed.
    Changed(Vec<String>),
    /// The watchman subscription of this number stopped. Where it is the current one, the
    /// server looks at the files each [`TICK`] from now on.
    WatchmanEnded(u64),
}

/// What the watching thread does at its next look, from the messages that woke it.
#[derive(Debug, Default, PartialEq, Eq)]
struct Next {
    /// The files watchman says changed.
    changed: BTreeSet<String>,
    /// Whether to look at every file.
    everything: bool,
    /// Whether the current watchman subscription stopped.
    ended: bool,
}

impl Next {
    /// Takes `wake` in, where `current` is the number of the subscription that runs.
    fn take(&mut self, wake: Wake, current: Option<u64>) {
        match wake {
            Wake::Recheck => self.everything = true,
            Wake::Changed(files) => self.changed.extend(files),
            Wake::WatchmanEnded(subscription) if Some(subscription) == current => {
                self.ended = true;
                self.everything = true;
            }
            // An earlier subscription, stopped when a new one took its place.
            Wake::WatchmanEnded(_) => {}
        }
    }
}

/// A watchman subscription to the recorded files of a project.
struct Watchman {
    child: Child,
    paths: BTreeSet<String>,
    /// Its number, which its end message gives.
    number: u64,
}

impl Drop for Watchman {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The `subscribe` command for `paths` (relative to the project) in watchman's `watch` with the
/// project at `relative` inside it. Paths outside the project are left to the poll.
fn subscription(watch: &str, relative: Option<&str>, paths: &BTreeSet<String>) -> Value {
    let names: Vec<&String> = paths.iter().filter(|path| inside(path)).collect::<Vec<_>>();
    let mut query = json!({"expression": ["name", names, "wholename"], "fields": ["name"]});
    if let Some(relative) = relative {
        query["relative_root"] = json!(relative);
    }
    json!(["subscribe", watch, "golf-live-models", query])
}

/// Whether a recorded path is inside the project, where watchman can watch it.
fn inside(path: &str) -> bool {
    !Path::new(path).is_absolute() && !path.split('/').any(|part| part == "..")
}

/// The files a watchman message says changed, or `None` for a message that ends the subscription.
pub(crate) fn watchman_files(message: &Value) -> Option<Vec<String>> {
    if message.get("error").is_some() {
        return None;
    }
    Some(
        message["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| file.as_str().or_else(|| file["name"].as_str()))
            .map(str::to_owned)
            .collect(),
    )
}

impl Watchman {
    /// Subscribes to `paths` of the project at `root` as subscription `number`, sending what
    /// changes to `wake`. `None` where watchman does not run.
    fn start(
        root: &Path,
        paths: &BTreeSet<String>,
        number: u64,
        wake: &Sender<Wake>,
    ) -> Option<Self> {
        let output = Command::new("watchman")
            .args(["--no-pretty", "watch-project"])
            .arg(root)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())?;
        let reply: Value = serde_json::from_slice(&output.stdout).ok()?;
        let watch = reply["watch"].as_str()?;
        let command = subscription(watch, reply["relative_path"].as_str(), paths);
        let mut child = Command::new("watchman")
            .args(["--no-pretty", "-j", "-p"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let sent = child
            .stdin
            .take()
            .is_some_and(|mut stdin| stdin.write_all(command.to_string().as_bytes()).is_ok());
        let stdout = child.stdout.take();
        let watchman = Self {
            child,
            paths: paths.clone(),
            number,
        };
        let stdout = stdout.filter(|_| sent)?;
        let wake = wake.clone();
        std::thread::Builder::new()
            .name("golf-live-watchman".into())
            .spawn(move || {
                let messages =
                    serde_json::Deserializer::from_reader(BufReader::new(stdout)).into_iter();
                for message in messages {
                    let Ok(message) = message else { break };
                    match watchman_files(&message) {
                        Some(files) if files.is_empty() => {}
                        Some(files) => {
                            if wake.send(Wake::Changed(files)).is_err() {
                                return;
                            }
                        }
                        None => break,
                    }
                }
                let _ = wake.send(Wake::WatchmanEnded(number));
            })
            .ok()?;
        Some(watchman)
    }
}

/// Watches the project's saved models while the page server runs, and records each change of
/// their states.
pub(super) fn watch(live: Arc<super::Live>, use_watchman: bool) {
    let (sender, receiver) = mpsc::channel();
    *super::calls::lock(&live.models_wake) = Some(sender.clone());
    let mut watch = Watch::new(&live.project.root);
    let mut watchman: Option<Watchman> = None;
    let mut watchman_failed = !use_watchman;
    let mut subscriptions = 0;
    let mut next = Next {
        everything: true,
        ..Next::default()
    };
    while !live.stopped.load(Ordering::SeqCst) {
        if next.ended {
            watchman = None;
            watchman_failed = true;
        }
        let only = (watchman.is_some() && !next.everything).then_some(&next.changed);
        watch.look(Instant::now(), only);
        next = Next::default();
        let paths = watch.paths();
        if paths.is_empty() {
            // No saved model to watch: no subscription either.
            drop(watchman.take());
        } else if !watchman_failed && watchman.as_ref().is_none_or(|w| w.paths != paths) {
            // The old subscription ends before the new one starts.
            drop(watchman.take());
            subscriptions += 1;
            watchman = Watchman::start(&watch.root, &paths, subscriptions, &sender);
            watchman_failed = watchman.is_none();
        }
        let problems = live.state().model_problems.clone();
        live.publish_model_states(watch.states(Instant::now(), &problems));
        let mut wake = receiver.recv_timeout(TICK);
        loop {
            match wake {
                Ok(wake) => next.take(wake, watchman.as_ref().map(|w| w.number)),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
            wake = receiver.recv_timeout(Duration::ZERO);
        }
    }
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
inputs = { plate = "plate" }
[tool.golf.models.plate]
entry = "plate:build"
files = ["assets/plate.step"]
"#;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        fs::write(path, text).expect("file");
    }

    fn hash(root: &Path, path: &str) -> String {
        targets::file_hash(&root.join(path)).expect("hash")
    }

    fn publish(root: &Path, name: &str, fingerprint: &str, recipe: Value, extra: Value) {
        let mut manifest = json!({
            "fingerprint": fingerprint,
            "build_record": {
                "version": 1,
                "recipe": recipe,
                "observed": {
                    "sources": {name: [format!("src/{name}.py"), hash(root, &format!("src/{name}.py"))]},
                },
            },
        });
        if let Some(extra) = extra.as_object() {
            for (key, value) in extra {
                manifest["build_record"][key] = value.clone();
            }
        }
        // A rebuild's manifest often keeps its size (same-length hashes), so give it a new stamp:
        // two writes within one tick of a coarse file system clock would otherwise look the same.
        edit(
            root,
            &format!("build/{name}/manifest.json"),
            &manifest.to_string(),
        );
    }

    fn publish_plate(root: &Path, fingerprint: &str) {
        publish(
            root,
            "plate",
            fingerprint,
            json!({"entry": "plate:build", "bindings": {}, "params": {},
                   "files": {"assets/plate.step": hash(root, "assets/plate.step")}}),
            json!({}),
        );
    }

    fn publish_machine(root: &Path, plate: &str, extra: Value) {
        publish(
            root,
            "machine",
            &"a".repeat(64),
            json!({"entry": "machine:build", "params": {}, "files": {},
                   "bindings": {"plate": "plate"}, "inputs": {"plate": plate}}),
            extra,
        );
    }

    fn project() -> tempfile::TempDir {
        let directory = tempfile::tempdir().expect("project");
        let root = directory.path();
        write(root, "pyproject.toml", CONFIG);
        for path in ["src/machine.py", "src/plate.py", "assets/plate.step"] {
            write(root, path, path);
        }
        publish_plate(root, &"b".repeat(64));
        publish_machine(root, &"b".repeat(64), json!({}));
        directory
    }

    fn state_of(states: &BTreeMap<String, Value>, model: &str) -> String {
        states[model]["state"].as_str().expect("state").to_owned()
    }

    /// Writes `text` to `path` so that its stamp differs, even on a file system with coarse times.
    fn edit(root: &Path, path: &str, text: &str) {
        write(root, path, text);
        let file = fs::File::options()
            .write(true)
            .open(root.join(path))
            .expect("open");
        file.set_modified(SystemTime::now() + Duration::from_secs(5))
            .expect("set the modification time");
    }

    #[test]
    fn an_edit_is_editing_then_out_of_date_until_a_rebuild_makes_it_current() {
        let directory = project();
        let root = directory.path();
        let mut watch = Watch::new(root);
        let none = BTreeMap::new();
        let start = Instant::now();
        watch.look(start, None);
        let states = watch.states(start, &none);
        assert_eq!(state_of(&states, "plate"), "current");
        assert_eq!(state_of(&states, "machine"), "current");
        assert_eq!(states["plate"]["fingerprint"], json!("b".repeat(64)));

        edit(root, "src/plate.py", "edited");
        let edited = start + Duration::from_secs(1);
        watch.look(edited, None);
        let states = watch.states(edited, &none);
        assert_eq!(state_of(&states, "plate"), "editing");
        assert_eq!(states["plate"]["files"], json!(["src/plate.py"]));
        // A model built from it is being edited too.
        assert_eq!(state_of(&states, "machine"), "editing");
        assert_eq!(states["machine"]["files"], json!(["src/plate.py"]));

        let later = edited + EDITING;
        watch.look(later, None);
        let states = watch.states(later, &none);
        assert_eq!(state_of(&states, "plate"), "out_of_date");
        assert_eq!(states["plate"]["reason"], "src/plate.py changed");
        assert_eq!(state_of(&states, "machine"), "out_of_date");
        assert_eq!(
            states["machine"]["reason"],
            "its input plate is out of date"
        );

        // A rebuild records the new hash and fingerprint; the machine still names the old plate.
        publish_plate(root, &"c".repeat(64));
        watch.look(later, None);
        let states = watch.states(later, &none);
        assert_eq!(state_of(&states, "plate"), "current");
        assert_eq!(states["plate"]["fingerprint"], json!("c".repeat(64)));
        assert_eq!(state_of(&states, "machine"), "out_of_date");
        assert_eq!(states["machine"]["reason"], "its input plate was rebuilt");
        publish_machine(root, &"c".repeat(64), json!({}));
        watch.look(later, None);
        assert_eq!(state_of(&watch.states(later, &none), "machine"), "current");
    }

    #[test]
    fn a_declared_file_that_goes_back_to_its_contents_is_current_after_editing() {
        let directory = project();
        let root = directory.path();
        let mut watch = Watch::new(root);
        let none = BTreeMap::new();
        let start = Instant::now();
        watch.look(start, None);
        edit(root, "assets/plate.step", "edited");
        watch.look(start, None);
        assert_eq!(state_of(&watch.states(start, &none), "plate"), "editing");
        write(root, "assets/plate.step", "assets/plate.step");
        watch.look(start, None);
        let later = start + EDITING;
        watch.look(later, None);
        assert_eq!(state_of(&watch.states(later, &none), "plate"), "current");
    }

    #[test]
    fn a_failed_or_invalid_build_is_out_of_date_and_so_is_what_takes_it() {
        let directory = project();
        let root = directory.path();
        let mut watch = Watch::new(root);
        let now = Instant::now();
        watch.look(now, None);
        let problems = BTreeMap::from([("plate".to_owned(), Problem::Failed)]);
        let states = watch.states(now, &problems);
        assert_eq!(state_of(&states, "plate"), "out_of_date");
        assert_eq!(states["plate"]["reason"], "its last build failed");
        assert_eq!(
            states["machine"]["reason"],
            "its input plate is out of date"
        );
        let problems = BTreeMap::from([("machine".to_owned(), Problem::Invalid)]);
        let states = watch.states(now, &problems);
        assert_eq!(state_of(&states, "plate"), "current");
        assert_eq!(states["machine"]["reason"], "its last build was not valid");
    }

    #[test]
    fn a_volatile_build_may_be_out_of_date_and_a_changed_file_still_shows() {
        let directory = project();
        let root = directory.path();
        publish_machine(
            root,
            &"b".repeat(64),
            json!({"volatile": "machine read bytes without a source path"}),
        );
        let mut watch = Watch::new(root);
        let none = BTreeMap::new();
        let start = Instant::now();
        watch.look(start, None);
        let states = watch.states(start, &none);
        assert_eq!(state_of(&states, "machine"), "maybe_out_of_date");
        assert_eq!(state_of(&states, "plate"), "current");
        edit(root, "src/machine.py", "edited");
        watch.look(start, None);
        let later = start + EDITING;
        let states = watch.states(later, &none);
        assert_eq!(state_of(&states, "machine"), "out_of_date");
        assert_eq!(states["machine"]["files"], json!(["src/machine.py"]));
    }

    #[test]
    fn only_files_whose_stamp_changed_are_hashed_again() {
        let directory = project();
        let root = directory.path();
        let mut watch = Watch::new(root);
        let start = Instant::now();
        watch.look(start, None);
        // Contents that change without a new size or modification time are not read again.
        let path = root.join("src/plate.py");
        let before = fs::metadata(&path)
            .expect("metadata")
            .modified()
            .expect("time");
        fs::write(&path, "src/plate.pX").expect("same size");
        fs::File::options()
            .write(true)
            .open(&path)
            .expect("open")
            .set_modified(before)
            .expect("keep the time");
        watch.look(start, None);
        assert_eq!(
            state_of(&watch.states(start, &BTreeMap::new()), "plate"),
            "current"
        );
        // With watchman, a file it does not name is not looked at.
        edit(root, "src/plate.py", "edited");
        watch.look(start, Some(&BTreeSet::new()));
        assert_eq!(
            state_of(&watch.states(start, &BTreeMap::new()), "plate"),
            "current"
        );
        watch.look(start, Some(&BTreeSet::from(["src/plate.py".to_owned()])));
        assert_eq!(
            state_of(&watch.states(start, &BTreeMap::new()), "plate"),
            "editing"
        );
    }

    #[test]
    fn watched_files_and_models_are_bounded() {
        let directory = project();
        let root = directory.path();
        let mut assets = serde_json::Map::new();
        for index in 0..MAX_WATCHED + 10 {
            assets.insert(format!("assets/{index:05}.step"), json!("0".repeat(64)));
        }
        publish(
            root,
            "plate",
            &"b".repeat(64),
            json!({"entry": "plate:build", "bindings": {}, "params": {},
                   "files": {"assets/plate.step": hash(root, "assets/plate.step")}}),
            json!({"observed": {"assets": assets}}),
        );
        let mut watch = Watch::new(root);
        let now = Instant::now();
        watch.look(now, None);
        assert_eq!(watch.paths().len(), MAX_WATCHED);
        assert_eq!(watch.files.len(), MAX_WATCHED);
        let states = watch.states(now, &BTreeMap::new());
        assert_eq!(state_of(&states, "plate"), "out_of_date");
        assert!(states["plate"]["files"].as_array().expect("files").len() <= MAX_FILES);
        assert!(states.len() <= MAX_MODELS);
    }

    #[test]
    fn the_server_records_each_change_once_and_keeps_the_latest_for_pages_that_open_later() {
        use std::sync::atomic::AtomicBool;

        let directory = project();
        let root = directory.path();
        let live = super::super::Live::new(crate::project::Project::new(root));
        live.state().enabled = true;
        let mut watch = Watch::new(root);
        let now = Instant::now();
        watch.look(now, None);
        let publish = |live: &super::super::Live| {
            let problems = live.state().model_problems.clone();
            live.publish_model_states(watch.states(now, &problems));
        };
        publish(&live);
        assert!(
            live.model_states().is_empty(),
            "current models are not kept"
        );

        // A failed build of the plate makes it, and the machine built from it, out of date.
        let entry = live
            .before("build", &json!({"entry": "plate"}), None)
            .expect("begin")
            .expect("recorded");
        let mut failed = crate::server::Outcome {
            value: json!({"error": {"kind": "script", "message": "boom"}}),
            images: vec![],
            error: true,
        };
        live.after(Some(entry), &mut failed, &AtomicBool::new(false));
        publish(&live);
        publish(&live);
        let kept = live.model_states();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[1]["model"], "plate");
        assert_eq!(kept[1]["reason"], "its last build failed");
        assert_eq!(live.page_snapshot()["model_states"], json!(kept));
        let log = fs::read_to_string(root.join(".golf/live/live.jsonl")).expect("log");
        assert_eq!(
            log.matches("\"model_state\"").count(),
            2,
            "each change once"
        );

        // A build that succeeds clears it: each model gets a current record.
        let entry = live
            .before("build", &json!({"entry": "plate"}), None)
            .expect("begin")
            .expect("recorded");
        let mut built = crate::server::Outcome {
            value: json!({"artifact": "plate", "fingerprint": "b".repeat(64)}),
            images: vec![],
            error: false,
        };
        live.after(Some(entry), &mut built, &AtomicBool::new(false));
        publish(&live);
        assert!(live.model_states().is_empty());
        let log = fs::read_to_string(root.join(".golf/live/live.jsonl")).expect("log");
        let current = log
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("record"))
            .filter(|record| {
                record["type"] == "model_state" && record["data"]["state"] == "current"
            })
            .count();
        assert_eq!(current, 2);
    }

    #[test]
    fn a_run_names_the_targets_it_failed_built_or_built_not_valid() {
        use super::super::TargetProgress;
        use super::super::TargetState;

        let activity = |error: bool, result: Value, targets: Vec<(&str, TargetState)>| {
            let mut item: super::super::Activity = serde_json::from_value(json!({
                "id": 0, "tool": "build", "started": 1, "finished": 2,
                "arguments": {"entry": "machine"}, "result": result, "error": error,
                "presentation": {},
            }))
            .expect("activity");
            item.targets = targets
                .into_iter()
                .map(|(target, state)| TargetProgress {
                    target: target.into(),
                    state,
                    started: None,
                    finished: None,
                })
                .collect();
            item
        };
        assert_eq!(
            run_problems(&activity(
                true,
                json!({"error": {}}),
                vec![
                    ("plate", TargetState::Failed),
                    ("frame", TargetState::Reused),
                    ("machine", TargetState::Queued),
                ],
            )),
            vec![
                ("plate".to_owned(), Some(Problem::Failed)),
                ("frame".to_owned(), None),
                ("machine".to_owned(), Some(Problem::Failed)),
            ]
        );
        assert_eq!(
            run_problems(&activity(
                false,
                json!({"artifact": "machine", "valid": false}),
                vec![("machine", TargetState::Built)],
            )),
            vec![("machine".to_owned(), Some(Problem::Invalid))]
        );
        assert_eq!(
            run_problems(&activity(false, json!({"artifact": "machine"}), vec![])),
            vec![("machine".to_owned(), None)]
        );
    }

    #[test]
    fn without_watchman_the_server_polls_the_recorded_files_each_tick() {
        let directory = project();
        let root = directory.path();
        // The plate starts out of date, so the first look shows.
        edit(root, "src/plate.py", "changed before the server started");
        let live = super::super::Live::new(crate::project::Project::new(root));
        live.state().enabled = true;
        let watching = live.clone();
        let thread = std::thread::spawn(move || watch(watching, false));
        let plate = |live: &super::super::Live| {
            live.model_states()
                .into_iter()
                .find(|record| record["model"] == "plate")
                .map(|record| record["state"].as_str().unwrap_or_default().to_owned())
        };
        let until = |want: Option<&str>| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while plate(&live).as_deref() != want {
                assert!(Instant::now() < deadline, "plate never became {want:?}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        until(Some("out_of_date"));
        edit(root, "src/plate.py", "edited while watched");
        until(Some("editing"));
        until(Some("out_of_date"));
        // Its recorded contents again: current once the edit is past.
        edit(root, "src/plate.py", "src/plate.py");
        until(Some("editing"));
        until(None);
        live.stopped.store(true, Ordering::SeqCst);
        thread.join().expect("the watching thread ends");
    }

    #[test]
    fn a_project_golf_cannot_read_has_no_models() {
        let directory = tempfile::tempdir().expect("folder");
        let mut watch = Watch::new(directory.path());
        watch.look(Instant::now(), None);
        assert!(watch.states(Instant::now(), &BTreeMap::new()).is_empty());
    }

    #[test]
    fn the_subscription_names_only_files_inside_the_project() {
        let paths = BTreeSet::from([
            "src/a.py".to_owned(),
            "../shared/b.py".to_owned(),
            "/abs/c.py".to_owned(),
        ]);
        assert_eq!(
            subscription("/w", Some("project"), &paths),
            json!(["subscribe", "/w", "golf-live-models", {"expression": ["name", ["src/a.py"],
                "wholename"], "fields": ["name"], "relative_root": "project"}])
        );
        assert_eq!(
            watchman_files(&json!({"subscription": "golf-live-models", "files": ["src/a.py"]})),
            Some(vec!["src/a.py".to_owned()])
        );
        assert_eq!(watchman_files(&json!({"error": "gone"})), None);
    }

    #[test]
    fn the_end_of_an_earlier_subscription_leaves_the_current_one() {
        let mut next = Next::default();
        next.take(Wake::WatchmanEnded(1), Some(2));
        assert_eq!(next, Next::default(), "subscription 2 took its place");
        next.take(Wake::Changed(vec!["src/a.py".to_owned()]), Some(2));
        next.take(Wake::WatchmanEnded(2), Some(2));
        assert_eq!(
            next,
            Next {
                changed: BTreeSet::from(["src/a.py".to_owned()]),
                everything: true,
                ended: true,
            }
        );
        let mut recheck = Next::default();
        recheck.take(Wake::Recheck, None);
        assert!(recheck.everything && !recheck.ended);
    }

    #[test]
    fn a_file_outside_the_project_is_looked_at_with_watchman_and_never_named() {
        let directory = project();
        let root = directory.path();
        let elsewhere = tempfile::tempdir().expect("outside");
        let outside = elsewhere.path().join("plate.step");
        fs::write(&outside, "shared").expect("outside file");
        let outside = outside.to_str().expect("a UTF-8 path").to_owned();
        publish(
            root,
            "plate",
            &"b".repeat(64),
            json!({"entry": "plate:build", "bindings": {}, "params": {},
                   "files": {"assets/plate.step": hash(root, "assets/plate.step")}}),
            json!({"observed": {
                "sources": {"plate": ["src/plate.py", hash(root, "src/plate.py")]},
                "assets": {outside.clone(): targets::file_hash(Path::new(&outside)).expect("hash")},
            }}),
        );
        let mut watch = Watch::new(root);
        let none = BTreeMap::new();
        let start = Instant::now();
        watch.look(start, None);
        assert_eq!(state_of(&watch.states(start, &none), "plate"), "current");
        assert!(
            !subscription("/w", None, &watch.paths())
                .to_string()
                .contains(&outside),
            "watchman does not watch it"
        );
        edit(elsewhere.path(), "plate.step", "edited");
        // Watchman names no file: the file outside is looked at all the same.
        watch.look(start, Some(&BTreeSet::new()));
        let states = watch.states(start, &none);
        assert_eq!(state_of(&states, "plate"), "editing");
        assert_eq!(
            states["plate"]["reason"],
            "a file outside the project changed"
        );
        assert_eq!(states["plate"].get("files"), None, "{states:?}");
        let later = start + EDITING;
        let states = watch.states(later, &none);
        assert_eq!(state_of(&states, "plate"), "out_of_date");
        assert_eq!(
            states["plate"]["reason"],
            "a file outside the project changed"
        );
        assert!(!states["plate"].to_string().contains(&outside));
    }

    /// Sets the saved model `name`'s record of which of its nodes came from which input.
    fn set_parts(root: &Path, name: &str, parts: Value) {
        let path = root.join(format!("build/{name}/manifest.json"));
        let mut manifest: Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("manifest")).expect("JSON");
        manifest["provenance"] = json!({"parts": parts});
        write(
            root,
            &format!("build/{name}/manifest.json"),
            &manifest.to_string(),
        );
    }

    /// The project with a `line` built from the machine, the machine's node 1 the plate and its
    /// nodes 0 and 2 its own, and the line's nodes 0 to 2 the machine's and node 3 its own.
    fn project_with_parts() -> tempfile::TempDir {
        let directory = project();
        let root = directory.path();
        write(
            root,
            "pyproject.toml",
            &format!(
                "{CONFIG}[tool.golf.models.line]\nentry = \"line:build\"\ninputs = {{ machine = \"machine\" }}\n"
            ),
        );
        write(root, "src/line.py", "src/line.py");
        publish(
            root,
            "line",
            &"d".repeat(64),
            json!({"entry": "line:build", "params": {}, "files": {},
                   "bindings": {"machine": "machine"}, "inputs": {"machine": "a".repeat(64)}}),
            json!({}),
        );
        set_parts(root, "plate", json!({"nodes": 1, "inputs": {}}));
        set_parts(
            root,
            "machine",
            json!({"nodes": 3, "inputs": {"plate": [[1, 1, 0]]}}),
        );
        set_parts(
            root,
            "line",
            json!({"nodes": 4, "inputs": {"machine": [[0, 3, 0]]}}),
        );
        directory
    }

    #[test]
    fn an_input_marks_only_the_parts_it_gave_and_its_parts_inside_inputs_of_inputs() {
        let directory = project_with_parts();
        let root = directory.path();
        let mut watch = Watch::new(root);
        let none = BTreeMap::new();
        let start = Instant::now();
        watch.look(start, None);
        let states = watch.states(start, &none);
        assert_eq!(state_of(&states, "line"), "current");
        assert_eq!(states["line"].get("parts"), None);

        edit(root, "src/plate.py", "edited");
        watch.look(start, None);
        let states = watch.states(start, &none);
        assert_eq!(state_of(&states, "machine"), "editing");
        assert_eq!(
            states["machine"]["parts"],
            json!([{"state": "editing", "reason": "its input plate is being edited",
                    "nodes": [[1, 1]]}])
        );
        assert_eq!(
            states["line"]["parts"],
            json!([{"state": "editing", "reason": "its input machine is being edited",
                    "nodes": [[1, 1]]}])
        );
        // The plate alone does not pass `part_groups`' whole-model check: one node, all of it.
        assert_eq!(states["plate"].get("parts"), None);

        let later = start + EDITING;
        let states = watch.states(later, &none);
        assert_eq!(
            states["line"]["parts"],
            json!([{"state": "out_of_date", "reason": "its input machine is out of date",
                    "nodes": [[1, 1]]}])
        );

        // The plate rebuilt: the machine's copy of it is out of date, the machine's own parts not.
        publish_plate(root, &"c".repeat(64));
        set_parts(root, "plate", json!({"nodes": 1, "inputs": {}}));
        watch.look(later, None);
        let states = watch.states(later, &none);
        assert_eq!(state_of(&states, "plate"), "current");
        assert_eq!(
            states["machine"]["parts"],
            json!([{"state": "out_of_date", "reason": "its input plate was rebuilt",
                    "nodes": [[1, 1]]}])
        );
        assert_eq!(
            states["line"]["parts"],
            json!([{"state": "out_of_date", "reason": "its input machine is out of date",
                    "nodes": [[1, 1]]}])
        );
    }

    #[test]
    fn an_edit_of_the_script_marks_its_own_parts_and_not_those_of_its_inputs() {
        let directory = project_with_parts();
        let root = directory.path();
        let mut watch = Watch::new(root);
        let none = BTreeMap::new();
        let start = Instant::now();
        watch.look(start, None);
        edit(root, "src/machine.py", "edited");
        watch.look(start, None);
        let states = watch.states(start, &none);
        assert_eq!(state_of(&states, "machine"), "editing");
        assert_eq!(
            states["machine"]["parts"],
            json!([{"state": "editing", "reason": "src/machine.py changed",
                    "nodes": [[0, 1], [2, 1]]}])
        );
        // The line's nodes 0 and 2 are the machine's own.
        assert_eq!(
            states["line"]["parts"],
            json!([{"state": "editing", "reason": "its input machine is being edited",
                    "nodes": [[0, 1], [2, 1]]}])
        );
        // The line's own script: its node 3 only.
        edit(root, "src/line.py", "edited");
        let later = start + EDITING;
        watch.look(later, None);
        let states = watch.states(later, &none);
        assert_eq!(
            states["line"]["parts"],
            json!([
                {"state": "out_of_date", "reason": "its input machine is out of date",
                 "nodes": [[0, 1], [2, 1]]},
                {"state": "editing", "reason": "src/line.py changed", "nodes": [[3, 1]]},
            ])
        );
    }

    #[test]
    fn an_input_that_gave_no_part_marks_the_scripts_own_parts_and_no_record_marks_them_all() {
        let directory = project_with_parts();
        let root = directory.path();
        set_parts(root, "machine", json!({"nodes": 3, "inputs": {}}));
        let mut watch = Watch::new(root);
        let none = BTreeMap::new();
        let start = Instant::now();
        watch.look(start, None);
        edit(root, "src/plate.py", "edited");
        watch.look(start, None);
        let states = watch.states(start, &none);
        // Every node takes the state, which the whole model's state says.
        assert_eq!(state_of(&states, "machine"), "editing");
        assert_eq!(states["machine"].get("parts"), None);
        assert_eq!(
            states["line"]["parts"],
            json!([{"state": "editing", "reason": "its input machine is being edited",
                    "nodes": [[0, 3]]}])
        );
        // A manifest without the record: the whole model takes its state.
        let path = root.join("build/line/manifest.json");
        let mut manifest: Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("manifest")).expect("JSON");
        manifest
            .as_object_mut()
            .expect("object")
            .remove("provenance");
        write(root, "build/line/manifest.json", &manifest.to_string());
        watch.look(start, None);
        let states = watch.states(start, &none);
        assert_eq!(state_of(&states, "line"), "editing");
        assert_eq!(states["line"].get("parts"), None);
    }

    #[test]
    fn part_groups_give_the_whole_model_past_their_limit() {
        let editing = Part {
            state: ModelState::Editing,
            reason: Some(Rc::from("src/a.py changed")),
        };
        let alternate = |runs: usize| {
            (0..runs * 2)
                .map(|index| {
                    if index % 2 == 0 {
                        editing.clone()
                    } else {
                        Part::CURRENT
                    }
                })
                .collect::<Vec<_>>()
        };
        let groups = part_groups(&alternate(MAX_PART_RANGES)).expect("within the limit");
        assert_eq!(
            groups[0]["nodes"].as_array().expect("runs").len(),
            MAX_PART_RANGES
        );
        assert_eq!(part_groups(&alternate(MAX_PART_RANGES + 1)), None);
        assert_eq!(
            part_groups(&[editing.clone(), editing]),
            None,
            "one group of every node"
        );
        assert_eq!(
            Origins::read(&json!({"provenance": {"parts": {"nodes": 2,
                "inputs": {"plate": [[1, 2, 0]]}}}})),
            None,
            "a run past the last node"
        );
    }

    #[test]
    fn a_reason_names_files_inside_the_project_and_counts_those_outside() {
        let paths = ["src/a.py", "/abs/b.py", "../c.py"].map(str::to_owned);
        assert_eq!(named(&paths), "src/a.py, 2 files outside the project");
        assert_eq!(shown(paths.to_vec()), ["src/a.py"]);
    }
}
