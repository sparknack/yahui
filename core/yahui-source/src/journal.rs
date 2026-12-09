//! The command journal (architecture §8.1).
//!
//! # Storage
//!
//! One file per command in `<state-dir>/journal/`, named by the SHA-256 of
//! the command ID (hex), so a client-chosen ID never becomes a path. Each
//! state transition rewrites that one file atomically and durably (temp file,
//! fsync, rename, fsync directory; see [`crate::store::write_atomic`]).
//!
//! Why not an append-only log: every transition is a whole-record replace, so
//! a crash leaves each record either in its previous or its next state, never
//! torn; there is no tail to repair and no compaction to get wrong. Lookups by
//! ID are a file name. The cost is one small file per command; compacting old
//! terminal records into tombstones is a later concern (§8.1 allows it).
//!
//! # What is stored
//!
//! Command ID, the SHA-256 digest of the canonical request (kind, target,
//! preconditions, input), kind, target IDs, state, timestamps, result (IDs
//! only) and error. Not the input itself (it may hold text or argv).
//!
//! # Restart rules
//!
//! On open: `accepted` → `failed` (`dispatch_aborted`); `dispatching` →
//! `outcome_unknown`. Nothing is ever re-dispatched.

use crate::store::write_atomic;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tokio::sync::Mutex;
use tracing::{info, warn};
use yahui_protocol::command::{Command, CommandState, CommandTarget};
use yahui_protocol::{ApiError, ApiErrorCode, CommandId, Retry};

/// One persisted command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JournalRecord {
    pub command_id: CommandId,
    /// Hex SHA-256 of the canonical request.
    pub digest: String,
    pub kind: String,
    pub target: CommandTarget,
    pub state: CommandState,
    pub created_at: String,
    pub dispatch_deadline: String,
    pub updated_at: String,
    pub result: Option<Value>,
    pub error: Option<ApiError>,
    /// The user resolved this `outcome_unknown` record (`command.resolve`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
}

impl JournalRecord {
    pub fn to_command(&self) -> Command {
        Command {
            id: self.command_id.clone(),
            kind: self.kind.clone(),
            state: self.state.clone(),
            created_at: self.created_at.clone(),
            dispatch_deadline: self.dispatch_deadline.clone(),
            updated_at: self.updated_at.clone(),
            target: self.target.clone(),
            result: self.result.clone(),
            error: self.error.clone(),
            resolved_at: self.resolved_at.clone(),
        }
    }

    pub fn is_final(&self) -> bool {
        matches!(
            self.state,
            CommandState::Submitted | CommandState::Failed | CommandState::OutcomeUnknown
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum JournalError {
    #[error("journal storage: {0}")]
    Store(#[from] crate::store::StoreError),
    #[error("journal record {path}: {msg}")]
    Corrupt { path: PathBuf, msg: String },
}

/// Outcome of [`Journal::begin`].
#[derive(Debug, Clone)]
pub enum Begin {
    /// A new record in state `accepted`, persisted.
    New(JournalRecord),
    /// Same ID, same request: the existing record.
    Existing(JournalRecord),
    /// Same ID, different request.
    Conflict(JournalRecord),
}

pub struct Journal {
    dir: PathBuf,
    records: Mutex<HashMap<CommandId, JournalRecord>>,
}

/// Canonical JSON: objects with sorted keys, no whitespace.
pub fn canonical_json(v: &Value) -> String {
    fn write(v: &Value, out: &mut String) {
        match v {
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                out.push('{');
                for (i, k) in keys.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&serde_json::to_string(k).unwrap());
                    out.push(':');
                    write(&m[k], out);
                }
                out.push('}');
            }
            Value::Array(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write(x, out);
                }
                out.push(']');
            }
            other => out.push_str(&serde_json::to_string(other).unwrap()),
        }
    }
    let mut s = String::new();
    write(v, &mut s);
    s
}

/// Hex SHA-256 of a canonical JSON value.
pub fn digest(v: &Value) -> String {
    let h = Sha256::digest(canonical_json(v).as_bytes());
    h.iter().map(|b| format!("{b:02x}")).collect()
}

fn file_name(id: &CommandId) -> String {
    format!("{}.json", digest(&Value::String(id.as_str().to_owned())))
}

