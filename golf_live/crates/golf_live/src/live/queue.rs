/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fs;
use std::io::Read;
use std::io::Write;
use std::io::{self};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use super::Live;
use super::http;
use crate::folder::Folder;

// Bound the size of one queued command before reading it into memory.
const MAX_REQUEST_FILE: u64 = 1024 * 1024;
// A reply can contain both local and Site records plus their envelope.
const MAX_REPLY_FILE: u64 = 3 * 1024 * 1024;

fn file_limit(name: &str) -> u64 {
    if name.starts_with("done-") {
        MAX_REPLY_FILE
    } else {
        MAX_REQUEST_FILE
    }
}
/// How often the server looks for requests while none came for [`BUSY_FOR`], and how often a
/// client looks for its reply once [`BUSY_FOR`] has passed.
const POLL: Duration = Duration::from_millis(150);
/// How often the server looks for requests within [`BUSY_FOR`] of the last one, and a client for its
/// reply within [`BUSY_FOR`] of sending it. A watched build sends a request for each part, one
/// after another, so the time each one waits adds up.
const BUSY_POLL: Duration = Duration::from_millis(15);
const BUSY_FOR: Duration = Duration::from_secs(2);
/// The most requests the server takes in one look at the folder.
const SCAN_REQUESTS: usize = 128;
const MAX_LIFETIME_MS: u64 = 90_000;
const OUTCOME_LIFETIME_MS: u64 = 300_000;
const SHORT_WORKERS: usize = 4;
const WAIT_WORKERS: usize = 2;
const BACKLOG: usize = 16;

#[derive(Serialize, Deserialize)]
struct Record {
    generation: String,
    id: String,
    deadline: u64,
    token: String,
    body: Value,
}

#[derive(Serialize, Deserialize)]
struct Reply {
    generation: String,
    id: String,
    deadline: u64,
    result: Value,
    ok: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(crate) fn prepare(out: &Path) -> io::Result<()> {
    let folder = out.join("live-queue");
    match fs::symlink_metadata(&folder) {
        Ok(meta) if !meta.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "queue is not a directory",
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new().mode(0o700).create(&folder)?;
            }
            #[cfg(not(unix))]
            fs::create_dir(&folder)?;
        }
        Err(e) => return Err(e),
    }
    #[cfg(unix)]
    {
        let meta = fs::symlink_metadata(&folder)?;
        if meta.uid() != rustix::process::getuid().as_raw()
            || meta.permissions().mode() & 0o077 != 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "queue is not private to this user",
            ));
        }
    }
    Ok(())
}

fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    let limit = file_limit(
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(""),
    );
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsafe or oversized queue file",
        ));
    }
    #[cfg(unix)]
    if meta.uid() != rustix::process::getuid().as_raw() || meta.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "queue file is not private to this user",
        ));
    }
    let file = fs::OpenOptions::new().read(true).open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() || opened.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsafe queue file",
        ));
    }
    #[cfg(unix)]
    if opened.ino() != meta.ino() || opened.dev() != meta.dev() || opened.uid() != meta.uid() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "queue file changed while opening",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "oversized queue file",
        ));
    }
    Ok(bytes)
}

fn publish(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() as u64 > file_limit(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "oversized queue request or reply",
        ));
    }
    let temp = folder.join(format!(".{}-{}.tmp", name, http::random_hex(8)));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let result = (|| {
        options.open(&temp)?.write_all(bytes)?;
        if fs::symlink_metadata(folder.join(name)).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "queue id already exists",
            ));
        }
        fs::rename(&temp, folder.join(name))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub(super) fn request(
    folder: &Path,
    generation: &str,
    token: &str,
    body: &Value,
    timeout: Duration,
) -> io::Result<Value> {
    let sent = std::time::Instant::now();
    request_with_step(folder, generation, token, body, timeout, now, |_, _| {
        std::thread::sleep(match sent.elapsed() < BUSY_FOR {
            true => BUSY_POLL,
            false => POLL,
        })
    })
}

