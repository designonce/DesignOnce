/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Starts the worker, sends it requests, and stops it when a phase runs past its time limit, it
//! uses more memory than its limit, or the request is cancelled.

use std::collections::BTreeMap;
use std::fs;
use std::fs::File;
use std::fs::OpenOptions;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Seek;
use std::io::SeekFrom;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::ChildStdin;
use std::process::Command;
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;
use std::time::Instant;

use golf_live_protocol::Configure;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use golf_live_protocol::Method;
use golf_live_protocol::Phase;
use golf_live_protocol::Request;
use golf_live_protocol::Response;
use golf_live_protocol::ResponseBody;
use serde_json::Value;

use crate::settings::Settings;

/// How often the worker's memory is read.
const POLL: Duration = Duration::from_millis(100);
/// How long, past a time limit, the server waits for the worker's traceback, and how often it
/// looks for it.
const TRACEBACK_WAIT: Duration = Duration::from_secs(1);
const TRACEBACK_POLL: Duration = Duration::from_millis(50);
/// Memory past this fraction of the limit when the worker stops is taken as running out.
const NEAR_LIMIT: f64 = 0.9;
/// An abort while memory grows past this fraction of the limit is taken as a failed allocation.
const GROWING_PAST: f64 = 0.5;
/// The signal Rust's runtime aborts with when an allocation fails.
#[cfg(unix)]
const SIGABRT: i32 = 6;
/// The most of the worker's log a crash's error carries, in bytes, from its end.
const LOG_TAIL: usize = 4096;

/// When a phase that starts now runs past its limit, or `None` where the limit is too large to
/// reach.
fn deadline(limit: Duration) -> Option<Instant> {
    Instant::now().checked_add(limit)
}

/// The environment a worker starts with: this process's, or the one a live call gave.
#[derive(Clone, Copy)]
pub enum Environment<'a> {
    Own,
    Given(&'a BTreeMap<String, String>),
}

impl Environment<'_> {
    pub fn get(self, name: &str) -> Option<String> {
        match self {
            Self::Own => std::env::var(name).ok(),
            Self::Given(values) => values.get(name).cloned(),
        }
    }

    pub fn read_at_start(self) -> BTreeMap<String, String> {
        match self {
            Self::Own => std::env::vars_os()
                .filter_map(|(name, value)| {
                    Some((name.into_string().ok()?, value.into_string().ok()?))
                })
                .filter(|(name, _)| read_at_start(name))
                .collect(),
            Self::Given(values) => values
                .iter()
                .filter(|(name, _)| read_at_start(name))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        }
    }
}

/// The environment variables the worker, Python, golf_py and its renderer read once, when the
/// worker starts: which worker and Python start, the home folder Python finds user packages in,
/// the renderer, threads, locale and the folder for temporary files.
const READ_AT_START: [&str; 15] = [
    "GOLF_LIVE_WORKER",
    "GOLF_LAUNCHER_PYTHON",
    "GOLF_MCP_WORKER",
    "GOLF_LIVE_RENDERER",
    "GOLF_RENDERER",
    "GOLF_LIVE_TEST_PHASE_STALL_DIR",
    "PATH",
    "HOME",
    "VIRTUAL_ENV",
    "RAYON_NUM_THREADS",
    "LANG",
    "LANGUAGE",
    "TMPDIR",
    "TEMP",
    "TMP",
];

/// The beginnings of the names of further variables read at start: Python's, the dynamic
/// loader's, the desktop's folders and the locale's.
const READ_AT_START_PREFIXES: [&str; 5] = ["PYTHON", "LD_", "DYLD_", "XDG_", "LC_"];

/// Variables the prefixes name that describe the login session, not a folder or a setting the
/// worker reads, and change between terminals of one user.
const NOT_READ_AT_START: [&str; 4] = [
    "XDG_SESSION_",
    "XDG_ACTIVATION_TOKEN",
    "XDG_VTNR",
    "XDG_SEAT",
];

