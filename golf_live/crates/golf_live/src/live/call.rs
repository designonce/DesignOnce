/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `call`: a CAD command another `golf` process sends to run on the worker `golf live open` holds.
//!
//! The reply is one JSON line for each step: `refused` (the caller runs the command itself),
//! `accepted` (with the version the command reads), each `phase`, and last the `outcome`.

use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::io;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use super::Live;
use super::LoopRecord;
use super::calls::CallLimits;
use super::calls::Calls;
use super::calls::FIRST_CONNECTION;
use super::calls::Lines;
use super::calls::Lookup;
use super::calls::Registered;
use super::calls::lock;
use super::http;
use super::invalid;
use super::stream::Stream;
use super::wake::Session;
use crate::server::Outcome;
use crate::server::Server;
use crate::settings::Settings;

pub(crate) const TOKEN_FILE: &str = "live-call-token";

/// How often heartbeats, cancels and the idle release are due.
const TICK: Duration = Duration::from_millis(250);
/// How long the worker is kept with no call, from the end of the last one.
const WORKER_IDLE: Duration = Duration::from_secs(30 * 60);
/// Seconds that replace `WORKER_IDLE`, for tests.
const WORKER_IDLE_VARIABLE: &str = "GOLF_LIVE_TEST_WORKER_IDLE";
/// Seconds that replace `calls::HEARTBEAT`, for tests.
const HEARTBEAT_VARIABLE: &str = "GOLF_LIVE_TEST_HEARTBEAT";
/// Seconds that replace `calls::GONE`, for tests.
const GONE_VARIABLE: &str = "GOLF_LIVE_TEST_GONE";
const PHASE_QUEUE_LIMIT: usize = 16;

#[derive(Default)]
struct PhaseQueue {
    inner: Mutex<(VecDeque<String>, bool)>,
    ready: Condvar,
}

impl PhaseQueue {
    fn push(&self, phase: &str) {
        let mut inner = lock(&self.inner);
        if inner.1 || inner.0.back().is_some_and(|last| last == phase) {
            return;
        }
        if inner.0.len() == PHASE_QUEUE_LIMIT {
            inner.0.pop_back();
        }
        inner.0.push_back(phase.chars().take(120).collect());
        self.ready.notify_one();
    }

    fn next(&self) -> Option<String> {
        let mut inner = lock(&self.inner);
        loop {
            if let Some(phase) = inner.0.pop_front() {
                return Some(phase);
            }
            if inner.1 {
                return None;
            }
            inner = self.ready.wait(inner).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn close(&self, discard: bool) {
        let mut inner = lock(&self.inner);
        inner.1 = true;
        if discard {
            inner.0.clear();
        }
        self.ready.notify_one();
    }
}

#[cfg(test)]
mod phase_tests {
    use super::*;

    #[test]
    fn full_queue_discards_intermediate_phases_but_keeps_latest() {
        let queue = PhaseQueue::default();
        for i in 0..PHASE_QUEUE_LIMIT + 4 {
            queue.push(&format!("phase-{i}"));
        }
        queue.push("phase-19");
        queue.close(false);
        let phases = std::iter::from_fn(|| queue.next()).collect::<Vec<_>>();
        assert_eq!(phases.len(), PHASE_QUEUE_LIMIT);
        assert_eq!(phases[0], "phase-0");
        assert_eq!(phases[PHASE_QUEUE_LIMIT - 2], "phase-14");
        assert_eq!(phases[PHASE_QUEUE_LIMIT - 1], "phase-19");
    }
}

/// Commands dispatched to the live server. Build and analysis run in the
/// project interpreter. Geometry commands read the selected saved artifact.
pub(crate) const TOOLS: [&str; 2] = ["compare_assemblies", "context"];

/// Why the live process does not take a call; the caller runs the command itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Refusal {
    /// The caller, the live process or its worker run different golf builds.
    Build,
    /// The caller's settings do not read.
    Settings,
    /// The tool needs no worker, or the live process does not run it.
    Tool,
    /// Another call runs on the worker.
    Busy,
    /// The worker did not start.
    Worker,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    token: String,
    /// Made by the caller, so it can ask for the call by it after a lost reply.
    id: String,
    tool: String,
    arguments: Value,
    session: Option<Session>,
    /// The caller's `Settings`.
    settings: Value,
    /// The caller's environment, which its scripts, and a worker started for it, get.
    environment: BTreeMap<String, String>,
    build: Option<String>,
    /// Whether the call runs in a new worker.
    #[serde(default)]
    fresh_worker: bool,
}

type Job = Box<dyn FnOnce(&mut Server) + Send>;

#[derive(Default)]
struct WorkerUse {
    busy: bool,
    /// The end of the last call, or the worker's start; `None` while a call runs and once the
    /// worker is released.
    idle_since: Option<Instant>,
}

impl WorkerUse {
    fn note_idle(&mut self, now: Instant) {
        if !self.busy {
            self.idle_since = Some(now);
        }
    }

