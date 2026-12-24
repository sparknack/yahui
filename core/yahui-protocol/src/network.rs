//! Network Debug (docs/02-gateway/02.04): what each frame is for, the
//! always-on counters every link keeps, and the snapshot shapes the hub,
//! the source and the client library report.
//!
//! - [`Purpose`]: the traffic categories, decided where a frame is written
//!   or read (a request by its method and params, a response by the
//!   request it answers, a notification by its method or event type).
//!   Network Debug's own requests and pushes (`network.*`) are
//!   [`Purpose::Debug`] on every link, so a viewer can leave them out of
//!   every figure without estimating anything.
//! - [`Meter`]: totals since the start (or the last reset) and one-second
//!   buckets for the last minute, per purpose and direction, plus request
//!   counts and latency. One short lock per frame; cheap enough to stay on.
//! - [`LinkTraffic`] and the snapshot structs: what `network.snapshot`,
//!   `network.watch` and `network.update` carry (protocol/network-debug.md).

use crate::methods::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// `network.snapshot` (hub: the aggregate; source: its own counters).
pub const NETWORK_SNAPSHOT: &str = "network.snapshot";
/// `network.watch {interval_ms}`: a snapshot now and `network.update` pushes.
pub const NETWORK_WATCH: &str = "network.watch";
/// `network.unwatch {watch_id}`.
pub const NETWORK_UNWATCH: &str = "network.unwatch";
/// `network.reset`: zero every counter (hub, its sources, their Herdr meters).
pub const NETWORK_RESET: &str = "network.reset";
/// Notification of a network watch: `{watch_id, snapshot}`.
pub const NETWORK_UPDATE: &str = "network.update";
/// The method prefix that marks Network Debug's own traffic.
pub const NETWORK_PREFIX: &str = "network.";

/// The recent windows every snapshot reports, in seconds.
pub const WINDOWS: [u32; 3] = [1, 10, 60];
/// Latency samples kept per purpose for the percentiles.
pub const LATENCY_SAMPLES: usize = 128;

/// What a frame is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// Machine list, catalog snapshots and patches.
    Catalog,
    /// Conversations: agent watches, patches, history, content, agent intents.
    Agent,
    /// Terminal views: open/close and every `terminal.view.event`.
    TerminalOutput,
    /// `terminal.view.send` (keys, text, paste, mouse, resize, focus).
    TerminalInput,
    /// Reads of a terminal's screen (`agent.screen`; at the Herdr boundary
    /// the agent service's screen reads and process probes).
    Screen,
    /// Management commands, command records, worktrees, hub links.
    Management,
    /// Port forwarding: `forward.*` and every stream frame (the forwarded
    /// TCP bytes, acknowledgements, ends).
    Forward,
    /// Session setup, `watch.close`, heartbeats (none exist today) and
    /// anything not classified above.
    Other,
    /// Network Debug's own requests, responses and updates, and the
    /// latency traces' `trace.submit` (`crate::trace`).
    Debug,
}

impl Purpose {
    pub const ALL: [Purpose; 9] = [
        Purpose::Catalog,
        Purpose::Agent,
        Purpose::TerminalOutput,
        Purpose::TerminalInput,
        Purpose::Screen,
        Purpose::Management,
        Purpose::Forward,
        Purpose::Other,
        Purpose::Debug,
    ];

    fn index(self) -> usize {
        self as usize
    }

    /// The purpose of a request or notification `method` with `params`.
    pub fn of_method(method: &str, params: &Value) -> Purpose {
        if method.starts_with(NETWORK_PREFIX)
            || method.starts_with(crate::trace::TRACE_PREFIX)
            || method == crate::methods::SOURCE_PING
            || method == crate::resources::MACHINE_RESOURCES
        {
            return Purpose::Debug;
        }
        match method {
            MACHINES_WATCH | CATALOG_GET | CATALOG_WATCH => Purpose::Catalog,
            WATCH_EVENT => {
                Purpose::of_event_type(params.get("type").and_then(Value::as_str).unwrap_or(""))
            }
            COMMAND_SUBMIT | COMMAND_UPDATED => {
                let kind = params.get("kind").and_then(Value::as_str).unwrap_or("");
                if crate::agent::is_intent_kind(kind) || kind.starts_with("agent.") {
                    Purpose::Agent
                } else {
                    Purpose::Management
                }
            }
            COMMAND_GET
            | COMMAND_RESOLVE
            | WORKTREE_LIST
            | WORKSPACE_SHOWN
            | GATEWAY_ENDPOINTS_CHANGED
            | "hub.links" => Purpose::Management,
            TERMINAL_VIEW_SEND => Purpose::TerminalInput,
            m if m.starts_with("terminal.view.") => Purpose::TerminalOutput,
            crate::agent::AGENT_SCREEN => Purpose::Screen,
            m if m.starts_with("agent.") => Purpose::Agent,
            m if m.starts_with("forward.") => Purpose::Forward,
            _ => Purpose::Other,
        }
    }