fn request_with_step(
    folder: &Path,
    generation: &str,
    token: &str,
    body: &Value,
    timeout: Duration,
    clock: impl Fn() -> u64,
    step: impl Fn(&Path, &str),
) -> io::Result<Value> {
    prepare(
        folder
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "queue has no parent"))?,
    )?;
    let id = http::random_hex(16);
    let deadline = clock().saturating_add(timeout.as_millis() as u64);
    let record = Record {
        generation: generation.into(),
        id: id.clone(),
        deadline,
        token: token.into(),
        body: body.clone(),
    };
    let req = format!("req-{id}.json");
    publish(folder, &req, &serde_json::to_vec(&record)?)?;
    // The outcome survives the caller's deadline and can be inspected using this ID.
    let done = folder.join(format!("done-{id}.json"));
    let result = loop {
        match read_file(&done) {
            Ok(bytes) => {
                let reply: Reply = match serde_json::from_slice(&bytes) {
                    Ok(reply) => reply,
                    Err(e) => break Err(io::Error::new(io::ErrorKind::InvalidData, e)),
                };
                if reply.generation != generation || reply.id != id || reply.deadline != deadline {
                    break Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "reply belongs to another request",
                    ));
                }
                if reply.ok {
                    break Ok(reply.result);
                }
                break Err(io::Error::new(
                    match reply.result["kind"].as_str() {
                        Some(http::REFUSED) => io::ErrorKind::PermissionDenied,
                        Some(http::UNSUPPORTED) => io::ErrorKind::Unsupported,
                        Some(http::BUSY) => io::ErrorKind::ResourceBusy,
                        _ => io::ErrorKind::InvalidInput,
                    },
                    reply.result["error"]
                        .as_str()
                        .unwrap_or("queue request refused")
                        .to_owned(),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if clock() >= deadline {
                    break Err(io::Error::other(format!(
                        "queue outcome ambiguous; request id {id}; inspect done-{id}.json before retrying"
                    )));
                }
                step(folder, &id);
            }
            Err(e) => break Err(e),
        }
    };
    let _ = fs::remove_file(folder.join(req));
    // A reply that arrived leaves nothing to inspect. Outcomes kept for minutes would otherwise
    // fill the folder while a build sends a request for each part.
    if !result
        .as_ref()
        .is_err_and(|e| e.kind() == io::ErrorKind::Other)
    {
        let _ = fs::remove_file(done);
    }
    result
}

/// Opens the queue folder for the server. On Unix it must be this user's and private to them.
fn open_folder(folder: &Path) -> io::Result<Folder> {
    let opened = Folder::open(folder)?;
    #[cfg(unix)]
    {
        let meta = opened.metadata()?;
        if meta.uid() != rustix::process::getuid().as_raw() || meta.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "queue directory is not private",
            ));
        }
    }
    #[cfg(not(unix))]
    if fs::symlink_metadata(folder)?.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "queue directory is a link",
        ));
    }
    Ok(opened)
}

/// Whether `folder` is still the folder the server opened as `opened`: not moved or replaced.
fn still_there(folder: &Path, opened: &fs::Metadata) -> bool {
    let Ok(now) = fs::symlink_metadata(folder) else {
        return false;
    };
    #[cfg(unix)]
    return now.dev() == opened.dev() && now.ino() == opened.ino();
    // Windows gives no stable file identity in std: the folder must still be a folder, not a link.
    #[cfg(not(unix))]
    return now.is_dir() && !now.file_type().is_symlink() && opened.is_dir();
}

fn valid_name(name: &str) -> bool {
    let Some((prefix, suffix)) = name.split_once('-') else {
        return false;
    };
    if !matches!(prefix, "req" | "taken" | "done") {
        return false;
    }
    let Some(id) = suffix.strip_suffix(".json") else {
        return false;
    };
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_temp(name: &str) -> bool {
    let Some((base, suffix)) = name.strip_prefix('.').and_then(|s| s.rsplit_once('-')) else {
        return false;
    };
    let Some(random) = suffix.strip_suffix(".tmp") else {
        return false;
    };
    valid_name(base) && random.len() == 16 && random.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_at(folder: &Folder, name: &str) -> io::Result<Vec<u8>> {
    let limit = file_limit(name);
    // Unix opens without following links; elsewhere a link is refused before it is opened.
    #[cfg(not(unix))]
    if folder.status(name)?.symlink {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsafe queue file",
        ));
    }
    let file = folder.open_read(name)?;
    let meta = file.metadata()?;
    #[cfg(unix)]
    let private = meta.uid() == rustix::process::getuid().as_raw() && meta.mode() & 0o077 == 0;
    #[cfg(not(unix))]
    let private = true;
    if !meta.is_file() || meta.len() > limit || !private {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsafe queue file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "oversized queue file",
        ));
    }
    Ok(bytes)
}

