/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Starts a turn in the Codex thread that opened the page. It uses Codex's internal protocols: the
//! app server daemon's JSON-RPC over a WebSocket on a Unix socket, or else the IPC socket a Codex
//! client (such as the VS Code extension) forwards turns through. Linux only in this release.

use std::io;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

/// Codex versions the route was tested with, as prefixes of the version. Another version is
/// reported, not refused.
const TESTED: &[&str] = &["0.169."];

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Transport {
    /// The app server daemon, where the thread is loaded.
    Daemon,
    /// The client that owns the thread, through Codex's IPC socket.
    Ipc,
}

/// A route the probe found for one thread.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Route {
    pub transport: Transport,
    /// `CODEX_HOME`.
    pub home: PathBuf,
    pub thread: String,
    /// The process or client that owned the thread when probed; delivery refuses another.
    pub owner: String,
    /// Codex's version where the transport gives it.
    pub version: Option<String>,
}

impl Route {
    pub(crate) fn name(&self) -> &'static str {
        match self.transport {
            Transport::Daemon => "codex-daemon",
            Transport::Ipc => "codex-ipc",
        }
    }

    /// What to say where golf was not tested with this route's Codex version; `None` for a tested
    /// one.
    pub(crate) fn untested(&self) -> Option<String> {
        let tested = TESTED
            .iter()
            .map(|t| format!("{t}x"))
            .collect::<Vec<_>>()
            .join(", ");
        match (self.transport, self.version.as_deref()) {
            (_, Some(version)) if TESTED.iter().any(|t| version.starts_with(t)) => None,
            (_, Some(version)) => Some(format!(
                "golf has not been tested with Codex {version} (it was tested with {tested})"
            )),
            (Transport::Daemon, None) => Some(format!(
                "golf could not read this Codex's version (it was tested with {tested})"
            )),
            (Transport::Ipc, None) => Some(
                "golf has not been tested with this route, through the Codex app that owns the \
                 thread, which gives no Codex version"
                    .to_owned(),
            ),
        }
    }
}

/// The error where neither route reaches the thread, from each route's error.
#[cfg(target_os = "linux")]
fn no_route(daemon: &io::Error, ipc: &io::Error) -> io::Error {
    let denied = [daemon, ipc]
        .iter()
        .any(|e| e.kind() == io::ErrorKind::PermissionDenied);
    let (kind, advice) = match denied {
        true => (
            io::ErrorKind::PermissionDenied,
            "Check the socket permissions. The file queue still carries live commands without \
             escalation; only wake or held calls may need an escalated command if a sandbox \
             blocks their sockets",
        ),
        false => (
            io::ErrorKind::InvalidData,
            "The page reaches a thread the Codex app server daemon has loaded (start Codex with \
             codex --remote unix://, or update Codex so the CLI and the daemon have the same \
             version), or one a Codex app such as the VS Code extension owns",
        ),
    };
    io::Error::new(
        kind,
        format!("no route to this Codex thread: app server daemon: {daemon}; IPC: {ipc}. {advice}"),
    )
}

#[cfg(target_os = "linux")]
fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// The version in a user agent such as `codex-tui/0.169.1 (Linux; x86_64) ...`.
#[cfg(target_os = "linux")]
fn version_of(user_agent: &str) -> Option<&str> {
    user_agent.split_once('/')?.1.split_whitespace().next()
}

/// The first route that works for `thread`: the daemon, then IPC. The error gives both reasons.
pub(crate) fn probe(home: &Path, thread: &str) -> io::Result<Route> {
    imp::probe(home, thread)
}

impl Route {
    /// Starts a turn in the thread with `event` as a tool's output. Never retried: a turn may have
    /// started even when this fails.
    pub(crate) fn deliver(&self, event: &Value) -> io::Result<()> {
        imp::deliver(self, event)
    }
}

