/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fs;
#[cfg(unix)]
use std::hash::Hash;
#[cfg(unix)]
use std::hash::Hasher;
use std::io;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Write;
use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::FileTypeExt;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use serde_json::Value;
use serde_json::json;

use super::Live;
use super::calls::CallsError;
use super::invalid;
use super::public_url::PublicUrl;
use super::stream::Stream;

const MAX_REQUEST: usize = 32 * 1024 * 1024;
const ACCEPT_POLL: Duration = Duration::from_millis(25);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const HEADER_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a write of a call's line may take before the caller is taken as gone.
const CALL_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const STREAM_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const KEEPALIVE: Duration = Duration::from_secs(15);
// Eight unclassified request lines cannot use the 16 slots reserved for agents.
const MAX_THREADS: usize = 72;
const MAX_REQUEST_LINES: usize = 8;
const MAX_BROWSER_HEADERS: usize = 8;
const MAX_BROWSER: usize = 48;
const MAX_AGENTS: usize = 16;
const MAX_STREAMS: usize = 8;

#[derive(Clone, Default)]
struct Limits {
    threads: Arc<AtomicUsize>,
    request_lines: Arc<AtomicUsize>,
    browser_headers: Arc<AtomicUsize>,
    browser: Arc<AtomicUsize>,
    agents: Arc<AtomicUsize>,
    streams: Arc<AtomicUsize>,
}

struct Permit(Arc<AtomicUsize>);

impl Permit {
    fn take(counter: &Arc<AtomicUsize>, max: usize) -> Option<Self> {
        counter
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < max).then_some(n + 1)
            })
            .ok()
            .map(|_| Self(counter.clone()))
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct RequestSlots {
    line: Option<Permit>,
    agent: Option<Permit>,
    browser: Option<Permit>,
    deadline: Instant,
}

impl RequestSlots {
    fn new(line: Permit, deadline: Instant) -> Self {
        Self {
            line: Some(line),
            agent: None,
            browser: None,
            deadline,
        }
    }
}

