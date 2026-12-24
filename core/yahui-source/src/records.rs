//! A small set of records the source keeps in its state store (one JSON
//! file, 0600, written atomically), never in the cache: the mutes
//! ([`crate::mutes`]), the seen marks ([`crate::seen`]), the shown times
//! ([`crate::shown`]) and the workspace hues ([`crate::hues`]).
//!
//! A command's change ([`RecordStore::set`]) is written to the file before
//! it takes effect. The engine reads the records when it publishes and
//! prunes them there, in memory and under its lock
//! ([`RecordStore::prune_with`]); the file is then written by the store's
//! own task ([`RecordStore::run`]), off that lock.

use crate::store::{write_atomic, StoreError};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tracing::{info, warn};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

/// How long the writer waits before it tries a failed write again.
const RETRY: Duration = Duration::from_secs(5);

/// The content of one store file.
pub trait Records: Clone + Default + PartialEq + Serialize + DeserializeOwned + Send + 'static {
    /// One command's change.
    type Change;
    /// What the records are, for the log ("mutes", "seen marks").
    const WHAT: &'static str;
    /// Applies `change`; whether anything changed.
    fn apply(&mut self, change: &Self::Change) -> bool;
    fn is_empty(&self) -> bool;
    /// How many records there are (for the log).
    fn len(&self) -> usize;
}

struct State<T> {
    records: T,
    /// Grows with every change in memory.
    version: u64,
    /// The version the file holds.
    written: u64,
}

/// The store. `path: None` keeps it in memory only (tests).
pub struct RecordStore<T> {
    path: Option<PathBuf>,
    /// Serializes file writes; held across a write, never taken under the
    /// engine's lock.
    file: Mutex<()>,
    state: Mutex<State<T>>,
    /// Memory is ahead of the file ([`RecordStore::run`] writes it).
    dirty: Notify,
}

impl<T: Records> std::fmt::Debug for RecordStore<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordStore").field("what", &T::WHAT).field("path", &self.path).finish()
    }
}

/// Reads the store file. A missing file is an empty store. A file that
/// cannot be read or parsed is set aside as `<name>.bad` (so the next write
/// does not destroy it) and the store starts empty.
fn load<T: Records>(path: &Path) -> T {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return T::default(),
        Err(e) => {
            warn!(what = T::WHAT, path = %path.display(), error = %e, "store unreadable; starting empty");
            set_aside(path);
            return T::default();
        }
    };
    match serde_json::from_slice::<T>(&bytes) {
        Ok(m) => m,
        Err(e) => {
            warn!(what = T::WHAT, path = %path.display(), error = %e, "store is not valid; starting empty");
            set_aside(path);
            T::default()
        }
    }
}

fn set_aside(path: &Path) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    if let Err(e) = std::fs::rename(path, &bad) {
        warn!(path = %path.display(), error = %e, "could not set the store aside");
    }
}

fn serialize<T: Records>(m: &T) -> Vec<u8> {
    serde_json::to_vec(m).expect("records serialize")
}

impl<T: Records> RecordStore<T> {
    /// Opens the store at `path` (`None`: memory only).
    pub fn open(path: Option<PathBuf>) -> RecordStore<T> {
        let records: T = path.as_deref().map(load).unwrap_or_default();
        if let Some(p) = &path {
            info!(what = T::WHAT, path = %p.display(), records = records.len(), "store opened");
        }
        RecordStore {
            path,
            file: Mutex::new(()),
            state: Mutex::new(State {
                records,
                version: 0,
                written: 0,
            }),
            dirty: Notify::new(),
        }
    }

    /// The records now.
    pub fn records(&self) -> T {
        self.state.lock().unwrap().records.clone()
    }

    /// Applies a command's change; whether anything changed (nothing is
    /// written then). The file is written before memory changes: a failed
    /// write changes nothing. Blocking (file I/O): call it off the async
    /// workers, never under the engine's lock.
    pub fn set(&self, change: &T::Change) -> Result<bool, ApiError> {
        let _file = self.file.lock().unwrap();
        let next = {
            let st = self.state.lock().unwrap();
            let mut next = st.records.clone();
            if !next.apply(change) {
                return Ok(false);
            }
            next
        };
        if let Some(p) = &self.path {
            if let Err(e) = write_atomic(p, &serialize(&next)) {
                warn!(what = T::WHAT, error = %e, "store write failed");
                return Err(ApiError::new(
                    ApiErrorCode::Unknown("io_error".into()),
                    format!("the {} store could not be written", T::WHAT),
                    Retry::Safe,
                ));
            }
        }
        let mut st = self.state.lock().unwrap();
        // Pruning may have run since `next` was taken: apply the change to
        // what memory holds now.
        st.records.apply(change);
        st.version += 1;
        if st.records == next {
            st.written = st.version;
        } else {
            self.dirty.notify_one();
        }
        Ok(true)
    }

    /// Prunes the records in memory with `prune` (the engine calls this
    /// under its lock when it publishes; no file I/O) and answers them.
    /// `prune` says whether it dropped anything; it is not called while the
    /// store is empty.
    pub fn prune_with(&self, prune: impl FnOnce(&mut T) -> bool) -> T {
        let mut st = self.state.lock().unwrap();
        if !st.records.is_empty() && prune(&mut st.records) {
            st.version += 1;
            self.dirty.notify_one();
        }
        st.records.clone()
    }

    /// Changes the records in memory with `update` (what publishing adds or
    /// drops, under the engine's lock; no file I/O) and answers them; the
    /// store's task writes them. `update` says whether it changed anything;
    /// unlike [`RecordStore::prune_with`] it is called on an empty store too.
    pub fn update_with(&self, update: impl FnOnce(&mut T) -> bool) -> T {
        let mut st = self.state.lock().unwrap();
        if update(&mut st.records) {
            st.version += 1;
            self.dirty.notify_one();
        }
        st.records.clone()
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
            (serialize(&st.records), st.version)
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
                    warn!(what = T::WHAT, error = %e, "store write failed; trying again");
                    tokio::time::sleep(RETRY).await;
                    self.dirty.notify_one();
                }
                Err(e) => warn!(what = T::WHAT, error = %e, "store writer failed"),
            }
        }
    }
}
