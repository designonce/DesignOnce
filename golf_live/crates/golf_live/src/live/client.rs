/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The `golf live` commands, and how other `golf` processes reach the page server it runs.

use std::cell::Cell;
use std::cell::RefCell;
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

use anyhow::Context;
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
use super::public_url::PublicUrl;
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
    /// Compares the parts of a watched build with the saved model before it, as golf live asks:
    /// reads the work from standard input and writes each part's change to standard output.
    #[command(hide = true)]
    DiffParts,
    /// Starts command routes and an optional local page; run it as a
    /// background command. Where the page is served already, prints its URL and exits.
    ///
    /// It also starts a headless Chrome, Chromium or Edge in the background, which draws
    /// `golf render` images when no page the user sees draws them. That browser uses the GPU where
    /// it can and SwiftShader on the CPU where it cannot, never counts as the user viewing the
    /// page, and exits when this server stops or golf ends. Set GOLF_RENDER_BROWSER to choose the
    /// browser, or to none.
    Open {
        /// Start no headless browser: renders then need a page the user has open.
        #[arg(long)]
        no_browser: bool,
        /// The address the user's browser uses, where a forwarder passes another host or port on
        /// to this page server, such as `https://xyz.preview.example/`. The page then also takes
        /// requests for that host and origin. Where the page is served already, it takes the new
        /// address.
        #[arg(long, value_name = "URL")]
        public_url: Option<super::public_url::PublicUrl>,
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
    /// Answers the page's test event, which confirms the page wakes this session.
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
const ONCE_ONLY: [&str; 3] = ["reply", "begin", "finish"];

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

/// What to tell the agent where commands reach the page server through the file queue because the
/// socket routes failed, as in a sandbox that refuses this command's sockets.
pub(crate) fn route_note(route: &str, failures: &[String]) -> Option<&'static str> {
    (route == "queue" && !failures.is_empty()).then_some(
        "Commands reach the live process through the file queue, so they and the page's updates \
         work. The Unix and TCP routes failed here (route_failures), as where a sandbox refuses \
         this command's sockets; they need no repair while the queue works.",
    )
}

/// Where golf runs, as it bears on whether the user's browser can open a page on 127.0.0.1 here.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    /// A Codex session whose commands run on a remote workspace, and whether the project records a
    /// ChatGPT Site.
    RemoteCodex { reason: String, site: bool },
    /// Another place whose loopback page the user's browser may not reach, and what golf saw.
    Apart(&'static str),
    /// A Codex session with no route to its thread. It can be on the user's computer or on a remote
    /// workspace.
    UnsureCodex,
    /// Nothing golf sees separates this computer from the user's browser.
    Here,
}

impl Place {
    fn find(root: &Path, status: &Value) -> Self {
        if let Some(reason) = harness::remote_codex(root, &env) {
            let site = crate::site::recorded(root).is_some();
            Self::RemoteCodex { reason, site }
        } else if let Some(reason) = harness::access_reason(&env) {
            Self::Apart(reason)
        } else if cfg!(target_os = "linux")
            && Harness::detect(&env) == Harness::Codex
            && status["agent"]["route"].is_null()
        {
            Self::UnsureCodex
        } else {
            Self::Here
        }
    }
}

const START: &str = "Start golf live open where commands run, as a background command.";

