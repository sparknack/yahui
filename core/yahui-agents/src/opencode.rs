//! opencode 2.x sessions: the SQLite database opencode keeps for every
//! session (`~/.local/share/opencode/opencode.db`, `$XDG_DATA_HOME/opencode`
//! when set). Schema as observed on opencode 2.4.2 (the shapes match the
//! public API's `Session.Message.*` types):
//!
//! - `session_v2`: one row per session (`id`, `directory`, `parent_id` for
//!   sub-agents, `fork_session_id`, `title`, `model` JSON `{id, providerID,
//!   variant}`, `agent`, `revert` JSON while `/undo` is staged, totals of
//!   tokens and cost, `time_*` in epoch ms);
//! - `session_message`: `id`, `session_id`, `type` (`user`, `assistant`,
//!   `idle`, `synthetic`, `system`, `skill`, `shell`, `compaction`,
//!   `agent-switched`, `model-switched`, `location-switched`), `seq` (the
//!   session's event sequence when the row was written; unique per session),
//!   `data` JSON without id and type;
//! - `session_part`: an assistant row's content (`text`, `reasoning`,
//!   `tool`), keyed by (`message_id`, `ordinal`);
//! - `session_inbox`: the messages sent while a step runs, held until the
//!   step ends (read into record 0, see `inbox_rows`).
//!
//! Permissions and questions are not stored (a pending question is a
//! running `question` tool part): they are read from the screen. `/undo`
//! stages `session_v2.revert` without deleting rows (the rows from its
//! `messageID` on are hidden, as opencode's own view does); the next prompt
//! deletes them.
//!
//! **Reading** ([`DbLog`]): the database is opened read-only for each poll
//! (never kept open, never written: `query_only`, a short busy timeout), all
//! reads of a poll in one read transaction (one consistent snapshot; WAL
//! readers do not block opencode's writer). A poll reads the session row
//! and the rows' sizes and update times, then the data of the rows that are
//! new or changed. Each message row with its parts becomes one record (a
//! JSON object built by this reader) whose offset is the row's `seq`, so
//! positions stay stable; the session row is record 0. A changed row of the
//! running turn that still has the parts it had is delivered again (the
//! format merges it by its ids). Anything else that no longer holds what was
//! read starts over under a new generation: a deleted row, a changed row
//! before the running turn, a part that went away or holds another part, a
//! changed revert, another database file in place of the one read.

use crate::content::{first_line, Render};
use crate::follower::{Child, Format, Outcome};
use crate::projection::{Projection, Rec};
use crate::tail::{Line, TailEvent};
use crate::tools;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use yahui_protocol::agent::*;

pub const KIND: &str = "opencode";

pub fn factory(path: &Path) -> Box<dyn Format> {
    Box::new(Opencode { db: path.to_path_buf(), ..Opencode::default() })
}

/// opencode's database for a home (`$XDG_DATA_HOME/opencode/opencode.db`
/// when the source's environment sets it, as opencode's own
/// `debug paths` reports).
pub fn db_path(home: &Path) -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    data.join("opencode/opencode.db")
}

/// How long a read may wait for opencode's writer.
const BUSY: Duration = Duration::from_millis(200);
/// Most bytes of row data one poll reads.
pub const MAX_POLL_BYTES: u64 = 8 * 1024 * 1024;
/// Most message rows of one session read (larger sessions start at their
/// newest rows).
pub const MAX_ROWS: usize = 20_000;

/// Opens the database read-only for one read. Without a WAL file nothing
/// writes the database now (opencode creates it when it opens the
/// database), and a plain read-only open of a WAL database would create the
/// side files: then it is opened as immutable, which creates nothing.
pub fn open(db: &Path) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI;
    let wal = PathBuf::from(format!("{}-wal", db.display()));
    let uri = |extra: &str| format!("file:{}?mode=ro{extra}", uri_path(db));
    let c = if wal.exists() { Connection::open_with_flags(uri(""), flags)? } else { Connection::open_with_flags(uri("&immutable=1"), flags)? };
    c.busy_timeout(BUSY)?;
    c.execute_batch("PRAGMA query_only = 1")?;
    Ok(c)
}

fn uri_path(p: &Path) -> String {
    let mut s = String::new();
    for b in p.to_string_lossy().bytes() {
        match b {
            b'%' | b'?' | b'#' => s.push_str(&format!("%{b:02X}")),
            _ => s.push(b as char),
        }
    }
    s
}

/// A short hash (row fingerprints).
fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for x in *p {
            h ^= *x as u64;
            h = h.wrapping_mul(0x1000_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    h
}

/// One root session of a working directory, for the binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    pub id: String,
    pub time_created: i64,
    pub time_updated: i64,
}