fn publish_at(folder: &Folder, name: &str, bytes: &[u8]) -> io::Result<()> {
    if !valid_name(name) || bytes.len() as u64 > file_limit(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid queue reply",
        ));
    }
    let temp = format!(".{name}-{}.tmp", http::random_hex(8));
    folder.write_temp(&temp, bytes)?;
    let result = folder.rename_new(&temp, name).and_then(|()| folder.sync());
    if result.is_err() {
        let _ = folder.remove(&temp);
    }
    result
}

struct Job {
    record: Record,
    taken: String,
}

fn finish(folder: &Folder, record: &Record, ok: bool, result: Value) -> bool {
    let reply = Reply {
        generation: record.generation.clone(),
        id: record.id.clone(),
        deadline: record.deadline,
        result,
        ok,
    };
    serde_json::to_vec(&reply)
        .is_ok_and(|bytes| publish_at(folder, &format!("done-{}.json", record.id), &bytes).is_ok())
}

fn workers(folder: &Folder, live: &Arc<Live>, count: usize) -> io::Result<mpsc::SyncSender<Job>> {
    let (sender, receiver) = mpsc::sync_channel::<Job>(BACKLOG);
    let receiver = Arc::new(Mutex::new(receiver));
    for _ in 0..count {
        let receiver = receiver.clone();
        let folder = folder.try_clone()?;
        let live = live.clone();
        std::thread::Builder::new()
            .name("golf-live-queue-worker".into())
            .spawn(move || {
                loop {
                    let job = match receiver.lock().expect("queue receiver lock").recv() {
                        Ok(job) => job,
                        Err(_) => break,
                    };
                    live.requested();
                    let result = if job.record.body["request"] == "call"
                        || job.record.body["request"] == "lookup"
                    {
                        Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "held calls are refused over the file queue",
                        ))
                    } else {
                        live.agent_request(job.record.body.clone())
                    };
                    let (ok, result) = match result {
                        Ok(value) => (true, value),
                        Err(e) => (
                            false,
                            json!({"error":e.to_string(), "kind":match e.kind() {
                                io::ErrorKind::PermissionDenied => Some(http::REFUSED),
                                io::ErrorKind::Unsupported => Some(http::UNSUPPORTED),
                                _ => None,
                            }}),
                        ),
                    };
                    if finish(&folder, &job.record, ok, result) {
                        let _ = folder.remove(&job.taken);
                    }
                    live.requested();
                }
            })?;
    }
    Ok(sender)
}

fn handle(
    folder: &Folder,
    name: &str,
    live: &Arc<Live>,
    token: &str,
    clock: u64,
    short: &mpsc::SyncSender<Job>,
    waits: &mpsc::SyncSender<Job>,
) -> io::Result<()> {
    let bytes = read_at(folder, name)?;
    let record: Record = serde_json::from_slice(&bytes)?;
    let id = name
        .strip_prefix("req-")
        .and_then(|s| s.strip_suffix(".json"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid request name"))?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) || record.id != id {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid queue id",
        ));
    }
    if record.deadline <= clock
        || record.deadline > clock.saturating_add(MAX_LIFETIME_MS)
        || record.generation != live.generation
        || !super::constant_time_eq(&record.token, token)
    {
        let _ = folder.remove(name);
        return Ok(());
    }
    // A request sent again after its outcome was kept: its client reads that outcome.
    let done = format!("done-{id}.json");
    if folder.status(&done).is_ok() {
        let _ = folder.remove(name);
        return Ok(());
    }
    let taken = format!("taken-{id}.json");
    if folder.status(&taken).is_ok() {
        return Ok(());
    }
    folder.rename_new(name, &taken)?;
    let sender = if record.body["request"] == "wait" {
        waits
    } else {
        short
    };
    if let Err(e) = sender.try_send(Job {
        record,
        taken: taken.clone(),
    }) {
        let job = match e {
            mpsc::TrySendError::Full(job) | mpsc::TrySendError::Disconnected(job) => job,
        };
        if finish(
            folder,
            &job.record,
            false,
            json!({"error":"queue busy", "kind":"busy"}),
        ) {
            let _ = folder.remove(&taken);
        }
    }
    Ok(())
}