    /// The purpose of a `watch.event` of type `t`.
    pub fn of_event_type(t: &str) -> Purpose {
        if t.starts_with("agent.") {
            Purpose::Agent
        } else if t.starts_with("catalog.") || t.starts_with("machines.") {
            Purpose::Catalog
        } else {
            Purpose::Other
        }
    }

    /// The purpose of a decoded request or notification; `None` for a
    /// response (its purpose is the request's).
    pub fn of_message(v: &Value) -> Option<Purpose> {
        let method = v.get("method").and_then(Value::as_str)?;
        Some(Purpose::of_method(
            method,
            v.get("params").unwrap_or(&Value::Null),
        ))
    }
}

/// Which way a frame went, seen from the process that measures it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
}

/// What a link's request latency means (it depends on the viewpoint).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LatencyKind {
    /// The measuring side sent the requests: write to response read.
    RoundTrip,
    /// The measuring side answered them: request read to response queued.
    Handling,
    /// Calls into a local backend (Herdr): call to return.
    Call,
    /// No requests are timed on this link (count only).
    None,
}

/// Bytes and frames (messages).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flow {
    pub bytes: u64,
    pub messages: u64,
}

impl Flow {
    pub fn add(&mut self, o: Flow) {
        self.bytes += o.bytes;
        self.messages += o.messages;
    }
    pub fn is_zero(&self) -> bool {
        self.bytes == 0 && self.messages == 0
    }
}

/// The traffic of the last `secs` complete seconds (`secs` is less than
/// the window while the link is younger than it; 0: nothing complete yet).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub window: u32,
    pub secs: u32,
    pub r#in: Flow,
    pub out: Flow,
}

/// Request counts and latency of one purpose (microseconds; percentiles
/// over the last [`LATENCY_SAMPLES`] completions).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Latency {
    pub count: u64,
    pub errors: u64,
    pub avg_us: u64,
    pub p50_us: u64,
    pub p95_us: u64,
    pub max_us: u64,
    pub last_us: u64,
}

/// One purpose of one link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurposeTraffic {
    pub purpose: Purpose,
    pub r#in: Flow,
    pub out: Flow,
    /// One entry per [`WINDOWS`] value, in that order.
    pub recent: Vec<Window>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests: Option<Latency>,
}

/// One link from one viewpoint: every purpose that saw traffic since
/// `age_ms` ago (the start or the last reset).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkTraffic {
    pub age_ms: u64,
    pub latency: LatencyKind,
    pub purposes: Vec<PurposeTraffic>,
}

const N: usize = Purpose::ALL.len();
/// 60 complete seconds plus the current one.
const RING: usize = 61;

#[derive(Clone, Copy, Default)]
struct Bucket {
    sec: u64,
    v: [[Flow; 2]; N],
}

#[derive(Default)]
struct Lat {
    count: u64,
    errors: u64,
    sum_us: u64,
    max_us: u64,
    last_us: u64,
    recent: VecDeque<u64>,
}

struct MeterInner {
    since: Instant,
    totals: [[Flow; 2]; N],
    ring: [Bucket; RING],
    lat: [Lat; N],
}

impl MeterInner {
    fn new(now: Instant) -> Self {
        MeterInner {
            since: now,
            totals: [[Flow::default(); 2]; N],
            // Second 0 is the current one; a bucket of another second is stale.
            ring: [Bucket {
                sec: u64::MAX,
                v: [[Flow::default(); 2]; N],
            }; RING],
            lat: Default::default(),
        }
    }
}

/// Always-on counters of one link from one viewpoint.
pub struct Meter {
    kind: LatencyKind,
    inner: Mutex<MeterInner>,
}

fn dir_index(d: Direction) -> usize {
    match d {
        Direction::In => 0,
        Direction::Out => 1,
    }
}

impl Meter {
    pub fn new(kind: LatencyKind) -> Meter {
        Meter {
            kind,
            inner: Mutex::new(MeterInner::new(Instant::now())),
        }
    }

