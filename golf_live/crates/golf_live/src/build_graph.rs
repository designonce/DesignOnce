/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Resolve recipes before asking for their values. A valid parent can skip a pruned child's pickle.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::path::Path;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context;
use golf_live_protocol::Phase;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::ModelFunction;
use crate::build_id;
use crate::live::TargetChange;
use crate::live::TargetState;
use crate::live::client::Feed;
use crate::project_python;
use crate::settings::Settings;
use crate::source_version;
use crate::worker;

mod warm;

/// The environment variable that gives the worker the folder to write placed parts' transfers
/// to. Unset, the worker sends no parts.
const STREAM: &str = "GOLF_LIVE_STREAM";

#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    Graph {
        target: String,
        inputs: BTreeMap<String, Vec<String>>,
    },
    Resolved {
        materialized: bool,
    },
    Need {
        targets: Vec<String>,
    },
}

struct Visit {
    target: String,
    value: bool,
    checked_children: bool,
}

#[derive(Default)]
struct Schedule {
    inputs: BTreeMap<String, Vec<String>>,
    active: BTreeSet<String>,
    complete: BTreeMap<String, bool>,
    visits: Vec<Visit>,
}

impl Schedule {
    fn advance(&mut self, event: Event) -> anyhow::Result<Value> {
        match event {
            Event::Graph { target, inputs } => {
                self.visits.clear();
                self.active.clear();
                self.complete.clear();
                self.inputs = inputs;
                self.visits.push(Visit {
                    target,
                    value: true,
                    checked_children: false,
                });
            }
            Event::Resolved { materialized } => {
                let visit = self.visits.pop().context("Unexpected target result")?;
                self.active.remove(&visit.target);
                self.complete.insert(visit.target, materialized);
            }
            Event::Need { targets } => {
                for target in targets.into_iter().rev() {
                    anyhow::ensure!(
                        self.complete.get(&target) == Some(&false),
                        "Unexpected missing value for {target}"
                    );
                    self.visits.push(Visit {
                        target,
                        value: true,
                        checked_children: false,
                    });
                }
            }
        }
        while let Some(visit) = self.visits.last_mut() {
            if self
                .complete
                .get(&visit.target)
                .is_some_and(|present| !visit.value || *present)
            {
                self.visits.pop();
                continue;
            }
            if visit.checked_children {
                return Ok(
                    json!({"target": visit.target, "value": visit.value, "requested": self.visits.len() == 1}),
                );
            }
            anyhow::ensure!(
                self.active.insert(visit.target.clone()),
                "Dependency cycle at {}",
                visit.target
            );
            visit.checked_children = true;
            let children = self
                .inputs
                .get(&visit.target)
                .context("Missing target definition")?;
            self.visits
                .extend(children.iter().rev().map(|target| Visit {
                    target: target.clone(),
                    value: false,
                    checked_children: false,
                }));
        }
        Ok(json!({"complete": true}))
    }
}

/// The state of each target a build resolves, for the page's history: each call gives the targets
/// that changed. Snapshots are not targets; past [`MAX_TARGETS`](crate::live::MAX_TARGETS)
/// targets, the rest are left out. A target built or failed keeps that state.
#[derive(Default)]
struct Progress {
    states: BTreeMap<String, TargetState>,
    /// The target the worker resolves now.
    current: Option<String>,
    /// Whether the current target's script ran.
    executed: bool,
}

impl Progress {
    fn set(&mut self, target: &str, state: TargetState, changes: &mut Vec<TargetChange>) {
        if let Some(old) = self.states.get_mut(target)
            && *old != state
            && !matches!(*old, TargetState::Built | TargetState::Failed)
        {
            *old = state;
            changes.push(TargetChange {
                target: target.to_owned(),
                state,
            });
        }
    }

    /// Sets each target in `from` to `to`.
    fn set_all(&mut self, from: TargetState, to: TargetState, changes: &mut Vec<TargetChange>) {
        let names: Vec<_> = (self.states.iter())
            .filter(|(_, state)| **state == from)
            .map(|(name, _)| name.clone())
            .collect();
        for name in names {
            self.set(&name, to, changes);
        }
    }