    fn take(&mut self) -> bool {
        if self.busy {
            return false;
        }
        *self = Self {
            busy: true,
            idle_since: None,
        };
        true
    }

    fn finish(&mut self, now: Instant) {
        *self = Self {
            busy: false,
            idle_since: Some(now),
        };
    }

    /// Returns `true` and clears `idle_since` when the worker is not busy and has been idle for
    /// at least `limit` at `now`.
    fn release_if_idle(&mut self, now: Instant, limit: Duration) -> bool {
        if !self.busy
            && self
                .idle_since
                .is_some_and(|since| now.duration_since(since) >= limit)
        {
            self.idle_since = None;
            true
        } else {
            false
        }
    }
}

/// The worker `golf live open` holds, and what a call must match to use it.
pub(crate) struct Held {
    /// Jobs for the thread that owns the `Server`. The worker stops when the thread that started
    /// it ends, so one thread starts and asks it for every call.
    jobs: Mutex<mpsc::Sender<Job>>,
    worker_use: Arc<Mutex<WorkerUse>>,
    /// Calls registered and not yet given their last line.
    unfinished: AtomicUsize,
    token: String,
    /// Whether the token file holds `token`: calls are taken only then.
    published: AtomicBool,
    calls: Arc<Mutex<Calls>>,
}

impl Held {
    pub(crate) fn new(server: Server, token: String) -> io::Result<Self> {
        let (jobs, received) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("golf-live-worker".into())
            .spawn(move || {
                let (project, settings) = (server.project.clone(), server.settings.clone());
                let mut server = server;
                server.expected_build = crate::build_id::own();
                for job in received {
                    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        job(&mut server);
                    }));
                    // A job that panicked may leave the Server half changed: the next call
                    // starts a new worker and restores. The job's caller gets an error.
                    if ran.is_err() {
                        server = Server::new(project.clone(), settings.clone());
                        server.expected_build = crate::build_id::own();
                    }
                }
            })?;
        let limits = CallLimits {
            gone: crate::settings::seconds_from(GONE_VARIABLE).unwrap_or(super::calls::GONE),
            heartbeat: crate::settings::seconds_from(HEARTBEAT_VARIABLE)
                .unwrap_or(super::calls::HEARTBEAT),
        };
        let calls = Arc::new(Mutex::new(Calls::with_limits(limits)));
        let worker_use = Arc::new(Mutex::new(WorkerUse::default()));
        let ticked = (calls.clone(), worker_use.clone(), jobs.clone());
        let release = crate::settings::seconds_from(WORKER_IDLE_VARIABLE).unwrap_or(WORKER_IDLE);
        let mut loop_record = LoopRecord::from_env("call");
        std::thread::Builder::new()
            .name("golf-live-calls".into())
            .spawn(move || {
                let (calls, worker_use, jobs) = ticked;
                loop {
                    std::thread::sleep(TICK);
                    let now = Instant::now();
                    let due = lock(&calls).tick(now);
                    due.iter().for_each(|lines| {
                        let _ = lines.send(&json!({"heartbeat": true}));
                    });
                    // A call that starts meanwhile queues behind the release and starts a new
                    // worker, which restores what it reads.
                    let stop = {
                        let mut worker_use = lock(&worker_use);
                        let stop = worker_use.release_if_idle(now, release);
                        if stop {
                            let _ = jobs.send(Box::new(Server::stop));
                        }
                        stop
                    };
                    if let Some(record) = &mut loop_record {
                        record.record(now, stop);
                    }
                }
            })?;
        Ok(Self {
            jobs: Mutex::new(jobs),
            worker_use,
            unfinished: AtomicUsize::new(0),
            token,
            published: AtomicBool::new(false),
            calls,
        })
    }

    /// Starts the worker after the token has been published and takes calls from then on.
    pub(super) fn publish(&self) -> io::Result<()> {
        let started = self.worker_use.clone();
        lock(&self.jobs)
            .send(Box::new(move |server: &mut Server| {
                server.start_ahead();
                if server.has_worker() {
                    lock(&started).note_idle(Instant::now());
                }
            }))
            .map_err(|_| io::Error::other("the live page's worker thread ended"))?;
        self.published.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Runs `job` on the thread that owns the `Server`, and gives its result.
    fn on_worker<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Server) -> T + Send + 'static,
    ) -> io::Result<T> {
        let (sender, result) = mpsc::sync_channel(1);
        let gone = || {
            io::Error::other(
                "the live page's worker failed on this command; the next command starts a new one",
            )
        };
        lock(&self.jobs)
            .send(Box::new(move |server| {
                let _ = sender.send(job(server));
            }))
            .map_err(|_| gone())?;
        result.recv().map_err(|_| gone())
    }

    /// The worker for one call, or `None` while another call has it.
    fn take(&self) -> Option<Busy<'_>> {
        lock(&self.worker_use).take().then_some(Busy { held: self })
    }

    /// Whether a call has been taken and its last line not yet written to its caller, and has not
    /// expired.
    pub(super) fn unfinished(&self, now: Instant) -> bool {
        self.unfinished.load(Ordering::SeqCst) > 0 || lock(&self.calls).undelivered(now)
    }
}

