//! Latency traces at the hub (protocol/latency-traces.md,
//! docs/02-gateway/02.04 "Latency traces").
//!
//! - Per client connection ([`ClientTraces`]): the traces its requests
//!   carried (the arrival of each trace's first request, at most
//!   [`OPEN_TRACES_MAX`], until [`MARK_WINDOW_MS`] after the latest), and
//!   its traced requests still to be answered. The response gets
//!   `timing.hub` (a forwarded one also the step `forward`, next to the
//!   source's `timing.source`); a push from a source keeps only the marks
//!   of traces the hub forwarded for that connection, each with `hub_ms`.
//! - `trace.submit` ([`submit`]): the device's finished record, checked and
//!   appended to the hub's store `<state dir>/traces/traces.jsonl`, which
//!   rotates once to `traces.1.jsonl` at [`STORE_FILE_MAX_BYTES`]. Never
//!   forwarded, never sent anywhere.
//!
//! An untraced request costs the lookup of its `trace` member; while a
//! connection has no traced request pending, a response costs one atomic
//! load, and a push without `traces` nothing.

use crate::client::ClientShared;
use crate::hub::Hub;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing::warn;
use yahui_protocol::ids::TraceId;
use yahui_protocol::jsonrpc::{RpcError, INVALID_PARAMS};
use yahui_protocol::network::Purpose;
use yahui_protocol::trace::{
    HopTiming, Step, StoredTrace, TraceRecord, TraceSubmitResult, MARK_WINDOW_MS, OPEN_TRACES_MAX,
    RECORD_MAX_BYTES, STORE_DIR, STORE_FILE, STORE_FILE_MAX_BYTES, STORE_FILE_OLD, TRACE_SUBMIT,
};
use yahui_protocol::{ApiErrorCode, Retry};

pub use yahui_protocol::trace::TRACE_PREFIX;

fn ms(d: Duration) -> u64 {
    d.as_millis().min(u64::MAX as u128) as u64
}

struct Open {
    id: String,
    /// The arrival of the trace's first request (on the traces' clock).
    reference: Instant,
    latest: Instant,
}

/// A traced request waiting for its answer.
struct Waiting {
    /// Its arrival after the trace's reference.
    at_ms: u64,
    /// Read (the real clock: the forward step is measured on it).
    read_at: Instant,
}

/// One client connection's traces.
#[derive(Default)]
pub struct ClientTraces {
    open: Mutex<Vec<Open>>,
    /// By the client's request id (its JSON text).
    waiting: Mutex<HashMap<String, Waiting>>,
    n_waiting: AtomicUsize,
    /// Added to the monotonic clock (tests move time on with
    /// [`ClientTraces::advance`]).
    skew_ms: AtomicU64,
}

impl ClientTraces {
    fn now(&self) -> Instant {
        Instant::now() + Duration::from_millis(self.skew_ms.load(Ordering::Relaxed))
    }

    /// Moves this connection's trace clock on (tests).
    pub fn advance(&self, d: Duration) {
        self.skew_ms.fetch_add(ms(d), Ordering::Relaxed);
    }

    /// A request read from the client: when it carries a trace id, the
    /// trace is opened or refreshed and the request waits for its answer.
    pub fn arrive(&self, req: &Value) {
        let Some(t) = req.get("trace").and_then(Value::as_str) else {
            return;
        };
        if !TraceId::new(t).is_valid() {
            return;
        }
        let Some(id) = req.get("id") else { return };
        let now = self.now();
        let window = Duration::from_millis(MARK_WINDOW_MS);
        let at_ms = {
            let mut open = self.open.lock().unwrap();
            open.retain(|o| now.saturating_duration_since(o.latest) <= window);
            let i = match open.iter().position(|o| o.id == t) {
                Some(i) => i,
                None => {
                    if open.len() >= OPEN_TRACES_MAX {
                        if let Some(j) = (0..open.len()).min_by_key(|&j| open[j].latest) {
                            open.remove(j);
                        }
                    }
                    open.push(Open {
                        id: t.to_owned(),
                        reference: now,
                        latest: now,
                    });
                    open.len() - 1
                }
            };
            open[i].latest = now;
            ms(now.saturating_duration_since(open[i].reference))
        };
        let mut w = self.waiting.lock().unwrap();
        // A request never answered (its link lost without a word) leaves
        // after the window.
        w.retain(|_, x| x.read_at.elapsed() <= window);
        w.insert(
            id.to_string(),
            Waiting {
                at_ms,
                read_at: Instant::now(),
            },
        );
        self.n_waiting.store(w.len(), Ordering::Relaxed);
    }

