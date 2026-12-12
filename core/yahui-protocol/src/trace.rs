//! Latency traces (protocol/latency-traces.md, docs/02-gateway/02.04
//! "Latency traces"): what a device with the Latency debug switch on records
//! for one user action, and what the hub and the source report for it.
//!
//! - Every request of a traced action carries the trace's id
//!   (`Request.trace`).
//! - Its response carries [`Timing`] (`Response.timing`): each server hop's
//!   durations, on that hop's own clock.
//! - Pushes that follow it carry [`TraceMark`]s (`Notification.traces`):
//!   when each hop sent them, on its own clock.
//! - The finished trace goes to the hub as one [`TraceRecord`]
//!   (`trace.submit`), which the hub appends to its rolling store
//!   ([`StoredTrace`] lines).
//!
//! Every time is a whole number of milliseconds: a duration, or an offset
//! from a reference instant on one process's monotonic clock. A server hop's
//! reference is the arrival there of the trace's first request; the
//! client's is the start of the action (the tap). No wall-clock time
//! travels; the hub stamps its own when it stores a record. Requests and
//! pushes of untraced actions carry nothing, and servers keep nothing for
//! them.

use crate::ids::TraceId;
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};

/// Hub-only methods of this module (never forwarded to a source).
pub const TRACE_PREFIX: &str = "trace.";
/// `trace.submit` (client → hub): params a [`TraceRecord`], result
/// [`TraceSubmitResult`].
pub const TRACE_SUBMIT: &str = "trace.submit";

/// A server marks pushes for a trace until this long after the latest
/// request of the trace reached it.
pub const MARK_WINDOW_MS: u64 = 120_000;
/// Traces a server keeps per client connection; the oldest goes first.
pub const OPEN_TRACES_MAX: usize = 16;

/// The largest `trace.submit` request the hub takes, in bytes of JSON.
pub const RECORD_MAX_BYTES: usize = 64 * 1024;
/// At most this many events, requests and pushes in one record each.
pub const RECORD_LIST_MAX: usize = 64;
/// At most this many steps in one [`HopTiming`] or [`TraceMark`].
pub const STEPS_MAX: usize = 32;
/// The longest word ([`is_word`]) in a record.
pub const WORD_MAX: usize = 64;

/// The hub's store: a folder in its state directory holding
/// [`STORE_FILE`], and [`STORE_FILE_OLD`] once the first file filled.
pub const STORE_DIR: &str = "traces";
pub const STORE_FILE: &str = "traces.jsonl";
pub const STORE_FILE_OLD: &str = "traces.1.jsonl";
/// When a line would take [`STORE_FILE`] past this size, the file becomes
/// [`STORE_FILE_OLD`] (replacing the one before) and a new file starts: at
/// most twice this on disk.
pub const STORE_FILE_MAX_BYTES: u64 = 4 * 1024 * 1024;

impl TraceId {
    /// 16 to 32 lowercase hex digits. A server takes a request whose
    /// `trace` is not one as untraced.
    pub fn is_valid(&self) -> bool {
        (16..=32).contains(&self.0.len())
            && self
                .0
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
}

/// A word of a record: a method, kind, state, reason, op or platform name.
/// Lowercase ASCII letters, digits and `. _ : -`, starting with a letter
/// or digit, at most [`WORD_MAX`] bytes. Text, paths and anything with
/// spaces or slashes fail it.
pub fn is_word(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= WORD_MAX
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".:_-".contains(&b))
}

// ---------------------------------------------------------------------------
// What the servers report

/// `Response.timing`: what the hub and the source did with a request that
/// carried `trace`. Present on every response to such a request, errors
/// included; each hop fills its own part.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub: Option<HopTiming>,
    /// Absent when the hub answered the request itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<HopTiming>,
}

/// One hop's handling of one request, on that hop's monotonic clock.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HopTiming {
    /// This request's arrival, ms after the trace's first request arrived
    /// at this hop (0 for that one).
    pub at_ms: u64,
    /// From reading the request to queueing its response.
    pub ms: u64,
    /// Work for the trace that ended since this hop last reported the
    /// trace to this connection (on a response or a mark).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
}