/// The root sessions (not sub-agents, not archived) of `directory` updated
/// at or after `since_ms`, newest first (at most 16).
pub fn sessions_of(db: &Path, directory: &Path, since_ms: i64) -> rusqlite::Result<Vec<SessionRow>> {
    let c = open(db)?;
    let mut st = c.prepare(
        "select id, time_created, time_updated from session_v2 where directory = ?1 and parent_id is null \
         and time_archived is null and time_updated >= ?2 order by time_updated desc limit 16",
    )?;
    let rows = st
        .query_map(rusqlite::params![directory.to_string_lossy(), since_ms], |r| Ok(SessionRow { id: r.get(0)?, time_created: r.get(1)?, time_updated: r.get(2)? }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Whether a session exists in the database.
pub fn has_session(db: &Path, id: &str) -> bool {
    open(db)
        .and_then(|c| c.query_row("select 1 from session_v2 where id = ?1", [id], |_| Ok(())).optional())
        .ok()
        .flatten()
        .is_some()
}

/// The session's title: its row's `title`, one row read
/// ([`AgentDef::title`](crate::agents::AgentDef::title)). `None`: no row,
/// or a row without a title.
pub fn title_of(db: &Path, id: &str) -> Option<Option<String>> {
    let c = open(db).ok()?;
    let title = c.query_row("select title from session_v2 where id = ?1", [id], |r| r.get::<_, Option<String>>(0)).optional().ok()??;
    title.map(Some)
}

/// A part row as the reader tells parts apart: (ordinal, type, call id).
type PartKey = (i64, String, Option<String>);

/// A delivered row: its fingerprint, its message id and its parts in
/// ordinal order.
struct Seen {
    fp: u64,
    id: String,
    parts: Vec<PartKey>,
}

/// Whether a row still has the parts `read` from it: each at its ordinal,
/// the same part (opencode adds parts to a running step after the last one
/// and updates them in place; writing them anew can drop or change them).
fn parts_kept(read: &[PartKey], now: &[(PartKey, i64, i64)]) -> bool {
    read.len() <= now.len() && read.iter().zip(now).all(|(a, (b, _, _))| a == b)
}

/// One session followed as a log of records.
pub struct DbLog {
    db: PathBuf,
    session: String,
    /// The database file read: (device, inode).
    file: Option<(u64, u64)>,
    /// Delivered rows by seq.
    rows: BTreeMap<u64, Seen>,
    session_fp: Option<u64>,
    revert: Option<Option<String>>,
    /// The seq of the last delivered `user` row (the running turn's start).
    anchor: u64,
    /// The last poll returned records: the next one returns none (the
    /// follower polls until a poll is empty).
    drained: bool,
    read: u64,
}

impl DbLog {
    pub fn new(db: impl Into<PathBuf>, session: impl Into<String>) -> DbLog {
        DbLog { db: db.into(), session: session.into(), file: None, rows: BTreeMap::new(), session_fp: None, revert: None, anchor: 0, drained: false, read: 0 }
    }

    pub fn read_bytes(&self) -> u64 {
        self.read
    }

    /// The same session read again from the start (a reset).
    pub fn restart(&self) -> DbLog {
        DbLog::new(&self.db, &self.session)
    }

    pub fn poll(&mut self) -> std::io::Result<TailEvent> {
        if self.drained {
            self.drained = false;
            return Ok(TailEvent::Lines(Vec::new()));
        }
        // The file before its rows (one replaced after this is seen at the
        // next poll): another file in place of the one read starts over, as
        // a file follower's file replaced does.
        let Ok(m) = std::fs::metadata(&self.db) else { return Ok(TailEvent::Missing) };
        let file = (m.dev(), m.ino());
        if self.file.is_some_and(|f| f != file) && self.session_fp.is_some() {
            return Ok(TailEvent::Reset("db_replaced"));
        }
        self.file = Some(file);
        let ev = self.read_changes().map_err(|e| std::io::Error::other(e.to_string()))?;
        if matches!(&ev, TailEvent::Lines(l) if !l.is_empty()) {
            self.drained = true;
        }
        Ok(ev)
    }

    fn read_changes(&mut self) -> rusqlite::Result<TailEvent> {
        let c = open(&self.db)?;
        c.execute_batch("BEGIN")?;
        let res = self.read_in(&c);
        let _ = c.execute_batch("COMMIT");
        res
    }

    fn read_in(&mut self, c: &Connection) -> rusqlite::Result<TailEvent> {
        let Some(session) = session_record(c, &self.session)? else {
            return Ok(if self.session_fp.is_some() { TailEvent::Reset("session_gone") } else { TailEvent::Missing });
        };
        let revert = session.get("revert").and_then(|r| r.get("messageID")).and_then(Value::as_str).map(str::to_owned);
        if let Some(prev) = &self.revert {
            if *prev != revert {
                return Ok(TailEvent::Reset("reverted"));
            }
        }
        // The rows' sizes and update times.
        let mut meta: BTreeMap<u64, (String, String, i64, i64)> = BTreeMap::new();
        {
            let mut st = c.prepare("select seq, id, type, time_updated, length(data) from session_message where session_id = ?1 order by seq desc limit ?2")?;
            let it = st.query_map(rusqlite::params![self.session, MAX_ROWS as i64], |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?))
            })?;
            for x in it {
                let (seq, id, ty, upd, len) = x?;
                meta.insert(seq, (id, ty, upd, len));
            }
        }
        // The parts of each message: (ordinal, type, call id), update time,
        // size.
        let mut parts_meta: HashMap<String, Vec<(PartKey, i64, i64)>> = HashMap::new();
        {
            let mut st = c.prepare(
                "select message_id, ordinal, type, call_id, time_updated, length(data) from session_part where message_id in \
                 (select id from session_message where session_id = ?1) order by message_id, ordinal",
            )?;
            let it = st.query_map([&self.session], |r| {
                Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?), r.get::<_, i64>(4)?, r.get::<_, i64>(5)?))
            })?;
            for x in it {
                let (m, key, u, l) = x?;
                parts_meta.entry(m).or_default().push((key, u, l));
            }
        }
        let parts_of = |id: &str| parts_meta.get(id).map(Vec::as_slice).unwrap_or(&[]);
        let fp_of = |id: &str, upd: i64, len: i64| {
            let mut v: Vec<u8> = Vec::new();
            for ((o, t, call), u, l) in parts_of(id) {
                v.extend_from_slice(&o.to_le_bytes());
                for s in [t.as_str(), call.as_deref().unwrap_or("")] {
                    v.extend_from_slice(s.as_bytes());
                    v.push(0);
                }
                v.extend_from_slice(&u.to_le_bytes());
                v.extend_from_slice(&l.to_le_bytes());
            }
            fnv(&[id.as_bytes(), &upd.to_le_bytes(), &len.to_le_bytes(), &v])
        };
        // What was read and is no longer there (a row or a part that went
        // away or holds another), or a row of an ended turn written again:
        // start over.
        if self.rows.keys().any(|s| !meta.contains_key(s)) {
            return Ok(TailEvent::Reset("rows_deleted"));
        }
        let mut changed: Vec<u64> = Vec::new();
        for (seq, (id, _, upd, len)) in &meta {
            let fp = fp_of(id, *upd, *len);
            match self.rows.get(seq) {
                Some(s) if s.fp == fp && s.id == *id => {}
                Some(s) if s.id != *id => return Ok(TailEvent::Reset("rows_replaced")),
                Some(_) if *seq < self.anchor => return Ok(TailEvent::Reset("rows_rewritten")),
                Some(s) if !parts_kept(&s.parts, parts_of(id)) => return Ok(TailEvent::Reset("parts_replaced")),
                _ => changed.push(*seq),
            }
        }
        let mut out = Vec::new();
        let sfp = fnv(&[serde_json::to_string(&session).unwrap_or_default().as_bytes()]);
        if self.session_fp != Some(sfp) {
            let bytes = serde_json::to_vec(&session).unwrap_or_default();
            self.read += bytes.len() as u64;
            out.push(Line { offset: 0, bytes });
            self.session_fp = Some(sfp);
        }
        self.revert = Some(revert.clone());
        // Rows from the staged revert on are hidden (opencode's own view);
        // the boundary row's seq.
        let hidden_from = revert.as_ref().and_then(|r| meta.iter().find(|(_, m)| &m.0 == r).map(|(s, _)| *s));
        let mut budget = MAX_POLL_BYTES;
        for seq in changed {
            if hidden_from.is_some_and(|h| seq >= h) {
                continue;
            }
            let (id, ty, upd, len) = meta[&seq].clone();
            let Some(bytes) = message_record(c, &self.session, seq)? else { continue };
            if (bytes.len() as u64) > budget && !out.is_empty() {
                break;
            }
            budget = budget.saturating_sub(bytes.len() as u64);
            self.read += bytes.len() as u64;
            let parts = parts_of(&id).iter().map(|(k, _, _)| k.clone()).collect();
            self.rows.insert(seq, Seen { fp: fp_of(&id, upd, len), id, parts });
            if ty == "user" {
                self.anchor = self.anchor.max(seq);
            }
            out.push(Line { offset: seq, bytes });
        }
        Ok(TailEvent::Lines(out))
    }

    /// The record at `offset` as it reads now (content references).
    pub fn read_at(&self, offset: u64, len: u32) -> std::io::Result<Vec<u8>> {
        let io = |e: rusqlite::Error| std::io::Error::other(e.to_string());
        let c = open(&self.db).map_err(io)?;
        let bytes = if offset == 0 {
            session_record(&c, &self.session).map_err(io)?.map(|v| serde_json::to_vec(&v).unwrap_or_default())
        } else {
            message_record(&c, &self.session, offset).map_err(io)?
        };
        match bytes {
            Some(b) if b.len() == len as usize => Ok(b),
            _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "the row changed")),
        }
    }
}

