//! The supported agents: reader, session lookup and binding proof per agent
//! kind. Callers above this crate pass the kind the backend detected and use
//! the [`AgentDef`] they get back; they never name an agent themselves.

use crate::binding::{self, Env, ProcessFacts, ProcessKey, Resolution, SessionRef};
use crate::follower::{Follower, FormatFactory};
use crate::input::{self, InputDef};
use crate::{agy, claude, codex, opencode, pi};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where an agent keeps its conversations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Store {
    /// One append-only session file per conversation (`locate` finds it).
    Files,
    /// opencode's SQLite database (`locate` finds the database that holds
    /// the session; the follower reads that session's rows).
    OpencodeDb,
}

pub struct AgentDef {
    /// Stable origin key.
    pub kind: &'static str,
    /// Display name.
    pub name: &'static str,
    pub factory: FormatFactory,
    pub store: Store,
    /// Proves the session of the agent process in a terminal.
    pub resolve: fn(&ProcessFacts, &Env) -> Resolution,
    /// Finds the session file of a session id (it may not exist yet).
    pub locate: fn(&str, &Env) -> Option<PathBuf>,
    /// How Yahui types into this agent's TUI; `None`: it cannot be sent to.
    pub input: Option<&'static InputDef>,
    /// Reads this agent's terminal screen (input box, menus, dialogs);
    /// `None`: Yahui cannot read it (sending is gated by the backend's
    /// status alone, and requests are not offered).
    pub screen: Option<crate::screen::Reader>,
    /// Reads the model and effort the agent shows in its status line
    /// (used where the record writes a change only later).
    pub status_line: Option<crate::screen::StatusLine>,
    /// Reads the messages the agent's screen shows as held while it works;
    /// `None` where held messages are not read from the screen (other
    /// agents take typed input into the running turn). The proof the
    /// steer and take-back gestures need; `live.queue` too unless
    /// [`AgentDef::queue_from_records`].
    pub queue: Option<crate::screen::QueueReader>,
    /// The record reader owns `live.queue` (Claude Code's queue
    /// operations): an empty record queue is the answer, and the screen's
    /// held rows never fill it.
    pub queue_from_records: bool,
    /// The slash commands, command files and settings choices.
    pub commands: Option<&'static crate::commands::CommandsDef>,
    /// How Yahui applies a model or effort (a typed command or the agent's
    /// own picker); `None`: the chips open the agent's picker in the terminal.
    pub switch: Option<&'static crate::commands::SwitchDef>,
    /// Herdr's command that installs its integration for this agent (the
    /// integration reports the agent's session to Herdr). Shown to the user
    /// as a remedy; Yahui never runs it.
    pub integration: Option<&'static str>,
    /// What the agent writes for its own process: its status, for a
    /// terminal whose backend reports none (an agent the backend did not
    /// recognise), and when the process started (tasks that began before
    /// it ended with the process before it, 03.03 §7.1). `None`: the agent
    /// writes no such record.
    pub process_record: Option<ProcessRecordReader>,
    /// A sub-agent's own records carry what its parent's records do not
    /// (Claude Code: the background shells a sub-agent starts, and whether
    /// it went on after an interim report), so the source reads them while
    /// its task is unfinished (03.03 §7.1). `false`: a child's records are
    /// read only while its own conversation is watched.
    pub child_records: bool,
    /// How Yahui starts it in a shell and reads its startup screens
    /// (`agent.launch`); `None`: Yahui does not start it.
    pub launch: Option<&'static crate::launch::LaunchDef>,
    /// How the agent names the session typed input reaches
    /// (`agent.verify_session`); `None`: Yahui cannot ask it.
    pub session_check: Option<&'static SessionCheck>,
}

/// The agent's own command that names its session on the screen, and how
/// its panel is read and closed.
pub struct SessionCheck {
    /// Typed into the empty input box as written, then the submit key.
    pub command: &'static str,
    /// The panel the command opens is shown (any of its tabs).
    pub panel: fn(&crate::screen::Screen) -> bool,
    /// The whole session id the panel shows, if it shows one.
    pub session: fn(&crate::screen::Screen) -> Option<String>,
    /// The key that moves to the panel's next tab, and how many presses
    /// reach the tab with the id from the one the panel opens on.
    pub next_tab: &'static str,
    pub tab_presses: usize,
    /// The key that closes the panel and gives the input box back.
    pub close: &'static str,
}

/// Codex 0.175's `/status`: the panel opens on Overview; Right twice is
/// its Session tab, whose "Session:" row is the thread id; Esc closes it
/// (observed in test sessions, idle and during a turn).
pub static CODEX_SESSION_CHECK: SessionCheck = SessionCheck {
    command: "/status",
    panel: crate::screen::codex::status_panel,
    session: crate::screen::codex::status_session,
    next_tab: "right",
    tab_presses: 2,
    close: "esc",
};

