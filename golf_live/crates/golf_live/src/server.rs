/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The commands the CLI calls: each takes its arguments as JSON and gives JSON and
//! the images to show.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use golf_live_protocol as protocol;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use golf_live_protocol::Method;
use golf_live_protocol::Phase;
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_json::json;

use crate::guidance;
use crate::project::Project;
use crate::project::now;
use crate::settings::Settings;
use crate::worker::Environment;
use crate::worker::Failure;
use crate::worker::Worker;

/// What a tool gives: its JSON, the images to show with it, and whether it is an error.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Outcome {
    pub value: Value,
    pub images: Vec<PathBuf>,
    pub error: bool,
}

impl Outcome {
    pub(crate) fn ok(value: Value) -> Self {
        Self {
            value,
            images: Vec::new(),
            error: false,
        }
    }

    fn failed(error: ErrorReply) -> Self {
        Self {
            value: json!({ "error": error }),
            images: Vec::new(),
            error: true,
        }
    }
}

impl From<ErrorReply> for Outcome {
    fn from(e: ErrorReply) -> Self {
        Self::failed(e)
    }
}

/// What a worker starts with: the settings that change how it runs, and the environment variables
/// it, Python or golf_py read when it starts. A call with others gets a new worker.
#[derive(Clone, Debug, PartialEq)]
struct Startup {
    settings: Value,
    environment: BTreeMap<String, String>,
}

pub struct Server {
    pub project: Project,
    pub settings: Settings,
    /// The environment of the command a live call came from, which scripts and new workers get;
    /// `None` gives them this process's.
    environment: Option<BTreeMap<String, String>>,
    worker: Option<Worker>,
    started_with: Option<Startup>,
    /// Why the last worker started with `start_ahead` did not start, and what it was started with.
    failed_ahead: Option<(Startup, ErrorReply)>,
    /// The build expected if the worker restarts during an accepted call.
    pub expected_build: Option<&'static str>,
}

fn io(what: &str, e: std::io::Error) -> ErrorReply {
    ErrorReply::new(ErrorKind::Io, format!("{what}: {e}"))
}

fn bad(message: impl Into<String>) -> ErrorReply {
    ErrorReply::new(ErrorKind::BadRequest, message)
}

fn args<T: DeserializeOwned>(tool: &str, value: Value) -> Result<T, ErrorReply> {
    serde_json::from_value(value).map_err(|e| bad(format!("the arguments of {tool}: {e}")))
}

impl Server {
    pub fn new(project: Project, settings: Settings) -> Self {
        Self {
            project,
            settings,
            environment: None,
            worker: None,
            started_with: None,
            failed_ahead: None,
            expected_build: None,
        }
    }

    fn startup(&self) -> Startup {
        Startup {
            settings: self.settings.values(),
            environment: self.environment().read_at_start(),
        }
    }