/// What the agent does next, from the page server's status.
fn next_for(status: &Value, place: &Place) -> String {
    let agent = &status["agent"];
    let running = status["running"] != false;
    let no_page = status["url"].is_null();
    if !no_page && status["public_url"].is_string() && status["browser_reachable"] != false {
        return "Give the user url, the public URL given with --public-url, and ask whether it opens: golf cannot check it. Never give them local_url. Show progress as you work and ask geometry questions in the main chat.".to_owned();
    }
    match place {
        Place::RemoteCodex { site: true, .. } => {
            let start = if running {
                String::new()
            } else {
                format!(" {START}")
            };
            return format!(
                "Show the model on this project's ChatGPT Site, not on a loopback page.{start} Connect the live process with golf live site-connect, then check site_push in golf live status and the model on the Site."
            );
        }
        Place::RemoteCodex { site: false, .. } => {
            return "The user's browser cannot open a loopback page here, and no repair of the local page changes that. Ask the user whether to create a private ChatGPT Site to show the model, unless they already answered. If they approve, run golf setup --check and follow its next step. Until then, or if they decline, continue the CAD work and say that there is no interactive view.".to_owned();
        }
        Place::UnsureCodex if !running => {
            return format!(
                "In ChatGPT Work, where commands run on a remote workspace, run golf setup --check live=remote and follow its next step. Otherwise: {START}"
            );
        }
        _ if !running => return START.to_owned(),
        _ => {}
    }
    if no_page {
        "The live command route is running, but the page is unavailable. Do what page_error says; where it names no cause, run golf setup diagnose and repair the page."
    } else if let Place::Apart(reason) = place {
        return format!(
            "{reason}: do not share this loopback page unless the user confirms access. Use a renderer stage reachable by the user's browser, or forward its port and pass the forwarding URL with golf live open --public-url."
        );
    } else if status["browser_reachable"] == false {
        "The browser cannot be confirmed to reach this page. Check golf live status and repair the stage route."
    } else if *place == Place::UnsureCodex {
        "golf cannot tell whether this Codex session runs on the user's computer. In ChatGPT Work, where commands run on a remote workspace, do not share the URL: run golf setup --check live=remote and follow its next step. Otherwise give the user the URL and ask whether it opens. Show progress as you work and ask geometry questions in the main chat."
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
    .to_owned()
}

/// Adds the profile, the local browser check and the next step to an open or status reply.
fn page_route(root: &Path, reply: &mut Value) {
    let place = Place::find(root, reply);
    // The agent can use a local explorer while the user sees an artifact.
    reply["profile"] = json!(
        crate::setup::current_profile(root, &env)
            .map(|profile| profile.name())
            .unwrap_or_else(|| match Harness::detect(&env) {
                Harness::Codex => "codex-live",
                Harness::ClaudeRemote => "claude-artifact",
                _ => "claude-live",
            })
    );
    page_route_from(reply, &place);
}

fn page_route_from(reply: &mut Value, place: &Place) {
    let (reachable, reachability) = if reply["running"] == false {
        (
            json!(false),
            "No live process runs for this project, so there is no local page.".to_owned(),
        )
    } else if let Some(public) = reply["public_url"].as_str() {
        // With a public URL it does not matter whether the user can reach a loopback page.
        public_reachability(local_page(reply), public)
    } else {
        reachability(|| local_page(reply), place)
    };
    reply["browser_reachable"] = reachable;
    reply["browser_reachability"] = json!(reachability);
    reply["next"] = json!(next_for(reply, place));
}

/// Whether the page of the live process with this status answers on 127.0.0.1 here. The error says
/// why this command cannot tell: `PermissionDenied` where it may not connect, as in a sandbox, and
/// `NetworkUnreachable` where the live process has another network, and so another 127.0.0.1.
fn local_page(status: &Value) -> io::Result<bool> {
    let theirs = status["network_namespace"].as_str();
    if let (Some(theirs), Some(mine)) = (theirs, harness::network())
        && theirs != mine
    {
        return Err(io::Error::new(
            io::ErrorKind::NetworkUnreachable,
            "the live process runs in another network namespace",
        ));
    }
    match status["local_url"].as_str().or(status["url"].as_str()) {
        Some(url) => loopback_page(url),
        None => Ok(false),
    }
}

/// `browser_reachable` and `browser_reachability` for a page the user opens at `public`, which a
/// forwarder passes on: golf checks only the page on 127.0.0.1, never the forwarder.
fn public_reachability(probe: io::Result<bool>, public: &str) -> (Value, String) {
    match probe {
        Ok(false) => (
            json!(false),
            "The page on 127.0.0.1 could not be reached here, so its public URL cannot work. \
             Check golf live status and repair the stage route."
                .to_owned(),
        ),
        Ok(true) => (
            Value::Null,
            format!(
                "The page on 127.0.0.1 responded here. golf cannot check the public URL {public}: \
                 give it to the user and ask whether it opens."
            ),
        ),
        Err(error) => (
            Value::Null,
            format!(
                "golf could not check the page on 127.0.0.1 from here ({error}), and golf cannot \
                 check the public URL {public}: give it to the user and ask whether it opens."
            ),
        ),
    }
}

/// `browser_reachable` and `browser_reachability`, from where golf runs and, where that does not
/// decide it, what `probe` finds of the page.
fn reachability(probe: impl FnOnce() -> io::Result<bool>, place: &Place) -> (Value, String) {
    let reason = match place {
        Place::RemoteCodex { reason, .. } => Some(reason.as_str()),
        Place::Apart(reason) => Some(*reason),
        Place::UnsureCodex | Place::Here => None,
    };
    if let Some(reason) = reason {
        return (
            json!(false),
            format!(
                "{reason}: the user's browser cannot be confirmed to reach this loopback page. Use a renderer stage reachable by the user's browser."
            ),
        );
    }
    let unsure = *place == Place::UnsureCodex;
    match probe() {
        Ok(true) if unsure => (
            Value::Null,
            "The page responded to this command, but golf cannot tell whether the user's browser is on this computer: it found no route to this Codex thread.".to_owned(),
        ),
        Ok(true) => (
            json!(true),
            "Loopback page responded here; the user's browser still needs to open it.".to_owned(),
        ),
        // This command's own limits say nothing of the page.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::NetworkUnreachable
            ) =>
        {
            let ask = if unsure {
                "golf cannot tell whether the user's browser is on the computer that serves it."
            } else {
                "Give the user the URL and ask whether it opens."
            };
            (
                Value::Null,
                format!(
                    "This command cannot connect to the page's 127.0.0.1 ({error}), so golf could not check the page from here. Commands still reach the live process (see route_used), and the page needs no repair. {ask}"
                ),
            )
        }
        _ => (
            json!(false),
            "The local page could not be reached here. Check golf live status and repair the stage route."
                .to_owned(),
        ),
    }
}

