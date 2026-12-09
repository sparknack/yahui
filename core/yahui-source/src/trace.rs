//! Latency traces at the source (protocol/latency-traces.md,
//! docs/02-gateway/02.04 "Latency traces").
//!
//! A request whose `trace` is a trace id opens (or refreshes) that trace in
//! the table of its client connection (`caller.client_id`, or the local
//! connection): its reference instant (the arrival of its first request),
//! the objects its requests named, and the work done for it that is not
//! reported yet ([`Step`]s). The response gets `timing.source`; the pushes
//! of that client connection that concern what the trace named get a
//! [`TraceMark`]. Each step goes out once, on whichever comes first.
//!
//! Work is attributed through a task-local [`TraceCtx`]: the request's
//! handler runs inside [`scope`], tasks spawned for it get the context
//! explicitly ([`current`] then [`scope`]), and the backend boundary
//! ([`crate::metered::MeteredBackend`], the Herdr backend) records a step
//! when a context is current ([`record`]).
//!
//! Untraced requests cost one `Option` check and leave nothing here; a
//! push on a connection costs one atomic load while no trace is open.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use yahui_protocol::ids::TraceId;
use yahui_protocol::trace::{
    is_word, HopTiming, Step, TraceMark, MARK_WINDOW_MS, OPEN_TRACES_MAX, STEPS_MAX,
};

/// What a push concerns (the scope rule of protocol/latency-traces.md
/// "Marks").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Concern {
    /// `catalog.patch`: the machine (every trace that reached this source).
    Catalog,
    /// `agent.patch` / `agent.reset`: the watch's conversation, or its
    /// terminal.
    Conversation {
        conversation: String,
        terminal: Option<String>,
    },
    /// `terminal.view.event`: the view's terminals.
    Terminals(Vec<String>),
    /// `command.updated`: that command.
    Command(String),
}

#[derive(Debug, Default)]
struct Named {
    conversations: HashSet<String>,
    terminals: HashSet<String>,
    commands: HashSet<String>,
}

impl Named {
    fn concerns(&self, c: &Concern) -> bool {
        match c {
            Concern::Catalog => true,
            Concern::Conversation {
                conversation,
                terminal,
            } => {
                self.conversations.contains(conversation)
                    || terminal
                        .as_ref()
                        .is_some_and(|t| self.terminals.contains(t))
            }
            Concern::Terminals(ts) => ts.iter().any(|t| self.terminals.contains(t)),
            Concern::Command(id) => self.commands.contains(id),
        }
    }

    /// The objects a request's params (or a result) name.
    fn add(&mut self, v: &Value) {
        let s = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
        if let Some(c) = s(v.get("conversation_id")) {
            self.conversations.insert(c);
        }
        if let Some(c) = s(v.pointer("/preconditions/conversation_id")) {
            self.conversations.insert(c);
        }
        if let Some(c) = s(v.get("command_id")) {
            self.commands.insert(c);
        }
        for p in [
            "/terminal_id",
            "/target/terminal_id",
            "/input/terminal_id",
            "/result/terminal_id",
            "/snapshot/conversation/terminal_id",
        ] {
            if let Some(t) = s(v.pointer(p)) {
                self.terminals.insert(t);
            }
        }
        if let Some(ts) = v.get("terminals").and_then(Value::as_array) {
            for t in ts {
                if let Some(t) = s(t.get("terminal_id")) {
                    self.terminals.insert(t);
                }
            }
        }
    }
}

#[derive(Debug)]
struct Open {
    id: TraceId,
    /// The arrival of the trace's first request here.
    reference: Instant,
    /// The arrival of its latest request: marks go out until
    /// [`MARK_WINDOW_MS`] after it.
    latest: Instant,
    named: Named,
    /// Work not reported yet, oldest first, at most [`STEPS_MAX`].
    steps: Vec<Step>,
}

/// The source's open traces, per client connection.
#[derive(Debug, Default)]
pub struct Traces {
    open: Mutex<HashMap<String, Vec<Open>>>,
    /// Traces in `open` (the push path's fast check).
    count: AtomicUsize,
    /// Added to the monotonic clock (tests move time on with [`Traces::advance`]).
    skew_ms: AtomicU64,
}

fn ms(d: Duration) -> u64 {
    d.as_millis().min(u64::MAX as u128) as u64
}

/// A step's error code as a word (a record holds words only).
fn code_word(code: &str) -> String {
    if is_word(code) {
        code.to_owned()
    } else {
        "error".to_owned()
    }
}

impl Traces {
    pub fn new() -> Arc<Traces> {
        Arc::new(Traces::default())
    }

