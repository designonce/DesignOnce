/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The calls a live process has taken, by the id each caller made: where each call's lines go,
//! whether its caller is gone, and its last line once it has one.

use std::collections::HashMap;
use std::collections::HashSet;
use std::io;
use std::io::Write;
use std::net::Shutdown;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use serde_json::Value;
use serde_json::json;

use super::stream::Stream;

/// How long a call runs on with no caller connected before it is cancelled.
pub(crate) const GONE: Duration = Duration::from_secs(5);
/// How long a call's last line is kept for a caller that reconnects.
pub(crate) const KEPT: Duration = Duration::from_secs(10 * 60);
/// How often a running call sends a line, so its caller can tell a quiet phase from a lost one.
pub(crate) const HEARTBEAT: Duration = Duration::from_secs(5);
/// The shortest and longest call id taken.
const ID_LENGTHS: std::ops::RangeInclusive<usize> = 8..=64;

/// Time limits for a `Calls` table; defaults to `GONE` and `HEARTBEAT`.
#[derive(Clone, Copy)]
pub(crate) struct CallLimits {
    pub(crate) gone: Duration,
    pub(crate) heartbeat: Duration,
}

impl Default for CallLimits {
    fn default() -> Self {
        Self {
            gone: GONE,
            heartbeat: HEARTBEAT,
        }
    }
}

/// The connection a call's lines go to.
pub(crate) struct Lines {
    stream: Mutex<Stream>,
}

impl Lines {
    pub(crate) fn new(stream: Stream) -> Self {
        Self {
            stream: Mutex::new(stream),
        }
    }

    pub(crate) fn send(&self, value: &Value) -> io::Result<()> {
        let mut stream = self.stream();
        writeln!(stream, "{value}")?;
        stream.flush()
    }

    /// Ends the connection, so the caller reads its end and its watcher stops.
    pub(crate) fn close(&self) {
        let _ = self.stream().shutdown(Shutdown::Both);
    }