fn json_col(s: Option<String>) -> Value {
    s.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// Record 0: the session row, with the messages opencode still holds
/// (its `session_inbox` rows; absent where the table is not).
fn session_record(c: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    let rec = session_row(c, id)?;
    Ok(rec.map(|mut v| {
        if let Some(inbox) = inbox_rows(c, id) {
            v["inbox"] = Value::Array(inbox);
        }
        v
    }))
}

/// The messages opencode holds for the session (observed 2.4.2):
/// `session_inbox (id, session_id, type, payload, delivery,
/// enqueued_seq, time_created)`, one row per message sent while a step
/// runs (`type` `user`, `payload {text, files, agents}`, `delivery`
/// `steer`), deleted when opencode writes it as a user message with the
/// same id at the step's end. A prompt sent while idle passes through it
/// for a moment. `None` without the table.
fn inbox_rows(c: &Connection, id: &str) -> Option<Vec<Value>> {
    let mut st = c.prepare("select id, type, delivery, enqueued_seq, payload from session_inbox where session_id = ?1 order by enqueued_seq").ok()?;
    let rows = st
        .query_map([id], |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "type": r.get::<_, String>(1)?,
                "delivery": r.get::<_, String>(2)?,
                "enqueued_seq": r.get::<_, i64>(3)?,
                "payload": json_col(r.get(4)?),
            }))
        })
        .ok()?;
    Some(rows.filter_map(Result::ok).collect())
}

fn session_row(c: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    c.query_row(
        "select title, directory, model, agent, revert, version, time_created, cost, tokens_input, tokens_output, \
         tokens_reasoning, tokens_cache_read, tokens_cache_write, parent_id, fork_session_id from session_v2 where id = ?1",
        [id],
        |r| {
            Ok(json!({
                "row": "session",
                "id": id,
                "title": r.get::<_, Option<String>>(0)?,
                "directory": r.get::<_, String>(1)?,
                "model": json_col(r.get(2)?),
                "agent": r.get::<_, Option<String>>(3)?,
                "revert": json_col(r.get(4)?),
                "version": r.get::<_, String>(5)?,
                "time_created": r.get::<_, i64>(6)?,
                "cost": r.get::<_, f64>(7)?,
                "tokens": {
                    "input": r.get::<_, i64>(8)?, "output": r.get::<_, i64>(9)?, "reasoning": r.get::<_, i64>(10)?,
                    "cache_read": r.get::<_, i64>(11)?, "cache_write": r.get::<_, i64>(12)?,
                },
                "parent_id": r.get::<_, Option<String>>(13)?,
                "fork_session_id": r.get::<_, Option<String>>(14)?,
            }))
        },
    )
    .optional()
}

/// The record of one message row with its parts.
fn message_record(c: &Connection, session: &str, seq: u64) -> rusqlite::Result<Option<Vec<u8>>> {
    let row = c
        .query_row(
            "select id, type, time_created, data from session_message where session_id = ?1 and seq = ?2",
            rusqlite::params![session, seq as i64],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)),
        )
        .optional()?;
    let Some((id, ty, created, data)) = row else { return Ok(None) };
    let mut parts = Vec::new();
    let mut st = c.prepare("select ordinal, type, call_id, data from session_part where message_id = ?1 order by ordinal")?;
    let it = st.query_map([&id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?)))?;
    for x in it {
        let (o, t, call, d) = x?;
        parts.push(json!({"ordinal": o, "type": t, "call_id": call, "data": serde_json::from_str::<Value>(&d).unwrap_or(Value::String(d))}));
    }
    let v = json!({
        "row": "message",
        "id": id,
        "type": ty,
        "seq": seq,
        "time_created": created,
        "data": serde_json::from_str::<Value>(&data).unwrap_or(Value::String(data)),
        "parts": parts,
    });
    Ok(Some(serde_json::to_vec(&v).unwrap_or_default()))
}

// ---------------------------------------------------------------------
// The format

#[derive(Default)]
pub struct Opencode {
    /// Message id → the turn it belongs to (a row delivered again keeps
    /// its turn).
    turn_of: HashMap<String, TurnId>,
    /// Assistant message id → its usage (turn totals are summed again when
    /// a row is delivered again).
    usage: HashMap<String, (TurnId, Usage)>,
    tools: HashMap<String, String>,
    /// The database this session is read from: a sub-agent's session
    /// (a `subagent` / `task` call's `sessionID`) is another session of it.
    db: PathBuf,
    children: BTreeMap<String, Child>,
    /// The model the window was last looked up for.
    window_of: Option<String>,
}