/// One piece of server work for a trace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// What it was, a word: `forward` (the hub: the request sent to the
    /// source until its response read), `journal` (the source: the command
    /// record made durable), `backend.<call>` (the source: one call into
    /// its backend, `backend.execute`, `backend.launch_agent`, ...),
    /// `herdr.<method>` (the Herdr backend: one call of Herdr's API,
    /// `herdr.agent.start`, ...). Open: protocol/latency-traces.md lists
    /// the words in use.
    pub op: String,
    /// Its start, ms after the trace's first request arrived at this hop.
    pub at_ms: u64,
    pub ms: u64,
    /// The error code, when it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// `Notification.traces` element: this push followed a traced request of
/// the same client connection and concerns what the trace's requests named
/// (scope rule: protocol/latency-traces.md "Marks").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceMark {
    pub id: TraceId,
    /// When the source sent the push, ms after the trace's first request
    /// arrived at the source. Absent on a push the hub made itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ms: Option<u64>,
    /// When the hub sent it on, ms after the trace's first request arrived
    /// at the hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_ms: Option<u64>,
    /// The source's work for the trace that ended since it last reported
    /// the trace to this connection.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
}

// ---------------------------------------------------------------------------
// The record a device sends

open_enum! {
    /// The user action a trace follows (start and end of each:
    /// protocol/latency-traces.md "Actions").
    pub enum TraceAction {
        MessageSend => "message.send",
        TabCreate => "tab.create",
        PaneSplit => "pane.split",
        TabClose => "tab.close",
        PaneClose => "pane.close",
        AgentStart => "agent.start",
        LaunchAnswer => "launch.answer",
        PaneOpen => "pane.open",
        HistoryOlder => "history.older",
        RequestAnswer => "request.answer",
        AgentStop => "agent.stop",
        CommandUnblock => "command.unblock",
        AttachmentUpload => "attachment.upload",
        AppForeground => "app.foreground",
        AppColdStart => "app.cold_start",
    }
}

open_enum! {
    /// How a trace ended.
    pub enum TraceOutcome {
        /// The action reached its end state.
        Done => "done",
        /// It did not within its time limit.
        Timeout => "timeout",
        /// It was refused or failed (`end` holds the reason or error code).
        Failed => "failed",
        /// The user left it (closed the pane, sent the app to the
        /// background) before the end.
        Cancelled => "cancelled",
    }
}

/// `trace.submit` params: one finished trace, as the device recorded it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceRecord {
    pub id: TraceId,
    pub action: TraceAction,
    pub outcome: TraceOutcome,
    /// The last state the action reached (`done`: its end state), or the
    /// reason or error code when it `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    /// From the start of the action to its end (or the time limit).
    pub ms: u64,
    pub client: TraceClient,
    /// Moments only the client sees, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<ClientEvent>,
    /// The requests the action sent, in the order sent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<TracedRequest>,
    /// Marked pushes, in the order received: the first
    /// [`RECORD_LIST_MAX`] - 1 and the last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pushes: Vec<TracedPush>,
    /// Marked pushes left out of `pushes`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pushes_dropped: u32,
    /// Where the servers' reference instants fall on the client's clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<TraceClock>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The device, as far as latency depends on it. Words only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceClient {
    /// `mac`, `iphone`, `ipad`.
    pub platform: String,
    /// The app's version and build as one word (`1.4.0-212`).
    pub build: String,
    /// How the device reached the hub: `local_socket`, `tls`, `relay`, `tailnet`.
    pub route: String,
    /// The route to the machine the action went to: `direct`, `via_hub`,
    /// `relay_direct`, `relay_via_hub`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_route: Option<String>,
    /// `wifi`, `cellular`, `wired`, `other`, when the platform says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
}

/// A moment on the client: a state the action reached, or a paint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientEvent {
    /// A word: `shown`, `painted`, `cache_shown`, `connected`,
    /// `in_record`, `launch.ready`, ... (protocol/latency-traces.md).
    pub what: String,
    /// ms after the start of the action.
    pub at_ms: u64,
}

/// One request of the action.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TracedRequest {
    pub method: String,
    /// `command.submit`: the command's kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Written, ms after the start of the action.
    pub sent_ms: u64,
    /// Its response read; absent when none came before the trace ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_ms: Option<u64>,
    /// What came back: `ok`, a command's state (`submitted`,
    /// `dispatching`, `failed`, `outcome_unknown`), or the error code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// A refusal's reason (`error.details.reason`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The response's `timing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<Timing>,
    /// The request's and the response's frame sizes as written on the wire
    /// (compressed when they were).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_out: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_in: Option<u64>,
}