pub static AGENTS: &[AgentDef] = &[
    AgentDef {
        kind: claude::KIND,
        name: "Claude Code",
        factory: claude::factory,
        store: Store::Files,
        resolve: resolve_claude,
        locate: locate_claude,
        input: Some(&input::CLAUDE),
        // Written against Claude Code 2.1.332.
        screen: Some(crate::screen::claude::read),
        status_line: Some(crate::screen::claude::status_line),
        // Held messages above its box (observed on 2.1.332).
        queue: Some(crate::screen::claude::queue),
        queue_from_records: true,
        // Claude Code 2.1.332's menu and the official reference.
        commands: Some(&crate::commands::CLAUDE_COMMANDS),
        // Every typed switch saves the user's default: Yahui drives its
        // pickers and applies with `s` (this session only).
        switch: Some(&crate::commands::CLAUDE_SWITCH),
        integration: Some("herdr integration install claude"),
        process_record: Some(claude_process),
        // A sub-agent's background shells, and whether it went on after an
        // interim report, are only in its own file.
        child_records: true,
        launch: Some(&crate::launch::CLAUDE),
        session_check: None,
    },
    AgentDef {
        kind: codex::KIND,
        name: "Codex",
        factory: codex::factory,
        store: Store::Files,
        resolve: resolve_codex,
        locate: locate_codex,
        input: Some(&input::CODEX),
        screen: Some(crate::screen::codex::read),
        status_line: Some(crate::screen::codex::status_line),
        queue: None,
        queue_from_records: false,
        commands: Some(&crate::commands::CODEX_COMMANDS),
        switch: Some(&crate::commands::CODEX_SWITCH),
        integration: Some("herdr integration install codex"),
        process_record: None,
        child_records: false,
        launch: Some(&crate::launch::CODEX),
        session_check: Some(&CODEX_SESSION_CHECK),
    },
    AgentDef {
        kind: pi::KIND,
        name: "pi",
        factory: pi::factory,
        store: Store::Files,
        resolve: resolve_pi,
        locate: locate_pi,
        input: Some(&input::PI),
        screen: Some(crate::screen::pi::read_pi),
        status_line: Some(crate::screen::pi::status_line_pi),
        queue: None,
        queue_from_records: false,
        commands: Some(&crate::commands::PI_COMMANDS),
        switch: Some(&crate::commands::PI_SWITCH),
        integration: Some("herdr integration install pi"),
        process_record: None,
        child_records: false,
        launch: Some(&crate::launch::PI),
        session_check: None,
    },
    AgentDef {
        kind: pi::OMP_KIND,
        name: "oh-my-pi",
        factory: pi::factory,
        store: Store::Files,
        resolve: resolve_omp,
        locate: locate_omp,
        // omp is a pi fork with pi's input box and keys.
        input: Some(&input::OMP),
        screen: Some(crate::screen::pi::read_omp),
        status_line: Some(crate::screen::pi::status_line_omp),
        queue: None,
        queue_from_records: false,
        commands: Some(&crate::commands::OMP_COMMANDS),
        switch: Some(&crate::commands::OMP_SWITCH),
        integration: Some("herdr integration install omp"),
        process_record: None,
        child_records: false,
        launch: Some(&crate::launch::OMP),
        session_check: None,
    },
    AgentDef {
        kind: opencode::KIND,
        name: "opencode",
        factory: opencode::factory,
        store: Store::OpencodeDb,
        resolve: resolve_opencode,
        locate: locate_opencode,
        input: Some(&input::OPENCODE),
        // Written against opencode 2.4.2.
        screen: Some(crate::screen::opencode::read),
        status_line: Some(crate::screen::opencode::status_line),
        queue: None,
        queue_from_records: false,
        commands: Some(&crate::commands::OPENCODE_COMMANDS),
        // The variant is switched in opencode's picker (it remembers the
        // choice per model for later sessions too): no typed switch.
        switch: None,
        integration: Some("herdr integration install opencode"),
        process_record: None,
        child_records: false,
        launch: Some(&crate::launch::OPENCODE),
        session_check: None,
    },
    AgentDef {
        kind: agy::KIND,
        name: "Antigravity CLI",
        factory: agy::factory,
        store: Store::Files,
        resolve: resolve_agy,
        locate: locate_agy,
        input: Some(&input::AGY),
        // Written against agy 1.5.18.
        screen: Some(crate::screen::agy::read),
        status_line: Some(crate::screen::agy::status_line),
        queue: Some(crate::screen::agy::queue),
        queue_from_records: false,
        commands: Some(&crate::commands::AGY_COMMANDS),
        // `/model` and `/effort` save the user's choice for later sessions
        // (agy's reference): Yahui drives them, and says so (`scope`).
        switch: Some(&crate::commands::AGY_SWITCH),
        integration: Some("herdr integration install antigravity-cli"),
        process_record: None,
        child_records: false,
        launch: Some(&crate::launch::AGY),
        session_check: None,
    },
];

/// The follower of a conversation of agent `def`: its session file, or the
/// session `session` in opencode's database at `path`.
pub fn follower(def: &AgentDef, path: &Path, session: &str, base: String) -> Follower {
    match def.store {
        Store::Files => Follower::with_base(path, def.factory, base),
        Store::OpencodeDb => Follower::opencode(path, session, def.factory, base),
    }
}

/// Whether a proof shows which session takes typed input now. A proof from
/// what the agent wrote (`session_file`: pi / omp files, `session_db`:
/// opencode's database) cannot show an in-terminal switch before the new
/// session is written, so such a binding is read-only.
pub fn proof_verified(proof: &str) -> bool {
    !matches!(proof, "session_file" | "session_db")
}

/// The agent of a kind the backend names (`claude-code` is Claude).
pub fn find(kind: &str) -> Option<&'static AgentDef> {
    let k = kind.to_ascii_lowercase();
    let k = match k.as_str() {
        "claude-code" => "claude",
        "oh-my-pi" => "omp",
        // Herdr's id for Antigravity CLI is `agy` (aliases in its manifest).
        "antigravity" | "antigravity-cli" | "antigravity_cli" => "agy",
        other => other,
    };
    AGENTS.iter().find(|a| a.kind == k)
}

pub fn rfc3339_from_unix(secs: i64) -> String {
    // Civil-from-days (Howard Hinnant), UTC.
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Milliseconds since the epoch → RFC 3339 UTC (with `.mmm` when not whole).
pub fn rfc3339_from_unix_ms(ms: i64) -> String {
    let base = rfc3339_from_unix(ms.div_euclid(1000));
    match ms.rem_euclid(1000) {
        0 => base,
        frac => format!("{}.{frac:03}Z", base.trim_end_matches('Z')),
    }
}

/// RFC 3339 (`YYYY-MM-DDTHH:MM:SS[.f][Z|±HH:MM]`) → milliseconds since the epoch.
pub fn unix_ms_from_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hh, mm, ss) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let mut rest = &s[19..];
    let mut frac_ms = 0;
    if let Some(f) = rest.strip_prefix('.') {
        let n = f.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        let digits = &f[..n];
        frac_ms = format!("{:0<3}", &digits[..n.min(3)]).parse::<i64>().ok()?;
        rest = &f[n..];
    }
    let offset_s = match rest {
        "Z" | "z" | "" => 0,
        o if o.len() == 6 && (o.starts_with('+') || o.starts_with('-')) && &o[3..4] == ":" => {
            let v = o[1..3].parse::<i64>().ok()? * 3600 + o[4..6].parse::<i64>().ok()? * 60;
            if o.starts_with('-') { -v } else { v }
        }
        _ => return None,
    };
    // Days from civil (Howard Hinnant).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((days * 86_400 + hh * 3600 + mm * 60 + ss - offset_s) * 1000 + frac_ms)
}

/// `at` plus `ms` milliseconds, as RFC 3339 UTC.
pub fn rfc3339_plus_ms(at: &str, ms: u64) -> Option<String> {
    Some(rfc3339_from_unix_ms(unix_ms_from_rfc3339(at)?.checked_add(i64::try_from(ms).ok()?)?))
}

/// This machine's offset from UTC, in seconds, at `unix` (its local time
/// zone: the one an agent running here writes its clock times in).
pub fn local_offset_secs(unix: i64) -> i64 {
    let t = unix as libc::time_t;
    // SAFETY: `localtime_r` writes only into `tm`; a zeroed `tm` is valid.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return 0;
    }
    tm.tm_gmtoff as i64
}