    /// The changes a worker's event makes, before the schedule takes it.
    fn event(&mut self, event: &Event) -> Vec<TargetChange> {
        let mut changes = Vec::new();
        match event {
            Event::Graph { target, inputs } => {
                // In the order the schedule resolves them, so a page lists them as they will run.
                for name in planned(target, inputs)
                    .into_iter()
                    .filter(|name| !name.starts_with("snapshot:"))
                {
                    if self.states.len() < crate::live::MAX_TARGETS
                        && !self.states.contains_key(name)
                    {
                        self.states.insert(name.to_owned(), TargetState::Queued);
                        changes.push(TargetChange {
                            target: name.to_owned(),
                            state: TargetState::Queued,
                        });
                    }
                }
            }
            Event::Resolved { materialized: _ } => {
                // A target resolved without its script is reused, whether or not its value was
                // loaded: one that no target needs is valid all the same.
                if let Some(target) = self.current.take() {
                    let state = match self.executed {
                        true => TargetState::Built,
                        false => TargetState::Reused,
                    };
                    self.set(&target, state, &mut changes);
                }
            }
            // The current target waits for its inputs' values.
            Event::Need { .. } => {
                if let Some(target) = self.current.take() {
                    self.set(&target, TargetState::Queued, &mut changes);
                }
            }
        }
        changes
    }

    /// The changes the schedule's reply makes: the target it asks for starts, and at the end, a
    /// target no other needed is reused.
    fn reply(&mut self, reply: &Value) -> Vec<TargetChange> {
        let mut changes = Vec::new();
        if let Some(target) = reply["target"].as_str() {
            self.current = Some(target.to_owned());
            self.executed = false;
            self.set(target, TargetState::Building, &mut changes);
        } else if reply["complete"] == json!(true) {
            self.set_all(TargetState::Queued, TargetState::Reused, &mut changes);
        }
        changes
    }

    /// The current target's script runs.
    fn execute(&mut self) {
        self.executed = true;
    }

    /// The run failed: the target building fails, and the targets not reached are skipped.
    fn fail(&mut self) -> Vec<TargetChange> {
        let mut changes = Vec::new();
        self.set_all(TargetState::Building, TargetState::Failed, &mut changes);
        self.set_all(TargetState::Queued, TargetState::Skipped, &mut changes);
        changes
    }
}

/// The targets of `inputs` that `target` reads, directly or through others, and `target` itself,
/// in the order [`Schedule`] resolves them: each target's inputs, in the order it lists them,
/// before it. Each target is listed once.
fn planned<'a>(target: &'a str, inputs: &'a BTreeMap<String, Vec<String>>) -> Vec<&'a str> {
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    // (target, whether its inputs were pushed)
    let mut stack = vec![(target, false)];
    while let Some((name, expanded)) = stack.pop() {
        if expanded {
            order.push(name);
            continue;
        }
        if !seen.insert(name) {
            continue;
        }
        stack.push((name, true));
        for input in inputs.get(name).into_iter().flatten().rev() {
            if !seen.contains(input.as_str()) {
                stack.push((input, false));
            }
        }
    }
    order
}

/// The file a build or analysis entry runs and its module docstring, read without running it.
#[derive(Deserialize)]
pub(super) struct Script {
    /// The file, relative to the project.
    pub(super) path: String,
    /// `None` where the file has no module docstring or Python cannot parse its first statement.
    pub(super) about: Option<String>,
    /// Whether Python parsed the file's first statement.
    parsed: bool,
    /// The kind of string the file starts with where Python keeps no docstring for it.
    string: Option<StringKind>,
}

/// A string at the start of a file that Python keeps no module docstring for.
#[derive(Deserialize)]
enum StringKind {
    #[serde(rename = "f-string")]
    FString,
    #[serde(rename = "bytes")]
    Bytes,
}

