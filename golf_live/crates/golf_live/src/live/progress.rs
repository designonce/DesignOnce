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
use super::TargetProgress;
use crate::folder::Folder;

/// The format of the records in `live.jsonl`. Format 2 keeps a flat list of commands; a log of
/// another format, such as format 1 with its threads, is refused.
const FORMAT: u8 = 2;
/// The format of the records pages read: the local server's event stream, a Site's records and an
/// artifact's documents. It is not the log's format: a page reads the same records whatever log
/// they came from.
pub(super) const PAGE_FORMAT: u8 = 1;

fn apply(state: &mut Saved, kind: &str, data: Value) -> io::Result<()> {
    let changes = changes_part(kind).then(|| data.clone());
    let field = |name: &str| -> io::Result<Value> {
        data.get(name)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("missing {name}")))
    };
    let id = || -> io::Result<usize> { Ok(serde_json::from_value(field("activity")?)?) };
    match kind {
        "state_changed" => {
            *state = serde_json::from_value(data)?;
        }
        "activity_started" | "activity_finished" | "activity_updated" => {
            let mut item: Activity = serde_json::from_value(field("activity")?)?;
            if item.finished.is_some() {
                item.phase = None;
            }
            let count = state.activities.len();
            match state.activities.get_mut(item.id) {
                Some(existing) => *existing = item,
                None if item.id == count => state.activities.push(item),
                None => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "an activity's id is not its place in the list",
                    ));
                }
            }
        }
        "activity_phase" => {
            let activity = id()?;
            let phase: String = serde_json::from_value(field("phase")?)?;
            if let Some(item) = state
                .activities
                .get_mut(activity)
                .filter(|a| a.finished.is_none())
            {
                item.phase = Some(phase);
            }
        }
        "activity_targets" => {
            // The targets of a run that changed: each replaces the one of its name.
            let activity = id()?;
            let targets: Vec<TargetProgress> = serde_json::from_value(field("targets")?)?;
            if let Some(item) = state
                .activities
                .get_mut(activity)
                .filter(|a| a.finished.is_none())
            {
                for target in targets {
                    match item.targets.iter_mut().find(|t| t.target == target.target) {
                        Some(existing) => *existing = target,
                        None => item.targets.push(target),
                    }
                }
            }
        }
        "exploration" => super::explore::retain(&mut state.exploration, data),
        "content_posted" => {
            let name: String = serde_json::from_value(field("name")?)?;
            state.posts.retain(|post| post["name"] != name);
            if data["cleared"] != true {
                state.posts.push(data);
            }
        }
        "part_shown" => {
            // The page shows the part while its command runs; the state keeps nothing of it.
            id()?;
            let _: String = serde_json::from_value(field("part")?)?;
            if data.get("blob").is_none() && data.get("skipped").is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a shown part has no blob",
                ));
            }
        }
        "part_change" => {
            // Legacy record from before `part_diff`: skipped so later activity and posts still load.
        }
        "part_diff" => {
            id()?;
            let _: String = serde_json::from_value(field("target")?)?;
            let _: String = serde_json::from_value(field("fingerprint")?)?;
            let _: String = serde_json::from_value(field("change")?)?;
        }
        "part_diff_done" => {
            id()?;
            let _: String = serde_json::from_value(field("target")?)?;
            let _: String = serde_json::from_value(field("fingerprint")?)?;
            let _: bool = serde_json::from_value(field("cut")?)?;
        }
        "query" => {
            // The page plays the query while its command runs; the state keeps nothing of it.
            id()?;
            let _: Option<String> = serde_json::from_value(field("part")?)?;
            let _: Vec<String> = serde_json::from_value(field("faces")?)?;
            let _: String = serde_json::from_value(field("call")?)?;
            let _: String = serde_json::from_value(field("line")?)?;
        }
        "model_state" => {
            // The page marks the model; the server keeps the latest of each, not the log's state.
            let _: String = serde_json::from_value(field("model")?)?;
            let state: String = serde_json::from_value(field("state")?)?;
            if !["current", "maybe_out_of_date", "out_of_date", "editing"].contains(&state.as_str())
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unknown model state",
                ));
            }
        }
        "viewer_status" | "validation_result" | "warning" | "failure" => {}
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown progress event {kind}"),
            ));
        }
    }
    if let Some(data) = changes {
        keep_part_diffs(
            &mut state.part_diffs,
            &mut state.part_diffs_done,
            kind,
            &data,
        );
    }
    Ok(())
}