/// A call's hold on the worker. The worker's idle time starts when it ends.
struct Busy<'a> {
    held: &'a Held,
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        lock(&self.held.worker_use).finish(Instant::now());
    }
}

struct Unfinished<'a>(&'a AtomicUsize);

impl<'a> Unfinished<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Live {
    /// Holds `server`'s worker for calls from other `golf` processes. Their token is written when
    /// the page is served, under the project's page lock, before any request is read.
    pub(crate) fn hold(&self, server: Server) -> io::Result<()> {
        let held = Held::new(server, self.agent_token.clone())?;
        self.held
            .set(held)
            .map_err(|_| invalid("the live process holds a worker already"))
    }

    /// The build id calls must have, where this live process takes them.
    pub(crate) fn call_build(&self) -> Option<&'static str> {
        self.held().ok().and(crate::build_id::own())
    }

    fn held(&self) -> io::Result<&Held> {
        self.held
            .get()
            .filter(|held| held.published.load(Ordering::SeqCst))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    "this page server runs no commands",
                )
            })
    }

    /// Checks a call's token. An error here is a refusal the HTTP reply carries.
    pub(super) fn call_request(&self, body: Value) -> io::Result<Request> {
        let held = self.held()?;
        let mut body = body;
        if let Some(object) = body.as_object_mut() {
            object.remove("request");
        }
        let request: Request = serde_json::from_value(body)?;
        if !super::constant_time_eq(&request.token, &held.token) {
            return Err(invalid("the call token is not this live process's"));
        }
        Ok(request)
    }

    /// Checks a lookup's token, and gives the id it asks for.
    pub(super) fn lookup_request(&self, body: &Value) -> io::Result<String> {
        let held = self.held()?;
        if !body["token"]
            .as_str()
            .is_some_and(|token| super::constant_time_eq(token, &held.token))
        {
            return Err(invalid("the call token is not this live process's"));
        }
        body["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| invalid("a lookup needs the call's id"))
    }

    /// Sends a call's lines to `stream` from now on, after the HTTP head, and tells the caller
    /// where the call is.
    pub(super) fn lookup(&self, id: &str, stream: Stream) -> io::Result<()> {
        let held = self.held()?;
        let lines = Arc::new(Lines::new(stream.try_clone()?));
        let (found, connection) = lock(&held.calls).attach(id, &lines, Instant::now());
        match found {
            // The watcher records the caller gone again if this connection ends too.
            Lookup::Running { .. } => {
                watch(held.calls.clone(), id.to_owned(), connection, stream);
                lines.send(&found.line(id))
            }
            _ => {
                let sent = lines.send(&found.line(id));
                lines.close();
                if sent.is_ok() && matches!(found, Lookup::Done(_)) {
                    lock(&held.calls).delivered(id);
                }
                sent
            }
        }
    }

    /// Registers and runs a call whose token `call_request` checked, writing the HTTP head and its
    /// lines to `stream`. Once registered, the call always gets a last line, kept for a caller that
    /// reconnects.
    pub(super) fn run_call(
        self: &Arc<Self>,
        request: Request,
        mut stream: Stream,
    ) -> io::Result<()> {
        let held = self.held()?;
        // Until its outcome is delivered, the call keeps the live process up.
        let _unfinished = Unfinished::new(&held.unfinished);
        let lines = Arc::new(Lines::new(stream.try_clone()?));
        let call = match Registered::new(&held.calls, &request.id, &lines, Instant::now()) {
            Ok(call) => call,
            // A refusal: the call did not run. An id in use is named, so the caller does not run
            // the command itself, as the other call may be its own.
            Err(e) => {
                return http::write_error(
                    &mut stream,
                    &io::Error::new(io::ErrorKind::PermissionDenied, e),
                );
            }
        };
        watch(
            held.calls.clone(),
            call.id.clone(),
            FIRST_CONNECTION,
            stream.try_clone()?,
        );
        http::write_lines_head(&mut stream)?;
        let last = self.call_lines(held, &call, request);
        call.finish(&last);
        self.requested();
        Ok(())
    }

    /// Runs a call, sending its `accepted` and `phase` lines, and gives its last line.
    fn call_lines(self: &Arc<Self>, held: &Held, call: &Registered, mut request: Request) -> Value {
        let own = crate::build_id::own();
        if own.is_none() || request.build.as_deref() != own {
            return refuse(
                Refusal::Build,
                &format!(
                    "the live page runs golf build {}, this command {}",
                    own.unwrap_or("none"),
                    request.build.as_deref().unwrap_or("none")
                ),
            );
        }
        if !TOOLS.contains(&request.tool.as_str()) {
            return refuse(
                Refusal::Tool,
                &format!(
                    "The live worker does not accept the {} command",
                    request.tool
                ),
            );
        }
        let Some(busy) = held.take() else {
            return refuse(Refusal::Busy, &"the live page's worker runs a command");
        };
        let settings = match serde_json::from_value::<Settings>(request.settings.take()) {
            Ok(settings) => settings,
            Err(e) => return refuse(Refusal::Settings, &format!("this command's settings: {e}")),
        };
        let (environment, fresh) = (
            std::mem::take(&mut request.environment),
            request.fresh_worker,
        );
        let started = held.on_worker(move |server| {
            server.use_settings(settings, environment, fresh);
            server.worker_build()
        });
        match started {
            Err(e) => return refuse(Refusal::Worker, &e),
            Ok(Err(e)) => {
                return refuse(
                    Refusal::Worker,
                    &format!("the live page's worker did not start: {}", e.message),
                );
            }
            Ok(Ok(worker)) if worker.as_deref() != own => {
                return refuse(
                    Refusal::Build,
                    &format!(
                        "the live page's worker runs golf build {}",
                        worker.as_deref().unwrap_or("none")
                    ),
                );
            }
            Ok(Ok(_)) => {}
        }
        let begun = self.begin(
            &request.tool,
            &request.arguments,
            None,
            request.session.as_ref(),
        );
        let id = request.id.clone();
        let lines = {
            let mut calls = lock(&held.calls);
            calls.accept(&id);
            calls.lines(&id)
        };
        if let Some(lines) = lines {
            let _ = lines.send(&json!({"accepted": true}));
        }
        let cancel = call.cancel.clone();
        let (tool, arguments) = (request.tool, request.arguments);
        let cancelled = cancel.clone();
        let progress = begun.as_ref().ok().and_then(|b| b.entry).map(|entry| {
            let queue = Arc::new(PhaseQueue::default());
            let receiver = queue.clone();
            let live = self.clone();
            let _ = std::thread::Builder::new()
                .name("golf-live-phases".into())
                .spawn(move || {
                    while let Some(phase) = receiver.next() {
                        live.publish_phase(entry, &phase);
                    }
                });
            queue
        });
        let cli = Arc::new(PhaseQueue::default());
        let cli_receiver = cli.clone();
        let cli_calls = held.calls.clone();
        let cli_id = id.clone();
        let _ = std::thread::Builder::new()
            .name("golf-call-phases".into())
            .spawn(move || {
                while let Some(phase) = cli_receiver.next() {
                    if let Some(lines) = lock(&cli_calls).lines(&cli_id) {
                        let _ = lines.send(&json!({"phase":phase}));
                    }
                }
            });
        let progress_sender = progress.clone();
        let cli_sender = cli.clone();
        let ran = held.on_worker(move |server| {
            server.call(
                &tool,
                arguments,
                &mut |phase| {
                    if let Some(queue) = &progress_sender {
                        queue.push(phase.name());
                    }
                    cli_sender.push(phase.name());
                },
                &cancelled,
            )
        });
        if let Some(queue) = progress {
            queue.close(false);
        }
        cli.close(true);
        let mut outcome = match ran {
            Ok(outcome) => outcome,
            Err(e) => Outcome::from(golf_live_protocol::ErrorReply::new(
                golf_live_protocol::ErrorKind::Crashed,
                e.to_string(),
            )),
        };
        // The page's capture wait does not hold the worker.
        drop(busy);
        let entry = match begun {
            Ok(begun) => {
                if let Some(note) = begun.note {
                    outcome.value["live_warning"] = json!(note);
                }
                begun.entry
            }
            Err(e) => {
                outcome.value["live_warning"] = json!(format!("not shown on the live page: {e}"));
                None
            }
        };
        self.after(entry, &mut outcome, &cancel);
        json!({"outcome": outcome})
    }
}