/// The child session a sub-agent call names: its metadata's `sessionID`
/// (`sessionId` in older releases), else the `sessionID` its input passes to
/// continue a child.
fn child_session(meta: &Value, input: &Value) -> Option<String> {
    ["sessionID", "sessionId", "session_id"]
        .iter()
        .find_map(|k| meta.get(*k).or_else(|| input.get(*k)).and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn ts_of(ms: Option<u64>) -> Option<String> {
    ms.map(|m| crate::agents::rfc3339_from_unix((m / 1000) as i64))
}

fn tool_item(call: &str) -> ItemId {
    ItemId::from(format!("t:{call}"))
}

/// Joins the text content of a tool's state (`content[] {type: text}`).
fn content_text(v: &Value) -> String {
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a sub-agent handed back: the text inside the `<task_result>` …
/// `</task_result>` wrapper its call's result carries (the last close, so a
/// result that quotes the tag stays whole), else the whole text.
fn task_result(text: &str) -> &str {
    const OPEN: &str = "<task_result>";
    const CLOSE: &str = "</task_result>";
    let Some(a) = text.find(OPEN).map(|i| i + OPEN.len()) else { return text };
    match text.rfind(CLOSE) {
        Some(b) if b >= a => text[a..b].trim(),
        _ => text,
    }
}

/// Where a prompt's file came from: `source {type: "uri", uri}` (observed
/// 2.4.2, a pasted image and an `@` mention alike), else the
/// file object itself (`path`, `uri`, `url`). The pointer under the file
/// object and the value.
fn file_location(f: &Value) -> Option<(String, &str)> {
    for (base, prefix) in [(f.get("source").filter(|v| v.is_object()), "source/"), (Some(f), "")] {
        let Some(b) = base else { continue };
        for k in ["path", "uri", "url"] {
            if let Some(v) = b.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()) {
                return Some((format!("{prefix}{k}"), v));
            }
        }
    }
    None
}

/// An image file at `fp`: a prompt's (observed 2.4.2: `files[i]
/// {data, mime, source {type: "uri", uri}, name, mention {start, end,
/// text}}`, `data` the file's bytes in base64) or a tool result's (the v2
/// schema's `content[] {type: "file", uri, mime, name?}`): the bytes by
/// reference, else a `data:` URL where the location is one; the local
/// file's path (an absolute path, or a `file://` URL decoded; never read
/// here); other URLs a block with its type and name only.
fn file_image(p: &mut Projection, rec: &Rec, fp: &str, f: &Value, mime: Option<&str>) -> MediaBlock {
    let s = |k: &str| f.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
    let loc = file_location(f);
    let uri = loc.as_ref().map(|(_, u)| *u);
    let mut m = if s("data").is_some() {
        p.image(rec, &format!("{fp}/data"), mime)
    } else if let Some((key, _)) = loc.as_ref().filter(|(_, u)| u.starts_with("data:")) {
        p.image(rec, &format!("{fp}/{key}"), mime)
    } else {
        MediaBlock { content: None, mime: mime.map(str::to_owned), name: None, width: None, height: None, path: None, size: None, attachment_id: None }
    };
    m.path = uri.map(|u| if u.starts_with("file://") { crate::codex::path_of_file_url(u) } else { u.to_owned() }).filter(|u| u.starts_with('/'));
    m.name = s("name").or_else(|| s("filename")).map(str::to_owned);
    m
}

/// The image files of a tool's content (`content[] {type: "file", mime:
/// "image/…"}`), in order; other files are not images.
fn tool_images(p: &mut Projection, rec: &Rec, ptr: &str) -> Vec<MediaBlock> {
    let mut out = Vec::new();
    for (i, f) in rec.get(ptr).as_array().into_iter().flatten().enumerate() {
        let mime = f.get("mime").and_then(Value::as_str).filter(|m| m.starts_with("image/"));
        if f.get("type").and_then(Value::as_str) == Some("file") && mime.is_some() {
            out.push(file_image(p, rec, &format!("{ptr}/{i}"), f, mime));
        }
    }
    out
}

fn tool_meta(name: &str, input: &Value) -> (ToolKind, Option<ToolDisplay>, Option<String>) {
    let s = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_owned);
    let n = |k: &str| input.get(k).and_then(Value::as_u64).map(|v| v as u32);
    match name {
        "shell" | "bash" => {
            let command = s("command").unwrap_or_default();
            (
                ToolKind::Execute,
                Some(ToolDisplay::Shell { command: command.clone(), cwd: s("workdir"), description: s("description"), exit_code: None, task_id: None }),
                first_line(&command),
            )
        }
        "read" => {
            let path = s("path").or_else(|| s("filePath")).unwrap_or_default();
            let start = n("offset");
            let end = match (start, n("limit")) {
                (Some(a), Some(l)) if l > 0 => Some(a + l - 1),
                _ => None,
            };
            (
                ToolKind::Read,
                Some(ToolDisplay::Read { path: path.clone(), start_line: start, end_line: end, total_lines: None, media: None, entries: None }),
                Some(path),
            )
        }
        "glob" => (
            ToolKind::Search,
            Some(ToolDisplay::Search { mode: SearchMode::Files, pattern: s("pattern"), root: s("path"), matches: None, files: None, truncated: None, hits: None }),
            s("pattern"),
        ),
        "grep" => (
            ToolKind::Search,
            Some(ToolDisplay::Search { mode: SearchMode::Content, pattern: s("pattern"), root: s("path"), matches: None, files: None, truncated: None, hits: None }),
            s("pattern"),
        ),
        "edit" | "write" | "patch" | "apply_patch" => (ToolKind::Edit, None, s("path").or_else(|| s("filePath"))),
        "webfetch" => (
            ToolKind::Fetch,
            Some(ToolDisplay::Web { op: WebOp::Fetch, url: s("url"), query: None, status_code: None, bytes: None, results: vec![] }),
            s("url"),
        ),
        "websearch" => (
            ToolKind::Fetch,
            Some(ToolDisplay::Web { op: WebOp::Search, url: None, query: s("query"), status_code: None, bytes: None, results: vec![] }),
            s("query"),
        ),
        "question" => {
            let questions: Vec<Question> = input
                .get("questions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(i, q)| Question {
                    id: QuestionId::from(format!("q{i}")),
                    text: q.get("question").and_then(Value::as_str).unwrap_or("").to_owned(),
                    header: q.get("header").and_then(Value::as_str).map(str::to_owned),
                    options: q
                        .get("options")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .filter_map(|(j, o)| {
                            Some(QuestionOption {
                                id: OptionId::from(format!("q{i}.{j}")),
                                label: o.get("label").and_then(Value::as_str)?.to_owned(),
                                description: o.get("description").and_then(Value::as_str).map(str::to_owned),
                                preview: None,
                            })
                        })
                        .collect(),
                    multi_select: q.get("multiple").and_then(Value::as_bool),
                    // opencode's dialog always offers "Type your own answer".
                    allows_text: Some(true),
                    secret: None,
                    value_type: None,
                    secret_unknown: None,
                    required: None,
                })
                .collect();
            let summary = questions.first().map(|q| q.text.clone());
            (ToolKind::Other, Some(ToolDisplay::Question { questions, answers: vec![] }), summary)
        }
        "subagent" | "task" => (ToolKind::Agent, None, s("description").or_else(|| s("prompt")).as_deref().and_then(first_line)),
        // The whole list each time (`todos[] {content, status, priority}`).
        // The list may come only in the metadata (filled by the caller).
        "todowrite" | "todo" => (
            ToolKind::Plan,
            Some(ToolDisplay::Todo { entries: tools::plan_entries(input.get("todos").unwrap_or(&Value::Null), &["content"]), explanation: None }),
            None,
        ),
        // A skill the model loads (`{id}`, observed 2.4.2). A
        // skill the user runs is a `skill` row (a notice).
        "skill" => match s("id").or_else(|| s("name")).filter(|n| !n.trim().is_empty()) {
            Some(n) => (ToolKind::Other, Some(ToolDisplay::Skill { name: n.clone(), args: None }), Some(n)),
            None => (ToolKind::Other, None, None),
        },
        _ => match tools::mcp_display(name) {
            Some(d) => (ToolKind::Mcp, Some(d), None),
            None => (ToolKind::Other, None, None),
        },
    }
}

/// The files a patch tool changed (`metadata.files[] {file, status,
/// additions, deletions, patch}`, observed 2.4.2).
fn patch_files(meta: &Value) -> Vec<FileChange> {
    meta.get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let path = f.get("file").and_then(Value::as_str)?.to_owned();
            let op = match f.get("status").and_then(Value::as_str) {
                Some("added") => FileOp::Add,
                Some("deleted") | Some("removed") => FileOp::Delete,
                _ => FileOp::Modify,
            };
            let diff = f.get("patch").and_then(Value::as_str);
            Some(FileChange {
                path,
                op,
                move_to: None,
                added: f.get("additions").and_then(Value::as_u64).map(|v| v as u32),
                removed: f.get("deletions").and_then(Value::as_u64).map(|v| v as u32),
                diff: diff.map(crate::content::bounded),
            })
        })
        .collect()
}

/// The file an `edit` call changed: opencode's own diff,
/// `metadata.filediff.patch`, else `metadata.diff` (a unified diff), with
/// `filediff`'s counts where it has them; without either (a call still
/// running, or refused) the call's `oldString` → `newString`, a passage
/// whose place in the file the call does not give (no line numbers).
fn edit_change(meta: &Value, input: &Value) -> Option<FileChange> {
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned);
    let fd = &meta["filediff"];
    let n = |k: &str| fd.get(k).and_then(Value::as_u64).map(|v| v as u32);
    let path = s(input, "filePath").or_else(|| s(input, "path")).or_else(|| s(fd, "file"))?;
    let (diff, added, removed) = match s(fd, "patch").or_else(|| s(meta, "diff")) {
        Some(d) => {
            let (a, r) = tools::diff_counts(&d);
            (d, n("additions").unwrap_or(a), n("deletions").unwrap_or(r))
        }
        None => tools::snippet_diff(&path, input.get("oldString")?.as_str()?, input.get("newString")?.as_str()?, None),
    };
    Some(FileChange { path, op: FileOp::Modify, move_to: None, added: Some(added), removed: Some(removed), diff: Some(crate::content::bounded(&diff)) })
}