    /// Now on the traces' clock.
    pub fn now(&self) -> Instant {
        Instant::now() + Duration::from_millis(self.skew_ms.load(Ordering::Relaxed))
    }

    /// Moves the traces' clock on (tests: the mark window, offsets).
    pub fn advance(&self, d: Duration) {
        self.skew_ms.fetch_add(ms(d), Ordering::Relaxed);
    }

    /// Whether any trace is open (cheap; the push path checks it first).
    pub fn any(&self) -> bool {
        self.count.load(Ordering::Relaxed) > 0
    }

    fn expire(&self, open: &mut HashMap<String, Vec<Open>>, now: Instant) {
        let window = Duration::from_millis(MARK_WINDOW_MS);
        open.retain(|_, list| {
            list.retain(|o| now.saturating_duration_since(o.latest) <= window);
            !list.is_empty()
        });
        self.count
            .store(open.values().map(Vec::len).sum(), Ordering::Relaxed);
    }

    /// A request of trace `id` from client connection `client` arrived
    /// (read) now, naming what `params` name. `None` when `id` is not a
    /// trace id (the request is then untraced).
    pub fn arrive(
        self: &Arc<Self>,
        client: &str,
        id: &TraceId,
        params: &Value,
    ) -> Option<TraceCtx> {
        if !id.is_valid() {
            return None;
        }
        let now = self.now();
        let mut open = self.open.lock().unwrap();
        self.expire(&mut open, now);
        let list = open.entry(client.to_owned()).or_default();
        let i = match list.iter().position(|o| &o.id == id) {
            Some(i) => i,
            None => {
                if list.len() >= OPEN_TRACES_MAX {
                    // The oldest (by its latest request) goes first.
                    if let Some(j) = (0..list.len()).min_by_key(|&j| list[j].latest) {
                        list.remove(j);
                    }
                }
                list.push(Open {
                    id: id.clone(),
                    reference: now,
                    latest: now,
                    named: Named::default(),
                    steps: Vec::new(),
                });
                list.len() - 1
            }
        };
        let o = &mut list[i];
        o.latest = now;
        o.named.add(params);
        let at_ms = ms(now.saturating_duration_since(o.reference));
        self.count
            .store(open.values().map(Vec::len).sum(), Ordering::Relaxed);
        Some(TraceCtx {
            traces: self.clone(),
            client: Arc::from(client),
            id: id.clone(),
            read_at: now,
            at_ms,
        })
    }

    fn with_open<R>(
        &self,
        client: &str,
        id: &TraceId,
        f: impl FnOnce(&mut Open) -> R,
    ) -> Option<R> {
        let mut open = self.open.lock().unwrap();
        open.get_mut(client)?
            .iter_mut()
            .find(|o| &o.id == id)
            .map(f)
    }

    /// The marks for a push on client connection `client` that concerns
    /// `concern`: one per open trace of that connection whose requests
    /// named it, with the work not reported yet.
    pub fn marks(&self, client: &str, concern: &Concern) -> Vec<TraceMark> {
        if !self.any() {
            return Vec::new();
        }
        let now = self.now();
        let mut open = self.open.lock().unwrap();
        self.expire(&mut open, now);
        let Some(list) = open.get_mut(client) else {
            return Vec::new();
        };
        list.iter_mut()
            .filter(|o| o.named.concerns(concern))
            .map(|o| TraceMark {
                id: o.id.clone(),
                source_ms: Some(ms(now.saturating_duration_since(o.reference))),
                hub_ms: None,
                steps: std::mem::take(&mut o.steps),
            })
            .collect()
    }
}

/// One traced request's context: the trace it belongs to on which client
/// connection. Cloned into the tasks that work for it.
#[derive(Debug, Clone)]
pub struct TraceCtx {
    traces: Arc<Traces>,
    client: Arc<str>,
    id: TraceId,
    /// This request's arrival.
    read_at: Instant,
    at_ms: u64,
}

impl TraceCtx {
    pub fn now(&self) -> Instant {
        self.traces.now()
    }

    /// Work for the trace that started at `start` and ended now
    /// (`code`: its error code when it failed).
    /// An `op` that is not a word is left out (a record holds words only).
    pub fn step(&self, op: &str, start: Instant, code: Option<&str>) {
        if !is_word(op) {
            return;
        }
        let end = self.now();
        self.traces.with_open(&self.client, &self.id, |o| {
            if o.steps.len() >= STEPS_MAX {
                o.steps.remove(0);
            }
            o.steps.push(Step {
                op: op.to_owned(),
                at_ms: ms(start.saturating_duration_since(o.reference)),
                ms: ms(end.saturating_duration_since(start)),
                code: code.map(code_word),
            });
        });
    }