/// A command's entry on the page, or why it has none.
pub(super) struct Begun {
    pub entry: Option<usize>,
    pub note: Option<&'static str>,
}

impl Live {
    /// Records a command on the page: a session other than the page's own gets a note instead.
    pub(super) fn begin(
        &self,
        tool: &str,
        arguments: &Value,
        about: Option<&str>,
        session: Option<&Session>,
    ) -> io::Result<Begun> {
        let owner = super::wake::owner_id(&self.state());
        match (owner, session) {
            (Some(owner), Some(session)) if owner != session.id => Ok(Begun {
                entry: None,
                note: Some("not shown on the live page: it belongs to another agent session"),
            }),
            _ => Ok(Begun {
                entry: self.before(tool, arguments, about)?,
                note: None,
            }),
        }
    }
}

/// Records when the caller ends the connection `connection` of call `id`: the caller sends nothing
/// after its request, so a read ends only then.
fn watch(calls: Arc<Mutex<Calls>>, id: String, connection: u64, mut stream: Stream) {
    let watched = std::thread::Builder::new()
        .name("golf-live-call-watch".into())
        .spawn(move || {
            let mut buffer = [0; 64];
            while matches!(stream.read(&mut buffer), Ok(n) if n > 0) {}
            lock(&calls).gone(&id, connection, Instant::now());
        });
    if let Err(e) = watched {
        eprintln!("golf live: watching a call's connection: {e}");
    }
}