/// Whether the page at `url`, on 127.0.0.1, answers a GET with 200 here. The error is the
/// connection's: `PermissionDenied` where this process may not connect, as in a sandbox.
fn loopback_page(url: &str) -> io::Result<bool> {
    let Some(port) = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.split_once('/'))
        .and_then(|(port, _)| port.parse::<u16>().ok())
    else {
        return Ok(false);
    };
    let mut stream =
        std::net::TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), CONNECT)?;
    let answered = (|| {
        stream.set_read_timeout(Some(CONNECT))?;
        stream.set_write_timeout(Some(CONNECT))?;
        let path = url
            .strip_prefix(&format!("http://127.0.0.1:{port}"))
            .unwrap_or("/");
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        )?;
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line)?;
        io::Result::Ok(line.starts_with("HTTP/1.1 200 "))
    })();
    Ok(answered.unwrap_or(false))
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
    // Only an explicit live open can report changes to the caller’s Claude settings.
    if env("GOLF_EXPLORER_START").as_deref() == Some("1") {
        return None;
    }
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
fn attach_running(root: &Path, exe: &Path, public_url: Option<&PublicUrl>) -> Option<ExitCode> {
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
            let reply = page
                .request(&json!({"request": "attach", "agent": agent}), SHORT)
                .and_then(|reply| match public_url {
                    None => Ok(reply),
                    Some(_) if !takes(&reply, "public_url") => Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "this project's page server runs an older golf, which takes no \
                         --public-url: golf live stop, then golf live open --public-url",
                    )),
                    Some(url) => page.request(&json!({"request": "public_url", "url": url}), SHORT),
                });
            (page, reply, hook)
        });
        match attached {
            Some((page, Ok(mut status), hook)) => {
                status["route_used"] = json!(page.route());
                status["route_failures"] = json!(page.failures());
                if let Some(note) = route_note(page.route(), page.failures()) {
                    status["route_note"] = json!(note);
                }
                status["already_running"] = json!(true);
                page_route(root, &mut status);
                if let Some(hook) = hook {
                    status["hook_setup"] = json!(hook);
                }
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
    no_browser: bool,
    public_url: Option<PublicUrl>,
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
        if attach && let Some(code) = attach_running(&project.root, exe, public_url.as_ref()) {
            return code;
        }
    }
    let live = Live::new(project.clone());
    live.compare_parts();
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
    if let Some(url) = public_url.clone()
        && let Err(error) = live.set_public_url(url)
    {
        return failed(error);
    }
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
            return attach_running(&project.root, exe, public_url.as_ref()).unwrap_or_else(|| {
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
    page_route(&project.root, &mut status);
    if let Some(hook) = hook {
        status["hook_setup"] = json!(hook);
    }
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
    let sends_page = matches!(command, LiveCommand::Post { .. });
    let result = match command {
        LiveCommand::DiffParts => return super::part_diff::child(),
        LiveCommand::Open {
            no_browser,
            public_url,
        } => {
            return open(project, settings, &exe, no_browser, public_url, dev_assets);
        }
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
                    if let Some(note) = route_note(page.route(), page.failures()) {
                        value["route_note"] = json!(note);
                    }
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
                "command_routes": null, "page_access": "unavailable", "wake": null})),
            Err(e) => Err(e),
        })
        .map(|mut value| {
            page_route(&root, &mut value);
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
                crate::page::attach(&root, &mut value);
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
    about: Option<&str>,
    call: impl FnOnce(Option<&Feed>) -> Outcome,
) -> Outcome {
    let page = page(root);
    let begin = begin_request(tool, arguments, about, session());
    let mut outcome = begin_finish(root, page, &begin, call);
    outcome.value["worker"] = json!("local");
    outcome
}

enum FeedMode<'a> {
    Live {
        page: &'a Page,
        entry: &'a Value,
        activity: usize,
        /// The folder for the placed parts' transfers, where a page watched when the command began.
        files: Option<PathBuf>,
        /// The parts sent so far.
        shown: Cell<usize>,
        /// The queries sent so far.
        queried: Cell<usize>,
        /// Whether the page server refused or missed a `targets` request: the build sends no more.
        targets_failed: Cell<bool>,
        /// Compared publications reported by the build graph worker during this activity.
        publications: RefCell<Vec<super::part_diff::Publication>>,
    },
    Headless {
        runner: RefCell<super::part_diff::HeadlessRunner>,
    },
}