/// One marked push.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TracedPush {
    /// A `watch.event`'s type (`catalog.patch`, `agent.patch`), else the
    /// notification's method (`terminal.view.event`, `command.updated`).
    pub what: String,
    /// Read, ms after the start of the action.
    pub received_ms: u64,
    /// The mark's offsets and steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    /// Its frame size as written on the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// Where each server hop's reference instant (the arrival there of the
/// trace's first request) falls on the client's clock.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceClock {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub: Option<ClockOffset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ClockOffset>,
}

/// One hop's reference instant on the client's clock, NTP style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockOffset {
    /// ms after the start of the action (an estimate: it can come out
    /// slightly negative).
    pub at_ms: i64,
    /// The estimate is within this many ms either way: half the time the
    /// request and its response spent outside the hop.
    pub error_ms: u64,
}

impl ClockOffset {
    /// The estimate from one exchange: the client wrote the request at
    /// `sent_ms` and read its response at `received_ms`; the hop reports
    /// `hop`. Assumes the way there took as long as the way back, so the
    /// request reached the hop in the middle of the time it spent outside
    /// it.
    pub fn from_exchange(sent_ms: u64, received_ms: u64, hop: &HopTiming) -> Option<ClockOffset> {
        let round_trip = received_ms.checked_sub(sent_ms)?;
        let outside = round_trip.saturating_sub(hop.ms);
        let there = outside / 2;
        Some(ClockOffset {
            at_ms: sent_ms as i64 + there as i64 - hop.at_ms as i64,
            error_ms: outside - there,
        })
    }
}

impl TraceClock {
    /// Each hop's estimate from the request with the smallest error.
    pub fn estimate(requests: &[TracedRequest]) -> TraceClock {
        let best = |hop: fn(&Timing) -> Option<&HopTiming>| {
            requests
                .iter()
                .filter_map(|r| {
                    let h = hop(r.timing.as_ref()?)?;
                    ClockOffset::from_exchange(r.sent_ms, r.received_ms?, h)
                })
                .min_by_key(|c| c.error_ms)
        };
        TraceClock {
            hub: best(|t| t.hub.as_ref()),
            source: best(|t| t.source.as_ref()),
        }
    }

    /// When a marked push left its first server hop, ms after the start of
    /// the action: the source's offset placed with the source's estimate,
    /// else the hub's.
    pub fn sent_ms(&self, push: &TracedPush) -> Option<i64> {
        match (push.source_ms, self.source, push.hub_ms, self.hub) {
            (Some(ms), Some(c), _, _) => Some(c.at_ms + ms as i64),
            (_, _, Some(ms), Some(c)) => Some(c.at_ms + ms as i64),
            _ => None,
        }
    }
}

/// `trace.submit` result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceSubmitResult {
    pub stored: bool,
}

/// One line of the hub's store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredTrace {
    /// When the hub stored it (Unix ms, the hub's clock).
    pub stored_at: u64,
    pub trace: TraceRecord,
}