    /// The response's `timing.source`: this request's arrival and handling
    /// time, and the trace's work not reported yet. `result` adds what the
    /// answer named (a view's terminals, a created terminal) to what the
    /// trace concerns.
    pub fn finish(&self, result: Option<&Value>) -> HopTiming {
        let ms_now = ms(self.now().saturating_duration_since(self.read_at));
        let steps = self
            .traces
            .with_open(&self.client, &self.id, |o| {
                if let Some(r) = result {
                    o.named.add(r);
                }
                std::mem::take(&mut o.steps)
            })
            .unwrap_or_default();
        HopTiming {
            at_ms: self.at_ms,
            ms: ms_now,
            steps,
        }
    }
}

tokio::task_local! {
    static CURRENT: TraceCtx;
}

/// The trace the current task works for, if any.
pub fn current() -> Option<TraceCtx> {
    CURRENT.try_with(|c| c.clone()).ok()
}

/// Runs `f` working for `ctx` (nothing when `None`).
pub async fn scope<F: std::future::Future>(ctx: Option<TraceCtx>, f: F) -> F::Output {
    match ctx {
        Some(c) => CURRENT.scope(c, f).await,
        None => f.await,
    }
}

/// Awaits `f` and, when the current task works for a trace, records it as
/// step `op` (`code`: the error's code, from the result).
pub async fn timed<T, E, F>(op: &str, code: impl Fn(&E) -> String, f: F) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
{
    let Some(ctx) = current() else {
        return f.await;
    };
    let start = ctx.now();
    let r = f.await;
    ctx.step(op, start, r.as_ref().err().map(&code).as_deref());
    r
}

/// Records step `op` that started at `start` for the current task's trace
/// (nothing when it works for none). For code outside this crate (the
/// Herdr backend's API calls), which measures on its own clock: `elapsed`
/// is placed to end now.
pub fn record(op: &str, elapsed: Duration, code: Option<&str>) {
    if let Some(ctx) = current() {
        let start = ctx.now().checked_sub(elapsed).unwrap_or_else(|| ctx.now());
        ctx.step(op, start, code);
    }
}

/// Whether the current task works for a trace.
pub fn active() -> bool {
    CURRENT.try_with(|_| ()).is_ok()
}