    fn stream(&self) -> std::sync::MutexGuard<'_, Stream> {
        self.stream.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What a caller that reconnects with an id is told.
#[derive(Debug, PartialEq)]
pub(crate) enum Lookup {
    /// The call is registered and may already have been accepted by its worker.
    Running {
        accepted: bool,
    },
    /// The call's last line: `refused` or `outcome`.
    Done(Value),
    /// The call ended more than `KEPT` ago.
    Expired,
    Unknown,
}

impl Lookup {
    pub(crate) fn line(&self, id: &str) -> Value {
        match self {
            Lookup::Running { accepted } => json!({
                "running": true,
                "accepted": accepted,
            }),
            Lookup::Done(last) => last.clone(),
            Lookup::Expired => json!({"expired": id}),
            Lookup::Unknown => json!({"unknown": id}),
        }
    }
}

struct Call {
    accepted: bool,
    last: Option<Value>,
    lines: Option<Arc<Lines>>,
    /// Counts the connections the call has had, so a watcher of an older one changes nothing.
    connection: u64,
    gone_since: Option<Instant>,
    beat: Instant,
    ended: Option<Instant>,
    /// Whether the last line was written to a caller's connection.
    delivered: bool,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub(crate) struct Calls {
    calls: HashMap<String, Call>,
    expired: HashSet<String>,
    limits: CallLimits,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CallsError {
    #[error("the call id {0} is in use")]
    InUse(String),
    #[error("a call id is 8 to 64 letters, digits and hyphens")]
    BadId,
}

/// A registered call, which records a last line when dropped without one: a refusal before the
/// call is accepted, a crash after.
pub(crate) struct Registered {
    calls: Arc<Mutex<Calls>>,
    pub id: String,
    pub cancel: Arc<AtomicBool>,
}

/// The number of the connection a call came on.
pub(crate) const FIRST_CONNECTION: u64 = 1;

/// Sends a call's last line to the caller's connection, and ends it. Gives whether it was
/// written; a caller that is gone asks for the line again with the call's id.
fn send_last(lines: Option<Arc<Lines>>, last: &Value) -> bool {
    let Some(lines) = lines else {
        return false;
    };
    let sent = lines.send(last).is_ok();
    lines.close();
    sent
}

impl Registered {
    /// Registers call `id`, with its lines going to `lines`, the connection it came on.
    pub(crate) fn new(
        calls: &Arc<Mutex<Calls>>,
        id: &str,
        lines: &Arc<Lines>,
        now: Instant,
    ) -> Result<Self, CallsError> {
        let cancel = lock(calls).register(id, lines, now)?;
        Ok(Self {
            calls: calls.clone(),
            id: id.to_owned(),
            cancel,
        })
    }

    /// Records the call's last line and sends it to the caller's connection, if there is one.
    pub(crate) fn finish(&self, last: &Value) {
        let lines = lock(&self.calls).finish(&self.id, last, Instant::now());
        if send_last(lines, last) {
            lock(&self.calls).delivered(&self.id);
        }
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        let mut calls = lock(&self.calls);
        // A call that has its last line keeps it.
        let Some(call) = calls.calls.get(&self.id).filter(|c| c.last.is_none()) else {
            return;
        };
        let last = match call.accepted {
            true => json!({"outcome": crate::server::Outcome::from(
                golf_live_protocol::ErrorReply::new(
                    golf_live_protocol::ErrorKind::Crashed,
                    "the live process stopped this call before it ended",
                ),
            )}),
            false => json!({"refused": "worker",
                "reason": "the live process stopped this call before running it"}),
        };
        let lines = calls.finish(&self.id, &last, Instant::now());
        drop(calls);
        if send_last(lines, &last) {
            lock(&self.calls).delivered(&self.id);
        }
    }
}

/// Locks `mutex`, whose data a panic elsewhere leaves usable.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Calls {
    pub(crate) fn with_limits(limits: CallLimits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    /// Registers a new call on its first connection, `lines`, and gives the flag that cancels it.
    fn register(
        &mut self,
        id: &str,
        lines: &Arc<Lines>,
        now: Instant,
    ) -> Result<Arc<AtomicBool>, CallsError> {
        if !ID_LENGTHS.contains(&id.len())
            || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(CallsError::BadId);
        }
        if self.calls.contains_key(id) || self.expired.contains(id) {
            return Err(CallsError::InUse(id.to_owned()));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.calls.insert(
            id.to_owned(),
            Call {
                accepted: false,
                last: None,
                lines: Some(lines.clone()),
                connection: FIRST_CONNECTION,
                gone_since: None,
                beat: now,
                ended: None,
                delivered: false,
                cancel: cancel.clone(),
            },
        );
        Ok(cancel)
    }

    /// Sends the call's lines to `lines` from now on, and gives what the caller is told first and
    /// the connection's number. A call that has ended gets no connection; one whose caller was gone
    /// for `GONE` is cancelled, though the tick has not yet seen it.
    pub(crate) fn attach(&mut self, id: &str, lines: &Arc<Lines>, now: Instant) -> (Lookup, u64) {
        let Some(call) = self.calls.get_mut(id) else {
            return match self.expired.contains(id) {
                true => (Lookup::Expired, 0),
                false => (Lookup::Unknown, 0),
            };
        };
        if let Some(last) = &call.last {
            return (Lookup::Done(last.clone()), 0);
        }
        if call
            .gone_since
            .is_some_and(|t| now.duration_since(t) >= self.limits.gone)
        {
            call.cancel.store(true, Ordering::SeqCst);
        }
        call.connection += 1;
        call.lines = Some(lines.clone());
        call.gone_since = None;
        (
            Lookup::Running {
                accepted: call.accepted,
            },
            call.connection,
        )
    }

    /// Records that the caller's connection `connection` ended.
    pub(crate) fn gone(&mut self, id: &str, connection: u64, now: Instant) {
        if let Some(call) = self
            .calls
            .get_mut(id)
            .filter(|c| c.connection == connection && c.last.is_none())
        {
            call.lines = None;
            call.gone_since = Some(now);
        }
    }

    /// Records that call `id`'s last line was written to a caller.
    pub(crate) fn delivered(&mut self, id: &str) {
        if let Some(call) = self.calls.get_mut(id) {
            call.delivered = true;
        }
    }

    /// Whether a call has a last line kept that no caller has been given, and its caller may still
    /// ask for it: the call was not cancelled, and its caller has not been gone for `GONE`.
    pub(crate) fn undelivered(&self, now: Instant) -> bool {
        self.calls.values().any(|c| {
            c.last.is_some()
                && !c.delivered
                && !c.cancel.load(Ordering::SeqCst)
                && c.gone_since
                    .is_none_or(|t| now.duration_since(t) < self.limits.gone)
        })
    }

    pub(crate) fn accept(&mut self, id: &str) {
        if let Some(call) = self.calls.get_mut(id) {
            call.accepted = true;
        }
    }

    pub(crate) fn lines(&self, id: &str) -> Option<Arc<Lines>> {
        self.calls.get(id).and_then(|c| c.lines.clone())
    }

    /// Records the call's last line, unless it has one, and gives the connection to send it to.
    fn finish(&mut self, id: &str, last: &Value, now: Instant) -> Option<Arc<Lines>> {
        let call = self.calls.get_mut(id).filter(|c| c.last.is_none())?;
        call.last = Some(last.clone());
        call.ended = Some(now);
        call.lines.take()
    }

    /// Cancels each call whose caller has been gone for `GONE`, forgets the last lines kept for
    /// `KEPT`, and gives the connections due a heartbeat.
    pub(crate) fn tick(&mut self, now: Instant) -> Vec<Arc<Lines>> {
        let ended = self
            .calls
            .iter()
            .filter(|(_, c)| c.ended.is_some_and(|t| now.duration_since(t) >= KEPT))
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        ended.into_iter().for_each(|id| {
            self.calls.remove(&id);
            self.expired.insert(id);
        });
        self.calls
            .values()
            .filter(|c| c.last.is_none())
            .filter(|c| {
                c.gone_since
                    .is_some_and(|t| now.duration_since(t) >= self.limits.gone)
            })
            .for_each(|c| c.cancel.store(true, Ordering::SeqCst));
        self.calls
            .values_mut()
            .filter(|c| c.last.is_none() && now.duration_since(c.beat) >= self.limits.heartbeat)
            .filter_map(|c| {
                c.beat = now;
                c.lines.clone()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::net::TcpStream;

    use super::*;

    const ID: &str = "0123456789abcdef";

    /// A connection's server end, and its client end kept open.
    fn connection() -> (Arc<Lines>, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a listener on loopback");
        let client = TcpStream::connect(listener.local_addr().expect("the listener's address"))
            .expect("connect to the listener");
        let (server, _) = listener.accept().expect("accept the connection");
        (Arc::new(Lines::new(Stream::Tcp(server))), client)
    }

    #[test]
    fn an_outcome_no_caller_was_given_counts_until_given_its_caller_is_gone_for_good_or_cancelled()
    {
        let start = Instant::now();
        let mut calls = Calls::default();
        let (lines, _client) = connection();
        calls
            .register(ID, &lines, start)
            .expect("register a new id");
        assert!(!calls.undelivered(start));
        // The caller's connection ends before the call does.
        calls.gone(ID, FIRST_CONNECTION, start);
        let last = json!({"outcome": {"value": {}, "images": [], "error": false}});
        assert!(calls.finish(ID, &last, start).is_none());
        assert!(calls.undelivered(start + GONE - Duration::from_millis(1)));
        // A caller gone this long asks for it no more.
        assert!(!calls.undelivered(start + GONE));
        calls.delivered(ID);
        assert!(!calls.undelivered(start));
        let other = "fedcba9876543210";
        let cancel = calls
            .register(other, &lines, start)
            .expect("register another id");
        calls.finish(other, &last, start);
        assert!(calls.undelivered(start));
        cancel.store(true, Ordering::SeqCst);
        assert!(!calls.undelivered(start));
    }

    #[test]
    fn a_lookup_finds_a_running_call_its_last_line_then_that_it_expired() {
        let start = Instant::now();
        let mut calls = Calls::default();
        let (lines, _client) = connection();
        calls
            .register(ID, &lines, start)
            .expect("register a new id");
        assert_eq!(
            calls.attach(ID, &lines, start),
            (Lookup::Running { accepted: false }, 2)
        );
        calls.accept(ID);
        assert_eq!(
            calls.attach(ID, &lines, start).0,
            Lookup::Running { accepted: true }
        );
        let last = json!({"outcome": {"value": {}, "images": [], "error": false}});
        assert!(calls.finish(ID, &last, start).is_some());
        // The first last line stays.
        assert!(calls.finish(ID, &json!({"other": true}), start).is_none());
        assert_eq!(
            calls.attach(ID, &lines, start),
            (Lookup::Done(last.clone()), 0)
        );
        calls.tick(start + KEPT - Duration::from_secs(1));
        assert_eq!(calls.attach(ID, &lines, start).0, Lookup::Done(last));
        calls.tick(start + KEPT);
        assert_eq!(calls.attach(ID, &lines, start), (Lookup::Expired, 0));
        assert_eq!(
            calls.attach("fedcba9876543210", &lines, start).0,
            Lookup::Unknown
        );
        assert!(matches!(
            calls.register(ID, &lines, start),
            Err(CallsError::InUse(_))
        ));
    }

    #[test]
    fn a_call_is_cancelled_only_after_its_caller_is_gone_for_five_seconds() {
        let start = Instant::now();
        let mut calls = Calls::default();
        let (first, _client) = connection();
        let cancel = calls
            .register(ID, &first, start)
            .expect("register a new id");
        calls.gone(ID, 1, start);
        calls.tick(start + GONE - Duration::from_millis(1));
        assert!(!cancel.load(Ordering::SeqCst));
        // A reconnect just inside the limit stops the count; the old connection's end changes
        // nothing.
        let (second, _client) = connection();
        let (_, two) = calls.attach(ID, &second, start + GONE - Duration::from_millis(1));
        assert!(!cancel.load(Ordering::SeqCst));
        calls.gone(ID, 1, start + GONE);
        calls.tick(start + 2 * GONE);
        assert!(!cancel.load(Ordering::SeqCst));
        calls.gone(ID, two, start + 2 * GONE);
        calls.tick(start + 3 * GONE);
        assert!(cancel.load(Ordering::SeqCst));
    }

    #[test]
    fn a_reconnect_after_the_limit_cancels_though_no_tick_saw_it() {
        let start = Instant::now();
        let mut calls = Calls::default();
        let (first, _client) = connection();
        let cancel = calls
            .register(ID, &first, start)
            .expect("register a new id");
        calls.gone(ID, 1, start);
        let (second, _client) = connection();
        calls.attach(ID, &second, start + GONE);
        assert!(cancel.load(Ordering::SeqCst));
    }

    #[test]
    fn heartbeats_go_to_running_calls() {
        let start = Instant::now();
        let mut calls = Calls::default();
        let (lines, _client) = connection();
        calls
            .register(ID, &lines, start)
            .expect("register a new id");
        assert_eq!(calls.tick(start + HEARTBEAT).len(), 1);
        assert_eq!(calls.tick(start + HEARTBEAT).len(), 0);
        assert_eq!(calls.tick(start + 2 * HEARTBEAT).len(), 1);
        calls.finish(ID, &json!({}), start);
        assert_eq!(calls.tick(start + 3 * HEARTBEAT).len(), 0);
    }

    #[test]
    fn a_call_dropped_without_a_last_line_gets_one() {
        let calls = Arc::new(Mutex::new(Calls::default()));
        let (lines, _client) = connection();
        let start = Instant::now();
        drop(Registered::new(&calls, ID, &lines, start).expect("register a new id"));
        let (found, _) = lock(&calls).attach(ID, &lines, start);
        assert_eq!(
            found.line(ID),
            json!({"refused": "worker",
                "reason": "the live process stopped this call before running it"})
        );
        let accepted = "1123456789abcdef";
        let registered = Registered::new(&calls, accepted, &lines, start).expect("register");
        lock(&calls).accept(accepted);
        drop(registered);
        let (found, _) = lock(&calls).attach(accepted, &lines, start);
        let Lookup::Done(last) = found else {
            panic!("the dropped call has no last line: {found:?}");
        };
        assert_eq!(last["outcome"]["value"]["error"]["kind"], "crashed");
        // A call that finished keeps its last line.
        let finished = "2123456789abcdef";
        let registered = Registered::new(&calls, finished, &lines, start).expect("register");
        registered.finish(&json!({"outcome": "kept"}));
        drop(registered);
        let (found, _) = lock(&calls).attach(finished, &lines, start);
        assert_eq!(found, Lookup::Done(json!({"outcome": "kept"})));
    }

    #[test]
    fn an_id_must_be_plain_and_long_enough() {
        let mut calls = Calls::default();
        let (lines, _client) = connection();
        assert!(matches!(
            calls.register("short", &lines, Instant::now()),
            Err(CallsError::BadId)
        ));
        assert!(matches!(
            calls.register("0123456789/bcdef", &lines, Instant::now()),
            Err(CallsError::BadId)
        ));
    }

    #[test]
    fn custom_limits_apply_to_tick_attach_and_undelivered() {
        let limits = CallLimits {
            gone: Duration::from_millis(400),
            heartbeat: Duration::from_millis(100),
        };
        let start = Instant::now();
        let mut calls = Calls::with_limits(limits);
        let (lines, _client) = connection();
        let cancel = calls
            .register(ID, &lines, start)
            .expect("register a new id");
        assert_eq!(calls.tick(start + Duration::from_millis(99)).len(), 0);
        assert_eq!(calls.tick(start + Duration::from_millis(100)).len(), 1);
        calls.gone(ID, FIRST_CONNECTION, start);
        calls.tick(start + Duration::from_millis(399));
        assert!(!cancel.load(Ordering::SeqCst));
        let (second, _client) = connection();
        calls.attach(ID, &second, start + Duration::from_millis(400));
        assert!(cancel.load(Ordering::SeqCst));

        let other = "fedcba9876543210";
        calls
            .register(other, &lines, start)
            .expect("register second id");
        calls.gone(other, FIRST_CONNECTION, start);
        let last = json!({"outcome": {"value": {}, "images": [], "error": false}});
        assert!(calls.finish(other, &last, start).is_none());
        assert!(calls.undelivered(start + Duration::from_millis(399)));
        assert!(!calls.undelivered(start + Duration::from_millis(400)));
    }
}