    /// The hub's part of the answer to request `id`, when it was traced:
    /// `forwarded`, when the hub wrote it to a source then.
    fn answered(&self, id: &Value, forwarded: Option<Instant>) -> Option<HopTiming> {
        if self.n_waiting.load(Ordering::Relaxed) == 0 {
            return None;
        }
        let w = {
            let mut m = self.waiting.lock().unwrap();
            let w = m.remove(&id.to_string());
            self.n_waiting.store(m.len(), Ordering::Relaxed);
            w?
        };
        let steps = forwarded
            .map(|sent| Step {
                op: "forward".into(),
                at_ms: w.at_ms + ms(sent.saturating_duration_since(w.read_at)),
                ms: ms(sent.elapsed()),
                code: None,
            })
            .into_iter()
            .collect();
        Some(HopTiming {
            at_ms: w.at_ms,
            ms: ms(w.read_at.elapsed()),
            steps,
        })
    }

    /// Adds `timing.hub` to a response for this client (keeping what the
    /// source put in `timing`), when its request was traced.
    pub fn time_response(&self, resp: &mut Value, forwarded: Option<Instant>) {
        let Some(hop) = self.answered(&resp["id"], forwarded) else {
            return;
        };
        if !resp.get("timing").is_some_and(Value::is_object) {
            resp["timing"] = json!({});
        }
        resp["timing"]["hub"] = serde_json::to_value(hop).expect("serializes");
    }

    /// A push from a source for this client: its marks of traces the hub
    /// forwarded for this connection get `hub_ms`; the others are dropped
    /// (and `traces` with them when none is left). Returns whether the
    /// push carried marks.
    pub fn mark(&self, push: &mut Value) -> bool {
        let Some(marks) = push.get_mut("traces").and_then(Value::as_array_mut) else {
            return false;
        };
        let now = self.now();
        let window = Duration::from_millis(MARK_WINDOW_MS);
        {
            let open = self.open.lock().unwrap();
            marks.retain_mut(|m| {
                let Some(o) = m
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| open.iter().find(|o| o.id == id))
                    .filter(|o| now.saturating_duration_since(o.latest) <= window)
                else {
                    return false;
                };
                m["hub_ms"] = json!(ms(now.saturating_duration_since(o.reference)));
                true
            });
        }
        if marks.is_empty() {
            if let Some(o) = push.as_object_mut() {
                o.remove("traces");
            }
        }
        true
    }
}

// ---------------------------------------------------------------------------
// The store

/// `trace.submit`: answers on the connection.
pub fn handle(hub: &Arc<Hub>, c: &Arc<ClientShared>, method: &str, v: Value) {
    let id = v.get("id").cloned().unwrap_or(Value::Null);
    if method != TRACE_SUBMIT {
        c.respond(&id, Err(RpcError::method_not_found(method)), Purpose::Debug);
        return;
    }
    let size = serde_json::to_vec(&v)
        .map(|b| b.len())
        .unwrap_or(usize::MAX);
    let dir = hub.config().state_dir.join(STORE_DIR);
    let c = c.clone();
    tokio::task::spawn_blocking(move || {
        c.respond(
            &id,
            submit(&dir, size, &v["params"], unix_ms()),
            Purpose::Debug,
        );
    });
}

/// One `trace.submit` of `size` bytes with `params` against the store in
/// `dir`: refused (nothing written), or `{stored}`.
pub fn submit(
    dir: &Path,
    size: usize,
    params: &Value,
    now_unix_ms: u64,
) -> Result<Value, RpcError> {
    let record = check(size, params)?;
    let stored = match append(dir, &record, now_unix_ms) {
        Ok(()) => true,
        Err(e) => {
            warn!(error = %e, "could not store a latency trace");
            false
        }
    };
    Ok(json!(TraceSubmitResult { stored }))
}