/// `bytes` (a serialized JSON-RPC notification object) with `traces` set to
/// `marks`; unchanged when there are none.
pub fn with_marks(mut bytes: Vec<u8>, marks: &[TraceMark]) -> Vec<u8> {
    if marks.is_empty() || bytes.last() != Some(&b'}') {
        return bytes;
    }
    bytes.pop();
    bytes.extend_from_slice(b",\"traces\":");
    bytes.extend_from_slice(&serde_json::to_vec(marks).expect("marks serialize"));
    bytes.push(b'}');
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(n: u8) -> TraceId {
        TraceId::new(format!("{:016x}", 0x5f0c_2a9e_41d8_7b00u64 + n as u64))
    }

    #[test]
    fn a_second_request_counts_from_the_first_and_an_invalid_id_is_untraced() {
        let t = Traces::new();
        let a = t.arrive("c1", &id(1), &json!({})).unwrap();
        assert_eq!(a.finish(None).at_ms, 0);
        t.advance(Duration::from_millis(40));
        let b = t.arrive("c1", &id(1), &json!({})).unwrap();
        assert!(b.finish(None).at_ms >= 40);
        assert!(t
            .arrive("c1", &TraceId::new("Not-A-Trace"), &json!({}))
            .is_none());
        assert!(t.arrive("c1", &TraceId::new("abc"), &json!({})).is_none());
    }

    #[test]
    fn marks_follow_the_scope_and_the_connection() {
        let t = Traces::new();
        t.arrive(
            "c1",
            &id(1),
            &json!({"machine_id": "m", "conversation_id": "conv1"}),
        )
        .unwrap();
        t.arrive(
            "c1",
            &id(2),
            &json!({"command_id": "cmd1", "target": {"terminal_id": "term2"}}),
        )
        .unwrap();
        let ids = |m: Vec<TraceMark>| m.into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(t.marks("c1", &Concern::Catalog)), vec![id(1), id(2)]);
        assert!(
            t.marks("c2", &Concern::Catalog).is_empty(),
            "another connection"
        );
        let conv = |c: &str, term: Option<&str>| Concern::Conversation {
            conversation: c.into(),
            terminal: term.map(Into::into),
        };
        assert_eq!(ids(t.marks("c1", &conv("conv1", None))), vec![id(1)]);
        assert_eq!(
            ids(t.marks("c1", &conv("conv9", Some("term2")))),
            vec![id(2)]
        );
        assert!(t.marks("c1", &conv("conv9", Some("term9"))).is_empty());
        assert_eq!(
            ids(t.marks("c1", &Concern::Terminals(vec!["term2".into()]))),
            vec![id(2)]
        );
        assert_eq!(
            ids(t.marks("c1", &Concern::Command("cmd1".into()))),
            vec![id(2)]
        );
        assert!(t.marks("c1", &Concern::Command("cmd9".into())).is_empty());
    }

    #[test]
    fn a_trace_is_marked_until_the_window_after_its_latest_request() {
        let t = Traces::new();
        t.arrive("c1", &id(1), &json!({})).unwrap();
        t.advance(Duration::from_millis(MARK_WINDOW_MS - 1_000));
        t.arrive("c1", &id(1), &json!({})).unwrap();
        t.advance(Duration::from_millis(MARK_WINDOW_MS - 1_000));
        let m = t.marks("c1", &Concern::Catalog);
        assert_eq!(m.len(), 1);
        assert!(m[0].source_ms.unwrap() >= 2 * (MARK_WINDOW_MS - 1_000));
        t.advance(Duration::from_millis(2_000));
        assert!(t.marks("c1", &Concern::Catalog).is_empty());
        assert!(!t.any(), "nothing kept");
    }

    #[test]
    fn a_connection_keeps_at_most_sixteen_traces() {
        let t = Traces::new();
        for n in 0..=OPEN_TRACES_MAX as u8 {
            t.arrive("c1", &id(n), &json!({})).unwrap();
            t.advance(Duration::from_millis(1));
        }
        let m = t.marks("c1", &Concern::Catalog);
        assert_eq!(m.len(), OPEN_TRACES_MAX);
        assert!(m.iter().all(|m| m.id != id(0)), "the oldest went first");
    }

    #[tokio::test]
    async fn a_step_goes_out_once_on_the_response_or_the_next_mark() {
        let t = Traces::new();
        let ctx = t.arrive("c1", &id(1), &json!({})).unwrap();
        let ok: Result<(), String> = scope(
            Some(ctx.clone()),
            timed("backend.execute", |e: &String| e.clone(), async { Ok(()) }),
        )
        .await;
        ok.unwrap();
        let timing = ctx.finish(None);
        assert_eq!(
            timing
                .steps
                .iter()
                .map(|s| s.op.as_str())
                .collect::<Vec<_>>(),
            vec!["backend.execute"]
        );
        assert!(
            t.marks("c1", &Concern::Catalog)[0].steps.is_empty(),
            "already reported"
        );
        // Work after the response goes on the next mark, once.
        let failed: Result<(), String> = scope(
            Some(ctx.clone()),
            timed("journal", |e: &String| e.clone(), async {
                Err("not a word!".to_owned())
            }),
        )
        .await;
        assert!(failed.is_err());
        let m = t.marks("c1", &Concern::Catalog);
        assert_eq!(m[0].steps.len(), 1);
        assert_eq!(
            m[0].steps[0].code.as_deref(),
            Some("error"),
            "codes are words"
        );
        assert!(t.marks("c1", &Concern::Catalog)[0].steps.is_empty());
        assert!(ctx.finish(None).steps.is_empty());
        // Outside a trace nothing is recorded.
        let _: Result<(), String> =
            timed("journal", |e: &String| e.clone(), async { Ok(()) }).await;
        assert!(t.marks("c1", &Concern::Catalog)[0].steps.is_empty());
    }

    #[test]
    fn an_intent_names_its_conversation_and_terminal() {
        let t = Traces::new();
        t.arrive("c1", &id(1), &json!({"preconditions": {"conversation_id": "conv_a"}, "target": {"terminal_id": "term_a"}})).unwrap();
        let conv = |c: &str, term: &str| Concern::Conversation {
            conversation: c.into(),
            terminal: Some(term.into()),
        };
        assert_eq!(t.marks("c1", &conv("conv_a", "term_x")).len(), 1);
        assert_eq!(t.marks("c1", &conv("conv_x", "term_a")).len(), 1);
        assert!(t.marks("c1", &conv("conv_b", "term_b")).is_empty());
    }

    #[test]
    fn marks_are_spliced_into_a_notification() {
        let n = br#"{"jsonrpc":"2.0","method":"command.updated","params":{"id":"x"}}"#.to_vec();
        assert_eq!(with_marks(n.clone(), &[]), n);
        let m = TraceMark {
            id: id(1),
            source_ms: Some(7),
            hub_ms: None,
            steps: vec![],
        };
        let v: Value = serde_json::from_slice(&with_marks(n, &[m])).unwrap();
        assert_eq!(v["traces"], json!([{"id": id(1), "source_ms": 7}]));
    }
}
