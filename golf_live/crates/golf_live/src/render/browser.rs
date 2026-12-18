/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Runs Cinema JS in a headless Chromium-family browser, with WebGL on the GPU where the browser can
//! use one and on the CPU (SwiftShader) where it cannot. A one-off browser draws one render from a
//! page golf serves on 127.0.0.1 for it; `golf live open` keeps one browser on its own page.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Write;
use std::net::TcpListener;
use std::net::TcpStream;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::ChildStderr;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

use base64::Engine;
use serde_json::Value;

/// A browser to use in place of the ones golf looks for, or `none` for no browser.
pub(crate) const BROWSER_VARIABLE: &str = "GOLF_RENDER_BROWSER";
/// How long the browser has to start, load the model and draw every view.
const LIMIT: Duration = Duration::from_secs(90);
/// How often golf checks that the browser still runs while it waits.
const CHECK: Duration = Duration::from_millis(250);
/// The most bytes the page may post: its PNGs as data URLs. The live page's server has the
/// same limit for its captures.
const MAX_BODY: usize = 32 << 20;
const MAX_HEAD: usize = 64 << 10;
/// The most bytes of the browser's standard error that an error quotes, from its end.
const MAX_SAID: usize = 2000;
/// A profile folder older than this belongs to a golf that ended before it removed it.
const STALE: Duration = Duration::from_secs(600);
const PAGE: &str = include_str!("page.html");

#[derive(Debug, thiserror::Error)]
pub(crate) enum BrowserError {
    #[error(
        "no Chrome, Chromium or Edge was found on PATH or in its usual install folder; set \
         {BROWSER_VARIABLE} to one"
    )]
    NotFound,
    #[error("{BROWSER_VARIABLE} is none")]
    Disabled,
    #[error("{BROWSER_VARIABLE} names {0}, which is not a file")]
    Missing(PathBuf),
    #[error("Cinema JS's files: {0}")]
    Assets(io::Error),
    #[error("starting {browser}: {error}")]
    Start { browser: PathBuf, error: io::Error },
    #[error("{browser} exited ({status}) before it drew the render{}", said(.output))]
    Exited {
        browser: PathBuf,
        status: std::process::ExitStatus,
        /// The end of what the browser wrote to its standard error.
        output: String,
    },
    #[error("{browser} drew nothing within {} seconds{}", LIMIT.as_secs(), said(.output))]
    Timeout {
        browser: PathBuf,
        /// The end of what the browser wrote to its standard error.
        output: String,
    },
    #[error("the page in {browser} could not draw the render: {message}")]
    Page { browser: PathBuf, message: String },
    #[error("the page sent {sent} images where the render has {expected}")]
    Count { sent: usize, expected: usize },
    #[error("the page sent an image that is not a PNG")]
    NotPng,
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn said(output: &str) -> String {
    match output.is_empty() {
        true => String::new(),
        false => format!("; it said: {output}"),
    }
}

