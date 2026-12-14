/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The `golf live` commands, and how other `golf` processes reach the page server it runs.

use std::fs;
use std::io;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Write;
use std::net::SocketAddr;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use clap::Subcommand;
use serde_json::Value;
use serde_json::json;

use super::Live;
use super::LoopRecord;
use super::call;
use super::claude;
use super::harness;
use super::harness::Harness;
use super::http;
use super::http::Endpoint;
use super::stream::Stream;
use super::wake::Session;
use crate::project::Project;
use crate::server::Outcome;
use crate::server::Server;
use crate::settings::Settings;

const CONNECT: Duration = Duration::from_secs(2);
const SHORT: Duration = Duration::from_secs(15);
/// A render waits up to 25 seconds for a page the user sees, then for golf's headless browser to
/// open its page and draw it. The file queue takes requests of at most 90 seconds.
const FINISH: Duration = Duration::from_secs(85);
/// How often `golf live open` looks whether it should stop.
const OWNER_POLL: Duration = Duration::from_secs(2);
/// Seconds that replace `OWNER_POLL`, for tests.
const OWNER_POLL_VARIABLE: &str = "GOLF_LIVE_TEST_OWNER_POLL";
/// How long `golf live open` waits for a page server another one is starting.
const STARTING: Duration = Duration::from_secs(10);
const STARTING_POLL: Duration = Duration::from_millis(200);
/// The most bytes of the hook's input read.
const MAX_HOOK_INPUT: u64 = 1024 * 1024;
/// What a command with another build says, where a live page runs.
const ANOTHER_BUILD: &str = "the live page runs another golf build; golf live stop, then golf live \
                             open, to use this one";

#[derive(Subcommand)]
pub(crate) enum LiveCommand {
    /// Starts command routes and an optional local page; run it as a
    /// background command. Where the page is served already, prints its URL and exits.
    ///
    /// It also starts a headless Chrome, Chromium or Edge in the background, which draws
    /// `golf render` images when no page the user sees draws them. That browser uses the GPU where
    /// it can and SwiftShader on the CPU where it cannot, never counts as the user viewing the
    /// page, and exits when this server stops or golf ends. Set GOLF_RENDER_BROWSER to choose the
    /// browser, or to none.
    Open {
        /// Share the full live page instead of the renderer-only stage.
        #[arg(long)]
        full: bool,
        /// Share the renderer-only stage (the default).
        #[arg(long, conflicts_with = "full")]
        stage: bool,
        /// Start no headless browser: renders then need a page the user has open.
        #[arg(long)]
        no_browser: bool,
    },
    /// Opens a thread or adds a note. Reads JSON from FILE or standard input.
    /// Required: `message` (text). Optional: `title` (new thread or first title for golf's
    /// Commands thread), `presentation` (view), `links` (named views).
    /// Set ask_in_chat to true to show one visual question for the user to answer in the main chat.
    /// Example: {"message":"Checking the plate","title":"Plate"}.
    Message {
        /// A JSON file; - or none reads standard input.
        file: Option<PathBuf>,
    },
    /// Closes the thread. Reads JSON from FILE or standard input. Required: `summary` (text).
    /// Optional: `history_summary` (one line), `presentation` (view), `links` (named views),
    /// `questions` (objects with required `text`, optional `title`, `options`, `presentation`,
    /// `links`). Example: {"summary":"Plate made"}.
    Close {
        /// A JSON file; - or none reads standard input.
        file: Option<PathBuf>,
    },
    /// Posts JSON from standard input, or a file by reference, under a name.
    Post {
        name: String,
        #[arg(long, conflicts_with = "clear")]
        file: Option<PathBuf>,
        #[arg(long)]
        clear: bool,
    },
    /// Whether the page is served, whether it can wake this session, and the events not answered.
    Status,
    /// Prints the latest selection from the live page or its connected Site.
    Selection,
    /// Shows an answer to one of the page's events on the page.
    Reply {
        /// The event's id as the event gives it, such as ev-1-0a1b2c3d.5e6f.
        id: String,
        /// The answer; - reads standard input.
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Checks this session can serve the page and be woken by it, and prints what is missing.
    Check,
    /// Stops the project's page server.
    Stop {
        /// Stops it though another agent session has the page, as one that has ended.
        #[arg(long)]
        force: bool,
    },
    /// Runs the Stop hook, or the UserPromptSubmit hook with --prompt.
    /// --install and --remove manage both hooks in .claude/settings.local.json.
    Hook {
        #[arg(long, conflicts_with_all = ["remove", "prompt"])]
        install: bool,
        #[arg(long, conflicts_with = "prompt")]
        remove: bool,
        #[arg(long)]
        prompt: bool,
    },
    /// Connects the running live process to the project's private ChatGPT Site so progress events
    /// and model transfers push automatically. Reads JSON on stdin (`url`, `bearer_token`, optional
    /// `write_key` or explicit `rotate_write_key: true`). Hosted Codex reuses its local key.
    /// Prints the verifier and key source. The bearer token stays in memory.
    SiteConnect,
}

/// The page server of a project, from its endpoint file.
pub(crate) struct Page {
    port: u16,
    token: String,
    agent_token: Option<String>,
    generation: String,
    pub(super) agent_attached: bool,
    #[cfg(unix)]
    unix: Option<PathBuf>,
    queue: Option<(PathBuf, String)>,
    failures: Vec<String>,
    /// The request fields the server said it takes when it was found.
    takes: Vec<String>,
}

fn mismatch(reply: &Value) -> &'static str {
    if reply.get("generation").is_none() {
        OLDER_PAGE
    } else {
        "different generation"
    }
}

/// The error for a page an older golf started.
const OLDER_PAGE: &str = "the live page was started by an older golf, which this golf cannot reach: \
                          end that golf live open process, then run golf live open";

/// The requests that change the page. Each one is sent with a `request_id`, so the client can
/// resend it once after an unknown outcome without it running twice.
const ONCE_ONLY: [&str; 5] = ["message", "close", "reply", "begin", "finish"];

impl Page {
    pub(crate) fn find(root: &Path) -> Option<Self> {
        Self::find_with_failures(root).0
    }

    pub(crate) fn find_with_failures(root: &Path) -> (Option<Self>, Vec<String>) {
        let (page, failures, _) = Self::find_with_final_error(root);
        (page, failures)
    }

    pub(crate) fn find_for_hook(root: &Path, timeout: Duration) -> Option<Self> {
        Self::probe(root, timeout).0
    }

    fn find_with_final_error(root: &Path) -> (Option<Self>, Vec<String>, Option<io::Error>) {
        Self::probe(root, SHORT)
    }

