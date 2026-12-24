//! Recent: the workspaces shown in the last 24 hours on any device.
//!
//! Each machine keeps when its workspaces were last shown (`Workspace.shown_at`,
//! protocol/catalog.md `workspace.shown`); this device keeps its own visits
//! (the app's preferences). A workspace is recent when the later of the two
//! is less than 24 hours old. Every kept catalog counts, also a stale, held
//! or unreachable machine's (its last known times); a machine whose source
//! keeps no times (an older one) has no `shown_at`, so only this device's
//! visits count there. A visit of a workspace whose catalog is not kept
//! still counts.
//!
//! The send ([`Client::workspace_shown`]): only to a runtime that lists
//! `workspace.shown`, at most once a minute per workspace from this client.
//! The app calls it where it records a visit (the workspace becomes the one
//! a window or the pane screen shows), never for a preload, a peek or a
//! background refresh.

use crate::client::Client;
use crate::conn::CallError;
use serde_json::json;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use yahui_protocol::catalog::CatalogState;
use yahui_protocol::methods::WORKSPACE_SHOWN;
use yahui_protocol::{MachineId, RuntimeId, WorkspaceId};

/// How long a visit keeps a workspace in Recent.
pub const WINDOW_MS: i64 = 24 * 60 * 60 * 1000;
/// The least time between two sends for one workspace.
pub const SEND_EVERY: Duration = Duration::from_secs(60);

/// A workspace and when it was last shown (milliseconds since the epoch):
/// this device's visit as input, the later of the two times as output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub machine_id: MachineId,
    pub workspace_id: WorkspaceId,
    pub at_ms: i64,
}

/// The Recent projection over `catalogs` (every kept catalog) and `own`
/// (this device's visits), at `now_ms`: each workspace with the later of
/// its machine's `shown_at` and this device's visit, when that is less
/// than [`WINDOW_MS`] old; the latest first, then by machine and workspace.
pub fn recent(catalogs: &[(&MachineId, &CatalogState)], own: &[Shown], now_ms: i64) -> Vec<Shown> {
    let mut at: HashMap<(MachineId, WorkspaceId), i64> = HashMap::new();
    let mut note = |m: &MachineId, w: &WorkspaceId, t: i64| {
        let e = at.entry((m.clone(), w.clone())).or_insert(t);
        *e = (*e).max(t);
    };
    for (m, state) in catalogs {
        for w in state.workspaces() {
            if let Some(t) = w.shown_at.as_deref().and_then(crate::usage::unix_ms) {
                note(m, &w.id, t);
            }
        }
    }
    for v in own {
        note(&v.machine_id, &v.workspace_id, v.at_ms);
    }
    let mut out: Vec<Shown> = at
        .into_iter()
        .filter(|(_, t)| now_ms - t < WINDOW_MS)
        .map(|((machine_id, workspace_id), at_ms)| Shown { machine_id, workspace_id, at_ms })
        .collect();
    out.sort_by(|a, b| {
        b.at_ms
            .cmp(&a.at_ms)
            .then_with(|| a.machine_id.as_str().cmp(b.machine_id.as_str()))
            .then_with(|| a.workspace_id.as_str().cmp(b.workspace_id.as_str()))
    });
    out
}

/// The runtime to tell that `workspace` is shown: the one it is on in
/// `state`, when that runtime lists `workspace.shown`.
pub fn shown_runtime(state: &CatalogState, workspace: &WorkspaceId) -> Option<RuntimeId> {
    let w = state.workspace(workspace.as_str())?;
    let r = state.runtime(w.runtime_id.as_str())?;
    r.capabilities.iter().any(|c| c == WORKSPACE_SHOWN).then(|| r.id.clone())
}

/// When this client last sent `workspace.shown` for each workspace.
#[derive(Debug, Default)]
pub(crate) struct ShownSends(HashMap<(MachineId, WorkspaceId), Instant>);

impl ShownSends {
    /// Whether a send for `key` is due at `now` ([`SEND_EVERY`] since the
    /// last one); a due send is recorded.
    pub(crate) fn take(&mut self, key: &(MachineId, WorkspaceId), now: Instant) -> bool {
        if self.0.get(key).is_some_and(|t| now.duration_since(*t) < SEND_EVERY) {
            return false;
        }
        self.0.retain(|_, t| now.duration_since(*t) < SEND_EVERY);
        self.0.insert(key.clone(), now);
        true
    }

    /// A send that failed does not hold the next visit back.
    pub(crate) fn forget(&mut self, key: &(MachineId, WorkspaceId)) {
        self.0.remove(key);
    }
}

impl Client {
    /// [`recent`] over every machine's kept catalog and `own`.
    pub fn recent(&self, own: &[Shown], now_ms: i64) -> Vec<Shown> {
        let kept: Vec<(MachineId, crate::client::SharedCatalog)> = self
            .machines()
            .into_iter()
            .filter_map(|m| self.catalog_shared(&m.id).map(|c| (m.id, c)))
            .collect();
        let catalogs: Vec<(&MachineId, &CatalogState)> = kept.iter().map(|(m, c)| (m, &*c.state)).collect();
        recent(&catalogs, own, now_ms)
    }

    /// This device shows `workspace` of `machine` now: `workspace.shown` to
    /// its runtime when the kept catalog's runtime lists it and none was sent
    /// for it in the last minute. `Ok(true)`: sent and answered; `Ok(false)`:
    /// nothing to send. Never retried.
    pub async fn workspace_shown(&self, machine: &MachineId, workspace: &WorkspaceId) -> Result<bool, CallError> {
        let Some(runtime) = self.catalog_shared(machine).and_then(|c| shown_runtime(&c.state, workspace)) else {
            return Ok(false);
        };
        let key = (machine.clone(), workspace.clone());
        if !self.inner.shown_sends.lock().unwrap().take(&key, Instant::now()) {
            return Ok(false);
        }
        let r = self
            .call(
                machine,
                WORKSPACE_SHOWN,
                json!({"machine_id": machine, "runtime_id": runtime, "workspace_id": workspace}),
            )
            .await;
        if r.is_err() {
            self.inner.shown_sends.lock().unwrap().forget(&key);
        }
        r.map(|_| true)
    }
}

#[cfg(test)]
mod tests;