    /// Counts one message of `bytes` (a frame: header included).
    pub fn record(&self, dir: Direction, purpose: Purpose, bytes: usize) {
        self.record_at(Instant::now(), dir, purpose, bytes)
    }

    /// [`Meter::record`] at a given instant (tests).
    pub fn record_at(&self, now: Instant, dir: Direction, purpose: Purpose, bytes: usize) {
        let f = Flow {
            bytes: bytes as u64,
            messages: 1,
        };
        let mut m = self.inner.lock().unwrap();
        let sec = now.saturating_duration_since(m.since).as_secs();
        let (p, d) = (purpose.index(), dir_index(dir));
        m.totals[p][d].add(f);
        let b = &mut m.ring[(sec % RING as u64) as usize];
        if b.sec != sec {
            *b = Bucket {
                sec,
                v: [[Flow::default(); 2]; N],
            };
        }
        b.v[p][d].add(f);
    }

    /// Counts a completed request: its latency (as [`Meter::kind`] means it)
    /// and whether it failed (an error response, a timeout, a lost link).
    pub fn request(&self, purpose: Purpose, took: Duration, failed: bool) {
        let us = took.as_micros().min(u64::MAX as u128) as u64;
        let mut m = self.inner.lock().unwrap();
        let l = &mut m.lat[purpose.index()];
        l.count += 1;
        if failed {
            l.errors += 1;
        }
        l.sum_us = l.sum_us.saturating_add(us);
        l.max_us = l.max_us.max(us);
        l.last_us = us;
        if l.recent.len() == LATENCY_SAMPLES {
            l.recent.pop_front();
        }
        l.recent.push_back(us);
    }

    /// Zeroes everything; the age starts again.
    pub fn reset(&self) {
        *self.inner.lock().unwrap() = MeterInner::new(Instant::now());
    }

    pub fn kind(&self) -> LatencyKind {
        self.kind
    }

    pub fn snapshot(&self) -> LinkTraffic {
        self.snapshot_at(Instant::now())
    }

    /// [`Meter::snapshot`] at a given instant (tests).
    pub fn snapshot_at(&self, now: Instant) -> LinkTraffic {
        let m = self.inner.lock().unwrap();
        let age = now.saturating_duration_since(m.since);
        let cur = age.as_secs();
        let mut purposes = Vec::new();
        for p in Purpose::ALL {
            let i = p.index();
            let l = &m.lat[i];
            let [tin, tout] = m.totals[i];
            if tin.is_zero() && tout.is_zero() && l.count == 0 {
                continue;
            }
            let recent = WINDOWS
                .iter()
                .map(|&w| {
                    let secs = (w as u64).min(cur);
                    let mut win = Window {
                        window: w,
                        secs: secs as u32,
                        ..Window::default()
                    };
                    for s in cur - secs..cur {
                        let b = &m.ring[(s % RING as u64) as usize];
                        if b.sec == s {
                            win.r#in.add(b.v[i][0]);
                            win.out.add(b.v[i][1]);
                        }
                    }
                    win
                })
                .collect();
            let requests = (l.count > 0).then(|| {
                let mut s: Vec<u64> = l.recent.iter().copied().collect();
                s.sort_unstable();
                let pct = |q: f64| s[((s.len() as f64 * q).ceil() as usize).clamp(1, s.len()) - 1];
                Latency {
                    count: l.count,
                    errors: l.errors,
                    avg_us: l.sum_us / l.count,
                    p50_us: pct(0.5),
                    p95_us: pct(0.95),
                    max_us: l.max_us,
                    last_us: l.last_us,
                }
            });
            purposes.push(PurposeTraffic {
                purpose: p,
                r#in: tin,
                out: tout,
                recent,
                requests,
            });
        }
        LinkTraffic {
            age_ms: age.as_millis() as u64,
            latency: self.kind,
            purposes,
        }
    }
}

// ---------------------------------------------------------------------
// Snapshots

/// What the counters cover and leave out (shown verbatim by viewers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    pub note: String,
    pub measured: Vec<String>,
    pub excluded: Vec<String>,
}