/// Whether the worker, Python or golf_py reads variable `name` only when the worker starts, so a
/// call with another value needs a new worker.
pub fn read_at_start(name: &str) -> bool {
    let named = READ_AT_START.contains(&name)
        || READ_AT_START_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix));
    named
        && !NOT_READ_AT_START
            .iter()
            .any(|start| name.starts_with(start))
}

/// The command that starts the worker: `GOLF_LIVE_WORKER`, split at spaces, or
/// `python3 -m golf_live_worker`.
fn command(environment: Environment) -> Vec<String> {
    match crate::settings::environment_value("GOLF_LIVE_WORKER", &|name| environment.get(name)).0 {
        Some(text) if !text.trim().is_empty() => {
            text.split_whitespace().map(str::to_owned).collect()
        }
        _ => vec![
            environment
                .get("GOLF_LAUNCHER_PYTHON")
                .unwrap_or_else(|| "python3".to_owned()),
            "-m".to_owned(),
            "golf_live_worker".to_owned(),
        ],
    }
}

/// Why a request gave no reply: the worker answered with an error, or it died or was stopped and
/// must be replaced.
#[derive(Debug)]
pub enum Failure {
    Reply(ErrorReply),
    Died(ErrorReply),
}

enum Line {
    Text(String),
    End,
}

pub struct Worker {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Line>,
    traceback: PathBuf,
    /// Where the worker's standard error goes.
    log: PathBuf,
    next: u64,
    /// The renderer the worker described when it started.
    pub renderer: Value,
    /// The build id the worker loaded, or `None` when it has none, as when its `golf_py` and its
    /// sources come from different folders.
    pub build: Option<String>,
    /// Whether it has stopped, or stops after its last reply, as after a panic in the kernel.
    pub dead: bool,
    /// `GOLF_LIVE_TEST_PHASE_STALL_DIR`.
    stall: Option<PathBuf>,
}

/// Whether the process stopped on `SIGABRT`, as Rust does when an allocation fails.
#[cfg(unix)]
fn aborted(status: std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    status.signal() == Some(SIGABRT)
}

#[cfg(not(unix))]
fn aborted(_: std::process::ExitStatus) -> bool {
    false
}

/// The worker's private anonymous memory, in bytes.
#[cfg(target_os = "linux")]
pub(crate) fn memory_of(pid: u32) -> Option<u64> {
    crate::settings::proc_bytes(&format!("/proc/{pid}/status"), "RssAnon")
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn memory_of(pid: u32) -> Option<u64> {
    use sysinfo::Pid;
    use sysinfo::ProcessRefreshKind;
    use sysinfo::ProcessesToUpdate;
    use sysinfo::System;

    let pid = Pid::from_u32(pid);
    let mut system = System::new().ok()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        false,
        ProcessRefreshKind::nothing().with_memory(),
    );
    system.process(pid).map(sysinfo::Process::memory)
}