    fn probe(root: &Path, timeout: Duration) -> (Option<Self>, Vec<String>, Option<io::Error>) {
        let out = Project::new(root).out();
        // The third result is an answer that asking again cannot change: the page is busy, or it
        // refused the request (`InvalidInput`, `Unsupported`). Every golf version knows `status`, so
        // a refusal means a page this golf cannot use, such as an older one that rejects a field;
        // callers report it at once rather than retrying until `STARTING` runs out.
        let mut terminal = None;
        let record_terminal = |terminal: &mut Option<io::Error>, e: io::Error| {
            if terminal.is_none()
                && page_error(&e).is_some()
                && matches!(
                    e.kind(),
                    io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
                )
            {
                *terminal = Some(e);
            }
        };
        if !out.join(".live.lock").exists() || !http::served(&out) {
            return (
                None,
                vec!["no live process holds the project lock".into()],
                None,
            );
        }
        let Some(endpoint) = Endpoint::read(&out) else {
            return (
                None,
                vec!["live-endpoint.json is missing or invalid".into()],
                None,
            );
        };
        let agent_token = call::read_token(&out).ok();
        let status = http::Status::read(&out);
        let mut page = Self {
            port: status
                .as_ref()
                .and_then(|s| s.routes.tcp)
                .unwrap_or(endpoint.port),
            token: endpoint.token,
            agent_token,
            generation: String::new(),
            agent_attached: false,
            #[cfg(unix)]
            unix: None,
            queue: None,
            failures: Vec::new(),
            takes: Vec::new(),
        };
        let ask = json!({"request": "status", "session": null});
        if let Some(status) = status {
            if let Some(reason) = &status.routes.unix_error {
                page.failures.push(format!("unix: {reason}"));
            }
            #[cfg(unix)]
            if let Some(path) = status.routes.unix {
                page.unix = Some(path.clone());
                match page.request(&ask, timeout) {
                    Ok(reply) if reply["generation"] == status.generation => {
                        return (Some(page.taking(&reply)), vec![], None);
                    }
                    Ok(reply) => page.failures.push(format!("unix: {}", mismatch(&reply))),
                    Err(e) => {
                        page.failures.push(format!("unix {}: {e}", path.display()));
                        record_terminal(&mut terminal, e);
                    }
                }
                page.unix = None;
            }
            if status.routes.tcp.is_some() {
                if page.agent_token.is_none() {
                    page.failures.push("tcp: live-call-token is missing; stop the live process outside golf and run golf setup again".into());
                } else {
                    match page.request(&ask, timeout.min(CONNECT)) {
                        Ok(reply) if reply["generation"] == status.generation => {
                            return (Some(page.taking(&reply)), vec![], None);
                        }
                        Ok(reply) => page.failures.push(format!("tcp: {}", mismatch(&reply))),
                        Err(e) => {
                            page.failures.push(format!("tcp: {e}"));
                            record_terminal(&mut terminal, e);
                        }
                    }
                }
            }
            if status.routes.queue == Some(true) {
                page.queue = Some((out.join("live-queue"), status.generation.clone()));
                match page.request(&ask, timeout.min(CONNECT + Duration::from_secs(1))) {
                    Ok(reply) if reply["generation"] == status.generation => {
                        return (Some(page.taking(&reply)), vec![], None);
                    }
                    Ok(reply) => page.failures.push(format!("queue: {}", mismatch(&reply))),
                    Err(e) => {
                        if e.kind() == io::ErrorKind::ResourceBusy {
                            terminal = Some(e);
                        } else {
                            page.failures.push(format!("queue: {e}"));
                            record_terminal(&mut terminal, e);
                        }
                    }
                }
            }
            return (None, page.failures, terminal);
        }
        // With no readable status file, only the endpoint's TCP port is known: a page that names
        // its generation is current.
        match page.request(&ask, timeout.min(CONNECT)) {
            Ok(reply) if reply["generation"].is_string() => {
                page.failures
                    .push("live-status.json is missing or unreadable: only TCP was tried".into());
                (Some(page.taking(&reply)), vec![], None)
            }
            Ok(reply) => (
                None,
                vec![
                    "live-status.json is missing or unreadable".into(),
                    format!("tcp: {}", mismatch(&reply)),
                ],
                None,
            ),
            Err(e) => {
                let failure = format!("tcp: {e}");
                record_terminal(&mut terminal, e);
                (
                    None,
                    vec!["live-status.json is missing or unreadable".into(), failure],
                    terminal,
                )
            }
        }
    }

    fn taking(mut self, reply: &Value) -> Self {
        self.generation = reply["generation"].as_str().unwrap_or_default().to_owned();
        self.agent_attached = reply["agent"]["attached"] == true;
        self.takes = reply["takes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|field| field.as_str().map(str::to_owned))
            .collect();
        self
    }

    /// Sends one request. The page server's refusal includes its reason.
    pub(crate) fn route(&self) -> &'static str {
        #[cfg(unix)]
        if self.unix.is_some() {
            return "unix";
        }
        if self.queue.is_some() {
            return "queue";
        }
        "tcp"
    }

    pub(crate) fn failures(&self) -> &[String] {
        &self.failures
    }

    pub(crate) fn same_process(&self, other: &Self) -> bool {
        self.generation == other.generation
    }

    /// Sends one request. A request that changes the page is resent once, with the same
    /// `request_id`, when its outcome is unknown; the server runs it at most once.
    pub(crate) fn request(&self, body: &Value, timeout: Duration) -> io::Result<Value> {
        let once_only = body["request"]
            .as_str()
            .is_some_and(|request| ONCE_ONLY.contains(&request));
        if !once_only || !self.takes.iter().any(|field| field == "request_id") {
            return self.request_once(body, timeout);
        }
        let mut body = body.clone();
        body["request_id"] = json!(http::random_hex(16));
        match self.request_once(&body, timeout) {
            Err(error) if outcome_unknown(&error) => self.request_once(&body, timeout),
            result => result,
        }
    }

    fn request_once(&self, body: &Value, timeout: Duration) -> io::Result<Value> {
        if let Some((folder, generation)) = &self.queue {
            if body["request"] == "site_connect" {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Site credentials require a Unix socket or loopback TCP connection. Ordinary commands can use this file queue. Run site-connect in the retained shell that started golf live open. If the secure route is still unavailable, publish a Site snapshot.",
                ));
            }
            return super::queue::request(folder, generation, &self.token, body, timeout);
        }
        let mut body = body.clone();
        #[cfg(unix)]
        let tcp = self.unix.is_none();
        #[cfg(not(unix))]
        let tcp = true;
        if tcp {
            let token = self.agent_token.as_ref().ok_or_else(|| io::Error::new(
                io::ErrorKind::NotFound,
                "live-call-token is missing; stop the live process outside golf and run golf setup again",
            ))?;
            body["token"] = json!(token);
        }
        let mut stream = self.send(&body, timeout)?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response)?;
        parse_reply(&response)
    }

    /// Connects and sends `body`; the reply is still to be read.
    fn send(&self, body: &Value, timeout: Duration) -> io::Result<Stream> {
        #[cfg(unix)]
        let mut stream = if let Some(path) = &self.unix {
            Stream::Unix(UnixStream::connect(path)?)
        } else {
            Stream::Tcp(std::net::TcpStream::connect_timeout(
                &SocketAddr::from(([127, 0, 0, 1], self.port)),
                timeout.min(CONNECT),
            )?)
        };
        #[cfg(not(unix))]
        let mut stream = Stream::Tcp(std::net::TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], self.port)),
            timeout.min(CONNECT),
        )?);
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        let bytes = body.to_string();
        write!(
            stream,
            "POST /{}/agent HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{bytes}",
            self.token,
            self.port,
            bytes.len()
        )?;
        Ok(stream)
    }
}

fn parse_reply(response: &[u8]) -> io::Result<Value> {
    // The connection closed before the whole reply: the server may have run the request.
    let boundary = response
        .windows(4)
        .position(|bytes| bytes == b"\r\n\r\n")
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the page server's reply has no body",
            )
        })?;
    let (head, body) = response.split_at(boundary + 4);
    let head = String::from_utf8_lossy(head);
    if let Some(length) = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        && body.len() < length
    {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the page server's reply ended before Content-Length",
        ));
    }
    let body = String::from_utf8_lossy(body);
    match head.split_whitespace().nth(1) {
        Some("200") => Ok(serde_json::from_str(&body)?),
        _ => Err(refused(&body)),
    }
}

/// Whether a request that failed with `error` may have reached the page server: it timed out, the
/// connection closed before the reply, or the queue has no outcome yet.
fn outcome_unknown(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut
            | io::ErrorKind::WouldBlock
            | io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::Other
    )
}

/// The JSON lines of a reply `Page::send` asked for, once its head says 200. A refusal is an
/// error as `Page::request` gives it.
fn reply_lines(
    stream: Stream,
    head: Duration,
    lines: Duration,
) -> io::Result<io::Lines<BufReader<Stream>>> {
    stream.set_read_timeout(Some(head))?;
    let mut reader = BufReader::new(stream);
    let mut status = String::new();
    reader.read_line(&mut status)?;
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the page server's reply has no body",
            ));
        }
        if line == "\r\n" {
            break;
        }
        if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    if status.split_whitespace().nth(1) == Some("200") {
        reader.get_ref().set_read_timeout(Some(lines))?;
        return Ok(reader.lines());
    }
    let mut body = vec![0; length.unwrap_or(0)];
    reader.read_exact(&mut body)?;
    Err(refused(&String::from_utf8_lossy(&body)))
}

/// The error for the page server's refusal, from its reply.
fn refused(body: &str) -> io::Error {
    let value: Value = serde_json::from_str(body).unwrap_or_default();
    let Some(message) = value["error"].as_str() else {
        return io::Error::new(io::ErrorKind::InvalidInput, body.to_owned());
    };
    let kind = value["kind"].as_str().map(str::to_owned);
    io::Error::new(
        match kind.as_deref() {
            Some(http::UNSUPPORTED) => io::ErrorKind::Unsupported,
            Some(http::REFUSED) => io::ErrorKind::PermissionDenied,
            Some(http::BUSY) => io::ErrorKind::ResourceBusy,
            _ => io::ErrorKind::InvalidInput,
        },
        PageError {
            kind,
            id_in_use: value["id_in_use"].as_str().map(str::to_owned),
            message: message.to_owned(),
        },
    )
}