/// The browser to draw with: [`BROWSER_VARIABLE`]'s, else the first Chrome, Edge or Chromium, in
/// that order, on `path` (the `PATH` variable), else one in its usual install folder. A Snap
/// package's browser is not used: it cannot read the profile folder golf gives it.
pub(crate) fn find(
    chosen: Option<OsString>,
    path: Option<OsString>,
    installed: &[PathBuf],
) -> Result<PathBuf, BrowserError> {
    if let Some(chosen) = chosen.filter(|chosen| !chosen.is_empty()) {
        if chosen == "none" {
            return Err(BrowserError::Disabled);
        }
        let chosen = PathBuf::from(chosen);
        return match chosen.is_file() {
            true => Ok(chosen),
            false => Err(BrowserError::Missing(chosen)),
        };
    }
    let names = [
        "google-chrome",
        "google-chrome-stable",
        "chrome",
        "microsoft-edge",
        "microsoft-edge-stable",
        "msedge",
        "chromium",
        "chromium-browser",
    ];
    let folders = path
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    names
        .iter()
        .flat_map(|name| {
            folders
                .iter()
                .map(move |folder| folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
        })
        .chain(installed.iter().cloned())
        .find(|file| file.is_file() && !from_snap(file, Path::new(SNAP)))
        .ok_or(BrowserError::NotFound)
}

/// The command that runs Snap packages, which Ubuntu links their commands to.
const SNAP: &str = "/usr/bin/snap";

/// Whether `file` runs a Snap package's browser: it is in `/snap`, resolves to `/snap` or to
/// `snap`, the command that runs Snap packages, or is a short script that names a path in `/snap/`.
fn from_snap(file: &Path, snap: &Path) -> bool {
    /// The largest script read. Ubuntu's `chromium-browser`, which runs the Snap, is far smaller.
    const MAX_SCRIPT: u64 = 64 << 10;
    let resolved = std::fs::canonicalize(file);
    let script = || {
        std::fs::metadata(file).is_ok_and(|data| data.len() <= MAX_SCRIPT)
            && std::fs::read(file).is_ok_and(|text| {
                text.starts_with(b"#!") && text.windows(b"/snap/".len()).any(|w| w == b"/snap/")
            })
    };
    file.starts_with("/snap")
        || resolved.as_ref().is_ok_and(|resolved| {
            resolved.starts_with("/snap")
                || std::fs::canonicalize(snap).is_ok_and(|s| s == *resolved)
        })
        || script()
}

/// Chrome's, Chromium's and Edge's usual install paths on this system.
pub(crate) fn installed() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ]
        .map(PathBuf::from)
        .to_vec()
    } else if cfg!(windows) {
        ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .flat_map(|folder| {
                [
                    folder.join(r"Google\Chrome\Application\chrome.exe"),
                    folder.join(r"Microsoft\Edge\Application\msedge.exe"),
                    folder.join(r"Chromium\Application\chrome.exe"),
                ]
            })
            .collect()
    } else {
        ["/opt/google/chrome/chrome", "/opt/microsoft/msedge/msedge"]
            .map(PathBuf::from)
            .to_vec()
    }
}

/// The browser's flags, but for its profile, its page and, on Unix, its DevTools pipe. Chrome's
/// sandbox does not start for the root user, as in many containers, so `root` turns it off.
fn flags(root: bool) -> Vec<&'static str> {
    let mut flags = vec![
        "--headless=new",
        // WebGL uses the GPU where Chrome can, and SwiftShader on the CPU where it cannot.
        "--enable-unsafe-swiftshader",
        "--ignore-gpu-blocklist",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-sync",
        "--disable-background-networking",
        "--disable-dev-shm-usage",
        "--mute-audio",
    ];
    if root {
        flags.push("--no-sandbox");
    }
    if cfg!(target_os = "macos") {
        // The profile is thrown away, and a Keychain prompt would stop a browser nobody sees.
        flags.push("--use-mock-keychain");
    }
    flags
}

#[cfg(unix)]
fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

#[cfg(not(unix))]
fn is_root() -> bool {
    false
}

/// A browser process and, on Unix, its process group, killed when this is dropped.
struct Running {
    child: Child,
    /// On Unix, golf's ends of the browser's DevTools pipe. The browser exits when golf's end
    /// closes, which the system does however golf ends.
    #[cfg(unix)]
    _pipe: (io::PipeWriter, io::PipeReader),
    /// The end of what the browser wrote to its standard error.
    output: Arc<Mutex<VecDeque<u8>>>,
    /// Ends when the browser's standard error closes.
    output_closed: mpsc::Receiver<()>,
}

