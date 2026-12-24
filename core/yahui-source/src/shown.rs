//! When each workspace of the machine was last shown on any device
//! (`workspace.shown`, catalog `Workspace.shown_at`; protocol/catalog.md).
//!
//! A client sends `workspace.shown` when a workspace becomes the one shown
//! in a window or on the pane screen. The time belongs to the machine the
//! workspace is on: the source keeps it here, not in the runtime, so both
//! backends behave alike. Only a time is kept: not which device, not how
//! often. A time less than [`STEP`] after the one kept changes nothing, so
//! the file and the catalog change at most once a minute per workspace.
//!
//! The store lives in the state store (`<state-dir>/shown.json`, see
//! [`crate::records`]) so a restart of the source keeps the times:
//!
//! ```jsonc
//! {"workspaces":[{"runtime_id":"rt-1","workspace_id":"ws-2","at_ms":1764579900000}]}
//! ```
//!
//! Pruning ([`Shown::prune`], when the engine publishes) drops a time:
//! - of a runtime the backend no longer lists (once it has listed them);
//! - of a runtime that is online with a valid snapshot, whose workspace
//!   that snapshot does not have;
//! - nothing of a stale runtime is dropped.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use yahui_protocol::{RuntimeId, WorkspaceId};

/// The store's file name in the state directory.
pub const FILE_NAME: &str = "shown.json";

/// The method the source answers for every runtime, so every runtime lists it.
pub const SHOWN_CAPABILITY: &str = yahui_protocol::methods::WORKSPACE_SHOWN;

/// How far a new time must be past the kept one to replace it.
pub const STEP: Duration = Duration::from_secs(60);

/// The last time a workspace was shown, in milliseconds since the epoch
/// (the source's clock).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub runtime_id: RuntimeId,
    pub workspace_id: WorkspaceId,
    pub at_ms: u64,
}

impl Record {
    /// `workspace` of `runtime` shown now.
    pub fn now(runtime_id: RuntimeId, workspace_id: WorkspaceId) -> Record {
        let at_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        Record { runtime_id, workspace_id, at_ms }
    }

    /// The time as the catalog publishes it (RFC 3339, milliseconds).
    pub fn rfc3339(&self) -> String {
        crate::time::format_rfc3339(UNIX_EPOCH + Duration::from_millis(self.at_ms))
    }
}

/// Every kept time of the machine (the file's content).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    #[serde(default)]
    pub workspaces: Vec<Record>,
}

/// What pruning knows of one runtime the backend lists: its workspace IDs
/// when it is online and its latest snapshot is valid; `None` while it is
/// stale.
pub type Listed<'a> = Option<HashSet<&'a str>>;

impl Shown {
    /// The kept time of the workspace.
    pub fn at(&self, runtime_id: &str, workspace_id: &str) -> Option<&Record> {
        self.workspaces
            .iter()
            .find(|r| r.runtime_id.as_str() == runtime_id && r.workspace_id.as_str() == workspace_id)
    }

    /// Records `r`; whether anything changed. A time less than [`STEP`]
    /// after the kept one (or before it) changes nothing.
    pub fn apply(&mut self, r: &Record) -> bool {
        if let Some(kept) = self.at(r.runtime_id.as_str(), r.workspace_id.as_str()) {
            if r.at_ms < kept.at_ms.saturating_add(STEP.as_millis() as u64) {
                return false;
            }
        }
        self.workspaces
            .retain(|k| !(k.runtime_id == r.runtime_id && k.workspace_id == r.workspace_id));
        self.workspaces.push(r.clone());
        true
    }

    /// Drops the times of workspaces that are gone (see the module docs);
    /// whether anything was dropped. `runtimes`: every runtime the backend
    /// listed last; `None` before it has listed them once.
    pub fn prune(&mut self, runtimes: Option<&HashMap<&str, Listed<'_>>>) -> bool {
        let Some(rts) = runtimes else {
            return false;
        };
        let before = self.workspaces.len();
        self.workspaces.retain(|r| match rts.get(r.runtime_id.as_str()) {
            None => false,
            Some(live) => live.as_ref().is_none_or(|ws| ws.contains(r.workspace_id.as_str())),
        });
        before != self.workspaces.len()
    }
}

impl crate::records::Records for Shown {
    type Change = Record;
    const WHAT: &'static str = "shown times";
    fn apply(&mut self, change: &Record) -> bool {
        Shown::apply(self, change)
    }
    fn is_empty(&self) -> bool {
        self.workspaces.is_empty()
    }
    fn len(&self) -> usize {
        self.workspaces.len()
    }
}

/// The store ([`crate::records`]). `path: None` keeps it in memory only
/// (tests).
pub type ShownStore = crate::records::RecordStore<Shown>;

/// `capabilities` with `workspace.shown` added (every runtime lists it).
pub fn with_shown_capability(mut capabilities: Vec<String>) -> Vec<String> {
    if !capabilities.iter().any(|c| c == SHOWN_CAPABILITY) {
        capabilities.push(SHOWN_CAPABILITY.to_owned());
    }
    capabilities
}

#[cfg(test)]
mod tests;