/// What a request gets: a whole reply, or a call's lines.
enum Answer {
    Whole(&'static str, Vec<u8>),
    File(fs::File, &'static str),
    Call(super::call::Request),
    /// The id of a call whose lines the caller asks for again.
    Lookup(String),
    Events(Option<u64>, Permit),
}

const CACHE_NO_STORE: &str = "no-store";
const CACHE_IMMUTABLE: &str = "private, max-age=31536000, immutable";

/// The port and token of the project's last live page, kept so a page left open reaches a restarted
/// server, and so other `golf` processes reach it.
#[derive(serde::Deserialize, serde::Serialize)]
pub(crate) struct Endpoint {
    pub port: u16,
    pub token: String,
}

pub(crate) const ENDPOINT_FILE: &str = "live-endpoint.json";
pub(crate) const STATUS_FILE: &str = "live-status.json";
/// The `page_access` of a page that also takes requests for its public URL.
const PUBLIC_ACCESS: &str = "local-and-public-url";
const MAX_STATUS: u64 = 4096;

/// The routes and page a live process publishes.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(crate) struct Status {
    #[serde(default)]
    pub runtime_id: String,
    pub format: u32,
    pub generation: String,
    pub routes: Routes,
    /// The page on 127.0.0.1.
    pub url: Option<String>,
    /// The address the user's browser uses, given with `golf live open --public-url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<PublicUrl>,
    pub page_access: String,
    pub page_error: Option<String>,
    pub worker: bool,
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(crate) struct Routes {
    pub tcp: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unix: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unix_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<bool>,
}

impl Status {
    pub(crate) fn read(out: &Path) -> Option<Self> {
        let mut bytes = Vec::new();
        fs::File::open(out.join(STATUS_FILE))
            .ok()?
            .take(MAX_STATUS + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_STATUS {
            return None;
        }
        let status: Self = serde_json::from_slice(&bytes).ok()?;
        if status.format != 1
            || status.generation.len() != 32
            || !status.generation.bytes().all(|b| b.is_ascii_hexdigit())
            || status.routes.tcp == Some(0)
            || (status.routes.tcp.is_none()
                && status.routes.unix.is_none()
                && status.routes.queue != Some(true))
            || status.routes.queue == Some(false)
            || status
                .routes
                .unix_error
                .as_ref()
                .is_some_and(|e| e.len() > 256)
            || status.routes.unix.as_ref().is_some_and(|p| {
                #[cfg(unix)]
                {
                    !p.is_absolute()
                        || p.as_os_str().as_bytes().contains(&0)
                        || p.as_os_str().as_bytes().len()
                            >= if cfg!(target_os = "linux") { 108 } else { 104 }
                }
                #[cfg(not(unix))]
                {
                    !p.is_absolute() || p.as_os_str().len() > 4096
                }
            })
            || !["unknown", "local-only", PUBLIC_ACCESS, "unavailable"]
                .contains(&status.page_access.as_str())
            || (status.public_url.is_some() && status.url.is_none())
            || status
                .url
                .as_ref()
                .is_some_and(|url| url.len() > 256 || !url.starts_with("http://127.0.0.1:"))
            || status
                .page_error
                .as_ref()
                .is_some_and(|error| error.len() > 1024)
        {
            return None;
        }
        Some(status)
    }
}

/// Publishes `url` with the routes of the live process `generation`. Does nothing before that
/// process has published its routes, which then include it.
pub(super) fn publish_public_url(out: &Path, generation: &str, url: PublicUrl) -> io::Result<()> {
    let Some(mut status) = Status::read(out).filter(|s| s.generation == generation) else {
        return Ok(());
    };
    if status.url.is_none() {
        return Ok(());
    }
    status.public_url = Some(url);
    status.page_access = PUBLIC_ACCESS.into();
    write_private(out, STATUS_FILE, &serde_json::to_vec(&status)?)
}

impl Endpoint {
    pub(crate) fn read(out: &Path) -> Option<Self> {
        let mut bytes = Vec::new();
        fs::File::open(out.join(ENDPOINT_FILE))
            .ok()?
            .take(MAX_STATUS + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_STATUS {
            return None;
        }
        let endpoint: Self = serde_json::from_slice(&bytes).ok()?;
        (endpoint.port != 0
            && endpoint.token.len() == 32
            && endpoint.token.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some(endpoint)
    }

    fn write(&self, out: &Path) -> io::Result<()> {
        write_private(out, ENDPOINT_FILE, &serde_json::to_vec(self)?)
    }
}

/// Writes `out/name` so only this user can read it, replacing it whole. On Windows, fails when
/// `whoami` or `icacls` is missing or fails.
pub(crate) fn write_private(out: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(out)?;
    // On Windows the file is made in a new folder that is already owner-only, so it never has an
    // access list that lets another user open it.
    #[cfg(windows)]
    let folder = windows_acl::private_folder(out)?;
    #[cfg(not(windows))]
    let folder = out.to_path_buf();
    let temporary = folder.join(format!(".{name}.{}.tmp", random_hex(16)));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let result = options
        .open(&temporary)
        .and_then(|mut file| {
            // An access list of its own, so the file stays owner-only once moved out of `folder`.
            #[cfg(windows)]
            windows_acl::owner_only(&temporary, windows_acl::Entry::File)?;
            file.write_all(bytes)
        })
        .and_then(|()| fs::rename(&temporary, out.join(name)));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    #[cfg(windows)]
    let _ = fs::remove_dir(&folder);
    result
}

/// Owner-only access lists for files on Windows, set with the system's `whoami` and `icacls`, as
/// the standard library has no access list API.
#[cfg(any(windows, test))]
mod windows_acl {
    #[cfg(windows)]
    use std::io;
    #[cfg(windows)]
    use std::path::Path;
    #[cfg(windows)]
    use std::path::PathBuf;
    #[cfg(windows)]
    use std::process::Command;

    /// What [`owner_only`] gives an access list to.
    #[cfg(windows)]
    pub(super) enum Entry {
        File,
        /// A folder, whose new files and folders take the same access list.
        Folder,
    }

    /// A new, empty folder in `out` that only this user can open.
    #[cfg(windows)]
    pub(super) fn private_folder(out: &Path) -> io::Result<PathBuf> {
        let folder = out.join(format!(".private.{}.tmp", super::random_hex(16)));
        std::fs::create_dir(&folder)?;
        owner_only(&folder, Entry::Folder).inspect_err(|_| {
            let _ = std::fs::remove_dir(&folder);
        })?;
        Ok(folder)
    }

    /// Replaces `path`'s access list with one entry that gives this user full control.
    #[cfg(windows)]
    pub(super) fn owner_only(path: &Path, entry: Entry) -> io::Result<()> {
        let whoami =
            run(Command::new(system_tool("whoami.exe")).args(["/user", "/fo", "csv", "/nh"]))?;
        let user = user_sid(&whoami).ok_or_else(|| io::Error::other("whoami gave no user SID"))?;
        let inherit = match entry {
            Entry::File => "",
            Entry::Folder => "(OI)(CI)",
        };
        run(Command::new(system_tool("icacls.exe"))
            .arg(path)
            .args(["/inheritance:r", "/grant:r"])
            .arg(format!("*{user}:{inherit}F")))
        .map(|_| ())
    }

    /// A tool in the Windows system folder, so a program of the same name elsewhere is never run.
    #[cfg(windows)]
    fn system_tool(name: &str) -> PathBuf {
        std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
            .join("System32")
            .join(name)
    }

    /// The standard output of `command`, or an error with its standard error when it fails.
    #[cfg(windows)]
    fn run(command: &mut Command) -> io::Result<String> {
        let output = command.output()?;
        if !output.status.success() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "could not make the file private: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// The SID in `whoami /user /fo csv /nh` output, such as `"host\name","S-1-5-21-1-2-3-1001"`.
    pub(super) fn user_sid(output: &str) -> Option<&str> {
        let sid = output.trim().rsplit(',').next()?.trim_matches('"');
        (sid.starts_with("S-1-") && sid[4..].bytes().all(|b| b.is_ascii_digit() || b == b'-'))
            .then_some(sid)
    }
}

/// `bytes` random bytes from the operating system, as hexadecimal.
pub(crate) fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0; bytes];
    fill_random(&mut buffer);
    buffer.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Fills `buffer` from the operating system's random source.
pub(crate) fn fill_random(buffer: &mut [u8]) {
    // The standard library's `HashMap` also panics when the system gives no random bytes.
    getrandom::fill(buffer).expect("the operating system gives random bytes");
}

/// The `kind` in an error reply for a request this page server does not take.
pub(crate) const UNSUPPORTED: &str = "unsupported";
/// The `kind` in an error reply that refuses a call before taking it.
pub(crate) const REFUSED: &str = "refused";
pub(crate) const BUSY: &str = "busy";

/// The body of an error reply: its message, its `kind`, and the call id in use where that is why.
fn error_body(error: &io::Error) -> Vec<u8> {
    let kind = match error.kind() {
        io::ErrorKind::Unsupported => Some(UNSUPPORTED),
        io::ErrorKind::PermissionDenied => Some(REFUSED),
        io::ErrorKind::ResourceBusy => Some(BUSY),
        _ => None,
    };
    let in_use = match error.get_ref().and_then(|e| e.downcast_ref::<CallsError>()) {
        Some(CallsError::InUse(id)) => Some(id.as_str()),
        _ => None,
    };
    json!({"error": error.to_string(), "kind": kind, "id_in_use": in_use})
        .to_string()
        .into_bytes()
}

/// `error` as a refusal of a call, where the page server takes calls at all.
fn refusal(error: io::Error) -> io::Error {
    match error.kind() {
        io::ErrorKind::Unsupported => error,
        _ => io::Error::new(io::ErrorKind::PermissionDenied, error.to_string()),
    }
}
/// The file a page server holds locked while it runs, so one serves each project.
const LOCK_FILE: &str = ".live.lock";

fn lock_file(out: &Path) -> io::Result<fs::File> {
    fs::create_dir_all(out)?;
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(out.join(LOCK_FILE))
}

/// Whether a page server runs for the project whose output folder is `out`. The check holds the
/// lock shared for a moment, so it never looks like a server to another check or a starting server.
pub(crate) fn served(out: &Path) -> bool {
    let Ok(file) = fs::File::open(out.join(LOCK_FILE)) else {
        return false;
    };
    match file.try_lock_shared() {
        // A child process started on another thread keeps a copy of the file, and the lock with
        // it, until it runs its program. Unlocking releases the lock through every copy.
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(fs::TryLockError::WouldBlock) => true,
        Err(fs::TryLockError::Error(_)) => false,
    }
}

#[cfg(test)]
fn acquire_lock(lock: &fs::File, mut wait: impl FnMut(Duration)) -> io::Result<()> {
    const RETRIES: usize = 4;
    const PAUSE: Duration = Duration::from_millis(40);
    for _ in 0..RETRIES {
        match lock.try_lock() {
            Ok(()) => return Ok(()),
            Err(fs::TryLockError::WouldBlock) => wait(PAUSE),
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
    }
    match lock.try_lock() {
        Ok(()) => Ok(()),
        Err(fs::TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::ResourceBusy,
            "another golf process serves this project's live page",
        )),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

/// The page's error where golf live open cannot listen on 127.0.0.1, with the error it got.
fn no_listener(error: Option<&io::Error>) -> String {
    match error {
        Some(error) if error.kind() == io::ErrorKind::PermissionDenied => format!(
            "this process may not listen on 127.0.0.1 ({error}), as in a sandbox, so the page is \
             unavailable; command routes still work. Stop it with golf live stop and run golf live \
             open outside the sandbox: in Codex, as an escalated command"
        ),
        _ => "cannot listen on 127.0.0.1; the page is unavailable, but command routes still work"
            .into(),
    }
}

#[cfg(unix)]
fn socket_path(root: &Path, out: &Path) -> Option<PathBuf> {
    let bases = [
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")),
    ];
    socket_path_in(root, out, bases.into_iter().flatten())
}

/// The socket path for a project: in its output folder when the path is short enough, otherwise
/// in the first of `bases` that is a private folder of this user.
#[cfg(unix)]
fn socket_path_in(
    root: &Path,
    out: &Path,
    bases: impl IntoIterator<Item = PathBuf>,
) -> Option<PathBuf> {
    const LIMIT: usize = if cfg!(target_os = "linux") { 108 } else { 104 };
    let project = out.canonicalize().ok()?.join("live.sock");
    if project.as_os_str().as_bytes().len() < LIMIT {
        return Some(project);
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    root.canonicalize().ok()?.hash(&mut hash);
    bases
        .into_iter()
        .find_map(|base| short_socket(&base, hash.finish(), LIMIT))
}

#[cfg(unix)]
fn short_socket(base: &Path, hash: u64, limit: usize) -> Option<PathBuf> {
    let meta = fs::symlink_metadata(base).ok()?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.permissions().mode() & 0o022 != 0
    {
        return None;
    }
    let folder = base.join("golf-live").join(format!("{hash:016x}"));
    if folder.join("live.sock").as_os_str().as_bytes().len() >= limit {
        return None;
    }
    for dir in [folder.parent()?, folder.as_path()] {
        if let Err(e) = fs::create_dir(dir)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return None;
        }
        let meta = fs::symlink_metadata(dir).ok()?;
        if !meta.is_dir() || meta.uid() != rustix::process::getuid().as_raw() {
            return None;
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).ok()?;
    }
    Some(folder.join("live.sock"))
}

#[cfg(unix)]
fn bind_socket(path: &Path) -> io::Result<UnixListener> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => fs::remove_file(path)?,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "socket path is not a socket",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub(super) fn start_locked(
    live: Arc<Live>,
    assets: Option<PathBuf>,
    page_error: Option<String>,
    lock: fs::File,
) -> io::Result<Option<String>> {
    start_with_socket_path_locked(
        live,
        assets,
        page_error,
        socket_path,
        Limits::default(),
        Some(lock),
    )
}

pub(super) fn lock_for_start(out: &Path) -> io::Result<fs::File> {
    lock_for_start_with(out, Duration::from_secs(10))
}

fn lock_for_start_with(out: &Path, timeout: Duration) -> io::Result<fs::File> {
    let lock = lock_file(out)?;
    let deadline = Instant::now() + timeout;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(fs::TryLockError::WouldBlock)
                if Instant::now() >= deadline || (served(out) && Status::read(out).is_some()) =>
            {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "another golf process holds this project's live page lock",
                ));
            }
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(
                ACCEPT_POLL.min(deadline.saturating_duration_since(Instant::now())),
            ),
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
    }
}

#[cfg(not(unix))]
fn socket_path(_: &Path, _: &Path) -> Option<PathBuf> {
    None
}

#[cfg(test)]
fn start_with_socket_path(
    live: Arc<Live>,
    assets: Option<PathBuf>,
    page_error: Option<String>,
    choose_socket: impl FnOnce(&Path, &Path) -> Option<PathBuf>,
    limits: Limits,
) -> io::Result<Option<String>> {
    start_with_socket_path_locked(live, assets, page_error, choose_socket, limits, None)
}

fn start_with_socket_path_locked(
    live: Arc<Live>,
    assets: Option<PathBuf>,
    page_error: Option<String>,
    choose_socket: impl FnOnce(&Path, &Path) -> Option<PathBuf>,
    limits: Limits,
    already_locked: Option<fs::File>,
) -> io::Result<Option<String>> {
    let out = live.project.out();
    let lock = match already_locked {
        Some(lock) => lock,
        #[cfg(test)]
        None => {
            let lock = lock_file(&out)?;
            acquire_lock(&lock, std::thread::sleep)?;
            lock
        }
        #[cfg(not(test))]
        None => return Err(io::Error::other("live page lock missing")),
    };
    let previous = Endpoint::read(&out);
    let mut bind_error = None;
    let listener = if std::env::var_os("GOLF_LIVE_TEST_NO_TCP").is_some() {
        None
    } else {
        previous
            .as_ref()
            .and_then(|e| TcpListener::bind(("127.0.0.1", e.port)).ok())
            .or_else(|| {
                TcpListener::bind(("127.0.0.1", 0))
                    .map_err(|error| bind_error = Some(error))
                    .ok()
            })
    };
    if let Some(listener) = &listener {
        listener.set_nonblocking(true)?;
    }
    let port = listener
        .as_ref()
        .map(|l| l.local_addr().map(|a| a.port()))
        .transpose()?;
    let token = previous.map_or_else(|| random_hex(16), |e| e.token);
    // The endpoint supplies the token to queue and Unix clients even without an HTTP listener.
    Endpoint {
        port: port.unwrap_or(1),
        token: token.clone(),
    }
    .write(&out)?;
    let authority = format!("127.0.0.1:{}", port.unwrap_or(1));
    // The agent token is published under the page lock even when there is no held worker.
    write_private(&out, super::call::TOKEN_FILE, live.agent_token.as_bytes())?;
    if let Some(held) = live.held.get() {
        held.publish()?;
    }
    #[cfg(unix)]
    let socket = choose_socket(&live.project.root, &out);
    #[cfg(not(unix))]
    let _ = choose_socket;
    #[cfg(unix)]
    let unix = socket.as_ref().and_then(|path| {
        if path.parent() == out.canonicalize().ok().as_deref() {
            let meta = fs::symlink_metadata(&out).ok()?;
            if !meta.is_dir() || meta.uid() != rustix::process::getuid().as_raw() {
                return None;
            }
            fs::set_permissions(&out, fs::Permissions::from_mode(0o700)).ok()?;
        }
        bind_socket(path)
            .ok()
            .map(|listener| (path.clone(), listener))
    });
    let queue = super::queue::prepare(&out).is_ok();
    #[cfg(unix)]
    let has_unix = unix.is_some();
    #[cfg(not(unix))]
    let has_unix = false;
    if port.is_none() && !has_unix && !queue {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "no command route can start (TCP, Unix or file queue)",
        ));
    }
    let url = assets
        .as_ref()
        .filter(|_| port.is_some())
        .map(|_| format!("http://{authority}/"));
    let status = Status {
        format: 1,
        runtime_id: super::client::runtime_id(),
        generation: live.generation.clone(),
        routes: Routes {
            tcp: port,
            queue: queue.then_some(true),
            unix_error: {
                #[cfg(unix)]
                {
                    (unix.is_none()).then(|| {
                        if socket.is_none() {
                            "Unix socket path is too long and no private per-user folder is available".into()
                        } else {
                            "cannot bind the Unix socket".into()
                        }
                    })
                }
                #[cfg(not(unix))]
                {
                    None
                }
            },
            unix: {
                #[cfg(unix)]
                {
                    unix.as_ref().map(|(path, _)| path.clone())
                }
                #[cfg(not(unix))]
                {
                    None
                }
            },
        },
        url: url.clone(),
        public_url: url.as_ref().and(live.public_url()),
        page_access: match (&url, live.public_url()) {
            (Some(_), Some(_)) => PUBLIC_ACCESS,
            (Some(_), None) => "local-only",
            (None, _) => "unavailable",
        }
        .into(),
        page_error: page_error.or_else(|| port.is_none().then(|| no_listener(bind_error.as_ref()))),
        worker: live.held.get().is_some(),
    };
    write_private(&out, STATUS_FILE, &serde_json::to_vec(&status)?)?;
    if queue {
        let (live_queue, token_queue) = (live.clone(), token.clone());
        let folder = out.join("live-queue");
        std::thread::Builder::new()
            .name("golf-live-queue".into())
            .spawn(move || super::queue::serve(&folder, &live_queue, &token_queue))?;
    }
    let shared = Arc::new((assets, authority, token, limits));
    #[cfg(unix)]
    if let Some((path, socket)) = unix {
        socket.set_nonblocking(true)?;
        let (live_unix, shared_unix, out_unix) = (live.clone(), shared.clone(), out.clone());
        let generation_unix = live.generation.clone();
        std::thread::Builder::new()
            .name("golf-live-unix".into())
            .spawn(move || {
                while !live_unix.stopped.load(Ordering::SeqCst) {
                    match socket.accept() {
                        Ok((mut stream, _)) => {
                            let (line, thread) = match take_request_permits(&shared_unix.3) {
                                Ok(permits) => permits,
                                Err(reason) => {
                                    let _ = stream.set_write_timeout(Some(REQUEST_TIMEOUT));
                                    let _ = write_unavailable(&mut stream, &reason);
                                    continue;
                                }
                            };
                            let (live, shared) = (live_unix.clone(), shared_unix.clone());
                            let header_deadline = Instant::now() + HEADER_TIMEOUT;
                            if let Err(e) = std::thread::Builder::new()
                                .name("golf-live-request".into())
                                .spawn(move || {
                                    let _thread = thread;
                                    let (assets, authority, token, limits) = &*shared;
                                    if let Err(e) = serve(
                                        Stream::Unix(stream),
                                        RequestSlots::new(line, header_deadline),
                                        &live,
                                        assets,
                                        authority,
                                        token,
                                        limits,
                                    ) {
                                        eprintln!("Golf live Unix: {e}");
                                    }
                                })
                            {
                                eprintln!("Golf live Unix: {e}");
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(ACCEPT_POLL)
                        }
                        Err(e) => {
                            eprintln!("Golf live Unix listener: {e}");
                            break;
                        }
                    }
                }
                if Status::read(&out_unix).is_some_and(|s| {
                    s.generation == generation_unix && s.routes.unix.as_ref() == Some(&path)
                }) {
                    let _ = fs::remove_file(&path);
                }
            })?;
    }
    let generation = live.generation.clone();
    let owner = live.clone();
    std::thread::Builder::new()
        .name("golf-live-owner".into())
        .spawn(move || {
            let _lock = lock;
            while !owner.stopped.load(Ordering::SeqCst) {
                std::thread::sleep(ACCEPT_POLL);
            }
            // The parts' comparisons stop, and their children are killed, with the server.
            owner.diffs.stop();
            owner.diffs.wait(super::part_diff::STOP_WAIT);
            if let Some(status) = Status::read(&out).filter(|s| s.generation == generation) {
                #[cfg(unix)]
                if let Some(path) = status.routes.unix {
                    let _ = fs::remove_file(path);
                }
                #[cfg(not(unix))]
                drop(status);
                let _ = fs::remove_file(out.join(STATUS_FILE));
            }
        })?;
    if let Some(listener) = listener {
        std::thread::Builder::new()
            .name("golf-live-http".into())
            .spawn(move || {
                while !live.stopped.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let (line, thread) = match take_request_permits(&shared.3) {
                                Ok(permits) => permits,
                                Err(reason) => {
                                    let _ = stream.set_write_timeout(Some(REQUEST_TIMEOUT));
                                    let _ = write_unavailable(&mut stream, &reason);
                                    continue;
                                }
                            };
                            // A hook's request is held for a while, so each request has a thread.
                            let (live, shared) = (live.clone(), shared.clone());
                            let header_deadline = Instant::now() + HEADER_TIMEOUT;
                            let spawned = std::thread::Builder::new()
                                .name("golf-live-request".into())
                                .spawn(move || {
                                    let _thread = thread;
                                    let (assets, authority, token, limits) = &*shared;
                                    if let Err(e) = serve(
                                        Stream::Tcp(stream),
                                        RequestSlots::new(line, header_deadline),
                                        &live,
                                        assets,
                                        authority,
                                        token,
                                        limits,
                                    ) {
                                        eprintln!("Golf live HTTP: {e}");
                                    }
                                });
                            if let Err(e) = spawned {
                                eprintln!("Golf live HTTP: {e}");
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(ACCEPT_POLL)
                        }
                        Err(e) => {
                            eprintln!("Golf live listener: {e}");
                            break;
                        }
                    }
                }
            })?;
    }
    Ok(url)
}

fn serve(
    mut stream: Stream,
    mut slots: RequestSlots,
    live: &Arc<Live>,
    assets: &Option<PathBuf>,
    authority: &str,
    token: &str,
    limits: &Limits,
) -> io::Result<()> {
    live.requested();
    stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
    stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
    let result = request(
        &mut stream,
        &mut slots,
        live,
        assets,
        authority,
        token,
        limits,
    );
    live.requested();
    let (status, mime, bytes) = match result {
        Ok(Answer::Call(call)) => {
            stream.set_read_timeout(None)?;
            stream.set_write_timeout(Some(CALL_WRITE_TIMEOUT))?;
            return live.run_call(call, stream);
        }
        Ok(Answer::Lookup(id)) => {
            stream.set_read_timeout(None)?;
            stream.set_write_timeout(Some(CALL_WRITE_TIMEOUT))?;
            write_lines_head(&mut stream)?;
            return live.lookup(&id, stream);
        }
        Ok(Answer::Events(cursor, _permit)) => {
            stream.set_write_timeout(Some(STREAM_WRITE_TIMEOUT))?;
            return stream_events(&mut stream, live, cursor, KEEPALIVE);
        }
        Ok(Answer::File(file, cache_control)) => {
            let length = file.metadata()?.len();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {length}\r\n\
                 Connection: close\r\nCache-Control: {cache_control}\r\nX-Content-Type-Options: nosniff\r\n\
                 Referrer-Policy: no-referrer\r\nContent-Security-Policy: {PAGE_CSP}\r\n\r\n"
            )?;
            io::copy(&mut file.take(length), &mut stream)?;
            return Ok(());
        }
        Ok(Answer::Whole(mime, bytes)) => ("200 OK", mime, bytes),
        Err(e) if e.kind() == io::ErrorKind::ResourceBusy => (
            "503 Service Unavailable",
            "application/json",
            error_body(&e),
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            ("404 Not Found", "application/json", error_body(&e))
        }
        Err(e) => ("400 Bad Request", "application/json", error_body(&e)),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: {PAGE_CSP}\r\n\r\n",
        bytes.len()
    )?;
    stream.write_all(&bytes)
}