/// The first clock time in `text`, as (hour 0–23, minute): "4:30pm",
/// "4pm", "4:30 PM" or "16:30". Other numbers ("5-hour", "95%", "10:00:01")
/// are not times.
pub fn clock_time_in(text: &str) -> Option<(u32, u32)> {
    let b = text.as_bytes();
    let digits = |from: usize| b.get(from..).map_or(0, |s| s.iter().take_while(|c| c.is_ascii_digit()).count());
    let mut i = 0;
    while i < b.len() {
        let n = digits(i);
        if n == 0 {
            i += 1;
            continue;
        }
        let joined = i > 0 && (b[i - 1].is_ascii_alphanumeric() || matches!(b[i - 1], b':' | b'.' | b'/' | b'-'));
        if n <= 2 && !joined {
            let h: u32 = text[i..i + n].parse().ok()?;
            let mut k = i + n;
            let mut minute = None;
            if b.get(k) == Some(&b':') && digits(k + 1) == 2 {
                minute = text[k + 1..k + 3].parse::<u32>().ok();
                k += 3;
            }
            let rest = text[k..].trim_start_matches(' ');
            let pm = match rest.get(..2).map(str::to_ascii_lowercase).as_deref() {
                Some("am") => Some(false),
                Some("pm") => Some(true),
                _ => None,
            };
            let ends = |s: &str| !s.starts_with(|c: char| c.is_ascii_alphanumeric() || c == ':');
            match (pm, minute) {
                (Some(pm), m) if (1..=12).contains(&h) && m.unwrap_or(0) < 60 && ends(&rest[2..]) => {
                    return Some((h % 12 + if pm { 12 } else { 0 }, m.unwrap_or(0)));
                }
                (None, Some(m)) if h < 24 && m < 60 && ends(&text[k..]) => return Some((h, m)),
                _ => {}
            }
        }
        i += n;
    }
    None
}

/// The first time after `after` (RFC 3339) at which this machine's clock
/// reads `hour:minute`, as RFC 3339 UTC: a clock time an agent wrote
/// without a date.
pub fn next_local_clock(after: &str, hour: u32, minute: u32) -> Option<String> {
    let t0 = unix_ms_from_rfc3339(after)?.div_euclid(1000);
    let local = t0 + local_offset_secs(t0);
    let mut target = local.div_euclid(86_400) * 86_400 + i64::from(hour * 3600 + minute * 60);
    if target <= local {
        target += 86_400;
    }
    // The offset at the target itself (daylight saving may change between).
    let guess = target - local_offset_secs(t0);
    Some(rfc3339_from_unix(target - local_offset_secs(guess)))
}

fn valid_uuid(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// A session reported through the backend, when it names this agent.
fn reported(facts: &ProcessFacts, kinds: &[&str], agent: &'static str, env: &Env, locate: fn(&str, &Env) -> Option<PathBuf>) -> Option<(SessionRef, ProcessKey)> {
    let r = facts.reported.as_ref()?;
    if !kinds.contains(&r.agent.as_str()) {
        return None;
    }
    let (id, path) = match r.kind.as_str() {
        "path" => {
            let p = PathBuf::from(&r.value);
            let id = p.file_stem()?.to_string_lossy().rsplit('_').next()?.to_owned();
            (id, Some(p).filter(|p| p.exists()))
        }
        _ => (r.value.clone(), locate(&r.value, env)),
    };
    // The process: the nearest candidate below the root that is not the
    // root shell itself (or the root, for a backend whose root is the
    // program).
    let cands = binding::candidates(facts);
    let proc = cands
        .iter()
        .find(|(_, d)| *d > 0)
        .or_else(|| cands.first())
        .map(|(p, _)| p.key())?;
    Some((SessionRef { agent, session_id: id, path }, proc))
}

// ---------------------------------------------------------------------
// Claude Code: the per-process record `<config>/sessions/<pid>.json`.

fn resolve_claude(facts: &ProcessFacts, env: &Env) -> Resolution {
    let dir = env.claude().join("sessions");
    let mut found: Vec<(u32, ProcessKey, String)> = Vec::new();
    for (p, depth) in binding::candidates(facts) {
        let Some(v) = binding::read_small_json(&dir.join(format!("{}.json", p.pid)), 64 * 1024) else {
            continue;
        };
        let pid_ok = v.get("pid").and_then(Value::as_u64) == Some(p.pid as u64);
        let interactive = v.get("kind").and_then(Value::as_str).is_none_or(|k| k == "interactive");
        let start_ok = v.get("procStart").and_then(Value::as_str).map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")) == Some(p.start.clone());
        let domain_ok = match v.get("pidDomain").and_then(Value::as_str) {
            Some(d) => binding::pid_domain(p.pid).as_deref() == Some(d),
            None => true,
        };
        let Some(sid) = v.get("sessionId").and_then(Value::as_str).filter(|s| valid_uuid(s)) else {
            continue;
        };
        if pid_ok && interactive && start_ok && domain_ok {
            found.push((depth, p.key(), sid.to_owned()));
        }
    }
    // The nearest session-naming process is the pane's agent; two at the
    // same depth are ambiguous.
    found.sort_by_key(|(d, _, _)| *d);
    match found.as_slice() {
        [] => match reported(facts, &["claude", "claude-code"], claude::KIND, env, locate_claude) {
            Some((session, process)) => Resolution::Bound { process, session, proof: "reported", others: Vec::new() },
            None if facts.root_pid.is_none() => Resolution::Unavailable("no_process"),
            None => Resolution::Unavailable("identity_unproven"),
        },
        [(d0, k, s), rest @ ..] => {
            if rest.iter().any(|(d, k2, s2)| d == d0 && (k2 != k || s2 != s)) {
                return Resolution::Unavailable("identity_ambiguous");
            }
            Resolution::Bound {
                process: k.clone(),
                session: SessionRef { agent: claude::KIND, session_id: s.clone(), path: locate_claude(s, env) },
                proof: "process_record",
                others: Vec::new(),
            }
        }
    }
}

/// What an agent wrote for its own process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessRecord {
    /// Its status (`idle`, `working`, `blocked`): `None` when none is
    /// written, `Err` with [`status_word`] for a value not mapped.
    pub status: Option<Result<&'static str, String>>,
    /// When the process started (Unix ms).
    pub started_at: Option<i64>,
    /// Since when (Unix ms) the process says no background shell of it runs,
    /// the main session's or a sub-agent's: none while one may run, or while
    /// it does not say.
    pub no_shell_since: Option<i64>,
}