/// The last line of a call refused before it was accepted.
fn refuse(refusal: Refusal, reason: &dyn std::fmt::Display) -> Value {
    json!({"refused": refusal, "reason": reason.to_string()})
}

pub(crate) fn read_token(out: &Path) -> io::Result<String> {
    let token = std::fs::read_to_string(out.join(TOKEN_FILE))?;
    if token.len() != 32 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the agent token is invalid; restart golf live open",
        ));
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_call_token_is_written_when_the_page_is_served_and_not_before() {
        let folder = std::env::temp_dir().join(format!("golf-hold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("make the project folder");
        let project = crate::project::Project::new(&folder);
        let settings =
            crate::settings::Settings::resolve(&Default::default(), &|_| None, &Default::default())
                .expect("the default settings");
        let live = Live::new(project.clone());
        live.serve_commands();
        live.hold(Server::new(project.clone(), settings))
            .expect("hold a worker");
        let token = project.out().join(TOKEN_FILE);
        assert!(!token.exists());
        assert!(live.held().is_err());
        live.start_with_assets(Some(folder.clone()), None, &mut None)
            .expect("serve the page");
        let held = live
            .held()
            .expect("calls are taken once the page is served");
        assert_eq!(
            std::fs::read_to_string(&token).expect("the token file"),
            held.token
        );
        live.stopped.store(true, Ordering::SeqCst);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_job_that_panics_gets_an_error_and_the_next_one_a_new_server() {
        let folder = std::env::temp_dir().join(format!("golf-panic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let settings =
            crate::settings::Settings::resolve(&Default::default(), &|_| None, &Default::default())
                .expect("the default settings");
        let held = Held::new(
            Server::new(crate::project::Project::new(&folder), settings),
            http::random_hex(16),
        )
        .expect("hold a server");
        let failed = held.on_worker(|server| {
            server.project = crate::project::Project::new("discarded");
            panic!("a job fails part way");
        });
        assert!(failed.is_err());
        let root = held
            .on_worker(|server| server.project.root.clone())
            .expect("the thread takes the next job");
        assert_eq!(root, folder);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn worker_idle_releases_only_at_the_limit_when_not_busy_and_resets_on_new_call() {
        let limit = Duration::from_secs(10);
        let start = Instant::now();
        let mut use_state = WorkerUse::default();
        assert!(!use_state.release_if_idle(start + limit, limit));

        use_state.note_idle(start);
        assert!(!use_state.release_if_idle(start + limit - Duration::from_millis(1), limit));
        assert!(use_state.release_if_idle(start + limit, limit));
        assert!(!use_state.release_if_idle(start + 2 * limit, limit));

        // Taking the worker keeps it while busy and resets the idle timer on finish.
        use_state.note_idle(start);
        assert!(use_state.take());
        assert!(!use_state.take());
        assert!(!use_state.release_if_idle(start + limit, limit));
        // Even with an idle timestamp present, a busy worker is not released.
        use_state.idle_since = Some(start);
        assert!(!use_state.release_if_idle(start + limit, limit));

        let finished = start + Duration::from_secs(6);
        use_state.finish(finished);
        assert!(!use_state.release_if_idle(start + limit, limit));
        assert!(!use_state.release_if_idle(finished + limit - Duration::from_millis(1), limit));
        assert!(use_state.release_if_idle(finished + limit, limit));
    }
}