/// The most `part_diff` records the state keeps; the oldest go first.
pub(super) const MAX_PART_DIFFS: usize = 4 * super::MAX_PARTS;

/// Whether a record of `kind` can change the `part_diff` records or done state kept in `Saved`.
fn changes_part(kind: &str) -> bool {
    matches!(
        kind,
        "part_diff"
            | "part_diff_done"
            | "activity_started"
            | "activity_updated"
            | "activity_finished"
            | "activity_targets"
    )
}

/// Keeps `diffs` and `done` up to date with a record of `kind` with `data`. A target's records and
/// done state go when a newer run builds the target or records a diff for it. `part_diff_done`
/// records with `cut: true` are never kept as done state.
pub(super) fn keep_part_diffs(
    diffs: &mut Vec<Value>,
    done: &mut Vec<Value>,
    kind: &str,
    data: &Value,
) {
    if !changes_part(kind) {
        return;
    }
    let run = |record: &Value| record["activity"].as_u64();
    let older = |diffs: &mut Vec<Value>, done: &mut Vec<Value>, target: &str, newer: u64| {
        diffs.retain(|record| record["target"] != target || run(record) >= Some(newer));
        done.retain(|record| record["target"] != target || run(record) >= Some(newer));
    };
    let has_newer = |diffs: &[Value], done: &[Value], target: &str, this: u64| {
        diffs
            .iter()
            .chain(done.iter())
            .any(|record| record["target"] == target && run(record) > Some(this))
    };
    if kind == "part_diff" {
        let (Some(target), Some(change), Some(this)) =
            (data["target"].as_str(), data["change"].as_str(), run(data))
        else {
            return;
        };
        if has_newer(diffs, done, target, this) {
            return;
        }
        older(diffs, done, target, this);
        let old = data.get("old").and_then(Value::as_str);
        let new = data.get("new").and_then(Value::as_str);
        diffs.retain(|record| {
            !(record["target"] == target
                && record["change"] == change
                && record.get("old").and_then(Value::as_str) == old
                && record.get("new").and_then(Value::as_str) == new)
        });
        diffs.push(data.clone());
        let over = diffs.len().saturating_sub(MAX_PART_DIFFS);
        diffs.drain(..over);
        return;
    }
    if kind == "part_diff_done" {
        if data["cut"] == true {
            return;
        }
        let (Some(target), Some(this)) = (data["target"].as_str(), run(data)) else {
            return;
        };
        if has_newer(diffs, done, target, this) {
            return;
        }
        older(diffs, done, target, this);
        done.retain(|record| record["target"] != target);
        done.push(data.clone());
        let over = done.len().saturating_sub(MAX_PART_DIFFS);
        done.drain(..over);
        return;
    }
    let (this, activity) = match kind {
        "activity_targets" => (data["activity"].as_u64(), data),
        _ => (data["activity"]["id"].as_u64(), &data["activity"]),
    };
    if kind != "activity_targets"
        && let Some(tool) = activity["tool"].as_str()
        && !matches!(tool, "build" | "analyse")
    {
        return;
    }
    let Some(this) = this else {
        return;
    };
    let built = activity["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|target| {
            matches!(
                target["state"].as_str(),
                Some("building" | "built" | "failed")
            )
        })
        .filter_map(|target| target["target"].as_str())
        .chain(activity["result"]["artifact"].as_str());
    for target in built.collect::<Vec<_>>() {
        older(diffs, done, target, this);
    }
}

pub(super) fn activity(kind: &'static str, item: &Activity) -> (&'static str, Value) {
    (kind, json!({"activity":item}))
}

