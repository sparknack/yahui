//! The error that ends an agy turn (observed 1.5.26 and 1.5.27 in test
//! sessions against a synthetic model endpoint).
//!
//! agy writes the error it shows the user (the red `⚠ …` block with
//! `Error ID:` under it) only into the conversation's database,
//! `conversations/<id>.db`, table `steps`, column `step_payload`: a
//! protobuf `CortexStep` whose field 24 (`error_message`, a
//! `CortexStepErrorMessage`) holds field 3 (`error`, `CortexErrorDetails`)
//! and field 5 (`should_show_user`, set only on the error shown). In
//! `CortexErrorDetails`: 1 `user_error_message` (a generic sentence), 2
//! `short_error`, 3 `full_error`, 6 `error_id` (the local id on the
//! screen), 7 `error_code` (the HTTP status), 9 `model_error_message` (the
//! provider's text), 10 `rpc_error_details` (repeated, each a JSON string
//! of a `google.rpc` detail). The plain-text transcript has only the
//! retries before it (`ERROR_MESSAGE`, "API error (attempt N): …").
//!
//! The database is read read-only, a bounded number of the newest rows,
//! only when its files changed; a database that is busy, locked, missing or
//! shaped otherwise gives nothing this time. Only the fields above are
//! decoded; any other field is skipped, a malformed payload is ignored.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use yahui_protocol::agent::ErrorCategory;

/// The newest rows of `steps` read at a time.
const MAX_ROWS: i64 = 128;

/// The conversation database of conversation `id` under agy's app folder.
pub fn db_path(app: &Path, id: &str) -> PathBuf {
    app.join("conversations").join(format!("{id}.db"))
}

/// An error step agy showed the user.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StepError {
    /// The step's number (the transcript's `step_index`).
    pub step: u64,
    /// The local id agy shows as `Error ID:`.
    pub error_id: Option<String>,
    pub user_error_message: Option<String>,
    pub short_error: Option<String>,
    pub model_error_message: Option<String>,
    /// The HTTP status of the model request.
    pub error_code: Option<u64>,
    /// `google.rpc` details, each a JSON text.
    pub rpc_error_details: Vec<String>,
}

impl StepError {
    /// One error once: by its local id, else by its step.
    pub fn key(&self) -> String {
        self.error_id.clone().unwrap_or_else(|| format!("step:{}", self.step))
    }

    /// The error's text: the one that carries the provider's words
    /// (`model_error_message`, else `short_error`), else agy's generic
    /// sentence.
    pub fn text(&self) -> Option<&str> {
        [&self.model_error_message, &self.short_error, &self.user_error_message].into_iter().flatten().map(String::as_str).find(|s| !s.trim().is_empty())
    }
}

enum Val<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed,
}

fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let x = *b.get(*i)?;
        *i += 1;
        v |= u64::from(x & 0x7f) << shift;
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// The fields of one protobuf message, in order; `None` when it is not a
/// well-formed message (groups, a length past the end).
fn fields(b: &[u8]) -> Option<Vec<(u64, Val<'_>)>> {
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let key = varint(b, &mut i)?;
        let (field, wire) = (key >> 3, key & 7);
        if field == 0 {
            return None;
        }
        let skip = |i: &mut usize, n: usize| -> Option<()> {
            *i = i.checked_add(n).filter(|e| *e <= b.len())?;
            Some(())
        };
        let v = match wire {
            0 => Val::Varint(varint(b, &mut i)?),
            1 => {
                skip(&mut i, 8)?;
                Val::Fixed
            }
            2 => {
                let n = usize::try_from(varint(b, &mut i)?).ok()?;
                let start = i;
                skip(&mut i, n)?;
                Val::Bytes(&b[start..i])
            }
            5 => {
                skip(&mut i, 4)?;
                Val::Fixed
            }
            _ => return None,
        };
        out.push((field, v));
    }
    Some(out)
}

/// The last occurrence of a length-delimited field.
fn bytes<'a>(fs: &[(u64, Val<'a>)], field: u64) -> Option<&'a [u8]> {
    fs.iter().rev().find_map(|(f, v)| match v {
        Val::Bytes(b) if *f == field => Some(*b),
        _ => None,
    })
}