/// The record a `trace.submit` of `size` bytes carries, or why it is
/// refused: over [`RECORD_MAX_BYTES`] (`too_large`), not a record, or one
/// that fails [`TraceRecord::check`] (`invalid_params`).
pub fn check(size: usize, params: &Value) -> Result<TraceRecord, RpcError> {
    if size > RECORD_MAX_BYTES {
        return Err(crate::link::biz_error(
            ApiErrorCode::TooLarge,
            format!("a trace record may take at most {RECORD_MAX_BYTES} bytes"),
            Retry::Never,
        ));
    }
    let invalid = |m: String| RpcError {
        code: INVALID_PARAMS,
        message: format!("invalid params: {m}"),
        data: None,
    };
    let r: TraceRecord =
        serde_json::from_value(params.clone()).map_err(|e| invalid(e.to_string()))?;
    r.check().map_err(invalid)?;
    Ok(r)
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(ms)
        .unwrap_or(0)
}

/// Serializes appends of this process.
static STORE_LOCK: Mutex<()> = Mutex::new(());

/// Appends `record` (encoded again from its type) to the store in `dir`,
/// stamped `stored_at`; the file becomes [`STORE_FILE_OLD`] first when the
/// line would take it past [`STORE_FILE_MAX_BYTES`].
pub fn append(dir: &Path, record: &TraceRecord, stored_at: u64) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    let mut line = serde_json::to_vec(&StoredTrace {
        stored_at,
        trace: record.clone(),
    })
    .map_err(std::io::Error::other)?;
    line.push(b'\n');
    let _one = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let file: PathBuf = dir.join(STORE_FILE);
    let len = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    if len > 0 && len + line.len() as u64 > STORE_FILE_MAX_BYTES {
        std::fs::rename(&file, dir.join(STORE_FILE_OLD))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&file)?;
    f.write_all(&line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_protocol::trace::{TraceAction, TraceClient, TraceOutcome};

    const T1: &str = "5f0c2a9e41d87b36";
    const T2: &str = "0123456789abcdef";

    fn record() -> TraceRecord {
        TraceRecord {
            id: TraceId::new(T1),
            action: TraceAction::TabCreate,
            outcome: TraceOutcome::Done,
            end: Some("painted".into()),
            ms: 612,
            client: TraceClient {
                platform: "iphone".into(),
                build: "1.4.0-212".into(),
                route: "relay".into(),
                machine_route: None,
                network: None,
            },
            events: vec![],
            requests: vec![],
            pushes: vec![],
            pushes_dropped: 0,
            clock: None,
        }
    }

    #[test]
    fn a_forwarded_traced_response_gets_the_hubs_timing_next_to_the_sources() {
        let t = ClientTraces::default();
        t.arrive(&json!({"id": "1", "method": "command.submit", "trace": T1}));
        let sent = Instant::now();
        let mut resp = json!({"jsonrpc": "2.0", "id": "1", "result": {},
                              "timing": {"source": {"at_ms": 0, "ms": 3}}});
        t.time_response(&mut resp, Some(sent));
        assert_eq!(
            resp["timing"]["source"],
            json!({"at_ms": 0, "ms": 3}),
            "kept"
        );
        let hub = &resp["timing"]["hub"];
        assert_eq!(hub["at_ms"], 0);
        assert_eq!(hub["steps"][0]["op"], "forward");
        // A second request of the trace counts from the first; one the hub
        // answers itself has no forward step.
        t.advance(Duration::from_millis(30));
        t.arrive(&json!({"id": 2, "method": "hub.ping", "trace": T1}));
        let mut own = json!({"jsonrpc": "2.0", "id": 2, "result": {}});
        t.time_response(&mut own, None);
        assert!(
            own["timing"]["hub"]["at_ms"].as_u64().unwrap() >= 30,
            "{own}"
        );
        assert!(own["timing"]["hub"].get("steps").is_none());
        assert!(own["timing"].get("source").is_none());
        // Untraced: nothing.
        t.arrive(&json!({"id": 3, "method": "hub.ping"}));
        t.arrive(&json!({"id": 4, "method": "hub.ping", "trace": "NOT-A-TRACE"}));
        for id in [3, 4] {
            let mut r = json!({"jsonrpc": "2.0", "id": id, "result": {}});
            let before = r.clone();
            t.time_response(&mut r, None);
            assert_eq!(r, before);
        }
    }

    #[test]
    fn marks_of_traces_this_connection_did_not_carry_are_dropped() {
        let t = ClientTraces::default();
        t.arrive(&json!({"id": "1", "method": "catalog.watch", "trace": T1}));
        t.advance(Duration::from_millis(20));
        let mut push = json!({"jsonrpc": "2.0", "method": "watch.event", "params": {},
                              "traces": [{"id": T1, "source_ms": 5}, {"id": T2, "source_ms": 6}]});
        assert!(t.mark(&mut push));
        let marks = push["traces"].as_array().unwrap();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0]["id"], T1);
        assert!(marks[0]["hub_ms"].as_u64().unwrap() >= 20);
        assert_eq!(marks[0]["source_ms"], 5);
        // Only others' marks: the member goes.
        let mut push = json!({"jsonrpc": "2.0", "method": "watch.event", "params": {}, "traces": [{"id": T2}]});
        t.mark(&mut push);
        assert!(push.get("traces").is_none(), "{push}");
        // Past the window: dropped too.
        t.advance(Duration::from_millis(MARK_WINDOW_MS + 1));
        let mut push = json!({"jsonrpc": "2.0", "method": "watch.event", "params": {}, "traces": [{"id": T1}]});
        t.mark(&mut push);
        assert!(push.get("traces").is_none());
        // No marks: untouched.
        let mut plain = json!({"jsonrpc": "2.0", "method": "watch.event", "params": {}});
        assert!(!t.mark(&mut plain));
    }

    #[test]
    fn the_store_appends_records_encoded_again_and_rotates_at_its_cap() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join(STORE_DIR);
        // Unknown members are not stored.
        let mut params = serde_json::to_value(record()).unwrap();
        params["note"] = json!("free text, not stored");
        let r = check(100, &params).unwrap();
        append(&store, &r, 1_700_000_000_000).unwrap();
        let text = std::fs::read_to_string(store.join(STORE_FILE)).unwrap();
        assert!(!text.contains("free text"));
        let line: StoredTrace = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!((line.stored_at, line.trace), (1_700_000_000_000, record()));
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&store), 0o700);
        assert_eq!(mode(&store.join(STORE_FILE)), 0o600);

        // A file at the cap becomes the old one; the new line starts a new file.
        let full = vec![b'x'; STORE_FILE_MAX_BYTES as usize - 10];
        std::fs::write(store.join(STORE_FILE), &full).unwrap();
        append(&store, &r, 2).unwrap();
        assert_eq!(
            std::fs::metadata(store.join(STORE_FILE_OLD)).unwrap().len(),
            full.len() as u64
        );
        let text = std::fs::read_to_string(store.join(STORE_FILE)).unwrap();
        assert_eq!(text.lines().count(), 1);
        append(&store, &r, 3).unwrap();
        assert_eq!(
            std::fs::read_to_string(store.join(STORE_FILE))
                .unwrap()
                .lines()
                .count(),
            2
        );
    }

    #[test]
    fn a_refused_record_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join(STORE_DIR);
        let mut bad = serde_json::to_value(record()).unwrap();
        bad["client"]["build"] = json!("/Users/example/build");
        assert!(submit(&store, 100, &bad, 1).is_err());
        assert!(submit(
            &store,
            RECORD_MAX_BYTES + 1,
            &serde_json::to_value(record()).unwrap(),
            1
        )
        .is_err());
        assert!(!store.exists());
        let ok = submit(&store, 100, &serde_json::to_value(record()).unwrap(), 1).unwrap();
        assert_eq!(ok, json!({"stored": true}));
        assert!(store.join(STORE_FILE).exists());
    }

    #[test]
    fn a_record_too_large_or_with_a_non_word_is_refused() {
        let params = serde_json::to_value(record()).unwrap();
        let e = check(RECORD_MAX_BYTES + 1, &params).unwrap_err();
        assert_eq!(e.data.as_ref().unwrap()["code"], "too_large", "{e:?}");
        let mut bad = params.clone();
        bad["end"] = json!("the user typed hello world");
        assert_eq!(check(100, &bad).unwrap_err().code, INVALID_PARAMS);
        let mut bad = params.clone();
        bad["id"] = json!("not-a-trace");
        assert_eq!(check(100, &bad).unwrap_err().code, INVALID_PARAMS);
        assert_eq!(
            check(100, &json!({"id": T1})).unwrap_err().code,
            INVALID_PARAMS
        );
        assert!(check(100, &params).is_ok());
    }
}