pub(super) fn outcome_events(item: &Activity) -> Vec<(&'static str, Value)> {
    let mut events = Vec::new();
    let Some(result) = item.result.as_ref() else {
        return events;
    };
    if item.error {
        events.push(("failure", json!({"activity":item.id,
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
            json!({"activity":item.id,
            "passed":check["passed"],"check":check["name"].as_str().unwrap_or("").chars().take(120).collect::<String>()}),
        ));
    }
    if result.get("passed").is_some() || result.get("valid").is_some() {
        events.push((
            "validation_result",
            json!({"activity":item.id,"passed":result["passed"],"valid":result["valid"]}),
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
            json!({"activity":item.id,
            "message":warning.as_str().unwrap_or("").chars().take(400).collect::<String>()}),
        ));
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
    /// Why replay refused the log: it was written in another format.
    refused: Option<String>,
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
                    json!({"schema":PAGE_FORMAT,"type":"state_changed","at":super::wake::now_ms()/1000,
                    "data":{"activities":saved.activities,"exploration":saved.exploration,"part_diffs":saved.part_diffs,"part_diffs_done":saved.part_diffs_done,"progress_id":last}}),
                );
                records.extend(saved.posts.into_iter().map(|post| json!({
                    "schema":PAGE_FORMAT,"type":"content_posted","at":super::wake::now_ms()/1000,"data":post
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
                let value: Value = serde_json::from_slice(line).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid progress record")
                })?;
                match value.get("schema").and_then(Value::as_u64) {
                    Some(format) if format == u64::from(FORMAT) => {}
                    format => {
                        let format = format.map_or_else(|| "1".to_owned(), |f| f.to_string());
                        let reason = format!(
                            "it was written by an older golf in format {format}; this golf reads \
                             only format {FORMAT}"
                        );
                        log.refused = Some(reason.clone());
                        return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
                    }
                }
                match serde_json::from_value::<Record>(value)? {
                    Record::Snapshot { id, state, .. } => {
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
                        id,
                        event_type,
                        data,
                        ..
                    } => {
                        if id
                            != log.id.checked_add(1).ok_or_else(|| {
                                io::Error::new(io::ErrorKind::InvalidData, "progress id overflow")
                            })?
                        {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "progress id gap",
                            ));
                        }
                        let next = saved.as_mut().ok_or_else(|| {
                            io::Error::new(io::ErrorKind::InvalidData, "event before checkpoint")
                        })?;
                        apply(next, &event_type, data)?;
                        next.progress_id = Some(id);
                        log.id = id;
                    }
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
            self.notice = Some(match self.refused.take() {
                Some(reason) => format!(
                    "live.jsonl was not read: {reason}. Its records are set aside in {}; golf \
                     live starts a new history",
                    aside.display()
                ),
                None => format!(
                    "Unreadable progress records preserved in {}",
                    aside.display()
                ),
            });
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
                    schema: FORMAT,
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
            schema: FORMAT,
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
            // The stream sends pages their records, in the format pages read.
            let mut record: Value = serde_json::from_slice(line)?;
            record["schema"] = json!(PAGE_FORMAT);
            let text = record.to_string();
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
            schema: FORMAT,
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
            activities: Vec::new(),
            exploration: Vec::new(),
            posts: Vec::new(),
            _part_changes: Vec::new(),
            part_diffs: Vec::new(),
            part_diffs_done: Vec::new(),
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
    fn a_log_of_an_older_format_is_refused_and_set_aside_with_its_reason() {
        let dir = tempfile::tempdir().expect("log directory");
        let path = dir.path().join("live.jsonl");
        for old in [
            &b"{\"schema\":1,\"kind\":\"snapshot\",\"id\":1,\"state\":{\"threads\":[],\"progress_id\":1}}\n"[..],
            b"[]\n{\"threads\":[],\"events\":[],\"confirmed\":[]}\n",
        ] {
            fs::write(&path, old).expect("write an older log");
            let (state, mut log) = Log::replay(old);
            assert!(state.is_none(), "nothing of an older log is read");
            assert_eq!(log.id(), 0);
            assert!(log.unreadable_tail(&path, old).expect("set aside"));
            let notice = log.notice.clone().expect("a notice");
            assert!(
                notice.contains("written by an older golf in format 1")
                    && notice.contains("reads only format 2"),
                "{notice}"
            );
            log.checkpoint(&path, saved()).expect("a new log");
            assert_eq!(Log::replay(&fs::read(&path).expect("new log")).1.id(), 1);
            fs::remove_file(&path).expect("remove the new log");
        }
    }

    #[test]
    fn truncated_tail_and_middle_fault_stop_at_last_contiguous_record() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        log.checkpoint(&path, saved()).expect("first checkpoint");
        let first = fs::read(&path).expect("checkpoint on disk");
        let mut truncated = first.clone();
        truncated.extend_from_slice(b"{\"schema\":2,\"kind\":\"snapshot\"");
        let (state, replay) = Log::replay(&truncated);
        assert_eq!(replay.id(), 1);
        assert_eq!(
            state.expect("first checkpoint survives").progress_id,
            Some(1)
        );
        let gap = format!(
            "{}{}\n",
            String::from_utf8(first.clone()).expect("utf8 log"),
            json!({"schema":2,"kind":"event","id":3,"at":42,"type":"state_changed","data":saved()})
        );
        let (state, replay) = Log::replay(gap.as_bytes());
        assert_eq!(replay.id(), 1);
        assert_eq!(state.expect("gap keeps first state").progress_id, Some(1));
        let middle = format!(
            "{}broken\n{}",
            String::from_utf8(first).expect("utf8 log"),
            json!({"schema":2,"kind":"event","id":2,"at":42,"type":"state_changed","data":saved()})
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
            json!({"schema":2,"kind":"event","id":2,"at":42,"type":"state_changed","data":saved()});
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

    fn started(id: usize) -> Activity {
        serde_json::from_value(json!({
            "id":id,"tool":"build","started":2,"finished":null,
            "arguments":{},"result":null,"error":false,"presentation":{}
        }))
        .expect("unfinished activity")
    }

    #[test]
    fn each_change_replays_and_repeated_entities_replace_by_id() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        let mut expected = saved();
        log.checkpoint(&path, expected.clone())
            .expect("initial checkpoint");
        let started = started(0);
        let mut finished = started.clone();
        finished.finished = Some(3);
        finished.result = Some(json!({"passed":false,"warnings":["source changed"]}));
        let mut events = vec![
            activity("activity_started", &started),
            activity("activity_started", &started),
            activity("activity_finished", &finished),
            activity("activity_updated", &finished),
            activity("activity_started", &self::started(1)),
            ("viewer_status", json!({"viewer_connected":true})),
        ];
        let details = outcome_events(&finished);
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
        assert!(!text.contains("thread"), "records name no thread");
        let (restored, restarted) = Log::replay(text.as_bytes());
        assert_eq!(restarted.id(), log.id());
        expected.progress_id = Some(log.id());
        assert_eq!(json!(restored.expect("replayed state")), json!(expected));
        assert_eq!(expected.activities.len(), 2);
        assert_eq!(expected.activities[0].finished, Some(3));
        // An activity whose id is not its place in the list, and the record kinds of format 1,
        // are refused.
        let mut state = saved();
        apply(
            &mut state,
            "activity_started",
            json!({"activity": self::started(1)}),
        )
        .expect_err("an activity out of place is refused");
        for kind in [
            "thread_opened",
            "note_added",
            "question_answered",
            "agent_event_changed",
            "agent_status",
            "version_changed",
        ] {
            apply(&mut state, kind, json!({})).expect_err("an old record kind is refused");
        }
    }

    #[test]
    fn target_deltas_replace_targets_by_name_while_the_run_goes() {
        let mut state = saved();
        apply(
            &mut state,
            "activity_started",
            json!({"activity": started(0)}),
        )
        .expect("start");
        let targets = |list: Value| json!({"activity":0,"targets":list});
        apply(
            &mut state,
            "activity_targets",
            targets(json!([{"target":"leg","state":"queued"},{"target":"top","state":"queued"}])),
        )
        .expect("first targets");
        apply(
            &mut state,
            "activity_targets",
            targets(json!([{"target":"top","state":"building","started":4}])),
        )
        .expect("a change");
        let names = |state: &Saved| {
            state.activities[0]
                .targets
                .iter()
                .map(|t| (t.target.clone(), t.state))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&state),
            [
                ("leg".to_owned(), super::super::TargetState::Queued),
                ("top".to_owned(), super::super::TargetState::Building)
            ]
        );
        apply(
            &mut state,
            "activity_targets",
            targets(json!([{"target":1}])),
        )
        .expect_err("a target without a name and state is refused");
        let mut done = started(0);
        done.finished = Some(5);
        apply(&mut state, "activity_finished", json!({"activity": done})).expect("finish");
        apply(
            &mut state,
            "activity_targets",
            targets(json!([{"target":"late","state":"queued"}])),
        )
        .expect("a late change applies to nothing");
        assert!(state.activities[0].targets.is_empty());
    }

    #[test]
    fn model_states_apply_without_changing_the_state_and_unknown_states_are_refused() {
        let mut state = saved();
        let before = json!(state);
        for record in [
            json!({"model":"plate","state":"editing","fingerprint":"b","files":["src/plate.py"]}),
            json!({"model":"plate","state":"out_of_date","reason":"src/plate.py changed"}),
            json!({"model":"plate","state":"maybe_out_of_date"}),
            json!({"model":"plate","state":"current","fingerprint":null}),
        ] {
            apply(&mut state, "model_state", record).expect("a model state applies");
        }
        assert_eq!(json!(state), before);
        for record in [
            json!({"model":"plate","state":"stale"}),
            json!({"state":"current"}),
            json!({"model":"plate"}),
        ] {
            apply(&mut state, "model_state", record).expect_err("refused");
        }
    }

    #[test]
    fn shown_parts_round_trip_and_change_nothing_in_the_state() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        let mut state = saved();
        log.checkpoint(&path, state.clone()).expect("checkpoint");
        let shown = json!({"activity":0,"target":"machine","part":"machine.frame",
            "index":0,"blob":"a".repeat(64),"bytes":8});
        let skipped = json!({"activity":0,"target":"machine","part":"machine.wheel",
            "index":1,"skipped":"too large","bytes":13_000_000});
        let before = state.clone();
        for data in [&shown, &skipped] {
            apply(&mut state, "part_shown", data.clone()).expect("a shown part applies");
        }
        assert_eq!(json!(state), json!(before));
        log.append(
            &path,
            vec![("part_shown", shown.clone()), ("part_shown", skipped)],
            state.clone(),
        )
        .expect("append parts");
        let text = fs::read(&path).expect("read log");
        let (restored, replayed) = Log::replay(&text);
        assert_eq!(replayed.id(), log.id());
        let mut expected = before;
        expected.progress_id = Some(log.id());
        assert_eq!(json!(restored.expect("replayed state")), json!(expected));
        let record = String::from_utf8(text)
            .expect("text")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("record"))
            .find(|record| record["type"] == "part_shown")
            .expect("a part_shown record");
        assert_eq!(record["data"], shown);

        for data in [
            json!({"part":"p","blob":"a".repeat(64),"bytes":1}),
            json!({"activity":0,"part":"p","bytes":1}),
        ] {
            apply(&mut state, "part_shown", data).expect_err("an incomplete part is refused");
        }
    }

    #[test]
    fn queries_round_trip_and_change_nothing_in_the_state() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        let mut state = saved();
        log.checkpoint(&path, state.clone()).expect("checkpoint");
        let placed = json!({"activity":0,"target":"machine","part":"machine.frame",
            "faces":["Face(3v1)"],"call":"FaceList.highest","line":"model.py:6","index":0});
        let loose = json!({"activity":0,"target":"machine","part":null,"faces":[],
            "call":"Part.area","line":"model.py:12","index":1});
        let before = state.clone();
        for data in [&placed, &loose] {
            apply(&mut state, "query", data.clone()).expect("a query applies");
        }
        assert_eq!(json!(state), json!(before));
        log.append(
            &path,
            vec![("query", placed.clone()), ("query", loose.clone())],
            state.clone(),
        )
        .expect("append queries");
        let text = fs::read(&path).expect("read log");
        let (restored, replayed) = Log::replay(&text);
        assert_eq!(replayed.id(), log.id());
        let mut expected = before;
        expected.progress_id = Some(log.id());
        assert_eq!(json!(restored.expect("replayed state")), json!(expected));
        let records = String::from_utf8(text)
            .expect("text")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("record"))
            .filter(|record| record["type"] == "query")
            .map(|record| record["data"].clone())
            .collect::<Vec<_>>();
        assert_eq!(records, [placed, loose]);

        for data in [
            json!({"part":"p","faces":[],"call":"Part.area","line":"m.py:1"}),
            json!({"activity":0,"part":"p","call":"Part.area","line":"m.py:1"}),
            json!({"activity":0,"part":"p","faces":[1],"call":"Part.area",
                "line":"m.py:1"}),
            json!({"activity":0,"part":"p","faces":[],"line":"m.py:1"}),
            json!({"activity":0,"faces":[],"call":"Part.area","line":"m.py:1"}),
        ] {
            apply(&mut state, "query", data).expect_err("an incomplete query is refused");
        }
    }

    #[test]
    fn phases_replay_only_for_unfinished_known_activities_with_contiguous_ids() {
        let dir = tempfile::tempdir().expect("temporary log directory");
        let path = dir.path().join("live.jsonl");
        let mut log = Log::default();
        let mut state = saved();
        let started = started(0);
        log.checkpoint(&path, state.clone()).expect("checkpoint");
        let events = vec![
            activity("activity_started", &started),
            ("activity_phase", json!({"activity":0,"phase":"loading"})),
            ("activity_phase", json!({"activity":9,"phase":"ignored"})),
            ("activity_phase", json!({"activity":0,"phase":"running"})),
        ];
        for (kind, data) in &events {
            apply(&mut state, kind, data.clone()).expect("apply event");
        }
        log.append(&path, events, state.clone())
            .expect("append phases");
        let (restored, replayed) = Log::replay(&fs::read(&path).expect("read log"));
        assert_eq!(replayed.id(), 5);
        assert_eq!(
            restored.expect("replayed phases").activities[0]
                .phase
                .as_deref(),
            Some("running")
        );

        let mut finished = started.clone();
        finished.finished = Some(3);
        let events = vec![
            activity("activity_finished", &finished),
            ("activity_phase", json!({"activity":0,"phase":"late"})),
        ];
        for (kind, data) in &events {
            apply(&mut state, kind, data.clone()).expect("apply finished event");
        }
        log.append(&path, events, state).expect("append finish");
        let (restored, replayed) = Log::replay(&fs::read(&path).expect("read finished log"));
        assert_eq!(replayed.id(), 7);
        assert_eq!(restored.expect("replayed finish").activities[0].phase, None);
    }

    #[test]
    fn failed_checks_are_not_reported_as_tool_failures() {
        let mut item: Activity = serde_json::from_value(json!({
            "id":0,"tool":"test","started":1,"finished":2,"version":1,
            "arguments":{},"result":{"passed":false,"results":[{"passed":false,
                "warnings":["source changed"]}]},"error":false,"presentation":{}
        }))
        .expect("test outcome");
        let events = outcome_events(&item);
        assert_eq!(
            events.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
            ["validation_result", "validation_result", "warning"]
        );
        assert_eq!(events[2].1["message"], "source changed");
        item.error = true;
        item.result = Some(json!({"error":{"kind":"crashed","message":"worker stopped"}}));
        let events = outcome_events(&item);
        assert_eq!(
            events,
            vec![(
                "failure",
                json!({"activity":0,"kind":"crashed","message":"worker stopped"})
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
            .write_all(
                b"{\"schema\":1,\"kind\":\"snapshot\",\"id\":2,\"state\":{\"threads\":[]}}\n",
            )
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

    #[test]
    fn part_diffs_keep_each_targets_latest_run_and_go_when_it_builds_again() {
        let sha = |ch: &str| ch.repeat(64);
        let diff = |run: u64, target: &str, change: &str, old: Option<&str>, new: Option<&str>| {
            let mut value = json!({"activity": run, "target": target, "fingerprint": sha("f"), "change": change});
            if let Some(old) = old {
                value["old"] = json!(old);
            }
            if let Some(new) = new {
                value["new"] = json!(new);
            }
            value
        };
        let done_event = |run: u64, target: &str, cut: bool| json!({"activity": run, "target": target, "fingerprint": sha("f"), "cut": cut});
        let mut diffs = Vec::new();
        let mut done = Vec::new();
        let (a, b, c) = (sha("a"), sha("b"), sha("c"));
        for record in [
            diff(1, "stand", "changed", Some(&a), Some(&b)),
            diff(1, "stand", "new", None, Some(&c)),
            diff(1, "plate", "changed", Some(&a), Some(&b)),
            // Same replacement key (target, change, old, new): replaces the earlier entry.
            diff(1, "stand", "changed", Some(&a), Some(&b)),
        ] {
            keep_part_diffs(&mut diffs, &mut done, "part_diff", &record);
        }
        keep_part_diffs(
            &mut diffs,
            &mut done,
            "part_diff_done",
            &done_event(1, "stand", false),
        );
        keep_part_diffs(
            &mut diffs,
            &mut done,
            "part_diff_done",
            &done_event(1, "plate", false),
        );
        let keys = |items: &[Value]| {
            items
                .iter()
                .map(|r| {
                    format!(
                        "{}:{}:{}",
                        r["activity"],
                        r["target"].as_str().unwrap_or(""),
                        r["change"].as_str().unwrap_or("")
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            keys(&diffs),
            ["1:stand:new", "1:plate:changed", "1:stand:changed"]
        );
        assert_eq!(done.len(), 2);

        // Run 2 builds stand: run 1's diffs and done state of stand go.
        let building = json!({"activity": 2, "targets": [{"target": "stand", "state": "building"},
            {"target": "plate", "state": "queued"}]});
        keep_part_diffs(&mut diffs, &mut done, "activity_targets", &building);
        assert_eq!(keys(&diffs), ["1:plate:changed"]);
        assert_eq!(done.len(), 1);
        assert_eq!(done[0]["target"], "plate");

        // A `cut: true` done event from run 1 is never kept as done state.
        keep_part_diffs(
            &mut diffs,
            &mut done,
            "part_diff_done",
            &done_event(1, "stand", true),
        );
        assert_eq!(done.len(), 1);

        keep_part_diffs(
            &mut diffs,
            &mut done,
            "part_diff",
            &diff(2, "stand", "changed", Some(&b), Some(&c)),
        );
        // Late record from run 1 is ignored because run 2 exists for stand.
        keep_part_diffs(
            &mut diffs,
            &mut done,
            "part_diff",
            &diff(1, "stand", "new", None, Some(&c)),
        );
        assert_eq!(keys(&diffs), ["1:plate:changed", "2:stand:changed"]);

        // A finished build of plate whose result names it clears plate's diffs and done state.
        let finished = json!({"activity": {"id": 3, "tool": "build", "targets": [], "result": {"artifact": "plate"}}});
        keep_part_diffs(&mut diffs, &mut done, "activity_finished", &finished);
        assert_eq!(keys(&diffs), ["2:stand:changed"]);
        assert!(done.is_empty());

        // A finished render of stand does NOT clear stand's diffs.
        let rendered = json!({"activity": {"id": 4, "tool": "render", "targets": [], "result": {"artifact": "stand"}}});
        keep_part_diffs(&mut diffs, &mut done, "activity_finished", &rendered);
        assert_eq!(keys(&diffs), ["2:stand:changed"]);

        for index in 0..MAX_PART_DIFFS + 1 {
            let new_sha = format!("{index:064x}");
            keep_part_diffs(
                &mut diffs,
                &mut done,
                "part_diff",
                &diff(2, "stand", "new", None, Some(&new_sha)),
            );
        }
        assert_eq!(diffs.len(), MAX_PART_DIFFS);
        assert_eq!(
            diffs[0]["new"],
            format!("{:064x}", 1),
            "the oldest go first"
        );
    }

    #[test]
    fn legacy_part_change_records_and_compacted_part_changes_are_skipped_on_replay() {
        let dir = tempfile::tempdir().expect("log directory");
        let path = dir.path().join("live.jsonl");
        let activity = |id: usize, finished: Option<u64>| -> Activity {
            serde_json::from_value(json!({
                "id": id,
                "tool": "build",
                "started": 1,
                "finished": finished,
                "arguments": {},
                "result": finished.map(|_| json!({"artifact": "stand"})),
                "error": false,
                "presentation": {}
            }))
            .expect("activity")
        };
        // Incremental log with a legacy part_change event followed by activity_finished and content_posted.
        let mut lines = Vec::new();
        lines.push(json!({
            "kind": "snapshot",
            "schema": FORMAT,
            "id": 1,
            "state": {
                "activities": [activity(0, None)],
                "posts": [],
                "part_changes": [{"activity": 0, "target": "stand", "part": "stand.top", "change": "changed"}],
                "progress_id": 1
            }
        }));
        lines.push(json!({
            "kind": "event",
            "schema": FORMAT,
            "id": 2,
            "at": 10,
            "type": "part_change",
            "data": {"activity": 0, "target": "stand", "part": "stand.top", "change": "changed"}
        }));
        lines.push(json!({
            "kind": "event",
            "schema": FORMAT,
            "id": 3,
            "at": 20,
            "type": "activity_finished",
            "data": {"activity": activity(0, Some(20))}
        }));
        lines.push(json!({
            "kind": "event",
            "schema": FORMAT,
            "id": 4,
            "at": 30,
            "type": "content_posted",
            "data": {"name": "note", "value": {"ok": true}}
        }));
        let text = lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>();
        fs::write(&path, text.as_bytes()).expect("write legacy incremental log");
        let (replayed, log) = Log::replay(text.as_bytes());
        let state = replayed.expect("replayed state");
        assert_eq!(log.id(), 4, "replay did not stop at legacy part_change");
        assert!(state.activities[0].finished.is_some());
        assert_eq!(state.posts.len(), 1);
        assert_eq!(state.posts[0]["name"], "note");
        assert!(state.part_diffs.is_empty());

        // Re-serializing Saved drops the legacy part_changes field.
        let serialized = serde_json::to_value(&state).expect("serialize Saved");
        assert!(serialized.get("part_changes").is_none());

        // Compacted log whose checkpoint carries legacy part_changes followed by a finish and a post.
        let compacted_lines = [
            json!({
                "kind": "snapshot",
                "schema": FORMAT,
                "id": 10,
                "state": {
                    "activities": [activity(0, Some(20)), activity(1, None)],
                    "posts": [],
                    "part_changes": [{"activity": 0, "target": "stand", "part": "stand.top", "change": "changed"}],
                    "progress_id": 10
                }
            }),
            json!({
                "kind": "event",
                "schema": FORMAT,
                "id": 11,
                "at": 40,
                "type": "activity_finished",
                "data": {"activity": activity(1, Some(40))}
            }),
            json!({
                "kind": "event",
                "schema": FORMAT,
                "id": 12,
                "at": 50,
                "type": "content_posted",
                "data": {"name": "after", "value": {"ok": true}}
            }),
        ];
        let compacted_text = compacted_lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>();
        let (replayed_c, log_c) = Log::replay(compacted_text.as_bytes());
        let state_c = replayed_c.expect("compacted state");
        assert_eq!(log_c.id(), 12);
        assert!(state_c.activities[1].finished.is_some());
        assert_eq!(state_c.posts.len(), 1);
        assert_eq!(state_c.posts[0]["name"], "after");
    }
}