impl Running {
    /// Starts `browser` on the page at `url`. On Unix the page is opened through the DevTools
    /// pipe, so its token is not in the command line other users can read.
    fn start(browser: &Path, profile: &Path, url: &str) -> io::Result<Self> {
        let profile = format!("--user-data-dir={}", profile.display());
        #[cfg(unix)]
        let (mut child, pipe) = {
            let (from_golf, to_browser) = io::pipe()?;
            let (from_browser, to_golf) = io::pipe()?;
            // The browser reads DevTools messages on descriptor 3 and writes them on 4.
            let mut command = Command::new("/bin/sh");
            command
                .args(["-c", r#"exec "$0" "$@" 3<&0 4>&1 </dev/null >/dev/null"#])
                .arg(browser)
                .args(flags(is_root()))
                .args(["--remote-debugging-pipe", &profile])
                .stdin(from_golf)
                .stdout(to_golf)
                .stderr(Stdio::piped());
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
            let child = command.spawn()?;
            drop(command);
            let open = serde_json::json!({"id": 1, "method": "Target.createTarget",
                "params": {"url": url}});
            let mut message = open.to_string().into_bytes();
            message.push(0);
            // A browser that has exited already is reported by `wait`.
            let _ = (&to_browser).write_all(&message);
            (child, (to_browser, from_browser))
        };
        #[cfg(not(unix))]
        let mut child = Command::new(browser)
            .args(flags(is_root()))
            .args([profile.as_str(), url])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let output = Arc::new(Mutex::new(VecDeque::new()));
        let (closed, output_closed) = mpsc::channel();
        if let Some(stderr) = child.stderr.take() {
            let output = Arc::clone(&output);
            std::thread::spawn(move || {
                keep_end(stderr, &output);
                let _ = closed.send(());
            });
        }
        Ok(Self {
            child,
            #[cfg(unix)]
            _pipe: pipe,
            output,
            output_closed,
        })
    }

    /// The end of what the browser wrote to its standard error, once it closes or a second has
    /// passed.
    fn output(&self) -> String {
        let _ = self.output_closed.recv_timeout(Duration::from_secs(1));
        let output = self
            .output
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let bytes = output.iter().copied().collect::<Vec<_>>();
        String::from_utf8_lossy(&bytes).trim().to_owned()
    }
}

/// Reads `stderr` to its end, keeping its last [`MAX_SAID`] bytes in `output`.
fn keep_end(mut stderr: ChildStderr, output: &Mutex<VecDeque<u8>>) {
    let mut buffer = [0; 4096];
    while let Ok(read @ 1..) = stderr.read(&mut buffer) {
        let mut output = output.lock().unwrap_or_else(|error| error.into_inner());
        output.extend(&buffer[..read]);
        let over = output.len().saturating_sub(MAX_SAID);
        output.drain(..over);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(group) = rustix::process::Pid::from_raw(self.child.id() as i32) {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The folder for browser profiles: in the user's cache folder, else the system's temporary
/// folder.
fn profiles() -> PathBuf {
    let given = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let cache = match cfg!(windows) {
        true => given("LOCALAPPDATA").map(PathBuf::from),
        false => given("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| given("HOME").map(|home| PathBuf::from(home).join(".cache"))),
    };
    cache.map_or_else(std::env::temp_dir, |cache| {
        cache.join("golf").join("render-profiles")
    })
}

/// Removes the profiles in `folder` left by a golf that ended without removing its own: a one-off
/// browser's after [`STALE`], and a live page's browser's after [`PAGE_STALE`] once no golf holds
/// its lock, or when it has no lock.
fn remove_stale(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let now = SystemTime::now();
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let older_than = |limit| {
                entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .is_ok_and(|modified| now.duration_since(modified).unwrap_or_default() > limit)
            };
            match (
                name.starts_with(ONE_OFF_PROFILE),
                name.starts_with(PAGE_PROFILE),
            ) {
                (true, _) => older_than(STALE),
                (_, true) => {
                    older_than(PAGE_STALE)
                        && match std::fs::File::open(entry.path().join(PROFILE_LOCK)) {
                            Ok(lock) => lock.try_lock().is_ok(),
                            Err(error) => error.kind() == io::ErrorKind::NotFound,
                        }
                }
                _ => false,
            }
        })
        .for_each(|entry| {
            let _ = std::fs::remove_dir_all(entry.path());
        });
}

/// The start of a one-off browser's profile folder's name.
const ONE_OFF_PROFILE: &str = "golf-render-";
/// The start of the name of the profile folder of the browser `golf live open` keeps.
const PAGE_PROFILE: &str = "golf-page-";
/// The file in a kept browser's profile that its golf holds locked while it runs.
const PROFILE_LOCK: &str = "golf.lock";
/// How old a kept browser's profile is before another golf may remove it, so a golf that has made
/// its profile has time to lock it.
const PAGE_STALE: Duration = Duration::from_secs(60);

/// Runs `browser` on the page at `url` until `stopped` is set, which gives `Ok`, or until the
/// browser exits, which gives why. The browser exits when golf does, however golf ends.
pub(crate) fn run_page(
    browser: &Path,
    url: &str,
    stopped: &AtomicBool,
) -> Result<(), BrowserError> {
    let profiles = profiles();
    std::fs::create_dir_all(&profiles)?;
    remove_stale(&profiles);
    let profile = tempfile::Builder::new()
        .prefix(PAGE_PROFILE)
        .tempdir_in(&profiles)?;
    let lock = std::fs::File::create(profile.path().join(PROFILE_LOCK))?;
    lock.lock()?;
    let mut running =
        Running::start(browser, profile.path(), url).map_err(|error| BrowserError::Start {
            browser: browser.to_owned(),
            error,
        })?;
    let ended = loop {
        if stopped.load(Ordering::SeqCst) {
            break Ok(());
        }
        if let Some(status) = running.child.try_wait()? {
            break Err(BrowserError::Exited {
                browser: browser.to_owned(),
                status,
                output: running.output(),
            });
        }
        std::thread::sleep(CHECK);
    };
    drop(running);
    drop(lock);
    let _ = remove(profile);
    ended
}

/// Removes the browser's profile folder. The browser's other processes may still write to it
/// for a moment after they are killed, so a failed removal is tried again, up to a limit. A
/// folder left behind is removed by a later render.
fn remove(profile: tempfile::TempDir) -> io::Result<()> {
    const TRIES: u32 = 20;
    const PAUSE: Duration = Duration::from_millis(50);
    let folder = profile.keep();
    let mut tries = 0;
    loop {
        match std::fs::remove_dir_all(&folder) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) if tries == TRIES => return Err(error),
            Err(_) => {
                tries += 1;
                std::thread::sleep(PAUSE);
            }
        }
    }
}

/// What the page's server gives the browser.
struct Served {
    token: String,
    request: Vec<u8>,
    transfer: Vec<u8>,
    assets: PathBuf,
    results: mpsc::Sender<Vec<u8>>,
}

/// The images a headless browser drew, and its WebGL renderer.
#[derive(Debug)]
pub(crate) struct Drawn {
    /// One PNG per view, or one sheet.
    pub pngs: Vec<Vec<u8>>,
    /// `hardware` or `swiftshader`, where the page could tell.
    pub gpu: Option<String>,
    /// Where each image's tiles are and the cameras that drew them
    /// (`render::pick_meta::Drawn`), where the page's Cinema JS says.
    pub capture: Option<Value>,
}

/// Draws `request`, a render's `resolved_render`, of the model in `transfer` with `browser`.
pub(crate) fn render(
    browser: &Path,
    transfer: Vec<u8>,
    request: &Value,
    expected: usize,
) -> Result<Drawn, BrowserError> {
    let assets = crate::live::runtime_assets()
        .map(|assets| assets.folder)
        .and_then(|folder| {
            crate::live::http::confined(&folder, "cinema.js")?;
            Ok(folder)
        })
        .map_err(BrowserError::Assets)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let address = listener.local_addr()?;
    let (results, received) = mpsc::channel();
    let served = Arc::new(Served {
        token: crate::live::http::random_hex(16),
        request: serde_json::to_vec(request).map_err(io::Error::from)?,
        transfer,
        assets,
        results,
    });
    let url = format!("http://{address}/{}/", served.token);
    let server = Arc::clone(&served);
    // Ends when the process does; it serves no one once the browser is gone.
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            // A connection that failed is the browser's to retry.
            let Ok(stream) = stream else { continue };
            let served = Arc::clone(&server);
            std::thread::spawn(move || {
                let _ = serve(stream, &served);
            });
        }
    });
    let profiles = profiles();
    std::fs::create_dir_all(&profiles)?;
    remove_stale(&profiles);
    let profile = tempfile::Builder::new()
        .prefix(ONE_OFF_PROFILE)
        .tempdir_in(&profiles)?;
    let mut running =
        Running::start(browser, profile.path(), &url).map_err(|error| BrowserError::Start {
            browser: browser.to_owned(),
            error,
        })?;
    let deadline = Instant::now() + LIMIT;
    let waited = wait(browser, &mut running, &received, deadline);
    drop(running);
    // A profile left behind is no reason to lose the images.
    let _ = remove(profile);
    images(browser, &waited?, expected)
}