fn add_usage(acc: &mut Usage, u: &Usage) {
    let sum = |a: &mut Option<u64>, b: Option<u64>| {
        if let Some(b) = b {
            *a = Some(a.unwrap_or(0) + b);
        }
    };
    sum(&mut acc.input_tokens, u.input_tokens);
    sum(&mut acc.output_tokens, u.output_tokens);
    sum(&mut acc.cache_read_tokens, u.cache_read_tokens);
    sum(&mut acc.cache_write_tokens, u.cache_write_tokens);
    sum(&mut acc.reasoning_tokens, u.reasoning_tokens);
    if let Some(c) = &u.cost {
        let prev = acc.cost.as_ref().map(|c| c.amount).unwrap_or(0.0);
        acc.cost = Some(Cost { amount: prev + c.amount, currency: "USD".into() });
    }
}

fn model_ref(v: &Value) -> Option<(String, Option<String>)> {
    let id = v.get("id").and_then(Value::as_str)?;
    let provider = v.get("providerID").and_then(Value::as_str);
    let full = match provider {
        Some(p) if !p.is_empty() => format!("{p}/{id}"),
        _ => id.to_owned(),
    };
    Some((full, v.get("variant").and_then(Value::as_str).map(str::to_owned)))
}

impl Opencode {
    fn setting(p: &mut Projection, rec: &Rec, ts: Option<&str>, category: SettingCategory, value: &str, by: Option<ChangedBy>, item: bool) {
        let prev = p.info().setting(&category).map(|s| s.value.clone());
        if prev.as_deref() == Some(value) {
            return;
        }
        p.set_info(|i| {
            i.settings.retain(|s| s.category != category);
            i.settings.push(Setting { category: category.clone(), value: value.to_owned(), label: None, observed_at: ts.map(str::to_owned) });
        });
        if item && (prev.is_some() || by.is_some()) {
            p.upsert(
                format!("cfg{}:{}", rec.offset, category.as_str()),
                rec.pos(),
                ts,
                ItemBody::ConfigChange(ConfigChange { category, value: value.to_owned(), previous: prev, by, reason: None }),
            );
        }
    }

    /// Creates or replaces an item of message `msg` in that message's turn.
    fn put(&self, p: &mut Projection, msg: &str, id: impl Into<ItemId>, pos: u64, ts: Option<&str>, body: ItemBody) {
        match self.turn_of.get(msg) {
            Some(t) => p.upsert_in_turn(id, pos, ts, body, t),
            None => p.upsert(id, pos, ts, body),
        }
    }

    fn session(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let title = rec.str("/title").map(str::to_owned);
        let dir = rec.str("/directory").map(str::to_owned);
        let started = ts_of(rec.u64("/time_created"));
        let tokens = rec.get("/tokens");
        let g = |k: &str| tokens.get(k).and_then(Value::as_u64);
        let usage = Usage {
            input_tokens: g("input"),
            output_tokens: g("output"),
            cache_read_tokens: g("cache_read"),
            cache_write_tokens: g("cache_write"),
            reasoning_tokens: g("reasoning"),
            total_tokens: None,
            cost: rec.get("/cost").as_f64().map(|c| Cost { amount: c, currency: "USD".into() }),
        };
        p.set_info(|i| {
            if title.is_some() {
                i.title = title.clone();
            }
            if dir.is_some() {
                i.cwd = dir.clone();
            }
            if i.started_at.is_none() {
                i.started_at = started.clone();
            }
            i.usage = Some(usage.clone());
        });
        let version = rec.str("/version").map(str::to_owned);
        p.set_facts(|f| f.agent_version = version.clone());
        if p.info().setting(&SettingCategory::Model).is_none() {
            if let Some((m, variant)) = model_ref(rec.get("/model")) {
                Self::setting(p, rec, None, SettingCategory::Model, &m, None, false);
                if let Some(v) = variant {
                    Self::setting(p, rec, None, SettingCategory::Effort, &v, None, false);
                }
            }
        }
        if let Some(a) = rec.str("/agent") {
            if p.info().setting(&SettingCategory::Mode).is_none() {
                Self::setting(p, rec, None, SettingCategory::Mode, a, None, false);
            }
        }
        // The messages opencode holds until the running step ends: the
        // live queue, as the inbox has them now. Only the user's (`type`
        // `user`) with a delivery Yahui understands: any other row is not a
        // message the user sent.
        if let Some(rows) = rec.get("/inbox").as_array() {
            let mut queue = Vec::new();
            for (i, r) in rows.iter().enumerate() {
                if r.get("type").and_then(Value::as_str) != Some("user") {
                    continue;
                }
                let (Some(id), Some(text)) = (r.get("id").and_then(Value::as_str), r.pointer("/payload/text").and_then(Value::as_str)) else { continue };
                let delivery = match r.get("delivery").and_then(Value::as_str) {
                    Some("queue" | "queued") => Delivery::Queued,
                    Some("steer") => Delivery::Steer,
                    _ => continue,
                };
                let text = p.body_text(rec, &format!("/inbox/{i}/payload/text"), Render::Text, text, None);
                queue.push(QueueEntry { id: id.to_owned(), text, delivery: Some(delivery), command_id: None, text_cut: false });
            }
            p.set_facts(|f| f.queue = queue);
        }
        Outcome::Mapped
    }

    fn user(&mut self, p: &mut Projection, rec: &Rec, id: &str, ts: Option<&str>) -> Outcome {
        let item = ItemId::from(format!("u:{id}"));
        let mut blocks = Vec::new();
        if let Some(body) = p.body(rec, "/data/text", Render::Text) {
            blocks.push(Block::Text { body });
        }
        for (i, f) in rec.get("/data/files").as_array().into_iter().flatten().enumerate() {
            let mime = f.get("mime").and_then(Value::as_str).filter(|m| !m.is_empty());
            if mime.is_some_and(|m| m.starts_with("image/")) {
                blocks.push(Block::Image(file_image(p, rec, &format!("/data/files/{i}"), f, mime)));
            } else if let Some(path) = file_location(f).map(|(_, v)| v).or_else(|| f.get("name").and_then(Value::as_str)) {
                blocks.push(Block::Mention { path: path.to_owned(), target: None });
            }
        }
        if let Some(t) = self.turn_of.get(id).cloned() {
            // Delivered again: same item, same turn.
            p.upsert_in_turn(item, rec.pos(), ts, ItemBody::UserMessage(UserMessage { blocks, delivery: None, command_id: None }), &t);
            return Outcome::Merged;
        }
        // A prompt written while a turn runs was taken into it (opencode
        // steers by default: Enter while working).
        let running = p.current_turn().is_some_and(|t| t.state == TurnState::Running);
        let delivery = if running { Some(Delivery::Steer) } else { None };
        if !running {
            p.begin_turn(format!("turn:{id}"), rec.pos(), ts, TurnOriginKind::Prompt, Some(item.as_str()));
        }
        if let Some(t) = p.current_turn_id().cloned() {
            self.turn_of.insert(id.to_owned(), t);
        }
        p.upsert(item, rec.pos(), ts, ItemBody::UserMessage(UserMessage { blocks, delivery, command_id: None }));
        Outcome::Mapped
    }

    fn turn_for(&mut self, p: &mut Projection, rec: &Rec, id: &str, ts: Option<&str>) -> TurnId {
        if let Some(t) = self.turn_of.get(id) {
            return t.clone();
        }
        p.ensure_turn(format!("turn:{id}"), rec.pos(), ts);
        let t = p.current_turn_id().cloned().unwrap_or_else(|| TurnId::from(format!("turn:{id}")));
        self.turn_of.insert(id.to_owned(), t.clone());
        t
    }