/// An error reply the page server sent, as it sent it.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
struct PageError {
    kind: Option<String>,
    /// The call id the request gave, which another call has.
    id_in_use: Option<String>,
    message: String,
}

fn page_error(error: &io::Error) -> Option<&PageError> {
    error.get_ref()?.downcast_ref()
}

/// Whether the page server whose status is `status` takes the request field `field`. A page server
/// from an older golf refuses fields it does not know.
fn takes(status: &Value, field: &str) -> bool {
    status["takes"]
        .as_array()
        .is_some_and(|fields| fields.iter().any(|f| f == field))
}

/// Whether the page server refused a call before taking it.
fn explicit_refusal(error: &io::Error) -> bool {
    page_error(error)
        .is_some_and(|e| matches!(e.kind.as_deref(), Some(http::REFUSED | http::UNSUPPORTED)))
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// The agent session golf runs in, from its environment.
pub(crate) fn session() -> Option<Session> {
    Harness::detect(&env).session(&env)
}

/// `path` with no `\\?\` prefix, which `canonicalize` gives on Windows and other programs may not
/// take.
pub(crate) fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path,
    }
}

fn exe() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    Ok(plain(exe.canonicalize().unwrap_or(exe)))
}

fn input(file: Option<&Path>) -> io::Result<Value> {
    let text = match file {
        Some(path) if path != Path::new("-") => fs::read_to_string(path)?,
        _ => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text)?;
            text
        }
    };
    Ok(serde_json::from_str(&text)?)
}

fn failed(error: impl std::fmt::Display) -> ExitCode {
    eprintln!("golf: {error}");
    ExitCode::FAILURE
}

/// The page server `golf live` runs for `root`, or why there is none.
fn page(root: &Path) -> io::Result<Page> {
    checked_page(root, false)
}

fn checked_page(root: &Path, allow_stale: bool) -> io::Result<Page> {
    let none = || {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no golf live page server runs for this project: start golf live open as a background \
             command",
        )
    };
    if !http::served(&Project::new(root).out()) {
        return Err(none());
    }
    let (page, failures, final_error) = Page::find_with_final_error(root);
    let page = page.ok_or_else(|| {
        if let Some(error) = final_error {
            return error;
        }
        if failures.iter().any(|failure| failure.contains(OLDER_PAGE)) {
            return io::Error::new(io::ErrorKind::Unsupported, OLDER_PAGE);
        }
        let reason = if failures.is_empty() {
            "missing or stale route status".into()
        } else {
            format!("missing or stale route status: {}", failures.join("; "))
        };
        unreachable_server(&io::Error::new(io::ErrorKind::NotConnected, reason))
    })?;
    page.request(&json!({"request": "status", "session": null}), SHORT)
        .and_then(|status| {
            if !allow_stale && stale_runtime(root, &status) {
                Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Project runtime changed. Run golf live open to restart this project's server.",
                ))
            } else {
                Ok(page)
            }
        })
        .map_err(|e| match e.kind() {
            io::ErrorKind::Unsupported
            | io::ErrorKind::InvalidInput
            | io::ErrorKind::ResourceBusy => e,
            _ => unreachable_server(&e),
        })
}

/// The error for a page server that holds the project's lock but does not answer.
fn unreachable_server(e: &io::Error) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotConnected,
        format!(
            "the project's live process runs but this command cannot reach it ({e}); stop the old process and restart golf live open"
        ),
    )
}

/// What the agent does next, from the page server's status.
fn next(status: &Value) -> &'static str {
    next_for(
        status,
        env("SSH_CONNECTION").is_some() || env("CLAUDE_CODE_REMOTE").is_some(),
        Path::new("/.dockerenv").exists(),
        harness::sandboxed(&env) == Some(true),
    )
}

fn next_for(status: &Value, remote: bool, container: bool, separate_network: bool) -> &'static str {
    let agent = &status["agent"];
    if status["url"].is_null() {
        "The live command route is running, but the page is unavailable (see page_error). Run golf setup diagnose and repair the page."
    } else if separate_network {
        "golf detected a separate network namespace: do not share this loopback page; use a renderer stage reachable by the user's browser."
    } else if container {
        "golf runs in a container: do not share this loopback page unless the user confirms access; use a renderer stage reachable by the user's browser."
    } else if remote {
        "golf runs over SSH or remotely: do not share this loopback page; use a renderer stage reachable by the user's browser."
    } else if status["browser_reachable"] == false {
        "The browser cannot be confirmed to reach this page. Check golf live status and repair the stage route."
    } else if agent["attached"] != true {
        "No agent session uses this page: golf runs outside Claude Code and Codex here. The page \
         shows the model and its versions."
    } else if agent["route"].is_null() {
        "The page cannot wake this session (see agent.reason). Share the URL, show progress, and ask geometry questions one at a time in the main chat."
    } else if agent["confirmed"] == true {
        "Share the URL and show progress as you work. Ask geometry questions in the main chat. For local page events, use golf live reply."
    } else {
        "Share the URL and show progress as you work. Ask geometry questions in the main chat. When the local page sends its test event, acknowledge it with golf live reply."
    }
}

/// Adds the page URLs and the local browser check to an open or status reply.
fn page_route(reply: &mut Value, full: bool) {
    let reason = harness::access_reason(&env)
        .map(str::to_owned)
        .or_else(|| harness::codex_elsewhere(&env).map(|home| harness::remote_workspace(&home)));
    page_route_with_reason(reply, full, reason.as_deref());
}

fn page_route_with_reason(reply: &mut Value, full: bool, reason: Option<&str>) {
    let stage_url = reply["url"].as_str().map(str::to_owned);
    let live_url = stage_url.as_deref().map(|url| format!("{url}live.html"));
    let reached = if reason.is_none() {
        stage_url
            .as_deref()
            .and_then(|url| {
                let address = url.strip_prefix("http://127.0.0.1:")?.split_once('/')?.0;
                let port = address.parse::<u16>().ok()?;
                let mut stream = std::net::TcpStream::connect_timeout(
                    &SocketAddr::from(([127, 0, 0, 1], port)),
                    CONNECT,
                )
                .ok()?;
                stream.set_read_timeout(Some(CONNECT)).ok()?;
                stream.set_write_timeout(Some(CONNECT)).ok()?;
                let path = url.strip_prefix(&format!("http://127.0.0.1:{port}"))?;
                write!(
                    stream,
                    "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
                )
                .ok()?;
                let mut line = String::new();
                BufReader::new(stream).read_line(&mut line).ok()?;
                Some(line.starts_with("HTTP/1.1 200 "))
            })
            .unwrap_or(false)
    } else {
        false
    };
    let reachable = reached && live_url.is_some();
    reply["stage_url"] = json!(stage_url);
    reply["full_page_url"] = json!(live_url);
    reply["url"] = if full {
        reply["full_page_url"].clone()
    } else {
        reply["stage_url"].clone()
    };
    reply["profile"] = json!(match Harness::detect(&env) {
        Harness::Codex => "codex-live",
        _ => "claude-live",
    });
    reply["browser_reachable"] = json!(reachable);
    reply["browser_reachability"] = json!(if reachable {
        "Loopback stage responded here; the user's browser still needs to open it.".to_owned()
    } else if let Some(reason) = reason {
        format!(
            "{reason}: the user's browser cannot be confirmed to reach this loopback page. Use a renderer stage reachable by the user's browser."
        )
    } else {
        "The local page could not be reached here. Check golf live status and repair the stage route."
            .to_owned()
    });
}

/// Adds `setup` to a reply where this session differs from the one `golf setup` checked.
fn with_setup(reply: &mut Value, root: &Path) {
    if harness::unattended(&env).is_some() {
        return;
    }
    if let (Some(said), Some(reply)) = (crate::setup::mismatch(root, &env), reply.as_object_mut()) {
        reply.insert("setup".into(), json!(said));
    }
}

