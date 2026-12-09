//! Latency traces on the device (protocol/latency-traces.md,
//! docs/02-gateway/02.04 "Latency traces"): the Latency debug switch, the
//! traces of user actions and their records.
//!
//! - [`Tracer`]: one per client, shared by every connection it makes
//!   ([`crate::conn::ConnectOptions::tracer`], [`crate::Client::tracer`]).
//!   Off by default. Off, no request carries a trace, nothing is recorded
//!   and nothing is sent.
//! - The app begins a trace when the user acts ([`Tracer::begin`]), notes
//!   the moments only it sees ([`Tracer::event`]) and ends it
//!   ([`Tracer::end`]); past its time limit ([`limit_of`]) it ends by itself
//!   as `timeout`.
//! - Work for a trace runs inside [`scope`]: every request a connection
//!   writes from there carries the trace's id while the trace is open, and
//!   is recorded (written and answered on this process's monotonic clock,
//!   from the start of the action; what came back; the servers' `timing`;
//!   the frames' sizes on the wire). A task spawned from there keeps the
//!   trace only when spawned with [`spawn`].
//! - A connect trace ([`Tracer::connect`]: `app.foreground`,
//!   `app.cold_start`): until it ends, every request that is not part of
//!   another trace carries it (the hello, the machine list, the watches made
//!   again, the pings after a network change).
//! - Pushes marked with an open trace are recorded as they are read: the
//!   first 63 and the last of each trace.
//! - A finished trace becomes one [`TraceRecord`] (with the clock estimate)
//!   and goes with `trace.submit` to the hub that carried its first request
//!   (any connected hub when it made none), checked with
//!   [`TraceRecord::check`] first. While that hub is not connected, up to
//!   [`QUEUE_MAX`] records wait; the oldest goes first. `trace.*` requests
//!   are never traced.

use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Notify};
use tracing::debug;
use yahui_protocol::agent::REFUSAL_REASON;
use yahui_protocol::jsonrpc::{
    BUSINESS_ERROR, INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR,
};
use yahui_protocol::trace::{
    is_word, ClientEvent, Step, Timing, TraceAction, TraceClient, TraceClock, TraceMark,
    TraceOutcome, TraceRecord, TracedPush, TracedRequest, RECORD_LIST_MAX, RECORD_MAX_BYTES,
    STEPS_MAX, TRACE_PREFIX, TRACE_SUBMIT,
};
use yahui_protocol::{MachineId, TraceId};

/// How long a trace may take before it ends as `timeout`.
pub const LIMIT: Duration = Duration::from_secs(60);
/// The limit of `agent.start` (an agent's start can ask and wait).
pub const AGENT_START_LIMIT: Duration = Duration::from_secs(120);
/// The limit of `attachment.upload`.
pub const UPLOAD_LIMIT: Duration = Duration::from_secs(300);
/// Finished records kept while their hub is not connected.
pub const QUEUE_MAX: usize = 32;
/// Open traces kept at most (an app that never ends its traces); the oldest
/// is dropped.
pub const OPEN_MAX: usize = 64;

/// The time limit of a trace of `action`.
pub fn limit_of(action: &TraceAction) -> Duration {
    match action {
        TraceAction::AgentStart => AGENT_START_LIMIT,
        TraceAction::AttachmentUpload => UPLOAD_LIMIT,
        _ => LIMIT,
    }
}

/// A new trace id: 64 random bits, 16 lowercase hex digits.
pub fn new_trace_id() -> TraceId {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("OS randomness");
    TraceId::new(b.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

tokio::task_local! {
    static CURRENT: TraceId;
}

/// The trace the running task works for ([`scope`]), if any.
pub fn current() -> Option<TraceId> {
    CURRENT.try_with(TraceId::clone).ok()
}

/// Runs `f` as part of trace `id` (`None`: as it is).
pub async fn scope<F: Future>(id: Option<TraceId>, f: F) -> F::Output {
    match id {
        Some(id) => CURRENT.scope(id, f).await,
        None => f.await,
    }
}

/// [`scope`] for synchronous work: what it starts with [`spawn`] keeps the
/// trace.
pub fn sync_scope<R>(id: Option<TraceId>, f: impl FnOnce() -> R) -> R {
    match id {
        Some(id) => CURRENT.sync_scope(id, f),
        None => f(),
    }
}

/// Spawns `f` as part of the running task's trace, if any.
pub(crate) fn spawn<F>(f: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(scope(current(), f))
}

/// A recorded request: where its timings go ([`Tracer::written`],
/// [`Tracer::answered`]).
#[derive(Debug, Clone)]
pub(crate) struct ReqSlot {
    id: TraceId,
    index: usize,
}

impl ReqSlot {
    /// The trace the request carries.
    pub(crate) fn id(&self) -> &TraceId {
        &self.id
    }
}

/// A finished trace, waiting to be sent.
#[derive(Debug, Clone)]
pub struct Finished {
    /// The gateway id of the hub that carried its first request (`None`:
    /// it made none; any connected hub takes it).
    pub hub: Option<String>,
    /// `client.route` is empty until it is sent when the trace made no
    /// request (the route of the connection that carries it).
    pub record: TraceRecord,
}

struct Open {
    action: TraceAction,
    start: Instant,
    limit: Duration,
    events: Vec<ClientEvent>,
    requests: Vec<TracedRequest>,
    pushes: Vec<TracedPush>,
    pushes_dropped: u32,
    /// The gateway id and route of the connection of its first request.
    hub: Option<String>,
    route: Option<&'static str>,
    /// The machine its first request about one named (`machine_id`).
    machine: Option<String>,
}

impl Open {
    fn ms(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.start).as_millis() as u64
    }
}

/// The route kind to a machine (`direct`, `via_hub`, ...), from the
/// client's routing state.
type RouteOf = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

#[derive(Default)]
struct State {
    platform: String,
    build: String,
    network: Option<String>,
    open: HashMap<TraceId, Open>,
    connect: Option<TraceId>,
    finished: VecDeque<Finished>,
    route_of: Option<RouteOf>,
}

#[derive(Default)]
struct Inner {
    on: AtomicBool,
    st: Mutex<State>,
    /// A trace began or finished (the sender's deadline or queue changed).
    changed: Notify,
}

/// The latency tracer of one client. Cheap to clone (a shared handle).
#[derive(Clone, Default)]
pub struct Tracer(Arc<Inner>);

impl std::fmt::Debug for Tracer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tracer")
            .field("on", &self.enabled())
            .finish()
    }
}

