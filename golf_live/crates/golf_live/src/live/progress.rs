/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::VecDeque;
use std::fs;
use std::io::Seek;
use std::io::SeekFrom;
use std::io::Write;
use std::io::{self};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use super::Activity;
use super::Saved;
use super::Thread;
use super::wake;
use crate::folder::Folder;

fn apply(state: &mut Saved, kind: &str, data: Value) -> io::Result<()> {
    let field = |name: &str| -> io::Result<Value> {
        data.get(name)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("missing {name}")))
    };
    let thread = || -> io::Result<usize> { Ok(serde_json::from_value(field("thread")?)?) };
    match kind {
        "state_changed" => {
            *state = serde_json::from_value(data)?;
        }
        "thread_opened" | "thread_updated" | "thread_closed" => {
            let item: Thread = serde_json::from_value(data)?;
            if let Some(existing) = state.threads.iter_mut().find(|t| t.id == item.id) {
                *existing = item;
            } else {
                state.threads.push(item);
            }
        }
        "note_added" | "activity_started" | "activity_finished" | "activity_updated" => {
            let id = thread()?;
            let mut item: Activity = serde_json::from_value(field("activity")?)?;
            if item.finished.is_some() {
                item.phase = None;
            }
            let target = state
                .threads
                .iter_mut()
                .find(|t| t.id == id)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unknown thread"))?;
            if let Some(existing) = target.activity.iter_mut().find(|a| a.id == item.id) {
                *existing = item;
            } else {
                target.activity.push(item);
            }
        }
        "activity_phase" => {
            let id = thread()?;
            let activity: usize = serde_json::from_value(field("activity")?)?;
            let phase: String = serde_json::from_value(field("phase")?)?;
            if let Some(item) = state.threads.iter_mut().find(|t| t.id == id).and_then(|t| {
                t.activity
                    .iter_mut()
                    .find(|a| a.id == activity && a.finished.is_none())
            }) {
                item.phase = Some(phase);
            }
        }
        "question_answered" => {
            let id = thread()?;
            let index: usize = serde_json::from_value(field("question")?)?;
            let answer: String = serde_json::from_value(field("answer")?)?;
            let question = state
                .threads
                .iter_mut()
                .find(|t| t.id == id)
                .and_then(|t| t.questions.get_mut(index))
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unknown question"))?;
            question.answer = Some(answer);
        }
        "agent_event_changed" => {
            let item: wake::PageEvent = serde_json::from_value(data)?;
            if let Some(existing) = state.events.iter_mut().find(|e| e.id == item.id) {
                *existing = item;
            } else {
                state.events.push(item);
            }
        }
        "agent_status" => {
            state.confirmed = serde_json::from_value(field("confirmed")?)?;
        }
        "content_posted" => {
            let name: String = serde_json::from_value(field("name")?)?;
            state.posts.retain(|post| post["name"] != name);
            if data["cleared"] != true {
                state.posts.push(data);
            }
        }
        "version_changed" => {}
        "viewer_status" | "validation_result" | "warning" | "failure" => {}
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unknown progress event",
            ));
        }
    }
    Ok(())
}

pub(super) fn activity(
    kind: &'static str,
    thread: usize,
    item: &Activity,
) -> (&'static str, Value) {
    (kind, json!({"thread":thread,"activity":item}))
}

