/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The page server `golf live` runs: the page's events for the agent, how they reach it, and the
//! requests of the other `golf live` commands and of CAD commands.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use super::Activity;
use super::Live;
use super::MAX_TEXT;
use super::PageAnswer;
use super::State;
use super::Thread;
use super::WAIT_POLL;
use super::calls;
use super::codex;
use super::invalid;
use crate::project::now;
use crate::server::Outcome;

/// How long one `wait` request from the hook is held before it returns with no events.
const HOOK_POLL: Duration = Duration::from_secs(20);
/// How long after its last request the hook still counts as waiting, while it asks again.
const HOOK_LEASE: Duration = Duration::from_secs(3);
/// Milliseconds the hook has to say it took the events it was given; after that they are given
/// again.
const TAKE_WINDOW: u64 = 10_000;
/// Milliseconds after its delivery within which an answer to an event confirms the wake.
const CONFIRM_WINDOW: u64 = 300_000;
/// Hex digits of the code a delivery carries.
const CODE_BYTES: usize = 3;
/// The text of the test event.
const OPENED: &str = "The user opened the golf live page. Reply with a short greeting so the page shows it reaches you.";

/// An agent session, as its harness names it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Session {
    /// `claude-code` or `codex`.
    pub harness: String,
    pub id: String,
}

/// How a page event reaches the agent.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(crate) enum Route {
    /// Claude Code's Stop hook, `golf live hook`, waits for events after each turn.
    ClaudeHook,
    /// `turn/start` to the Codex process that owns the thread.
    Codex(codex::Route),
}

impl Route {
    fn name(&self) -> &'static str {
        match self {
            Route::ClaudeHook => "claude-hook",
            Route::Codex(route) => route.name(),
        }
    }
}

/// The agent session a page belongs to, and how a page event reaches it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Agent {
    pub session: Session,
    pub route: Option<Route>,
    /// Why there is no route.
    pub reason: Option<String>,
    /// The Claude Code process (`CLAUDE_PID`); a later session of the same process may take the
    /// page over.
    #[serde(default)]
    pub process: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct Hook {
    /// The newest hook's number; an older hook is told to stop.
    waiter: Option<u64>,
    /// `wait` requests being held now.
    active: usize,
    last: Option<Instant>,
    /// How many hooks have started waiting since the page server started.
    waits: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Reply {
    pub text: String,
    /// Milliseconds since 1970.
    pub at: u64,
    pub session: Option<String>,
}

/// Something the user did on the page that starts a turn for the agent.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct PageEvent {
    pub id: String,
    /// `message`, `answer`, or `viewer_opened` while the page is not yet confirmed.
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    /// The session the event is for.
    pub session: Option<String>,
    /// Milliseconds since 1970, as are the other times.
    pub sent: u64,
    pub delivered: Option<u64>,
    /// Whether the hook said it took the event; a Codex delivery is taken when it is accepted.
    #[serde(default)]
    pub taken: bool,
    /// How it was delivered: a route's name.
    pub route: Option<String>,
    /// Why it could not be delivered.
    pub error: Option<String>,
    pub reply: Option<Reply>,
    /// The code the delivery carried; only an answer with it confirms the wake. Kept by this
    /// server only.
    #[serde(skip)]
    code: Option<String>,
    /// Whether a Codex delivery of it is in progress.
    #[serde(skip)]
    sending: bool,
}

impl PageEvent {
    /// What the agent is given; `code` where it is given by the route.
    fn for_agent(&self, code: Option<&str>) -> Value {
        let id = match code {
            Some(code) => format!("{}.{code}", self.id),
            None => self.id.clone(),
        };
        let mut value = json!({
            "id": id,
            "kind": self.kind,
            "text": self.text,
            "reply_with": format!("golf live reply {id} TEXT"),
        });
        let fields = [
            ("thread", self.thread.map(Value::from)),
            ("question", self.question.map(Value::from)),
            ("question_text", self.question_text.clone().map(Value::from)),
            ("option", self.option.clone().map(Value::from)),
        ];
        if let Some(object) = value.as_object_mut() {
            object.extend(
                fields
                    .into_iter()
                    .filter_map(|(key, field)| Some((key.to_owned(), field?))),
            );
        }
        value
    }

    /// Records a delivery through `route` now, with a new code, and gives what the agent is given.
    fn deliver(&mut self, route: &str) -> Value {
        let code = super::http::random_hex(CODE_BYTES);
        self.delivered = Some(now_ms());
        self.route = Some(route.to_owned());
        let value = self.for_agent(Some(&code));
        self.code = Some(code);
        value
    }

    /// Whether the agent still has to be given it.
    fn due(&self, session: &str, at: u64) -> bool {
        let lost = self
            .delivered
            .is_some_and(|d| !self.taken && d + TAKE_WINDOW < at);
        self.session.as_deref() == Some(session)
            && self.reply.is_none()
            && self.error.is_none()
            && !self.sending
            && (self.delivered.is_none() || lost)
    }
}