impl Journal {
    /// Loads every record and applies the restart rules.
    pub fn open(dir: &Path) -> Result<Journal, JournalError> {
        let mut records = HashMap::new();
        let entries = std::fs::read_dir(dir).map_err(|e| crate::store::StoreError::Io {
            path: dir.to_owned(),
            source: e,
        })?;
        let now = crate::time::now_rfc3339();
        for entry in entries {
            let entry = entry.map_err(|e| crate::store::StoreError::Io {
                path: dir.to_owned(),
                source: e,
            })?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                // A temp file from an interrupted write: the rename never
                // happened, so the record it was replacing is still intact.
                let _ = std::fs::remove_file(&path);
                continue;
            }
            if !name.ends_with(".json") {
                continue;
            }
            let bytes = std::fs::read(&path).map_err(|e| crate::store::StoreError::Io {
                path: path.clone(),
                source: e,
            })?;
            let mut rec: JournalRecord =
                serde_json::from_slice(&bytes).map_err(|e| JournalError::Corrupt {
                    path: path.clone(),
                    msg: e.to_string(),
                })?;
            let changed = match rec.state {
                CommandState::Accepted => {
                    rec.state = CommandState::Failed;
                    rec.error = Some(ApiError::new(
                        ApiErrorCode::DispatchAborted,
                        "the source restarted before the command was dispatched",
                        Retry::Never,
                    ));
                    true
                }
                CommandState::Dispatching => {
                    rec.state = CommandState::OutcomeUnknown;
                    rec.error = Some(ApiError::new(
                        ApiErrorCode::OutcomeUnknown,
                        "the source restarted while the command was being dispatched; \
                         it may or may not have been executed",
                        Retry::Never,
                    ));
                    true
                }
                _ => false,
            };
            if changed {
                rec.updated_at = now.clone();
                info!(command = %rec.command_id, state = %rec.state, "journal recovery");
                write_atomic(&path, &serde_json::to_vec(&rec).unwrap())?;
            }
            if file_name(&rec.command_id) != name {
                warn!(file = %name, "journal record stored under an unexpected name");
            }
            records.insert(rec.command_id.clone(), rec);
        }
        Ok(Journal {
            dir: dir.to_owned(),
            records: Mutex::new(records),
        })
    }

    async fn persist(&self, rec: &JournalRecord) -> Result<(), JournalError> {
        let path = self.dir.join(file_name(&rec.command_id));
        let bytes = serde_json::to_vec(rec).expect("record serializes");
        tokio::task::spawn_blocking(move || write_atomic(&path, &bytes))
            .await
            .expect("persist task")?;
        Ok(())
    }

    /// Looks up `id`; if absent, durably records a new `accepted` command.
    pub async fn begin(
        &self,
        id: &CommandId,
        digest: &str,
        kind: &str,
        target: &CommandTarget,
        dispatch_deadline: String,
    ) -> Result<Begin, JournalError> {
        let mut records = self.records.lock().await;
        if let Some(r) = records.get(id) {
            return Ok(if r.digest == digest {
                Begin::Existing(r.clone())
            } else {
                Begin::Conflict(r.clone())
            });
        }
        let now = crate::time::now_rfc3339();
        let rec = JournalRecord {
            command_id: id.clone(),
            digest: digest.to_owned(),
            kind: kind.to_owned(),
            target: target.clone(),
            state: CommandState::Accepted,
            created_at: now.clone(),
            dispatch_deadline,
            updated_at: now,
            result: None,
            error: None,
            resolved_at: None,
        };
        self.persist(&rec).await?;
        records.insert(id.clone(), rec.clone());
        Ok(Begin::New(rec))
    }

    /// Changes a record and persists it durably before returning.
    pub async fn update(
        &self,
        id: &CommandId,
        f: impl FnOnce(&mut JournalRecord),
    ) -> Result<JournalRecord, JournalError> {
        let mut records = self.records.lock().await;
        let mut rec = records.get(id).cloned().expect("update of a known command");
        f(&mut rec);
        rec.updated_at = crate::time::now_rfc3339();
        self.persist(&rec).await?;
        records.insert(id.clone(), rec.clone());
        Ok(rec)
    }

    pub async fn get(&self, id: &CommandId) -> Option<JournalRecord> {
        self.records.lock().await.get(id).cloned()
    }

    /// Records the user's resolution of an `outcome_unknown` record. Any
    /// other record is returned unchanged (resolving is only for unknowns).
    pub async fn resolve(&self, id: &CommandId) -> Result<Option<JournalRecord>, JournalError> {
        let mut records = self.records.lock().await;
        let Some(mut rec) = records.get(id).cloned() else {
            return Ok(None);
        };
        if rec.state != CommandState::OutcomeUnknown || rec.resolved_at.is_some() {
            return Ok(Some(rec));
        }
        let now = crate::time::now_rfc3339();
        rec.resolved_at = Some(now.clone());
        rec.updated_at = now;
        self.persist(&rec).await?;
        records.insert(id.clone(), rec.clone());
        Ok(Some(rec))
    }

    /// Unresolved `outcome_unknown` records of the given kinds (agent
    /// intents hold their terminal until resolved).
    pub async fn unresolved(&self, kinds: &[&str]) -> Vec<JournalRecord> {
        self.records
            .lock()
            .await
            .values()
            .filter(|r| r.state == CommandState::OutcomeUnknown && r.resolved_at.is_none() && kinds.contains(&r.kind.as_str()))
            .cloned()
            .collect()
    }

    /// IDs of records in a non-final state (for shutdown diagnostics).
    pub async fn unfinished(&self) -> Vec<CommandId> {
        self.records
            .lock()
            .await
            .values()
            .filter(|r| !r.is_final())
            .map(|r| r.command_id.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_digest_ignores_key_order() {
        let a = json!({"b": 1, "a": {"y": [1, {"q": 2, "p": 1}], "x": null}});
        let b: Value =
            serde_json::from_str(r#"{"a":{"x":null,"y":[1,{"p":1,"q":2}]},"b":1}"#).unwrap();
        assert_eq!(
            canonical_json(&a),
            r#"{"a":{"x":null,"y":[1,{"p":1,"q":2}]},"b":1}"#
        );
        assert_eq!(digest(&a), digest(&b));
        assert_ne!(digest(&a), digest(&json!({"b": 2})));
    }

    #[tokio::test]
    async fn dedupe_and_restart_rules() {
        let tmp = tempfile::tempdir().unwrap();
        let j = Journal::open(tmp.path()).unwrap();
        let t = CommandTarget::default();
        let id = |s: &str| CommandId::from(s);
        assert!(matches!(
            j.begin(&id("a"), "d1", "k", &t, "x".into()).await.unwrap(),
            Begin::New(_)
        ));
        assert!(matches!(
            j.begin(&id("a"), "d1", "k", &t, "x".into()).await.unwrap(),
            Begin::Existing(_)
        ));
        assert!(matches!(
            j.begin(&id("a"), "d2", "k", &t, "x".into()).await.unwrap(),
            Begin::Conflict(_)
        ));
        j.begin(&id("b"), "d", "k", &t, "x".into()).await.unwrap();
        j.update(&id("b"), |r| r.state = CommandState::Dispatching)
            .await
            .unwrap();
        j.begin(&id("c"), "d", "k", &t, "x".into()).await.unwrap();
        j.update(&id("c"), |r| r.state = CommandState::Submitted)
            .await
            .unwrap();
        drop(j);

        let j = Journal::open(tmp.path()).unwrap();
        let a = j.get(&id("a")).await.unwrap();
        assert_eq!(a.state, CommandState::Failed);
        assert_eq!(a.error.unwrap().code, ApiErrorCode::DispatchAborted);
        let b = j.get(&id("b")).await.unwrap();
        assert_eq!(b.state, CommandState::OutcomeUnknown);
        assert_eq!(
            j.get(&id("c")).await.unwrap().state,
            CommandState::Submitted
        );
        // The recovered state itself was persisted.
        drop(j);
        let j = Journal::open(tmp.path()).unwrap();
        assert_eq!(
            j.get(&id("b")).await.unwrap().state,
            CommandState::OutcomeUnknown
        );
        assert!(j.unfinished().await.is_empty());
        // No file name is derived from the client's ID text.
        for e in std::fs::read_dir(tmp.path()).unwrap() {
            let n = e.unwrap().file_name().to_string_lossy().into_owned();
            assert_eq!(n.len(), 64 + 5, "{n}");
        }
    }
}