/// The page's result, once it comes.
fn wait(
    browser: &Path,
    running: &mut Running,
    received: &mpsc::Receiver<Vec<u8>>,
    deadline: Instant,
) -> Result<Vec<u8>, BrowserError> {
    loop {
        match received.recv_timeout(CHECK) {
            Ok(body) => return Ok(body),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("the page's server stopped").into());
            }
        }
        if let Some(status) = running.child.try_wait()? {
            return Err(BrowserError::Exited {
                browser: browser.to_owned(),
                status,
                output: running.output(),
            });
        }
        if Instant::now() >= deadline {
            return Err(BrowserError::Timeout {
                browser: browser.to_owned(),
                output: running.output(),
            });
        }
    }
}

/// The PNGs in the page's result, `{"images": [data URL, ...], "gpu": ..., "capture": ...}` or
/// `{"error": message}`.
fn images(browser: &Path, body: &[u8], expected: usize) -> Result<Drawn, BrowserError> {
    let result: Value = serde_json::from_slice(body).map_err(io::Error::from)?;
    if let Some(message) = result["error"].as_str() {
        return Err(BrowserError::Page {
            browser: browser.to_owned(),
            message: message.to_owned(),
        });
    }
    let sent = result["images"].as_array().map_or(&[][..], Vec::as_slice);
    if sent.len() != expected {
        return Err(BrowserError::Count {
            sent: sent.len(),
            expected,
        });
    }
    let pngs = sent
        .iter()
        .map(|image| {
            image
                .as_str()
                .and_then(|url| url.strip_prefix("data:image/png;base64,"))
                .and_then(|text| base64::engine::general_purpose::STANDARD.decode(text).ok())
                .filter(|png| png.starts_with(b"\x89PNG\r\n\x1a\n"))
                .ok_or(BrowserError::NotPng)
        })
        .collect::<Result<_, _>>()?;
    let gpu = gpu(&result["gpu"]);
    let capture = result.get("capture").filter(|c| !c.is_null()).cloned();
    Ok(Drawn { pngs, gpu, capture })
}