fn string(fs: &[(u64, Val<'_>)], field: u64) -> Option<String> {
    bytes(fs, field).and_then(|b| std::str::from_utf8(b).ok()).filter(|s| !s.is_empty()).map(str::to_owned)
}

fn number(fs: &[(u64, Val<'_>)], field: u64) -> Option<u64> {
    fs.iter().rev().find_map(|(f, v)| match v {
        Val::Varint(n) if *f == field => Some(*n),
        _ => None,
    })
}

/// The error a `CortexStep` payload shows the user, if it has one
/// (`should_show_user` set); its `step` is left 0.
pub fn decode_step(payload: &[u8]) -> Option<StepError> {
    let step = fields(payload)?;
    let msg = fields(bytes(&step, 24)?)?;
    if number(&msg, 5).unwrap_or(0) == 0 {
        return None;
    }
    let d = fields(bytes(&msg, 3)?)?;
    let e = StepError {
        step: 0,
        error_id: string(&d, 6),
        user_error_message: string(&d, 1),
        short_error: string(&d, 2),
        model_error_message: string(&d, 9),
        error_code: number(&d, 7),
        rpc_error_details: d
            .iter()
            .filter_map(|(f, v)| match v {
                Val::Bytes(b) if *f == 10 => std::str::from_utf8(b).ok().map(str::to_owned),
                _ => None,
            })
            .collect(),
    };
    (e.text().is_some() || e.error_id.is_some()).then_some(e)
}

/// The errors shown to the user among the newest rows of the database, in
/// step order. The step's number is the table's own step column when it has
/// one (`step_index`, `idx`), else the row's place in the table (rows in
/// insertion order, one per step: inferred).
pub fn read_errors(db: &Path) -> rusqlite::Result<Vec<StepError>> {
    let c = crate::opencode::open(db)?;
    let cols: Vec<String> = c.prepare("PRAGMA table_info(steps)")?.query_map([], |r| r.get::<_, String>(1))?.collect::<rusqlite::Result<_>>()?;
    if !cols.iter().any(|n| n == "step_payload") {
        return Ok(Vec::new());
    }
    let idx = ["step_index", "idx", "step_idx", "step_number"].iter().find_map(|w| cols.iter().find(|n| n.eq_ignore_ascii_case(w))).cloned();
    let sql = match &idx {
        Some(col) => format!("SELECT \"{col}\", step_payload FROM steps ORDER BY \"{col}\" DESC LIMIT {MAX_ROWS}"),
        None => format!("SELECT (SELECT COUNT(*) FROM steps s WHERE s.rowid < steps.rowid), step_payload FROM steps ORDER BY rowid DESC LIMIT {MAX_ROWS}"),
    };
    let mut st = c.prepare(&sql)?;
    let rows = st.query_map([], |r| {
        let step: Option<i64> = r.get(0).ok();
        let payload = match r.get_ref(1)? {
            rusqlite::types::ValueRef::Blob(b) | rusqlite::types::ValueRef::Text(b) => decode_step(b),
            _ => None,
        };
        Ok(step.and_then(|s| u64::try_from(s).ok()).zip(payload))
    })?;
    let mut out: Vec<StepError> = Vec::new();
    for r in rows {
        if let Some((step, mut e)) = r? {
            e.step = step;
            out.push(e);
        }
    }
    out.reverse();
    Ok(out)
}

/// What the database's files look like now: a read is needed only when it
/// changed.
pub fn stamp(db: &Path) -> Option<Vec<(u64, Option<SystemTime>)>> {
    let one = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()));
    let main = one(db)?;
    let wal = one(Path::new(&format!("{}-wal", db.display())));
    Some(std::iter::once(main).chain(wal).collect())
}

/// What an error says, for the turn it ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classified {
    pub category: ErrorCategory,
    /// The provider's reason (`INDIVIDUAL_QUOTA_REACHED`), else its status
    /// word (`RESOURCE_EXHAUSTED`), else the HTTP status.
    pub code: Option<String>,
    /// The provider's own sentence (`Message: … , Status:`).
    pub provider_message: Option<String>,
    /// When a usage limit resets: the reason's `quotaResetTime` when it is
    /// a valid time.
    pub resets_at: Option<String>,
    /// Else its `quotaResetDelay`, in milliseconds.
    pub reset_delay_ms: Option<u64>,
    /// The reason, verbatim (`live.limit.limit_type`).
    pub reason: Option<String>,
}

/// The text between `start` and the first `end` after it.
fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let rest = &s[i..];
    Some(rest[..rest.find(end).unwrap_or(rest.len())].trim()).filter(|t| !t.is_empty())
}

/// `5184s`, `1.5s` → milliseconds.
fn duration_ms(s: &str) -> Option<u64> {
    let secs: f64 = s.trim().strip_suffix('s')?.parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then_some((secs * 1000.0) as u64)
}