/// Checks and repairs Claude Code's Stop and prompt hooks after the page server has started.
fn wake_setup(root: &Path, exe: &Path) -> Option<String> {
    if Harness::detect(&env) != Harness::ClaudeCode {
        return None;
    }
    if let Some(reason) = harness::unattended(&env) {
        return Some(format!(
            "Stop and UserPromptSubmit hooks not installed: {reason}"
        ));
    }
    let settings_root = claude::hook_root(root, &env);
    let settings = claude::settings_file(&settings_root);
    let attempt = || -> io::Result<bool> {
        claude::supported_version(&env).map_err(io::Error::other)?;
        claude::writable(&settings_root)?;
        let changed = claude::install(&settings_root, exe, root)?;
        match claude::dry_run(root, exe, &format!("open-{}", http::random_hex(8))) {
            Ok(0) => Ok(changed),
            Ok(code) => {
                let _ = claude::remove(&settings_root, root);
                Err(io::Error::other(format!("dry run exited {code}")))
            }
            Err(error) => {
                let _ = claude::remove(&settings_root, root);
                Err(error)
            }
        }
    };
    Some(match attempt() {
        Ok(true) => format!(
            "Stop and UserPromptSubmit hooks installed in {}; remove with golf live hook --remove",
            settings.display()
        ),
        Ok(false) => format!(
            "Stop and UserPromptSubmit hooks checked in {}; remove with golf live hook --remove",
            settings.display()
        ),
        Err(error) => format!(
            "Stop and UserPromptSubmit hooks unavailable ({error}); remove with golf live hook --remove. Model and images still work."
        ),
    })
}

/// One interpreter path, binary build and protocol own a project's Live server.
pub(super) fn runtime_id() -> String {
    let interpreter = crate::project_interpreter();
    let program = Path::new(interpreter.get_program());
    let resolved = if program.is_absolute() {
        program.to_path_buf()
    } else {
        std::env::var_os("PATH")
            .and_then(|paths| {
                std::env::split_paths(&paths)
                    .map(|dir| dir.join(program))
                    .find(|path| path.is_file())
            })
            .unwrap_or_else(|| program.to_path_buf())
    };
    // Preserve the venv's executable name even when it is a symlink to a shared CPython.
    let bytes = serde_json::json!([
        resolved,
        std::env::var("GOLF_PROJECT_RELEASE").ok(),
        crate::build_id::own(),
        golf_live_protocol::PROTOCOL_VERSION,
    ])
    .to_string();
    super::site_push::sha256_hex(bytes.as_bytes())
}

fn stale_runtime(root: &Path, status: &Value) -> bool {
    status["runtime_id"].as_str() != Some(runtime_id().as_str())
        && !matches!(crate::model_artifacts::settings(root), Ok(None))
}

fn stop_stale_server(project: &Project) -> io::Result<bool> {
    let page = checked_page(&project.root, true)?;
    let status = page.request(&json!({"request": "status", "session": session()}), SHORT)?;
    if !stale_runtime(&project.root, &status) {
        return Ok(false);
    }
    page.request(&json!({"request": "stop", "session": session()}), SHORT)?;
    let deadline = Instant::now() + STARTING;
    while http::served(&project.out()) {
        if Instant::now() >= deadline {
            return Err(io::Error::other(
                "The previous project runtime still serves this page. Stop it from its owning session and run golf live open again.",
            ));
        }
        std::thread::sleep(STARTING_POLL);
    }
    Ok(true)
}

/// `golf live open` where a page server runs, or is starting: attaches the session to it.
/// Attaches to the page server that holds the project's lock. `None` when no process holds the lock
/// any more: the server exited after the caller saw it, so the caller can start a new one.
fn attach_running(root: &Path, exe: &Path, full: bool) -> Option<ExitCode> {
    let deadline = Instant::now() + STARTING;
    loop {
        let (page, failures, final_error) = Page::find_with_final_error(root);
        if failures.iter().any(|reason| reason.contains(OLDER_PAGE)) {
            return Some(failed(OLDER_PAGE));
        }
        if let Some(error) = final_error {
            return Some(failed(error));
        }
        if page.is_none() && !http::served(&Project::new(root).out()) {
            return None;
        }
        let attached = page.map(|page| {
            let status = page.request(&json!({"request": "status", "session": session()}), SHORT);
            if status.is_ok_and(|status| stale_runtime(root, &status)) {
                return (
                    page,
                    Err(io::Error::other(
                        "Project runtime changed. Run golf live open again.",
                    )),
                    None,
                );
            }
            let hook = wake_setup(root, exe);
            let agent = harness::agent(root, exe, &env);
            let reply = page.request(&json!({"request": "attach", "agent": agent}), SHORT);
            (page, reply, hook)
        });
        match attached {
            Some((page, Ok(mut status), hook)) => {
                status["route_used"] = json!(page.route());
                status["route_failures"] = json!(page.failures());
                status["already_running"] = json!(true);
                page_route(&mut status, full);
                if let Some(hook) = hook {
                    status["hook_setup"] = json!(hook);
                }
                status["next"] = json!(next(&status));
                renderer_message(&mut status);
                with_setup(&mut status, root);
                println!("{status:#}");
                return Some(ExitCode::SUCCESS);
            }
            Some((_, Err(e), _))
                if !matches!(
                    e.kind(),
                    io::ErrorKind::NotConnected
                        | io::ErrorKind::ConnectionRefused
                        | io::ErrorKind::NotFound
                ) =>
            {
                return Some(failed(e));
            }
            other if Instant::now() >= deadline => {
                let e = match other {
                    Some((_, Err(e), _)) => e,
                    _ => io::Error::new(io::ErrorKind::NotFound, failures.join("; ")),
                };
                return Some(failed(unreachable_server(&e)));
            }
            _ => std::thread::sleep(STARTING_POLL),
        }
    }
}

/// `golf live open`: serves the page until stopped, or attaches to the one served already.
fn open(
    project: Project,
    settings: Settings,
    exe: &Path,
    full: bool,
    no_browser: bool,
    dev_assets: Option<PathBuf>,
) -> ExitCode {
    if http::served(&project.out())
        && let Some(status) = http::Status::read(&project.out())
    {
        if dev_assets.is_some() {
            return failed(super::invalid(
                "stop the live server before selecting development assets",
            ));
        }
        let attach = if status.runtime_id == runtime_id() {
            true
        } else {
            match stop_stale_server(&project) {
                Ok(stopped) => !stopped,
                Err(error) => return failed(error),
            }
        };
        // The server can exit after the check above. Then this process starts a new one.
        if attach && let Some(code) = attach_running(&project.root, exe, full) {
            return code;
        }
    }
    let live = Live::new(project.clone());
    if let Some(folder) =
        dev_assets.or_else(|| std::env::var_os("GOLF_LIVE_DEV_ASSETS").map(PathBuf::from))
    {
        let assets = match super::dev::Assets::new(&folder) {
            Ok(assets) => assets,
            Err(error) => return failed(error),
        };
        if live.dev_assets.set(assets).is_err() {
            return failed(super::invalid("development assets are already set"));
        }
    }
    live.serve_commands();
    // Held calls still require the caller checks at the Unix socket.
    if harness::sandboxed(&env) == Some(false)
        && let Err(e) = live.hold(Server::new(project.clone(), settings))
    {
        eprintln!("golf live open: worker unavailable ({e}); commands will run locally");
    }
    match live.open_page() {
        Ok(url) => live.start_browser(
            url.as_deref(),
            no_browser.then(|| super::NO_BROWSER.to_owned()),
        ),
        // Another golf live open started one first.
        Err(e) if e.kind() == io::ErrorKind::ResourceBusy => {
            return attach_running(&project.root, exe, full).unwrap_or_else(|| {
                failed(unreachable_server(&io::Error::new(
                    io::ErrorKind::NotFound,
                    "the server that started first has exited",
                )))
            });
        }
        Err(e) => return failed(e),
    }
    let hook = wake_setup(&project.root, exe);
    if let Some(agent) = harness::agent(&project.root, exe, &env)
        && let Err(e) = live.attach(agent)
    {
        return failed(e);
    }
    let mut status = live.status(session().as_ref());
    page_route(&mut status, full);
    if let Some(hook) = hook {
        status["hook_setup"] = json!(hook);
    }
    status["next"] = json!(next(&status));
    renderer_message(&mut status);
    with_setup(&mut status, &project.root);
    println!("{status:#}");
    // Claude Code does not stop a server started with setsid, so it stops when Claude Code does.
    // Without that process, it stops once nothing uses the page for a while.
    let owner = env("CLAUDE_PID")
        .and_then(|pid| pid.parse::<u32>().ok())
        .and_then(|pid| Some((pid, claude::started_at(pid)?)));
    let unused = crate::settings::seconds_from(UNUSED_VARIABLE).unwrap_or(UNUSED);
    let owner_poll = crate::settings::seconds_from(OWNER_POLL_VARIABLE).unwrap_or(OWNER_POLL);
    let mut loop_record = LoopRecord::from_env("owner");
    loop {
        std::thread::sleep(owner_poll);
        let now = Instant::now();
        if should_stop_live(&live, owner, unused, now) {
            live.stopped.store(true, Ordering::SeqCst);
        }
        if let Some(record) = &mut loop_record {
            record.record(now, false);
        }
        if live.stopped.load(Ordering::SeqCst) {
            live.browser_stopped();
            return ExitCode::SUCCESS;
        }
    }
}