/// Where a command that runs in this process sends what the page shows while it runs: either the
/// live page server that recorded its `begin`, or a headless comparison runner for an artifact
/// page.
pub(crate) struct Feed<'a> {
    mode: FeedMode<'a>,
}

impl<'a> Feed<'a> {
    pub(crate) fn headless(project: Project, activity: usize) -> Self {
        Self {
            mode: FeedMode::Headless {
                runner: RefCell::new(super::part_diff::HeadlessRunner::new(project, activity)),
            },
        }
    }

    /// The folder the worker writes placed parts' transfers to, where a page watches.
    pub(crate) fn stream_folder(&self) -> Option<&Path> {
        match &self.mode {
            FeedMode::Live { files, .. } => files.as_deref(),
            FeedMode::Headless { .. } => None,
        }
    }

    /// Records the phase that starts as the command's `activity_phase`, where a page watches.
    pub(crate) fn phase(&self, phase: &str) {
        let FeedMode::Live {
            page, entry, files, ..
        } = &self.mode
        else {
            return;
        };
        if files.is_none() {
            return;
        }
        let request = json!({"request": "phase", "entry": entry, "phase": phase});
        if let Err(error) = page.request(&request, CONNECT) {
            eprintln!("golf: the live page did not record the phase {phase}: {error}");
        }
    }

    /// Records targets of the build that changed state on its activity, whether or not a page
    /// watches. After one failure it sends no more.
    pub(crate) fn targets(&self, changes: &[super::TargetChange]) {
        let FeedMode::Live {
            page,
            entry,
            targets_failed,
            ..
        } = &self.mode
        else {
            return;
        };
        if changes.is_empty() || targets_failed.get() {
            return;
        }
        let request = json!({"request": "targets", "entry": entry, "targets": changes});
        if let Err(error) = page.request(&request, CONNECT) {
            targets_failed.set(true);
            eprintln!("golf: the live page did not record the build's targets: {error}");
        }
    }

    /// Records a target publication from the worker and starts its comparison immediately.
    pub(crate) fn published(&self, publication: super::part_diff::Publication) {
        match &self.mode {
            FeedMode::Live {
                page,
                activity,
                publications,
                ..
            } => {
                let snapshot = publication.snapshot.clone();
                let target = publication.target.clone();
                let fingerprint = publication.fingerprint.clone();
                if !super::part_diff::push_publication(&mut publications.borrow_mut(), publication)
                {
                    return;
                }
                if let Some(snapshot) = snapshot {
                    let request = json!({
                        "request": "compare",
                        "activity": activity,
                        "target": target,
                        "fingerprint": fingerprint,
                        "snapshot": snapshot,
                    });
                    if let Err(error) = page.request(&request, CONNECT) {
                        eprintln!("golf: the live page did not start comparing {target}: {error}");
                    }
                }
            }
            FeedMode::Headless { runner } => {
                runner.borrow_mut().published(publication);
            }
        }
    }

    /// Merges compared publications listed in the build graph reply's `targets` map.
    pub(crate) fn merge_targets(&self, targets: &Value) {
        match &self.mode {
            FeedMode::Live { publications, .. } => {
                let mut list = publications.borrow_mut();
                for publication in super::part_diff::publications_from_targets(targets) {
                    super::part_diff::push_publication(&mut list, publication);
                }
            }
            FeedMode::Headless { runner } => {
                runner.borrow_mut().merge_targets(targets);
            }
        }
    }

    /// Waits for headless comparisons after the build graph ends (no-op on the live route, where
    /// `Finish` starts the deadline on the server).
    pub(crate) fn finish_comparisons(&self) {
        if let FeedMode::Headless { runner } = &self.mode {
            runner.borrow_mut().finish();
        }
    }