/// The `turn/start` request: no input, the event as standalone tool output, no settings changed.
#[cfg(target_os = "linux")]
fn turn_start(thread: &str, event: &Value) -> Value {
    serde_json::json!({
        "threadId": thread,
        "input": [],
        "toolOutput": {"name": "page_event", "namespace": "golf_live", "output": event.to_string()},
    })
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::*;

    pub(super) fn probe(_: &Path, _: &str) -> io::Result<Route> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "golf live cannot wake Codex on this system yet: the route is Linux only",
        ))
    }

    pub(super) fn deliver(_: &Route, _: &Value) -> io::Result<()> {
        probe(Path::new(""), "").map(|_| ())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::io::Read;
    use std::io::Write;
    use std::os::unix::fs::FileTypeExt;
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    use std::time::Instant;

    use base64::Engine;
    use serde_json::json;

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(8);
    const MAX_MESSAGE: usize = 16 * 1024 * 1024;
    /// The most bytes of headers the app server may send before its WebSocket starts.
    const MAX_HEADERS: usize = 16 * 1024;
    /// Milliseconds the IPC router gives the owner to answer.
    const IPC_TIMEOUT_MS: u64 = 5000;

    /// Connects to a socket of this user's, served by a process of this user's; gives the peer's
    /// process id.
    fn connect(path: &Path) -> io::Result<(UnixStream, i32)> {
        let uid = rustix::process::getuid().as_raw();
        let metadata = path.metadata()?;
        if !metadata.file_type().is_socket() || metadata.uid() != uid {
            return Err(invalid(format!(
                "{} is not a socket of this user's",
                path.display()
            )));
        }
        let stream = UnixStream::connect(path)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        let peer = rustix::net::sockopt::socket_peercred(&stream)?;
        if peer.uid.as_raw() != uid {
            return Err(invalid(format!(
                "{} is served by another user's process",
                path.display()
            )));
        }
        Ok((stream, peer.pid.as_raw_nonzero().get()))
    }

    fn mask() -> [u8; 4] {
        let mut mask = [0; 4];
        crate::live::http::fill_random(&mut mask);
        mask
    }

    /// A JSON-RPC client of the app server, over a WebSocket.
    pub(super) struct Daemon {
        stream: UnixStream,
        next: u64,
        pub pid: i32,
        pub user_agent: Option<String>,
    }

    impl Daemon {
        pub(super) fn connect(home: &Path) -> io::Result<Self> {
            let (mut stream, pid) =
                connect(&home.join("app-server-control/app-server-control.sock"))?;
            let key =
                base64::engine::general_purpose::STANDARD.encode(crate::live::http::random_hex(8));
            write!(
                stream,
                "GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\r\n"
            )?;
            let mut headers = Vec::new();
            while !headers.ends_with(b"\r\n\r\n") {
                if headers.len() > MAX_HEADERS {
                    return Err(invalid("the app server's upgrade headers are too long"));
                }
                let mut byte = [0];
                stream.read_exact(&mut byte)?;
                headers.push(byte[0]);
            }
            let status = String::from_utf8_lossy(&headers);
            if status.split_whitespace().nth(1) != Some("101") {
                return Err(invalid(format!(
                    "the app server refused the WebSocket: {}",
                    status.lines().next().unwrap_or_default()
                )));
            }
            let mut daemon = Self {
                stream,
                next: 0,
                pid,
                user_agent: None,
            };
            let reply = daemon.rpc(
                "initialize",
                json!({
                    "clientInfo": {"name": "golf_live", "title": "golf live", "version": env!("CARGO_PKG_VERSION")},
                    "capabilities": {"experimentalApi": true},
                }),
            )?;
            daemon.user_agent = reply["userAgent"].as_str().map(str::to_owned);
            daemon.send(&json!({"method": "initialized", "params": {}}))?;
            Ok(daemon)
        }

        fn frame(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
            let mut frame = vec![0x80 | opcode];
            match payload.len() {
                n if n < 126 => frame.push(0x80 | n as u8),
                n if n < 65536 => {
                    frame.push(0x80 | 126);
                    frame.extend((n as u16).to_be_bytes());
                }
                n => {
                    frame.push(0x80 | 127);
                    frame.extend((n as u64).to_be_bytes());
                }
            }
            let mask = mask();
            frame.extend(mask);
            frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
            self.stream.write_all(&frame)
        }

        fn send(&mut self, message: &Value) -> io::Result<()> {
            self.frame(1, message.to_string().as_bytes())
        }

        fn receive(&mut self) -> io::Result<Value> {
            let mut message = Vec::new();
            loop {
                let mut head = [0; 2];
                self.stream.read_exact(&mut head)?;
                let opcode = head[0] & 0x0f;
                let length = match head[1] & 0x7f {
                    126 => {
                        let mut n = [0; 2];
                        self.stream.read_exact(&mut n)?;
                        u64::from(u16::from_be_bytes(n))
                    }
                    127 => {
                        let mut n = [0; 8];
                        self.stream.read_exact(&mut n)?;
                        u64::from_be_bytes(n)
                    }
                    n => u64::from(n),
                };
                let length = usize::try_from(length)
                    .ok()
                    .filter(|n| message.len() + n <= MAX_MESSAGE)
                    .ok_or_else(|| invalid("the app server sent too long a message"))?;
                if head[1] & 0x80 != 0 || head[0] & 0x70 != 0 {
                    return Err(invalid("the app server sent an unexpected frame"));
                }
                let mut payload = vec![0; length];
                self.stream.read_exact(&mut payload)?;
                match opcode {
                    8 => return Err(invalid("the app server closed the connection")),
                    9 => self.frame(10, &payload)?,
                    10 => {}
                    0 | 1 => {
                        message.extend(payload);
                        if head[0] & 0x80 != 0 {
                            return Ok(serde_json::from_slice(&message)?);
                        }
                    }
                    _ => return Err(invalid("the app server sent an unexpected frame")),
                }
            }
        }

        pub(super) fn rpc(&mut self, method: &str, params: Value) -> io::Result<Value> {
            self.next += 1;
            let id = self.next;
            self.send(&json!({"id": id, "method": method, "params": params}))?;
            let deadline = Instant::now() + TIMEOUT;
            loop {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("the app server did not answer {method}"),
                    ));
                }
                let message = self.receive()?;
                // A request from the app server may share the id; only a reply has no method.
                if message["id"] != id || message.get("method").is_some() {
                    continue;
                }
                if let Some(error) = message.get("error") {
                    return Err(invalid(format!(
                        "{method}: {}",
                        error["message"].as_str().unwrap_or("error")
                    )));
                }
                return Ok(message["result"].clone());
            }
        }

        /// Checks the daemon has `thread` loaded, as idle or working.
        fn loaded(&mut self, thread: &str) -> io::Result<()> {
            let read = self.rpc(
                "thread/read",
                json!({"threadId": thread, "includeTurns": false}),
            )?;
            if read["thread"]["id"] != thread {
                return Err(invalid("the app server gave another thread"));
            }
            let status = &read["thread"]["status"];
            let status = status["type"].as_str().or(status.as_str()).unwrap_or("");
            match status {
                "idle" | "active" => Ok(()),
                other => Err(invalid(format!(
                    "the thread is {other} in the app server daemon; golf does not resume or take \
                     over a thread"
                ))),
            }
        }
    }

    /// A client of Codex's IPC router, which forwards requests to the client that owns a thread.
    pub(super) struct Ipc {
        stream: UnixStream,
        client: String,
    }

    impl Ipc {
        pub(super) fn connect(home: &Path) -> io::Result<Self> {
            let (stream, _) = connect(&home.join("ipc/ipc.sock"))?;
            let mut ipc = Self {
                stream,
                client: "uninitialized".into(),
            };
            let reply = ipc.request("initialize", json!({"clientType": "golf-live"}), 0, None)?;
            ipc.client = reply["result"]["clientId"]
                .as_str()
                .ok_or_else(|| invalid("the IPC router gave no client id"))?
                .to_owned();
            Ok(ipc)
        }

        fn send(&mut self, message: &Value) -> io::Result<()> {
            let bytes = message.to_string().into_bytes();
            let length = u32::try_from(bytes.len()).map_err(|_| invalid("too long a message"))?;
            self.stream.write_all(&length.to_le_bytes())?;
            self.stream.write_all(&bytes)
        }

        fn request(
            &mut self,
            method: &str,
            params: Value,
            version: u32,
            target: Option<&str>,
        ) -> io::Result<Value> {
            let id = crate::live::http::random_hex(16);
            let mut message = json!({
                "type": "request", "requestId": id, "sourceClientId": self.client,
                "version": version, "method": method, "params": params, "timeoutMs": IPC_TIMEOUT_MS,
            });
            if let Some(target) = target {
                message["targetClientId"] = json!(target);
            }
            self.send(&message)?;
            let deadline = Instant::now() + TIMEOUT;
            loop {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("the IPC router did not answer {method}"),
                    ));
                }
                let mut length = [0; 4];
                self.stream.read_exact(&mut length)?;
                let length = usize::try_from(u32::from_le_bytes(length))
                    .ok()
                    .filter(|n| (1..=MAX_MESSAGE).contains(n))
                    .ok_or_else(|| invalid("the IPC router sent a frame of a wrong length"))?;
                let mut bytes = vec![0; length];
                self.stream.read_exact(&mut bytes)?;
                let reply: Value = serde_json::from_slice(&bytes)?;
                if reply["type"] == "client-discovery-request" {
                    self.send(&json!({"type": "client-discovery-response",
                        "requestId": reply["requestId"], "response": {"canHandle": false}}))?;
                }
                if reply["type"] != "response" || reply["requestId"] != id {
                    continue;
                }
                if reply["resultType"] != "success" {
                    return Err(invalid(format!(
                        "{method}: {}",
                        reply.get("error").map_or("failed".into(), Value::to_string)
                    )));
                }
                if target.is_some_and(|t| reply["handledByClientId"] != t) {
                    return Err(invalid("the reply came from another client than the owner"));
                }
                return Ok(reply);
            }
        }

        fn owner(&mut self, thread: &str) -> io::Result<String> {
            let reply = self.request(
                "thread-owner-discovery",
                json!({"hostId": "local", "conversationId": thread}),
                1,
                None,
            )?;
            if reply["result"]["supportsUntrustedAppInput"] != true {
                return Err(invalid(
                    "the thread's owner does not take input from other apps",
                ));
            }
            reply["handledByClientId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| invalid("the thread has no owner"))
        }
    }

    pub(super) fn probe(home: &Path, thread: &str) -> io::Result<Route> {
        let daemon = Daemon::connect(home).and_then(|mut daemon| {
            let version = daemon
                .user_agent
                .as_deref()
                .and_then(version_of)
                .map(str::to_owned);
            daemon.loaded(thread)?;
            Ok(Route {
                transport: Transport::Daemon,
                home: home.to_owned(),
                thread: thread.to_owned(),
                owner: format!("daemon:{}", daemon.pid),
                version,
            })
        });
        let daemon_error = match daemon {
            Ok(route) => return Ok(route),
            Err(error) => error,
        };
        let ipc = Ipc::connect(home).and_then(|mut ipc| {
            let owner = ipc.owner(thread)?;
            ipc.request(
                "thread-follower-read-model-settings",
                json!({"conversationId": thread}),
                1,
                Some(&owner),
            )?;
            Ok(Route {
                transport: Transport::Ipc,
                home: home.to_owned(),
                thread: thread.to_owned(),
                owner,
                version: None,
            })
        });
        ipc.map_err(|ipc_error| no_route(&daemon_error, &ipc_error))
    }

    pub(super) fn deliver(route: &Route, event: &Value) -> io::Result<()> {
        let request = turn_start(&route.thread, event);
        match route.transport {
            Transport::Daemon => {
                let mut daemon = Daemon::connect(&route.home)?;
                if format!("daemon:{}", daemon.pid) != route.owner {
                    return Err(invalid(
                        "the Codex app server daemon changed since the page opened; run golf \
                         live open again",
                    ));
                }
                daemon.loaded(&route.thread)?;
                daemon.rpc("turn/start", request).map(|_| ())
            }
            Transport::Ipc => {
                let mut ipc = Ipc::connect(&route.home)?;
                if ipc.owner(&route.thread)? != route.owner {
                    return Err(invalid(
                        "the Codex thread's owner changed since the page opened; run golf live \
                         open again",
                    ));
                }
                ipc.request(
                    "thread-follower-start-turn",
                    json!({"conversationId": route.thread,
                        "turnStart": {"request": request, "context": {"inheritThreadSettings": true}}}),
                    2,
                    Some(&route.owner),
                )
                .map(|_| ())
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn the_version_comes_from_the_user_agent() {
        assert_eq!(
            version_of("codex-tui/0.169.1 (EndeavourOS; x86_64) ghostty"),
            Some("0.169.1")
        );
    }

    #[test]
    fn a_version_outside_the_tested_ones_is_reported() {
        let route = |version: Option<&str>| Route {
            transport: Transport::Daemon,
            home: PathBuf::new(),
            thread: "thread-1".into(),
            owner: "daemon:1".into(),
            version: version.map(str::to_owned),
        };
        assert_eq!(route(Some("0.169.1")).untested(), None);
        assert_eq!(
            route(Some("0.170.0")).untested().as_deref(),
            Some("golf has not been tested with Codex 0.170.0 (it was tested with 0.169.x)")
        );
        assert_eq!(
            route(None).untested().as_deref(),
            Some("golf could not read this Codex's version (it was tested with 0.169.x)")
        );
        let owner = Route {
            transport: Transport::Ipc,
            ..route(None)
        };
        assert!(
            owner
                .untested()
                .is_some_and(|said| said.contains("has not been tested with this route"))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn denied_socket_reports_both_errors_without_assuming_a_sandbox() {
        let denied = no_route(
            &io::Error::new(io::ErrorKind::PermissionDenied, "daemon permission denied"),
            &io::Error::new(io::ErrorKind::NotFound, "IPC missing"),
        );
        assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);
        let text = denied.to_string();
        assert!(text.contains("app server daemon: daemon permission denied; IPC: IPC missing"));
        assert!(text.contains("file queue still carries live commands without escalation"));
        assert!(!text.contains("Codex's sandbox denies"));
        let error = |kind| io::Error::new(kind, "refused");
        let absent = no_route(
            &error(io::ErrorKind::InvalidData),
            &error(io::ErrorKind::NotFound),
        );
        assert_eq!(absent.kind(), io::ErrorKind::InvalidData);
        assert!(absent.to_string().contains("codex --remote unix://"));
    }

    #[cfg(target_os = "linux")]
    pub(crate) mod sockets {
        use std::io::Read;
        use std::io::Write;
        use std::os::unix::net::UnixListener;
        use std::os::unix::net::UnixStream;

        use serde_json::json;

        use super::super::*;

        pub(crate) fn home(name: &str) -> PathBuf {
            let home =
                std::env::temp_dir().join(format!("golf-codex-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            std::fs::create_dir_all(home.join("app-server-control")).expect("make the fake home");
            std::fs::create_dir_all(home.join("ipc")).expect("make the fake home");
            home
        }

        /// The next frame, or `None` once the client has gone.
        fn read_frame(stream: &mut UnixStream) -> Option<Value> {
            let mut head = [0; 2];
            stream.read_exact(&mut head).ok()?;
            assert_eq!(head[1] & 0x80, 0x80, "a client's frames are masked");
            let length = match head[1] & 0x7f {
                126 => {
                    let mut n = [0; 2];
                    stream.read_exact(&mut n).expect("a length");
                    usize::from(u16::from_be_bytes(n))
                }
                n => usize::from(n),
            };
            let mut mask = [0; 4];
            stream.read_exact(&mut mask).expect("a mask");
            let mut payload = vec![0; length];
            stream.read_exact(&mut payload).expect("a payload");
            payload
                .iter_mut()
                .enumerate()
                .for_each(|(i, b)| *b ^= mask[i % 4]);
            Some(serde_json::from_slice(&payload).expect("a JSON frame"))
        }

        fn write_frame(stream: &mut UnixStream, value: &Value) {
            let bytes = value.to_string().into_bytes();
            let mut frame = vec![0x81];
            if bytes.len() < 126 {
                frame.push(u8::try_from(bytes.len()).expect("a short frame"));
            } else {
                frame.push(126);
                frame.extend(u16::try_from(bytes.len()).expect("a frame").to_be_bytes());
            }
            frame.extend(bytes);
            stream.write_all(&frame).expect("write a frame");
        }

        /// A fake app server daemon of Codex `version` that answers one connection per entry of
        /// `statuses`, and gives the requests it was sent.
        pub(crate) fn fake_daemon(
            home: &Path,
            version: &'static str,
            statuses: Vec<&'static str>,
        ) -> std::thread::JoinHandle<Vec<Value>> {
            let listener =
                UnixListener::bind(home.join("app-server-control/app-server-control.sock"))
                    .expect("bind the fake daemon");
            std::thread::spawn(move || {
                let mut requests = Vec::new();
                for status in statuses {
                    let (mut stream, _) = listener.accept().expect("a connection");
                    let mut headers = Vec::new();
                    while !headers.ends_with(b"\r\n\r\n") {
                        let mut byte = [0];
                        stream.read_exact(&mut byte).expect("headers");
                        headers.push(byte[0]);
                    }
                    stream
                        .write_all(
                            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n",
                        )
                        .expect("upgrade");
                    while let Some(request) = read_frame(&mut stream) {
                        let result = match request["method"].as_str() {
                            Some("initialize") => {
                                json!({"userAgent": format!("codex-tui/{version} (Linux)")})
                            }
                            Some("thread/read") => json!({"thread": {
                                "id": request["params"]["threadId"], "status": {"type": status}}}),
                            Some("turn/start") => json!({"turn": {"id": "t1"}}),
                            _ => {
                                requests.push(request);
                                continue;
                            }
                        };
                        let id = request["id"].clone();
                        requests.push(request);
                        write_frame(&mut stream, &json!({"id": id, "result": result}));
                    }
                }
                requests
            })
        }

        #[test]
        fn the_daemon_route_starts_a_turn_with_the_event_as_tool_output() {
            let home = home("daemon");
            let daemon = fake_daemon(&home, "0.169.1", vec!["idle", "active"]);
            let route = probe(&home, "thread-1").expect("the daemon has the thread");
            assert_eq!(route.transport, Transport::Daemon);
            assert_eq!(route.version.as_deref(), Some("0.169.1"));
            assert_eq!(route.untested(), None);
            route
                .deliver(&json!({"id": "ev-1", "text": "hello"}))
                .expect("the turn starts");
            let requests = daemon.join().expect("the fake daemon ends");
            let start = requests
                .iter()
                .find(|r| r["method"] == "turn/start")
                .expect("a turn/start request");
            assert_eq!(
                start["params"],
                json!({"threadId": "thread-1", "input": [], "toolOutput": {
                    "name": "page_event", "namespace": "golf_live",
                    "output": "{\"id\":\"ev-1\",\"text\":\"hello\"}"}})
            );
            std::fs::remove_dir_all(home).expect("remove the fake home");
        }

        #[test]
        fn a_version_golf_was_not_tested_with_gets_the_route_its_probe_finds() {
            let home = home("newer");
            let daemon = fake_daemon(&home, "0.170.0", vec!["idle", "idle"]);
            let route = probe(&home, "thread-1").expect("the daemon has the thread");
            assert_eq!(route.version.as_deref(), Some("0.170.0"));
            assert!(
                route
                    .untested()
                    .is_some_and(|said| said.contains("Codex 0.170.0"))
            );
            route
                .deliver(&json!({"id": "ev-1"}))
                .expect("the turn starts");
            let requests = daemon.join().expect("the fake daemon ends");
            assert!(requests.iter().any(|r| r["method"] == "turn/start"));
            std::fs::remove_dir_all(home).expect("remove the fake home");
        }

        #[test]
        fn a_thread_the_daemon_has_not_loaded_falls_to_ipc_and_reports_both() {
            let home = home("unloaded");
            // A version golf was not tested with: the reason is the probe's, not the version.
            let daemon = fake_daemon(&home, "0.170.0", vec!["notLoaded"]);
            let error = probe(&home, "thread-1").expect_err("no route");
            daemon.join().expect("the fake daemon ends");
            let message = error.to_string();
            assert!(message.contains("notLoaded"), "{message}");
            assert!(message.contains("IPC:"), "{message}");
            assert!(
                !message.contains("0.170.0") && !message.contains("tested"),
                "{message}"
            );
            std::fs::remove_dir_all(home).expect("remove the fake home");
        }

        fn ipc_reply(stream: &mut UnixStream, value: &Value) {
            let bytes = value.to_string().into_bytes();
            stream
                .write_all(&u32::try_from(bytes.len()).expect("short").to_le_bytes())
                .expect("write a length");
            stream.write_all(&bytes).expect("write a frame");
        }

        fn ipc_read(stream: &mut UnixStream) -> Option<Value> {
            let mut length = [0; 4];
            stream.read_exact(&mut length).ok()?;
            let mut bytes = vec![0; usize::try_from(u32::from_le_bytes(length)).ok()?];
            stream.read_exact(&mut bytes).ok()?;
            serde_json::from_slice(&bytes).ok()
        }

        #[test]
        fn the_ipc_route_refuses_a_changed_owner() {
            let home = home("ipc");
            let listener =
                UnixListener::bind(home.join("ipc/ipc.sock")).expect("bind the fake IPC");
            let router = std::thread::spawn(move || {
                let mut starts = 0;
                for owner in ["owner-a", "owner-a", "owner-b"] {
                    let (mut stream, _) = listener.accept().expect("a connection");
                    while let Some(request) = ipc_read(&mut stream) {
                        let result = match request["method"].as_str() {
                            Some("initialize") => json!({"clientId": "golf"}),
                            Some("thread-owner-discovery") => {
                                json!({"supportsUntrustedAppInput": true})
                            }
                            Some("thread-follower-start-turn") => {
                                starts += 1;
                                json!({"result": {}})
                            }
                            _ => json!({"settings": {}}),
                        };
                        ipc_reply(
                            &mut stream,
                            &json!({"type": "response",
                            "requestId": request["requestId"], "resultType": "success",
                            "handledByClientId": owner, "result": result}),
                        );
                    }
                }
                starts
            });
            let route = probe(&home, "thread-1").expect("the IPC owner has the thread");
            assert_eq!(
                (route.transport, route.owner.as_str()),
                (Transport::Ipc, "owner-a")
            );
            assert!(route.untested().is_some(), "the owner gives no version");
            route
                .deliver(&json!({"id": "ev-1"}))
                .expect("the owner starts a turn");
            let refused = route
                .deliver(&json!({"id": "ev-2"}))
                .expect_err("another owner");
            assert!(refused.to_string().contains("owner changed"));
            assert_eq!(router.join().expect("the fake router ends"), 1);
            std::fs::remove_dir_all(home).expect("remove the fake home");
        }
    }
}