    fn assistant(&mut self, p: &mut Projection, rec: &Rec, id: &str, ts: Option<&str>) -> Outcome {
        let again = self.turn_of.contains_key(id);
        let turn = self.turn_for(p, rec, id, ts);
        let finish = rec.str("/data/finish");
        let error_type = rec.str("/data/error/type");
        let aborted = finish == Some("error") && error_type == Some("aborted");
        let model = model_ref(rec.get("/data/model"));
        let parts = rec.get("/parts").as_array().cloned().unwrap_or_default();
        for (k, part) in parts.iter().enumerate() {
            let pp = format!("/parts/{k}/data");
            let ord = part.get("ordinal").and_then(Value::as_i64).unwrap_or(k as i64);
            let d = &part["data"];
            match part.get("type").and_then(Value::as_str).unwrap_or("") {
                "text" => {
                    let Some(body) = p.body(rec, &format!("{pp}/text"), Render::Text) else { continue };
                    let phase = if finish == Some("tool-calls") { MessagePhase::Commentary } else { MessagePhase::Answer };
                    let ending = match finish {
                        Some("length") => Some(MessageEnding::MaxTokens),
                        _ if aborted => Some(MessageEnding::Stopped),
                        _ => None,
                    };
                    let streaming = finish.is_none().then_some(true);
                    self.put(
                        p,
                        id,
                        format!("m:{id}:{ord}"),
                        rec.pos() + k as u64,
                        ts,
                        ItemBody::AssistantMessage(AssistantMessage {
                            blocks: vec![Block::Text { body }],
                            phase: Some(phase),
                            model: model.as_ref().map(|m| m.0.clone()),
                            ending,
                            streaming,
                            author: None,
                            final_answer: (finish == Some("stop")).then_some(true),
                        }),
                    );
                }
                "reasoning" => {
                    let body = p.body(rec, &format!("{pp}/text"), Render::Text);
                    // opencode often keeps the reasoning encrypted in the
                    // provider's state and writes an empty text.
                    let visibility = if body.is_some() { ReasoningVisibility::Full } else { ReasoningVisibility::Redacted };
                    self.put(p, id, format!("r:{id}:{ord}"), rec.pos() + k as u64, ts, ItemBody::Reasoning(Reasoning { visibility, body, subject: None, duration_ms: None, tokens: None, streaming: None }));
                }
                "tool" => {
                    let call = d.get("id").and_then(Value::as_str).or_else(|| part.get("call_id").and_then(Value::as_str)).unwrap_or("");
                    if call.is_empty() {
                        p.unsupported(rec, "assistant:tool_without_id", false);
                        continue;
                    }
                    let name = d.get("name").and_then(Value::as_str).unwrap_or("unknown");
                    let state = &d["state"];
                    let status = state.get("status").and_then(Value::as_str).unwrap_or("");
                    let input_v = if state.get("input").is_some_and(Value::is_object) { state["input"].clone() } else { Value::Null };
                    let (kind, mut display, summary) = tool_meta(name, &input_v);
                    let meta = &state["metadata"];
                    let text = content_text(&state["content"]);
                    let output = if text.is_empty() { None } else { Some(p.body_text(rec, &format!("{pp}/state/content"), Render::Text, &text, None)) };
                    let images = tool_images(p, rec, &format!("{pp}/state/content"));
                    let interrupted = meta.get("interrupted").and_then(Value::as_bool) == Some(true);
                    let err_type = state.pointer("/error/type").and_then(Value::as_str);
                    let err_msg = state.pointer("/error/message").and_then(Value::as_str);
                    let declined = err_type == Some("aborted") && err_msg.is_some_and(|m| m.contains("declined"));
                    let st = match status {
                        "streaming" => ToolState::Preparing,
                        "running" => ToolState::Running,
                        "completed" => ToolState::Succeeded,
                        "error" if declined => ToolState::Rejected,
                        "error" if interrupted || err_type == Some("aborted") => ToolState::Interrupted,
                        "error" => ToolState::Failed,
                        _ => ToolState::Indeterminate,
                    };
                    match &mut display {
                        Some(ToolDisplay::Shell { exit_code, .. }) => *exit_code = meta.get("exit").and_then(Value::as_i64),
                        Some(ToolDisplay::Question { questions, answers }) => {
                            // metadata.answers: one list of labels or texts per question.
                            for (i, a) in meta.get("answers").and_then(Value::as_array).into_iter().flatten().enumerate() {
                                answers.push(RecordedAnswer {
                                    question_id: Some(QuestionId::from(format!("q{i}"))),
                                    question: questions.get(i).map(|q| q.text.clone()),
                                    answers: a.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
                                    secret: None,
                                });
                            }
                        }
                        Some(ToolDisplay::Search { matches, .. }) => *matches = meta.get("matches").or_else(|| meta.get("count")).and_then(Value::as_u64),
                        Some(ToolDisplay::Todo { entries, .. }) if entries.is_empty() => *entries = tools::plan_entries(meta.get("todos").unwrap_or(&Value::Null), &["content"]),
                        _ => {}
                    }
                    // The live plan: the latest todo list a call that did not fail wrote.
                    let wrote = input_v.get("todos").is_some_and(Value::is_array) || meta.get("todos").is_some_and(Value::is_array);
                    let plan = match &display {
                        Some(ToolDisplay::Todo { entries, .. }) if wrote && matches!(st, ToolState::Running | ToolState::Succeeded) => Some(entries.clone()),
                        _ => None,
                    };
                    if display.is_none() && kind == ToolKind::Edit {
                        let files = patch_files(meta);
                        if !files.is_empty() {
                            display = Some(ToolDisplay::Diff { files });
                        } else if name == "edit" {
                            display = edit_change(meta, &input_v).map(|f| ToolDisplay::Diff { files: vec![f] });
                        }
                    }
                    let summary = summary.or_else(|| match &display {
                        Some(ToolDisplay::Diff { files }) => files.first().map(|f| f.path.clone()),
                        _ => None,
                    });
                    if matches!(name, "subagent" | "task") {
                        // A sub-agent: its task, and its own session as the
                        // task's child conversation (opencode keeps it as a
                        // session row with `parent_id`).
                        let s = |k: &str| input_v.get(k).and_then(Value::as_str).map(str::to_owned);
                        display = Some(ToolDisplay::Task {
                            task_id: TaskId::from(call),
                            agent_type: s("subagent_type").or_else(|| s("agent")),
                            description: s("description"),
                            background: None,
                        });
                        // Newer opencode returns at once and reports the
                        // child's own status in the metadata.
                        let state = match meta.get("status").and_then(Value::as_str).unwrap_or(status) {
                            "streaming" | "pending" | "running" | "busy" => TaskState::Running,
                            "completed" | "idle" | "done" => TaskState::Completed,
                            _ if st == ToolState::Failed || st == ToolState::Rejected => TaskState::Failed,
                            _ if st == ToolState::Interrupted => TaskState::Interrupted,
                            other => TaskState::from(other),
                        };
                        let child = child_session(meta, &input_v);
                        let (cid, title, agent_type) = (call.to_owned(), s("description"), s("subagent_type").or_else(|| s("agent")));
                        let started = ts_of(d.pointer("/time/created").and_then(Value::as_u64));
                        let ended = if state.is_final() { ts_of(d.pointer("/time/completed").and_then(Value::as_u64)) } else { None };
                        let summary = if state == TaskState::Completed && meta.get("status").is_none() && !text.is_empty() { Some(crate::content::bounded(task_result(&text))) } else { None };
                        let model = meta.pointer("/model/modelID").or_else(|| meta.pointer("/model/id")).and_then(Value::as_str).map(str::to_owned);
                        p.set_facts(|f| {
                            let t = f.tasks.entry(cid.clone()).or_insert_with(|| Task {
                                id: TaskId::from(cid.as_str()),
                                kind: TaskKind::Subagent,
                                state: TaskState::Running,
                                title: None,
                                agent: None,
                                model: None,
                                launched_by: Some(tool_item(&cid)),
                                parent_task_id: None,
                                child_conversation: None,
                                background: None,
                                started_at: started,
                                ended_at: None,
                                duration_ms: None,
                                progress: None,
                                summary: None,
                                output: None,
                                last_event: None,
                            });
                            t.state = state;
                            t.title = title.or(t.title.take());
                            if let Some(a) = agent_type {
                                t.agent = Some(AgentRef { task_id: Some(t.id.clone()), name: None, agent_type: Some(a) });
                            }
                            if model.is_some() {
                                t.model = model;
                            }
                            t.ended_at = ended;
                            if summary.is_some() {
                                t.summary = summary;
                            }
                        });
                        if let Some(key) = child {
                            self.children.entry(key.clone()).or_insert(Child { key, path: self.db.clone(), launched_by: Some(tool_item(call)), task_id: Some(TaskId::from(call)), interim_at: None, ended_at: None });
                        }
                    }
                    let input = if input_v.is_null() { None } else { p.body(rec, &format!("{pp}/state/input"), Render::Json) };
                    let decision = declined.then(|| Decision { outcome: RequestOutcome::Denied, label: None, text: None });
                    self.tools.insert(call.to_owned(), name.to_owned());
                    let started = ts_of(d.pointer("/time/created").and_then(Value::as_u64));
                    let ended = ts_of(d.pointer("/time/completed").and_then(Value::as_u64));
                    let dur = match (d.pointer("/time/ran").or_else(|| d.pointer("/time/created")).and_then(Value::as_u64), d.pointer("/time/completed").and_then(Value::as_u64)) {
                        (Some(a), Some(b)) if b >= a => Some(b - a),
                        _ => None,
                    };
                    let at = rec.pos() + k as u64;
                    if let Some(entries) = plan {
                        // Not over a list a later call wrote (a message read again).
                        let later = p.facts().plan.as_ref().and_then(|pl| pl.source_item.as_ref()).and_then(|i| p.position_of(i)).is_some_and(|prev| prev > at);
                        if !later {
                            let source = tool_item(call);
                            p.set_facts(|f| {
                                f.plan = (!entries.is_empty()).then(|| Plan { kind: PlanKind::Todo, entries, explanation: None, updated_at: ts.map(str::to_owned), source_item: Some(source) });
                            });
                        }
                    }
                    self.put(
                        p,
                        id,
                        tool_item(call),
                        at,
                        ts,
                        ItemBody::ToolCall(Box::new(ToolCall {
                            call_id: call.to_owned(),
                            name: name.to_owned(),
                            kind,
                            state: st.clone(),
                            title: None,
                            summary,
                            decision,
                            input,
                            output,
                            images,
                            error: if st == ToolState::Failed { err_msg.and_then(first_line) } else { None },
                            output_cleared: None,
                            display,
                            locations: vec![],
                            duration_ms: dur,
                            requester: None,
                            started_at: started,
                            ended_at: ended,
                        })),
                    );
                }
                other => p.unsupported(rec, format!("part:{other}"), false),
            }
        }
        if let Some((m, variant)) = &model {
            Self::setting(p, rec, ts, SettingCategory::Model, m, None, true);
            if let Some(v) = variant {
                Self::setting(p, rec, ts, SettingCategory::Effort, v, None, true);
            }
        }
        if let Some(a) = rec.str("/data/agent") {
            Self::setting(p, rec, ts, SettingCategory::Mode, a, None, true);
        }
        // Usage of this step; the turn's total is summed over its steps.
        let tk = rec.get("/data/tokens");
        let g = |ptr: &str| tk.pointer(ptr).and_then(Value::as_u64);
        let u = Usage {
            input_tokens: g("/input"),
            output_tokens: g("/output"),
            cache_read_tokens: g("/cache/read"),
            cache_write_tokens: g("/cache/write"),
            reasoning_tokens: g("/reasoning"),
            total_tokens: None,
            cost: rec.get("/data/cost").as_f64().map(|c| Cost { amount: c, currency: "USD".into() }),
        };
        if let Some(input) = u.input_tokens {
            let used = input + u.cache_read_tokens.unwrap_or(0) + u.cache_write_tokens.unwrap_or(0);
            p.set_info(|i| i.context.get_or_insert_with(ContextUsage::default).used_tokens = Some(used));
        }
        self.usage.insert(id.to_owned(), (turn.clone(), u));
        let mut total = Usage::default();
        for (t, x) in self.usage.values() {
            if *t == turn {
                add_usage(&mut total, x);
            }
        }
        p.turn_mut(&turn, |t| t.usage = Some(total.clone()));
        if let Some(msg) = rec.str("/data/error/message").filter(|_| !aborted) {
            self.put(
                p,
                id,
                format!("e:{id}"),
                rec.pos() + 255,
                ts,
                ItemBody::Notice(Notice { text: msg.to_owned(), level: Some(NoticeLevel::Error), source_label: None, attempt: None, max_attempts: None, resets_at: None, ephemeral: None }),
            );
        }
        // A step ended by the user (Esc twice, or a rejected permission,
        // which writes no idle row: observed 2.4.2): the turn is
        // interrupted; tools still running are too.
        if aborted {
            let ids: Vec<ItemId> = p.turn_item_ids(&turn).to_vec();
            for i in ids {
                p.tool(&i, |tc| {
                    if !tc.state.is_final() {
                        tc.state = ToolState::Interrupted;
                    }
                });
            }
            let at = ts_of(rec.u64("/data/time/completed")).or_else(|| ts.map(str::to_owned));
            p.turn_mut(&turn, |t| {
                if t.state == TurnState::Running {
                    t.state = TurnState::Ended;
                    t.outcome = Some(TurnOutcome::Interrupted);
                    t.end_reason = Some("aborted".into());
                    t.ended_at = at.clone();
                }
            });
        }
        if again {
            Outcome::Merged
        } else {
            Outcome::Mapped
        }
    }