    pub(super) fn take_publications(&self) -> Vec<super::part_diff::Publication> {
        match &self.mode {
            FeedMode::Live { publications, .. } => std::mem::take(&mut *publications.borrow_mut()),
            FeedMode::Headless { .. } => Vec::new(),
        }
    }

    pub(super) fn take_headless_results(&self) -> super::part_diff::HeadlessResults {
        match &self.mode {
            FeedMode::Headless { runner } => runner.borrow_mut().take_results(),
            FeedMode::Live { .. } => super::part_diff::HeadlessResults {
                events: Vec::new(),
                cut_off: 0,
                warning: None,
            },
        }
    }

    /// Records a part the worker sent, `{"target", "path", "bytes", "location"}` with `blob` or
    /// `skipped` and maybe `replaces` and `input`, as a `part_shown` record. Past
    /// [`super::MAX_PARTS`], parts are not sent.
    pub(crate) fn part(&self, part: &Value) {
        let FeedMode::Live { page, shown, .. } = &self.mode else {
            return;
        };
        if shown.get() >= super::MAX_PARTS {
            return;
        }
        let request = match self.part_request(part) {
            Ok(request) => request,
            Err(error) => {
                eprintln!("golf: the live page cannot show a part the worker sent: {error:#}");
                return;
            }
        };
        shown.set(shown.get() + 1);
        if let Err(error) = page.request(&request, CONNECT) {
            eprintln!("golf: the live page did not record a part: {error}");
        }
    }

    /// Records a geometry query the worker sent, `{"target", "part", "faces", "call", "line"}`, as
    /// a `query` record. Only a watched command's worker sends them.
    pub(crate) fn query(&self, query: &Value) {
        let FeedMode::Live { page, queried, .. } = &self.mode else {
            return;
        };
        let request = match self.query_request(query) {
            Ok(request) => request,
            Err(error) => {
                eprintln!("golf: the live page cannot show a query the worker sent: {error:#}");
                return;
            }
        };
        queried.set(queried.get() + 1);
        if let Err(error) = page.request(&request, CONNECT) {
            eprintln!("golf: the live page did not record a query: {error}");
        }
    }

    fn query_request(&self, query: &Value) -> anyhow::Result<Value> {
        let FeedMode::Live {
            entry,
            files,
            queried,
            ..
        } = &self.mode
        else {
            anyhow::bail!("no page watched when the command began");
        };
        anyhow::ensure!(files.is_some(), "no page watched when the command began");
        let part = &query["part"];
        anyhow::ensure!(
            part.is_null() || part.is_string(),
            "its part is neither a path nor null"
        );
        let faces = query["faces"]
            .as_array()
            .context("it has no list of faces")?
            .iter()
            .map(|face| face.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .context("a face id is not text")?;
        Ok(json!({"request": "query", "entry": entry,
            "target": text(query, "target")?, "part": part, "faces": faces,
            "call": text(query, "call")?, "line": text(query, "line")?,
            "index": queried.get()}))
    }

    fn part_request(&self, part: &Value) -> anyhow::Result<Value> {
        let FeedMode::Live {
            entry,
            files,
            shown,
            ..
        } = &self.mode
        else {
            anyhow::bail!("no page watched when the command began");
        };
        let files = files
            .as_deref()
            .context("no page watched when the command began")?;
        let bytes = part["bytes"].as_u64().context("it has no size")?;
        let location = part["location"]
            .as_array()
            .filter(|numbers| numbers.len() == 16 && numbers.iter().all(Value::is_number))
            .context("its location is not 16 numbers")?;
        let mut request = json!({"request": "part_shown", "entry": entry,
            "target": text(part, "target")?, "part": text(part, "path")?,
            "index": shown.get(), "bytes": bytes, "location": location});
        if !part["replaces"].is_null() {
            request["replaces"] = json!(text(part, "replaces")?);
        }
        if !part["input"].is_null() {
            request["input"] = json!(text(part, "input")?);
        }
        if let Some(skipped) = part["skipped"].as_str() {
            request["skipped"] = json!(skipped);
        } else {
            let blob = part["blob"]
                .as_str()
                .filter(|sha| crate::page::valid_sha(sha))
                .context("it has neither a SHA-256 blob nor a reason it is skipped")?;
            let stored = fs::metadata(files.join(blob))
                .with_context(|| format!("its transfer {blob} is not in {}", files.display()))?;
            anyhow::ensure!(
                stored.is_file() && stored.len() == bytes,
                "its transfer {blob} is not a file of {bytes} bytes"
            );
            request["blob"] = json!(blob);
        }
        Ok(request)
    }
}

/// The text field `field` of a line the worker sent.
fn text<'a>(line: &'a Value, field: &str) -> anyhow::Result<&'a str> {
    line[field]
        .as_str()
        .with_context(|| format!("its {field} is not text"))
}