/// A page event delivered through a route and answered by its session: the page reaches the
/// agent and the agent reaches the page.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Confirmation {
    pub harness: String,
    pub session: String,
    pub route: String,
    pub event: String,
    pub at: u64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Wake {
    pub agent: Option<Agent>,
    pub events: Vec<PageEvent>,
    /// Every confirmation, from this server and earlier ones.
    pub confirmed: Vec<Confirmation>,
    hook: Hook,
    /// When this page server started; only events and confirmations since then count.
    started: u64,
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl Wake {
    /// Whether a page event reaches the agent now, without the user writing in the chat.
    pub(crate) fn waiting(&self) -> bool {
        match self.agent.as_ref().and_then(|a| a.route.as_ref()) {
            Some(Route::ClaudeHook) => {
                self.hook.active > 0 || self.hook.last.is_some_and(|t| t.elapsed() < HOOK_LEASE)
            }
            Some(Route::Codex(_)) => true,
            None => false,
        }
    }

    fn confirmed_session(&self) -> Option<&Confirmation> {
        let agent = self.agent.as_ref()?;
        let route = agent.route.as_ref()?.name();
        self.confirmed.iter().rfind(|c| {
            c.harness == agent.session.harness
                && c.session == agent.session.id
                && c.route == route
                && c.at >= self.started
        })
    }

    pub(crate) fn snapshot(&self) -> Value {
        let Some(agent) = &self.agent else {
            return json!({"attached": false});
        };
        json!({
            "attached": true,
            "harness": agent.session.harness,
            "session": agent.session.id,
            "route": agent.route.as_ref().map(Route::name),
            "reason": agent.reason,
            "waiting": self.waiting(),
            "hook_waits": self.hook.waits,
            "confirmed": self.confirmed_session().is_some(),
            "confirmed_before": self.confirmed.iter().rfind(|c| c.harness == agent.session.harness),
        })
    }

    fn progress_status(&self) -> Value {
        let Some(agent) = &self.agent else {
            return json!({"attached":false});
        };
        json!({"attached":true,"harness":agent.session.harness,
            "session":agent.session.id,"route":agent.route.as_ref().map(Route::name),
            "waiting":self.waiting(),"confirmed":self.confirmed_session().is_some()})
    }

    fn owner(&self) -> Option<&Session> {
        self.agent.as_ref().map(|a| &a.session)
    }

    fn push(&mut self, kind: &str, text: &str) -> &mut PageEvent {
        let index = self.events.len();
        self.events.push(PageEvent {
            id: format!(
                "ev-{}-{}",
                self.events.len() + 1,
                super::http::random_hex(4)
            ),
            kind: kind.to_owned(),
            text: text.to_owned(),
            thread: None,
            question: None,
            question_text: None,
            option: None,
            session: self.owner().map(|s| s.id.clone()),
            sent: now_ms(),
            delivered: None,
            taken: false,
            route: None,
            error: None,
            reply: None,
            code: None,
            sending: false,
        });
        &mut self.events[index]
    }
}

/// The threads with a question not yet answered.
fn open_threads(state: &State) -> BTreeSet<usize> {
    state
        .threads
        .iter()
        .filter(|t| t.questions.iter().any(|q| q.answer.is_none()))
        .map(|t| t.id)
        .collect()
}

/// The indexes of the events to give the agent now: an answer waits until its thread's other
/// questions are answered, so they reach the agent together.
fn due(state: &State) -> Vec<usize> {
    let open = open_threads(state);
    let Some(wake) = &state.wake else {
        return Vec::new();
    };
    let Some(owner) = wake.owner() else {
        return Vec::new();
    };
    let at = now_ms();
    wake.events
        .iter()
        .enumerate()
        .filter(|(_, e)| e.due(&owner.id, at))
        .filter(|(_, e)| e.kind != "answer" || e.thread.is_none_or(|t| !open.contains(&t)))
        .map(|(index, _)| index)
        .collect()
}

/// Records a confirmation for event `id` when it was delivered through the route the session has
/// now, after the viewer opened, and the session answered it in time with the delivery's code;
/// gives whether this confirmed the session.
fn confirm(state: &mut State, id: &str, code: Option<&str>) -> bool {
    let viewer_opened = state.ready.is_some();
    let Some(wake) = state.wake.as_mut() else {
        return false;
    };
    if wake.confirmed_session().is_some() {
        return false;
    }
    let Some(agent) = wake.agent.clone() else {
        return false;
    };
    let Some(route) = agent.route.as_ref().map(Route::name) else {
        return false;
    };
    let Some(event) = wake.events.iter().find(|e| e.id == id) else {
        return false;
    };
    let (Some(delivered), Some(reply)) = (event.delivered, &event.reply) else {
        return false;
    };
    let confirms = viewer_opened
        && event.route.as_deref() == Some(route)
        && event.session.as_ref() == Some(&agent.session.id)
        && reply.session.as_ref() == Some(&agent.session.id)
        && event.code.is_some()
        && event.code.as_deref() == code
        && reply.at <= delivered + CONFIRM_WINDOW;
    if !confirms {
        return false;
    }
    wake.confirmed.push(Confirmation {
        harness: agent.session.harness,
        session: agent.session.id,
        route: route.to_owned(),
        event: id.to_owned(),
        at: now_ms(),
    });
    true
}

/// The event that confirms the page reaches the agent, when the viewer opens on a page that has a
/// route and is not confirmed for this session; at most one such event waits at a time.
pub(super) fn viewer_opened(state: &mut State) -> bool {
    let Some(wake) = state.wake.as_mut() else {
        return false;
    };
    let Some(agent) = &wake.agent else {
        return false;
    };
    if agent.route.is_none() || wake.confirmed_session().is_some() {
        return false;
    }
    let (session, started) = (agent.session.id.clone(), wake.started);
    let waiting = wake.events.iter().any(|e| {
        e.kind == "viewer_opened"
            && e.reply.is_none()
            && e.error.is_none()
            && e.sent >= started
            && e.session.as_ref() == Some(&session)
    });
    if !waiting {
        wake.push("viewer_opened", OPENED);
    }
    !waiting
}

pub(super) fn message(state: &mut State, text: &str) -> io::Result<()> {
    let wake = state
        .wake
        .as_mut()
        .ok_or_else(|| invalid("messages to the agent need the page `golf live` serves"))?;
    wake.push("message", text);
    Ok(())
}

pub(super) fn answer(state: &mut State, answer: &PageAnswer) -> bool {
    let Some(wake) = state.wake.as_mut() else {
        return false;
    };
    let event = wake.push("answer", &answer.answer);
    event.thread = Some(answer.thread);
    event.question = Some(answer.question);
    event.question_text = Some(answer.question_text.clone());
    event.option.clone_from(&answer.option);
    true
}

/// The id of the agent session the page belongs to.
pub(super) fn owner_id(state: &State) -> Option<String> {
    Some(state.wake.as_ref()?.owner()?.id.clone())
}

/// The title and message of the thread golf opens by itself. Later commands of any kind are added
/// to it, so it is not named after the first.
const COMMANDS_TITLE: &str = "Commands";
const COMMANDS_MESSAGE: &str = "A command ran before a thread was named.";

/// Opens a thread for a CAD command when none is open, so the command shows on the page.
pub(super) fn ensure_thread(state: &mut State) {
    if state.active.is_some() {
        return;
    }
    let id = state.threads.len();
    let session = owner_id(state);
    state.threads.push(Thread {
        id,
        session,
        title: Some(COMMANDS_TITLE.to_owned()),
        auto_opened: true,
        history_summary: None,
        message: COMMANDS_MESSAGE.to_owned(),
        ask_in_chat: false,
        links: BTreeMap::new(),
        closing_links: BTreeMap::new(),
        started: now(),
        closed: None,
        presentation: None,
        summary: None,
        closing_presentation: None,
        questions: vec![],
        activity: Vec::<Activity>::new(),
    });
    state.active = Some(id);
}

/// At most this many completed requests are retained; running requests are never evicted.
const REMEMBERED_REQUESTS: usize = 256;
/// Largest serialized JSON reply retained for a retry.
const MAX_REMEMBERED_REPLY: usize = 256 * 1024;
/// How long a retry waits for a request already running on the page.
const RETRY_WAIT: Duration = Duration::from_secs(20);

type Saved = Result<Value, (io::ErrorKind, String)>;

#[derive(Default)]
struct Pending {
    outcome: Mutex<Option<Saved>>,
    changed: Condvar,
}

impl Pending {
    fn finish(&self, outcome: Saved) {
        *calls::lock(&self.outcome) = Some(outcome);
        self.changed.notify_all();
    }

    fn wait(&self, id: &str, limit: Duration) -> io::Result<Value> {
        let outcome = calls::lock(&self.outcome);
        let (outcome, _) = self
            .changed
            .wait_timeout_while(outcome, limit, |outcome| outcome.is_none())
            .unwrap_or_else(|e| e.into_inner());
        match outcome.clone() {
            Some(saved) => restore(saved),
            None => Err(invalid(format!(
                "the page is still running request {id}; its outcome will be recorded there when it finishes"
            ))),
        }
    }
}

fn restore(saved: Saved) -> io::Result<Value> {
    saved.map_err(|(kind, message)| io::Error::new(kind, message))
}

fn remember(id: &str, outcome: &io::Result<Value>) -> Saved {
    match outcome {
        Ok(value)
            if serde_json::to_vec(value).is_ok_and(|bytes| bytes.len() <= MAX_REMEMBERED_REPLY) =>
        {
            Ok(value.clone())
        }
        Ok(_) => Err((
            io::ErrorKind::Other,
            format!(
                "request {id} already ran; reply too large to keep; check `golf live status` or the page"
            ),
        )),
        Err(error) => Err((error.kind(), error.to_string())),
    }
}

enum Seen {
    New,
    Running(Arc<Pending>),
    Done(Saved),
}

#[derive(Default)]
pub(super) struct Requests {
    order: VecDeque<String>,
    outcomes: HashMap<String, Remembered>,
}

enum Remembered {
    Running(Arc<Pending>),
    Done(Saved),
}

impl Requests {
    fn seen(&mut self, id: &str) -> Seen {
        match self.outcomes.get(id) {
            Some(Remembered::Running(pending)) => Seen::Running(pending.clone()),
            Some(Remembered::Done(outcome)) => Seen::Done(outcome.clone()),
            None => {
                if self.order.len() >= REMEMBERED_REQUESTS
                    && let Some(oldest) = self.order.pop_front()
                {
                    self.outcomes.remove(&oldest);
                }
                self.outcomes.insert(
                    id.to_owned(),
                    Remembered::Running(Arc::new(Pending::default())),
                );
                Seen::New
            }
        }
    }

    fn done(&mut self, id: &str, outcome: Saved) {
        if let Some(Remembered::Running(pending)) = self.outcomes.get(id) {
            pending.finish(outcome.clone());
            if self.order.len() >= REMEMBERED_REQUESTS
                && let Some(oldest) = self.order.pop_front()
            {
                self.outcomes.remove(&oldest);
            }
            self.outcomes
                .insert(id.to_owned(), Remembered::Done(outcome));
            self.order.push_back(id.to_owned());
        }
    }
}

struct RequestGuard<'a> {
    requests: &'a Mutex<Requests>,
    id: String,
}

impl Drop for RequestGuard<'_> {
    fn drop(&mut self) {
        calls::lock(self.requests).done(
            &self.id,
            Err((
                io::ErrorKind::Other,
                format!("request {} already ran; its outcome is unknown", self.id),
            )),
        );
    }
}

/// The error for a feature link a golf command sent unresolved.
const UNRESOLVED: &str = "this golf live page takes feature links only as the golf command that \
                          sends them shows them: update golf";

#[derive(Deserialize)]
#[serde(tag = "request", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Attach {
        agent: Option<Agent>,
    },
    Status {
        session: Option<Session>,
    },
    Selection {
        session: Option<Session>,
        mark: bool,
    },
    Message {
        session: Option<Session>,
        arguments: Value,
    },
    Close {
        session: Option<Session>,
        arguments: Value,
    },
    Post {
        data: Value,
    },
    Reply {
        session: Option<Session>,
        id: String,
        text: String,
    },
    Stop {
        session: Option<Session>,
        /// Stops the page server whichever session has it.
        #[serde(default)]
        force: bool,
    },
    Begin {
        tool: String,
        arguments: Value,
        #[serde(default)]
        session: Option<Session>,
        /// The process that runs the command, which keeps the page up until it ends.
        #[serde(default)]
        caller: Option<u32>,
    },
    Finish {
        entry: Option<(usize, usize)>,
        outcome: Outcome,
    },
    /// The hook waits; with no number, the server gives it one, newer than any before.
    Wait {
        session: Session,
        waiter: Option<u64>,
    },
    /// The hook took these events and is about to wake the agent with them.
    Taken {
        session: Session,
        ids: Vec<String>,
    },
    /// Connects this live process to the project's private ChatGPT Site so progress events and
    /// transfer blobs are pushed automatically.
    SiteConnect {
        #[serde(default)]
        rotate_write_key: bool,
        url: Option<String>,
        bearer_token: Option<String>,
        write_key: Option<String>,
    },
}

