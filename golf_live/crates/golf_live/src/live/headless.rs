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
use crate::project::Project;
use crate::server::Outcome;

pub(crate) struct Records {
    pub records: Vec<Value>,
    pub last: u64,
    pub compacted: bool,
}

fn lease_path(project: &Project, entry: usize) -> std::path::PathBuf {
    project.out().join(format!(".headless-{entry}"))
}

pub(super) fn active(project: &Project, entry: usize) -> io::Result<bool> {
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

#[cfg(test)]
pub(crate) fn record(
    root: &Path,
    tool: &str,
    arguments: &Value,
    about: Option<&str>,
    call: impl FnOnce() -> Outcome,
) -> Outcome {
    record_with_feed(root, tool, arguments, about, |_| call())
}

pub(crate) fn record_with_feed(
    root: &Path,
    tool: &str,
    arguments: &Value,
    about: Option<&str>,
    call: impl FnOnce(Option<&super::client::Feed>) -> Outcome,
) -> Outcome {
    let project = Project::new(root);
    let lock = match http::lock_for_start(&project.out()) {
        Ok(lock) => lock,
        Err(e)
            if e.kind() == io::ErrorKind::ResourceBusy
                && http::Status::read(&project.out()).is_some() =>
        {
            return super::client::record_on_server(root, tool, arguments, about, call);
        }
        Err(e) => {
            let mut outcome = call(None);
            outcome.value["worker"] = json!("local");
            outcome.value["live_warning"] = json!(format!("not recorded on the live page: {e}"));
            return outcome;
        }
    };
    let live = Live::new(project);
    let entry = live
        .load_log()
        .and_then(|()| live.before(tool, arguments, about));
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
    let (mut outcome, diffs, entry) = match entry {
        Ok(Some((id, path, lease))) => {
            let feed = super::client::Feed::headless(live.project.clone(), id);
            let mut outcome = call(Some(&feed));
            let results = feed.take_headless_results();
            if results.cut_off > 0 {
                outcome.value["comparisons_cut_off"] = json!(results.cut_off);
            }
            if let Some(warning) = results.warning
                && outcome.value.get("live_warning").is_none()
            {
                outcome.value["live_warning"] = json!(warning);
            }
            (outcome, results.events, Ok(Some((id, path, lease))))
        }
        other => (call(None), Vec::new(), other),
    };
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
        Ok(_lock) => live.load_log().and_then(|()| {
            if !diffs.is_empty() {
                live.record_diff_events(entry, diffs)?;
            }
            live.after(Some(entry), &mut outcome, &AtomicBool::new(false));
            Ok(())
        }),
        Err(error) if error.kind() == io::ErrorKind::ResourceBusy => {
            super::client::request_on_server(
                root,
                json!({"request":"finish", "entry":entry, "outcome":outcome, "diffs":diffs}),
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

pub(crate) fn post(root: &Path, data: Value) -> io::Result<Value> {
    publish(root, data, false)
}

pub(crate) fn exploration(root: &Path, data: Value) -> io::Result<Value> {
    publish(root, data, true)
}

fn publish(root: &Path, data: Value, exploration: bool) -> io::Result<Value> {
    let request = if exploration { "exploration" } else { "post" };
    let project = Project::new(root);
    let _lock = match http::lock_for_start(&project.out()) {
        Ok(lock) => lock,
        Err(error)
            if error.kind() == io::ErrorKind::ResourceBusy
                && http::Status::read(&project.out()).is_some() =>
        {
            return super::client::request_on_server(root, json!({"request":request,"data":data}));
        }
        Err(error) => return Err(error),
    };
    let live = Live::new(project);
    live.load_log()?;
    if exploration {
        live.record_exploration(data)
    } else {
        live.post(data)
    }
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
        let result = record(dir.path(), "build", &json!({}), None, ok);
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
    fn held_lock_without_status_returns_the_command_reply() {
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
        let outcome = record(dir.path(), "build", &json!({}), None, ok);
        assert_eq!(outcome.value["artifact"], "stand.model:build");
        assert!(
            outcome.value["live_warning"]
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
            super::super::client::CadCommand {
                tool: "build",
                arguments: &json!({}),
                about: None,
            },
            &settings,
            false,
            |_| ok(),
        );
        assert_eq!(result.value["worker"], "local");
        assert!(!dir.path().join(".golf/live/live.jsonl").exists());
    }

    #[test]
    fn concurrent_headless_commands_keep_both() {
        let dir = project();
        let root = dir.path().to_path_buf();
        let first =
            std::thread::spawn(move || record(&root, "build", &json!({"label":"first"}), None, ok));
        let root = dir.path().to_path_buf();
        let second = std::thread::spawn(move || {
            record(&root, "build", &json!({"label":"second"}), None, ok)
        });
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
        let (inside, waiting) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let root = dir.path().to_path_buf();
        let command = std::thread::spawn(move || {
            record(&root, "build", &json!({}), None, || {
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
        assert!(live.snapshot()["activities"][0]["finished"].is_null());
        release.send(()).expect("release command");
        let outcome = command.join().expect("command finished");
        assert!(outcome.value["live_warning"].is_null(), "{}", outcome.value);
        assert_eq!(live.snapshot()["activities"][0]["tool"], "build");
        assert!(!live.snapshot()["activities"][0]["finished"].is_null());
        live.stopped.store(true, Ordering::SeqCst);
        open.join().expect("start thread");
    }

    #[test]
    fn records_after_reads_disk_and_compaction() {
        let dir = project();
        for _ in 0..20 {
            record(dir.path(), "build", &json!({}), None, ok);
        }
        let records = records_after(dir.path(), 5).expect("read more than in-memory page");
        assert_eq!(records.records.len() as u64, records.last - 5);
        assert!(!records.compacted);
        let path = dir.path().join(".golf/live/live.jsonl");
        let (saved, log) = progress::Log::replay(&fs::read(&path).expect("read log"));
        fs::write(&path, format!("{}\n", json!({"kind":"snapshot","schema":2,"id":log.id(),"state":saved.expect("saved state")}))).expect("compact log");
        let records = records_after(dir.path(), 1).expect("read compacted log");
        assert!(records.compacted);
        assert_eq!(records.records[0]["type"], "state_changed");
    }

    #[test]
    fn headless_route_appends_part_diffs_and_done_before_activity_finished_even_on_error() {
        let dir = project();
        let fp = "f".repeat(64);
        // Simulate a failing analyse after a rebuilt input whose snapshot creation failed (so no
        // child spawn needed, testing the exact ordering and error path in headless::record_with_feed).
        let outcome = record_with_feed(dir.path(), "analyse", &json!({}), None, |feed| {
            let feed = feed.expect("headless feed");
            feed.published(super::super::part_diff::Publication {
                target: "rebuilt_input".to_owned(),
                fingerprint: fp.clone(),
                snapshot: None,
                reason: Some("simulated snapshot error".to_owned()),
            });
            feed.finish_comparisons();
            Outcome {
                value: json!({"error": {"kind": "script", "message": "analyse failed"}}),
                error: true,
                images: vec![],
            }
        });
        assert!(outcome.error);
        let read = records_after(dir.path(), 0).expect("read log");
        let kinds: Vec<_> = read
            .records
            .iter()
            .map(|r| r["type"].as_str().expect("kind"))
            .collect();
        let diff_idx = kinds
            .iter()
            .position(|&k| k == "part_diff")
            .expect("part_diff logged");
        let done_idx = kinds
            .iter()
            .position(|&k| k == "part_diff_done")
            .expect("part_diff_done logged");
        let fin_idx = kinds
            .iter()
            .position(|&k| k == "activity_finished")
            .expect("activity_finished logged");
        assert!(diff_idx < done_idx && done_idx < fin_idx, "{kinds:?}");
    }

    #[test]
    fn build_during_another_commands_send_is_recorded_without_live_lock_contention() {
        let dir = project();
        let page_lock_dir = dir.path().join(".golf/page");
        fs::create_dir_all(&page_lock_dir).expect("page dir");
        let page_lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(page_lock_dir.join(".page.lock"))
            .expect("page lock");
        page_lock.lock().expect("hold page lock as send does");
        // A headless build running concurrently with a send records cleanly with no warning
        // because sends never take `.live.lock` or run comparisons.
        let outcome = record(dir.path(), "build", &json!({}), None, ok);
        assert!(
            outcome.value["live_warning"].is_null(),
            "unexpected warning: {}",
            outcome.value
        );
        drop(page_lock);
        let read = records_after(dir.path(), 0).expect("read log");
        let kinds: Vec<_> = read
            .records
            .iter()
            .map(|r| r["type"].as_str().expect("kind"))
            .collect();
        assert!(kinds.contains(&"activity_started"), "{kinds:?}");
        assert!(kinds.contains(&"activity_finished"), "{kinds:?}");
    }
}