/// Whether `golf live open` should stop at `now`: its owner ended or it has been unused for
/// `unused`, and no command is running.
fn should_stop_live(
    live: &Live,
    owner: Option<(u32, i64)>,
    unused: Duration,
    now: Instant,
) -> bool {
    let due = match owner {
        Some((pid, started)) => !claude::still_running(pid, started),
        None => live.unused_for(now).is_some_and(|quiet| quiet >= unused),
    };
    due && !live.working(now)
}

/// How long `golf live open` serves a page nothing uses, where no Claude Code process owns it.
const UNUSED: Duration = Duration::from_secs(2 * 60 * 60);
/// Seconds that replace `UNUSED`, for tests.
const UNUSED_VARIABLE: &str = "GOLF_LIVE_TEST_LIVE_UNUSED";

/// Resolves the features `golf live message` or `close` shows, in this process.
fn resolve_features(
    project: &Project,
    settings: &Settings,
    arguments: &mut Value,
) -> io::Result<()> {
    super::resolve_features(arguments, &mut |request| {
        crate::model_artifacts::resolve_feature(&project.root, settings, request)
            .map_err(io::Error::other)
    })
}

/// Runs a Claude Code hook. Missing input or a missing page exits 0.
pub(crate) fn hook(project: &Path, prompt: bool) -> ExitCode {
    if env("CLAUDE_CODE_REMOTE").is_some_and(|v| !v.is_empty()) {
        return ExitCode::SUCCESS;
    }
    let Ok(root) = project.canonicalize() else {
        return ExitCode::SUCCESS;
    };
    let mut input = String::new();
    let _ = io::stdin().take(MAX_HOOK_INPUT).read_to_string(&mut input);
    if prompt {
        if let Some(output) = claude::prompt_hook(&plain(root), &input, &env) {
            println!("{output}");
        }
        ExitCode::SUCCESS
    } else {
        ExitCode::from(claude::hook(&plain(root), &input, &env))
    }
}

pub(super) fn status_with_hook_error(root: &Path, mut value: Value) -> Value {
    if let Some(error) = claude::hook_error(root) {
        value["hook_error"] = error;
    }
    renderer_message(&mut value);
    value
}

fn renderer_message(reply: &mut Value) {
    if reply["renderer_stage"]["status"] == "failed"
        && let Some(reason) = reply["renderer_stage"]["error"].as_str()
    {
        reply["renderer_message"] = json!(crate::renderer_stage::failure_message(reason));
    }
}

/// The newest selection of the shown generation, from the local page or the Site. A cleared
/// selection (null) counts as a value. A value from an older generation is never printed: it gives
/// `stale` only when it is newer than every current value.
fn chosen_selection(reply: &Value, generation: &str) -> Result<Value, super::SelectionError> {
    let local = (
        &reply["golf_selection"],
        reply["local_at"].as_u64().unwrap_or(0),
    );
    let site = reply["site_at"]
        .as_u64()
        .map(|at| (&reply["site_selection"], at));
    let current =
        |value: &Value| value.is_null() || value["generation"].as_str() == Some(generation);
    let candidates = || std::iter::once(local).chain(site);
    // Ties keep the local value, which comes first.
    let chosen = candidates().filter(|(value, _)| current(value)).fold(
        None,
        |best: Option<(&Value, u64)>, next| match best {
            Some(best) if best.1 >= next.1 => Some(best),
            _ => Some(next),
        },
    );
    let newest_stale = candidates()
        .filter(|(value, _)| !current(value))
        .map(|(_, at)| at)
        .max();
    let result = match (chosen, newest_stale) {
        (Some((value, at)), stale) if !value.is_null() || stale.is_none_or(|stale| stale <= at) => {
            json!({"golf_selection": value})
        }
        (_, Some(_)) => json!({"golf_selection": null, "stale": true}),
        _ => json!({"golf_selection": null}),
    };
    super::validate_selection(&result["golf_selection"])?;
    Ok(result)
}

/// The `golf live` commands.
pub(crate) fn run(
    command: LiveCommand,
    project: Project,
    settings: Settings,
    dev_assets: Option<PathBuf>,
) -> ExitCode {
    if dev_assets.is_some() && !matches!(command, LiveCommand::Open { .. }) {
        return failed(super::invalid(
            "--dev-assets requires golf live or golf live open",
        ));
    }
    let exe = match exe() {
        Ok(exe) => exe,
        Err(e) => return failed(e),
    };
    let project = Project::new(plain(project.root));
    let root = project.root.clone();
    let request = |body: Value, timeout| page(&root).and_then(|page| page.request(&body, timeout));
    let sends_page = matches!(
        command,
        LiveCommand::Message { .. } | LiveCommand::Close { .. } | LiveCommand::Post { .. }
    );
    let result = match command {
        LiveCommand::Open {
            full, no_browser, ..
        } => return open(project, settings, &exe, full, no_browser, dev_assets),
        LiveCommand::Message { file } => input(file.as_deref()).and_then(|mut arguments| {
            resolve_features(&project, &settings, &mut arguments)?;
            let body = json!({"request": "message", "session": session(), "arguments": arguments});
            if (!http::served(&project.out()) || http::Status::read(&project.out()).is_none())
                && crate::page::recorded_page(&project)?.is_some()
            {
                super::headless::request(&root, body)
            } else {
                request(body, FINISH)
            }
        }),
        LiveCommand::Close { file } => input(file.as_deref()).and_then(|mut arguments| {
            resolve_features(&project, &settings, &mut arguments)?;
            let body = json!({"request": "close", "session": session(), "arguments": arguments});
            if (!http::served(&project.out()) || http::Status::read(&project.out()).is_none())
                && crate::page::recorded_page(&project)?.is_some()
            {
                super::headless::request(&root, body)
            } else {
                request(body, FINISH)
            }
        }),
        LiveCommand::Post { name, file, clear } => {
            let mut text = String::new();
            if !clear
                && file.is_none()
                && let Err(error) = io::stdin().read_to_string(&mut text)
            {
                return failed(error);
            }
            crate::page::post(&root, &name, clear, &text, file.as_deref())
        }
        LiveCommand::Status => (match checked_page(&root, true) {
            Ok(page) => page
                .request(&json!({"request": "status", "session": session()}), SHORT)
                .map(|mut value| {
                    value["route_used"] = json!(page.route());
                    value["route_failures"] = json!(page.failures());
                    if Harness::detect(&env) == Harness::ClaudeCode {
                        let settings = claude::settings_file(&claude::hook_root(&root, &env));
                        value["hook_settings"] = json!(settings);
                        if let Some(note) = harness::other_project(&root, &env) {
                            value["hook_note"] = json!(note);
                        }
                    }
                    value
                }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(json!({"running": false,
                "command_routes": null, "page_access": "unavailable", "wake": null,
                "next": "Start golf live open where commands run, as a background command"})),
            Err(e) => Err(e),
        })
        .map(|mut value| {
            page_route(&mut value, false);
            value["next"] = json!(next(&value));
            status_with_hook_error(&root, value)
        }),
        LiveCommand::Selection => {
            let selection = match page(&root) {
                Ok(page) => page
                    .request(
                        &json!({"request": "selection", "session": null, "mark": false}),
                        SHORT,
                    )
                    .and_then(|reply| {
                        chosen_selection(&reply, &page.generation)
                            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
                    }),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    Ok(json!({"golf_selection": null}))
                }
                Err(error) => Err(error),
            };
            return match selection {
                Ok(value) => {
                    println!("{value}");
                    ExitCode::SUCCESS
                }
                Err(error) => failed(error),
            };
        }
        LiveCommand::Reply { id, text } => {
            let text = match text.as_slice() {
                [dash] if dash == "-" => {
                    let mut text = String::new();
                    match io::stdin().read_to_string(&mut text) {
                        Ok(_) => text,
                        Err(e) => return failed(e),
                    }
                }
                words => words.join(" "),
            };
            request(
                json!({"request": "reply", "session": session(), "id": id, "text": text}),
                SHORT,
            )
        }
        LiveCommand::Check => {
            let check = harness::check(&root, &exe, &env);
            println!("{check:#}");
            return match check["ok"] == true {
                true => ExitCode::SUCCESS,
                false => ExitCode::FAILURE,
            };
        }
        LiveCommand::Stop { force } => checked_page(&root, true).and_then(|page| {
            let mut stop = json!({"request": "stop", "session": session()});
            if force {
                let status = page.request(&json!({"request": "status", "session": null}), SHORT)?;
                if !takes(&status, "force") {
                    return Err(io::Error::other(
                        "this project's page server runs an older golf, which takes no --force: \
                         stop it from the session that has the page",
                    ));
                }
                stop["force"] = json!(true);
            }
            page.request(&stop, SHORT)
        }),
        LiveCommand::Hook { install: true, .. } => {
            let settings_root = claude::hook_root(&root, &env);
            claude::supported_version(&env)
                .map_err(io::Error::other)
                .and_then(|_| claude::install(&settings_root, &exe, &root))
                .map(|changed| {
                    json!({"settings": claude::settings_file(&settings_root), "changed": changed,
                    "hooks": {"Stop": claude::hook_entry_for(&exe, &root, "Stop"),
                        "UserPromptSubmit": claude::hook_entry_for(&exe, &root, "UserPromptSubmit")}})
                })
        }
        LiveCommand::Hook { remove: true, .. } => {
            let settings_root = claude::hook_root(&root, &env);
            let settings = claude::settings_file(&settings_root);
            claude::remove(&settings_root, &root)
                .map(|changed| json!({"settings": settings, "changed": changed}))
        }
        LiveCommand::Hook { prompt, .. } => return hook(&root, prompt),
        LiveCommand::SiteConnect => {
            let mut text = String::new();
            let parsed = io::stdin().read_to_string(&mut text).and_then(|_| {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    Ok(super::site_push::ConnectInput::default())
                } else {
                    serde_json::from_str::<super::site_push::ConnectInput>(trimmed)
                        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput,
                            "Expected optional url, bearer_token and write_key strings or rotate_write_key: true"))
                }
            });
            parsed.and_then(|input| {
                let mut body = serde_json::to_value(input)?;
                body["request"] = json!("site_connect");
                request(body, SHORT)
            })
        }
    };
    match result {
        Ok(mut value) => {
            if sends_page {
                match crate::page::send(&root) {
                    Ok(Some(send)) => value["page"] = send,
                    Err(error) => value["page_warning"] = json!(error.to_string()),
                    Ok(None) => {}
                }
            }
            with_setup(&mut value, &root);
            println!("{value:#}");
            ExitCode::SUCCESS
        }
        Err(e) => failed(e),
    }
}