/// A CAD command as its record on the page starts.
pub(crate) struct CadCommand<'a> {
    pub tool: &'a str,
    pub arguments: &'a Value,
    /// The module docstring of the script the command runs.
    pub about: Option<&'a str>,
}

/// Runs a CAD command, recording it on the page where `golf live` serves one. Where this command
/// runs outside a sandbox, the live process runs it on the worker it holds, a new one where
/// `fresh`; otherwise, or where it refuses, `call` runs it here. The command runs whatever happens
/// to the record.
pub(crate) fn report(
    root: &Path,
    session: Option<Session>,
    command: CadCommand,
    settings: &Settings,
    fresh: bool,
    call: impl FnOnce(Option<&Feed>) -> Outcome,
) -> Outcome {
    let CadCommand {
        tool,
        arguments,
        about,
    } = command;
    let out = Project::new(root).out();
    if !http::served(&out) || http::Status::read(&out).is_none() {
        if crate::page::recorded_page(&Project::new(root))
            .ok()
            .flatten()
            .is_some()
        {
            return super::headless::record_with_feed(root, tool, arguments, about, call);
        }
        let mut outcome = call(None);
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
    let mut begin = begin_request(tool, arguments, about, session);
    if caller {
        begin["caller"] = json!(std::process::id());
    }
    let mut outcome = begin_finish(root, page, &begin, call);
    outcome.value["worker"] = json!("local");
    if let Some((used, failures)) = route {
        if let Some(note) = route_note(used, &failures) {
            outcome.value["route_note"] = json!(note);
        }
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

/// The `begin` request that records a command on the page.
fn begin_request(
    tool: &str,
    arguments: &Value,
    about: Option<&str>,
    session: Option<Session>,
) -> Value {
    let mut begin =
        json!({"request": "begin", "tool": tool, "arguments": arguments, "session": session});
    if let Some(about) = about {
        begin["about"] = json!(about);
    }
    begin
}

/// Runs the command here, recorded on the page with the `begin` request and `finish`. Where
/// `begin` gives this process's number as `caller`, the page server stays up until the command
/// finishes.
fn begin_finish(
    root: &Path,
    page: Result<Page, io::Error>,
    begin: &Value,
    call: impl FnOnce(Option<&Feed>) -> Outcome,
) -> Outcome {
    let begun = page.and_then(|page| page.request(begin, SHORT).map(|reply| (page, reply)));
    let (page, reply) = match begun {
        Ok(begun) => begun,
        Err(e) => {
            let mut outcome = call(None);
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
    let feed = reply["entry"].as_u64().map(|activity| Feed {
        mode: FeedMode::Live {
            page: &page,
            entry: &reply["entry"],
            activity: activity as usize,
            files: (reply["watching"] == true).then(|| Project::new(root).out().join(super::PARTS)),
            shown: Cell::new(0),
            queried: Cell::new(0),
            targets_failed: Cell::new(false),
            publications: RefCell::new(Vec::new()),
        },
    });
    let mut outcome = call(feed.as_ref());
    let publications = feed
        .as_ref()
        .map(Feed::take_publications)
        .unwrap_or_default();
    drop(feed);
    if let Some(note) = reply["note"].as_str() {
        outcome.value["live_warning"] = json!(note);
    }
    if reply["entry"].is_null() {
        return outcome;
    }
    let finish = json!({
        "request": "finish",
        "entry": reply["entry"],
        "outcome": outcome,
        "publications": publications,
    });
    let mut shown = match page
        .request(&finish, FINISH)
        .and_then(|value| Ok(serde_json::from_value::<Outcome>(value)?))
    {
        Ok(shown) => shown,
        Err(e) => {
            outcome.value["live_warning"] = json!(format!("not recorded on the live page: {e}"));
            return outcome;
        }
    };
    if matches!(begin["tool"].as_str(), Some("build" | "analyse"))
        && let Some(activity) = reply["entry"].as_u64()
        && crate::page::recorded_page(&Project::new(root))
            .ok()
            .flatten()
            .is_some()
    {
        let timeout = super::part_diff::RUN_LIMIT + Duration::from_secs(15);
        match page.request(
            &json!({"request": "await_comparisons", "activity": activity}),
            timeout,
        ) {
            Ok(waited) => {
                if let Some(cut_off) = waited["cut_off"].as_u64().filter(|&n| n > 0) {
                    shown.value["comparisons_cut_off"] = json!(cut_off);
                }
            }
            Err(error) => {
                let message = format!(
                    "timed out waiting for part comparisons before sending the artifact page: {error}"
                );
                eprintln!("golf: {message}");
                if shown.value.get("live_warning").is_none() {
                    shown.value["live_warning"] = json!(message);
                }
            }
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(generation: &str, at: u64) -> Value {
        json!({"format":6,"generation":generation,"version":null,"at":at,"groups":[],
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
            "golf selection requires format 6; reload the page to replace an older selection"
        );
        value["format"] = json!(6);
        value["sections"][0]["plane"] = json!([0, 0, 2, 0]);
        assert_eq!(
            chosen_selection(&json!({"site_selection":value,"site_at":2}), "current")
                .expect_err("non-unit plane refused")
                .to_string(),
            "selection requires a valid format 6 record or null"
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
    fn one_page_url_and_remote_browser_is_not_claimed_reachable() {
        let live = "http://127.0.0.1:43127/";
        let mut reply = json!({"url": live});
        page_route_from(&mut reply, &Place::Apart("golf runs over SSH"));
        assert_eq!(reply["url"], live);
        assert!(reply.get("stage_url").is_none() && reply.get("full_page_url").is_none());
        assert_eq!(reply["browser_reachable"], false);
        assert!(
            reply["browser_reachability"]
                .as_str()
                .expect("reason")
                .contains("renderer stage reachable")
        );
    }

    #[test]
    fn a_page_this_command_may_not_connect_to_is_not_called_broken() {
        // A port nothing listens on is refused; it is not this command's sandbox.
        let closed = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = closed.local_addr().expect("address").port();
        drop(closed);
        let mut reply = json!({"url": format!("http://127.0.0.1:{port}/")});
        page_route_from(&mut reply, &Place::Here);
        assert_eq!(reply["browser_reachable"], false);
        assert!(
            reply["browser_reachability"]
                .as_str()
                .expect("reason")
                .contains("repair the stage route")
        );
        // A sandbox's refusal leaves the page unknown and the URL to give, on Linux (EPERM) and
        // Windows (WSAEACCES, 10013) alike.
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        let (reachable, why) = reachability(|| Err(denied), &Place::Here);
        assert_eq!(reachable, Value::Null);
        assert!(why.contains("Give the user the URL"), "{why}");
        let (reachable, _) = reachability(
            || Err(io::ErrorKind::PermissionDenied.into()),
            &Place::Apart("SSH"),
        );
        assert_eq!(reachable, false);
        let mut status = json!({"url": "http://127.0.0.1:1/", "browser_reachable": false,
            "agent": {"attached": true, "route": null}});
        assert!(next_for(&status, &Place::Here).contains("repair"));
        status["browser_reachable"] = Value::Null;
        assert!(next_for(&status, &Place::Here).starts_with("The page cannot wake"));
    }

    #[test]
    fn only_the_queue_after_failed_sockets_gets_a_route_note() {
        let failed = ["tcp: Operation not permitted (os error 1)".to_owned()];
        assert!(route_note("queue", &failed).is_some());
        assert!(route_note("queue", &[]).is_none());
        assert!(route_note("tcp", &failed).is_none());
    }

    fn remote_codex(site: bool) -> Place {
        Place::RemoteCodex {
            reason: "the agent reported it".to_owned(),
            site,
        }
    }

    #[test]
    fn separate_network_does_not_claim_a_sandbox() {
        let status = json!({"url": "http://127.0.0.1/", "agent": {"attached": true}});
        let advice = next_for(
            &status,
            &Place::Apart("golf detected a separate network namespace for this command"),
        );
        assert!(advice.contains("separate network namespace"));
        assert!(advice.contains("renderer stage reachable"));
        assert!(!advice.contains("golf render"));
        assert!(!advice.contains("sandbox"));
    }

    #[test]
    fn a_stopped_process_is_started_and_never_called_running() {
        let stopped = json!({"running": false, "command_routes": null});
        for (place, steps) in [
            (Place::Here, vec!["golf live open"]),
            (
                Place::Apart("golf runs in a container"),
                vec!["golf live open"],
            ),
            (
                Place::UnsureCodex,
                vec!["golf setup --check live=remote", "golf live open"],
            ),
            (remote_codex(false), vec!["private ChatGPT Site"]),
            (
                remote_codex(true),
                vec!["golf live open", "golf live site-connect"],
            ),
        ] {
            let mut reply = stopped.clone();
            page_route_from(&mut reply, &place);
            let next = reply["next"].as_str().expect("next");
            for step in steps {
                assert!(next.contains(step), "{place:?}: {next}");
            }
            for wrong in ["is running", "page_error", "repair the"] {
                assert!(!next.contains(wrong), "{place:?}: {next}");
            }
            assert_eq!(reply["browser_reachable"], false);
            let why = reply["browser_reachability"].as_str().expect("why");
            assert!(why.starts_with("No live process runs"), "{why}");
        }
    }

    #[test]
    fn codex_with_no_route_is_not_told_that_the_browser_reaches_the_page() {
        let (reachable, why) = reachability(|| Ok(true), &Place::UnsureCodex);
        assert_eq!(reachable, Value::Null);
        assert!(why.contains("cannot tell"), "{why}");
        let mut status = json!({"url": "http://127.0.0.1/", "browser_reachable": null,
            "agent": {"attached": true, "route": null}});
        let next = next_for(&status, &Place::UnsureCodex);
        assert!(next.contains("golf setup --check live=remote"), "{next}");
        assert!(next.contains("ask whether it opens"), "{next}");
        status["browser_reachable"] = json!(false);
        assert!(next_for(&status, &Place::UnsureCodex).contains("repair the stage route"));
    }

    #[test]
    fn a_remote_codex_is_sent_to_a_site_and_not_to_local_repair() {
        let (reachable, why) = reachability(|| Ok(true), &remote_codex(false));
        assert_eq!(reachable, false);
        assert!(why.starts_with("the agent reported it"), "{why}");
        // With no page, a Site still shows the model.
        for url in [json!("http://127.0.0.1/"), Value::Null] {
            let status = json!({"running": true, "url": url, "browser_reachable": false,
                "agent": {"attached": true, "route": null}});
            let asked = next_for(&status, &remote_codex(false));
            assert!(asked.contains("Ask the user whether to create"), "{asked}");
            assert!(asked.contains("continue the CAD work"), "{asked}");
            let approved = next_for(&status, &remote_codex(true));
            assert!(approved.contains("golf live site-connect"), "{approved}");
            assert!(!approved.contains("golf live open"), "{approved}");
            for next in [asked, approved] {
                assert!(!next.contains("repair the"), "{next}");
                assert!(!next.contains("Share the URL"), "{next}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_in_another_network_is_not_called_broken() {
        // The port answers nobody here, as from a command with another 127.0.0.1.
        let closed = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = closed.local_addr().expect("address").port();
        drop(closed);
        let reply = |network: &str| {
            let mut reply = json!({"url": format!("http://127.0.0.1:{port}/"), "running": true,
                "network_namespace": network, "agent": {"attached": true, "route": null}});
            page_route_from(&mut reply, &Place::Here);
            reply
        };
        let other = reply("net:[1]");
        assert_eq!(other["browser_reachable"], Value::Null, "{other:#}");
        let why = other["browser_reachability"].as_str().expect("why");
        assert!(why.contains("another network namespace"), "{why}");
        assert!(!other["next"].as_str().expect("next").contains("repair"));
        let same = reply(&harness::network().expect("Linux has network namespaces"));
        assert_eq!(same["browser_reachable"], false, "{same:#}");
        assert!(same["next"].as_str().expect("next").contains("repair"));
    }

    #[test]
    fn a_public_url_is_given_to_the_user_but_never_claimed_reachable() {
        let closed = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = closed.local_addr().expect("address").port();
        drop(closed);
        let mut reply = json!({"url": "https://xyz.preview.example/",
            "local_url": format!("http://127.0.0.1:{port}/"),
            "public_url": "https://xyz.preview.example/",
            "agent": {"attached": true, "route": null}});
        // A container or remote session does not stop a forwarded page from reaching the user.
        page_route_from(&mut reply, &Place::Apart("golf runs in a container"));
        assert_eq!(reply["browser_reachable"], Value::Null, "{reply:#}");
        assert!(
            reply["browser_reachability"]
                .as_str()
                .is_some_and(|text| text.contains("cannot check the public URL")),
            "{reply:#}"
        );
        assert!(next_for(&reply, &remote_codex(false)).starts_with("Give the user url"));
        let (reachable, _) = public_reachability(Ok(true), "https://xyz.preview.example/");
        assert_eq!(reachable, Value::Null);
        let (reachable, why) = public_reachability(Ok(false), "https://xyz.preview.example/");
        assert_eq!(reachable, json!(false));
        assert!(why.contains("127.0.0.1 could not be reached"));
        reply["browser_reachable"] = json!(false);
        assert!(next_for(&reply, &Place::Here).contains("repair"));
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