/// The head of a reply of JSON lines, which end when the connection does.
pub(super) fn write_lines_head(stream: &mut Stream) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\
         Cache-Control: no-store\r\n\r\n"
    )
}

/// A whole reply with `error`, as `serve` gives any request that fails.
pub(super) fn write_error(stream: &mut Stream, error: &io::Error) -> io::Result<()> {
    let bytes = error_body(error);
    write!(
        stream,
        "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\nCache-Control: no-store\r\n\r\n",
        bytes.len()
    )?;
    stream.write_all(&bytes)
}

fn take_request_permits(limits: &Limits) -> io::Result<(Permit, Permit)> {
    let line = Permit::take(&limits.request_lines, MAX_REQUEST_LINES).ok_or_else(|| {
        io::Error::new(io::ErrorKind::ResourceBusy, "request line capacity reached")
    })?;
    let thread = Permit::take(&limits.threads, MAX_THREADS).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::ResourceBusy,
            "request thread capacity reached",
        )
    })?;
    Ok((line, thread))
}

fn write_unavailable(stream: &mut impl Write, reason: &io::Error) -> io::Result<()> {
    let body = json!({"error": reason.to_string(), "kind": BUSY}).to_string();
    write!(
        stream,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    )
}

const PAGE_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; worker-src 'self' blob:; frame-ancestors 'none'";

fn stream_events(
    stream: &mut Stream,
    live: &Live,
    cursor: Option<u64>,
    interval: Duration,
) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: {PAGE_CSP}\r\n\r\nretry: 1000\n\n"
    )?;
    let Some(mut cursor) = cursor else {
        return stream.write_all(b"event: reset\ndata: {}\n\n");
    };
    let mut pose_sequence = 0;
    let mut connected = live.state().connected();
    let mut next_keepalive = Instant::now() + interval;
    loop {
        let state = live.state();
        let batch = live.progress_after(cursor);
        let Some(batch) = batch else {
            return stream.write_all(b"event: reset\ndata: {}\n\n");
        };
        if !batch.is_empty() {
            drop(state);
            for (id, record) in batch {
                write!(stream, "id: {id}\nevent: progress\ndata: {record}\n\n")?;
                cursor = id;
            }
            continue;
        }
        if state.pose_sequence > pose_sequence
            && let Some(pose) = &state.pose
        {
            pose_sequence = state.pose_sequence;
            let pose = pose.to_string();
            drop(state);
            write!(stream, "event: pose\ndata: {pose}\n\n")?;
            continue;
        }
        let (state, _) = live
            .changed
            .wait_timeout(
                state,
                next_keepalive.saturating_duration_since(Instant::now()),
            )
            .unwrap_or_else(|e| e.into_inner());
        let now_connected = state.connected();
        if live
            .progress_after(cursor)
            .is_some_and(|events| !events.is_empty())
        {
            connected = now_connected;
            continue;
        }
        drop(state);
        if now_connected != connected {
            connected = now_connected;
            write!(
                stream,
                "event: progress\ndata: {{\"type\":\"viewer_status\",\"data\":{{\"viewer_connected\":{connected}}}}}\n\n"
            )?;
        }
        if Instant::now() >= next_keepalive {
            stream.write_all(b": keepalive\n\n")?;
            next_keepalive = Instant::now() + interval;
        }
        if live.stopped.load(Ordering::SeqCst) {
            return Ok(());
        }
    }
}