pub(super) fn outcome_events(thread: usize, item: &Activity) -> Vec<(&'static str, Value)> {
    let mut events = Vec::new();
    let Some(result) = item.result.as_ref() else {
        return events;
    };
    if item.error {
        events.push(("failure", json!({"thread":thread,"activity":item.id,
            "kind":result["error"]["kind"],"message":result["error"]["message"].as_str().unwrap_or("").chars().take(400).collect::<String>()})));
    }
    for check in result["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(result["results"].as_array().into_iter().flatten())
        .take(64)
    {
        events.push((
            "validation_result",
            json!({"thread":thread,"activity":item.id,
            "passed":check["passed"],"check":check["name"].as_str().unwrap_or("").chars().take(120).collect::<String>()}),
        ));
    }
    if result.get("passed").is_some() || result.get("valid").is_some() {
        events.push((
            "validation_result",
            json!({"thread":thread,"activity":item.id,
            "passed":result["passed"],"valid":result["valid"]}),
        ));
    }
    for warning in result["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            result["results"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|r| r["warnings"].as_array().into_iter().flatten()),
        )
        .take(64)
    {
        events.push((
            "warning",
            json!({"thread":thread,"activity":item.id,
            "message":warning.as_str().unwrap_or("").chars().take(400).collect::<String>()}),
        ));
    }
    events
}

pub(super) fn changed_events(before: &Saved, after: &Saved) -> Vec<(&'static str, Value)> {
    let mut events = Vec::new();
    for item in &after.events {
        if before
            .events
            .iter()
            .find(|e| e.id == item.id)
            .is_none_or(|old| serde_json::to_value(old).ok() != serde_json::to_value(item).ok())
        {
            events.push(("agent_event_changed", json!(item)));
        }
    }
    if serde_json::to_value(&before.confirmed).ok() != serde_json::to_value(&after.confirmed).ok() {
        events.push(("agent_status", json!({"confirmed":after.confirmed})));
    }
    events
}

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RECORDS: u64 = 2000;
const HISTORY_EVENTS: usize = 256;
const HISTORY_BYTES: usize = 1024 * 1024;

#[derive(Default)]
pub(super) struct Log {
    id: u64,
    records: u64,
    bytes: u64,
    history: VecDeque<(u64, String)>,
    history_bytes: usize,
    file: Option<fs::File>,
    folder: Option<Folder>,
    pub(super) notice: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Record {
    Snapshot {
        schema: u8,
        id: u64,
        state: Saved,
    },
    Event {
        schema: u8,
        id: u64,
        at: u64,
        #[serde(rename = "type")]
        event_type: String,
        data: Value,
    },
}

impl Log {
    pub(super) fn records_after(path: &Path, after: u64) -> io::Result<super::headless::Records> {
        let bytes = match Self::read(path) {
            Ok((bytes, _)) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        let (saved, log) = Self::replay(&bytes);
        let last = log.id();
        let mut records = Vec::new();
        let mut oldest = None;
        for line in bytes.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
            let Ok(record) = serde_json::from_slice::<Record>(line) else {
                continue;
            };
            match record {
                Record::Snapshot { id, .. } => {
                    oldest.get_or_insert(id);
                }
                Record::Event {
                    id,
                    at,
                    event_type,
                    data,
                    ..
                } if id <= last && id > after => {
                    oldest.get_or_insert(id);
                    if let Some(value) =
                        super::site_push::site_record(&super::site_push::ProgressEvent {
                            id,
                            at,
                            kind: event_type,
                            data,
                        })
                    {
                        records.push(value);
                    }
                }
                _ => {}
            }
        }
        let compacted = after < oldest.unwrap_or(0) && oldest.unwrap_or(0) > 1 && last > after;
        if compacted {
            records.clear();
            if let Some(saved) = saved {
                records.push(
                    json!({"schema":1,"type":"state_changed","at":super::wake::now_ms()/1000,
                    "data":{"threads":saved.threads,"progress_id":last}}),
                );
                records.extend(saved.posts.into_iter().map(|post| json!({
                    "schema":1,"type":"content_posted","at":super::wake::now_ms()/1000,"data":post
                })));
            }
        }
        Ok(super::headless::Records {
            records,
            last,
            compacted,
        })
    }

    pub(super) fn read(path: &Path) -> io::Result<(Vec<u8>, Folder)> {
        let folder = Folder::open(
            path.parent()
                .ok_or_else(|| io::Error::other("log has no parent"))?,
        )?;
        let bytes = folder.read_file("live.jsonl")?;
        Ok((bytes, folder))
    }

    pub(super) fn set_folder(&mut self, folder: Folder) {
        self.folder = Some(folder);
    }

    fn folder(&mut self, path: &Path) -> io::Result<&Folder> {
        if self.folder.is_none() {
            self.folder = Some(Folder::open(
                path.parent()
                    .ok_or_else(|| io::Error::other("log has no parent"))?,
            )?);
        }
        self.folder
            .as_ref()
            .ok_or_else(|| io::Error::other("log folder missing"))
    }

    pub(super) fn id(&self) -> u64 {
        self.id
    }

    pub(super) fn later(&self, cursor: u64) -> Option<Vec<(u64, String)>> {
        if cursor > self.id || cursor < self.history.front().map_or(self.id, |(id, _)| id - 1) {
            return None;
        }
        Some(
            self.history
                .iter()
                .filter(|(id, _)| *id > cursor)
                .take(32)
                .cloned()
                .collect(),
        )
    }

    pub(super) fn replay(bytes: &[u8]) -> (Option<Saved>, Self) {
        let mut log = Self::default();
        let mut saved = None;
        let mut lines = bytes.split(|b| *b == b'\n').peekable();
        let mut line_number = 0;
        while let Some(line) = lines.next() {
            line_number += 1;
            if line.is_empty() {
                if lines.peek().is_some() {
                    log.bytes += 1;
                }
                continue;
            }
            if lines.peek().is_none() && !bytes.ends_with(b"\n") {
                break;
            }
            let read = (|| -> io::Result<()> {
                if let Ok(record) = serde_json::from_slice::<Record>(line) {
                    match record {
                        Record::Snapshot {
                            schema: 1,
                            id,
                            state,
                        } => {
                            if id < log.id || state.progress_id != Some(id) {
                                return Err(io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    "invalid checkpoint id",
                                ));
                            }
                            log.id = id;
                            saved = Some(state);
                        }
                        Record::Event {
                            schema: 1,
                            id,
                            event_type,
                            data,
                            ..
                        } => {
                            if id
                                != log.id.checked_add(1).ok_or_else(|| {
                                    io::Error::new(
                                        io::ErrorKind::InvalidData,
                                        "progress id overflow",
                                    )
                                })?
                            {
                                return Err(io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    "progress id gap",
                                ));
                            }
                            let next = saved.as_mut().ok_or_else(|| {
                                io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    "event before checkpoint",
                                )
                            })?;
                            apply(next, &event_type, data)?;
                            next.progress_id = Some(id);
                            log.id = id;
                        }
                        _ => {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "unknown progress schema",
                            ));
                        }
                    }
                } else if let Ok(mut old) = serde_json::from_slice::<Saved>(line) {
                    if saved
                        .as_ref()
                        .is_some_and(|s: &Saved| s.progress_id.is_some())
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "legacy record after progress records",
                        ));
                    }
                    old.progress_id = None;
                    saved = Some(old);
                } else if let Ok(threads) = serde_json::from_slice::<Vec<Thread>>(line) {
                    if saved
                        .as_ref()
                        .is_some_and(|s: &Saved| s.progress_id.is_some())
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "legacy record after progress records",
                        ));
                    }
                    saved = Some(Saved {
                        threads,
                        posts: Vec::new(),
                        events: Vec::new(),
                        confirmed: Vec::new(),
                        progress_id: None,
                    });
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid progress record",
                    ));
                }
                log.records += 1;
                log.bytes += (line.len() + 1) as u64;
                Ok(())
            })();
            if let Err(error) = read {
                eprintln!("live.jsonl line {line_number}: {error}; replay stopped");
                break;
            }
        }
        (saved, log)
    }

    pub(super) fn unreadable_tail(&mut self, path: &Path, bytes: &[u8]) -> io::Result<bool> {
        if self.bytes as usize == bytes.len() {
            return Ok(false);
        }
        let suffix = super::wake::now_ms();
        let mut index = 0;
        loop {
            let name = format!("live.jsonl.{suffix}.{index}.set-aside");
            let folder = self.folder(path)?;
            match folder.rename_new("live.jsonl", &name) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    index += 1;
                    continue;
                }
                Err(error) => return Err(error),
            }
            folder.sync()?;
            let aside = folder.path(&name);
            self.notice = Some(format!(
                "Unreadable progress records preserved in {}",
                aside.display()
            ));
            self.bytes = 0;
            self.records = 0;
            self.file = None;
            return Ok(true);
        }
    }

    pub(super) fn append(
        &mut self,
        path: &Path,
        events: Vec<(&'static str, Value)>,
        state: Saved,
    ) -> io::Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let mut lines = Vec::new();
        let mut id = self.id;
        for (event_type, data) in events {
            id = id.checked_add(1).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "progress id overflow")
            })?;
            serde_json::to_writer(
                &mut lines,
                &Record::Event {
                    schema: 1,
                    id,
                    at: super::wake::now_ms(),
                    event_type: event_type.to_owned(),
                    data,
                },
            )?;
            lines.push(b'\n');
        }
        let count = id - self.id;
        let mut snapshot = state;
        snapshot.progress_id = Some(id);
        let mut compacted = serde_json::to_vec(&Record::Snapshot {
            schema: 1,
            id,
            state: snapshot,
        })?;
        compacted.push(b'\n');
        self.write(path, &lines, id, count, &compacted)?;
        for (offset, line) in lines
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .enumerate()
        {
            let text = String::from_utf8(line.to_vec())
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            self.history_bytes += text.len();
            self.history
                .push_back((id - count + offset as u64 + 1, text));
            while self.history.len() > HISTORY_EVENTS || self.history_bytes > HISTORY_BYTES {
                if let Some((_, old)) = self.history.pop_front() {
                    self.history_bytes -= old.len();
                }
            }
        }
        Ok(())
    }

    pub(super) fn checkpoint(&mut self, path: &Path, mut state: Saved) -> io::Result<()> {
        let id = self
            .id
            .checked_add(1)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "progress id overflow"))?;
        state.progress_id = Some(id);
        let mut line = serde_json::to_vec(&Record::Snapshot {
            schema: 1,
            id,
            state,
        })?;
        line.push(b'\n');
        self.write(path, &line, id, 1, &line.clone())
    }

    fn write(
        &mut self,
        path: &Path,
        lines: &[u8],
        id: u64,
        count: u64,
        compacted: &[u8],
    ) -> io::Result<()> {
        if self.file.is_none() {
            self.file = Some(self.folder(path)?.open_file("live.jsonl", true)?);
        }
        let status = self.folder(path)?.status("live.jsonl")?;
        let opened = self
            .file
            .as_ref()
            .ok_or_else(|| io::Error::other("log handle missing"))?
            .metadata()?;
        #[cfg(unix)]
        let changed = status.identity != (opened.dev(), opened.ino());
        #[cfg(not(unix))]
        let changed = status.length != opened.len();
        if !status.regular || !opened.is_file() || changed {
            let suffix = super::wake::now_ms();
            let mut index = 0;
            let aside = loop {
                let name = format!("live.jsonl.{suffix}.{index}.replaced.set-aside");
                if status.symlink {
                    self.folder(path)?.remove("live.jsonl")?;
                } else {
                    match self.folder(path)?.rename_new("live.jsonl", &name) {
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                            index += 1;
                            continue;
                        }
                        result => result?,
                    }
                }
                break self.folder(path)?.path(&name);
            };
            self.file = Some(self.folder(path)?.create_file("live.jsonl")?);
            self.notice = Some(format!(
                "live.jsonl was replaced; old path set aside at {}",
                aside.display()
            ));
            eprintln!("golf live: {}", self.notice.as_deref().unwrap_or_default());
            let mut checkpoint: Record =
                serde_json::from_slice(compacted.strip_suffix(b"\n").unwrap_or(compacted))?;
            if let Record::Snapshot {
                id: checkpoint_id,
                state,
                ..
            } = &mut checkpoint
            {
                *checkpoint_id = self.id;
                state.progress_id = Some(self.id);
            }
            let mut prefix = serde_json::to_vec(&checkpoint)?;
            prefix.push(b'\n');
            let file = self
                .file
                .as_mut()
                .ok_or_else(|| io::Error::other("log handle missing"))?;
            file.write_all(&prefix)?;
            file.sync_all()?;
            self.bytes = prefix.len() as u64;
            self.records = 1;
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("log handle missing"))?;
        let original = file.metadata()?.len();
        if self.bytes == 0 && self.records == 0 && self.id == 0 && original != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "existing progress log was not loaded",
            ));
        }
        if original > self.bytes {
            return Err(io::Error::other(
                "live.jsonl has an unreadable tail; restart to set it aside",
            ));
        }
        if original != self.bytes && !(self.bytes == 0 && self.records == 0 && self.id == 0) {
            return Err(io::Error::other("live.jsonl changed while open"));
        }
        file.seek(SeekFrom::End(0))?;
        if let Err(error) = file.write_all(lines).and_then(|()| file.sync_data()) {
            let _ = file.set_len(self.bytes);
            return Err(error);
        }
        self.id = id;
        self.records += count;
        self.bytes += lines.len() as u64;
        if (self.bytes >= MAX_BYTES || self.records >= MAX_RECORDS)
            && let Err(error) = self.compact(path, compacted)
        {
            eprintln!("live.jsonl compaction failed: {error}");
        }
        Ok(())
    }

    fn compact(&mut self, path: &Path, checkpoint: &[u8]) -> io::Result<()> {
        self.compact_with_sync(path, checkpoint, Folder::sync)
    }

    fn compact_with_sync(
        &mut self,
        path: &Path,
        checkpoint: &[u8],
        sync: impl FnOnce(&Folder) -> io::Result<()>,
    ) -> io::Result<()> {
        let folder = self.folder(path)?;
        let temp = format!(".live-{}.tmp", super::http::random_hex(8));
        if let Err(error) = folder
            .write_temp(&temp, checkpoint)
            .and_then(|()| folder.rename(&temp, "live.jsonl"))
        {
            let _ = folder.remove(&temp);
            return Err(error);
        }
        self.file = None;
        self.bytes = checkpoint.len() as u64;
        self.records = 1;
        sync(self.folder(path)?)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[cfg(unix)]
    #[test]
    fn linked_output_folder_keeps_log_in_the_target() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let target = dir.path().join("target");
        fs::create_dir(&target).expect("create output target");
        let out = dir.path().join(".golf/live");
        fs::create_dir(dir.path().join(".golf")).expect("create local state directory");
        std::os::unix::fs::symlink(&target, &out).expect("link output folder");
        let path = out.join("live.jsonl");
        let mut log = Log::default();
        log.checkpoint(&path, saved())
            .expect("write through linked folder");
        let (bytes, _) = Log::read(&path).expect("read through linked folder");
        assert_eq!(
            bytes,
            fs::read(target.join("live.jsonl")).expect("read target log")
        );
        fs::create_dir(target.join("inputs")).expect("create inputs");
        assert!(
            Folder::open(&out)
                .expect("open linked output")
                .child("inputs")
                .is_ok()
        );
        std::os::unix::fs::symlink(&target, target.join("linked-inputs"))
            .expect("link child folder");
        assert!(
            Folder::open(&out)
                .expect("open linked output")
                .child("linked-inputs")
                .is_err()
        );
    }

    #[test]
    fn failed_folder_sync_after_compaction_keeps_the_new_log_openable() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        log.checkpoint(&path, saved()).expect("first checkpoint");
        let checkpoint = fs::read(&path).expect("read checkpoint");
        let error = log
            .compact_with_sync(&path, &checkpoint, |_| Err(io::Error::other("sync failed")))
            .expect_err("report failed folder sync");
        assert_eq!(error.to_string(), "sync failed");
        assert_eq!(log.bytes, checkpoint.len() as u64);
        assert!(log.file.is_none());
        log.checkpoint(&path, saved())
            .expect("append to compacted log");
        assert_eq!(log.notice, None);
        assert_eq!(
            Log::read(&path).expect("read compacted log").0,
            fs::read(&path).expect("read log")
        );
    }

    #[cfg(unix)]
    #[test]
    fn log_compaction_and_reopen_stay_in_the_open_folder() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let out = dir.path().join("out");
        fs::create_dir(&out).expect("create log folder");
        let path = out.join("live.jsonl");
        let mut log = Log::default();
        log.checkpoint(&path, saved()).expect("first checkpoint");
        let moved = dir.path().join("moved");
        fs::rename(&out, &moved).expect("move opened log folder");
        let replacement = dir.path().join("replacement");
        fs::create_dir(&replacement).expect("create replacement folder");
        std::os::unix::fs::symlink(&replacement, &out).expect("replace with link");
        log.records = MAX_RECORDS;
        log.checkpoint(&path, saved())
            .expect("compact using open folder");
        log.checkpoint(&path, saved())
            .expect("reopen using same folder");
        assert_eq!(
            Log::replay(&fs::read(moved.join("live.jsonl")).expect("read original log"))
                .1
                .id(),
            3
        );
        assert!(!replacement.join("live.jsonl").exists());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_log_is_moved_aside_in_its_open_folder() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let out = dir.path().join("out");
        fs::create_dir(&out).expect("create log folder");
        let path = out.join("live.jsonl");
        fs::write(&path, b"broken\n").expect("write unreadable log");
        let (text, folder) = Log::read(&path).expect("read from folder");
        fs::rename(&out, dir.path().join("moved")).expect("move opened folder");
        let replacement = dir.path().join("replacement");
        fs::create_dir(&replacement).expect("create replacement folder");
        std::os::unix::fs::symlink(&replacement, &out).expect("replace with link");
        assert_eq!(
            folder
                .read_file("live.jsonl")
                .expect("read from original folder"),
            text
        );
        let (_, mut log) = Log::replay(&text);
        log.set_folder(folder);
        assert!(
            log.unreadable_tail(&path, &text)
                .expect("set aside unreadable log")
        );
        assert!(!replacement.join("live.jsonl").exists());
        assert_eq!(
            fs::read_dir(&replacement)
                .expect("list replacement")
                .count(),
            0
        );
        assert_eq!(
            fs::read_dir(dir.path().join("moved"))
                .expect("list moved")
                .count(),
            1
        );
    }

    fn saved() -> Saved {
        Saved {
            threads: Vec::new(),
            posts: Vec::new(),
            events: Vec::new(),
            confirmed: Vec::new(),
            progress_id: None,
        }
    }

    #[test]
    fn posts_survive_checkpoint_and_compaction() {
        let dir = tempfile::tempdir().expect("log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        log.checkpoint(&path, saved()).expect("checkpoint");
        let data = json!({"name":"findings","value":{"ready":true}});
        let mut state = saved();
        apply(&mut state, "content_posted", data.clone()).expect("apply post");
        log.append(&path, vec![("content_posted", data)], state.clone())
            .expect("append post");
        log.checkpoint(&path, state.clone())
            .expect("checkpoint with post");
        log.compact(
            &path,
            &fs::read(&path)
                .expect("read log")
                .rsplit(|b| *b == b'\n')
                .find(|b| !b.is_empty())
                .expect("last checkpoint")
                .iter()
                .copied()
                .chain(*b"\n")
                .collect::<Vec<_>>(),
        )
        .expect("compact");
        let (replayed, _) = Log::replay(&fs::read(&path).expect("read compacted log"));
        assert_eq!(replayed.expect("replayed state").posts, state.posts);
    }

    #[test]
    fn bounded_history_resets_old_and_future_cursors() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        log.checkpoint(&path, saved()).expect("checkpoint");
        assert!(log.later(0).is_none());
        assert_eq!(log.later(1).expect("current cursor"), Vec::new());
        for _ in 0..257 {
            log.append(
                &path,
                vec![("viewer_status", json!({"viewer_connected":true}))],
                saved(),
            )
            .expect("append status");
        }
        assert!(log.later(1).is_none());
        assert_eq!(log.later(2).expect("oldest retained cursor")[0].0, 3);
        assert_eq!(log.later(257).expect("latest earlier cursor")[0].0, 258);
        assert_eq!(log.later(258).expect("current cursor"), Vec::new());
        assert!(log.later(259).is_none());
        let (_, replayed) = Log::replay(&fs::read(&path).expect("read log"));
        assert!(replayed.later(257).is_none());
        assert_eq!(replayed.later(258).expect("restart cursor"), Vec::new());
    }

    #[test]
    fn reads_rc25_threads_and_pr181_saved() {
        let legacy = b"[]\n{\"threads\":[],\"events\":[],\"confirmed\":[]}\n";
        let (state, log) = Log::replay(legacy);
        assert_eq!(log.id(), 0);
        assert_eq!(state.expect("legacy snapshots are read").threads.len(), 0);
        let (state, log) = Log::replay(b"[]\n");
        assert_eq!(log.id(), 0);
        assert_eq!(state.expect("bare threads are read").events.len(), 0);
    }

    #[test]
    fn truncated_tail_and_middle_fault_stop_at_last_contiguous_record() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        log.checkpoint(&path, saved()).expect("first checkpoint");
        let first = fs::read(&path).expect("checkpoint on disk");
        let mut truncated = first.clone();
        truncated.extend_from_slice(b"{\"schema\":1,\"kind\":\"snapshot\"");
        let (state, replay) = Log::replay(&truncated);
        assert_eq!(replay.id(), 1);
        assert_eq!(
            state.expect("first checkpoint survives").progress_id,
            Some(1)
        );
        let gap = format!(
            "{}{}\n",
            String::from_utf8(first.clone()).expect("utf8 log"),
            json!({"schema":1,"kind":"event","id":3,"at":42,"type":"state_changed","data":saved()})
        );
        let (state, replay) = Log::replay(gap.as_bytes());
        assert_eq!(replay.id(), 1);
        assert_eq!(state.expect("gap keeps first state").progress_id, Some(1));
        let middle = format!(
            "{}broken\n{}",
            String::from_utf8(first).expect("utf8 log"),
            json!({"schema":1,"kind":"event","id":2,"at":42,"type":"state_changed","data":saved()})
        );
        let (state, replay) = Log::replay(format!("{middle}\n").as_bytes());
        assert_eq!(replay.id(), 1);
        assert_eq!(state.expect("fault keeps first state").progress_id, Some(1));
    }

    #[test]
    fn restart_continues_ids_and_replays_events() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        log.checkpoint(&path, saved()).expect("first checkpoint");
        let event =
            json!({"schema":1,"kind":"event","id":2,"at":42,"type":"state_changed","data":saved()});
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open log")
            .write_all(format!("{event}\n").as_bytes())
            .expect("write event");
        let (state, mut restarted) = Log::replay(&fs::read(&path).expect("read log"));
        assert_eq!(state.expect("event applied").progress_id, Some(2));
        restarted
            .checkpoint(&path, saved())
            .expect("checkpoint after restart");
        assert_eq!(restarted.id(), 3);
        assert_eq!(
            Log::replay(&fs::read(&path).expect("read after restart"))
                .1
                .id(),
            3
        );
    }

    #[test]
    fn each_change_replays_and_repeated_entities_replace_by_id() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        let thread: Thread = serde_json::from_value(json!({
            "id":0,"title":null,"history_summary":null,"message":"work","links":{},
            "closing_links":{},"started":1,"closed":null,"version":null,
            "presentation":null,"summary":null,"closing_presentation":null,"closing_version":null,
            "questions":[{"title":null,"text":"Keep it?","presentation":null}],"activity":[]
        }))
        .expect("test thread");
        let mut expected = saved();
        log.checkpoint(&path, expected.clone())
            .expect("initial checkpoint");
        let started: Activity = serde_json::from_value(json!({
            "id":0,"tool":"run","started":2,"finished":null,"version":null,
            "arguments":{},"result":null,"error":false,"presentation":{}
        }))
        .expect("unfinished activity");
        let mut finished = started.clone();
        finished.finished = Some(3);
        finished.result = Some(json!({"version":1,"passed":false,"warnings":["source changed"]}));
        let note: Activity = serde_json::from_value(json!({
            "id":1,"tool":"note","started":3,"finished":3,"version":1,
            "arguments":{"message":"progress"},"result":null,"error":false,"presentation":{}
        }))
        .expect("progress note");
        let mut renamed = thread.clone();
        renamed.title = Some("Plate".into());
        let mut closed = renamed.clone();
        closed.activity = vec![finished.clone(), note.clone()];
        closed.closed = Some(4);
        closed.summary = Some("done".into());
        closed.questions[0].answer = Some("yes".into());
        let page_event: wake::PageEvent = serde_json::from_value(json!({
            "id":"ev-1","kind":"answer","text":"yes","session":null,"sent":5,
            "delivered":6,"taken":true,"route":"claude-hook","error":null,"reply":null
        }))
        .expect("page event");
        let mut updated = page_event.clone();
        updated.reply = Some(wake::Reply {
            text: "received".into(),
            at: 7,
            session: None,
        });
        let mut events = vec![
            ("thread_opened", json!(thread)),
            activity("activity_started", 0, &started),
            activity("activity_started", 0, &started),
            activity("activity_finished", 0, &finished),
            activity("activity_updated", 0, &finished),
            activity("note_added", 0, &note),
            ("thread_updated", json!(renamed)),
            ("thread_closed", json!(closed)),
            (
                "question_answered",
                json!({"thread":0,"question":0,"answer":"yes"}),
            ),
            ("agent_event_changed", json!(page_event)),
            ("agent_event_changed", json!(updated)),
            (
                "agent_status",
                json!({"agent":{"attached":true},"confirmed":[]}),
            ),
            ("viewer_status", json!({"viewer_connected":true})),
            ("version_changed", json!({"version":1})),
        ];
        let details = outcome_events(0, &finished);
        assert_eq!(
            details.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
            ["validation_result", "warning"]
        );
        events.extend(details);
        for (kind, data) in &events {
            apply(&mut expected, kind, data.clone()).expect("change applies");
        }
        log.append(&path, events, expected.clone())
            .expect("append changes");
        let text = fs::read_to_string(&path).expect("read progress log");
        assert!(!text.contains("\"code\""), "delivery codes stay private");
        let (restored, restarted) = Log::replay(text.as_bytes());
        assert_eq!(restarted.id(), log.id());
        expected.progress_id = Some(log.id());
        assert_eq!(json!(restored.expect("replayed state")), json!(expected));
        assert_eq!(expected.threads[0].activity.len(), 2);
        assert_eq!(expected.events.len(), 1);
    }

    #[test]
    fn phases_replay_only_for_unfinished_known_activities_with_contiguous_ids() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        let mut state = saved();
        let thread: Thread = serde_json::from_value(json!({
            "id":0,"title":null,"history_summary":null,"message":"work","links":{},
            "closing_links":{},"started":1,"closed":null,"version":null,
            "presentation":null,"summary":null,"closing_presentation":null,"closing_version":null,
            "questions":[],"activity":[]
        }))
        .expect("test thread");
        let started: Activity = serde_json::from_value(json!({
            "id":0,"tool":"run","started":2,"finished":null,"version":null,
            "arguments":{},"result":null,"error":false,"presentation":{}
        }))
        .expect("test activity");
        log.checkpoint(&path, state.clone()).expect("checkpoint");
        let events = vec![
            ("thread_opened", json!(thread)),
            activity("activity_started", 0, &started),
            (
                "activity_phase",
                json!({"thread":0,"activity":0,"phase":"loading"}),
            ),
            (
                "activity_phase",
                json!({"thread":9,"activity":0,"phase":"ignored"}),
            ),
            (
                "activity_phase",
                json!({"thread":0,"activity":9,"phase":"ignored"}),
            ),
            (
                "activity_phase",
                json!({"thread":0,"activity":0,"phase":"running"}),
            ),
        ];
        for (kind, data) in &events {
            apply(&mut state, kind, data.clone()).expect("apply event");
        }
        log.append(&path, events, state.clone())
            .expect("append phases");
        let (restored, replayed) = Log::replay(&fs::read(&path).expect("read log"));
        assert_eq!(replayed.id(), 7);
        assert_eq!(
            restored.expect("replayed phases").threads[0].activity[0]
                .phase
                .as_deref(),
            Some("running")
        );

        let mut finished = started.clone();
        finished.finished = Some(3);
        let events = vec![
            activity("activity_finished", 0, &finished),
            (
                "activity_phase",
                json!({"thread":0,"activity":0,"phase":"late"}),
            ),
        ];
        for (kind, data) in &events {
            apply(&mut state, kind, data.clone()).expect("apply finished event");
        }
        log.append(&path, events, state).expect("append finish");
        let (restored, replayed) = Log::replay(&fs::read(&path).expect("read finished log"));
        assert_eq!(replayed.id(), 9);
        assert_eq!(
            restored.expect("replayed finish").threads[0].activity[0].phase,
            None
        );
    }

    #[test]
    fn failed_checks_are_not_reported_as_tool_failures() {
        let mut item: Activity = serde_json::from_value(json!({
            "id":0,"tool":"test","started":1,"finished":2,"version":1,
            "arguments":{},"result":{"passed":false,"results":[{"passed":false,
                "warnings":["source changed"]}]},"error":false,"presentation":{}
        }))
        .expect("test outcome");
        let events = outcome_events(0, &item);
        assert_eq!(
            events.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
            ["validation_result", "validation_result", "warning"]
        );
        assert_eq!(events[2].1["message"], "source changed");
        item.error = true;
        item.result = Some(json!({"error":{"kind":"crashed","message":"worker stopped"}}));
        let events = outcome_events(0, &item);
        assert_eq!(
            events,
            vec![(
                "failure",
                json!({"thread":0,"activity":0,
            "kind":"crashed","message":"worker stopped"})
            )]
        );
    }

    #[test]
    fn legacy_append_after_new_records_is_preserved() {
        let dir = tempfile::tempdir().expect("log directory");
        let path = dir.path().join("live.jsonl");
        let mut first = Log::default();
        first.checkpoint(&path, saved()).expect("new checkpoint");
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("old reader opens log")
            .write_all(b"{\"threads\":[],\"events\":[],\"confirmed\":[]}\n")
            .expect("old reader appends legacy state");
        let bytes = fs::read(&path).expect("log with legacy tail");
        let (state, mut resumed) = Log::replay(&bytes);
        assert!(
            resumed
                .unreadable_tail(&path, &bytes)
                .expect("set aside tail")
        );
        let aside = fs::read_dir(dir.path())
            .expect("list log directory")
            .map(|entry| entry.expect("directory entry").path())
            .find(|entry| entry.to_string_lossy().ends_with(".set-aside"))
            .expect("old records retained");
        assert_eq!(fs::read(&aside).expect("old bytes"), bytes);
        resumed
            .checkpoint(&path, state.expect("new state survives"))
            .expect("fresh checkpoint");
        resumed
            .append(&path, vec![("viewer_status", json!({}))], saved())
            .expect("new append");
        assert_eq!(Log::replay(&fs::read(&path).expect("new log")).1.id(), 3);
        assert!(
            resumed
                .notice
                .as_deref()
                .expect("warning")
                .contains("set-aside")
        );
    }

    #[cfg(unix)]
    #[test]
    fn replacing_open_log_with_link_never_writes_or_truncates_target() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("log directory");
        let path = dir.path().join("live.jsonl");
        let outside = dir.path().join("outside");
        fs::write(&outside, b"keep these bytes").expect("outside file");
        let mut log = Log::default();
        log.checkpoint(&path, saved()).expect("checkpoint");
        fs::remove_file(&path).expect("replace log");
        symlink(&outside, &path).expect("link log");
        log.append(&path, vec![("viewer_status", json!({}))], saved())
            .expect("fresh log");
        assert_eq!(
            fs::read(&outside).expect("outside unchanged"),
            b"keep these bytes"
        );
        assert!(
            !fs::symlink_metadata(&path)
                .expect("new log")
                .file_type()
                .is_symlink()
        );
        assert_eq!(Log::replay(&fs::read(&path).expect("new log")).1.id(), 2);
    }

    #[test]
    fn compaction_replaces_file_without_resetting_id() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        log.checkpoint(&path, saved()).expect("first checkpoint");
        log.records = MAX_RECORDS - 1;
        log.checkpoint(&path, saved())
            .expect("compacted checkpoint");
        assert_eq!(log.id(), 2);
        assert_eq!(
            fs::read_to_string(&path)
                .expect("read compacted log")
                .lines()
                .count(),
            1
        );
        assert_eq!(
            Log::replay(&fs::read(&path).expect("read compacted log"))
                .1
                .id(),
            2
        );
    }
}