/// Reads what an agent wrote for its process: `None` when there is no
/// record of this process.
pub type ProcessRecordReader = fn(&ProcessKey, &Env) -> Option<ProcessRecord>;

/// Claude Code's per-process record, read only when it is this process's
/// (pid and start time): its own status (`status`: observed `busy` while
/// the main session or a sub-agent runs a turn, `waiting` while a dialog
/// asks, 2.1.332; `shell` while nothing runs a turn and a background shell
/// is alive, the main session's or a sub-agent's, and `idle` while neither,
/// 2.1.337; other values are not known: no status; none yet for a new
/// process's first 60–110 ms, 2.1.337: no status), `statusUpdatedAt`
/// (Unix ms, new with every `status` written) and `startedAt` (Unix ms).
/// `idle` is taken to say no background shell has run since
/// `statusUpdatedAt` (inferred; one `idle` of 101 ms with a shell alive was
/// seen, at a background job's process start, too short for two reads).
fn claude_process(p: &ProcessKey, env: &Env) -> Option<ProcessRecord> {
    let v = binding::read_small_json(&env.claude().join("sessions").join(format!("{}.json", p.pid)), 64 * 1024)?;
    let start = v.get("procStart").and_then(Value::as_str).map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))?;
    if v.get("pid").and_then(Value::as_u64) != Some(p.pid as u64) || start != p.start {
        return None;
    }
    let word = v.get("status").map(|s| s.as_str());
    let status = word.map(|s| match s {
        Some("idle" | "shell") => Ok("idle"),
        Some("busy") => Ok("working"),
        Some("waiting") => Ok("blocked"),
        Some(other) => Err(status_word(other)),
        None => Err(status_word("")),
    });
    let no_shell_since = match word {
        Some(Some("idle")) => v.get("statusUpdatedAt").and_then(Value::as_i64),
        _ => None,
    };
    Some(ProcessRecord { status, started_at: v.get("startedAt").and_then(Value::as_i64), no_shell_since })
}

/// An unmapped status value as it may be logged: the value when it is a
/// short lowercase word (`a-z`, `_`, `-`, at most 24 characters), else
/// `unrecognised` (no free text from the agent's files in a log).
pub fn status_word(v: &str) -> String {
    if !v.is_empty() && v.len() <= 24 && v.bytes().all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'-') {
        v.to_owned()
    } else {
        "unrecognised".to_owned()
    }
}

fn locate_claude(id: &str, env: &Env) -> Option<PathBuf> {
    let projects = env.claude().join("projects");
    let name = format!("{id}.jsonl");
    let rd = std::fs::read_dir(&projects).ok()?;
    for e in rd.flatten().take(4096) {
        let p = e.path().join(&name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

// ---------------------------------------------------------------------
// Codex: the rollout the process holds open for writing; before the first
// prompt, the writer lock of the thread.

/// What a Codex rollout's first record says about its thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodexThread {
    /// `session_meta` with a string `source` and no parent: a main thread
    /// (Codex 0.170 also writes `thread_source: "user"`).
    TopLevel,
    /// A sub-agent's (`source.subagent`, `parent_thread_id`,
    /// `thread_source: "subagent"`).
    SubAgent,
}

fn codex_thread(path: &Path) -> Option<(String, CodexThread)> {
    use std::io::BufRead;
    let f = std::fs::File::open(path).ok()?;
    let mut line = Vec::new();
    std::io::Read::take(std::io::BufReader::new(f), 1024 * 1024).read_until(b'\n', &mut line).ok()?;
    let v: Value = serde_json::from_slice(&line).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }
    let p = v.get("payload")?;
    let id = p.get("id").and_then(Value::as_str).filter(|s| valid_uuid(s))?;
    let sub = !p.get("source").is_some_and(Value::is_string)
        || p.get("parent_thread_id").is_some_and(|x| !x.is_null() && x != "")
        || p.get("thread_source").and_then(Value::as_str) == Some("subagent");
    Some((id.to_owned(), if sub { CodexThread::SubAgent } else { CodexThread::TopLevel }))
}

fn resolve_codex(facts: &ProcessFacts, env: &Env) -> Resolution {
    let root = env.codex();
    let locks = root.join("thread-writer-locks");
    let mut best: Option<u32> = None;
    let mut rollouts: Vec<(ProcessKey, String, PathBuf)> = Vec::new();
    let mut held_locks: Vec<(ProcessKey, String)> = Vec::new();
    let mut agent_proc: Option<ProcessKey> = None;
    for (p, depth) in binding::candidates(facts) {
        if best.is_some_and(|b| depth > b) {
            break;
        }
        let files = binding::open_files(p.pid);
        let mut named = false;
        for (path, writable) in files.iter().take(512) {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if *writable && name.starts_with("rollout-") && name.ends_with(".jsonl") && path.starts_with(&root) {
                match codex_thread(path) {
                    Some((id, CodexThread::TopLevel)) => {
                        rollouts.push((p.key(), id, path.clone()));
                        named = true;
                    }
                    // A sub-agent's rollout names the process too.
                    Some((_, CodexThread::SubAgent)) => named = true,
                    None => {}
                }
            }
            if path.starts_with(&locks) && name.ends_with(".lock") {
                let id = name.trim_end_matches(".lock").to_owned();
                if valid_uuid(&id) {
                    held_locks.push((p.key(), id));
                    named = true;
                }
            }
        }
        if named {
            best = Some(depth);
            agent_proc.get_or_insert(p.key());
        }
    }
    // Every main thread the process holds: rollouts open for writing
    // (classified by their first record) and writer locks (classified by
    // their rollout when it exists; a lock without one cannot be placed
    // yet). Sub-agent threads never count. Codex keeps the launch thread
    // held after `/new`, `/clear` or a fork (observed on 0.170.0),
    // so several can be held; the newest is `session`, the rest `others`
    // (`Resolution::moved_from` decides against the bound one).
    let mut threads: Vec<(ProcessKey, String, Option<PathBuf>, bool)> = Vec::new();
    for (k, id, path) in &rollouts {
        threads.push((k.clone(), id.clone(), Some(path.clone()), true));
    }
    for (k, id) in &held_locks {
        if threads.iter().any(|t| &t.1 == id) {
            continue;
        }
        match locate_codex(id, env).and_then(|p| codex_thread(&p).map(|t| (p, t))) {
            Some((_, (_, CodexThread::SubAgent))) => {}
            Some((p, (_, CodexThread::TopLevel))) => threads.push((k.clone(), id.clone(), Some(p), true)),
            None => threads.push((k.clone(), id.clone(), None, false)),
        }
    }
    threads.sort_by(|a, b| a.1.cmp(&b.1));
    threads.dedup_by(|a, b| a.1 == b.1);
    if let Some(i) = threads.iter().rposition(|t| t.3).or_else(|| (!threads.is_empty()).then(|| threads.len() - 1)) {
        let (k, id, path, _) = threads[i].clone();
        if threads.iter().any(|t| t.0 != k) {
            return Resolution::Unavailable("identity_ambiguous");
        }
        let proof = if path.as_ref().is_some_and(|p| rollouts.iter().any(|r| &r.2 == p)) { "open_rollout" } else { "writer_lock" };
        let others = threads
            .iter()
            .filter(|t| t.1 != id)
            .map(|t| binding::OtherThread { session_id: t.1.clone(), top_level: t.3 })
            .collect();
        let path = path.or_else(|| locate_codex(&id, env));
        return Resolution::Bound { process: k, session: SessionRef { agent: codex::KIND, session_id: id, path }, proof, others };
    }
    match reported(facts, &["codex"], codex::KIND, env, locate_codex) {
        Some((session, process)) => Resolution::Bound { process, session, proof: "reported", others: Vec::new() },
        None => match binding::candidates(facts).into_iter().find(|(_, d)| *d > 0) {
            // The agent runs but holds no thread yet.
            Some((p, _)) if facts.agent.is_some() => Resolution::NotStarted { process: p.key() },
            _ => Resolution::Unavailable("identity_unproven"),
        },
    }
}

fn locate_codex(id: &str, env: &Env) -> Option<PathBuf> {
    let suffix = format!("-{id}.jsonl");
    binding::find_file(&env.codex().join("sessions"), 3, &|n| n.starts_with("rollout-") && n.ends_with(&suffix))
}

// ---------------------------------------------------------------------
// pi / omp: the session the agent reports through the backend (Herdr's
// integration) when there is one; otherwise the evidence of what the agent
// wrote (`session_files`).

fn resolve_pi(facts: &ProcessFacts, env: &Env) -> Resolution {
    match reported(facts, &["pi"], pi::KIND, env, locate_pi) {
        Some((session, process)) => Resolution::Bound { process, session, proof: "reported", others: Vec::new() },
        None => session_files(facts, &PI_FILES, &pi_sessions(env), &env.home, pi::KIND),
    }
}

fn resolve_omp(facts: &ProcessFacts, env: &Env) -> Resolution {
    match reported(facts, &["omp"], pi::OMP_KIND, env, locate_omp) {
        Some((session, process)) => Resolution::Bound { process, session, proof: "reported", others: Vec::new() },
        None => session_files(facts, &OMP_FILES, &env.home.join(".omp/agent/sessions"), &env.home, pi::OMP_KIND),
    }
}

/// How a pi-family agent names its processes and session folders.
pub struct SessionFiles {
    /// argv[0] basenames of the agent's process (Herdr's own detection
    /// uses the same: pi runs as `node` with argv0 `pi`).
    pub argv0: &'static [&'static str],
    /// The session folder names a working directory can have under the
    /// agent's sessions root (pi `session-format.md`, omp `session.md`;
    /// both observed).
    pub folders: fn(&Path, &Path) -> Vec<String>,
}

