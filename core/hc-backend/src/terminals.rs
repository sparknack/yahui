//! The core's local terminals, kept current from `events.subscribe`
//! (herdr-core `schema/README.md`, "Events": how each event applies to a
//! snapshot; herdr-app `src/hc.rs` `EventLines::apply` does the same).
//!
//! Only this machine's terminals are kept: the core also streams those of
//! machines it added, addressed `machine/t7` and/or marked with `machine`;
//! each machine has its own Yahui source (02.05 "只管本机的 core").

use std::collections::BTreeMap;

use hc_client::events::{Event, EventData, Notification};
use hc_client::types::Terminal;

pub use hc_client::types::Terminal as Record;

/// Terminal records by address (`t7`).
pub type Terminals = BTreeMap<String, Terminal>;

/// Whether an address is this machine's (`t7`, not `mac/t7`).
pub fn is_local(address: &str) -> bool {
    !address.contains('/')
}

/// Addresses in the core's own order (`t2` before `t10`).
pub fn order_key(address: &str) -> (u64, &str) {
    let digits: String = address.trim_start_matches('t').chars().take_while(char::is_ascii_digit).collect();
    (digits.parse().unwrap_or(u64::MAX), address)
}

pub fn sorted<'a>(terminals: impl IntoIterator<Item = &'a Terminal>) -> Vec<&'a Terminal> {
    let mut v: Vec<&Terminal> = terminals.into_iter().collect();
    v.sort_by(|a, b| order_key(&a.address).cmp(&order_key(&b.address)));
    v
}

pub fn is_live(t: &Terminal) -> bool {
    t.state == "live"
}

/// The folder it works in now: its foreground program's, else where it started.
pub fn live_cwd(t: &Terminal) -> &str {
    t.foreground.as_ref().map(|f| f.cwd.as_str()).filter(|c| !c.is_empty()).unwrap_or(&t.cwd)
}

/// What changed when a notification was applied.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Applied {
    pub terminals: bool,
    /// The `herdr-app` document of this machine changed: read it again.
    pub document: bool,
    /// A `missed` snapshot replaced everything: read documents again.
    pub resynced: bool,
    /// Terminals whose foreground program or folder changed (created,
    /// restarted, or a `foreground` event): their repository may have changed.
    pub moved: Vec<String>,
}

/// The local terminals and the event sequence they are current at.
#[derive(Debug, Default, Clone)]
pub struct Store {
    pub seq: u64,
    pub terminals: Terminals,
}

impl Store {
    pub fn from_snapshot(seq: u64, records: Vec<Terminal>) -> Self {
        let mut s = Store { seq, terminals: Terminals::new() };
        s.replace(records);
        s
    }

    fn replace(&mut self, records: Vec<Terminal>) {
        self.terminals = records.into_iter().filter(|t| is_local(&t.address)).map(|t| (t.address.clone(), t)).collect();
    }

    /// Applies one notification. Events at or below the current sequence
    /// were already in the snapshot and are dropped.
    pub fn apply(&mut self, note: Notification, doc_name: &str) -> Applied {
        let mut out = Applied::default();
        match note {
            Notification::Missed { seq, terminals } => {
                self.seq = seq;
                self.replace(terminals);
                out.terminals = true;
                out.document = true;
                out.resynced = true;
            }
            Notification::Heartbeat { .. } => {}
            Notification::Event(e) => {
                if e.seq <= self.seq {
                    return out;
                }
                self.seq = e.seq;
                self.apply_event(e, doc_name, &mut out);
            }
        }
        out
    }