impl Worker {
    /// Starts a worker in the project folder `root` with `environment`, keeping its traceback file
    /// and log in `folder`, and sends it the time limits.
    pub fn start(
        settings: &Settings,
        environment: Environment,
        root: &Path,
        folder: &Path,
    ) -> Result<Self, ErrorReply> {
        let io =
            |what: &str, e: std::io::Error| ErrorReply::new(ErrorKind::Io, format!("{what}: {e}"));
        fs::create_dir_all(folder).map_err(|e| io("making the worker's folder", e))?;
        let traceback = folder.join(format!("traceback-{}.txt", std::process::id()));
        let log_path = folder.join("worker.log");
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|e| io("opening the worker's log", e))?;
        let words = command(environment);
        let mut command = Command::new(&words[0]);
        if let Environment::Given(values) = environment {
            command.env_clear().envs(values);
        }
        command
            .args(&words[1..])
            .arg("--traceback")
            .arg(&traceback)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log);
        command.env("GOLF_LIVE_RENDERER", settings.renderer.value.name());
        let build = crate::part_builds::reserve(root)
            .map_err(|e| io("reserving the worker's part build", e))?;
        command.env(crate::part_builds::ENV, build);
        let mut child = command.spawn().map_err(|e| {
            ErrorReply::new(
                ErrorKind::Crashed,
                format!(
                    "the worker {:?} did not start: {e}. Install golf_py and golf_live_worker for \
                     python3, or set GOLF_LIVE_WORKER to the command that starts the worker",
                    words.join(" ")
                ),
            )
        })?;
        let pipe = || ErrorReply::new(ErrorKind::Crashed, "the worker's pipes were not made");
        let stdin = child.stdin.take().ok_or_else(pipe)?;
        let stdout = child.stdout.take().ok_or_else(pipe)?;
        let (send, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(text) => {
                        if send.send(Line::Text(text)).is_err() {
                            return;
                        }
                    }
                    Err(_) => break,
                }
            }
            // The server may have stopped listening; nothing is lost then.
            let _ = send.send(Line::End);
        });
        let mut worker = Self {
            child,
            stdin,
            lines,
            traceback,
            log: log_path,
            next: 0,
            renderer: Value::Null,
            build: None,
            dead: false,
            stall: environment
                .get("GOLF_LIVE_TEST_PHASE_STALL_DIR")
                .map(PathBuf::from),
        };
        let configure = Method::Configure(Configure {
            limits: Phase::ALL
                .iter()
                .map(|&p| (p, settings.limit(p).as_secs_f64()))
                .collect(),
            memory_limit: settings.memory_limit.value,
        });
        let never = AtomicBool::new(false);
        let reply = worker
            .ask(configure, settings, &mut |_| {}, &never)
            .map_err(|f| match f {
                Failure::Reply(e) => e,
                Failure::Died(e) => did_not_start(e),
            })?;
        worker.renderer = reply["renderer"].clone();
        worker.build = reply["build"].as_str().and_then(crate::build_id::parse);
        Ok(worker)
    }

    /// The phase a request starts in, for its time limit.
    fn first_phase(method: &Method) -> Phase {
        match method {
            Method::Configure(_) => Phase::Script,
            Method::RenderModel { .. } | Method::RenderStill { .. } => Phase::Render,
            Method::CompareAssemblies(_) => Phase::Compare,
        }
    }

    fn traceback_since(&self, offset: u64) -> String {
        text_since(&self.traceback, offset)
    }

    fn traceback_length(&self) -> u64 {
        fs::metadata(&self.traceback).map_or(0, |m| m.len())
    }

    /// The end of what the worker wrote to its log since `offset`, where it wrote anything.
    fn log_since(&self, offset: u64) -> Option<String> {
        let text = text_since(&self.log, offset);
        let start = text.floor_char_boundary(text.len().saturating_sub(LOG_TAIL));
        let tail = text[start..].trim();
        (!tail.is_empty()).then(|| tail.to_owned())
    }

    /// Whether `phase` is held in the worker, so its deadline is now. A comparison keeps its
    /// deadline.
    fn stalled(&self, phase: Phase) -> bool {
        phase != Phase::Compare
            && self
                .stall
                .as_ref()
                .is_some_and(|directory| directory.join(phase.name()).exists())
    }

    /// Stops the worker at once and waits for it.
    pub fn kill(&mut self) {
        // It may have stopped already.
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.dead = true;
    }

    /// Sends a request and waits for its reply, calling `progress` as each phase starts.
    pub fn ask(
        &mut self,
        method: Method,
        settings: &Settings,
        progress: &mut dyn FnMut(Phase),
        cancel: &AtomicBool,
    ) -> Result<Value, Failure> {
        let died = |kind: ErrorKind, message: String| Failure::Died(ErrorReply::new(kind, message));
        if self.dead {
            return Err(died(ErrorKind::Crashed, "the worker has stopped".into()));
        }
        if cancel.load(Ordering::SeqCst) {
            // Cancelled before it was sent: the worker has nothing to stop.
            return Err(Failure::Reply(ErrorReply::new(
                ErrorKind::Cancelled,
                "the request was cancelled before it started",
            )));
        }
        self.next += 1;
        let id = self.next;
        let mut phase = Self::first_phase(&method);
        let line = match serde_json::to_string(&Request { id, method }) {
            Ok(line) => line,
            Err(e) => {
                return Err(Failure::Reply(ErrorReply::new(
                    ErrorKind::BadRequest,
                    format!("the request does not write as JSON: {e}"),
                )));
            }
        };
        let offset = self.traceback_length();
        let log_offset = fs::metadata(&self.log).map_or(0, |m| m.len());
        if writeln!(self.stdin, "{line}")
            .and_then(|()| self.stdin.flush())
            .is_err()
        {
            self.kill();
            return Err(died(
                ErrorKind::Crashed,
                "the worker stopped reading requests".into(),
            ));
        }
        let mut ends = deadline(settings.limit(phase));
        let memory_limit = settings.memory_limit.value;
        let mut last_memory = 0u64;
        let mut growing = false;
        loop {
            match self.lines.recv_timeout(POLL) {
                Ok(Line::Text(text)) => {
                    // Nothing but the worker's replies reaches its output, so a line that does not
                    // read is a broken worker.
                    let response = match serde_json::from_str::<Response>(&text) {
                        Ok(response) => response,
                        Err(e) => {
                            self.kill();
                            let mut e = ErrorReply::new(
                                ErrorKind::Crashed,
                                format!(
                                    "the worker sent a line that does not read as a reply ({e}); \
                                     it is restarted"
                                ),
                            );
                            e.details.phase = Some(phase);
                            return Err(Failure::Died(e));
                        }
                    };
                    if response.id != id {
                        continue;
                    }
                    if response.restart && !matches!(response.body, ResponseBody::Progress(_)) {
                        // The worker stops after replying; a thread the script started could
                        // keep it alive, so it is stopped here.
                        self.kill();
                    }
                    match response.body {
                        ResponseBody::Progress(p) => {
                            phase = p;
                            ends = self
                                .stalled(p)
                                .then(Instant::now)
                                .or_else(|| deadline(settings.limit(p)));
                            progress(p);
                        }
                        ResponseBody::Ok(value) => return Ok(value),
                        ResponseBody::Error(mut e) => {
                            if e.next.is_empty() {
                                e.next = e.kind.next().iter().map(|s| (*s).to_owned()).collect();
                            }
                            if matches!(e.kind, ErrorKind::KernelPanic | ErrorKind::OutOfMemory) {
                                self.kill();
                            }
                            return Err(Failure::Reply(e));
                        }
                    }
                }
                Ok(Line::End) | Err(RecvTimeoutError::Disconnected) => {
                    // A script that closed the protocol's pipe may still be running.
                    let status = match self.child.try_wait() {
                        Ok(Some(status)) => Some(status),
                        _ => {
                            std::thread::sleep(POLL);
                            let _ = self.child.kill();
                            self.child.wait().ok()
                        }
                    };
                    self.dead = true;
                    let traceback = self.traceback_since(offset);
                    // Near the limit, or an abort (as Rust's on a failed allocation, under the
                    // worker's data limit) while memory was growing past part of it.
                    let past = |fraction: f64| {
                        memory_limit.is_some_and(|l| last_memory as f64 > l as f64 * fraction)
                    };
                    let allocation = past(GROWING_PAST) && growing && status.is_some_and(aborted);
                    let mut e = match past(NEAR_LIMIT) || allocation {
                        true => self.out_of_memory(memory_limit, last_memory),
                        false => ErrorReply::new(
                            ErrorKind::Crashed,
                            format!(
                                "the worker stopped without replying ({}); it is restarted",
                                status.map_or("no exit status".into(), |s| s.to_string())
                            ),
                        ),
                    };
                    e.details.phase = Some(phase);
                    e.details.traceback = (!traceback.trim().is_empty()).then_some(traceback);
                    e.details.output = self.log_since(log_offset);
                    return Err(Failure::Died(e));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if cancel.load(Ordering::SeqCst) {
                        self.kill();
                        let mut e = ErrorReply::new(
                            ErrorKind::Cancelled,
                            "the request was cancelled; the worker is restarted",
                        );
                        e.details.phase = Some(phase);
                        return Err(Failure::Died(e));
                    }
                    if let Some(used) = memory_of(self.child.id()) {
                        growing = used > last_memory;
                        last_memory = used;
                        if memory_limit.is_some_and(|l| used > l) {
                            self.kill();
                            let mut e = self.out_of_memory(memory_limit, used);
                            e.details.phase = Some(phase);
                            return Err(Failure::Died(e));
                        }
                    }
                    if ends.is_some_and(|end| Instant::now() > end) {
                        // The worker writes its traceback at the limit; give it a moment.
                        let wait = Instant::now() + TRACEBACK_WAIT;
                        while self.traceback_length() == offset && Instant::now() < wait {
                            std::thread::sleep(TRACEBACK_POLL);
                        }
                        self.kill();
                        let traceback = self.traceback_since(offset);
                        let mut e = ErrorReply::new(
                            ErrorKind::Timeout,
                            format!(
                                "the {} phase ran past its limit of {} s; the worker is restarted. \
                                 Raise it with --{} or {}",
                                phase.name(),
                                settings.limit(phase).as_secs_f64(),
                                phase.setting(),
                                phase.environment_variable()
                            ),
                        );
                        e.details.phase = Some(phase);
                        e.details.traceback = (!traceback.trim().is_empty()).then_some(traceback);
                        return Err(Failure::Died(e));
                    }
                }
            }
        }
    }

    fn out_of_memory(&self, limit: Option<u64>, used: u64) -> ErrorReply {
        let gib = |b: u64| b as f64 / 1024f64.powi(3);
        ErrorReply::new(
            ErrorKind::OutOfMemory,
            match limit {
                Some(l) => format!(
                    "the worker used {:.2} GiB, over its limit of {:.2} GiB; it is restarted. \
                     Raise the limit with --memory-limit or GOLF_LIVE_MEMORY_LIMIT, or in \
                     the [tool.golf.settings] table in pyproject.toml",
                    gib(used),
                    gib(l)
                ),
                None => "the worker ran out of memory; it is restarted".to_owned(),
            },
        )
    }
}