pub static PI_FILES: SessionFiles = SessionFiles { argv0: &["pi"], folders: pi_folders };
pub static OMP_FILES: SessionFiles = SessionFiles { argv0: &["omp"], folders: omp_folders };

fn enc(p: &str) -> String {
    p.trim_start_matches('/').replace(['/', '\\', ':'], "-")
}

/// pi: `--<cwd without the leading separator, separators to ->--`.
fn pi_folders(cwd: &Path, _home: &Path) -> Vec<String> {
    vec![format!("--{}--", enc(&cwd.to_string_lossy()))]
}

/// omp: `-<relative>` under the home, `-tmp-<relative>` under the temporary
/// folder, else pi's form.
fn omp_folders(cwd: &Path, home: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rel) = cwd.strip_prefix(home) {
        out.push(format!("-{}", enc(&rel.to_string_lossy())));
    }
    for tmp in ["/tmp", "/private/tmp"] {
        if let Ok(rel) = cwd.strip_prefix(tmp) {
            out.push(format!("-tmp-{}", enc(&rel.to_string_lossy())));
        }
    }
    out.push(format!("--{}--", enc(&cwd.to_string_lossy())));
    out
}

fn pi_sessions(env: &Env) -> PathBuf {
    std::env::var_os("PI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| env.home.join(".pi/agent"))
        .join("sessions")
}

/// Seconds a session file must have been written after the process's
/// start (whole seconds on macOS) to count as written by that process.
pub const AFTER_START_SECS: i64 = 2;

/// The evidence proof of pi-family agents without Herdr's integration
/// (pi 1.6.1 and omp 18.22.2 hold no session file open; each writes
/// `<sessions>/<folder of its cwd>/<time>_<id>.jsonl` with the header
/// `{"type":"session","id","timestamp","cwd"}` from its first prompt on).
/// A session is proved when, at once:
/// - exactly one process of the terminal has the agent's argv0;
/// - no other process on the machine with that argv0 has the same working
///   directory (it could be writing the same folder);
/// - exactly one session file of that folder whose header names that cwd
///   was modified at least [`AFTER_START_SECS`] after the process started.
///
/// No such file yet → `awaiting_first_prompt`; several files, several
/// processes → `identity_ambiguous`. Proof name `session_file`.
pub fn session_files(facts: &ProcessFacts, def: &SessionFiles, root: &Path, home: &Path, agent: &'static str) -> Resolution {
    if facts.root_pid.is_none() {
        return Resolution::Unavailable("no_process");
    }
    let procs: Vec<binding::Proc> = binding::candidates(facts)
        .into_iter()
        .filter(|(p, _)| facts.argv0(p.pid).is_some_and(|a| def.argv0.contains(&a.as_str())))
        .map(|(p, _)| p)
        .collect();
    let p = match procs.as_slice() {
        [] => return Resolution::Unavailable("identity_unproven"),
        [p] => p.clone(),
        _ => return Resolution::Unavailable("identity_ambiguous"),
    };
    let (Some(cwd), Some(start)) = (facts.cwd(p.pid), binding::start_unix(&p)) else {
        return Resolution::Unavailable("identity_unproven");
    };
    let shared = binding::pids_named(def.argv0)
        .into_iter()
        .filter(|o| *o != p.pid)
        .take(16)
        .any(|o| binding::cwd_of(o).is_some_and(|c| c == cwd));
    if shared {
        return Resolution::Unavailable("identity_ambiguous");
    }
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for folder in (def.folders)(&cwd, home) {
        let Ok(rd) = std::fs::read_dir(root.join(&folder)) else { continue };
        for e in rd.flatten().take(4096) {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let mtime = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            if !mtime.is_some_and(|m| m.as_secs() as i64 >= start + AFTER_START_SECS) {
                continue;
            }
            if let Some(id) = session_header(&path, &cwd) {
                if !found.iter().any(|(i, _)| *i == id) {
                    found.push((id, path));
                }
            }
        }
    }
    match found.as_slice() {
        [] => Resolution::Unavailable("awaiting_first_prompt"),
        [(id, path)] => Resolution::Bound {
            process: p.key(),
            session: SessionRef { agent, session_id: id.clone(), path: Some(path.clone()) },
            proof: "session_file",
            others: Vec::new(),
        },
        _ => Resolution::Unavailable("identity_ambiguous"),
    }
}

/// The session id of a pi-family session file whose header names `cwd`.
/// omp 18.22 writes a title slot (`{"type":"title",…}`, rewritten in
/// place) before the header: the header is the first `session` record of
/// the first two lines.
fn session_header(path: &Path, cwd: &Path) -> Option<String> {
    use std::io::BufRead;
    let f = std::fs::File::open(path).ok()?;
    let mut r = std::io::Read::take(std::io::BufReader::new(f), 64 * 1024);
    let mut v = Value::Null;
    for _ in 0..2 {
        let mut line = Vec::new();
        if r.read_until(b'\n', &mut line).ok()? == 0 {
            return None;
        }
        let x: Value = serde_json::from_slice(&line).ok()?;
        if x.get("type").and_then(Value::as_str) == Some("session") {
            v = x;
            break;
        }
    }
    if v.is_null() {
        return None;
    }
    if Path::new(v.get("cwd").and_then(Value::as_str)?) != cwd {
        return None;
    }
    v.get("id").and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 128).map(str::to_owned)
}