pub(super) fn request_on_server(root: &Path, body: Value) -> io::Result<Value> {
    page(root)?.request(&body, FINISH)
}

pub(super) fn record_on_server(
    root: &Path,
    tool: &str,
    arguments: &Value,
    call: impl FnOnce() -> Outcome,
) -> Outcome {
    let page = page(root);
    let mut outcome = begin_finish(page, session(), tool, arguments, false, call);
    outcome.value["worker"] = json!("local");
    outcome
}

/// Runs a CAD command, recording it on the page where `golf live` serves one. Where this command
/// runs outside a sandbox, the live process runs it on the worker it holds, a new one where
/// `fresh`; otherwise, or where it refuses, `call` runs it here. The command runs whatever happens
/// to the record.
pub(crate) fn report(
    root: &Path,
    session: Option<Session>,
    tool: &str,
    arguments: &Value,
    settings: &Settings,
    fresh: bool,
    call: impl FnOnce() -> Outcome,
) -> Outcome {
    let out = Project::new(root).out();
    if !http::served(&out) || http::Status::read(&out).is_none() {
        if crate::page::recorded_page(&Project::new(root))
            .ok()
            .flatten()
            .is_some()
        {
            return super::headless::record(root, tool, arguments, call);
        }
        let mut outcome = call();
        outcome.value["worker"] = json!("local");
        return outcome;
    }
    let (page, unreached) = Page::find_with_failures(root);
    let status = page.as_ref().and_then(|page| {
        page.request(&json!({"request": "status", "session": session}), SHORT)
            .ok()
    });
    if status
        .as_ref()
        .is_some_and(|status| stale_runtime(root, status))
    {
        return golf_live_protocol::ErrorReply::new(
            golf_live_protocol::ErrorKind::Script,
            "Project runtime changed. Run golf live open to restart this project's server.",
        )
        .into();
    }
    let own = crate::build_id::own();
    // A live process from before build ids gives none, and no warning.
    let mut worker_warning = None;
    let mut worker_reason = None;
    let mut another_build = status
        .as_ref()
        .and_then(|status| status["build"].as_str())
        .is_some_and(|build| own != Some(build));
    if let (Some(page), Some(status)) = (&page, &status)
        && !another_build
        && call::TOOLS.contains(&tool)
        && cfg!(target_os = "linux")
        && page.route() == "unix"
        && harness::sandboxed(&env) == Some(false)
    {
        let command = json!({
            "tool": tool,
            "arguments": arguments,
            "session": session,
            "settings": settings,
            "environment": std::env::vars_os()
                .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
                .collect::<std::collections::BTreeMap<_, _>>(),
            "build": own,
            "fresh_worker": fresh,
        });
        match held(root, page, status, command) {
            Held::Ran(mut outcome) => {
                outcome.value["worker"] = json!("held");
                return outcome;
            }
            Held::Refused {
                another_build: other,
                worker,
                reason,
            } => {
                another_build = other;
                worker_warning =
                    worker.map(|reason| format!("{reason}; this command ran in its own process"));
                worker_reason = Some(reason);
            }
        }
    }
    if status
        .as_ref()
        .is_some_and(|status| status["worker"] == true)
        && worker_reason.is_none()
    {
        let reason = if another_build {
            "build differs"
        } else if !call::TOOLS.contains(&tool) {
            "tool not held"
        } else if !cfg!(target_os = "linux") {
            "not Linux"
        } else if page.as_ref().is_some_and(|page| page.route() != "unix") {
            "route is tcp/queue, not unix"
        } else if env("CLAUDE_PID").is_none() {
            "CLAUDE_PID unset"
        } else if harness::sandboxed(&env) != Some(false) {
            "command is sandboxed or its network could not be checked"
        } else {
            "held call unavailable"
        };
        worker_reason = Some(reason.to_owned());
    }
    let build_warning = another_build.then_some(ANOTHER_BUILD);
    let caller = status
        .as_ref()
        .is_some_and(|status| takes(status, "caller"));
    let route = page.as_ref().and_then(|page| {
        (page.route() == "queue" || !page.failures().is_empty())
            .then(|| (page.route(), page.failures().to_vec()))
    });
    let page =
        page.ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, unreached.join("; ")));
    let mut outcome = begin_finish(page, session, tool, arguments, caller, call);
    outcome.value["worker"] = json!("local");
    if let Some((used, failures)) = route {
        outcome.value["route_used"] = json!(used);
        outcome.value["route_failures"] = json!(failures);
    }
    if let Some(warning) = build_warning {
        outcome.value["build_warning"] = json!(warning);
    }
    if let Some(warning) = worker_warning {
        outcome.value["worker_warning"] = json!(warning);
    }
    if status
        .as_ref()
        .is_some_and(|status| status["worker"] == true)
        && let Some(reason) = worker_reason
        && !(another_build && reason == "build differs")
        && !(outcome.value.get("worker_warning").is_some()
            && outcome.value["worker_warning"]
                .as_str()
                .is_some_and(|warning| warning.contains(&reason)))
    {
        outcome.value["worker_reason"] = json!(reason);
    }
    outcome
}

/// What the live process did with a call.
enum Held {
    /// It took it: this is the outcome, or "outcome unknown" where none arrived.
    Ran(Outcome),
    /// It refused before taking it, or there was none to take it. `worker` is why its worker did
    /// not start, where that is why.
    Refused {
        another_build: bool,
        worker: Option<String>,
        reason: String,
    },
}