impl Script {
    /// `None` where the project's Python finds no file in the project for `entry`, or fails. Python
    /// reads only the file's first statement.
    pub(super) fn read(root: &Path, entry: Option<&str>) -> Option<Self> {
        let output = project_python("golf_live_worker.about")
            .arg("--project")
            .arg(root)
            .args(entry)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| serde_json::from_slice::<Option<Self>>(&output.stdout).ok())
            .flatten()
            .flatten()
    }

    /// The line that asks for a module docstring, where the file parsed and has none.
    pub(super) fn hint(&self) -> Option<String> {
        if !self.parsed || self.about.as_deref().and_then(crate::live::about).is_some() {
            return None;
        }
        let ask = "Start it with a plain string of one or two lines saying what it does: the live \
                   page shows them to the user.";
        let start = match self.string {
            None => return Some(format!("{} has no module docstring. {ask}", self.path)),
            Some(StringKind::FString) => "an f-string",
            Some(StringKind::Bytes) => "a bytes string",
        };
        Some(format!(
            "{} starts with {start}, which Python takes as no module docstring. {ask}",
            self.path
        ))
    }
}

pub(super) struct Request<'a> {
    operation: &'a str,
    root: &'a Path,
    settings: &'a Settings,
    start: Instant,
    /// Where the worker's phases, placed parts, and published snapshots go.
    feed: Option<&'a Feed<'a>>,
    /// Whether the worker creates per-publication comparison snapshots (set when an artifact page
    /// is recorded or a live server runs).
    compare: bool,
    /// The targets the build resolved so far, for the page's history.
    progress: RefCell<Progress>,
}

impl<'a> Request<'a> {
    pub(super) fn new(operation: &'a str, root: &'a Path, settings: &'a Settings) -> Self {
        Self {
            operation,
            root,
            settings,
            start: Instant::now(),
            feed: None,
            compare: false,
            progress: RefCell::default(),
        }
    }

    /// Sends the worker's phases, placed parts, and published snapshots to `feed`, and enables
    /// comparison snapshots whenever a feed is present.
    pub(super) fn feed(mut self, feed: Option<&'a Feed<'a>>) -> Self {
        self.compare = feed.is_some();
        self.feed = feed;
        self
    }

    pub(super) fn run(&self, args: &ModelFunction, job: Option<&Path>) -> anyhow::Result<Value> {
        if job.is_none()
            && !args.scratch
            && let Some(hit) = warm::run(self, args)
        {
            return Ok(hit);
        }
        let mut command = project_python("golf_live_worker.project");
        let part_build = if args.scratch {
            crate::part_builds::transient()
        } else {
            crate::part_builds::reserve(self.root)
        }
        .context("Could not assign a part build for the project's Python process")?;
        command.env(crate::part_builds::ENV, part_build);
        let build = build_id::own().context(
            "The native executable has no build ID. Use the installed golf or tools/golf-live.",
        )?;
        command
            .arg("--runtime-build")
            .arg(build)
            .arg("--runtime-protocol")
            .arg(golf_live_protocol::PROTOCOL_VERSION);
        if let Some(version) = source_version() {
            command.arg("--source-version").arg(version);
        }
        command
            .arg("--project")
            .arg(self.root)
            .arg(self.operation)
            .args(&args.entry);
        if let Some(job) = job {
            command.arg("--job").arg(job);
        }
        for model in &args.models {
            command.arg("--model").arg(model);
        }
        for param in &args.params {
            command.arg("--param").arg(param);
        }
        if let Some(out) = &args.out {
            command.arg("--out").arg(out);
        }
        if self.compare && job.is_none() {
            command.arg("--compare");
        }
        match self.feed.and_then(Feed::stream_folder) {
            Some(folder) => command.env(STREAM, folder),
            None => command.env_remove(STREAM),
        };
        let result = self.process(command, args, job.is_some(), |_| {
            anyhow::bail!("Unexpected warm probe reply")
        });
        if job.is_none() {
            if let Ok(ref value) = result {
                if let Some(feed) = self.feed {
                    feed.merge_targets(&value["targets"]);
                }
            } else {
                let changes = self.progress.borrow_mut().fail();
                self.report(&changes);
            }
            if let Some(feed) = self.feed {
                // Waits for headless comparisons after the graph ends, outside the script timeout.
                feed.finish_comparisons();
            }
        }
        result
    }