// ---------------------------------------------------------------------
// opencode: the session Herdr's integration reports (its TUI plugin names
// the selected session from the first prompt on); otherwise the evidence
// of what opencode wrote to its database.

fn locate_opencode(id: &str, env: &Env) -> Option<PathBuf> {
    let db = opencode::db_path(&env.home);
    opencode::has_session(&db, id).then_some(db)
}

fn resolve_opencode(facts: &ProcessFacts, env: &Env) -> Resolution {
    match reported(facts, &["opencode"], opencode::KIND, env, locate_opencode) {
        Some((session, process)) => {
            // The process is the TUI (argv0 `opencode`), not its private
            // server below it.
            let tui = binding::candidates(facts).into_iter().find(|(p, _)| facts.argv0(p.pid).is_some_and(|a| a == "opencode")).map(|(p, _)| p.key());
            Resolution::Bound { process: tui.unwrap_or(process), session, proof: "reported", others: Vec::new() }
        }
        None => opencode_db(facts, &opencode::db_path(&env.home)),
    }
}

/// The evidence proof of opencode without Herdr's integration (opencode
/// 2.4.2, observed: the TUI holds no session file open — a
/// standalone TUI's private server holds the database, a TUI of the
/// background service holds nothing — and a session's row is created at
/// its first prompt with the working directory as `directory`). A session
/// is proved when, at once:
/// - exactly one process of the terminal has argv0 `opencode` (the TUI;
///   its servers run as `opencode.exe serve …`);
/// - no other `opencode` process on the machine has the same working
///   directory (it could write sessions of the same directory);
/// - exactly one root session (not a sub-agent's, not archived) of that
///   directory was updated at least [`AFTER_START_SECS`] after the process
///   started.
///
/// None yet → `awaiting_first_prompt`; several (`/new` then a prompt, a
/// fork, a session resumed from the picker) → `identity_ambiguous`. Proof
/// name `session_db`: read-only, as pi's `session_file`.
pub fn opencode_db(facts: &ProcessFacts, db: &Path) -> Resolution {
    if facts.root_pid.is_none() {
        return Resolution::Unavailable("no_process");
    }
    let procs: Vec<binding::Proc> = binding::candidates(facts)
        .into_iter()
        .filter(|(p, _)| facts.argv0(p.pid).is_some_and(|a| a == "opencode"))
        .map(|(p, _)| p)
        .collect();
    let p = match procs.as_slice() {
        [] => return Resolution::Unavailable("identity_unproven"),
        [p] => p.clone(),
        _ => return Resolution::Unavailable("identity_ambiguous"),
    };
    let (Some(cwd), Some(start)) = (facts.cwd(p.pid), binding::start_unix(&p)) else {
        return Resolution::Unavailable("identity_unproven");
    };
    let shared = binding::pids_named(&["opencode"])
        .into_iter()
        .filter(|o| *o != p.pid)
        .take(16)
        .any(|o| binding::cwd_of(o).is_some_and(|c| c == cwd));
    if shared {
        return Resolution::Unavailable("identity_ambiguous");
    }
    if !db.exists() {
        return Resolution::Unavailable("awaiting_first_prompt");
    }
    let rows = match opencode::sessions_of(db, &cwd, (start + AFTER_START_SECS) * 1000) {
        Ok(r) => r,
        Err(_) => return Resolution::Unavailable("identity_unproven"),
    };
    match rows.as_slice() {
        [] => Resolution::Unavailable("awaiting_first_prompt"),
        [s] => Resolution::Bound {
            process: p.key(),
            session: SessionRef { agent: opencode::KIND, session_id: s.id.clone(), path: Some(db.to_path_buf()) },
            proof: "session_db",
            others: Vec::new(),
        },
        _ => Resolution::Unavailable("identity_ambiguous"),
    }
}

// ---------------------------------------------------------------------
// Antigravity CLI: the presence lock the agy process holds for the
// conversation it shows; otherwise the session Herdr's integration reports
// (its PreInvocation hook, from the first prompt on).

fn locate_agy(id: &str, env: &Env) -> Option<PathBuf> {
    agy::valid_uuid(id).then(|| agy::transcript_path(&env.home, id))
}