/// Takes the requests in the folder, at most [`SCAN_REQUESTS`], and removes files left too long.
/// Whether it found a request.
fn scan(
    folder: &Folder,
    live: &Arc<Live>,
    token: &str,
    clock: u64,
    short: &mpsc::SyncSender<Job>,
    waits: &mpsc::SyncSender<Job>,
) -> io::Result<bool> {
    let mut taken = 0;
    for name in folder.names()? {
        if !valid_name(&name) && !valid_temp(&name) {
            continue;
        }
        if name.starts_with("req-") {
            if taken == SCAN_REQUESTS {
                continue;
            }
            taken += 1;
            if handle(folder, &name, live, token, clock, short, waits).is_ok() {
                continue;
            }
        }
        let Ok(status) = folder.status(&name) else {
            continue;
        };
        let lifetime = if name.starts_with("done-") {
            OUTCOME_LIFETIME_MS
        } else {
            120_000
        };
        let modified = status
            .modified
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_millis() as u64);
        if status.regular && status.own && clock.saturating_sub(modified) > lifetime {
            let _ = folder.remove(&name);
        }
    }
    Ok(taken > 0)
}

pub(super) fn serve(folder: &Path, live: &Arc<Live>, token: &str) {
    let Ok(dir) = open_folder(folder) else { return };
    let (Ok(short), Ok(waits)) = (
        workers(&dir, live, SHORT_WORKERS),
        workers(&dir, live, WAIT_WORKERS),
    ) else {
        return;
    };
    let Ok(original) = dir.metadata() else { return };
    let mut last: Option<std::time::Instant> = None;
    while !live.stopped.load(Ordering::SeqCst) {
        if !still_there(folder, &original) {
            break;
        }
        if scan(&dir, live, token, now(), &short, &waits).unwrap_or(false) {
            last = Some(std::time::Instant::now());
        }
        std::thread::sleep(match last.is_some_and(|last| last.elapsed() < BUSY_FOR) {
            true => BUSY_POLL,
            false => POLL,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;

    struct Fixture {
        root: std::path::PathBuf,
        live: Arc<Live>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Fixture {
        fn manual() -> Self {
            let root = std::env::temp_dir().join(format!("golf-queue-{}", http::random_hex(8)));
            fs::create_dir(&root).expect("create queue test project");
            let mut live = Live::new(Project::new(&root));
            Arc::get_mut(&mut live)
                .expect("unique live process")
                .agent_token = "agent-token".into();
            live.serve_commands();
            let out = live.project.out();
            fs::create_dir_all(&out).expect("create output directory");
            prepare(&out).expect("prepare queue");
            Self {
                root,
                live,
                thread: None,
            }
        }
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("golf-queue-{}", http::random_hex(8)));
            fs::create_dir(&root).expect("create queue test project");
            let mut live = Live::new(Project::new(&root));
            Arc::get_mut(&mut live)
                .expect("unique live process")
                .agent_token = "agent-token".into();
            live.serve_commands();
            let out = live.project.out();
            fs::create_dir_all(&out).expect("create output directory");
            prepare(&out).expect("prepare private queue");
            let folder = out.join("live-queue");
            let serving = live.clone();
            let thread = std::thread::spawn(move || serve(&folder, &serving, "page-token"));
            Self {
                root,
                live,
                thread: Some(thread),
            }
        }
        fn folder(&self) -> std::path::PathBuf {
            self.live.project.out().join("live-queue")
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.live.stopped.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                thread.join().expect("queue server stops");
            }
            fs::remove_dir_all(&self.root).expect("remove queue test project");
        }
    }

    #[cfg(unix)]
    #[test]
    fn queue_agent_requests_and_forced_stop_need_the_private_queue() {
        let f = Fixture::new();
        let send = |body: Value| {
            request(
                &f.folder(),
                &f.live.generation,
                "page-token",
                &body,
                Duration::from_secs(3),
            )
        };
        assert_eq!(
            send(json!({"request":"attach", "agent":null})).expect("agent attach")["generation"],
            f.live.generation
        );
        assert_eq!(
            send(json!({"request":"stop", "session":null, "force":true}))
                .expect("agent can force stop")["stopped"],
            true
        );
    }

    #[test]
    fn atomic_requests_and_replies_keep_concurrent_clients_separate() {
        let f = Fixture::new();
        let clients: Vec<_> = (0..8)
            .map(|_| {
                let folder = f.folder();
                let generation = f.live.generation.clone();
                std::thread::spawn(move || {
                    request(
                        &folder,
                        &generation,
                        "page-token",
                        &json!({"request":"status", "session":null}),
                        Duration::from_secs(3),
                    )
                    .expect("client receives its own reply")
                })
            })
            .collect();
        for client in clients {
            assert_eq!(
                client.join().expect("client finishes")["generation"],
                f.live.generation
            );
        }
        // The reply is published before the worker removes its claimed request.
        let outcomes = fs::read_dir(f.folder())
            .expect("read queue")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.starts_with("done-"))
            .collect::<Vec<_>>();
        assert_eq!(
            outcomes,
            Vec::<String>::new(),
            "clients remove outcomes they read"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_request_is_found_among_more_outcomes_than_one_scan_takes() {
        const CLOCK: u64 = 1_700_000_000_000;
        let f = Fixture::manual();
        for i in 0..SCAN_REQUESTS * 2 {
            fs::write(f.folder().join(format!("done-{i:032x}.json")), b"{}")
                .expect("write an outcome");
        }
        let record = Record {
            generation: f.live.generation.clone(),
            id: "e".repeat(32),
            deadline: CLOCK + 3000,
            token: "page-token".into(),
            body: json!({"request":"status"}),
        };
        publish(
            &f.folder(),
            &format!("req-{}.json", record.id),
            &serde_json::to_vec(&record).expect("serialize request"),
        )
        .expect("publish request");
        let dir = open_folder(&f.folder()).expect("open queue");
        let (short, short_rx) = mpsc::sync_channel(1);
        let (waits, _waits_rx) = mpsc::sync_channel(1);
        assert!(scan(&dir, &f.live, "page-token", CLOCK, &short, &waits).expect("scan queue"));
        assert_eq!(
            short_rx.try_recv().expect("the request is taken").record.id,
            record.id
        );
    }

    #[test]
    fn wrong_generation_expired_and_oversized_requests_are_not_run() {
        const CLOCK: u64 = 1_700_000_000_000;
        let f = Fixture::manual();
        let id = "a".repeat(32);
        let path = f.folder().join(format!("req-{id}.json"));
        for (generation, deadline) in [
            ("b".repeat(32), CLOCK + 3000),
            (f.live.generation.clone(), CLOCK - 1),
        ] {
            let record = Record {
                generation,
                id: id.clone(),
                deadline,
                token: "page-token".into(),
                body: json!({"request":"status"}),
            };
            publish(
                &f.folder(),
                &format!("req-{id}.json"),
                &serde_json::to_vec(&record).expect("serialize request"),
            )
            .expect("publish request");
            let dir = open_folder(&f.folder()).expect("open queue");
            let (short, _short_rx) = mpsc::sync_channel(1);
            let (waits, _waits_rx) = mpsc::sync_channel(1);
            scan(&dir, &f.live, "page-token", CLOCK, &short, &waits).expect("scan queue");
            assert!(!path.exists());
            assert!(!f.folder().join(format!("done-{id}.json")).exists());
        }
        fs::write(&path, vec![b'x'; MAX_REQUEST_FILE as usize + 1])
            .expect("write oversized request");
        assert_eq!(
            read_file(&path).expect_err("oversize rejected").kind(),
            io::ErrorKind::InvalidData
        );
        assert!(!f.folder().join(format!("done-{id}.json")).exists());
    }

    #[cfg(unix)]
    #[test]
    fn two_large_selections_fit_a_bounded_queue_reply() {
        const CLOCK: u64 = 1_700_000_000_000;
        let f = Fixture::manual();
        let folder = f.folder();
        let dir = open_folder(&folder).expect("open queue");
        let mut result = json!({
            "golf_selection": {"format": 2, "data": "x".repeat(MAX_REQUEST_FILE as usize - 100)},
            "site_selection": {"format": 2, "data": "y".repeat(MAX_REQUEST_FILE as usize - 100)},
            "padding": ""
        });
        let reply = |result: Value| Reply {
            generation: f.live.generation.clone(),
            id: "a".repeat(32),
            deadline: CLOCK + 3000,
            result,
            ok: true,
        };
        let base = serde_json::to_vec(&reply(result.clone()))
            .expect("serialize reply")
            .len();
        result["padding"] = json!("z".repeat(MAX_REPLY_FILE as usize - 1 - base));
        assert_eq!(
            serde_json::to_vec(&reply(result.clone()))
                .expect("serialize near-limit reply")
                .len(),
            MAX_REPLY_FILE as usize - 1
        );
        let received = request_with_step(
            &folder,
            &f.live.generation,
            "page-token",
            &json!({"request":"selection", "mark":false}),
            Duration::from_secs(3),
            || CLOCK,
            |folder, id| {
                let record: Record = serde_json::from_slice(
                    &read_at(&dir, &format!("req-{id}.json")).expect("read queue request"),
                )
                .expect("decode queue request");
                assert!(finish(&dir, &record, true, result.clone()));
                assert_eq!(
                    read_file(&folder.join(format!("done-{id}.json")))
                        .expect("read near-limit reply")
                        .len(),
                    MAX_REPLY_FILE as usize - 1
                );
            },
        )
        .expect("queue delivers near-limit reply");
        assert_eq!(received, result);

        let mut oversized = result;
        oversized["padding"] =
            json!("z".repeat(oversized["padding"].as_str().expect("padding string").len() + 2));
        let record = Record {
            generation: f.live.generation.clone(),
            id: "b".repeat(32),
            deadline: CLOCK + 3000,
            token: "page-token".into(),
            body: json!({"request":"selection"}),
        };
        assert!(!finish(&dir, &record, true, oversized.clone()));
        assert!(!folder.join(format!("done-{}.json", record.id)).exists());
        let path = folder.join(format!("done-{}.json", record.id));
        fs::write(
            &path,
            serde_json::to_vec(&reply(oversized)).expect("serialize oversized reply"),
        )
        .expect("write oversized reply fixture");
        assert_eq!(
            read_file(&path)
                .expect_err("oversized reply refused")
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn a_stale_generation_times_out_and_the_client_removes_its_files() {
        const CLOCK: u64 = 1_700_000_000_000;
        let f = Fixture::manual();
        let folder = f.folder();
        let ticks = std::cell::Cell::new(CLOCK);
        let result = request_with_step(
            &folder,
            &"d".repeat(32),
            "page-token",
            &json!({"request":"status"}),
            Duration::from_millis(450),
            || ticks.get(),
            |_, _| {
                let dir = open_folder(&folder).expect("open queue");
                let (short, _rx) = mpsc::sync_channel(1);
                let (waits, _rx) = mpsc::sync_channel(1);
                scan(&dir, &f.live, "page-token", ticks.get(), &short, &waits)
                    .expect("scan stale request");
                ticks.set(CLOCK + 450);
            },
        );
        assert_eq!(
            result.expect_err("old generation times out").kind(),
            io::ErrorKind::Other
        );
        assert_eq!(fs::read_dir(&folder).expect("read queue").count(), 0);
    }

    #[test]
    fn a_reply_from_another_generation_is_never_current() {
        const CLOCK: u64 = 1_700_000_000_000;
        let f = Fixture::manual();
        let folder = f.folder();
        let result = request_with_step(
            &folder,
            &"a".repeat(32),
            "page-token",
            &json!({"request":"status"}),
            Duration::from_secs(3),
            || CLOCK,
            |folder, id| {
                let record: Record = serde_json::from_slice(
                    &read_file(&folder.join(format!("req-{id}.json"))).expect("read request"),
                )
                .expect("decode request");
                let reply = Reply {
                    generation: "b".repeat(32),
                    id: id.into(),
                    deadline: record.deadline,
                    result: json!({"generation":"b"}),
                    ok: true,
                };
                publish(
                    folder,
                    &format!("done-{id}.json"),
                    &serde_json::to_vec(&reply).expect("encode reply"),
                )
                .expect("publish stale reply");
            },
        );
        assert_eq!(
            result.expect_err("stale reply rejected").kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(fs::read_dir(&folder).expect("read queue").count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_queue_is_rejected() {
        const CLOCK: u64 = 1_700_000_000_000;
        let f = Fixture::manual();
        let target = f.root.join("target");
        fs::write(&target, b"secret").expect("write target");
        let link = f.folder().join(format!("req-{}.json", "c".repeat(32)));
        std::os::unix::fs::symlink(&target, &link).expect("create link");
        assert_eq!(
            read_file(&link).expect_err("link rejected").kind(),
            io::ErrorKind::InvalidData
        );
        let dir = open_folder(&f.folder()).expect("open queue");
        let (short, _short_rx) = mpsc::sync_channel(1);
        let (waits, _waits_rx) = mpsc::sync_channel(1);
        scan(&dir, &f.live, "page-token", CLOCK, &short, &waits).expect("scan queue");
        assert!(link.is_symlink());
        assert_eq!(fs::read(&target).expect("target unchanged"), b"secret");
    }

    #[cfg(unix)]
    #[test]
    fn full_short_backlog_replies_busy_without_using_wait_capacity() {
        const CLOCK: u64 = 1_700_000_000_000;
        let f = Fixture::manual();
        let dir = open_folder(&f.folder()).expect("open private queue");
        let (short, short_rx) = mpsc::sync_channel(1);
        let (waits, wait_rx) = mpsc::sync_channel(1);
        let make = |id: &str, kind: &str| Record {
            generation: f.live.generation.clone(),
            id: id.into(),
            deadline: CLOCK + 1000,
            token: "page-token".into(),
            body: json!({"request":kind}),
        };
        let occupied = make(&"a".repeat(32), "status");
        short
            .try_send(Job {
                record: occupied,
                taken: "taken-occupied.json".into(),
            })
            .expect("fill bounded short backlog");
        let busy = make(&"b".repeat(32), "status");
        publish(
            &f.folder(),
            &format!("req-{}.json", busy.id),
            &serde_json::to_vec(&busy).expect("serialize busy request"),
        )
        .expect("publish busy request");
        scan(&dir, &f.live, "page-token", CLOCK, &short, &waits).expect("process request");
        let reply: Reply = serde_json::from_slice(
            &read_at(&dir, &format!("done-{}.json", busy.id)).expect("read durable busy result"),
        )
        .expect("decode busy reply");
        assert!(!reply.ok);
        assert_eq!(reply.result["kind"], "busy");
        assert_eq!(
            short_rx.try_recv().expect("original job remains").record.id,
            "a".repeat(32)
        );
        assert!(wait_rx.try_recv().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn completed_outcome_survives_missing_reply_and_duplicate_request() {
        const CLOCK: u64 = 1_700_000_000_000;
        let f = Fixture::manual();
        let dir = open_folder(&f.folder()).expect("open queue");
        let ticks = std::cell::Cell::new(CLOCK);
        let claimed = std::cell::RefCell::new(None);
        let error = request_with_step(
            &f.folder(),
            &f.live.generation,
            "page-token",
            &json!({"request":"message", "message":"once"}),
            Duration::from_millis(1000),
            || ticks.get(),
            |_, id| {
                let record: Record = serde_json::from_slice(
                    &read_at(&dir, &format!("req-{id}.json")).expect("read claimed request"),
                )
                .expect("decode claimed request");
                dir.rename(&format!("req-{id}.json"), &format!("taken-{id}.json"))
                    .expect("claim request before timeout");
                *claimed.borrow_mut() = Some(record);
                ticks.set(CLOCK + 1000);
            },
        )
        .expect_err("client must not report success or plain timeout");
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert!(error.to_string().contains("outcome ambiguous"));
        let record = claimed.into_inner().expect("worker has claimed request");
        assert!(finish(&dir, &record, true, json!({"saved":true})));
        let (short, short_rx) = mpsc::sync_channel(1);
        let (waits, _wait_rx) = mpsc::sync_channel(1);
        let name = format!("req-{}.json", record.id);
        publish(
            &f.folder(),
            &name,
            &serde_json::to_vec(&record).expect("encode retry"),
        )
        .expect("publish duplicate");
        scan(&dir, &f.live, "page-token", CLOCK, &short, &waits).expect("scan duplicate");
        assert!(short_rx.try_recv().is_err());
        assert!(!f.folder().join(name).exists());
        let reply: Reply = serde_json::from_slice(
            &read_at(&dir, &format!("done-{}.json", record.id))
                .expect("read result after deadline"),
        )
        .expect("decode retained result");
        assert_eq!(reply.result, json!({"saved":true}));
    }

    #[cfg(unix)]
    #[test]
    fn replaced_queue_link_cannot_redirect_scanning_or_cleanup() {
        const CLOCK: u64 = 4_000_000_000_000;
        let f = Fixture::manual();
        let dir = open_folder(&f.folder()).expect("open original queue");
        let outside = f.root.join("outside");
        fs::create_dir(&outside).expect("create outside directory");
        fs::write(outside.join(".bashrc"), b"keep").expect("write dotfile");
        fs::write(
            outside.join(format!("done-{}.json", "d".repeat(32))),
            b"keep",
        )
        .expect("write matching name");
        fs::rename(f.folder(), f.root.join("old-queue")).expect("move queue");
        std::os::unix::fs::symlink(&outside, f.folder()).expect("replace queue with link");
        let (short, _short_rx) = mpsc::sync_channel(1);
        let (waits, _wait_rx) = mpsc::sync_channel(1);
        scan(&dir, &f.live, "page-token", CLOCK, &short, &waits).expect("scan original handle");
        assert_eq!(
            fs::read(outside.join(".bashrc")).expect("outside dotfile intact"),
            b"keep"
        );
        assert_eq!(
            fs::read(outside.join(format!("done-{}.json", "d".repeat(32))))
                .expect("outside reply intact"),
            b"keep"
        );
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_only_removes_exact_names_and_our_temporary_files() {
        const EXPIRED: u64 = 4_000_000_000_000;
        let f = Fixture::manual();
        let dir = open_folder(&f.folder()).expect("open queue");
        let valid = format!("done-{}.json", "a".repeat(32));
        let temporary = format!(".{valid}-{}.tmp", "b".repeat(16));
        for name in [&valid, &temporary, ".bashrc", "done-not-an-id.json"] {
            fs::write(f.folder().join(name), b"keep").expect("create cleanup candidate");
        }
        let (short, _rx) = mpsc::sync_channel(1);
        let (waits, _rx) = mpsc::sync_channel(1);
        scan(&dir, &f.live, "page-token", EXPIRED, &short, &waits).expect("expire files");
        assert!(!f.folder().join(valid).exists());
        assert!(!f.folder().join(temporary).exists());
        assert_eq!(
            fs::read(f.folder().join(".bashrc")).expect("keep dotfile"),
            b"keep"
        );
        assert_eq!(
            fs::read(f.folder().join("done-not-an-id.json")).expect("keep unknown file"),
            b"keep"
        );
    }

    #[test]
    fn held_calls_are_refused_before_acceptance() {
        let f = Fixture::new();
        let id = http::random_hex(8);
        let error = request(
            &f.folder(),
            &f.live.generation,
            "page-token",
            &json!({"request":"call", "id":id}),
            Duration::from_secs(3),
        )
        .expect_err("queue never runs a held call");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }
}