    fn environment(&self) -> Environment<'_> {
        match &self.environment {
            Some(values) => Environment::Given(values),
            None => Environment::Own,
        }
    }

    /// Takes a call's settings and environment. A worker started with other settings or worker
    /// variables, or any worker where `fresh`, is stopped, so the next request starts a new one.
    pub fn use_settings(
        &mut self,
        settings: Settings,
        environment: BTreeMap<String, String>,
        fresh: bool,
    ) {
        self.settings = settings;
        self.environment = Some(environment);
        let startup = self.startup();
        if fresh || self.started_with.as_ref().is_some_and(|s| *s != startup) {
            self.stop();
        }
    }

    /// Starts the worker if none runs. A failure is kept for the next `worker_build` with the same
    /// settings, which gives it in place of starting another.
    pub fn start_ahead(&mut self) {
        if let Err(e) = self.worker(false) {
            self.failed_ahead = Some((self.startup(), e));
        }
    }

    /// Starts the worker if none runs, and gives the build id it reported.
    pub fn worker_build(&mut self) -> Result<Option<String>, ErrorReply> {
        if let Some((startup, e)) = self.failed_ahead.take()
            && startup == self.startup()
            && self.worker.is_none()
        {
            return Err(e);
        }
        Ok(self.worker(false)?.build.clone())
    }

    fn worker(&mut self, accepted: bool) -> Result<&mut Worker, ErrorReply> {
        if self.worker.as_ref().is_some_and(|w| w.dead) {
            self.worker = None;
        }
        let worker = match self.worker.take() {
            Some(worker) => worker,
            None => {
                self.started_with = None;
                let worker = Worker::start(
                    &self.settings,
                    self.environment(),
                    &self.project.root,
                    &self.project.out().join(".worker"),
                )?;
                // The live call's build was checked against the worker it was accepted on.
                if accepted
                    && let Some(expected) = self.expected_build
                    && worker.build.as_deref() != Some(expected)
                {
                    return Err(ErrorReply::new(
                        ErrorKind::Crashed,
                        format!(
                            "the worker started again during this command runs golf build {}, \
                             not the live page's {expected}; run the command again",
                            worker.build.as_deref().unwrap_or("none")
                        ),
                    ));
                }
                let startup = self.startup();
                self.started_with = Some(startup);
                worker
            }
        };
        Ok(self.worker.insert(worker))
    }

    /// Whether the worker died during the last request, so its session must be restored.
    pub fn stop(&mut self) {
        self.worker = None;
        self.started_with = None;
        self.failed_ahead = None;
    }

    pub fn has_worker(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.dead)
    }

    fn compare(
        &mut self,
        request: protocol::CompareAssemblies,
        progress: &mut dyn FnMut(Phase),
        cancel: &AtomicBool,
    ) -> Result<Value, ErrorReply> {
        let settings = self.settings.clone();
        self.worker(true)?
            .ask(
                Method::CompareAssemblies(request),
                &settings,
                progress,
                cancel,
            )
            .map_err(|e| match e {
                Failure::Died(error) | Failure::Reply(error) => error,
            })
    }

    pub fn call(
        &mut self,
        tool: &str,
        arguments: Value,
        progress: &mut dyn FnMut(Phase),
        cancel: &AtomicBool,
    ) -> Outcome {
        let arguments = if arguments.is_null() {
            json!({})
        } else {
            arguments
        };
        let outcome = match tool {
            "compare_assemblies" => args::<protocol::CompareAssemblies>(tool, arguments.clone())
                .and_then(|mut request| {
                    request.old = crate::assembly_compare::input(
                        &self.project.root,
                        Path::new(&request.old),
                    )?
                    .to_string_lossy()
                    .into_owned();
                    request.new = crate::assembly_compare::input(
                        &self.project.root,
                        Path::new(&request.new),
                    )?
                    .to_string_lossy()
                    .into_owned();
                    self.compare(request, progress, cancel)
                })
                .map_or_else(Outcome::failed, Outcome::ok),
            "context" => args::<protocol::Context>(tool, arguments.clone())
                .map_or_else(Outcome::failed, |_| self.context()),
            "docs" => args::<protocol::Docs>(tool, arguments.clone())
                .and_then(|a| guidance::docs(a.section.as_deref()))
                .map_or_else(Outcome::failed, Outcome::ok),
            other => Outcome::failed(bad(format!("there is no tool {other:?}"))),
        };
        if tool == "compare_assemblies" {
            let reply = if outcome.error {
                json!({"ok": false, "kind": outcome.value["error"]["kind"]})
            } else {
                json!({"ok": true})
            };
            self.project.log(&json!({
                "time":now(), "tool":tool, "arguments":arguments,
                "reply":reply,
            }));
        }
        outcome
    }

    fn build_report(&self) -> Value {
        let mut report = json!({
            "id": crate::build_id::own(),
            "protocol": golf_live_protocol::PROTOCOL_VERSION,
        });
        if let Some(worker) = self.worker.as_ref().filter(|w| !w.dead) {
            report["worker"] = json!(worker.build);
        }
        report
    }

    fn context(&self) -> Outcome {
        let catalog = match crate::model_artifacts::Catalog::read(&self.project.root) {
            Ok(catalog) => catalog,
            Err(error) => return Outcome::failed(io("reading the project catalog", error)),
        };
        Outcome::ok(json!({
            "project": self.project.root,
            "catalog": catalog,
            "renderer": match &self.worker {
                Some(w) => w.renderer.clone(),
                None => json!({"setting": self.settings.renderer.value.name()}),
            },
            "build": self.build_report(),
            "settings": self.settings.report(),
        }))
    }
}