fn resolve_agy(facts: &ProcessFacts, env: &Env) -> Resolution {
    presence_lock(facts, &agy::app_dir(&env.home).join("presence"), &env.home).unwrap_or_else(|| match reported(facts, &["agy", "antigravity", "antigravity-cli"], agy::KIND, env, locate_agy) {
        Some((session, process)) => Resolution::Bound { process, session, proof: "reported", others: Vec::new() },
        None => match binding::candidates(facts).into_iter().find(|(p, _)| facts.argv0(p.pid).is_some_and(|a| a == "agy")) {
            // agy runs but holds no lock (yet): it takes one while it starts.
            Some((p, _)) => Resolution::NotStarted { process: p.key() },
            None if facts.root_pid.is_none() => Resolution::Unavailable("no_process"),
            None => Resolution::Unavailable("identity_unproven"),
        },
    })
}

/// The evidence proof of agy (1.5.18, observed): the agy process
/// (argv0 `agy`) holds `presence/<conversation>.lock` open for the
/// conversation it shows, from its start (before the first prompt) on, and
/// moves it at once on `/new`, `/fork` and `/resume`; the file stays behind
/// when the process ends, so only a held lock counts. Exactly one lock held
/// by the nearest agy process proves the session it types into now (proof
/// `presence_lock`, sendable). Several agy processes in the terminal or
/// several locks held → `identity_ambiguous`. `None`: no agy process holds
/// a lock (lsof found nothing).
pub fn presence_lock(facts: &ProcessFacts, presence: &Path, home: &Path) -> Option<Resolution> {
    let procs: Vec<binding::Proc> = binding::candidates(facts).into_iter().filter(|(p, _)| facts.argv0(p.pid).is_some_and(|a| a == "agy")).map(|(p, _)| p).collect();
    let p = match procs.as_slice() {
        [] => return None,
        [p] => p.clone(),
        _ => return Some(Resolution::Unavailable("identity_ambiguous")),
    };
    let mut ids: Vec<String> = binding::open_files(p.pid).iter().take(1024).filter_map(|(path, _)| agy::lock_id(path, presence)).collect();
    ids.sort();
    ids.dedup();
    match ids.as_slice() {
        [] => None,
        [id] => Some(Resolution::Bound {
            process: p.key(),
            session: SessionRef { agent: agy::KIND, session_id: id.clone(), path: Some(agy::transcript_path(home, id)) },
            proof: "presence_lock",
            others: Vec::new(),
        }),
        _ => Some(Resolution::Unavailable("identity_ambiguous")),
    }
}

// ---------------------------------------------------------------------
// Agents the backend did not name.

/// Identifies an agent the backend did not name from what the agent writes
/// for its own process (chat wherever it can be proved, whatever the
/// process is called): Claude Code's
/// `<config>/sessions/<pid>.json` (the same proof as for a named one:
/// pid, start time, PID domain), and with `deep` a Codex rollout or writer
/// lock held by a process of the terminal. Only a proved session
/// identifies; pi-family agents are not identified this way (nothing they
/// write names their process). Cost: one record read per candidate;
/// `deep` adds one open-files listing per candidate.
pub fn identify(facts: &ProcessFacts, env: &Env, deep: bool) -> Option<(&'static AgentDef, Resolution)> {
    let claude = find(claude::KIND)?;
    let mut f = facts.clone();
    f.agent = None;
    f.reported = None;
    let r = (claude.resolve)(&f, env);
    if matches!(r, Resolution::Bound { proof: "process_record", .. }) {
        return Some((claude, r));
    }
    if deep {
        let codex = find(codex::KIND)?;
        let r = (codex.resolve)(&f, env);
        if matches!(r, Resolution::Bound { .. }) {
            return Some((codex, r));
        }
    }
    None
}

/// What the user can do about an unproved session: `(kind, command)` in the
/// order to try. `install_integration` carries Herdr's command for the
/// agent (Yahui never runs it and never edits the agent's configuration).
pub fn remedies(def: &AgentDef, reason: &str) -> Vec<(&'static str, Option<&'static str>)> {
    let integration = def.integration.map(|c| ("install_integration", Some(c)));
    match reason {
        "awaiting_first_prompt" if def.session_check.is_some() => vec![("verify_session", None)],
        "awaiting_first_prompt" => std::iter::once(("first_prompt", None)).chain(integration).collect(),
        "identity_ambiguous" | "identity_unproven" => integration.into_iter().collect(),
        _ => Vec::new(),
    }
}

fn locate_in(dir: &Path, id: &str) -> Option<PathBuf> {
    let suffix = format!("_{id}.jsonl");
    binding::find_file(dir, 1, &|n| n.ends_with(&suffix))
}

fn locate_pi(id: &str, env: &Env) -> Option<PathBuf> {
    locate_in(&pi_sessions(env), id)
}