struct DeadlineReader<'a> {
    stream: &'a mut Stream,
    deadline: Option<Instant>,
}

impl Read for DeadlineReader<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if let Some(deadline) = self.deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "request headers timed out",
                ));
            }
            self.stream.set_read_timeout(Some(remaining))?;
        }
        self.stream.read(bytes)
    }
}

/// Whether a request's Host and Origin name this page: on 127.0.0.1 at `authority`, or at the
/// public URL a forwarder passes on, which may keep the browser's Host or give its own. A request
/// with no Origin comes from no web page.
fn page_host_and_origin(
    host: &str,
    origin: Option<&str>,
    authority: &str,
    public: Option<&PublicUrl>,
) -> bool {
    let host_ok = host == authority || public.is_some_and(|public| public.is_host(host));
    let origin_ok = origin.is_none_or(|origin| {
        origin.strip_prefix("http://") == Some(authority)
            || public.is_some_and(|public| public.is_origin(origin))
    });
    host_ok && origin_ok
}

fn request(
    stream: &mut Stream,
    slots: &mut RequestSlots,
    live: &Arc<Live>,
    assets: &Option<PathBuf>,
    authority: &str,
    token: &str,
    limits: &Limits,
) -> io::Result<Answer> {
    let mut reader = BufReader::new(
        DeadlineReader {
            stream,
            deadline: Some(slots.deadline),
        }
        .take(MAX_REQUEST as u64),
    );
    let mut first = String::new();
    reader.read_line(&mut first)?;
    if Instant::now() >= slots.deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "request headers timed out",
        ));
    }
    let words: Vec<_> = first.split_whitespace().collect();
    if words.len() != 3 {
        return Err(invalid("invalid request"));
    }
    let method = words[0];
    let path = words[1]
        .strip_prefix('/')
        .ok_or_else(|| invalid("invalid request path"))?;
    // Keep bookmarked page URLs and existing command clients working.
    let path = match path.split_once('/') {
        Some((given, rest)) if super::constant_time_eq(given, token) => rest,
        _ => path,
    };
    let browser_header = if method == "POST" && path == "agent" {
        slots.agent = Some(Permit::take(&limits.agents, MAX_AGENTS).ok_or_else(|| {
            io::Error::new(io::ErrorKind::ResourceBusy, "agent capacity reached")
        })?);
        None
    } else {
        let header =
            Permit::take(&limits.browser_headers, MAX_BROWSER_HEADERS).ok_or_else(|| {
                io::Error::new(io::ErrorKind::ResourceBusy, "header capacity reached")
            })?;
        slots.browser = Some(Permit::take(&limits.browser, MAX_BROWSER).ok_or_else(|| {
            io::Error::new(io::ErrorKind::ResourceBusy, "browser capacity reached")
        })?);
        Some(header)
    };
    slots.line = None;
    let mut host = String::new();
    let mut credential = None;
    let mut origin = None;
    let mut length = 0;
    let mut last_event_id = None;
    loop {
        if Instant::now() >= slots.deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "request headers timed out",
            ));
        }
        let mut header_line = String::new();
        if reader.read_line(&mut header_line)? == 0 {
            return Err(invalid("incomplete headers"));
        }
        if header_line == "\r\n" {
            break;
        }
        let (key, value) = header_line
            .split_once(':')
            .ok_or_else(|| invalid("invalid header"))?;
        match key.to_ascii_lowercase().as_str() {
            "host" => host = value.trim().to_owned(),
            "authorization" => credential = value.trim().strip_prefix("Bearer ").map(str::to_owned),
            "origin" => origin = Some(value.trim().to_owned()),
            "content-length" => length = value.trim().parse::<usize>().map_err(invalid_parse)?,
            "last-event-id" => {
                last_event_id = Some(value.trim().chars().take(21).collect::<String>())
            }
            "transfer-encoding" => return Err(invalid("transfer encoding is unsupported")),
            _ => {}
        }
    }
    if Instant::now() >= slots.deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "request headers timed out",
        ));
    }
    drop(browser_header);
    reader.get_mut().get_mut().deadline = None;
    reader
        .get_mut()
        .get_mut()
        .stream
        .set_read_timeout(Some(REQUEST_TIMEOUT))?;
    if !page_host_and_origin(
        &host,
        origin.as_deref(),
        authority,
        live.public_url().as_ref(),
    ) {
        return Err(invalid("foreign origin"));
    }
    if method == "POST" && path == "exploration" {
        if host != authority
            || origin.as_deref() != Some(format!("http://{authority}").as_str())
            || length > 16 * 1024
        {
            return Err(invalid("invalid explorer request"));
        }
        let mut bytes = vec![0; length];
        reader.read_exact(&mut bytes)?;
        let result = live.explore_event(
            credential
                .as_deref()
                .ok_or_else(|| invalid("missing explorer credential"))?,
            &bytes,
        )?;
        return Ok(Answer::Whole(
            "application/json",
            serde_json::to_vec(&result)?,
        ));
    }
    if method == "POST" && ["event", "agent"].contains(&path) {
        if length > MAX_REQUEST {
            return Err(invalid("request is too large"));
        }
        let mut bytes = vec![0; length];
        reader.read_exact(&mut bytes)?;
        let body: Value = serde_json::from_slice(&bytes)?;
        if path == "event" {
            // A browser sends its page's origin with every POST; events without one are not the
            // user's page.
            if origin.is_none() {
                return Err(invalid("an event must come from the page"));
            }
            live.browser(body)?;
            return Ok(Answer::Whole("application/json", b"{}".to_vec()));
        }
        // Requests from other golf processes; a browser always sends an origin.
        if origin.is_some() {
            return Err(invalid("foreign origin"));
        }
        if matches!(stream, Stream::Tcp(_)) {
            live.check_agent_token(&body)?;
        }
        if body["request"] == "call" || body["request"] == "lookup" {
            #[cfg(target_os = "linux")]
            let allowed = super::stream::caller_allowed(stream).unwrap_or(false);
            #[cfg(not(target_os = "linux"))]
            let allowed = false;
            if !allowed {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "held calls need a Linux Unix peer with matching namespaces, cgroup and security settings",
                ));
            }
        }
        if body["request"] == "call" {
            return live.call_request(body).map(Answer::Call).map_err(refusal);
        }
        if body["request"] == "lookup" {
            return live
                .lookup_request(&body)
                .map(Answer::Lookup)
                .map_err(refusal);
        }
        let mut body = body;
        if let Some(object) = body.as_object_mut() {
            object.remove("token");
        }
        return Ok(Answer::Whole(
            "application/json",
            serde_json::to_vec(&live.agent_request(body)?)?,
        ));
    }
    if method != "GET" {
        return Err(invalid("unsupported method"));
    }
    if path == "events" || path.starts_with("events?") {
        let after = path
            .strip_prefix("events?after=")
            .filter(|n| n.len() <= 20 && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse::<u64>().ok());
        let cursor = match last_event_id {
            Some(header)
                if header.len() <= 20
                    && !header.is_empty()
                    && header.bytes().all(|b| b.is_ascii_digit()) =>
            {
                header.parse::<u64>().ok()
            }
            Some(_) => None,
            None => after,
        };
        let permit = Permit::take(&limits.streams, MAX_STREAMS).ok_or_else(|| {
            io::Error::new(io::ErrorKind::ResourceBusy, "stream capacity reached")
        })?;
        return Ok(Answer::Events(cursor, permit));
    }
    if let Some(name) = path.strip_prefix("render-models/") {
        if name.ends_with(".request.json") {
            return Ok(Answer::Whole(
                "application/json",
                live.render_request(name)?,
            ));
        }
        return Ok(Answer::Whole(
            "application/octet-stream",
            live.render_model(name)?,
        ));
    }
    if path == "golf/project.json"
        || path.starts_with(crate::model_artifacts::MODEL_GEOMETRY_PREFIX)
        || path.starts_with("golf/overlays/")
    {
        let catalog = crate::model_artifacts::Catalog::read(&live.project.root)?;
        if path == "golf/project.json" {
            return Ok(Answer::Whole(
                "application/json",
                serde_json::to_vec(&catalog)?,
            ));
        }
        let catalog =
            catalog.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No Golf project"))?;
        return catalog
            .geometry(path)
            .map(|file| Answer::File(file, CACHE_NO_STORE));
    }
    if path == "state" {
        return Ok(Answer::Whole(
            "application/json",
            serde_json::to_vec(&live.page_snapshot())?,
        ));
    }
    if let Some(sha) = path.strip_prefix("files/") {
        if !crate::page::valid_sha(sha) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "unknown file"));
        }
        let file = stored_file(&live.project, sha)
            .map_err(|_| io::Error::new(io::ErrorKind::NotFound, "unknown file"))?;
        return Ok(Answer::File(fs::File::open(file)?, CACHE_IMMUTABLE));
    }
    if path == "files" {
        return Err(io::Error::new(io::ErrorKind::NotFound, "unknown file"));
    }
    let assets = assets
        .as_deref()
        .ok_or_else(|| invalid("the live page is unavailable"))?;
    let defaults = super::dev::Assets::default();
    let page_assets = live.dev_assets.get().unwrap_or(&defaults);
    if path == "dev-revision" {
        return Ok(Answer::Whole(
            "text/plain",
            super::dev::revision(&live.project.root, assets, page_assets)?.into_bytes(),
        ));
    }
    if path == "dev-reload.js" {
        return Ok(Answer::Whole(
            "text/javascript; charset=utf-8",
            include_bytes!("dev-reload.js").to_vec(),
        ));
    }
    let path = path.split_once('?').map_or(path, |(name, _)| name);
    if path == "explore.html" && host == authority {
        return Ok(Answer::Whole(
            "text/html; charset=utf-8",
            include_bytes!("explore.html").to_vec(),
        ));
    }
    if path == HEADLESS_PAGE {
        return Ok(Answer::Whole(
            "text/html; charset=utf-8",
            include_bytes!("../render/headless-page.html").to_vec(),
        ));
    }
    let entry;
    let name = if path.is_empty() || path.ends_with('/') {
        entry = format!("{path}index.html");
        &entry
    } else {
        path
    };
    let file = match super::dev::authored(&live.project.root, name)? {
        Some(file) => file,
        None => page_assets.file(
            assets,
            if name == "index.html" {
                "stage.html"
            } else {
                name
            },
        )?,
    };
    let mime = match file.extension().and_then(|s| s.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("woff2") => "font/woff2",
        _ => return Err(invalid("unsupported asset")),
    };
    let mut bytes = fs::read(file)?;
    if mime == "text/html; charset=utf-8" {
        let html = String::from_utf8(bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let script = format!(
            "<script src=\"/dev-reload.js\" data-revision=\"{}\" defer></script></head>",
            super::dev::revision(&live.project.root, assets, page_assets)?
        );
        bytes = html.replacen("</head>", &script, 1).into_bytes();
    }
    Ok(Answer::Whole(mime, bytes))
}