impl Live {
    /// Makes this the page server `golf live` runs.
    pub(crate) fn serve_commands(&self) {
        self.state().wake = Some(Wake {
            started: now_ms(),
            ..Wake::default()
        });
    }

    /// The reply to a request from another `golf` process. A request with a `request_id` runs
    /// once: a request with an id the server has seen gets the first outcome.
    pub(super) fn agent_request(self: &Arc<Self>, mut body: Value) -> io::Result<Value> {
        let Some(id) = body.as_object_mut().and_then(|b| b.remove("request_id")) else {
            return self.answer_request(body);
        };
        let id = id
            .as_str()
            .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| invalid("request_id must be 32 hexadecimal digits"))?
            .to_owned();
        let seen = calls::lock(&self.requests).seen(&id);
        match seen {
            Seen::Done(outcome) => return restore(outcome),
            Seen::Running(pending) => {
                #[cfg(test)]
                if let Some(signal) = calls::lock(&self.duplicate_waiting).take() {
                    let _ = signal.send(());
                }
                return pending.wait(&id, RETRY_WAIT);
            }
            Seen::New => {}
        }
        let guard = RequestGuard {
            requests: &self.requests,
            id: id.clone(),
        };
        let outcome = self.answer_request(body);
        calls::lock(&self.requests).done(&id, remember(&id, &outcome));
        drop(guard);
        outcome
    }

    fn answer_request(self: &Arc<Self>, body: Value) -> io::Result<Value> {
        if self.state().wake.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "this process does not accept live commands",
            ));
        }
        let request: Request = serde_json::from_value(body)?;
        match request {
            Request::Attach { agent } => {
                if let Some(agent) = agent {
                    self.attach(probed_here(agent))?;
                }
                self.status_with_site(None)
            }
            Request::Status { session } => self.status_with_site(session.as_ref()),
            Request::Selection { session, mark } => {
                let mut state = self.state();
                let revision = state.selection_revision;
                let fresh = state.selection.as_ref().is_none_or(|record| {
                    record["generation"].as_str() == Some(self.generation.as_str())
                        && super::validate_selection(record).is_ok()
                });
                let changed = if mark {
                    fresh
                        && revision != 0
                        && session.as_ref().is_some_and(|session| {
                            state
                                .selection_delivered
                                .insert((session.harness.clone(), session.id.clone()), revision)
                                != Some(revision)
                        })
                } else {
                    true
                };
                let local = if changed {
                    state.selection.clone()
                } else {
                    None
                };
                let local_at = state.selection_at;
                let renderer = state.renderer_stage.clone();
                let renderer_revision = state.renderer_revision;
                let renderer_changed = if mark {
                    renderer
                        .as_ref()
                        .is_some_and(|stage| stage.status == "failed")
                        && session.as_ref().is_some_and(|session| {
                            state.renderer_delivered.insert(
                                (session.harness.clone(), session.id.clone()),
                                renderer_revision,
                            ) != Some(renderer_revision)
                        })
                } else {
                    false
                };
                // Recovery updates the marker without sending fallback instructions.
                if mark
                    && !renderer_changed
                    && let Some(session) = &session
                {
                    state.renderer_delivered.insert(
                        (session.harness.clone(), session.id.clone()),
                        renderer_revision,
                    );
                }
                drop(state);
                if mark {
                    let mut reply = json!({"golf_selection": local, "changed": changed});
                    if renderer.is_some() {
                        reply["renderer_stage"] = json!(renderer);
                        reply["renderer_changed"] = json!(renderer_changed);
                    }
                    return Ok(reply);
                }
                match self.site_push.get_selection()? {
                    Some((value, at)) => Ok(json!({"golf_selection": local,
                        "local_at": local_at, "site_selection": value, "site_at": at})),
                    None => Ok(json!({"golf_selection": local, "local_at": local_at})),
                }
            }
            Request::Message { session, arguments } => {
                self.message_or_close(session.as_ref(), "live_message", arguments)
            }
            Request::Close { session, arguments } => {
                self.message_or_close(session.as_ref(), "live_close", arguments)
            }
            Request::Post { data } => self.post(data),
            Request::Reply { session, id, text } => self.reply(session.as_ref(), &id, &text),
            Request::Stop { session, force } => {
                if !force {
                    self.owner(session.as_ref())?;
                }
                self.stopped.store(true, Ordering::SeqCst);
                self.changed.notify_all();
                Ok(json!({"stopped": true}))
            }
            Request::Begin {
                tool,
                arguments,
                session,
                caller,
            } => {
                let begun = self.begin(&tool, &arguments, session.as_ref())?;
                if let Some(pid) = caller {
                    self.begun_by(pid);
                }
                Ok(json!({"entry": begun.entry, "note": begun.note}))
            }
            Request::Finish { entry, mut outcome } => {
                let known = entry.is_none_or(|(thread, activity)| {
                    self.state()
                        .threads
                        .get(thread)
                        .is_some_and(|t| activity < t.activity.len())
                });
                if !known {
                    return Err(invalid("the page has no such command"));
                }
                self.after(entry, &mut outcome, &AtomicBool::new(false));
                Ok(serde_json::to_value(outcome)?)
            }
            Request::Wait { session, waiter } => Ok(self.wait(&session, waiter)),
            Request::Taken { session, ids } => {
                let mut state = self.state();
                let previous = state.clone();
                if let Some(wake) = state.wake.as_mut() {
                    wake.events
                        .iter_mut()
                        .filter(|e| ids.contains(&e.id) && e.session.as_ref() == Some(&session.id))
                        .for_each(|e| e.taken = true);
                }
                if let Err(error) = self.save_events(&previous, &state, Vec::new()) {
                    eprintln!("golf live: recording taken events: {error}");
                }
                Ok(json!({}))
            }
            Request::SiteConnect {
                rotate_write_key,
                url,
                bearer_token,
                write_key,
            } => self.connect_site(super::site_push::ConnectInput {
                rotate_write_key,
                url,
                bearer_token,
                write_key,
            }),
        }
    }

    /// Attaches the session the page belongs to; a page has one agent session in this release. A
    /// later session of the same Claude Code process takes the page over, with the events not yet
    /// given to the agent.
    pub(crate) fn attach(&self, agent: Agent) -> io::Result<()> {
        let mut state = self.state();
        let previous = state.clone();
        let wake = state
            .wake
            .as_mut()
            .ok_or_else(|| invalid("not a golf live page server"))?;
        if let Some(current) = &wake.agent
            && current.session != agent.session
            && (current.process.is_none() || current.process != agent.process)
        {
            return Err(invalid(format!(
                "this project's page belongs to another agent session ({} {}). One agent session \
                 per project page in this release: continue in that session, or run golf live \
                 stop there and golf live open here. If that session has ended, tell the user \
                 and offer golf live stop --force, then golf live open here",
                current.session.harness, current.session.id
            )));
        }
        let id = agent.session.id.clone();
        for event in wake
            .events
            .iter_mut()
            .filter(|e| e.delivered.is_none() && e.reply.is_none() && e.error.is_none())
            .filter(|e| e.session.as_ref() != Some(&id))
        {
            match event.kind.as_str() {
                "viewer_opened" => event.error = Some("for an earlier session".into()),
                _ => event.session = Some(id.clone()),
            }
        }
        wake.agent = Some(agent);
        let status = wake.progress_status();
        self.save_events(&previous, &state, vec![("agent_status", json!({"agent":status,"confirmed":state.wake.as_ref().map(|w| &w.confirmed).unwrap_or(&Vec::new())}))])?;
        drop(state);
        self.changed.notify_all();
        Ok(())
    }

    /// Refuses a page command from anyone but the agent session the page belongs to, once it has one.
    fn owner(&self, session: Option<&Session>) -> io::Result<()> {
        let state = self.state();
        match (state.wake.as_ref().and_then(Wake::owner), session) {
            (Some(owner), Some(session)) if owner != session => Err(invalid(format!(
                "this project's page belongs to another agent session ({} {})",
                owner.harness, owner.id
            ))),
            (Some(owner), None) => Err(invalid(format!(
                "this project's page belongs to an agent session ({} {}): run this from that \
                 session's shell",
                owner.harness, owner.id
            ))),
            _ => Ok(()),
        }
    }

    pub(super) fn message_or_close(
        self: &Arc<Self>,
        session: Option<&Session>,
        tool: &str,
        arguments: Value,
    ) -> io::Result<Value> {
        self.owner(session)?;
        self.resolved_command(tool, arguments)
    }

    fn resolved_command(self: &Arc<Self>, tool: &str, arguments: Value) -> io::Result<Value> {
        // The golf command that sends a message shows its features in its own process and
        // sandbox; the live process runs nothing for them.
        self.command_with_resolver(tool, arguments, &AtomicBool::new(false), &mut |_| {
            Err(invalid(UNRESOLVED))
        })
    }

    fn status_with_site(&self, session: Option<&Session>) -> io::Result<Value> {
        let mut reply = self.status(session);
        if let Ok(Some(site)) = self.site_push.get_runtime()
            && site["generation"] == self.generation
            && (reply["renderer_stage"].is_null()
                || site["at"].as_u64().unwrap_or(0)
                    > reply["renderer_stage"]["at"].as_u64().unwrap_or(0))
        {
            reply["renderer_stage"] = site;
        }
        Ok(reply)
    }

    pub(crate) fn status(&self, session: Option<&Session>) -> Value {
        let snapshot = self.snapshot();
        let state = self.state();
        let wake = state.wake.as_ref();
        let owner = wake.and_then(Wake::owner);
        let events = wake
            .map(|w| w.events.as_slice())
            .unwrap_or_default()
            .iter()
            .filter(|e| owner.is_some_and(|o| e.session.as_ref() == Some(&o.id)));
        let (undelivered, unanswered): (Vec<_>, Vec<_>) = events
            .filter(|e| e.reply.is_none() && e.error.is_none())
            .partition(|e| e.delivered.is_none());
        let hook_unseen = wake.is_some_and(|w| {
            matches!(
                w.agent.as_ref().and_then(|a| a.route.as_ref()),
                Some(Route::ClaudeHook)
            ) && w.hook.waits == 0
        });
        let published = super::http::Status::read(&self.project.out());
        json!({
            "running": true,
            "generation": self.generation,
            "command_routes": published.as_ref().map(|s| &s.routes),
            "page_access": published.as_ref().map(|s| s.page_access.as_str()).unwrap_or("unavailable"),
            "page_error": published.as_ref().and_then(|s| s.page_error.as_deref()),
            "worker": self.held.get().is_some(),
            "wake": snapshot["agent"]["route"],
            "build": crate::build_id::own(),
            "runtime_id": super::client::runtime_id(),
            "call": self.call_build().map(|build| json!({"build": build})),
            "takes": ["caller", "force", "request_id"],
            "project": snapshot["project"],
            "url": snapshot["url"],
            "site_push": self.site_push.snapshot(),
            "viewer_connected": snapshot["viewer_connected"],
            "agent": snapshot["agent"],
            "same_session": match (owner, session) {
                (Some(owner), Some(session)) => json!(owner == session),
                _ => Value::Null,
            },
            "active_thread": snapshot["active_thread"],
            "presentations": snapshot["presentations"],
            "last_displayed_models": snapshot["last_displayed_models"],
            "renderer_stage": snapshot["renderer_stage"],
            "undelivered": undelivered.iter().map(|e| e.for_agent(None)).collect::<Vec<_>>(),
            "unanswered": unanswered.iter().map(|e| e.for_agent(None)).collect::<Vec<_>>(),
            "warning": hook_unseen.then_some(
                "No Stop hook has waited for this page yet. One starts when your turn ends; if a \
                 turn has ended since golf live open, Claude Code is not running the hook."
            ),
        })
    }

    fn reply(&self, session: Option<&Session>, id: &str, text: &str) -> io::Result<Value> {
        self.owner(session)?;
        let text = text.trim();
        if text.is_empty() || text.len() > MAX_TEXT {
            return Err(invalid("the reply must contain 1–4000 bytes"));
        }
        let (id, code) = match id.split_once('.') {
            Some((id, code)) => (id, Some(code)),
            None => (id, None),
        };
        let mut state = self.state();
        let previous = state.clone();
        let event = state
            .wake
            .as_mut()
            .ok_or_else(|| invalid("not a golf live page server"))?
            .events
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| invalid(format!("the page has no event {id}")))?;
        if event.reply.is_some() {
            return Err(invalid(format!("event {id} is already answered")));
        }
        if event.kind == "viewer_opened" && event.delivered.is_none() {
            return Err(invalid(format!(
                "event {id} has not reached this session through the page yet"
            )));
        }
        event.reply = Some(Reply {
            text: text.to_owned(),
            at: now_ms(),
            session: session.map(|s| s.id.clone()),
        });
        let newly = confirm(&mut state, id, code);
        let is_confirmed = state
            .wake
            .as_ref()
            .is_some_and(|w| w.confirmed_session().is_some());
        let status = state.wake.as_ref().map(Wake::progress_status);
        if let Err(error) = self.save_events(&previous, &state, vec![("agent_status", json!({"agent":status,"confirmed":state.wake.as_ref().map(|w| &w.confirmed).unwrap_or(&Vec::new())}))]) {
            *state = previous;
            return Err(error);
        }
        drop(state);
        self.changed.notify_all();
        Ok(json!({"shown": true, "confirmed": is_confirmed, "newly_confirmed": newly}))
    }

    /// Holds the hook's request until events for its session are due, a newer hook starts, or
    /// `HOOK_POLL` passes.
    fn wait(&self, session: &Session, waiter: Option<u64>) -> Value {
        let mut state = self.state();
        let Some(wake) = state.wake.as_mut() else {
            return json!({"stop": "not a golf live page server"});
        };
        match &wake.agent {
            Some(agent)
                if agent.session == *session && matches!(agent.route, Some(Route::ClaudeHook)) => {}
            _ => return json!({"stop": "this page is not woken by this session's hook"}),
        }
        let newest = wake.hook.waiter.unwrap_or(0);
        let waiter = match waiter {
            Some(waiter) if waiter < newest => return json!({"stop": "a newer hook is waiting"}),
            Some(waiter) => waiter,
            None => {
                wake.hook.waits += 1;
                newest + 1
            }
        };
        wake.hook.waiter = Some(waiter);
        wake.hook.active += 1;
        let until = Instant::now() + HOOK_POLL;
        let reply = loop {
            if state
                .wake
                .as_ref()
                .is_none_or(|w| w.hook.waiter != Some(waiter))
            {
                break json!({"stop": "a newer hook is waiting"});
            }
            let due = due(&state);
            if !due.is_empty() {
                let previous = state.clone();
                let wake = state.wake.as_mut().expect("wake exists for due events");
                let events = due
                    .iter()
                    .map(|&index| wake.events[index].deliver(Route::ClaudeHook.name()))
                    .collect::<Vec<_>>();
                if let Err(error) = self.save_events(&previous, &state, Vec::new()) {
                    eprintln!("golf live: recording delivered events: {error}");
                }
                break json!({"events": events, "waiter": waiter});
            }
            if Instant::now() >= until || self.stopped.load(Ordering::SeqCst) {
                break json!({"events": [], "waiter": waiter});
            }
            state = self
                .changed
                .wait_timeout(state, WAIT_POLL)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        };
        if let Some(wake) = state.wake.as_mut() {
            wake.hook.active -= 1;
            wake.hook.last = Some(Instant::now());
        }
        drop(state);
        // The page shows whether a hook is waiting.
        self.changed.notify_all();
        reply
    }

    /// Starts one Codex turn with the events due, where the route is Codex's; the hook takes them
    /// otherwise.
    pub(super) fn deliver(self: &Arc<Self>) {
        let (route, events) = {
            let mut state = self.state();
            let due = due(&state);
            let previous = state.clone();
            let Some(wake) = state.wake.as_mut() else {
                return;
            };
            let Some(Route::Codex(route)) = wake.agent.as_ref().and_then(|a| a.route.clone())
            else {
                return;
            };
            if due.is_empty() {
                return;
            }
            let events = due
                .iter()
                .map(|&index| {
                    let event = &mut wake.events[index];
                    event.sending = true;
                    (event.id.clone(), event.deliver(route.name()))
                })
                .collect::<Vec<_>>();
            if let Err(error) = self.save_events(&previous, &state, Vec::new()) {
                eprintln!("golf live: recording delivered events: {error}");
            }
            (route, events)
        };
        let live = self.clone();
        let spawned = std::thread::Builder::new()
            .name("golf-live-codex".into())
            .spawn(move || {
                let (ids, values): (Vec<_>, Vec<_>) = events.into_iter().unzip();
                let result = route.deliver(&json!({"events": values}));
                let mut state = live.state();
                let previous = state.clone();
                if let Some(wake) = state.wake.as_mut() {
                    let error = result.err().map(|e| e.to_string());
                    for event in wake.events.iter_mut().filter(|e| ids.contains(&e.id)) {
                        event.sending = false;
                        event.taken = error.is_none();
                        if error.is_some() {
                            event.delivered = None;
                            event.error = Some("delivery failed".into());
                        }
                    }
                    // The turn may have started anyway, so nothing is sent again, and no later
                    // event is sent until golf live open finds a route.
                    if let (Some(error), Some(agent)) = (&error, &mut wake.agent) {
                        agent.route = None;
                        agent.reason = Some(format!("delivering to Codex failed: {error}"));
                    }
                }
                let status = state.wake.as_ref().map(Wake::progress_status);
                if let Err(error) = live.save_events(&previous, &state, vec![("agent_status", json!({"agent":status,"confirmed":state.wake.as_ref().map(|w| &w.confirmed).unwrap_or(&Vec::new())}))]) {
                    eprintln!("golf live: recording a delivered event: {error}");
                }
                drop(state);
                live.changed.notify_all();
            });
        if let Err(error) = spawned {
            eprintln!("golf live: starting delivery: {error}");
        }
    }

    pub(super) fn record_command(
        &self,
        mut state: MutexGuard<'_, State>,
        tool: &str,
        arguments: &Value,
    ) -> io::Result<(usize, usize)> {
        let previous = state.clone();
        ensure_thread(&mut state);
        let thread = state.active.ok_or_else(|| invalid("no active thread"))?;
        let activity = state.threads[thread].activity.len();
        state.threads[thread].activity.push(Activity {
            id: activity,
            tool: tool.to_owned(),
            started: now(),
            finished: None,
            phase: None,
            arguments: arguments.clone(),
            result: None,
            error: false,
            presentation: super::Presentation::default(),
            awaits_capture: false,
            headless_capture: false,
        });
        let mut events = Vec::new();
        if previous.active.is_none() {
            events.push(("thread_opened", json!(&state.threads[thread])));
        }
        events.push(super::progress::activity(
            "activity_started",
            thread,
            &state.threads[thread].activity[activity],
        ));
        if let Err(error) = self.save_events(&previous, &state, events) {
            *state = previous;
            return Err(error);
        }
        drop(state);
        self.changed.notify_all();
        Ok((thread, activity))
    }
}

