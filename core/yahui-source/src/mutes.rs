//! The machine's mutes (`tab.mute`, `terminal.mute`; docs/02-gateway/02.05
//! "Tab 与 Terminal 的静音").
//!
//! The store lives in the state store (`<state-dir>/mutes.json`, 0600,
//! written atomically), never in the cache: clearing the cache keeps it,
//! losing the state store loses it. The file holds public IDs:
//!
//! ```jsonc
//! {"tabs":[{"runtime_id":"rt-1","tab_id":"tab-2"}],
//!  "terminals":[{"runtime_id":"rt-1","terminal_id":"term-3","epoch":"run-4"}]}
//! ```
//!
//! A pane's mute is its terminal's, recorded with the runtime's epoch at the
//! time it was set. The engine reads the records when it publishes
//! (`Tab.muted`, `Terminal.muted`) and prunes them there, in memory and
//! under its lock ([`MuteStore::prune`]); the file is then written by the
//! store's own task ([`MuteStore::run`]), off that lock. A command's change
//! ([`MuteStore::set`]) is written to the file before it takes effect.
//!
//! Pruning ([`Mutes::prune`]) only ever turns alerts back on:
//! - a record of a runtime the backend no longer lists is dropped (once the
//!   backend has listed its runtimes in this process);
//! - of a runtime that is online with a valid snapshot, a tab record whose
//!   tab that snapshot does not have is dropped, and a terminal record whose
//!   terminal it does not have, or whose epoch is not the runtime's, is
//!   dropped;
//! - nothing of a stale runtime is dropped.

use crate::store::{write_atomic, StoreError};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tracing::{info, warn};
use yahui_protocol::command::ManagementCommand;
use yahui_protocol::{ApiError, ApiErrorCode, Retry, RuntimeId, TabId, TerminalId};

/// The store's file name in the state directory.
pub const FILE_NAME: &str = "mutes.json";

/// The commands the source runs itself on every runtime (no backend is
/// involved), so every runtime lists them.
pub const MUTE_CAPABILITIES: [&str; 2] = ["tab.mute", "terminal.mute"];

/// How long the writer waits before it tries a failed write again.
const RETRY: Duration = Duration::from_secs(5);

/// A muted tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabRecord {
    pub runtime_id: RuntimeId,
    pub tab_id: TabId,
}

/// A muted terminal, at the runtime epoch it was muted in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalRecord {
    pub runtime_id: RuntimeId,
    pub terminal_id: TerminalId,
    pub epoch: String,
}

/// Every mute of the machine (the file's content).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mutes {
    #[serde(default)]
    pub tabs: Vec<TabRecord>,
    #[serde(default)]
    pub terminals: Vec<TerminalRecord>,
}

/// One command's change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Tab {
        runtime_id: RuntimeId,
        tab_id: TabId,
        muted: bool,
    },
    Terminal {
        runtime_id: RuntimeId,
        terminal_id: TerminalId,
        epoch: String,
        muted: bool,
    },
}

impl Change {
    /// The change a mute command (public IDs) asks of the runtime
    /// `runtime_id` at `epoch`; `None` for any other command.
    pub fn of(cmd: &ManagementCommand, runtime_id: &RuntimeId, epoch: &str) -> Option<Change> {
        match cmd {
            ManagementCommand::TabMute(c) => Some(Change::Tab {
                runtime_id: runtime_id.clone(),
                tab_id: c.tab_id.clone(),
                muted: c.muted,
            }),
            ManagementCommand::TerminalMute(c) => Some(Change::Terminal {
                runtime_id: runtime_id.clone(),
                terminal_id: c.terminal_id.clone(),
                epoch: epoch.to_owned(),
                muted: c.muted,
            }),
            _ => None,
        }
    }
}

/// What pruning knows of one runtime the backend lists.
#[derive(Debug, Clone)]
pub struct Listed<'a> {
    /// The runtime's current epoch.
    pub epoch: &'a str,
    /// Its tab and terminal IDs when it is online and its latest snapshot
    /// is valid; `None` while it is stale.
    pub live: Option<(HashSet<&'a str>, HashSet<&'a str>)>,
}

impl Mutes {
    /// The tab is muted.
    pub fn tab(&self, runtime_id: &str, tab_id: &str) -> bool {
        self.tabs
            .iter()
            .any(|r| r.runtime_id.as_str() == runtime_id && r.tab_id.as_str() == tab_id)
    }