/// The coverage of this implementation.
pub fn coverage() -> Coverage {
    Coverage {
        note: "Application bytes, not OS network usage: Yahui frames (4-byte length + JSON) \
               counted where they are written and read."
            .into(),
        measured: vec![
            "app ↔ hub, as the app sees it: every frame it writes and reads, with request round trips".into(),
            "app ↔ hub, as the hub sees it: every connected device (local socket or TLS)".into(),
            "hub ↔ source, as the hub sees it: each machine's link (local bridge or ssh), with round trips of the requests it sends".into(),
            "hub ↔ source, as the source sees it: each of its connections, with its own handling time".into(),
            "source ↔ Herdr (local, not network): backend calls with their latency and payload bytes (screen text, terminal output, typed input; catalog reads count calls only)".into(),
        ],
        excluded: vec![
            "TLS records and handshakes, SSH framing, encryption and keepalives".into(),
            "TCP/IP headers, retransmissions, other processes' traffic".into(),
            "the bridge processes' own buffering (they copy the frames unchanged)".into(),
            "the source's reads of agent transcript files and /proc (local disk, not Herdr)".into(),
            "the JSON of Herdr's API itself: the Herdr figures are payload sizes at the backend boundary".into(),
        ],
    }
}

/// The process that answered a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessInfo {
    /// `hub` or `source`.
    pub role: String,
    /// Random per process: a different id means the counters started again.
    pub process_id: String,
    pub uptime_ms: u64,
}

/// A source's own counters (`network.snapshot` on a source).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceNetwork {
    pub process: ProcessInfo,
    pub machine_id: String,
    pub connections: Vec<SourceConnection>,
    /// Source ↔ Herdr (or herdr-core): local, not network.
    pub herdr: LinkTraffic,
}

/// One connection to a source (a hub's bridge, or a local tool).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceConnection {
    /// The source's `connection.id` from its `session.hello` result.
    pub id: String,
    /// Set by the hub: this is its own link to the source.
    #[serde(default)]
    pub this_link: bool,
    pub connected_ms: u64,
    pub traffic: LinkTraffic,
}

/// One client connection of a hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubClient {
    /// The hub's `connection.id` of it (`conn-N`).
    pub id: String,
    pub device_id: String,
    /// `local_socket` or `tls`.
    pub route: String,
    /// The connection that asked for this snapshot.
    pub requester: bool,
    pub connected_ms: u64,
    pub traffic: LinkTraffic,
}

/// One machine link of a hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubSource {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub machine_id: Option<String>,
    /// `local` or `ssh` (the hub's transport to the machine).
    pub transport: String,
    /// The link state (`online`, `connecting`, `reconnecting`, …).
    pub connection: String,
    #[serde(default)]
    pub last_error: Option<String>,
    /// The hub's side of the link, kept across reconnects.
    pub traffic: LinkTraffic,
    /// The source's own counters (polled by the hub, `debug` traffic).
    #[serde(default)]
    pub source: Option<SourceNetwork>,
    #[serde(default)]
    pub source_error: Option<String>,
}

/// A hub's aggregate (`network.snapshot` / `network.update` on a hub).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubNetwork {
    pub process: ProcessInfo,
    pub coverage: Coverage,
    pub clients: Vec<HubClient>,
    pub sources: Vec<HubSource>,
}

/// `network.watch` params.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkWatchParams {
    /// Milliseconds between updates (clamped to 250..=10000; default 1000).
    #[serde(default)]
    pub interval_ms: Option<u64>,
}

/// `network.watch` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkWatchResult {
    pub watch_id: String,
    pub snapshot: HubNetwork,
}

/// `network.update` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkUpdate {
    pub watch_id: String,
    pub snapshot: HubNetwork,
}