/// `agent` with its Codex route found again by this process: the command that asked may run in a
/// sandbox this server does not, and the server uses the route.
fn probed_here(mut agent: Agent) -> Agent {
    if let Some(Route::Codex(route)) = &agent.route {
        let home: PathBuf = route.home.clone();
        match codex::probe(&home, &agent.session.id) {
            Ok(route) => agent.route = Some(Route::Codex(route)),
            Err(e) => {
                agent.route = None;
                agent.reason = Some(e.to_string());
            }
        }
    }
    agent
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::live::claude;
    use crate::live::client;
    use crate::project::Project;

    #[test]
    fn duplicate_request_waits_without_holding_the_requests_lock() {
        let page = Page::new("duplicate-pending", false);
        let state = page.live.state();
        let id = "0123456789abcdef0123456789abcdef";
        let body = json!({"request":"status", "session":null, "request_id":id});
        let live = page.live.clone();
        let first_body = body.clone();
        let first = std::thread::spawn(move || live.agent_request(first_body));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !page
            .live
            .requests
            .try_lock()
            .is_ok_and(|requests| requests.outcomes.contains_key(id))
        {
            assert!(
                Instant::now() < deadline,
                "first request did not register without holding the requests lock"
            );
            std::thread::yield_now();
        }
        let (signal, entered) = std::sync::mpsc::channel();
        *calls::lock(&page.live.duplicate_waiting) = Some(signal);
        let live = page.live.clone();
        let duplicate = std::thread::spawn(move || live.agent_request(body));
        entered
            .recv_timeout(Duration::from_secs(5))
            .expect("duplicate entered the waiting branch");
        drop(state);
        let (done, result) = std::sync::mpsc::channel();
        let completion = std::thread::spawn(move || {
            let first = first.join().expect("first request thread");
            let second = duplicate.join().expect("duplicate request thread");
            let _ = done.send((first, second));
        });
        let (first, second) = result
            .recv_timeout(Duration::from_secs(5))
            .expect("both requests complete without waiting for the retry timeout");
        assert_eq!(
            first.expect("first status"),
            second.expect("duplicate status")
        );
        completion.join().expect("completion thread");
    }

    struct Page {
        live: Arc<Live>,
        folder: PathBuf,
    }

    impl Page {
        /// A `golf live` page server for a new project; `http` also serves it.
        fn new(name: &str, http: bool) -> Self {
            let folder =
                std::env::temp_dir().join(format!("golf-wake-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).expect("make the test project");
            let live = Live::new(Project::new(&folder));
            live.serve_commands();
            match http {
                true => {
                    live.start_with_assets(Some(folder.clone()), None, &mut None)
                        .expect("serve the page");
                }
                false => live.state().enabled = true,
            }
            Self { live, folder }
        }

        fn request(&self, body: Value) -> io::Result<Value> {
            self.live.agent_request(body)
        }

        fn ready(&self) {
            self.live
                .browser(json!({"action": "ready", "hidden": false}))
                .expect("the viewer opens");
        }

        fn write(&self, text: &str) {
            self.live
                .browser(json!({"action": "message", "text": text}))
                .expect("the user writes");
        }

        fn status(&self) -> Value {
            self.live.status(None)
        }
    }

    impl Drop for Page {
        fn drop(&mut self) {
            self.live.stopped.store(true, Ordering::SeqCst);
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    #[test]
    fn a_resent_request_id_gets_the_first_outcome_and_runs_once() {
        let page = Page::new("resent", false);
        let id = "0123456789abcdef0123456789abcdef";
        let begin = json!({"request":"begin", "tool":"build", "arguments":{}, "request_id": id});
        let first = page.request(begin.clone()).expect("begin");
        assert_eq!(page.request(begin).expect("begin again"), first);
        let other = page
            .request(json!({"request":"begin", "tool":"build", "arguments":{},
                "request_id": "f".repeat(32)}))
            .expect("another begin");
        assert_eq!(
            (&first["entry"], &other["entry"]),
            (&json!([0, 0]), &json!([0, 1]))
        );
        let finish = json!({"request":"finish", "entry":[9, 9], "outcome":{"value":{}, "images":[], "error":false},
            "request_id": "e".repeat(32)});
        let refused = page.request(finish.clone()).expect_err("no such command");
        assert_eq!(
            page.request(finish)
                .expect_err("the same refusal")
                .to_string(),
            refused.to_string()
        );
        assert!(
            page.request(json!({"request":"status", "session":null, "request_id":"short"}))
                .is_err()
        );
        assert!(
            page.status()["takes"]
                .as_array()
                .is_some_and(|t| t.contains(&json!("request_id")))
        );
    }

    #[test]
    fn a_running_request_survives_a_full_cache_and_retries_get_its_outcome() {
        let mut requests = Requests::default();
        assert!(matches!(requests.seen("a"), Seen::New));
        let pending = match requests.seen("a") {
            Seen::Running(pending) => pending,
            _ => panic!("the request must still be running"),
        };
        for n in 0..REMEMBERED_REQUESTS {
            let id = n.to_string();
            assert!(matches!(requests.seen(&id), Seen::New));
            requests.done(&id, Ok(json!(n)));
        }
        requests.done("a", Ok(json!({"done": true})));
        assert_eq!(
            pending.wait("a", Duration::ZERO).expect("first outcome"),
            json!({"done": true})
        );
        match requests.seen("a") {
            Seen::Done(outcome) => {
                assert_eq!(restore(outcome).expect("retry"), json!({"done": true}))
            }
            _ => panic!("retry must get the completed request"),
        }
        assert!(matches!(requests.seen("0"), Seen::New));
    }

    #[test]
    fn retries_wait_for_the_first_outcome_or_report_its_state() {
        let pending = Arc::new(Pending::default());
        let timed_out = pending
            .wait("a", Duration::ZERO)
            .expect_err("still running");
        assert!(timed_out.to_string().contains("will be recorded there"));
        pending.finish(Ok(json!({"first": true})));
        assert_eq!(
            pending.wait("a", Duration::ZERO).expect("first outcome"),
            json!({"first": true})
        );
    }

    #[test]
    fn dropped_handler_and_oversize_reply_do_not_run_again() {
        let page = Page::new("failed-handler", false);
        let id = "a".repeat(32);
        let body = json!({"request":"status", "session":null, "request_id":id});
        let mut requests = calls::lock(&page.live.requests);
        assert!(matches!(requests.seen(&id), Seen::New));
        drop(requests);
        drop(RequestGuard {
            requests: &page.live.requests,
            id: id.clone(),
        });
        let unknown = page.request(body.clone()).expect_err("unknown outcome");
        assert!(unknown.to_string().contains("outcome is unknown"));
        assert_eq!(
            page.request(body).expect_err("same outcome").to_string(),
            unknown.to_string()
        );

        let oversized = "b".repeat(32);
        let large = json!({"request":"status", "session":null, "request_id":oversized});
        let saved = json!({"data": "x".repeat(MAX_REMEMBERED_REPLY)});
        let mut requests = calls::lock(&page.live.requests);
        assert!(matches!(requests.seen(&oversized), Seen::New));
        requests.done(&oversized, remember(&oversized, &Ok(saved.clone())));
        drop(requests);
        assert!(
            page.request(large)
                .expect_err("too large to keep")
                .to_string()
                .contains("reply too large")
        );
        assert!(serde_json::to_vec(&saved).expect("serialize reply").len() > MAX_REMEMBERED_REPLY);
    }

    #[test]
    fn commands_run_with_no_viewer_and_with_an_unanswered_question() {
        let page = Page::new("unblocked", false);
        let first = page
            .request(json!({"request":"begin", "tool":"build", "arguments":{}}))
            .expect("start a command with no viewer");
        assert_eq!(first["entry"], json!([0, 0]));
        page.request(json!({"request":"close", "arguments":{
            "summary":"Plate done", "questions":[{"text":"Keep it?"}]
        }}))
        .expect("close with a question");
        let second = page
            .request(json!({"request":"begin", "tool":"build", "arguments":{}}))
            .expect("start a command with a pending question");
        assert_eq!(second["entry"], json!([1, 0]));
    }

    fn claude(id: &str, process: &str) -> Agent {
        Agent {
            session: Session {
                harness: "claude-code".into(),
                id: id.into(),
            },
            route: Some(Route::ClaudeHook),
            reason: None,
            process: Some(process.into()),
        }
    }

    fn session(id: &str) -> Value {
        json!({"harness": "claude-code", "id": id})
    }

    #[test]
    fn selection_action_stores_the_latest_value_for_each_session() {
        let page = Page::new("selection", false);
        let first = json!({"format":5,"generation":page.live.generation,"version":null,"at":1,"groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,"sections":[{"name":"user","plane":[0,0,1,2],"by":"user","on":false}],"omitted":0,"unsupported":0});
        page.live
            .browser(json!({"action": "selection", "value": first}))
            .expect("store selection");
        let request =
            |id, mark| json!({"request": "selection", "session": session(id), "mark": mark});
        assert_eq!(
            page.request(request("a", true)).expect("first delivery"),
            json!({"golf_selection": first, "changed": true})
        );
        assert_eq!(
            page.request(request("a", true)).expect("already delivered"),
            json!({"golf_selection": null, "changed": false})
        );
        assert_eq!(
            page.request(request("b", true)).expect("other session"),
            json!({"golf_selection": first, "changed": true})
        );
        let next = json!({"format":5,"generation":page.live.generation,"version":null,"at":1,"groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,"sections":[{"name":"cut","plane":[1,0,0,3],"by":"agent","on":true}],"omitted":0,"unsupported":0});
        page.live
            .browser(json!({"action": "selection", "value": next}))
            .expect("replace selection");
        assert_eq!(
            page.request(request("a", true)).expect("changed selection"),
            json!({"golf_selection": next, "changed": true})
        );
        assert_eq!(
            page.request(request("a", false)).expect("CLI reads latest"),
            json!({"golf_selection": next, "local_at": page.live.state().selection_at})
        );
        page.live
            .browser(json!({"action": "selection", "value": null}))
            .expect("clear selection");
        assert_eq!(
            page.request(request("a", true)).expect("deliver clear"),
            json!({"golf_selection": null, "changed": true})
        );
        assert_eq!(
            page.request(request("a", true))
                .expect("clear delivered once"),
            json!({"golf_selection": null, "changed": false})
        );
        assert_eq!(
            page.request(request("a", false))
                .expect("CLI reads cleared selection"),
            json!({"golf_selection": null, "local_at": page.live.state().selection_at})
        );
    }

    #[test]
    fn prompt_hook_prints_selection_once_per_change_and_uses_stdin_session() {
        let page = Page::new("prompt-selection", true);
        let no_env = |_: &str| None;
        let input = |id| format!(r#"{{"hook_event_name":"UserPromptSubmit","session_id":"{id}"}}"#);
        let selection = json!({"format":5,"generation":page.live.generation,"version":null,"at":1,"groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,"sections":[{"name":"user","plane":[0,0,1,2],"by":"user","on":false}],"omitted":0,"unsupported":0});
        page.live
            .browser(json!({"action": "selection", "value": selection}))
            .expect("post selection");
        let expected = json!({"hookSpecificOutput": {
            "hookEventName": "UserPromptSubmit",
            "additionalContext": format!("The user's selection on the golf page (format 5):\n{selection}\nSection \"user\" (user, off): [0,0,1,2]")
        }});
        assert_eq!(
            claude::prompt_hook(&page.folder, &input("a"), &no_env),
            Some(expected.clone())
        );
        assert_eq!(
            claude::prompt_hook(&page.folder, &input("a"), &no_env),
            None
        );
        assert_eq!(
            claude::prompt_hook(&page.folder, &input("b"), &no_env),
            Some(expected.clone())
        );
        page.live
            .browser(json!({"action": "selection", "value": selection}))
            .expect("new revision");
        assert_eq!(
            claude::prompt_hook(&page.folder, &input("a"), &no_env),
            Some(expected)
        );
        page.live
            .browser(json!({"action": "selection", "value": null}))
            .expect("clear");
        let cleared = json!({"hookSpecificOutput": {
            "hookEventName": "UserPromptSubmit",
            "additionalContext": "The user's selection on the golf page was cleared."
        }});
        assert_eq!(
            claude::prompt_hook(&page.folder, &input("a"), &no_env),
            Some(cleared)
        );
        assert_eq!(
            claude::prompt_hook(&page.folder, &input("a"), &no_env),
            None
        );
        assert_eq!(
            claude::prompt_hook(
                &page.folder,
                r#"{"hook_event_name":"Stop","session_id":"a"}"#,
                &no_env
            ),
            None
        );
    }

    #[test]
    fn prompt_hook_delivers_selection_and_renderer_failure_independently() {
        let page = Page::new("prompt-renderer", true);
        let no_env = |_: &str| None;
        let input = r#"{"hook_event_name":"UserPromptSubmit","session_id":"a"}"#;
        let selection = json!({"format":5,"generation":page.live.generation,"version":null,"at":0,
            "groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,"sections":[],"omitted":0,"unsupported":0});
        let report = |status: &str, error: Option<&str>| {
            json!({
                "action":"project_display", "generation":page.live.generation,
                "page":"stage", "catalog_id":null, "models":{},
                "renderer":{"status":status,"error":error},
            })
        };
        page.live
            .browser(json!({"action":"selection","value":selection}))
            .expect("selection report is valid");
        page.live
            .browser(report("failed", Some("WebGL context lost")))
            .expect("failure report is valid");
        let first = claude::prompt_hook(&page.folder, input, &no_env)
            .expect("the prompt includes the selection and failure");
        let text = first["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .expect("the prompt includes text");
        assert!(text.contains("The user's selection on the golf page"));
        assert!(text.contains("Renderer stage failed: WebGL context lost."));
        assert_eq!(claude::prompt_hook(&page.folder, input, &no_env), None);
        page.live
            .browser(report("ready", None))
            .expect("recovery report is valid");
        assert_eq!(claude::prompt_hook(&page.folder, input, &no_env), None);
        page.live
            .browser(report("failed", Some("WebGL context lost")))
            .expect("new failure report is valid");
        let changed = claude::prompt_hook(&page.folder, input, &no_env)
            .expect("the prompt includes the changed failure");
        let text = changed["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .expect("the changed prompt includes text");
        assert!(text.starts_with("Renderer stage failed: WebGL context lost."));
        assert!(!text.contains("The user's selection"));
    }

    #[test]
    fn prompt_hook_prints_nothing_without_a_server() {
        let page = Page::new("prompt-offline", false);
        assert_eq!(
            claude::prompt_hook(
                &page.folder,
                r#"{"hook_event_name":"UserPromptSubmit","session_id":"a"}"#,
                &|_| None
            ),
            None
        );
    }

    #[test]
    fn live_selection_uses_receipt_time_not_browser_clock() {
        let page = Page::new("selection-clock", false);
        let future = 9_007_199_254_740_991_u64;
        page.live
            .browser(json!({"action":"selection","value":{
                "format":5,"generation":page.live.generation,"version":null,"at":future,"groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,"sections":[],"omitted":0,"unsupported":0
            }}))
            .expect("store future browser timestamp");
        assert_ne!(page.live.state().selection_at, future);
        page.live
            .browser(json!({"action":"selection","value":null}))
            .expect("clear");
        assert_ne!(page.live.state().selection_at, future);
    }

    #[test]
    fn stale_generation_is_not_stored_or_marked_delivered() {
        let page = Page::new("selection-stale", false);
        let stale = json!({"format":5,"generation":"old","version":null,"at":1,"groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,"sections":[],"omitted":0,"unsupported":0});
        assert_eq!(
            page.live
                .browser(json!({"action":"selection","value":stale}))
                .expect_err("stale browser selection refused")
                .to_string(),
            "selection generation does not match the current page"
        );
        let current = json!({"format":5,"generation":page.live.generation,"version":null,"at":1,"groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,"sections":[],"omitted":0,"unsupported":0});
        page.live
            .browser(json!({"action":"selection","value":current}))
            .expect("current selection");
        page.live.state().selection = Some(stale);
        assert_eq!(
            page.request(json!({"request":"selection","session":session("a"),"mark":true}))
                .expect("stale record ignored"),
            json!({"golf_selection":null,"changed":false})
        );
        page.live.state().selection = Some(current.clone());
        assert_eq!(
            page.request(json!({"request":"selection","session":session("a"),"mark":true}))
                .expect("fresh record delivered"),
            json!({"golf_selection":current,"changed":true})
        );
    }

    #[test]
    fn invalid_sections_are_not_stored_or_delivered() {
        let page = Page::new("selection-sections", false);
        let record = json!({"format":5,"generation":page.live.generation,"version":null,"at":1,
            "groups":[],"tree":{"selected":null,"hidden":[]},"revisions":null,
            "sections":[{"name":"user","plane":[0,0,1,2],"by":"user","on":false}],
            "omitted":0,"unsupported":0});
        page.live
            .browser(json!({"action":"selection","value":record}))
            .expect("valid sections");
        let mut broken = record.clone();
        broken["sections"][0]["plane"] = json!([0, 0, 2, 2]);
        assert_eq!(
            page.live
                .browser(json!({"action":"selection","value":broken}))
                .expect_err("invalid plane refused")
                .to_string(),
            "selection requires a valid format 5 record or null"
        );
        assert_eq!(page.live.state().selection, Some(record));
        page.live.state().selection = Some(broken);
        assert_eq!(
            page.request(json!({"request":"selection","session":session("a"),"mark":true}))
                .expect("invalid stored record ignored"),
            json!({"golf_selection":null,"changed":false})
        );
    }

    #[test]
    fn selection_action_refuses_old_formats_and_oversized_values() {
        let page = Page::new("selection-invalid", false);
        assert_eq!(
            page.live
                .browser(json!({"action": "selection", "value": {"format": 1}}))
                .expect_err("format 1 selection is refused")
                .to_string(),
            "golf selection requires format 5; reload the page to replace an older selection"
        );
        for format in [2, 3, 4, 6] {
            assert_eq!(
                page.live
                    .browser(json!({"action":"selection","value":{"format":format}}))
                    .expect_err("old or unknown format refused")
                    .to_string(),
                "golf selection requires format 5; reload the page to replace an older selection"
            );
        }
        assert_eq!(
            page.live
                .browser(json!({"action": "selection", "value": {"format":5,"generation":page.live.generation,"version":null,"at":1,"groups":[],"tree":{"selected":null,"hidden":[{"artifact":"x".repeat(1_048_576),"fingerprint":"f","model":"m"}]},"revisions":null,"sections":[],"omitted":0,"unsupported":0}}))
                .expect_err("oversized selection is refused")
                .to_string(),
            "selection exceeds 1 MiB"
        );
    }

    #[test]
    fn an_unresolved_feature_link_from_a_golf_command_is_refused() {
        let page = Page::new("unresolved", false);
        *page.live.endpoint.lock().expect("the endpoint") = Some("http://test".into());
        let settings =
            crate::settings::Settings::resolve(&Default::default(), &|_| None, &Default::default())
                .expect("the default settings");
        page.live
            .hold(crate::server::Server::new(
                page.live.project.clone(),
                settings,
            ))
            .expect("hold a worker");
        let link =
            json!({"show_features": [{"part": "plate", "id": "Hole(1v1)"}], "artifact": "plate"});
        for request in ["message", "close"] {
            let refused = page
                .request(json!({"request": request, "session": null,
                    "arguments": {"message": "A hole", "summary": "A hole", "links": {"hole": link}}}))
                .expect_err("an unresolved link is refused");
            assert_eq!(refused.to_string(), UNRESOLVED);
        }
        let _ = fs::remove_file(page.live.project.out().join(super::super::call::TOKEN_FILE));
    }

    #[test]
    fn a_page_belongs_to_one_agent_session_or_a_later_one_of_the_same_process() {
        let page = Page::new("one", false);
        page.request(json!({"request": "attach", "agent": claude("a", "10")}))
            .expect("the first session attaches");
        let refused = page
            .request(json!({"request": "attach", "agent": claude("b", "11")}))
            .expect_err("a session of another process is refused");
        assert!(
            refused.to_string().contains("another agent session")
                && refused.to_string().contains("If that session has ended")
                && refused.to_string().contains("golf live stop --force"),
            "{refused}"
        );
        for from in [session("b"), Value::Null] {
            let message =
                json!({"request": "message", "session": from, "arguments": {"message": "Hi"}});
            assert!(page.request(message).is_err());
        }
        page.write("Hello");
        let id = page.status()["undelivered"][0]["id"].clone();
        let reply = json!({"request": "reply", "session": null, "id": id, "text": "Seen"});
        assert!(page.request(reply).is_err());
        page.request(json!({"request": "attach", "agent": null}))
            .expect("a command outside an agent changes nothing");
        assert_eq!(page.status()["agent"]["session"], "a");
        // After /clear, a new session of the same Claude Code process takes the page and its
        // message.
        page.request(json!({"request": "attach", "agent": claude("c", "10")}))
            .expect("the same process takes over");
        let status = page.status();
        assert_eq!(status["agent"]["session"], "c");
        assert_eq!(status["undelivered"][0]["id"], id);
    }

    #[test]
    fn a_cad_command_with_no_viewer_runs_and_is_shown_in_a_thread() {
        let page = Page::new("cad", false);
        page.request(json!({"request": "attach", "agent": claude("a", "10")}))
            .expect("attach");
        let begun = page
            .request(
                json!({"request": "begin", "tool": "build", "arguments": {"script": "a.py"},
                "session": session("a")}),
            )
            .expect("not refused without a viewer");
        assert_eq!(begun["entry"], json!([0, 0]));
        let outcome = Outcome {
            value: json!({"version": 1}),
            images: vec![],
            error: false,
        };
        let finished = page
            .request(json!({"request": "finish", "entry": [0, 0], "outcome": outcome}))
            .expect("the command is recorded");
        assert_eq!(finished["value"]["version"], 1);
        assert_eq!(
            finished["value"]["live"]["message"],
            "A command ran before a thread was named."
        );
        assert!(
            finished["value"]["live"]["reminder"]
                .as_str()
                .is_some_and(|r| r.contains("golf live message") && r.contains("Commands"))
        );
        let unknown = json!({"request": "finish", "entry": [5, 0], "outcome": outcome});
        assert!(page.request(unknown).is_err());
        // Another kind of command goes into the same thread, which is named after neither.
        let inspected = page
            .request(
                json!({"request": "begin", "tool": "inspect", "arguments": {},
                "session": session("a")}),
            )
            .expect("a second command");
        assert_eq!(inspected["entry"], json!([0, 1]));
        let snapshot = page.live.snapshot();
        let thread = &snapshot["threads"][0];
        assert_eq!(thread["title"], "Commands");
        assert_eq!(
            thread["message"],
            "A command ran before a thread was named."
        );
        assert_eq!(thread["session"], "a");
        assert_eq!(thread["activity"][0]["result"]["version"], 1);
        assert_eq!(
            [
                &thread["activity"][0]["tool"],
                &thread["activity"][1]["tool"]
            ],
            ["build", "inspect"]
        );
        let note = page
            .request(json!({"request": "message", "session": session("a"),
                "arguments": {"message": "Next"}}))
            .expect("a note in the open thread");
        assert_eq!(
            (note["thread"].clone(), note["note"].clone()),
            (json!(0), json!(true))
        );
        assert!(note.get("ready_to_continue").is_none() && note.get("next_action").is_none());
        let other = page
            .request(json!({"request": "begin", "tool": "build", "arguments": {}, "session": session("b")}))
            .expect("another session's command runs");
        assert_eq!(other["entry"], Value::Null);
        assert!(other["note"].is_string());
        let context = page
            .request(json!({"request": "begin", "tool": "context", "arguments": {}}))
            .expect("other commands are not shown");
        assert_eq!(context["entry"], Value::Null);
    }

    #[test]
    fn only_an_answer_with_the_delivery_code_confirms_the_wake() {
        let page = Page::new("hook", false);
        page.request(json!({"request": "attach", "agent": claude("a", "10")}))
            .expect("attach");
        page.ready();
        page.ready();
        let opened = page.status()["undelivered"][0]["id"].clone();
        let early =
            json!({"request": "reply", "session": session("a"), "id": opened, "text": "Hi"});
        assert!(
            page.request(early).is_err(),
            "the test event has not reached the session"
        );
        page.write("Hello");
        let waited = page
            .request(json!({"request": "wait", "session": session("a"), "waiter": null}))
            .expect("the hook waits");
        assert_eq!(waited["waiter"], 1);
        let events = waited["events"].as_array().expect("events");
        assert_eq!(
            events.iter().map(|e| e["kind"].clone()).collect::<Vec<_>>(),
            [json!("viewer_opened"), json!("message")]
        );
        let coded = |index: usize| events[index]["id"].as_str().expect("an id").to_owned();
        assert!(coded(0).starts_with(opened.as_str().expect("an id")) && coded(0).contains('.'));
        assert_eq!(page.status()["agent"]["waiting"], true);
        let older = page
            .request(json!({"request": "wait", "session": session("a"), "waiter": 0}))
            .expect("an older hook asks");
        assert_eq!(older["stop"], "a newer hook is waiting");
        let stranger = page
            .request(json!({"request": "wait", "session": session("b"), "waiter": null}))
            .expect("another session's hook asks");
        assert!(stranger["stop"].is_string());
        // An answer with the id `status` gives, not the one the route gave, does not confirm.
        let plain = page.status()["unanswered"][1]["id"].clone();
        let shown = page
            .request(
                json!({"request": "reply", "session": session("a"), "id": plain, "text": "Ok"}),
            )
            .expect("the reply is shown");
        assert_eq!(shown["confirmed"], false);
        let replied = page
            .request(json!({"request": "reply", "session": session("a"), "id": coded(0), "text": "Hello"}))
            .expect("the reply is shown");
        assert_eq!(
            (
                replied["confirmed"].clone(),
                replied["newly_confirmed"].clone()
            ),
            (json!(true), json!(true))
        );
        let again =
            json!({"request": "reply", "session": session("a"), "id": coded(0), "text": "Again"});
        assert!(page.request(again).is_err());
        page.ready();
        assert_eq!(page.status()["undelivered"], json!([]));
        // A page server started after the confirmation needs its own.
        page.live.state().wake.as_mut().expect("golf live").started = now_ms() + 1;
        let agent = page.status()["agent"].clone();
        assert_eq!(agent["confirmed"], false);
        assert_eq!(agent["confirmed_before"]["event"], opened);
        page.ready();
        assert_eq!(page.status()["undelivered"][0]["kind"], "viewer_opened");
    }

    #[test]
    fn a_headless_page_is_never_the_user_viewing_or_confirming() {
        let page = Page::new("headless", false);
        page.request(json!({"request": "attach", "agent": claude("a", "10")}))
            .expect("attach");
        page.live
            .browser(json!({"action": "ready", "page": "bot", "hidden": false, "headless": true}))
            .expect("a headless browser opens the page");
        assert_eq!(page.status()["viewer_connected"], false);
        assert_eq!(page.status()["undelivered"], json!([]));
        assert!(page.live.state().open().next().is_some());
        // An answer to an event cannot confirm the wake while only a headless page is open.
        page.write("Hello");
        let waited = page
            .request(json!({"request": "wait", "session": session("a"), "waiter": null}))
            .expect("the hook waits");
        let id = waited["events"][0]["id"].clone();
        let replied = page
            .request(json!({"request": "reply", "session": session("a"), "id": id, "text": "Hi"}))
            .expect("the reply is shown");
        assert_eq!(replied["confirmed"], false);
        page.ready();
        assert_eq!(page.status()["viewer_connected"], true);
    }

    #[test]
    fn events_the_hook_does_not_say_it_took_are_given_again() {
        let page = Page::new("taken", false);
        page.request(json!({"request": "attach", "agent": claude("a", "10")}))
            .expect("attach");
        page.write("Hello");
        let wait = json!({"request": "wait", "session": session("a"), "waiter": null});
        let first = page.request(wait.clone()).expect("the hook waits");
        let id = first["events"][0]["id"].as_str().expect("an id").to_owned();
        {
            let mut state = page.live.state();
            let event = &mut state.wake.as_mut().expect("golf live").events[0];
            event.delivered = event.delivered.map(|d| d - TAKE_WINDOW - 1);
            assert_eq!(due(&state), [0]);
        }
        let plain = id.split('.').next().expect("an id");
        page.request(json!({"request": "taken", "session": session("a"), "ids": [plain]}))
            .expect("the hook took it");
        assert_eq!(due(&page.live.state()), Vec::<usize>::new());
    }

    #[test]
    fn answers_wait_until_the_thread_has_no_open_question() {
        let page = Page::new("answers", false);
        page.request(json!({"request": "attach", "agent": claude("a", "10")}))
            .expect("attach");
        page.request(json!({"request": "message", "session": session("a"),
            "arguments": {"message": "Check the wall"}}))
            .expect("a thread opens");
        page.request(
            json!({"request": "close", "session": session("a"), "arguments": {
            "summary": "Done", "questions": [{"text": "Thicker?", "options": ["Yes", "No"]},
                {"text": "Rounder?"}]}}),
        )
        .expect("the thread closes with two questions");
        let answer = |question: usize, text: &str| {
            page.live
                .browser(
                    json!({"action": "answer", "thread": 0, "question": question, "answer": text}),
                )
                .expect("the user answers");
        };
        answer(0, "Yes");
        assert_eq!(due(&page.live.state()), Vec::<usize>::new());
        answer(1, "No");
        assert_eq!(due(&page.live.state()), [0, 1]);
        let undelivered = page.status()["undelivered"].clone();
        assert_eq!(undelivered[0]["option"], "Yes");
        assert_eq!(undelivered[0]["question_text"], "Thicker?");
        // A new thread does not wait for answers under golf live.
        page.request(json!({"request": "message", "session": session("a"),
            "arguments": {"message": "Next"}}))
            .expect("a new thread");

        let folder = std::env::temp_dir().join(format!("golf-wake-mcp-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("make the test project");
        let mcp = Live::new(Project::new(&folder));
        mcp.state().enabled = true;
        assert!(
            mcp.browser(json!({"action": "message", "text": "Hi"}))
                .is_err()
        );
        let refused = mcp
            .agent_request(json!({"request": "status", "session": null}))
            .expect_err("a page without a live worker takes no agent requests");
        assert_eq!(refused.kind(), io::ErrorKind::Unsupported);
        fs::remove_dir_all(folder).expect("remove the test project");
    }

    #[test]
    fn over_http_the_hook_exits_2_only_with_an_event_for_its_session() {
        let page = Page::new("http", true);
        let root: &Path = &page.folder;
        page.request(json!({"request": "attach", "agent": claude("a", "10")}))
            .expect("attach");
        let stop = r#"{"session_id":"a","hook_event_name":"Stop"}"#;
        let quick = |name: &str| (name == "GOLF_LIVE_HOOK_SECONDS").then(|| "0".to_owned());
        assert_eq!(claude::hook(root, stop, &quick), 0);
        page.write("Hello");
        let none = |_: &str| None;
        assert_eq!(
            claude::hook(
                root,
                r#"{"session_id":"b","hook_event_name":"Stop"}"#,
                &none
            ),
            0
        );
        // Not a Stop hook's input, or not started by Claude Code: a run from the agent's shell.
        assert_eq!(claude::hook(root, r#"{"session_id":"a"}"#, &none), 0);
        if cfg!(target_os = "linux") {
            let me = std::process::id().to_string();
            let shell = move |name: &str| (name == "CLAUDE_PID").then(|| me.clone());
            assert_eq!(claude::hook(root, stop, &shell), 0);
        }
        assert_eq!(claude::hook(root, stop, &none), 2);
        let status = page.status();
        assert_eq!(status["undelivered"], json!([]));
        assert_eq!(status["unanswered"][0]["text"], "Hello");
        assert!(
            page.live.state().wake.as_ref().expect("golf live").events[0].taken,
            "the hook said it took the event"
        );

        let shown = client::report(
            root,
            Some(Session {
                harness: "claude-code".into(),
                id: "a".into(),
            }),
            "build",
            &json!({"script": "a.py"}),
            &crate::settings::Settings::resolve(
                &Default::default(),
                &|_| None,
                &Default::default(),
            )
            .expect("the default settings"),
            false,
            || Outcome {
                value: json!({"version": 1}),
                images: vec![],
                error: false,
            },
        );
        assert_eq!(shown.value["live"]["thread"], 0, "{}", shown.value);
        assert_eq!(
            page.live.snapshot()["threads"][0]["activity"][0]["tool"],
            "build"
        );
        assert!(super::super::http::served(&page.live.project.out()));
    }

    #[test]
    fn a_failed_codex_delivery_takes_the_route_away() {
        let page = Page::new("codex", false);
        let route = codex::Route {
            transport: codex::Transport::Daemon,
            home: page.folder.join("no-codex"),
            thread: "t".into(),
            owner: "daemon:1".into(),
            version: None,
        };
        page.live
            .attach(Agent {
                session: Session {
                    harness: "codex".into(),
                    id: "t".into(),
                },
                route: Some(Route::Codex(route)),
                reason: None,
                process: None,
            })
            .expect("attach");
        assert_eq!(page.status()["agent"]["waiting"], true);
        page.write("Hello");
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut state = page.live.state();
        while state.wake.as_ref().expect("golf live").events[0]
            .error
            .is_none()
        {
            assert!(Instant::now() < deadline, "the delivery did not fail");
            state = page
                .live
                .changed
                .wait_timeout(state, WAIT_POLL)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        drop(state);
        let agent = page.status()["agent"].clone();
        assert_eq!(
            (agent["route"].clone(), agent["waiting"].clone()),
            (Value::Null, json!(false))
        );
        assert!(
            agent["reason"]
                .as_str()
                .is_some_and(|r| r.contains("delivering")),
            "{agent}"
        );
    }
}