fn locate_omp(id: &str, env: &Env) -> Option<PathBuf> {
    locate_in(&env.home.join(".omp/agent/sessions"), id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_seconds_format() {
        assert_eq!(rfc3339_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_from_unix(1_700_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn rfc3339_round_trip_and_offsets() {
        assert_eq!(unix_ms_from_rfc3339("2023-11-14T22:13:20Z"), Some(1_700_000_000_000));
        assert_eq!(unix_ms_from_rfc3339("2023-11-14T22:13:20.5Z"), Some(1_700_000_000_500));
        assert_eq!(unix_ms_from_rfc3339("2023-11-15T00:13:20.250+02:00"), Some(1_700_000_000_250));
        assert_eq!(unix_ms_from_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_ms_from_rfc3339("2024-02-29T12:00:00Z").map(rfc3339_from_unix_ms).as_deref(), Some("2024-02-29T12:00:00Z"));
        assert_eq!(unix_ms_from_rfc3339("not a time"), None);
        assert_eq!(rfc3339_plus_ms("2026-01-01T00:00:00.000Z", 2500).as_deref(), Some("2026-01-01T00:00:02.500Z"));
    }

    #[test]
    fn clock_times_in_words() {
        assert_eq!(clock_time_in("back at 4:30pm (Area/City)"), Some((16, 30)));
        assert_eq!(clock_time_in("back at 4pm"), Some((16, 0)));
        assert_eq!(clock_time_in("at 12:05 AM tomorrow"), Some((0, 5)));
        assert_eq!(clock_time_in("12pm"), Some((12, 0)));
        assert_eq!(clock_time_in("the 5-hour window, 95% used; next at 16:45."), Some((16, 45)));
        for none in ["Usage limit reached · invented reset words", "5-hour", "at 10:00:01", "v2.1.0 pm", "HTTP 429", "13pm", "id4pm", "4:30pmx"] {
            assert_eq!(clock_time_in(none), None, "{none}");
        }
    }

    #[test]
    fn a_clock_time_is_the_next_time_the_local_clock_reads_it() {
        let after = "2030-06-01T12:00:00Z";
        let t0 = unix_ms_from_rfc3339(after).unwrap() / 1000;
        for (h, m) in [(0, 0), (9, 15), (16, 30), (23, 59)] {
            let at = unix_ms_from_rfc3339(&next_local_clock(after, h, m).unwrap()).unwrap() / 1000;
            assert!(at > t0 && at <= t0 + 86_400, "{h}:{m} within a day after");
            let local = at + local_offset_secs(at);
            assert_eq!((local.rem_euclid(86_400) / 3600, local.rem_euclid(3600) / 60), (i64::from(h), i64::from(m)), "the local clock reads {h}:{m}");
        }
    }

    #[test]
    fn claude_waiting_with_a_background_shell_is_idle() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::from_home(t.path());
        let dir = env.claude().join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let p = ProcessKey { pid: 4242, start: "Mon Jan  5 10:00:00 2026".split_whitespace().collect::<Vec<_>>().join(" ") };
        let status = |s: &str| {
            let rec = serde_json::json!({"pid": 4242, "sessionId": "s1", "procStart": "Mon Jan  5 10:00:00 2026", "status": s});
            std::fs::write(dir.join("4242.json"), rec.to_string()).unwrap();
            claude_process(&p, &env).and_then(|r| r.status)
        };
        assert_eq!(status("idle"), Some(Ok("idle")));
        assert_eq!(status("shell"), Some(Ok("idle")));
        assert_eq!(status("busy"), Some(Ok("working")));
        assert_eq!(status("waiting"), Some(Ok("blocked")));
        // Unmapped: no status, the value named for the log.
        assert_eq!(status("something_new"), Some(Err("something_new".into())));
        assert_eq!(status("Free text, not a word"), Some(Err("unrecognised".into())));
    }

    /// `startedAt` is when the process started, read only from this
    /// process's record (its pid and start time); with no status written
    /// the start still counts.
    #[test]
    fn claude_process_start_is_read_from_its_own_record() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::from_home(t.path());
        let dir = env.claude().join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let p = ProcessKey { pid: 4242, start: "Mon Jan 5 10:00:00 2026".into() };
        let write = |rec: serde_json::Value| std::fs::write(dir.join("4242.json"), rec.to_string()).unwrap();
        write(serde_json::json!({"pid": 4242, "sessionId": "s1", "procStart": "Mon Jan  5 10:00:00 2026", "status": "busy", "startedAt": 1767607200000_i64}));
        assert_eq!(claude_process(&p, &env), Some(ProcessRecord { status: Some(Ok("working")), started_at: Some(1767607200000), no_shell_since: None }));
        write(serde_json::json!({"pid": 4242, "sessionId": "s1", "procStart": "Mon Jan  5 10:00:00 2026", "startedAt": 1767607200000_i64}));
        assert_eq!(claude_process(&p, &env), Some(ProcessRecord { status: None, started_at: Some(1767607200000), no_shell_since: None }));
        write(serde_json::json!({"pid": 4242, "sessionId": "s1", "procStart": "Mon Jan  5 10:00:00 2026", "status": "idle"}));
        assert_eq!(claude_process(&p, &env), Some(ProcessRecord { status: Some(Ok("idle")), started_at: None, no_shell_since: None }));
        // Another process's record (the pid reused): nothing.
        write(serde_json::json!({"pid": 4242, "sessionId": "s1", "procStart": "Tue Jan  6 10:00:00 2026", "status": "busy", "startedAt": 1767693600000_i64}));
        assert_eq!(claude_process(&p, &env), None);
    }

    /// For its first 60–110 ms Claude Code's record of a new process has no
    /// `status` (and no `statusUpdatedAt`, observed 2.1.337): no status yet,
    /// neither an unmapped value nor `idle`, and nothing said about shells,
    /// also when a time is there without a status.
    #[test]
    fn claude_process_record_without_a_status_says_nothing_yet() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::from_home(t.path());
        let dir = env.claude().join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let p = ProcessKey { pid: 4242, start: "Mon Jan 5 10:00:00 2026".into() };
        let mut rec = serde_json::json!({"pid": 4242, "sessionId": "s1", "cwd": "/w", "startedAt": 1767607200000_i64,
            "procStart": "Mon Jan  5 10:00:00 2026", "version": "2.1.0", "kind": "interactive", "entrypoint": "cli"});
        let starting = ProcessRecord { status: None, started_at: Some(1767607200000), no_shell_since: None };
        std::fs::write(dir.join("4242.json"), rec.to_string()).unwrap();
        assert_eq!(claude_process(&p, &env), Some(starting.clone()));
        rec["statusUpdatedAt"] = 1767607200100_i64.into();
        std::fs::write(dir.join("4242.json"), rec.to_string()).unwrap();
        assert_eq!(claude_process(&p, &env), Some(starting));
    }

    /// `idle` written at `statusUpdatedAt` says no background shell runs
    /// since then; `shell`, `busy`, `waiting`, a word not known, or `idle`
    /// with no time say nothing about shells. Before: not read.
    #[test]
    fn claude_says_since_when_no_background_shell_runs() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::from_home(t.path());
        let dir = env.claude().join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let p = ProcessKey { pid: 4242, start: "Mon Jan 5 10:00:00 2026".into() };
        let since = |status: &str, at: Option<i64>| {
            let mut rec = serde_json::json!({"pid": 4242, "sessionId": "s1", "procStart": "Mon Jan  5 10:00:00 2026", "status": status, "startedAt": 1767607200000_i64});
            if let Some(at) = at {
                rec["statusUpdatedAt"] = at.into();
            }
            std::fs::write(dir.join("4242.json"), rec.to_string()).unwrap();
            let r = claude_process(&p, &env).unwrap();
            (r.status, r.no_shell_since)
        };
        let at = Some(1767607800000_i64);
        assert_eq!(since("idle", at), (Some(Ok("idle")), at));
        assert_eq!(since("shell", at), (Some(Ok("idle")), None), "a shell is alive");
        assert_eq!(since("busy", at), (Some(Ok("working")), None));
        assert_eq!(since("waiting", at), (Some(Ok("blocked")), None));
        assert_eq!(since("something_new", at), (Some(Err("something_new".into())), None));
        assert_eq!(since("idle", None), (Some(Ok("idle")), None), "no time written");
    }

    #[test]
    fn kinds_resolve_case_insensitively() {
        assert_eq!(find("Claude").unwrap().kind, "claude");
        assert_eq!(find("claude-code").unwrap().kind, "claude");
        assert!(find("unknown-agent").is_none());
    }
}
