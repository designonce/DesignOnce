/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::io;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use serde_json::Value;
use serde_json::json;

use super::Live;
use super::http;
use super::progress;
use super::wake;
use crate::project::Project;
use crate::server::Outcome;

pub(crate) struct Records {
    pub records: Vec<Value>,
    pub last: u64,
    pub compacted: bool,
}

fn lease_path(project: &Project, entry: (usize, usize)) -> std::path::PathBuf {
    project
        .out()
        .join(format!(".headless-{}-{}", entry.0, entry.1))
}

pub(super) fn active(project: &Project, entry: (usize, usize)) -> io::Result<bool> {
    let path = lease_path(project, entry);
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    match file.try_lock_shared() {
        Ok(()) => {
            drop(file);
            std::fs::remove_file(path)?;
            Ok(false)
        }
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

pub(crate) fn record(
    root: &Path,
    tool: &str,
    arguments: &Value,
    call: impl FnOnce() -> Outcome,
) -> Outcome {
    let project = Project::new(root);
    let lock = match http::lock_for_start(&project.out()) {
        Ok(lock) => lock,
        Err(e)
            if e.kind() == io::ErrorKind::ResourceBusy
                && http::Status::read(&project.out()).is_some() =>
        {
            return super::client::record_on_server(root, tool, arguments, call);
        }
        Err(e) => {
            let mut outcome = call();
            outcome.value["worker"] = json!("local");
            outcome.value["live_warning"] = json!(format!("not recorded on the live page: {e}"));
            return outcome;
        }
    };
    let live = Live::new(project);
    let entry = live.load_log().and_then(|()| live.before(tool, arguments));
    let entry = entry.and_then(|entry| {
        entry
            .map(|id| {
                let path = lease_path(&live.project, id);
                let file = std::fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(&path)?;
                file.lock()?;
                Ok::<_, io::Error>((id, path, file))
            })
            .transpose()
    });
    drop(lock);
    let mut outcome = call();
    outcome.value["worker"] = json!("local");
    let (entry, path, lease) = match entry {
        Ok(Some(entry)) => entry,
        Ok(None) => return outcome,
        Err(error) => {
            outcome.value["live_warning"] = json!(error.to_string());
            return outcome;
        }
    };
    let finished = match http::lock_for_start(&live.project.out()) {
        Ok(_lock) => live.load_log().map(|()| {
            live.after(Some(entry), &mut outcome, &AtomicBool::new(false));
        }),
        Err(error) if error.kind() == io::ErrorKind::ResourceBusy => {
            super::client::request_on_server(
                root,
                json!({"request":"finish", "entry":entry, "outcome":outcome}),
            )
            .and_then(|reply| {
                outcome = serde_json::from_value(reply)?;
                Ok(())
            })
        }
        Err(error) => Err(error),
    };
    drop(lease);
    let _ = std::fs::remove_file(path);
    if let Err(error) = finished {
        outcome.value["live_warning"] = json!(error.to_string());
    }
    outcome
}

pub(crate) fn request(root: &Path, body: Value) -> io::Result<Value> {
    let project = Project::new(root);
    let _lock = match http::lock_for_start(&project.out()) {
        Ok(lock) => lock,
        Err(e)
            if e.kind() == io::ErrorKind::ResourceBusy
                && http::Status::read(&project.out()).is_some() =>
        {
            return super::client::request_on_server(root, body);
        }
        Err(e) if e.kind() == io::ErrorKind::ResourceBusy => {
            return Ok(json!({"live_warning": format!("not recorded on the live page: {e}")}));
        }
        Err(e) => return Err(e),
    };
    let live = Live::new(project);
    live.load_log()?;
    let session: Option<wake::Session> =
        serde_json::from_value(body.get("session").cloned().unwrap_or(Value::Null))?;
    let tool = match body["request"].as_str() {
        Some("message") => "live_message",
        Some("close") => "live_close",
        _ => {
            return Err(super::invalid(
                "headless live accepts only message and close",
            ));
        }
    };
    let arguments = body
        .get("arguments")
        .cloned()
        .ok_or_else(|| super::invalid("arguments required"))?;
    live.message_or_close(session.as_ref(), tool, arguments)
}

pub(crate) fn post(root: &Path, data: Value) -> io::Result<Value> {
    let project = Project::new(root);
    let _lock = match http::lock_for_start(&project.out()) {
        Ok(lock) => lock,
        Err(error)
            if error.kind() == io::ErrorKind::ResourceBusy
                && http::Status::read(&project.out()).is_some() =>
        {
            return super::client::request_on_server(root, json!({"request":"post","data":data}));
        }
        Err(error) => return Err(error),
    };
    let live = Live::new(project);
    live.load_log()?;
    live.post(data)
}

pub(crate) fn records_after(root: &Path, after: u64) -> io::Result<Records> {
    let project = Project::new(root);
    progress::Log::records_after(&project.out().join("live.jsonl"), after)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temporary project");
        crate::page::record(
            &Project::new(dir.path()),
            "https://claude.ai/artifact/x",
            crate::project::Audience::Private,
        )
        .expect("page record");
        dir
    }

    fn ok() -> Outcome {
        Outcome {
            value: json!({"fingerprint":"a".repeat(64),"artifact":"stand.model:build"}),
            error: false,
            images: vec![],
        }
    }

    #[test]
    fn headless_command_records_activity() {
        let dir = project();
        let result = record(dir.path(), "build", &json!({}), ok);
        assert_eq!(result.value["worker"], "local");
        let records = records_after(dir.path(), 0).expect("read events");
        let kinds: Vec<_> = records
            .records
            .iter()
            .map(|r| r["type"].as_str().expect("event kind"))
            .collect();
        assert!(kinds.contains(&"activity_started"));
        assert!(kinds.contains(&"activity_finished"));
        let finished = records
            .records
            .iter()
            .find(|record| record["type"] == "activity_finished")
            .expect("finished activity");
        assert!(finished.to_string().contains("stand.model:build"));
    }

    #[test]
    fn held_lock_without_status_returns_command_and_message_replies() {
        let dir = project();
        let out = Project::new(dir.path()).out();
        fs::create_dir_all(&out).expect("output folder");
        let holder = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(out.join(".live.lock"))
            .expect("live lock file");
        holder.try_lock().expect("hold lock without status");
        let outcome = record(dir.path(), "build", &json!({}), ok);
        assert_eq!(outcome.value["artifact"], "stand.model:build");
        assert!(
            outcome.value["live_warning"]
                .as_str()
                .expect("warning")
                .contains("not recorded")
        );
        let reply = request(
            dir.path(),
            json!({"request":"message","session":null,"arguments":{"message":"hello"}}),
        )
        .expect("message returns a warning");
        assert!(
            reply["live_warning"]
                .as_str()
                .expect("warning")
                .contains("not recorded")
        );
    }

    #[test]
    fn no_page_no_recording() {
        let dir = tempfile::tempdir().expect("temporary project");
        let settings =
            crate::settings::Settings::resolve(&Default::default(), &|_| None, &Default::default())
                .expect("default settings");
        let result = super::super::client::report(
            dir.path(),
            None,
            "build",
            &json!({}),
            &settings,
            false,
            ok,
        );
        assert_eq!(result.value["worker"], "local");
        assert!(!dir.path().join(".golf/live/live.jsonl").exists());
    }

    #[test]
    fn headless_message_and_close() {
        let dir = project();
        let message = request(dir.path(), json!({"request":"message","session":null,"arguments":{"message":"Start","title":"Plate"}})).expect("open thread");
        assert_eq!(message["thread"], 0);
        assert_eq!(message["note"], false);
        let note = request(
            dir.path(),
            json!({"request":"message","session":null,"arguments":{"message":"Working"}}),
        )
        .expect("note");
        assert_eq!(note["note"], true);
        let open = Live::new(Project::new(dir.path()));
        open.load_log().expect("replay open thread");
        assert!(open.snapshot()["threads"][0]["closed"].is_null());
        let close = request(
            dir.path(),
            json!({"request":"close","session":null,"arguments":{"summary":"Done"}}),
        )
        .expect("close thread");
        assert_eq!(close["thread"], 0);
        let kinds: Vec<_> = records_after(dir.path(), 0)
            .expect("read events")
            .records
            .iter()
            .map(|r| r["type"].as_str().expect("event kind").to_owned())
            .collect();
        for kind in ["thread_opened", "note_added", "thread_closed"] {
            assert!(kinds.contains(&kind.to_owned()));
        }
    }

    #[test]
    fn concurrent_headless_commands_keep_both() {
        let dir = project();
        let root = dir.path().to_path_buf();
        let first =
            std::thread::spawn(move || record(&root, "build", &json!({"label":"first"}), ok));
        let root = dir.path().to_path_buf();
        let second =
            std::thread::spawn(move || record(&root, "build", &json!({"label":"second"}), ok));
        first.join().expect("first thread");
        second.join().expect("second thread");
        let records = records_after(dir.path(), 0).expect("read events");
        let started: Vec<_> = records
            .records
            .iter()
            .filter(|r| r["type"] == "activity_started")
            .collect();
        assert_eq!(started.len(), 2);
        assert_ne!(
            started[0]["data"]["activity"]["id"],
            started[1]["data"]["activity"]["id"]
        );
    }

    #[test]
    fn live_open_records_a_running_headless_command() {
        let dir = project();
        request(dir.path(), json!({"request":"message","session":null,"arguments":{"message":"Start","title":"Plate"}})).expect("open thread");
        let (inside, waiting) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let root = dir.path().to_path_buf();
        let command = std::thread::spawn(move || {
            record(&root, "build", &json!({}), || {
                inside.send(()).expect("signal command");
                resume.recv().expect("release command");
                ok()
            })
        });
        waiting
            .recv_timeout(Duration::from_secs(5))
            .expect("command reached call");
        let live = Live::new(Project::new(dir.path()));
        live.serve_commands();
        let (started, listen) = mpsc::channel();
        let page = live.clone();
        let open = std::thread::spawn(move || {
            let result = page.start_with_assets(None, None, &mut None);
            started.send(result).expect("start reply");
        });
        listen
            .recv_timeout(Duration::from_secs(5))
            .expect("live started during the headless command")
            .expect("start page");
        assert!(live.snapshot()["threads"][0]["activity"][0]["finished"].is_null());
        release.send(()).expect("release command");
        let outcome = command.join().expect("command finished");
        assert!(outcome.value["live_warning"].is_null(), "{}", outcome.value);
        assert_eq!(
            live.snapshot()["threads"][0]["activity"][0]["tool"],
            "build"
        );
        assert!(
            live.snapshot()["threads"][0]["closed"].is_null(),
            "the running headless command retains its thread"
        );
        live.stopped.store(true, Ordering::SeqCst);
        open.join().expect("start thread");
    }

    #[test]
    fn records_after_reads_disk_and_compaction() {
        let dir = project();
        for _ in 0..20 {
            record(dir.path(), "build", &json!({}), ok);
        }
        let records = records_after(dir.path(), 5).expect("read more than in-memory page");
        assert_eq!(records.records.len() as u64, records.last - 5);
        assert!(!records.compacted);
        let path = dir.path().join(".golf/live/live.jsonl");
        let (saved, log) = progress::Log::replay(&fs::read(&path).expect("read log"));
        fs::write(&path, format!("{}\n", json!({"kind":"snapshot","schema":1,"id":log.id(),"state":saved.expect("saved state")}))).expect("compact log");
        let records = records_after(dir.path(), 1).expect("read compacted log");
        assert!(records.compacted);
        assert_eq!(records.records[0]["type"], "state_changed");
    }
}