    /// The terminal is muted at the runtime's current `epoch`.
    pub fn terminal(&self, runtime_id: &str, terminal_id: &str, epoch: &str) -> bool {
        self.terminals.iter().any(|r| {
            r.runtime_id.as_str() == runtime_id
                && r.terminal_id.as_str() == terminal_id
                && r.epoch == epoch
        })
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty() && self.terminals.is_empty()
    }

    /// Applies `change`; whether anything changed. Muting a terminal again
    /// at another epoch replaces its record.
    pub fn apply(&mut self, change: &Change) -> bool {
        match change {
            Change::Tab {
                runtime_id,
                tab_id,
                muted,
            } => {
                let here = self.tab(runtime_id.as_str(), tab_id.as_str());
                match (*muted, here) {
                    (true, false) => self.tabs.push(TabRecord {
                        runtime_id: runtime_id.clone(),
                        tab_id: tab_id.clone(),
                    }),
                    (false, true) => self
                        .tabs
                        .retain(|r| !(&r.runtime_id == runtime_id && &r.tab_id == tab_id)),
                    _ => return false,
                }
                true
            }
            Change::Terminal {
                runtime_id,
                terminal_id,
                epoch,
                muted,
            } => {
                if *muted && self.terminal(runtime_id.as_str(), terminal_id.as_str(), epoch) {
                    return false;
                }
                let before = self.terminals.len();
                self.terminals
                    .retain(|r| !(&r.runtime_id == runtime_id && &r.terminal_id == terminal_id));
                if *muted {
                    self.terminals.push(TerminalRecord {
                        runtime_id: runtime_id.clone(),
                        terminal_id: terminal_id.clone(),
                        epoch: epoch.clone(),
                    });
                    true
                } else {
                    self.terminals.len() != before
                }
            }
        }
    }

    /// Drops the records that can no longer be right (see the module
    /// docs); whether anything was dropped. `runtimes`: every runtime the
    /// backend listed last, by ID; `None` before it has listed them once
    /// (nothing is dropped then).
    pub fn prune(&mut self, runtimes: Option<&HashMap<&str, Listed<'_>>>) -> bool {
        let Some(rts) = runtimes else {
            return false;
        };
        let before = (self.tabs.len(), self.terminals.len());
        self.tabs.retain(|r| match rts.get(r.runtime_id.as_str()) {
            None => false,
            Some(l) => l
                .live
                .as_ref()
                .is_none_or(|(tabs, _)| tabs.contains(r.tab_id.as_str())),
        });
        self.terminals.retain(|r| match rts.get(r.runtime_id.as_str()) {
            None => false,
            Some(l) => l.live.as_ref().is_none_or(|(_, terminals)| {
                r.epoch == l.epoch && terminals.contains(r.terminal_id.as_str())
            }),
        });
        before != (self.tabs.len(), self.terminals.len())
    }
}

struct State {
    mutes: Mutes,
    /// Grows with every change in memory.
    version: u64,
    /// The version the file holds.
    written: u64,
}

/// The store. `path: None` keeps it in memory only (tests).
pub struct MuteStore {
    path: Option<PathBuf>,
    /// Serializes file writes; held across a write, never taken under the
    /// engine's lock.
    file: Mutex<()>,
    state: Mutex<State>,
    /// Memory is ahead of the file ([`MuteStore::run`] writes it).
    dirty: Notify,
}

impl std::fmt::Debug for MuteStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MuteStore").field("path", &self.path).finish()
    }
}

/// Reads the store file. A missing file is an empty store. A file that
/// cannot be read or parsed is set aside as `mutes.json.bad` (so the next
/// write does not destroy it) and the store starts empty.
fn load(path: &Path) -> Mutes {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Mutes::default(),
        Err(e) => {
            warn!(path = %path.display(), error = %e, "mutes store unreadable; starting empty");
            set_aside(path);
            return Mutes::default();
        }
    };
    match serde_json::from_slice::<Mutes>(&bytes) {
        Ok(m) => m,
        Err(e) => {
            warn!(path = %path.display(), error = %e, "mutes store is not valid; starting empty");
            set_aside(path);
            Mutes::default()
        }
    }
}