impl TraceRecord {
    /// What the hub checks before it stores a record: a valid id, every
    /// string a word ([`is_word`]), lists within their limits. A record that
    /// fails is refused (`invalid_params`) and nothing is stored.
    pub fn check(&self) -> Result<(), String> {
        if !self.id.is_valid() {
            return Err("id is not a trace id".into());
        }
        let mut words: Vec<(&str, &str)> = vec![
            ("action", self.action.as_str()),
            ("outcome", self.outcome.as_str()),
            ("client.platform", self.client.platform.as_str()),
            ("client.build", self.client.build.as_str()),
            ("client.route", self.client.route.as_str()),
        ];
        for (name, v) in [
            ("end", &self.end),
            ("client.machine_route", &self.client.machine_route),
            ("client.network", &self.client.network),
        ] {
            if let Some(v) = v {
                words.push((name, v));
            }
        }
        for (name, n) in [
            ("events", self.events.len()),
            ("requests", self.requests.len()),
            ("pushes", self.pushes.len()),
        ] {
            if n > RECORD_LIST_MAX {
                return Err(format!("{name}: more than {RECORD_LIST_MAX}"));
            }
        }
        for e in &self.events {
            words.push(("events.what", &e.what));
        }
        let mut steps: Vec<&[Step]> = Vec::new();
        for r in &self.requests {
            words.push(("requests.method", &r.method));
            for (name, v) in [
                ("requests.kind", &r.kind),
                ("requests.result", &r.result),
                ("requests.reason", &r.reason),
            ] {
                if let Some(v) = v {
                    words.push((name, v));
                }
            }
            if let Some(t) = &r.timing {
                steps.extend(
                    [&t.hub, &t.source]
                        .into_iter()
                        .flatten()
                        .map(|h| h.steps.as_slice()),
                );
            }
        }
        for p in &self.pushes {
            words.push(("pushes.what", &p.what));
            steps.push(&p.steps);
        }
        for s in steps {
            if s.len() > STEPS_MAX {
                return Err(format!("steps: more than {STEPS_MAX}"));
            }
            for st in s {
                words.push(("steps.op", &st.op));
                if let Some(c) = &st.code {
                    words.push(("steps.code", c));
                }
            }
        }
        match words.into_iter().find(|(_, v)| !is_word(v)) {
            Some((name, _)) => Err(format!("{name} is not a word")),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsonrpc::{Message, Notification, Request, Response};
    use serde_json::{json, Value};

    fn id() -> TraceId {
        TraceId::new("5f0c2a9e41d87b36")
    }

    /// A finished `tab.create` over a relay: the tab shown from a catalog
    /// patch, then its first screen painted.
    fn record() -> TraceRecord {
        TraceRecord {
            id: id(),
            action: TraceAction::TabCreate,
            outcome: TraceOutcome::Done,
            end: Some("painted".into()),
            ms: 612,
            client: TraceClient {
                platform: "iphone".into(),
                build: "1.4.0-212".into(),
                route: "relay".into(),
                machine_route: Some("relay_via_hub".into()),
                network: Some("cellular".into()),
            },
            events: vec![
                ClientEvent {
                    what: "shown".into(),
                    at_ms: 298,
                },
                ClientEvent {
                    what: "painted".into(),
                    at_ms: 612,
                },
            ],
            requests: vec![
                TracedRequest {
                    method: "command.submit".into(),
                    kind: Some("tab.create".into()),
                    sent_ms: 4,
                    received_ms: Some(284),
                    result: Some("submitted".into()),
                    timing: Some(Timing {
                        hub: Some(HopTiming {
                            at_ms: 0,
                            ms: 141,
                            steps: vec![Step {
                                op: "forward".into(),
                                at_ms: 1,
                                ms: 139,
                                code: None,
                            }],
                        }),
                        source: Some(HopTiming {
                            at_ms: 0,
                            ms: 137,
                            steps: vec![
                                Step {
                                    op: "journal".into(),
                                    at_ms: 0,
                                    ms: 2,
                                    code: None,
                                },
                                Step {
                                    op: "backend.execute".into(),
                                    at_ms: 2,
                                    ms: 133,
                                    code: None,
                                },
                            ],
                        }),
                    }),
                    bytes_out: Some(301),
                    bytes_in: Some(388),
                    ..Default::default()
                },
                TracedRequest {
                    method: "terminal.view.open".into(),
                    sent_ms: 300,
                    received_ms: Some(590),
                    result: Some("ok".into()),
                    timing: Some(Timing {
                        hub: Some(HopTiming {
                            at_ms: 440,
                            ms: 22,
                            steps: vec![],
                        }),
                        source: Some(HopTiming {
                            at_ms: 441,
                            ms: 20,
                            steps: vec![],
                        }),
                    }),
                    ..Default::default()
                },
            ],
            pushes: vec![TracedPush {
                what: "catalog.patch".into(),
                received_ms: 296,
                source_ms: Some(140),
                hub_ms: Some(143),
                steps: vec![],
                bytes: Some(912),
            }],
            pushes_dropped: 0,
            clock: None,
        }
    }

    #[test]
    fn trace_ids_and_words() {
        assert!(id().is_valid());
        assert!(TraceId::new("0123456789abcdef0123456789abcdef").is_valid());
        for bad in [
            "",
            "5f0c2a9e41d87b3",
            "5F0C2A9E41D87B36",
            "5f0c2a9e41d87b3g",
            "5f0c-a9e41d87b36",
        ] {
            assert!(!TraceId::new(bad).is_valid(), "{bad:?}");
        }
        for w in [
            "command.submit",
            "herdr.agent.start",
            "outcome_unknown",
            "1.4.0-212",
            "relay_via_hub",
            "a:b",
        ] {
            assert!(is_word(w), "{w:?}");
        }
        for w in [
            "",
            "Fix the build",
            "/Users/example/src",
            "machine a",
            "-x",
            "café",
            &"a".repeat(WORD_MAX + 1),
        ] {
            assert!(!is_word(w), "{w:?}");
        }
    }

    #[test]
    fn untraced_envelopes_carry_nothing() {
        let r = Request::new("1", "catalog.watch", json!({"machine_id": "m"}));
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(
            v,
            json!({"jsonrpc": "2.0", "id": "1", "method": "catalog.watch", "params": {"machine_id": "m"}})
        );
        let back: Request = serde_json::from_value(v).unwrap();
        assert_eq!(back.trace, None);

        let ok: Response = Response::ok("1", json!({}));
        assert_eq!(
            serde_json::to_value(&ok).unwrap(),
            json!({"jsonrpc": "2.0", "id": "1", "result": {}})
        );

        let n = Notification::new("watch.event", json!({}));
        assert_eq!(
            serde_json::to_value(&n).unwrap(),
            json!({"jsonrpc": "2.0", "method": "watch.event", "params": {}})
        );
    }

    #[test]
    fn a_traced_request_its_timing_and_a_marked_push() {
        let r = Request::new("7", "command.submit", json!({})).with_trace(id());
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["trace"], json!("5f0c2a9e41d87b36"));
        let Message::Request(back) = serde_json::from_value::<Message>(v).unwrap() else {
            panic!()
        };
        assert_eq!(back.trace, Some(id()));

        let timing = Timing {
            hub: Some(HopTiming {
                at_ms: 0,
                ms: 141,
                steps: vec![Step {
                    op: "forward".into(),
                    at_ms: 1,
                    ms: 139,
                    code: None,
                }],
            }),
            source: Some(HopTiming {
                at_ms: 0,
                ms: 137,
                steps: vec![Step {
                    op: "backend.execute".into(),
                    at_ms: 2,
                    ms: 133,
                    code: Some("target_stale".into()),
                }],
            }),
        };
        let resp = Response::ok("7", json!({"state": "submitted"})).with_timing(timing.clone());
        let v = serde_json::to_value(&resp).unwrap();
        assert_eq!(
            v["timing"],
            json!({"hub": {"at_ms": 0, "ms": 141, "steps": [{"op": "forward", "at_ms": 1, "ms": 139}]},
                   "source": {"at_ms": 0, "ms": 137, "steps": [{"op": "backend.execute", "at_ms": 2, "ms": 133, "code": "target_stale"}]}})
        );
        let back: Response = serde_json::from_value(v).unwrap();
        assert_eq!(back.timing, Some(timing.clone()));
        // An error response keeps its timing too, and typed results keep it.
        let err: Response = serde_json::from_value(json!({
            "jsonrpc": "2.0", "id": "8", "error": {"code": -32601, "message": "method not found: x"},
            "timing": {"hub": {"at_ms": 3, "ms": 0}}
        }))
        .unwrap();
        assert_eq!(
            err.timing
                .as_ref()
                .and_then(|t| t.hub.as_ref())
                .map(|h| h.at_ms),
            Some(3)
        );
        let typed = back.parse_result::<Value>().unwrap();
        assert_eq!(typed.timing, Some(timing));

        let mut n = Notification::new("watch.event", json!({"type": "catalog.patch"}));
        n.traces.push(TraceMark {
            id: id(),
            source_ms: Some(140),
            hub_ms: Some(143),
            steps: vec![],
        });
        let v = serde_json::to_value(&n).unwrap();
        assert_eq!(
            v["traces"],
            json!([{"id": "5f0c2a9e41d87b36", "source_ms": 140, "hub_ms": 143}])
        );
        let Message::Notification(back) = serde_json::from_value::<Message>(v).unwrap() else {
            panic!()
        };
        assert_eq!(back.traces, n.traces);
    }

    #[test]
    fn a_record_round_trips_and_passes_the_check() {
        let r = record();
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["action"], json!("tab.create"));
        assert_eq!(
            v["client"],
            json!({"platform": "iphone", "build": "1.4.0-212", "route": "relay",
                                       "machine_route": "relay_via_hub", "network": "cellular"})
        );
        assert!(v.get("pushes_dropped").is_none() && v.get("clock").is_none());
        let back: TraceRecord = serde_json::from_value(v).unwrap();
        assert_eq!(back, r);
        assert_eq!(r.check(), Ok(()));
        assert!(serde_json::to_vec(&r).unwrap().len() < RECORD_MAX_BYTES);

        let stored = StoredTrace {
            stored_at: 1_765_000_000_000,
            trace: r.clone(),
        };
        let line = serde_json::to_string(&stored).unwrap();
        assert!(!line.contains('\n'));
        assert_eq!(serde_json::from_str::<StoredTrace>(&line).unwrap(), stored);
    }

