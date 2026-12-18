/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::io;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use super::Live;
use super::calls;
use super::http;
use super::invalid;
use crate::model_artifacts::Catalog;
use crate::project::Project;

const IDLE: Duration = Duration::from_secs(30 * 60);
const EVENT_LIMIT: usize = 16 * 1024;

pub(super) struct Explorer {
    token: String,
    model: String,
    last: Instant,
    sequence: u64,
    session: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Event {
    sequence: u64,
    fingerprint: String,
    kind: Kind,
    camera: Camera,
    size: [u32; 2],
    query: Option<[u32; 4]>,
    radius: Option<f64>,
    centre: Option<[u32; 2]>,
    hits: Vec<Hit>,
    omitted: u32,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Start,
    Refresh,
    Capture,
    Pick,
    Pose,
    Sample,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Camera {
    projection: Projection,
    view: [f64; 16],
    projection_matrix: [f64; 16],
    near: f64,
    far: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Projection {
    Perspective,
    Orthographic,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Hit {
    selection: golf_live_protocol::EntitySelection,
    point: [f64; 3],
    colour: [u8; 3],
    occluded: bool,
}

pub(crate) fn open(project: &Project, model: &str) -> anyhow::Result<Value> {
    let catalog = Catalog::read(&project.root)?.context("Build the project before exploring it")?;
    anyhow::ensure!(
        catalog.fingerprints().contains_key(model),
        "Unknown saved model {model}"
    );
    let out = project.out();
    let mut child = None;
    if !http::served(&out) {
        child = Some(
            std::process::Command::new(std::env::current_exe()?)
                .arg("--project")
                .arg(&project.root)
                .args(["live", "open", "--no-browser"])
                .env("GOLF_EXPLORER_START", "1")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?,
        );
    }
    let start = Instant::now();
    loop {
        if http::served(&out)
            && let Some(status) = http::Status::read(&out)
        {
            let base = status.url.context(
                "Local Cinema unavailable. Check golf live status or use golf render and golf pick",
            )?;
            let reply = super::client::request_on_server(
                &project.root,
                json!({"request":"explore","model":model}),
            )?;
            let token = reply["credential"]
                .as_str()
                .context("Live did not issue an exploration credential")?;
            let mut url = url::Url::parse(&base)?.join("explore.html")?;
            url.query_pairs_mut().append_pair("model", model);
            url.set_fragment(Some(token));
            return Ok(json!({"url":url.as_str(),"model":model,"private":true}));
        }
        if let Some(process) = child.as_mut()
            && let Some(status) = process.try_wait()?
        {
            anyhow::bail!(
                "Local Cinema exited ({status}). Check golf live status or use golf render and golf pick"
            );
        }
        anyhow::ensure!(
            start.elapsed() < Duration::from_secs(20),
            "Local Cinema startup timed out. Check golf live status"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub(super) fn retain(events: &mut Vec<Value>, event: Value) {
    events.push(event);
    while events.len() > 1
        && (events.len() > 64 || serde_json::to_vec(events).is_ok_and(|b| b.len() > 48 * 1024))
    {
        let first = events.remove(0);
        events[0]["earlier_omitted"] = json!(first["earlier_omitted"].as_u64().unwrap_or(0) + 1);
    }
}

impl Live {
    pub(super) fn explorer(&self, model: String) -> io::Result<Value> {
        let token = http::random_hex(32);
        let mut sessions = calls::lock(&self.explorers);
        sessions.retain(|s| s.last.elapsed() < IDLE);
        if sessions.len() >= 32 {
            return Err(invalid("too many active exploration sessions"));
        }
        sessions.push(Explorer {
            token: token.clone(),
            model,
            last: Instant::now(),
            sequence: 0,
            session: http::random_hex(16),
        });
        Ok(json!({"credential":token}))
    }

    pub(super) fn explore_event(&self, token: &str, bytes: &[u8]) -> io::Result<Value> {
        if bytes.len() > EVENT_LIMIT {
            return Err(invalid("exploration event too large"));
        }
        let event: Event = serde_json::from_slice(bytes)?;
        let authorized = |session: &&mut Explorer| {
            session.last.elapsed() < IDLE
                && super::constant_time_eq(&session.token, token)
                && session.sequence + 1 == event.sequence
        };
        // Never hold the session registry while opening a saved model.
        let model = calls::lock(&self.explorers)
            .iter_mut()
            .find(authorized)
            .ok_or_else(|| invalid("invalid exploration session or sequence"))?
            .model
            .clone();
        if event.size.contains(&0)
            || event.camera.near >= event.camera.far
            || event.radius.is_some_and(|r| !(0. ..=1e7).contains(&r))
            || matches!(event.kind, Kind::Pick) != event.query.is_some()
            || (!matches!(event.kind, Kind::Pick) && !event.hits.is_empty())
            || event.query.is_some_and(|[x, y, r, b]| {
                x >= r || y >= b || r > event.size[0] || b > event.size[1]
            })
        {
            return Err(invalid("invalid exploration sequence or viewport"));
        }
        let catalog =
            Catalog::read(&self.project.root)?.ok_or_else(|| invalid("missing project"))?;
        if catalog.fingerprints().get(model.as_str()).copied() != Some(event.fingerprint.as_str()) {
            return Err(invalid("the model changed, refresh the explorer"));
        }
        if !event.hits.is_empty() {
            let source = catalog
                .selection_session(&model)
                .map_err(io::Error::other)?;
            for hit in &event.hits {
                source
                    .resolve_selection(&hit.selection)
                    .map_err(io::Error::other)?;
            }
        }
        // A concurrent request may have committed this sequence during validation.
        let mut sessions = calls::lock(&self.explorers);
        let session = sessions
            .iter_mut()
            .find(authorized)
            .ok_or_else(|| invalid("invalid exploration session or sequence"))?;
        let mut data = serde_json::to_value(&event)?;
        data["model"] = json!(model);
        data["session"] = json!(session.session);
        let reply = if matches!(event.kind, Kind::Sample) {
            let mut state = self.state();
            // A connected Site can keep its generation across Live restarts.
            state.pose_sequence = super::wake::now_ms().max(state.pose_sequence + 1);
            data["counter"] = json!(state.pose_sequence);
            data["after"] = json!(calls::lock(&self.log).id());
            state.pose = Some(data);
            self.changed.notify_all();
            json!({"sample":state.pose_sequence})
        } else {
            self.record_exploration(data)?
        };
        session.sequence = event.sequence;
        session.last = Instant::now();
        Ok(reply)
    }

    pub(super) fn record_exploration(&self, mut data: Value) -> io::Result<Value> {
        let mut state = self.state();
        let previous = state.clone();
        data["id"] = json!(calls::lock(&self.log).id() + 1);
        data["at"] = json!(super::wake::now_ms());
        state.pose = None;
        retain(&mut state.exploration, data.clone());
        if let Err(error) = self.save_events(&previous, &state, vec![("exploration", data)]) {
            *state = previous;
            return Err(error);
        }
        Ok(json!({"progress_id":calls::lock(&self.log).id()}))
    }
}