/// `s` when it is a word ([`is_word`]).
fn word(s: &str) -> Option<String> {
    is_word(s).then(|| s.to_owned())
}

/// Steps a record can hold: words only, at most [`STEPS_MAX`].
fn clean_steps(mut steps: Vec<Step>) -> Vec<Step> {
    steps.retain(|s| is_word(&s.op));
    for s in &mut steps {
        if s.code.as_deref().is_some_and(|c| !is_word(c)) {
            s.code = None;
        }
    }
    steps.truncate(STEPS_MAX);
    steps
}

fn clean_timing(mut t: Timing) -> Timing {
    for h in [&mut t.hub, &mut t.source].into_iter().flatten() {
        h.steps = clean_steps(std::mem::take(&mut h.steps));
    }
    t
}

/// `result` and `reason` of a response to `method`: the error code (a
/// JSON-RPC error by name) and the refusal's reason; a command's state;
/// else `ok`.
fn outcome_words(method: &str, v: &Value) -> (String, Option<String>) {
    let reason_in = |e: Option<&Value>| {
        e.and_then(|e| e.get("details"))
            .and_then(|d| d.get(REFUSAL_REASON))
            .and_then(Value::as_str)
            .and_then(word)
    };
    if let Some(e) = v.get("error") {
        let data = e.get("data");
        let code = match e.get("code").and_then(Value::as_i64) {
            Some(BUSINESS_ERROR) => data
                .and_then(|d| d.get("code"))
                .and_then(Value::as_str)
                .and_then(word),
            Some(PARSE_ERROR) => Some("parse_error".to_owned()),
            Some(INVALID_REQUEST) => Some("invalid_request".to_owned()),
            Some(METHOD_NOT_FOUND) => Some("method_not_found".to_owned()),
            Some(INVALID_PARAMS) => Some("invalid_params".to_owned()),
            Some(INTERNAL_ERROR) => Some("internal_error".to_owned()),
            _ => None,
        };
        return (code.unwrap_or_else(|| "error".to_owned()), reason_in(data));
    }
    let r = v.get("result");
    if method.starts_with("command.") {
        if let Some(state) = r
            .and_then(|r| r.get("state"))
            .and_then(Value::as_str)
            .and_then(word)
        {
            return (state, reason_in(r.and_then(|r| r.get("error"))));
        }
    }
    ("ok".to_owned(), None)
}

impl Tracer {
    /// The Latency debug switch. Turned off, every open trace and every
    /// record not sent yet is dropped.
    pub fn set_enabled(&self, on: bool) {
        self.0.on.store(on, Ordering::SeqCst);
        if !on {
            let mut st = self.0.st.lock().unwrap();
            st.open.clear();
            st.connect = None;
            st.finished.clear();
        }
        self.0.changed.notify_one();
    }

    pub fn enabled(&self) -> bool {
        self.0.on.load(Ordering::Relaxed)
    }

    /// How records describe this device: `platform` (`mac`, `iphone`,
    /// `ipad`), `build` (`1.4.0-212`), `network` (`wifi`, `cellular`,
    /// `wired`, `other`). Values that are not words are left out.
    pub fn set_device(&self, platform: &str, build: &str, network: Option<&str>) {
        let mut st = self.0.st.lock().unwrap();
        st.platform = word(platform).unwrap_or_default();
        st.build = word(build).unwrap_or_default();
        st.network = network.and_then(word);
    }