    #[test]
    fn the_check_refuses_text_paths_and_long_lists() {
        let refused = |f: &dyn Fn(&mut TraceRecord)| {
            let mut r = record();
            f(&mut r);
            r.check().unwrap_err()
        };
        assert_eq!(
            refused(&|r| r.id = TraceId::new("not-a-trace")),
            "id is not a trace id"
        );
        assert_eq!(
            refused(&|r| r.end = Some("Fix the build".into())),
            "end is not a word"
        );
        assert_eq!(
            refused(&|r| r.events[0].what = "/Users/example".into()),
            "events.what is not a word"
        );
        assert_eq!(
            refused(&|r| r.requests[0].reason = Some("not now".into())),
            "requests.reason is not a word"
        );
        assert_eq!(
            refused(&|r| r.requests[0]
                .timing
                .as_mut()
                .unwrap()
                .source
                .as_mut()
                .unwrap()
                .steps[0]
                .op = "herdr agent".into()),
            "steps.op is not a word"
        );
        assert_eq!(
            refused(&|r| r.client.network = Some("Home Wi-Fi".into())),
            "client.network is not a word"
        );
        assert_eq!(
            refused(&|r| r.action = TraceAction::from("Open Pane")),
            "action is not a word"
        );
        assert_eq!(
            refused(&|r| r.events = vec![
                ClientEvent {
                    what: "shown".into(),
                    at_ms: 1
                };
                RECORD_LIST_MAX + 1
            ]),
            "events: more than 64"
        );
        assert_eq!(
            refused(&|r| r.pushes[0].steps = vec![
                Step {
                    op: "journal".into(),
                    ..Default::default()
                };
                STEPS_MAX + 1
            ]),
            "steps: more than 32"
        );
        // Unknown fields are not stored: the hub keeps the typed record.
        let mut v = serde_json::to_value(record()).unwrap();
        v["note"] = json!("free text");
        v["client"]["host"] = json!("machine-a");
        let typed: TraceRecord = serde_json::from_value(v).unwrap();
        let again = serde_json::to_value(&typed).unwrap();
        assert!(again.get("note").is_none() && again["client"].get("host").is_none());
    }

