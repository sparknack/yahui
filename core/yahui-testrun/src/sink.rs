//! Writing what the agent writes, under the test home.
//!
//! Appends go straight to the files, as an agent appends. A reset (seeking
//! back, restarting, leaving a branch) rebuilds the files of the recording
//! in a batch and puts each one in place by a rename: a new file (new
//! inode), which the reader takes as "replaced" and reads again under a new
//! generation, the way `agent.reset` starts over. opencode's database is
//! rebuilt the same way: built whole beside it, then renamed into place.

use crate::model::{DbSpec, Recording};
use rusqlite::{params, Connection};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The marker a test home carries; nothing is written into a folder
/// without it.
pub const MARKER: &str = ".yahui-testrun";

pub struct FsSink {
    home: PathBuf,
    /// Contents being rebuilt (path → bytes) while a reset replays.
    batch: Option<BTreeMap<PathBuf, Vec<u8>>>,
    /// opencode rows being rebuilt.
    batch_sql: Option<Vec<Value>>,
    db: Option<(PathBuf, DbSpec, Option<Connection>)>,
}

impl FsSink {
    /// A sink writing under `home`, which must carry [`MARKER`].
    pub fn new(home: &Path) -> Result<FsSink, String> {
        if !home.join(MARKER).is_file() {
            return Err(format!("{} is not a Test Run home (no {MARKER})", home.display()));
        }
        Ok(FsSink { home: home.to_path_buf(), batch: None, batch_sql: None, db: None })
    }