    /// Sends targets that changed state to the page server, where one recorded the command.
    fn report(&self, changes: &[TargetChange]) {
        if let Some(feed) = self.feed {
            feed.targets(changes);
        }
    }

    fn process(
        &self,
        mut command: Command,
        args: &ModelFunction,
        executing: bool,
        on_probe: impl FnMut(Value) -> anyhow::Result<bool>,
    ) -> anyhow::Result<Value> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command
            .env("GOLF_PROJECT_PARENT_PID", std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let result = self.receive(&mut child, args, executing, on_probe);
        if result.is_err() && child.try_wait()?.is_none() {
            #[cfg(unix)]
            if let Some(group) = rustix::process::Pid::from_raw(child.id() as i32) {
                let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            }
            #[cfg(not(unix))]
            child.kill()?;
            child.wait()?;
        }
        result
    }

    fn check_script_time(&self, elapsed: Duration) -> anyhow::Result<()> {
        let limit = self.settings.limit(Phase::Script);
        anyhow::ensure!(
            elapsed < limit,
            "{}: timeout after {} seconds. Set --timeout-script to change the limit.",
            self.operation,
            limit.as_secs()
        );
        Ok(())
    }

    fn receive(
        &self,
        child: &mut Child,
        args: &ModelFunction,
        executing: bool,
        mut on_probe: impl FnMut(Value) -> anyhow::Result<bool>,
    ) -> anyhow::Result<Value> {
        let output = child.stdout.take().context("Missing worker output")?;
        let mut input = child.stdin.take().context("Missing worker input")?;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        // The end-to-end test advances to the deadline only once Python enters the function.
        let expire =
            std::env::var_os("GOLF_LIVE_TEST_SCRIPT_TIMEOUT_FILE").map(std::path::PathBuf::from);
        let mut schedule = Schedule::default();
        let mut result = None;
        loop {
            let elapsed = if expire.as_ref().is_some_and(|file| file.exists()) {
                self.settings.limit(Phase::Script)
            } else {
                self.start.elapsed()
            };
            self.check_script_time(elapsed)?;
            anyhow::ensure!(
                !self
                    .settings
                    .memory_limit
                    .value
                    .is_some_and(
                        |limit| worker::memory_of(child.id()).is_some_and(|bytes| bytes > limit)
                    ),
                "{}: out_of_memory. Set --memory-limit to change the limit.",
                self.operation
            );
            let line = match rx.recv_timeout(Duration::from_millis(25)) {
                Ok(line) => line?,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some(status) = child.try_wait()? {
                        anyhow::ensure!(
                            status.success(),
                            "Project interpreter exited with {status}"
                        );
                        return result.context("Missing project result");
                    }
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
            };
            let mut message: Value = serde_json::from_str(&line)?;
            if let Some(probe) = message.get_mut("probe") {
                serde_json::to_writer(&mut input, &on_probe(probe.take())?)?;
                input.write_all(b"\n")?;
                input.flush()?;
                continue;
            }
            if let Some(value) = message.get_mut("result") {
                result = Some(value.take());
                continue;
            }
            if let Some(phase) = message.get("progress") {
                if let (Some(feed), Some(phase)) = (self.feed, phase.as_str()) {
                    feed.phase(phase);
                }
                continue;
            }
            if let Some(part) = message.get("part") {
                if let Some(feed) = self.feed {
                    feed.part(part);
                }
                continue;
            }
            if let Some(query) = message.get("query") {
                if let Some(feed) = self.feed {
                    feed.query(query);
                }
                continue;
            }
            if let Some(published) = message.get("published") {
                if let (Some(feed), Some(publication)) = (
                    self.feed,
                    crate::live::part_diff::parse_published_message(published),
                ) {
                    feed.published(publication);
                }
                continue;
            }
            anyhow::ensure!(
                !executing,
                "Unexpected worker request during target execution"
            );
            let response = if let Some(event) = message.get_mut("schedule") {
                serde_json::from_value(event.take())
                    .map_err(anyhow::Error::from)
                    .and_then(|event| {
                        let mut changes = self.progress.borrow_mut().event(&event);
                        let reply = schedule.advance(event)?;
                        changes.extend(self.progress.borrow_mut().reply(&reply));
                        self.report(&changes);
                        Ok(reply)
                    })
            } else if let Some(job) = message.get("execute") {
                self.progress.borrow_mut().execute();
                let mut file = tempfile::NamedTempFile::new()?;
                serde_json::to_writer(file.as_file_mut(), job)?;
                self.run(args, Some(file.path()))
            } else {
                anyhow::bail!("Unknown project worker request")
            };
            let reply = response.unwrap_or_else(|error| json!({"error": format!("{error:#}")}));
            serde_json::to_writer(&mut input, &reply)?;
            input.write_all(b"\n")?;
            input.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Given;

    #[test]
    fn script_expires_at_the_configured_limit() {
        let given = Given::from([("timeout-script".to_owned(), "5".to_owned())]);
        let settings =
            Settings::resolve(&given, &|_| None, &BTreeMap::new()).expect("valid script limit");
        let request = Request::new("build", Path::new("."), &settings);
        let limit = Duration::from_secs(5);
        request
            .check_script_time(limit - Duration::from_nanos(1))
            .expect("still within limit");
        let error = request
            .check_script_time(limit)
            .expect_err("deadline reached");
        assert_eq!(
            error.to_string(),
            "build: timeout after 5 seconds. Set --timeout-script to change the limit."
        );
    }

    /// The changes an event makes, with the schedule's reply to it, as the worker loop makes them.
    fn step(schedule: &mut Schedule, progress: &mut Progress, event: Value) -> Vec<TargetChange> {
        let event: Event = serde_json::from_value(event).expect("an event");
        let mut changes = progress.event(&event);
        let reply = schedule.advance(event).expect("the next step");
        changes.extend(progress.reply(&reply));
        changes
    }

    fn change(target: &str, state: TargetState) -> TargetChange {
        TargetChange {
            target: target.to_owned(),
            state,
        }
    }

    use TargetState::Building;
    use TargetState::Built;
    use TargetState::Failed;
    use TargetState::Queued;
    use TargetState::Reused;
    use TargetState::Skipped;

    fn graph() -> Value {
        json!({"event": "graph", "target": "stand", "inputs": {
            "stand": ["leg", "top", "snapshot:base"], "leg": [], "top": [], "snapshot:base": []}})
    }

    #[test]
    fn targets_are_planned_in_the_order_the_schedule_resolves_them() {
        let inputs: BTreeMap<String, Vec<String>> = serde_json::from_value(json!({
            "stand": ["top", "leg"], "top": ["plate", "leg"], "leg": ["plate"], "plate": []}))
        .expect("inputs");
        assert_eq!(planned("stand", &inputs), ["plate", "leg", "top", "stand"]);
        // The schedule resolves them in that order.
        let mut schedule = Schedule::default();
        let mut reply = schedule
            .advance(Event::Graph {
                target: "stand".to_owned(),
                inputs: inputs.clone(),
            })
            .expect("reply");
        let mut resolved = Vec::new();
        while let Some(target) = reply["target"].as_str() {
            resolved.push(target.to_owned());
            reply = schedule
                .advance(Event::Resolved { materialized: true })
                .expect("reply");
        }
        assert_eq!(resolved, planned("stand", &inputs));
    }

    #[test]
    fn a_build_reports_each_target_reused_built_or_failed() {
        let (mut schedule, mut progress) = (Schedule::default(), Progress::default());
        assert_eq!(
            step(&mut schedule, &mut progress, graph()),
            [
                change("leg", Queued),
                change("top", Queued),
                change("stand", Queued),
                change("leg", Building),
            ]
        );
        // The leg's saved value is valid: no script runs.
        let resolved = json!({"event": "resolved", "materialized": true});
        assert_eq!(
            step(&mut schedule, &mut progress, resolved.clone()),
            [change("leg", Reused), change("top", Building)]
        );
        // The top's script runs.
        progress.execute();
        assert_eq!(
            step(&mut schedule, &mut progress, resolved.clone()),
            [change("top", Built)]
        );
        // The snapshot is not a target; then the stand builds and fails.
        assert_eq!(
            step(&mut schedule, &mut progress, resolved),
            [change("stand", Building)]
        );
        assert_eq!(progress.fail(), [change("stand", Failed)]);
        assert_eq!(progress.fail(), []);
    }

    #[test]
    fn a_target_resolved_without_its_value_is_reused_and_one_needed_later_builds() {
        let (mut schedule, mut progress) = (Schedule::default(), Progress::default());
        step(&mut schedule, &mut progress, graph());
        // The leg is valid but not loaded: no target asked for its value yet.
        let unloaded = json!({"event": "resolved", "materialized": false});
        assert_eq!(
            step(&mut schedule, &mut progress, unloaded),
            [change("leg", Reused), change("top", Building)]
        );
        progress.execute();
        let loaded = json!({"event": "resolved", "materialized": true});
        assert_eq!(
            step(&mut schedule, &mut progress, loaded.clone()),
            [change("top", Built)]
        );
        assert_eq!(
            step(&mut schedule, &mut progress, loaded.clone()),
            [change("stand", Building)]
        );
        // The stand needs the leg's value: it waits, and the leg is resolved again.
        let need = json!({"event": "need", "targets": ["leg"]});
        assert_eq!(
            step(&mut schedule, &mut progress, need),
            [change("stand", Queued), change("leg", Building)]
        );
        progress.execute();
        assert_eq!(
            step(&mut schedule, &mut progress, loaded),
            [change("leg", Built), change("stand", Building)]
        );
    }

    #[test]
    fn a_second_graph_keeps_built_targets_and_a_failure_skips_those_not_reached() {
        let (mut schedule, mut progress) = (Schedule::default(), Progress::default());
        step(&mut schedule, &mut progress, graph());
        progress.execute();
        let resolved = json!({"event": "resolved", "materialized": true});
        assert_eq!(
            step(&mut schedule, &mut progress, resolved.clone()),
            [change("leg", Built), change("top", Building)]
        );
        // A second graph starts over: the leg is resolved again from its saved value, and stays
        // built.
        assert_eq!(step(&mut schedule, &mut progress, graph()), []);
        assert_eq!(step(&mut schedule, &mut progress, resolved), []);
        // The top fails: the stand was never reached.
        assert_eq!(
            progress.fail(),
            [change("top", Failed), change("stand", Skipped)]
        );
        assert_eq!(progress.states["leg"], Built);
    }

    fn script(about: Value, parsed: bool) -> Script {
        serde_json::from_value(json!({"path": "src/plate.py", "about": about, "parsed": parsed}))
            .expect("the worker's reply reads")
    }

    #[test]
    fn only_a_parsed_script_without_a_docstring_gets_the_hint() {
        assert_eq!(
            script(Value::Null, true).hint().as_deref(),
            Some(
                "src/plate.py has no module docstring. Start it with a plain string of one or two \
                 lines saying what it does: the live page shows them to the user."
            )
        );
        assert_eq!(
            script(json!(" \n "), true).hint(),
            script(Value::Null, true).hint()
        );
        assert_eq!(script(json!("A plate."), true).hint(), None);
        assert_eq!(script(Value::Null, false).hint(), None);
    }

    #[test]
    fn an_f_string_or_bytes_gets_a_hint_to_use_a_plain_string() {
        let starts = |kind: &str| {
            serde_json::from_value::<Script>(json!({
                "path": "src/plate.py", "about": null, "parsed": true, "string": kind,
            }))
            .expect("the worker's reply reads")
            .hint()
        };
        assert_eq!(
            starts("f-string").as_deref(),
            Some(
                "src/plate.py starts with an f-string, which Python takes as no module docstring. \
                 Start it with a plain string of one or two lines saying what it does: the live \
                 page shows them to the user."
            )
        );
        assert_eq!(
            starts("bytes").as_deref(),
            Some(
                "src/plate.py starts with a bytes string, which Python takes as no module \
                 docstring. Start it with a plain string of one or two lines saying what it does: \
                 the live page shows them to the user."
            )
        );
    }
}