/// A page's `gpu`, where it is one golf knows.
pub(crate) fn gpu(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|gpu| ["hardware", "swiftshader"].contains(gpu))
        .map(str::to_owned)
}

/// Answers one request from the browser.
fn serve(stream: TcpStream, served: &Served) -> io::Result<()> {
    stream.set_read_timeout(Some(LIMIT))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let read = reader
            .by_ref()
            .take((MAX_HEAD - head.len()) as u64)
            .read_until(b'\n', &mut head)?;
        if read == 0 {
            return Ok(());
        }
    }
    let head = String::from_utf8_lossy(&head);
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (
        first.next().unwrap_or_default(),
        first.next().unwrap_or_default(),
    );
    let length = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let path = target
        .split_once('?')
        .map_or(target, |(path, _)| path)
        .strip_prefix('/')
        .and_then(|path| path.strip_prefix(served.token.as_str()))
        .and_then(|path| path.strip_prefix('/'));
    let answer = match (method, path) {
        ("POST", Some("result")) if length <= MAX_BODY => {
            let mut body = Vec::new();
            reader.by_ref().take(length as u64).read_to_end(&mut body)?;
            if body.len() < length {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let _ = served.results.send(body);
            Some(("text/plain", Vec::new()))
        }
        // The page asks while it draws, and closes itself once golf no longer answers.
        ("GET", Some("alive")) => Some(("text/plain", Vec::new())),
        ("GET", Some("")) => Some(("text/html; charset=utf-8", PAGE.as_bytes().to_vec())),
        ("GET", Some("request.json")) => Some(("application/json", served.request.clone())),
        ("GET", Some("model.golf-transfer")) => {
            Some(("application/octet-stream", served.transfer.clone()))
        }
        ("GET", Some(name)) => asset(&served.assets, name),
        _ => None,
    };
    let mut stream = stream;
    let (status, kind, body) = match answer {
        Some((kind, body)) => ("200 OK", kind, body),
        None => ("404 Not Found", "text/plain", Vec::new()),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: \
         no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)?;
    stream.flush()
}