    #[test]
    fn the_clock_is_placed_from_the_closest_exchange() {
        let r = record();
        // Source: request 1 spent 280 - 137 = 143 ms outside the source
        // (71 there, 72 back): its first arrival at 4 + 71 = 75 ± 72.
        // Request 2: 290 - 20 = 270 outside (135 there): 300 + 135 - 441 = -6 ± 135.
        let c = TraceClock::estimate(&r.requests);
        assert_eq!(
            c.source,
            Some(ClockOffset {
                at_ms: 75,
                error_ms: 72
            })
        );
        // Hub: request 1, 280 - 141 = 139 outside: 4 + 69 = 73 ± 70.
        assert_eq!(
            c.hub,
            Some(ClockOffset {
                at_ms: 73,
                error_ms: 70
            })
        );
        // The catalog patch left the source at 75 + 140 = 215 and was read at 296.
        assert_eq!(c.sent_ms(&r.pushes[0]), Some(215));
        // Only the hub's offset: placed with the hub's estimate.
        let p = TracedPush {
            source_ms: None,
            hub_ms: Some(10),
            ..r.pushes[0].clone()
        };
        assert_eq!(c.sent_ms(&p), Some(83));
        // No response, no estimate.
        let lost = TracedRequest {
            received_ms: None,
            ..r.requests[0].clone()
        };
        assert_eq!(TraceClock::estimate(&[lost]), TraceClock::default());
        // A hop that reports more than the round trip (clocks never run
        // backwards, but rounding can): nothing outside, no error.
        let h = HopTiming {
            at_ms: 0,
            ms: 50,
            steps: vec![],
        };
        assert_eq!(
            ClockOffset::from_exchange(10, 59, &h),
            Some(ClockOffset {
                at_ms: 10,
                error_ms: 0
            })
        );
        assert_eq!(ClockOffset::from_exchange(10, 9, &h), None);
    }

    #[test]
    fn vocabularies() {
        assert_eq!(TraceAction::KNOWN.len(), 15);
        for a in TraceAction::KNOWN {
            assert!(is_word(a.as_str()));
        }
        for o in TraceOutcome::KNOWN {
            assert!(is_word(o.as_str()));
        }
        assert_eq!(TraceOutcome::from("cancelled"), TraceOutcome::Cancelled);
    }
}