/// Sends `request`, a call's fields but its id and token, to the live process's worker.
fn held(root: &Path, page: &Page, status: &Value, mut request: Value) -> Held {
    let refused = |reason: String| Held::Refused {
        another_build: false,
        worker: None,
        reason,
    };
    let own = crate::build_id::own();
    if status["call"]["build"].as_str().is_none() || own.is_none() {
        return refused("held call build unavailable".into());
    }
    let Ok(token) = call::read_token(&Project::new(root).out()) else {
        return refused("held call token unavailable".into());
    };
    let id = http::random_hex(ID_BYTES);
    request["request"] = json!("call");
    request["id"] = json!(id);
    request["token"] = json!(token);
    // A request that was not sent whole was not taken.
    let Ok(stream) = page.send(&request, CONNECT) else {
        return refused("held call could not be sent".into());
    };
    let quiet = crate::settings::seconds_from(QUIET_VARIABLE).unwrap_or(QUIET);
    let reconnect = crate::settings::seconds_from(RECONNECT_VARIABLE).unwrap_or(RECONNECT);
    let mut accepted = false;
    // Any other reply, or none, may come after the call was taken: the caller follows its id.
    let mut reply = match reply_lines(stream, quiet, quiet) {
        Err(ref e) if let Some(id) = page_error(e).and_then(|e| e.id_in_use.as_deref()) => {
            return Held::Ran(Outcome::from(golf_live_protocol::ErrorReply::new(
                golf_live_protocol::ErrorKind::BadRequest,
                format!(
                    "the live page's process has another call with the id {id}, so this command \
                     did not run: run it again"
                ),
            )));
        }
        Err(ref e) if explicit_refusal(e) => return refused(format!("held call refused: {e}")),
        reply => reply,
    };
    let mut reconnects = 0;
    loop {
        if let Ok(lines) = reply {
            match follow(lines, &mut accepted) {
                Followed::Refused {
                    another_build,
                    worker,
                    reason,
                } => {
                    return Held::Refused {
                        another_build,
                        worker,
                        reason: format!("held call refused: {reason}"),
                    };
                }
                Followed::Ran(outcome) => return Held::Ran(outcome),
                Followed::Unknown => break,
                Followed::Lost => {}
            }
        }
        reconnects += 1;
        if reconnects > MAX_RECONNECTS {
            break;
        }
        // A live process that cannot be reached, or refuses the lookup, is gone or restarted.
        reply = lookup(page, &token, &id, quiet, reconnect);
        if reply.is_err() {
            break;
        }
    }
    Held::Ran(unknown(&id))
}

/// How long the reply to a call may be silent: the live process sends a line every 5 seconds.
const QUIET: Duration = Duration::from_secs(15);
/// Seconds that replace `QUIET`, for tests.
const QUIET_VARIABLE: &str = "GOLF_LIVE_TEST_QUIET";
/// The random bytes of a call id.
const ID_BYTES: usize = 8;
/// How many times a caller asks for a call again after a lost connection.
const MAX_RECONNECTS: usize = 20;
/// How long a lookup tries to connect for: a call is cancelled 5 seconds after its caller is gone.
const RECONNECT: Duration = Duration::from_secs(3);
/// Seconds that replace `RECONNECT`, for tests.
const RECONNECT_VARIABLE: &str = "GOLF_LIVE_TEST_RECONNECT";
const RECONNECT_POLL: Duration = Duration::from_millis(250);

/// How the lines of a call's reply ended.
enum Followed {
    Refused {
        another_build: bool,
        worker: Option<String>,
        reason: String,
    },
    Ran(Outcome),
    /// The live process does not know the call, or no longer keeps its outcome.
    Unknown,
    /// The connection ended before the last line.
    Lost,
}

/// Reads a call's lines, printing its phases, until its last line or the connection's end.
/// Remember acceptance across reconnects to avoid running an accepted command twice.
fn follow(lines: io::Lines<BufReader<Stream>>, accepted: &mut bool) -> Followed {
    for line in lines {
        let Ok(value) = line.map(|line| serde_json::from_str::<Value>(&line)) else {
            return Followed::Lost;
        };
        let Ok(value) = value else {
            return Followed::Lost;
        };
        if let Some(reason) = value["refused"].as_str() {
            return match accepted {
                true => Followed::Unknown,
                false => Followed::Refused {
                    another_build: reason == "build",
                    worker: (reason == "worker")
                        .then(|| value["reason"].as_str().unwrap_or("").to_owned()),
                    reason: value["reason"].as_str().unwrap_or(reason).to_owned(),
                },
            };
        }
        if value["accepted"] == true {
            *accepted = true;
        }
        if let Some(phase) = value["phase"].as_str() {
            eprintln!("golf: {phase}");
        }
        if value.get("unknown").is_some() || value.get("expired").is_some() {
            return Followed::Unknown;
        }
        if let Ok(outcome) = serde_json::from_value::<Outcome>(value["outcome"].clone()) {
            return Followed::Ran(outcome);
        }
    }
    Followed::Lost
}

/// Asks the live process for call `id` again while the request or its reply's head is lost, or the
/// reply is not the page server's own, for `reconnect`. The page server's error reply ends it.
fn lookup(
    page: &Page,
    token: &str,
    id: &str,
    quiet: Duration,
    reconnect: Duration,
) -> io::Result<io::Lines<BufReader<Stream>>> {
    let request = json!({"request": "lookup", "token": token, "id": id});
    let deadline = Instant::now() + reconnect;
    loop {
        let left = deadline
            .saturating_duration_since(Instant::now())
            .max(RECONNECT_POLL);
        match page
            .send(&request, CONNECT)
            .and_then(|stream| reply_lines(stream, left, quiet))
        {
            Ok(lines) => return Ok(lines),
            Err(e) if page_error(&e).is_some() || Instant::now() >= deadline => return Err(e),
            Err(_) => std::thread::sleep(RECONNECT_POLL),
        }
    }
}

/// The reply where the live process may have run the command and its outcome did not arrive.
fn unknown(id: &str) -> Outcome {
    Outcome::from(golf_live_protocol::ErrorReply::new(
        golf_live_protocol::ErrorKind::OutcomeUnknown,
        format!(
            "outcome unknown: the live page's process may have run this command (call {id}), \
             and its reply did not arrive. check the project and live activity before you \
             run the command again"
        ),
    ))
}