/// Classifies an error by its text, HTTP status and `google.rpc` details: a
/// provider quota (`ErrorInfo.reason` `INDIVIDUAL_QUOTA_REACHED`, or the
/// words "individual quota reached", the marker agy's own transport looks
/// for) is a usage limit; any other 429 a rate limit; a 5xx the provider's.
pub fn classify(text: &str, code: Option<u64>, details: &[String]) -> Classified {
    let infos: Vec<Value> = details.iter().filter_map(|d| serde_json::from_str::<Value>(d).ok()).collect();
    let info = infos.iter().find(|v| v.get("reason").and_then(Value::as_str).is_some());
    let reason = info.and_then(|v| v.get("reason")).and_then(Value::as_str).map(str::to_owned);
    let meta = |k: &str| info.and_then(|v| v.pointer(&format!("/metadata/{k}"))).and_then(Value::as_str);
    let http = code.or_else(|| between(text, "Error ", ",").and_then(|n| n.parse().ok()));
    let status = between(text, "Status: ", ",").filter(|s| s.chars().all(|c| c.is_ascii_uppercase() || c == '_')).map(str::to_owned);
    let quota = reason.as_deref() == Some("INDIVIDUAL_QUOTA_REACHED") || text.to_lowercase().contains("individual quota reached");
    let category = match http {
        _ if quota => ErrorCategory::UsageLimit,
        Some(429) => ErrorCategory::RateLimit,
        Some(500..=599) => ErrorCategory::Provider,
        _ => ErrorCategory::Indeterminate,
    };
    let (resets_at, reset_delay_ms) = if quota {
        let at = meta("quotaResetTime").filter(|t| crate::agents::unix_ms_from_rfc3339(t).is_some()).map(str::to_owned);
        (at, meta("quotaResetDelay").and_then(duration_ms))
    } else {
        (None, None)
    };
    Classified {
        category,
        code: reason.clone().filter(|_| quota).or(status).or_else(|| http.map(|h| h.to_string())),
        provider_message: between(text, "Message: ", ", Status: ").map(str::to_owned),
        resets_at,
        reset_delay_ms,
        reason,
    }
}

/// A retry row of the transcript ("API error (attempt N): …"): N.
pub fn retry_attempt(text: &str) -> Option<u32> {
    let rest = text.strip_prefix("API error (attempt ")?;
    let n: String = rest.chars().take_while(char::is_ascii_digit).collect();
    rest[n.len()..].starts_with(')').then(|| n.parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(field: u64, wire: u64) -> Vec<u8> {
        enc(field << 3 | wire)
    }

    fn enc(mut v: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return out;
            }
            out.push(b | 0x80);
        }
    }

    fn msg(field: u64, body: &[u8]) -> Vec<u8> {
        let mut out = key(field, 2);
        out.extend(enc(body.len() as u64));
        out.extend(body);
        out
    }

    #[test]
    fn decodes_only_a_shown_error_and_skips_other_fields() {
        let mut details = msg(2, b"short");
        details.extend(msg(6, b"local-1"));
        details.extend(key(7, 0));
        details.extend(enc(503));
        details.extend(key(11, 5));
        details.extend([1, 2, 3, 4]);
        let mut em = msg(3, &details);
        em.extend(key(5, 0));
        em.push(1);
        let mut step = key(1, 1);
        step.extend([0; 8]);
        step.extend(msg(24, &em));
        let e = decode_step(&step).unwrap();
        assert_eq!((e.short_error.as_deref(), e.error_id.as_deref(), e.error_code), (Some("short"), Some("local-1"), Some(503)));
        // Not shown to the user: a retry's step.
        assert_eq!(decode_step(&msg(24, &msg(3, &details))), None);
        // Malformed: cut short.
        assert_eq!(decode_step(&step[..step.len() - 3]), None);
        assert_eq!(decode_step(&[0xff; 12]), None);
    }

    #[test]
    fn classifies_quota_rate_and_server_errors() {
        let q = classify(
            "Error 429, Message: Over quota., Status: RESOURCE_EXHAUSTED, Details: []",
            Some(429),
            &[r#"{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"INDIVIDUAL_QUOTA_REACHED","metadata":{"quotaResetTime":"2030-01-02T03:04:05Z","quotaResetDelay":"60s"}}"#.into()],
        );
        assert_eq!(q.category, ErrorCategory::UsageLimit);
        assert_eq!(q.resets_at.as_deref(), Some("2030-01-02T03:04:05Z"));
        assert_eq!(q.reset_delay_ms, Some(60_000));
        assert_eq!(q.provider_message.as_deref(), Some("Over quota."));
        assert_eq!(q.code.as_deref(), Some("INDIVIDUAL_QUOTA_REACHED"));
        let bad_time = classify("x", Some(429), &[r#"{"reason":"INDIVIDUAL_QUOTA_REACHED","metadata":{"quotaResetTime":"soon"}}"#.into()]);
        assert_eq!((bad_time.category, bad_time.resets_at), (ErrorCategory::UsageLimit, None));
        let words = classify("Error 429, Message: Individual quota reached. Resets in 1h., Status: RESOURCE_EXHAUSTED, Details: []", None, &[]);
        assert_eq!(words.category, ErrorCategory::UsageLimit);
        let rate = classify("Error 429, Message: Slow down., Status: RESOURCE_EXHAUSTED, Details: []", None, &[]);
        assert_eq!((rate.category, rate.code.as_deref()), (ErrorCategory::RateLimit, Some("RESOURCE_EXHAUSTED")));
        let down = classify("Error 503, Message: Down., Status: UNAVAILABLE, Details: []", Some(503), &[]);
        assert_eq!((down.category, down.code.as_deref()), (ErrorCategory::Provider, Some("UNAVAILABLE")));
    }

    #[test]
    fn retry_rows() {
        assert_eq!(retry_attempt("API error (attempt 3): Error 503, …"), Some(3));
        assert_eq!(retry_attempt("API error: x"), None);
        assert_eq!(retry_attempt("something else"), None);
    }
}