/// Clamps a requested watch interval.
pub fn watch_interval(p: &NetworkWatchParams) -> Duration {
    Duration::from_millis(p.interval_ms.unwrap_or(1000).clamp(250, 10_000))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn methods_and_events_are_classified() {
        let p = |m: &str, params: Value| Purpose::of_method(m, &params);
        assert_eq!(p("network.snapshot", json!({})), Purpose::Debug);
        assert_eq!(p("network.update", json!({})), Purpose::Debug);
        assert_eq!(p("trace.submit", json!({})), Purpose::Debug);
        assert_eq!(p("catalog.watch", json!({})), Purpose::Catalog);
        assert_eq!(p("machines.watch", json!({})), Purpose::Catalog);
        assert_eq!(
            p("watch.event", json!({"type": "catalog.patch"})),
            Purpose::Catalog
        );
        assert_eq!(
            p("watch.event", json!({"type": "machines.changed"})),
            Purpose::Catalog
        );
        assert_eq!(
            p("watch.event", json!({"type": "agent.patch"})),
            Purpose::Agent
        );
        assert_eq!(
            p("watch.event", json!({"type": "watch.closed"})),
            Purpose::Other
        );
        assert_eq!(
            p("command.submit", json!({"kind": "prompt.submit"})),
            Purpose::Agent
        );
        assert_eq!(
            p("command.submit", json!({"kind": "workspace.create"})),
            Purpose::Management
        );
        assert_eq!(
            p("command.updated", json!({"kind": "tab.close"})),
            Purpose::Management
        );
        assert_eq!(p("worktree.list", json!({})), Purpose::Management);
        assert_eq!(p("terminal.view.send", json!({})), Purpose::TerminalInput);
        assert_eq!(p("terminal.view.open", json!({})), Purpose::TerminalOutput);
        assert_eq!(p("terminal.view.event", json!({})), Purpose::TerminalOutput);
        assert_eq!(p("agent.screen", json!({})), Purpose::Screen);
        assert_eq!(p("agent.watch", json!({})), Purpose::Agent);
        assert_eq!(p("session.hello", json!({})), Purpose::Other);
        assert_eq!(p("watch.close", json!({})), Purpose::Other);
        assert_eq!(
            Purpose::of_message(&json!({"jsonrpc": "2.0", "id": "1", "result": {}})),
            None
        );
    }

    #[test]
    fn totals_windows_and_latency() {
        let m = Meter::new(LatencyKind::RoundTrip);
        let t0 = m.inner.lock().unwrap().since;
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // Second 0: 100 bytes in; second 1: 2 frames out; second 5: debug.
        m.record_at(at(100), Direction::In, Purpose::Catalog, 100);
        m.record_at(at(1_100), Direction::Out, Purpose::Catalog, 10);
        m.record_at(at(1_900), Direction::Out, Purpose::Catalog, 20);
        m.record_at(at(5_000), Direction::Out, Purpose::Debug, 7);
        m.request(Purpose::Catalog, Duration::from_micros(300), false);
        m.request(Purpose::Catalog, Duration::from_micros(100), true);

        let s = m.snapshot_at(at(2_500));
        assert_eq!(s.age_ms, 2_500);
        assert_eq!(s.latency, LatencyKind::RoundTrip);
        // Debug is its own purpose (totals do not depend on the instant).
        assert_eq!(
            s.purposes.iter().map(|p| p.purpose).collect::<Vec<_>>(),
            [Purpose::Catalog, Purpose::Debug]
        );
        let c = &s.purposes[0];
        assert_eq!(
            c.r#in,
            Flow {
                bytes: 100,
                messages: 1
            }
        );
        assert_eq!(
            c.out,
            Flow {
                bytes: 30,
                messages: 2
            }
        );
        // Last 1 s = second 1; last 10 s = seconds 0 and 1 (2 complete).
        assert_eq!(
            c.recent[0],
            Window {
                window: 1,
                secs: 1,
                r#in: Flow::default(),
                out: Flow {
                    bytes: 30,
                    messages: 2
                }
            }
        );
        assert_eq!(c.recent[1].secs, 2);
        assert_eq!(c.recent[1].r#in.bytes, 100);
        let r = c.requests.as_ref().unwrap();
        assert_eq!(
            (r.count, r.errors, r.avg_us, r.max_us, r.last_us, r.p50_us, r.p95_us),
            (2, 1, 200, 300, 100, 100, 300)
        );

        // 70 s later the minute is empty; totals stay.
        let s = m.snapshot_at(at(72_000));
        let c = s
            .purposes
            .iter()
            .find(|p| p.purpose == Purpose::Catalog)
            .unwrap();
        assert!(c.recent.iter().all(|w| w.r#in.is_zero() && w.out.is_zero()));
        assert_eq!(c.out.bytes, 30);
        assert!(s.purposes.iter().any(|p| p.purpose == Purpose::Debug));

        m.reset();
        assert!(m.snapshot().purposes.is_empty());
    }

    #[test]
    fn a_stale_bucket_is_not_counted_after_wrapping() {
        let m = Meter::new(LatencyKind::None);
        let t0 = m.inner.lock().unwrap().since;
        m.record_at(
            t0 + Duration::from_millis(500),
            Direction::In,
            Purpose::Other,
            5,
        );
        // Second 61 shares second 0's slot.
        let s = m.snapshot_at(t0 + Duration::from_secs(62));
        assert_eq!(s.purposes[0].recent[2].r#in.bytes, 0);
        m.record_at(
            t0 + Duration::from_millis(61_500),
            Direction::In,
            Purpose::Other,
            6,
        );
        let s = m.snapshot_at(t0 + Duration::from_secs(62));
        assert_eq!(s.purposes[0].recent[0].r#in.bytes, 6);
        assert_eq!(s.purposes[0].r#in.bytes, 11);
    }
}