    /// Starts a trace of `action`, which the user started `ago` before now
    /// (the tap). `None` when tracing is off or `action` is not a word.
    pub fn begin(&self, action: TraceAction, ago: Duration) -> Option<TraceId> {
        if !self.enabled() || !is_word(action.as_str()) {
            return None;
        }
        let now = Instant::now();
        let id = new_trace_id();
        let mut st = self.0.st.lock().unwrap();
        if st.open.len() >= OPEN_MAX {
            let oldest = st
                .open
                .iter()
                .min_by_key(|(_, o)| o.start)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                st.open.remove(&k);
            }
        }
        st.open.insert(
            id.clone(),
            Open {
                limit: limit_of(&action),
                action,
                start: now.checked_sub(ago).unwrap_or(now),
                events: Vec::new(),
                requests: Vec::new(),
                pushes: Vec::new(),
                pushes_dropped: 0,
                hub: None,
                route: None,
                machine: None,
            },
        );
        drop(st);
        self.0.changed.notify_one();
        Some(id)
    }

    /// A moment only the app sees (`shown`, `painted`, ...), now. `false`:
    /// the trace is not open, `what` is not a word, or the trace already
    /// holds [`RECORD_LIST_MAX`] events.
    pub fn event(&self, id: &TraceId, what: &str) -> bool {
        if !is_word(what) {
            return false;
        }
        let now = Instant::now();
        let mut st = self.0.st.lock().unwrap();
        let Some(o) = st.open.get_mut(id) else {
            return false;
        };
        if o.events.len() >= RECORD_LIST_MAX {
            return false;
        }
        let at_ms = o.ms(now);
        o.events.push(ClientEvent {
            what: what.to_owned(),
            at_ms,
        });
        true
    }

    /// Until trace `id` ends, every request not part of another trace
    /// carries it (`app.foreground`, `app.cold_start`). `false`: not open.
    pub fn connect(&self, id: &TraceId) -> bool {
        let mut st = self.0.st.lock().unwrap();
        if !st.open.contains_key(id) {
            return false;
        }
        st.connect = Some(id.clone());
        true
    }

    /// Ends trace `id` now with `outcome` and `end` (the end word, or the
    /// reason or error code of a failure; left out when not a word); its
    /// record is sent. `false`: it was not open.
    pub fn end(&self, id: &TraceId, outcome: TraceOutcome, end: Option<&str>) -> bool {
        let now = Instant::now();
        let (o, route_of) = {
            let mut st = self.0.st.lock().unwrap();
            let Some(o) = st.open.remove(id) else {
                return false;
            };
            if st.connect.as_ref() == Some(id) {
                st.connect = None;
            }
            (o, st.route_of.clone())
        };
        let ms = o.ms(now);
        self.finish(id.clone(), o, outcome, end.and_then(word), ms, route_of);
        true
    }

    /// The record of a trace that ended (no lock held: `route_of` reads the
    /// client's state).
    fn finish(
        &self,
        id: TraceId,
        o: Open,
        outcome: TraceOutcome,
        end: Option<String>,
        ms: u64,
        route_of: Option<RouteOf>,
    ) {
        let machine_route = match (o.machine.as_deref(), route_of) {
            (Some(m), Some(f)) => f(m).and_then(|r| word(&r)),
            _ => None,
        };
        let clock = TraceClock::estimate(&o.requests);
        let clock = (clock.hub.is_some() || clock.source.is_some()).then_some(clock);
        let mut st = self.0.st.lock().unwrap();
        if !self.enabled() {
            return;
        }
        let or_unknown = |s: &str| if s.is_empty() { "unknown".to_owned() } else { s.to_owned() };
        let record = TraceRecord {
            id,
            action: o.action,
            outcome,
            end,
            ms,
            client: TraceClient {
                platform: or_unknown(&st.platform),
                build: or_unknown(&st.build),
                route: o.route.unwrap_or_default().to_owned(),
                machine_route,
                network: st.network.clone(),
            },
            events: o.events,
            requests: o.requests,
            pushes: o.pushes,
            pushes_dropped: o.pushes_dropped,
            clock,
        };
        if st.finished.len() >= QUEUE_MAX {
            st.finished.pop_front();
        }
        st.finished.push_back(Finished { hub: o.hub, record });
        drop(st);
        self.0.changed.notify_one();
    }

    /// Ends every trace past its time limit as `timeout` (`end`: its last
    /// event).
    pub(crate) fn expire(&self, now: Instant) {
        let (due, route_of) = {
            let mut st = self.0.st.lock().unwrap();
            let ids: Vec<TraceId> = st
                .open
                .iter()
                .filter(|(_, o)| now >= o.start + o.limit)
                .map(|(k, _)| k.clone())
                .collect();
            let due: Vec<(TraceId, Open)> = ids
                .into_iter()
                .filter_map(|k| st.open.remove(&k).map(|o| (k, o)))
                .collect();
            if due.iter().any(|(k, _)| st.connect.as_ref() == Some(k)) {
                st.connect = None;
            }
            (due, st.route_of.clone())
        };
        for (id, o) in due {
            let end = o.events.last().map(|e| e.what.clone());
            let ms = o.limit.as_millis() as u64;
            self.finish(id, o, TraceOutcome::Timeout, end, ms, route_of.clone());
        }
    }

    /// When the next open trace reaches its time limit.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        let st = self.0.st.lock().unwrap();
        st.open.values().map(|o| o.start + o.limit).min()
    }

    /// The records finished and not sent yet, oldest first.
    pub(crate) fn take_finished(&self) -> Vec<Finished> {
        self.0.st.lock().unwrap().finished.drain(..).collect()
    }

    /// Records that could not be sent yet go back to the front of the
    /// queue (still at most [`QUEUE_MAX`], the oldest dropped).
    pub(crate) fn requeue(&self, keep: Vec<Finished>) {
        if keep.is_empty() || !self.enabled() {
            return;
        }
        let mut st = self.0.st.lock().unwrap();
        let newer = std::mem::take(&mut st.finished);
        st.finished = keep.into_iter().chain(newer).collect();
        while st.finished.len() > QUEUE_MAX {
            st.finished.pop_front();
        }
    }

    /// The records waiting to be sent.
    pub fn queued(&self) -> usize {
        self.0.st.lock().unwrap().finished.len()
    }

    /// Where `machine_route` comes from (the client sets it).
    pub(crate) fn set_route_of(&self, f: RouteOf) {
        self.0.st.lock().unwrap().route_of = Some(f);
    }

    /// A request about to be written on the connection to hub `hub` over
    /// `route`: part of the running task's trace, else of the connect
    /// trace, when that is open. `None`: it carries no trace.
    pub(crate) fn request(
        &self,
        hub: &str,
        route: &'static str,
        method: &str,
        params: &Value,
    ) -> Option<ReqSlot> {
        if !self.enabled() || method.starts_with(TRACE_PREFIX) {
            return None;
        }
        let now = Instant::now();
        let mut st = self.0.st.lock().unwrap();
        let id = current().or_else(|| st.connect.clone())?;
        let o = st.open.get_mut(&id)?;
        if o.requests.len() >= RECORD_LIST_MAX {
            return None;
        }
        if o.hub.is_none() {
            o.hub = Some(hub.to_owned());
            o.route = Some(route);
        }
        if o.machine.is_none() {
            o.machine = params
                .get("machine_id")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        let kind = if method == "command.submit" {
            params.get("kind").and_then(Value::as_str).and_then(word)
        } else {
            None
        };
        let sent_ms = o.ms(now);
        o.requests.push(TracedRequest {
            method: word(method).unwrap_or_else(|| "other".to_owned()),
            kind,
            sent_ms,
            ..Default::default()
        });
        Some(ReqSlot {
            index: o.requests.len() - 1,
            id,
        })
    }

    /// The request was written: `bytes` on the wire.
    pub(crate) fn written(&self, s: &ReqSlot, bytes: usize) {
        let now = Instant::now();
        let mut st = self.0.st.lock().unwrap();
        if let Some(o) = st.open.get_mut(&s.id) {
            let ms = o.ms(now);
            if let Some(r) = o.requests.get_mut(s.index) {
                r.sent_ms = ms;
                r.bytes_out = Some(bytes as u64);
            }
        }
    }

    /// Its response `v` was read: `bytes` on the wire.
    pub(crate) fn answered(&self, s: &ReqSlot, v: &Value, bytes: usize) {
        let now = Instant::now();
        let timing = v
            .get("timing")
            .and_then(|t| Timing::deserialize(t).ok())
            .map(clean_timing);
        let mut st = self.0.st.lock().unwrap();
        let Some(o) = st.open.get_mut(&s.id) else {
            return;
        };
        let ms = o.ms(now);
        let Some(r) = o.requests.get_mut(s.index) else {
            return;
        };
        let (result, reason) = outcome_words(&r.method, v);
        r.received_ms = Some(ms);
        r.result = Some(result);
        r.reason = reason;
        r.timing = timing;
        r.bytes_in = Some(bytes as u64);
    }

    /// A notification `v` was read (`bytes` on the wire): recorded for
    /// each open trace it is marked with.
    pub(crate) fn pushed(&self, v: &Value, bytes: usize) {
        let Some(marks) = v.get("traces").and_then(Value::as_array) else {
            return;
        };
        let now = Instant::now();
        let method = v.get("method").and_then(Value::as_str).unwrap_or_default();
        let what = if method == "watch.event" {
            v.get("params")
                .and_then(|p| p.get("type"))
                .and_then(Value::as_str)
        } else {
            Some(method)
        };
        let what = what.and_then(word).unwrap_or_else(|| "other".to_owned());
        let mut st = self.0.st.lock().unwrap();
        for m in marks {
            let Ok(mark) = TraceMark::deserialize(m) else {
                continue;
            };
            let Some(o) = st.open.get_mut(&mark.id) else {
                continue;
            };
            let p = TracedPush {
                what: what.clone(),
                received_ms: o.ms(now),
                source_ms: mark.source_ms,
                hub_ms: mark.hub_ms,
                steps: clean_steps(mark.steps),
                bytes: Some(bytes as u64),
            };
            if o.pushes.len() < RECORD_LIST_MAX {
                o.pushes.push(p);
            } else {
                *o.pushes.last_mut().expect("full") = p;
                o.pushes_dropped += 1;
            }
        }
    }

    /// Resolves after a trace began or finished, or the switch moved.
    pub(crate) async fn changed(&self) {
        self.0.changed.notified().await
    }
}