    /// Makes `dir` a test home (creates it and the marker).
    pub fn prepare(dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join(MARKER), b"Test Run home: agent files written by the player\n")
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// An absolute path under the home (a relative path that leaves it is
    /// refused).
    pub fn path(&self, rel: &str) -> Result<PathBuf, String> {
        let p = Path::new(rel);
        if p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return Err(format!("{rel}: not a path inside the test home"));
        }
        Ok(self.home.join(p))
    }

    /// Starts a rebuild: the files of `rec` are written anew by the appends
    /// that follow, then put in place by [`FsSink::commit`].
    pub fn begin(&mut self, rec: &Recording) {
        self.batch = Some(BTreeMap::new());
        self.batch_sql = rec.db.as_ref().map(|_| Vec::new());
        if let Some(spec) = &rec.db {
            if let Ok(p) = self.path(&spec.path) {
                if self.db.as_ref().is_none_or(|(q, _, _)| q != &p) {
                    self.db = Some((p, spec.clone(), None));
                }
            }
        }
    }

    /// Puts the rebuilt files in place; a declared file that the replay did
    /// not write is removed.
    pub fn commit(&mut self, rec: &Recording) -> Result<(), String> {
        let batch = self.batch.take().unwrap_or_default();
        for spec in rec.files.values() {
            let p = self.path(&spec.path)?;
            match batch.get(&p) {
                Some(bytes) => {
                    if let Some(d) = p.parent() {
                        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
                    }
                    let tmp = p.with_extension("testrun-tmp");
                    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
                    std::fs::rename(&tmp, &p).map_err(|e| format!("{}: {e}", p.display()))?;
                }
                None => {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        if let Some(ops) = self.batch_sql.take() {
            self.rebuild_db(&ops)?;
        }
        Ok(())
    }

    /// Appends one line to a file (or to its rebuild).
    pub fn append(&mut self, rel: &str, line: &str) -> Result<(), String> {
        let p = self.path(rel)?;
        let mut bytes = line.as_bytes().to_vec();
        bytes.push(b'\n');
        if let Some(b) = &mut self.batch {
            b.entry(p).or_default().extend_from_slice(&bytes);
            return Ok(());
        }
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        f.write_all(&bytes).map_err(|e| format!("{}: {e}", p.display()))
    }

    /// opencode rows, written as opencode writes them:
    ///
    /// - `{"session": {column: value, …}}`: the session row (insert or
    ///   replace; `id` defaults to the database's session);
    /// - `{"message": {"id", "type", "seq", "data", "time_created"?,
    ///   "time_updated"?}}`: a message row (insert or replace);
    /// - `{"part": {"message_id", "ordinal", "type", "call_id"?, "data",
    ///   …}}`: a part row (insert or replace: a running part is updated in
    ///   place);
    /// - `{"update_session": {column: value}}`: set columns of the session
    ///   row (`revert` while `/undo` is staged);
    /// - `{"delete_message": id}`: removes a message row and its parts;
    /// - `{"inbox": {"id", "type", "payload", "delivery", "enqueued_seq",
    ///   "time_created"?}}`: a message opencode holds while a step runs (a
    ///   `session_inbox` row);
    /// - `{"delete_inbox": id}`: the held message leaves the inbox.
    ///
    /// `now` fills missing times (epoch ms).
    pub fn sql(&mut self, ops: &[Value], now: i64) -> Result<(), String> {
        let ops: Vec<Value> = ops.iter().map(|o| with_times(o, now)).collect();
        if let Some(b) = &mut self.batch_sql {
            b.extend(ops);
            return Ok(());
        }
        let session = self.db.as_ref().map(|(_, s, _)| s.session.clone()).unwrap_or_default();
        let conn = self.conn()?;
        apply_sql(conn, &session, &ops)
    }

    fn conn(&mut self) -> Result<&Connection, String> {
        let Some((p, spec, c)) = &mut self.db else { return Err("no database".into()) };
        if c.is_none() {
            let fresh = !p.exists();
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            let conn = Connection::open(&*p).map_err(|e| e.to_string())?;
            conn.execute_batch("PRAGMA journal_mode=WAL;").map_err(|e| e.to_string())?;
            if fresh {
                conn.execute_batch(&spec.schema).map_err(|e| e.to_string())?;
            }
            *c = Some(conn);
        }
        Ok(c.as_ref().unwrap())
    }

    /// The database written anew: built whole in a file beside it and
    /// renamed into place, so the reader always finds another file (another
    /// inode) and reads it again, and never a database half rebuilt. The
    /// next write opens it again.
    fn rebuild_db(&mut self, ops: &[Value]) -> Result<(), String> {
        let Some((p, spec, c)) = &mut self.db else { return Ok(()) };
        // Closed: the old file holds all its rows, its WAL gone.
        *c = None;
        let tmp = PathBuf::from(format!("{}.testrun-tmp", p.display()));
        let side = |base: &Path| ["-wal", "-shm"].map(|s| PathBuf::from(format!("{}{s}", base.display())));
        let _ = std::fs::remove_file(&tmp);
        for f in side(&tmp) {
            let _ = std::fs::remove_file(f);
        }
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let conn = Connection::open(&tmp).map_err(|e| e.to_string())?;
        conn.execute_batch("PRAGMA journal_mode=WAL;").map_err(|e| e.to_string())?;
        conn.execute_batch(&spec.schema).map_err(|e| e.to_string())?;
        apply_sql(&conn, &spec.session, ops)?;
        // Closed: everything in the new file, no side files left.
        conn.close().map_err(|(_, e)| e.to_string())?;
        // No side file of the old database may meet the new one.
        for f in side(p) {
            let _ = std::fs::remove_file(f);
        }
        std::fs::rename(&tmp, &*p).map_err(|e| format!("{}: {e}", p.display()))
    }

    /// Removes everything the recording writes (leaving the Test Run).
    pub fn clear(&mut self, rec: &Recording) {
        for spec in rec.files.values() {
            if let Ok(p) = self.path(&spec.path) {
                let _ = std::fs::remove_file(p);
            }
        }
        if let Some((p, _, c)) = &mut self.db {
            *c = None;
            for base in [p.display().to_string(), format!("{}.testrun-tmp", p.display())] {
                for suffix in ["", "-wal", "-shm"] {
                    let _ = std::fs::remove_file(format!("{base}{suffix}"));
                }
            }
        }
        self.db = None;
    }
}

fn with_times(op: &Value, now: i64) -> Value {
    let mut op = op.clone();
    for key in ["session", "message", "part", "inbox"] {
        if let Some(o) = op.get_mut(key).and_then(Value::as_object_mut) {
            let times: &[&str] = if key == "inbox" { &["time_created"] } else { &["time_created", "time_updated"] };
            for t in times {
                o.entry(*t).or_insert(Value::from(now));
            }
        }
    }
    op
}

fn text_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

fn apply_sql(c: &Connection, session: &str, ops: &[Value]) -> Result<(), String> {
    let e = |x: rusqlite::Error| x.to_string();
    c.execute_batch("BEGIN").map_err(e)?;
    let r = (|| -> Result<(), String> {
        for op in ops {
            if let Some(s) = op.get("session").and_then(Value::as_object) {
                let mut s: Map<String, Value> = s.clone();
                s.entry("id").or_insert(session.into());
                let cols: Vec<&String> = s.keys().collect();
                let sql = format!(
                    "insert or replace into session_v2 ({}) values ({})",
                    cols.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(", "),
                    (1..=cols.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ")
                );
                let vals: Vec<rusqlite::types::Value> = s.values().map(sql_value).collect();
                c.execute(&sql, rusqlite::params_from_iter(vals)).map_err(e)?;
            } else if let Some(m) = op.get("message") {
                c.execute(
                    "insert or replace into session_message (id, session_id, type, seq, time_created, time_updated, data) values (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        text_of(m.get("id")),
                        session,
                        text_of(m.get("type")),
                        m.get("seq").and_then(Value::as_i64),
                        m.get("time_created").and_then(Value::as_i64),
                        m.get("time_updated").and_then(Value::as_i64),
                        text_of(m.get("data")).unwrap_or_else(|| "{}".into())
                    ],
                )
                .map_err(e)?;
            } else if let Some(p) = op.get("part") {
                c.execute(
                    "insert or replace into session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data) values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        text_of(p.get("message_id")),
                        session,
                        p.get("ordinal").and_then(Value::as_i64),
                        text_of(p.get("type")),
                        text_of(p.get("call_id")),
                        p.get("time_created").and_then(Value::as_i64),
                        p.get("time_updated").and_then(Value::as_i64),
                        text_of(p.get("data")).unwrap_or_else(|| "{}".into())
                    ],
                )
                .map_err(e)?;
            } else if let Some(u) = op.get("update_session").and_then(Value::as_object) {
                for (col, v) in u {
                    if !col.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                        return Err(format!("bad column {col}"));
                    }
                    c.execute(&format!("update session_v2 set {col} = ?1 where id = ?2"), params![sql_value(v), session]).map_err(e)?;
                }
            } else if let Some(id) = op.get("delete_message").and_then(Value::as_str) {
                c.execute("delete from session_part where message_id = ?1", params![id]).map_err(e)?;
                c.execute("delete from session_message where id = ?1", params![id]).map_err(e)?;
            } else if let Some(m) = op.get("inbox") {
                c.execute(
                    "insert or replace into session_inbox (id, session_id, type, payload, delivery, enqueued_seq, time_created) values (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        text_of(m.get("id")),
                        session,
                        text_of(m.get("type")),
                        text_of(m.get("payload")).unwrap_or_else(|| "{}".into()),
                        text_of(m.get("delivery")),
                        m.get("enqueued_seq").and_then(Value::as_i64),
                        m.get("time_created").and_then(Value::as_i64)
                    ],
                )
                .map_err(e)?;
            } else if let Some(id) = op.get("delete_inbox").and_then(Value::as_str) {
                c.execute("delete from session_inbox where id = ?1", params![id]).map_err(e)?;
            } else {
                return Err(format!("unknown sql op {op}"));
            }
        }
        Ok(())
    })();
    match r {
        Ok(()) => c.execute_batch("COMMIT").map_err(e),
        Err(x) => {
            let _ = c.execute_batch("ROLLBACK");
            Err(x)
        }
    }
}

fn sql_value(v: &Value) -> rusqlite::types::Value {
    use rusqlite::types::Value as S;
    match v {
        Value::Null => S::Null,
        Value::Bool(b) => S::Integer(i64::from(*b)),
        Value::Number(n) => n.as_i64().map(S::Integer).unwrap_or_else(|| S::Real(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => S::Text(s.clone()),
        other => S::Text(other.to_string()),
    }
}