/// Runs the command here, recorded on the page with `begin` and `finish`. With `caller`, `begin`
/// gives this process's number, so the page server stays up until the command finishes.
fn begin_finish(
    page: Result<Page, io::Error>,
    session: Option<Session>,
    tool: &str,
    arguments: &Value,
    caller: bool,
    call: impl FnOnce() -> Outcome,
) -> Outcome {
    let mut begin =
        json!({"request": "begin", "tool": tool, "arguments": arguments, "session": session});
    if caller {
        begin["caller"] = json!(std::process::id());
    }
    let begun = page.and_then(|page| page.request(&begin, SHORT).map(|reply| (page, reply)));
    let (page, reply) = match begun {
        Ok(begun) => begun,
        Err(e) => {
            let mut outcome = call();
            let warning = match e.kind() {
                io::ErrorKind::InvalidInput => Some(e.to_string()),
                _ => Some(unreachable_server(&e).to_string()),
            };
            if let Some(warning) = warning {
                outcome.value["live_warning"] =
                    json!(format!("not shown on the live page: {warning}"));
            }
            return outcome;
        }
    };
    let mut outcome = call();
    if let Some(note) = reply["note"].as_str() {
        outcome.value["live_warning"] = json!(note);
    }
    if reply["entry"].is_null() {
        return outcome;
    }
    let finish = json!({"request": "finish", "entry": reply["entry"], "outcome": outcome});
    match page
        .request(&finish, FINISH)
        .and_then(|value| Ok(serde_json::from_value::<Outcome>(value)?))
    {
        Ok(shown) => shown,
        Err(e) => {
            outcome.value["live_warning"] = json!(format!("not recorded on the live page: {e}"));
            outcome
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(generation: &str, at: u64) -> Value {
        json!({"format":5,"generation":generation,"version":null,"at":at,"groups":[],
            "tree":{"selected":null,"hidden":[]},"revisions":null,
            "sections":[{"name":"user","plane":[0,0,1,2],"by":"user","on":false}],
            "omitted":0,"unsupported":0})
    }

    #[test]
    fn golf_live_selection_reads_the_newer_site_value() {
        let live = selection("current", 100);
        let mut site = selection("current", 200);
        site["sections"] = json!([{"name":"cut","plane":[1,0,0,3],"by":"agent","on":true}]);
        for (site_at, expected) in [(200, &site), (50, &live)] {
            assert_eq!(
                chosen_selection(
                    &json!({"golf_selection":live,"local_at":100,
                "site_selection":site,"site_at":site_at}),
                    "current"
                )
                .expect("current selection"),
                json!({"golf_selection":expected})
            );
        }
        assert_eq!(
            chosen_selection(
                &json!({"golf_selection":live,"local_at":100,
            "site_selection":null,"site_at":300}),
                "current"
            )
            .expect("Site clear"),
            json!({"golf_selection":null})
        );
    }

    #[test]
    fn selection_reader_refuses_old_format_and_invalid_sections() {
        let mut value = selection("current", 1);
        value["format"] = json!(4);
        assert_eq!(
            chosen_selection(&json!({"golf_selection":value}), "current")
                .expect_err("format four refused")
                .to_string(),
            "golf selection requires format 5; reload the page to replace an older selection"
        );
        value["format"] = json!(5);
        value["sections"][0]["plane"] = json!([0, 0, 2, 0]);
        assert_eq!(
            chosen_selection(&json!({"site_selection":value,"site_at":2}), "current")
                .expect_err("non-unit plane refused")
                .to_string(),
            "selection requires a valid format 5 record or null"
        );
    }

    #[test]
    fn a_live_clear_after_a_site_selection_is_printed() {
        assert_eq!(
            chosen_selection(
                &json!({"golf_selection":null,"local_at":2,
            "site_selection":selection("current", 1),"site_at":1}),
                "current"
            )
            .expect("local clear"),
            json!({"golf_selection":null})
        );
    }

    #[test]
    fn a_newer_stale_site_does_not_hide_the_current_local_selection() {
        let local = selection("current", 100);
        assert_eq!(
            chosen_selection(
                &json!({"golf_selection":local,"local_at":100,
            "site_selection":selection("old", 200),"site_at":200}),
                "current"
            )
            .expect("current local selection"),
            json!({"golf_selection":local})
        );
    }

    #[test]
    fn a_stale_site_value_is_not_printed() {
        assert_eq!(
            chosen_selection(
                &json!({"golf_selection":null,
            "site_selection":selection("old", 200),"site_at":200}),
                "current"
            )
            .expect("stale selection"),
            json!({"golf_selection":null,"stale":true})
        );
    }

    #[test]
    fn queue_only_site_connect_rejects_credentials_before_creating_a_file() {
        let folder = tempfile::tempdir().expect("queue folder");
        let page = Page {
            port: 0,
            token: String::new(),
            agent_token: None,
            generation: String::new(),
            agent_attached: false,
            #[cfg(unix)]
            unix: None,
            queue: Some((folder.path().to_owned(), "queue-generation".into())),
            failures: vec![],
            takes: vec![],
        };
        let error = page
            .request(
                &json!({"request":"site_connect","bearer_token":"private"}),
                SHORT,
            )
            .expect_err("queue persists requests");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            std::fs::read_dir(folder.path())
                .expect("read queue")
                .count(),
            0
        );
    }

    #[test]
    fn a_truncated_http_reply_is_an_unknown_outcome() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 18\r\n\r\n{\"done\":true}";
        let error = parse_reply(response).expect_err("the reply is short");
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        assert!(outcome_unknown(&error));
        assert_eq!(
            parse_reply(b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"done\":true}")
                .expect("complete reply"),
            json!({"done":true})
        );
    }

    #[test]
    fn stage_is_default_and_remote_browser_is_not_claimed_reachable() {
        let live = "http://127.0.0.1:43127/";
        let mut reply = json!({"url": live});
        page_route_with_reason(&mut reply, false, Some("golf runs over SSH"));
        assert_eq!(reply["url"], live);
        assert_eq!(reply["stage_url"], reply["url"]);
        assert_eq!(reply["full_page_url"], format!("{live}live.html"));
        assert_eq!(reply["browser_reachable"], false);
        assert!(
            reply["browser_reachability"]
                .as_str()
                .expect("reason")
                .contains("renderer stage reachable")
        );
        let mut full = json!({"url": live});
        page_route_with_reason(&mut full, true, Some("golf runs over SSH"));
        assert_eq!(full["url"], reply["full_page_url"]);
        assert_eq!(full["stage_url"], reply["url"]);
    }

    #[test]
    fn separate_network_does_not_claim_a_sandbox() {
        let status = json!({"url": "http://127.0.0.1/live.html", "agent": {"attached": true}});
        let advice = next_for(&status, false, false, true);
        assert!(advice.contains("separate network namespace"));
        assert!(advice.contains("renderer stage reachable"));
        assert!(!advice.contains("golf render"));
        assert!(!advice.contains("sandbox"));
    }

    #[test]
    fn a_separate_network_is_named_before_ssh_and_containers() {
        let status = json!({"url": "http://127.0.0.1/live.html", "agent": {"attached": true}});
        assert!(next_for(&status, true, true, true).contains("separate network namespace"));
        assert!(next_for(&status, true, true, false).contains("container"));
        assert!(next_for(&status, true, false, false).contains("SSH"));
    }

    #[test]
    fn a_verbatim_path_is_plain_so_the_project_folder_prefixes_it() {
        // `canonicalize` gives `\\?\C:\...` on Windows; the project folder is plain.
        assert_eq!(
            plain(PathBuf::from(r"\\?\C:\p\a.py")),
            PathBuf::from(r"C:\p\a.py")
        );
        assert_eq!(
            plain(PathBuf::from(r"\\?\UNC\host\share\a.py")),
            PathBuf::from(r"\\?\UNC\host\share\a.py")
        );
        assert_eq!(plain(PathBuf::from("/p/a.py")), PathBuf::from("/p/a.py"));
    }

    #[test]
    fn only_the_page_servers_own_refusal_lets_a_command_run_here() {
        let refusal =
            refused(r#"{"error": "the call token is not this live process's", "kind": "refused"}"#);
        assert!(explicit_refusal(&refusal));
        assert_eq!(
            refusal.to_string(),
            "the call token is not this live process's"
        );
        // An error reply with no kind, one that is not the page server's, and an error of the
        // connection may all come after the call was taken.
        assert!(!explicit_refusal(&refused(
            r#"{"error": "other", "kind": null}"#
        )));
        assert!(!explicit_refusal(&refused("")));
        assert!(page_error(&refused("<html>502</html>")).is_none());
        assert!(!explicit_refusal(&io::Error::from(
            io::ErrorKind::PermissionDenied
        )));
        let in_use = refused(
            r#"{"error": "the call id 0123456789abcdef is in use", "kind": "refused", "id_in_use": "0123456789abcdef"}"#,
        );
        assert_eq!(
            page_error(&in_use).and_then(|e| e.id_in_use.as_deref()),
            Some("0123456789abcdef")
        );
    }

    #[test]
    fn production_call_timers_keep_their_margins() {
        assert!(super::super::calls::HEARTBEAT * 3 <= QUIET);
        assert!(RECONNECT < super::super::calls::GONE);
    }

    #[test]
    fn unused_page_stops_at_the_limit_unless_requested_open_or_working() {
        let folder = tempfile::tempdir().expect("project folder");
        let live = Live::new(Project::new(folder.path()));
        let limit = Duration::from_secs(10);
        let start = Instant::now();
        live.requested_at(start);

        // Stops at the limit and not before.
        assert!(!should_stop_live(
            &live,
            None,
            limit,
            start + limit - Duration::from_millis(1)
        ));
        assert!(should_stop_live(&live, None, limit, start + limit));

        // A request resets the unused timer.
        let later = start + Duration::from_secs(6);
        live.requested_at(later);
        assert!(!should_stop_live(&live, None, limit, start + limit));
        assert!(!should_stop_live(
            &live,
            None,
            limit,
            later + limit - Duration::from_millis(1)
        ));
        assert!(should_stop_live(&live, None, limit, later + limit));

        // An open page keeps the server up while its viewer lease holds.
        let before_ready = Instant::now();
        live.browser(json!({"action": "ready", "page": "stage"}))
            .expect("record open page");
        let after_ready = Instant::now();
        live.requested_at(start);
        let short = Duration::from_secs(1);
        assert!(!should_stop_live(
            &live,
            None,
            short,
            before_ready + super::super::VIEWER_LEASE - Duration::from_millis(1)
        ));
        assert!(should_stop_live(
            &live,
            None,
            short,
            after_ready + super::super::VIEWER_LEASE
        ));

        // A running local command keeps the server up past the unused limit and owner exit.
        let busy = Live::new(Project::new(folder.path()));
        busy.requested_at(start);
        busy.begun_by(std::process::id());
        assert!(!should_stop_live(&busy, None, limit, start + limit));
        assert!(!should_stop_live(
            &busy,
            Some((std::process::id(), -1)),
            limit,
            start + limit
        ));
    }
}