/// The record as `trace.submit` params within the hub's limit (without the
/// servers' steps when it would not fit); `None` when it fails the check or
/// still does not fit.
fn fit(r: &TraceRecord) -> Option<Value> {
    // Room for the request's envelope around the params.
    const ROOM: usize = RECORD_MAX_BYTES - 256;
    if let Err(e) = r.check() {
        debug!(trace = %r.id, error = %e, "latency trace left out: it fails the check");
        return None;
    }
    let fits = |v: &Value| serde_json::to_vec(v).map_or(false, |b| b.len() <= ROOM);
    let v = serde_json::to_value(r).ok()?;
    if fits(&v) {
        return Some(v);
    }
    let mut r = r.clone();
    for q in &mut r.requests {
        if let Some(t) = &mut q.timing {
            for h in [&mut t.hub, &mut t.source].into_iter().flatten() {
                h.steps.clear();
            }
        }
    }
    for p in &mut r.pushes {
        p.steps.clear();
    }
    let v = serde_json::to_value(&r).ok()?;
    if fits(&v) {
        Some(v)
    } else {
        debug!(trace = %r.id, "latency trace left out: too large");
        None
    }
}

/// Sends `f` to its hub; gives it back when that hub is not connected.
fn send(c: &crate::Client, mut f: Finished) -> Option<Finished> {
    let conn = match &f.hub {
        Some(gw) => (0..c.hub_count())
            .find(|&i| c.hub_invite(i).is_some_and(|v| &v.gateway_id == gw))
            .and_then(|i| c.slot_conn(i)),
        None => (0..c.hub_count()).find_map(|i| c.slot_conn(i)),
    };
    let Some(conn) = conn else {
        return Some(f);
    };
    if f.record.client.route.is_empty() {
        f.record.client.route = conn.route().to_owned();
    }
    if let Some(params) = fit(&f.record) {
        // Written now; its answer (`stored`) is not waited for: the device
        // does not retry.
        let _ = conn.start_request(TRACE_SUBMIT, params);
    }
    None
}