    fn idle(&mut self, p: &mut Projection, rec: &Rec, id: &str, ts: Option<&str>) -> Outcome {
        let turn = match p.current_turn_id().cloned() {
            Some(t) => t,
            None => return Outcome::Hidden("idle_without_turn"),
        };
        self.turn_of.insert(id.to_owned(), turn.clone());
        let outcome = match rec.str("/data/outcome") {
            Some("succeeded") => TurnOutcome::Completed,
            Some("failed") => TurnOutcome::Failed,
            Some("interrupted") => TurnOutcome::Interrupted,
            Some(o) => TurnOutcome::from(o),
            None => TurnOutcome::from("unknown"),
        };
        let error = rec.str("/data/error/message").map(|m| TurnError {
            category: ErrorCategory::Indeterminate,
            code: rec.str("/data/error/type").map(str::to_owned),
            message: Some(crate::content::bounded(m)),
            retryable: None,
            resets_at: None,
        });
        if outcome == TurnOutcome::Interrupted {
            let ids: Vec<ItemId> = p.turn_item_ids(&turn).to_vec();
            for i in ids {
                p.tool(&i, |tc| {
                    if !tc.state.is_final() {
                        tc.state = ToolState::Interrupted;
                    }
                });
            }
        }
        let started = p.turn(&turn).and_then(|t| t.started_at.clone());
        let _ = started;
        p.turn_mut(&turn, |t| {
            t.state = TurnState::Ended;
            t.outcome = Some(outcome.clone());
            t.end_reason = rec.str("/data/outcome").map(str::to_owned);
            t.error = error.clone();
            t.ended_at = ts.map(str::to_owned);
        });
        Outcome::Mapped
    }
}