/// The page golf's headless browser shows: it draws the renders no page the user sees draws.
pub(super) const HEADLESS_PAGE: &str = "golf-headless.html";

fn invalid_parse(e: std::num::ParseIntError) -> io::Error {
    invalid(e.to_string())
}

/// The file `sha` in the project: a posted file, a placed part's transfer, or a page file.
pub(crate) fn stored_file(project: &crate::project::Project, sha: &str) -> io::Result<PathBuf> {
    let out = project.out();
    confined(&out, &format!("files/{sha}"))
        .or_else(|_| confined(&out, &format!("{}/{sha}", super::PARTS)))
        .or_else(|_| confined(&crate::model_artifacts::page_files_dir(&project.root), sha))
}

pub(crate) fn confined(root: &Path, relative: &str) -> io::Result<PathBuf> {
    if relative.contains(['\\', '%', '?', '#'])
        || !Path::new(relative)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(invalid("invalid path"));
    }
    let root = root.canonicalize()?;
    let file = root.join(relative).canonicalize()?;
    if !file.starts_with(&root) {
        return Err(invalid("path leaves the asset folder"));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use std::net::TcpStream;

    use super::*;

    #[test]
    fn a_sandbox_that_refuses_the_listener_says_where_to_run_golf_live_open() {
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert!(no_listener(Some(&denied)).contains("outside the sandbox"));
        let used = io::Error::from(io::ErrorKind::AddrInUse);
        assert!(no_listener(Some(&used)).starts_with("cannot listen on 127.0.0.1"));
        assert!(no_listener(None).starts_with("cannot listen on 127.0.0.1"));
    }

    #[test]
    fn random_hex_gives_the_bytes_asked_for_and_differs_each_time() {
        let [a, b] = [random_hex(16), random_hex(16)];
        assert_eq!((a.len(), b.len()), (32, 32));
        assert!(a.bytes().chain(b.bytes()).all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
        assert_eq!(random_hex(3).len(), 6);
    }

    #[test]
    fn user_sid_is_read_from_whoami_output() {
        assert_eq!(
            windows_acl::user_sid("\"host\\name\",\"S-1-5-21-10-20-30-1001\"\r\n"),
            Some("S-1-5-21-10-20-30-1001")
        );
        assert_eq!(windows_acl::user_sid("\"host\\name\",\"S-1-5-21;x\""), None);
        assert_eq!(windows_acl::user_sid(""), None);
    }

    /// The private file's access list has one entry: this user's.
    #[cfg(windows)]
    #[test]
    fn private_file_has_only_this_users_access() {
        let dir = tempfile::tempdir().expect("output folder");
        write_private(dir.path(), "secret.json", b"{}").expect("write the private file");
        let path = dir.path().join("secret.json");
        let listing = std::process::Command::new("icacls")
            .arg(&path)
            .output()
            .expect("run icacls");
        let listing = String::from_utf8_lossy(&listing.stdout);
        let entries = listing
            .lines()
            .filter(|line| line.contains(":(") && !line.starts_with("Successfully"))
            .count();
        assert_eq!(entries, 1, "{listing}");
        assert_eq!(fs::read(&path).expect("read the private file"), b"{}");
    }

    #[test]
    fn posted_file_route_and_browser_events_remain_open() {
        let dir = tempfile::tempdir().expect("project");
        let source = dir.path().join("recording.bin");
        fs::write(&source, b"recording").expect("source");
        crate::page::post(dir.path(), "simulation", false, "", Some(&source)).expect("post file");
        let live = Live::new(crate::project::Project::new(dir.path()));
        live.load_log().expect("load posted record");
        let sha = super::super::site_push::sha256_hex(b"recording");
        let send = |method: &str, path: &str, body: &str| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).expect("listener");
            let mut client =
                TcpStream::connect(listener.local_addr().expect("address")).expect("client");
            let (server, _) = listener.accept().expect("server");
            let live = live.clone();
            let worker = std::thread::spawn(move || {
                let limits = Limits::default();
                let line =
                    Permit::take(&limits.request_lines, MAX_REQUEST_LINES).expect("request slot");
                serve(
                    Stream::Tcp(server),
                    RequestSlots::new(line, Instant::now() + HEADER_TIMEOUT),
                    &live,
                    &None,
                    "127.0.0.1:1234",
                    "test-token",
                    &limits,
                )
            });
            write!(
                client,
                "{method} /{path} HTTP/1.1\r\nHost: 127.0.0.1:1234\r\nOrigin: http://127.0.0.1:1234\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .expect("request");
            let mut reply = String::new();
            client.read_to_string(&mut reply).expect("response");
            worker.join().expect("worker").expect("serve");
            reply
        };
        let good = send("GET", &format!("files/{sha}"), "");
        assert!(good.starts_with("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n"));
        assert!(good.ends_with("\r\n\r\nrecording"));
        // A placed part's transfer is read at the same route.
        let parts = live.project.out().join(super::super::PARTS);
        fs::create_dir_all(&parts).expect("parts folder");
        let part = super::super::site_push::sha256_hex(b"part");
        fs::write(parts.join(&part), b"part").expect("transfer");
        assert!(send("GET", &format!("files/{part}"), "").ends_with("\r\n\r\npart"));
        for bad in [
            format!("files/{}", sha.to_uppercase()),
            format!("files/{sha}/extra"),
            "files/../recording.bin".into(),
            "files".into(),
            "files/a".into(),
        ] {
            assert!(
                send("GET", &bad, "").starts_with("HTTP/1.1 404 Not Found\r\n"),
                "{bad}"
            );
        }
        let shown = json!({"stand":"a".repeat(64)});
        let display = json!({"action":"project_display","generation":live.generation,
            "page":"stage","catalog_id":null,"models":shown,
            "renderer":{"status":"ready","error":null}})
        .to_string();
        assert!(send("POST", "event", &display).starts_with("HTTP/1.1 200 OK"));
        let state = send("GET", "state", "");
        let (_, body) = state.split_once("\r\n\r\n").expect("state body");
        let state: Value = serde_json::from_str(body).expect("viewer state");
        assert_eq!(state["last_displayed_models"], shown);
        assert_eq!(state["parts_shown"], json!([]), "no build runs");
        assert!(send("POST", "event", r#"{"action":"ready"}"#).starts_with("HTTP/1.1 200 OK\r\n"));
        let cursor = super::super::calls::lock(&live.log).id();
        let state = live.state();
        live.save_events(&state, &state, vec![("future_record", json!({"new":true}))])
            .expect("unknown record");
        drop(state);
        live.stopped.store(true, Ordering::SeqCst);
        let events = send("GET", &format!("events?after={cursor}"), "");
        assert!(events.starts_with("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n"));
        assert!(events.contains("\"type\":\"future_record\""));
        // Pages read records of the page format, whatever the log's format is.
        let record = events
            .lines()
            .find_map(|line| {
                line.strip_prefix("data: ")
                    .filter(|data| data.contains("future_record"))
            })
            .expect("the record");
        let record: Value = serde_json::from_str(record).expect("record JSON");
        assert_eq!(record["schema"], json!(super::super::progress::PAGE_FORMAT));
        assert_eq!(record["type"], "future_record");
    }

    #[test]
    fn host_and_origin_must_name_the_local_page_or_its_public_url() {
        let local = "127.0.0.1:1234";
        let public = PublicUrl::parse("https://xyz.preview.example/").expect("public URL");
        let accepted = [
            (local, None),
            (local, Some("http://127.0.0.1:1234")),
            // A forwarder that gives its own Host keeps the browser's Origin.
            (local, Some("https://xyz.preview.example")),
            ("xyz.preview.example", Some("https://xyz.preview.example")),
            ("xyz.preview.example", None),
        ];
        for (host, origin) in accepted {
            assert!(
                page_host_and_origin(host, origin, local, Some(&public)),
                "{host} {origin:?}"
            );
        }
        let refused = [
            ("evil.example", Some("https://xyz.preview.example")),
            ("xyz.preview.example", Some("https://evil.example")),
            ("xyz.preview.example", Some("http://xyz.preview.example")),
            (local, Some("https://evil.example")),
            ("localhost:1234", None),
        ];
        for (host, origin) in refused {
            assert!(
                !page_host_and_origin(host, origin, local, Some(&public)),
                "{host} {origin:?}"
            );
        }
        assert!(!page_host_and_origin(
            "xyz.preview.example",
            Some("https://xyz.preview.example"),
            local,
            None
        ));
    }

    #[test]
    fn a_public_url_admits_its_browser_but_no_other_and_never_to_agent_routes() {
        let dir = tempfile::tempdir().expect("project");
        let live = Live::new(crate::project::Project::new(dir.path()));
        live.serve_commands();
        live.set_public_url(PublicUrl::parse("https://xyz.preview.example/").expect("URL"))
            .expect("public URL");
        let send = |method: &str, path: &str, host: &str, origin: &str, body: &str| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).expect("listener");
            let mut client =
                TcpStream::connect(listener.local_addr().expect("address")).expect("client");
            let (server, _) = listener.accept().expect("server");
            let live = live.clone();
            let worker = std::thread::spawn(move || {
                let limits = Limits::default();
                let line =
                    Permit::take(&limits.request_lines, MAX_REQUEST_LINES).expect("request slot");
                serve(
                    Stream::Tcp(server),
                    RequestSlots::new(line, Instant::now() + HEADER_TIMEOUT),
                    &live,
                    &None,
                    "127.0.0.1:1234",
                    "test-token",
                    &limits,
                )
            });
            write!(
                client,
                "{method} /{path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .expect("request");
            let mut reply = String::new();
            client.read_to_string(&mut reply).expect("response");
            worker.join().expect("worker").expect("serve");
            reply
        };
        let public = "https://xyz.preview.example";
        for host in ["xyz.preview.example", "127.0.0.1:1234"] {
            assert!(send("GET", "state", host, public, "").starts_with("HTTP/1.1 200 OK"));
            assert!(
                send("POST", "event", host, public, r#"{"action":"ready"}"#)
                    .starts_with("HTTP/1.1 200 OK")
            );
        }
        // The server refuses a foreign Host or Origin before it reads a body, so those requests
        // send none: an unread body would reset the connection before the client reads the reply.
        // Agent requests are read whole, then refused for their Origin.
        let status = r#"{"request":"status","session":null}"#;
        for (method, path, host, origin, body) in [
            (
                "GET",
                "state",
                "xyz.preview.example",
                "https://evil.example",
                "",
            ),
            ("GET", "state", "evil.example", public, ""),
            (
                "POST",
                "event",
                "xyz.preview.example",
                "http://xyz.preview.example",
                "",
            ),
            ("POST", "agent", "xyz.preview.example", public, status),
            ("POST", "agent", "127.0.0.1:1234", public, status),
        ] {
            let reply = send(method, path, host, origin, body);
            assert!(
                reply.starts_with("HTTP/1.1 400 Bad Request") && reply.contains("foreign origin"),
                "{method} {path} {host} {origin}: {reply}"
            );
        }
    }

    #[test]
    fn large_file_request_returns_a_file_not_a_buffer() {
        let dir = tempfile::tempdir().expect("project");
        let out = dir.path().join(".golf/live/files");
        fs::create_dir_all(&out).expect("files");
        let sha = super::super::site_push::sha256_hex(b"sparse file");
        fs::File::create(out.join(&sha))
            .expect("file")
            .set_len(64 * 1024 * 1024)
            .expect("sparse file");
        let live = Live::new(crate::project::Project::new(dir.path()));
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("listener");
        let mut client =
            TcpStream::connect(listener.local_addr().expect("address")).expect("client");
        let (server, _) = listener.accept().expect("server");
        write!(
            client,
            "GET /test-token/files/{sha} HTTP/1.1\r\nHost: 127.0.0.1:1234\r\n\r\n"
        )
        .expect("request");
        let limits = Limits::default();
        let line = Permit::take(&limits.request_lines, MAX_REQUEST_LINES).expect("slot");
        let mut slots = RequestSlots::new(line, Instant::now() + HEADER_TIMEOUT);
        let answer = request(
            &mut Stream::Tcp(server),
            &mut slots,
            &live,
            &None,
            "127.0.0.1:1234",
            "test-token",
            &limits,
        )
        .expect("file route");
        match answer {
            Answer::File(file, cache_control) => {
                assert_eq!(cache_control, CACHE_IMMUTABLE);
                assert_eq!(file.metadata().expect("file size").len(), 64 * 1024 * 1024);
            }
            _ => panic!("large file route must stream"),
        }
    }

    #[test]
    fn served_does_not_create_a_lock_or_output_folder() {
        let root = std::env::temp_dir().join(format!("golf-lock-{}", random_hex(8)));
        let out = root.join(".golf/live");
        assert!(!served(&out));
        assert!(!out.exists());
        fs::create_dir_all(&out).expect("create output folder");
        assert!(!served(&out));
        assert!(!out.join(LOCK_FILE).exists());
        let lock = lock_file(&out).expect("create startup lock");
        assert!(!served(&out));
        lock.try_lock().expect("hold page lock");
        assert!(served(&out));
        // Other tests start child processes, which hold a copy of the file for a moment, so closing
        // it does not release the lock at once; unlocking does.
        lock.unlock().expect("release page lock");
        assert!(!served(&out));
        fs::remove_dir_all(root).expect("remove test folder");
    }

    #[test]
    fn startup_lock_without_status_times_out_busy() {
        let root = std::env::temp_dir().join(format!("golf-lock-{}", random_hex(8)));
        let holder = lock_file(&root).expect("create startup lock");
        holder.try_lock().expect("hold startup lock");
        assert_eq!(
            lock_for_start_with(&root, Duration::ZERO)
                .expect_err("held lock without status must not wait forever")
                .kind(),
            io::ErrorKind::ResourceBusy
        );
        drop(holder);
        fs::remove_dir_all(root).expect("remove test folder");
    }

    #[test]
    fn startup_waits_for_a_served_check_over_a_killed_servers_status() {
        let root = std::env::temp_dir().join(format!("golf-lock-{}", random_hex(8)));
        let out = root.join(".golf/live");
        fs::create_dir_all(&out).expect("create output folder");
        let status = Status {
            format: 1,
            runtime_id: crate::live::client::runtime_id(),
            generation: "a".repeat(32),
            routes: Routes {
                tcp: Some(1234),
                unix: None,
                unix_error: None,
                queue: None,
            },
            url: None,
            public_url: None,
            page_access: "unavailable".into(),
            page_error: None,
            worker: false,
        };
        write_private(
            &out,
            STATUS_FILE,
            &serde_json::to_vec(&status).expect("serialize status"),
        )
        .expect("write a killed server's status");
        assert!(Status::read(&out).is_some());
        let check = lock_file(&out).expect("open startup lock");
        check
            .try_lock_shared()
            .expect("hold the lock as served does");
        assert!(!served(&out));
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            check.unlock().expect("release the served check's lock");
        });
        lock_for_start_with(&out, Duration::from_secs(10))
            .expect("a served check is not a page server");
        release.join().expect("release thread");
        fs::remove_dir_all(root).expect("remove test folder");
    }

    #[test]
    fn startup_retries_a_short_probe_but_stops_after_four_waits() {
        let root = std::env::temp_dir().join(format!("golf-lock-{}", random_hex(8)));
        let out = root.join(".golf/live");
        let holder = lock_file(&out).expect("create startup lock");
        holder.try_lock().expect("hold probe lock");
        let contender = lock_file(&out).expect("open startup lock");
        let mut holder = Some(holder);
        let mut waits = Vec::new();
        acquire_lock(&contender, |duration| {
            waits.push(duration);
            if let Some(holder) = holder.take() {
                holder.unlock().expect("release probe lock");
            }
        })
        .expect("probe releases its lock during the first wait");
        assert_eq!(waits, [Duration::from_millis(40)]);
        contender.unlock().expect("release contender lock");

        let holder = lock_file(&out).expect("open startup lock");
        holder.try_lock().expect("hold another page lock");
        let mut waits = Vec::new();
        assert_eq!(
            acquire_lock(&contender, |duration| waits.push(duration))
                .expect_err("page keeps its lock")
                .kind(),
            io::ErrorKind::ResourceBusy
        );
        assert_eq!(waits, [Duration::from_millis(40); 4]);
        drop(holder);
        drop(contender);
        fs::remove_dir_all(root).expect("remove test folder");
    }

    #[cfg(unix)]
    #[test]
    fn agent_status_survives_incomplete_browser_headers_on_both_sockets() {
        use std::os::unix::net::UnixStream;

        for unix in [false, true] {
            let pair = || -> (Stream, Stream) {
                if unix {
                    let (a, b) = UnixStream::pair().expect("Unix socket pair");
                    (Stream::Unix(a), Stream::Unix(b))
                } else {
                    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback");
                    let a = TcpStream::connect(listener.local_addr().expect("listener address"))
                        .expect("connect loopback");
                    let (b, _) = listener.accept().expect("accept loopback");
                    (Stream::Tcp(a), Stream::Tcp(b))
                }
            };
            let mut live = Live::new(crate::project::Project::new(Path::new(
                "unused-capacity-test",
            )));
            Arc::get_mut(&mut live)
                .expect("unique live process")
                .agent_token = "agent-token".into();
            live.serve_commands();
            let limits = Arc::new(Limits::default());
            let mut clients = Vec::new();
            let mut workers = Vec::new();
            let authority = "127.0.0.1:1234";
            let token = "test-token";
            for _ in 0..MAX_BROWSER_HEADERS {
                let (mut client, server) = pair();
                client
                    .write_all(
                        b"GET /test-token/state HTTP/1.1\r\nHost: 127.0.0.1:1234\r\nX-Slow: ",
                    )
                    .expect("send incomplete browser headers");
                let live = live.clone();
                let limits = limits.clone();
                let line = Permit::take(&limits.request_lines, MAX_REQUEST_LINES)
                    .expect("request line capacity");
                workers.push(std::thread::spawn(move || {
                    let _thread =
                        Permit::take(&limits.threads, MAX_THREADS).expect("thread capacity");
                    serve(
                        server,
                        RequestSlots::new(line, Instant::now() + Duration::from_secs(1)),
                        &live,
                        &None,
                        authority,
                        token,
                        &limits,
                    )
                }));
                clients.push(client);
            }
            let wait_until = Instant::now() + Duration::from_secs(1);
            while limits.browser_headers.load(Ordering::Acquire) != MAX_BROWSER_HEADERS
                && Instant::now() < wait_until
            {
                std::thread::yield_now();
            }
            assert_eq!(
                limits.browser_headers.load(Ordering::Acquire),
                MAX_BROWSER_HEADERS
            );
            let (mut client, server) = pair();
            client
                .set_read_timeout(Some(Duration::from_secs(1)))
                .expect("set response timeout");
            let live_agent = live.clone();
            let limits_agent = limits.clone();
            let line = Permit::take(&limits.request_lines, MAX_REQUEST_LINES)
                .expect("agent can read a request line");
            let agent = std::thread::spawn(move || {
                let _thread = Permit::take(&limits_agent.threads, MAX_THREADS)
                    .expect("reserved agent thread");
                serve(
                    server,
                    RequestSlots::new(line, Instant::now() + Duration::from_secs(1)),
                    &live_agent,
                    &None,
                    authority,
                    token,
                    &limits_agent,
                )
            });
            let body = br#"{"request":"status","session":null,"token":"agent-token"}"#;
            write!(client, "POST /test-token/agent HTTP/1.1\r\nHost: {authority}\r\nContent-Length: {}\r\n\r\n", body.len())
                .expect("send agent headers");
            client.write_all(body).expect("send status request");
            let mut reply = String::new();
            client.read_to_string(&mut reply).expect("read agent reply");
            assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
            agent
                .join()
                .expect("agent thread completed")
                .expect("serve agent");
            for mut client in clients {
                client
                    .write_all(b"\r\n\r\n")
                    .expect("finish browser headers");
                let mut reply = String::new();
                client
                    .read_to_string(&mut reply)
                    .expect("read browser reply");
                assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
            }
            for worker in workers {
                worker
                    .join()
                    .expect("browser thread completed")
                    .expect("serve browser");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn agent_and_forced_stop_need_the_agent_token_only_on_tcp() {
        use std::os::unix::net::UnixStream;

        for unix in [false, true] {
            let live = Live::new(crate::project::Project::new(Path::new("unused-auth-test")));
            live.serve_commands();
            let authority = "127.0.0.1:1234";
            let page_token = "page-token";
            let send = |body: Value| {
                let (mut client, server) = if unix {
                    let (client, server) = UnixStream::pair().expect("Unix socket pair");
                    (Stream::Unix(client), Stream::Unix(server))
                } else {
                    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback");
                    let client =
                        TcpStream::connect(listener.local_addr().expect("listener address"))
                            .expect("connect loopback");
                    let (server, _) = listener.accept().expect("accept loopback");
                    (Stream::Tcp(client), Stream::Tcp(server))
                };
                let live = live.clone();
                let worker = std::thread::spawn(move || {
                    let limits = Limits::default();
                    let line = Permit::take(&limits.request_lines, MAX_REQUEST_LINES)
                        .expect("request capacity");
                    serve(
                        server,
                        RequestSlots::new(line, Instant::now() + HEADER_TIMEOUT),
                        &live,
                        &None,
                        authority,
                        page_token,
                        &limits,
                    )
                });
                let text = body.to_string();
                write!(
                    client,
                    "POST /agent HTTP/1.1\r\nHost: {authority}\r\nContent-Length: {}\r\n\r\n{text}",
                    text.len()
                )
                .expect("write agent request");
                let mut reply = String::new();
                client.read_to_string(&mut reply).expect("read agent reply");
                worker
                    .join()
                    .expect("server thread completed")
                    .expect("serve agent");
                reply
            };
            if unix {
                assert!(
                    send(json!({"request":"attach", "agent":null})).starts_with("HTTP/1.1 200 OK")
                );
                assert!(
                    send(json!({"request":"stop", "session":null, "force":true}))
                        .starts_with("HTTP/1.1 200 OK")
                );
                assert!(live.stopped.load(Ordering::SeqCst));
                continue;
            }
            for body in [
                json!({"request":"status", "session":null}),
                json!({"request":"attach", "agent":null}),
                json!({"request":"reply", "session":null, "id":"ev-1", "text":"answer"}),
                json!({"request":"stop", "session":null, "force":true}),
                json!({"request":"stop", "session":null, "force":true, "token":page_token}),
            ] {
                let missing = body.get("token").is_none();
                let reply = send(body);
                assert!(reply.starts_with("HTTP/1.1 400 Bad Request"), "{reply}");
                if missing {
                    assert!(reply.contains("different golf"), "{reply}");
                    assert!(reply.contains("golf setup"), "{reply}");
                } else {
                    assert!(reply.contains("earlier live process"), "{reply}");
                }
                assert!(!live.stopped.load(Ordering::SeqCst));
            }
            let reply = send(json!({"request":"attach", "agent":null, "token":live.agent_token}));
            assert!(reply.starts_with("HTTP/1.1 200 OK"), "{reply}");
            let reply = send(
                json!({"request":"stop", "session":null, "force":true, "token":live.agent_token}),
            );
            assert!(reply.starts_with("HTTP/1.1 200 OK"), "{reply}");
            assert!(live.stopped.load(Ordering::SeqCst));
        }
    }

    #[test]
    fn a_read_timeout_is_not_a_capacity_refusal() {
        let timeout = io::Error::new(io::ErrorKind::WouldBlock, "socket read timed out");
        let busy = io::Error::new(io::ErrorKind::ResourceBusy, "agent capacity reached");
        assert_eq!(
            serde_json::from_slice::<Value>(&error_body(&timeout)).expect("timeout JSON")["kind"],
            Value::Null
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&error_body(&busy)).expect("busy JSON")["kind"],
            BUSY
        );
    }

    #[test]
    fn expired_header_deadline_refuses_a_request_line() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback");
        let _client = TcpStream::connect(listener.local_addr().expect("listener address"))
            .expect("connect loopback");
        let (server, _) = listener.accept().expect("accept loopback");
        let mut server = Stream::Tcp(server);
        let mut reader = DeadlineReader {
            stream: &mut server,
            deadline: Some(Instant::now() - Duration::from_millis(1)),
        };
        assert_eq!(
            reader
                .read(&mut [0; 1])
                .expect_err("expired deadline")
                .kind(),
            io::ErrorKind::TimedOut
        );
    }

    #[test]
    fn idle_stream_sends_a_keepalive_without_an_id() {
        use crate::project::Project;
        let live = Live::new(Project::new(Path::new("unused-sse-test-project")));
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback listener");
        let mut client = TcpStream::connect(listener.local_addr().expect("listener address"))
            .expect("connect to test listener");
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("set read deadline");
        let (server, _) = listener.accept().expect("accept client");
        let mut server = Stream::Tcp(server);
        let serving = live.clone();
        let worker = std::thread::spawn(move || {
            stream_events(&mut server, &serving, Some(0), Duration::from_millis(10))
        });
        let mut response = String::new();
        let mut line = String::new();
        let mut reader = BufReader::new(&mut client);
        while reader.read_line(&mut line).expect("read stream") != 0 {
            response.push_str(&line);
            if line == ": keepalive\n" {
                break;
            }
            line.clear();
        }
        assert!(
            response.contains("retry: 1000\n\n: keepalive\n"),
            "{response}"
        );
        assert!(!response.contains("id: "), "{response}");
        live.stopped.store(true, Ordering::SeqCst);
        live.changed.notify_all();
        worker
            .join()
            .expect("stream thread completed")
            .expect("stream closed");
    }

    #[test]
    fn status_rejects_oversize_and_invalid_routes() {
        let out = std::env::temp_dir().join(format!("golf-status-{}", random_hex(8)));
        let valid = Status {
            format: 1,
            runtime_id: crate::live::client::runtime_id(),
            generation: "a".repeat(32),
            routes: Routes {
                tcp: Some(1234),
                unix: None,
                unix_error: None,
                queue: None,
            },
            url: None,
            public_url: None,
            page_access: "unavailable".into(),
            page_error: None,
            worker: false,
        };
        write_private(
            &out,
            STATUS_FILE,
            &serde_json::to_vec(&valid).expect("serialize status"),
        )
        .expect("publish status");
        assert_eq!(
            Status::read(&out).expect("valid status").routes.tcp,
            Some(1234)
        );
        fs::write(out.join(STATUS_FILE), vec![b'x'; 4097]).expect("write oversized status");
        assert!(Status::read(&out).is_none());
        let invalid = Status {
            routes: Routes {
                tcp: Some(0),
                unix: None,
                unix_error: None,
                queue: None,
            },
            ..valid
        };
        fs::write(
            out.join(STATUS_FILE),
            serde_json::to_vec(&invalid).expect("serialize invalid status"),
        )
        .expect("write invalid status");
        assert!(Status::read(&out).is_none());
        let queue_only = Status {
            routes: Routes {
                tcp: None,
                unix: None,
                unix_error: None,
                queue: Some(true),
            },
            ..invalid
        };
        fs::write(
            out.join(STATUS_FILE),
            serde_json::to_vec(&queue_only).expect("serialize queue-only status"),
        )
        .expect("write queue-only status");
        assert_eq!(
            Status::read(&out)
                .expect("queue is a command route")
                .routes
                .tcp,
            None
        );
        let mut newer = serde_json::to_value(&queue_only).expect("serialize status");
        newer["added_later"] = json!(true);
        newer["routes"]["added_later"] = json!(1);
        fs::write(
            out.join(STATUS_FILE),
            serde_json::to_vec(&newer).expect("serialize newer status"),
        )
        .expect("write a newer golf's status");
        assert_eq!(
            Status::read(&out)
                .expect("a newer golf's fields are ignored")
                .routes
                .queue,
            Some(true)
        );
        fs::remove_dir_all(out).expect("remove test output");
    }

    #[test]
    fn status_publication_is_atomic_for_concurrent_readers() {
        let out = std::env::temp_dir().join(format!("golf-status-{}", random_hex(8)));
        let first = Status {
            format: 1,
            runtime_id: crate::live::client::runtime_id(),
            generation: "a".repeat(32),
            routes: Routes {
                tcp: Some(1234),
                unix: None,
                unix_error: None,
                queue: None,
            },
            url: None,
            public_url: None,
            page_access: "unavailable".into(),
            page_error: None,
            worker: false,
        };
        let second = Status {
            generation: "b".repeat(32),
            routes: Routes {
                tcp: Some(4321),
                unix: None,
                unix_error: None,
                queue: None,
            },
            ..first.clone()
        };
        write_private(
            &out,
            STATUS_FILE,
            &serde_json::to_vec(&first).expect("serialize first"),
        )
        .expect("publish first");
        let reader_out = out.clone();
        let reader = std::thread::spawn(move || {
            for _ in 0..100 {
                let status = Status::read(&reader_out).expect("reader sees a whole status");
                assert!(
                    (status.generation == "a".repeat(32) && status.routes.tcp == Some(1234))
                        || (status.generation == "b".repeat(32) && status.routes.tcp == Some(4321))
                );
            }
        });
        for status in [&first, &second] {
            write_private(
                &out,
                STATUS_FILE,
                &serde_json::to_vec(status).expect("serialize status"),
            )
            .expect("replace status");
        }
        reader.join().expect("reader finishes");
        fs::remove_dir_all(out).expect("remove test output");
    }

    #[cfg(unix)]
    #[test]
    fn long_project_uses_a_private_short_folder() {
        let base = std::env::temp_dir().join(format!("golf-socket-{}", random_hex(8)));
        fs::create_dir(&base).expect("create runtime folder");
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700))
            .expect("protect runtime folder");
        let root = base.join("a".repeat(90));
        fs::create_dir(&root).expect("create long project");
        fs::create_dir_all(root.join(".golf/live")).expect("create project output");
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        root.canonicalize()
            .expect("canonical project")
            .hash(&mut hash);
        let path = short_socket(&base, hash.finish(), 108).expect("short runtime socket");
        assert_eq!(
            path,
            base.join("golf-live")
                .join(format!("{:016x}", hash.finish()))
                .join("live.sock")
        );
        assert_eq!(
            fs::metadata(path.parent().expect("socket folder"))
                .expect("folder mode")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            socket_path_in(&root, &root.join(".golf/live"), [base.clone()]),
            Some(path)
        );
        assert_eq!(
            socket_path_in(&root, &root.join(".golf/live"), [base.join("missing")]),
            None
        );
        fs::remove_dir_all(base).expect("remove test folders");
    }

    #[cfg(unix)]
    #[test]
    fn long_project_without_a_private_socket_folder_uses_tcp() {
        let base = std::env::temp_dir().join(format!("golf-no-socket-{}", random_hex(8)));
        let root = base.join("a".repeat(90));
        fs::create_dir_all(&root).expect("create long project");
        let live = Live::new(crate::project::Project::new(&root));
        live.serve_commands();
        let invalid_home = base.join("not-a-folder");
        fs::write(&invalid_home, b"file").expect("make unusable home cache");
        let limits = Limits::default();
        start_with_socket_path(
            live.clone(),
            None,
            None,
            |project, out| {
                socket_path_in(
                    project,
                    out,
                    [base.join("missing-runtime"), invalid_home.clone()],
                )
            },
            limits,
        )
        .expect("start without a Unix socket");
        let status = Status::read(&live.project.out()).expect("published routes");
        assert_eq!(status.routes.unix, None);
        assert_eq!(status.routes.queue, Some(true));
        assert_eq!(
            status.routes.unix_error.as_deref(),
            Some("Unix socket path is too long and no private per-user folder is available")
        );
        let page = super::super::client::Page::find(&root).expect("CLI connects over TCP");
        assert_eq!(page.route(), "tcp");
        assert_eq!(
            page.failures(),
            [format!(
                "unix: {}",
                status.routes.unix_error.expect("reason")
            )]
        );
        assert_eq!(
            page.request(&json!({"request":"status","session":null}), REQUEST_TIMEOUT)
                .expect("CLI status over TCP")["generation"],
            live.generation
        );
        live.stopped.store(true, Ordering::SeqCst);
        fs::remove_dir_all(base).expect("remove test project");
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_unix_tcp_and_queue_requests_run_once_with_browser_capacity_full() {
        use std::os::unix::net::UnixStream;
        use std::sync::Barrier;

        let root = std::env::temp_dir().join(format!("golf-three-routes-{}", random_hex(8)));
        fs::create_dir(&root).expect("create test project");
        let live = Live::new(crate::project::Project::new(&root));
        live.serve_commands();
        live.state().enabled = true;
        let limits = Limits::default();
        start_with_socket_path(live.clone(), None, None, socket_path, limits.clone())
            .expect("start three routes");
        let out = live.project.out();
        let status = Status::read(&out).expect("published routes");
        let endpoint = Endpoint::read(&out).expect("published page token");
        let port = status.routes.tcp.expect("TCP route");
        let path = status.routes.unix.expect("Unix route");
        assert_eq!(status.routes.queue, Some(true));
        let browsers: Vec<_> = (0..MAX_BROWSER_HEADERS)
            .map(|_| {
                Permit::take(&limits.browser_headers, MAX_BROWSER_HEADERS)
                    .expect("browser capacity")
            })
            .collect();
        let barrier = Arc::new(Barrier::new(7));
        let clients: Vec<_> = (0..6)
            .map(|n| {
                let (barrier, path, folder, generation, token, agent_token) = (
                    barrier.clone(), path.clone(), out.join("live-queue"),
                    live.generation.clone(), endpoint.token.clone(), live.agent_token.clone(),
                );
                std::thread::spawn(move || {
                    let route = n % 3;
                    let id = format!("{:032x}", route + 1);
                    let mut body = json!({"request":"begin", "tool":"export",
                        "arguments":{"label":format!("route-{route}")},
                        "request_id":id});
                    if route == 1 {
                        body["token"] = json!(agent_token);
                    }
                    barrier.wait();
                    if route == 2 {
                        return super::super::queue::request(
                            &folder, &generation, &token, &body, Duration::from_secs(30),
                        ).expect("queue answers");
                    }
                    let mut stream = if route == 0 {
                        Stream::Unix(UnixStream::connect(&path).expect("Unix connects"))
                    } else {
                        Stream::Tcp(TcpStream::connect(("127.0.0.1", port)).expect("TCP connects"))
                    };
                    stream.set_read_timeout(Some(Duration::from_secs(30)))
                        .expect("set reply deadline");
                    let text = body.to_string();
                    write!(stream, "POST /{token}/agent HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n{text}", text.len())
                        .expect("send agent request");
                    let mut reply = String::new();
                    stream.read_to_string(&mut reply).expect("read agent response");
                    assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
                    serde_json::from_str(reply.split_once("\r\n\r\n").expect("HTTP body").1)
                        .expect("parse agent reply")
                })
            })
            .collect();
        barrier.wait();
        let replies: Vec<Value> = clients
            .into_iter()
            .map(|c| c.join().expect("client ends"))
            .collect();
        for route in 0..3 {
            assert_eq!(replies[route], replies[route + 3]);
        }
        let snapshot = live.snapshot();
        let mut labels: Vec<_> = snapshot["activities"]
            .as_array()
            .expect("activities")
            .iter()
            .map(|item| {
                item["arguments"]["label"]
                    .as_str()
                    .expect("label")
                    .to_owned()
            })
            .collect();
        labels.sort();
        assert_eq!(labels, ["route-0", "route-1", "route-2"]);
        drop(browsers);
        live.stopped.store(true, Ordering::SeqCst);
        fs::remove_dir_all(root).expect("remove test project");
    }

    #[cfg(unix)]
    #[test]
    fn unix_listener_at_capacity_returns_503() {
        use std::os::unix::net::UnixStream;

        let dir = std::env::temp_dir().join(format!("golf-capacity-{}", random_hex(8)));
        fs::create_dir(&dir).expect("create socket folder");
        let listener = bind_socket(&dir.join("live.sock")).expect("bind Unix listener");
        let limits = Limits::default();
        for (counter, max, message) in [
            (
                &limits.request_lines,
                MAX_REQUEST_LINES,
                "request line capacity reached",
            ),
            (
                &limits.threads,
                MAX_THREADS,
                "request thread capacity reached",
            ),
        ] {
            counter.store(max, Ordering::SeqCst);
            let mut client =
                UnixStream::connect(dir.join("live.sock")).expect("connect Unix client");
            client
                .set_read_timeout(Some(REQUEST_TIMEOUT))
                .expect("set reply deadline");
            let (mut server, _) = listener.accept().expect("accept Unix client");
            let reason = match take_request_permits(&limits) {
                Ok(_) => panic!("full listener accepted a request"),
                Err(reason) => reason,
            };
            write_unavailable(&mut server, &reason).expect("send capacity reply");
            drop(server);
            let mut reply = String::new();
            client
                .read_to_string(&mut reply)
                .expect("read capacity reply");
            let (head, body) = reply.split_once("\r\n\r\n").expect("HTTP reply body");
            assert!(
                head.starts_with("HTTP/1.1 503 Service Unavailable\r\n"),
                "{head}"
            );
            assert!(
                head.contains("Content-Type: application/json\r\n"),
                "{head}"
            );
            assert!(
                head.contains(&format!("Content-Length: {}\r\n", body.len())),
                "{head}"
            );
            assert_eq!(
                serde_json::from_str::<Value>(body).expect("JSON refusal"),
                json!({"error": message, "kind": "busy"})
            );
            counter.store(0, Ordering::SeqCst);
        }
        fs::remove_dir_all(dir).expect("remove socket folder");
    }

    #[cfg(unix)]
    #[test]
    fn stale_socket_is_replaced_and_is_private() {
        let base = std::env::temp_dir().join(format!("golf-stale-{}", random_hex(8)));
        fs::create_dir(&base).expect("create test folder");
        let path = base.join("live.sock");
        drop(bind_socket(&path).expect("bind old socket"));
        assert!(path.exists());
        let listener = bind_socket(&path).expect("replace dead socket");
        assert_eq!(
            fs::metadata(&path)
                .expect("socket mode")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let client =
            std::os::unix::net::UnixStream::connect(&path).expect("connect to replacement");
        let _ = listener.accept().expect("replacement accepts");
        drop(client);
        fs::remove_dir_all(base).expect("remove test folder");
    }

    #[test]
    fn concurrent_private_writers_do_not_share_a_temporary_file() {
        let out = std::env::temp_dir().join(format!("golf-writers-{}", random_hex(8)));
        let handles: Vec<_> = (0..8)
            .map(|n| {
                let out = out.clone();
                std::thread::spawn(move || write_private(&out, "status", n.to_string().as_bytes()))
            })
            .collect();
        for handle in handles {
            handle
                .join()
                .expect("writer thread")
                .expect("independent temporary file");
        }
        assert!(
            fs::read_to_string(out.join("status"))
                .expect("published file")
                .parse::<usize>()
                .is_ok()
        );
        assert_eq!(fs::read_dir(&out).expect("output folder").count(), 1);
        fs::remove_dir_all(out).expect("remove output folder");
    }

    #[cfg(unix)]
    #[test]
    fn a_private_file_is_private_though_a_wider_temporary_file_was_left() {
        use std::os::unix::fs::PermissionsExt;
        let out = std::env::temp_dir().join(format!("golf-private-{}", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        fs::create_dir_all(&out).expect("make the folder");
        let left = out.join(".token.tmp");
        fs::write(&left, "old").expect("leave a temporary file");
        fs::set_permissions(&left, fs::Permissions::from_mode(0o644)).expect("widen it");
        write_private(&out, "token", b"new").expect("write the file");
        let written = out.join("token");
        assert_eq!(fs::read(&written).expect("read it"), b"new");
        let mode = fs::metadata(&written)
            .expect("its metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = fs::remove_dir_all(&out);
    }
}