/// The worker stops as it starts, with a line in its log that begins [`STOPPED_AT_START`], where
/// it cannot do what its settings ask: draw with a renderer it does not know, for example.
const STOPPED_AT_START: &str = "golf-live worker: ";

/// `e`, for a worker that stopped before it replied to its first request, with the reason the
/// worker gave in its log as its message. Restarting it would not help: each command starts the
/// worker again, and it stops the same way until the cause or the setting changes.
fn did_not_start(mut e: ErrorReply) -> ErrorReply {
    let reason = e.details.output.as_deref().and_then(|log| {
        log.lines()
            .rev()
            .find_map(|line| line.strip_prefix(STOPPED_AT_START))
    });
    if e.kind == ErrorKind::Crashed
        && let Some(reason) = reason
    {
        e.message = format!(
            "the worker did not start: {reason}. Each command starts it again, and it stops the \
             same way until the cause or the setting changes"
        );
    }
    e
}

/// What a file holds from `offset` on; nothing where it cannot be read.
fn text_since(path: &Path, offset: u64) -> String {
    let mut bytes = Vec::new();
    if let Ok(mut file) = File::open(path) {
        // A file that cannot be read leaves the error without its text.
        let _ = file
            .seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_to_end(&mut bytes));
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

impl Drop for Worker {
    fn drop(&mut self) {
        if !self.dead {
            self.kill();
        }
        // The traceback file belongs to this worker alone.
        let _ = fs::remove_file(&self.traceback);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_that_stops_as_it_starts_gives_its_reason() {
        let mut e = ErrorReply::new(ErrorKind::Crashed, "the worker stopped without replying");
        e.details.output = Some(
            "a warning\ngolf-live worker: the renderer 'gpu' is not one of cpu, none\n".to_owned(),
        );
        let e = did_not_start(e);
        assert!(
            e.message.starts_with(
                "the worker did not start: the renderer 'gpu' is not one of cpu, none."
            ),
            "{}",
            e.message
        );

        let mut other = ErrorReply::new(ErrorKind::Crashed, "the worker stopped without replying");
        other.details.output = Some("Segmentation fault".to_owned());
        assert_eq!(
            did_not_start(other).message,
            "the worker stopped without replying"
        );
    }

    #[test]
    fn a_worker_whose_part_build_cannot_be_reserved_does_not_start() {
        let root = tempfile::tempdir().expect("a project folder");
        let folder = tempfile::tempdir().expect("a folder for the worker's files");
        fs::write(root.path().join(".golf"), b"a file where the folder goes").expect("a file");
        let settings = crate::settings::Settings::resolve(
            &crate::settings::Given::new(),
            &|_| None,
            &BTreeMap::new(),
        )
        .expect("defaults");
        // A worker command that would fail to start, to tell a launch from no launch.
        let given = BTreeMap::from([(
            "GOLF_LIVE_WORKER".to_owned(),
            folder.path().join("no-such-worker").display().to_string(),
        )]);
        let error = Worker::start(
            &settings,
            Environment::Given(&given),
            root.path(),
            folder.path(),
        )
        .err()
        .expect("the reservation fails");
        assert_eq!(error.kind, ErrorKind::Io);
        assert!(
            error
                .message
                .starts_with("reserving the worker's part build: "),
            "{}",
            error.message
        );
    }

    #[test]
    fn compare_assemblies_uses_the_compare_deadline() {
        let request = serde_json::from_value(serde_json::json!({
            "method": "compare_assemblies", "params": {"old": "/project/a.step", "new": "/project/b.step"}
        })).expect("comparison request");
        assert_eq!(Worker::first_phase(&request), Phase::Compare);
    }

    #[test]
    fn variables_read_at_start_are_kept_and_a_models_own_are_not() {
        let given = BTreeMap::from(
            [
                ("PYTHONOPTIMIZE", "1"),
                ("LC_ALL", "C"),
                ("WGPU_BACKEND", "vulkan"),
                ("RAYON_NUM_THREADS", "2"),
                ("TMPDIR", "/t"),
                ("GOLF_TEST_WIDTH", "20"),
                ("HOME", "/home/a"),
                ("XDG_RUNTIME_DIR", "/run/user/1"),
                ("LD_LIBRARY_PATH", "/lib"),
                ("USER", "a"),
                ("XDG_SESSION_ID", "2"),
                ("XDG_SESSION_TYPE", "wayland"),
                ("XDG_ACTIVATION_TOKEN", "t"),
                ("XDG_VTNR", "2"),
                ("XDG_SEAT", "seat0"),
                ("XDG_CONFIG_HOME", "/home/a/.config"),
            ]
            .map(|(name, value)| (name.to_owned(), value.to_owned())),
        );
        assert_eq!(
            Environment::Given(&given)
                .read_at_start()
                .into_keys()
                .collect::<Vec<_>>(),
            [
                "HOME",
                "LC_ALL",
                "LD_LIBRARY_PATH",
                "PYTHONOPTIMIZE",
                "RAYON_NUM_THREADS",
                "TMPDIR",
                "XDG_CONFIG_HOME",
                "XDG_RUNTIME_DIR"
            ]
        );
    }
}