    fn apply_event(&mut self, e: Event, doc_name: &str, out: &mut Applied) {
        if e.machine.is_some() {
            return;
        }
        if let EventData::Doc { name, .. } = &e.data {
            out.document |= name == doc_name;
            return;
        }
        let Some(address) = e.terminal.clone().filter(|a| is_local(a)) else { return };
        let whole = match &e.data {
            EventData::Created(t) | EventData::Restarted(t) => Some((**t).clone()),
            EventData::Labels { record: Some(t), .. } => Some((**t).clone()),
            _ => None,
        };
        if let Some(record) = whole {
            if matches!(e.data, EventData::Restarted(_) | EventData::Created(_)) {
                out.moved.push(address.clone());
            }
            self.terminals.insert(address, record);
            out.terminals = true;
            return;
        }
        if matches!(e.data, EventData::Removed {}) {
            out.terminals |= self.terminals.remove(&address).is_some();
            return;
        }
        let Some(t) = self.terminals.get_mut(&address) else { return };
        out.terminals = true;
        match e.data {
            EventData::Lost(end) => {
                t.reason = Some(end.reason);
                t.exit_code = end.exit_code;
                t.signal = end.signal;
                t.finished_ms = end.finished_ms;
                t.state = "live".into();
                t.pid = None;
                t.foreground = None;
            }
            EventData::Finished(end) => {
                t.reason = Some(end.reason);
                t.exit_code = end.exit_code;
                t.signal = end.signal;
                t.finished_ms = end.finished_ms;
                t.state = "finished".into();
                t.foreground = None;
            }
            EventData::Keep { keep } => t.keep = keep,
            EventData::Status { status, records, reported } => {
                t.status = status;
                t.records = records;
                t.reported = reported;
            }
            EventData::Turn { turn, .. } => t.turn = turn,
            EventData::Title { title } => t.title = title,
            EventData::Labels { labels, .. } => t.labels = labels,
            EventData::Size { cols, rows } => {
                t.cols = cols;
                t.rows = rows;
            }
            EventData::Foreground(fg) => {
                // A new foreground program, or the shell back: the folder
                // or its branch may have changed.
                t.foreground = fg;
                out.moved.push(address.clone());
            }
            _ => out.terminals = false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub fn record(address: &str, labels: serde_json::Value) -> Terminal {
        serde_json::from_value(json!({
            "address": address, "argv": ["sh"], "cols": 80, "rows": 24, "created_ms": 1,
            "cwd": "/w", "labels": labels, "pid": 10, "screen": "exact", "state": "live"
        }))
        .unwrap()
    }

    fn note(v: serde_json::Value) -> Notification {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn events_apply_like_the_schema_says() {
        let mut s = Store::from_snapshot(5, vec![record("t1", json!({})), record("mac/t2", json!({}))]);
        assert_eq!(s.terminals.len(), 1, "remote terminals are not kept");
        let a = s.apply(note(json!({"jsonrpc":"2.0","method":"event","params":{"seq":5,"type":"title","terminal":"t1","data":{"title":"old"}}})), "herdr-app");
        assert!(!a.terminals, "already in the snapshot");
        s.apply(note(json!({"jsonrpc":"2.0","method":"event","params":{"seq":6,"type":"title","terminal":"t1","data":{"title":"vim"}}})), "herdr-app");
        assert_eq!(s.terminals["t1"].title, "vim");
        s.apply(note(json!({"jsonrpc":"2.0","method":"event","params":{"seq":7,"type":"lost","terminal":"t1","data":{"reason":"signaled","exit_code":null,"signal":9,"finished_ms":null}}})), "herdr-app");
        assert_eq!((s.terminals["t1"].state.as_str(), s.terminals["t1"].pid), ("live", None));
        s.apply(note(json!({"jsonrpc":"2.0","method":"event","params":{"seq":8,"type":"finished","terminal":"t1","data":{"reason":"exited","exit_code":0,"signal":null,"finished_ms":3}}})), "herdr-app");
        assert_eq!(s.terminals["t1"].state, "finished");
        assert_eq!(s.terminals["t1"].reason.as_deref(), Some("exited"));
        let a = s.apply(note(json!({"jsonrpc":"2.0","method":"event","params":{"seq":9,"type":"doc","data":{"name":"herdr-app","version":2}}})), "herdr-app");
        assert!(a.document);
        let a = s.apply(note(json!({"jsonrpc":"2.0","method":"event","params":{"seq":10,"type":"doc","machine":"mac","data":{"name":"herdr-app","version":2}}})), "herdr-app");
        assert!(!a.document, "another machine's document");
        s.apply(note(json!({"jsonrpc":"2.0","method":"event","params":{"seq":11,"type":"removed","terminal":"t1","data":{}}})), "herdr-app");
        assert!(s.terminals.is_empty());
        let a = s.apply(note(json!({"jsonrpc":"2.0","method":"missed","params":{"seq":40,"terminals":[]}})), "herdr-app");
        assert!(a.resynced && a.document);
        assert_eq!(s.seq, 40);
    }

    #[test]
    fn natural_order() {
        let mut v = ["t10", "t2", "t1"];
        v.sort_by_key(|a| order_key(a));
        assert_eq!(v, ["t1", "t2", "t10"]);
    }
}