/// A file of Cinema JS's runtime, and its media type.
fn asset(assets: &Path, name: &str) -> Option<(&'static str, Vec<u8>)> {
    let kind = match Path::new(name).extension()?.to_str()? {
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "json" => "application/json",
        _ => return None,
    };
    let file = crate::live::http::confined(assets, name).ok()?;
    Some((kind, std::fs::read(file).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_browser_profile_is_removed_only_when_old_and_unlocked() {
        let folder = tempfile::tempdir().expect("a folder");
        let old = SystemTime::now() - PAGE_STALE * 2;
        let profile = |name: &str, lock: bool, modified: SystemTime| {
            let path = folder.path().join(format!("{PAGE_PROFILE}{name}"));
            std::fs::create_dir(&path).expect("a profile");
            let file =
                lock.then(|| std::fs::File::create(path.join(PROFILE_LOCK)).expect("its lock"));
            std::fs::File::open(&path)
                .and_then(|dir| dir.set_modified(modified))
                .expect("the profile's time");
            file
        };
        profile("new-without-lock", false, SystemTime::now());
        profile("new-unlocked", true, SystemTime::now());
        profile("old-without-lock", false, old);
        profile("old-unlocked", true, old);
        let held = profile("old-locked", true, old).expect("a lock file");
        held.lock().expect("lock the profile");
        remove_stale(folder.path());
        let mut left = std::fs::read_dir(folder.path())
            .expect("the profiles")
            .map(|entry| entry.expect("a profile").file_name())
            .collect::<Vec<_>>();
        left.sort();
        assert_eq!(
            left,
            ["new-unlocked", "new-without-lock", "old-locked"]
                .map(|name| OsString::from(format!("{PAGE_PROFILE}{name}")))
        );
    }

    #[test]
    fn the_chosen_browser_comes_first_and_none_turns_the_browser_off() {
        let folder = tempfile::tempdir().expect("a folder");
        let on_path = folder
            .path()
            .join(format!("chromium{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&on_path, "").expect("a browser on PATH");
        let chosen = folder.path().join("my-chrome");
        std::fs::write(&chosen, "").expect("the chosen browser");
        let path = Some(folder.path().as_os_str().to_owned());
        assert_eq!(
            find(Some(chosen.clone().into()), path.clone(), &[]).expect("the chosen one"),
            chosen
        );
        assert_eq!(find(None, path.clone(), &[]).expect("PATH's"), on_path);
        assert!(matches!(
            find(Some("none".into()), path.clone(), &[]),
            Err(BrowserError::Disabled)
        ));
        let absent = folder.path().join("absent");
        assert!(matches!(
            find(Some(absent.clone().into()), path, &[]),
            Err(BrowserError::Missing(file)) if file == absent
        ));
    }

    #[test]
    fn with_none_on_path_an_installed_browser_is_used_or_none_is_found() {
        let folder = tempfile::tempdir().expect("a folder");
        let empty = Some(folder.path().as_os_str().to_owned());
        assert!(matches!(
            find(None, empty.clone(), &[folder.path().join("absent")]),
            Err(BrowserError::NotFound)
        ));
        let installed = folder.path().join("chrome.app");
        std::fs::write(&installed, "").expect("an installed browser");
        assert_eq!(
            find(None, empty, std::slice::from_ref(&installed)).expect("the installed one"),
            installed
        );
    }

    #[test]
    fn chrome_and_edge_come_before_chromium_in_every_path_folder() {
        let [first, second] = [(); 2].map(|()| tempfile::tempdir().expect("a folder"));
        let browser = |folder: &tempfile::TempDir, name: &str| {
            let file = folder
                .path()
                .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            std::fs::write(&file, "").expect("a browser on PATH");
            file
        };
        browser(&first, "chromium");
        let path = std::env::join_paths([first.path(), second.path()]).expect("a PATH");
        let edge = browser(&second, "microsoft-edge");
        assert_eq!(find(None, Some(path.clone()), &[]).expect("Edge"), edge);
        let chrome = browser(&second, "google-chrome");
        assert_eq!(find(None, Some(path), &[]).expect("Chrome"), chrome);
    }

    #[test]
    fn a_script_that_runs_a_snap_is_not_used() {
        let folder = tempfile::tempdir().expect("a folder");
        let snap = folder
            .path()
            .join(format!("chromium-browser{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&snap, "#!/bin/sh\nexec /snap/bin/chromium \"$@\"\n").expect("a script");
        let other = folder.path().join("other-script");
        std::fs::write(
            &other,
            "#!/bin/sh\nexec /usr/lib/chromium/chromium \"$@\"\n",
        )
        .expect("a script");
        let snapd = folder.path().join("snap");
        assert!(from_snap(&snap, &snapd));
        assert!(!from_snap(&other, &snapd));
        assert!(from_snap(Path::new("/snap/bin/chromium"), &snapd));
        let path = Some(folder.path().as_os_str().to_owned());
        assert!(matches!(
            find(None, path.clone(), &[]),
            Err(BrowserError::NotFound)
        ));
        assert_eq!(
            find(None, path, std::slice::from_ref(&other)).expect("the installed one"),
            other
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_snap_command_is_not_used() {
        let folder = tempfile::tempdir().expect("a folder");
        let snapd = folder.path().join("snap");
        std::fs::write(&snapd, "").expect("the snap command");
        let link = folder.path().join("chromium");
        std::os::unix::fs::symlink(&snapd, &link).expect("a link to snap");
        assert!(from_snap(&link, &snapd));
        assert!(!from_snap(&snapd, &folder.path().join("absent")));
    }

    #[test]
    fn only_the_root_user_turns_the_sandbox_off() {
        assert!(flags(true).contains(&"--no-sandbox"));
        assert!(!flags(false).contains(&"--no-sandbox"));
        assert_eq!(
            flags(true)
                .into_iter()
                .filter(|flag| *flag != "--no-sandbox")
                .collect::<Vec<_>>(),
            flags(false)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_browser_that_exits_at_once_says_why() {
        let folder = tempfile::tempdir().expect("a folder");
        let browser = folder.path().join("blocked-chrome");
        std::fs::write(
            &browser,
            "#!/bin/sh\necho 'WebGL is blocked by policy' >&2\nexit 3\n",
        )
        .expect("a browser that exits");
        let mut permissions = std::fs::metadata(&browser)
            .expect("its metadata")
            .permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
        std::fs::set_permissions(&browser, permissions).expect("an executable browser");
        let mut running = Running::start(&browser, folder.path(), "http://127.0.0.1:9/token/")
            .expect("the browser starts");
        let (_results, received) = mpsc::channel();
        let error = wait(&browser, &mut running, &received, Instant::now() + LIMIT)
            .expect_err("the browser exits");
        assert_eq!(
            error.to_string(),
            format!(
                "{} exited (exit status: 3) before it drew the render; it said: WebGL is blocked \
                 by policy",
                browser.display()
            )
        );
    }

    #[test]
    fn the_page_result_gives_its_pngs_or_its_error() {
        let png = |bytes: &[u8]| {
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(bytes)
            )
        };
        let browser = Path::new("chromium");
        let sent = serde_json::json!({"images": [png(b"\x89PNG\r\n\x1a\none")]}).to_string();
        let drawn = images(browser, sent.as_bytes(), 1).expect("one PNG");
        assert_eq!(drawn.pngs, vec![b"\x89PNG\r\n\x1a\none".to_vec()]);
        assert_eq!(drawn.gpu, None);
        let on_cpu = serde_json::json!({"images": [png(b"\x89PNG\r\n\x1a\none")],
            "gpu": "swiftshader"})
        .to_string();
        assert_eq!(
            images(browser, on_cpu.as_bytes(), 1).expect("one PNG").gpu,
            Some("swiftshader".to_owned())
        );
        assert!(matches!(
            images(browser, sent.as_bytes(), 2),
            Err(BrowserError::Count {
                sent: 1,
                expected: 2
            })
        ));
        let other = serde_json::json!({"images": [png(b"GIF89a")]}).to_string();
        assert!(matches!(
            images(browser, other.as_bytes(), 1),
            Err(BrowserError::NotPng)
        ));
        let failed = serde_json::json!({"error": "no WebGL"}).to_string();
        assert_eq!(
            images(browser, failed.as_bytes(), 1)
                .expect_err("the page's error")
                .to_string(),
            "the page in chromium could not draw the render: no WebGL"
        );
    }
}