/// The client's sender of finished traces: ends traces past their time
/// limit and sends every finished record to its hub, at once or once that
/// hub is connected again.
pub(crate) async fn submit_records(client: crate::client::WeakClient) {
    let tracer = {
        let Some(c) = client.upgrade() else { return };
        let weak = client.clone();
        c.tracer().set_route_of(Arc::new(move |m: &str| {
            let c = weak.upgrade()?;
            let r = c.machine(&MachineId::from(m))?.route?;
            Some(r.as_str().to_owned())
        }));
        c.tracer().clone()
    };
    loop {
        let changed = tracer.changed();
        tokio::pin!(changed);
        tracer.expire(Instant::now());
        let waiting: Option<broadcast::Receiver<crate::Event>> = {
            let Some(c) = client.upgrade() else { return };
            let finished = tracer.take_finished();
            if finished.is_empty() {
                None
            } else {
                // Subscribed before trying: a hub that connects meanwhile
                // is not missed.
                let rx = c.subscribe();
                let keep: Vec<Finished> = finished.into_iter().filter_map(|f| send(&c, f)).collect();
                let waiting = !keep.is_empty();
                tracer.requeue(keep);
                waiting.then_some(rx)
            }
        };
        let deadline = tracer.next_deadline();
        tokio::select! {
            _ = &mut changed => {}
            _ = async {
                match deadline {
                    Some(d) => tokio::time::sleep_until(d.into()).await,
                    None => std::future::pending().await,
                }
            } => {}
            _ = async {
                let Some(mut rx) = waiting else { return std::future::pending().await };
                loop {
                    match rx.recv().await {
                        Ok(crate::Event::HubConnected { .. }) | Err(broadcast::error::RecvError::Lagged(_)) => return,
                        Ok(_) => {}
                        Err(broadcast::error::RecvError::Closed) => return std::future::pending().await,
                    }
                }
            } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn on() -> Tracer {
        let t = Tracer::default();
        t.set_enabled(true);
        t.set_device("iphone", "1.4.0-212", Some("cellular"));
        t
    }

    fn ok_with_timing(state: &str) -> Value {
        json!({"jsonrpc": "2.0", "id": "r1", "result": {"id": "cmd_1", "state": state},
               "timing": {"hub": {"at_ms": 0, "ms": 141, "steps": [{"op": "forward", "at_ms": 1, "ms": 139}]},
                          "source": {"at_ms": 0, "ms": 137, "steps": [{"op": "journal", "at_ms": 0, "ms": 2},
                                                                       {"op": "backend.execute", "at_ms": 2, "ms": 133}]}}})
    }

    /// Off (the default): no trace begins, a request carries none even
    /// inside a scope naming one, and nothing is recorded.
    #[test]
    fn off_nothing_is_attached_or_recorded() {
        let t = Tracer::default();
        assert!(!t.enabled());
        assert_eq!(t.begin(TraceAction::TabCreate, Duration::ZERO), None);
        let id = new_trace_id();
        assert!(id.is_valid() && id.as_str().len() == 16);
        let s = sync_scope(Some(id.clone()), || {
            t.request("gw", "tls", "command.submit", &json!({"kind": "tab.create"}))
        });
        assert!(s.is_none());
        assert!(!t.event(&id, "shown"));
        assert!(!t.end(&id, TraceOutcome::Done, Some("painted")));
        assert_eq!(t.queued(), 0);
        assert_eq!(t.next_deadline(), None);
    }

    /// A trace holds exactly its requests (written, answered, timing, the
    /// command's state, a refusal's code and reason, frame sizes), its
    /// marked pushes and its events; the record passes the hub's check,
    /// places the hops' clocks and holds no text of the requests.
    #[test]
    fn a_trace_records_its_requests_pushes_and_events() {
        let t = on();
        let id = t.begin(TraceAction::TabCreate, Duration::from_millis(5)).unwrap();
        assert!(id.is_valid());
        // Outside the trace: nothing.
        assert!(t.request("gw", "relay", "catalog.watch", &json!({"machine_id": "m_1"})).is_none());
        let submit = sync_scope(Some(id.clone()), || {
            t.request("gw", "relay", "command.submit",
                      &json!({"machine_id": "m_1", "kind": "tab.create", "input": {"name": "Fix the build"}}))
        })
        .unwrap();
        assert_eq!(submit.id(), &id);
        t.written(&submit, 301);
        t.answered(&submit, &ok_with_timing("submitted"), 388);
        let open = sync_scope(Some(id.clone()), || {
            t.request("gw", "relay", "terminal.view.open", &json!({"machine_id": "m_1"}))
        })
        .unwrap();
        t.written(&open, 120);
        t.answered(
            &open,
            &json!({"jsonrpc": "2.0", "id": "r2", "error": {"code": -32000, "message": "The tab is gone",
                    "data": {"code": "target_stale", "message": "The tab is gone", "retry": "safe",
                             "details": {"reason": "tab_gone"}}}, "timing": {"hub": {"at_ms": 3, "ms": 1}}}),
            200,
        );
        let other = new_trace_id();
        t.pushed(
            &json!({"jsonrpc": "2.0", "method": "watch.event", "params": {"type": "catalog.patch"},
                    "traces": [{"id": id, "source_ms": 140, "hub_ms": 143}, {"id": other, "source_ms": 1}]}),
            912,
        );
        // Unmarked and other traces' pushes are not this trace's.
        t.pushed(&json!({"jsonrpc": "2.0", "method": "command.updated", "params": {}}), 50);
        assert!(t.event(&id, "shown"));
        assert!(!t.event(&id, "Fix the build"), "text is not a word");
        assert!(t.end(&id, TraceOutcome::Done, Some("painted")));
        assert!(!t.end(&id, TraceOutcome::Done, Some("painted")), "ends once");

        let f = t.take_finished();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].hub.as_deref(), Some("gw"));
        let r = &f[0].record;
        assert_eq!(r.check(), Ok(()));
        assert_eq!((r.action.as_str(), r.outcome.as_str(), r.end.as_deref()), ("tab.create", "done", Some("painted")));
        assert!(r.ms >= 5, "from the tap: {}", r.ms);
        assert_eq!(r.client.platform, "iphone");
        assert_eq!(r.client.build, "1.4.0-212");
        assert_eq!(r.client.route, "relay");
        assert_eq!(r.client.network.as_deref(), Some("cellular"));
        assert_eq!(r.requests.len(), 2);
        let q = &r.requests[0];
        assert_eq!((q.method.as_str(), q.kind.as_deref(), q.result.as_deref()), ("command.submit", Some("tab.create"), Some("submitted")));
        assert!(q.sent_ms >= 5 && q.received_ms >= Some(q.sent_ms));
        assert_eq!((q.bytes_out, q.bytes_in), (Some(301), Some(388)));
        let timing = q.timing.as_ref().unwrap();
        assert_eq!(timing.source.as_ref().unwrap().steps.len(), 2);
        let q = &r.requests[1];
        assert_eq!((q.result.as_deref(), q.reason.as_deref()), (Some("target_stale"), Some("tab_gone")));
        assert_eq!(r.pushes.len(), 1);
        let p = &r.pushes[0];
        assert_eq!((p.what.as_str(), p.source_ms, p.hub_ms, p.bytes), ("catalog.patch", Some(140), Some(143), Some(912)));
        assert_eq!(r.events.iter().map(|e| e.what.as_str()).collect::<Vec<_>>(), ["shown"]);
        let clock = r.clock.as_ref().expect("placed from the exchanges");
        assert!(clock.hub.is_some() && clock.source.is_some());
        let text = serde_json::to_string(r).unwrap();
        assert!(!text.contains("Fix the build") && !text.contains("m_1"), "{text}");
        assert!(fit(r).is_some());
    }

    /// Past its time limit a trace ends as `timeout` (`ms`: the limit;
    /// `end`: its last event); `agent.start` waits 120 s, others 60 s.
    #[test]
    fn past_its_time_limit_a_trace_ends_as_timeout() {
        let t = on();
        let start = t.begin(TraceAction::AgentStart, Duration::from_secs(119)).unwrap();
        let open = t.begin(TraceAction::PaneOpen, Duration::from_secs(61)).unwrap();
        let fresh = t.begin(TraceAction::TabCreate, Duration::ZERO).unwrap();
        assert!(t.event(&open, "cache_shown"));
        let next = t.next_deadline().unwrap();
        assert!(next <= Instant::now(), "pane.open is due");
        t.expire(Instant::now());
        let f = t.take_finished();
        assert_eq!(f.len(), 1);
        let mut r = f[0].record.clone();
        assert_eq!((&r.id, r.outcome.as_str(), r.ms, r.end.as_deref()), (&open, "timeout", 60_000, Some("cache_shown")));
        // It made no request: the connection that carries it names the route.
        assert_eq!((f[0].hub.as_deref(), r.client.route.as_str()), (None, ""));
        r.client.route = "tls".into();
        assert_eq!(r.check(), Ok(()));
        // agent.start: due a second later.
        t.expire(Instant::now() + Duration::from_secs(2));
        let f = t.take_finished();
        assert_eq!((&f[0].record.id, f[0].record.ms), (&start, 120_000));
        assert!(t.event(&fresh, "shown"), "the others stay open");
        assert_eq!(limit_of(&TraceAction::AttachmentUpload), Duration::from_secs(300));
    }

    /// More marked pushes than a record holds: the first 63 and the last,
    /// the rest counted.
    #[test]
    fn a_record_keeps_the_first_63_pushes_and_the_last() {
        let t = on();
        let id = t.begin(TraceAction::MessageSend, Duration::ZERO).unwrap();
        for i in 0..100u64 {
            t.pushed(
                &json!({"jsonrpc": "2.0", "method": "watch.event", "params": {"type": "agent.patch"},
                        "traces": [{"id": id, "source_ms": i}]}),
                10,
            );
        }
        t.end(&id, TraceOutcome::Done, Some("shown"));
        let mut r = t.take_finished().remove(0).record;
        r.client.route = "tls".into();
        assert_eq!(r.pushes.len(), RECORD_LIST_MAX);
        assert_eq!(r.pushes[62].source_ms, Some(62));
        assert_eq!(r.pushes[63].source_ms, Some(99));
        assert_eq!(r.pushes_dropped, 36);
        assert_eq!(r.check(), Ok(()));
    }

    /// A connect trace covers every request outside another trace until it
    /// ends; `trace.*` requests are never traced.
    #[test]
    fn a_connect_trace_covers_requests_outside_other_traces() {
        let t = on();
        let fg = t.begin(TraceAction::AppForeground, Duration::ZERO).unwrap();
        assert!(t.connect(&fg));
        let hello = t.request("gw", "tls", "session.hello", &json!({})).unwrap();
        assert_eq!(hello.id(), &fg);
        assert!(t.request("gw", "tls", TRACE_SUBMIT, &json!({})).is_none());
        let send = t.begin(TraceAction::MessageSend, Duration::ZERO).unwrap();
        let s = sync_scope(Some(send.clone()), || t.request("gw", "tls", "command.submit", &json!({}))).unwrap();
        assert_eq!(s.id(), &send);
        t.end(&fg, TraceOutcome::Done, Some("fresh"));
        assert!(t.request("gw", "tls", "catalog.watch", &json!({})).is_none(), "ended: nothing");
    }

    /// Turning the switch off drops open traces and unsent records.
    #[test]
    fn turning_off_drops_everything() {
        let t = on();
        let a = t.begin(TraceAction::TabClose, Duration::ZERO).unwrap();
        let b = t.begin(TraceAction::PaneClose, Duration::ZERO).unwrap();
        t.end(&a, TraceOutcome::Done, Some("removed"));
        assert_eq!(t.queued(), 1);
        t.set_enabled(false);
        assert_eq!(t.queued(), 0);
        assert!(!t.end(&b, TraceOutcome::Done, Some("removed")));
    }

    /// While records cannot be sent, the newest 32 wait.
    #[test]
    fn at_most_32_records_wait() {
        let t = on();
        let ids: Vec<TraceId> = (0..40)
            .map(|_| {
                let id = t.begin(TraceAction::PaneOpen, Duration::ZERO).unwrap();
                t.end(&id, TraceOutcome::Cancelled, None);
                id
            })
            .collect();
        let f = t.take_finished();
        assert_eq!(f.len(), QUEUE_MAX);
        assert_eq!(f[0].record.id, ids[8]);
        // Given back (their hub is down) ahead of a newer one.
        let newer = t.begin(TraceAction::PaneOpen, Duration::ZERO).unwrap();
        t.end(&newer, TraceOutcome::Cancelled, None);
        t.requeue(f);
        let f = t.take_finished();
        assert_eq!(f.len(), QUEUE_MAX);
        assert_eq!(f[0].record.id, ids[9]);
        assert_eq!(f[QUEUE_MAX - 1].record.id, newer);
    }

    /// What the servers and the app pass that is not a word, or too much
    /// of it, is left out, so the record still passes the check; an error
    /// without a business code reads by its JSON-RPC name.
    #[test]
    fn what_is_not_a_word_is_left_out() {
        let t = on();
        let id = t.begin(TraceAction::RequestAnswer, Duration::ZERO).unwrap();
        let s = sync_scope(Some(id.clone()), || t.request("gw", "tls", "agent.watch", &json!({}))).unwrap();
        let many: Vec<Value> = (0..40).map(|i| json!({"op": format!("backend.call{i}"), "at_ms": 0, "ms": 1})).collect();
        let mut steps = vec![json!({"op": "herdr agent", "at_ms": 0, "ms": 1}),
                             json!({"op": "journal", "at_ms": 0, "ms": 1, "code": "Not Found"})];
        steps.extend(many);
        t.answered(
            &s,
            &json!({"jsonrpc": "2.0", "id": "r1", "error": {"code": -32601, "message": "method not found: x"},
                    "timing": {"source": {"at_ms": 0, "ms": 3, "steps": steps}}}),
            80,
        );
        t.end(&id, TraceOutcome::Failed, Some("Request gone"));
        let r = t.take_finished().remove(0).record;
        assert_eq!(r.end, None);
        assert_eq!(r.requests[0].result.as_deref(), Some("method_not_found"));
        let steps = &r.requests[0].timing.as_ref().unwrap().source.as_ref().unwrap().steps;
        assert_eq!(steps.len(), STEPS_MAX);
        assert_eq!((steps[0].op.as_str(), steps[0].code.as_deref()), ("journal", None));
        assert_eq!(r.check(), Ok(()));
    }

    async fn read_frame(s: &mut tokio::net::unix::OwnedReadHalf) -> Option<Value> {
        use tokio::io::AsyncReadExt;
        let mut h = [0u8; 4];
        s.read_exact(&mut h).await.ok()?;
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        s.read_exact(&mut b).await.ok()?;
        serde_json::from_slice(&b).ok()
    }

    /// A hub on a local socket (played here): answers the hello, the
    /// machine list (empty) and every other request; every request it
    /// reads goes to `seen`. Dropping (aborting) it ends its connections.
    async fn hub(l: tokio::net::UnixListener, seen: tokio::sync::mpsc::UnboundedSender<Value>) {
        use tokio::io::AsyncWriteExt;
        let mut conns = tokio::task::JoinSet::new();
        while let Ok((s, _)) = l.accept().await {
            let seen = seen.clone();
            conns.spawn(async move {
                let (mut rd, mut wr) = s.into_split();
                while let Some(v) = read_frame(&mut rd).await {
                    let result = match v["method"].as_str() {
                        Some("session.hello") => json!({"gateway_id": "gw"}),
                        Some("machines.watch") => {
                            json!({"watch_id": "w", "cache_epoch": "e", "seq": "0", "snapshot": {"machines": []}})
                        }
                        Some(TRACE_SUBMIT) => json!({"stored": true}),
                        _ => json!({}),
                    };
                    let b = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": v["id"], "result": result})).unwrap();
                    let _ = seen.send(v);
                    if wr.write_all(&(b.len() as u32).to_be_bytes()).await.is_err() || wr.write_all(&b).await.is_err() {
                        return;
                    }
                }
            });
        }
    }

    /// The next `trace.submit`'s params (the requests before it go to
    /// `before`); the submission itself carries no trace.
    async fn next_submit(seen: &mut tokio::sync::mpsc::UnboundedReceiver<Value>, before: &mut Vec<Value>) -> TraceRecord {
        loop {
            let v = tokio::time::timeout(Duration::from_secs(5), seen.recv())
                .await
                .expect("trace.submit in time")
                .unwrap();
            if v["method"] == TRACE_SUBMIT {
                assert!(v.get("trace").is_none());
                return serde_json::from_value(v["params"].clone()).unwrap();
            }
            before.push(v);
        }
    }

    /// Through a client: off, a request carries nothing and nothing is
    /// sent; on, the trace's request carries it and its record reaches the
    /// hub that carried that request, checked and words only. A record
    /// that finishes while its hub is down waits and is sent once the hub
    /// is connected again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn records_reach_their_hub_and_wait_while_it_is_down() {
        let path = std::env::temp_dir().join(format!("yahui-trace-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let (seen_tx, mut seen) = tokio::sync::mpsc::unbounded_channel();
        let first = tokio::spawn(hub(tokio::net::UnixListener::bind(&path).unwrap(), seen_tx.clone()));
        let tracer = Tracer::default();
        let opts = crate::ClientOptions {
            connect: crate::ConnectOptions {
                tracer: tracer.clone(),
                ..Default::default()
            },
            reconnect_base: Duration::from_millis(20),
            reconnect_max: Duration::from_millis(100),
            ..Default::default()
        };
        let c = crate::Client::start(vec![crate::Invite::local("gw", &path)], opts);
        assert!(!c.tracer().enabled());
        let conn = c.wait_for(Duration::from_secs(5), |c| c.slot_conn(0)).await.expect("connected");
        // Off.
        scope(Some(new_trace_id()), conn.request("hub.ping", json!({}))).await.unwrap();
        // On.
        tracer.set_enabled(true);
        tracer.set_device("mac", "1.4.0-212", Some("wired"));
        let a = tracer.begin(TraceAction::TabCreate, Duration::ZERO).unwrap();
        scope(Some(a.clone()), conn.request("hub.ping", json!({}))).await.unwrap();
        assert!(tracer.end(&a, TraceOutcome::Done, Some("painted")));
        let mut before = Vec::new();
        let r = next_submit(&mut seen, &mut before).await;
        let pings: Vec<&Value> = before.iter().filter(|v| v["method"] == "hub.ping").collect();
        assert_eq!(pings.len(), 2);
        assert!(pings[0].get("trace").is_none(), "off: nothing");
        assert_eq!(pings[1]["trace"], json!(a));
        assert_eq!(r.check(), Ok(()));
        assert_eq!((&r.id, r.action.as_str(), r.outcome.as_str()), (&a, "tab.create", "done"));
        assert_eq!((r.client.platform.as_str(), r.client.route.as_str()), ("mac", "local_socket"));
        assert_eq!(r.requests.len(), 1);
        assert_eq!((r.requests[0].method.as_str(), r.requests[0].result.as_deref()), ("hub.ping", Some("ok")));

        // Its hub goes down before the trace ends: the record waits.
        let b = tracer.begin(TraceAction::PaneOpen, Duration::ZERO).unwrap();
        scope(Some(b.clone()), conn.request("hub.ping", json!({}))).await.unwrap();
        first.abort();
        let _ = first.await;
        c.wait_for(Duration::from_secs(5), |c| c.slot_conn(0).is_none().then_some(()))
            .await
            .expect("disconnected");
        assert!(tracer.end(&b, TraceOutcome::Cancelled, None));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(tracer.queued(), 1);
        std::fs::remove_file(&path).unwrap();
        let second = tokio::spawn(hub(tokio::net::UnixListener::bind(&path).unwrap(), seen_tx));
        let r = next_submit(&mut seen, &mut Vec::new()).await;
        assert_eq!((&r.id, r.outcome.as_str()), (&b, "cancelled"));
        assert_eq!(r.check(), Ok(()));
        assert_eq!(tracer.queued(), 0);
        c.shutdown();
        second.abort();
        let _ = std::fs::remove_file(&path);
    }

    /// A record too large for the hub goes without the servers' steps.
    #[test]
    fn a_record_too_large_goes_without_its_steps() {
        let t = on();
        let id = t.begin(TraceAction::HistoryOlder, Duration::ZERO).unwrap();
        let steps: Vec<Value> = (0..STEPS_MAX)
            .map(|i| json!({"op": format!("herdr.{}.{i}", "a".repeat(48)), "at_ms": i, "ms": 1}))
            .collect();
        for _ in 0..RECORD_LIST_MAX {
            let s = sync_scope(Some(id.clone()), || t.request("gw", "tls", "agent.history", &json!({}))).unwrap();
            t.answered(&s, &json!({"jsonrpc": "2.0", "id": "r", "result": {},
                                   "timing": {"hub": {"at_ms": 0, "ms": 1, "steps": steps},
                                              "source": {"at_ms": 0, "ms": 1, "steps": steps}}}), 10);
        }
        t.end(&id, TraceOutcome::Done, Some("painted"));
        let r = t.take_finished().remove(0).record;
        assert_eq!(r.check(), Ok(()));
        assert!(serde_json::to_vec(&r).unwrap().len() > RECORD_MAX_BYTES);
        let v = fit(&r).expect("fits without its steps");
        let back: TraceRecord = serde_json::from_value(v).unwrap();
        assert_eq!(back.requests.len(), RECORD_LIST_MAX);
        assert!(back.requests.iter().all(|q| q.timing.as_ref().unwrap().hub.as_ref().unwrap().steps.is_empty()));
    }
}