fn set_aside(path: &Path) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    if let Err(e) = std::fs::rename(path, &bad) {
        warn!(path = %path.display(), error = %e, "could not set the mutes store aside");
    }
}

fn serialize(m: &Mutes) -> Vec<u8> {
    serde_json::to_vec(m).expect("mutes serialize")
}

impl MuteStore {
    /// Opens the store at `path` (`None`: memory only).
    pub fn open(path: Option<PathBuf>) -> MuteStore {
        let mutes = path.as_deref().map(load).unwrap_or_default();
        if let Some(p) = &path {
            info!(path = %p.display(), tabs = mutes.tabs.len(), terminals = mutes.terminals.len(),
                "mutes store opened");
        }
        MuteStore {
            path,
            file: Mutex::new(()),
            state: Mutex::new(State {
                mutes,
                version: 0,
                written: 0,
            }),
            dirty: Notify::new(),
        }
    }

    /// The records now.
    pub fn mutes(&self) -> Mutes {
        self.state.lock().unwrap().mutes.clone()
    }

    /// Applies a command's change; whether anything changed (nothing is
    /// written then). The file is written before memory changes: a failed
    /// write changes nothing. Blocking (file I/O): call it off the async
    /// workers, never under the engine's lock.
    pub fn set(&self, change: &Change) -> Result<bool, ApiError> {
        let _file = self.file.lock().unwrap();
        let next = {
            let st = self.state.lock().unwrap();
            let mut next = st.mutes.clone();
            if !next.apply(change) {
                return Ok(false);
            }
            next
        };
        if let Some(p) = &self.path {
            if let Err(e) = write_atomic(p, &serialize(&next)) {
                warn!(error = %e, "mutes store write failed");
                return Err(ApiError::new(
                    ApiErrorCode::Unknown("io_error".into()),
                    "the mutes store could not be written",
                    Retry::Safe,
                ));
            }
        }
        let mut st = self.state.lock().unwrap();
        // Pruning may have run since `next` was taken: apply the change to
        // what memory holds now.
        st.mutes.apply(change);
        st.version += 1;
        if st.mutes == next {
            st.written = st.version;
        } else {
            self.dirty.notify_one();
        }
        Ok(true)
    }

    /// Prunes the records in memory (the engine calls this under its lock
    /// when it publishes; no file I/O) and answers them. `listing` gives
    /// what [`Mutes::prune`] needs; it is not called while there is nothing
    /// to prune.
    pub fn prune<'a>(
        &self,
        listing: impl FnOnce() -> Option<HashMap<&'a str, Listed<'a>>>,
    ) -> Mutes {
        let mut st = self.state.lock().unwrap();
        if !st.mutes.is_empty() && st.mutes.prune(listing().as_ref()) {
            st.version += 1;
            self.dirty.notify_one();
        }
        st.mutes.clone()
    }

    /// Writes memory to the file when it is ahead. Blocking (file I/O).
    pub fn flush(&self) -> Result<(), StoreError> {
        let Some(p) = &self.path else {
            return Ok(());
        };
        let _file = self.file.lock().unwrap();
        let (bytes, version) = {
            let st = self.state.lock().unwrap();
            if st.version == st.written {
                return Ok(());
            }
            (serialize(&st.mutes), st.version)
        };
        write_atomic(p, &bytes)?;
        let mut st = self.state.lock().unwrap();
        st.written = st.written.max(version);
        Ok(())
    }

    /// Writes what pruning changed, as it happens; a failed write is tried
    /// again a little later. Runs forever.
    pub async fn run(self: Arc<Self>) {
        loop {
            self.dirty.notified().await;
            let me = self.clone();
            match tokio::task::spawn_blocking(move || me.flush()).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    warn!(error = %e, "mutes store write failed; trying again");
                    tokio::time::sleep(RETRY).await;
                    self.dirty.notify_one();
                }
                Err(e) => warn!(error = %e, "mutes store writer failed"),
            }
        }
    }
}

/// `capabilities` with the mute commands added (every runtime lists them).
pub fn with_mute_capabilities(capabilities: &[String]) -> Vec<String> {
    let mut c = capabilities.to_vec();
    for k in MUTE_CAPABILITIES {
        if !c.iter().any(|x| x == k) {
            c.push(k.to_owned());
        }
    }
    c
}

#[cfg(test)]
mod tests;