impl Format for Opencode {
    /// The window follows the selected model (its setting): looked up again
    /// in opencode's catalog whenever the model changes.
    fn settle(&mut self, p: &mut Projection) {
        let model = p.info().setting(&SettingCategory::Model).map(|s| s.value.clone());
        if model == self.window_of {
            return;
        }
        let w = model.as_deref().and_then(|m| crate::window::opencode(&self.db, m));
        crate::window::apply(p, w);
        self.window_of = model;
    }

    fn record(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        if rec.str("/row") == Some("session") {
            return self.session(p, rec);
        }
        let Some(id) = rec.str("/id").map(str::to_owned) else {
            p.unsupported(rec, "row", false);
            return Outcome::Unsupported("row".into());
        };
        let ty = rec.str("/type").unwrap_or("");
        let ts = ts_of(rec.u64("/data/time/created").or_else(|| rec.u64("/time_created")));
        let ts = ts.as_deref();
        match ty {
            "user" => self.user(p, rec, &id, ts),
            "assistant" => self.assistant(p, rec, &id, ts),
            "idle" => self.idle(p, rec, &id, ts),
            // opencode's own views hide synthetic rows without a
            // description: model context. With one, a notice.
            "synthetic" => match rec.str("/data/description") {
                Some(d) if !d.trim().is_empty() => {
                    self.turn_for(p, rec, &id, ts);
                    self.put(
                        p,
                        &id,
                        format!("n:{id}"),
                        rec.pos(),
                        ts,
                        ItemBody::Notice(Notice { text: d.to_owned(), level: Some(NoticeLevel::Info), source_label: None, attempt: None, max_attempts: None, resets_at: None, ephemeral: None }),
                    );
                    Outcome::Mapped
                }
                _ => Outcome::Hidden("model_context"),
            },
            "system" => Outcome::Hidden("model_context"),
            "skill" => {
                let name = rec.str("/data/name").or_else(|| rec.str("/data/skill")).unwrap_or("skill");
                self.put(
                    p,
                    &id,
                    format!("n:{id}"),
                    rec.pos(),
                    ts,
                    ItemBody::Notice(Notice { text: format!("Skill: {name}"), level: Some(NoticeLevel::Info), source_label: None, attempt: None, max_attempts: None, resets_at: None, ephemeral: None }),
                );
                Outcome::Mapped
            }
            "shell" => {
                // A `!` command the user ran (no model call).
                let again = self.turn_of.contains_key(&id);
                if !again {
                    let item = format!("t:{id}");
                    if !p.current_turn().is_some_and(|t| t.state == TurnState::Running) {
                        p.begin_turn(format!("turn:{id}"), rec.pos(), ts, TurnOriginKind::from("shell"), Some(&item));
                    }
                    if let Some(t) = p.current_turn_id().cloned() {
                        self.turn_of.insert(id.clone(), t);
                    }
                }
                let command = rec.str("/data/command").unwrap_or("").to_owned();
                let status = rec.str("/data/status").unwrap_or("");
                let st = match status {
                    "running" => ToolState::Running,
                    "exited" => ToolState::Succeeded,
                    "killed" => ToolState::Interrupted,
                    "timeout" => ToolState::Failed,
                    _ => ToolState::Indeterminate,
                };
                let output = p.body(rec, "/data/output/output", Render::Text);
                let exit = rec.get("/data/exit").as_i64();
                let done = st.is_final();
                self.put(
                    p,
                    &id,
                    format!("t:{id}"),
                    rec.pos(),
                    ts,
                    ItemBody::ToolCall(Box::new(ToolCall {
                        call_id: id.clone(),
                        name: "shell".into(),
                        kind: ToolKind::Execute,
                        state: st,
                        title: None,
                        summary: first_line(&command),
                        decision: None,
                        input: None,
                        output,
                        images: vec![],
                        error: None,
                        output_cleared: None,
                        display: Some(ToolDisplay::Shell { command, cwd: None, description: None, exit_code: exit, task_id: None }),
                        locations: vec![],
                        duration_ms: None,
                        requester: None,
                        started_at: ts.map(str::to_owned),
                        ended_at: ts_of(rec.u64("/data/time/completed")),
                    })),
                );
                if done {
                    if let Some(t) = self.turn_of.get(&id).cloned() {
                        let at = ts_of(rec.u64("/data/time/completed"));
                        p.turn_mut(&t, |x| {
                            if x.state == TurnState::Running && x.origin.as_ref().is_some_and(|o| o.kind == TurnOriginKind::from("shell")) {
                                x.state = TurnState::Ended;
                                x.outcome = Some(TurnOutcome::Completed);
                                x.ended_at = at.clone();
                            }
                        });
                    }
                }
                if again {
                    Outcome::Merged
                } else {
                    Outcome::Mapped
                }
            }
            "compaction" => {
                let state = match rec.str("/data/status") {
                    Some("running") => CompactionState::Running,
                    Some("failed") => CompactionState::Failed,
                    _ => CompactionState::Completed,
                };
                let summary = p.body(rec, "/data/summary", Render::Text);
                p.set_facts(|f| f.compacting = state == CompactionState::Running);
                self.put(
                    p,
                    &id,
                    format!("k:{id}"),
                    rec.pos(),
                    ts,
                    ItemBody::Compaction(Compaction {
                        state,
                        trigger: rec.str("/data/reason").map(str::to_owned),
                        tokens_before: None,
                        tokens_after: None,
                        duration_ms: None,
                        while_idle: None,
                        summary,
                        earlier: None,
                    }),
                );
                Outcome::Mapped
            }
            "model-switched" => {
                match model_ref(rec.get("/data/model")) {
                    Some((m, v)) => {
                        Self::setting(p, rec, ts, SettingCategory::Model, &m, Some(ChangedBy::User), true);
                        if let Some(v) = v {
                            Self::setting(p, rec, ts, SettingCategory::Effort, &v, Some(ChangedBy::User), true);
                        }
                    }
                    None => return Outcome::Hidden("empty_model_switch"),
                }
                Outcome::Mapped
            }
            "agent-switched" => match rec.str("/data/agent") {
                Some(a) => {
                    Self::setting(p, rec, ts, SettingCategory::Mode, a, Some(ChangedBy::User), true);
                    Outcome::Mapped
                }
                None => Outcome::Hidden("empty_agent_switch"),
            },
            "location-switched" => Outcome::Hidden("bookkeeping"),
            other => {
                p.unsupported(rec, format!("message:{other}"), false);
                Outcome::Unsupported(format!("message:{other}"))
            }
        }
    }

    fn label(&self, v: &Value) -> String {
        match v.get("row").and_then(Value::as_str) {
            Some("session") => "session".into(),
            _ => v.get("type").and_then(Value::as_str).unwrap_or("?").to_owned(),
        }
    }

    fn children(&self) -> Vec<Child> {
        self.children.values().cloned().collect()
    }
}
