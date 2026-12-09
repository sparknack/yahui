//! `events.subscribe` notifications.
//!
//! Hand-written: hc.openrpc.json describes requests and results only. The
//! notification shapes come from herdr-core `schema/README.md` ("Events")
//! and are checked against it by `tests/events.rs`. Unknown event types and
//! extra fields are kept, not rejected, since the API only grows.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::types::{Foreground, Status, Terminal};

/// A JSON-RPC notification from the core (a message without `id`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Notification {
    Event(Event),
    Heartbeat { seq: u64 },
    /// A fresh snapshot after falling behind: drop events whose `seq` is not
    /// above it.
    Missed {
        seq: u64,
        #[serde(default)]
        terminals: Vec<Terminal>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub seq: u64,
    /// Absent on `doc` events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    /// Set for changes on an added machine (this core's name for it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(flatten)]
    pub data: EventData,
}

/// `{"type": ..., "data": ...}` of one event.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum EventData {
    Created(Box<Terminal>),
    Restarted(Box<Terminal>),
    Lost(Ended),
    Finished(Ended),
    Keep { keep: bool },
    Removed {},
    Status {
        status: Option<Status>,
        #[serde(default)]
        records: std::collections::HashMap<String, Status>,
        #[serde(default)]
        reported: bool,
    },
    Turn { turn: u64, state: String },
    Title { title: String },
    Labels {
        labels: std::collections::HashMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        record: Option<Box<Terminal>>,
    },
    Size { cols: u16, rows: u16 },
    Foreground(Option<Foreground>),
    Doc { name: String, version: u64 },
    /// An event type this client does not know yet.
    #[serde(untagged)]
    Other(Value),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ended {
    pub reason: String,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub finished_ms: Option<u64>,
}
