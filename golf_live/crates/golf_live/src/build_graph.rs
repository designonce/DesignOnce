/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Resolve recipes before asking for their values. A valid parent can skip a pruned child's pickle.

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
use crate::project_python;
use crate::settings::Settings;
use crate::source_version;
use crate::worker;

mod warm;

#[derive(Deserialize)]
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

pub(super) struct Request<'a> {
    operation: &'a str,
    root: &'a Path,
    settings: &'a Settings,
    start: Instant,
}

impl<'a> Request<'a> {
    pub(super) fn new(operation: &'a str, root: &'a Path, settings: &'a Settings) -> Self {
        Self {
            operation,
            root,
            settings,
            start: Instant::now(),
        }
    }

    pub(super) fn run(&self, args: &ModelFunction, job: Option<&Path>) -> anyhow::Result<Value> {
        if job.is_none()
            && let Some(hit) = warm::run(self, args)
        {
            return Ok(hit);
        }
        let mut command = project_python("golf_live_worker.project");
        let part_build = crate::part_builds::reserve(self.root)
            .context("Could not reserve a part build for the project's Python process")?;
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
        self.process(command, args, job.is_some(), |_| {
            anyhow::bail!("Unexpected warm probe reply")
        })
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
            anyhow::ensure!(
                !executing,
                "Unexpected worker request during target execution"
            );
            let response = if let Some(event) = message.get_mut("schedule") {
                serde_json::from_value(event.take())
                    .map_err(anyhow::Error::from)
                    .and_then(|event| schedule.advance(event))
            } else if let Some(job) = message.get("execute") {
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
}
